//! Far columns as boxes for the preview (M8 task 6, ADR 0019).
//!
//! Each column becomes a top face at its surface plus side walls down to each lower
//! neighbour; neighbours that aren't far terrain (the detail area, missing chunks, outside
//! the far radius) count as [`WALL_BOTTOM`], so the terrain never shows a gap. Water columns
//! get an opaque top at their floor and a translucent surface at the game's source height
//! (8/9 of the top block, as the detail area draws water: [`SURFACE_FLAG`]), with translucent
//! sides down to their floor wherever the neighbouring far terrain is lower, missing or past
//! the far radius (not towards the detail area, whose water continues it). Tops with the
//! same height and colour are merged along x within a chunk row.
//!
//! Vertices are grouped in tiles of one region (32 × 32 chunks, 512 blocks), so positions fit
//! in 16 bits and the preview draws one instance per tile instead of one per chunk.

use aktis_world::BlockId;
use aktis_world::lod::{Column, FarChunk, FarTerrain, Gap, MAX_GAPS, column_gaps, side};
use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Vec3};

use super::{LinearRgb, LodPalette};

/// Chunks per tile side (a region).
pub const TILE_CHUNKS: i32 = 32;
/// Blocks per tile side.
pub const TILE_BLOCKS: i32 = TILE_CHUNKS * 16;
/// Added to a vertex's world y so it fits in `u16`.
pub const Y_BIAS: i32 = 2048;
/// Where walls facing something that isn't far terrain end (the 1.18+ world bottom).
pub const WALL_BOTTOM: i32 = -64;
/// Opacity of far water surfaces.
pub const WATER_ALPHA: u8 = 190;
/// Set in a vertex's direction (`pos[3]`) when it lies on a water surface: the preview draws
/// it 114/1024 block below its y, at the game's source-water height (8/9) as the detail mesh
/// stores it (1/1024 steps), so far water and the detail area's are one plane.
pub const SURFACE_FLAG: u16 = 8;

/// One far-terrain vertex (12 bytes).
///
/// | Field | Format | Meaning |
/// |---|---|---|
/// | `pos` | `Uint16x4` | x, z: blocks from the tile's corner (0–512); y: world y + [`Y_BIAS`]; w: face direction (0 down, 1 up, 2 north, 3 south, 4 west, 5 east, as `aktis_assets::Direction`), plus [`SURFACE_FLAG`] on water-surface vertices |
/// | `color` | `Unorm8x4` | sRGB colour; alpha [`WATER_ALPHA`] on water surfaces, else 255 |
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Pod, Zeroable)]
pub struct FarVertex {
    /// x, y + [`Y_BIAS`], z, direction.
    pub pos: [u16; 4],
    /// sRGB colour and alpha.
    pub color: [u8; 4],
}

/// The far geometry of one region, in two passes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FarTile {
    /// Region coordinates (chunk ÷ 32).
    pub region: (i32, i32),
    /// Opaque quads (tops and walls), four vertices each.
    pub opaque: Vec<FarVertex>,
    /// Translucent water surfaces.
    pub water: Vec<FarVertex>,
    /// The block state of each opaque quad (for shader packs' `dhMaterialId`, M8 task 8).
    pub opaque_states: Vec<BlockId>,
    /// The block state of each water quad.
    pub water_states: Vec<BlockId>,
}

impl FarTile {
    /// The tile's corner relative to `origin` (what the preview adds to vertex positions,
    /// with y = −origin.y − [`Y_BIAS`]).
    pub fn offset(&self, origin: IVec3) -> Vec3 {
        IVec3::new(
            self.region.0 * TILE_BLOCKS - origin.x,
            -origin.y - Y_BIAS,
            self.region.1 * TILE_BLOCKS - origin.z,
        )
        .as_vec3()
    }
}

/// Far terrain meshed for the preview.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FarMesh {
    /// Tiles with geometry, sorted by region.
    pub tiles: Vec<FarTile>,
    /// Which chunks of the far square hold far terrain (the preview's water plane stays out
    /// of them when it is only outside the loaded terrain, M13 task 2).
    pub chunks: ChunkMask,
}

/// One byte per chunk of a square of chunks: 1 where far terrain is loaded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChunkMask {
    /// Chunk x, z of the square's corner.
    pub corner: (i32, i32),
    /// Chunks per side (0 = no far terrain).
    pub side: u32,
    /// `side × side` bytes, row by row (z), 1 = loaded.
    pub bytes: Vec<u8>,
}

