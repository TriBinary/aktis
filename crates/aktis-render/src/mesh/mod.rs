//! CPU meshing: turns a [`BlockGrid`] plus [`MeshAssets`] into per-section vertex data, split
//! into opaque, cutout and translucent passes.
//!
//! Vertices are 16 bytes. Positions are fixed-point and relative to their section, so they
//! are exact enough anywhere in the world; the renderer adds each section's offset from the
//! mesh origin. Every quad is 4 consecutive vertices drawn as two triangles `0-1-2, 0-2-3`, so
//! no index data is stored (see [`quad_indices`]).

pub(crate) mod assets;
mod beacon;
mod biome;
mod block_entity;
mod caves;
mod copper_golem;
mod cuboid;
mod entity;
mod flame;
pub(crate) mod fluid;
mod living;
mod map;
mod portal;
mod props;
mod special;
mod special_item;
mod text;
mod tint;

use std::collections::{HashMap, HashSet};

use aktis_assets::{AlphaKind, Direction};
use aktis_world::{AIR, BlockGrid, BlockId, Entity, Section, Selection};
use glam::{IVec2, IVec3, Vec3};
use rayon::prelude::*;

pub use aktis_world::light_level;
pub use assets::{MeshAssets, UnknownBlocks};
pub use biome::BiomeTinting;
pub use block_entity::{BlockEntityMeshStats, mesh_block_entities};
pub use caves::{CaveMask, CaveSides};
use entity::mesh_entities_where;
pub use entity::{EntityMeshStats, mesh_entities};
pub use props::{PropMeshes, PropSource, mesh_props, mob_kind, prop_entity, prop_item};
pub use tint::{DRY_FOLIAGE, FOLIAGE, GRASS, TintKind, WATER, tint_color, tint_kind};

/// Scale of [`Vertex::position`]: units per block.
pub const POSITION_SCALE: f32 = 1024.0;
/// Bias of [`Vertex::position`] in blocks, so slightly negative positions (oversized model
/// elements) still fit: `stored = (local + BIAS) × SCALE`, covering −16..48 blocks.
pub const POSITION_BIAS: f32 = 16.0;

/// One mesh vertex (16 bytes), laid out for a wgpu vertex buffer.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    /// Position within the section: `(local + POSITION_BIAS) × POSITION_SCALE`
    /// (wgpu `Uint16x4` together with `layer`).
    pub position: [u16; 3],
    /// Texture array layer.
    pub layer: u16,
    /// Texture coordinates within the layer, 0..1 as 0..65535 (`Unorm16x2`).
    pub uv: [u16; 2],
    /// `rgb`: tint (255 = untinted). `a`: bits 0–2 face direction (`Direction as u8`),
    /// bit 3 shaded, bits 4–7 emitted light (0–15) (`Uint8x4`).
    pub color: [u8; 4],
}

impl Vertex {
    /// Builds a vertex; `local` is the position relative to the section's minimum corner.
    pub fn new(
        local: Vec3,
        uv: glam::Vec2,
        layer: u16,
        tint: [u8; 3],
        direction: Direction,
        shaded: bool,
        emission: u8,
    ) -> Self {
        let p = ((local + POSITION_BIAS) * POSITION_SCALE)
            .round()
            .clamp(Vec3::ZERO, Vec3::splat(65535.0));
        let t = (uv.clamp(glam::Vec2::ZERO, glam::Vec2::ONE) * 65535.0).round();
        let flags = direction as u8 | (u8::from(shaded) << 3) | (emission.min(15) << 4);
        Self {
            position: [p.x as u16, p.y as u16, p.z as u16],
            layer,
            uv: [t.x as u16, t.y as u16],
            color: [tint[0], tint[1], tint[2], flags],
        }
    }

    /// Position relative to the section's minimum corner, in blocks.
    pub fn local_position(&self) -> Vec3 {
        Vec3::new(
            f32::from(self.position[0]),
            f32::from(self.position[1]),
            f32::from(self.position[2]),
        ) / POSITION_SCALE
            - POSITION_BIAS
    }

