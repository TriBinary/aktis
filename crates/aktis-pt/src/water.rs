//! Water as a material and a medium (ADR 0013), CPU mirror of the water code in
//! `trace.wgsl` (keep them in step).
//!
//! A water surface is a smooth dielectric interface (index of refraction [`WATER_IOR`]):
//! paths reflect with the Fresnel probability and refract otherwise, about the wave normal
//! when there are waves (M13, `aktis_render::water`). Inside water, light is absorbed
//! (Beer–Lambert) with a coefficient from the water's colour, so after the clarity distance
//! (`water.clarity`, [`ABSORPTION_DISTANCE`] by default) it is filtered by exactly that
//! colour; murky water also scatters ([`WATER_G`]). Shadow rays cross the surface without
//! bending, attenuated by the Fresnel transmission and the extinction.

use glam::Vec3;

/// Index of refraction of water.
pub const WATER_IOR: f32 = 1.33;

/// Blocks of water after which light is filtered by the water's colour, by default
/// (`water.clarity`; the only value before M13).
pub const ABSORPTION_DISTANCE: f32 = 8.0;

/// Henyey–Greenstein anisotropy of murky water's scattering (M13 task 4): mostly forward,
/// as in natural water.
pub const WATER_G: f32 = 0.7;

/// Smallest tint channel used for the absorption (keeps the coefficient finite).
const MIN_TINT: f32 = 1e-4;

/// Unpolarized Fresnel reflectance of a smooth dielectric interface for light arriving at
/// `cos_i` (cosine to the normal on the incoming side) with `eta` = n_incident /
/// n_transmitted. 1 beyond the critical angle (total internal reflection).
pub fn fresnel_dielectric(cos_i: f32, eta: f32) -> f32 {
    let cos_i = cos_i.clamp(0.0, 1.0);
    let sin_t2 = eta * eta * (1.0 - cos_i * cos_i);
    if sin_t2 >= 1.0 {
        return 1.0;
    }
    let cos_t = (1.0 - sin_t2).sqrt();
    let rs = (eta * cos_i - cos_t) / (eta * cos_i + cos_t);
    let rp = (cos_i - eta * cos_t) / (cos_i + eta * cos_t);
    0.5 * (rs * rs + rp * rp)
}

/// Refracted direction of unit `dir` through a surface with unit normal `n` facing the
/// incoming side (`dir · n < 0`), `eta` = n_incident / n_transmitted; `None` for total
/// internal reflection. Same as WGSL's `refract`.
pub fn refract(dir: Vec3, n: Vec3, eta: f32) -> Option<Vec3> {
    let cos_i = -dir.dot(n);
    let k = 1.0 - eta * eta * (1.0 - cos_i * cos_i);
    (k >= 0.0).then(|| eta * dir + (eta * cos_i - k.sqrt()) * n)
}

/// Mirror direction of `dir` about the unit normal `n`.
pub fn reflect(dir: Vec3, n: Vec3) -> Vec3 {
    dir - 2.0 * dir.dot(n) * n
}

/// Absorption coefficient (per block) of water with linear `tint`: `−ln(tint) /`
/// [`ABSORPTION_DISTANCE`] per channel.
pub fn absorption(tint: Vec3) -> Vec3 {
    absorption_over(tint, ABSORPTION_DISTANCE)
}

/// Absorption coefficient (per block) of water with linear `color` and clarity `distance`
/// (blocks after which light is filtered by `color` once): `−ln(color) / distance`.
pub fn absorption_over(color: Vec3, distance: f32) -> Vec3 {
    -color.max(Vec3::splat(MIN_TINT)).map(f32::ln) / distance
}

/// Murky water's scattering colour, recovered from its absorption coefficient `sigma` and
/// clarity `distance` as the shader does: the water colour.
pub fn scattering_albedo(sigma: Vec3, distance: f32) -> Vec3 {
    transmittance(sigma, distance)
}

