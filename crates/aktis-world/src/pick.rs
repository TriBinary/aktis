//! Picking: the first visible block along a ray through a [`BlockGrid`] (click to focus,
//! M11 task 2). Whole blocks only: a slab or a flower counts as its full cube.

use glam::{IVec3, Vec3};

use crate::{BlockGrid, BlockStates};

/// The first block a ray enters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockHit {
    /// The block's position (world block coordinates).
    pub block: IVec3,
    /// Distance along the ray (in units of the ray's direction) where it enters the block;
    /// `0` when the ray starts inside it.
    pub t: f32,
    /// Unit axis of the face it entered through, pointing back at the ray; zero when the
    /// ray starts inside the block.
    pub normal: IVec3,
}

/// Whether picking passes through blocks named `name`: air of every kind and blocks the
/// game never draws (barrier, light, structure void).
pub fn is_unseen(name: &str) -> bool {
    matches!(
        name,
        "minecraft:air"
            | "minecraft:cave_air"
            | "minecraft:void_air"
            | "minecraft:barrier"
            | "minecraft:light"
            | "minecraft:structure_void"
    )
}

impl BlockStates {
    /// For every id, whether a pick stops at that state (see [`is_unseen`]).
    pub fn pickable(&self) -> Vec<bool> {
        self.iter().map(|(_, s)| !is_unseen(&s.name)).collect()
    }
}

