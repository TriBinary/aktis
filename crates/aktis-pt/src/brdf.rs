//! Surface reflection (BRDF) for LabPBR materials: GGX specular with Smith visibility and
//! Fresnel, plus a Fresnel-weighted Lambert diffuse lobe. CPU mirror of the material code in
//! `shaders/trace.wgsl` (keep them in step); see ADR 0010 and `docs/subsystems/path-tracer.md`.
//!
//! All directions are unit vectors pointing **away** from the surface: `v` towards the viewer,
//! `l` towards the light; `n` is the shading normal.

use std::f32::consts::PI;

use aktis_assets::{Metal, Reflectance, decode_specular};
use glam::Vec3;

/// Smallest GGX alpha (`roughness`); smoothness 1 would otherwise be a perfect mirror, which
/// the sun's light sampling can't reach.
pub const ALPHA_MIN: f32 = 0.002;
/// Lowest and highest probability of sampling the specular lobe of a dielectric.
pub const SPECULAR_PROBABILITY: (f32, f32) = (0.05, 0.95);

/// How a surface reflects specularly.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reflection {
    /// No specular lobe: plain Lambert (LabPBR F0 = 0, the default for unmapped textures).
    None,
    /// Dielectric with this F0 (Schlick Fresnel); diffuse below.
    Dielectric(f32),
    /// Metal with refractive index `n` and extinction `k` per RGB channel (exact conductor
    /// Fresnel), tinted by the albedo; no diffuse.
    Conductor {
        /// Refractive index per channel.
        n: Vec3,
        /// Extinction coefficient per channel.
        k: Vec3,
    },
    /// Metal whose F0 is the albedo (Schlick Fresnel); no diffuse.
    AlbedoMetal,
    /// A metalness override (M14): F0 between the dielectric's `f0` and the albedo by
    /// `metal`, diffuse × (1 − `metal`).
    Blend {
        /// The dielectric part's F0.
        f0: f32,
        /// Metalness 0–1.
        metal: f32,
    },
}

/// A surface's material at one point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Material {
    /// Linear albedo (texture × tint).
    pub albedo: Vec3,
    /// GGX alpha = LabPBR roughness `(1 − smoothness)²`, at least [`ALPHA_MIN`].
    pub alpha: f32,
    /// Specular behaviour.
    pub reflection: Reflection,
}

impl Material {
    /// Plain Lambert with `albedo` (what the path tracer did before LabPBR).
    pub fn lambert(albedo: Vec3) -> Self {
        Self {
            albedo,
            alpha: 1.0,
            reflection: Reflection::None,
        }
    }

    /// The material for `albedo` and a LabPBR `_s` texel.
    pub fn from_labpbr(albedo: Vec3, specular: [u8; 4]) -> Self {
        let s = decode_specular(specular);
        let reflection = match s.reflectance {
            Reflectance::Dielectric(f0) if f0 <= 0.0 => Reflection::None,
            Reflectance::Dielectric(f0) => Reflection::Dielectric(f0),
            Reflectance::Metal(m) => {
                let (n, k) = Metal::n_k(m);
                Reflection::Conductor {
                    n: Vec3::from(n),
                    k: Vec3::from(k),
                }
            }
            Reflectance::AlbedoMetal => Reflection::AlbedoMetal,
        };
        Self {
            albedo,
            alpha: s.roughness.max(ALPHA_MIN),
            reflection,
        }
    }

