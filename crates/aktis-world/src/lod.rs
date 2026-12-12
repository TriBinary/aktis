//! Far terrain (M8 task 4, ADR 0019): one [`Column`] per `2ⁿ × 2ⁿ` blocks of the chunks
//! around the detail area, read from the chunks' saved heightmaps.
//!
//! A far chunk sits in a ring around the detail area; the ring sets its level `n` (0–4, see
//! [`level_for_offset`]): level `n` keeps `(16 >> n)²` columns per chunk, each the highest
//! of its `2ⁿ × 2ⁿ` blocks. Reading takes `Heightmaps.MOTION_BLOCKING` and `OCEAN_FLOOR`
//! from the chunk NBT and reads only the two blocks of each column from their sections'
//! packed data; chunks saved without heightmaps fall back to scanning their blocks.
//! Regions are read in parallel; block states are interned in order into the caller's
//! table (the detail grid's), so ids don't depend on thread timing.
//!
//! Spans (M22 task 4, ADR 0052): chunks of levels up to [`GAP_LEVEL`] also have their
//! sections scanned for air [`Gap`]s under each column's ground (overhangs, arches, cave
//! mouths, the air under a canopy). Up to [`MAX_GAPS`] gaps per column, from the top down,
//! cut it into up to four solid spans; the lowest kept span reaches the bottom.

use std::collections::BTreeMap;
use std::fs::File;
use std::path::Path;

use rayon::prelude::*;
use serde::Deserialize;

use crate::load::{PaletteEntry, for_each_index};
use crate::{AIR, BiomeId, Biomes, BlockId, BlockState, BlockStates, ChunkSet, PLAINS, WorldError};

/// Coarsest level: one column per chunk.
pub const MAX_LEVEL: u8 = 4;

/// Coarsest level whose columns keep [`Gap`]s (rings L0–L2; L3 and L4 stay a heightfield).
pub const GAP_LEVEL: u8 = 2;

/// Gaps kept per column (four solid spans), counted from the top.
pub const MAX_GAPS: usize = 3;

/// Columns per chunk side at `level`.
pub fn side(level: u8) -> usize {
    16 >> level
}

/// The level of a far chunk `offset` chunks outside the detail area (1 = the first ring).
/// Each level is twice as coarse and its ring twice as wide as the one inside it:
/// L0 1–16, L1 17–48, L2 49–112, L3 113–240, L4 beyond.
pub fn level_for_offset(offset: i32) -> u8 {
    let mut level = 0;
    let mut reach = 16;
    while level < MAX_LEVEL && offset > reach {
        level += 1;
        reach += 16 << level;
    }
    level
}

/// A far chunk to read: chunk x, z and its level.
type ChunkAt = (i32, i32, u8);

/// The far area: chunks whose Chebyshev distance `d` from the centre chunk is
/// `detail_radius < d ≤ far_radius`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FarArea {
    /// Centre chunk (x, z), the detail area's.
    pub center: (i32, i32),
    /// Detail radius in chunks; −1 = no detail area (the centre chunk is far too).
    pub detail_radius: i32,
    /// Far radius in chunks (0 or ≤ `detail_radius` = no far area).
    pub far_radius: i32,
}

impl FarArea {
    /// The level of chunk `(cx, cz)`, or `None` outside the far area.
    pub fn level(&self, cx: i32, cz: i32) -> Option<u8> {
        let d = (cx - self.center.0).abs().max((cz - self.center.1).abs());
        let detail = self.detail_radius.max(-1);
        (d > detail && d <= self.far_radius).then(|| level_for_offset(d - detail))
    }

    /// Chunks in the far area.
    pub fn chunk_count(&self) -> u64 {
        let square = |r: i32| {
            let side = 2 * i64::from(r) + 1;
            if r < 0 { 0 } else { (side * side) as u64 }
        };
        square(self.far_radius).saturating_sub(square(self.detail_radius.min(self.far_radius)))
    }

    /// Far chunks grouped by region file, regions in order, leaving out `skip`'s chunks.
    fn chunks_by_region(&self, skip: Option<&ChunkSet>) -> BTreeMap<(i32, i32), Vec<ChunkAt>> {
        let mut out: BTreeMap<(i32, i32), Vec<ChunkAt>> = BTreeMap::new();
        let (cx, cz) = self.center;
        let r = self.far_radius;
        if r < 0 {
            return out;
        }
        for z in cz - r..=cz + r {
            for x in cx - r..=cx + r {
                if let Some(level) = self.level(x, z)
                    && skip.is_none_or(|s| !s.contains((x, z)))
                {
                    out.entry((x.div_euclid(32), z.div_euclid(32)))
                        .or_default()
                        .push((x, z, level));
                }
            }
        }
        out
    }
}

/// One far column: its top block, under water the ground, and the biome at the top
/// (10 bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Column {
    /// Highest block that stops motion (`MOTION_BLOCKING`: solid blocks, leaves, water);
    /// [`Column::EMPTY`]'s for a column without blocks.
    pub top: i16,
    /// The block at `top`.
    pub state: BlockId,
    /// Top of the ground under water (`OCEAN_FLOOR`), at most `top`; `top` when dry.
    pub floor: i16,
    /// The block at `floor`; [`AIR`] when `floor == top`.
    pub floor_state: BlockId,
    /// The biome at `top` (M10 task 1); [`PLAINS`] without biome data.
    pub biome: BiomeId,
}

impl Column {
    /// A column without blocks (void).
    pub const EMPTY: Self = Self {
        top: i16::MIN,
        state: AIR,
        floor: i16::MIN,
        floor_state: AIR,
        biome: PLAINS,
    };

    /// Whether the column has blocks.
    pub fn is_empty(&self) -> bool {
        self.top == i16::MIN
    }

    /// Whether something (water, usually) lies over the ground.
    pub fn is_wet(&self) -> bool {
        self.floor < self.top
    }
}

/// An air gap in a far column under its ground (M22 task 4, ADR 0052): the column is solid
/// from its ground down to `hi + 1`, open from `hi` down to `lo`, and solid again from
/// `lo − 1` (unless `ground` is [`AIR`]: the gap reaches the bottom of the world). Gaps cut a
/// column into solid spans; below its last gap a column is solid down to the bottom.
/// 10 bytes.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gap {
    /// The column in its chunk (`z · side + x`).
    pub column: u16,
    /// Highest open block.
    pub hi: i16,
    /// Lowest open block.
    pub lo: i16,
    /// The block over the gap (`hi + 1`, the underside of the span above).
    pub roof: BlockId,
    /// The block under the gap (`lo − 1`, the top of the span below); [`AIR`] when the gap
    /// reaches the bottom of the world.
    pub ground: BlockId,
}

impl Gap {
    /// Whether a span lies under the gap.
    pub fn has_ground(&self) -> bool {
        self.ground != AIR
    }
}

/// A far chunk: its position, level and where its columns and gaps start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FarChunk {
    /// Chunk x.
    pub cx: i32,
    /// Chunk z.
    pub cz: i32,
    start: u32,
    gap_start: u32,
    gap_count: u16,
    /// Level: `side(level)²` columns, row by row (`z · side + x`).
    pub level: u8,
}

/// A chunk's columns and gaps in hand: `(cx, cz, level, columns, gaps)`.
pub type ChunkData = (i32, i32, u8, Vec<Column>, Vec<Gap>);

/// The far terrain of a [`FarArea`]: its saved, fully generated chunks (others are gaps),
/// sorted by `(cx, cz)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FarTerrain {
    area: FarArea,
    /// The detail chunk set left out of the area (M18 task 2), if the detail area is one.
    detail: Option<ChunkSet>,
    chunks: Vec<FarChunk>,
    columns: Vec<Column>,
    /// Every chunk's gaps, by column and from the top down (M22 task 4).
    gaps: Vec<Gap>,
}

impl FarTerrain {
    /// Far terrain from columns already in hand (`(cx, cz, level, columns)` per chunk, with
    /// `side(level)²` columns row by row), e.g. generated worlds in tests; no gaps. Chunks
    /// outside `area` or with the wrong column count are skipped (logged); the rest are
    /// sorted.
    pub fn from_chunks(
        area: FarArea,
        chunks: impl IntoIterator<Item = (i32, i32, u8, Vec<Column>)>,
    ) -> Self {
        Self::from_chunks_with_gaps(
            area,
            chunks
                .into_iter()
                .map(|(cx, cz, level, cols)| (cx, cz, level, cols, Vec::new())),
        )
    }

    /// Far terrain from columns and gaps in hand ([`ChunkData`]). A chunk's gaps are sorted
    /// by column and from the top down; gaps naming a column the chunk lacks, and gaps past
    /// [`MAX_GAPS`] per column, are dropped.
    pub fn from_chunks_with_gaps(
        area: FarArea,
        chunks: impl IntoIterator<Item = ChunkData>,
    ) -> Self {
        let mut out = Self {
            area,
            detail: None,
            chunks: Vec::new(),
            columns: Vec::new(),
            gaps: Vec::new(),
        };
        for (cx, cz, level, cols, mut gaps) in chunks {
            let n = side(level.min(MAX_LEVEL)) * side(level.min(MAX_LEVEL));
            if level > MAX_LEVEL || cols.len() != n || area.level(cx, cz).is_none() {
                log::warn!(
                    "far chunk {cx},{cz}: outside the area or {} columns",
                    cols.len()
                );
                continue;
            }
            gaps.retain(|g| usize::from(g.column) < n);
            gaps.sort_by_key(|g| (g.column, std::cmp::Reverse(g.hi)));
            let mut kept = 0usize;
            let mut last = u16::MAX;
            gaps.retain(|g| {
                if g.column != last {
                    last = g.column;
                    kept = 0;
                }
                kept += 1;
                kept <= MAX_GAPS
            });
            out.push_chunk(cx, cz, level, &cols, &gaps);
        }
        out.chunks.sort_unstable_by_key(|c| (c.cx, c.cz));
        out
    }

    fn push_chunk(&mut self, cx: i32, cz: i32, level: u8, cols: &[Column], gaps: &[Gap]) {
        self.chunks.push(FarChunk {
            cx,
            cz,
            start: u32::try_from(self.columns.len()).expect("fewer than 4 G columns"),
            gap_start: u32::try_from(self.gaps.len()).expect("fewer than 4 G gaps"),
            gap_count: u16::try_from(gaps.len()).expect("at most 768 gaps per chunk"),
            level,
        });
        self.columns.extend_from_slice(cols);
        self.gaps.extend_from_slice(gaps);
    }