impl ChunkMask {
    /// Whether chunk `(cx, cz)` holds far terrain.
    pub fn contains(&self, cx: i32, cz: i32) -> bool {
        let (i, j) = (cx - self.corner.0, cz - self.corner.1);
        let n = self.side as i32;
        (0..n).contains(&i) && (0..n).contains(&j) && self.bytes[(j * n + i) as usize] != 0
    }
}

impl FarMesh {
    /// Quads in all tiles and passes.
    pub fn quad_count(&self) -> usize {
        self.tiles
            .iter()
            .map(|t| (t.opaque.len() + t.water.len()) / 4)
            .sum()
    }

    /// Heap bytes of the vertex lists (their capacity).
    pub fn heap_bytes(&self) -> u64 {
        let v = std::mem::size_of::<FarVertex>();
        self.tiles
            .iter()
            .map(|t| {
                (t.opaque.capacity() + t.water.capacity()) * v
                    + (t.opaque_states.capacity() + t.water_states.capacity()) * 2
            })
            .sum::<usize>() as u64
            + (self.tiles.capacity() * std::mem::size_of::<FarTile>()) as u64
            + self.chunks.bytes.capacity() as u64
    }
}

/// The surface a column shows from above: its floor under water (the water is drawn on its
/// own), else its top, with that block's state. `None` for an empty column.
pub fn surface(c: &Column, palette: &LodPalette) -> Option<(i32, u16)> {
    if c.is_empty() {
        None
    } else if c.is_wet() && palette.is_water(c.state) {
        Some((i32::from(c.floor), c.floor_state))
    } else {
        Some((i32::from(c.top), c.state))
    }
}

/// One solid span of a far column (M22 task 4, ADR 0052): a box from the bottom of block
/// `bottom` to the top of block `top`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    /// Lowest block ([`WALL_BOTTOM`] for the lowest span, unless a gap reaches the bottom).
    pub bottom: i32,
    /// Highest block.
    pub top: i32,
    /// The block at `top` (its top face and walls take its colour).
    pub state: BlockId,
    /// The block at `bottom` when a gap lies under the span (its underside), else `None`.
    pub under: Option<BlockId>,
}

/// A column's spans from the top down (at most [`MAX_GAPS`] + 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spans {
    list: [Span; MAX_GAPS + 1],
    len: u8,
}

impl Spans {
    /// The spans, from the top down.
    pub fn as_slice(&self) -> &[Span] {
        &self.list[..usize::from(self.len)]
    }
}

/// The spans of a column with `gaps` (its gaps from the top down): the first from its
/// surface ([`surface`]) down to its first gap, one more under each gap that has ground, the
/// last down to [`WALL_BOTTOM`]. `None` for an empty column.
pub fn spans(c: &Column, gaps: &[Gap], palette: &LodPalette) -> Option<Spans> {
    let (top, state) = surface(c, palette)?;
    let blank = Span {
        bottom: WALL_BOTTOM,
        top,
        state,
        under: None,
    };
    let mut out = Spans {
        list: [blank; MAX_GAPS + 1],
        len: 1,
    };
    for g in gaps.iter().take(MAX_GAPS) {
        let i = usize::from(out.len) - 1;
        // A gap above the surface can't be (gaps lie under the ground); skip bad data.
        if i32::from(g.hi) >= out.list[i].top {
            continue;
        }
        out.list[i].bottom = i32::from(g.hi) + 1;
        out.list[i].under = Some(g.roof);
        if !g.has_ground() {
            break;
        }
        out.list[i + 1] = Span {
            bottom: WALL_BOTTOM,
            top: i32::from(g.lo) - 1,
            state: g.ground,
            under: None,
        };
        out.len += 1;
    }
    Some(out)
}

/// The parts of `[lo, hi)` not covered by `cover` (sorted, disjoint `[lo, hi)` runs).
fn uncovered(lo: i32, hi: i32, cover: &[(i32, i32)]) -> Vec<(i32, i32)> {
    let mut out = Vec::new();
    let mut at = lo;
    for &(a, b) in cover {
        if b <= at {
            continue;
        }
        if a >= hi {
            break;
        }
        if a > at {
            out.push((at, a));
        }
        at = at.max(b);
    }
    if at < hi {
        out.push((at, hi));
    }
    out
}

