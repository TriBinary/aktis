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
use aktis_render::pool::RangeAlloc;
use bytemuck::Zeroable;
use glam::{IVec2, IVec3, UVec2, UVec3, Vec2, Vec3};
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

/// Width (blocks) of the ring of chunk columns round the meshed chunks in a [`QuadGrid`]:
/// quads that spill over the outer chunks' edges are listed there.
pub const RING: i32 = 16;

/// One chunk column's ranges in the pools: (start, length) of its quads, its brick data
/// and its lists.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct ChunkSlots {
    quads: (u32, u32),
    brick_data: (u32, u32),
    lists: (u32, u32),
}

/// Where every chunk column's geometry is in a [`QuadGrid`]'s pools (M22, section-level
/// engine geometry): the coarse array, the allocators and the quad infos, without the
/// pools themselves. The engine keeps it after the upload to patch the pools when a live
/// reload changes chunks ([`GridLayout::update`]).
///
/// The grid covers whole chunk columns (the meshed ones plus a ring of [`RING`]), from
/// the lowest to the highest cell any quad or the selection touches. A chunk column owns
/// its 2 × 2 columns of bricks; they list the quads of the chunk and of the 8 round it
/// that reach into it. Each chunk's quads (opaque, cutout, then translucent, sections in
/// mesh order), brick data and lists are one range of their pool; offsets inside them are
/// absolute, so the traversal is the same as for one packed grid.
#[derive(Debug, Clone, Default)]
pub struct GridLayout {
    /// The mesh origin the quads are relative to.
    origin: IVec3,
    /// World chunk coordinates of the first chunk column.
    chunk_min: IVec2,
    /// Chunk columns along x and z.
    chunks: UVec2,
    /// Mesh-origin position (blocks) of cell (0, 0, 0).
    grid_min: IVec3,
    /// Size in bricks.
    dims: UVec3,
    /// Per chunk column (`x + chunks.x · z`).
    slots: Vec<ChunkSlots>,
    quad_alloc: RangeAlloc,
    brick_alloc: RangeAlloc,
    list_alloc: RangeAlloc,
    bricks: Vec<u32>,
    /// One per quad slot (default in free slots).
    infos: Vec<QuadInfo>,
}

/// GPU writes that bring the pools up to a changed mesh ([`GridLayout::update`]).
#[derive(Debug, Clone, Default)]
pub struct GridPatch {
    /// Pool sizes after the update (quads, brick-data words, list words); a pool's buffer
    /// grows to its size first, keeping its contents.
    pub capacity: [u32; 3],
    /// (first quad, quads) to write.
    pub quads: Vec<(u32, Vec<Quad>)>,
    /// (first word, words) of brick data to write.
    pub brick_data: Vec<(u32, Vec<u32>)>,
    /// (first word, words) of lists to write.
    pub lists: Vec<(u32, Vec<u32>)>,
}

/// Why a [`GridLayout::update`] can't patch the grid; the caller rebuilds it whole.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UpdateError {
    /// A changed chunk is outside the grid's chunk columns.
    #[error("chunk {0} is outside the grid")]
    Outside(IVec2),
    /// New quads reach above or below the grid's cells.
    #[error("quads reach past the grid's height")]
    Height,
    /// A pool would outgrow the device's storage-buffer limit.
    #[error("{what} would need {needed} bytes, the device allows {available}")]
    TooLarge {
        /// The pool.
        what: &'static str,
        /// Bytes it would need.
        needed: u64,
        /// The device's limit.
        available: u64,
    },
    /// There is no uploaded world to update.
    #[error("no world uploaded")]
    NoWorld,
}

/// A chunk column's quads, built from its sections.
struct ChunkQuads {
    quads: Vec<Quad>,
    infos: Vec<QuadInfo>,
    skewed: usize,
    degenerate: usize,
}

