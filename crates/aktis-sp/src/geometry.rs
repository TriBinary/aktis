//! Shader-pack geometry: the meshed world as vertices in the layout packs expect
//! (ADR 0015).
//!
//! [`PackVertex`] carries what Iris gives terrain (`Position`, `Color`, `UV0`, `UV2`,
//! `Normal`, `mc_Entity`, `mc_midTexCoord`, `at_tangent`, `at_midBlock`) at the locations
//! the patcher assigns ([`crate::compile::VertexInput`], ADR 0014). [`build`] turns a
//! [`WorldMesh`] into it, using the quad origins, the saved light and the pack's block ids.
//! Entity and block-entity quads go into [`PackSection::groups`] by [`DrawGroup`] and id
//! (M19 task 5), each group drawn with its own program and `entityId` / `blockEntityId`.

use aktis_assets::Direction;
use aktis_render::mesh::{MeshData, QuadKind, QuadOrigin, SectionMesh, Vertex, WorldMesh};
use aktis_world::{BlockGrid, BlockState};
use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Vec2, Vec3};

use crate::atlas::Atlas;
use crate::block_ids::{BlockIdMap, EntityIdMap};

/// One vertex for a pack's gbuffers programs (44 bytes).
///
/// | Field | Format | Location | Pack sees |
/// |---|---|---|---|
/// | `position` | `Float32x3` | 0 | `gl_Vertex` / `vaPosition`: relative to the mesh origin |
/// | `color` | `Unorm8x4` | 1 | `gl_Color`: rgb = tint, a = ambient occlusion (1; `separateAo` style) |
/// | `uv` | `Unorm16x2` | 2 | `gl_MultiTexCoord0`: atlas coordinates, pulled 1/16 px into the tile |
/// | `lightmap` | `Float16x2` | 3 | `gl_MultiTexCoord1/2`: block light × 16, sky light × 16 (0–240) |
/// | `normal` | `Snorm8x4` | 4 | `gl_Normal` |
/// | `entity` | `Unorm16x2` | 6 | `mc_Entity`: block id (−1 if unlisted), render type (−1 block, 1 fluid); stored + 1 |
/// | `mid_uv` | `Unorm16x2` | 7 | `mc_midTexCoord`: centre of the quad's texture in the atlas |
/// | `tangent` | `Snorm8x4` | 8 | `at_tangent`: xyz along +u, w handedness |
/// | `mid_block` | `Snorm8x4` | 9 | `at_midBlock`: (block centre − vertex) × 64, w = the quad's light emission 0–15 (Iris's `BLOCK_EMISSION_ATTRIBUTE`, M24 task 2) |
///
/// `mc_Entity` and `at_midBlock` are whole numbers stored as normalised integers; the
/// patcher decodes them back to the exact values ([`crate::compile::packed_input`]), so
/// packs see the same numbers as with plain floats.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct PackVertex {
    /// Position relative to the mesh origin.
    pub position: [f32; 3],
    /// Tint and ambient occlusion.
    pub color: [u8; 4],
    /// Atlas coordinates, 0..1 as 0..65535.
    pub uv: [u16; 2],
    /// Lightmap coordinates as `f16` bits.
    pub lightmap: [u16; 2],
    /// Normal, −1..1 as −127..127.
    pub normal: [i8; 4],
    /// `mc_Entity` + 1 ([`Self::entity_bits`]).
    pub entity: [u16; 2],
    /// `mc_midTexCoord`, 0..1 as 0..65535.
    pub mid_uv: [u16; 2],
    /// `at_tangent`, −1..1 as −127..127.
    pub tangent: [i8; 4],
    /// `at_midBlock`, whole numbers −127..127 ([`Self::mid_block_bits`]).
    pub mid_block: [i8; 4],
}

impl PackVertex {
    /// Bytes per vertex.
    pub const SIZE: u64 = std::mem::size_of::<PackVertex>() as u64;

    /// Every attribute: (shader location, format, byte offset).
    pub const ATTRIBUTES: [(u32, wgpu::VertexFormat, u64); 9] = [
        (0, wgpu::VertexFormat::Float32x3, 0),
        (1, wgpu::VertexFormat::Unorm8x4, 12),
        (2, wgpu::VertexFormat::Unorm16x2, 16),
        (3, wgpu::VertexFormat::Float16x2, 20),
        (4, wgpu::VertexFormat::Snorm8x4, 24),
        (6, wgpu::VertexFormat::Unorm16x2, 28),
        (7, wgpu::VertexFormat::Unorm16x2, 32),
        (8, wgpu::VertexFormat::Snorm8x4, 36),
        (9, wgpu::VertexFormat::Snorm8x4, 40),
    ];