impl BlockGrid {
    /// The first block along `origin + t·dir` (`0 ≤ t ≤ max_t`, world coordinates) whose id
    /// is `true` in `solid` (ids past its end count as `false`); see
    /// [`BlockStates::pickable`]. Steps cell by cell through the selection (Amanatides and
    /// Woo); `None` if the ray leaves it or reaches `max_t` first.
    pub fn pick(&self, origin: Vec3, dir: Vec3, max_t: f32, solid: &[bool]) -> Option<BlockHit> {
        let sel = self.selection();
        let (lo, hi) = (sel.min.as_vec3(), (sel.max + 1).as_vec3());
        // Clip to the selection box.
        let (mut t0, mut t1) = (0.0f32, max_t);
        for k in 0..3 {
            if dir[k] == 0.0 {
                if origin[k] < lo[k] || origin[k] >= hi[k] {
                    return None;
                }
                continue;
            }
            let (a, b) = ((lo[k] - origin[k]) / dir[k], (hi[k] - origin[k]) / dir[k]);
            t0 = t0.max(a.min(b));
            t1 = t1.min(a.max(b));
        }
        // Also stops on NaN (a degenerate ray).
        if matches!(
            t0.partial_cmp(&t1),
            None | Some(std::cmp::Ordering::Greater)
        ) {
            return None;
        }
        // The cell at the entry point; on the box's far faces, step back inside.
        let p = origin + dir * t0;
        let mut cell = p.floor().as_ivec3().clamp(sel.min, sel.max);
        // The entry face, if the ray started outside the box.
        let mut normal = IVec3::ZERO;
        if t0 > 0.0 {
            for k in 0..3 {
                if dir[k] != 0.0 {
                    let face = if dir[k] > 0.0 { lo[k] } else { hi[k] };
                    if ((face - origin[k]) / dir[k] - t0).abs() <= 1e-6 * t0.max(1.0) {
                        normal[k] = if dir[k] > 0.0 { -1 } else { 1 };
                        break;
                    }
                }
            }
        }
        let step = IVec3::new(
            dir.x.signum() as i32,
            dir.y.signum() as i32,
            dir.z.signum() as i32,
        );
        let mut next = Vec3::splat(f32::INFINITY);
        let mut delta = Vec3::splat(f32::INFINITY);
        for k in 0..3 {
            if dir[k] != 0.0 {
                let edge = cell[k] as f32 + if dir[k] > 0.0 { 1.0 } else { 0.0 };
                next[k] = (edge - origin[k]) / dir[k];
                delta[k] = 1.0 / dir[k].abs();
            }
        }
        let mut t = t0;
        loop {
            let id = usize::from(self.get(cell));
            if solid.get(id).copied().unwrap_or(false) {
                return Some(BlockHit {
                    block: cell,
                    t,
                    normal,
                });
            }
            let k = if next.x <= next.y && next.x <= next.z {
                0
            } else if next.y <= next.z {
                1
            } else {
                2
            };
            t = next[k];
            if t > t1 {
                return None;
            }
            cell[k] += step[k];
            if cell[k] < sel.min[k] || cell[k] > sel.max[k] {
                return None;
            }
            normal = IVec3::ZERO;
            normal[k] = -step[k];
            next[k] += delta[k];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BlockState, Selection};

    /// A selection round (100, 64, -50) with stone at the given offsets and a barrier.
    fn fixture(stone: &[IVec3], barrier: IVec3) -> (BlockGrid, Vec<bool>) {
        let base = IVec3::new(100, 64, -50);
        let mut grid = BlockGrid::new(Selection::new(base - 16, base + 15));
        let id = grid
            .states_mut()
            .intern(BlockState::new("minecraft:stone"))
            .unwrap();
        for &s in stone {
            grid.set(base + s, id);
        }
        let b = grid
            .states_mut()
            .intern(BlockState::new("minecraft:barrier"))
            .unwrap();
        grid.set(base + barrier, b);
        let solid = grid.states().pickable();
        (grid, solid)
    }

    const BASE: Vec3 = Vec3::new(100.0, 64.0, -50.0);

    #[test]
    fn finds_the_nearest_block_and_its_face() {
        let (grid, solid) = fixture(&[IVec3::new(0, 0, 5), IVec3::new(0, 0, 9)], IVec3::ZERO);
        // From the middle of block (0, 0, 0) towards +z: the barrier is skipped.
        let o = BASE + Vec3::new(0.5, 0.5, 0.5);
        let hit = grid.pick(o, Vec3::Z, 100.0, &solid).unwrap();
        assert_eq!(hit.block, IVec3::new(100, 64, -45));
        assert!((hit.t - 4.5).abs() < 1e-4, "{}", hit.t);
        assert_eq!(hit.normal, IVec3::new(0, 0, -1));
        // Backwards: nothing until the selection's edge.
        assert_eq!(grid.pick(o, -Vec3::Z, 100.0, &solid), None);
        // Not far enough.
        assert_eq!(grid.pick(o, Vec3::Z, 4.0, &solid), None);
    }

    #[test]
    fn diagonal_rays_hit_where_they_enter() {
        let (grid, solid) = fixture(&[IVec3::new(3, -2, 4)], IVec3::new(1, 1, 1));
        let o = BASE + Vec3::new(0.25, 0.75, 0.5);
        let target = BASE + Vec3::new(3.5, -1.5, 4.5);
        let dir = (target - o).normalize();
        let hit = grid.pick(o, dir, 100.0, &solid).unwrap();
        assert_eq!(hit.block, IVec3::new(103, 62, -46));
        // The entry point lies on the block's surface, on the face named by the normal.
        let p = o + dir * hit.t;
        let local = p - hit.block.as_vec3();
        assert!(local.cmpge(Vec3::splat(-1e-3)).all() && local.cmple(Vec3::splat(1.001)).all());
        let k = hit.normal.abs().max_position();
        let on_face = if hit.normal[k] < 0 { 0.0 } else { 1.0 };
        assert!(
            (local[k] - on_face).abs() < 1e-3,
            "{local} {:?}",
            hit.normal
        );
    }

    #[test]
    fn rays_from_outside_enter_the_selection() {
        let (grid, solid) = fixture(&[IVec3::new(0, -16, 0)], IVec3::new(1, 1, 1));
        // From 40 blocks above the selection, straight down onto the bottom layer.
        let o = BASE + Vec3::new(0.5, 56.0, 0.5);
        let hit = grid.pick(o, -Vec3::Y, 200.0, &solid).unwrap();
        assert_eq!(hit.block, IVec3::new(100, 48, -50));
        assert!((hit.t - 71.0).abs() < 1e-3, "{}", hit.t);
        assert_eq!(hit.normal, IVec3::Y);
        // Missing the selection altogether.
        let beside = BASE + Vec3::new(40.0, 0.5, 0.5);
        assert_eq!(grid.pick(beside, Vec3::Z, 200.0, &solid), None);
    }

    #[test]
    fn starting_inside_a_block_hits_at_zero() {
        let (grid, solid) = fixture(&[IVec3::new(2, 2, 2)], IVec3::new(1, 1, 1));
        let hit = grid
            .pick(BASE + Vec3::splat(2.5), Vec3::X, 10.0, &solid)
            .unwrap();
        assert_eq!((hit.t, hit.normal), (0.0, IVec3::ZERO));
    }

    #[test]
    fn unseen_blocks_are_not_pickable() {
        assert!(is_unseen("minecraft:cave_air") && is_unseen("minecraft:light"));
        assert!(!is_unseen("minecraft:water") && !is_unseen("minecraft:glass"));
    }
}
