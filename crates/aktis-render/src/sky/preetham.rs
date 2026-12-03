//! The Preetham sky (A. J. Preetham, P. Shirley, B. Smits, "A Practical Analytic Model for
//! Daylight", SIGGRAPH 1999) and the sun's transmittance used with it (Kasten–Young air mass,
//! Rayleigh after Hansen & Travis 1974, aerosols with Ångström's law and Preetham's
//! turbidity → β relation). Formulas re-implemented from the papers.

use glam::Vec3;

/// Smallest cosine of the view zenith angle used by the Perez function (directions at and
/// below the horizon get the horizon's colour).
pub(super) const MIN_COS_THETA: f32 = 0.01;
/// Effective wavelengths (µm) of the red, green and blue channels.
const WAVELENGTHS: [f32; 3] = [0.680, 0.550, 0.450];
/// Ångström exponent for aerosols.
const ANGSTROM_ALPHA: f32 = 1.3;

/// Perez coefficients A–E for turbidity `t`, each as (luminance Y, chromaticity x, y).
pub(super) fn perez_coefficients(t: f32) -> [Vec3; 5] {
    [
        Vec3::new(
            0.1787 * t - 1.4630,
            -0.0193 * t - 0.2592,
            -0.0167 * t - 0.2608,
        ),
        Vec3::new(
            -0.3554 * t + 0.4275,
            -0.0665 * t + 0.0008,
            -0.0950 * t + 0.0092,
        ),
        Vec3::new(
            -0.0227 * t + 5.3251,
            -0.0004 * t + 0.2125,
            -0.0079 * t + 0.2102,
        ),
        Vec3::new(
            0.1206 * t - 2.5771,
            -0.0641 * t - 0.8989,
            -0.0441 * t - 1.6537,
        ),
        Vec3::new(
            -0.0670 * t + 0.3703,
            -0.0033 * t + 0.0452,
            -0.0109 * t + 0.0529,
        ),
    ]
}

/// Zenith luminance (kcd/m²) and chromaticity x, y for turbidity `t` and sun zenith angle
/// `theta_s` (radians).
pub(super) fn zenith_values(t: f32, theta_s: f32) -> Vec3 {
    let chi = (4.0 / 9.0 - t / 120.0) * (std::f32::consts::PI - 2.0 * theta_s);
    let y_z = ((4.0453 * t - 4.9710) * chi.tan() - 0.2155 * t + 2.4192).max(0.0);
    let (s1, s2, s3) = (theta_s, theta_s * theta_s, theta_s * theta_s * theta_s);
    let x_z = t * t * (0.00166 * s3 - 0.00375 * s2 + 0.00209 * s1)
        + t * (-0.02903 * s3 + 0.06377 * s2 - 0.03202 * s1 + 0.00394)
        + (0.11693 * s3 - 0.21196 * s2 + 0.06052 * s1 + 0.25886);
    let y_zc = t * t * (0.00275 * s3 - 0.00610 * s2 + 0.00317 * s1)
        + t * (-0.04214 * s3 + 0.08970 * s2 - 0.04153 * s1 + 0.00516)
        + (0.15346 * s3 - 0.26756 * s2 + 0.06670 * s1 + 0.26688);
    Vec3::new(y_z, x_z, y_zc)
}

/// `dir` lifted to at least [`MIN_COS_THETA`] above the horizon, keeping its compass
/// direction (straight down becomes north on the horizon).
pub(super) fn above_horizon(dir: Vec3) -> Vec3 {
    if dir.y >= MIN_COS_THETA {
        return dir;
    }
    let flat = Vec3::new(dir.x, 0.0, dir.z);
    let flat = if flat.length_squared() < 1e-8 {
        Vec3::NEG_Z
    } else {
        flat.normalize()
    };
    let s = (1.0 - MIN_COS_THETA * MIN_COS_THETA).sqrt();
    Vec3::new(flat.x * s, MIN_COS_THETA, flat.z * s)
}

/// Perez function `(1 + A e^(B / cos θ)) (1 + C e^(D γ) + E cos² γ)` for each of Y, x, y.
pub(super) fn perez_f(p: &[Vec3; 5], cos_theta: f32, gamma: f32) -> Vec3 {
    let [a, b, c, d, e] = *p;
    let cg = gamma.cos();
    (Vec3::ONE + a * (b / cos_theta).exp()) * (Vec3::ONE + c * (d * gamma).exp() + e * cg * cg)
}

/// Fraction of sunlight (per channel) reaching the ground with the sun at zenith angle
/// `theta_s` (radians): Rayleigh scattering plus aerosols, over the Kasten–Young air mass.
pub(super) fn sun_transmittance(theta_s: f32, turbidity: f32) -> Vec3 {
    let deg = theta_s.to_degrees();
    let air_mass = 1.0 / (theta_s.cos() + 0.50572 * (96.07995 - deg).max(1e-3).powf(-1.6364));
    let beta = 0.04608 * turbidity - 0.04586;
    let depth = WAVELENGTHS.map(|l| {
        let l2 = l * l;
        let rayleigh = 0.008569 / (l2 * l2) * (1.0 + 0.0113 / l2 + 0.00013 / (l2 * l2));
        let aerosol = beta * l.powf(-ANGSTROM_ALPHA);
        (-(rayleigh + aerosol) * air_mass).exp()
    });
    Vec3::from(depth)
}
