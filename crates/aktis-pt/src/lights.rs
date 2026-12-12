//! Glowing quads as light sources (ADR 0012, ADR 0029), CPU side and mirror of the light
//! sampling in `trace.wgsl` (keep them in step).
//!
//! Lights are **blocks**: the glowing quads ([`Emitter`]s) of one block position form one
//! light block, whose power is the sum of its quads' (area × emission). A shading point
//! picks a light block, then (in [`LightMode::One`](crate::LightMode)) one of its quads by
//! power and a point on it uniformly by area. Blocks are picked:
//!
//! - from the **light grid** (M14 task 4): a uniform grid of cells `cell` blocks wide; each
//!   cell lists the blocks whose own cell is at most [`GRID_REACH`] cells away, weighted by
//!   [`cell_weight`] (power ÷ squared distance to the cell's centre). With probability
//!   [`GRID_SHARE`] the pick comes from the cell's list (alias table), otherwise from the
//!   global list; points outside the grid or in a cell with no list use the global list
//!   only. Every block keeps a non-zero chance everywhere, so the estimate stays unbiased;
//! - from the **global list**: alias table (Vose) over all blocks by power.
//!
//! **Far lights** (M22 task 6): far columns whose top face glows ([`FarEmitter`]) are light
//! blocks too, after the detail blocks, each with one quad: its top face (one record marked
//! [`FAR_LIGHT`]). They are in the global list and in the **far grid**, a 2D grid of
//! [`FAR_CELL`]-block cells (one per chunk) whose lists hold the far blocks up to
//! [`GRID_REACH`] cells away; the 3D grid keeps the detail blocks. At a point with both
//! lists, each gets half of [`GRID_SHARE`].
//!
//! [`LightSet::block_pmf`] gives the probability of a block at a point (the shader computes
//! the same when a bounce hits a glowing quad, for MIS). Both sides of a quad emit, as both
//! sides are surfaces in the path view; a far light's top face is one-sided in practice
//! (its box is below).

use glam::{IVec3, UVec3, Vec2, Vec3};

use glam::{IVec2, UVec2};

use crate::accel::Quad;
pub use crate::far::FarEmitter;

/// Marks a far light's quad record (in place of a quad index).
pub const FAR_LIGHT: u32 = u32::MAX;
/// Cell size of the far grid in blocks: one chunk.
pub const FAR_CELL: u32 = 16;

/// Chance that a shading point inside the light grid picks from its cell's list.
pub const GRID_SHARE: f32 = 0.9;
/// Cells around a light block's own cell (Chebyshev distance) whose lists hold it.
pub const GRID_REACH: i32 = 1;
/// Most cells a light grid may have; larger grids are dropped (global list only, logged).
pub const MAX_GRID_CELLS: u64 = 1 << 22;
/// Most cell-list entries a light grid may have; past that it is dropped (logged).
pub const MAX_GRID_ENTRIES: u64 = 1 << 24;

/// Light level 0–15 of a quad (its vertices' light bits).
pub fn light_level(q: &Quad) -> u8 {
    (q.color >> 28) as u8
}

/// Area of a quad (blocks²): the parallelogram's, or half of it for a triangle.
pub fn area(q: &Quad) -> f32 {
    let full = q.normal().length();
    if q.is_triangle() { full / 2.0 } else { full }
}

/// Sampling weight of a quad by its light level alone: area × level / 15.
pub fn power(q: &Quad) -> f32 {
    area(q) * f32::from(light_level(q)) / 15.0
}

/// One glowing quad, as the light set is built from it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Emitter {
    /// Index of the quad in the quad grid.
    pub quad: u32,
    /// The block it belongs to (mesh-relative block position).
    pub block: IVec3,
    /// Sampling power: area × emission (light level ÷ 15, map or override emission).
    pub power: f32,
}

/// One light block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightBlock {
    /// First of its quads in [`LightSet::quads`].
    pub first: u32,
    /// Number of its quads.
    pub count: u32,
    /// Sum of its quads' power.
    pub power: f32,
    /// Mesh-relative block position; for a far light, its top face's lowest corner.
    pub block: IVec3,
    /// Side of a far light's top face in blocks; 0 for a detail block.
    pub size: u32,
    /// A far light's column (its light word); 0 for a detail block.
    pub column: u32,
}

impl LightBlock {
    /// The block's centre (mesh-relative); a far light's top face's centre.
    pub fn centre(&self) -> Vec3 {
        if self.size == 0 {
            self.block.as_vec3() + 0.5
        } else {
            let h = self.size as f32 * 0.5;
            self.block.as_vec3() + Vec3::new(h, 0.0, h)
        }
    }

    /// Whether it is a far light.
    pub fn is_far(&self) -> bool {
        self.size > 0
    }
}

/// One quad of a light block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightQuad {
    /// Index of the quad in the quad grid.
    pub quad: u32,
    /// Its share of the block's power (the chance it is picked within the block).
    pub share: f32,
    /// Sum of the shares up to and including this quad (picking walks these).
    pub cumulative: f32,
}

/// An alias table (Vose): `prob[i]` keeps entry `i`, else `alias[i]` is taken.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AliasTable {
    /// Probability of keeping each entry.
    pub prob: Vec<f32>,
    /// Entry taken otherwise.
    pub alias: Vec<u32>,
}

