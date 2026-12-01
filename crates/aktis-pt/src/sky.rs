//! Analytic daylight: the Preetham sky and the sun's colour and brightness through the
//! atmosphere. The CPU computes per-frame constants ([`SkyModel`]); the shader evaluates the
//! same distribution per direction (`sky_radiance` in `trace.wgsl`). [`SkyModel::radiance`]
//! is the CPU mirror, used by tests.
//!
//! References (formulas re-implemented from the papers):
//! - A. J. Preetham, P. Shirley, B. Smits, "A Practical Analytic Model for Daylight",
//!   SIGGRAPH 1999: Perez distribution coefficients and zenith luminance/chromaticity.
//! - F. Kasten, A. T. Young, "Revised optical air mass tables", Applied Optics 1989: air mass.
//! - Rayleigh optical depth after Hansen & Travis (1974); aerosols with Ångström's law and
//!   Preetham's turbidity → β relation.
//!
//! Units (ADR 0008): sun irradiance [`SUN_IRRADIANCE`] for the sun at the zenith through a
//! clear (turbidity 3) atmosphere; sky luminance in cd/m² is converted with the same scale
//! (100 000 lux of sunlight ↔ π).

use aktis_scene::Scene;
use glam::Vec3;

use crate::color::SUN_IRRADIANCE;

/// Turbidity range the model is valid for.
pub const TURBIDITY_RANGE: (f32, f32) = (1.7, 10.0);
/// Below this sun altitude (degrees) sky and sun are black (night).
pub const NIGHT_ALTITUDE: f32 = -6.0;
/// Radiance units per cd/m²: 100 000 lux of sunlight correspond to irradiance π.
const LUMINANCE_SCALE: f32 = std::f32::consts::PI / 100_000.0;
/// Smallest cosine of the view zenith angle used by the Perez function (directions at and
/// below the horizon get the horizon's colour).
const MIN_COS_THETA: f32 = 0.01;
/// Effective wavelengths (µm) of the red, green and blue channels.
const WAVELENGTHS: [f32; 3] = [0.680, 0.550, 0.450];
/// Ångström exponent for aerosols.
const ANGSTROM_ALPHA: f32 = 1.3;

/// Per-frame sky and sun constants, shared by the CPU mirror and the shader uniform.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkyModel {
    /// Unit vector towards the sun.
    pub sun_dir: Vec3,
    /// Perez coefficients A–E, each as (luminance Y, chromaticity x, chromaticity y).
    pub perez: [Vec3; 5],
    /// Zenith (Y in radiance units × intensity × night fade, x, y), each divided by the Perez
    /// function at the zenith, so `value = zenith × F(θ, γ)`.
    pub zenith: Vec3,
    /// Sun irradiance (linear RGB) on a surface facing it, after the atmosphere; 0 below the
    /// horizon.
    pub sun_irradiance: Vec3,
    /// Cosine of the sun disk's angular radius (1 = point light).
    pub sun_cos_radius: f32,
}

impl SkyModel {
    /// Constants for `scene`'s sun and sky.
    pub fn new(scene: &Scene) -> Self {
        let turbidity = scene
            .sky
            .turbidity
            .clamp(TURBIDITY_RANGE.0, TURBIDITY_RANGE.1);
        let sun_dir = scene.sun.direction();
        let altitude = scene.sun.altitude;
        // The model is defined for a sun above the horizon; below it, keep the horizon's
        // colours and fade to black by NIGHT_ALTITUDE.
        let theta_s = (90.0 - altitude.max(0.0)).min(89.9).to_radians();
        let fade = if altitude >= 0.0 {
            1.0
        } else {
            ((altitude - NIGHT_ALTITUDE) / -NIGHT_ALTITUDE)
                .clamp(0.0, 1.0)
                .powi(2)
        };

        let t = turbidity;
        let perez = [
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
        ];

        // Zenith luminance (kcd/m²) and chromaticity.
        let chi = (4.0 / 9.0 - t / 120.0) * (std::f32::consts::PI - 2.0 * theta_s);
        let y_z = ((4.0453 * t - 4.9710) * chi.tan() - 0.2155 * t + 2.4192).max(0.0);
        let (s1, s2, s3) = (theta_s, theta_s * theta_s, theta_s * theta_s * theta_s);
        let x_z = t * t * (0.00166 * s3 - 0.00375 * s2 + 0.00209 * s1)
            + t * (-0.02903 * s3 + 0.06377 * s2 - 0.03202 * s1 + 0.00394)
            + (0.11693 * s3 - 0.21196 * s2 + 0.06052 * s1 + 0.25886);
        let y_zc = t * t * (0.00275 * s3 - 0.00610 * s2 + 0.00317 * s1)
            + t * (-0.04214 * s3 + 0.08970 * s2 - 0.04153 * s1 + 0.00516)
            + (0.15346 * s3 - 0.26756 * s2 + 0.06670 * s1 + 0.26688);

        let at_zenith = perez_f(&perez, 1.0, theta_s);
        let intensity = scene.sky.intensity.max(0.0) * fade;
        let zenith = Vec3::new(y_z * 1000.0 * LUMINANCE_SCALE * intensity, x_z, y_zc) / at_zenith;

        let sun_irradiance = if altitude > 0.0 {
            sun_transmittance(theta_s, turbidity) / sun_transmittance(0.0, 3.0).y
                * SUN_IRRADIANCE
                * scene.sun.intensity.max(0.0)
        } else {
            Vec3::ZERO
        };
        let radius = (scene.sun.angular_diameter.max(0.0) * 0.5).min(45.0);
        Self {
            sun_dir,
            perez,
            zenith,
            sun_irradiance,
            sun_cos_radius: radius.to_radians().cos(),
        }
    }