    /// `mc_Entity` (−1, −1): no block id, not a block or fluid (sky, entities).
    pub const NO_ENTITY: [u16; 2] = [0, 0];

    /// Stores `mc_Entity` = (block id, render type). Values are kept + 1 so −1 fits;
    /// they're clamped to −1..65534 (Iris passes them as shorts, so packs use far less).
    pub fn entity_bits(id: i32, render_type: i32) -> [u16; 2] {
        let b = |v: i32| (v.clamp(-1, 65534) + 1) as u16;
        [b(id), b(render_type)]
    }

    /// `mc_Entity` as the pack sees it.
    pub fn entity_value(&self) -> [f32; 2] {
        self.entity.map(|v| f32::from(v) - 1.0)
    }

    /// Stores `at_midBlock`, each component truncated to a whole number and clamped to
    /// −127..127 (Iris truncates it to a byte).
    pub fn mid_block_bits(v: glam::Vec4) -> [i8; 4] {
        v.to_array().map(|c| c.trunc().clamp(-127.0, 127.0) as i8)
    }

    /// `at_midBlock` as the pack sees it.
    pub fn mid_block_value(&self) -> [f32; 4] {
        self.mid_block.map(f32::from)
    }

    /// The attribute at a shader location for a Distant Horizons program (`dh_*`, M8 task
    /// 8): as [`Self::attribute`], plus location 5 = the `entity` bytes, which hold the far
    /// vertex's material + 1 (`dhMaterialId`, see [`crate::compile::DH_MATERIAL_INPUT`]).
    pub fn dh_attribute(location: u32) -> Option<wgpu::VertexAttribute> {
        if location == 5 {
            return Some(wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Unorm16x2,
                offset: 28,
                shader_location: 5,
            });
        }
        Self::attribute(location)
    }

    /// The attribute at a shader location, if the buffer has one there.
    pub fn attribute(location: u32) -> Option<wgpu::VertexAttribute> {
        Self::ATTRIBUTES
            .iter()
            .find(|(l, _, _)| *l == location)
            .map(|&(shader_location, format, offset)| wgpu::VertexAttribute {
                format,
                offset,
                shader_location,
            })
    }
}

/// Which program draws a group of entity or block-entity quads (M19 task 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DrawGroup {
    /// Opaque and cutout entity quads (`gbuffers_entities`, `entityId`).
    Entities,
    /// Blended entity quads (`gbuffers_entities_translucent`).
    EntitiesTranslucent,
    /// Opaque and cutout block-entity quads (`gbuffers_block`, `blockEntityId`).
    BlockEntities,
    /// Blended block-entity quads (`gbuffers_block_translucent`).
    BlockEntitiesTranslucent,
    /// Beacon beams (`gbuffers_beaconbeam`, the beacon's `blockEntityId`).
    Beams,
}

impl DrawGroup {
    /// Every group, in draw order.
    pub const ALL: [DrawGroup; 5] = [
        Self::Entities,
        Self::EntitiesTranslucent,
        Self::BlockEntities,
        Self::BlockEntitiesTranslucent,
        Self::Beams,
    ];

    /// Whether the id is an `entityId` (else a `blockEntityId`).
    pub fn is_entity(self) -> bool {
        matches!(self, Self::Entities | Self::EntitiesTranslucent)
    }
}

/// The vertices of one section, per pass.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PackSection {
    /// Section coordinates.
    pub key: IVec3,
    /// Opaque quads (`gbuffers_terrain`, Iris's solid layer).
    pub solid: Vec<PackVertex>,
    /// Alpha-tested quads (`gbuffers_terrain`, cutout layer).
    pub cutout: Vec<PackVertex>,
    /// Blended quads, water among them (`gbuffers_water`).
    pub translucent: Vec<PackVertex>,
    /// Entity and block-entity quads by (group, id), four vertices per quad (M19 task 5).
    pub groups: std::collections::BTreeMap<(DrawGroup, i32), Vec<PackVertex>>,
}

