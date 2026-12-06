//! Rain and snow streaks for `gbuffers_weather` (M19 task 5c, ADR 0043): the game's
//! weather quads, re-implemented from how they look in the game.
//!
//! Every block column within [`WEATHER_RADIUS`] of the camera gets one vertical quad,
//! 1 block wide, centred on the column and turned to face the camera, from the top of the
//! column's highest block (or 10 blocks below the eye, whichever is higher) to 10 blocks
//! above the eye. The texture (`environment/rain.png` or `snow.png`, 1 block across, 4 blocks
//! high) scrolls down with `frameTimeCounter`, from a random start per column: rain at
//! [`RAIN_SPEED`], snow at [`SNOW_SPEED`] blocks a second. The alpha is `rainStrength`,
//! halved towards the edge of the radius. Vertex UVs are unorm16 and can't repeat, so a quad
//! is cut where the texture wraps.

use aktis_world::{BlockGrid, Light};
use glam::{DVec3, IVec3, Vec2, Vec3};

use crate::geometry::{PackVertex, f16_bits};

/// Columns this far from the camera (horizontally, in blocks) get streaks (the game's 10).
pub const WEATHER_RADIUS: i32 = 10;

/// Rain falls this many blocks a second.
pub const RAIN_SPEED: f32 = 10.0;

/// Snow falls this many blocks a second.
pub const SNOW_SPEED: f32 = 1.0;

/// Biomes colder than this snow instead of rain (the game's freezing temperature).
pub const SNOW_BELOW: f32 = 0.15;

/// One block column round the camera.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeatherColumn {
    /// World x and z of the column.
    pub x: i32,
    /// World z.
    pub z: i32,
    /// World y where the weather stops: the top of the highest block (`None`: no block).
    pub ground: Option<i32>,
    /// Snow, not rain.
    pub snow: bool,
    /// The light the streaks get.
    pub light: Light,
}

/// The columns round `eye` with no world: no blocks, every column snowing or not, all with
/// the camera's light.
pub fn open_columns(eye: IVec3, snow: bool, light: Light) -> Vec<WeatherColumn> {
    square(eye)
        .map(|(x, z)| WeatherColumn {
            x,
            z,
            ground: None,
            snow,
            light,
        })
        .collect()
}

/// The columns round `eye` in `grid`: the ground is the top of the highest non-air block in
/// the selection; `snow(x, z)` says whether the column snows. The light is the grid's at the
/// column's ground or the eye's height, whichever is higher.
pub fn grid_columns(
    grid: &BlockGrid,
    eye: IVec3,
    snow: impl Fn(IVec3) -> bool,
) -> Vec<WeatherColumn> {
    let sel = grid.selection();
    let states = grid.states();
    let solid = |p: IVec3| {
        let id = grid.get(p);
        id != aktis_world::AIR
            && !matches!(
                states.get(id).name.as_str(),
                "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
            )
    };
    square(eye)
        .map(|(x, z)| {
            let ground = (sel.min.y..=sel.max.y)
                .rev()
                .find(|&y| solid(IVec3::new(x, y, z)))
                .map(|y| y + 1);
            let y = ground.map_or(eye.y, |g| g.max(eye.y));
            WeatherColumn {
                x,
                z,
                ground,
                snow: snow(IVec3::new(x, y, z)),
                light: grid.light(IVec3::new(x, y, z)),
            }
        })
        .collect()
}

fn square(eye: IVec3) -> impl Iterator<Item = (i32, i32)> {
    let r = WEATHER_RADIUS;
    (-r..=r).flat_map(move |dz| {
        (-r..=r)
            .filter(move |dx| dx * dx + dz * dz <= r * r)
            .map(move |dx| (eye.x + dx, eye.z + dz))
    })
}

/// The streak quads (4 vertices each, positions relative to `origin`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WeatherMesh {
    /// Quads drawn with the rain texture.
    pub rain: Vec<PackVertex>,
    /// Quads drawn with the snow texture.
    pub snow: Vec<PackVertex>,
}