/// What every one of `neighbours` covers (`None` = not far terrain: nothing), as sorted
/// `[lo, hi)` runs of block faces.
fn covered(neighbours: &[Option<Spans>]) -> Vec<(i32, i32)> {
    let mut cover: Option<Vec<(i32, i32)>> = None;
    for n in neighbours {
        let Some(n) = n else {
            return Vec::new();
        };
        let mut runs: Vec<(i32, i32)> =
            n.as_slice().iter().map(|s| (s.bottom, s.top + 1)).collect();
        runs.reverse();
        cover = Some(match cover {
            None => runs,
            Some(c) => {
                let mut out = Vec::new();
                let (mut i, mut j) = (0, 0);
                while i < c.len() && j < runs.len() {
                    let (lo, hi) = (c[i].0.max(runs[j].0), c[i].1.min(runs[j].1));
                    if lo < hi {
                        out.push((lo, hi));
                    }
                    if c[i].1 < runs[j].1 {
                        i += 1;
                    } else {
                        j += 1;
                    }
                }
                out
            }
        });
    }
    cover.unwrap_or_default()
}

/// Meshes every far chunk of `far` with `palette`'s colours.
pub fn mesh_far(far: &FarTerrain, palette: &LodPalette) -> FarMesh {
    let mut tiles: std::collections::BTreeMap<(i32, i32), FarTile> = Default::default();
    // The column at a world position and its gaps, if it's far terrain.
    let column_at = |bx: i32, bz: i32| -> Option<(Column, &[Gap])> {
        let (chunk, cols) = far.get(bx.div_euclid(16), bz.div_euclid(16))?;
        let n = side(chunk.level);
        let step = 16 / n as i32;
        let (i, j) = (
            (bx.rem_euclid(16) / step) as usize,
            (bz.rem_euclid(16) / step) as usize,
        );
        Some((cols[j * n + i], far.column_gaps(chunk, j * n + i)))
    };
    // Whether a world column lies in the detail area (its water continues far water).
    let area = *far.area();
    let in_detail = |bx: i32, bz: i32| far.in_detail(bx.div_euclid(16), bz.div_euclid(16));
    // The opaque surface's height (y of its face, a block top), and the visible top (the
    // water's surface on water columns); `None` for empty columns or no far terrain.
    let heights_at = |bx: i32, bz: i32| -> Option<(i32, i32)> {
        let (c, _) = column_at(bx, bz)?;
        let (y, _) = surface(&c, palette)?;
        Some((y + 1, i32::from(c.top) + 1))
    };
    let spans_at = |bx: i32, bz: i32| -> Option<Spans> {
        let (c, gaps) = column_at(bx, bz)?;
        spans(&c, gaps, palette)
    };
    for chunk in far.chunks() {
        let region = (
            chunk.cx.div_euclid(TILE_CHUNKS),
            chunk.cz.div_euclid(TILE_CHUNKS),
        );
        let tile = tiles.entry(region).or_insert_with(|| FarTile {
            region,
            ..Default::default()
        });
        mesh_chunk(
            chunk,
            far.columns(chunk),
            far.gaps(chunk),
            palette,
            &Around {
                heights: &heights_at,
                spans: &spans_at,
                in_detail: &in_detail,
            },
            tile,
        );
    }
    let mut tiles: Vec<FarTile> = tiles.into_values().collect();
    for t in &mut tiles {
        t.opaque.shrink_to_fit();
        t.water.shrink_to_fit();
        t.opaque_states.shrink_to_fit();
        t.water_states.shrink_to_fit();
    }
    let r = area.far_radius.max(0);
    let side = if !far.chunks().is_empty() {
        (2 * r + 1) as u32
    } else {
        0
    };
    let mut chunks = ChunkMask {
        corner: (area.center.0 - r, area.center.1 - r),
        side,
        bytes: vec![0; (side * side) as usize],
    };
    for chunk in far.chunks() {
        let (i, j) = (chunk.cx - chunks.corner.0, chunk.cz - chunks.corner.1);
        if (0..side as i32).contains(&i) && (0..side as i32).contains(&j) {
            chunks.bytes[(j * side as i32 + i) as usize] = 1;
        }
    }
    FarMesh { tiles, chunks }
}

