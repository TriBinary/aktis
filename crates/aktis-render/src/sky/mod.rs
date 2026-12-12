//! Daylight skies shared by the engines (M12): the analytic Preetham sky, the baked Nishita
//! sky ([`nishita`]) and the sun's colour and brightness through the atmosphere. The CPU
//! computes per-frame constants ([`SkyModel`]); the path tracer's shader evaluates the same
//! sky per direction (`sky_radiance` in `trace.wgsl`). [`SkyModel::radiance`] is the CPU
//! mirror, used by tests and by the preview's sky background.
//!
//! Units (ADR 0008): sun irradiance [`SUN_IRRADIANCE`] for the sun at the zenith through a
//! clear (turbidity 3) atmosphere; sky luminance in cd/m² is converted with the same scale
//! (100 000 lux of sunlight ↔ π). Moved here from `aktis-pt` in M12 so the preview can draw
//! the same sky. At night the moon ([`moon`]) takes over the directional light.

pub(crate) mod background;
pub mod clouds;
pub mod env;
pub mod moon;
pub mod nishita;
mod preetham;

use std::sync::Arc;

use aktis_scene::{GradientStop, Scene, Sky, SkyKind};
use glam::{Mat3, Vec3};

pub use env::{EnvCdf, EnvMap};
pub use nishita::{NishitaCache, NishitaLut};

/// Irradiance of the sun at intensity 1, at the zenith through a clear (turbidity 3)
/// atmosphere, on a surface facing it (green channel). With this value a white diffuse
/// surface facing such a sun reflects radiance 1.
pub const SUN_IRRADIANCE: f32 = std::f32::consts::PI;
/// Turbidity range the models accept (the Haze slider).
pub const TURBIDITY_RANGE: (f32, f32) = (1.7, 10.0);
/// Below this sun altitude (degrees) the Preetham sky and sun are black (night).
pub const NIGHT_ALTITUDE: f32 = -6.0;
/// Radiance units per cd/m²: 100 000 lux of sunlight correspond to irradiance π.
const LUMINANCE_SCALE: f32 = std::f32::consts::PI / 100_000.0;

/// Per-frame sky and sun constants, shared by the CPU mirror and the shader uniform.
#[derive(Debug, Clone, PartialEq)]
pub struct SkyModel {
    /// Which sky.
    pub kind: SkyKind,
    /// Unit vector towards the sun.
    pub sun_dir: Vec3,
    /// Preetham: Perez coefficients A–E, each as (luminance Y, chromaticity x, chromaticity
    /// y).
    pub perez: [Vec3; 5],
    /// Preetham: zenith (Y in radiance units × night fade, x, y), each divided by the Perez
    /// function at the zenith, so `value = zenith × F(θ, γ)`. Sky intensity isn't applied.
    pub zenith: Vec3,
    /// Sky light multiplier ([`aktis_scene::Sky::intensity`]), applied by
    /// [`SkyModel::radiance`] and the shader.
    pub intensity: f32,
    /// Nishita: the baked table for this sun and haze.
    pub nishita: Option<Arc<NishitaLut>>,
    /// Solid, gradient and image skies (M12 tasks 2, 4): the sky as an equirectangular
    /// map in its own frame.
    pub env: Option<Arc<EnvMap>>,
    /// World → [`SkyModel::env`]'s frame (identity but for image skies, see
    /// [`env::map_rotation`]).
    pub rotation: Mat3,
    /// Image skies: the importance-sampling table for [`SkyModel::env`].
    pub cdf: Option<Arc<EnvCdf>>,
    /// Sun irradiance (linear RGB) on a surface facing it, after the atmosphere; 0 below the
    /// horizon.
    pub sun_irradiance: Vec3,
    /// Cosine of the sun disk's angular radius (1 = point light); the moon has the same.
    pub sun_cos_radius: f32,
    /// Unit vector towards the directional light: the sun, or the moon (opposite it) once
    /// the sun is at or below the horizon (M12 task 10).
    pub light_dir: Vec3,
    /// Irradiance of the directional light on a surface facing it: [`SkyModel::sun_irradiance`]
    /// by day, the moon's at night.
    pub light_irradiance: Vec3,
    /// The moon, when it is the light.
    pub moon: Option<MoonView>,
    /// Night-sky glow added to the Preetham and Nishita skies (radiance before the sky
    /// intensity; 0 by day).
    pub night_glow: Vec3,
    /// Star brightness as the camera sees it ([`moon::STAR_RADIANCE`] multiples): the Stars
    /// setting × the twilight fade × the sky's seen multiplier; 0 by day and for the colour
    /// and image skies.
    pub stars: f32,
    /// What the camera sees of the sky, as a multiple of its lighting
    /// ([`aktis_scene::Sky::seen_intensity`], M12 task 6).
    pub sky_seen: f32,
    /// What the camera sees of the sun disk, as a multiple of its lighting: the sun's
    /// `seen_intensity`, or 0 when the disc is hidden.
    pub sun_seen: f32,
}