    /// Sky radiance (linear RGB) seen in unit direction `dir`; the sun disk isn't included.
    /// Directions below the horizon get the horizon's colour in the same compass direction.
    pub fn radiance(&self, dir: Vec3) -> Vec3 {
        let dir = above_horizon(dir);
        let cos_theta = dir.y;
        let gamma = dir.dot(self.sun_dir).clamp(-1.0, 1.0).acos();
        let xyy = self.zenith * perez_f(&self.perez, cos_theta, gamma);
        xyy_to_linear_srgb(xyy)
    }

    /// Radiance of the sun disk (linear RGB): irradiance spread over the disk's solid angle.
    /// Zero for a point light (no visible disk).
    pub fn sun_disk_radiance(&self) -> Vec3 {
        let solid_angle = 2.0 * std::f32::consts::PI * (1.0 - self.sun_cos_radius);
        if solid_angle <= 0.0 {
            Vec3::ZERO
        } else {
            self.sun_irradiance / solid_angle
        }
    }

    /// Sky irradiance on a surface with unit `normal` that sees the whole sky hemisphere
    /// above the horizon (numerical integral; for tests and estimates).
    pub fn irradiance(&self, normal: Vec3, steps: u32) -> Vec3 {
        let mut sum = Vec3::ZERO;
        let (n_theta, n_phi) = (steps, steps * 4);
        let d_theta = std::f32::consts::FRAC_PI_2 / n_theta as f32;
        let d_phi = 2.0 * std::f32::consts::PI / n_phi as f32;
        for i in 0..n_theta {
            let theta = (i as f32 + 0.5) * d_theta;
            for j in 0..n_phi {
                let phi = (j as f32 + 0.5) * d_phi;
                let dir = Vec3::new(
                    theta.sin() * phi.cos(),
                    theta.cos(),
                    theta.sin() * phi.sin(),
                );
                let cos = dir.dot(normal);
                if cos > 0.0 {
                    sum += self.radiance(dir) * cos * theta.sin() * d_theta * d_phi;
                }
            }
        }
        sum
    }
}