impl AliasTable {
    /// The table for `weights` (all ≥ 0, at least one > 0).
    pub fn build(weights: &[f64]) -> Self {
        let n = weights.len();
        let total: f64 = weights.iter().sum();
        let mut scaled: Vec<f64> = weights.iter().map(|w| w / total * n as f64).collect();
        let mut prob = vec![1.0f32; n];
        let mut alias: Vec<u32> = (0..n as u32).collect();
        let (mut small, mut large): (Vec<usize>, Vec<usize>) =
            (0..n).partition(|&i| scaled[i] < 1.0);
        while let (Some(s), Some(&l)) = (small.pop(), large.last()) {
            prob[s] = scaled[s] as f32;
            alias[s] = l as u32;
            scaled[l] = scaled[l] + scaled[s] - 1.0;
            if scaled[l] < 1.0 {
                large.pop();
                small.push(l);
            }
        }
        // Leftovers (rounding) keep their own entry: prob stays 1.
        Self { prob, alias }
    }

    /// Picks an entry with two uniform numbers in 0..1. Panics on an empty table.
    pub fn pick(&self, u_bucket: f32, u_coin: f32) -> usize {
        let n = self.prob.len();
        let i = ((u_bucket * n as f32) as usize).min(n - 1);
        if u_coin < self.prob[i] {
            i
        } else {
            self.alias[i] as usize
        }
    }

    /// The probability of each entry the table implies (for tests).
    pub fn implied(&self) -> Vec<f64> {
        let n = self.prob.len() as f64;
        let mut p = vec![0.0; self.prob.len()];
        for (i, (&pr, &a)) in self.prob.iter().zip(&self.alias).enumerate() {
            p[i] += f64::from(pr) / n;
            p[a as usize] += (1.0 - f64::from(pr)) / n;
        }
        p
    }
}

/// One cell of the light grid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightCell {
    /// First of its entries in [`LightGrid::entries`].
    pub start: u32,
    /// Number of entries (0 = global list only).
    pub count: u32,
    /// Sum of its blocks' [`cell_weight`]s.
    pub weight: f32,
}

/// One entry of a cell's alias table.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellEntry {
    /// Light block index.
    pub block: u32,
    /// Probability of keeping this entry.
    pub prob: f32,
    /// Entry index (absolute, into [`LightGrid::entries`]) taken otherwise.
    pub alias: u32,
}

/// The light grid (M14 task 4).
#[derive(Debug, Clone, PartialEq)]
pub struct LightGrid {
    /// Mesh-relative position of cell (0, 0, 0)'s corner (a multiple of `cell`).
    pub min: IVec3,
    /// Cell size in blocks.
    pub cell: u32,
    /// Size in cells.
    pub dims: UVec3,
    /// Cells, x fastest, then y, then z.
    pub cells: Vec<LightCell>,
    /// All cells' alias tables, one after another.
    pub entries: Vec<CellEntry>,
}

impl LightGrid {
    /// The cell holding mesh-relative point `p`, if inside the grid.
    pub fn cell_of(&self, p: Vec3) -> Option<UVec3> {
        let c = ((p - self.min.as_vec3()) / self.cell as f32).floor();
        (c.cmpge(Vec3::ZERO).all() && c.cmplt(self.dims.as_vec3()).all()).then(|| c.as_uvec3())
    }

    /// Index of cell `c` in [`Self::cells`].
    pub fn index(&self, c: UVec3) -> usize {
        (c.x + self.dims.x * (c.y + self.dims.y * c.z)) as usize
    }

    /// The cell a light block belongs to (its centre's).
    pub fn block_cell(&self, block: IVec3) -> IVec3 {
        (block - self.min).div_euclid(IVec3::splat(self.cell as i32))
    }

    /// Mesh-relative centre of cell `c`.
    pub fn cell_centre(&self, c: UVec3) -> Vec3 {
        self.min.as_vec3() + (c.as_vec3() + 0.5) * self.cell as f32
    }

    /// Whether block `b`'s cell is within [`GRID_REACH`] of cell `c` (it is in `c`'s list).
    pub fn lists(&self, b: &LightBlock, c: UVec3) -> bool {
        let d = (self.block_cell(b.block) - c.as_ivec3()).abs();
        d.max_element() <= GRID_REACH
    }
}

/// Weight of light block `b` in a cell with centre `centre`, `cell` blocks wide: power ÷
/// squared distance, the distance at least half a cell (lights inside a cell count alike).
pub fn cell_weight(b: &LightBlock, centre: Vec3, cell: u32) -> f32 {
    let half = cell as f32 * 0.5;
    b.power / b.centre().distance_squared(centre).max(half * half)
}

/// The far grid (M22 task 6): 2D cells of [`FAR_CELL`] blocks over x and z.
#[derive(Debug, Clone, PartialEq)]
pub struct FarGrid {
    /// Mesh-relative x, z of cell (0, 0)'s corner (a multiple of [`FAR_CELL`]).
    pub min: IVec2,
    /// Size in cells.
    pub dims: UVec2,
    /// Cells, x fastest.
    pub cells: Vec<LightCell>,
    /// All cells' alias tables (entry `block` = light block index).
    pub entries: Vec<CellEntry>,
}

impl FarGrid {
    /// The cell holding mesh-relative point `p` (x, z), if inside the grid.
    pub fn cell_of(&self, p: Vec3) -> Option<UVec2> {
        let c = ((Vec2::new(p.x, p.z) - self.min.as_vec2()) / FAR_CELL as f32).floor();
        (c.cmpge(Vec2::ZERO).all() && c.cmplt(self.dims.as_vec2()).all()).then(|| c.as_uvec2())
    }

    /// Index of cell `c` in [`Self::cells`].
    pub fn index(&self, c: UVec2) -> usize {
        (c.x + self.dims.x * c.y) as usize
    }