/// The moon as the camera sees it (M12 task 10).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoonView {
    /// Its phase, 0–7 ([`aktis_scene::Scene::moon_phase`]).
    pub phase: u8,
    /// Radiance of a white texel of its texture: a full moon's light spread over the disc,
    /// × the sun's seen multiplier (0 with the disc hidden). Not faded by twilight.
    pub seen_radiance: Vec3,
}

/// What a sky needs beyond the scene, kept between frames: the last Nishita table and the
/// last solid or gradient map, rebuilt only when their inputs change, and the image sky the
/// app loaded ([`SkyCache::set_image`]) with its sampling table.
#[derive(Debug, Clone, Default)]
pub struct SkyCache {
    nishita: NishitaCache,
    built: Option<(BuiltKey, Arc<EnvMap>)>,
    image: Option<Arc<EnvMap>>,
    cdf: Option<Arc<EnvCdf>>,
}

/// What a built map shows.
#[derive(Debug, Clone, PartialEq)]
enum BuiltKey {
    Solid(Vec3),
    Gradient(Vec<GradientStop>),
}

impl SkyCache {
    /// Sets the image sky's map (loaded from `sky.map`; `None` until one loads, when an
    /// image sky shows the Preetham sky instead). Its sampling table is built here.
    pub fn set_image(&mut self, map: Option<Arc<EnvMap>>) {
        if self.image.as_ref().map(|m| m.id) == map.as_ref().map(|m| m.id) {
            return;
        }
        self.cdf = map.as_deref().and_then(EnvCdf::build).map(Arc::new);
        self.image = map;
    }

    /// The image sky's map, if one is set.
    pub fn image(&self) -> Option<&Arc<EnvMap>> {
        self.image.as_ref()
    }

    /// The map for a solid or gradient sky (`None` for the other models).
    fn map_for(&mut self, sky: &Sky) -> Option<Arc<EnvMap>> {
        let key = match sky.model {
            SkyKind::Solid => BuiltKey::Solid(sky.color),
            SkyKind::Gradient => BuiltKey::Gradient(sky.gradient_stops()),
            _ => return None,
        };
        if let Some((k, map)) = &self.built
            && *k == key
        {
            return Some(map.clone());
        }
        let map = Arc::new(match &key {
            BuiltKey::Solid(c) => EnvMap::solid(*c),
            BuiltKey::Gradient(stops) => EnvMap::gradient(stops),
        });
        self.built = Some((key, map.clone()));
        Some(map)
    }
}

impl SkyModel {
    /// Constants for `scene`'s sun and sky; a Nishita table or sky map is built each call
    /// (see [`SkyModel::with_cache`]).
    pub fn new(scene: &Scene) -> Self {
        Self::with_cache(scene, &mut SkyCache::default())
    }

