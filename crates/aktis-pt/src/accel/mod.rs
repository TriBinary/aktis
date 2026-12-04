//! Acceleration structure for tracing rays through the meshed world (ADR 0007).
//!
//! The path tracer traces the **same quads the preview rasterizes** ([`WorldMesh`]), so
//! culling, tints, fluids and weighted model variants match by construction. Quads are
//! sorted into a two-level grid:
//!
//! - **Bricks** of 8³ cells (one cell = one block). The coarse array has one `u32` per brick:
//!   an offset into `brick_data`, or [`EMPTY_BRICK`].
//! - **Brick data:** 16 `u32` occupancy mask words (bit `x + 8y + 64z`), then, for the
//!   occupied cells in bit order, their start offsets into `lists`, then one end offset. Cell
//!   *k*'s quads are `lists[start[k]..start[k + 1]]`.
//! - **Lists:** quad indices. A quad is listed in every cell its bounding box touches
//!   (block faces lie on cell borders, so they are in both cells).
//!
//! Quad indices follow the preview's draw order (opaque, cutout, translucent pass; sections in
//! mesh order). Where two quads are hit at the same distance (coplanar faces such as the grass
//! block's side overlay), the higher index wins, like the preview's `GreaterEqual` depth test.
//!
//! [`QuadGrid::trace`] is the CPU reference traversal; the WGSL traversal (M2 task 3) mirrors it.

use std::time::{Duration, Instant};

use aktis_render::mesh::{MeshData, Vertex, WorldMesh};
use glam::{IVec3, UVec3, Vec2, Vec3};
use rayon::prelude::*;

/// Cells per brick side.
pub const BRICK: i32 = 8;
/// Coarse-array value of a brick without quads.
pub const EMPTY_BRICK: u32 = u32::MAX;
/// `u32` mask words at the start of each brick's data (512 bits).
pub const MASK_WORDS: usize = 16;
/// Slack (in blocks) when assigning quads to cells, so faces on a cell border go to both cells.
const CELL_SLACK: f32 = 1e-4;
/// Slack on the parallelogram coordinates, so rays along a shared edge hit one of the faces.
const EDGE_SLACK: f32 = 1e-5;
/// Largest corner mismatch (blocks) still treated as a parallelogram: two fixed-point steps.
const SKEW_LIMIT: f32 = 2.0 / 1024.0;

/// Bit position of the pass in [`Quad::layer`].
pub const PASS_SHIFT: u32 = 16;
/// [`Quad::pass`] of opaque quads.
pub const PASS_OPAQUE: u32 = 0;
/// [`Quad::pass`] of alpha-tested quads.
pub const PASS_CUTOUT: u32 = 1;
/// [`Quad::pass`] of blended quads.
pub const PASS_TRANSLUCENT: u32 = 2;
/// Flag in [`Quad::layer`]: the quad is only the triangle `α + β ≤ 1` of its parallelogram
/// (mesh quads that aren't parallelograms, such as sloped fluid surfaces, are split in two).
pub const TRIANGLE_BIT: u32 = 1 << 18;

/// Distance within which two hits count as a tie (higher quad index wins).
pub fn tie_epsilon(t: f32) -> f32 {
    (t * 2e-6).max(1e-4)
}

/// One quad as a parallelogram (56 bytes; the GPU layout of M2 task 3).
///
/// The mesh's corners `c0..c3` (counter-clockwise from the front) become
/// `origin = c1`, `edge_a = c2 − c1`, `edge_b = c0 − c1`, so `c3 = origin + edge_a + edge_b`
/// and the front normal is `edge_a × edge_b`. A point is `origin + α·edge_a + β·edge_b` with
/// α, β in 0..1; texture coordinates are affine in α, β the same way.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Quad {
    /// Corner 1, relative to the mesh origin (blocks).
    pub origin: [f32; 3],
    /// Corner 2 − corner 1.
    pub edge_a: [f32; 3],
    /// Corner 0 − corner 1.
    pub edge_b: [f32; 3],
    /// UV at `origin`, unorm16 × 2 (u in the low half).
    pub uv_origin: u32,
    /// UV change along `edge_a`, snorm16 × 2.
    pub uv_a: u32,
    /// UV change along `edge_b`, snorm16 × 2.
    pub uv_b: u32,
    /// Texture array layer (bits 0–15), pass (bits 16–17, [`PASS_OPAQUE`] …) and
    /// [`TRIANGLE_BIT`].
    pub layer: u32,
    /// [`Vertex::color`] as little-endian bytes: tint rgb, then the direction/shade/light byte.
    pub color: u32,
}

