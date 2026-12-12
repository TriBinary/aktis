//! The night sky (M12 task 10): the moon opposite the sun, the faint night-sky glow and the
//! stars' fade. Artistic values, not measured ones: a full moon gives [`MOON_RATIO`] of the
//! sun's light (the real moon is about 1/400 000; this keeps a night scene readable a few
//! stops below day).

use glam::Vec3;
use image::{Rgba, RgbaImage};

/// Moonlight of a full moon as a fraction of the sun's (same intensity setting).
pub const MOON_RATIO: f32 = 1.0 / 400.0;
/// Sun altitude (degrees) where the moon takes over the light and starts to fade in…
pub const MOON_START: f32 = 0.0;
/// …and where it is at full strength (the end of civil twilight).
pub const MOON_FULL: f32 = -6.0;
/// Sun altitude (degrees) where the stars start to show…
pub const STARS_START: f32 = -6.0;
/// …and where they are at full brightness (nautical twilight's end).
pub const STARS_FULL: f32 = -12.0;
/// Radiance of the night-sky glow on the Preetham and Nishita skies, × the Moon setting
/// and the sky intensity: a faint blue that lights the ground about a tenth as much as a
/// full moon.
pub const NIGHT_GLOW: Vec3 = Vec3::new(1.4e-4, 1.9e-4, 3.2e-4);
/// Peak radiance of the brightest star at Stars 1 (the shader draws them; seen only).
pub const STAR_RADIANCE: f32 = 0.03;

/// 0 at `from`, 1 at `to` (either order), smooth in between.
pub fn fade(x: f32, from: f32, to: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Lit fraction of the moon's disc at Minecraft phase `phase` (0 full, 4 new).
pub fn illuminated_fraction(phase: u8) -> f32 {
    let angle = f32::from(phase % 8) * std::f32::consts::FRAC_PI_4;
    0.5 * (1.0 + angle.cos())
}

/// The moon as the path tracer draws it when no texture was found: a grey disc of `size`
/// texels lit from the side the phase says (waning lit on the left, waxing on the right,
/// as seen from the northern hemisphere), black around it.
pub fn drawn_moon(phase: u8, size: u32) -> RgbaImage {
    let angle = f32::from(phase % 8) * std::f32::consts::FRAC_PI_4;
    // Direction of the sunlight on the moon: towards the viewer at full moon, sideways at
    // the quarters, away at new moon.
    let light = Vec3::new(-angle.sin(), 0.0, angle.cos());
    let r = size as f32 * 0.4;
    let c = size as f32 * 0.5;
    RgbaImage::from_fn(size, size, |x, y| {
        let (dx, dy) = ((x as f32 + 0.5 - c) / r, (y as f32 + 0.5 - c) / r);
        let d2 = dx * dx + dy * dy;
        if d2 > 1.0 {
            return Rgba([0, 0, 0, 255]);
        }
        let normal = Vec3::new(dx, -dy, (1.0 - d2).sqrt());
        let lit = if normal.dot(light) > 0.0 { 200 } else { 0 };
        Rgba([lit, lit, lit, 255])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fraction_and_fade() {
        assert_eq!(illuminated_fraction(0), 1.0);
        assert!(illuminated_fraction(4) < 1e-6);
        assert!((illuminated_fraction(2) - 0.5).abs() < 1e-6);
        assert!((illuminated_fraction(1) - illuminated_fraction(7)).abs() < 1e-6);
        assert_eq!(illuminated_fraction(9), illuminated_fraction(1));
        assert_eq!(fade(0.0, 0.0, -6.0), 0.0);
        assert_eq!(fade(-6.0, 0.0, -6.0), 1.0);
        assert_eq!(fade(5.0, 0.0, -6.0), 0.0);
        assert!((fade(-3.0, 0.0, -6.0) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn the_drawn_moon_shows_its_phase() {
        let lit = |img: &RgbaImage, x: u32| img.get_pixel(x, 16)[0] > 0;
        let full = drawn_moon(0, 32);
        assert!(lit(&full, 8) && lit(&full, 16) && lit(&full, 24));
        assert!(!lit(&full, 0), "black round the disc");
        let new = drawn_moon(4, 32);
        assert!(!lit(&new, 8) && !lit(&new, 16) && !lit(&new, 24));
        let waning = drawn_moon(2, 32); // last quarter: the left half
        assert!(lit(&waning, 10) && !lit(&waning, 22));
        let waxing = drawn_moon(6, 32); // first quarter: the right half
        assert!(!lit(&waxing, 10) && lit(&waxing, 22));
    }
}
