//! The states of pre-1.13 blocks that depend on their sideways neighbours (M22 task 8),
//! set over the loaded grid once the chunks are in, since neighbours may lie in the next
//! chunk. 1.12 worked these out when drawing; today's saves store them.
//!
//! | Block | Rule |
//! |---|---|
//! | Fences | Connect to fences of the same kind (wood or nether brick), to fence gates across their opening, and to solid blocks |
//! | Glass panes, iron bars | Connect to panes, bars, walls and solid blocks (glass included) |
//! | Walls | Sides `low` towards walls, panes, gates across their opening and solid blocks; `up` unless the wall runs straight through |
//! | Stairs | `inner_*` / `outer_*` from the stairs in front and behind with the same half, as the game shapes them |
//! | Chests | `left` / `right` with a chest of the same kind and facing beside it |
//! | Redstone wire | `side` towards wire and redstone components, `up` where wire climbs a solid neighbour, a line through when only one side connects |
//!
//! "Solid" is guessed from the name ([`crate::structure::light::blocks_light`] plus glass;
//! leaves, barriers, shulker boxes, pumpkins and melons don't count, as in the game).
//! Only the given chunks change; their neighbours are read wherever they are loaded. Blocks
//! at the selection's edge see air beyond it.

use glam::IVec3;

use crate::{BlockGrid, BlockId, BlockState, WorldError};

/// What a block is, for the rules above.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Other,
    Solid,
    /// Fences; `true` for nether brick.
    Fence(bool),
    Gate,
    Pane,
    Wall,
    Stairs,
    /// Chests; `true` for trapped chests.
    Chest(bool),
    Wire,
    /// Blocks redstone wire turns towards (torches, levers, buttons, plates, …).
    Power,
    /// Repeaters and observers: wire turns towards them only along their facing.
    Directed,
}

fn kind(state: &BlockState) -> Kind {
    let id = state.name.strip_prefix("minecraft:").unwrap_or(&state.name);
    if id == "nether_brick_fence" {
        Kind::Fence(true)
    } else if id.ends_with("_fence") {
        Kind::Fence(false)
    } else if id.ends_with("_fence_gate") {
        Kind::Gate
    } else if id.ends_with("glass_pane") || id == "iron_bars" {
        Kind::Pane
    } else if id.ends_with("_wall") {
        Kind::Wall
    } else if id.ends_with("_stairs") {
        Kind::Stairs
    } else if id == "chest" || id == "trapped_chest" {
        Kind::Chest(id == "trapped_chest")
    } else if id == "redstone_wire" {
        Kind::Wire
    } else if id.starts_with("redstone_") && id.contains("torch")
        || id.ends_with("_button")
        || id.ends_with("_pressure_plate")
        || matches!(
            id,
            "redstone_block" | "lever" | "detector_rail" | "daylight_detector" | "comparator"
        )
    {
        Kind::Power
    } else if matches!(id, "repeater" | "observer") {
        Kind::Directed
    } else if is_solid(id, state) {
        Kind::Solid
    } else {
        Kind::Other
    }
}

fn is_solid(id: &str, state: &BlockState) -> bool {
    let exception = id.ends_with("leaves")
        || id.ends_with("shulker_box")
        || matches!(
            id,
            "barrier" | "carved_pumpkin" | "jack_o_lantern" | "pumpkin" | "melon"
        );
    !exception
        && (crate::structure::light::blocks_light(state)
            || id.ends_with("glass") && !id.ends_with("pane"))
}

/// North, east, south, west: offsets and names, clockwise.
const DIRS: [(IVec3, &str); 4] = [
    (IVec3::new(0, 0, -1), "north"),
    (IVec3::new(1, 0, 0), "east"),
    (IVec3::new(0, 0, 1), "south"),
    (IVec3::new(-1, 0, 0), "west"),
];

fn dir_index(name: &str) -> Option<usize> {
    DIRS.iter().position(|(_, n)| *n == name)
}

/// Sets the neighbour-dependent states of every block in `chunks`.
pub(crate) fn connect(grid: &mut BlockGrid, chunks: &[(i32, i32)]) -> Result<(), WorldError> {
    if chunks.is_empty() {
        return Ok(());
    }
    let kinds: Vec<Kind> = grid.states().iter().map(|(_, s)| kind(s)).collect();
    let kind_of = |id: BlockId| kinds.get(usize::from(id)).copied().unwrap_or(Kind::Other);
    let sel = *grid.selection();
    let (sy0, sy1) = (sel.min.y.div_euclid(16), sel.max.y.div_euclid(16));
    let mut changes: Vec<(IVec3, BlockState)> = Vec::new();
    for &(cx, cz) in chunks {
        for sy in sy0..=sy1 {
            let key = IVec3::new(cx, sy, cz);
            let Some(section) = grid.section(key) else {
                continue;
            };
            for i in 0..4096 {
                let (x, y, z) = (i % 16, i / 256, (i / 16) % 16);
                let id = section.get(x, y, z);
                if matches!(
                    kind_of(id),
                    Kind::Other | Kind::Solid | Kind::Power | Kind::Gate | Kind::Directed
                ) {
                    continue;
                }
                let pos = key * 16 + IVec3::new(x as i32, y as i32, z as i32);
                let state = grid.states().get(id);
                let new = shape(grid, &kind_of, pos, id, state);
                if new != *state {
                    changes.push((pos, new));
                }
            }
        }
    }
    let n = changes.len();
    for (pos, state) in changes {
        let id = grid.states_mut().intern(state)?;
        grid.set(pos, id);
    }
    if n > 0 {
        log::debug!("pre-1.13 chunks: {n} blocks connected to their neighbours");
    }
    Ok(())
}