    /// Texture coordinates (0..1).
    pub fn uv(&self) -> glam::Vec2 {
        glam::Vec2::new(f32::from(self.uv[0]), f32::from(self.uv[1])) / 65535.0
    }

    /// Face direction used for shading.
    pub fn direction(&self) -> Direction {
        Direction::ALL[usize::from(self.color[3] & 7).min(5)]
    }

    /// Whether directional shading applies.
    pub fn shaded(&self) -> bool {
        self.color[3] & 8 != 0
    }

    /// Emitted light level (0–15).
    pub fn emission(&self) -> u8 {
        self.color[3] >> 4
    }

    /// Tint colour.
    pub fn tint(&self) -> [u8; 3] {
        [self.color[0], self.color[1], self.color[2]]
    }
}

/// Index pattern for `quads` quads: `4k + [0, 1, 2, 0, 2, 3]`. One shared buffer serves every
/// section (draw with `base_vertex` = the section's first vertex).
pub fn quad_indices(quads: u32) -> Vec<u32> {
    (0..quads)
        .flat_map(|k| [0, 1, 2, 0, 2, 3].map(|i| 4 * k + i))
        .collect()
}

/// What a quad belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuadKind {
    /// A block model face.
    Block,
    /// A water or lava face (the fluid of `state`, which may be waterlogged).
    Fluid,
    /// An entity (painting, item frame, display, mob, armor stand, player); `state` holds its
    /// [`EntityType`] ([`QuadOrigin::entity_type`]).
    Entity,
    /// Drawn by a block entity (sign text, banner, head, decorated pot, end portal or
    /// gateway, M16); `state` is that block's state (M19 task 5).
    BlockEntity,
    /// A beacon beam (M16 task 7); `state` is the beacon's state (M19 task 5).
    Beam,
}

/// An entity type id such as `minecraft:armor_stand`, interned for the process as a small
/// handle so [`QuadOrigin`] stays 6 bytes (M19 task 5: shader packs pick `entityId` from it).
/// Handle 0 is the empty name (an entity of unknown type).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntityType(u16);

#[derive(Default)]
struct EntityTypes {
    names: Vec<&'static str>,
    ids: HashMap<&'static str, u16>,
}

fn entity_types() -> &'static std::sync::Mutex<EntityTypes> {
    static TYPES: std::sync::OnceLock<std::sync::Mutex<EntityTypes>> = std::sync::OnceLock::new();
    TYPES.get_or_init(|| {
        std::sync::Mutex::new(EntityTypes {
            names: vec![""],
            ids: HashMap::from([("", 0)]),
        })
    })
}

impl EntityType {
    /// The handle of `id` (as written, e.g. `minecraft:pig`). Past 65535 distinct names
    /// every new name gets handle 0.
    pub fn new(id: &str) -> Self {
        let mut t = entity_types().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&h) = t.ids.get(id) {
            return Self(h);
        }
        let Ok(h) = u16::try_from(t.names.len()) else {
            return Self(0);
        };
        let s: &'static str = Box::leak(id.to_owned().into_boxed_str());
        t.names.push(s);
        t.ids.insert(s, h);
        Self(h)
    }

    /// The type id (empty for an unknown type).
    pub fn as_str(self) -> &'static str {
        let t = entity_types().lock().unwrap_or_else(|e| e.into_inner());
        t.names.get(usize::from(self.0)).copied().unwrap_or("")
    }

    /// The raw handle (stored in [`QuadOrigin::state`] for entity quads).
    pub fn raw(self) -> u16 {
        self.0
    }
}

