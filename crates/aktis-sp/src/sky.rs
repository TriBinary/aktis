//! The sky the gbuffers sky programs draw (M5 task 8): the sky disc and stars
//! (`gbuffers_skybasic`), the sun and the moon (`gbuffers_skytextured`).
//!
//! The layout follows the game's (Aktis's own construction): a disc 16 blocks above the
//! camera with a 512-block radius (8 segments), 1500 small star quads 100 blocks away,
//! the sun (half-size 30) and moon (half-size 20) 100 blocks away along the sun's direction
//! and its opposite. Positions are camera-relative, scaled down together when the far plane
//! is closer (packs only use the directions). The sun and moon textures come from the
//! user's client jar or resource packs (never the repository).

use aktis_assets::AssetStack;
use glam::{Vec2, Vec3};

use crate::geometry::{PackVertex, f16_bits};

/// The sky's triangles (triangle lists, camera-relative).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SkyMesh {
    /// The sky disc above the camera (colour: the sky colour).
    pub disc: Vec<PackVertex>,
    /// Star quads (colour: star brightness); empty when stars are invisible.
    pub stars: Vec<PackVertex>,
    /// The sun quad (texture 0..1).
    pub sun: Vec<PackVertex>,
    /// The moon quad (texture: the current phase).
    pub moon: Vec<PackVertex>,
}

/// The game's star brightness for a time of day (`sunAngle`): 0 by day, 0.5 at midnight.
pub fn star_brightness(sun_angle: f32) -> f32 {
    // The game's celestial angle is 0 at noon, `sunAngle` 0.25.
    let celestial = (sun_angle - 0.25).rem_euclid(1.0);
    let g = (1.0 - ((celestial * std::f32::consts::TAU).cos() * 2.0 + 0.25)).clamp(0.0, 1.0);
    g * g * 0.5
}

fn vertex(p: Vec3, color: [f32; 4], uv: Vec2) -> PackVertex {
    let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let u = |v: f32| (v.clamp(0.0, 1.0) * 65535.0).round() as u16;
    let n = (-p).normalize_or_zero();
    let s = |v: f32| (v * 127.0).round() as i8;
    PackVertex {
        position: p.to_array(),
        color: color.map(c),
        uv: [u(uv.x), u(uv.y)],
        lightmap: [f16_bits(240.0); 2],
        normal: [s(n.x), s(n.y), s(n.z), 0],
        entity: PackVertex::NO_ENTITY,
        mid_uv: [32768; 2],
        tangent: [127, 0, 0, 127],
        mid_block: [0; 4],
    }
}

/// Two triangles of a quad centred on `centre`, facing the camera, half-size `size`;
/// `uv` = (min, max) corners of the texture rectangle, `spin` rotates it in its plane.
fn quad(
    out: &mut Vec<PackVertex>,
    centre: Vec3,
    size: f32,
    spin: f32,
    color: [f32; 4],
    uv: [Vec2; 2],
) {
    let d = centre.normalize();
    let reference = if d.cross(Vec3::Z).length_squared() > 1e-6 {
        Vec3::Z
    } else {
        Vec3::X
    };
    let t0 = d.cross(reference).normalize();
    let b0 = t0.cross(d);
    let (s, c) = spin.sin_cos();
    let t = t0 * c + b0 * s;
    let b = b0 * c - t0 * s;
    let corner = |i: f32, j: f32| centre + (t * i + b * j) * size;
    let (lo, hi) = (uv[0], uv[1]);
    let v = [
        vertex(corner(-1.0, -1.0), color, Vec2::new(lo.x, hi.y)),
        vertex(corner(1.0, -1.0), color, Vec2::new(hi.x, hi.y)),
        vertex(corner(1.0, 1.0), color, Vec2::new(hi.x, lo.y)),
        vertex(corner(-1.0, 1.0), color, Vec2::new(lo.x, lo.y)),
    ];
    out.extend_from_slice(&[v[0], v[1], v[2], v[0], v[2], v[3]]);
}