/// Builds the streaks for `columns` seen from `eye`, `rain` (0–1, nothing at 0) at
/// `time` seconds (`frameTimeCounter`).
pub fn weather_mesh(
    columns: &[WeatherColumn],
    eye: DVec3,
    origin: IVec3,
    rain: f32,
    time: f32,
) -> WeatherMesh {
    let mut mesh = WeatherMesh::default();
    if rain <= 0.0 {
        return mesh;
    }
    let r2 = (WEATHER_RADIUS * WEATHER_RADIUS) as f32;
    let eye_y = eye.y.floor() as i32;
    for c in columns {
        let bottom = c.ground.map_or(eye_y - 10, |g| g.max(eye_y - 10));
        let top = eye_y + 10;
        if bottom >= top {
            continue;
        }
        let centre = DVec3::new(f64::from(c.x) + 0.5, 0.0, f64::from(c.z) + 0.5);
        let d = Vec2::new((centre.x - eye.x) as f32, (centre.z - eye.z) as f32);
        let dist2 = d.length_squared();
        // Across the quad: perpendicular to the view direction (any direction straight up).
        let across = if dist2 > 1e-6 {
            Vec3::new(-d.y, 0.0, d.x) / dist2.sqrt() * 0.5
        } else {
            Vec3::new(0.5, 0.0, 0.0)
        };
        let alpha = ((1.0 - dist2 / r2).max(0.0) * 0.5 + 0.5) * rain.min(1.0);
        let speed = if c.snow { SNOW_SPEED } else { RAIN_SPEED };
        // v at world y: 4 blocks per texture height, scrolled down over time.
        let phase = (time * speed + hash(c.x, c.z) * 4.0) * 0.25;
        let base = (centre - origin.as_dvec3()).as_vec3();
        let out = if c.snow {
            &mut mesh.snow
        } else {
            &mut mesh.rain
        };
        let light = [
            f16_bits(f32::from(c.light.block) * 16.0),
            f16_bits(f32::from(c.light.sky) * 16.0),
        ];
        let normal = -Vec3::new(d.x, 0.0, d.y).normalize_or(Vec3::Z);
        // Cut at every whole v (each 4 blocks, offset by the phase).
        let v_at = |y: f32| y * 0.25 + phase;
        let mut y0 = bottom as f32;
        let top = top as f32;
        while y0 < top {
            let v0 = v_at(y0);
            let next = (v0.floor() + 1.0 - phase) * 4.0;
            let y1 = next.min(top).max(y0 + 1e-3);
            let lo = v0 - v0.floor();
            let hi = (v_at(y1) - v0.floor()).min(1.0);
            quad(out, base, across, [y0, y1], [lo, hi], alpha, light, normal);
            y0 = y1;
        }
    }
    mesh
}