/// The quads of `sections` (one chunk column), opaque first, then cutout, then
/// translucent, sections in mesh order; positions relative to `origin`.
fn chunk_quads(sections: &[aktis_render::mesh::SectionMesh], origin: IVec3) -> ChunkQuads {
    let mut out = ChunkQuads {
        quads: Vec::new(),
        infos: Vec::new(),
        skewed: 0,
        degenerate: 0,
    };
    let passes: [fn(&aktis_render::mesh::SectionMesh) -> &MeshData; 3] =
        [|s| &s.opaque, |s| &s.cutout, |s| &s.translucent];
    for (pass_index, pass) in passes.into_iter().enumerate() {
        for section in sections {
            let offset = (section.key * 16 - origin).as_vec3();
            let data = pass(section);
            for (k, v) in data.vertices.as_chunks::<4>().0.iter().enumerate() {
                let info = |q: &Quad| {
                    let o = data.origins.get(k);
                    let block = o.map_or(IVec3::ZERO, |o| o.block_pos(section.key) - origin);
                    let clamp = |x: i32| x.clamp(i16::MIN.into(), i16::MAX.into()) as i16;
                    QuadInfo {
                        block: [clamp(block.x), clamp(block.y), clamp(block.z)],
                        state: o.map_or(0, |o| o.state),
                        layer: v[0].layer,
                        level: v[0].emission(),
                        pass: pass_index as u8,
                        area: crate::lights::area(q),
                    }
                };
                match Quad::from_vertices(v, offset, pass_index as u32) {
                    Some((q, false)) => {
                        out.infos.push(info(&q));
                        out.quads.push(q);
                    }
                    Some((_, true)) => {
                        out.skewed += 1;
                        for t in Quad::triangles_from_vertices(v, offset, pass_index as u32) {
                            match t {
                                Some(t) => {
                                    out.infos.push(info(&t));
                                    out.quads.push(t);
                                }
                                None => out.degenerate += 1,
                            }
                        }
                    }
                    None => out.degenerate += 1,
                }
            }
        }
    }
    out
}

/// Chunk columns [`QuadGrid::build`] works on at once: enough to keep every thread busy,
/// few enough that their temporaries stay small next to the pools.
const BUILD_BATCH: usize = 256;

/// Makes room in `v` for `more` items. When it must grow, it reserves for the rest of the
/// build too, at the rate so far (`done` of `total` chunk columns, 5 % over), so a pool is
/// reallocated about once instead of doubling.
fn reserve_for<T>(v: &mut Vec<T>, more: usize, done: usize, total: usize) {
    if v.capacity() - v.len() >= more {
        return;
    }
    let after = (v.len() + more) as f64;
    let rest = after / done.max(1) as f64 * total.saturating_sub(done) as f64 * 1.05;
    v.reserve_exact(more + rest as usize);
}

/// A chunk column's bricks before its ranges are known: brick data with list offsets
/// relative to its own lists, and where each filled brick's header is.
#[derive(Default)]
struct ChunkBricks {
    data: Vec<u32>,
    lists: Vec<u32>,
    /// (brick index in the coarse array, header offset in `data`).
    headers: Vec<(usize, u32)>,
    cells: usize,
}

impl GridLayout {
    /// Chunk-column index of world chunk `c`, if it is in the grid.
    fn chunk_index(&self, c: IVec2) -> Option<usize> {
        let l = c - self.chunk_min;
        (l.x >= 0 && l.y >= 0 && (l.x as u32) < self.chunks.x && (l.y as u32) < self.chunks.y)
            .then(|| (l.x as u32 + self.chunks.x * l.y as u32) as usize)
    }

    /// World chunk of chunk-column index `i`.
    fn chunk_at(&self, i: usize) -> IVec2 {
        let i = i as u32;
        self.chunk_min + IVec2::new((i % self.chunks.x) as i32, (i / self.chunks.x) as i32)
    }

