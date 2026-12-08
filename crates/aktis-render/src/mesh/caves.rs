//! Hiding unseen cave faces (M22 task 3): a flood fill of the open cells (every block that
//! isn't a full opaque cube, air included) from outside the selection, so the mesher can
//! drop what only sealed caves see.
//!
//! | Piece | Rule |
//! |---|---|
//! | Closed cell | A block whose six faces are full and opaque ([`MeshAssets`] `occludes`: stone, ores, dirt; not glass, leaves, slabs, fluids) |
//! | Seeds | The open cells along the selection's top, along each side the caller leaves open ([`CaveSides`]: the world past it counts as reached), and the camera's cell when given |
//! | Fill | Through open cells, 6-connected; never through closed ones, nor below the selection |
//! | Visible cell | Reached, or outside the selection |
//! | Mesher | A block in an open cell that wasn't reached is skipped; a face towards a cell that isn't visible is dropped (see [`super::mesh_world`]) |
//!
//! Sections that are uniform (all one block) or missing (all air) are one node each: a
//! uniform open section is reached as a whole. Only mixed (`Dense`) sections keep a bit
//! per cell (512 bytes), so the mask costs a few KiB per loaded chunk. The world outside
//! the selection counts as visible; caves cut by an open side stay. The loader closes a side
//! that far terrain covers, since its boxes hide the cut down to the world's bottom.

use aktis_world::{BlockGrid, Section};
use glam::{IVec2, IVec3};

use super::MeshAssets;

/// A uniform section of closed blocks: never reached.
const CLOSED: u32 = u32::MAX;
/// A uniform (or missing) open section the fill hasn't reached.
const OPEN: u32 = u32::MAX - 1;
/// A uniform open section the fill reached.
const REACHED: u32 = u32::MAX - 2;

/// Which cells of a loaded grid are seen from outside it (see the module docs). Built by
/// [`CaveMask::build`], used by the mesher through [`MeshAssets::set_cave_mask`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaveMask {
    /// The selection's corners.
    min: IVec3,
    max: IVec3,
    /// Section key of `nodes[0]`.
    key_min: IVec3,
    /// Sections per axis.
    dims: IVec3,
    /// Per section: [`CLOSED`], [`OPEN`], [`REACHED`], or an index into `bits`.
    nodes: Vec<u32>,
    /// Reached cells of the mixed sections, bit `y·256 + z·16 + x`.
    bits: Vec<[u64; 64]>,
    /// Open cells the fill reached (uniform sections count 4096).
    reached: u64,
}

/// Which sides of the selection the fill also starts from: an open side means the world
/// past it can be seen, so caves it cuts count as seen. The top is always open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaveSides {
    /// The side at the selection's lowest x.
    pub min_x: bool,
    /// The side at the selection's highest x.
    pub max_x: bool,
    /// The side at the selection's lowest z.
    pub min_z: bool,
    /// The side at the selection's highest z.
    pub max_z: bool,
}

impl CaveSides {
    /// All four sides open: nothing surrounds the selection.
    pub const ALL: Self = Self {
        min_x: true,
        max_x: true,
        min_z: true,
        max_z: true,
    };
    /// All four sides closed: something (far terrain) covers them.
    pub const NONE: Self = Self {
        min_x: false,
        max_x: false,
        min_z: false,
        max_z: false,
    };
}

enum Expand {
    Cell(IVec3),
    Section(IVec3),
}

