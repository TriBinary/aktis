//! Free-shape chunk selections (M18 task 2, ADR 0038): any set of chunks instead of a square
//! around a centre.
//!
//! A [`ChunkSet`] keeps its chunks ordered row by row (z, then x) and is written to project
//! files as row runs, `[z, x0, x1]` for chunks `x0..=x1` of row `z`, so painted shapes stay
//! short in the file.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::Selection;

/// A set of chunks `(x, z)`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "Vec<[i32; 3]>", into = "Vec<[i32; 3]>")]
pub struct ChunkSet {
    /// `(z, x)`, so iteration goes row by row.
    chunks: BTreeSet<(i32, i32)>,
}

impl ChunkSet {
    /// An empty set.
    pub fn new() -> Self {
        Self::default()
    }

    /// The `(2r + 1)²` chunks within `radius` chunks of chunk `center` (the radius tool's
    /// square).
    pub fn square(center: (i32, i32), radius: i32) -> Self {
        let r = radius.max(0);
        let (cx, cz) = center;
        Self::from_runs((cz - r..=cz + r).map(|z| [z, cx - r, cx + r]))
    }

    /// The chunks of row runs `[z, x0, x1]` (ends in either order).
    pub fn from_runs(runs: impl IntoIterator<Item = [i32; 3]>) -> Self {
        let mut chunks = BTreeSet::new();
        for [z, a, b] in runs {
            for x in a.min(b)..=a.max(b) {
                chunks.insert((z, x));
            }
        }
        Self { chunks }
    }

    /// The set as row runs `[z, x0, x1]`, rows north to south, runs west to east.
    pub fn runs(&self) -> Vec<[i32; 3]> {
        let mut out: Vec<[i32; 3]> = Vec::new();
        for &(z, x) in &self.chunks {
            match out.last_mut() {
                Some(run) if run[0] == z && run[2] + 1 == x => run[2] = x,
                _ => out.push([z, x, x]),
            }
        }
        out
    }

    /// Adds chunk `(x, z)`; true if it was new.
    pub fn insert(&mut self, (x, z): (i32, i32)) -> bool {
        self.chunks.insert((z, x))
    }

    /// Removes chunk `(x, z)`; true if it was there.
    pub fn remove(&mut self, (x, z): (i32, i32)) -> bool {
        self.chunks.remove(&(z, x))
    }

    /// Whether chunk `(x, z)` is in the set.
    pub fn contains(&self, (x, z): (i32, i32)) -> bool {
        self.chunks.contains(&(z, x))
    }

    /// Whether the chunk holding block `(x, z)` is in the set.
    pub fn contains_block(&self, x: i32, z: i32) -> bool {
        self.contains((x.div_euclid(16), z.div_euclid(16)))
    }

    /// Number of chunks.
    pub fn len(&self) -> usize {
        self.chunks.len()
    }

    /// Whether the set has no chunks.
    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    /// Chunks `(x, z)`, row by row.
    pub fn iter(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.chunks.iter().map(|&(z, x)| (x, z))
    }

    /// The smallest and largest chunk `(x, z)` of the bounding box, `None` when empty.
    pub fn bounds(&self) -> Option<((i32, i32), (i32, i32))> {
        let z0 = self.chunks.first()?.0;
        let z1 = self.chunks.last()?.0;
        let (x0, x1) = self
            .chunks
            .iter()
            .fold((i32::MAX, i32::MIN), |(a, b), &(_, x)| (a.min(x), b.max(x)));
        Some(((x0, z0), (x1, z1)))
    }

    /// The chunk in the middle of the bounding box (rounded down), `None` when empty.
    pub fn center(&self) -> Option<(i32, i32)> {
        let ((x0, z0), (x1, z1)) = self.bounds()?;
        Some(((x0 + x1).div_euclid(2), (z0 + z1).div_euclid(2)))
    }

    /// The bounding box's whole chunks from `min_y` to `max_y`, `None` when empty.
    pub fn selection(&self, min_y: i32, max_y: i32) -> Option<Selection> {
        let ((x0, z0), (x1, z1)) = self.bounds()?;
        Some(Selection::new(
            glam::IVec3::new(x0 * 16, min_y, z0 * 16),
            glam::IVec3::new(x1 * 16 + 15, max_y, z1 * 16 + 15),
        ))
    }
}

impl From<Vec<[i32; 3]>> for ChunkSet {
    fn from(runs: Vec<[i32; 3]>) -> Self {
        Self::from_runs(runs)
    }
}

impl From<ChunkSet> for Vec<[i32; 3]> {
    fn from(set: ChunkSet) -> Self {
        set.runs()
    }
}

impl FromIterator<(i32, i32)> for ChunkSet {
    fn from_iter<T: IntoIterator<Item = (i32, i32)>>(iter: T) -> Self {
        Self {
            chunks: iter.into_iter().map(|(x, z)| (z, x)).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_round_trip_and_merge() {
        let set = ChunkSet::from_runs([[0, 3, 1], [0, 4, 4], [-2, 7, 7], [0, 9, 10]]);
        assert_eq!(set.len(), 7);
        assert_eq!(set.runs(), vec![[-2, 7, 7], [0, 1, 4], [0, 9, 10]]);
        assert_eq!(ChunkSet::from_runs(set.runs()), set);
        assert!(set.contains((2, 0)) && !set.contains((5, 0)));
        assert!(set.contains_block(7 * 16 + 15, -2 * 16));
        assert!(!set.contains_block(7 * 16 + 16, -2 * 16));
        assert_eq!(
            set.iter().collect::<Vec<_>>()[..2],
            [(7, -2), (1, 0)],
            "row by row"
        );
    }

    #[test]
    fn square_bounds_and_selection() {
        let set = ChunkSet::square((-1, 4), 1);
        assert_eq!(set.len(), 9);
        assert_eq!(set.bounds(), Some(((-2, 3), (0, 5))));
        assert_eq!(set.center(), Some((-1, 4)));
        assert_eq!(
            set.selection(-64, 319),
            Some(Selection::around(glam::IVec3::new(-10, 0, 70), 1, -64, 319))
        );
        let mut set = set;
        assert!(set.remove((0, 5)) && !set.remove((0, 5)));
        assert!(set.insert((3, 3)) && !set.insert((3, 3)));
        assert_eq!(set.center(), Some((0, 4)));
        assert_eq!(ChunkSet::new().bounds(), None);
        assert_eq!(ChunkSet::new().selection(0, 1), None);
    }
}