    /// The bricks of chunk column `c` (world chunk) from `quads`: (first quad index, quads)
    /// of the chunks round it (itself included).
    fn chunk_bricks(&self, c: IVec2, quads: &[(u32, &[Quad])]) -> ChunkBricks {
        let l = c - self.chunk_min;
        // The chunk's cells in grid coordinates.
        let lo = IVec3::new(l.x * 16, 0, l.y * 16);
        let hi = IVec3::new(lo.x + 15, self.dims.y as i32 * BRICK - 1, lo.z + 15);
        let height = self.dims.y as i32;
        let mut pairs: Vec<(u64, u32)> = Vec::new();
        for &(base, list) in quads {
            for (k, q) in list.iter().enumerate() {
                let (a, b) = cell_range(q.bounds());
                let a = (a - self.grid_min).max(lo);
                let b = (b - self.grid_min).min(hi);
                if a.cmpgt(b).any() {
                    continue;
                }
                for z in a.z..=b.z {
                    for y in a.y..=b.y {
                        for x in a.x..=b.x {
                            let cell = IVec3::new(x, y, z) - lo;
                            let (bk, cl) = (cell / BRICK, cell % BRICK);
                            let brick = (bk.x + 2 * (bk.y + height * bk.z)) as u64;
                            let key = brick << 9 | (cl.x + 8 * (cl.y + 8 * cl.z)) as u64;
                            pairs.push((key, base + k as u32));
                        }
                    }
                }
            }
        }
        pairs.sort_unstable();
        let mut out = ChunkBricks {
            lists: pairs.iter().map(|&(_, q)| q).collect(),
            ..ChunkBricks::default()
        };
        let mut i = 0;
        while i < pairs.len() {
            let local = (pairs[i].0 >> 9) as i32;
            let (bx, by, bz) = (local % 2, (local / 2) % height, local / (2 * height));
            let b = IVec3::new(lo.x / BRICK + bx, by, lo.z / BRICK + bz).as_uvec3();
            let brick = (b.x + self.dims.x * (b.y + self.dims.y * b.z)) as usize;
            let header = out.data.len();
            out.headers.push((brick, header as u32));
            out.data.resize(header + MASK_WORDS, 0);
            while i < pairs.len() && (pairs[i].0 >> 9) as i32 == local {
                let cell = (pairs[i].0 & 511) as usize;
                out.data[header + cell / 32] |= 1 << (cell % 32);
                out.data.push(i as u32);
                out.cells += 1;
                let key = pairs[i].0;
                while i < pairs.len() && pairs[i].0 == key {
                    i += 1;
                }
            }
            out.data.push(i as u32);
        }
        out
    }

    /// Puts chunk column `index`'s bricks at `brick_start` and lists at `list_start`:
    /// list offsets made absolute, the coarse array pointed at its headers.
    fn settle(&mut self, b: &mut ChunkBricks, brick_start: u32, list_start: u32) {
        let mut h = 0;
        while h < b.headers.len() {
            let (brick, header) = b.headers[h];
            self.bricks[brick] = brick_start + header;
            let next = b
                .headers
                .get(h + 1)
                .map_or(b.data.len(), |&(_, n)| n as usize);
            for w in &mut b.data[header as usize + MASK_WORDS..next] {
                *w += list_start;
            }
            h += 1;
        }
    }

    /// Points chunk column `c`'s bricks at nothing.
    fn clear_bricks(&mut self, c: IVec2) {
        let l = c - self.chunk_min;
        for bz in 0..2 {
            for by in 0..self.dims.y {
                for bx in 0..2 {
                    let b = UVec3::new(l.x as u32 * 2 + bx, by, l.y as u32 * 2 + bz);
                    self.bricks[(b.x + self.dims.x * (b.y + self.dims.y * b.z)) as usize] =
                        EMPTY_BRICK;
                }
            }
        }
    }

    /// One [`QuadInfo`] per quad slot (default in free slots).
    pub fn infos(&self) -> &[QuadInfo] {
        &self.infos
    }

    /// Quad slots in the pool (the quad buffer's length in quads).
    pub fn quad_capacity(&self) -> u32 {
        self.quad_alloc.capacity() as u32
    }

    /// Quads stored.
    pub fn quad_count(&self) -> u32 {
        self.quad_alloc.used() as u32
    }

    /// Mesh-origin position (blocks) of cell (0, 0, 0).
    pub fn grid_min(&self) -> IVec3 {
        self.grid_min
    }

    /// Size in bricks.
    pub fn dims(&self) -> UVec3 {
        self.dims
    }