/// The state of the block `id` at `pos` with its neighbours taken into account.
fn shape(
    grid: &BlockGrid,
    kind_of: &impl Fn(BlockId) -> Kind,
    pos: IVec3,
    id: BlockId,
    state: &BlockState,
) -> BlockState {
    let at = |p: IVec3| {
        let id = grid.get(p);
        (kind_of(id), grid.states().get(id))
    };
    let prop = |s: &BlockState, k: &str| s.properties.get(k).cloned().unwrap_or_default();
    // A gate connects across its opening: its facing's axis differs from the direction.
    let gate_across =
        |s: &BlockState, d: usize| dir_index(&prop(s, "facing")).is_some_and(|f| f % 2 != d % 2);
    let mut out = state.clone();
    match kind_of(id) {
        Kind::Fence(nether) => {
            for (d, (off, name)) in DIRS.iter().enumerate() {
                let (k, s) = at(pos + *off);
                let on = match k {
                    Kind::Fence(n) => n == nether,
                    Kind::Gate => gate_across(s, d),
                    Kind::Solid => true,
                    _ => false,
                };
                out.properties.insert((*name).to_owned(), on.to_string());
            }
        }
        Kind::Pane => {
            for (off, name) in DIRS {
                let on = matches!(at(pos + off).0, Kind::Pane | Kind::Wall | Kind::Solid);
                out.properties.insert(name.to_owned(), on.to_string());
            }
        }
        Kind::Wall => {
            let mut on = [false; 4];
            for (d, (off, _)) in DIRS.iter().enumerate() {
                let (k, s) = at(pos + *off);
                on[d] = match k {
                    Kind::Wall | Kind::Pane | Kind::Solid => true,
                    Kind::Gate => gate_across(s, d),
                    _ => false,
                };
            }
            for (d, (_, name)) in DIRS.iter().enumerate() {
                out.properties.insert(
                    (*name).to_owned(),
                    if on[d] { "low" } else { "none" }.to_owned(),
                );
            }
            let straight =
                (on[0] && on[2] && !on[1] && !on[3]) || (on[1] && on[3] && !on[0] && !on[2]);
            out.properties
                .insert("up".to_owned(), (!straight).to_string());
        }
        Kind::Stairs => {
            out.properties
                .insert("shape".to_owned(), stair_shape(&at, pos, state).to_owned());
        }
        Kind::Chest(trapped) => {
            let ty = dir_index(&prop(state, "facing")).map_or("single", |f| {
                let partner = |d: usize| {
                    let (k, s) = at(pos + DIRS[d].0);
                    k == Kind::Chest(trapped) && prop(s, "facing") == DIRS[f].1
                };
                if partner((f + 1) % 4) {
                    "left"
                } else if partner((f + 3) % 4) {
                    "right"
                } else {
                    "single"
                }
            });
            out.properties.insert("type".to_owned(), ty.to_owned());
        }
        Kind::Wire => {
            let above_solid = at(pos + IVec3::Y).0 == Kind::Solid;
            let mut side = [None::<&str>; 4];
            for (d, (off, _)) in DIRS.iter().enumerate() {
                let n = pos + *off;
                let (k, s) = at(n);
                side[d] = if match k {
                    Kind::Wire | Kind::Power => true,
                    Kind::Directed => dir_index(&prop(s, "facing")).is_some_and(|f| f % 2 == d % 2),
                    _ => false,
                } {
                    Some("side")
                } else if k == Kind::Solid && !above_solid && at(n + IVec3::Y).0 == Kind::Wire {
                    Some("up")
                } else if k != Kind::Solid && at(n - IVec3::Y).0 == Kind::Wire {
                    Some("side")
                } else {
                    None
                };
            }
            // One connection draws a line through the block.
            if side.iter().filter(|s| s.is_some()).count() == 1 {
                let d = side.iter().position(Option::is_some).unwrap_or(0);
                side[(d + 2) % 4] = Some("side");
            }
            for (d, (_, name)) in DIRS.iter().enumerate() {
                out.properties
                    .insert((*name).to_owned(), side[d].unwrap_or("none").to_owned());
            }
        }
        _ => {}
    }
    out
}

/// `straight`, `inner_left`/`inner_right` or `outer_left`/`outer_right`: a stair turns
/// outwards when the stair in front of it (where it faces) runs across it, inwards when
/// the one behind does, unless a stair beside it continues the run.
fn stair_shape<'a>(
    at: &impl Fn(IVec3) -> (Kind, &'a BlockState),
    pos: IVec3,
    state: &BlockState,
) -> &'static str {
    let prop = |s: &BlockState, k: &str| s.properties.get(k).cloned().unwrap_or_default();
    let Some(f) = dir_index(&prop(state, "facing")) else {
        return "straight";
    };
    let half = prop(state, "half");
    let stair = |p: IVec3| {
        let (k, s) = at(p);
        (k == Kind::Stairs && prop(s, "half") == half)
            .then(|| dir_index(&prop(s, "facing")))
            .flatten()
    };
    // A neighbour in direction `d` that is a stair with this stair's facing and half
    // blocks the turn.
    let free = |d: usize| stair(pos + DIRS[d].0) != Some(f);
    let left = (f + 3) % 4;
    if let Some(g) = stair(pos + DIRS[f].0)
        && g % 2 != f % 2
        && free((g + 2) % 4)
    {
        return if g == left {
            "outer_left"
        } else {
            "outer_right"
        };
    }
    if let Some(g) = stair(pos + DIRS[(f + 2) % 4].0)
        && g % 2 != f % 2
        && free(g)
    {
        return if g == left {
            "inner_left"
        } else {
            "inner_right"
        };
    }
    "straight"
}