/// A column's random start, 0..1 (the same every frame).
fn hash(x: i32, z: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B9) ^ (z as u32).wrapping_mul(0x85EB_CA6B);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// One quad from `y[0]` to `y[1]`, `v[0]`..`v[1]` measured up the texture (0..1).
#[allow(clippy::too_many_arguments)]
fn quad(
    out: &mut Vec<PackVertex>,
    base: Vec3,
    across: Vec3,
    y: [f32; 2],
    v: [f32; 2],
    alpha: f32,
    lightmap: [u16; 2],
    normal: Vec3,
) {
    let unorm16 = |t: f32| (t.clamp(0.0, 1.0) * 65535.0).round() as u16;
    let snorm8 = |t: f32| (t.clamp(-1.0, 1.0) * 127.0).round() as i8;
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    // Texture rows run top to bottom, so higher y takes the smaller v: v = 1 − (v along y).
    let (vb, vt) = (1.0 - v[0], 1.0 - v[1]);
    let mid = [unorm16(0.5), unorm16((vb + vt) * 0.5)];
    let tangent = across.normalize_or_zero();
    let corners = [
        (base - across + Vec3::Y * y[0], [0.0, vb]),
        (base + across + Vec3::Y * y[0], [1.0, vb]),
        (base + across + Vec3::Y * y[1], [1.0, vt]),
        (base - across + Vec3::Y * y[1], [0.0, vt]),
    ];
    out.extend(corners.map(|(p, t)| PackVertex {
        position: p.to_array(),
        color: [255, 255, 255, a],
        uv: [unorm16(t[0]), unorm16(t[1])],
        lightmap,
        normal: [snorm8(normal.x), snorm8(normal.y), snorm8(normal.z), 0],
        entity: PackVertex::NO_ENTITY,
        mid_uv: mid,
        tangent: [snorm8(tangent.x), snorm8(tangent.y), snorm8(tangent.z), 127],
        mid_block: [0; 4],
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIGHT: Light = Light { block: 0, sky: 15 };

    fn ys(q: &[PackVertex]) -> (f32, f32) {
        (q[0].position[1], q[2].position[1])
    }

    #[test]
    fn columns_fill_the_radius() {
        let c = open_columns(IVec3::new(5, 64, -3), false, LIGHT);
        assert!(c.iter().all(|c| {
            let (dx, dz) = (c.x - 5, c.z + 3);
            dx * dx + dz * dz <= 100
        }));
        assert!(c.iter().any(|c| c.x == 15 && c.z == -3));
        assert!(
            !c.iter().any(|c| c.x == 15 && c.z == -2),
            "outside the circle"
        );
        assert_eq!(c.len(), 317);
    }

    #[test]
    fn grid_columns_stop_at_the_highest_block() {
        use aktis_world::{BlockState, Selection};
        let sel = Selection::new(IVec3::new(-16, 0, -16), IVec3::new(15, 127, 15));
        let mut grid = BlockGrid::new(sel);
        let stone = grid
            .states_mut()
            .intern(BlockState::new("minecraft:stone"))
            .unwrap();
        let cave_air = grid
            .states_mut()
            .intern(BlockState::new("minecraft:cave_air"))
            .unwrap();
        grid.set(IVec3::new(2, 70, 0), stone);
        grid.set(IVec3::new(2, 40, 0), stone);
        grid.set(IVec3::new(-3, 90, 1), cave_air);
        let c = grid_columns(&grid, IVec3::new(0, 64, 0), |p| p.x < 0);
        let at = |x, z| c.iter().find(|c| c.x == x && c.z == z).unwrap();
        assert_eq!(at(2, 0).ground, Some(71), "the top of the highest block");
        assert_eq!(at(-3, 1).ground, None, "cave air is air");
        assert!(at(-3, 1).snow && !at(2, 0).snow);
        assert_eq!(c.len(), 317);
    }

    #[test]
    fn no_streaks_without_rain() {
        let c = open_columns(IVec3::new(0, 64, 0), false, LIGHT);
        let m = weather_mesh(&c, DVec3::new(0.5, 64.5, 0.5), IVec3::ZERO, 0.0, 0.0);
        assert!(m.rain.is_empty() && m.snow.is_empty());
    }

    #[test]
    fn streaks_span_the_open_column_cut_at_texture_wraps() {
        let eye = DVec3::new(0.5, 64.5, 0.5);
        let c = [WeatherColumn {
            x: 3,
            z: 0,
            ground: None,
            snow: false,
            light: LIGHT,
        }];
        for time in [0.0, 0.37, 5.1] {
            let m = weather_mesh(&c, eye, IVec3::ZERO, 1.0, time);
            assert!(m.snow.is_empty());
            let quads: Vec<_> = m.rain.chunks(4).collect();
            // 20 blocks at 4 blocks a texture: 5 or 6 pieces, touching end to end.
            assert!((5..=6).contains(&quads.len()), "{}", quads.len());
            assert_eq!(ys(quads[0]).0, 54.0);
            assert_eq!(ys(quads.last().unwrap()).1, 74.0);
            for w in quads.windows(2) {
                assert_eq!(ys(w[0]).1, ys(w[1]).0);
            }
            for q in &quads {
                let (y0, y1) = ys(q);
                let dv = (f32::from(q[0].uv[1]) - f32::from(q[2].uv[1])) / 65535.0;
                assert!((dv - (y1 - y0) * 0.25).abs() < 1e-3, "v follows y: {dv}");
            }
        }
    }

    #[test]
    fn streaks_stop_at_the_ground_and_face_the_camera() {
        let eye = DVec3::new(0.5, 64.5, 0.5);
        let c = [
            WeatherColumn {
                x: 0,
                z: 4,
                ground: Some(60),
                snow: true,
                light: Light { block: 3, sky: 12 },
            },
            WeatherColumn {
                x: 4,
                z: 0,
                ground: Some(80),
                snow: false,
                light: LIGHT,
            },
        ];
        let m = weather_mesh(&c, eye, IVec3::ZERO, 0.5, 0.0);
        assert!(m.rain.is_empty(), "the column under a roof above the eye");
        assert_eq!(m.snow[0].position[1], 60.0);
        // Facing the camera: across is ±x for a column due south.
        let q = &m.snow[0..4];
        assert_eq!(q[0].position[0], 1.0);
        assert_eq!(q[1].position[0], 0.0);
        assert_eq!(q[0].position[2], 4.5);
        assert!(q[0].normal[2] < -100, "normal towards the camera");
        // Alpha: rain × (0.5 + 0.5 × (1 − d²/r²)), d = 4.
        let a: f32 = ((1.0 - 16.0 / 100.0) * 0.5 + 0.5) * 0.5 * 255.0;
        assert_eq!(f32::from(q[0].color[3]), a.round());
        assert_eq!(q[0].lightmap, [f16_bits(48.0), f16_bits(192.0)]);
    }

    #[test]
    fn rain_scrolls_down_faster_than_snow() {
        let eye = DVec3::new(0.5, 64.5, 0.5);
        let col = |snow| WeatherColumn {
            x: 2,
            z: 2,
            ground: None,
            snow,
            light: LIGHT,
        };
        let v0 = |m: &WeatherMesh, snow: bool| {
            let q = if snow { &m.snow } else { &m.rain };
            f32::from(q[0].uv[1]) / 65535.0
        };
        let dt = 0.01;
        for (snow, speed) in [(false, RAIN_SPEED), (true, SNOW_SPEED)] {
            let a = weather_mesh(&[col(snow)], eye, IVec3::ZERO, 1.0, 0.0);
            let b = weather_mesh(&[col(snow)], eye, IVec3::ZERO, 1.0, dt);
            let dv = v0(&a, snow) - v0(&b, snow);
            // The bottom's texture row moves up the texture (the pattern falls).
            let expected = dt * speed * 0.25;
            assert!(
                (dv - expected).abs() < 2e-4 || (dv - expected + 1.0).abs() < 2e-4,
                "{snow}: {dv} vs {expected}"
            );
        }
    }

    #[test]
    fn positions_are_relative_to_the_origin() {
        let eye = DVec3::new(100.5, 64.5, -40.5);
        let c = open_columns(eye.floor().as_ivec3(), false, LIGHT);
        let a = weather_mesh(&c, eye, IVec3::ZERO, 1.0, 0.0);
        let b = weather_mesh(&c, eye, IVec3::new(100, 64, -41), 1.0, 0.0);
        assert_eq!(a.rain.len(), b.rain.len());
        let p = |v: &PackVertex| Vec3::from(v.position);
        assert!((p(&a.rain[0]) - p(&b.rain[0]) - Vec3::new(100.0, 64.0, -41.0)).length() < 1e-3);
    }
}