impl Quad {
    /// Builds a quad from four mesh vertices of `pass`, offset by `offset` (the section's
    /// position relative to the mesh origin). Returns the quad and whether its corners or UVs aren't an
    /// exact parallelogram (more than two fixed-point steps off), or `None` if it has no area.
    pub fn from_vertices(v: &[Vertex; 4], offset: Vec3, pass: u32) -> Option<(Self, bool)> {
        let c: [Vec3; 4] = std::array::from_fn(|i| offset + v[i].local_position());
        let uv: [Vec2; 4] = std::array::from_fn(|i| v[i].uv());
        let (a, b) = (c[2] - c[1], c[0] - c[1]);
        if a.cross(b).length_squared() < 1e-12 {
            return None;
        }
        let (du, dv) = (uv[2] - uv[1], uv[0] - uv[1]);
        let skewed = (c[1] + a + b - c[3]).abs().max_element() > SKEW_LIMIT
            || (uv[1] + du + dv - uv[3]).abs().max_element() > 2.0 / 65535.0 + 1e-6;
        let quad = Self {
            origin: c[1].to_array(),
            edge_a: a.to_array(),
            edge_b: b.to_array(),
            uv_origin: pack_unorm16x2(uv[1]),
            uv_a: pack_snorm16x2(du),
            uv_b: pack_snorm16x2(dv),
            layer: u32::from(v[1].layer) | pass << PASS_SHIFT,
            color: u32::from_le_bytes(v[1].color),
        };
        Some((quad, skewed))
    }

    /// The two triangles of a mesh quad that isn't a parallelogram, split like the preview
    /// draws it: corners 0-1-2 (origin = corner 1, as [`Self::from_vertices`]) and 0-2-3
    /// (origin = corner 3, `edge_a` = c0 − c3, `edge_b` = c2 − c3), both facing the same way
    /// and flagged with [`TRIANGLE_BIT`]. Triangles without area are left out.
    pub fn triangles_from_vertices(v: &[Vertex; 4], offset: Vec3, pass: u32) -> [Option<Self>; 2] {
        let c: [Vec3; 4] = std::array::from_fn(|i| offset + v[i].local_position());
        let uv: [Vec2; 4] = std::array::from_fn(|i| v[i].uv());
        let tri = |o: usize, ea: usize, eb: usize| {
            let (a, b) = (c[ea] - c[o], c[eb] - c[o]);
            (a.cross(b).length_squared() >= 1e-12).then(|| Self {
                origin: c[o].to_array(),
                edge_a: a.to_array(),
                edge_b: b.to_array(),
                uv_origin: pack_unorm16x2(uv[o]),
                uv_a: pack_snorm16x2(uv[ea] - uv[o]),
                uv_b: pack_snorm16x2(uv[eb] - uv[o]),
                layer: u32::from(v[1].layer) | pass << PASS_SHIFT | TRIANGLE_BIT,
                color: u32::from_le_bytes(v[1].color),
            })
        };
        [tri(1, 2, 0), tri(3, 0, 2)]
    }

    /// Whether the quad is a triangle ([`TRIANGLE_BIT`]).
    pub fn is_triangle(&self) -> bool {
        self.layer & TRIANGLE_BIT != 0
    }

    /// Texture array layer.
    pub fn texture_layer(&self) -> u32 {
        self.layer & 0xFFFF
    }

    /// Pass: [`PASS_OPAQUE`], [`PASS_CUTOUT`] or [`PASS_TRANSLUCENT`].
    pub fn pass(&self) -> u32 {
        (self.layer >> PASS_SHIFT) & 3
    }

    /// Front normal `edge_a × edge_b` (not normalized).
    pub fn normal(&self) -> Vec3 {
        Vec3::from(self.edge_a).cross(Vec3::from(self.edge_b))
    }