    /// Every chunk's columns and gaps.
    fn chunk_data(&self) -> impl Iterator<Item = ChunkData> + '_ {
        self.chunks.iter().map(|c| {
            (
                c.cx,
                c.cz,
                c.level,
                self.columns(c).to_vec(),
                self.gaps(c).to_vec(),
            )
        })
    }

    /// This far terrain plus level-0 columns under the detail area, scanned from `grid`
    /// ([`grid_columns`]; M8 task 8): what shader packs' Distant Horizons programs draw, as
    /// Distant Horizons covers the game's loaded chunks too. The area's detail radius becomes
    /// −1; chunks keep their levels.
    pub fn with_detail_area(&self, grid: &crate::BlockGrid) -> FarTerrain {
        let area = FarArea {
            detail_radius: -1,
            ..self.area
        };
        let scan = GridScan::new(grid);
        let inner = grid
            .selection()
            .chunks()
            .filter(|(cx, cz)| self.get(*cx, *cz).is_none())
            .filter_map(|(cx, cz)| {
                let (cols, raw) = scan.chunk(cx, cz)?;
                let gaps = downsample_gaps(&cols, &raw, 0);
                Some((cx, cz, 0u8, cols, gaps))
            });
        FarTerrain::from_chunks_with_gaps(area, inner.chain(self.chunk_data()))
    }

    /// The area it covers.
    pub fn area(&self) -> &FarArea {
        &self.area
    }

    /// Leaves `detail`'s chunks out of the area (a detail chunk set, M18 task 2): its chunks
    /// that were read are dropped and [`Self::in_detail`] counts them.
    pub fn with_detail_set(self, detail: ChunkSet) -> Self {
        let kept: Vec<ChunkData> = self
            .chunk_data()
            .filter(|c| !detail.contains((c.0, c.1)))
            .collect();
        let mut out = Self::from_chunks_with_gaps(self.area, kept);
        out.detail = Some(detail);
        out
    }

    /// The detail chunk set left out of the area, if any.
    pub fn detail_set(&self) -> Option<&ChunkSet> {
        self.detail.as_ref()
    }

    /// Whether chunk `(cx, cz)` belongs to the detail area: within the area's detail radius
    /// or in its detail chunk set.
    pub fn in_detail(&self, cx: i32, cz: i32) -> bool {
        let d = (cx - self.area.center.0)
            .abs()
            .max((cz - self.area.center.1).abs());
        d <= self.area.detail_radius || self.detail.as_ref().is_some_and(|s| s.contains((cx, cz)))
    }

    /// Far chunks, sorted by `(cx, cz)`.
    pub fn chunks(&self) -> &[FarChunk] {
        &self.chunks
    }

    /// The columns of `chunk` (`side(level)²`, row by row).
    pub fn columns(&self, chunk: &FarChunk) -> &[Column] {
        let n = side(chunk.level) * side(chunk.level);
        &self.columns[chunk.start as usize..chunk.start as usize + n]
    }

    /// The gaps of `chunk`, by column and from the top down (M22 task 4).
    pub fn gaps(&self, chunk: &FarChunk) -> &[Gap] {
        let start = chunk.gap_start as usize;
        &self.gaps[start..start + usize::from(chunk.gap_count)]
    }

    /// The gaps of column `index` of `chunk`, from the top down.
    pub fn column_gaps(&self, chunk: &FarChunk, index: usize) -> &[Gap] {
        column_gaps(self.gaps(chunk), index)
    }

    /// The chunk at `(cx, cz)` and its columns, if it was read.
    pub fn get(&self, cx: i32, cz: i32) -> Option<(&FarChunk, &[Column])> {
        let i = self
            .chunks
            .binary_search_by_key(&(cx, cz), |c| (c.cx, c.cz))
            .ok()?;
        let c = &self.chunks[i];
        Some((c, self.columns(c)))
    }

    /// Columns in all chunks.
    pub fn column_count(&self) -> usize {
        self.columns.len()
    }

    /// Gaps in all chunks.
    pub fn gap_count(&self) -> usize {
        self.gaps.len()
    }

    /// Heap bytes (chunk list, columns and gaps, their capacity).
    pub fn heap_bytes(&self) -> u64 {
        (self.chunks.capacity() * std::mem::size_of::<FarChunk>()
            + self.columns.capacity() * std::mem::size_of::<Column>()
            + self.gaps.capacity() * std::mem::size_of::<Gap>()) as u64
    }
}

/// The gaps of column `index` in a chunk's gap list (sorted by column).
pub fn column_gaps(gaps: &[Gap], index: usize) -> &[Gap] {
    let a = gaps.partition_point(|g| usize::from(g.column) < index);
    let b = a + gaps[a..].partition_point(|g| usize::from(g.column) == index);
    &gaps[a..b]
}

/// What happened to the far area's chunks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FarStats {
    /// Chunks read into columns.
    pub loaded: usize,
    /// Chunks read by scanning their blocks (saved without heightmaps); also in `loaded`.
    pub from_blocks: usize,
    /// Chunks that don't exist.
    pub missing: usize,
    /// Chunks skipped because they aren't fully generated.
    pub not_full: usize,
    /// Chunks that failed to read or decode (logged).
    pub failed: usize,
}

/// Level-0 columns of every whole chunk of `grid`'s selection, found by scanning its blocks
/// downwards (M8 task 8: shader packs' Distant Horizons programs expect far terrain under the
/// detail area too). `top` is the highest non-air block and, under water, lava or a bubble
/// column, `floor` the highest block that isn't one; plants count as tops (the heightmap
/// would skip them). Ids are the grid's.
pub fn grid_columns(grid: &crate::BlockGrid) -> Vec<(i32, i32, Vec<Column>)> {
    let scan = GridScan::new(grid);
    grid.selection()
        .chunks()
        .filter_map(|(cx, cz)| Some((cx, cz, scan.chunk(cx, cz)?.0)))
        .collect()
}

/// Scans a grid's whole chunks into level-0 columns ([`grid_columns`]) and their gaps.
struct GridScan<'a> {
    grid: &'a crate::BlockGrid,
    air: Vec<bool>,
    fluid: Vec<bool>,
    /// States a gap passes through ([`is_open`]).
    open: Vec<bool>,
}

impl<'a> GridScan<'a> {
    fn new(grid: &'a crate::BlockGrid) -> Self {
        let states = grid.states();
        Self {
            grid,
            air: states.iter().map(|(_, s)| is_air(&s.name)).collect(),
            fluid: states.iter().map(|(_, s)| is_fluid(&s.name)).collect(),
            open: states.iter().map(|(_, s)| is_open(&s.name)).collect(),
        }
    }

    /// Chunk `(cx, cz)`'s 256 columns and every gap under their grounds (not yet merged or
    /// capped); `None` unless the selection holds it whole.
    fn chunk(&self, cx: i32, cz: i32) -> Option<(Vec<Column>, Vec<Gap>)> {
        let grid = self.grid;
        let sel = grid.selection();
        let (air, fluid) = (&self.air, &self.fluid);
        let (y0, y1) = (sel.min.y, sel.max.y);
        if cx * 16 < sel.min.x
            || cx * 16 + 15 > sel.max.x
            || cz * 16 < sel.min.z
            || cz * 16 + 15 > sel.max.z
        {
            return None;
        }
        let mut cols = Vec::with_capacity(256);
        let mut gaps = Vec::new();
        for i in 0..256 {
            let (x, z) = (cx * 16 + i % 16, cz * 16 + i / 16);
            let mut top: Option<(i32, BlockId)> = None;
            let mut column = Column::EMPTY;
            for y in (y0..=y1).rev() {
                let id = grid.get(glam::IVec3::new(x, y, z));
                if air[usize::from(id)] {
                    continue;
                }
                if fluid[usize::from(id)] {
                    if top.is_none() {
                        top = Some((y, id));
                    }
                    continue;
                }
                column = match top {
                    None => Column {
                        top: y as i16,
                        state: id,
                        floor: y as i16,
                        floor_state: AIR,
                        biome: PLAINS,
                    },
                    Some((ty, tid)) => Column {
                        top: ty as i16,
                        state: tid,
                        floor: y as i16,
                        floor_state: id,
                        biome: PLAINS,
                    },
                };
                break;
            }
            if column.is_empty()
                && let Some((ty, tid)) = top
            {
                column = Column {
                    top: ty as i16,
                    state: tid,
                    floor: ty as i16,
                    floor_state: AIR,
                    biome: PLAINS,
                };
            }
            if !column.is_empty() {
                column.biome = grid
                    .biome(glam::IVec3::new(x, i32::from(column.top), z))
                    .unwrap_or(PLAINS);
                let at = |y: i32| grid.get(glam::IVec3::new(x, y, z));
                scan_gaps(
                    i as u16,
                    i32::from(column.floor),
                    y0,
                    |y| self.open[usize::from(at(y))],
                    at,
                    &mut gaps,
                );
            }
            cols.push(column);
        }
        let floors: Vec<i32> = cols.iter().map(column_ground).collect();
        if let Some(&top) = floors.iter().max() {
            let (x0, z0) = (cx * 16, cz * 16);
            keep_reached(&mut gaps, &floors, y0, top, |x, y, z| {
                self.open[usize::from(grid.get(glam::IVec3::new(x0 + x as i32, y, z0 + z as i32)))]
            });
        }
        Some((cols, gaps))
    }
}

/// A column's ground for gaps: its floor, or `i32::MIN` when it has no blocks.
fn column_ground(c: &Column) -> i32 {
    if c.is_empty() {
        i32::MIN
    } else {
        i32::from(c.floor)
    }
}

/// Keeps the gaps (`runs`, of one chunk's 256 level-0 columns) that open air reaches
/// (M22 task 4, maintainer: "sky-reached only"): a flood fill through open cells under each
/// column's ground (`floors`), from every such cell beside a column whose ground lies lower
/// (open sky or water there), within the chunk. Enclosed caves are dropped; so is an opening
/// that lies only in the next chunk. `open(x, y, z)` is chunk-local; cells run from `min_y`
/// to `top` (the highest ground).
fn keep_reached(
    runs: &mut Vec<Gap>,
    floors: &[i32],
    min_y: i32,
    top: i32,
    open: impl Fn(usize, i32, usize) -> bool,
) {
    if runs.is_empty() || top < min_y {
        runs.clear();
        return;
    }
    let h = (top - min_y + 1) as usize;
    let idx = |x: usize, y: i32, z: usize| (y - min_y) as usize * 256 + z * 16 + x;
    let gap_cell = |x: usize, y: i32, z: usize| y < floors[z * 16 + x] && open(x, y, z);
    let mut reached = vec![false; 256 * h];
    let mut stack = Vec::new();
    // Seeds: gap cells beside a column whose ground lies below them.
    for g in runs.iter() {
        let (x, z) = (usize::from(g.column) % 16, usize::from(g.column) / 16);
        let neighbours = [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)]
            .into_iter()
            .map(|(dx, dz)| (x as i32 + dx, z as i32 + dz))
            .filter(|(nx, nz)| (0..16).contains(nx) && (0..16).contains(nz))
            .map(|(nx, nz)| floors[nz as usize * 16 + nx as usize]);
        let lowest = neighbours.min().unwrap_or(i32::MAX);
        for y in i32::from(g.lo).max(lowest + 1)..=i32::from(g.hi) {
            reached[idx(x, y, z)] = true;
            stack.push((x, y, z));
        }
    }
    while let Some((x, y, z)) = stack.pop() {
        let mut visit = |nx: usize, ny: i32, nz: usize| {
            let k = idx(nx, ny, nz);
            if !reached[k] && gap_cell(nx, ny, nz) {
                reached[k] = true;
                stack.push((nx, ny, nz));
            }
        };
        if x > 0 {
            visit(x - 1, y, z);
        }
        if x < 15 {
            visit(x + 1, y, z);
        }
        if z > 0 {
            visit(x, y, z - 1);
        }
        if z < 15 {
            visit(x, y, z + 1);
        }
        if y > min_y {
            visit(x, y - 1, z);
        }
        if y < top {
            visit(x, y + 1, z);
        }
    }
    runs.retain(|g| {
        let (x, z) = (usize::from(g.column) % 16, usize::from(g.column) / 16);
        (i32::from(g.lo)..=i32::from(g.hi)).any(|y| reached[idx(x, y, z)])
    });
}

