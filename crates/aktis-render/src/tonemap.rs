//! Tonemappers (M15 task 2): the CPU mirror of `shaders/tonemap.wgsl`, which the path
//! tracer and the preview's sky background prepend to their shaders ([`TONEMAP_WGSL`]).
//! [`tonemap`] maps linear radiance (exposure applied) to linear display values in 0…1;
//! [`Look`] adds exposure and the sRGB encoding, the whole colour pipeline of a finished
//! image (ADR 0008).

use aktis_scene::{Scene, Tonemapper};
use glam::{Mat3, Vec3};

/// WGSL source of `tonemap(x, mode)` and the curves behind it.
pub const TONEMAP_WGSL: &str = include_str!("../shaders/tonemap.wgsl");

/// Narkowicz's fit of the ACES filmic curve, per channel (0 → 0, ∞ → ~1).
pub fn aces(x: Vec3) -> Vec3 {
    let x = x.max(Vec3::ZERO);
    (x * (2.51 * x + 0.03) / (x * (2.43 * x + 0.59) + 0.14)).clamp(Vec3::ZERO, Vec3::ONE)
}

/// AgX with Benjamin Wrensch's sigmoid fit (mirror of `tonemap_agx`).
pub fn agx(x: Vec3) -> Vec3 {
    let inset = Mat3::from_cols_array(&[
        0.842_479_06,
        0.042_328_242,
        0.042_375_655,
        0.078_433_6,
        0.878_468_6,
        0.078_433_6,
        0.079_223_745,
        0.079_166_13,
        0.879_143,
    ]);
    let outset = Mat3::from_cols_array(&[
        1.196_879,
        -0.052_896_85,
        -0.052_971_635,
        -0.098_020_88,
        1.151_903_1,
        -0.098_043_45,
        -0.099_029_74,
        -0.098_961_18,
        1.151_073_7,
    ]);
    const MIN_EV: f32 = -12.47393;
    const MAX_EV: f32 = 4.026069;
    let v = inset * x.max(Vec3::ZERO);
    let v = v.max(Vec3::splat(1e-10));
    let v = Vec3::new(v.x.log2(), v.y.log2(), v.z.log2())
        .clamp(Vec3::splat(MIN_EV), Vec3::splat(MAX_EV));
    let v = (v - MIN_EV) / (MAX_EV - MIN_EV);
    let v2 = v * v;
    let v4 = v2 * v2;
    let v =
        15.5 * v4 * v2 - 40.14 * v4 * v + 31.96 * v4 - 6.868 * v2 * v + 0.4298 * v2 + 0.1191 * v
            - Vec3::splat(0.00232);
    let v = (outset * v).clamp(Vec3::ZERO, Vec3::ONE);
    Vec3::new(v.x.powf(2.2), v.y.powf(2.2), v.z.powf(2.2))
}

fn hable_partial(x: Vec3) -> Vec3 {
    let (a, b, c, d, e, f) = (0.15, 0.50, 0.10, 0.20, 0.02, 0.30);
    (x * (a * x + Vec3::splat(c * b)) + Vec3::splat(d * e))
        / (x * (a * x + Vec3::splat(b)) + Vec3::splat(d * f))
        - Vec3::splat(e / f)
}

/// John Hable's filmic curve, exposure bias 2, white point 11.2 (mirror of `tonemap_hable`).
pub fn hable(x: Vec3) -> Vec3 {
    (hable_partial(x.max(Vec3::ZERO) * 2.0) / hable_partial(Vec3::splat(11.2)))
        .clamp(Vec3::ZERO, Vec3::ONE)
}

/// `x / (1 + x)` per channel.
pub fn reinhard(x: Vec3) -> Vec3 {
    let x = x.max(Vec3::ZERO);
    x / (Vec3::ONE + x)
}

/// Linear radiance (exposure applied) → linear display values in 0…1.
pub fn tonemap(x: Vec3, mode: Tonemapper) -> Vec3 {
    match mode {
        Tonemapper::Aces => aces(x),
        Tonemapper::Agx => agx(x),
        Tonemapper::Hable => hable(x),
        Tonemapper::Reinhard => reinhard(x),
        Tonemapper::None => x.clamp(Vec3::ZERO, Vec3::ONE),
    }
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

/// How radiance becomes a displayed colour: exposure, then the tonemapper, then sRGB.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    /// Exposure in EV (`2^exposure` before the tonemapper).
    pub exposure: f32,
    /// The curve.
    pub tonemapper: Tonemapper,
    /// Light-group weights (sun, sky, block light; `post.light_groups`, M15 task 4): used by
    /// engines that render light groups, ignored by the rest.
    pub groups: [Vec3; 3],
}