impl CaveMask {
    /// Fills `grid`'s open cells from the selection's top, its `sides` that are open and
    /// `seed` (the camera's block, if inside). `assets` says which states are closed.
    pub fn build(
        grid: &BlockGrid,
        assets: &MeshAssets,
        sides: CaveSides,
        seed: Option<IVec3>,
    ) -> Self {
        let t = std::time::Instant::now();
        let sel = *grid.selection();
        let closed: Vec<bool> = (0..assets.entries.len())
            .map(|i| assets.entries[i].occludes.iter().all(|&o| o))
            .collect();
        let is_closed =
            |id: aktis_world::BlockId| closed.get(usize::from(id)).copied() == Some(true);
        let key_min = IVec3::new(
            sel.min.x.div_euclid(16),
            sel.min.y.div_euclid(16),
            sel.min.z.div_euclid(16),
        );
        let key_max = IVec3::new(
            sel.max.x.div_euclid(16),
            sel.max.y.div_euclid(16),
            sel.max.z.div_euclid(16),
        );
        let dims = key_max - key_min + 1;
        let mut nodes = vec![OPEN; (dims.x * dims.y * dims.z) as usize];
        let mut bits = Vec::new();
        for (key, section) in grid.sections() {
            let k = key - key_min;
            if k.cmplt(IVec3::ZERO).any() || k.cmpge(dims).any() {
                continue;
            }
            let i = ((k.y * dims.z + k.z) * dims.x + k.x) as usize;
            nodes[i] = match section {
                Section::Uniform(id) if is_closed(*id) => CLOSED,
                Section::Uniform(_) => OPEN,
                Section::Dense(_) => {
                    bits.push([0u64; 64]);
                    (bits.len() - 1) as u32
                }
            };
        }
        let mut mask = Self {
            min: sel.min,
            max: sel.max,
            key_min,
            dims,
            nodes,
            bits,
            reached: 0,
        };

        let mut stack = Vec::new();
        let visit = |mask: &mut Self, p: IVec3, stack: &mut Vec<Expand>| {
            if let Some(e) = mask.mark(grid, &is_closed, p) {
                stack.push(e);
            }
        };
        // Seeds: the top layer and the open sides.
        for x in sel.min.x..=sel.max.x {
            for z in sel.min.z..=sel.max.z {
                visit(&mut mask, IVec3::new(x, sel.max.y, z), &mut stack);
            }
        }
        for y in sel.min.y..=sel.max.y {
            for x in sel.min.x..=sel.max.x {
                if sides.min_z {
                    visit(&mut mask, IVec3::new(x, y, sel.min.z), &mut stack);
                }
                if sides.max_z {
                    visit(&mut mask, IVec3::new(x, y, sel.max.z), &mut stack);
                }
            }
            for z in sel.min.z..=sel.max.z {
                if sides.min_x {
                    visit(&mut mask, IVec3::new(sel.min.x, y, z), &mut stack);
                }
                if sides.max_x {
                    visit(&mut mask, IVec3::new(sel.max.x, y, z), &mut stack);
                }
            }
        }
        if let Some(p) = seed {
            visit(&mut mask, p, &mut stack);
        }
        const SIDES: [IVec3; 6] = [
            IVec3::X,
            IVec3::NEG_X,
            IVec3::Y,
            IVec3::NEG_Y,
            IVec3::Z,
            IVec3::NEG_Z,
        ];
        while let Some(e) = stack.pop() {
            match e {
                Expand::Cell(p) => {
                    for d in SIDES {
                        visit(&mut mask, p + d, &mut stack);
                    }
                }
                Expand::Section(key) => {
                    // The cells just outside each of its six faces.
                    let base = key * 16;
                    for a in 0..16 {
                        for b in 0..16 {
                            for p in [
                                base + IVec3::new(-1, a, b),
                                base + IVec3::new(16, a, b),
                                base + IVec3::new(a, -1, b),
                                base + IVec3::new(a, 16, b),
                                base + IVec3::new(a, b, -1),
                                base + IVec3::new(a, b, 16),
                            ] {
                                visit(&mut mask, p, &mut stack);
                            }
                        }
                    }
                }
            }
        }
        log::info!(
            "cave mask: {} open cells reached, {} mixed sections, {:.1} MiB in {:.0} ms",
            mask.reached,
            mask.bits.len(),
            mask.heap_bytes() as f64 / 1048576.0,
            t.elapsed().as_secs_f64() * 1e3
        );
        mask
    }

    fn node(&self, p: IVec3) -> Option<usize> {
        let k =
            IVec3::new(p.x.div_euclid(16), p.y.div_euclid(16), p.z.div_euclid(16)) - self.key_min;
        if k.cmplt(IVec3::ZERO).any() || k.cmpge(self.dims).any() {
            return None;
        }
        Some(((k.y * self.dims.z + k.z) * self.dims.x + k.x) as usize)
    }