    /// The material with the reflection fields of override `o` applied (`apply_override` in
    /// the shader): a Lambert surface becomes a dielectric with F0 0.04 (rough), smoothness
    /// sets alpha, metalness makes it a [`Reflection::Blend`], ior sets the dielectric F0.
    pub fn with_override(self, o: &crate::materials::GpuMaterial) -> Self {
        let [_, smoothness, metalness, ior] = o.a;
        if smoothness < 0.0 && metalness < 0.0 && ior < 0.0 {
            return self;
        }
        let mut m = self;
        if m.reflection == Reflection::None {
            m.reflection = Reflection::Dielectric(0.04);
        }
        if smoothness >= 0.0 {
            m.alpha = ((1.0 - smoothness) * (1.0 - smoothness)).max(ALPHA_MIN);
        }
        if metalness >= 0.0 {
            let f0 = match m.reflection {
                Reflection::Dielectric(f0) => f0,
                _ => 0.04,
            };
            m.reflection = Reflection::Blend {
                f0,
                metal: metalness,
            };
        }
        if ior >= 0.0 {
            let r = (ior - 1.0) / (ior + 1.0);
            m.reflection = match m.reflection {
                Reflection::Dielectric(_) => Reflection::Dielectric(r * r),
                Reflection::Blend { metal, .. } => Reflection::Blend { f0: r * r, metal },
                other => other,
            };
        }
        m
    }

    /// Probability of sampling the specular lobe for a viewer at `n·v = cos_v`.
    pub fn specular_probability(&self, cos_v: f32) -> f32 {
        match self.reflection {
            Reflection::None => 0.0,
            Reflection::Dielectric(f0) => {
                schlick(f0, cos_v).clamp(SPECULAR_PROBABILITY.0, SPECULAR_PROBABILITY.1)
            }
            Reflection::Conductor { .. } | Reflection::AlbedoMetal => 1.0,
            Reflection::Blend { f0, metal } => {
                let p = schlick(f0, cos_v).clamp(SPECULAR_PROBABILITY.0, SPECULAR_PROBABILITY.1);
                p + (1.0 - p) * metal
            }
        }
    }

    /// Fresnel colour at `cos_theta = v·h`.
    fn fresnel(&self, cos_theta: f32) -> Vec3 {
        match self.reflection {
            Reflection::None => Vec3::ZERO,
            Reflection::Dielectric(f0) => Vec3::splat(schlick(f0, cos_theta)),
            Reflection::Conductor { n, k } => fresnel_conductor(n, k, cos_theta) * self.albedo,
            Reflection::AlbedoMetal => schlick_rgb(self.albedo, cos_theta),
            Reflection::Blend { f0, metal } => {
                Vec3::splat(schlick(f0, cos_theta)).lerp(schlick_rgb(self.albedo, cos_theta), metal)
            }
        }
    }

    /// `f(v, l) · (n·l)`: the BRDF times the cosine, 0 below the surface.
    pub fn eval(&self, n: Vec3, v: Vec3, l: Vec3) -> Vec3 {
        let cos_v = n.dot(v);
        let cos_l = n.dot(l);
        if cos_v <= 0.0 || cos_l <= 0.0 {
            return Vec3::ZERO;
        }
        let diffuse = match self.reflection {
            Reflection::None => self.albedo / PI,
            Reflection::Dielectric(f0) => {
                self.albedo / PI * (1.0 - schlick(f0, cos_v)) * (1.0 - schlick(f0, cos_l))
            }
            Reflection::Conductor { .. } | Reflection::AlbedoMetal => Vec3::ZERO,
            Reflection::Blend { f0, metal } => {
                self.albedo / PI
                    * (1.0 - metal)
                    * (1.0 - schlick(f0, cos_v))
                    * (1.0 - schlick(f0, cos_l))
            }
        };
        let specular = if self.reflection == Reflection::None {
            Vec3::ZERO
        } else {
            let h = (v + l).normalize();
            let cos_h = n.dot(h).max(0.0);
            ggx_d(cos_h, self.alpha)
                * smith_visibility(cos_v, cos_l, self.alpha)
                * self.fresnel(v.dot(h).max(0.0))
        };
        (diffuse + specular) * cos_l
    }

    /// Density (per solid angle) with which [`Self::sample`] picks `l`.
    pub fn pdf(&self, n: Vec3, v: Vec3, l: Vec3) -> f32 {
        let cos_v = n.dot(v);
        let cos_l = n.dot(l);
        if cos_v <= 0.0 || cos_l <= 0.0 {
            return 0.0;
        }
        let p = self.specular_probability(cos_v);
        let diffuse = cos_l / PI;
        let specular = if p > 0.0 {
            let h = (v + l).normalize();
            ggx_d(n.dot(h).max(0.0), self.alpha) * smith_g1(cos_v, self.alpha) / (4.0 * cos_v)
        } else {
            0.0
        };
        p * specular + (1.0 - p) * diffuse
    }