    /// The cell a far light belongs to (its centre's).
    pub fn block_cell(&self, b: &LightBlock) -> IVec2 {
        let c = b.centre();
        let p = Vec2::new(c.x, c.z) - self.min.as_vec2();
        (p / FAR_CELL as f32).floor().as_ivec2()
    }

    /// Mesh-relative centre (x, z) of cell `c`.
    pub fn cell_centre(&self, c: UVec2) -> Vec2 {
        self.min.as_vec2() + (c.as_vec2() + 0.5) * FAR_CELL as f32
    }

    /// Whether far light `b` is in cell `c`'s list.
    pub fn lists(&self, b: &LightBlock, c: UVec2) -> bool {
        let d = (self.block_cell(b) - c.as_ivec2()).abs();
        d.max_element() <= GRID_REACH
    }
}

/// Weight of far light `b` in a far cell with centre `centre` (x, z): power ÷ squared
/// horizontal distance, at least half a cell.
pub fn far_cell_weight(b: &LightBlock, centre: Vec2) -> f32 {
    let half = FAR_CELL as f32 * 0.5;
    let c = b.centre();
    b.power
        / Vec2::new(c.x, c.z)
            .distance_squared(centre)
            .max(half * half)
}

/// Where the parts of [`LightSet::records`] start, and the counts the shader needs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RecordLayout {
    /// First quad record.
    pub quads: u32,
    /// First 3D grid cell record.
    pub cells: u32,
    /// First 3D grid entry record.
    pub entries: u32,
    /// Quad records of the detail blocks (the far lights' follow them).
    pub near_quads: u32,
    /// First far grid cell record (0 = no far grid).
    pub far_cells: u32,
    /// Index of the first far light block (= the number of detail blocks).
    pub first_far: u32,
}

/// The light blocks of a world, their global alias table and the light grid.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LightSet {
    blocks: Vec<LightBlock>,
    quads: Vec<LightQuad>,
    global: AliasTable,
    total_power: f32,
    grid: Option<LightGrid>,
    /// Index of the first far block.
    first_far: usize,
    far_grid: Option<FarGrid>,
}

impl LightSet {
    /// Groups `emitters` by block and builds the global list and, with `cell` (blocks), the
    /// light grid. Emitters with no power are left out.
    pub fn build(emitters: Vec<Emitter>, cell: Option<u32>) -> Self {
        Self::build_with_far(emitters, Vec::new(), cell)
    }

    /// [`Self::build`] plus far lights (M22 task 6), each its own block after the detail
    /// blocks; with `cell`, also the far grid.
    pub fn build_with_far(
        mut emitters: Vec<Emitter>,
        mut far: Vec<FarEmitter>,
        cell: Option<u32>,
    ) -> Self {
        emitters.retain(|e| e.power > 0.0 && e.power.is_finite());
        far.retain(|e| e.power > 0.0 && e.power.is_finite() && e.size > 0);
        if emitters.is_empty() && far.is_empty() {
            return Self::default();
        }
        emitters.sort_by_key(|e| (e.block.x, e.block.y, e.block.z, e.quad));
        let mut blocks: Vec<LightBlock> = Vec::new();
        let mut quads = Vec::with_capacity(emitters.len());
        for chunk in emitters.chunk_by(|a, b| a.block == b.block) {
            let power: f64 = chunk.iter().map(|e| f64::from(e.power)).sum();
            let first = quads.len() as u32;
            let mut cumulative = 0.0f32;
            for e in chunk {
                let share = (f64::from(e.power) / power) as f32;
                cumulative += share;
                quads.push(LightQuad {
                    quad: e.quad,
                    share,
                    cumulative,
                });
            }
            // The last quad always ends the walk.
            if let Some(last) = quads.last_mut() {
                last.cumulative = 1.0;
            }
            blocks.push(LightBlock {
                first,
                count: chunk.len() as u32,
                power: power as f32,
                block: chunk[0].block,
                size: 0,
                column: 0,
            });
        }
        let first_far = blocks.len();
        far.sort_by_key(|e| e.column);
        for e in &far {
            blocks.push(LightBlock {
                first: quads.len() as u32,
                count: 1,
                power: e.power,
                block: e.corner,
                size: e.size,
                column: e.column,
            });
            quads.push(LightQuad {
                quad: FAR_LIGHT,
                share: 1.0,
                cumulative: 1.0,
            });
        }
        let weights: Vec<f64> = blocks.iter().map(|b| f64::from(b.power)).collect();
        let total: f64 = weights.iter().sum();
        let global = AliasTable::build(&weights);
        let grid = cell
            .filter(|_| first_far > 0)
            .and_then(|c| build_grid(&blocks[..first_far], c.max(1)));
        let far_grid = cell
            .filter(|_| first_far < blocks.len())
            .and_then(|_| build_far_grid(&blocks, first_far));
        Self {
            blocks,
            quads,
            global,
            total_power: total as f32,
            grid,
            first_far,
            far_grid,
        }
    }

    /// The light blocks.
    pub fn blocks(&self) -> &[LightBlock] {
        &self.blocks
    }

    /// The light quads, grouped by block.
    pub fn quads(&self) -> &[LightQuad] {
        &self.quads
    }

    /// The global alias table (by block).
    pub fn global(&self) -> &AliasTable {
        &self.global
    }

    /// The light grid, if any.
    pub fn grid(&self) -> Option<&LightGrid> {
        self.grid.as_ref()
    }

    /// The far grid, if any (M22 task 6).
    pub fn far_grid(&self) -> Option<&FarGrid> {
        self.far_grid.as_ref()
    }