/// Lookups round a chunk: neighbours' heights (opaque surface top, visible top) and spans,
/// and whether a block column lies in the detail area.
struct Around<'a> {
    heights: &'a dyn Fn(i32, i32) -> Option<(i32, i32)>,
    spans: &'a dyn Fn(i32, i32) -> Option<Spans>,
    in_detail: &'a dyn Fn(i32, i32) -> bool,
}

fn mesh_chunk(
    chunk: &FarChunk,
    cols: &[Column],
    gaps: &[Gap],
    palette: &LodPalette,
    around: &Around<'_>,
    tile: &mut FarTile,
) {
    let n = side(chunk.level);
    let s = 16 / n as i32;
    // Chunk corner in tile-local blocks.
    let (ox, oz) = (
        chunk.cx.rem_euclid(TILE_CHUNKS) * 16,
        chunk.cz.rem_euclid(TILE_CHUNKS) * 16,
    );
    let (wx, wz) = (chunk.cx * 16, chunk.cz * 16);
    for j in 0..n {
        // Tops: runs of equal height and colour along x.
        let mut i = 0;
        while i < n {
            let c = cols[j * n + i];
            let Some((y, state)) = surface(&c, palette) else {
                i += 1;
                continue;
            };
            let color = palette.color_in(state, c.biome);
            let mut end = i + 1;
            while end < n && {
                let e = &cols[j * n + end];
                surface(e, palette) == Some((y, state)) && palette.color_in(state, e.biome) == color
            } {
                end += 1;
            }
            let (x0, x1) = (ox + i as i32 * s, ox + end as i32 * s);
            let (z0, z1) = (oz + j as i32 * s, oz + (j as i32 + 1) * s);
            push_top(&mut tile.opaque, x0, x1, z0, z1, y + 1, color, 255);
            tile.opaque_states.push(state);
            i = end;
        }
        // Water surfaces: runs of equal top.
        let mut i = 0;
        while i < n {
            let c = cols[j * n + i];
            let wet = |c: &Column| !c.is_empty() && c.is_wet() && palette.is_water(c.state);
            if !wet(&c) {
                i += 1;
                continue;
            }
            let water = palette.color_in(c.state, c.biome);
            let mut end = i + 1;
            while end < n && {
                let e = &cols[j * n + end];
                wet(e) && e.top == c.top && palette.color_in(e.state, e.biome) == water
            } {
                end += 1;
            }
            let (x0, x1) = (ox + i as i32 * s, ox + end as i32 * s);
            let (z0, z1) = (oz + j as i32 * s, oz + (j as i32 + 1) * s);
            let top = i32::from(c.top) + 1;
            let start = tile.water.len();
            push_top(&mut tile.water, x0, x1, z0, z1, top, water, WATER_ALPHA);
            for v in &mut tile.water[start..] {
                v.pos[3] |= SURFACE_FLAG;
            }
            tile.water_states.push(c.state);
            i = end;
        }
        // Walls: each span's faces that the neighbours along an edge don't all cover; the
        // undersides and lower tops of spans cut by gaps (M22 task 4); water sides down to
        // the floor where the neighbour's visible top is lower.
        for i in 0..n {
            let c = cols[j * n + i];
            let Some(col_spans) = spans(&c, column_gaps(gaps, j * n + i), palette) else {
                continue;
            };
            let h = col_spans.as_slice()[0].top + 1;
            let wet = c.is_wet() && palette.is_water(c.state);
            let water_top = i32::from(c.top) + 1;
            let (bx0, bz0) = (wx + i as i32 * s, wz + j as i32 * s);
            let (x0, z0) = (ox + i as i32 * s, oz + j as i32 * s);
            let (x1, z1) = (x0 + s, z0 + s);
            for (k, span) in col_spans.as_slice().iter().enumerate() {
                if k > 0 {
                    let color = palette.color_in(span.state, c.biome);
                    push_top(&mut tile.opaque, x0, x1, z0, z1, span.top + 1, color, 255);
                    tile.opaque_states.push(span.state);
                }
                if let Some(under) = span.under {
                    let color = palette.color_in(under, c.biome);
                    push_bottom(&mut tile.opaque, x0, x1, z0, z1, span.bottom, color);
                    tile.opaque_states.push(under);
                }
            }
            // (direction, the neighbour blocks along the edge)
            let edges: [(u16, Vec<(i32, i32)>); 4] = [
                (2, (0..s).map(|k| (bx0 + k, bz0 - 1)).collect()),
                (3, (0..s).map(|k| (bx0 + k, bz0 + s)).collect()),
                (4, (0..s).map(|k| (bx0 - 1, bz0 + k)).collect()),
                (5, (0..s).map(|k| (bx0 + s, bz0 + k)).collect()),
            ];
            for (dir, blocks) in edges {
                let near: Vec<Option<Spans>> =
                    blocks.iter().map(|&(x, z)| (around.spans)(x, z)).collect();
                let cover = covered(&near);
                for span in col_spans.as_slice() {
                    let color = palette.color_in(span.state, c.biome);
                    for (lo, hi) in uncovered(span.bottom, span.top + 1, &cover) {
                        push_wall(&mut tile.opaque, dir, (x0, x1, z0, z1), lo, hi, color, 255);
                        tile.opaque_states.push(span.state);
                    }
                }
                if wet && !blocks.iter().any(|&(x, z)| (around.in_detail)(x, z)) {
                    let neighbours: Vec<Option<(i32, i32)>> = blocks
                        .iter()
                        .map(|&(x, z)| (around.heights)(x, z))
                        .collect();
                    // Down to the lowest visible neighbour top, not below this floor.
                    let low_top = neighbours
                        .iter()
                        .map(|n| n.map_or(h, |(_, t)| t))
                        .min()
                        .unwrap_or(h)
                        .max(h);
                    if low_top < water_top {
                        let water = palette.color_in(c.state, c.biome);
                        let start = tile.water.len();
                        push_wall(
                            &mut tile.water,
                            dir,
                            (x0, x1, z0, z1),
                            low_top,
                            water_top,
                            water,
                            WATER_ALPHA,
                        );
                        // The side's top edge follows the lowered surface.
                        let top_y = (water_top + Y_BIAS) as u16;
                        for v in &mut tile.water[start..] {
                            if v.pos[1] == top_y {
                                v.pos[3] |= SURFACE_FLAG;
                            }
                        }
                        tile.water_states.push(c.state);
                    }
                }
            }
        }
    }
}