/// Fraction of light per channel left after `distance` blocks in water with coefficient
/// `sigma` (Beer–Lambert).
pub fn transmittance(sigma: Vec3, distance: f32) -> Vec3 {
    (-sigma * distance.max(0.0)).map(f32::exp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresnel_matches_known_values() {
        // Normal incidence: ((n − 1) / (n + 1))², the same from either side.
        let f0 = ((WATER_IOR - 1.0) / (WATER_IOR + 1.0)).powi(2);
        assert!((fresnel_dielectric(1.0, 1.0 / WATER_IOR) - f0).abs() < 1e-6);
        assert!((fresnel_dielectric(1.0, WATER_IOR) - f0).abs() < 1e-6);
        assert!((f0 - 0.02006).abs() < 1e-4);
        // Grazing: everything is reflected.
        assert!(fresnel_dielectric(1e-4, 1.0 / WATER_IOR) > 0.99);
        // Brewster's angle (tan θ = n): the p component vanishes, F = Rs / 2.
        let theta_b = WATER_IOR.atan();
        let f = fresnel_dielectric(theta_b.cos(), 1.0 / WATER_IOR);
        assert!(f > 0.0 && f < 0.05, "{f}");
        // From air it rises monotonically from normal incidence towards grazing.
        let mut last = 0.0;
        for deg in 0..90 {
            let f = fresnel_dielectric((deg as f32).to_radians().cos(), 1.0 / WATER_IOR);
            assert!(f >= last, "{deg}°: {f} < {last}");
            last = f;
        }
    }

    #[test]
    fn total_internal_reflection_from_inside() {
        // Critical angle from water: sin θc = 1 / n ≈ 48.75°.
        let theta_c = (1.0 / WATER_IOR).asin();
        let below = (theta_c - 0.01).cos();
        let above = (theta_c + 0.01).cos();
        assert!(fresnel_dielectric(below, WATER_IOR) < 1.0);
        assert_eq!(fresnel_dielectric(above, WATER_IOR), 1.0);
        let n = Vec3::Y;
        let dir = |theta: f32| Vec3::new(theta.sin(), theta.cos(), 0.0); // going up
        assert!(refract(dir(theta_c - 0.01), -n, WATER_IOR).is_some());
        assert!(refract(dir(theta_c + 0.01), -n, WATER_IOR).is_none());
    }

    #[test]
    fn refraction_follows_snell_and_reflection_mirrors() {
        let n = Vec3::Y;
        for deg in [0.0f32, 10.0, 30.0, 60.0, 85.0] {
            let t = deg.to_radians();
            let d = Vec3::new(t.sin(), -t.cos(), 0.0); // into the water from above
            let r = refract(d, n, 1.0 / WATER_IOR).unwrap();
            assert!((r.length() - 1.0).abs() < 1e-5);
            // n1 sin θ1 = n2 sin θ2, and the ray keeps going down.
            assert!((t.sin() - WATER_IOR * r.x).abs() < 1e-5, "{deg}°");
            assert!(r.y < 0.0);
            let m = reflect(d, n);
            assert!((m - Vec3::new(d.x, -d.y, d.z)).length() < 1e-6);
        }
    }

    #[test]
    fn absorption_reaches_the_tint_at_the_absorption_distance() {
        let tint = Vec3::new(0.05, 0.18, 0.78);
        let sigma = absorption(tint);
        assert!(sigma.min_element() > 0.0);
        let t = transmittance(sigma, ABSORPTION_DISTANCE);
        assert!((t - tint).abs().max_element() < 1e-5, "{t}");
        // Half the distance: the square root; nothing absorbed over 0 blocks.
        let half = transmittance(sigma, ABSORPTION_DISTANCE / 2.0);
        assert!((half * half - tint).abs().max_element() < 1e-5);
        assert_eq!(transmittance(sigma, 0.0), Vec3::ONE);
        // Black tints stay finite.
        assert!(absorption(Vec3::ZERO).is_finite());
    }

    #[test]
    fn clarity_sets_the_distance_and_the_colour_comes_back() {
        let color = Vec3::new(0.2, 0.5, 0.9);
        for clarity in [0.5, 3.0, 8.0, 40.0] {
            let sigma = absorption_over(color, clarity);
            let t = transmittance(sigma, clarity);
            assert!((t - color).abs().max_element() < 1e-5, "{clarity}: {t}");
            assert!(
                (scattering_albedo(sigma, clarity) - color)
                    .abs()
                    .max_element()
                    < 1e-5
            );
        }
        // Clearer water absorbs less over the same distance.
        let murky = transmittance(absorption_over(color, 2.0), 4.0);
        let clear = transmittance(absorption_over(color, 16.0), 4.0);
        assert!(clear.cmpgt(murky).all(), "{clear} vs {murky}");
        // White water absorbs nothing.
        assert_eq!(absorption_over(Vec3::ONE, 5.0), Vec3::ZERO);
        assert_eq!(
            absorption(Vec3::splat(0.3)),
            absorption_over(Vec3::splat(0.3), 8.0)
        );
    }
}