    /// Index of the first far light block (= the number of detail blocks).
    pub fn first_far(&self) -> usize {
        self.first_far
    }

    /// Number of far lights.
    pub fn far_len(&self) -> usize {
        self.blocks.len() - self.first_far
    }

    /// Light quads of the detail blocks (the far lights' quads follow them).
    pub fn near_quads(&self) -> usize {
        self.blocks
            .get(self.first_far)
            .map_or(self.quads.len(), |b| b.first as usize)
    }

    /// For every far light: `(column, block index)`, for the far terrain's light words.
    pub fn far_columns(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        (self.first_far..self.blocks.len()).map(|b| (self.blocks[b].column, b as u32))
    }

    /// Number of light blocks.
    pub fn len(&self) -> usize {
        self.blocks.len()
    }

    /// Whether there are no lights.
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    /// Sum of all blocks' power.
    pub fn total_power(&self) -> f32 {
        self.total_power
    }

    /// The cell of `p` that has a list, if any.
    fn listed_cell(&self, p: Vec3) -> Option<(&LightGrid, UVec3, LightCell)> {
        let g = self.grid.as_ref()?;
        let c = g.cell_of(p)?;
        let cell = g.cells[g.index(c)];
        (cell.count > 0).then_some((g, c, cell))
    }

    /// The far cell of `p` that has a list, if any.
    fn listed_far_cell(&self, p: Vec3) -> Option<(&FarGrid, UVec2, LightCell)> {
        let g = self.far_grid.as_ref()?;
        let c = g.cell_of(p)?;
        let cell = g.cells[g.index(c)];
        (cell.count > 0).then_some((g, c, cell))
    }

    /// Probability that a shading point at `p` picks light block `b`.
    pub fn block_pmf(&self, b: usize, p: Vec3) -> f32 {
        if self.total_power <= 0.0 {
            return 0.0;
        }
        let block = &self.blocks[b];
        let global = block.power / self.total_power;
        let near = self.listed_cell(p);
        let far = self.listed_far_cell(p);
        let lists = u8::from(near.is_some()) + u8::from(far.is_some());
        if lists == 0 {
            return global;
        }
        let mut listed = 0.0;
        if let Some((g, c, cell)) = near
            && !block.is_far()
            && g.lists(block, c)
        {
            listed = cell_weight(block, g.cell_centre(c), g.cell) / cell.weight;
        }
        if let Some((g, c, cell)) = far
            && block.is_far()
            && g.lists(block, c)
        {
            listed = far_cell_weight(block, g.cell_centre(c)) / cell.weight;
        }
        GRID_SHARE / f32::from(lists) * listed + (1.0 - GRID_SHARE) * global
    }

    /// Picks a light block for a shading point at `p` with three uniform numbers in 0..1.
    /// Panics on an empty set.
    pub fn pick_block(&self, p: Vec3, u_choice: f32, u_bucket: f32, u_coin: f32) -> usize {
        let near = self.listed_cell(p).map(|(g, _, cell)| (&g.entries, cell));
        let far = self
            .listed_far_cell(p)
            .map(|(g, _, cell)| (&g.entries, cell));
        let list = match (near, far) {
            (Some(n), Some(f)) if u_choice < GRID_SHARE => {
                Some(if u_choice < GRID_SHARE * 0.5 { n } else { f })
            }
            (Some(l), None) | (None, Some(l)) if u_choice < GRID_SHARE => Some(l),
            _ => None,
        };
        if let Some((entries, cell)) = list {
            let n = cell.count;
            let i = cell.start + ((u_bucket * n as f32) as u32).min(n - 1);
            let e = entries[i as usize];
            return if u_coin < e.prob {
                e.block as usize
            } else {
                entries[e.alias as usize].block as usize
            };
        }
        self.global.pick(u_bucket, u_coin)
    }

    /// Picks a quad of block `b` by its share with a uniform number in 0..1; returns its
    /// index in [`Self::quads`].
    pub fn pick_quad(&self, b: usize, u: f32) -> usize {
        let block = &self.blocks[b];
        let range = block.first as usize..(block.first + block.count) as usize;
        let last = range.end - 1;
        range
            .clone()
            .find(|&i| u < self.quads[i].cumulative)
            .unwrap_or(last)
    }