    /// Coarse array: per brick (`x + dims.x·(y + dims.y·z)`), an offset into the brick
    /// data or [`EMPTY_BRICK`].
    pub fn bricks(&self) -> &[u32] {
        &self.bricks
    }

    /// Bytes of the pools at their sizes and of the coarse array.
    pub fn bytes(&self) -> u64 {
        self.quad_alloc.capacity() * std::mem::size_of::<Quad>() as u64
            + 4 * (self.bricks.len() as u64
                + self.brick_alloc.capacity()
                + self.list_alloc.capacity())
    }

    /// Moves the grid to chunk columns `lo` .. `lo + n` (a moved selection, M22 task 1),
    /// keeping its height: the chunks in both keep their ranges and bricks, those left
    /// outside give theirs back, and new ones start empty.
    fn move_box(&mut self, lo: IVec2, n: UVec2) {
        let old = std::mem::take(&mut self.slots);
        let old_bricks = std::mem::take(&mut self.bricks);
        let (old_min, old_n, old_dims) = (self.chunk_min, self.chunks, self.dims);
        self.chunk_min = lo;
        self.chunks = n;
        self.dims = UVec3::new(n.x * 2, old_dims.y, n.y * 2);
        self.grid_min.x = lo.x * 16 - self.origin.x;
        self.grid_min.z = lo.y * 16 - self.origin.z;
        self.slots = vec![ChunkSlots::default(); (n.x * n.y) as usize];
        self.bricks = vec![EMPTY_BRICK; self.dims.element_product() as usize];
        let (mut kept, mut freed) = (0, 0);
        for (i, s) in old.into_iter().enumerate() {
            let i = i as u32;
            let c = old_min + IVec2::new((i % old_n.x) as i32, (i / old_n.x) as i32);
            let Some(j) = self.chunk_index(c) else {
                self.quad_alloc
                    .free(u64::from(s.quads.0), u64::from(s.quads.1));
                let (from, len) = (s.quads.0 as usize, s.quads.1 as usize);
                self.infos[from..from + len].fill(QuadInfo::default());
                self.brick_alloc
                    .free(u64::from(s.brick_data.0), u64::from(s.brick_data.1));
                self.list_alloc
                    .free(u64::from(s.lists.0), u64::from(s.lists.1));
                freed += 1;
                continue;
            };
            self.slots[j] = s;
            kept += 1;
            // Its 2 × 2 columns of bricks.
            let (a, b) = (c - old_min, c - lo);
            for bz in 0..2 {
                for by in 0..old_dims.y {
                    for bx in 0..2 {
                        let from = UVec3::new(a.x as u32 * 2 + bx, by, a.y as u32 * 2 + bz);
                        let to = UVec3::new(b.x as u32 * 2 + bx, by, b.y as u32 * 2 + bz);
                        let index = |p: UVec3, d: UVec3| (p.x + d.x * (p.y + d.y * p.z)) as usize;
                        self.bricks[index(to, self.dims)] = old_bricks[index(from, old_dims)];
                    }
                }
            }
        }
        log::info!("quad grid: moved to chunk {lo}, {kept} chunk columns kept, {freed} freed");
    }

