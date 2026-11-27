//! Simple water and lava. Their block models have no geometry (the game draws fluids in
//! code), so the mesher builds them here: a box per fluid block whose top sits at a height
//! from the `level` property, using the still textures. No flow direction, sloped corners or
//! animation (see `docs/subsystems/render-core.md` → "Fluids").

use aktis_assets::{Direction, ResourceLocation};
use aktis_world::BlockState;
use glam::{Vec2, Vec3};

use super::Vertex;
use super::tint::WATER;

/// Which fluid a block holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FluidKind {
    /// Water (translucent, tinted).
    Water,
    /// Lava (opaque, emits light 15).
    Lava,
}

impl FluidKind {
    /// Texture used for every face.
    pub(crate) fn texture(self) -> ResourceLocation {
        let path = match self {
            Self::Water => "block/water_still",
            Self::Lava => "block/lava_still",
        };
        ResourceLocation::parse(path).expect("valid fluid texture location")
    }

    pub(crate) fn tint(self) -> [u8; 3] {
        match self {
            Self::Water => WATER,
            Self::Lava => [255; 3],
        }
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

/// Corners of face `d` of the box `[0,1] × [0,h] × [0,1]`, counter-clockwise seen from
/// outside, with texture coordinates.
pub(crate) fn face(d: Direction, h: f32) -> [(Vec3, Vec2); 4] {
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
    let mut c = c;
    if (c[1] - c[0]).cross(c[2] - c[0]).dot(d.normal()) < 0.0 {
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

/// The four vertices of one fluid face at section-local block position `local`.
pub(crate) fn face_vertices(
    kind: FluidKind,
    d: Direction,
    h: f32,
    local: Vec3,
    layer: u16,
) -> [Vertex; 4] {
    face(d, h)
        .map(|(p, uv)| Vertex::new(local + p, uv, layer, kind.tint(), d, true, kind.emission()))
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
            let [a, b, c, _] = face(d, 0.5).map(|(p, _)| p);
            let n = (b - a).cross(c - a).normalize();
            assert!(n.abs_diff_eq(d.normal(), 1e-6), "{d:?}: {n}");
        }
        // Side faces stop at the surface height and use the bottom part of the texture.
        let side = face(Direction::North, 0.5);
        assert!(side.iter().all(|(p, uv)| p.y <= 0.5 && uv.y >= 0.5));
    }
}
