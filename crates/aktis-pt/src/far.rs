//! Far terrain for the path tracer (M8 task 7, ADR 0019): the far columns as a heightfield
//! of boxes, walked after the quad grid.
//!
//! [`FarField`] packs everything into one `u32` buffer (one storage binding, so the shader
//! stays within wgpu's default of 8 storage buffers per stage):
//!
//! ```text
//! [0, groups)                    max top per 8 × 8 chunks (+ BIAS; 0 = nothing)
//! [chunk_offset, + 2·chunks)     per chunk: first column (u32::MAX = none), level | max top << 16
//! [column_offset, + 4·columns)   per column: surface top | water top << 16 (+ BIAS; water 0 = dry),
//!                                sRGB colour of the surface block (rgba8),
//!                                sRGB water tint of the column's biome (rgb, M10),
//!                                its gaps: first gap record | count << 30 (0 = none; M22
//!                                task 4)
//! [light_offset, + columns)      per column: light block + 1 of its top face (0 = none; M22
//!                                task 6), written by the engine when it builds its lights
//! [light_offset + columns, …)    gap records, 3 each: underside y | top y of the span under
//!                                it << 16 (+ BIAS; 0 = no span under it), the underside's
//!                                sRGB colour, the lower span's sRGB colour
//! ```
//!
//! A column's gaps (M22 task 4, ADR 0052) cut its box into spans ([`aktis_render::lod::spans`],
//! the boxes the preview draws): a ray in a cell can hit a span's side, its top from above
//! or its underside from below.
//!
//! [`FarField::lights`] keeps what the engine needs to make the far columns lights
//! ([`FarLightSource`]): each column's surface state and top, and the chunk table.
//!
//! Heights are block tops (a column's box spans [`WALL_BOTTOM`] up to its surface, the same
//! boxes the preview draws), stored + [`BIAS`]. Water lies at the detail mesh's source height,
//! 114/1024 below its block top. [`FarField::trace`] is the CPU reference of `trace_far` in
//! `trace.wgsl`: a walk over groups, chunks and cells that skips whatever lies below the ray
//! (the max mips); keep the two in step.

use aktis_render::lod::{LodPalette, WALL_BOTTOM, spans, surface};
use aktis_world::BlockId;
use aktis_world::lod::{FarTerrain, side};
use glam::{IVec3, Vec3};

/// Added to stored heights (so they're positive in 16 bits; 0 means "none").
pub const BIAS: i32 = 2048;
/// Chunks per group side.
pub const GROUP: i32 = 8;
/// Slack (blocks) on height comparisons: the walk can start exactly at the highest top (the
/// clip to `max_y`), where rounding must not skip it.
pub const HEIGHT_EPS: f32 = 1e-3;
/// How far a water surface lies below its block top (the detail mesh's 8/9, rounded to
/// 1/1024 block as it stores it).
pub const WATER_DROP: f32 = 114.0 / 1024.0;
/// Words per column in the packed buffer.
pub const COLUMN_WORDS: u32 = 4;
/// Words per gap record.
pub const GAP_WORDS: u32 = 3;
/// Gap records start below this word (the column word keeps the count in its top 2 bits).
const GAP_INDEX_LIMIT: u32 = 1 << 30;

/// The far terrain packed for the path tracer, positions relative to a mesh origin.
#[derive(Debug, Clone, PartialEq)]
pub struct FarField {
    /// Mesh-relative block x, z of the chunk grid's corner.
    pub corner: [f32; 2],
    /// Added to a stored height to get a mesh-relative y (−BIAS − origin.y).
    pub height_offset: f32,
    /// Mesh-relative y of the highest top (rays above it miss everything).
    pub max_y: f32,
    /// Chunk grid size (x, z).
    pub chunks: [u32; 2],
    /// Group grid size (x, z).
    pub groups: [u32; 2],
    /// Where the chunk table and the columns start in `data`.
    pub chunk_offset: u32,
    /// See `chunk_offset`.
    pub column_offset: u32,
    /// Where the columns' light words start in `data` (M22 task 6).
    pub light_offset: u32,
    /// sRGB rgba8 texel of the water's texture (the palette's water colour ÷ the water tint;
    /// alpha = [`aktis_render::lod::WATER_ALPHA`]).
    pub water_texel: u32,
    /// The packed buffer.
    pub data: Vec<u32>,
    /// The columns' surfaces, for far lights (M22 task 6; not uploaded).
    pub lights: FarLightSource,
}

/// The far columns as possible lights (M22 task 6): kept on the CPU so the engine can make
/// the glowing ones lights whenever its materials change. About 4 bytes per column.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FarLightSource {
    /// Mesh-relative block x, z of the chunk grid's corner.
    pub corner: [i32; 2],
    /// Added to a stored top to get a mesh-relative y.
    pub height_offset: i32,
    /// Per chunk with columns: (grid x, grid z, level, first column).
    pub chunks: Vec<(u32, u32, u8, u32)>,
    /// Per column: the surface block's state (the floor under water).
    pub states: Vec<BlockId>,
    /// Per column: the surface top, stored as in the packed buffer (0 = empty).
    pub tops: Vec<u16>,
    /// Per state: light level 0–15 ([`LodPalette::light`]).
    pub levels: Vec<u8>,
}