    /// Re-derives the quads of chunk columns `chunks` from `mesh` (the same mesh with those
    /// chunks re-meshed, [`WorldMesh::replace_chunks`]) and the bricks of every chunk
    /// within one of them; returns what to write to the GPU pools. On an error nothing
    /// changed.
    pub fn update(
        &mut self,
        mesh: &WorldMesh,
        chunks: &std::collections::HashSet<IVec2>,
    ) -> Result<GridPatch, UpdateError> {
        let start = Instant::now();
        let mut changed: Vec<IVec2> = chunks.iter().copied().collect();
        changed.sort_by_key(|c| (c.y, c.x));
        // A moved selection (M22 task 1) moves the box first; changed chunks left outside
        // it must be empty.
        let to_chunk = |p: IVec3| IVec2::new(p.x.div_euclid(16), p.z.div_euclid(16));
        // The box as `QuadGrid::build` sizes it: the meshed chunks and the selection's,
        // plus the ring.
        let moved = mesh.selection.map(|sel| {
            let (lo, hi) = mesh
                .chunks()
                .fold((to_chunk(sel.min), to_chunk(sel.max)), |(a, b), (c, _)| {
                    (a.min(c), b.max(c))
                });
            (lo - 1, (hi - lo + 3).as_uvec2())
        });
        let moved = moved.filter(|&(lo, n)| (lo, n) != (self.chunk_min, self.chunks));
        let inside = |c: IVec2| match moved {
            Some((lo, n)) => {
                let l = c - lo;
                l.x >= 0 && l.y >= 0 && (l.x as u32) < n.x && (l.y as u32) < n.y
            }
            None => self.chunk_index(c).is_some(),
        };
        for &c in &changed {
            if !inside(c) && !mesh.chunk(c).is_empty() {
                return Err(UpdateError::Outside(c));
            }
        }
        changed.retain(|&c| inside(c));
        let new: Vec<ChunkQuads> = changed
            .par_iter()
            .map(|&c| chunk_quads(mesh.chunk(c), self.origin))
            .collect();
        let (y0, y1) = (
            self.grid_min.y,
            self.grid_min.y + self.dims.y as i32 * BRICK - 1,
        );
        let fits = |q: &Quad| {
            let (a, b) = cell_range(q.bounds());
            a.y >= y0 && b.y <= y1
        };
        if !new.iter().all(|n| n.quads.iter().all(fits)) {
            return Err(UpdateError::Height);
        }
        if let Some((lo, n)) = moved {
            self.move_box(lo, n);
        }
        let mut patch = GridPatch::default();
        // New quad ranges.
        for (&c, n) in changed.iter().zip(&new) {
            let i = self.chunk_index(c).expect("checked");
            let (from, len) = self.slots[i].quads;
            self.quad_alloc.free(u64::from(from), u64::from(len));
            self.infos[from as usize..(from + len) as usize].fill(QuadInfo::default());
            let len = n.quads.len() as u32;
            let at = alloc_growing(&mut self.quad_alloc, u64::from(len));
            self.infos
                .resize(self.quad_alloc.capacity() as usize, QuadInfo::default());
            self.infos[at as usize..(at + len) as usize].copy_from_slice(&n.infos);
            self.slots[i].quads = (at, len);
            patch.quads.push((at, n.quads.clone()));
        }
        // Bricks of every chunk within one of a changed one.
        let mut rebrick: Vec<IVec2> = changed
            .iter()
            .flat_map(|&c| {
                (-1..=1).flat_map(move |dz| (-1..=1).map(move |dx| c + IVec2::new(dx, dz)))
            })
            .filter(|&c| self.chunk_index(c).is_some())
            .collect();
        rebrick.sort_by_key(|c| (c.y, c.x));
        rebrick.dedup();
        // Quads of the chunks those bricks list: the new ones, the rest derived again.
        let mut around: std::collections::HashMap<IVec2, Vec<Quad>> = changed
            .iter()
            .zip(new)
            .map(|(&c, n)| (c, n.quads))
            .collect();
        let missing: Vec<IVec2> = {
            let mut m: Vec<IVec2> = rebrick
                .iter()
                .flat_map(|&c| {
                    (-1..=1).flat_map(move |dz| (-1..=1).map(move |dx| c + IVec2::new(dx, dz)))
                })
                .filter(|c| self.chunk_index(*c).is_some() && !around.contains_key(c))
                .collect();
            m.sort_by_key(|c| (c.y, c.x));
            m.dedup();
            m
        };
        let derived: Vec<(IVec2, Vec<Quad>)> = missing
            .par_iter()
            .map(|&c| (c, chunk_quads(mesh.chunk(c), self.origin).quads))
            .collect();
        around.extend(derived);
        let built: Vec<ChunkBricks> = rebrick
            .par_iter()
            .map(|&c| {
                let lists: Vec<(u32, &[Quad])> = (-1..=1)
                    .flat_map(|dz| (-1..=1).map(move |dx| c + IVec2::new(dx, dz)))
                    .filter_map(|n| {
                        let i = self.chunk_index(n)?;
                        Some((self.slots[i].quads.0, around.get(&n)?.as_slice()))
                    })
                    .collect();
                self.chunk_bricks(c, &lists)
            })
            .collect();
        for (&c, mut b) in rebrick.iter().zip(built) {
            let i = self.chunk_index(c).expect("in the grid");
            let s = self.slots[i];
            self.brick_alloc
                .free(u64::from(s.brick_data.0), u64::from(s.brick_data.1));
            self.list_alloc
                .free(u64::from(s.lists.0), u64::from(s.lists.1));
            self.clear_bricks(c);
            let brick_at = alloc_growing(&mut self.brick_alloc, b.data.len() as u64);
            let list_at = alloc_growing(&mut self.list_alloc, b.lists.len() as u64);
            self.settle(&mut b, brick_at, list_at);
            self.slots[i].brick_data = (brick_at, b.data.len() as u32);
            self.slots[i].lists = (list_at, b.lists.len() as u32);
            patch.brick_data.push((brick_at, b.data));
            patch.lists.push((list_at, b.lists));
        }
        patch.capacity = [
            self.quad_alloc.capacity() as u32,
            self.brick_alloc.capacity() as u32,
            self.list_alloc.capacity() as u32,
        ];
        log::info!(
            "quad grid: {} chunks re-derived, bricks of {} rebuilt, {:?}",
            changed.len(),
            rebrick.len(),
            start.elapsed()
        );
        Ok(patch)
    }
}

