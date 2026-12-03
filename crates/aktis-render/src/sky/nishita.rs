//! Nishita-style sky (M12 task 1): single scattering of sunlight through a spherical
//! atmosphere with Rayleigh (air), Mie (aerosols) and ozone absorption, integrated along the
//! view ray with the sunlight's own transmittance at every step. The result is baked into a
//! small lookup table ([`NishitaLut`]) whenever the sun's altitude or the haze changes;
//! engines sample the table per direction.
//!
//! References (formulas re-implemented, no code taken): T. Nishita, T. Sirai, K. Tadamura,
//! E. Nakamae, "Display of the Earth Taking into Account Atmospheric Scattering",
//! SIGGRAPH 1993; E. Bruneton, "Precomputed Atmospheric Scattering" (2008, and its 2017
//! re-implementation notes) for the scattering and ozone coefficients. Chunky's `NishitaSky`
//! was read for behaviour only.

use std::sync::Arc;

use glam::Vec3;
use rayon::prelude::*;

/// Lookup table width: view elevation, `0°` (texel 0) to `90°` (last), spaced by the square
/// root so the horizon gets most texels.
pub const LUT_WIDTH: usize = 256;
/// Lookup table height: azimuth from the sun, `0°` (row 0) to `180°` (last row).
pub const LUT_HEIGHT: usize = 128;

/// Planet radius (m).
const EARTH_RADIUS: f64 = 6_360_000.0;
/// Radius of the top of the atmosphere (m).
const TOP_RADIUS: f64 = 6_420_000.0;
/// Height of the viewer above the ground (m).
const VIEWER_HEIGHT: f64 = 10.0;
/// Rayleigh scale height (m).
const RAYLEIGH_HEIGHT: f64 = 7_994.0;
/// Mie scale height (m).
const MIE_HEIGHT: f64 = 1_200.0;
/// Rayleigh scattering at sea level per metre, at 680, 550 and 440 nm.
const RAYLEIGH: [f64; 3] = [5.802e-6, 13.558e-6, 33.1e-6];
/// Mie scattering per metre at sea level per unit of `(turbidity − 1)`: 8·10⁻⁶ at the
/// default turbidity 3.
const MIE_PER_TURBIDITY: f64 = 4.0e-6;
/// Mie single-scattering albedo (extinction = scattering / this).
const MIE_ALBEDO: f64 = 0.9;
/// Mie phase anisotropy (Cornette–Shanks g).
const MIE_G: f64 = 0.76;
/// Ozone absorption per metre at the layer's peak, at 680, 550 and 440 nm.
const OZONE: [f64; 3] = [0.650e-6, 1.881e-6, 0.085e-6];
/// Ozone layer: a tent peaking at this height (m) …
const OZONE_PEAK: f64 = 25_000.0;
/// … falling to zero this far (m) above and below it.
const OZONE_HALF_WIDTH: f64 = 15_000.0;
/// Integration steps along the view ray.
const VIEW_STEPS: usize = 48;
/// Integration steps along each ray towards the sun.
const LIGHT_STEPS: usize = 8;
/// Integration steps for the sun's own transmittance.
const SUN_STEPS: usize = 64;

/// A baked Nishita sky: linear RGB radiance per (elevation, azimuth from the sun) for a sun
/// of irradiance [`super::SUN_IRRADIANCE`] above the atmosphere scaled so an overhead sun
/// through a turbidity-3 sky gives `SUN_IRRADIANCE` on the ground (green), the Preetham
/// sky's units. Sky intensity isn't applied.
#[derive(Debug, Clone, PartialEq)]
pub struct NishitaLut {
    /// Turbidity it was baked for (clamped).
    pub turbidity: f32,
    /// Sun altitude in degrees it was baked for.
    pub altitude: f32,
    /// Radiance, row by row: `texels[row * LUT_WIDTH + column]`.
    pub texels: Vec<Vec3>,
}

/// Coefficients of one atmosphere.
#[derive(Debug, Clone, Copy)]
struct Atmosphere {
    mie: f64,
}

impl Atmosphere {
    fn new(turbidity: f32) -> Self {
        Self {
            mie: MIE_PER_TURBIDITY * (f64::from(turbidity) - 1.0).max(0.1),
        }
    }

    /// Densities (Rayleigh, Mie, ozone) at height `h` (m).
    fn density(h: f64) -> [f64; 3] {
        let h = h.max(0.0);
        [
            (-h / RAYLEIGH_HEIGHT).exp(),
            (-h / MIE_HEIGHT).exp(),
            (1.0 - (h - OZONE_PEAK).abs() / OZONE_HALF_WIDTH).max(0.0),
        ]
    }