/// Where a quad came from, one per quad (M5: the shader-pack engine needs the block for
/// `mc_Entity`, the lightmap and `at_midBlock`; the preview and the path tracer ignore it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuadOrigin {
    /// Block position relative to the section's corner (`key × 16`); 0..16 for blocks, a
    /// little outside for entity quads that spill over a section edge.
    pub local: [i8; 3],
    /// Block, fluid, entity, block entity or beam.
    pub kind: QuadKind,
    /// The block's state; for [`QuadKind::Entity`] the [`EntityType`]'s raw handle.
    pub state: BlockId,
}

impl QuadOrigin {
    /// The entity type of an entity quad; `None` for other kinds.
    pub fn entity_type(&self) -> Option<EntityType> {
        (self.kind == QuadKind::Entity).then_some(EntityType(self.state))
    }

    /// World block position, given the section key.
    pub fn block_pos(&self, key: IVec3) -> IVec3 {
        key * 16
            + IVec3::new(
                self.local[0].into(),
                self.local[1].into(),
                self.local[2].into(),
            )
    }
}

/// Vertices of one pass (four per quad).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeshData {
    /// Four vertices per quad, counter-clockwise front faces.
    pub vertices: Vec<Vertex>,
    /// One [`QuadOrigin`] per quad (`origins[k]` is quad `vertices[4k..4k + 4]`).
    pub origins: Vec<QuadOrigin>,
}

impl MeshData {
    /// Whether there is nothing to draw.
    pub fn is_empty(&self) -> bool {
        self.vertices.is_empty()
    }

    /// Number of quads.
    pub fn quad_count(&self) -> usize {
        self.vertices.len() / 4
    }

    /// Drops the lists' spare capacity (growth slack, ~30 % after meshing).
    pub fn shrink_to_fit(&mut self) {
        self.vertices.shrink_to_fit();
        self.origins.shrink_to_fit();
    }

    /// Heap bytes of the vertex and quad-origin lists (their capacity).
    pub fn heap_bytes(&self) -> u64 {
        (self.vertices.capacity() * std::mem::size_of::<Vertex>()
            + self.origins.capacity() * std::mem::size_of::<QuadOrigin>()) as u64
    }

    fn push_quad(&mut self, corners: [Vertex; 4], origin: QuadOrigin) {
        self.vertices.extend_from_slice(&corners);
        self.origins.push(origin);
    }

    /// Appends another pass's quads.
    pub(crate) fn append(&mut self, other: MeshData) {
        self.vertices.extend(other.vertices);
        self.origins.extend(other.origins);
    }
}

/// The meshes of one 16³ section.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SectionMesh {
    /// Section coordinates (block position ÷ 16).
    pub key: IVec3,
    /// Fully opaque quads (no blending, no alpha test).
    pub opaque: MeshData,
    /// Alpha-tested quads (leaves, flowers, glass).
    pub cutout: MeshData,
    /// Blended quads (stained glass, ice). Not sorted.
    pub translucent: MeshData,
}

impl SectionMesh {
    /// Whether all passes are empty.
    pub fn is_empty(&self) -> bool {
        self.opaque.is_empty() && self.cutout.is_empty() && self.translucent.is_empty()
    }

    /// Drops the three passes' spare capacity.
    pub fn shrink_to_fit(&mut self) {
        self.opaque.shrink_to_fit();
        self.cutout.shrink_to_fit();
        self.translucent.shrink_to_fit();
    }

    /// Heap bytes of the three passes.
    pub fn heap_bytes(&self) -> u64 {
        self.opaque.heap_bytes() + self.cutout.heap_bytes() + self.translucent.heap_bytes()
    }
}

/// Counters from one meshing run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MeshStats {
    /// Sections that produced geometry.
    pub sections: usize,
    /// Quads emitted (all passes).
    pub quads: usize,
    /// Quads skipped because a neighbour hides them.
    pub culled: usize,
    /// Blocks and faces skipped because only sealed caves see them
    /// ([`MeshAssets::set_cave_mask`], M22 task 3): a hidden block counts once, a hidden
    /// face once.
    pub hidden: usize,
}