/// One far column whose top face glows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FarEmitter {
    /// Column index (into the light words).
    pub column: u32,
    /// Mesh-relative corner of the top face (lowest x and z; y = the top).
    pub corner: IVec3,
    /// Side of the face in blocks (2ⁿ at level n).
    pub size: u32,
    /// Sampling power: size² × emission.
    pub power: f32,
}

impl FarLightSource {
    /// The columns whose top face glows: `emission(state, level)` gives a state's emission
    /// (0 = none; `level` from [`Self::levels`]).
    pub fn emitters(&self, mut emission: impl FnMut(BlockId, u8) -> f32) -> Vec<FarEmitter> {
        let mut table: Vec<Option<f32>> = vec![None; self.levels.len().max(1)];
        let mut e_of = |state: BlockId| -> f32 {
            let level = self.levels.get(usize::from(state)).copied().unwrap_or(0);
            match table.get_mut(usize::from(state)) {
                Some(slot) => *slot.get_or_insert_with(|| emission(state, level)),
                None => emission(state, level),
            }
        };
        let mut out = Vec::new();
        for &(gx, gz, level, start) in &self.chunks {
            let n = side(level) as u32;
            let size = 16 / n;
            for j in 0..n {
                for i in 0..n {
                    let column = start + j * n + i;
                    let top = self.tops[column as usize];
                    if top == 0 {
                        continue;
                    }
                    let e = e_of(self.states[column as usize]);
                    if !(e > 0.0 && e.is_finite()) {
                        continue;
                    }
                    out.push(FarEmitter {
                        column,
                        corner: IVec3::new(
                            self.corner[0] + (gx * 16 + i * size) as i32,
                            i32::from(top) + self.height_offset,
                            self.corner[1] + (gz * 16 + j * size) as i32,
                        ),
                        size,
                        power: (size * size) as f32 * e,
                    });
                }
            }
        }
        out
    }

    /// The columns' light words ([`FarField::light_offset`] on): `blocks` gives (column,
    /// light block index); every other column gets 0.
    pub fn light_words(&self, blocks: impl IntoIterator<Item = (u32, u32)>) -> Vec<u32> {
        let mut words = vec![0u32; self.tops.len()];
        for (column, block) in blocks {
            if let Some(w) = words.get_mut(column as usize) {
                *w = block + 1;
            }
        }
        words
    }

    /// Bytes kept.
    pub fn bytes(&self) -> u64 {
        (self.chunks.len() * 16 + self.states.len() * 2 + self.tops.len() * 2 + self.levels.len())
            as u64
    }
}

/// A far hit: the face of a column box or a water surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FarHit {
    /// Distance along the ray.
    pub t: f32,
    /// Face direction (0 down, 1 up, 2 north, 3 south, 4 west, 5 east;
    /// `aktis_assets::Direction`).
    pub dir: u8,
    /// The cell's mesh-relative x range.
    pub x: [f32; 2],
    /// The cell's mesh-relative z range.
    pub z: [f32; 2],
    /// The face's y range (top faces: both the same).
    pub y: [f32; 2],
    /// sRGB rgba8 colour (the water texel for water).
    pub color: u32,
    /// A water surface.
    pub water: bool,
    /// Hit from the front (always, except a water surface from below).
    pub front: bool,
}