    /// The light set as the shader's records (`vec4<u32>` each), with their layout:
    ///
    /// - per block two records: `(first, count, power, global prob)`, `(centre x, y, z,
    ///   global alias)`;
    /// - per light quad: `(quad, share, cumulative, 0)`; a far light's is `(FAR_LIGHT, side,
    ///   1, column)`;
    /// - per cell: `(start, count, weight, 0)` (start absolute, in records);
    /// - per cell entry: `(block, prob, alias, 0)` (alias absolute, in records);
    /// - the far grid's cells and entries, the same way.
    ///
    /// Floats are stored as their bits. One zero record when empty.
    pub fn records(&self) -> (Vec<[u32; 4]>, RecordLayout) {
        if self.blocks.is_empty() {
            return (vec![[0; 4]], RecordLayout::default());
        }
        let b = f32::to_bits;
        let quads_at = 2 * self.blocks.len() as u32;
        let cells_at = quads_at + self.quads.len() as u32;
        let cell_count = self.grid.as_ref().map_or(0, |g| g.cells.len() as u32);
        let entries_at = cells_at + cell_count;
        let entry_count = self.grid.as_ref().map_or(0, |g| g.entries.len() as u32);
        let far_cells_at = entries_at + entry_count;
        let far_entries_at =
            far_cells_at + self.far_grid.as_ref().map_or(0, |g| g.cells.len() as u32);
        let mut out = Vec::with_capacity(entries_at as usize);
        for (i, block) in self.blocks.iter().enumerate() {
            let c = block.centre();
            out.push([
                block.first,
                block.count,
                b(block.power),
                b(self.global.prob[i]),
            ]);
            out.push([b(c.x), b(c.y), b(c.z), self.global.alias[i]]);
        }
        for q in &self.quads[..self.near_quads()] {
            out.push([q.quad, b(q.share), b(q.cumulative), 0]);
        }
        for block in &self.blocks[self.first_far..] {
            out.push([FAR_LIGHT, b(block.size as f32), b(1.0), block.column]);
        }
        if let Some(g) = &self.grid {
            for c in &g.cells {
                out.push([entries_at + c.start, c.count, b(c.weight), 0]);
            }
            for e in &g.entries {
                out.push([e.block, b(e.prob), entries_at + e.alias, 0]);
            }
        }
        if let Some(g) = &self.far_grid {
            for c in &g.cells {
                out.push([far_entries_at + c.start, c.count, b(c.weight), 0]);
            }
            for e in &g.entries {
                out.push([e.block, b(e.prob), far_entries_at + e.alias, 0]);
            }
        }
        (
            out,
            RecordLayout {
                quads: quads_at,
                cells: cells_at,
                entries: entries_at,
                near_quads: self.near_quads() as u32,
                far_cells: if self.far_grid.is_some() {
                    far_cells_at
                } else {
                    0
                },
                first_far: self.first_far as u32,
            },
        )
    }

    /// For every light quad: `(quad index, block index, share)`, for the per-quad info
    /// texture.
    pub fn quad_blocks(&self) -> impl Iterator<Item = (u32, u32, f32)> + '_ {
        let near = &self.blocks[..self.first_far];
        near.iter().enumerate().flat_map(move |(bi, block)| {
            self.quads[block.first as usize..(block.first + block.count) as usize]
                .iter()
                .map(move |q| (q.quad, bi as u32, q.share))
        })
    }
}

/// The light grid over `blocks`, or `None` if it would be too big (logged).
fn build_grid(blocks: &[LightBlock], cell: u32) -> Option<LightGrid> {
    let size = cell as i32;
    let reach = IVec3::splat(GRID_REACH);
    let (lo, hi) = blocks.iter().fold((IVec3::MAX, IVec3::MIN), |(lo, hi), b| {
        let c = b.block.div_euclid(IVec3::splat(size));
        (lo.min(c), hi.max(c))
    });
    let lo = lo - reach;
    let hi = hi + reach;
    let dims = (hi - lo + 1).as_uvec3();
    let cell_count = u64::from(dims.x) * u64::from(dims.y) * u64::from(dims.z);
    let side = (2 * GRID_REACH + 1) as u64;
    let entry_count = blocks.len() as u64 * side * side * side;
    if cell_count > MAX_GRID_CELLS || entry_count > MAX_GRID_ENTRIES {
        log::warn!(
            "light grid of {cell_count} cells and {entry_count} entries is too big; \
             sampling lights from the global list"
        );
        return None;
    }
    let mut grid = LightGrid {
        min: lo * size,
        cell,
        dims,
        cells: vec![
            LightCell {
                start: 0,
                count: 0,
                weight: 0.0
            };
            cell_count as usize
        ],
        entries: Vec::new(),
    };
    // (cell index, block) for every cell within reach of each block's cell.
    let mut pairs: Vec<(u32, u32)> = Vec::with_capacity(entry_count as usize);
    for (bi, b) in blocks.iter().enumerate() {
        let c = grid.block_cell(b.block);
        for dz in -GRID_REACH..=GRID_REACH {
            for dy in -GRID_REACH..=GRID_REACH {
                for dx in -GRID_REACH..=GRID_REACH {
                    let n = (c + IVec3::new(dx, dy, dz)).as_uvec3();
                    pairs.push((grid.index(n) as u32, bi as u32));
                }
            }
        }
    }
    pairs.sort_unstable();
    for run in pairs.chunk_by(|a, b| a.0 == b.0) {
        let ci = run[0].0 as usize;
        let c = UVec3::new(
            ci as u32 % dims.x,
            (ci as u32 / dims.x) % dims.y,
            ci as u32 / (dims.x * dims.y),
        );
        let centre = grid.cell_centre(c);
        let weights: Vec<f32> = run
            .iter()
            .map(|&(_, bi)| cell_weight(&blocks[bi as usize], centre, cell))
            .collect();
        // The shader adds the same f32 weights; keep the sum in f32 too.
        let total: f32 = weights.iter().sum();
        if total <= 0.0 {
            continue;
        }
        let table = AliasTable::build(&weights.iter().map(|&w| f64::from(w)).collect::<Vec<_>>());
        let start = grid.entries.len() as u32;
        for (k, &(_, bi)) in run.iter().enumerate() {
            grid.entries.push(CellEntry {
                block: bi,
                prob: table.prob[k],
                alias: start + table.alias[k],
            });
        }
        grid.cells[ci] = LightCell {
            start,
            count: run.len() as u32,
            weight: total,
        };
    }
    Some(grid)
}