    /// Texture coordinates at parallelogram coordinates `ab` = (α, β).
    pub fn uv(&self, ab: Vec2) -> Vec2 {
        unpack_unorm16x2(self.uv_origin)
            + unpack_snorm16x2(self.uv_a) * ab.x
            + unpack_snorm16x2(self.uv_b) * ab.y
    }

    /// Bounding box (min, max) relative to the mesh origin.
    pub fn bounds(&self) -> (Vec3, Vec3) {
        let (o, a, b) = (
            Vec3::from(self.origin),
            Vec3::from(self.edge_a),
            Vec3::from(self.edge_b),
        );
        let corners = [o, o + a, o + b, o + a + b];
        let corners = if self.is_triangle() {
            &corners[..3]
        } else {
            &corners[..]
        };
        let min = corners.iter().fold(Vec3::INFINITY, |m, &p| m.min(p));
        let max = corners.iter().fold(Vec3::NEG_INFINITY, |m, &p| m.max(p));
        (min, max)
    }

    /// Ray–quad intersection: `(t, ab, front)`, or `None` if the ray misses, runs parallel,
    /// or hits a back face while `faces` is [`Faces::Front`]. `t` may be negative.
    pub fn intersect(&self, origin: Vec3, dir: Vec3, faces: Faces) -> Option<(f32, Vec2, bool)> {
        let (o, a, b) = (
            Vec3::from(self.origin),
            Vec3::from(self.edge_a),
            Vec3::from(self.edge_b),
        );
        let n = a.cross(b);
        let denom = dir.dot(n);
        if denom == 0.0 {
            return None;
        }
        let front = denom < 0.0;
        if faces == Faces::Front && !front {
            return None;
        }
        let t = (o - origin).dot(n) / denom;
        let p = origin + dir * t - o;
        let nn = n.dot(n);
        let alpha = p.cross(b).dot(n) / nn;
        let beta = a.cross(p).dot(n) / nn;
        let inside = |x: f32| (-EDGE_SLACK..=1.0 + EDGE_SLACK).contains(&x);
        let in_triangle = !self.is_triangle() || alpha + beta <= 1.0 + EDGE_SLACK;
        (inside(alpha) && inside(beta) && in_triangle).then_some((t, Vec2::new(alpha, beta), front))
    }
}

fn pack_unorm16x2(v: Vec2) -> u32 {
    let q = (v.clamp(Vec2::ZERO, Vec2::ONE) * 65535.0).round();
    q.x as u32 | (q.y as u32) << 16
}

fn unpack_unorm16x2(p: u32) -> Vec2 {
    Vec2::new((p & 0xFFFF) as f32, (p >> 16) as f32) / 65535.0
}

fn pack_snorm16x2(v: Vec2) -> u32 {
    let q = (v.clamp(Vec2::NEG_ONE, Vec2::ONE) * 32767.0).round();
    u32::from(q.x as i16 as u16) | u32::from(q.y as i16 as u16) << 16
}

fn unpack_snorm16x2(p: u32) -> Vec2 {
    Vec2::new(
        f32::from(p as u16 as i16),
        f32::from((p >> 16) as u16 as i16),
    ) / 32767.0
}

/// Which sides of a quad a ray can hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Faces {
    /// Front faces only, like the preview's back-face culling (debug views that must match it).
    Front,
    /// Both sides (path tracing: a water surface is visible from below).
    Both,
}

/// A ray in mesh-origin coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ray {
    /// Start, relative to the mesh origin (blocks).
    pub origin: Vec3,
    /// Direction; should be unit length (tie and edge tolerances are in blocks).
    pub dir: Vec3,
}

/// The nearest accepted hit of a ray.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    /// Index into [`QuadGrid::quads`].
    pub quad: u32,
    /// Distance along the ray.
    pub t: f32,
    /// Parallelogram coordinates (α, β).
    pub ab: Vec2,
    /// Texture coordinates.
    pub uv: Vec2,
    /// The ray hit the quad's front side.
    pub front: bool,
}