/// Builds the sky for a frame. `far_plane`: the projection's far distance; `sun`: unit
/// direction to the sun; `sky_color`: linear sky colour for the disc; `stars`: brightness
/// ([`star_brightness`]); `rain`: `rainStrength` 0–1, which fades the stars, sun and moon by
/// (1 − rain) as the game does (the sun and moon through their vertex alpha); `moon_uv`: the
/// moon phase's texture rectangle.
pub fn sky_mesh(
    far_plane: f32,
    sun: Vec3,
    sky_color: Vec3,
    stars: f32,
    rain: f32,
    moon_uv: [Vec2; 2],
) -> SkyMesh {
    let clear = 1.0 - rain.clamp(0.0, 1.0);
    let stars = stars * clear;
    let ring = 512.0f32;
    let scale = (0.9 * far_plane / ring.hypot(16.0)).min(1.0);
    let mut mesh = SkyMesh::default();

    // Disc: a fan of 8 triangles at y = 16.
    let color = [sky_color.x, sky_color.y, sky_color.z, 1.0];
    let centre = vertex(Vec3::new(0.0, 16.0, 0.0) * scale, color, Vec2::ZERO);
    let ring_at = |deg: f32| {
        let r = deg.to_radians();
        vertex(
            Vec3::new(ring * r.cos(), 16.0, ring * r.sin()) * scale,
            color,
            Vec2::ZERO,
        )
    };
    for i in 0..8 {
        let a = -180.0 + 45.0 * i as f32;
        mesh.disc
            .extend_from_slice(&[centre, ring_at(a), ring_at(a + 45.0)]);
    }

    // Stars: random directions (xorshift, the same every run), 0.15–0.25 half-size.
    if stars > 0.0 {
        let mut state = 0x2A5F_1C3B_9D4E_7081u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 40) as f32 / (1u64 << 24) as f32
        };
        let color = [stars, stars, stars, stars];
        let mut count = 0;
        while count < 1500 {
            let p = Vec3::new(next() * 2.0 - 1.0, next() * 2.0 - 1.0, next() * 2.0 - 1.0);
            let size = 0.15 + next() * 0.1;
            let spin = next() * std::f32::consts::TAU;
            let len2 = p.length_squared();
            if !(0.01..1.0).contains(&len2) {
                continue;
            }
            quad(
                &mut mesh.stars,
                p.normalize() * 100.0 * scale,
                size * scale,
                spin,
                color,
                [Vec2::ZERO, Vec2::ONE],
            );
            count += 1;
        }
    }

    // Sun and moon: white, faded by rain.
    let white = [1.0, 1.0, 1.0, clear];
    quad(
        &mut mesh.sun,
        sun * 100.0 * scale,
        30.0 * scale,
        0.0,
        white,
        [Vec2::ZERO, Vec2::ONE],
    );
    quad(
        &mut mesh.moon,
        -sun * 100.0 * scale,
        20.0 * scale,
        0.0,
        white,
        moon_uv,
    );
    mesh
}

/// The texture rectangle (min, max corner) of moon `phase` (taken modulo 8) in a
/// [`moon_grid`]: phase 0 top left, row by row.
pub fn moon_uv(phase: u8) -> [Vec2; 2] {
    let i = phase % 8;
    let min = Vec2::new(f32::from(i % 4) * 0.25, f32::from(i / 4) * 0.5);
    [min, min + Vec2::new(0.25, 0.5)]
}

/// Packs eight phase images (in `moonPhase` order) into one 4 × 2 grid, each cell the size
/// of the largest image; smaller ones are scaled up (nearest). Fewer than eight images
/// repeat from the first.
pub fn moon_grid(phases: &[image::RgbaImage]) -> Image {
    let w = phases.iter().map(|p| p.width()).max().unwrap_or(1).max(1);
    let h = phases.iter().map(|p| p.height()).max().unwrap_or(1).max(1);
    let mut grid = image::RgbaImage::new(w * 4, h * 2);
    if !phases.is_empty() {
        for i in 0..8u32 {
            let p = &phases[i as usize % phases.len()];
            let cell = if p.dimensions() == (w, h) {
                p.clone()
            } else {
                image::imageops::resize(p, w, h, image::imageops::FilterType::Nearest)
            };
            image::imageops::replace(&mut grid, &cell, i64::from(i % 4 * w), i64::from(i / 4 * h));
        }
    }
    (grid.into_raw(), w * 4, h * 2)
}

/// RGBA8 image: (texels, width, height).
pub type Image = (Vec<u8>, u32, u32);

