//! CPU meshing: turns a [`BlockGrid`] plus [`MeshAssets`] into per-section vertex and index
//! data, split into opaque, cutout and translucent passes.
//!
//! Positions are relative to the mesh origin (the selection's minimum corner) so they stay
//! small enough for `f32` precision anywhere in the world.

mod assets;
mod tint;

use aktis_assets::{AlphaKind, Direction};
use aktis_world::{AIR, BlockGrid, Section};
use glam::{IVec3, Vec3};
use rayon::prelude::*;

pub use assets::MeshAssets;
pub use tint::{FOLIAGE, GRASS, WATER, tint_color};

/// One mesh vertex (32 bytes), laid out for a wgpu vertex buffer.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    /// Position relative to [`WorldMesh::origin`], in blocks.
    pub position: [f32; 3],
    /// Texture coordinates within the layer (0..1).
    pub uv: [f32; 2],
    /// Texture array layer.
    pub layer: u32,
    /// Shading normal ×127 (xyz); `w` = 1 if the face is shaded, 0 if not.
    pub normal: [i8; 4],
    /// Tint colour (rgb, 255 = untinted); `a` = emitted light ×17 (0–255).
    pub color: [u8; 4],
}

/// Vertices and triangle indices for one pass.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeshData {
    /// Vertices, four per quad.
    pub vertices: Vec<Vertex>,
    /// Triangle list, six indices per quad, counter-clockwise front faces.
    pub indices: Vec<u32>,
}

impl MeshData {
    /// Whether there is nothing to draw.
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    /// Number of quads.
    pub fn quad_count(&self) -> usize {
        self.indices.len() / 6
    }

    fn push_quad(&mut self, corners: [Vertex; 4]) {
        let base = self.vertices.len() as u32;
        self.vertices.extend_from_slice(&corners);
        self.indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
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
}

/// Meshes of a whole grid.
#[derive(Debug, Clone, Default)]
pub struct WorldMesh {
    /// World block position that vertex position (0, 0, 0) corresponds to.
    pub origin: IVec3,
    /// Non-empty section meshes, sorted by key.
    pub sections: Vec<SectionMesh>,
    /// Counters.
    pub stats: MeshStats,
}

/// Meshes every stored section of `grid` in parallel.
///
/// A face with a `cullface` is skipped when the neighbour in that direction has a full opaque
/// face towards it, or is the same block state with a full face (glass next to glass).
/// Blocks outside the selection count as air, so the selection's sides are drawn.
pub fn mesh_world(grid: &BlockGrid, assets: &MeshAssets) -> WorldMesh {
    let origin = grid.selection().min;
    let mut keys: Vec<IVec3> = grid.sections().map(|(k, _)| k).collect();
    keys.sort_by_key(|k| (k.y, k.z, k.x));

    let results: Vec<(SectionMesh, usize)> = keys
        .par_iter()
        .map(|&key| mesh_section(grid, assets, key, origin))
        .collect();

    let mut stats = MeshStats::default();
    let mut sections = Vec::new();
    for (mesh, culled) in results {
        stats.culled += culled;
        if !mesh.is_empty() {
            stats.sections += 1;
            stats.quads +=
                mesh.opaque.quad_count() + mesh.cutout.quad_count() + mesh.translucent.quad_count();
            sections.push(mesh);
        }
    }
    log::info!(
        "meshed {} sections: {} quads, {} culled",
        stats.sections,
        stats.quads,
        stats.culled
    );
    WorldMesh {
        origin,
        sections,
        stats,
    }
}

fn mesh_section(
    grid: &BlockGrid,
    assets: &MeshAssets,
    key: IVec3,
    origin: IVec3,
) -> (SectionMesh, usize) {
    let mut mesh = SectionMesh {
        key,
        ..SectionMesh::default()
    };
    let mut culled = 0;
    let Some(section) = grid.section(key) else {
        return (mesh, 0);
    };
    if matches!(section, Section::Uniform(AIR)) {
        return (mesh, 0);
    }
    let base = key * 16;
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
                if entry.parts.is_empty() {
                    continue;
                }
                let offset = (pos - origin).as_vec3();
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
                        }
                        let (layer, alpha) = assets.pass(q);
                        let target = match alpha {
                            AlphaKind::Opaque => &mut mesh.opaque,
                            AlphaKind::Cutout => &mut mesh.cutout,
                            AlphaKind::Translucent => &mut mesh.translucent,
                        };
                        target.push_quad(quad_vertices(q, offset, layer, entry.tint));
                    }
                }
            }
        }
    }
    (mesh, culled)
}

fn quad_vertices(
    q: &aktis_assets::BakedQuad,
    offset: Vec3,
    layer: u32,
    tint: [u8; 3],
) -> [Vertex; 4] {
    let shade_normal = q.shade.map_or(q.normal, Direction::normal);
    let n = (shade_normal * 127.0).round();
    let normal = [n.x as i8, n.y as i8, n.z as i8, i8::from(q.shade.is_some())];
    let rgb = if q.tint_index.is_some() {
        tint
    } else {
        [255; 3]
    };
    let color = [rgb[0], rgb[1], rgb[2], q.light_emission.min(15) * 17];
    std::array::from_fn(|i| Vertex {
        position: (offset + q.positions[i]).to_array(),
        uv: q.uvs[i].to_array(),
        layer,
        normal,
        color,
    })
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