/// Size and timing of a [`QuadGrid`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GridStats {
    /// Quads stored (each triangle of a split quad counts). Always
    /// `quads + degenerate = mesh quads + skewed`.
    pub quads: usize,
    /// Mesh quads, or triangles of split quads, dropped because they have no area.
    pub degenerate: usize,
    /// Mesh quads whose corners or UVs aren't an exact parallelogram, each stored as two
    /// triangles (sloped fluid surfaces and their sides).
    pub skewed: usize,
    /// Bricks in the coarse array.
    pub bricks: usize,
    /// Bricks containing at least one quad.
    pub filled_bricks: usize,
    /// Cells containing at least one quad.
    pub cells: usize,
    /// Entries in the quad lists (a quad touching several cells counts once per cell).
    pub list_entries: usize,
    /// Bytes of quads, coarse array, brick data and lists.
    pub bytes: u64,
    /// Build time.
    pub build_time: Duration,
}

/// Where a quad came from (16 bytes, CPU only): what material overrides and the light set
/// need after upload (M14). One per quad of [`QuadGrid::quads`]; a quad split into triangles
/// gives both the same info.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct QuadInfo {
    /// Mesh-relative position of the quad's block (entities: the block they stand in).
    pub block: [i16; 3],
    /// The block state ([`aktis_world::AIR`] for entities).
    pub state: u16,
    /// Texture array layer.
    pub layer: u16,
    /// Light level 0–15.
    pub level: u8,
    /// Pass ([`PASS_OPAQUE`] …).
    pub pass: u8,
    /// Area in blocks².
    pub area: f32,
}

impl QuadInfo {
    /// Mesh-relative block position.
    pub fn block(&self) -> IVec3 {
        IVec3::new(
            self.block[0].into(),
            self.block[1].into(),
            self.block[2].into(),
        )
    }
}

/// The world's quads sorted into bricks and cells for ray traversal.
#[derive(Debug, Clone, Default)]
pub struct QuadGrid {
    /// Mesh-origin position (blocks) of cell (0, 0, 0).
    grid_min: IVec3,
    /// Size in bricks.
    dims: UVec3,
    bricks: Vec<u32>,
    brick_data: Vec<u32>,
    lists: Vec<u32>,
    quads: Vec<Quad>,
    infos: Vec<QuadInfo>,
    stats: GridStats,
}

