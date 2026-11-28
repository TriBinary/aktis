//! Exponential height fog, shared by the engines (ADR 0013): the preview blends it over the
//! image, the path tracer scatters in it. CPU reference of the fog functions in
//! `preview.wgsl` and `aktis-pt`'s `trace.wgsl` (keep them in step).
//!
//! Extinction per block at height `y` (relative to the mesh origin):
//! `σ(y) = density · e^(−k (y − base))`. Along a ray from height `y0` with vertical direction
//! `dy` it is `σ(y0) · e^(−k dy t)`, so the optical depth has a closed form and free-flight
//! distances can be sampled exactly. Scattering colour = albedo (`σ_s = albedo · σ`),
//! Henyey–Greenstein phase function with anisotropy `g`.

use aktis_scene::Fog;
use glam::Vec3;

/// Smallest height falloff (per block): keeps the fog's optical depth upwards finite.
pub const MIN_FALLOFF: f32 = 0.01;
/// Largest |anisotropy|.
pub const MAX_ANISOTROPY: f32 = 0.95;
/// Exponents are clamped to ±this, so heights far below the base can't overflow.
const MAX_EXPONENT: f32 = 80.0;

/// Fog parameters for one frame, positions relative to the mesh origin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FogModel {
    /// Extinction per block at `base`.
    pub density: f32,
    /// Height falloff per block (≥ [`MIN_FALLOFF`]).
    pub falloff: f32,
    /// Height of `density`, relative to the mesh origin.
    pub base: f32,
    /// Scattering colour (0–1).
    pub albedo: Vec3,
    /// Henyey–Greenstein anisotropy.
    pub g: f32,
}

impl FogModel {
    /// The scene's fog with heights relative to a mesh origin at world height `origin_y`.
    pub fn new(fog: &Fog, origin_y: i32) -> Self {
        Self {
            density: if fog.density.is_finite() {
                fog.density.max(0.0)
            } else {
                0.0
            },
            falloff: fog.height_falloff.max(MIN_FALLOFF),
            base: fog.base_height - origin_y as f32,
            albedo: fog.color.clamp(Vec3::ZERO, Vec3::ONE),
            g: fog.anisotropy.clamp(-MAX_ANISOTROPY, MAX_ANISOTROPY),
        }
    }

    /// Whether there is any fog.
    pub fn enabled(&self) -> bool {
        self.density > 0.0
    }

    /// Extinction per block at height `y`.
    pub fn extinction(&self, y: f32) -> f32 {
        self.density
            * (-self.falloff * (y - self.base))
                .clamp(-MAX_EXPONENT, MAX_EXPONENT)
                .exp()
    }

    /// Optical depth along `t` blocks of a ray starting at height `y0` with vertical
    /// direction component `dy` (unit direction). `t` may be infinite: finite only for rays
    /// going up.
    pub fn optical_depth(&self, y0: f32, dy: f32, t: f32) -> f32 {
        let s0 = self.extinction(y0);
        if s0 <= 0.0 {
            return 0.0;
        }
        let a = self.falloff * dy;
        if t.is_infinite() {
            return if a > 0.0 { s0 / a } else { f32::INFINITY };
        }
        let x = a * t;
        if x.abs() < 1e-4 {
            // Series of (1 − e^−x) / a, accurate for nearly horizontal rays.
            s0 * t * (1.0 - 0.5 * x)
        } else {
            s0 * (1.0 - (-x).clamp(-MAX_EXPONENT, MAX_EXPONENT).exp()) / a
        }
    }

    /// Transmittance along `t` blocks (see [`Self::optical_depth`]).
    pub fn transmittance(&self, y0: f32, dy: f32, t: f32) -> f32 {
        (-self.optical_depth(y0, dy, t)).exp()
    }

    /// Distance to the next scattering/absorption event for a uniform number `u` in 0..1
    /// (free-flight sampling: `P(t > s) = transmittance(s)`), or `None` if the ray gets
    /// through the whole fog (possible only going up).
    pub fn sample_distance(&self, y0: f32, dy: f32, u: f32) -> Option<f32> {
        let s0 = self.extinction(y0);
        if s0 <= 0.0 {
            return None;
        }
        let tau = -(1.0 - u).max(1e-12).ln();
        let a = self.falloff * dy;
        if a.abs() < 1e-6 {
            return Some(tau / s0);
        }
        let x = tau * a / s0;
        if x >= 1.0 {
            return None;
        }
        Some(-(1.0 - x).ln() / a)
    }
}

/// Henyey–Greenstein phase function (per steradian) for the cosine between the direction
/// of travel and the scattered direction.
pub fn hg_phase(cos_theta: f32, g: f32) -> f32 {
    let g2 = g * g;
    let d = (1.0 + g2 - 2.0 * g * cos_theta).max(1e-6);
    (1.0 - g2) / (4.0 * std::f32::consts::PI * d * d.sqrt())
}