/// The far grid over `blocks[first..]`, or `None` if it would be too big (logged).
fn build_far_grid(blocks: &[LightBlock], first: usize) -> Option<FarGrid> {
    let size = FAR_CELL as f32;
    let cell_of = |b: &LightBlock| {
        let c = b.centre();
        (Vec2::new(c.x, c.z) / size).floor().as_ivec2()
    };
    let (lo, hi) = blocks[first..]
        .iter()
        .fold((IVec2::MAX, IVec2::MIN), |(lo, hi), b| {
            let c = cell_of(b);
            (lo.min(c), hi.max(c))
        });
    let reach = IVec2::splat(GRID_REACH);
    let (lo, hi) = (lo - reach, hi + reach);
    let dims = (hi - lo + 1).as_uvec2();
    let cell_count = u64::from(dims.x) * u64::from(dims.y);
    let side = (2 * GRID_REACH + 1) as u64;
    let entry_count = (blocks.len() - first) as u64 * side * side;
    if cell_count > MAX_GRID_CELLS || entry_count > MAX_GRID_ENTRIES {
        log::warn!(
            "far light grid of {cell_count} cells and {entry_count} entries is too big; \
             sampling far lights from the global list"
        );
        return None;
    }
    let mut grid = FarGrid {
        min: lo * FAR_CELL as i32,
        dims,
        cells: vec![
            LightCell {
                start: 0,
                count: 0,
                weight: 0.0
            };
            cell_count as usize
        ],
        entries: Vec::new(),
    };
    let mut pairs: Vec<(u32, u32)> = Vec::with_capacity(entry_count as usize);
    for (bi, b) in blocks.iter().enumerate().skip(first) {
        let c = grid.block_cell(b);
        for dz in -GRID_REACH..=GRID_REACH {
            for dx in -GRID_REACH..=GRID_REACH {
                let n = (c + IVec2::new(dx, dz)).as_uvec2();
                pairs.push((grid.index(n) as u32, bi as u32));
            }
        }
    }
    pairs.sort_unstable();
    for run in pairs.chunk_by(|a, b| a.0 == b.0) {
        let ci = run[0].0 as usize;
        let c = UVec2::new(ci as u32 % dims.x, ci as u32 / dims.x);
        let centre = grid.cell_centre(c);
        let weights: Vec<f32> = run
            .iter()
            .map(|&(_, bi)| far_cell_weight(&blocks[bi as usize], centre))
            .collect();
        let total: f32 = weights.iter().sum();
        if total <= 0.0 {
            continue;
        }
        let table = AliasTable::build(&weights.iter().map(|&w| f64::from(w)).collect::<Vec<_>>());
        let start = grid.entries.len() as u32;
        for (k, &(_, bi)) in run.iter().enumerate() {
            grid.entries.push(CellEntry {
                block: bi,
                prob: table.prob[k],
                alias: start + table.alias[k],
            });
        }
        grid.cells[ci] = LightCell {
            start,
            count: run.len() as u32,
            weight: total,
        };
    }
    Some(grid)
}

/// A point of `q` for uniform numbers `u`, `v` in 0..1 (uniform by area) and its
/// parallelogram coordinates. For a triangle, points beyond `u + v = 1` are folded back
/// (`1 − u`, `1 − v`).
pub fn sample_point(q: &Quad, u: f32, v: f32) -> (Vec3, Vec2) {
    let (u, v) = if q.is_triangle() && u + v > 1.0 {
        (1.0 - u, 1.0 - v)
    } else {
        (u, v)
    };
    let p = Vec3::from(q.origin) + Vec3::from(q.edge_a) * u + Vec3::from(q.edge_b) * v;
    (p, Vec2::new(u, v))
}