/// The chunk column `(x, z)` of a section key.
pub fn chunk_of(key: IVec3) -> IVec2 {
    IVec2::new(key.x, key.z)
}

/// Sort key of a section in a [`WorldMesh`]: by chunk column (z, then x), then height, so
/// every chunk's sections are one run (M22, section-level engine geometry).
pub fn section_order(key: IVec3) -> (i32, i32, i32) {
    (key.z, key.x, key.y)
}

/// Meshes of a whole grid.
#[derive(Debug, Clone, Default)]
pub struct WorldMesh {
    /// World block position that offsets are measured from (the selection's minimum corner).
    /// A section's vertices are at `key × 16 − origin + local_position()`.
    pub origin: IVec3,
    /// Non-empty section meshes, sorted by [`section_order`]: each chunk column is one run.
    pub sections: Vec<SectionMesh>,
    /// Counters.
    pub stats: MeshStats,
    /// The meshed selection, when the mesh came from a grid (engines lay out their
    /// per-chunk geometry over it; `None` for hand-made meshes).
    pub selection: Option<Selection>,
}

impl WorldMesh {
    /// The chunk columns with sections, each with its run of sections, in mesh order.
    pub fn chunks(&self) -> impl Iterator<Item = (IVec2, &[SectionMesh])> {
        self.sections
            .chunk_by(|a, b| chunk_of(a.key) == chunk_of(b.key))
            .map(|run| (chunk_of(run[0].key), run))
    }

    /// The sections of chunk column `c` (empty if it has none).
    pub fn chunk(&self, c: IVec2) -> &[SectionMesh] {
        let order = |s: &SectionMesh| (s.key.z, s.key.x);
        let from = self.sections.partition_point(|s| order(s) < (c.y, c.x));
        let to = from + self.sections[from..].partition_point(|s| order(s) == (c.y, c.x));
        &self.sections[from..to]
    }

    /// Replaces the sections of `chunks` with those `part` has in them (from
    /// [`mesh_chunks`]); sections of other chunks in `part` are ignored. Updates the
    /// section and quad counters.
    pub fn replace_chunks(&mut self, chunks: &HashSet<IVec2>, part: WorldMesh) {
        self.sections.retain(|s| !chunks.contains(&chunk_of(s.key)));
        self.sections.extend(
            part.sections
                .into_iter()
                .filter(|s| chunks.contains(&chunk_of(s.key))),
        );
        self.sections.sort_by_key(|s| section_order(s.key));
        self.recount();
    }

    /// Sets [`MeshStats::sections`] and [`MeshStats::quads`] from the sections.
    pub(crate) fn recount(&mut self) {
        self.stats.sections = self.sections.len();
        self.stats.quads = self
            .sections
            .iter()
            .map(|s| s.opaque.quad_count() + s.cutout.quad_count() + s.translucent.quad_count())
            .sum();
    }

    /// Heap bytes of every section's vertices and quad origins, plus the section list.
    pub fn heap_bytes(&self) -> u64 {
        (self.sections.capacity() * std::mem::size_of::<SectionMesh>()) as u64
            + self
                .sections
                .iter()
                .map(SectionMesh::heap_bytes)
                .sum::<u64>()
    }
}