/// `dir` lifted to at least [`MIN_COS_THETA`] above the horizon, keeping its compass
/// direction (straight down becomes north on the horizon).
fn above_horizon(dir: Vec3) -> Vec3 {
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
fn perez_f(p: &[Vec3; 5], cos_theta: f32, gamma: f32) -> Vec3 {
    let [a, b, c, d, e] = *p;
    let cg = gamma.cos();
    (Vec3::ONE + a * (b / cos_theta).exp()) * (Vec3::ONE + c * (d * gamma).exp() + e * cg * cg)
}

/// CIE xyY → linear sRGB (Rec. 709 primaries, D65), negative channels clamped.
pub fn xyy_to_linear_srgb(xyy: Vec3) -> Vec3 {
    let (big_y, x, y) = (xyy.x, xyy.y, xyy.z.max(1e-6));
    let big_x = x / y * big_y;
    let big_z = (1.0 - x - y) / y * big_y;
    Vec3::new(
        3.2406 * big_x - 1.5372 * big_y - 0.4986 * big_z,
        -0.9689 * big_x + 1.8758 * big_y + 0.0415 * big_z,
        0.0557 * big_x - 0.2040 * big_y + 1.0570 * big_z,
    )
    .max(Vec3::ZERO)
}

/// Fraction of sunlight (per channel) reaching the ground with the sun at zenith angle
/// `theta_s` (radians): Rayleigh scattering plus aerosols, over the Kasten–Young air mass.
fn sun_transmittance(theta_s: f32, turbidity: f32) -> Vec3 {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn scene(altitude: f32, turbidity: f32) -> Scene {
        let mut s = Scene::default();
        s.sun.altitude = altitude;
        s.sun.azimuth = 90.0;
        s.sky.turbidity = turbidity;
        s
    }

    fn luminance(c: Vec3) -> f32 {
        c.dot(Vec3::new(0.2126, 0.7152, 0.0722))
    }

    #[test]
    fn clear_day_sky_is_blue_and_bright_near_the_sun() {
        let m = SkyModel::new(&scene(45.0, 3.0));
        let zenith = m.radiance(Vec3::Y);
        assert!(zenith.z > zenith.x * 1.3, "zenith should be blue: {zenith}");
        // Circumsolar region much brighter than the sky opposite the sun at the same height.
        let toward = m.radiance((m.sun_dir + Vec3::new(0.0, 0.0, 0.05)).normalize());
        let away = m.radiance(Vec3::new(-m.sun_dir.x, m.sun_dir.y, -m.sun_dir.z));
        assert!(
            luminance(toward) > 3.0 * luminance(away),
            "{toward} vs {away}"
        );
        // Sky luminance is a plausible fraction of sunlight (radiance ~0.05–0.5 here).
        assert!((0.03..0.6).contains(&luminance(zenith)), "{zenith}");
    }

    #[test]
    fn horizon_is_brighter_and_whiter_than_the_sky_above_it() {
        // Opposite the sun: the horizon glows brighter and whiter than the sky 45° up.
        let m = SkyModel::new(&scene(60.0, 3.0));
        let mid = m.radiance(Vec3::new(-1.0, 1.0, 0.0).normalize());
        let horizon = m.radiance(Vec3::new(-1.0, 0.02, 0.0).normalize());
        assert!(luminance(horizon) > luminance(mid), "{horizon} vs {mid}");
        let blueness = |c: Vec3| c.z / c.x.max(1e-6);
        assert!(blueness(horizon) < blueness(mid));
    }

    #[test]
    fn below_the_horizon_directions_use_the_horizon_colour() {
        let m = SkyModel::new(&scene(30.0, 3.0));
        let down = m.radiance(Vec3::new(0.3, -0.9, 0.1).normalize());
        let horizon = m.radiance(Vec3::new(0.3, 0.0, 0.1).normalize());
        assert!(down.is_finite());
        assert!(
            (down - horizon).abs().max_element() < 1e-5,
            "{down} vs {horizon}"
        );
        assert!(m.radiance(Vec3::NEG_Y).is_finite());
    }

    #[test]
    fn night_is_dark_and_twilight_fades() {
        let night = SkyModel::new(&scene(-10.0, 3.0));
        assert_eq!(night.radiance(Vec3::Y), Vec3::ZERO);
        assert_eq!(night.sun_irradiance, Vec3::ZERO);
        let dusk = SkyModel::new(&scene(-3.0, 3.0));
        let day = SkyModel::new(&scene(0.0, 3.0));
        let (d, s) = (
            luminance(dusk.radiance(Vec3::Y)),
            luminance(day.radiance(Vec3::Y)),
        );
        assert!(d > 0.0 && d < s, "dusk {d}, sunset {s}");
        assert_eq!(dusk.sun_irradiance, Vec3::ZERO);
    }

    #[test]
    fn low_sun_is_dimmer_and_redder() {
        let high = SkyModel::new(&scene(70.0, 3.0)).sun_irradiance;
        let low = SkyModel::new(&scene(5.0, 3.0)).sun_irradiance;
        assert!(luminance(low) < 0.5 * luminance(high), "{low} vs {high}");
        assert!(low.x / low.z > high.x / high.z, "low sun should be redder");
        // Overhead clear-day sun is about the reference irradiance π (green channel).
        let zenith = SkyModel::new(&scene(90.0, 3.0)).sun_irradiance;
        assert!((zenith.y - SUN_IRRADIANCE).abs() < 0.05, "{zenith}");
    }

    #[test]
    fn haze_dims_the_sun_and_greys_the_sky() {
        let clear = SkyModel::new(&scene(45.0, 2.5));
        let hazy = SkyModel::new(&scene(45.0, 8.0));
        assert!(luminance(hazy.sun_irradiance) < luminance(clear.sun_irradiance));
        let sat = |c: Vec3| (c.max_element() - c.min_element()) / c.max_element();
        assert!(sat(hazy.radiance(Vec3::Y)) < sat(clear.radiance(Vec3::Y)));
        // Out-of-range turbidity is clamped, not exploded.
        assert!(
            SkyModel::new(&scene(45.0, 100.0))
                .radiance(Vec3::Y)
                .is_finite()
        );
    }

    #[test]
    fn sun_disk_carries_the_sun_irradiance() {
        let m = SkyModel::new(&scene(45.0, 3.0));
        let omega = 2.0 * std::f32::consts::PI * (1.0 - m.sun_cos_radius);
        assert!((m.sun_disk_radiance() * omega - m.sun_irradiance).length() < 1e-3);
        let mut point = scene(45.0, 3.0);
        point.sun.angular_diameter = 0.0;
        assert_eq!(SkyModel::new(&point).sun_disk_radiance(), Vec3::ZERO);
    }

    #[test]
    fn horizontal_sky_irradiance_is_a_fraction_of_sunlight() {
        let m = SkyModel::new(&scene(45.0, 3.0));
        let sky = luminance(m.irradiance(Vec3::Y, 32));
        let sun = luminance(m.sun_irradiance) * m.sun_dir.y;
        // Clear day: diffuse sky light is a fraction of direct sunlight on the ground. Measured
        // skies give ~15–25 %; Preetham's zenith luminance is on the bright side (~45 % here).
        assert!(sky > 0.1 * sun && sky < 0.6 * sun, "sky {sky}, sun {sun}");
    }
}
