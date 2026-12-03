//! Water and lava. Their block models have no geometry (the game draws fluids in code), so
//! the mesher builds them here: a box per fluid block whose four top corners sit at heights
//! averaged from the fluid around each corner ([`corner_height`]), so neighbouring blocks
//! meet in a continuous, sloped surface. Level tops and bottoms take the still texture;
//! sloped tops take the flowing texture turned along the slope ([`flow_direction`]) and sides
//! the flowing texture, as in the game (M13 task 5). First animation frame only (see
//! `docs/subsystems/render-core.md` → "Fluids").

use aktis_assets::{Direction, ResourceLocation};
use aktis_world::BlockState;
use glam::{Vec2, Vec3};

use super::Vertex;

/// Which fluid a block holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FluidKind {
    /// Water (translucent, tinted).
    Water,
    /// Lava (opaque, emits light 15).
    Lava,
}

impl FluidKind {
    /// Texture of level tops and bottoms.
    pub(crate) fn texture(self) -> ResourceLocation {
        let path = match self {
            Self::Water => "block/water_still",
            Self::Lava => "block/lava_still",
        };
        ResourceLocation::parse(path).expect("valid fluid texture location")
    }

    /// Texture of sloped tops and sides (M13 task 5).
    pub(crate) fn flow_texture(self) -> ResourceLocation {
        let path = match self {
            Self::Water => "block/water_flow",
            Self::Lava => "block/lava_flow",
        };
        ResourceLocation::parse(path).expect("valid fluid texture location")
    }

    pub(crate) fn emission(self) -> u8 {
        match self {
            Self::Water => 0,
            Self::Lava => 15,
        }
    }
}

/// The fluid in one block state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Fluid {
    pub(crate) kind: FluidKind,
    /// Surface height (0..1) when the block above holds a different fluid or none.
    pub(crate) height: f32,
}

/// Height of a source block's surface, as in the game (8/9 of a block).
pub(crate) const SOURCE_HEIGHT: f32 = 8.0 / 9.0;

/// Blocks that are always underwater even without a `waterlogged` property.
const ALWAYS_WATERLOGGED: &[&str] = &[
    "seagrass",
    "tall_seagrass",
    "kelp",
    "kelp_plant",
    "bubble_column",
];

/// The fluid `state` contains: water/lava blocks (height from `level`), blocks with
/// `waterlogged=true`, and the always-waterlogged plants.
pub(crate) fn fluid_of(state: &BlockState) -> Option<Fluid> {
    let id = state.name.strip_prefix("minecraft:").unwrap_or(&state.name);
    let kind = match id {
        "water" => FluidKind::Water,
        "lava" => FluidKind::Lava,
        _ if state.properties.get("waterlogged").map(String::as_str) == Some("true")
            || ALWAYS_WATERLOGGED.contains(&id) =>
        {
            return Some(Fluid {
                kind: FluidKind::Water,
                height: SOURCE_HEIGHT,
            });
        }
        _ => return None,
    };
    let level: u8 = state
        .properties
        .get("level")
        .and_then(|l| l.parse().ok())
        .unwrap_or(0);
    // Levels 1–7 are flowing water that drops by 1/9 per step; 8+ is falling (full-ish).
    let height = match level {
        1..=7 => f32::from(8 - level) / 9.0,
        _ => SOURCE_HEIGHT,
    };
    Some(Fluid { kind, height })
}

/// What one cell around a top corner holds, for [`corner_height`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum CornerCell {
    /// The same fluid with this surface height; `covered`: the same fluid is above it.
    Fluid {
        /// Surface height (0..1).
        height: f32,
        /// The same fluid is in the block above.
        covered: bool,
    },
    /// No fluid of this kind, and not a full opaque block (air, plants, glass, other fluid).
    Open,
    /// A full opaque block: ignored.
    Solid,
}

/// Height (0..1) of a fluid surface corner from the four cells that share it (Aktis's own
/// rule, after the game's look):
/// - 1 if any of them holds the same fluid with the same fluid above (the column continues
///   up, so the surface meets the block above);
/// - else the weighted mean of the fluid cells' heights (weight 10 for nearly full cells,
///   height ≥ 0.8, so surfaces stay level next to sources; else 1) and of open cells (height
///   0, weight 1, so surfaces dip towards drops); solid cells don't count;
/// - `own` if nothing counts (can't happen for a cell's own corners, which include it).
pub(crate) fn corner_height(cells: [CornerCell; 4], own: f32) -> f32 {
    let mut sum = 0.0;
    let mut weight = 0.0;
    for c in cells {
        match c {
            CornerCell::Fluid { covered: true, .. } => return 1.0,
            CornerCell::Fluid { height, .. } => {
                let w = if height >= 0.8 { 10.0 } else { 1.0 };
                sum += height * w;
                weight += w;
            }
            CornerCell::Open => weight += 1.0,
            CornerCell::Solid => {}
        }
    }
    if weight > 0.0 { sum / weight } else { own }
}