/// Meshes every stored section of `grid` in parallel.
///
/// A face with a `cullface` is skipped when the neighbour in that direction has a full opaque
/// face towards it, or is the same block state with a full face (glass next to glass).
/// Blocks outside the selection count as air, so the selection's sides are drawn.
///
/// With a cave mask ([`MeshAssets::set_cave_mask`], M22 task 3), a block in an open cell
/// the mask didn't reach is skipped, and a face towards a cell it doesn't see is dropped.
pub fn mesh_world(grid: &BlockGrid, assets: &MeshAssets) -> WorldMesh {
    let origin = grid.selection().min;
    let mut keys: Vec<IVec3> = grid.sections().map(|(k, _)| k).collect();
    keys.sort_by_key(|&k| section_order(k));

    let mask = assets.cave_mask();
    let results: Vec<(SectionMesh, usize, usize)> = keys
        .par_iter()
        .map(|&key| mesh_section(grid, assets, mask.as_deref(), key))
        .collect();

    let mut stats = MeshStats::default();
    let mut sections = Vec::new();
    for (mesh, culled, hidden) in results {
        stats.culled += culled;
        stats.hidden += hidden;
        if !mesh.is_empty() {
            stats.sections += 1;
            stats.quads +=
                mesh.opaque.quad_count() + mesh.cutout.quad_count() + mesh.translucent.quad_count();
            sections.push(mesh);
        }
    }
    log::info!(
        "meshed {} sections: {} quads, {} culled, {} hidden (caves)",
        stats.sections,
        stats.quads,
        stats.culled,
        stats.hidden
    );
    WorldMesh {
        origin,
        sections,
        stats,
        selection: Some(*grid.selection()),
    }
}

/// Whether block position `p` is in one of `chunks` or a chunk next to one (diagonals too).
fn near_chunks(chunks: &HashSet<IVec2>, p: IVec3) -> bool {
    let c = IVec2::new(p.x.div_euclid(16), p.z.div_euclid(16));
    (-1..=1).any(|dz| (-1..=1).any(|dx| chunks.contains(&(c + IVec2::new(dx, dz)))))
}

/// Meshes only the sections of chunk columns `chunks`, with the entities and block
/// entities whose quads can land in them (those in the chunks and the ring round them),
/// as [`mesh_world`] followed by [`mesh_entities`] and [`mesh_block_entities`] would for
/// those chunks. The result holds the sections of `chunks` only, ready for
/// [`WorldMesh::replace_chunks`]. Entity quads that spill more than a chunk are lost.
pub fn mesh_chunks(
    grid: &BlockGrid,
    entities: &[Entity],
    assets: &MeshAssets,
    chunks: &HashSet<IVec2>,
) -> WorldMesh {
    mesh_chunks_masked(
        grid,
        entities,
        assets,
        assets.cave_mask().as_deref(),
        grid.selection().min,
        chunks,
    )
}

/// [`mesh_chunks`] with cave mask `mask` in place of the one set in `assets`, and with
/// [`WorldMesh::origin`] `origin` in place of the selection's minimum corner: a live
/// reload meshes with its new mask before the main thread swaps it in (M22 task 5), and
/// a moved area keeps the origin of the mesh it patches (M22 task 1).
pub fn mesh_chunks_masked(
    grid: &BlockGrid,
    entities: &[Entity],
    assets: &MeshAssets,
    mask: Option<&CaveMask>,
    origin: IVec3,
    chunks: &HashSet<IVec2>,
) -> WorldMesh {
    let mut keys: Vec<IVec3> = grid
        .sections()
        .map(|(k, _)| k)
        .filter(|&k| chunks.contains(&chunk_of(k)))
        .collect();
    keys.sort_by_key(|&k| section_order(k));
    let results: Vec<(SectionMesh, usize, usize)> = keys
        .par_iter()
        .map(|&key| mesh_section(grid, assets, mask, key))
        .collect();
    let mut mesh = WorldMesh {
        origin,
        selection: Some(*grid.selection()),
        ..WorldMesh::default()
    };
    for (section, culled, hidden) in results {
        mesh.stats.culled += culled;
        mesh.stats.hidden += hidden;
        if !section.is_empty() {
            mesh.sections.push(section);
        }
    }
    let near = |p: IVec3| near_chunks(chunks, p);
    mesh_entities_where(entities, assets, &mut mesh, |e| {
        near(e.pos.floor().as_ivec3())
    });
    block_entity::mesh_block_entities_where(grid, assets, &mut mesh, near);
    mesh.sections.retain(|s| chunks.contains(&chunk_of(s.key)));
    mesh.recount();
    mesh
}

