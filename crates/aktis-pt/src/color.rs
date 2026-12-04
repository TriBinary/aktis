//! The path tracer's colour pipeline on the CPU, mirroring `trace.wgsl` (ADR 0008): linear
//! scene radiance × `2^exposure` → tonemapper → sRGB encoding → 8 bits. The tonemappers
//! live in [`aktis_render::tonemap`] (M15); [`display`] is the default look (ACES). Used by
//! tests and anything that needs the displayed value of a radiance.

use glam::Vec3;

/// Irradiance of the sun at intensity 1, at the zenith through a clear (turbidity 3)
/// atmosphere, on a surface facing it (green channel). With this value a white diffuse
/// surface facing such a sun reflects radiance 1. See [`crate::sky`] for colour and altitude.
pub use aktis_render::sky::SUN_IRRADIANCE;
/// Radiance of an emissive surface at light level 15, times its albedo (level `l` gives
/// `l / 15` of it). Mirrors `EMISSION_RADIANCE` in `trace.wgsl`.
pub const EMISSION_RADIANCE: f32 = 4.0;

/// Emission 0–1 of a surface (radiance = albedo × emission × [`EMISSION_RADIANCE`]): the
/// block's light level / 15, or with LabPBR maps the `_s` texel's emission
/// ([`aktis_assets::decode_specular`]) if that is brighter. Unmapped textures use
/// [`aktis_assets::DEFAULT_SPECULAR`] (no emission). Mirrors `path_radiance` in `trace.wgsl`.
pub fn emission(light_level: u8, specular: [u8; 4]) -> f32 {
    let level = f32::from(light_level.min(15)) / 15.0;
    level.max(aktis_assets::decode_specular(specular).emission)
}
/// Sky colour (sRGB) shared with the preview (the albedo view's background).
pub const SKY_SRGB: [f32; 3] = [0.53, 0.72, 1.0];

pub use aktis_render::tonemap::{Look, aces, linear_to_srgb};

/// sRGB decoding (encoded → linear), one channel.
pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// The 8-bit sRGB value the path tracer displays for linear `radiance` at `exposure` (EV)
/// with the default tonemapper (ACES).
pub fn display(radiance: Vec3, exposure: f32) -> [u8; 3] {
    display_look(
        radiance,
        Look {
            exposure,
            ..Look::default()
        },
    )
}

/// The 8-bit sRGB value the path tracer displays for linear `radiance` with `look`.
pub fn display_look(radiance: Vec3, look: Look) -> [u8; 3] {
    let c = look.encode(radiance) * 255.0;
    [c.x, c.y, c.z].map(|v| v.round() as u8)
}

/// The 8-bit RGBA the path tracer displays with a transparent background (M12): `premultiplied`
/// is the mean radiance including the sky's zero contribution, `alpha` the mean coverage. The
/// colour is un-premultiplied before tonemapping; alpha is stored linearly.
pub fn display_rgba(premultiplied: Vec3, alpha: f32, exposure: f32) -> [u8; 4] {
    display_rgba_look(
        premultiplied,
        alpha,
        Look {
            exposure,
            ..Look::default()
        },
    )
}

/// [`display_rgba`] with any `look`.
pub fn display_rgba_look(premultiplied: Vec3, alpha: f32, look: Look) -> [u8; 4] {
    let a = alpha.clamp(0.0, 1.0);
    let color = if a > 0.0 {
        premultiplied / a
    } else {
        Vec3::ZERO
    };
    let [r, g, b] = display_look(color, look);
    [r, g, b, (a * 255.0).round() as u8]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emission_is_the_brighter_of_light_level_and_map() {
        use aktis_assets::DEFAULT_SPECULAR;
        // Unmapped: the light level alone.
        assert_eq!(emission(0, DEFAULT_SPECULAR), 0.0);
        assert!((emission(15, DEFAULT_SPECULAR) - 1.0).abs() < 1e-6);
        assert!((emission(6, DEFAULT_SPECULAR) - 0.4).abs() < 1e-6);
        // Map alpha 0–254 → 0–1; 255 = none.
        assert!((emission(0, [0, 0, 0, 254]) - 1.0).abs() < 1e-6);
        assert!((emission(0, [0, 0, 0, 127]) - 0.5).abs() < 1e-6);
        assert_eq!(emission(0, [0, 0, 0, 255]), 0.0);
        // The brighter one wins; a dim map doesn't dim a glowing block.
        assert!((emission(15, [0, 0, 0, 127]) - 1.0).abs() < 1e-6);
        assert!((emission(3, [0, 0, 0, 127]) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn aces_is_monotonic_and_bounded() {
        let mut last = -1.0;
        for i in 0..200 {
            let y = aces(Vec3::splat(i as f32 * 0.1)).x;
            assert!(y >= last && (0.0..=1.0).contains(&y));
            last = y;
        }
        assert_eq!(aces(Vec3::ZERO), Vec3::ZERO);
        assert!(aces(Vec3::splat(100.0)).x > 0.99);
    }

    #[test]
    fn srgb_round_trips_and_exposure_doubles() {
        for v in [0.0, 0.002, 0.2, 0.5, 1.0] {
            let back = srgb_to_linear(linear_to_srgb(Vec3::splat(v)).x);
            assert!((back - v).abs() < 1e-5, "{v} → {back}");
        }
        assert_eq!(
            display(Vec3::splat(0.25), 1.0),
            display(Vec3::splat(0.5), 0.0)
        );
        assert_eq!(display(Vec3::ZERO, 3.0), [0, 0, 0]);
    }
}
