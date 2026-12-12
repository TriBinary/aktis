//! Exponential height fog, shared by the engines (ADR 0013): the preview blends it over the
//! image, the path tracer scatters in it. CPU reference of the fog functions in
//! `preview.wgsl` and `aktis-pt`'s `trace.wgsl` (keep them in step).
//!
//! Extinction per block at height `y` (relative to the mesh origin):
//! `σ(y) = density · e^(−k (y − base))`. Along a ray from height `y0` with vertical direction
//! `dy` it is `σ(y0) · e^(−k dy t)`, so the optical depth has a closed form and free-flight
//! distances can be sampled exactly. Scattering colour = albedo (`σ_s = albedo · σ`),
//! Henyey–Greenstein phase function with anisotropy `g`.
//!
//! Layers (M12 task 9) add `d · e^(−((y − h) / w)²)` each; along a ray that integrates to
//! `d · w / dy · √π/2 · (erf(u₁) − erf(u₀))` with `u = (y − h) / w` (Simpson's rule for nearly
//! level rays). With layers, free-flight distances are found by bisection on the total
//! optical depth; without them the closed form above is used unchanged.

use aktis_scene::{Fog, MAX_FOG_LAYERS, MIN_FOG_LAYER_THICKNESS};
use glam::Vec3;

/// Smallest height falloff (per block): keeps the fog's optical depth upwards finite.
pub const MIN_FALLOFF: f32 = 0.01;
/// Largest |anisotropy|.
pub const MAX_ANISOTROPY: f32 = 0.95;
/// Exponents are clamped to ±this, so heights far below the base can't overflow.
const MAX_EXPONENT: f32 = 80.0;

/// A fog layer relative to the mesh origin (see [`aktis_scene::FogLayer`]).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LayerModel {
    /// Height of the layer's middle, relative to the mesh origin.
    pub height: f32,
    /// Blocks to 1/e of the middle's density (≥ [`MIN_FOG_LAYER_THICKNESS`]).
    pub thickness: f32,
    /// Extinction per block in the middle (> 0).
    pub density: f32,
}

impl LayerModel {
    /// Extinction per block at height `y`.
    pub fn extinction(&self, y: f32) -> f32 {
        let u = (y - self.height) / self.thickness;
        self.density * (-(u * u).min(MAX_EXPONENT)).exp()
    }

    /// Optical depth along `t` blocks from height `y0` with vertical direction `dy`; `t`
    /// may be infinite (finite unless the ray is level inside the layer).
    pub fn optical_depth(&self, y0: f32, dy: f32, t: f32) -> f32 {
        let w = self.thickness;
        if t.is_infinite() {
            if dy.abs() < 1e-8 {
                return if self.extinction(y0) > 0.0 {
                    f32::INFINITY
                } else {
                    0.0
                };
            }
            let u0 = (y0 - self.height) / w;
            let rest = if dy > 0.0 { erfc(u0) } else { erfc(-u0) };
            return self.density * w / dy.abs() * HALF_SQRT_PI * rest;
        }
        if (dy * t).abs() < 0.01 * w {
            // Nearly level: Simpson's rule (the density barely changes along the ray).
            let mid = self.extinction(y0 + 0.5 * dy * t);
            return t / 6.0 * (self.extinction(y0) + 4.0 * mid + self.extinction(y0 + dy * t));
        }
        let u0 = (y0 - self.height) / w;
        let u1 = (y0 + dy * t - self.height) / w;
        (self.density * w / dy * HALF_SQRT_PI * erf_diff(u0, u1)).max(0.0)
    }
}

/// √π / 2.
const HALF_SQRT_PI: f32 = 0.886_226_9;

/// The complementary error function, Abramowitz & Stegun 7.1.26 (|error| < 1.5·10⁻⁷ for
/// erf, relative error small for erfc of large arguments). Shaders mirror it.
pub fn erfc(x: f32) -> f32 {
    let z = x.abs();
    let t = 1.0 / (1.0 + 0.327_591_1 * z);
    let poly = t
        * (0.254_829_6
            + t * (-0.284_496_74 + t * (1.421_413_7 + t * (-1.453_152_1 + t * 1.061_405_4))));
    let r = poly * (-z * z).exp();
    if x >= 0.0 { r } else { 2.0 - r }
}

/// `erf(b) − erf(a)`, from erfc when both are on the same side (no cancellation near ±1).
pub fn erf_diff(a: f32, b: f32) -> f32 {
    if a >= 0.0 && b >= 0.0 {
        erfc(a) - erfc(b)
    } else if a <= 0.0 && b <= 0.0 {
        erfc(-b) - erfc(-a)
    } else {
        (1.0 - erfc(b)) - (1.0 - erfc(a))
    }
}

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
    /// The layers with density > 0 (first [`FogModel::layer_count`] used).
    pub layers: [LayerModel; MAX_FOG_LAYERS],
    /// How many of [`FogModel::layers`] are used.
    pub layer_count: usize,
}