/// Appends column `column`'s gaps under its ground `floor`, down to `bottom` (the lowest
/// block): runs of blocks that are `open`, with the blocks over and under them (`state`).
/// A run reaching `bottom` gets [`AIR`] as its ground.
fn scan_gaps(
    column: u16,
    floor: i32,
    bottom: i32,
    mut open: impl FnMut(i32) -> bool,
    mut state: impl FnMut(i32) -> BlockId,
    out: &mut Vec<Gap>,
) {
    let mut y = floor - 1;
    while y >= bottom {
        if !open(y) {
            y -= 1;
            continue;
        }
        let hi = y;
        while y >= bottom && open(y) {
            y -= 1;
        }
        let lo = y + 1;
        out.push(Gap {
            column,
            hi: hi as i16,
            lo: lo as i16,
            roof: state(hi + 1),
            ground: if lo > bottom { state(lo - 1) } else { AIR },
        });
    }
}

/// One chunk's columns with block states local to the chunk.
pub(crate) struct ParsedFar {
    pub(crate) cx: i32,
    pub(crate) cz: i32,
    pub(crate) level: u8,
    palette: Vec<BlockState>,
    /// Biome names met; columns' `biome` indexes it.
    biomes: Vec<String>,
    /// Columns whose `state`/`floor_state` index `palette`.
    columns: Vec<Column>,
    /// Gaps whose `roof`/`ground` index `palette` (M22 task 4).
    gaps: Vec<Gap>,
    pub(crate) from_blocks: bool,
}

impl ParsedFar {
    /// The columns and gaps with their states and biomes interned into the shared tables.
    pub(crate) fn intern(
        self,
        states: &mut BlockStates,
        biomes: &mut Biomes,
    ) -> Result<(Vec<Column>, Vec<Gap>), WorldError> {
        let ids: Vec<BlockId> = self
            .palette
            .into_iter()
            .map(|s| states.intern(s))
            .collect::<Result<_, _>>()?;
        let biome_ids: Vec<BiomeId> = self.biomes.iter().map(|n| biomes.intern(n)).collect();
        // An empty column stays `Column::EMPTY`, whatever the palette holds, so a column
        // read from disk equals one scanned from blocks.
        let columns = self
            .columns
            .into_iter()
            .map(|c| {
                if c.is_empty() {
                    Column::EMPTY
                } else {
                    Column {
                        state: ids[usize::from(c.state)],
                        floor_state: ids[usize::from(c.floor_state)],
                        biome: biome_ids
                            .get(usize::from(c.biome))
                            .copied()
                            .unwrap_or(PLAINS),
                        ..c
                    }
                }
            })
            .collect();
        let gaps = self
            .gaps
            .into_iter()
            .map(|g| Gap {
                roof: ids[usize::from(g.roof)],
                ground: ids[usize::from(g.ground)],
                ..g
            })
            .collect();
        Ok((columns, gaps))
    }
}

pub(crate) enum FarRead {
    Missing,
    NotFull,
    Failed,
    Parsed(ParsedFar),
}

/// Regions handed to the thread pool at once (progress is reported after each group).
const REGION_GROUP: usize = 64;

/// Reads the far terrain of `area`, leaving out `skip`'s chunks (a detail chunk set).
pub(crate) fn load(
    region_dir: &Path,
    area: &FarArea,
    skip: Option<&ChunkSet>,
    states: &mut BlockStates,
    biomes: &mut Biomes,
    mut progress: impl FnMut(usize, usize),
) -> Result<(FarTerrain, FarStats), WorldError> {
    let regions: Vec<_> = area.chunks_by_region(skip).into_iter().collect();
    let total: usize = regions.iter().map(|(_, c)| c.len()).sum();
    let mut done = 0;
    let mut stats = FarStats::default();
    let mut out = FarTerrain {
        area: *area,
        detail: skip.cloned(),
        chunks: Vec::new(),
        columns: Vec::new(),
        gaps: Vec::new(),
    };
    for group in regions.chunks(REGION_GROUP) {
        let read: Vec<Vec<FarRead>> = group
            .par_iter()
            .map(|(r, chunks)| read_region(region_dir, *r, chunks))
            .collect::<Result<_, _>>()?;
        // In order: intern each chunk's states and append its columns.
        for chunk in read.into_iter().flatten() {
            match chunk {
                FarRead::Missing => stats.missing += 1,
                FarRead::NotFull => stats.not_full += 1,
                FarRead::Failed => stats.failed += 1,
                FarRead::Parsed(p) => {
                    let (cx, cz, level, from_blocks) = (p.cx, p.cz, p.level, p.from_blocks);
                    let (cols, gaps) = p.intern(states, biomes)?;
                    out.push_chunk(cx, cz, level, &cols, &gaps);
                    stats.loaded += 1;
                    stats.from_blocks += usize::from(from_blocks);
                }
            }
            done += 1;
        }
        progress(done, total);
    }
    out.chunks.sort_unstable_by_key(|c| (c.cx, c.cz));
    out.chunks.shrink_to_fit();
    out.columns.shrink_to_fit();
    out.gaps.shrink_to_fit();
    log::info!(
        "far terrain: {} chunks ({} from blocks, {} missing, {} not fully generated, {} failed), {} columns, {} gaps",
        stats.loaded,
        stats.from_blocks,
        stats.missing,
        stats.not_full,
        stats.failed,
        out.columns.len(),
        out.gaps.len()
    );
    Ok((out, stats))
}

/// A chunk read again: its level, columns and gaps.
type ReadAgain = (u8, Vec<Column>, Vec<Gap>);

/// `far` with `chunks` read again (after the game saved them, M22 task 5): chunks outside
/// its area, or in its detail set, are ignored; a chunk now missing or not fully generated
/// is dropped. New block states and biomes are interned into `states` and `biomes`.
pub(crate) fn reload(
    region_dir: &Path,
    far: &FarTerrain,
    chunks: &[(i32, i32)],
    states: &mut BlockStates,
    biomes: &mut Biomes,
) -> Result<FarTerrain, WorldError> {
    let mut by_region: BTreeMap<(i32, i32), Vec<ChunkAt>> = BTreeMap::new();
    for &(cx, cz) in chunks {
        let Some(level) = far.area.level(cx, cz) else {
            continue;
        };
        if far.in_detail(cx, cz) {
            continue;
        }
        by_region
            .entry((cx.div_euclid(32), cz.div_euclid(32)))
            .or_default()
            .push((cx, cz, level));
    }
    let regions: Vec<_> = by_region.into_iter().collect();
    let read: Vec<Vec<FarRead>> = regions
        .par_iter()
        .map(|(r, chunks)| read_region(region_dir, *r, chunks))
        .collect::<Result<_, _>>()?;
    let mut fresh: BTreeMap<(i32, i32), ReadAgain> = BTreeMap::new();
    let mut dropped = std::collections::BTreeSet::new();
    for ((_, asked), got) in regions.iter().zip(read) {
        for (&(cx, cz, _), chunk) in asked.iter().zip(got) {
            match chunk {
                FarRead::Parsed(p) => {
                    let level = p.level;
                    let (cols, gaps) = p.intern(states, biomes)?;
                    fresh.insert((cx, cz), (level, cols, gaps));
                }
                _ => {
                    dropped.insert((cx, cz));
                }
            }
        }
    }
    dropped.extend(fresh.keys().copied());
    let kept = far.chunk_data().filter(|c| !dropped.contains(&(c.0, c.1)));
    let read_again = fresh
        .into_iter()
        .map(|((cx, cz), (l, cols, gaps))| (cx, cz, l, cols, gaps));
    let mut out = FarTerrain::from_chunks_with_gaps(far.area, kept.chain(read_again));
    out.detail = far.detail.clone();
    Ok(out)
}

/// `far` moved to `area` (an area that moves, M22 task 1, decision 4): a chunk that keeps
/// its level or gets a coarser one comes from the columns in hand; a chunk the old detail
/// area held comes from `detail`'s blocks ([`grid_columns`]); only the rest is read. New
/// block states and biomes are interned into `states` and `biomes`. Returns the far
/// terrain and how many chunks were read.
pub(crate) fn moved(
    region_dir: Option<&Path>,
    far: &FarTerrain,
    area: FarArea,
    detail: &crate::BlockGrid,
    states: &mut BlockStates,
    biomes: &mut Biomes,
) -> Result<(FarTerrain, usize), WorldError> {
    let scan = GridScan::new(detail);
    let mut chunks: Vec<ChunkData> = Vec::new();
    let mut to_read: BTreeMap<(i32, i32), Vec<ChunkAt>> = BTreeMap::new();
    let (x0, z0, r) = (area.center.0, area.center.1, area.far_radius);
    for cz in z0 - r..=z0 + r {
        for cx in x0 - r..=x0 + r {
            let Some(level) = area.level(cx, cz) else {
                continue;
            };
            if far.area.level(cx, cz).is_some_and(|old| old <= level) {
                // Read before at this level or a finer one: what it holds stands (a gap
                // stays a gap).
                if let Some((c, cols)) = far.get(cx, cz) {
                    let (cols, gaps) = coarsen(cols, far.gaps(c), c.level, level);
                    chunks.push((cx, cz, level, cols, gaps));
                }
                continue;
            }
            if far.in_detail(cx, cz)
                && let Some((cols, raw)) = scan.chunk(cx, cz)
            {
                if cols.iter().any(|c| !c.is_empty()) {
                    let gaps = downsample_gaps(&cols, &raw, level);
                    chunks.push((cx, cz, level, downsample(&cols, level), gaps));
                }
                continue;
            }
            to_read
                .entry((cx.div_euclid(32), cz.div_euclid(32)))
                .or_default()
                .push((cx, cz, level));
        }
    }
    let read = to_read.values().map(Vec::len).sum();
    if let Some(dir) = region_dir {
        let regions: Vec<_> = to_read.into_iter().collect();
        let parsed: Vec<Vec<FarRead>> = regions
            .par_iter()
            .map(|(r, asked)| read_region(dir, *r, asked))
            .collect::<Result<_, _>>()?;
        for got in parsed {
            for chunk in got {
                if let FarRead::Parsed(p) = chunk {
                    let (cx, cz, level) = (p.cx, p.cz, p.level);
                    let (cols, gaps) = p.intern(states, biomes)?;
                    chunks.push((cx, cz, level, cols, gaps));
                }
            }
        }
    }
    Ok((FarTerrain::from_chunks_with_gaps(area, chunks), read))
}