/// Solid-angle density of choosing a point on `q` seen at distance `dist` under
/// `cos_light` (cosine between the quad's normal and the direction to the shading point,
/// either side), when `q` is picked with probability `pmf`.
pub fn solid_angle_pdf(pmf: f32, q: &Quad, dist: f32, cos_light: f32) -> f32 {
    let c = cos_light.abs();
    let a = area(q);
    if pmf <= 0.0 || c <= 1e-6 || a <= 0.0 {
        return 0.0;
    }
    pmf * dist * dist / (a * c)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A quad with corner `origin`, edges `a`, `b` and light `level`.
    fn quad(origin: Vec3, a: Vec3, b: Vec3, level: u8) -> Quad {
        Quad {
            origin: origin.to_array(),
            edge_a: a.to_array(),
            edge_b: b.to_array(),
            uv_origin: 0,
            uv_a: 0,
            uv_b: 0,
            layer: 0,
            color: u32::from(level) << 28 | 0x00ff_ffff,
        }
    }

    fn unit(level: u8) -> Quad {
        quad(Vec3::ZERO, Vec3::X, Vec3::Z, level)
    }

    fn emitter(quad: u32, block: IVec3, power: f32) -> Emitter {
        Emitter { quad, block, power }
    }

    #[test]
    fn power_is_area_times_level() {
        assert_eq!(light_level(&unit(15)), 15);
        assert!((power(&unit(15)) - 1.0).abs() < 1e-6);
        assert!((power(&unit(3)) - 0.2).abs() < 1e-6);
        let big = quad(Vec3::ZERO, Vec3::X * 2.0, Vec3::Y * 0.5, 15);
        assert!((area(&big) - 1.0).abs() < 1e-6);
        assert_eq!(power(&unit(0)), 0.0);
    }

    #[test]
    fn quads_group_into_blocks_and_the_global_table_matches_their_power() {
        let set = LightSet::build(
            vec![
                emitter(4, IVec3::new(1, 0, 0), 0.5),
                emitter(0, IVec3::ZERO, 1.0),
                emitter(1, IVec3::ZERO, 3.0),
                emitter(9, IVec3::new(5, 0, 0), 0.0),
                emitter(7, IVec3::new(2, 0, 0), 1.5),
            ],
            None,
        );
        assert_eq!(set.len(), 3, "the powerless emitter is left out");
        assert_eq!(set.quads().len(), 4);
        assert!((set.total_power() - 6.0).abs() < 1e-6);
        let b0 = set.blocks()[0];
        assert_eq!((b0.block, b0.count, b0.power), (IVec3::ZERO, 2, 4.0));
        assert_eq!(set.quads()[0].share, 0.25);
        assert_eq!(set.quads()[1].cumulative, 1.0);
        for (i, p) in set.global().implied().iter().enumerate() {
            let want = set.block_pmf(i, Vec3::splat(1000.0));
            assert!((*p as f32 - want).abs() < 1e-6, "block {i}: {p} vs {want}");
        }
        let quad_blocks: Vec<(u32, u32)> = set.quad_blocks().map(|(q, b, _)| (q, b)).collect();
        assert_eq!(quad_blocks, [(0, 0), (1, 0), (4, 1), (7, 2)]);
    }

    #[test]
    fn picking_follows_the_pmf_inside_and_outside_the_grid() {
        // Lights spread over 40 blocks: a cell's list favours its neighbours.
        let emitters: Vec<Emitter> = (0..12)
            .map(|i| {
                emitter(
                    i,
                    IVec3::new(i as i32 * 4, (i % 3) as i32, 0),
                    1.0 + i as f32 * 0.1,
                )
            })
            .collect();
        let set = LightSet::build(emitters, Some(8));
        let g = set.grid().expect("small grid");
        assert_eq!(g.min.x % 8, 0);
        for p in [
            Vec3::new(3.0, 1.0, 0.5),
            Vec3::new(30.0, 0.5, 4.0),
            Vec3::splat(-500.0),
        ] {
            let n = 60u32;
            let mut counts = vec![0u32; set.len()];
            // Stratified (choice, bucket, coin) numbers.
            for i in 0..n {
                for j in 0..n {
                    for k in 0..n {
                        let u = |x: u32| (x as f32 + 0.5) / n as f32;
                        counts[set.pick_block(p, u(i), u(j), u(k))] += 1;
                    }
                }
            }
            let total: f32 = (0..set.len()).map(|b| set.block_pmf(b, p)).sum();
            assert!((total - 1.0).abs() < 1e-4, "pmf sums to {total} at {p}");
            for (b, &c) in counts.iter().enumerate() {
                let got = f64::from(c) / f64::from(n * n * n);
                let want = f64::from(set.block_pmf(b, p));
                assert!(
                    (got - want).abs() < 0.01,
                    "block {b} at {p}: {got} vs {want}"
                );
            }
        }
        // Near the first lights the far ones are much less likely than globally.
        let near = Vec3::new(1.0, 0.5, 0.5);
        let last = set.len() - 1;
        assert!(set.block_pmf(last, near) < 0.5 * set.blocks()[last].power / set.total_power());
        assert!(set.block_pmf(0, near) > 2.0 * set.blocks()[0].power / set.total_power());
    }

    fn far(column: u32, x: i32, z: i32, size: u32, e: f32) -> FarEmitter {
        FarEmitter {
            column,
            corner: IVec3::new(x, 70, z),
            size,
            power: (size * size) as f32 * e,
        }
    }

    #[test]
    fn far_lights_follow_the_detail_blocks_and_both_grids_share_the_pick() {
        // Detail lights near the origin, far lava 40–200 blocks out.
        let near: Vec<Emitter> = (0..6)
            .map(|i| emitter(i, IVec3::new(i as i32 * 3, 64, 2), 1.0))
            .collect();
        let far_lights = vec![
            far(7, 40, 0, 1, 1.0),
            far(3, 48, 16, 2, 1.0),
            far(12, 120, -64, 4, 0.2),
            far(20, 200, 200, 16, 1.0),
        ];
        let set = LightSet::build_with_far(near, far_lights, Some(8));
        assert_eq!(
            (set.first_far(), set.far_len(), set.near_quads()),
            (6, 4, 6)
        );
        let cols: Vec<(u32, u32)> = set.far_columns().collect();
        assert_eq!(
            cols,
            [(3, 6), (7, 7), (12, 8), (20, 9)],
            "far lights by column"
        );
        let b = set.blocks()[9];
        assert_eq!((b.size, b.power), (16, 256.0));
        assert_eq!(
            b.centre(),
            Vec3::new(208.0, 70.0, 208.0),
            "the top face's centre"
        );
        assert_eq!(set.quad_blocks().count(), 6, "far lights have no quad info");
        let g = set.far_grid().expect("far grid");
        assert_eq!(g.min.x % 16, 0);
        // Points: both lists, the far list only, the detail list only, neither.
        for p in [
            Vec3::new(10.0, 64.0, 2.0),
            Vec3::new(44.0, 64.0, 8.0),
            Vec3::new(2.0, 64.0, 2.0),
            Vec3::new(-900.0, 0.0, 0.0),
        ] {
            let n = 60u32;
            let mut counts = vec![0u32; set.len()];
            for i in 0..n {
                for j in 0..n {
                    for k in 0..n {
                        let u = |x: u32| (x as f32 + 0.5) / n as f32;
                        counts[set.pick_block(p, u(i), u(j), u(k))] += 1;
                    }
                }
            }
            let total: f32 = (0..set.len()).map(|b| set.block_pmf(b, p)).sum();
            assert!((total - 1.0).abs() < 1e-4, "pmf sums to {total} at {p}");
            for (b, &c) in counts.iter().enumerate() {
                let got = f64::from(c) / f64::from(n * n * n);
                let want = f64::from(set.block_pmf(b, p));
                assert!(
                    (got - want).abs() < 0.01,
                    "block {b} at {p}: {got} vs {want}"
                );
            }
        }
        // Next to the far lava, it is much likelier than globally.
        let at = Vec3::new(44.0, 64.0, 8.0);
        let global = set.blocks()[7].power / set.total_power();
        assert!(set.block_pmf(7, at) > 2.0 * global);
        let (records, layout) = set.records();
        assert_eq!(layout.first_far, 6);
        assert_ne!(layout.far_cells, 0);
        let r = records[(layout.quads + 9) as usize];
        assert_eq!((r[0], f32::from_bits(r[1]), r[3]), (FAR_LIGHT, 16.0, 20));
        assert_eq!(
            records.len(),
            layout.far_cells as usize + g.cells.len() + g.entries.len()
        );
    }

    #[test]
    fn far_lights_alone_build_no_detail_grid() {
        let set = LightSet::build_with_far(Vec::new(), vec![far(0, 0, 0, 1, 1.0)], Some(8));
        assert!(set.grid().is_none());
        assert!(set.far_grid().is_some());
        assert_eq!((set.first_far(), set.near_quads()), (0, 0));
        assert!((set.block_pmf(0, Vec3::new(0.5, 70.0, 0.5)) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn quads_are_picked_by_share() {
        let set = LightSet::build(
            vec![emitter(0, IVec3::ZERO, 1.0), emitter(1, IVec3::ZERO, 3.0)],
            None,
        );
        let n = 1000;
        let picks = (0..n)
            .filter(|i| set.pick_quad(0, (*i as f32 + 0.5) / n as f32) == 1)
            .count();
        assert_eq!(picks, 750);
        assert_eq!(set.pick_quad(0, 1.0), 1, "u = 1 stays in range");
    }

    #[test]
    fn records_lay_out_blocks_quads_cells_and_entries() {
        let set = LightSet::build(
            vec![
                emitter(3, IVec3::ZERO, 1.0),
                emitter(5, IVec3::new(9, 0, 0), 2.0),
            ],
            Some(4),
        );
        let (records, layout) = set.records();
        let g = set.grid().unwrap();
        assert_eq!(layout.quads, 4);
        assert_eq!(layout.cells, 6);
        assert_eq!(layout.entries, 6 + g.cells.len() as u32);
        assert_eq!(layout.near_quads, 2);
        assert_eq!((layout.far_cells, layout.first_far), (0, 2));
        assert_eq!(records.len(), layout.entries as usize + g.entries.len());
        assert_eq!(records[4][0], 3);
        assert_eq!(f32::from_bits(records[1][0]), 0.5, "first block's centre x");
        let (empty, layout) = LightSet::default().records();
        assert_eq!((empty.len(), layout), (1, RecordLayout::default()));
    }

    #[test]
    fn huge_grids_are_dropped() {
        let set = LightSet::build(
            vec![
                emitter(0, IVec3::ZERO, 1.0),
                emitter(1, IVec3::new(20000, 300, 20000), 1.0),
            ],
            Some(2),
        );
        assert!(set.grid().is_none());
        assert_eq!(set.block_pmf(0, Vec3::ZERO), 0.5);
    }

    #[test]
    fn triangles_have_half_the_area_and_samples_stay_inside() {
        let mut t = unit(15);
        t.layer |= crate::accel::TRIANGLE_BIT;
        assert!((area(&t) - 0.5).abs() < 1e-6);
        assert!((power(&t) - 0.5).abs() < 1e-6);
        let n = 64;
        let mut sum = Vec2::ZERO;
        for i in 0..n {
            for j in 0..n {
                let (_, ab) =
                    sample_point(&t, (i as f32 + 0.5) / n as f32, (j as f32 + 0.5) / n as f32);
                assert!(ab.x + ab.y <= 1.0 + 1e-6, "{ab}");
                sum += ab;
            }
        }
        let c = sum / (n * n) as f32;
        assert!(
            (c - Vec2::splat(1.0 / 3.0)).abs().max_element() < 0.01,
            "{c}"
        );
    }

    #[test]
    fn empty_sets() {
        let set = LightSet::build(vec![emitter(0, IVec3::ZERO, 0.0)], Some(8));
        assert!(set.is_empty());
        assert_eq!(set.total_power(), 0.0);
        assert!(LightSet::build(Vec::new(), None).is_empty());
    }

    #[test]
    fn solid_angle_pdf_integrates_to_the_pick_probability() {
        let q = quad(Vec3::new(-0.5, 2.0, -0.5), Vec3::X, Vec3::Z, 15);
        let pmf = 0.25;
        let n = 200;
        let mut integral = 0.0f64;
        for i in 0..n {
            for j in 0..n {
                let (p, _) =
                    sample_point(&q, (i as f32 + 0.5) / n as f32, (j as f32 + 0.5) / n as f32);
                let d = p.length();
                let cos_light = q.normal().normalize().dot(p / d);
                let pdf = solid_angle_pdf(pmf, &q, d, cos_light);
                let d_omega = area(&q) / (n * n) as f32 * cos_light.abs() / (d * d);
                integral += f64::from(pdf * d_omega);
            }
        }
        assert!((integral - f64::from(pmf)).abs() < 1e-4, "{integral}");
        assert_eq!(solid_angle_pdf(pmf, &q, 2.0, 0.0), 0.0);
        assert_eq!(solid_angle_pdf(0.0, &q, 2.0, 1.0), 0.0);
    }
}