fn srgb8(c: LinearRgb) -> [u8; 3] {
    c.map(|v| {
        let v = v.clamp(0.0, 1.0);
        let e = if v <= 0.003_130_8 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        };
        (e * 255.0).round() as u8
    })
}

fn vertex(x: i32, y: i32, z: i32, dir: u16, rgb: [u8; 3], alpha: u8) -> FarVertex {
    FarVertex {
        pos: [x as u16, (y + Y_BIAS).clamp(0, 65535) as u16, z as u16, dir],
        color: [rgb[0], rgb[1], rgb[2], alpha],
    }
}

/// Appends a quad with corners `p` (any order around the rectangle), wound counter-clockwise
/// seen from `normal`'s side.
fn push_quad(
    out: &mut Vec<FarVertex>,
    mut p: [[i32; 3]; 4],
    normal: Vec3,
    dir: u16,
    rgb: [u8; 3],
    alpha: u8,
) {
    let v = |q: [i32; 3]| Vec3::new(q[0] as f32, q[1] as f32, q[2] as f32);
    if (v(p[1]) - v(p[0])).cross(v(p[2]) - v(p[0])).dot(normal) < 0.0 {
        p.reverse();
    }
    out.extend(p.map(|q| vertex(q[0], q[1], q[2], dir, rgb, alpha)));
}

#[allow(clippy::too_many_arguments)]
fn push_top(
    out: &mut Vec<FarVertex>,
    x0: i32,
    x1: i32,
    z0: i32,
    z1: i32,
    y: i32,
    c: LinearRgb,
    alpha: u8,
) {
    push_quad(
        out,
        [[x0, y, z0], [x0, y, z1], [x1, y, z1], [x1, y, z0]],
        Vec3::Y,
        1,
        srgb8(c),
        alpha,
    );
}

/// An underside (facing down) at `y`.
fn push_bottom(out: &mut Vec<FarVertex>, x0: i32, x1: i32, z0: i32, z1: i32, y: i32, c: LinearRgb) {
    push_quad(
        out,
        [[x0, y, z0], [x0, y, z1], [x1, y, z1], [x1, y, z0]],
        Vec3::NEG_Y,
        0,
        srgb8(c),
        255,
    );
}