impl PackSection {
    fn vertex_lists(&self) -> impl Iterator<Item = &Vec<PackVertex>> {
        [&self.solid, &self.cutout, &self.translucent]
            .into_iter()
            .chain(self.groups.values())
    }
}

/// The meshed world for a shader pack.
#[derive(Debug, Clone, Default)]
pub struct PackMesh {
    /// Same origin as the [`WorldMesh`]: positions are relative to it.
    pub origin: IVec3,
    /// Sections with geometry, sorted like the [`WorldMesh`].
    pub sections: Vec<PackSection>,
}

impl PackMesh {
    /// Heap bytes of every section's vertex lists (their capacity).
    pub fn heap_bytes(&self) -> u64 {
        let v = std::mem::size_of::<PackVertex>();
        self.sections
            .iter()
            .map(|s| s.vertex_lists().map(Vec::capacity).sum::<usize>() * v)
            .sum::<usize>() as u64
            + (self.sections.capacity() * std::mem::size_of::<PackSection>()) as u64
    }

    /// Total vertices.
    pub fn vertex_count(&self) -> usize {
        self.sections
            .iter()
            .map(|s| s.vertex_lists().map(Vec::len).sum::<usize>())
            .sum()
    }
}

/// Builds pack vertices for every quad of `mesh` (four per quad, same order, so
/// [`aktis_render::mesh::quad_indices`] still applies). This holds the whole world's pack
/// vertices at once; the app streams sections instead ([`SectionBuilder`],
/// [`crate::runner::WorldUpload`]).
pub fn build(
    mesh: &WorldMesh,
    grid: &BlockGrid,
    atlas: &Atlas,
    ids: &BlockIdMap,
    entities: &EntityIdMap,
) -> PackMesh {
    let builder = SectionBuilder::new(grid, atlas, ids, entities);
    PackMesh {
        origin: mesh.origin,
        sections: mesh
            .sections
            .iter()
            .map(|s| builder.section(s, mesh.origin))
            .collect(),
    }
}

/// Turns one section mesh at a time into pack vertices (block ids looked up once).
#[derive(Debug)]
pub struct SectionBuilder<'a> {
    grid: &'a BlockGrid,
    atlas: &'a Atlas,
    /// `mc_Entity` per block state.
    block_ids: Vec<i32>,
    water: i32,
    lava: i32,
    /// `entityId` per entity type (looked up on first use).
    entity_ids: &'a EntityIdMap,
    seen: std::cell::RefCell<std::collections::HashMap<u16, i32>>,
}

impl<'a> SectionBuilder<'a> {
    /// A builder for sections of `grid`'s world, with `ids` (`block.properties`) and
    /// `entities` (`entity.properties`) from the pack.
    pub fn new(
        grid: &'a BlockGrid,
        atlas: &'a Atlas,
        ids: &BlockIdMap,
        entities: &'a EntityIdMap,
    ) -> Self {
        Self {
            grid,
            atlas,
            block_ids: grid.states().iter().map(|(_, s)| ids.id(s)).collect(),
            water: ids.id(&BlockState::new("minecraft:water").with("level", "0")),
            lava: ids.id(&BlockState::new("minecraft:lava").with("level", "0")),
            entity_ids: entities,
            seen: Default::default(),
        }
    }

    fn entity_id(&self, origin: &QuadOrigin) -> i32 {
        let Some(t) = origin.entity_type() else {
            return -1;
        };
        *self
            .seen
            .borrow_mut()
            .entry(t.raw())
            .or_insert_with(|| self.entity_ids.id(t.as_str()))
    }