    /// A direction `l` for random numbers `u` in [0, 1): the specular lobe (GGX visible
    /// normals, Heitz 2018) with [`Self::specular_probability`], else cosine-weighted around
    /// `n`. `None` if the sample points below the surface.
    pub fn sample(&self, n: Vec3, v: Vec3, u: [f32; 3]) -> Option<Vec3> {
        let cos_v = n.dot(v);
        if cos_v <= 0.0 {
            return None;
        }
        let (t, b) = n.any_orthonormal_pair();
        let l = if u[0] < self.specular_probability(cos_v) {
            let local_v = Vec3::new(v.dot(t), v.dot(b), cos_v);
            let h_local = sample_vndf(local_v, self.alpha, u[1], u[2]);
            let h = t * h_local.x + b * h_local.y + n * h_local.z;
            2.0 * v.dot(h) * h - v
        } else {
            let r = u[1].sqrt();
            let phi = 2.0 * PI * u[2];
            let z = (1.0 - u[1]).max(0.0).sqrt();
            t * (r * phi.cos()) + b * (r * phi.sin()) + n * z
        };
        (n.dot(l) > 0.0).then(|| l.normalize())
    }
}

/// Schlick's Fresnel approximation for a scalar F0.
pub fn schlick(f0: f32, cos_theta: f32) -> f32 {
    f0 + (1.0 - f0) * (1.0 - cos_theta.clamp(0.0, 1.0)).powi(5)
}

fn schlick_rgb(f0: Vec3, cos_theta: f32) -> Vec3 {
    f0 + (Vec3::ONE - f0) * (1.0 - cos_theta.clamp(0.0, 1.0)).powi(5)
}

/// Exact unpolarized Fresnel reflectance of a conductor with refractive index `n` and
/// extinction `k` (per channel) at `cos_theta`.
pub fn fresnel_conductor(n: Vec3, k: Vec3, cos_theta: f32) -> Vec3 {
    let c = cos_theta.clamp(0.0, 1.0);
    let c2 = c * c;
    let s2 = 1.0 - c2;
    let t0 = n * n - k * k - Vec3::splat(s2);
    let a2b2 = (t0 * t0 + 4.0 * n * n * k * k).map(f32::sqrt);
    let t1 = a2b2 + Vec3::splat(c2);
    let a = (0.5 * (a2b2 + t0)).max(Vec3::ZERO).map(f32::sqrt);
    let t2 = 2.0 * c * a;
    let rs = (t1 - t2) / (t1 + t2);
    let t3 = c2 * a2b2 + Vec3::splat(s2 * s2);
    let t4 = t2 * s2;
    let rp = rs * (t3 - t4) / (t3 + t4);
    0.5 * (rp + rs)
}

/// GGX (Trowbridge–Reitz) normal distribution.
pub fn ggx_d(cos_h: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    let d = cos_h * cos_h * (a2 - 1.0) + 1.0;
    a2 / (PI * d * d)
}

/// Height-correlated Smith visibility `G2 / (4 (n·v)(n·l))`.
pub fn smith_visibility(cos_v: f32, cos_l: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    let gv = cos_l * (cos_v * cos_v * (1.0 - a2) + a2).sqrt();
    let gl = cos_v * (cos_l * cos_l * (1.0 - a2) + a2).sqrt();
    0.5 / (gv + gl)
}

/// Smith masking for one direction.
pub fn smith_g1(cos: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    2.0 * cos / (cos + (a2 + (1.0 - a2) * cos * cos).sqrt())
}

