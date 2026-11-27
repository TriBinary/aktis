//! The path tracer's colour pipeline on the CPU, mirroring `trace.wgsl` (ADR 0008): linear
//! scene radiance × `2^exposure` → ACES fit tonemap → sRGB encoding → 8 bits. Used by tests
//! and anything that needs the displayed value of a radiance.

use glam::Vec3;

/// Irradiance of the sun at intensity 1, at the zenith through a clear (turbidity 3)
/// atmosphere, on a surface facing it (green channel). With this value a white diffuse
/// surface facing such a sun reflects radiance 1. See [`crate::sky`] for colour and altitude.
pub const SUN_IRRADIANCE: f32 = std::f32::consts::PI;
/// Radiance of an emissive surface at light level 15, times its albedo (level `l` gives
/// `l / 15` of it). Mirrors `EMISSION_RADIANCE` in `trace.wgsl`.
pub const EMISSION_RADIANCE: f32 = 4.0;
/// Sky colour (sRGB) shared with the preview (the albedo view's background).
pub const SKY_SRGB: [f32; 3] = [0.53, 0.72, 1.0];

/// Narkowicz's fit of the ACES filmic curve, per channel (0 → 0, ∞ → ~1).
pub fn aces(x: Vec3) -> Vec3 {
    let x = x.max(Vec3::ZERO);
    (x * (2.51 * x + 0.03) / (x * (2.43 * x + 0.59) + 0.14)).clamp(Vec3::ZERO, Vec3::ONE)
}

/// sRGB transfer function (linear → encoded), per channel, clamped to 0..1.
pub fn linear_to_srgb(c: Vec3) -> Vec3 {
    let f = |x: f32| {
        let x = x.clamp(0.0, 1.0);
        if x <= 0.003_130_8 {
            x * 12.92
        } else {
            1.055 * x.powf(1.0 / 2.4) - 0.055
        }
    };
    Vec3::new(f(c.x), f(c.y), f(c.z))
}

/// sRGB decoding (encoded → linear), one channel.
pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// The 8-bit sRGB value the path tracer displays for linear `radiance` at `exposure` (EV).
pub fn display(radiance: Vec3, exposure: f32) -> [u8; 3] {
    let c = linear_to_srgb(aces(radiance * exposure.exp2())) * 255.0;
    [c.x, c.y, c.z].map(|v| v.round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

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