fn push_wall(
    out: &mut Vec<FarVertex>,
    dir: u16,
    (x0, x1, z0, z1): (i32, i32, i32, i32),
    lo: i32,
    hi: i32,
    c: LinearRgb,
    alpha: u8,
) {
    let (corners, normal) = match dir {
        2 => (
            [[x0, hi, z0], [x0, lo, z0], [x1, lo, z0], [x1, hi, z0]],
            Vec3::NEG_Z,
        ),
        3 => (
            [[x0, hi, z1], [x0, lo, z1], [x1, lo, z1], [x1, hi, z1]],
            Vec3::Z,
        ),
        4 => (
            [[x0, hi, z0], [x0, lo, z0], [x0, lo, z1], [x0, hi, z1]],
            Vec3::NEG_X,
        ),
        _ => (
            [[x1, hi, z0], [x1, lo, z0], [x1, lo, z1], [x1, hi, z1]],
            Vec3::X,
        ),
    };
    push_quad(out, corners, normal, dir, srgb8(c), alpha);
}

#[cfg(test)]
mod tests {
    use super::*;
    use aktis_world::AIR;
    use aktis_world::lod::FarArea;

    const STONE: u16 = 1;
    const WATER: u16 = 2;
    const SAND: u16 = 3;

    fn palette() -> LodPalette {
        LodPalette::from_colors(
            vec![[0.0; 3], [0.5; 3], [0.0, 0.0, 1.0], [1.0, 1.0, 0.0]],
            vec![false, false, true, false],
        )
    }

    fn dry(top: i16, state: u16) -> Column {
        Column {
            top,
            state,
            floor: top,
            floor_state: AIR,
            biome: aktis_world::PLAINS,
        }
    }

    fn area() -> FarArea {
        FarArea {
            center: (0, 0),
            detail_radius: -1,
            far_radius: 40,
        }
    }

    fn normal(dir: u16) -> Vec3 {
        [
            Vec3::NEG_Y,
            Vec3::Y,
            Vec3::NEG_Z,
            Vec3::Z,
            Vec3::NEG_X,
            Vec3::X,
        ][dir as usize]
    }

    /// Every quad is wound counter-clockwise seen from its direction.
    fn check_winding(v: &[FarVertex]) {
        for q in v.chunks(4) {
            let p = |i: usize| {
                Vec3::new(
                    f32::from(q[i].pos[0]),
                    f32::from(q[i].pos[1]),
                    f32::from(q[i].pos[2]),
                )
            };
            let n = (p(1) - p(0)).cross(p(2) - p(0));
            assert!(n.normalize().dot(normal(q[0].pos[3] & 7)) > 0.99, "{q:?}");
        }
    }

    /// (direction, y range) of every quad.
    fn quads(v: &[FarVertex]) -> Vec<(u16, u16, u16)> {
        v.chunks(4)
            .map(|q| {
                let ys = q.iter().map(|v| v.pos[1]);
                (
                    q[0].pos[3] & 7,
                    ys.clone().min().unwrap(),
                    ys.max().unwrap(),
                )
            })
            .collect()
    }

    #[test]
    fn a_flat_chunk_is_one_top_per_row_and_walls_round_it() {
        let far = FarTerrain::from_chunks(area(), [(0, 0, 0, vec![dry(63, STONE); 256])]);
        let mesh = mesh_far(&far, &palette());
        assert_eq!(mesh.tiles.len(), 1);
        let t = &mesh.tiles[0];
        check_winding(&t.opaque);
        let q = quads(&t.opaque);
        let tops: Vec<_> = q.iter().filter(|q| q.0 == 1).collect();
        assert_eq!(tops.len(), 16, "one merged top per row");
        assert!(tops.iter().all(|q| q.1 == (64 + Y_BIAS) as u16));
        let walls: Vec<_> = q.iter().filter(|q| q.0 != 1).collect();
        assert_eq!(walls.len(), 64, "16 per side, nothing around");
        assert!(
            walls
                .iter()
                .all(|q| (q.1, q.2) == ((WALL_BOTTOM + Y_BIAS) as u16, (64 + Y_BIAS) as u16))
        );
        assert!(t.water.is_empty());
        assert_eq!(mesh.quad_count(), 80);
        assert_eq!(t.opaque_states, vec![STONE; 80], "a state per quad");
        // A top spans the whole row: x 0..16.
        let row: Vec<u16> = t.opaque[..4].iter().map(|v| v.pos[0]).collect();
        assert_eq!((row.iter().min(), row.iter().max()), (Some(&0), Some(&16)));
    }