    /// The pack vertices of section `s` of a mesh whose origin is `mesh_origin`.
    pub fn section(&self, s: &SectionMesh, mesh_origin: IVec3) -> PackSection {
        let grid = self.grid;
        let fluid_id = |state: &BlockState, own: i32| match state.name.as_str() {
            "minecraft:water" | "minecraft:lava" => own,
            "minecraft:lava_cauldron" => self.lava,
            _ => self.water, // waterlogged blocks and always-underwater plants
        };
        let mut groups = std::collections::BTreeMap::new();
        let mut pass = |data: &MeshData, translucent: bool| {
            let mut out = Vec::with_capacity(data.vertices.len());
            for (quad, origin) in data.vertices.as_chunks::<4>().0.iter().zip(&data.origins) {
                let own = || self.block_ids[usize::from(origin.state)];
                // (vertex `mc_Entity`, the group it is drawn in, if not terrain)
                let (entity, group) = match origin.kind {
                    QuadKind::Block => (PackVertex::entity_bits(own(), -1), None),
                    QuadKind::Fluid => {
                        let state = grid.states().get(origin.state);
                        (PackVertex::entity_bits(fluid_id(state, own()), 1), None)
                    }
                    QuadKind::Entity => {
                        let g = if translucent {
                            DrawGroup::EntitiesTranslucent
                        } else {
                            DrawGroup::Entities
                        };
                        (PackVertex::NO_ENTITY, Some((g, self.entity_id(origin))))
                    }
                    // Block entities keep their block's `mc_Entity` (as when they were
                    // terrain) and draw with its id as `blockEntityId`.
                    QuadKind::BlockEntity => {
                        let g = if translucent {
                            DrawGroup::BlockEntitiesTranslucent
                        } else {
                            DrawGroup::BlockEntities
                        };
                        (PackVertex::entity_bits(own(), -1), Some((g, own())))
                    }
                    QuadKind::Beam => (
                        PackVertex::entity_bits(own(), -1),
                        Some((DrawGroup::Beams, own())),
                    ),
                };
                let v = quad_vertices(quad, origin, s.key, mesh_origin, grid, self.atlas, entity);
                match group {
                    None => out.extend(v),
                    Some(key) => groups.entry(key).or_insert_with(Vec::new).extend(v),
                }
            }
            out
        };
        let solid = pass(&s.opaque, false);
        let cutout = pass(&s.cutout, false);
        let translucent = pass(&s.translucent, true);
        PackSection {
            key: s.key,
            solid,
            cutout,
            translucent,
            groups,
        }
    }
}

fn quad_vertices(
    quad: &[Vertex],
    origin: &QuadOrigin,
    key: IVec3,
    mesh_origin: IVec3,
    grid: &BlockGrid,
    atlas: &Atlas,
    entity: [u16; 2],
) -> [PackVertex; 4] {
    let block = origin.block_pos(key);
    let block_local = (block - key * 16).as_vec3();
    let local: [Vec3; 4] = std::array::from_fn(|i| quad[i].local_position());
    let uvs: [Vec2; 4] = std::array::from_fn(|i| quad[i].uv());
    let layer = u32::from(quad[0].layer);
    let atlas_uv: [Vec2; 4] = std::array::from_fn(|i| atlas.uv(layer, uvs[i]));
    let mid_uv = (atlas_uv[0] + atlas_uv[1] + atlas_uv[2] + atlas_uv[3]) / 4.0;
    // Corners on a tile's edge would sample the neighbouring tile (nearest filtering): pull
    // each corner up to 1/16 atlas pixel towards the quad's centre, as the game shrinks its
    // UVs.
    let (aw, ah) = atlas.size();
    let max_step = Vec2::new(1.0 / (16.0 * aw as f32), 1.0 / (16.0 * ah as f32));
    let atlas_uv: [Vec2; 4] = atlas_uv.map(|uv| uv + (mid_uv - uv).clamp(-max_step, max_step));

    let n = (local[1] - local[0]).cross(local[2] - local[0]);
    let n = if n.length_squared() > 1e-12 {
        n.normalize()
    } else {
        Vec3::Y
    };
    let tangent = tangent(&local, &uvs, n);

    // Flat lighting: a face on its block's boundary takes the light of the block it faces;
    // anything inside the block (plants, slab tops, entities) takes the block's own.
    let light = {
        let d = Direction::nearest(n);
        let a = d.normal().abs();
        let axis = if a.x >= a.y && a.x >= a.z {
            0
        } else if a.y >= a.z {
            1
        } else {
            2
        };
        let edge = if d.normal()[axis] > 0.0 { 1.0 } else { 0.0 };
        let on_edge = origin.kind != QuadKind::Entity
            && local
                .iter()
                .all(|p| ((p[axis] - block_local[axis]) - edge).abs() < 1e-3);
        let pos = if on_edge {
            block + d.normal().as_ivec3()
        } else {
            block
        };
        grid.light(pos)
    };
    let lightmap = [
        f16_bits(f32::from(light.block) * 16.0),
        f16_bits(f32::from(light.sky) * 16.0),
    ];
    let unorm16 = |v: f32| (v.clamp(0.0, 1.0) * 65535.0).round() as u16;
    let snorm8 = |v: f32| (v.clamp(-1.0, 1.0) * 127.0).round() as i8;
    let offset = (key * 16 - mesh_origin).as_vec3();
    std::array::from_fn(|i| {
        let tint = quad[i].tint();
        // (block centre − vertex) × 64, truncated like Iris's byte cast.
        let mid = (block_local + Vec3::splat(0.5) - local[i]) * 64.0;
        PackVertex {
            position: (offset + local[i]).to_array(),
            color: [tint[0], tint[1], tint[2], 255],
            uv: [unorm16(atlas_uv[i].x), unorm16(atlas_uv[i].y)],
            lightmap,
            normal: [snorm8(n.x), snorm8(n.y), snorm8(n.z), 0],
            entity,
            mid_uv: [unorm16(mid_uv.x), unorm16(mid_uv.y)],
            tangent: [
                snorm8(tangent.x),
                snorm8(tangent.y),
                snorm8(tangent.z),
                snorm8(tangent.w),
            ],
            mid_block: PackVertex::mid_block_bits(mid.extend(f32::from(quad[i].emission()))),
        }
    })
}

