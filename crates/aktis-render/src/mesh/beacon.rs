//! Beacon beams (M16 task 7, decision 13). The game draws a beam when the beacon stands on
//! a pyramid and the column above lets light through, coloured by the stained glass it
//! passes. Aktis reads both from the grid:
//!
//! - **Pyramid:** the 3×3 layer under the beacon must be beacon base blocks (iron, gold,
//!   emerald, diamond, netherite) where it lies inside the selection; outside it, it is
//!   taken as there.
//! - **Column:** going up from the beacon, the first stained glass (block or pane) starts a
//!   segment of its colour; each later one of another colour starts a segment of the
//!   average of the two. An opaque block (bedrock aside) or tinted glass means no beam at
//!   all, as in the game. Above the selection the column is taken as clear.
//! - **Look:** the game's two layers, still (no scrolling): an inner beam 0.4 blocks wide
//!   turned 45°, its texture repeating every 0.4 blocks, and a glow 0.5 blocks wide at
//!   1/8 opacity, repeating every block. Both are coloured by the segment, emit at 15 and go
//!   to the translucent pass (decision 12), and reach the build limit ([`BEAM_TOP`]).

use aktis_assets::DyeColor;
use aktis_world::BlockGrid;
use glam::{IVec3, Vec2, Vec3};

use super::MeshAssets;

/// The build limit beams reach (the top of the overworld, y 319 being its last block).
pub(crate) const BEAM_TOP: i32 = 320;
/// Half the inner beam's width (blocks).
const BEAM_RADIUS: f32 = 0.2;
/// Half the glow's width (blocks).
const GLOW_RADIUS: f32 = 0.25;
/// The glow's opacity (the game's 32/255).
pub(crate) const GLOW_ALPHA: u8 = 32;

/// One stretch of a beam with one colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BeamSegment {
    /// First block row (world y).
    pub(crate) start: i32,
    /// Row after the last (world y).
    pub(crate) end: i32,
    /// Its colour.
    pub(crate) color: [u8; 3],
}

/// Whether `name` is a block a beacon pyramid may be built of.
fn is_base_block(name: &str) -> bool {
    matches!(
        name.strip_prefix("minecraft:").unwrap_or(name),
        "iron_block" | "gold_block" | "emerald_block" | "diamond_block" | "netherite_block"
    )
}

/// The colour a block gives a beam: stained glass and stained glass panes.
fn glass_color(name: &str) -> Option<[u8; 3]> {
    let n = name.strip_prefix("minecraft:").unwrap_or(name);
    let color = n
        .strip_suffix("_stained_glass")
        .or_else(|| n.strip_suffix("_stained_glass_pane"))?;
    DyeColor::from_name(color).map(DyeColor::texture_rgb)
}

/// The beam of the beacon at `pos`, bottom to top, or `None` when it has none.
pub(crate) fn beam(grid: &BlockGrid, assets: &MeshAssets, pos: IVec3) -> Option<Vec<BeamSegment>> {
    let sel = grid.selection();
    for dz in -1..=1 {
        for dx in -1..=1 {
            let p = pos + IVec3::new(dx, -1, dz);
            if sel.contains(p) && !is_base_block(&grid.state(p).name) {
                return None;
            }
        }
    }
    let white = [255; 3];
    let mut segments = vec![BeamSegment {
        start: pos.y,
        end: BEAM_TOP,
        color: white,
    }];
    for y in pos.y + 1..BEAM_TOP.min(sel.max.y + 1) {
        let p = IVec3::new(pos.x, y, pos.z);
        let id = grid.get(p);
        let name = &grid.state(p).name;
        if let Some(color) = glass_color(name) {
            let last = *segments.last().expect("a segment");
            let next = if segments.len() == 1 {
                color
            } else if color == last.color {
                continue;
            } else {
                std::array::from_fn(|i| {
                    ((u16::from(last.color[i]) + u16::from(color[i])) / 2) as u8
                })
            };
            if next != last.color {
                segments.last_mut().expect("a segment").end = y;
                segments.push(BeamSegment {
                    start: y,
                    end: BEAM_TOP,
                    color: next,
                });
            }
            continue;
        }
        let n = name.strip_prefix("minecraft:").unwrap_or(name);
        let opaque = assets.entry(id).occludes.iter().all(|&o| o) || n == "tinted_glass";
        if opaque && n != "bedrock" {
            return None;
        }
    }
    Some(segments)
}