/// The sun and moon textures, the cloud map and the weather textures.
#[derive(Debug, Clone, Default)]
pub struct CelestialTextures {
    /// The sun.
    pub sun: Option<Image>,
    /// The moon: a 4 × 2 grid of the eight phases, phase 0 (full) top left, row by row in
    /// `moonPhase` order ([`moon_grid`]); [`moon_uv`] picks one.
    pub moon: Option<Image>,
    /// `environment/clouds.png` as a cloud map, for `gbuffers_clouds` (M19 task 5b); `None`:
    /// no clouds.
    pub clouds: Option<std::sync::Arc<aktis_assets::CloudMap>>,
    /// `environment/rain.png`, for `gbuffers_weather` (M19 task 5c); `None`: no rain drawn.
    pub rain: Option<Image>,
    /// `environment/snow.png`; `None`: no snow drawn.
    pub snow: Option<Image>,
}

impl CelestialTextures {
    /// Reads them from the asset stack: 26.x `environment/celestial/sun.png`, else the older
    /// `environment/sun.png`; the moon's phases as [`aktis_assets::MoonPhases::load`] finds
    /// them (the eight 26.x files or the older `moon_phases.png` grid), else 26.x
    /// `celestial/moon/full_moon.png` for every phase. Missing textures stay `None` (that
    /// body isn't drawn). The cloud map is [`aktis_assets::CloudMap::load`]'s; rain
    /// and snow are `environment/rain.png` and `snow.png`.
    pub fn load(stack: &AssetStack) -> Self {
        let image = |path: &str| -> Option<Image> {
            let bytes = stack.read(path).ok()?;
            match image::load_from_memory(&bytes) {
                Ok(img) => {
                    let img = img.to_rgba8();
                    let (w, h) = img.dimensions();
                    Some((img.into_raw(), w, h))
                }
                Err(e) => {
                    log::warn!("{path}: {e}");
                    None
                }
            }
        };
        let sun = image("assets/minecraft/textures/environment/celestial/sun.png")
            .or_else(|| image("assets/minecraft/textures/environment/sun.png"));
        let moon = match aktis_assets::MoonPhases::load(stack) {
            Some(phases) => Some(moon_grid(&phases.phases)),
            None => image("assets/minecraft/textures/environment/celestial/moon/full_moon.png")
                .map(|(texels, w, h)| {
                    let full = image::RgbaImage::from_raw(w, h, texels).expect("RGBA8 size");
                    moon_grid(&vec![full; 8])
                }),
        };
        if sun.is_none() || moon.is_none() {
            log::warn!("sun or moon texture not found; it won't be drawn");
        }
        Self {
            sun,
            moon,
            clouds: aktis_assets::CloudMap::load(stack).map(std::sync::Arc::new),
            rain: image("assets/minecraft/textures/environment/rain.png"),
            snow: image("assets/minecraft/textures/environment/snow.png"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(v: &PackVertex) -> Vec3 {
        Vec3::from(v.position)
    }

    #[test]
    fn stars_only_at_night() {
        assert_eq!(star_brightness(0.25), 0.0, "noon");
        assert!(
            (star_brightness(0.0) - 0.28125).abs() < 1e-5,
            "still faint at sunrise"
        );
        assert_eq!(star_brightness(0.1), 0.0, "gone by mid-morning");
        assert!((star_brightness(0.75) - 0.5).abs() < 1e-6, "midnight");
        assert!(
            (star_brightness(0.51) - 0.382).abs() < 0.01,
            "just after sunset"
        );
        assert!((star_brightness(0.6) - 0.5).abs() < 1e-6, "full soon after");
    }

    #[test]
    fn layout_follows_the_game() {
        let sun = Vec3::new(0.0, 0.6, -0.8);
        let m = sky_mesh(
            2048.0,
            sun,
            Vec3::new(0.4, 0.6, 1.0),
            0.5,
            0.0,
            [Vec2::ZERO, Vec2::new(0.25, 0.5)],
        );
        assert_eq!(m.disc.len(), 24);
        assert!(m.disc.iter().all(|v| (v.position[1] - 16.0).abs() < 1e-4));
        assert!(m.disc.iter().map(|v| pos(v).length()).fold(0.0, f32::max) > 500.0);
        assert_eq!(m.stars.len(), 1500 * 6);
        assert!(
            m.stars
                .iter()
                .all(|v| (pos(v).length() - 100.0).abs() < 0.5)
        );
        assert_eq!(m.stars[0].color, [128; 4], "brightness 0.5");
        // Sun: centred on its direction at 100, half-size 30, facing the camera.
        let centre = m.sun.iter().map(pos).sum::<Vec3>() / 6.0;
        assert!((centre - sun * 100.0).length() < 30.0);
        let (a, b) = (pos(&m.sun[0]), pos(&m.sun[2]));
        assert!(
            ((a - b).length() - 60.0 * 2f32.sqrt()).abs() < 1e-3,
            "diagonal of a 60-block square"
        );
        assert!(
            (a - b).dot(sun).abs() < 1e-3,
            "perpendicular to the direction"
        );
        // Moon opposite, phase rectangle on its corners.
        let moon_centre = m.moon.iter().map(pos).sum::<Vec3>() / 6.0;
        assert!(moon_centre.dot(sun) < -90.0);
        let uvs: Vec<[u16; 2]> = m.moon.iter().map(|v| v.uv).collect();
        assert!(uvs.contains(&[0, 0]) && uvs.contains(&[16384, 32768]));
    }

    #[test]
    fn moon_phases_pack_into_a_grid() {
        assert_eq!(moon_uv(0), [Vec2::ZERO, Vec2::new(0.25, 0.5)]);
        assert_eq!(moon_uv(2), [Vec2::new(0.5, 0.0), Vec2::new(0.75, 0.5)]);
        assert_eq!(moon_uv(5), [Vec2::new(0.25, 0.5), Vec2::new(0.5, 1.0)]);
        assert_eq!(moon_uv(12), moon_uv(4), "modulo 8");
        // Phase i is grey i × 30; phase 3 is half size and scaled up.
        let phases: Vec<_> = (0..8u8)
            .map(|i| {
                let s = if i == 3 { 2 } else { 4 };
                image::RgbaImage::from_pixel(s, s, image::Rgba([i * 30, 0, 0, 255]))
            })
            .collect();
        let (texels, w, h) = moon_grid(&phases);
        assert_eq!((w, h), (16, 8));
        for i in 0..8u32 {
            let (x, y) = (i % 4 * 4 + 3, i / 4 * 4 + 3);
            assert_eq!(
                texels[((y * w + x) * 4) as usize],
                i as u8 * 30,
                "phase {i}"
            );
        }
        // One image fills every cell.
        let one = image::RgbaImage::from_pixel(2, 2, image::Rgba([9, 0, 0, 255]));
        let (texels, w, h) = moon_grid(&[one]);
        assert_eq!((w, h), (8, 4));
        assert!(texels.chunks(4).all(|p| p[0] == 9));
    }

    #[test]
    fn rain_fades_the_stars_sun_and_moon() {
        let uv = [Vec2::ZERO, Vec2::ONE];
        let half = sky_mesh(2048.0, Vec3::Y, Vec3::ONE, 0.5, 0.5, uv);
        assert_eq!(half.stars[0].color, [64; 4], "0.5 × (1 − 0.5)");
        assert_eq!(half.sun[0].color, [255, 255, 255, 128]);
        assert_eq!(half.moon[0].color, [255, 255, 255, 128]);
        let full = sky_mesh(2048.0, Vec3::Y, Vec3::ONE, 0.5, 1.0, uv);
        assert!(full.stars.is_empty(), "no stars in full rain");
        assert_eq!(full.sun[0].color[3], 0);
        assert_eq!(full.disc, half.disc, "the disc colour comes from skyColor");
    }

    #[test]
    fn sky_fits_inside_a_close_far_plane() {
        let m = sky_mesh(256.0, Vec3::Y, Vec3::ONE, 0.0, 0.0, [Vec2::ZERO, Vec2::ONE]);
        let far = m
            .disc
            .iter()
            .chain(&m.sun)
            .chain(&m.moon)
            .map(|v| pos(v).length())
            .fold(0.0, f32::max);
        assert!(far <= 0.9 * 256.0 + 1e-3, "{far}");
        assert!(m.stars.is_empty(), "no stars by day");
    }
}