/// Far terrain for a pack's `dh_terrain` / `dh_water` programs (M8 task 8): the preview's far
/// quads ([`aktis_render::lod::FarMesh`]) as pack vertices.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FarPackMesh {
    /// Opaque quads (`dh_terrain`).
    pub solid: Vec<PackVertex>,
    /// Water surfaces and sides (`dh_water`).
    pub water: Vec<PackVertex>,
}

impl FarPackMesh {
    /// Builds pack vertices for every far quad, positions relative to `origin` (the detail
    /// mesh's): colour = the column's (sRGB, alpha on water), normal and tangent from the
    /// face, lightmap = full sky light and the block's own light, `mc_Entity` and
    /// `dhMaterialId` (the same bytes) = its `DH_BLOCK_*` material ([`dh_material`]).
    pub fn build(
        mesh: &aktis_render::lod::FarMesh,
        states: &aktis_world::BlockStates,
        origin: IVec3,
    ) -> Self {
        let mut out = Self::default();
        for tile in &mesh.tiles {
            let offset = tile.offset(origin);
            for (verts, ids, water, dest) in [
                (&tile.opaque, &tile.opaque_states, false, &mut out.solid),
                (&tile.water, &tile.water_states, true, &mut out.water),
            ] {
                dest.reserve(verts.len());
                for (quad, &id) in verts.as_chunks::<4>().0.iter().zip(ids) {
                    let state = states.get(id);
                    let light = aktis_render::mesh::light_level(&state.name, &state.properties);
                    let material = dh_material(state, light, water);
                    for v in quad {
                        dest.push(far_vertex(v, offset, material, light));
                    }
                }
            }
        }
        out
    }

    /// Bytes of both lists (their capacity).
    pub fn heap_bytes(&self) -> u64 {
        ((self.solid.capacity() + self.water.capacity()) * std::mem::size_of::<PackVertex>()) as u64
    }
}

/// One far vertex as a pack vertex (`offset` = the tile corner relative to the mesh origin,
/// with the far vertex's y bias folded in).
fn far_vertex(
    v: &aktis_render::lod::FarVertex,
    offset: Vec3,
    material: i32,
    light: u8,
) -> PackVertex {
    use aktis_render::lod::SURFACE_FLAG;
    let mut p = offset
        + Vec3::new(
            f32::from(v.pos[0]),
            f32::from(v.pos[1]),
            f32::from(v.pos[2]),
        );
    if v.pos[3] & SURFACE_FLAG != 0 {
        p.y -= 114.0 / 1024.0;
    }
    let (n, t): ([i8; 3], [i8; 3]) = match v.pos[3] & 7 {
        0 => ([0, -127, 0], [127, 0, 0]),
        1 => ([0, 127, 0], [127, 0, 0]),
        2 => ([0, 0, -127], [-127, 0, 0]),
        3 => ([0, 0, 127], [127, 0, 0]),
        4 => ([-127, 0, 0], [0, 0, 127]),
        _ => ([127, 0, 0], [0, 0, -127]),
    };
    PackVertex {
        position: p.to_array(),
        color: v.color,
        uv: [0, 0],
        lightmap: [f16_bits(f32::from(light) * 16.0), f16_bits(240.0)],
        normal: [n[0], n[1], n[2], 0],
        entity: PackVertex::entity_bits(material, -1),
        mid_uv: [0, 0],
        tangent: [t[0], t[1], t[2], 127],
        mid_block: [0; 4],
    }
}