    /// Extinction per channel for optical lengths (Rayleigh, Mie, ozone).
    fn extinction(&self, od: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|c| {
            RAYLEIGH[c] * od[0] + self.mie / MIE_ALBEDO * od[1] + OZONE[c] * od[2]
        })
    }

    /// Optical lengths (Rayleigh, Mie, ozone, in density × metres) from `p` along unit
    /// `dir` to the top of the atmosphere; `None` if the ray hits the ground.
    fn optical_length(p: [f64; 3], dir: [f64; 3], steps: usize) -> Option<[f64; 3]> {
        if hits_ground(p, dir) {
            return None;
        }
        let len = exit_distance(p, dir, TOP_RADIUS);
        let ds = len / steps as f64;
        let mut od = [0.0; 3];
        for i in 0..steps {
            let t = (i as f64 + 0.5) * ds;
            let q = add(p, dir, t);
            let d = Self::density(length(q) - EARTH_RADIUS);
            for k in 0..3 {
                od[k] += d[k] * ds;
            }
        }
        Some(od)
    }

    /// Transmittance per channel from `p` along `dir` out of the atmosphere (0 into the
    /// ground).
    fn transmittance(&self, p: [f64; 3], dir: [f64; 3], steps: usize) -> [f64; 3] {
        match Self::optical_length(p, dir, steps) {
            Some(od) => self.extinction(od).map(|e| (-e).exp()),
            None => [0.0; 3],
        }
    }

    /// Single-scattered radiance per channel arriving at the viewer from unit `view`, for a
    /// sun in unit direction `sun` with irradiance 1 above the atmosphere.
    fn scattered(&self, view: [f64; 3], sun: [f64; 3]) -> [f64; 3] {
        let p0 = [0.0, EARTH_RADIUS + VIEWER_HEIGHT, 0.0];
        let len = exit_distance(p0, view, TOP_RADIUS);
        let ds = len / VIEW_STEPS as f64;
        let mut od_view = [0.0; 3];
        let mut sum_r = [0.0; 3];
        let mut sum_m = [0.0; 3];
        for i in 0..VIEW_STEPS {
            let t = (i as f64 + 0.5) * ds;
            let p = add(p0, view, t);
            let d = Self::density(length(p) - EARTH_RADIUS);
            // Optical length from the viewer to the middle of this step.
            let mid: [f64; 3] = std::array::from_fn(|k| od_view[k] + d[k] * ds * 0.5);
            for k in 0..3 {
                od_view[k] += d[k] * ds;
            }
            let Some(od_light) = Self::optical_length(p, sun, LIGHT_STEPS) else {
                continue; // in the planet's shadow
            };
            let tau = self.extinction([
                mid[0] + od_light[0],
                mid[1] + od_light[1],
                mid[2] + od_light[2],
            ]);
            for c in 0..3 {
                let tr = (-tau[c]).exp();
                sum_r[c] += tr * d[0] * ds;
                sum_m[c] += tr * d[1] * ds;
            }
        }
        let mu = dot(view, sun);
        let (pr, pm) = (rayleigh_phase(mu), mie_phase(mu));
        std::array::from_fn(|c| RAYLEIGH[c] * sum_r[c] * pr + self.mie * sum_m[c] * pm)
    }
}

/// Unit vector at `elevation` above the horizon and `azimuth` from the +x axis (radians).
fn direction(elevation: f64, azimuth: f64) -> [f64; 3] {
    [
        elevation.cos() * azimuth.cos(),
        elevation.sin(),
        elevation.cos() * azimuth.sin(),
    ]
}