fn mesh_section(
    grid: &BlockGrid,
    assets: &MeshAssets,
    mask: Option<&CaveMask>,
    key: IVec3,
) -> (SectionMesh, usize, usize) {
    let mut mesh = SectionMesh {
        key,
        ..SectionMesh::default()
    };
    let (mut culled, mut hidden) = (0, 0);
    let Some(section) = grid.section(key) else {
        return (mesh, 0, 0);
    };
    if matches!(section, Section::Uniform(AIR)) {
        return (mesh, 0, 0);
    }
    let base = key * 16;
    let mut blender = biome::Blender::new(assets.biomes.as_ref(), grid, key);
    for y in 0..16 {
        for z in 0..16 {
            for x in 0..16 {
                let id = section.get(x, y, z);
                if id == AIR {
                    continue;
                }
                let pos = base + IVec3::new(x as i32, y as i32, z as i32);
                if !grid.selection().contains(pos) {
                    continue;
                }
                let entry = assets.entry(id);
                if entry.parts.is_empty() && entry.fluid.is_none() {
                    continue;
                }
                // An open cell only sealed caves see (M22 task 3).
                if let Some(m) = mask
                    && !entry.occludes.iter().all(|&o| o)
                    && !m.visible(pos)
                {
                    hidden += 1;
                    continue;
                }
                let local = (pos - base).as_vec3();
                if let Some(f) = entry.fluid {
                    let o = origin(pos - base, QuadKind::Fluid, id);
                    let tint = match f.kind {
                        fluid::FluidKind::Water => blender.tint(TintKind::Water, pos),
                        fluid::FluidKind::Lava => [255; 3],
                    };
                    culled += mesh_fluid(grid, assets, pos, local, f, tint, o, &mut mesh);
                }
                // The block's blended tint, worked out at its first tinted quad.
                let mut tint = None;
                for part in &entry.parts {
                    for q in &part.pick(pos.to_array()).quads {
                        if let Some(d) = q.cull_face {
                            let npos = pos + d.normal().as_ivec3();
                            let nid = grid.get(npos);
                            let opp = opposite(d) as usize;
                            let n = assets.entry(nid);
                            if n.occludes[opp]
                                || (nid == id && n.full[opp] && entry.full[d as usize])
                            {
                                culled += 1;
                                continue;
                            }
                            if mask.is_some_and(|m| !m.visible(npos)) {
                                hidden += 1;
                                continue;
                            }
                        }
                        let (layer, alpha) = assets.pass(q);
                        let target = match alpha {
                            AlphaKind::Opaque => &mut mesh.opaque,
                            AlphaKind::Cutout => &mut mesh.cutout,
                            AlphaKind::Translucent => &mut mesh.translucent,
                        };
                        let rgb = match q.tint_index {
                            Some(_) => {
                                *tint.get_or_insert_with(|| blender.tint(entry.tint_kind, pos))
                            }
                            None => [255; 3],
                        };
                        target.push_quad(
                            quad_vertices(q, local, layer, rgb, entry.light),
                            origin(pos - base, QuadKind::Block, id),
                        );
                    }
                }
            }
        }
    }
    // Growing lists leave ~30 % spare capacity; drop it while the section is hot.
    mesh.shrink_to_fit();
    (mesh, culled, hidden)
}