/// The Distant Horizons material (`DH_BLOCK_*` id) of a block, from its name, its light
/// (`light` ≥ 8: illuminated) and whether it's water. A best guess for blocks Distant Horizons
/// would classify by their game data.
pub fn dh_material(state: &BlockState, light: u8, water: bool) -> i32 {
    const UNKNOWN: i32 = 0;
    const LEAVES: i32 = 1;
    const STONE: i32 = 2;
    const WOOD: i32 = 3;
    const METAL: i32 = 4;
    const DIRT: i32 = 5;
    const LAVA: i32 = 6;
    const DEEPSLATE: i32 = 7;
    const SNOW: i32 = 8;
    const SAND: i32 = 9;
    const TERRACOTTA: i32 = 10;
    const NETHER_STONE: i32 = 11;
    const WATER: i32 = 12;
    const GRASS: i32 = 13;
    const ILLUMINATED: i32 = 15;
    let id = state.name.strip_prefix("minecraft:").unwrap_or(&state.name);
    let has = |s: &str| id.contains(s);
    if id == "lava" {
        return LAVA;
    }
    if water || id == "water" || id == "bubble_column" {
        return WATER;
    }
    if light >= 8 {
        return ILLUMINATED;
    }
    if state.properties.get("snowy").map(String::as_str) == Some("true")
        || has("snow")
        || has("ice")
    {
        return SNOW;
    }
    if has("leaves") || has("wart_block") {
        LEAVES
    } else if has("log") || has("wood") || has("planks") || has("stem") || has("hyphae") {
        WOOD
    } else if has("deepslate") {
        DEEPSLATE
    } else if has("terracotta") {
        TERRACOTTA
    } else if has("sand") || id == "gravel" || id == "suspicious_gravel" {
        SAND
    } else if has("nether")
        || has("basalt")
        || has("blackstone")
        || has("soul")
        || id == "magma_block"
    {
        NETHER_STONE
    } else if id == "grass_block"
        || has("moss")
        || id == "short_grass"
        || id == "tall_grass"
        || has("fern")
    {
        GRASS
    } else if has("dirt")
        || id == "podzol"
        || id == "mycelium"
        || has("mud")
        || id == "farmland"
        || id == "clay"
    {
        DIRT
    } else if has("iron") || has("gold") || has("copper") || id == "anvil" || has("chain") {
        METAL
    } else if has("stone")
        || has("cobble")
        || has("granite")
        || has("diorite")
        || has("andesite")
        || has("tuff")
        || has("calcite")
        || has("ore")
        || has("brick")
        || id == "bedrock"
    {
        STONE
    } else {
        UNKNOWN
    }
}

/// Tangent along +u in the quad's plane, w = ±1 handedness (bitangent = w · n × t).
fn tangent(p: &[Vec3; 4], uv: &[Vec2; 4], n: Vec3) -> glam::Vec4 {
    let (e1, e2) = (p[1] - p[0], p[3] - p[0]);
    let (d1, d2) = (uv[1] - uv[0], uv[3] - uv[0]);
    let det = d1.x * d2.y - d2.x * d1.y;
    if det.abs() < 1e-12 {
        // No usable texture mapping: any direction in the plane.
        let t = n.any_orthonormal_vector();
        return t.extend(1.0);
    }
    let t = (e1 * d2.y - e2 * d1.y) / det;
    let b = (e2 * d1.x - e1 * d2.x) / det;
    let t = (t - n * n.dot(t)).normalize_or(n.any_orthonormal_vector());
    let w = if n.cross(t).dot(b) < 0.0 { -1.0 } else { 1.0 };
    t.extend(w)
}