    /// Like [`SkyModel::new`], reusing `cache`'s Nishita table and sky map while their
    /// inputs stay the same.
    pub fn with_cache(scene: &Scene, cache: &mut SkyCache) -> Self {
        let turbidity = scene
            .sky
            .turbidity
            .clamp(TURBIDITY_RANGE.0, TURBIDITY_RANGE.1);
        let sun_dir = scene.sun.direction();
        let altitude = scene.sun.position().1;
        // The Preetham model is defined for a sun above the horizon; below it, keep the
        // horizon's colours and fade to black by NIGHT_ALTITUDE.
        let theta_s = (90.0 - altitude.max(0.0)).min(89.9).to_radians();
        let fade = if altitude >= 0.0 {
            1.0
        } else {
            ((altitude - NIGHT_ALTITUDE) / -NIGHT_ALTITUDE)
                .clamp(0.0, 1.0)
                .powi(2)
        };
        let perez = preetham::perez_coefficients(turbidity);
        let z = preetham::zenith_values(turbidity, theta_s);
        let at_zenith = preetham::perez_f(&perez, 1.0, theta_s);
        let zenith = Vec3::new(z.x * 1000.0 * LUMINANCE_SCALE * fade, z.y, z.z) / at_zenith;

        let sun_intensity = scene.sun.intensity.max(0.0);
        // An image sky without its image yet shows the Preetham sky.
        let kind = match scene.sky.model {
            k if k.is_image() && cache.image.is_none() => SkyKind::Preetham,
            k => k,
        };
        let (env, rotation, cdf) = if kind.is_image() {
            (
                cache.image.clone(),
                env::map_rotation(&scene.sky.map),
                cache.cdf.clone(),
            )
        } else {
            (cache.map_for(&scene.sky), Mat3::IDENTITY, None)
        };
        let (nishita, sun_irradiance) = match kind {
            // The colour and image skies keep the Preetham sun (its colour through the
            // haze).
            SkyKind::Preetham
            | SkyKind::Solid
            | SkyKind::Gradient
            | SkyKind::Hdri
            | SkyKind::Skybox => {
                let sun = if altitude > 0.0 {
                    preetham::sun_transmittance(theta_s, turbidity)
                        / preetham::sun_transmittance(0.0, 3.0).y
                        * SUN_IRRADIANCE
                        * sun_intensity
                } else {
                    Vec3::ZERO
                };
                (None, sun)
            }
            SkyKind::Nishita => (
                Some(cache.nishita.get(turbidity, altitude)),
                nishita::sun_irradiance(turbidity, altitude) * sun_intensity,
            ),
        };
        let radius = (scene.sun.angular_diameter.max(0.0) * 0.5).min(45.0);
        let sun_cos_radius = radius.to_radians().cos();
        let sun_seen = if scene.sun.draw_disc {
            scene.sun.seen_intensity.max(0.0)
        } else {
            0.0
        };
        // At night the moon, opposite the sun, takes the light (M12 task 10).
        let moon_setting = scene.night.moon.max(0.0);
        let (light_dir, light_irradiance, moon) = if altitude > moon::MOON_START {
            (sun_dir, sun_irradiance, None)
        } else {
            let phase = scene.moon_phase();
            let full = SUN_IRRADIANCE * sun_intensity * moon::MOON_RATIO * moon_setting;
            let light = full
                * moon::illuminated_fraction(phase)
                * moon::fade(altitude, moon::MOON_START, moon::MOON_FULL);
            let solid_angle = 2.0 * std::f32::consts::PI * (1.0 - sun_cos_radius);
            let seen = if solid_angle > 0.0 {
                full / solid_angle * sun_seen
            } else {
                0.0
            };
            let view = MoonView {
                phase,
                seen_radiance: Vec3::splat(seen),
            };
            (-sun_dir, Vec3::splat(light), Some(view))
        };
        let (night_glow, stars) = if kind.is_atmosphere() {
            (
                moon::NIGHT_GLOW
                    * moon_setting
                    * moon::fade(altitude, moon::MOON_START, moon::MOON_FULL),
                scene.night.stars.max(0.0)
                    * moon::fade(altitude, moon::STARS_START, moon::STARS_FULL)
                    * scene.sky.seen_intensity.max(0.0),
            )
        } else {
            (Vec3::ZERO, 0.0)
        };
        Self {
            kind,
            sun_dir,
            perez,
            zenith,
            intensity: scene.sky.intensity.max(0.0),
            nishita,
            env,
            rotation,
            cdf,
            sun_irradiance,
            sun_cos_radius,
            light_dir,
            light_irradiance,
            moon,
            night_glow,
            stars,
            sky_seen: scene.sky.seen_intensity.max(0.0),
            sun_seen,
        }
    }

    /// The sky as the camera sees it directly: [`SkyModel::radiance`] × the seen
    /// multiplier. Light that reaches surfaces uses [`SkyModel::radiance`].
    pub fn seen_radiance(&self, dir: Vec3) -> Vec3 {
        self.radiance(dir) * self.sky_seen
    }

    /// The sun disk as the camera sees it: [`SkyModel::sun_disk_radiance`] × the seen
    /// multiplier (0 with the disc hidden).
    pub fn seen_sun_disk_radiance(&self) -> Vec3 {
        self.sun_disk_radiance() * self.sun_seen
    }