    #[test]
    fn spans_show_undersides_lower_tops_and_the_walls_a_gap_opens() {
        // Chunk (0, 0): every column open from y 65 down to 60 (an overhang over sand);
        // chunk (1, 0) at +x: solid columns of the same height.
        let gaps: Vec<Gap> = (0..256u16)
            .map(|column| Gap {
                column,
                hi: 65,
                lo: 60,
                roof: STONE,
                ground: SAND,
            })
            .collect();
        let far = FarTerrain::from_chunks_with_gaps(
            area(),
            [
                (0, 0, 0, vec![dry(70, STONE); 256], gaps),
                (1, 0, 0, vec![dry(70, STONE); 256], Vec::new()),
            ],
        );
        let p = palette();
        let (c, cols) = far.get(0, 0).unwrap();
        let s = spans(&cols[0], far.column_gaps(c, 0), &p).unwrap();
        assert_eq!(
            s.as_slice(),
            [
                Span {
                    bottom: 66,
                    top: 70,
                    state: STONE,
                    under: Some(STONE)
                },
                Span {
                    bottom: WALL_BOTTOM,
                    top: 59,
                    state: SAND,
                    under: None
                }
            ]
        );
        let mesh = mesh_far(&far, &p);
        let t = &mesh.tiles[0];
        check_winding(&t.opaque);
        let q = quads(&t.opaque);
        let b = |y: i32| (y + Y_BIAS) as u16;
        let n = |f: &dyn Fn(&(u16, u16, u16)) -> bool| q.iter().filter(|q| f(q)).count();
        assert_eq!(n(&|q| q.0 == 0), 256, "an underside per column at 66");
        assert!(q.iter().filter(|q| q.0 == 0).all(|q| q.1 == b(66)));
        assert_eq!(
            n(&|q| q.0 == 1 && q.1 == b(60)),
            256,
            "a sand top per column"
        );
        // The solid chunk's west side shows only the gap's height: 16 walls 60..66.
        assert_eq!(n(&|q| q.0 == 4 && (q.1, q.2) == (b(60), b(66))), 16);
        // The open chunk's east side is covered (only the solid chunk's outer east shows);
        // its other sides show both spans.
        assert_eq!(n(&|q| q.0 == 5), 16);
        assert_eq!(
            n(&|q| q.0 == 5 && (q.1, q.2) == (b(WALL_BOTTOM), b(71))),
            16
        );
        assert_eq!(n(&|q| q.0 == 2 && (q.1, q.2) == (b(66), b(71))), 16);
        assert_eq!(
            n(&|q| q.0 == 2 && (q.1, q.2) == (b(WALL_BOTTOM), b(60))),
            16
        );
        assert_eq!(
            n(&|q| q.0 == 2 && (q.1, q.2) == (b(WALL_BOTTOM), b(71))),
            16
        );
        assert_eq!(t.opaque_states.len(), q.len());
    }

    #[test]
    fn walls_go_down_to_the_lowest_neighbour_only() {
        // A high chunk (top 70) next to a low one (top 60) at +x, both level 0.
        let far = FarTerrain::from_chunks(
            area(),
            [
                (0, 0, 0, vec![dry(70, STONE); 256]),
                (1, 0, 0, vec![dry(60, SAND); 256]),
            ],
        );
        let mesh = mesh_far(&far, &palette());
        let q = quads(&mesh.tiles[0].opaque);
        let b = |y: i32| (y + Y_BIAS) as u16;
        // The shared edge: 16 walls on the high chunk (east, 61..71), none on the low one.
        let east: Vec<_> = q.iter().filter(|q| q.0 == 5 && q.2 == b(71)).collect();
        assert_eq!(east.len(), 16);
        assert!(east.iter().all(|q| q.1 == b(61)));
        let west_low: Vec<_> = q.iter().filter(|q| q.0 == 4 && q.2 == b(61)).collect();
        assert!(
            west_low.iter().all(|q| q.1 == b(WALL_BOTTOM)),
            "only the outer edge"
        );
        assert_eq!(
            west_low.len(),
            0,
            "the low chunk's west side faces the high chunk"
        );
    }