/// One quad of a beam: corners (world units relative to the block column's corner, top-left,
/// bottom-left, bottom-right, top-right seen from outside), their texture coordinates
/// (0..1 in the picture), and the block row it lies in.
pub(crate) type BeamQuad = ([Vec3; 4], [Vec2; 4], i32);

/// The quads of one segment, `glow` for the outer layer: four sides of a square column
/// around the block's centre line, cut where the texture repeats.
pub(crate) fn segment_quads(seg: &BeamSegment, glow: bool) -> Vec<BeamQuad> {
    let (radius, turn, repeat) = if glow {
        (GLOW_RADIUS, 0.0, 1.0)
    } else {
        (BEAM_RADIUS, -45f32.to_radians(), 2.0 * BEAM_RADIUS)
    };
    // The square's corners, anticlockwise seen from above (+X, +Z at y = 0).
    let corner = |i: usize| {
        let (x, z) = [(-1.0, -1.0), (-1.0, 1.0), (1.0, 1.0), (1.0, -1.0)][i];
        let p = Vec2::from_angle(turn).rotate(Vec2::new(x, z) * radius);
        Vec3::new(0.5 + p.x, 0.0, 0.5 + p.y)
    };
    let mut out = Vec::new();
    let (y0, y1) = (seg.start as f32, seg.end as f32);
    // Rings counted, not summed, so heights stay exact far up the beam.
    let rings = ((seg.end - seg.start) as f32 / repeat - 1e-3)
        .ceil()
        .max(0.0) as i32;
    for k in 0..rings {
        let y = y0 + k as f32 * repeat;
        let top = (y + repeat).min(y1);
        let v = (top - y) / repeat;
        for side in 0..4 {
            // Seen from outside, left to right: corner `side`, then the next one round.
            let (a, b) = (corner(side), corner((side + 1) % 4));
            let up = Vec3::Y;
            out.push((
                [a + up * top, a + up * y, b + up * y, b + up * top],
                [
                    Vec2::new(0.0, 0.0),
                    Vec2::new(0.0, v),
                    Vec2::new(1.0, v),
                    Vec2::new(1.0, 0.0),
                ],
                ((y + top) / 2.0).floor() as i32,
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_and_base_blocks_are_known() {
        assert_eq!(
            glass_color("minecraft:red_stained_glass"),
            Some(DyeColor::Red.texture_rgb())
        );
        assert_eq!(
            glass_color("light_blue_stained_glass_pane"),
            Some(DyeColor::LightBlue.texture_rgb())
        );
        assert_eq!(glass_color("glass"), None);
        assert_eq!(glass_color("tinted_glass"), None);
        assert!(is_base_block("minecraft:netherite_block") && !is_base_block("copper_block"));
    }

    #[test]
    fn segments_are_cut_where_the_texture_repeats() {
        let seg = BeamSegment {
            start: 10,
            end: 13,
            color: [255; 3],
        };
        let glow = segment_quads(&seg, true);
        assert_eq!(glow.len(), 3 * 4, "one ring per block");
        let inner = segment_quads(&seg, false);
        assert_eq!(
            inner.len(),
            8 * 4,
            "3 blocks in 0.4-block rings: 7 full and a part"
        );
        let last = inner.last().unwrap();
        assert!(
            (last.1[1].y - 0.5).abs() < 1e-4,
            "the last ring shows half the texture"
        );
        assert!((last.0[0].y - 13.0).abs() < 1e-4 && last.2 == 12);
        for (c, _, _) in glow.iter().chain(&inner) {
            let n = (c[1] - c[0]).cross(c[2] - c[0]);
            let mid = (c[0] + c[2]) / 2.0 - Vec3::new(0.5, mid_y(c), 0.5);
            assert!(n.dot(mid) > 0.0, "faces out");
            assert!(n.y.abs() < 1e-6);
        }
        // The glow's sides lie 0.25 out; the inner beam's corners are 0.2·√2 out on the axes.
        assert!((glow[0].0[0].x - 0.25).abs() < 1e-5 || (glow[0].0[0].x - 0.75).abs() < 1e-5);
        let r = inner
            .iter()
            .flat_map(|q| q.0)
            .map(|p| Vec2::new(p.x - 0.5, p.z - 0.5).length())
            .fold(0.0f32, f32::max);
        assert!((r - 0.2 * 2f32.sqrt()).abs() < 1e-5);
    }

    fn mid_y(c: &[Vec3; 4]) -> f32 {
        (c[0].y + c[1].y) / 2.0
    }
}