/// GGX visible-normal sample in the local frame (z = normal), Heitz 2018 (isotropic).
fn sample_vndf(v: Vec3, alpha: f32, u1: f32, u2: f32) -> Vec3 {
    let vh = Vec3::new(alpha * v.x, alpha * v.y, v.z).normalize();
    let lensq = vh.x * vh.x + vh.y * vh.y;
    let t1 = if lensq > 0.0 {
        Vec3::new(-vh.y, vh.x, 0.0) / lensq.sqrt()
    } else {
        Vec3::X
    };
    let t2 = vh.cross(t1);
    let r = u1.sqrt();
    let phi = 2.0 * PI * u2;
    let p1 = r * phi.cos();
    let s = 0.5 * (1.0 + vh.z);
    let p2 = (1.0 - s) * (1.0 - p1 * p1).max(0.0).sqrt() + s * r * phi.sin();
    let nh = t1 * p1 + t2 * p2 + vh * (1.0 - p1 * p1 - p2 * p2).max(0.0).sqrt();
    Vec3::new(alpha * nh.x, alpha * nh.y, nh.z.max(0.0)).normalize()
}

/// Power-heuristic MIS weight of a strategy with density `a` against one with density `b`.
pub fn power_heuristic(a: f32, b: f32) -> f32 {
    let (a2, b2) = (a * a, b * b);
    if a2 + b2 > 0.0 { a2 / (a2 + b2) } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aktis_assets::DEFAULT_SPECULAR;

    /// Deterministic low-discrepancy-ish numbers (R2 sequence + golden ratio for the third).
    fn numbers(i: u32) -> [f32; 3] {
        let i = i as f32 + 0.5;
        [
            (i * 0.618_034).fract(),
            (i * 0.754_877_7).fract(),
            (i * 0.569_840_3).fract(),
        ]
    }

    fn dir(theta_deg: f32, phi_deg: f32) -> Vec3 {
        let (t, p) = (theta_deg.to_radians(), phi_deg.to_radians());
        Vec3::new(t.sin() * p.cos(), t.sin() * p.sin(), t.cos())
    }

    /// Monte Carlo ∫ f·cos dl over the hemisphere using the material's own sampling.
    fn albedo_estimate(m: &Material, v: Vec3, count: u32) -> Vec3 {
        let n = Vec3::Z;
        let mut sum = Vec3::ZERO;
        for i in 0..count {
            if let Some(l) = m.sample(n, v, numbers(i)) {
                let pdf = m.pdf(n, v, l);
                if pdf > 0.0 {
                    sum += m.eval(n, v, l) / pdf;
                }
            }
        }
        sum / count as f32
    }

    fn materials() -> Vec<Material> {
        let white = Vec3::ONE;
        let mut out = vec![Material::lambert(white)];
        for smooth in [0u8, 128, 230, 255] {
            for g in [10u8, 40, 229, 230, 231, 237, 255] {
                out.push(Material::from_labpbr(white, [smooth, g, 0, 255]));
            }
        }
        // Metalness overrides (M14).
        for smooth in [0.0, 0.5, 0.95] {
            for metal in [0.0, 0.3, 1.0] {
                out.push(Material::lambert(white).with_override(&over(-1.0, smooth, metal, 1.5)));
            }
        }
        out
    }

    /// A material override entry with (emission, smoothness, metalness, ior).
    fn over(e: f32, s: f32, m: f32, ior: f32) -> crate::materials::GpuMaterial {
        crate::materials::GpuMaterial {
            a: [e, s, m, ior],
            b: [-1.0, -1.0, 0.0, 0.0],
        }
    }

    #[test]
    fn overrides_reshape_the_material() {
        let albedo = Vec3::new(0.8, 0.5, 0.2);
        let base = Material::lambert(albedo);
        assert_eq!(
            base.with_override(&over(2.0, -1.0, -1.0, -1.0)),
            base,
            "emission only"
        );
        let smooth = base.with_override(&over(-1.0, 1.0, -1.0, -1.0));
        assert_eq!(smooth.reflection, Reflection::Dielectric(0.04));
        assert_eq!(smooth.alpha, ALPHA_MIN);
        let glassy = base.with_override(&over(-1.0, -1.0, -1.0, 1.5));
        assert!(matches!(glassy.reflection, Reflection::Dielectric(f) if (f - 0.04).abs() < 1e-6));
        assert_eq!(glassy.alpha, 1.0, "rough unless smoothness is set");
        // Full metalness equals an albedo metal.
        let metal = base.with_override(&over(-1.0, 0.5, 1.0, -1.0));
        let albedo_metal = Material {
            reflection: Reflection::AlbedoMetal,
            ..metal
        };
        let (n, v, l) = (Vec3::Z, dir(30.0, 0.0), dir(40.0, 170.0));
        assert!((metal.eval(n, v, l) - albedo_metal.eval(n, v, l)).length() < 1e-6);
        assert!((metal.pdf(n, v, l) - albedo_metal.pdf(n, v, l)).abs() < 1e-6);
        // Metalness 0 equals the dielectric.
        let plain = base.with_override(&over(-1.0, 0.5, 0.0, 1.5));
        let dielectric = base.with_override(&over(-1.0, 0.5, -1.0, 1.5));
        assert!((plain.eval(n, v, l) - dielectric.eval(n, v, l)).length() < 1e-6);
        // An override wins over a LabPBR metal.
        let gold = Material::from_labpbr(albedo, [200, 231, 0, 255]);
        assert!(matches!(
            gold.with_override(&over(-1.0, -1.0, 0.0, -1.0)).reflection,
            Reflection::Blend { metal: 0.0, .. }
        ));
    }

    #[test]
    fn default_texel_is_exactly_lambert() {
        let albedo = Vec3::new(0.3, 0.5, 0.7);
        let m = Material::from_labpbr(albedo, DEFAULT_SPECULAR);
        assert_eq!(m.reflection, Reflection::None);
        let (n, v, l) = (Vec3::Z, dir(30.0, 0.0), dir(50.0, 120.0));
        let want = albedo / PI * l.z;
        assert!((m.eval(n, v, l) - want).length() < 1e-6);
        assert!((m.pdf(n, v, l) - l.z / PI).abs() < 1e-6);
        // Sampling weight eval / pdf = albedo, as the old integrator used.
        let l = m.sample(n, v, [0.3, 0.4, 0.7]).unwrap();
        assert!((m.eval(n, v, l) / m.pdf(n, v, l) - albedo).length() < 1e-5);
    }

    #[test]
    fn labpbr_texels_map_to_materials() {
        let m = Material::from_labpbr(Vec3::ONE, [255, 10, 0, 255]);
        assert_eq!(m.alpha, ALPHA_MIN);
        assert_eq!(m.reflection, Reflection::Dielectric(10.0 / 255.0));
        let m = Material::from_labpbr(Vec3::ONE, [0, 231, 0, 255]);
        assert_eq!(m.alpha, 1.0);
        assert!(matches!(m.reflection, Reflection::Conductor { .. }));
        let m = Material::from_labpbr(Vec3::ONE, [128, 255, 0, 255]);
        assert_eq!(m.reflection, Reflection::AlbedoMetal);
        assert!((m.alpha - (1.0 - 128.0 / 255.0f32).powi(2)).abs() < 1e-6);
    }

    #[test]
    fn conductor_fresnel_matches_f0_and_goes_white_at_grazing() {
        for metal in Metal::ALL {
            let (n, k) = metal.n_k();
            let f = fresnel_conductor(Vec3::from(n), Vec3::from(k), 1.0);
            assert!((f - Vec3::from(metal.f0())).length() < 1e-4, "{metal:?}");
            let grazing = fresnel_conductor(Vec3::from(n), Vec3::from(k), 0.0);
            assert!(
                (grazing - Vec3::ONE).length() < 1e-3,
                "{metal:?} {grazing:?}"
            );
        }
        assert!((schlick(0.04, 1.0) - 0.04).abs() < 1e-7);
        assert!((schlick(0.04, 0.0) - 1.0).abs() < 1e-7);
    }

    #[test]
    fn brdf_is_reciprocal() {
        let n = Vec3::Z;
        for m in materials() {
            for (a, b) in [((20.0, 0.0), (60.0, 170.0)), ((75.0, 40.0), (10.0, 300.0))] {
                let (v, l) = (dir(a.0, a.1), dir(b.0, b.1));
                // f(v, l) = eval / cos_l must equal f(l, v) = eval / cos_v.
                let fvl = m.eval(n, v, l) / l.z;
                let flv = m.eval(n, l, v) / v.z;
                assert!(
                    (fvl - flv).length() <= 1e-4 * fvl.length().max(1.0),
                    "{m:?}"
                );
            }
        }
    }

    #[test]
    fn white_materials_never_reflect_more_than_they_receive() {
        for m in materials() {
            for theta in [0.0, 45.0, 80.0] {
                let a = albedo_estimate(&m, dir(theta, 30.0), 20_000);
                assert!(a.max_element() <= 1.02, "{m:?} at {theta}°: {a:?}");
                assert!(a.min_element() >= 0.0);
            }
        }
        // Lambert: exactly 1; smooth albedo metal: ~1 (a near-perfect mirror).
        let lambert = albedo_estimate(&Material::lambert(Vec3::ONE), dir(30.0, 0.0), 20_000);
        assert!((lambert - Vec3::ONE).length() < 1e-3, "{lambert:?}");
        let mirror = Material::from_labpbr(Vec3::ONE, [255, 255, 0, 255]);
        let a = albedo_estimate(&mirror, dir(30.0, 0.0), 20_000);
        assert!(a.min_element() > 0.98, "{a:?}");
    }

    #[test]
    fn sampling_density_matches_the_samples() {
        // If pdf() is the density sample() draws from, importance sampling (eval / pdf) and
        // brute-force uniform hemisphere integration (eval × 2π) agree, and ∫ pdf ≤ 1 (the
        // rest are specular samples below the horizon, which sample() rejects).
        let n = Vec3::Z;
        for m in [
            Material::lambert(Vec3::ONE),
            Material::from_labpbr(Vec3::ONE, [128, 40, 0, 255]),
            Material::from_labpbr(Vec3::ONE, [64, 231, 0, 255]),
            Material::from_labpbr(Vec3::ONE, [200, 255, 0, 255]),
        ] {
            let v = dir(40.0, 0.0);
            let count = 400_000;
            let (mut uniform, mut pdf_sum) = (Vec3::ZERO, 0.0);
            for i in 0..count {
                let u = numbers(i);
                let z = u[0];
                let r = (1.0 - z * z).sqrt();
                let phi = 2.0 * PI * u[1];
                let l = Vec3::new(r * phi.cos(), r * phi.sin(), z);
                uniform += m.eval(n, v, l) * 2.0 * PI;
                pdf_sum += m.pdf(n, v, l) * 2.0 * PI;
            }
            let uniform = uniform / count as f32;
            let total = pdf_sum / count as f32;
            let importance = albedo_estimate(&m, v, 100_000);
            assert!(
                (uniform - importance).abs().max_element() < 0.02,
                "{m:?}: uniform {uniform:?} vs importance {importance:?}"
            );
            // Uniform sampling of a sharp lobe is noisy: allow a few percent above 1.
            assert!((0.5..=1.05).contains(&total), "{m:?}: ∫pdf = {total}");
        }
    }

    #[test]
    fn mirror_reflects_towards_the_mirror_direction() {
        let m = Material::from_labpbr(Vec3::ONE, [255, 255, 0, 255]);
        let v = dir(30.0, 0.0);
        let mirror = Vec3::new(-v.x, -v.y, v.z);
        for i in 0..32 {
            let l = m.sample(Vec3::Z, v, numbers(i)).unwrap();
            assert!(l.dot(mirror) > 0.999, "{l:?}");
        }
    }

    #[test]
    fn power_heuristic_weights_sum_to_one() {
        let (a, b) = (3.0, 7.0);
        assert!((power_heuristic(a, b) + power_heuristic(b, a) - 1.0).abs() < 1e-6);
        assert_eq!(power_heuristic(0.0, 0.0), 0.0);
        assert_eq!(power_heuristic(1.0, 0.0), 1.0);
    }
}