    /// Sky radiance (linear RGB) seen in unit direction `dir`, × the sky intensity; the sun
    /// disk, moon and stars aren't included (the night glow is). Directions below the horizon
    /// get the horizon's colour in the same compass direction.
    pub fn radiance(&self, dir: Vec3) -> Vec3 {
        let base = match (&self.nishita, &self.env) {
            (Some(lut), _) => lut.radiance(dir, self.sun_dir) + self.night_glow,
            (None, Some(map)) => map.sample(self.rotation * dir),
            (None, None) => {
                let dir = preetham::above_horizon(dir);
                let gamma = dir.dot(self.sun_dir).clamp(-1.0, 1.0).acos();
                let xyy = self.zenith * preetham::perez_f(&self.perez, dir.y, gamma);
                xyy_to_linear_srgb(xyy) + self.night_glow
            }
        };
        base * self.intensity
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

    /// Radiance of the directional light's disk ([`SkyModel::light_irradiance`] spread over
    /// it): the sun's by day, a uniform moon's at night. Zero for a point light.
    pub fn light_disk_radiance(&self) -> Vec3 {
        let solid_angle = 2.0 * std::f32::consts::PI * (1.0 - self.sun_cos_radius);
        if solid_angle <= 0.0 {
            Vec3::ZERO
        } else {
            self.light_irradiance / solid_angle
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

/// Unit direction of texture coordinates `(u, v)` (0–1) in a world equirectangular map: the
/// centre column looks north (−z), `u` grows towards the east (turning right, as seen from
/// inside), `v` = 0 is straight up and 1 straight down.
pub fn equirect_dir(u: f32, v: f32) -> Vec3 {
    let phi = (u - 0.5) * std::f32::consts::TAU;
    let theta = v * std::f32::consts::PI;
    Vec3::new(
        theta.sin() * phi.sin(),
        theta.cos(),
        -theta.sin() * phi.cos(),
    )
}

/// Texture coordinates of unit `dir` in a world equirectangular map (inverse of
/// [`equirect_dir`]); `u` in 0–1.
pub fn equirect_uv(dir: Vec3) -> (f32, f32) {
    let u = 0.5 + dir.x.atan2(-dir.z) / std::f32::consts::TAU;
    let v = dir.y.clamp(-1.0, 1.0).acos() / std::f32::consts::PI;
    (u.rem_euclid(1.0), v)
}

/// `model`'s sky (sun disk not included) as a world equirectangular map of `size` texels,
/// rows top to bottom, sampled at texel centres.
pub fn bake_equirect(model: &SkyModel, size: (u32, u32)) -> Vec<Vec3> {
    let (w, h) = size;
    (0..h)
        .flat_map(|y| {
            (0..w).map(move |x| {
                equirect_dir((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32)
            })
        })
        .map(|d| model.radiance(d))
        .collect()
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

/// IEEE 754 half-precision bits of `x` (round to nearest even; values beyond the half range
/// become ±65504, NaN becomes 0). For `Rgba16Float` sky textures.
pub fn f16_bits(x: f32) -> u16 {
    if x.is_nan() {
        return 0;
    }
    let x = x.clamp(-65504.0, 65504.0);
    let bits = x.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let mant = bits & 0x7f_ffff;
    let e = exp - 127 + 15;
    if exp == 0 || e < -10 {
        return sign; // zero or too small even for a subnormal half
    }
    if e <= 0 {
        // Subnormal half: shift the mantissa (with its implicit bit) into place.
        let m = mant | 0x80_0000;
        let shift = (14 - e) as u32;
        let half = m >> shift;
        let rest = m & ((1 << shift) - 1);
        let halfway = 1 << (shift - 1);
        let round = rest > halfway || (rest == halfway && half & 1 == 1);
        return sign | (half + u32::from(round)) as u16;
    }
    let half = ((e as u32) << 10) | (mant >> 13);
    let rest = mant & 0x1fff;
    let round = rest > 0x1000 || (rest == 0x1000 && half & 1 == 1);
    sign | (half + u32::from(round)) as u16
}

#[cfg(test)]
mod tests;

/// Format of the sky textures (the Nishita table, and from M12 task 2 the sky maps):
/// half floats, filterable on every backend.
pub const SKY_TEXTURE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// Uploads `texels` (linear RGB, rows top to bottom, `size.0 × size.1`) as a
/// [`SKY_TEXTURE_FORMAT`] texture with alpha 1.
pub fn upload_rgb(
    gpu: &crate::GpuContext,
    label: &str,
    size: (u32, u32),
    texels: &[Vec3],
) -> (wgpu::Texture, wgpu::TextureView) {
    use wgpu::util::DeviceExt;
    debug_assert_eq!(texels.len(), (size.0 * size.1) as usize);
    let one = f16_bits(1.0);
    let data: Vec<u16> = texels
        .iter()
        .flat_map(|c| [f16_bits(c.x), f16_bits(c.y), f16_bits(c.z), one])
        .collect();
    let texture = gpu.device.create_texture_with_data(
        &gpu.queue,
        &wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SKY_TEXTURE_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        bytemuck::cast_slice(&data),
    );
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

/// A linear-filtering sampler for the sky textures: repeating across (round the horizon of
/// a sky map; the Nishita table's lookups stay inside its edge texels), clamped top and
/// bottom.
pub fn sampler(device: &wgpu::Device) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("aktis sky sampler"),
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    })
}