/// Columns of level `from` (`side(from)²`) and their gaps taken to the coarser level `to`,
/// keeping the highest of each block like [`downsample`] (ties may pick another column than
/// a fresh read, which sees every column) and merging the gaps like [`downsample_gaps`]
/// (from capped gaps, so a coarse gap under a member's fourth span may be missing).
fn coarsen(cols: &[Column], gaps: &[Gap], from: u8, to: u8) -> (Vec<Column>, Vec<Gap>) {
    if to <= from {
        return (cols.to_vec(), gaps.to_vec());
    }
    let (n_in, n, step) = (side(from), side(to), 1usize << (to - from));
    let mut out = Vec::with_capacity(n * n);
    let mut out_gaps = Vec::new();
    for bz in 0..n {
        for bx in 0..n {
            let members: Vec<(Column, &[Gap])> = (bz * step..(bz + 1) * step)
                .flat_map(|z| (bx * step..(bx + 1) * step).map(move |x| z * n_in + x))
                .map(|i| (cols[i], column_gaps(gaps, i)))
                .collect();
            let best = highest(members.iter().map(|m| m.0));
            if to <= GAP_LEVEL {
                let column = (bz * n + bx) as u16;
                out_gaps.extend(merge_gaps(&members, &best, 1 << to, column));
            }
            out.push(best);
        }
    }
    (out, out_gaps)
}

/// The highest column (the first one on ties; [`Column::EMPTY`] if all are empty).
fn highest(cols: impl IntoIterator<Item = Column>) -> Column {
    let mut best = Column::EMPTY;
    for c in cols {
        if best.is_empty() || (!c.is_empty() && c.top > best.top) {
            best = c;
        }
    }
    best
}

/// The gaps of level-`level` columns from 256 level-0 columns and every gap under their
/// grounds (`raw`, by column and from the top down): each `2ⁿ × 2ⁿ` block is open where all
/// its columns are ([`merge_gaps`] under the highest one's ground). None past
/// [`GAP_LEVEL`].
fn downsample_gaps(full: &[Column], raw: &[Gap], level: u8) -> Vec<Gap> {
    if level > GAP_LEVEL {
        return Vec::new();
    }
    let (n, step) = (side(level), 1usize << level);
    let mut out = Vec::new();
    for bz in 0..n {
        for bx in 0..n {
            let members: Vec<(Column, &[Gap])> = (bz * step..(bz + 1) * step)
                .flat_map(|z| (bx * step..(bx + 1) * step).map(move |x| z * 16 + x))
                .map(|i| (full[i], column_gaps(raw, i)))
                .collect();
            let best = highest(members.iter().map(|m| m.0));
            out.extend(merge_gaps(
                &members,
                &best,
                step as i32,
                (bz * n + bx) as u16,
            ));
        }
    }
    out
}

/// One coarse column's gaps (M22 task 4): open where every member column is open (above
/// its own ground a member is open), under the ground of `chosen` (the highest member).
/// Gaps lower than `width` blocks are filled; the first [`MAX_GAPS`] from the top are kept.
/// The roof and ground blocks come from the member whose gap or ground bounds the gap.
fn merge_gaps(members: &[(Column, &[Gap])], chosen: &Column, width: i32, column: u16) -> Vec<Gap> {
    if chosen.is_empty() {
        return Vec::new();
    }
    let top = i32::from(chosen.floor) - 1;
    // Each member's open runs (hi, lo), from the top down; lo = i32::MIN: to the bottom.
    let runs_of = |(c, gaps): &(Column, &[Gap])| -> Vec<(i32, i32)> {
        if c.is_empty() {
            return vec![(top, i32::MIN)];
        }
        let mut v = Vec::with_capacity(gaps.len() + 1);
        let f = i32::from(c.floor);
        if f < top {
            v.push((top, f + 1));
        }
        for g in gaps.iter() {
            let hi = i32::from(g.hi).min(top);
            let lo = if g.has_ground() {
                i32::from(g.lo)
            } else {
                i32::MIN
            };
            if hi >= lo {
                v.push((hi, lo));
            }
        }
        v
    };
    let mut runs = runs_of(&members[0]);
    for m in &members[1..] {
        if runs.is_empty() {
            break;
        }
        runs = intersect(&runs, &runs_of(m));
    }
    let bottom = members
        .iter()
        .flat_map(|m| m.1.iter())
        .filter(|g| !g.has_ground())
        .map(|g| i32::from(g.lo))
        .min()
        .unwrap_or(-64);
    let surface = |c: &Column| if c.is_wet() { c.floor_state } else { c.state };
    let mut out = Vec::new();
    for (hi, lo) in runs {
        let reaches_bottom = lo == i32::MIN;
        let lo = if reaches_bottom { bottom } else { lo };
        if hi - lo + 1 < width {
            continue;
        }
        let roof = members
            .iter()
            .find_map(|(c, gaps)| {
                if c.is_empty() {
                    None
                } else if i32::from(c.floor) == hi + 1 {
                    Some(surface(c))
                } else {
                    gaps.iter().find(|g| i32::from(g.hi) == hi).map(|g| g.roof)
                }
            })
            .unwrap_or_else(|| surface(chosen));
        let ground = if reaches_bottom {
            AIR
        } else {
            members
                .iter()
                .find_map(|(c, gaps)| {
                    if c.is_empty() {
                        None
                    } else if i32::from(c.floor) == lo - 1 {
                        Some(surface(c))
                    } else {
                        gaps.iter()
                            .find(|g| g.has_ground() && i32::from(g.lo) == lo)
                            .map(|g| g.ground)
                    }
                })
                .unwrap_or_else(|| surface(chosen))
        };
        out.push(Gap {
            column,
            hi: hi as i16,
            lo: lo as i16,
            roof,
            ground,
        });
        if out.len() == MAX_GAPS {
            break;
        }
    }
    out
}