    #[test]
    fn coarse_cells_take_the_lowest_fine_neighbour() {
        // Level-1 chunk at (1, 0) (cells of 2 blocks) next to a level-0 chunk whose column
        // x = 15, z = 1 dips to 50; the coarse cell spanning z 0–1 walls down to 51.
        let mut fine = vec![dry(64, STONE); 256];
        fine[16 + 15] = dry(50, STONE);
        let far = FarTerrain::from_chunks(
            FarArea {
                center: (-16, 0),
                detail_radius: 0,
                far_radius: 40,
            },
            [(0, 0, 0, fine), (1, 0, 1, vec![dry(64, STONE); 64])],
        );
        assert_eq!(far.get(1, 0).unwrap().0.level, 1);
        let mesh = mesh_far(&far, &palette());
        let west: Vec<_> = quads(&mesh.tiles[0].opaque)
            .into_iter()
            .filter(|q| q.0 == 4 && q.2 == (65 + Y_BIAS) as u16 && q.1 == (51 + Y_BIAS) as u16)
            .collect();
        assert_eq!(west.len(), 1, "one coarse wall down to the dip");
        check_winding(&mesh.tiles[0].opaque);
    }

    #[test]
    fn water_has_an_opaque_floor_and_a_translucent_surface() {
        let wet = Column {
            top: 62,
            state: WATER,
            floor: 50,
            floor_state: SAND,
            biome: aktis_world::PLAINS,
        };
        let mut cols = vec![wet; 256];
        cols[255] = Column::EMPTY;
        let far = FarTerrain::from_chunks(area(), [(0, 0, 0, cols)]);
        let mesh = mesh_far(&far, &palette());
        let t = &mesh.tiles[0];
        check_winding(&t.water);
        let water = quads(&t.water);
        let surfaces: Vec<_> = water.iter().filter(|q| q.0 == 1).collect();
        assert_eq!(surfaces.len(), 16);
        assert!(surfaces.iter().all(|q| q.1 == (63 + Y_BIAS) as u16));
        // Sides round the chunk (no far terrain around it) and next to the empty column,
        // from the floor's top (51) to the water's (63).
        let sides: Vec<_> = water.iter().filter(|q| q.0 != 1).collect();
        assert_eq!(
            sides.len(),
            4 * 16 - 2 + 2,
            "the empty corner column has none"
        );
        assert!(
            sides
                .iter()
                .all(|q| (q.1, q.2) == ((51 + Y_BIAS) as u16, (63 + Y_BIAS) as u16))
        );
        assert!(t.water.iter().all(|v| v.color == [0, 0, 255, WATER_ALPHA]));
        // Surface vertices and the sides' top edges carry the surface flag; the sides'
        // bottoms don't.
        assert!(
            t.water
                .iter()
                .all(|v| ((v.pos[3] & SURFACE_FLAG) != 0) == (v.pos[1] == (63 + Y_BIAS) as u16)),
            "{:?}",
            t.water
                .iter()
                .find(|v| ((v.pos[3] & SURFACE_FLAG) != 0) != (v.pos[1] == (63 + Y_BIAS) as u16))
        );
        let floor_tops: Vec<_> = quads(&t.opaque).into_iter().filter(|q| q.0 == 1).collect();
        assert_eq!(
            floor_tops.len(),
            16,
            "the empty column ends the last row's run"
        );
        assert!(floor_tops.iter().all(|q| q.1 == (51 + Y_BIAS) as u16));
        assert_eq!(t.opaque[0].color, [255, 255, 0, 255], "sand floor");
    }

    #[test]
    fn tiles_are_regions() {
        let far = FarTerrain::from_chunks(
            area(),
            [
                (31, 0, 0, vec![dry(63, STONE); 256]),
                (32, 0, 1, vec![dry(63, STONE); 64]),
                (-1, -1, 0, vec![dry(63, STONE); 256]),
            ],
        );
        let mesh = mesh_far(&far, &palette());
        let regions: Vec<_> = mesh.tiles.iter().map(|t| t.region).collect();
        assert_eq!(regions, [(-1, -1), (0, 0), (1, 0)]);
        // Chunk 31 sits at the far end of its tile; chunk -1, -1 at the end of region -1.
        assert!(mesh.tiles[1].opaque.iter().any(|v| v.pos[0] == 512));
        assert!(mesh.tiles[0].opaque.iter().all(|v| v.pos[0] >= 496));
        assert_eq!(
            mesh.tiles[0].offset(IVec3::new(10, 64, 20)),
            Vec3::new(-512.0 - 10.0, -64.0 - Y_BIAS as f32, -512.0 - 20.0)
        );
        assert!(mesh.heap_bytes() > 0);
    }
}