/// A cosine distributed by [`hg_phase`] for a uniform number `u` in 0..1.
pub fn hg_sample_cos(g: f32, u: f32) -> f32 {
    if g.abs() < 1e-3 {
        return 1.0 - 2.0 * u;
    }
    let s = (1.0 - g * g) / (1.0 - g + 2.0 * g * u);
    ((1.0 + g * g - s * s) / (2.0 * g)).clamp(-1.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(density: f32, falloff: f32) -> FogModel {
        FogModel::new(
            &Fog {
                density,
                height_falloff: falloff,
                base_height: 70.0,
                ..Fog::default()
            },
            -64,
        )
    }

    /// Optical depth by the midpoint rule.
    fn numeric_depth(m: &FogModel, y0: f32, dy: f32, t: f32) -> f64 {
        let n = 20_000;
        (0..n)
            .map(|i| {
                let s = (i as f32 + 0.5) / n as f32 * t;
                f64::from(m.extinction(y0 + dy * s)) * f64::from(t) / f64::from(n)
            })
            .sum()
    }

    #[test]
    fn scene_values_are_clamped_and_made_relative() {
        let m = model(0.02, 0.0);
        assert_eq!(m.falloff, MIN_FALLOFF);
        assert_eq!(m.base, 134.0); // 70 − (−64)
        assert!((m.extinction(134.0) - 0.02).abs() < 1e-7);
        assert!(!model(0.0, 0.1).enabled() && model(0.01, 0.1).enabled());
        assert!(!model(-1.0, 0.1).enabled() && !model(f32::NAN, 0.1).enabled());
        let wild = FogModel::new(
            &Fog {
                anisotropy: 3.0,
                color: Vec3::new(2.0, -1.0, 0.5),
                ..Fog::default()
            },
            0,
        );
        assert_eq!(
            (wild.g, wild.albedo),
            (MAX_ANISOTROPY, Vec3::new(1.0, 0.0, 0.5))
        );
    }

    #[test]
    fn optical_depth_matches_numeric_integration() {
        let m = model(0.05, 0.1);
        for &(y0, dy, t) in &[
            (134.0, 0.0, 30.0),
            (120.0, 0.5, 40.0),
            (150.0, -0.7, 25.0),
            (134.0, 1e-6, 50.0),
            (100.0, 1.0, 5.0),
        ] {
            let exact = m.optical_depth(y0, dy, t);
            let numeric = numeric_depth(&m, y0, dy, t) as f32;
            assert!(
                (exact - numeric).abs() < 1e-4 * numeric.max(1.0),
                "y0 {y0}, dy {dy}, t {t}: {exact} vs {numeric}"
            );
        }
        // Upwards to infinity: finite; downwards or level: infinite.
        let up = m.optical_depth(134.0, 0.5, f32::INFINITY);
        assert!((up - numeric_depth(&m, 134.0, 0.5, 400.0) as f32).abs() < 1e-3);
        assert!(m.optical_depth(134.0, 0.0, f32::INFINITY).is_infinite());
        assert!(m.optical_depth(134.0, -0.1, f32::INFINITY).is_infinite());
        assert_eq!(model(0.0, 0.1).optical_depth(0.0, 0.0, 10.0), 0.0);
    }

    #[test]
    fn sampled_distances_invert_the_optical_depth() {
        let m = model(0.05, 0.1);
        for &(y0, dy) in &[(134.0, 0.0), (120.0, 0.6), (150.0, -0.4)] {
            for i in 1..50 {
                let u = i as f32 / 50.0;
                if let Some(t) = m.sample_distance(y0, dy, u) {
                    let tau = m.optical_depth(y0, dy, t);
                    assert!(
                        (tau - (-(1.0 - u).ln())).abs() < 1e-3,
                        "{y0} {dy} {u}: {tau}"
                    );
                }
            }
        }
        // Going up, rays escape exactly as often as the total transmittance says.
        let (y0, dy) = (134.0, 0.8);
        let escape = (-m.optical_depth(y0, dy, f32::INFINITY)).exp();
        let n = 10_000;
        let escaped = (0..n)
            .filter(|i| {
                m.sample_distance(y0, dy, (*i as f32 + 0.5) / n as f32)
                    .is_none()
            })
            .count();
        assert!(
            (escaped as f32 / n as f32 - escape).abs() < 2e-3,
            "{escaped} vs {escape}"
        );
        // Level rays always stop somewhere.
        assert!(m.sample_distance(134.0, 0.0, 0.999).is_some());
    }

    #[test]
    fn henyey_greenstein_is_normalized_and_sampled_correctly() {
        for g in [-0.6f32, 0.0, 0.3, 0.8] {
            // ∫ p dω = 2π ∫ p(cos) dcos = 1.
            let n = 20_000;
            let integral: f64 = (0..n)
                .map(|i| {
                    let c = -1.0 + 2.0 * (i as f32 + 0.5) / n as f32;
                    f64::from(hg_phase(c, g)) * 2.0 / f64::from(n)
                })
                .sum::<f64>()
                * 2.0
                * std::f64::consts::PI;
            assert!((integral - 1.0).abs() < 1e-3, "g {g}: {integral}");
            // The mean cosine of HG samples is g.
            let mean: f32 = (0..n)
                .map(|i| hg_sample_cos(g, (i as f32 + 0.5) / n as f32))
                .sum::<f32>()
                / n as f32;
            assert!((mean - g).abs() < 2e-3, "g {g}: mean cos {mean}");
        }
    }
}
