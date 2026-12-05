//! The prop layer (M17 task 4, ADR 0037): the scene's props as a short list of quads with
//! one bounding box per prop, traced by every ray beside the quad grid. Props change while
//! the world doesn't, so they stay out of the grid: a prop edit rebuilds only this list.
//!
//! [`PropLayer::trace`] is the CPU reference; `trace_props` in `trace.wgsl` mirrors it.

use aktis_render::mesh::{MeshData, PropMeshes};
use glam::Vec3;

use crate::accel::{Faces, PASS_CUTOUT, PASS_OPAQUE, PASS_TRANSLUCENT, Quad};

/// Most props the GPU table holds (the scene's own limit).
pub const MAX_PROP_BOXES: usize = aktis_scene::prop::MAX_PROPS;

/// One prop's box and quad range (32 bytes, as the shader reads two `vec4`s).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct PropBox {
    /// Box minimum, relative to the mesh origin.
    pub lo: [f32; 3],
    /// First quad.
    pub first: u32,
    /// Box maximum.
    pub hi: [f32; 3],
    /// One past the last quad.
    pub end: u32,
}

/// The props' quads, prop by prop, and their boxes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PropLayer {
    /// Quads in the grid's layout (positions relative to the mesh origin).
    pub quads: Vec<Quad>,
    /// One box per prop with quads.
    pub boxes: Vec<PropBox>,
}

impl PropLayer {
    /// The layer of `meshes` (non-parallelogram quads split in two, as in the grid).
    pub fn build(meshes: &PropMeshes) -> Self {
        let mut out = Self::default();
        for mesh in meshes.props.iter().take(MAX_PROP_BOXES) {
            let first = out.quads.len() as u32;
            for pass in [PASS_OPAQUE, PASS_CUTOUT, PASS_TRANSLUCENT] {
                for section in &mesh.sections {
                    let offset = (section.key * 16 - mesh.origin).as_vec3();
                    let data: &MeshData = match pass {
                        PASS_OPAQUE => &section.opaque,
                        PASS_CUTOUT => &section.cutout,
                        _ => &section.translucent,
                    };
                    for v in data.vertices.as_chunks::<4>().0 {
                        match Quad::from_vertices(v, offset, pass) {
                            Some((q, false)) => out.quads.push(q),
                            Some((_, true)) => out.quads.extend(
                                Quad::triangles_from_vertices(v, offset, pass)
                                    .into_iter()
                                    .flatten(),
                            ),
                            None => {}
                        }
                    }
                }
            }
            let end = out.quads.len() as u32;
            if end == first {
                continue;
            }
            let (lo, hi) = out.quads[first as usize..]
                .iter()
                .map(Quad::bounds)
                .fold((Vec3::MAX, Vec3::MIN), |(a, b), (c, d)| {
                    (a.min(c), b.max(d))
                });
            // A hair of slack, so flat faces on the box sides are inside it.
            let pad = Vec3::splat(1e-3);
            out.boxes.push(PropBox {
                lo: (lo - pad).to_array(),
                first,
                hi: (hi + pad).to_array(),
                end,
            });
        }
        out
    }

    /// Nearest front-or-back face hit with `t_min ≤ t ≤ t_max`: (quad index, t). Opaque
    /// geometry only (no texture test), for tests of the box walk.
    pub fn trace(&self, origin: Vec3, dir: Vec3, t_min: f32, t_max: f32) -> Option<(usize, f32)> {
        let mut best: Option<(usize, f32)> = None;
        for b in &self.boxes {
            let limit = best.map_or(t_max, |(_, t)| t);
            if !hits_box(
                origin,
                dir,
                Vec3::from(b.lo),
                Vec3::from(b.hi),
                t_min,
                limit,
            ) {
                continue;
            }
            for i in b.first..b.end {
                let q = &self.quads[i as usize];
                if let Some((t, _, _)) = q.intersect(origin, dir, Faces::Both)
                    && t >= t_min
                    && t <= best.map_or(t_max, |(_, t)| t)
                {
                    best = Some((i as usize, t));
                }
            }
        }
        best
    }
}

/// Whether the ray enters the box between `t_min` and `t_max` (slab test).
pub fn hits_box(origin: Vec3, dir: Vec3, lo: Vec3, hi: Vec3, t_min: f32, t_max: f32) -> bool {
    let inv = dir.recip();
    let a = (lo - origin) * inv;
    let b = (hi - origin) * inv;
    let near = a.min(b).max_element().max(t_min);
    let far = a.max(b).min_element().min(t_max);
    near <= far
}

#[cfg(test)]
mod tests {
    use super::*;
    use aktis_assets::Direction;
    use aktis_render::mesh::{MeshData, SectionMesh, Vertex, WorldMesh};
    use glam::{IVec3, Vec2};

    /// A unit square facing −Z at z = `z`, x and y 0..1, in section (0, 0, 0).
    fn square(z: f32) -> WorldMesh {
        let mut data = MeshData::default();
        let p = [
            Vec3::new(1.0, 0.0, z),
            Vec3::new(0.0, 0.0, z),
            Vec3::new(0.0, 1.0, z),
            Vec3::new(1.0, 1.0, z),
        ];
        for c in p {
            data.vertices.push(Vertex::new(
                c,
                Vec2::ZERO,
                0,
                [255; 3],
                Direction::North,
                true,
                0,
            ));
        }
        WorldMesh {
            origin: IVec3::ZERO,
            sections: vec![SectionMesh {
                key: IVec3::ZERO,
                opaque: data,
                ..Default::default()
            }],
            stats: Default::default(),
        }
    }

    #[test]
    fn boxes_cover_each_prop_and_the_nearest_wins() {
        let meshes = PropMeshes {
            origin: IVec3::ZERO,
            props: vec![square(5.0), WorldMesh::default(), square(3.0)],
        };
        let layer = PropLayer::build(&meshes);
        assert_eq!(layer.quads.len(), 2);
        assert_eq!(layer.boxes.len(), 2, "the empty prop has no box");
        assert_eq!((layer.boxes[1].first, layer.boxes[1].end), (1, 2));
        let o = Vec3::new(0.5, 0.5, 0.0);
        let hit = layer.trace(o, Vec3::Z, 0.0, 100.0).unwrap();
        assert_eq!(hit.0, 1);
        assert!((hit.1 - 3.0).abs() < 1e-4);
        assert_eq!(layer.trace(o, Vec3::Z, 0.0, 2.0), None, "t_max");
        assert_eq!(layer.trace(o + Vec3::X * 2.0, Vec3::Z, 0.0, 100.0), None);
    }
}