/// `f32` → IEEE half bits (round to nearest even; overflow → infinity, tiny → zero).
pub fn f16_bits(v: f32) -> u16 {
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32;
    let mant = bits & 0x7F_FFFF;
    if exp == 0xFF {
        return sign | 0x7C00 | if mant != 0 { 0x200 } else { 0 };
    }
    let e = exp - 127 + 15;
    if e >= 0x1F {
        return sign | 0x7C00;
    }
    if e <= 0 {
        if e < -10 {
            return sign;
        }
        // Subnormal half.
        let m = (mant | 0x80_0000) >> (1 - e);
        let round = (m >> 12) & 1 != 0 && ((m & 0x1FFF) != 0x1000 || (m >> 13) & 1 != 0);
        return sign | ((m >> 13) as u16 + u16::from(round));
    }
    let half = ((e as u32) << 10) | (mant >> 13);
    let rest = mant & 0x1FFF;
    let round = rest > 0x1000 || (rest == 0x1000 && half & 1 == 1);
    sign | (half + u32::from(round)) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertex_layout() {
        assert_eq!(PackVertex::SIZE, 44);
        let mut end = 0;
        for (_, format, offset) in PackVertex::ATTRIBUTES {
            assert_eq!(offset, end, "attributes are packed");
            end = offset + format.size();
        }
        assert_eq!(end, PackVertex::SIZE);
        assert!(
            PackVertex::attribute(5).is_none(),
            "vaUV1 (overlay) isn't provided"
        );
        assert_eq!(PackVertex::attribute(6).unwrap().offset, 28);
    }

    #[test]
    fn packed_values_round_trip() {
        for (id, ty) in [(-1, -1), (0, 1), (10003, -1), (32767, 1), (65534, -1)] {
            let v = PackVertex {
                entity: PackVertex::entity_bits(id, ty),
                ..Zeroable::zeroed()
            };
            assert_eq!(v.entity_value(), [id as f32, ty as f32]);
        }
        assert_eq!(PackVertex::entity_bits(-5, 70000), [0, 65535], "clamped");
        let m = PackVertex::mid_block_bits(glam::Vec4::new(31.9, -32.0, 200.0, -1.0));
        assert_eq!(m, [31, -32, 127, -1]);
        // The decode the patcher emits: round(snorm * 127) and round(unorm * 65535) − 1.
        for b in [-127i8, -32, -1, 0, 1, 31, 127] {
            let snorm = (f32::from(b) / 127.0).max(-1.0);
            assert_eq!((snorm * 127.0).round(), f32::from(b));
        }
        for b in [0u16, 1, 10004, 32768, 65535] {
            let unorm = f32::from(b) / 65535.0;
            assert_eq!((unorm * 65535.0).round() - 1.0, f32::from(b) - 1.0);
        }
    }

    #[test]
    fn half_floats() {
        assert_eq!(f16_bits(0.0), 0);
        assert_eq!(f16_bits(1.0), 0x3C00);
        assert_eq!(f16_bits(-1.0), 0xBC00);
        assert_eq!(f16_bits(240.0), 0x5B80);
        assert_eq!(f16_bits(-32.0), 0xD000);
        assert_eq!(f16_bits(65504.0), 0x7BFF);
        assert_eq!(f16_bits(1e6), 0x7C00);
        assert_eq!(f16_bits(1.0 + 1.0 / 2048.0), 0x3C00, "ties to even");
        assert_eq!(f16_bits(1.0 + 3.0 / 2048.0), 0x3C02);
        assert_eq!(f16_bits(6.0e-8), 0x0001, "subnormal");
    }

    #[test]
    fn tangents_follow_u() {
        // A +y face, u along +x, v along +z.
        let p = [Vec3::ZERO, Vec3::Z, Vec3::new(1.0, 0.0, 1.0), Vec3::X];
        let uv = [Vec2::ZERO, Vec2::Y, Vec2::ONE, Vec2::X];
        let t = tangent(&p, &uv, Vec3::Y);
        assert!((t.truncate() - Vec3::X).length() < 1e-5);
        // Bitangent (along +v = +z) = w · n × t = w · (y × x) = −w z → w = −1.
        assert_eq!(t.w, -1.0);
        // Mirrored u flips the tangent.
        let uv2 = [Vec2::X, Vec2::ONE, Vec2::Y, Vec2::ZERO];
        let t2 = tangent(&p, &uv2, Vec3::Y);
        assert!((t2.truncate() + Vec3::X).length() < 1e-5);
    }
}