impl QuadGrid {
    /// Builds the grid from every quad of `mesh` (in parallel).
    pub fn build(mesh: &WorldMesh) -> Self {
        let start = Instant::now();
        let mut stats = GridStats::default();
        let mut quads = Vec::with_capacity(mesh.stats.quads);
        let mut infos = Vec::with_capacity(mesh.stats.quads);
        let passes: [fn(&aktis_render::mesh::SectionMesh) -> &MeshData; 3] =
            [|s| &s.opaque, |s| &s.cutout, |s| &s.translucent];
        for (pass_index, pass) in passes.into_iter().enumerate() {
            for section in &mesh.sections {
                let offset = (section.key * 16 - mesh.origin).as_vec3();
                let data = pass(section);
                for (k, v) in data.vertices.as_chunks::<4>().0.iter().enumerate() {
                    let info = |q: &Quad| {
                        let origin = data.origins.get(k);
                        let block =
                            origin.map_or(IVec3::ZERO, |o| o.block_pos(section.key) - mesh.origin);
                        let clamp = |x: i32| x.clamp(i16::MIN.into(), i16::MAX.into()) as i16;
                        QuadInfo {
                            block: [clamp(block.x), clamp(block.y), clamp(block.z)],
                            state: origin.map_or(0, |o| o.state),
                            layer: v[0].layer,
                            level: v[0].emission(),
                            pass: pass_index as u8,
                            area: crate::lights::area(q),
                        }
                    };
                    match Quad::from_vertices(v, offset, pass_index as u32) {
                        Some((q, false)) => {
                            infos.push(info(&q));
                            quads.push(q);
                        }
                        Some((_, true)) => {
                            stats.skewed += 1;
                            for t in Quad::triangles_from_vertices(v, offset, pass_index as u32) {
                                match t {
                                    Some(t) => {
                                        infos.push(info(&t));
                                        quads.push(t);
                                    }
                                    None => stats.degenerate += 1,
                                }
                            }
                        }
                        None => stats.degenerate += 1,
                    }
                }
            }
        }
        stats.quads = quads.len();
        if quads.is_empty() {
            stats.build_time = start.elapsed();
            return Self {
                stats,
                ..Self::default()
            };
        }

        // Grid bounds in cells, from the quads' bounding boxes.
        let (grid_min, grid_max) = quads.par_iter().map(|q| cell_range(q.bounds())).reduce(
            || (IVec3::MAX, IVec3::MIN),
            |(a, b), (c, d)| (a.min(c), b.max(d)),
        );
        let extent = grid_max - grid_min + 1;
        let dims = ((extent + BRICK - 1) / BRICK).as_uvec3();

        // (brick × 512 + cell in brick, quad) for every cell a quad's box touches.
        let mut pairs: Vec<(u64, u32)> = quads
            .par_iter()
            .enumerate()
            .flat_map_iter(|(i, q)| {
                let (a, b) = cell_range(q.bounds());
                let a = (a - grid_min).max(IVec3::ZERO);
                let b = (b - grid_min).min(extent - 1);
                (a.z..=b.z).flat_map(move |z| {
                    (a.y..=b.y).flat_map(move |y| {
                        (a.x..=b.x).map(move |x| (cell_key(IVec3::new(x, y, z), dims), i as u32))
                    })
                })
            })
            .collect();
        pairs.par_sort_unstable();

        let mut bricks = vec![EMPTY_BRICK; dims.element_product() as usize];
        let mut brick_data = Vec::new();
        let lists: Vec<u32> = pairs.iter().map(|&(_, q)| q).collect();
        let mut i = 0;
        while i < pairs.len() {
            let brick = (pairs[i].0 >> 9) as usize;
            let header = brick_data.len();
            bricks[brick] = header as u32;
            brick_data.resize(header + MASK_WORDS, 0);
            while i < pairs.len() && (pairs[i].0 >> 9) as usize == brick {
                let cell = (pairs[i].0 & 511) as usize;
                brick_data[header + cell / 32] |= 1 << (cell % 32);
                brick_data.push(i as u32);
                stats.cells += 1;
                let key = pairs[i].0;
                while i < pairs.len() && pairs[i].0 == key {
                    i += 1;
                }
            }
            brick_data.push(i as u32);
            stats.filled_bricks += 1;
        }

        stats.bricks = bricks.len();
        stats.list_entries = lists.len();
        stats.bytes = (std::mem::size_of_val(quads.as_slice())
            + 4 * (bricks.len() + brick_data.len() + lists.len())) as u64;
        stats.build_time = start.elapsed();
        log::info!(
            "quad grid: {} quads, {}/{} bricks filled, {} cells, {} list entries, {:.1} MiB, {:?}",
            stats.quads,
            stats.filled_bricks,
            stats.bricks,
            stats.cells,
            stats.list_entries,
            stats.bytes as f64 / 1048576.0,
            stats.build_time
        );
        if stats.skewed > 0 {
            log::debug!("{} quads split into triangles", stats.skewed);
        }
        Self {
            grid_min,
            dims,
            bricks,
            brick_data,
            lists,
            quads,
            infos,
            stats,
        }
    }

    /// One [`QuadInfo`] per quad of [`Self::quads`].
    pub fn infos(&self) -> &[QuadInfo] {
        &self.infos
    }

    /// Mesh-origin position (blocks) of cell (0, 0, 0).
    pub fn grid_min(&self) -> IVec3 {
        self.grid_min
    }

    /// Size in bricks.
    pub fn dims(&self) -> UVec3 {
        self.dims
    }

    /// Coarse array: per brick (`x + dims.x·(y + dims.y·z)`), an offset into
    /// [`QuadGrid::brick_data`] or [`EMPTY_BRICK`].
    pub fn bricks(&self) -> &[u32] {
        &self.bricks
    }

    /// Mask words and cell start offsets per filled brick (see the module docs).
    pub fn brick_data(&self) -> &[u32] {
        &self.brick_data
    }

    /// Quad indices per cell.
    pub fn lists(&self) -> &[u32] {
        &self.lists
    }

    /// All quads, in the preview's draw order.
    pub fn quads(&self) -> &[Quad] {
        &self.quads
    }