/// The overlap of two lists of runs `(hi, lo)`, each sorted from the top down.
fn intersect(a: &[(i32, i32)], b: &[(i32, i32)]) -> Vec<(i32, i32)> {
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < a.len() && j < b.len() {
        let hi = a[i].0.min(b[j].0);
        let lo = a[i].1.max(b[j].1);
        if hi >= lo {
            out.push((hi, lo));
        }
        if a[i].1 > b[j].1 {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// Reads and parses one region's far chunks, one after another (regions run in parallel).
fn read_region(
    region_dir: &Path,
    (rx, rz): (i32, i32),
    chunks: &[ChunkAt],
) -> Result<Vec<FarRead>, WorldError> {
    let path = region_dir.join(format!("r.{rx}.{rz}.mca"));
    let mut region = match File::open(&path) {
        Ok(f) => match fastanvil::Region::from_stream(f) {
            Ok(r) => Some(r),
            Err(e) => {
                log::warn!("{}: {e}", path.display());
                None
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // No region file: every chunk is missing (no per-chunk work for empty space).
            return Ok(chunks.iter().map(|_| FarRead::Missing).collect());
        }
        Err(e) => return Err(e.into()),
    };
    Ok(chunks
        .iter()
        .map(|&(cx, cz, level)| {
            match region
                .as_mut()
                .map(|r| crate::region::read_chunk(r, region_dir, cx, cz))
            {
                // The file exists but its header is unreadable (logged above).
                None => FarRead::Failed,
                Some(Ok(None)) => FarRead::Missing,
                Some(Err(e)) => {
                    log::warn!("chunk {cx},{cz} in {}: {e}", path.display());
                    FarRead::Failed
                }
                Some(Ok(Some(bytes))) => parse_read(cx, cz, level, &bytes, true),
            }
        })
        .collect())
}

/// Parses one saved chunk `(cx, cz)` into its columns at `level`, and with `gaps` (and
/// `level` ≤ [`GAP_LEVEL`]) their gaps.
pub(crate) fn parse_read(cx: i32, cz: i32, level: u8, bytes: &[u8], gaps: bool) -> FarRead {
    match parse_chunk(bytes, level, gaps) {
        Ok(Some((palette, biomes, columns, gaps, from_blocks))) => FarRead::Parsed(ParsedFar {
            cx,
            cz,
            level,
            palette,
            biomes,
            columns,
            gaps,
            from_blocks,
        }),
        Ok(None) => FarRead::NotFull,
        Err(msg) => {
            // An empty message was logged already (legacy chunks).
            if !msg.is_empty() {
                log::warn!("far chunk {cx},{cz}: {msg}");
            }
            FarRead::Failed
        }
    }
}

/// A parsed chunk: local palette, local biome names, columns and gaps at `level`, whether it
/// was read from blocks.
type ChunkColumns = (Vec<BlockState>, Vec<String>, Vec<Column>, Vec<Gap>, bool);

/// Parses one chunk's columns at `level`; `Ok(None)` if it isn't fully generated. A 1.13–1.17
/// chunk is converted first ([`crate::legacy`]); its problems are logged at debug level and
/// come back as an empty message (the detail loader warns about them).
fn parse_chunk(bytes: &[u8], level: u8, gaps: bool) -> Result<Option<ChunkColumns>, String> {
    let chunk: RawFarChunk<'_> = fastnbt::from_bytes(bytes).map_err(|e| format!("bad NBT: {e}"))?;
    if let Some(legacy) = &chunk.level {
        return match crate::legacy::modernize(legacy, chunk.data_version) {
            Ok(modern) => parse_chunk(&modern, level, gaps),
            Err(e) => {
                log::debug!("far chunk: {e:?}");
                Err(String::new())
            }
        };
    }
    if chunk.status.as_deref() != Some("minecraft:full") {
        return Ok(None);
    }
    let min_section = chunk
        .y_pos
        .or_else(|| chunk.sections.iter().map(|s| i32::from(s.y)).min())
        .unwrap_or(-4);
    let mut cols = ChunkReader::new(&chunk.sections);
    let heights = chunk.heightmaps.as_ref().and_then(|h| {
        Some((
            heightmap(h.motion_blocking.as_ref()?)?,
            heightmap(h.ocean_floor.as_ref()?)?,
        ))
    });
    let from_blocks = heights.is_none();
    let full: Vec<Column> = match heights {
        Some((top, floor)) => (0..256)
            .map(|i| {
                let (x, z) = (i % 16, i / 16);
                cols.column_from_heights(x, z, min_section * 16, top[i], floor[i])
            })
            .collect::<Result<_, _>>()?,
        None => (0..256)
            .map(|i| cols.column_from_blocks(i % 16, i / 16))
            .collect::<Result<_, _>>()?,
    };
    let mut full = full;
    for (i, col) in full.iter_mut().enumerate() {
        col.biome = if col.is_empty() {
            cols.plains()
        } else {
            cols.biome(i % 16, i32::from(col.top), i / 16)
        };
    }
    let gaps = if gaps && level <= GAP_LEVEL {
        let raw = cols.gaps(&full, min_section * 16)?;
        downsample_gaps(&full, &raw, level)
    } else {
        Vec::new()
    };
    Ok(Some((
        cols.palette,
        cols.biome_names,
        downsample(&full, level),
        gaps,
        from_blocks,
    )))
}

/// Keeps the highest column of each `2ⁿ × 2ⁿ` block (the first one on ties).
fn downsample(full: &[Column], level: u8) -> Vec<Column> {
    if level == 0 {
        return full.to_vec();
    }
    let (n, step) = (side(level), 1usize << level);
    let mut out = Vec::with_capacity(n * n);
    for bz in 0..n {
        for bx in 0..n {
            out.push(highest((bz * step..(bz + 1) * step).flat_map(|z| {
                (bx * step..(bx + 1) * step).map(move |x| full[z * 16 + x])
            })));
        }
    }
    out
}

/// Decodes a heightmap: 256 values packed without spanning longs; the bits per value
/// follow from the array's length (9 bits in 37 longs for −64…319). `None` if malformed.
fn heightmap(data: &fastnbt::borrow::LongArray<'_>) -> Option<[u16; 256]> {
    let longs: Vec<i64> = data.iter().collect();
    if longs.is_empty() {
        return None;
    }
    let per_long = 256usize.div_ceil(longs.len());
    let bits = 64 / per_long;
    if bits == 0 || 256usize.div_ceil(per_long) != longs.len() {
        return None;
    }
    let mask = (1u64 << bits) - 1;
    let mut out = [0u16; 256];
    for (i, o) in out.iter_mut().enumerate() {
        *o = ((longs[i / per_long] as u64 >> ((i % per_long) * bits)) & mask) as u16;
    }
    Some(out)
}

/// Looks up single blocks of a chunk's sections, collecting the states it meets.
struct ChunkReader<'s, 'a> {
    sections: BTreeMap<i32, &'s RawFarSection<'a>>,
    /// Every section, with or without block states (biome lookups).
    all: BTreeMap<i32, &'s RawFarSection<'a>>,
    /// Local states met so far, and their (section y, palette index).
    palette: Vec<BlockState>,
    seen: BTreeMap<(i32, u16), u16>,
    /// Each section's packed data, copied out of the NBT once.
    longs: BTreeMap<i32, Vec<i64>>,
    /// Unpacked sections (only for chunks without heightmaps).
    unpacked: BTreeMap<i32, Box<[u16; 4096]>>,
    /// Biome names met, in order; [`ChunkReader::biome`] returns indices into it.
    biome_names: Vec<String>,
    /// Each section's decoded biomes (local ids), `None` without biome data.
    biome_sections: BTreeMap<i32, Option<crate::BiomeSection>>,
}

impl<'s, 'a> ChunkReader<'s, 'a> {
    fn new(sections: &'s [RawFarSection<'a>]) -> Self {
        let mut reader = Self {
            all: sections.iter().map(|s| (i32::from(s.y), s)).collect(),
            sections: sections
                .iter()
                .filter(|s| {
                    s.block_states
                        .as_ref()
                        .is_some_and(|b| !b.palette.is_empty())
                })
                .map(|s| (i32::from(s.y), s))
                .collect(),
            palette: Vec::new(),
            seen: BTreeMap::new(),
            longs: BTreeMap::new(),
            unpacked: BTreeMap::new(),
            biome_names: Vec::new(),
            biome_sections: BTreeMap::new(),
        };
        // Air is local id 0, as [`AIR`] is in the shared table: gaps merged in local ids
        // tell a gap reaching the bottom by it.
        reader.local(i32::MIN, None);
        reader
    }

    /// Local biome index (into `biome_names`) at chunk-local `(x, y, z)`. A section without
    /// biome data (or with bad data, logged) gives plains.
    fn biome(&mut self, x: usize, y: i32, z: usize) -> BiomeId {
        let sy = y.div_euclid(16);
        if !self.biome_sections.contains_key(&sy) {
            let decoded = self.all.get(&sy).and_then(|sec| {
                let raw = sec.biomes.as_ref().filter(|b| !b.palette.is_empty())?;
                let ids: Vec<BiomeId> = raw
                    .palette
                    .iter()
                    .map(|n| {
                        let pos = self.biome_names.iter().position(|m| m == n);
                        pos.unwrap_or_else(|| {
                            self.biome_names.push(n.clone());
                            self.biome_names.len() - 1
                        }) as BiomeId
                    })
                    .collect();
                let data: Option<Vec<i64>> = raw.data.as_ref().map(|d| d.iter().collect());
                crate::BiomeSection::decode(&ids, data.as_deref())
                    .map_err(|msg| log::warn!("far section {sy}: {msg}"))
                    .ok()
            });
            self.biome_sections.insert(sy, decoded);
        }
        match &self.biome_sections[&sy] {
            Some(s) => s.get(x, y.rem_euclid(16) as usize, z),
            None => self.plains(),
        }
    }

    /// Local index of `minecraft:plains`.
    fn plains(&mut self) -> BiomeId {
        let pos = self
            .biome_names
            .iter()
            .position(|n| n == "minecraft:plains");
        pos.unwrap_or_else(|| {
            self.biome_names.push("minecraft:plains".into());
            self.biome_names.len() - 1
        }) as BiomeId
    }

    /// Section `sy`'s packed data (`None` without data).
    fn longs(&mut self, sy: i32) -> Option<&[i64]> {
        if !self.longs.contains_key(&sy) {
            let data = self
                .sections
                .get(&sy)?
                .block_states
                .as_ref()?
                .data
                .as_ref()?;
            self.longs.insert(sy, data.iter().collect());
        }
        self.longs.get(&sy).map(Vec::as_slice)
    }

    /// Local id of the block at chunk-local `(x, y, z)` (air outside saved sections).
    fn block(&mut self, x: usize, y: i32, z: usize) -> Result<u16, String> {
        let sy = y.div_euclid(16);
        let Some(&sec) = self.sections.get(&sy) else {
            return Ok(self.local(sy, None));
        };
        let sec: &'s RawFarSection<'a> = sec;
        let bs = sec.block_states.as_ref().expect("filtered");
        let k = ((y.rem_euclid(16) as usize) << 8) | (z << 4) | x;
        let index = if bs.palette.len() == 1 {
            0
        } else {
            let data = self
                .longs(sy)
                .ok_or_else(|| format!("section {sy} has no data"))?;
            index_at(data, bs.palette.len(), k)
                .ok_or_else(|| format!("section {sy} data malformed"))?
        };
        let entry = bs
            .palette
            .get(usize::from(index))
            .ok_or_else(|| format!("section {sy} index {index} out of palette"))?;
        Ok(self.local(sy, Some((index, entry))))
    }

    /// The local id for palette entry `index` of section `sy` (`None` = air).
    fn local(&mut self, sy: i32, entry: Option<(u16, &PaletteEntry)>) -> u16 {
        let key = (sy, entry.map_or(u16::MAX, |(i, _)| i));
        if let Some(&id) = self.seen.get(&key) {
            return id;
        }
        let state = entry.map_or_else(|| BlockState::new("minecraft:air"), |(_, e)| e.to_state());
        let id = match self.palette.iter().position(|s| *s == state) {
            Some(i) => i as u16,
            None => {
                self.palette.push(state);
                (self.palette.len() - 1) as u16
            }
        };
        self.seen.insert(key, id);
        id
    }

    /// Every gap under the grounds of the chunk's 256 level-0 columns (M22 task 4; not yet
    /// merged or capped), by column and from the top down; `min_y` is the lowest block.
    /// Unsaved sections count as air.
    fn gaps(&mut self, cols: &[Column], min_y: i32) -> Result<Vec<Gap>, String> {
        // Which cells a gap passes through, per section (None: no open block).
        let mut open: BTreeMap<i32, Option<Box<[bool; 4096]>>> = BTreeMap::new();
        let top = cols
            .iter()
            .filter(|c| !c.is_empty())
            .map(|c| i32::from(c.floor))
            .max();
        let Some(top) = top else {
            return Ok(Vec::new());
        };
        for sy in min_y.div_euclid(16)..=top.div_euclid(16) {
            let Some(&sec) = self.sections.get(&sy) else {
                continue; // unsaved: all open
            };
            let sec: &'s RawFarSection<'a> = sec;
            let bs = sec.block_states.as_ref().expect("filtered");
            let flags: Vec<bool> = bs.palette.iter().map(|e| is_open(e.name())).collect();
            if !flags.iter().any(|&f| f) {
                open.insert(sy, None);
                continue;
            }
            let mut cells = Box::new([flags[0]; 4096]);
            if flags.len() > 1 {
                let data = self
                    .longs(sy)
                    .ok_or_else(|| format!("section {sy} has no data"))?;
                if !for_each_index(data, flags.len(), |k, i| {
                    cells[k] = flags.get(usize::from(i)).copied().unwrap_or(false)
                }) {
                    return Err(format!("section {sy} data malformed"));
                }
            }
            open.insert(sy, Some(cells));
        }
        let is_open_at = |x: usize, y: i32, z: usize| -> bool {
            match open.get(&y.div_euclid(16)) {
                None => true,
                Some(None) => false,
                Some(Some(cells)) => cells[((y.rem_euclid(16) as usize) << 8) | (z << 4) | x],
            }
        };
        let mut runs = Vec::new();
        for (i, c) in cols.iter().enumerate() {
            if c.is_empty() {
                continue;
            }
            let (x, z) = (i % 16, i / 16);
            scan_gaps(
                i as u16,
                i32::from(c.floor),
                min_y,
                |y| is_open_at(x, y, z),
                |_| AIR,
                &mut runs,
            );
        }
        let floors: Vec<i32> = cols.iter().map(column_ground).collect();
        keep_reached(&mut runs, &floors, min_y, top, is_open_at);
        let air = self.local(i32::MIN, None);
        for g in &mut runs {
            let (x, z) = (usize::from(g.column) % 16, usize::from(g.column) / 16);
            g.roof = self.block(x, i32::from(g.hi) + 1, z)?;
            g.ground = if i32::from(g.lo) > min_y {
                self.block(x, i32::from(g.lo) - 1, z)?
            } else {
                air
            };
        }
        Ok(runs)
    }

    /// A column from heightmap values (`0` = no block; else the block's y − `min_y` + 1).
    fn column_from_heights(
        &mut self,
        x: usize,
        z: usize,
        min_y: i32,
        top: u16,
        floor: u16,
    ) -> Result<Column, String> {
        if top == 0 {
            return Ok(Column::EMPTY);
        }
        let top_y = min_y + i32::from(top) - 1;
        let state = self.block(x, top_y, z)?;
        let floor_y = min_y + i32::from(floor) - 1;
        if floor == 0 || floor_y >= top_y {
            // Dry, or only water down to the bottom: no ground to show under it.
            return Ok(Column {
                top: top_y as i16,
                state,
                floor: top_y as i16,
                floor_state: self.local(i32::MIN, None),
                biome: PLAINS,
            });
        }
        Ok(Column {
            top: top_y as i16,
            state,
            floor: floor_y as i16,
            floor_state: self.block(x, floor_y, z)?,
            biome: PLAINS,
        })
    }

    /// A column found by scanning the blocks downwards: the highest non-air block, and
    /// under fluids the highest block that isn't a fluid (an approximation of the
    /// heightmaps, which also skip plants and other blocks that don't stop motion).
    fn column_from_blocks(&mut self, x: usize, z: usize) -> Result<Column, String> {
        let ys: Vec<i32> = self.sections.keys().rev().copied().collect();
        let mut top: Option<(i32, u16)> = None;
        for sy in ys {
            if !self.unpacked.contains_key(&sy) {
                let len = self.sections[&sy]
                    .block_states
                    .as_ref()
                    .expect("filtered")
                    .palette
                    .len();
                let mut out = Box::new([0u16; 4096]);
                if len > 1 {
                    let data = self
                        .longs(sy)
                        .ok_or_else(|| format!("section {sy} has no data"))?;
                    if !for_each_index(data, len, |k, i| out[k] = i) {
                        return Err(format!("section {sy} data malformed"));
                    }
                }
                self.unpacked.insert(sy, out);
            }
            for ly in (0..16).rev() {
                let index = self.unpacked[&sy][(ly << 8) | (z << 4) | x];
                let sec: &'s RawFarSection<'a> = self.sections[&sy];
                let bs = sec.block_states.as_ref().expect("filtered");
                let entry = bs
                    .palette
                    .get(usize::from(index))
                    .ok_or_else(|| format!("section {sy} index {index} out of palette"))?;
                let name = entry.name();
                if is_air(name) {
                    continue;
                }
                let y = sy * 16 + ly as i32;
                let id = self.local(sy, Some((index, entry)));
                match top {
                    None if is_fluid(name) => top = Some((y, id)),
                    None => {
                        let air = self.local(i32::MIN, None);
                        return Ok(Column {
                            top: y as i16,
                            state: id,
                            floor: y as i16,
                            floor_state: air,
                            biome: PLAINS,
                        });
                    }
                    Some(_) if is_fluid(name) => {}
                    Some((ty, tid)) => {
                        return Ok(Column {
                            top: ty as i16,
                            state: tid,
                            floor: y as i16,
                            floor_state: id,
                            biome: PLAINS,
                        });
                    }
                }
            }
        }
        // Only fluid down to the bottom, or nothing at all.
        let air = self.local(i32::MIN, None);
        Ok(match top {
            Some((ty, tid)) => Column {
                top: ty as i16,
                state: tid,
                floor: ty as i16,
                floor_state: air,
                biome: PLAINS,
            },
            None => Column::EMPTY,
        })
    }
}

fn is_air(name: &str) -> bool {
    matches!(
        name,
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    )
}

/// Whether a far gap passes through a block (M22 task 4): air, and blocks that don't stop
/// motion (plants, torches, signs, rails and the like; a name-based approximation of the
/// game's `MOTION_BLOCKING` rule). Fluids, leaves and every other block are solid.
fn is_open(name: &str) -> bool {
    let id = name.strip_prefix("minecraft:").unwrap_or(name);
    if is_air(name) {
        return true;
    }
    const EXACT: &[&str] = &[
        "grass",
        "short_grass",
        "tall_grass",
        "fern",
        "large_fern",
        "dead_bush",
        "dandelion",
        "poppy",
        "blue_orchid",
        "allium",
        "azure_bluet",
        "oxeye_daisy",
        "cornflower",
        "lily_of_the_valley",
        "wither_rose",
        "torchflower",
        "sunflower",
        "lilac",
        "rose_bush",
        "peony",
        "pink_petals",
        "wildflowers",
        "leaf_litter",
        "bush",
        "firefly_bush",
        "short_dry_grass",
        "tall_dry_grass",
        "pitcher_plant",
        "brown_mushroom",
        "red_mushroom",
        "crimson_fungus",
        "warped_fungus",
        "crimson_roots",
        "warped_roots",
        "nether_sprouts",
        "sugar_cane",
        "wheat",
        "carrots",
        "potatoes",
        "beetroots",
        "sweet_berry_bush",
        "torchflower_crop",
        "pitcher_crop",
        "nether_wart",
        "melon_stem",
        "pumpkin_stem",
        "attached_melon_stem",
        "attached_pumpkin_stem",
        "vine",
        "glow_lichen",
        "sculk_vein",
        "hanging_roots",
        "spore_blossom",
        "cave_vines",
        "cave_vines_plant",
        "weeping_vines",
        "weeping_vines_plant",
        "twisting_vines",
        "twisting_vines_plant",
        "small_dripleaf",
        "cobweb",
        "snow",
        "ladder",
        "lever",
        "tripwire",
        "tripwire_hook",
        "redstone_wire",
        "redstone_torch",
        "redstone_wall_torch",
        "repeater",
        "comparator",
        "fire",
        "soul_fire",
        "structure_void",
        "light",
        "resin_clump",
    ];
    EXACT.contains(&id)
        || id.ends_with("_sapling")
        || id.ends_with("torch")
        || id.ends_with("_sign")
        || id.ends_with("_banner")
        || id.ends_with("_button")
        || id.ends_with("_pressure_plate")
        || id.ends_with("_tulip")
        || id.ends_with("rail")
        || id.ends_with("_propagule")
}

fn is_fluid(name: &str) -> bool {
    matches!(
        name,
        "minecraft:water" | "minecraft:lava" | "minecraft:bubble_column"
    )
}

/// The palette index at position `k` of a section's packed data (layout as
/// [`for_each_index`]), or `None` if the data has the wrong length.
fn index_at(data: &[i64], palette_len: usize, k: usize) -> Option<u16> {
    let bits = (usize::BITS - (palette_len - 1).leading_zeros()).max(4) as usize;
    let per_long = 64 / bits;
    if data.len() != 4096usize.div_ceil(per_long) {
        return None;
    }
    let word = data[k / per_long] as u64;
    Some(((word >> ((k % per_long) * bits)) & ((1u64 << bits) - 1)) as u16)
}

#[derive(Deserialize)]
struct RawFarChunk<'a> {
    #[serde(rename = "DataVersion")]
    data_version: Option<i32>,
    /// 1.13–1.17 chunks keep everything in here.
    #[serde(rename = "Level")]
    level: Option<fastnbt::Value>,
    #[serde(rename = "Status")]
    status: Option<String>,
    #[serde(rename = "yPos")]
    y_pos: Option<i32>,
    #[serde(rename = "Heightmaps", borrow)]
    heightmaps: Option<RawHeightmaps<'a>>,
    #[serde(default, borrow)]
    sections: Vec<RawFarSection<'a>>,
}

#[derive(Deserialize)]
struct RawHeightmaps<'a> {
    #[serde(rename = "MOTION_BLOCKING", borrow)]
    motion_blocking: Option<fastnbt::borrow::LongArray<'a>>,
    #[serde(rename = "OCEAN_FLOOR", borrow)]
    ocean_floor: Option<fastnbt::borrow::LongArray<'a>>,
}

#[derive(Deserialize)]
struct RawFarSection<'a> {
    #[serde(rename = "Y")]
    y: i8,
    #[serde(borrow)]
    block_states: Option<RawFarBlockStates<'a>>,
    #[serde(borrow)]
    biomes: Option<RawFarBiomes<'a>>,
}