/// Adds the visible faces of the fluid at `pos`; returns how many faces were culled.
///
/// A face is skipped when the neighbour holds the same fluid or has a full opaque face
/// towards it. The top corners are at heights from the fluid around them
/// ([`fluid::corner_height`]); all 1 when the same fluid is above (then there's no top face).
/// Cells past the selection's sides don't count (the world goes on there).
/// Water goes to the translucent pass, lava to the opaque one. `tint`: the fluid's colour
/// (blended water, white lava).
#[allow(clippy::too_many_arguments)]
fn mesh_fluid(
    grid: &BlockGrid,
    assets: &MeshAssets,
    pos: IVec3,
    local: Vec3,
    f: fluid::Fluid,
    tint: [u8; 3],
    origin: QuadOrigin,
    mesh: &mut SectionMesh,
) -> usize {
    let same = |p: IVec3| {
        assets
            .entry(grid.get(p))
            .fluid
            .is_some_and(|n| n.kind == f.kind)
    };
    let sel = grid.selection();
    let cell = |p: IVec3| {
        // Past the selection's sides the world goes on (far terrain may continue the water
        // there, M8 task 6): ignore those cells rather than treating them as open air, which
        // made boundary water dip.
        if p.x < sel.min.x || p.x > sel.max.x || p.z < sel.min.z || p.z > sel.max.z {
            return fluid::CornerCell::Solid;
        }
        let entry = assets.entry(grid.get(p));
        match entry.fluid {
            Some(n) if n.kind == f.kind => fluid::CornerCell::Fluid {
                height: n.height,
                covered: same(p + IVec3::Y),
            },
            _ if entry.occludes.iter().all(|&o| o) => fluid::CornerCell::Solid,
            _ => fluid::CornerCell::Open,
        }
    };
    let corners = fluid::Corners(std::array::from_fn(|i| {
        let (cx, cz) = [(0, 0), (0, 1), (1, 1), (1, 0)][i];
        debug_assert_eq!(fluid::Corners::index(cx, cz), i);
        let around = [(cx - 1, cz - 1), (cx - 1, cz), (cx, cz), (cx, cz - 1)]
            .map(|(dx, dz)| cell(pos + IVec3::new(dx, 0, dz)));
        fluid::corner_height(around, f.height)
    }));
    let layers = assets.fluid_layers(f.kind);
    let target = match f.kind {
        fluid::FluidKind::Water => &mut mesh.translucent,
        fluid::FluidKind::Lava => &mut mesh.opaque,
    };
    let mut culled = 0;
    for d in Direction::ALL {
        let npos = pos + d.normal().as_ivec3();
        let hidden = same(npos)
            || (d != Direction::Up && assets.entry(grid.get(npos)).occludes[opposite(d) as usize]);
        if hidden {
            culled += 1;
            continue;
        }
        if d == Direction::Up && corners.full() {
            culled += 1;
            continue;
        }
        target.push_quad(
            fluid::face_vertices(f.kind, d, corners, local, layers, tint),
            origin,
        );
    }
    culled
}

/// Vertices of a model quad with colour `rgb` (the tint, or white for untinted quads).
/// `light`: the block's light level from its state ([`light_level`]); the quad emits the
/// brighter of that and its element's `light_emission`.
fn quad_vertices(
    q: &aktis_assets::BakedQuad,
    local: Vec3,
    layer: u32,
    rgb: [u8; 3],
    light: u8,
) -> [Vertex; 4] {
    let direction = q.shade.unwrap_or_else(|| Direction::nearest(q.normal));
    let layer = u16::try_from(layer).unwrap_or(u16::MAX);
    std::array::from_fn(|i| {
        Vertex::new(
            local + q.positions[i],
            q.uvs[i],
            layer,
            rgb,
            direction,
            q.shade.is_some(),
            q.light_emission.max(light),
        )
    })
}

/// A quad origin for a block at `local` (section-relative, 0..16 or a little outside).
pub(crate) fn origin(local: IVec3, kind: QuadKind, state: BlockId) -> QuadOrigin {
    let c = |v: i32| v.clamp(i32::from(i8::MIN), i32::from(i8::MAX)) as i8;
    QuadOrigin {
        local: [c(local.x), c(local.y), c(local.z)],
        kind,
        state,
    }
}

fn opposite(d: Direction) -> Direction {
    match d {
        Direction::Down => Direction::Up,
        Direction::Up => Direction::Down,
        Direction::North => Direction::South,
        Direction::South => Direction::North,
        Direction::West => Direction::East,
        Direction::East => Direction::West,
    }
}

#[cfg(test)]
mod tests;