impl Default for Look {
    fn default() -> Self {
        Self {
            exposure: 0.0,
            tonemapper: Tonemapper::Aces,
            groups: [Vec3::ONE; 3],
        }
    }
}

impl Look {
    /// The look of `scene`: `camera.exposure`, `post.tonemapper` and the light-group weights.
    pub fn of(scene: &Scene) -> Self {
        Self {
            exposure: scene.camera.exposure,
            tonemapper: scene.post.tonemapper,
            groups: scene.post.light_groups.weights(),
        }
    }

    /// Whether the light-group weights change an image (any weight not 1).
    pub fn mixes(&self) -> bool {
        self.groups.iter().any(|w| *w != Vec3::ONE)
    }

    /// `2^exposure`.
    pub fn scale(&self) -> f32 {
        self.exposure.exp2()
    }

    /// The sRGB-encoded display colour (0…1) of linear `radiance` (before exposure).
    pub fn encode(&self, radiance: Vec3) -> Vec3 {
        linear_to_srgb(tonemap(radiance * self.scale(), self.tonemapper))
    }

    /// The display colour of a radiance that already has the exposure applied.
    pub fn encode_exposed(&self, exposed: Vec3) -> Vec3 {
        linear_to_srgb(tonemap(exposed, self.tonemapper))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curves_are_monotonic_bounded_and_black_at_zero() {
        for mode in Tonemapper::ALL {
            let mut last = -1.0;
            for i in 0..400 {
                let y = tonemap(Vec3::splat(i as f32 * 0.05), mode).x;
                assert!(
                    y >= last - 1e-6 && (0.0..=1.0).contains(&y),
                    "{mode:?} at {}: {y}",
                    i as f32 * 0.05
                );
                last = y;
            }
            assert!(
                tonemap(Vec3::ZERO, mode).x < 1e-3,
                "{mode:?} black: {}",
                tonemap(Vec3::ZERO, mode).x
            );
            assert!(
                tonemap(Vec3::splat(-1.0), mode).x < 1e-3,
                "{mode:?} negative"
            );
        }
    }

    #[test]
    fn curves_match_their_formulas() {
        // ACES: Narkowicz's fit at 1.
        let a = aces(Vec3::ONE).x;
        assert!((a - 2.54 / 3.16).abs() < 1e-5, "{a}");
        // Reinhard: 1 → 0.5, 3 → 0.75.
        assert!((reinhard(Vec3::ONE).x - 0.5).abs() < 1e-6);
        assert!((reinhard(Vec3::splat(3.0)).x - 0.75).abs() < 1e-6);
        // Hable: the white point (11.2 after the bias of 2) maps to 1.
        assert!((hable(Vec3::splat(5.6)).x - 1.0).abs() < 1e-5);
        // None clips.
        assert_eq!(
            tonemap(Vec3::new(0.25, 2.0, 0.5), Tonemapper::None),
            Vec3::new(0.25, 1.0, 0.5)
        );
        // AgX: mid grey 0.18 lands near the middle of the display range, white ≥ 16 EV
        // above saturates, and a saturated colour desaturates as it gets brighter.
        let grey = agx(Vec3::splat(0.18)).x;
        assert!((0.1..0.3).contains(&grey), "{grey}");
        assert!(agx(Vec3::splat(1e4)).x > 0.95);
        let dim = agx(Vec3::new(0.5, 0.05, 0.05));
        let bright = agx(Vec3::new(50.0, 5.0, 5.0));
        assert!(bright.y / bright.x > dim.y / dim.x, "{dim} {bright}");
    }

    #[test]
    fn look_applies_exposure_before_the_curve() {
        let look = Look {
            exposure: 1.0,
            tonemapper: Tonemapper::Reinhard,
            ..Look::default()
        };
        assert_eq!(
            look.encode(Vec3::splat(0.5)),
            look.encode_exposed(Vec3::ONE)
        );
        assert!(
            (look.encode(Vec3::splat(0.5)).x - linear_to_srgb(Vec3::splat(0.5)).x).abs() < 1e-6
        );
        let mut scene = Scene::default();
        scene.camera.exposure = -2.0;
        scene.post.tonemapper = Tonemapper::Hable;
        assert_eq!(
            Look::of(&scene),
            Look {
                exposure: -2.0,
                tonemapper: Tonemapper::Hable,
                groups: [Vec3::ONE; 3],
            }
        );
        assert!(!Look::of(&scene).mixes());
        scene.post.light_groups.sky.strength = 0.5;
        assert!(Look::of(&scene).mixes());
        assert_eq!(Look::of(&scene).groups[1], Vec3::splat(0.5));
    }
}