    /// Size and timing.
    pub fn stats(&self) -> GridStats {
        self.stats
    }

    /// The nearest hit along `ray` with `t_min ≤ t ≤ t_max` that `accept(quad, uv)` agrees
    /// to (e.g. an alpha test; it is only asked about hits that would become the nearest).
    /// Ties within [`tie_epsilon`] go to the higher quad index.
    pub fn trace(
        &self,
        ray: &Ray,
        t_min: f32,
        t_max: f32,
        faces: Faces,
        mut accept: impl FnMut(u32, Vec2) -> bool,
    ) -> Option<Hit> {
        if self.quads.is_empty() {
            return None;
        }
        let ro = ray.origin - self.grid_min.as_vec3();
        let d = ray.dir;
        let size = (self.dims * BRICK as u32).as_vec3();

        // Clip to the grid box.
        let (mut t0, mut t1) = (t_min, t_max);
        for k in 0..3 {
            if d[k] == 0.0 {
                if ro[k] < 0.0 || ro[k] > size[k] {
                    return None;
                }
                continue;
            }
            let (a, b) = ((0.0 - ro[k]) / d[k], (size[k] - ro[k]) / d[k]);
            t0 = t0.max(a.min(b));
            t1 = t1.min(a.max(b));
        }
        if t0 > t1 {
            return None;
        }

        let mut best: Option<Hit> = None;
        let mut outer = Dda::new(
            ro,
            d,
            t0,
            BRICK as f32,
            IVec3::ZERO,
            self.dims.as_ivec3() - 1,
        );
        loop {
            let brick_exit = outer.exit().min(t1);
            let index = self.brick_index(outer.cell);
            let entry = self.bricks[index];
            if entry != EMPTY_BRICK {
                let lo = outer.cell * BRICK;
                let mut inner = Dda::new(ro, d, outer.t, 1.0, lo, lo + BRICK - 1);
                loop {
                    let cell_exit = inner.exit().min(brick_exit);
                    let local = inner.cell - lo;
                    let bit = (local.x + BRICK * (local.y + BRICK * local.z)) as usize;
                    let header = entry as usize;
                    let word = self.brick_data[header + bit / 32];
                    if word & (1 << (bit % 32)) != 0 {
                        let rank = self.brick_data[header..header + bit / 32]
                            .iter()
                            .map(|w| w.count_ones())
                            .sum::<u32>()
                            + (word & ((1u32 << (bit % 32)) - 1)).count_ones();
                        let s = header + MASK_WORDS + rank as usize;
                        let (from, to) = (self.brick_data[s], self.brick_data[s + 1]);
                        for &q in &self.lists[from as usize..to as usize] {
                            self.consider(q, ray, t_min, t_max, faces, &mut best, &mut accept);
                        }
                    }
                    if let Some(h) = best
                        && h.t <= cell_exit + tie_epsilon(h.t)
                    {
                        return best;
                    }
                    if cell_exit >= brick_exit || !inner.step() {
                        break;
                    }
                }
            }
            if brick_exit >= t1 || !outer.step() {
                return best;
            }
        }
    }

    /// Tests quad `q` and makes it the best hit if it is nearer (or tied with a lower index)
    /// and accepted.
    #[allow(clippy::too_many_arguments)]
    fn consider(
        &self,
        q: u32,
        ray: &Ray,
        t_min: f32,
        t_max: f32,
        faces: Faces,
        best: &mut Option<Hit>,
        accept: &mut impl FnMut(u32, Vec2) -> bool,
    ) {
        let quad = &self.quads[q as usize];
        let Some((t, ab, front)) = quad.intersect(ray.origin, ray.dir, faces) else {
            return;
        };
        if t < t_min || t > t_max || !beats(t, q, best.as_ref()) {
            return;
        }
        let uv = quad.uv(ab);
        if accept(q, uv) {
            *best = Some(Hit {
                quad: q,
                t,
                ab,
                uv,
                front,
            });
        }
    }

    fn brick_index(&self, b: IVec3) -> usize {
        (b.x as u32 + self.dims.x * (b.y as u32 + self.dims.y * b.z as u32)) as usize
    }