fn add(p: [f64; 3], d: [f64; 3], t: f64) -> [f64; 3] {
    [p[0] + d[0] * t, p[1] + d[1] * t, p[2] + d[2] * t]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn length(p: [f64; 3]) -> f64 {
    dot(p, p).sqrt()
}

/// Distance from `p` (inside the sphere) along unit `d` to the sphere of `radius`.
fn exit_distance(p: [f64; 3], d: [f64; 3], radius: f64) -> f64 {
    let b = dot(p, d);
    let c = dot(p, p) - radius * radius;
    (-b + (b * b - c).max(0.0).sqrt()).max(0.0)
}

/// Whether the ray from `p` (above the ground) along unit `d` meets the ground.
fn hits_ground(p: [f64; 3], d: [f64; 3]) -> bool {
    let b = dot(p, d);
    if b >= 0.0 {
        return false;
    }
    let c = dot(p, p) - EARTH_RADIUS * EARTH_RADIUS;
    b * b - c >= 0.0
}

fn rayleigh_phase(mu: f64) -> f64 {
    3.0 / (16.0 * std::f64::consts::PI) * (1.0 + mu * mu)
}

/// Cornette–Shanks phase function.
fn mie_phase(mu: f64) -> f64 {
    let g2 = MIE_G * MIE_G;
    3.0 / (8.0 * std::f64::consts::PI) * (1.0 - g2) * (1.0 + mu * mu)
        / ((2.0 + g2) * (1.0 + g2 - 2.0 * MIE_G * mu).powf(1.5))
}

/// Irradiance above the atmosphere that gives [`super::SUN_IRRADIANCE`] on the ground
/// (green) for an overhead sun through a turbidity-3 sky.
fn solar_irradiance() -> f64 {
    let up = [0.0, 1.0, 0.0];
    let p0 = [0.0, EARTH_RADIUS + VIEWER_HEIGHT, 0.0];
    let t = Atmosphere::new(3.0).transmittance(p0, up, SUN_STEPS);
    f64::from(super::SUN_IRRADIANCE) / t[1]
}

/// Sun irradiance (linear RGB) on the ground on a surface facing a sun at `altitude`
/// degrees, for sun intensity 1: the sun's transmittance through the atmosphere. Zero when
/// the sun is below the horizon.
pub fn sun_irradiance(turbidity: f32, altitude: f32) -> Vec3 {
    let p0 = [0.0, EARTH_RADIUS + VIEWER_HEIGHT, 0.0];
    let sun = direction(f64::from(altitude).to_radians(), 0.0);
    let t = Atmosphere::new(turbidity).transmittance(p0, sun, SUN_STEPS);
    let e = solar_irradiance();
    Vec3::new((t[0] * e) as f32, (t[1] * e) as f32, (t[2] * e) as f32)
}

impl NishitaLut {
    /// Bakes the table for `turbidity` (clamped to the Haze range) and a sun at `altitude`
    /// degrees. Takes a few milliseconds (rows in parallel).
    pub fn bake(turbidity: f32, altitude: f32) -> Self {
        let turbidity = turbidity.clamp(super::TURBIDITY_RANGE.0, super::TURBIDITY_RANGE.1);
        let atmosphere = Atmosphere::new(turbidity);
        let sun = direction(f64::from(altitude.clamp(-90.0, 90.0)).to_radians(), 0.0);
        let e = solar_irradiance();
        let mut texels = vec![Vec3::ZERO; LUT_WIDTH * LUT_HEIGHT];
        texels
            .par_chunks_mut(LUT_WIDTH)
            .enumerate()
            .for_each(|(row, out)| {
                let azimuth = row as f64 / (LUT_HEIGHT - 1) as f64 * std::f64::consts::PI;
                for (col, texel) in out.iter_mut().enumerate() {
                    let s = col as f64 / (LUT_WIDTH - 1) as f64;
                    let elevation = s * s * std::f64::consts::FRAC_PI_2;
                    let l = atmosphere.scattered(direction(elevation, azimuth), sun);
                    *texel = Vec3::new((l[0] * e) as f32, (l[1] * e) as f32, (l[2] * e) as f32);
                }
            });
        Self {
            turbidity,
            altitude,
            texels,
        }
    }

    /// Radiance in unit direction `dir` for a sun in unit direction `sun_dir` (the sun
    /// disk isn't included): bilinear between texels, as the shaders sample it. Directions
    /// below the horizon take the horizon's colour at the same azimuth.
    pub fn radiance(&self, dir: Vec3, sun_dir: Vec3) -> Vec3 {
        let (x, y) = lut_coords(dir, sun_dir);
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(LUT_WIDTH - 1), (y0 + 1).min(LUT_HEIGHT - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let t = |c: usize, r: usize| self.texels[r * LUT_WIDTH + c];
        let top = t(x0, y0).lerp(t(x1, y0), fx);
        let bottom = t(x0, y1).lerp(t(x1, y1), fx);
        top.lerp(bottom, fy)
    }
}

/// Texel coordinates (column, row; texel centres at whole numbers) of unit `dir` in the
/// table for a sun in unit direction `sun_dir`. Mirrored by `nishita_uv` in the shaders.
pub fn lut_coords(dir: Vec3, sun_dir: Vec3) -> (f32, f32) {
    let elevation = dir.y.clamp(0.0, 1.0).asin();
    let x = (elevation / std::f32::consts::FRAC_PI_2).sqrt() * (LUT_WIDTH - 1) as f32;
    let flat = Vec3::new(dir.x, 0.0, dir.z);
    let sun_flat = Vec3::new(sun_dir.x, 0.0, sun_dir.z);
    // atan2 of the 2D cross and dot products: precise near 0° and 180°, unlike acos.
    let azimuth = (flat.x * sun_flat.z - flat.z * sun_flat.x)
        .abs()
        .atan2(flat.x * sun_flat.x + flat.z * sun_flat.z);
    let y = azimuth / std::f32::consts::PI * (LUT_HEIGHT - 1) as f32;
    (
        x.clamp(0.0, (LUT_WIDTH - 1) as f32),
        y.clamp(0.0, (LUT_HEIGHT - 1) as f32),
    )
}

/// Keeps the last baked table and bakes a new one only when the turbidity or the sun's
/// altitude changes.
#[derive(Debug, Clone, Default)]
pub struct NishitaCache {
    lut: Option<Arc<NishitaLut>>,
}

impl NishitaCache {
    /// The table for `turbidity` (clamped) and `altitude` degrees, baked if needed.
    pub fn get(&mut self, turbidity: f32, altitude: f32) -> Arc<NishitaLut> {
        let turbidity = turbidity.clamp(super::TURBIDITY_RANGE.0, super::TURBIDITY_RANGE.1);
        match &self.lut {
            Some(lut) if lut.turbidity == turbidity && lut.altitude == altitude => lut.clone(),
            _ => {
                let lut = Arc::new(NishitaLut::bake(turbidity, altitude));
                self.lut = Some(lut.clone());
                lut
            }
        }
    }
}