#[derive(Deserialize)]
struct RawFarBiomes<'a> {
    #[serde(default)]
    palette: Vec<String>,
    #[serde(borrow)]
    data: Option<fastnbt::borrow::LongArray<'a>>,
}

#[derive(Deserialize)]
struct RawFarBlockStates<'a> {
    palette: Vec<PaletteEntry>,
    #[serde(borrow)]
    data: Option<fastnbt::borrow::LongArray<'a>>,
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::level::tests::compound;
    use crate::load::tests::{pack, s, section, write_region};
    use fastnbt::{LongArray, Value};

    #[test]
    fn levels_double_outwards() {
        let levels: Vec<u8> = [1, 16, 17, 48, 49, 112, 113, 240, 241, 10_000]
            .map(level_for_offset)
            .to_vec();
        assert_eq!(levels, [0, 0, 1, 1, 2, 2, 3, 3, 4, 4]);
        assert_eq!((side(0), side(2), side(MAX_LEVEL)), (16, 4, 1));

        let area = FarArea {
            center: (10, -5),
            detail_radius: 8,
            far_radius: 64,
        };
        assert_eq!(area.level(10, -5), None, "detail area");
        assert_eq!(area.level(18, -5), None, "detail edge");
        assert_eq!(area.level(19, 3), Some(0), "first far ring");
        assert_eq!(area.level(10 + 8 + 17, -5), Some(1));
        assert_eq!(
            area.level(10 + 64, -5 - 64),
            Some(2),
            "far corner, offset 56"
        );
        assert_eq!(area.level(10 + 65, -5), None, "beyond the far radius");
        assert_eq!(area.chunk_count(), 129 * 129 - 17 * 17);
        let all = FarArea {
            detail_radius: -1,
            ..area
        };
        assert_eq!(
            all.level(10, -5),
            Some(0),
            "no detail area: the centre is far"
        );
        assert_eq!(all.chunk_count(), 129 * 129);
        let none = FarArea {
            far_radius: 4,
            ..area
        };
        assert_eq!(none.chunk_count(), 0);
        assert!(none.chunks_by_region(None).is_empty());
    }

    /// Packs 256 heightmap values like the game: `bits` per value, no spanning.
    fn heights(values: &[u16; 256], bits: usize) -> Vec<i64> {
        let per_long = 64 / bits;
        let mut out = vec![0u64; 256usize.div_ceil(per_long)];
        for (i, &v) in values.iter().enumerate() {
            out[i / per_long] |= u64::from(v) << ((i % per_long) * bits);
        }
        out.into_iter().map(|w| w as i64).collect()
    }

    #[test]
    fn heightmaps_decode_with_the_bits_their_length_implies() {
        let values: [u16; 256] = std::array::from_fn(|i| (i * 2) as u16 % 384);
        let packed = heights(&values, 9);
        assert_eq!(packed.len(), 37);
        let bytes = fastnbt::to_bytes(&compound(vec![(
            "h",
            Value::LongArray(LongArray::new(packed)),
        )]))
        .unwrap();
        #[derive(Deserialize)]
        struct H<'a> {
            #[serde(borrow)]
            h: fastnbt::borrow::LongArray<'a>,
        }
        let h: H<'_> = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(heightmap(&h.h), Some(values));
    }

    /// Chunk-local block names of the handmade chunk, `y` absolute:
    /// - x < 8: stone at y 48–50, water 51–62 (top 62 water, floor 50 stone);
    /// - x ≥ 8: sand at y 48–55 (dry, top 55), except (15, 15): no blocks;
    /// - an oak log at (3, 85, 3) above the water.
    fn block(x: usize, y: i32, z: usize) -> &'static str {
        if (x, y, z) == (3, 85, 3) {
            "minecraft:oak_log"
        } else if (x, z) == (15, 15) {
            "minecraft:air"
        } else if x < 8 && (48..=50).contains(&y) {
            "minecraft:stone"
        } else if x < 8 && (51..=62).contains(&y) {
            "minecraft:water"
        } else if x >= 8 && (48..=55).contains(&y) {
            "minecraft:sand"
        } else {
            "minecraft:air"
        }
    }

    /// The handmade chunk's NBT, with or without heightmaps.
    pub(crate) fn handmade_chunk(with_heightmaps: bool) -> Vec<u8> {
        let mut sections = Vec::new();
        for sy in [3i8, 5] {
            let names = [
                "minecraft:air",
                "minecraft:stone",
                "minecraft:water",
                "minecraft:sand",
                "minecraft:oak_log",
            ];
            let idx: [u16; 4096] = std::array::from_fn(|k| {
                let (x, z, y) = (k & 15, (k >> 4) & 15, i32::from(sy) * 16 + (k >> 8) as i32);
                names.iter().position(|n| *n == block(x, y, z)).unwrap() as u16
            });
            let palette = Value::List(names.iter().map(|n| s(n)).collect());
            let mut sec = section(sy, palette, Some(pack(&idx, names.len())));
            // Biomes: section 3 ocean at x < 8 (cells 0, 1), else beach; section 5 forest.
            let biomes = if sy == 3 {
                let cells: [u16; 64] = std::array::from_fn(|k| u16::from(k % 4 >= 2));
                compound(vec![
                    (
                        "palette",
                        Value::List(vec![s("minecraft:ocean"), s("minecraft:beach")]),
                    ),
                    (
                        "data",
                        Value::LongArray(LongArray::new(crate::biome::pack(&cells, 2))),
                    ),
                ])
            } else {
                compound(vec![("palette", Value::List(vec![s("minecraft:forest")]))])
            };
            if let Value::Compound(c) = &mut sec {
                c.insert("biomes".into(), biomes);
            }
            sections.push(sec);
        }
        // An all-air section on top, as the game saves them.
        sections.push(section(10, Value::List(vec![s("minecraft:air")]), None));
        let mut entries = vec![
            ("Status", s("minecraft:full")),
            ("DataVersion", Value::Int(5023)),
            ("yPos", Value::Int(-4)),
            ("sections", Value::List(sections)),
        ];
        if with_heightmaps {
            let (mut mb, mut of) = ([0u16; 256], [0u16; 256]);
            for i in 0..256 {
                let (x, z) = (i % 16, i / 16);
                let solid = |y: i32| !matches!(block(x, y, z), "minecraft:air");
                let ground = |y: i32| solid(y) && block(x, y, z) != "minecraft:water";
                let h = |f: &dyn Fn(i32) -> bool| {
                    (-64..320)
                        .rev()
                        .find(|&y| f(y))
                        .map_or(0, |y| (y + 65) as u16)
                };
                mb[i] = h(&solid);
                of[i] = h(&ground);
            }
            entries.push((
                "Heightmaps",
                compound(vec![
                    (
                        "MOTION_BLOCKING",
                        Value::LongArray(LongArray::new(heights(&mb, 9))),
                    ),
                    (
                        "OCEAN_FLOOR",
                        Value::LongArray(LongArray::new(heights(&of, 9))),
                    ),
                    // Present in real saves, not read.
                    (
                        "WORLD_SURFACE",
                        Value::LongArray(LongArray::new(heights(&mb, 9))),
                    ),
                ]),
            ));
        }
        fastnbt::to_bytes(&compound(entries)).unwrap()
    }

    fn handmade_region(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("aktis-lod-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let partial = fastnbt::to_bytes(&compound(vec![
            ("Status", s("minecraft:features")),
            ("sections", Value::List(vec![])),
        ]))
        .unwrap();
        write_region(
            &dir,
            0,
            0,
            &[
                ((0, 0), handmade_chunk(true)),
                ((1, 0), handmade_chunk(false)),
                ((2, 0), partial),
                ((3, 0), vec![1, 2, 3, 4]),
            ],
        );
        dir
    }

    fn name(states: &BlockStates, id: BlockId) -> &str {
        &states.get(id).name
    }

    #[test]
    fn columns_come_from_heightmaps_and_from_blocks_alike() {
        let dir = handmade_region("columns");
        let area = FarArea {
            center: (0, 0),
            detail_radius: -1,
            far_radius: 4,
        };
        let mut states = BlockStates::default();
        let mut biomes = Biomes::default();
        let mut calls = Vec::new();
        let (far, stats) = load(&dir, &area, None, &mut states, &mut biomes, |d, t| {
            calls.push((d, t))
        })
        .unwrap();
        assert_eq!(
            stats,
            FarStats {
                loaded: 2,
                from_blocks: 1,
                missing: 81 - 4,
                not_full: 1,
                failed: 1,
            }
        );
        assert_eq!(calls.last(), Some(&(81, 81)));
        assert_eq!(far.chunks().len(), 2);
        let (a, cols) = far.get(0, 0).unwrap();
        assert_eq!((a.level, cols.len()), (0, 256));
        let at = |x: usize, z: usize| cols[z * 16 + x];
        let wet = at(2, 9);
        assert_eq!((wet.top, wet.floor), (62, 50));
        assert_eq!(name(&states, wet.state), "minecraft:water");
        assert_eq!(name(&states, wet.floor_state), "minecraft:stone");
        assert!(wet.is_wet());
        let biome = |c: Column| biomes.name(c.biome).to_owned();
        assert_eq!(biome(wet), "minecraft:ocean");
        assert_eq!(biome(at(12, 0)), "minecraft:beach");
        assert_eq!(biome(at(3, 3)), "minecraft:forest");
        assert_eq!(at(15, 15).biome, PLAINS);
        let dry = at(12, 0);
        assert_eq!((dry.top, dry.floor), (55, 55));
        assert_eq!(name(&states, dry.state), "minecraft:sand");
        assert_eq!(dry.floor_state, AIR);
        let log = at(3, 3);
        assert_eq!((log.top, log.floor), (85, 85));
        assert_eq!(name(&states, log.state), "minecraft:oak_log");
        assert!(at(15, 15).is_empty());
        // The chunk without heightmaps scans its blocks to the same columns.
        let (_, scanned) = far.get(1, 0).unwrap();
        assert_eq!(scanned, cols);
        assert!(far.get(2, 0).is_none() && far.get(5, 5).is_none());
        assert_eq!(far.column_count(), 512);
        assert!(far.heap_bytes() >= 512 * 8);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_detail_chunk_set_is_left_out() {
        let dir = handmade_region("set");
        // No detail radius: the set (0, 0) is the detail area; (1, 0) is far.
        let area = FarArea {
            center: (0, 0),
            detail_radius: -1,
            far_radius: 4,
        };
        let set = ChunkSet::from_runs([[0, 0, 0], [3, -1, 1]]);
        let mut states = BlockStates::default();
        let mut calls = Vec::new();
        let (far, stats) = load(
            &dir,
            &area,
            Some(&set),
            &mut states,
            &mut Biomes::default(),
            |d, t| calls.push((d, t)),
        )
        .unwrap();
        assert_eq!(calls.last(), Some(&(77, 77)), "81 chunks less the set's 4");
        assert_eq!((stats.loaded, far.chunks().len()), (1, 1));
        assert!(far.get(0, 0).is_none() && far.get(1, 0).is_some());
        assert!(far.in_detail(0, 0) && far.in_detail(-1, 3));
        assert!(!far.in_detail(1, 0) && !far.in_detail(0, 1));
        assert_eq!(far.detail_set(), Some(&set));
        // The same from a far terrain read whole.
        let (whole, _) = load(
            &dir,
            &area,
            None,
            &mut states,
            &mut Biomes::default(),
            |_, _| {},
        )
        .unwrap();
        assert!(!whole.in_detail(0, 0), "radius −1: no detail area");
        let cut = whole.with_detail_set(set);
        assert_eq!(cut, far);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reloading_far_chunks_matches_a_fresh_load() {
        let dir = std::env::temp_dir().join(format!("aktis-lod-reload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let partial = || {
            fastnbt::to_bytes(&compound(vec![
                ("Status", s("minecraft:features")),
                ("sections", Value::List(vec![])),
            ]))
            .unwrap()
        };
        write_region(
            &dir,
            0,
            0,
            &[((0, 0), handmade_chunk(true)), ((1, 0), partial())],
        );
        let area = FarArea {
            center: (0, 0),
            detail_radius: -1,
            far_radius: 4,
        };
        let mut states = BlockStates::default();
        let mut biomes = Biomes::default();
        let (far, _) = load(&dir, &area, None, &mut states, &mut biomes, |_, _| {}).unwrap();
        assert_eq!(far.chunks().len(), 1);
        // The game saves: (0, 0) is cut back to partial, (1, 0) is generated.
        write_region(
            &dir,
            0,
            0,
            &[((0, 0), partial()), ((1, 0), handmade_chunk(false))],
        );
        let asked = [(0, 0), (1, 0), (2, 0), (40, 40)];
        let again = reload(&dir, &far, &asked, &mut states, &mut biomes).unwrap();
        let (fresh, _) = load(&dir, &area, None, &mut states, &mut biomes, |_, _| {}).unwrap();
        assert_eq!(again, fresh);
        assert!(again.get(0, 0).is_none() && again.get(1, 0).is_some());
        // Chunks not asked for are kept as they were.
        let kept = reload(&dir, &far, &[(2, 0)], &mut states, &mut biomes).unwrap();
        assert_eq!(kept, far);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn moved_far_terrain_matches_a_fresh_load_and_reads_only_new_chunks() {
        let dir = handmade_region("move");
        let fresh = |area: &FarArea, states: &mut BlockStates, biomes: &mut Biomes| {
            load(&dir, area, None, states, biomes, |_, _| {}).unwrap().0
        };
        // The detail chunk (0, 0), loaded whole, becomes far: scanned from the blocks.
        let detail = crate::load::load(
            &dir,
            &crate::Selection::new(glam::IVec3::new(0, -64, 0), glam::IVec3::new(15, 319, 15)),
            None,
            |_, _| {},
        )
        .unwrap()
        .0;
        // Far ids join the detail grid's tables, as in the loader.
        let mut states = detail.states().clone();
        let mut biomes = detail.biome_map().biomes().clone();
        let a = FarArea {
            center: (0, 0),
            detail_radius: 0,
            far_radius: 4,
        };
        let far = fresh(&a, &mut states, &mut biomes);
        assert!(far.get(0, 0).is_none() && far.get(1, 0).is_some());
        // Moved one chunk east: (0, 0) leaves the detail area, x = 5 enters.
        let b = FarArea {
            center: (1, 0),
            ..a
        };
        let (m, read) = moved(Some(&dir), &far, b, &detail, &mut states, &mut biomes).unwrap();
        assert_eq!(read, 9, "only the entering column");
        assert_eq!(m, fresh(&b, &mut states, &mut biomes));
        // Far enough west that level-0 chunks turn level 1: coarsened in hand.
        let c = FarArea {
            center: (-17, 0),
            detail_radius: -1,
            far_radius: 20,
        };
        let whole = FarArea {
            detail_radius: -1,
            ..a
        };
        let far = fresh(&whole, &mut states, &mut biomes);
        let (m, _) = moved(Some(&dir), &far, c, &detail, &mut states, &mut biomes).unwrap();
        assert_eq!(m.get(1, 0).map(|(c, _)| c.level), Some(1));
        assert_eq!(m, fresh(&c, &mut states, &mut biomes));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn coarser_levels_keep_the_highest_column() {
        let dir = handmade_region("levels");
        // Chunk (0, 0) is 19 chunks from the centre (offset 16 → L0), chunk (1, 0) 20
        // (offset 17 → L1); both hold the same blocks.
        let area = FarArea {
            center: (-19, 0),
            detail_radius: 3,
            far_radius: 21,
        };
        let mut states = BlockStates::default();
        let (far, _) = load(
            &dir,
            &area,
            None,
            &mut states,
            &mut Biomes::default(),
            |_, _| {},
        )
        .unwrap();
        let (b, cols) = far.get(1, 0).unwrap();
        assert_eq!((b.level, cols.len()), (1, 64));
        let at = |bx: usize, bz: usize| cols[bz * 8 + bx];
        assert_eq!(
            name(&states, at(1, 1).state),
            "minecraft:oak_log",
            "x 2–3, z 2–3"
        );
        assert_eq!(
            (at(0, 0).top, at(0, 0).floor),
            (62, 50),
            "water keeps its floor"
        );
        assert_eq!(at(7, 7).top, 55, "the empty column loses to sand");
        let (a, full) = far.get(0, 0).unwrap();
        assert_eq!(a.level, 0);
        assert_eq!(
            downsample(full, 1),
            cols,
            "from blocks and from heightmaps agree"
        );
        // A level-4 chunk keeps the single highest column: the log.
        let coarse = downsample(full, MAX_LEVEL);
        assert_eq!(coarse.len(), 1);
        assert_eq!(coarse[0].top, 85);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A handmade chunk for spans (M22 task 4): stone up to y 60 with single-block caves at
    /// x = 0 (y 50, 40, 30, 20) opening into a ravine at x = 1 (stone up to y 10), a roof at
    /// x 4–11 (y 70–72) with grass under it at x = 5, a one-block slit at x 12–13 (stone
    /// 61–64 and 66) and an enclosed pocket at x = 14, y 30.
    fn arch_block(x: usize, y: i32) -> &'static str {
        if x == 1 {
            if y <= 10 {
                "minecraft:stone"
            } else {
                "minecraft:air"
            }
        } else if x == 14 && y == 30 {
            "minecraft:air"
        } else if x == 5 && y == 61 {
            "minecraft:short_grass"
        } else {
            let roof = (4..=11).contains(&x) && (70..=72).contains(&y);
            let slit = (12..=13).contains(&x) && ((61..=64).contains(&y) || y == 66);
            let ground = y <= 60 && !(x == 0 && [50, 40, 30, 20].contains(&y));
            if roof || slit || ground {
                "minecraft:stone"
            } else {
                "minecraft:air"
            }
        }
    }

    fn arch_chunk(with_heightmaps: bool) -> Vec<u8> {
        let names = ["minecraft:air", "minecraft:stone", "minecraft:short_grass"];
        let sections: Vec<Value> = (-4i8..=4)
            .map(|sy| {
                let idx: [u16; 4096] = std::array::from_fn(|k| {
                    let (x, y) = (k & 15, i32::from(sy) * 16 + (k >> 8) as i32);
                    names.iter().position(|n| *n == arch_block(x, y)).unwrap() as u16
                });
                let palette = Value::List(names.iter().map(|n| s(n)).collect());
                section(sy, palette, Some(pack(&idx, names.len())))
            })
            .collect();
        let mut entries = vec![
            ("Status", s("minecraft:full")),
            ("DataVersion", Value::Int(5023)),
            ("yPos", Value::Int(-4)),
            ("sections", Value::List(sections)),
        ];
        if with_heightmaps {
            let mut h = [0u16; 256];
            for (i, v) in h.iter_mut().enumerate() {
                let top = (-64..80)
                    .rev()
                    .find(|&y| arch_block(i % 16, y) == "minecraft:stone");
                *v = top.map_or(0, |y| (y + 65) as u16);
            }
            entries.push((
                "Heightmaps",
                compound(vec![
                    (
                        "MOTION_BLOCKING",
                        Value::LongArray(LongArray::new(heights(&h, 9))),
                    ),
                    (
                        "OCEAN_FLOOR",
                        Value::LongArray(LongArray::new(heights(&h, 9))),
                    ),
                ]),
            ));
        }
        fastnbt::to_bytes(&compound(entries)).unwrap()
    }

    #[test]
    fn spans_cut_columns_under_overhangs_and_caves() {
        let dir = std::env::temp_dir().join(format!("aktis-lod-arch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        write_region(
            &dir,
            0,
            0,
            &[((0, 0), arch_chunk(true)), ((1, 0), arch_chunk(false))],
        );
        let mut states = BlockStates::default();
        let mut biomes = Biomes::default();
        let read = |area: FarArea, states: &mut BlockStates, biomes: &mut Biomes| {
            load(&dir, &area, None, states, biomes, |_, _| {})
                .unwrap()
                .0
        };
        // Gaps as (column, hi, lo, roof, ground) with names.
        let named = |far: &FarTerrain,
                     states: &BlockStates,
                     cx: i32|
         -> Vec<(u16, i16, i16, String, String)> {
            let (c, _) = far.get(cx, 0).unwrap();
            far.gaps(c)
                .iter()
                .map(|g| {
                    let n = |id| {
                        states
                            .get(id)
                            .name
                            .trim_start_matches("minecraft:")
                            .to_string()
                    };
                    (g.column, g.hi, g.lo, n(g.roof), n(g.ground))
                })
                .collect()
        };
        let st = |a: &str, b: &str| (a.to_string(), b.to_string());
        let l0 = read(
            FarArea {
                center: (0, 0),
                detail_radius: -1,
                far_radius: 2,
            },
            &mut states,
            &mut biomes,
        );
        let gaps = named(&l0, &states, 0);
        assert_eq!(
            gaps,
            named(&l0, &states, 1),
            "with and without heightmaps alike"
        );
        let of = |col: u16| -> Vec<(i16, i16, (String, String))> {
            gaps.iter()
                .filter(|g| g.0 == col)
                .map(|g| (g.1, g.2, (g.3.clone(), g.4.clone())))
                .collect()
        };
        let stone = st("stone", "stone");
        // Caves at x = 0, open to the ravine: the first three from the top (the fourth span
        // reaches the bottom). The pocket at x = 14 is enclosed: dropped.
        assert_eq!(
            of(0),
            [
                (50, 50, stone.clone()),
                (40, 40, stone.clone()),
                (30, 30, stone.clone())
            ]
        );
        // Under the roof, the grass at x = 5 is open; the slit at x = 12 is one block.
        assert_eq!(of(4), [(69, 61, stone.clone())]);
        assert_eq!(of(5), [(69, 61, stone.clone())]);
        assert_eq!(of(12), [(65, 65, stone.clone())]);
        assert!(of(2).is_empty() && of(14).is_empty());
        let (c, cols) = l0.get(0, 0).unwrap();
        assert_eq!((cols[4].top, cols[4].floor), (72, 72));
        assert_eq!(l0.column_gaps(c, 4).len(), 1);

        // Level 1 (2 blocks per column): the slit and the caves at x = 0 are lower than a
        // column is wide.
        let l1 = read(
            FarArea {
                center: (-17, 0),
                detail_radius: -1,
                far_radius: 20,
            },
            &mut states,
            &mut biomes,
        );
        assert_eq!(l1.get(0, 0).unwrap().0.level, 1);
        let gaps = named(&l1, &states, 0);
        let cols: Vec<u16> = gaps.iter().map(|g| g.0 % 8).collect();
        assert!(cols.iter().all(|&x| (2..=5).contains(&x)), "{gaps:?}");
        assert!(gaps.iter().all(|g| (g.1, g.2) == (69, 61)));
        assert_eq!(gaps.len(), 4 * 8, "x 4–11 by 8 rows");

        // Level 3: a heightfield.
        let l3 = read(
            FarArea {
                center: (-120, 0),
                detail_radius: -1,
                far_radius: 130,
            },
            &mut states,
            &mut biomes,
        );
        assert_eq!(l3.get(0, 0).unwrap().0.level, 3);
        assert_eq!(l3.gap_count(), 0);

        // The detail area's blocks give the same gaps (shader packs' far terrain under it,
        // chunks leaving the detail area).
        let grid = crate::load::load(
            &dir,
            &crate::Selection::new(glam::IVec3::new(0, -64, 0), glam::IVec3::new(15, 79, 15)),
            None,
            |_, _| {},
        )
        .unwrap()
        .0;
        let around = FarTerrain::from_chunks(
            FarArea {
                center: (0, 0),
                detail_radius: 0,
                far_radius: 2,
            },
            [],
        )
        .with_detail_area(&grid);
        assert_eq!(named(&around, grid.states(), 0), named(&l0, &states, 0));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn grid_columns_scan_the_blocks() {
        let mut grid = crate::BlockGrid::new(crate::Selection::new(
            glam::IVec3::new(0, 0, 0),
            glam::IVec3::new(31, 40, 20),
        ));
        let mut st = |n: &str| grid.states_mut().intern(BlockState::new(n)).unwrap();
        let (stone, water, grass) = (
            st("minecraft:stone"),
            st("minecraft:water"),
            st("minecraft:grass_block"),
        );
        grid.set(glam::IVec3::new(1, 10, 2), stone);
        grid.set(glam::IVec3::new(1, 20, 2), water);
        grid.set(glam::IVec3::new(3, 5, 3), grass);
        // Swamp in the section of the water at y 20 only: the grass at y 5 has no biome.
        grid.biome_map_mut()
            .fill(glam::IVec3::new(0, 1, 0), "minecraft:swamp");
        let swamp = grid.biome_map().biomes().id("minecraft:swamp").unwrap();
        let cols = grid_columns(&grid);
        // Chunks (0, 0) and (1, 0) are whole; z 16..20 isn't a whole chunk row.
        assert_eq!(
            cols.iter().map(|c| (c.0, c.1)).collect::<Vec<_>>(),
            [(0, 0), (1, 0)]
        );
        let c = &cols[0].2;
        assert_eq!(
            c[2 * 16 + 1],
            Column {
                top: 20,
                state: water,
                floor: 10,
                floor_state: stone,
                biome: swamp,
            }
        );
        assert_eq!(
            c[3 * 16 + 3],
            Column {
                top: 5,
                state: grass,
                floor: 5,
                floor_state: AIR,
                biome: PLAINS,
            }
        );
        assert!(c[0].is_empty());
        // Added under an outer ring that starts beyond these chunks.
        let outer = FarTerrain::from_chunks(
            FarArea {
                center: (0, 0),
                detail_radius: 1,
                far_radius: 3,
            },
            [(3, 0, 0, vec![Column::EMPTY; 256])],
        );
        let both = outer.with_detail_area(&grid);
        assert_eq!(both.area().detail_radius, -1);
        assert_eq!(both.chunks().len(), 3);
        assert_eq!(both.get(0, 0).unwrap().1[2 * 16 + 1].top, 20);
        assert!(both.get(3, 0).is_some());
    }

    #[test]
    fn far_terrain_from_columns_in_hand() {
        let area = FarArea {
            center: (0, 0),
            detail_radius: 1,
            far_radius: 3,
        };
        let col = Column {
            top: 70,
            state: 1,
            floor: 70,
            floor_state: AIR,
            biome: PLAINS,
        };
        let far = FarTerrain::from_chunks(
            area,
            [
                (3, 0, 0, vec![col; 256]),
                (2, 2, 0, vec![col; 256]),
                (0, 0, 0, vec![col; 256]), // detail area: skipped
                (2, -2, 1, vec![col; 3]),  // wrong count: skipped
            ],
        );
        assert_eq!(far.chunks().len(), 2);
        assert_eq!((far.chunks()[0].cx, far.chunks()[0].cz), (2, 2), "sorted");
        assert_eq!(far.get(3, 0).unwrap().1[255], col);
        assert!(far.get(0, 0).is_none());
    }

    #[test]
    fn states_are_interned_in_region_order_whatever_the_threads() {
        let dir = handmade_region("order");
        let area = FarArea {
            center: (0, 0),
            detail_radius: -1,
            far_radius: 3,
        };
        let first = {
            let mut st = BlockStates::default();
            load(
                &dir,
                &area,
                None,
                &mut st,
                &mut Biomes::default(),
                |_, _| {},
            )
            .unwrap();
            st
        };
        for _ in 0..5 {
            let mut st = BlockStates::default();
            load(
                &dir,
                &area,
                None,
                &mut st,
                &mut Biomes::default(),
                |_, _| {},
            )
            .unwrap();
            assert_eq!(st, first);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