    fn inside(&self, p: IVec3) -> bool {
        p.cmpge(self.min).all() && p.cmple(self.max).all()
    }

    /// Marks `p` reached if it is an open cell inside the selection not reached yet, and
    /// says what to expand from it.
    fn mark(
        &mut self,
        grid: &BlockGrid,
        is_closed: &impl Fn(aktis_world::BlockId) -> bool,
        p: IVec3,
    ) -> Option<Expand> {
        if !self.inside(p) {
            return None;
        }
        let i = self.node(p)?;
        match self.nodes[i] {
            CLOSED | REACHED => None,
            OPEN => {
                self.nodes[i] = REACHED;
                self.reached += 4096;
                Some(Expand::Section(IVec3::new(
                    p.x.div_euclid(16),
                    p.y.div_euclid(16),
                    p.z.div_euclid(16),
                )))
            }
            b => {
                let l = p.rem_euclid(IVec3::splat(16));
                let bit = (l.y * 256 + l.z * 16 + l.x) as usize;
                let word = &mut self.bits[b as usize][bit / 64];
                if *word & (1 << (bit % 64)) != 0 || is_closed(grid.get(p)) {
                    return None;
                }
                *word |= 1 << (bit % 64);
                self.reached += 1;
                Some(Expand::Cell(p))
            }
        }
    }

    /// Whether the cell at `p` is seen from outside: reached by the fill, or outside the
    /// selection. Closed cells inside it are not.
    pub fn visible(&self, p: IVec3) -> bool {
        if !self.inside(p) {
            return true;
        }
        let Some(i) = self.node(p) else {
            return true;
        };
        match self.nodes[i] {
            REACHED => true,
            CLOSED | OPEN => false,
            b => {
                let l = p.rem_euclid(IVec3::splat(16));
                let bit = (l.y * 256 + l.z * 16 + l.x) as usize;
                self.bits[b as usize][bit / 64] & (1 << (bit % 64)) != 0
            }
        }
    }

    /// The chunk columns of `self` where `self` and `other` see different cells, sorted.
    /// Sections are matched by key, so the masks may cover different areas (a moved
    /// selection, M22 task 1): a section `other` lacks, or that the two selections cut
    /// differently, counts as changed, and every chunk does when their heights differ. A
    /// section with a changed view also changes the faces of its neighbours' edge
    /// blocks, so a caller re-meshes these chunks and the ring round them (M22 task 5).
    pub fn changed_chunks(&self, other: &CaveMask) -> Vec<IVec2> {
        let mut out = std::collections::BTreeSet::new();
        let same_height = self.min.y == other.min.y && self.max.y == other.max.y;
        let cut = |m: &CaveMask, key: IVec3| ((key * 16).max(m.min), (key * 16 + 15).min(m.max));
        for (i, &a) in self.nodes.iter().enumerate() {
            let i = i as i32;
            let k = IVec3::new(
                i % self.dims.x,
                i / (self.dims.x * self.dims.z),
                (i / self.dims.x) % self.dims.z,
            );
            let key = self.key_min + k;
            let changed = !same_height
                || cut(self, key) != cut(other, key)
                || match other.node(key * 16) {
                    None => true,
                    Some(j) => {
                        let b = other.nodes[j];
                        let hidden = |n: u32| n == CLOSED || n == OPEN;
                        match (a, b) {
                            _ if hidden(a) && hidden(b) => false,
                            (REACHED, REACHED) => false,
                            (REACHED, _) | (_, REACHED) => true,
                            _ if hidden(a) || hidden(b) => true,
                            _ => self.bits[a as usize] != other.bits[b as usize],
                        }
                    }
                };
            if changed {
                out.insert((key.z, key.x));
            }
        }
        out.into_iter().map(|(z, x)| IVec2::new(x, z)).collect()
    }

    /// Open cells the fill reached (a uniform section counts 4096).
    pub fn reached(&self) -> u64 {
        self.reached
    }

    /// Heap bytes of the mask.
    pub fn heap_bytes(&self) -> u64 {
        (self.nodes.capacity() * 4 + self.bits.capacity() * 512) as u64
    }
}