/// Top corner heights of a fluid block, indexed like [`Corners::at`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Corners(pub(crate) [f32; 4]);

impl Corners {
    /// All four corners at `h`.
    #[cfg(test)]
    pub(crate) fn flat(h: f32) -> Self {
        Self([h; 4])
    }

    /// Index of the corner at block-local (`x`, `z`), each 0 or 1: (0,0), (0,1), (1,1), (1,0).
    pub(crate) fn index(x: i32, z: i32) -> usize {
        match (x, z) {
            (0, 0) => 0,
            (0, _) => 1,
            (_, 0) => 3,
            _ => 2,
        }
    }

    /// Height of the corner at block-local (`x`, `z`) (0 or 1 each).
    pub(crate) fn at(&self, x: f32, z: f32) -> f32 {
        self.0[Self::index(x as i32, z as i32)]
    }

    /// Whether the same fluid continues above (all corners at 1: no top face).
    pub(crate) fn full(&self) -> bool {
        self.0.iter().all(|&h| h >= 1.0)
    }
}

/// Corners of face `d` of the fluid box (bottom at 0, top corners at `corners`),
/// counter-clockwise seen from outside, with texture coordinates. Side faces follow the two
/// top corners on their side (a trapezoid where they differ); the top is a quad through all
/// four (not flat where they differ: the preview draws it as triangles 0-1-2, 0-2-3 and the
/// path tracer splits it the same way).
pub(crate) fn face(d: Direction, corners: Corners) -> [(Vec3, Vec2); 4] {
    // Top vertices are made at y = 1 and lowered to their corner's height below.
    let h = 1.0;
    let c: [Vec3; 4] = match d {
        Direction::Up | Direction::Down => {
            let y = if d == Direction::Up { h } else { 0.0 };
            [
                Vec3::new(0.0, y, 0.0),
                Vec3::new(0.0, y, 1.0),
                Vec3::new(1.0, y, 1.0),
                Vec3::new(1.0, y, 0.0),
            ]
        }
        Direction::North | Direction::South => {
            let z = if d == Direction::South { 1.0 } else { 0.0 };
            [
                Vec3::new(0.0, 0.0, z),
                Vec3::new(1.0, 0.0, z),
                Vec3::new(1.0, h, z),
                Vec3::new(0.0, h, z),
            ]
        }
        Direction::West | Direction::East => {
            let x = if d == Direction::East { 1.0 } else { 0.0 };
            [
                Vec3::new(x, 0.0, 0.0),
                Vec3::new(x, 0.0, 1.0),
                Vec3::new(x, h, 1.0),
                Vec3::new(x, h, 0.0),
            ]
        }
    };
    let mut c = c.map(|p| {
        if p.y > 0.5 {
            Vec3::new(p.x, corners.at(p.x, p.z), p.z)
        } else {
            p
        }
    });
    // Winding from the box's corners at full height (a sloped top keeps its orientation).
    let box_c = |i: usize| Vec3::new(c[i].x, if c[i].y > 0.0 { 1.0 } else { 0.0 }, c[i].z);
    let winding = if d == Direction::Up || d == Direction::Down {
        (c[1] - c[0]).cross(c[2] - c[0]).dot(d.normal())
    } else {
        (box_c(1) - box_c(0))
            .cross(box_c(2) - box_c(0))
            .dot(d.normal())
    };
    if winding < 0.0 {
        c.reverse();
    }
    c.map(|p| {
        let uv = match d {
            Direction::Up | Direction::Down => Vec2::new(p.x, p.z),
            Direction::North | Direction::South => Vec2::new(p.x, 1.0 - p.y),
            Direction::West | Direction::East => Vec2::new(p.z, 1.0 - p.y),
        };
        (p, uv)
    })
}

/// Which way a fluid's top flows: down its slope, the negative gradient of the plane
/// through its four corners, as a unit vector (x, z); `None` for a level top.
pub(crate) fn flow_direction(corners: Corners) -> Option<Vec2> {
    let [h00, h01, h11, h10] = corners.0;
    let dx = (h10 + h11 - h00 - h01) * 0.5;
    let dz = (h01 + h11 - h00 - h10) * 0.5;
    let f = Vec2::new(-dx, -dz);
    (f.length() > 1e-4).then(|| f.normalize())
}