/// Takes `len` units from `alloc`, growing it by a quarter (or by `len`) when no free
/// range fits.
fn alloc_growing(alloc: &mut RangeAlloc, len: u64) -> u32 {
    if let Some(at) = alloc.alloc(len) {
        return at as u32;
    }
    let cap = alloc.capacity();
    alloc.grow(cap + (cap / 4).max(len));
    alloc.alloc(len).expect("the new tail fits") as u32
}

/// The world's quads sorted into bricks and cells for ray traversal, with the pools on the
/// CPU (see [`GridLayout`] for the layout).
#[derive(Debug, Clone, Default)]
pub struct QuadGrid {
    layout: GridLayout,
    brick_data: Vec<u32>,
    lists: Vec<u32>,
    quads: Vec<Quad>,
    stats: GridStats,
}

impl QuadGrid {
    /// Builds the grid from every quad of `mesh` (in parallel).
    pub fn build(mesh: &WorldMesh) -> Self {
        let start = Instant::now();
        // Hand-made meshes may list sections in any order; chunks need them grouped.
        let sorted_copy;
        let order = aktis_render::mesh::section_order;
        let mesh = if mesh.sections.is_sorted_by_key(|s| order(s.key)) {
            mesh
        } else {
            let mut m = mesh.clone();
            m.sections.sort_by_key(|s| order(s.key));
            sorted_copy = m;
            &sorted_copy
        };
        let mut stats = GridStats::default();
        let origin = mesh.origin;
        // Quads, a batch of chunk columns at a time, appended to the pool in mesh order, so
        // only one batch's temporaries are alive next to it.
        let columns: Vec<(IVec2, &[aktis_render::mesh::SectionMesh])> = mesh.chunks().collect();
        let mesh_quads: usize = mesh
            .sections
            .iter()
            .map(|s| s.opaque.quad_count() + s.cutout.quad_count() + s.translucent.quad_count())
            .sum();
        let mut quads: Vec<Quad> = Vec::with_capacity(mesh_quads + mesh_quads / 64);
        let mut infos: Vec<QuadInfo> = Vec::with_capacity(quads.capacity());
        let mut ranges: Vec<(IVec2, usize)> = Vec::with_capacity(columns.len());
        let mut done = 0;
        for batch in columns.chunks(BUILD_BATCH) {
            let built: Vec<ChunkQuads> = batch
                .par_iter()
                .map(|(_, sections)| chunk_quads(sections, origin))
                .collect();
            done += batch.len();
            let more = built.iter().map(|q| q.quads.len()).sum();
            reserve_for(&mut quads, more, done, columns.len());
            reserve_for(&mut infos, more, done, columns.len());
            for ((c, _), q) in batch.iter().zip(built) {
                stats.skewed += q.skewed;
                stats.degenerate += q.degenerate;
                ranges.push((*c, q.quads.len()));
                quads.extend(q.quads);
                infos.extend(q.infos);
            }
        }
        stats.quads = quads.len();
        if stats.quads == 0 {
            stats.build_time = start.elapsed();
            return Self {
                stats,
                ..Self::default()
            };
        }

        // Chunk columns: the meshed ones and the selection's, plus the ring.
        let to_chunk = |p: IVec3| IVec2::new(p.x.div_euclid(16), p.z.div_euclid(16));
        let (mut cmin, mut cmax) = ranges
            .iter()
            .fold((IVec2::MAX, IVec2::MIN), |(a, b), (c, _)| {
                (a.min(*c), b.max(*c))
            });
        // Cells (mesh coordinates) along y: the quads', and the selection's with a cell of
        // room above and below for blocks a reload adds.
        let (mut y0, mut y1) = quads
            .par_iter()
            .map(|q| cell_range(q.bounds()))
            .map(|(a, b)| (a.y, b.y))
            .reduce(
                || (i32::MAX, i32::MIN),
                |(a, b), (c, d)| (a.min(c), b.max(d)),
            );
        if let Some(sel) = mesh.selection {
            cmin = cmin.min(to_chunk(sel.min));
            cmax = cmax.max(to_chunk(sel.max));
            y0 = y0.min(sel.min.y - origin.y - 1);
            y1 = y1.max(sel.max.y - origin.y + 1);
        }
        let (cmin, cmax) = (cmin - 1, cmax + 1);
        let chunks = (cmax - cmin + 1).as_uvec2();
        let dims = UVec3::new(
            chunks.x * 2,
            ((y1 - y0 + 1) as u32).div_ceil(BRICK as u32),
            chunks.y * 2,
        );
        let mut layout = GridLayout {
            origin,
            chunk_min: cmin,
            chunks,
            grid_min: IVec3::new(cmin.x * 16 - origin.x, y0, cmin.y * 16 - origin.z),
            dims,
            slots: vec![ChunkSlots::default(); (chunks.x * chunks.y) as usize],
            quad_alloc: RangeAlloc::new(stats.quads as u64),
            bricks: vec![EMPTY_BRICK; dims.element_product() as usize],
            ..GridLayout::default()
        };
        // Each chunk's quads are one range, in mesh order.
        for (c, len) in ranges {
            let i = layout.chunk_index(c).expect("inside");
            let at = layout.quad_alloc.alloc(len as u64).expect("sized") as u32;
            layout.slots[i].quads = (at, len as u32);
        }
        layout.infos = infos;

        // Bricks of every chunk column, ring included, a batch at a time like the quads.
        let all: Vec<usize> = (0..layout.slots.len()).collect();
        let mut brick_data: Vec<u32> = Vec::new();
        let mut lists: Vec<u32> = Vec::new();
        let mut done = 0;
        for batch in all.chunks(BUILD_BATCH) {
            let built: Vec<ChunkBricks> = batch
                .par_iter()
                .map(|&i| {
                    let c = layout.chunk_at(i);
                    let lists: Vec<(u32, &[Quad])> = (-1..=1)
                        .flat_map(|dz| (-1..=1).map(move |dx| c + IVec2::new(dx, dz)))
                        .filter_map(|n| layout.chunk_index(n))
                        .map(|n| {
                            let (from, len) = layout.slots[n].quads;
                            (from, &quads[from as usize..(from + len) as usize])
                        })
                        .collect();
                    layout.chunk_bricks(c, &lists)
                })
                .collect();
            done += batch.len();
            let brick_words: usize = built.iter().map(|b| b.data.len()).sum();
            let list_words: usize = built.iter().map(|b| b.lists.len()).sum();
            reserve_for(&mut brick_data, brick_words, done, all.len());
            reserve_for(&mut lists, list_words, done, all.len());
            layout
                .brick_alloc
                .grow((brick_data.len() + brick_words) as u64);
            layout.list_alloc.grow((lists.len() + list_words) as u64);
            for (&i, mut b) in batch.iter().zip(built) {
                let brick_at = layout
                    .brick_alloc
                    .alloc(b.data.len() as u64)
                    .expect("sized") as u32;
                let list_at = layout
                    .list_alloc
                    .alloc(b.lists.len() as u64)
                    .expect("sized") as u32;
                layout.settle(&mut b, brick_at, list_at);
                layout.slots[i].brick_data = (brick_at, b.data.len() as u32);
                layout.slots[i].lists = (list_at, b.lists.len() as u32);
                stats.cells += b.cells;
                stats.filled_bricks += b.headers.len();
                brick_data.extend(b.data);
                lists.extend(b.lists);
            }
        }

        stats.bricks = layout.bricks.len();
        stats.list_entries = lists.len();
        stats.bytes = layout.bytes();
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
            layout,
            brick_data,
            lists,
            quads,
            stats,
        }
    }

    /// The layout: where each chunk's geometry is.
    pub fn layout(&self) -> &GridLayout {
        &self.layout
    }

    /// Keeps the layout and drops the pools (after they are on the GPU).
    pub fn into_layout(self) -> GridLayout {
        self.layout
    }

    /// Applies a [`GridLayout::update`] to the CPU pools too (tests and the CPU
    /// reference traversal).
    pub fn update(
        &mut self,
        mesh: &WorldMesh,
        chunks: &std::collections::HashSet<IVec2>,
    ) -> Result<(), UpdateError> {
        let patch = self.layout.update(mesh, chunks)?;
        let [q, b, l] = patch.capacity.map(|c| c as usize);
        self.quads.resize(q, Quad::zeroed());
        self.brick_data.resize(b, 0);
        self.lists.resize(l, 0);
        for (at, data) in patch.quads {
            self.quads[at as usize..at as usize + data.len()].copy_from_slice(&data);
        }
        for (at, data) in patch.brick_data {
            self.brick_data[at as usize..at as usize + data.len()].copy_from_slice(&data);
        }
        for (at, data) in patch.lists {
            self.lists[at as usize..at as usize + data.len()].copy_from_slice(&data);
        }
        self.stats.quads = self.layout.quad_count() as usize;
        self.stats.list_entries = self.layout.list_alloc.used() as usize;
        self.stats.bytes = self.layout.bytes();
        Ok(())
    }

    /// One [`QuadInfo`] per quad of [`Self::quads`].
    pub fn infos(&self) -> &[QuadInfo] {
        &self.layout.infos
    }

    /// Mesh-origin position (blocks) of cell (0, 0, 0).
    pub fn grid_min(&self) -> IVec3 {
        self.layout.grid_min
    }

    /// Size in bricks.
    pub fn dims(&self) -> UVec3 {
        self.layout.dims
    }

    /// Coarse array: per brick (`x + dims.x·(y + dims.y·z)`), an offset into
    /// [`QuadGrid::brick_data`] or [`EMPTY_BRICK`].
    pub fn bricks(&self) -> &[u32] {
        &self.layout.bricks
    }

    /// Mask words and cell start offsets per filled brick (see the module docs).
    pub fn brick_data(&self) -> &[u32] {
        &self.brick_data
    }

    /// Quad indices per cell.
    pub fn lists(&self) -> &[u32] {
        &self.lists
    }

    /// All quad slots: each chunk's quads in the preview's draw order (free slots after a
    /// [`Self::update`] hold unlisted zeroes).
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
        let ro = ray.origin - self.layout.grid_min.as_vec3();
        let d = ray.dir;
        let size = (self.layout.dims * BRICK as u32).as_vec3();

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
            self.layout.dims.as_ivec3() - 1,
        );
        loop {
            let brick_exit = outer.exit().min(t1);
            let index = self.brick_index(outer.cell);
            let entry = self.layout.bricks[index];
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
        (b.x as u32 + self.layout.dims.x * (b.y as u32 + self.layout.dims.y * b.z as u32)) as usize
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