impl FogModel {
    /// The scene's fog with heights relative to a mesh origin at world height `origin_y`.
    pub fn new(fog: &Fog, origin_y: i32) -> Self {
        let mut layers = [LayerModel::default(); MAX_FOG_LAYERS];
        let mut layer_count = 0;
        for l in fog.layers.iter().take(MAX_FOG_LAYERS) {
            if !(l.density.is_finite() && l.density > 0.0 && l.height.is_finite()) {
                continue;
            }
            layers[layer_count] = LayerModel {
                height: l.height - origin_y as f32,
                thickness: if l.thickness.is_finite() {
                    l.thickness.max(MIN_FOG_LAYER_THICKNESS)
                } else {
                    MIN_FOG_LAYER_THICKNESS
                },
                density: l.density,
            };
            layer_count += 1;
        }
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
            layers,
            layer_count,
        }
    }

    /// Whether there is any fog.
    pub fn enabled(&self) -> bool {
        self.density > 0.0 || self.layer_count > 0
    }

    /// The layers in use.
    pub fn layers(&self) -> &[LayerModel] {
        &self.layers[..self.layer_count]
    }

    /// Extinction per block at height `y`: the height fog and every layer.
    pub fn extinction(&self, y: f32) -> f32 {
        self.height_extinction(y) + self.layers().iter().map(|l| l.extinction(y)).sum::<f32>()
    }

    /// The height fog's extinction alone.
    fn height_extinction(&self, y: f32) -> f32 {
        self.density
            * (-self.falloff * (y - self.base))
                .clamp(-MAX_EXPONENT, MAX_EXPONENT)
                .exp()
    }

    /// Optical depth along `t` blocks of a ray starting at height `y0` with vertical
    /// direction component `dy` (unit direction). `t` may be infinite: finite only for rays
    /// going up.
    pub fn optical_depth(&self, y0: f32, dy: f32, t: f32) -> f32 {
        self.height_depth(y0, dy, t)
            + self
                .layers()
                .iter()
                .map(|l| l.optical_depth(y0, dy, t))
                .sum::<f32>()
    }

    /// The height fog's optical depth alone (closed form).
    fn height_depth(&self, y0: f32, dy: f32, t: f32) -> f32 {
        let s0 = self.height_extinction(y0);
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
        let tau = -(1.0 - u).max(1e-12).ln();
        if self.layer_count == 0 {
            return self.height_sample(y0, dy, tau);
        }
        // With layers: bracket the distance by doubling, then bisect the total depth.
        if self.optical_depth(y0, dy, f32::INFINITY) <= tau {
            return None;
        }
        let mut hi = 1.0f32;
        for _ in 0..64 {
            if self.optical_depth(y0, dy, hi) >= tau {
                break;
            }
            hi *= 2.0;
        }
        let mut lo = 0.0f32;
        for _ in 0..BISECTIONS {
            let mid = 0.5 * (lo + hi);
            if self.optical_depth(y0, dy, mid) < tau {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Some(0.5 * (lo + hi))
    }

    /// Free flight in the height fog alone, closed form (optical depth `tau`).
    fn height_sample(&self, y0: f32, dy: f32, tau: f32) -> Option<f32> {
        let s0 = self.height_extinction(y0);
        if s0 <= 0.0 {
            return None;
        }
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

/// Bisection steps for free flight with layers (the shader does the same).
pub const BISECTIONS: u32 = 32;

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

    fn layered(density: f32, layers: &[(f32, f32, f32)]) -> FogModel {
        FogModel::new(
            &Fog {
                density,
                height_falloff: 0.1,
                base_height: 70.0,
                layers: layers
                    .iter()
                    .map(|&(height, thickness, density)| aktis_scene::FogLayer {
                        height,
                        thickness,
                        density,
                    })
                    .collect(),
                ..Fog::default()
            },
            0,
        )
    }

    #[test]
    fn erfc_matches_tables() {
        for (x, want) in [
            (0.0, 1.0),
            (0.5, 0.479_500_1),
            (1.0, 0.157_299_2),
            (2.0, 0.004_677_735),
            (3.0, 2.209_05e-5),
            (-1.0, 1.842_700_8),
        ] {
            let got = erfc(x);
            assert!(
                (got - want).abs() < 2e-7 + 1e-4 * want,
                "erfc({x}) = {got}, want {want}"
            );
        }
        assert!((erf_diff(-1.0, 1.0) - 2.0 * (1.0 - 0.157_299_2)).abs() < 1e-6);
        assert!((erf_diff(2.0, 3.0) - (0.004_677_735 - 2.209_05e-5)).abs() < 3e-7);
    }

    #[test]
    fn layers_add_gaussian_extinction_and_their_depth_matches_integration() {
        let m = layered(0.0, &[(64.0, 4.0, 0.2), (100.0, 10.0, 0.03)]);
        assert!(m.enabled() && m.layer_count == 2);
        assert!((m.extinction(64.0) - (0.2 + 0.03 * (-(3.6f32 * 3.6)).exp())).abs() < 1e-6);
        assert!((m.extinction(68.0) / m.extinction(64.0) - (-1.0f32).exp()).abs() < 0.01);
        for &(y0, dy, t) in &[
            (40.0, 0.6, 120.0),
            (64.0, 0.0, 50.0),
            (64.0, 1e-4, 300.0),
            (66.0, 0.002, 2000.0),
            (120.0, -0.9, 90.0),
            (70.0, -0.3, 10.0),
            (10.0, 1.0, 5.0),
        ] {
            let exact = m.optical_depth(y0, dy, t);
            let numeric = numeric_depth(&m, y0, dy, t) as f32;
            assert!(
                (exact - numeric).abs() < 2e-4 * numeric.max(1.0),
                "y0 {y0}, dy {dy}, t {t}: {exact} vs {numeric}"
            );
        }
        // To infinity: finite both up and down (layers have no bottom), infinite level
        // inside a layer.
        let up = m.optical_depth(60.0, 0.5, f32::INFINITY);
        assert!(
            (up - numeric_depth(&m, 60.0, 0.5, 400.0) as f32).abs() < 1e-3,
            "{up}"
        );
        let down = m.optical_depth(60.0, -0.5, f32::INFINITY);
        assert!(
            (down - numeric_depth(&m, 60.0, -0.5, 400.0) as f32).abs() < 1e-3,
            "{down}"
        );
        assert!(m.optical_depth(64.0, 0.0, f32::INFINITY).is_infinite());
        // Layers and the height fog add up.
        let both = layered(0.02, &[(64.0, 4.0, 0.2)]);
        let alone = layered(0.02, &[]);
        let layer = layered(0.0, &[(64.0, 4.0, 0.2)]);
        let d = |m: &FogModel| m.optical_depth(50.0, 0.4, 60.0);
        assert!((d(&both) - d(&alone) - d(&layer)).abs() < 1e-5);
    }

    #[test]
    fn layers_are_cleaned_up_and_an_empty_list_changes_nothing() {
        let plain = model(0.05, 0.1);
        let empty = FogModel::new(
            &Fog {
                density: 0.05,
                height_falloff: 0.1,
                base_height: 70.0,
                layers: vec![
                    aktis_scene::FogLayer {
                        density: 0.0,
                        ..Default::default()
                    };
                    2
                ],
                ..Fog::default()
            },
            -64,
        );
        assert_eq!(empty, plain, "layers without density are dropped");
        // The height-fog-only path is the closed form: same numbers as before M12.
        for i in 1..20 {
            let u = i as f32 / 20.0;
            assert_eq!(
                plain.sample_distance(134.0, 0.3, u),
                empty.sample_distance(134.0, 0.3, u)
            );
        }
        let many = layered(0.0, &[(1.0, 0.1, 1.0); 6]);
        assert_eq!(many.layer_count, MAX_FOG_LAYERS);
        assert_eq!(many.layers[0].thickness, MIN_FOG_LAYER_THICKNESS);
    }

    #[test]
    fn sampled_distances_invert_the_layered_depth() {
        let m = layered(0.01, &[(64.0, 4.0, 0.2), (90.0, 6.0, 0.05)]);
        for &(y0, dy) in &[(64.0, 0.0), (40.0, 0.5), (110.0, -0.6), (64.0, 0.95)] {
            for i in 1..40 {
                let u = i as f32 / 40.0;
                if let Some(t) = m.sample_distance(y0, dy, u) {
                    let tau = m.optical_depth(y0, dy, t);
                    let want = -(1.0 - u).ln();
                    assert!(
                        (tau - want).abs() < 1e-3 * want.max(1.0),
                        "{y0} {dy} {u}: {tau}"
                    );
                }
            }
        }
        // A layer alone going up: rays escape as often as its transmittance says.
        let m = layered(0.0, &[(64.0, 4.0, 0.2)]);
        let escape = (-m.optical_depth(60.0, 0.7, f32::INFINITY)).exp();
        let n = 4000;
        let escaped = (0..n)
            .filter(|i| {
                m.sample_distance(60.0, 0.7, (*i as f32 + 0.5) / n as f32)
                    .is_none()
            })
            .count();
        assert!(
            (escaped as f32 / n as f32 - escape).abs() < 2e-3,
            "{escaped} vs {escape}"
        );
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