    /// Reference result: tests every quad (slow; for tests).
    pub fn trace_brute_force(
        &self,
        ray: &Ray,
        t_min: f32,
        t_max: f32,
        faces: Faces,
        mut accept: impl FnMut(u32, Vec2) -> bool,
    ) -> Option<Hit> {
        let mut best = None;
        for q in 0..self.quads.len() as u32 {
            self.consider(q, ray, t_min, t_max, faces, &mut best, &mut accept);
        }
        best
    }
}

/// Whether a hit at `t` on quad `q` replaces `best`.
fn beats(t: f32, q: u32, best: Option<&Hit>) -> bool {
    match best {
        None => true,
        Some(b) => {
            let eps = tie_epsilon(b.t);
            t < b.t - eps || (t <= b.t + eps && q > b.quad)
        }
    }
}

/// Cells (inclusive, mesh-origin coordinates) a quad with bounding box `(min, max)` is
/// listed in. Along an axis where the quad is flat, a quad on a cell border goes to both
/// cells; along other axes the box is half-open (a face spanning 0..1 is only in cell 0), so a
/// unit face touches one or two cells, not eighteen. A ray exactly along a free edge (no
/// neighbouring face) may therefore miss it.
fn cell_range((min, max): (Vec3, Vec3)) -> (IVec3, IVec3) {
    let mut a = IVec3::ZERO;
    let mut b = IVec3::ZERO;
    for k in 0..3 {
        if max[k] - min[k] < CELL_SLACK {
            a[k] = (min[k] - CELL_SLACK).floor() as i32;
            b[k] = (max[k] + CELL_SLACK).floor() as i32;
        } else {
            a[k] = (min[k] + CELL_SLACK).floor() as i32;
            b[k] = (max[k] - CELL_SLACK).ceil() as i32 - 1;
        }
    }
    (a, b)
}

/// `brick × 512 + cell within brick` for grid cell `c`.
fn cell_key(c: IVec3, dims: UVec3) -> u64 {
    let b = (c / BRICK).as_uvec3();
    let l = (c % BRICK).as_uvec3();
    let brick = u64::from(b.x + dims.x * (b.y + dims.y * b.z));
    brick << 9 | u64::from(l.x + 8 * (l.y + 8 * l.z))
}

/// Amanatides–Woo grid walk over cells of `size` between `lo` and `hi` (inclusive).
struct Dda {
    cell: IVec3,
    step: IVec3,
    t_next: Vec3,
    t_delta: Vec3,
    /// Distance at which the ray entered `cell`.
    t: f32,
    lo: IVec3,
    hi: IVec3,
}

impl Dda {
    /// Starts at distance `t`; `ro` is in grid coordinates, `lo`/`hi` in units of `size`.
    fn new(ro: Vec3, d: Vec3, t: f32, size: f32, lo: IVec3, hi: IVec3) -> Self {
        let cell = ((ro + d * t) / size).floor().as_ivec3().clamp(lo, hi);
        let mut step = IVec3::ZERO;
        let mut t_next = Vec3::INFINITY;
        let mut t_delta = Vec3::INFINITY;
        for k in 0..3 {
            if d[k] > 0.0 {
                step[k] = 1;
                t_next[k] = ((cell[k] + 1) as f32 * size - ro[k]) / d[k];
            } else if d[k] < 0.0 {
                step[k] = -1;
                t_next[k] = (cell[k] as f32 * size - ro[k]) / d[k];
            } else {
                continue;
            }
            t_delta[k] = size / d[k].abs();
        }
        Self {
            cell,
            step,
            t_next,
            t_delta,
            t,
            lo,
            hi,
        }
    }

    fn exit(&self) -> f32 {
        self.t_next.min_element()
    }

    /// Moves to the next cell; false when it leaves `lo..=hi`.
    fn step(&mut self) -> bool {
        let k = if self.t_next.x <= self.t_next.y && self.t_next.x <= self.t_next.z {
            0
        } else if self.t_next.y <= self.t_next.z {
            1
        } else {
            2
        };
        self.cell[k] += self.step[k];
        self.t = self.t_next[k];
        self.t_next[k] += self.t_delta[k];
        self.cell[k] >= self.lo[k] && self.cell[k] <= self.hi[k]
    }
}

#[cfg(test)]
mod tests;