fn srgb8(c: [f32; 3]) -> [u8; 3] {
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

fn rgba(c: [u8; 3], a: u8) -> u32 {
    u32::from_le_bytes([c[0], c[1], c[2], a])
}

impl FarField {
    /// Packs `far` with `palette`'s colours in each column's biome, positions relative to
    /// `origin` (the quad grid's mesh origin). `water_tint` is the plains water tint (sRGB),
    /// which the palette's plain water colour carries; each column's water takes its
    /// biome's tint ([`LodPalette::water_tint`]).
    pub fn build(
        far: &FarTerrain,
        palette: &LodPalette,
        origin: IVec3,
        water_tint: [u8; 3],
    ) -> Self {
        let area = far.area();
        let r = area.far_radius.max(0);
        let (cx0, cz0) = (area.center.0 - r, area.center.1 - r);
        let side_chunks = (2 * r + 1) as u32;
        let groups = side_chunks.div_ceil(GROUP as u32);
        let chunk_offset = groups * groups;
        let column_offset = chunk_offset + 2 * side_chunks * side_chunks;
        let mut data = vec![0u32; column_offset as usize];
        for i in 0..side_chunks * side_chunks {
            data[(chunk_offset + 2 * i) as usize] = u32::MAX;
        }
        let mut max_top = i32::MIN;
        let mut water_texel = rgba([255, 255, 255], aktis_render::lod::WATER_ALPHA);
        let tint_lin = water_tint.map(aktis_render::lod::srgb_to_linear);
        let mut water_found = false;
        let mut gap_records: Vec<u32> = Vec::new();
        let mut lights = FarLightSource {
            corner: [cx0 * 16 - origin.x, cz0 * 16 - origin.z],
            height_offset: -BIAS - origin.y,
            levels: (0..palette.len())
                .map(|id| palette.light(id as BlockId))
                .collect(),
            ..FarLightSource::default()
        };
        for chunk in far.chunks() {
            let (gx, gz) = (chunk.cx - cx0, chunk.cz - cz0);
            if gx < 0 || gz < 0 || gx >= side_chunks as i32 || gz >= side_chunks as i32 {
                continue;
            }
            let start = (data.len() as u32 - column_offset) / COLUMN_WORDS;
            let mut chunk_max = i32::MIN;
            let chunk_gaps = far.gaps(chunk);
            for (ci, c) in far.columns(chunk).iter().enumerate() {
                let mut gap_word = 0u32;
                if let Some(col_spans) =
                    spans(c, aktis_world::lod::column_gaps(chunk_gaps, ci), palette)
                {
                    let list = col_spans.as_slice();
                    let first = gap_records.len() as u32 / GAP_WORDS;
                    let mut count = 0u32;
                    for (k, span) in list.iter().enumerate() {
                        let Some(under) = span.under else {
                            continue;
                        };
                        let below = list.get(k + 1);
                        let below_top =
                            below.map_or(0, |b| (b.top + 1 + BIAS).clamp(1, 65535) as u32);
                        gap_records
                            .push((span.bottom + BIAS).clamp(1, 65535) as u32 | (below_top << 16));
                        gap_records.push(rgba(srgb8(palette.color_in(under, c.biome)), 255));
                        gap_records.push(
                            below.map_or(0, |b| {
                                rgba(srgb8(palette.color_in(b.state, c.biome)), 255)
                            }),
                        );
                        count += 1;
                    }
                    if count > 0 {
                        // Relative for now; made absolute once the records' place is known.
                        gap_word = first | (count << 30);
                    }
                }
                let (top, water, color) = match surface(c, palette) {
                    None => {
                        lights.states.push(0);
                        (0u32, 0u32, 0u32)
                    }
                    Some((y, state)) => {
                        lights.states.push(state);
                        let s = y + 1;
                        let wet = c.is_wet() && palette.is_water(c.state);
                        let w = i32::from(c.top) + 1;
                        chunk_max = chunk_max.max(if wet { w } else { s });
                        if wet && !water_found {
                            water_found = true;
                            let pc = palette.color(c.state);
                            let tex = [0, 1, 2].map(|k| (pc[k] / tint_lin[k].max(1e-4)).min(1.0));
                            water_texel = rgba(srgb8(tex), aktis_render::lod::WATER_ALPHA);
                        }
                        (
                            (s + BIAS).clamp(1, 65535) as u32,
                            if wet {
                                (w + BIAS).clamp(1, 65535) as u32
                            } else {
                                0
                            },
                            rgba(srgb8(palette.color_in(state, c.biome)), 255),
                        )
                    }
                };
                data.push(top | (water << 16));
                data.push(color);
                data.push(rgba(palette.water_tint(c.biome), 0));
                data.push(gap_word);
                lights.tops.push(top as u16);
            }
            let i = (gz as u32 * side_chunks + gx as u32) as usize;
            if chunk_max == i32::MIN {
                continue;
            }
            lights
                .chunks
                .push((gx as u32, gz as u32, chunk.level, start));
            data[chunk_offset as usize + 2 * i] = start;
            data[chunk_offset as usize + 2 * i + 1] =
                u32::from(chunk.level) | (((chunk_max + BIAS).clamp(1, 65535) as u32) << 16);
            let g = ((gz / GROUP) as u32 * groups + (gx / GROUP) as u32) as usize;
            data[g] = data[g].max((chunk_max + BIAS).clamp(1, 65535) as u32);
            max_top = max_top.max(chunk_max);
        }
        let light_offset = data.len() as u32;
        data.resize(data.len() + lights.tops.len(), 0);
        // The gap records after the light words; the column words point at them.
        let gap_offset = data.len() as u32 / GAP_WORDS + 1;
        let gap_base = gap_offset * GAP_WORDS;
        data.resize(gap_base as usize, 0);
        let fits = gap_offset + (gap_records.len() as u32) / GAP_WORDS <= GAP_INDEX_LIMIT;
        if !fits {
            log::warn!("far terrain: too many gaps for the path tracer; drawn without them");
        }
        let columns = lights.tops.len() as u32;
        for k in 0..columns {
            let w = &mut data[(column_offset + COLUMN_WORDS * k + 3) as usize];
            if *w != 0 {
                *w = if fits {
                    ((*w & !(3 << 30)) + gap_offset) | (*w & (3 << 30))
                } else {
                    0
                };
            }
        }
        if fits {
            data.extend_from_slice(&gap_records);
        }
        data.shrink_to_fit();
        let height_offset = (-BIAS - origin.y) as f32;
        Self {
            corner: [(cx0 * 16 - origin.x) as f32, (cz0 * 16 - origin.z) as f32],
            height_offset,
            max_y: if max_top == i32::MIN {
                f32::MIN
            } else {
                (max_top - origin.y) as f32
            },
            chunks: [side_chunks; 2],
            groups: [groups; 2],
            chunk_offset,
            column_offset,
            light_offset,
            water_texel,
            data,
            lights,
        }
    }

    /// Bytes of the packed buffer.
    pub fn bytes(&self) -> u64 {
        (self.data.len() * 4) as u64
    }

    /// Whether there's anything to hit.
    pub fn is_empty(&self) -> bool {
        self.max_y == f32::MIN
    }

    fn bottom(&self) -> f32 {
        (WALL_BOTTOM + BIAS) as f32 + self.height_offset
    }

    fn height(&self, stored: u32) -> f32 {
        stored as f32 + self.height_offset
    }

    /// A column's spans from the top down (M22 task 4), mesh-relative: the first from the
    /// surface `top` with the column's `color`, one more under each gap that has ground.
    fn spans(&self, index: u32, top: f32, color: u32) -> ([CellSpan; 4], usize) {
        let word = self.data[(self.column_offset + COLUMN_WORDS * index + 3) as usize];
        let mut out = [CellSpan {
            bottom: self.bottom(),
            top,
            color,
            under: None,
        }; 4];
        let mut n = 1;
        let first = word & (GAP_INDEX_LIMIT - 1);
        for g in 0..word >> 30 {
            let r = ((first + g) * GAP_WORDS) as usize;
            let ys = self.data[r];
            out[n - 1].bottom = self.height(ys & 0xffff);
            out[n - 1].under = Some(self.data[r + 1]);
            if ys >> 16 == 0 || n == 4 {
                break;
            }
            out[n] = CellSpan {
                bottom: self.bottom(),
                top: self.height(ys >> 16),
                color: self.data[r + 2],
                under: None,
            };
            n += 1;
        }
        (out, n)
    }

    /// (surface top, water surface or `None`, colour) of a column, mesh-relative; `None` for
    /// an empty column.
    fn column(&self, index: u32) -> Option<(f32, Option<f32>, u32)> {
        let i = (self.column_offset + COLUMN_WORDS * index) as usize;
        let packed = self.data[i];
        let top = packed & 0xffff;
        if top == 0 {
            return None;
        }
        let water = packed >> 16;
        Some((
            self.height(top),
            (water != 0).then(|| self.height(water) - WATER_DROP),
            self.data[i + 1],
        ))
    }

    /// The nearest far hit with `t_min ≤ t ≤ t_max` (`both`: water surfaces count from below
    /// too). `ro` is mesh-relative.
    pub fn trace(&self, ro: Vec3, d: Vec3, t_min: f32, t_max: f32, both: bool) -> Option<FarHit> {
        if self.is_empty() {
            return None;
        }
        let p = ro - Vec3::new(self.corner[0], 0.0, self.corner[1]);
        let size = [self.chunks[0] as f32 * 16.0, self.chunks[1] as f32 * 16.0];
        let (mut t0, mut t1) = (t_min, t_max);
        // Which side the walk entered through: 0 = x, 2 = z, None = from inside or above.
        let mut axis: Option<usize> = None;
        for (k, s) in [(0usize, size[0]), (2, size[1])] {
            if d[k] == 0.0 {
                if p[k] < 0.0 || p[k] > s {
                    return None;
                }
                continue;
            }
            let a = (0.0 - p[k]) / d[k];
            let b = (s - p[k]) / d[k];
            let enter = a.min(b);
            if enter > t0 {
                t0 = enter;
                axis = Some(k);
            }
            t1 = t1.min(a.max(b));
        }
        // Nothing above the highest top.
        if d.y > 0.0 {
            t1 = t1.min((self.max_y - p.y) / d.y);
        } else if p.y > self.max_y {
            if d.y == 0.0 {
                return None;
            }
            let enter = (self.max_y - p.y) / d.y;
            if enter > t0 {
                t0 = enter;
                axis = None;
            }
        }
        if t0 > t1 {
            return None;
        }
        let y_at = |t: f32| p.y + d.y * t;
        let low = |a: f32, b: f32| y_at(a).min(y_at(b)) - HEIGHT_EPS;
        let ng = [self.groups[0] as i32, self.groups[1] as i32];
        let nc = [self.chunks[0] as i32, self.chunks[1] as i32];
        let mut groups = Dda::new(
            p,
            d,
            t0,
            (GROUP * 16) as f32,
            [0, 0],
            [ng[0] - 1, ng[1] - 1],
            axis,
        );
        loop {
            let g_exit = groups.exit().min(t1);
            let g = (groups.cell[1] * ng[0] + groups.cell[0]) as usize;
            let gmax = self.data[g];
            if gmax != 0 && low(groups.t, g_exit) <= self.height(gmax) {
                let lo = [groups.cell[0] * GROUP, groups.cell[1] * GROUP];
                let hi = [
                    (lo[0] + GROUP - 1).min(nc[0] - 1),
                    (lo[1] + GROUP - 1).min(nc[1] - 1),
                ];
                let mut chunks = Dda::new(p, d, groups.t, 16.0, lo, hi, groups.axis);
                loop {
                    let c_exit = chunks.exit().min(g_exit);
                    let ci = (chunks.cell[1] * nc[0] + chunks.cell[0]) as usize;
                    let e = self.chunk_offset as usize + 2 * ci;
                    let (start, info) = (self.data[e], self.data[e + 1]);
                    if start != u32::MAX && low(chunks.t, c_exit) <= self.height(info >> 16) {
                        let level = (info & 7) as u8;
                        let n = side(level) as i32;
                        let s = 16.0 / n as f32;
                        let clo = [chunks.cell[0] * n, chunks.cell[1] * n];
                        let chi = [clo[0] + n - 1, clo[1] + n - 1];
                        let mut cells = Dda::new(p, d, chunks.t, s, clo, chi, chunks.axis);
                        loop {
                            let exit = cells.exit().min(c_exit);
                            let (i, j) = (cells.cell[0] - clo[0], cells.cell[1] - clo[1]);
                            let idx = start + (j * n + i) as u32;
                            if let Some(hit) =
                                self.test_cell(&cells, idx, s, p, d, exit, t_min, both)
                            {
                                return Some(hit);
                            }
                            if exit >= c_exit || !cells.step(clo, chi) {
                                break;
                            }
                        }
                    }
                    if c_exit >= g_exit || !chunks.step(lo, hi) {
                        break;
                    }
                }
            }
            if g_exit >= t1 || !groups.step([0, 0], [ng[0] - 1, ng[1] - 1]) {
                return None;
            }
        }
    }

    /// The nearest hit inside one cell, between the walk's entry and `exit`.
    #[allow(clippy::too_many_arguments)]
    fn test_cell(
        &self,
        cell: &Dda,
        index: u32,
        s: f32,
        p: Vec3,
        d: Vec3,
        exit: f32,
        t_min: f32,
        both: bool,
    ) -> Option<FarHit> {
        let (top, water, color) = self.column(index)?;
        let enter = cell.t;
        let y_enter = p.y + d.y * enter;
        let x = [
            cell.cell[0] as f32 * s + self.corner[0],
            (cell.cell[0] + 1) as f32 * s + self.corner[0],
        ];
        let z = [
            cell.cell[1] as f32 * s + self.corner[1],
            (cell.cell[1] + 1) as f32 * s + self.corner[1],
        ];
        let mut best: Option<FarHit> = None;
        let mut offer = |h: FarHit| {
            if h.t >= t_min && h.t <= exit && best.is_none_or(|b| h.t < b.t) {
                best = Some(h);
            }
        };
        let (list, n) = self.spans(index, top, color);
        for span in &list[..n] {
            // The side the walk came in through.
            if let Some(k) = cell.axis
                && y_enter <= span.top
                && y_enter >= span.bottom
            {
                let positive = d[k] > 0.0;
                let dir = match (k, positive) {
                    (0, true) => 4, // entering from the west: the west face
                    (0, false) => 5,
                    (_, true) => 2, // entering from the north: the north face
                    _ => 3,
                };
                offer(FarHit {
                    t: enter,
                    dir,
                    x,
                    z,
                    y: [span.bottom, span.top],
                    color: span.color,
                    water: false,
                    front: true,
                });
            }
            // The top, from above.
            if d.y < 0.0 && y_enter >= span.top - HEIGHT_EPS {
                offer(FarHit {
                    t: (span.top - p.y) / d.y,
                    dir: 1,
                    x,
                    z,
                    y: [span.top, span.top],
                    color: span.color,
                    water: false,
                    front: true,
                });
            }
            // The underside, from below (M22 task 4).
            if let Some(under) = span.under
                && d.y > 0.0
                && y_enter <= span.bottom + HEIGHT_EPS
            {
                offer(FarHit {
                    t: (span.bottom - p.y) / d.y,
                    dir: 0,
                    x,
                    z,
                    y: [span.bottom, span.bottom],
                    color: under,
                    water: false,
                    front: true,
                });
            }
        }
        // The water surface, from above, or from below between the floor and the surface.
        if let Some(w) = water
            && d.y != 0.0
        {
            let down = d.y < 0.0 && y_enter >= w - HEIGHT_EPS;
            let up = both && d.y > 0.0 && y_enter < w && y_enter >= top;
            if down || up {
                offer(FarHit {
                    t: (w - p.y) / d.y,
                    dir: 1,
                    x,
                    z,
                    y: [w, w],
                    color: self.water_texel,
                    water: true,
                    front: down,
                });
            }
        }
        best
    }
}

/// One solid span of a far cell, mesh-relative (M22 task 4).
#[derive(Debug, Clone, Copy)]
struct CellSpan {
    bottom: f32,
    top: f32,
    /// sRGB rgba8 colour of its top and sides.
    color: u32,
    /// sRGB rgba8 colour of its underside, when a gap lies under it.
    under: Option<u32>,
}

/// A 2D grid walk over x and z (`size` blocks per cell).
#[derive(Debug, Clone, Copy)]
struct Dda {
    cell: [i32; 2],
    step: [i32; 2],
    t_next: [f32; 2],
    t_delta: [f32; 2],
    /// Distance at which the ray entered `cell`.
    t: f32,
    /// The axis crossed to enter `cell` (0 = x, 2 = z), `None` from inside or above.
    axis: Option<usize>,
}

impl Dda {
    fn new(
        p: Vec3,
        d: Vec3,
        t: f32,
        size: f32,
        lo: [i32; 2],
        hi: [i32; 2],
        axis: Option<usize>,
    ) -> Self {
        let at = p + d * t;
        let mut out = Self {
            cell: [0; 2],
            step: [0; 2],
            t_next: [f32::INFINITY; 2],
            t_delta: [f32::INFINITY; 2],
            t,
            axis,
        };
        for (i, k) in [0usize, 2].into_iter().enumerate() {
            let c = ((at[k] / size).floor() as i32).clamp(lo[i], hi[i]);
            out.cell[i] = c;
            if d[k] > 0.0 {
                out.step[i] = 1;
                out.t_next[i] = ((c + 1) as f32 * size - p[k]) / d[k];
                out.t_delta[i] = size / d[k];
            } else if d[k] < 0.0 {
                out.step[i] = -1;
                out.t_next[i] = (c as f32 * size - p[k]) / d[k];
                out.t_delta[i] = -size / d[k];
            }
        }
        out
    }

    fn exit(&self) -> f32 {
        self.t_next[0].min(self.t_next[1])
    }

    /// Moves to the next cell; false when it leaves `lo..=hi`.
    fn step(&mut self, lo: [i32; 2], hi: [i32; 2]) -> bool {
        let i = if self.t_next[0] <= self.t_next[1] {
            0
        } else {
            1
        };
        self.cell[i] += self.step[i];
        self.t = self.t_next[i];
        self.t_next[i] += self.t_delta[i];
        self.axis = Some(if i == 0 { 0 } else { 2 });
        self.cell[i] >= lo[i] && self.cell[i] <= hi[i]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aktis_world::AIR;
    use aktis_world::lod::{Column, FarArea, Gap};

    const STONE: u16 = 1;
    const WATER: u16 = 2;

    fn palette() -> LodPalette {
        LodPalette::from_colors(
            vec![[0.0; 3], [0.5; 3], [0.1, 0.2, 0.6]],
            vec![false, false, true],
        )
    }

    /// A pseudo-random far area: detail radius 2, far radius 20, columns between y 50 and
    /// 75, those below 62 under water (about half), a few chunks missing.
    fn terrain() -> FarTerrain {
        let area = FarArea {
            center: (3, -2),
            detail_radius: 2,
            far_radius: 20,
        };
        let mut seed = 12345u32;
        let mut rand = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let mut chunks = Vec::new();
        for cz in -22..=18 {
            for cx in -17..=23 {
                let Some(level) = area.level(cx, cz) else {
                    continue;
                };
                if rand() % 13 == 0 {
                    continue; // missing
                }
                let n = side(level) * side(level);
                let cols = (0..n)
                    .map(|_| {
                        let h = 50 + (rand() % 26) as i16;
                        if h < 62 {
                            Column {
                                top: 62,
                                state: WATER,
                                floor: h,
                                floor_state: STONE,
                                biome: aktis_world::PLAINS,
                            }
                        } else if rand() % 50 == 0 {
                            Column::EMPTY
                        } else {
                            Column {
                                top: h,
                                state: STONE,
                                floor: h,
                                floor_state: AIR,
                                biome: aktis_world::PLAINS,
                            }
                        }
                    })
                    .collect::<Vec<_>>();
                // Gaps under a third of the dry columns (M22 task 4): overhangs, a second
                // one under some, and some reaching the bottom.
                let mut gaps = Vec::new();
                for (k, c) in cols.iter().enumerate() {
                    if c.is_empty() || c.is_wet() || rand() % 3 != 0 {
                        continue;
                    }
                    let mut hi = c.top - 2 - (rand() % 4) as i16;
                    for _ in 0..1 + rand() % 2 {
                        let lo = hi - 1 - (rand() % 5) as i16;
                        let ground = if rand() % 10 == 0 { AIR } else { STONE };
                        gaps.push(Gap {
                            column: k as u16,
                            hi,
                            lo,
                            roof: STONE,
                            ground,
                        });
                        if ground == AIR {
                            break;
                        }
                        hi = lo - 3 - (rand() % 3) as i16;
                    }
                }
                chunks.push((cx, cz, level, cols, gaps));
            }
        }
        FarTerrain::from_chunks_with_gaps(area, chunks)
    }

    /// Every column box and water plane, tested one by one.
    fn brute_force(
        f: &FarField,
        far: &FarTerrain,
        palette: &LodPalette,
        ro: Vec3,
        d: Vec3,
        both: bool,
    ) -> Option<(f32, u8, bool)> {
        let origin_y = -(f.height_offset as i32) - BIAS;
        let ox = f.corner[0] as i32 - (far.area().center.0 - far.area().far_radius) * 16;
        let oz = f.corner[1] as i32 - (far.area().center.1 - far.area().far_radius) * 16;
        let bottom = (WALL_BOTTOM - origin_y) as f32;
        let mut best: Option<(f32, u8, bool)> = None;
        for chunk in far.chunks() {
            let n = side(chunk.level);
            let s = (16 / n) as f32;
            for (k, c) in far.columns(chunk).iter().enumerate() {
                let Some(col_spans) = spans(c, far.column_gaps(chunk, k), palette) else {
                    continue;
                };
                let x0 = (chunk.cx * 16 + ox) as f32 + (k % n) as f32 * s;
                let z0 = (chunk.cz * 16 + oz) as f32 + (k / n) as f32 * s;
                let top = (col_spans.as_slice()[0].top + 1 - origin_y) as f32;
                for span in col_spans.as_slice() {
                    let lo = Vec3::new(x0, (span.bottom - origin_y) as f32, z0);
                    let hi = Vec3::new(x0 + s, (span.top + 1 - origin_y) as f32, z0 + s);
                    // Slab test: the entry face, if the ray starts outside the box.
                    let (mut tn, mut tf, mut face) = (f32::NEG_INFINITY, f32::INFINITY, 9u8);
                    let mut inside = true;
                    for a in 0..3 {
                        if d[a] == 0.0 {
                            if ro[a] < lo[a] || ro[a] > hi[a] {
                                inside = false;
                                tn = f32::INFINITY;
                            }
                            continue;
                        }
                        let (t1, t2) = ((lo[a] - ro[a]) / d[a], (hi[a] - ro[a]) / d[a]);
                        let (near, far_) = (t1.min(t2), t1.max(t2));
                        if near > tn {
                            tn = near;
                            face = match (a, d[a] > 0.0) {
                                (0, true) => 4,
                                (0, false) => 5,
                                (1, true) => 0,
                                (1, false) => 1,
                                (_, true) => 2,
                                _ => 3,
                            };
                        }
                        tf = tf.min(far_);
                    }
                    let _ = inside;
                    // The lowest span has no underside.
                    let underside = span.under.is_some() || lo.y > bottom;
                    if tn <= tf
                        && tn >= 0.0
                        && (face != 0 || underside)
                        && best.is_none_or(|b| tn < b.0)
                    {
                        best = Some((tn, face, false));
                    }
                }
                if c.is_wet() && palette.is_water(c.state) && d.y != 0.0 {
                    let w = (i32::from(c.top) + 1 - origin_y) as f32 - WATER_DROP;
                    let t = (w - ro.y) / d.y;
                    let hp = ro + d * t;
                    let in_cell = hp.x >= x0 && hp.x <= x0 + s && hp.z >= z0 && hp.z <= z0 + s;
                    // From below only for a ray that enters the cell above its floor (as
                    // the walk: not from inside the column).
                    let mut enter = 0.0f32;
                    for (a, (l, h)) in [(0usize, (x0, x0 + s)), (2, (z0, z0 + s))] {
                        if d[a] != 0.0 {
                            let (t1, t2) = ((l - ro[a]) / d[a], (h - ro[a]) / d[a]);
                            enter = enter.max(t1.min(t2));
                        }
                    }
                    let from_below_ok =
                        d.y < 0.0 || (both && hp.y >= top && ro.y + d.y * enter >= top - 1e-3);
                    if t >= 0.0 && in_cell && from_below_ok && best.is_none_or(|b| t < b.0) {
                        best = Some((t, 1, true));
                    }
                }
            }
        }
        best
    }

    #[test]
    fn the_walk_finds_what_brute_force_finds() {
        let far = terrain();
        let palette = palette();
        let origin = IVec3::new(37, 64, -21);
        let field = FarField::build(&far, &palette, origin, [0x3F, 0x76, 0xE4]);
        assert!(!field.is_empty());
        let mut seed = 99u32;
        let mut r = move || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        let (mut hits, mut water, mut undersides) = (0, 0, 0);
        for i in 0..1200 {
            // Every other ray from low down (inside gaps or under the terrain), upwards: it
            // meets undersides.
            let low = i % 2 == 1;
            // From above the terrain (y 95..140 rel. world), anywhere over the area.
            let ro = Vec3::new(
                -400.0 + 800.0 * r() - origin.x as f32 + 48.0,
                if low {
                    55.0 + 20.0 * r()
                } else {
                    80.0 + 45.0 * r()
                } - origin.y as f32,
                -400.0 + 800.0 * r() - origin.z as f32 - 32.0,
            );
            let mut d = Vec3::new(
                r() - 0.5,
                if low {
                    r() * 0.6
                } else {
                    -r() * 0.6 + if i % 5 == 0 { 0.2 } else { 0.0 }
                },
                r() - 0.5,
            );
            if i % 7 == 0 {
                d.x = 0.0; // axis-aligned rays
            }
            let d = d.normalize();
            let got = field.trace(ro, d, 0.0, 1e30, true);
            let want = brute_force(&field, &far, &palette, ro, d, true);
            if let Some(g) = got {
                undersides += usize::from(g.dir == 0);
            }
            match (got, want) {
                (None, None) => {}
                (Some(g), Some(w)) => {
                    assert!(
                        (g.t - w.0).abs() < 1e-2 * w.0.max(1.0),
                        "ray {i}: walk t {} dir {} water {}, brute force {w:?}",
                        g.t,
                        g.dir,
                        g.water
                    );
                    // Ties at edges may pick either face; the distance must agree.
                    if (g.t - w.0).abs() < 1e-4 {
                        assert_eq!(g.water, w.2, "ray {i}");
                    }
                    hits += 1;
                    water += usize::from(g.water);
                }
                (g, w) => panic!("ray {i} from {ro} dir {d}: walk {g:?}, brute force {w:?}"),
            }
        }
        assert!(
            hits > 600 && water > 8 && undersides > 5,
            "{hits} hits, {water} on water, {undersides} undersides"
        );
    }

    #[test]
    fn hits_carry_the_face_colour_and_water() {
        let area = FarArea {
            center: (0, 0),
            detail_radius: 0,
            far_radius: 2,
        };
        let dry = Column {
            top: 70,
            state: STONE,
            floor: 70,
            floor_state: AIR,
            biome: aktis_world::PLAINS,
        };
        let wet = Column {
            top: 62,
            state: WATER,
            floor: 40,
            floor_state: STONE,
            biome: aktis_world::PLAINS,
        };
        let far = FarTerrain::from_chunks(
            area,
            [(1, 0, 0, vec![dry; 256]), (-1, 0, 0, vec![wet; 256])],
        );
        let palette = palette();
        let origin = IVec3::new(8, 64, 8);
        let f = FarField::build(&far, &palette, origin, [0x3F, 0x76, 0xE4]);
        // Straight down onto the dry chunk (block x 16..32): the top at y 71.
        let h = f
            .trace(Vec3::new(16.0, 40.0, 0.5), Vec3::NEG_Y, 0.0, 1e30, false)
            .unwrap();
        assert_eq!((h.dir, h.water), (1, false));
        assert!((h.t - (40.0 - 7.0)).abs() < 1e-4, "{}", h.t);
        assert_eq!(h.color, rgba(srgb8([0.5; 3]), 255));
        // Sideways from the (missing) detail chunk into the dry chunk's west face.
        let h = f
            .trace(Vec3::new(0.0, 0.0, 0.5), Vec3::X, 0.0, 1e30, false)
            .unwrap();
        assert_eq!(h.dir, 4);
        assert!((h.t - 8.0).abs() < 1e-4);
        // Down onto the water: the surface 114/1024 below 63, then from below.
        let h = f
            .trace(Vec3::new(-10.0, 30.0, 0.5), Vec3::NEG_Y, 0.0, 1e30, true)
            .unwrap();
        assert!(h.water && h.front);
        assert!((h.y[0] - (63.0 - WATER_DROP - 64.0)).abs() < 1e-4);
        let under = f
            .trace(Vec3::new(-10.0, -10.0, 0.5), Vec3::Y, 0.0, 1e30, true)
            .unwrap();
        assert!(under.water && !under.front);
        assert!(
            f.trace(Vec3::new(-10.0, -10.0, 0.5), Vec3::Y, 0.0, 1e30, false)
                .is_none()
        );
        // Up into the sky misses, and so does anything past t_max.
        assert!(
            f.trace(Vec3::new(16.0, 40.0, 0.5), Vec3::Y, 0.0, 1e30, true)
                .is_none()
        );
        assert!(
            f.trace(Vec3::new(16.0, 40.0, 0.5), Vec3::NEG_Y, 0.0, 10.0, true)
                .is_none()
        );
        assert!(f.bytes() > 0);
    }

    #[test]
    fn glowing_tops_become_emitters_with_their_light_words() {
        let source = FarLightSource {
            corner: [-32, 16],
            height_offset: -BIAS - 10,
            // Chunk (1, 0) at level 3 (2 × 2 columns of 8 blocks) and chunk (0, 2) at level 4.
            chunks: vec![(1, 0, 3, 0), (0, 2, 4, 4)],
            states: vec![1, 2, 1, 0, 2],
            tops: vec![
                (80 + BIAS) as u16,
                (70 + BIAS) as u16,
                0,
                (60 + BIAS) as u16,
                (90 + BIAS) as u16,
            ],
            levels: vec![0, 15, 3],
        };
        let mut asked = 0;
        let e = source.emitters(|state, level| {
            asked += 1;
            if state == 2 {
                2.0
            } else {
                f32::from(level) / 15.0
            }
        });
        assert_eq!(asked, 3, "once per state");
        // Column 2 is empty and column 3 holds state 0 (no light).
        assert_eq!(e.iter().map(|x| x.column).collect::<Vec<_>>(), [0, 1, 4]);
        assert_eq!(
            (e[0].corner, e[0].size, e[0].power),
            (IVec3::new(-16, 70, 16), 8, 64.0)
        );
        assert_eq!(e[1].corner, IVec3::new(-8, 60, 16));
        assert_eq!(e[1].power, 128.0, "the override's emission");
        assert_eq!((e[2].corner, e[2].size), (IVec3::new(-32, 80, 48), 16));
        assert_eq!(source.light_words([(4, 9), (0, 0)]), [1, 0, 0, 0, 10]);
    }
}