/// Texture coordinates of a flowing top's corner at block-local `p`: the middle half of the
/// flowing texture (its frames are drawn at twice the block's scale, as in the game), turned
/// so the texture's downward axis (+v) points along `flow`.
pub(crate) fn flow_uv(p: Vec3, flow: Vec2) -> Vec2 {
    let w = Vec2::new(p.x - 0.5, p.z - 0.5);
    let side = Vec2::new(flow.y, -flow.x);
    Vec2::splat(0.5) + 0.5 * Vec2::new(w.dot(side), w.dot(flow))
}

/// The four vertices of one fluid face at section-local block position `local`, coloured
/// `tint`. `layers` = (still, flowing) texture layers; without a flowing texture every face
/// takes the still one as before M13.
pub(crate) fn face_vertices(
    kind: FluidKind,
    d: Direction,
    corners: Corners,
    local: Vec3,
    layers: [u16; 2],
    tint: [u8; 3],
) -> [Vertex; 4] {
    let flow = flow_direction(corners);
    let flowing = layers[1] != u16::MAX
        && match d {
            Direction::Up => flow.is_some(),
            Direction::Down => false,
            _ => true,
        };
    let layer = layers[usize::from(flowing)];
    face(d, corners).map(|(p, uv)| {
        let uv = match (flowing, flow) {
            (false, _) => uv,
            (true, Some(f)) if d == Direction::Up => flow_uv(p, f),
            // Sides: the top-left quarter of the flowing texture, as the game draws them.
            (true, _) => uv * 0.5,
        };
        Vertex::new(local + p, uv, layer, tint, d, true, kind.emission())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(name: &str, props: &[(&str, &str)]) -> BlockState {
        let mut s = BlockState::new(name);
        for &(k, v) in props {
            s = s.with(k, v);
        }
        s
    }

    #[test]
    fn fluid_kinds_and_heights() {
        let f = fluid_of(&state("minecraft:water", &[("level", "0")])).unwrap();
        assert_eq!((f.kind, f.height), (FluidKind::Water, SOURCE_HEIGHT));
        let f = fluid_of(&state("minecraft:water", &[("level", "7")])).unwrap();
        assert!((f.height - 1.0 / 9.0).abs() < 1e-6);
        let f = fluid_of(&state("minecraft:lava", &[("level", "8")])).unwrap();
        assert_eq!((f.kind, f.height), (FluidKind::Lava, SOURCE_HEIGHT));
        assert!(fluid_of(&state("minecraft:oak_stairs", &[("waterlogged", "true")])).is_some());
        assert!(fluid_of(&state("minecraft:oak_stairs", &[("waterlogged", "false")])).is_none());
        assert!(fluid_of(&state("minecraft:kelp_plant", &[])).is_some());
        assert!(fluid_of(&state("minecraft:stone", &[])).is_none());
    }

    #[test]
    fn faces_wind_counter_clockwise_outwards() {
        for d in Direction::ALL {
            let [a, b, c, _] = face(d, Corners::flat(0.5)).map(|(p, _)| p);
            let n = (b - a).cross(c - a).normalize();
            assert!(n.abs_diff_eq(d.normal(), 1e-6), "{d:?}: {n}");
        }
        // Side faces stop at the surface height and use the bottom part of the texture.
        let side = face(Direction::North, Corners::flat(0.5));
        assert!(side.iter().all(|(p, uv)| p.y <= 0.5 && uv.y >= 0.5));
    }

    #[test]
    fn sloped_faces_follow_their_corners_and_keep_facing_out() {
        // Corners (0,0) 0.9, (0,1) 0.5, (1,1) 0.1, (1,0) 0.5.
        let corners = Corners([0.9, 0.5, 0.1, 0.5]);
        for d in Direction::ALL {
            let f = face(d, corners);
            for (p, _) in f {
                if d != Direction::Down && p.y > 0.0 {
                    assert!((p.y - corners.at(p.x, p.z)).abs() < 1e-6, "{d:?}: {p}");
                }
            }
            // Facing: triangle 0-1-2 points out of the box (up for the top).
            let [a, b, c, _] = f.map(|(p, _)| p);
            assert!((b - a).cross(c - a).dot(d.normal()) > 0.0, "{d:?}");
        }
        // The west side (x = 0) is a trapezoid from 0.9 (z = 0) to 0.5 (z = 1).
        let west = face(Direction::West, corners);
        let tops: Vec<f32> = west
            .iter()
            .filter(|(p, _)| p.y > 0.0)
            .map(|(p, _)| p.y)
            .collect();
        assert_eq!(tops.len(), 2);
        assert!(tops.contains(&0.9) && tops.contains(&0.5));
    }

    #[test]
    fn flow_runs_down_the_slope_and_turns_the_texture() {
        // Level: no flow.
        assert_eq!(flow_direction(Corners::flat(SOURCE_HEIGHT)), None);
        // Higher at x = 0 than at x = 1: flows east (+x).
        let east = flow_direction(Corners([0.9, 0.9, 0.5, 0.5])).unwrap();
        assert!(east.abs_diff_eq(Vec2::X, 1e-6), "{east}");
        // Higher at z = 0: flows south (+z), the texture unturned (u along x, v along z).
        let south = flow_direction(Corners([0.9, 0.5, 0.5, 0.9])).unwrap();
        assert!(south.abs_diff_eq(Vec2::Y, 1e-6), "{south}");
        let uv = |x: f32, z: f32, f: Vec2| flow_uv(Vec3::new(x, 0.7, z), f);
        assert!(uv(0.0, 0.0, south).abs_diff_eq(Vec2::splat(0.25), 1e-6));
        assert!(uv(1.0, 1.0, south).abs_diff_eq(Vec2::splat(0.75), 1e-6));
        // Flowing east, +v points east: moving east increases v.
        assert!(uv(1.0, 0.5, east).y > uv(0.0, 0.5, east).y);
        assert!((uv(0.5, 1.0, east).y - uv(0.5, 0.0, east).y).abs() < 1e-6);
        // Any flow keeps the middle half's area and its handedness (turned, never mirrored).
        let signed_area = |f: Vec2| {
            let [a, b, c] = [uv(0.0, 0.0, f), uv(0.0, 1.0, f), uv(1.0, 1.0, f)];
            (b - a).perp_dot(c - a)
        };
        let reference = signed_area(south);
        for f in [
            east,
            Vec2::new(1.0, 1.0).normalize(),
            Vec2::new(-0.6, 0.8),
            -Vec2::Y,
        ] {
            assert!((signed_area(f) - reference).abs() < 1e-5, "{f}");
        }
        assert!((reference.abs() - 0.25).abs() < 1e-5);
    }

    #[test]
    fn sloped_tops_and_sides_take_the_flowing_texture() {
        let sloped = Corners([0.9, 0.9, 0.5, 0.5]);
        let level = Corners::flat(SOURCE_HEIGHT);
        let layer =
            |d, c| face_vertices(FluidKind::Water, d, c, Vec3::ZERO, [3, 7], [255; 3])[0].layer;
        assert_eq!(layer(Direction::Up, level), 3);
        assert_eq!(layer(Direction::Up, sloped), 7);
        assert_eq!(layer(Direction::North, level), 7);
        assert_eq!(layer(Direction::Down, sloped), 3);
        // Without a flowing texture, everything stays still.
        let still = |d| {
            face_vertices(
                FluidKind::Water,
                d,
                sloped,
                Vec3::ZERO,
                [3, u16::MAX],
                [255; 3],
            )[0]
            .layer
        };
        assert_eq!((still(Direction::Up), still(Direction::East)), (3, 3));
    }

    #[test]
    fn corner_heights() {
        use CornerCell::*;
        let src = Fluid {
            height: SOURCE_HEIGHT,
            covered: false,
        };
        let low = Fluid {
            height: 3.0 / 9.0,
            covered: false,
        };
        let covered = Fluid {
            height: SOURCE_HEIGHT,
            covered: true,
        };
        // Level sea: every corner at source height.
        assert!((corner_height([src; 4], 0.5) - SOURCE_HEIGHT).abs() < 1e-6);
        // Water continuing up anywhere around the corner lifts it to the top.
        assert_eq!(corner_height([src, src, covered, Solid], 0.5), 1.0);
        // Sources dominate flowing water (weight 10).
        let h = corner_height([src, low, low, low], 0.5);
        assert!((h - (10.0 * SOURCE_HEIGHT + 3.0 * 3.0 / 9.0) / 13.0).abs() < 1e-6);
        // Open cells pull the corner down, solid ones don't count.
        assert!((corner_height([low, Open, Solid, Solid], 0.5) - 1.5 / 9.0).abs() < 1e-6);
        assert!((corner_height([low, Solid, Solid, Solid], 0.5) - 3.0 / 9.0).abs() < 1e-6);
        assert_eq!(corner_height([Solid; 4], 0.25), 0.25);
    }
}
