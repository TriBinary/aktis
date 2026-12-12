//! Keyframe timeline: per-property tracks evaluated into a plain [`Scene`] (ADR 0018).
//!
//! Each animatable scene field is its own [`Track`] of [`Key`]s. [`Timeline::scene_at`]
//! applies every enabled track to a base scene at a time in seconds; engines only ever see
//! the resulting `Scene`. The maths (interpolation modes, angle unwrapping, the camera's
//! centripetal Catmull-Rom path with arc-length timing, Look at) is described in
//! `docs/subsystems/animation.md`.

use std::ops::Range;

use glam::Vec3;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::Scene;
use crate::prop::{PropField, PropName};

mod lists;

pub use lists::{LayerField, MaterialField, MaterialName, StopField};

/// Frame rates a timeline can use.
pub const FPS_CHOICES: [u32; 4] = [24, 25, 30, 60];
/// Frame rate of a new timeline.
pub const DEFAULT_FPS: u32 = 30;
/// Length of a new timeline in seconds.
pub const DEFAULT_DURATION: f64 = 10.0;
/// A Look at target closer to the camera than this (blocks) gives no direction.
pub const LOOK_AT_MIN_DISTANCE: f32 = 0.01;
/// Arc-length samples per camera-path segment.
const ARC_SAMPLES: usize = 64;

/// An animatable scene value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Property {
    /// `camera.position` (vec3, spatial path).
    CameraPosition,
    /// `camera.yaw` (degrees, wraps).
    CameraYaw,
    /// `camera.pitch` (degrees).
    CameraPitch,
    /// `camera.roll` (degrees, wraps).
    CameraRoll,
    /// `camera.fov_y` (degrees).
    CameraFovY,
    /// `camera.exposure` (EV).
    CameraExposure,
    /// `camera.aperture` (lens radius in blocks).
    CameraAperture,
    /// `camera.focus_distance` (blocks).
    CameraFocusDistance,
    /// `camera.shift_x` (image heights).
    CameraShiftX,
    /// `camera.shift_y` (image heights).
    CameraShiftY,
    /// `camera.ortho_height` (blocks).
    CameraOrthoHeight,
    /// `camera.eye_separation` (blocks).
    CameraEyeSeparation,
    /// `camera.look_at` (vec3): not a scene field; when keyed it sets yaw and pitch.
    CameraLookAt,
    /// `sun.azimuth` (degrees, wraps).
    SunAzimuth,
    /// `sun.altitude` (degrees).
    SunAltitude,
    /// `sun.time` (M12): hours of the day for a sun from time.
    SunTime,
    /// `sun.intensity`.
    SunIntensity,
    /// `sun.angular_diameter` (degrees).
    SunAngularDiameter,
    /// `sun.seen_intensity` (how bright the disk looks).
    SunSeenIntensity,
    /// `sky.intensity`.
    SkyIntensity,
    /// `sky.seen_intensity` (how bright the sky looks).
    SkySeenIntensity,
    /// `sky.map.yaw` (M12): the image sky turned clockwise, degrees.
    SkyMapYaw,
    /// `sky.map.pitch` (M20): the image sky's centre tilted up, degrees.
    SkyMapPitch,
    /// `sky.map.roll` (M20): the image sky rolled about its centre, degrees (wraps).
    SkyMapRoll,
    /// `sky.color` (M20, vec3, linear RGB): the solid sky's colour.
    SkyColor,
    /// `sky.turbidity`.
    SkyTurbidity,
    /// `clouds.height` (M12): world y of the cloud boxes.
    CloudHeight,
    /// `clouds.offset_x` (M12): drifts the clouds east.
    CloudOffsetX,
    /// `clouds.offset_z` (M12): drifts the clouds south.
    CloudOffsetZ,
    /// `weather.rain` (M19 task 5c): how hard it rains, 0–1.
    WeatherRain,
    /// `night.moon` (M20): moonlight multiplier.
    NightMoon,
    /// `night.stars` (M20): star brightness multiplier.
    NightStars,
    /// `fog.density`.
    FogDensity,
    /// `fog.height_falloff`.
    FogHeightFalloff,
    /// `fog.base_height`.
    FogBaseHeight,
    /// `fog.color` (vec3, linear RGB).
    FogColor,
    /// `fog.anisotropy`.
    FogAnisotropy,
    /// `water.wave_height` (M13): blocks.
    WaterWaveHeight,
    /// `water.wave_frequency` (M13): waves per block.
    WaterWaveFrequency,
    /// `water.color` (M13, vec3, linear RGB): the custom water colour.
    WaterColor,
    /// `water.clarity` (M13): absorption distance in blocks.
    WaterClarity,
    /// `water.murk` (M13): scattering per block.
    WaterMurk,
    /// `water.plane.height` (M13): world y of the water plane's top block.
    WaterPlaneHeight,
    /// `block_light.strength` (M14 task 5): multiplier on every block's glow.
    BlockLightStrength,
    /// `clip.min` (M18 task 3, vec3): one corner of the cutaway box.
    ClipMin,
    /// `clip.max` (M18 task 3, vec3): the opposite corner.
    ClipMax,
    /// `post.light_groups.sun.strength` (M15 task 4): Sun light group strength.
    PostSunStrength,
    /// `post.light_groups.sun.color` (M15 task 4, vec3, linear RGB): Sun light group colour.
    PostSunColor,
    /// `post.light_groups.sky.strength` (M15 task 4): Sky light group strength.
    PostSkyStrength,
    /// `post.light_groups.sky.color` (M15 task 4, vec3, linear RGB): Sky light group colour.
    PostSkyColor,
    /// `post.light_groups.block.strength` (M15 task 4): Block light group strength.
    PostBlockStrength,
    /// `post.light_groups.block.color` (M15 task 4, vec3, linear RGB): Block light group colour.
    PostBlockColor,
    /// `engine.spp` (M20): samples per pixel of the path tracer, rounded to a whole number
    /// of at least 1 where used. Not a scene field: [`Timeline::spp_at`] reads it.
    EngineSpp,
    /// `fog.layers.<i>.<field>` (M20): a fog layer's height, thickness or density. Not in
    /// [`Property::ALL`]; see [`Property::every`].
    FogLayer(u8, LayerField),
    /// `sky.gradient.<i>.<field>` (M20): a gradient stop's elevation or colour (vec3). Not
    /// in [`Property::ALL`].
    GradientStop(u8, StopField),
    /// `materials.<target>.<field>` (M20): a value of the last material override with that
    /// target (the one that wins); only fields the entry sets. Not in [`Property::ALL`].
    Material(MaterialName, MaterialField),
    /// `props.<name>.<field>` (M17 task 4): a prop's position (vec3), yaw (degrees, wraps)
    /// or part angles (vec3 of degrees). Not in [`Property::ALL`]; see [`Property::every`].
    Prop(PropName, PropField),
}

/// Whether a property holds a number or a vector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind {
    /// A single number.
    Scalar,
    /// Three numbers.
    Vec3,
}

impl Property {
    /// Every fixed property, in UI order (Camera, Sun, Sky, Clouds, Weather, Night, Fog,
    /// Water, Block light, Clip, Light groups, Render).
    pub const ALL: [Property; 53] = [
        Property::CameraPosition,
        Property::CameraYaw,
        Property::CameraPitch,
        Property::CameraRoll,
        Property::CameraFovY,
        Property::CameraExposure,
        Property::CameraAperture,
        Property::CameraFocusDistance,
        Property::CameraShiftX,
        Property::CameraShiftY,
        Property::CameraOrthoHeight,
        Property::CameraEyeSeparation,
        Property::CameraLookAt,
        Property::SunAzimuth,
        Property::SunAltitude,
        Property::SunTime,
        Property::SunIntensity,
        Property::SunAngularDiameter,
        Property::SunSeenIntensity,
        Property::SkyIntensity,
        Property::SkySeenIntensity,
        Property::SkyMapYaw,
        Property::SkyMapPitch,
        Property::SkyMapRoll,
        Property::SkyColor,
        Property::SkyTurbidity,
        Property::CloudHeight,
        Property::CloudOffsetX,
        Property::CloudOffsetZ,
        Property::WeatherRain,
        Property::NightMoon,
        Property::NightStars,
        Property::FogDensity,
        Property::FogHeightFalloff,
        Property::FogBaseHeight,
        Property::FogColor,
        Property::FogAnisotropy,
        Property::WaterWaveHeight,
        Property::WaterWaveFrequency,
        Property::WaterColor,
        Property::WaterClarity,
        Property::WaterMurk,
        Property::WaterPlaneHeight,
        Property::BlockLightStrength,
        Property::ClipMin,
        Property::ClipMax,
        Property::PostSunStrength,
        Property::PostSunColor,
        Property::PostSkyStrength,
        Property::PostSkyColor,
        Property::PostBlockStrength,
        Property::PostBlockColor,
        Property::EngineSpp,
    ];

    /// [`Property::ALL`] plus the fields of `scene`'s lists (fog layers, gradient stops,
    /// set material values) and props.
    pub fn every(scene: &Scene) -> Vec<Property> {
        let mut out = Self::ALL.to_vec();
        out.extend(lists::properties_of(scene));
        out.extend(Self::props_of(scene));
        out
    }

    /// The fields of `scene`'s fog layers, gradient stops and material overrides (M20).
    pub fn lists_of(scene: &Scene) -> Vec<Property> {
        lists::properties_of(scene)
    }

    /// The fields of `scene`'s props, prop by prop.
    pub fn props_of(scene: &Scene) -> impl Iterator<Item = Property> + '_ {
        scene.props.iter().flat_map(|p| {
            let n = PropName::new(&p.name);
            p.kind.fields().iter().map(move |f| Property::Prop(n, *f))
        })
    }

    /// The property path used in files, e.g. `"camera.position"`.
    pub fn path(self) -> &'static str {
        match self {
            Property::Prop(n, f) => n.path(f),
            Property::FogLayer(i, f) => lists::layer_path(i, f),
            Property::GradientStop(i, f) => lists::stop_path(i, f),
            Property::Material(n, f) => n.path(f),
            Property::CameraPosition => "camera.position",
            Property::CameraYaw => "camera.yaw",
            Property::CameraPitch => "camera.pitch",
            Property::CameraRoll => "camera.roll",
            Property::CameraFovY => "camera.fov_y",
            Property::CameraExposure => "camera.exposure",
            Property::CameraAperture => "camera.aperture",
            Property::CameraFocusDistance => "camera.focus_distance",
            Property::CameraShiftX => "camera.shift_x",
            Property::CameraShiftY => "camera.shift_y",
            Property::CameraOrthoHeight => "camera.ortho_height",
            Property::CameraEyeSeparation => "camera.eye_separation",
            Property::CameraLookAt => "camera.look_at",
            Property::SunAzimuth => "sun.azimuth",
            Property::SunAltitude => "sun.altitude",
            Property::SunTime => "sun.time",
            Property::SunIntensity => "sun.intensity",
            Property::SunAngularDiameter => "sun.angular_diameter",
            Property::SunSeenIntensity => "sun.seen_intensity",
            Property::SkyIntensity => "sky.intensity",
            Property::SkySeenIntensity => "sky.seen_intensity",
            Property::SkyMapYaw => "sky.map.yaw",
            Property::SkyMapPitch => "sky.map.pitch",
            Property::SkyMapRoll => "sky.map.roll",
            Property::SkyColor => "sky.color",
            Property::SkyTurbidity => "sky.turbidity",
            Property::CloudHeight => "clouds.height",
            Property::CloudOffsetX => "clouds.offset_x",
            Property::CloudOffsetZ => "clouds.offset_z",
            Property::WeatherRain => "weather.rain",
            Property::NightMoon => "night.moon",
            Property::NightStars => "night.stars",
            Property::FogDensity => "fog.density",
            Property::FogHeightFalloff => "fog.height_falloff",
            Property::FogBaseHeight => "fog.base_height",
            Property::FogColor => "fog.color",
            Property::FogAnisotropy => "fog.anisotropy",
            Property::WaterWaveHeight => "water.wave_height",
            Property::WaterWaveFrequency => "water.wave_frequency",
            Property::WaterColor => "water.color",
            Property::WaterClarity => "water.clarity",
            Property::WaterMurk => "water.murk",
            Property::WaterPlaneHeight => "water.plane.height",
            Property::BlockLightStrength => "block_light.strength",
            Property::ClipMin => "clip.min",
            Property::ClipMax => "clip.max",
            Property::PostSunStrength => "post.light_groups.sun.strength",
            Property::PostSunColor => "post.light_groups.sun.color",
            Property::PostSkyStrength => "post.light_groups.sky.strength",
            Property::PostSkyColor => "post.light_groups.sky.color",
            Property::PostBlockStrength => "post.light_groups.block.strength",
            Property::PostBlockColor => "post.light_groups.block.color",
            Property::EngineSpp => "engine.spp",
        }
    }

    /// The property with this path, if any.
    pub fn from_path(path: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|p| p.path() == path)
            .or_else(|| crate::prop::parse_path(path).map(|(n, f)| Property::Prop(n, f)))
            .or_else(|| lists::parse_layer(path).map(|(i, f)| Property::FogLayer(i, f)))
            .or_else(|| lists::parse_stop(path).map(|(i, f)| Property::GradientStop(i, f)))
            .or_else(|| lists::parse_material(path).map(|(n, f)| Property::Material(n, f)))
    }

    /// Whether keys hold a number or a vector.
    pub fn kind(self) -> ValueKind {
        match self {
            Property::CameraPosition
            | Property::CameraLookAt
            | Property::FogColor
            | Property::WaterColor
            | Property::ClipMin
            | Property::ClipMax
            | Property::PostSunColor
            | Property::PostSkyColor
            | Property::PostBlockColor
            | Property::SkyColor
            | Property::GradientStop(_, StopField::Color) => ValueKind::Vec3,
            Property::Prop(_, f) if !f.is_scalar() => ValueKind::Vec3,
            _ => ValueKind::Scalar,
        }
    }

    /// Angles that take the shorter way round between keys.
    pub fn wraps(self) -> bool {
        matches!(
            self,
            Property::CameraYaw
                | Property::CameraRoll
                | Property::SunAzimuth
                | Property::SkyMapYaw
                | Property::SkyMapRoll
                | Property::Prop(_, PropField::Yaw)
        )
    }

    /// Whether the property is a scene field (`camera.look_at` and `engine.spp` aren't).
    pub fn in_scene(self) -> bool {
        !matches!(self, Property::CameraLookAt | Property::EngineSpp)
    }

    /// The property's value in `scene`; `None` for `camera.look_at` and `engine.spp`, which
    /// have no scene field, and for list entries or material values the scene lacks.
    pub fn get(self, scene: &Scene) -> Option<Value> {
        let s = Value::Scalar;
        Some(match self {
            Property::FogLayer(i, f) => return lists::get_layer(scene, i, f),
            Property::GradientStop(i, f) => return lists::get_stop(scene, i, f),
            Property::Material(n, f) => return lists::get_material(scene, n, f),
            Property::EngineSpp => return None,
            Property::Prop(n, f) => {
                let p = scene.props.iter().find(|p| p.name == n.as_str())?;
                match f.get(p) {
                    Ok(x) => s(x),
                    Err(v) => Value::Vec3(v),
                }
            }
            Property::CameraPosition => Value::Vec3(scene.camera.position),
            Property::CameraYaw => s(scene.camera.yaw),
            Property::CameraPitch => s(scene.camera.pitch),
            Property::CameraRoll => s(scene.camera.roll),
            Property::CameraFovY => s(scene.camera.fov_y),
            Property::CameraExposure => s(scene.camera.exposure),
            Property::CameraAperture => s(scene.camera.aperture),
            Property::CameraFocusDistance => s(scene.camera.focus_distance),
            Property::CameraShiftX => s(scene.camera.shift_x),
            Property::CameraShiftY => s(scene.camera.shift_y),
            Property::CameraOrthoHeight => s(scene.camera.ortho_height),
            Property::CameraEyeSeparation => s(scene.camera.eye_separation),
            Property::CameraLookAt => return None,
            Property::SunAzimuth => s(scene.sun.azimuth),
            Property::SunAltitude => s(scene.sun.altitude),
            Property::SunTime => s(scene.sun.time),
            Property::SunIntensity => s(scene.sun.intensity),
            Property::SunAngularDiameter => s(scene.sun.angular_diameter),
            Property::SunSeenIntensity => s(scene.sun.seen_intensity),
            Property::SkyIntensity => s(scene.sky.intensity),
            Property::SkySeenIntensity => s(scene.sky.seen_intensity),
            Property::SkyMapYaw => s(scene.sky.map.yaw),
            Property::SkyMapPitch => s(scene.sky.map.pitch),
            Property::SkyMapRoll => s(scene.sky.map.roll),
            Property::SkyColor => Value::Vec3(scene.sky.color),
            Property::SkyTurbidity => s(scene.sky.turbidity),
            Property::CloudHeight => s(scene.clouds.height),
            Property::CloudOffsetX => s(scene.clouds.offset_x),
            Property::CloudOffsetZ => s(scene.clouds.offset_z),
            Property::WeatherRain => s(scene.weather.rain),
            Property::NightMoon => s(scene.night.moon),
            Property::NightStars => s(scene.night.stars),
            Property::FogDensity => s(scene.fog.density),
            Property::FogHeightFalloff => s(scene.fog.height_falloff),
            Property::FogBaseHeight => s(scene.fog.base_height),
            Property::FogColor => Value::Vec3(scene.fog.color),
            Property::FogAnisotropy => s(scene.fog.anisotropy),
            Property::WaterWaveHeight => s(scene.water.wave_height),
            Property::WaterWaveFrequency => s(scene.water.wave_frequency),
            Property::WaterColor => Value::Vec3(scene.water.color),
            Property::WaterClarity => s(scene.water.clarity),
            Property::WaterMurk => s(scene.water.murk),
            Property::WaterPlaneHeight => s(scene.water.plane.height),
            Property::BlockLightStrength => s(scene.block_light.strength),
            Property::ClipMin => Value::Vec3(scene.clip.min),
            Property::ClipMax => Value::Vec3(scene.clip.max),
            Property::PostSunStrength => s(scene.post.light_groups.sun.strength),
            Property::PostSunColor => Value::Vec3(scene.post.light_groups.sun.color),
            Property::PostSkyStrength => s(scene.post.light_groups.sky.strength),
            Property::PostSkyColor => Value::Vec3(scene.post.light_groups.sky.color),
            Property::PostBlockStrength => s(scene.post.light_groups.block.strength),
            Property::PostBlockColor => Value::Vec3(scene.post.light_groups.block.color),
        })
    }

    /// Writes `value` into `scene`. Ignores values of the wrong kind, `camera.look_at`,
    /// `engine.spp` and list entries the scene lacks.
    pub fn set(self, scene: &mut Scene, value: Value) {
        let field: &mut f32 = match (self, value) {
            (Property::FogLayer(i, f), value) => return lists::set_layer(scene, i, f, value),
            (Property::GradientStop(i, f), value) => return lists::set_stop(scene, i, f, value),
            (Property::Material(n, f), value) => return lists::set_material(scene, n, f, value),
            (Property::SkyColor, Value::Vec3(v)) => {
                scene.sky.color = v;
                return;
            }
            (Property::Prop(n, f), value) => {
                let Some(p) = scene.props.iter_mut().find(|p| p.name == n.as_str()) else {
                    return;
                };
                match (f.vec3_mut(p), value) {
                    (Some(field), Value::Vec3(v)) => *field = v,
                    (None, Value::Scalar(x)) => p.yaw = x,
                    _ => {}
                }
                return;
            }
            (Property::CameraPosition, Value::Vec3(v)) => {
                scene.camera.position = v;
                return;
            }
            (Property::FogColor, Value::Vec3(v)) => {
                scene.fog.color = v;
                return;
            }
            (Property::WaterColor, Value::Vec3(v)) => {
                scene.water.color = v;
                return;
            }
            (Property::ClipMin, Value::Vec3(v)) => {
                scene.clip.min = v;
                return;
            }
            (Property::ClipMax, Value::Vec3(v)) => {
                scene.clip.max = v;
                return;
            }
            (Property::PostSunColor, Value::Vec3(v)) => {
                scene.post.light_groups.sun.color = v;
                return;
            }
            (Property::PostSkyColor, Value::Vec3(v)) => {
                scene.post.light_groups.sky.color = v;
                return;
            }
            (Property::PostBlockColor, Value::Vec3(v)) => {
                scene.post.light_groups.block.color = v;
                return;
            }
            (_, Value::Vec3(_)) | (Property::CameraLookAt | Property::EngineSpp, _) => return,
            (Property::CameraYaw, _) => &mut scene.camera.yaw,
            (Property::CameraPitch, _) => &mut scene.camera.pitch,
            (Property::CameraRoll, _) => &mut scene.camera.roll,
            (Property::CameraFovY, _) => &mut scene.camera.fov_y,
            (Property::CameraExposure, _) => &mut scene.camera.exposure,
            (Property::CameraAperture, _) => &mut scene.camera.aperture,
            (Property::CameraFocusDistance, _) => &mut scene.camera.focus_distance,
            (Property::CameraShiftX, _) => &mut scene.camera.shift_x,
            (Property::CameraShiftY, _) => &mut scene.camera.shift_y,
            (Property::CameraOrthoHeight, _) => &mut scene.camera.ortho_height,
            (Property::CameraEyeSeparation, _) => &mut scene.camera.eye_separation,
            (Property::SunAzimuth, _) => &mut scene.sun.azimuth,
            (Property::SunAltitude, _) => &mut scene.sun.altitude,
            (Property::SunTime, _) => &mut scene.sun.time,
            (Property::SunIntensity, _) => &mut scene.sun.intensity,
            (Property::SunAngularDiameter, _) => &mut scene.sun.angular_diameter,
            (Property::SunSeenIntensity, _) => &mut scene.sun.seen_intensity,
            (Property::SkyIntensity, _) => &mut scene.sky.intensity,
            (Property::SkySeenIntensity, _) => &mut scene.sky.seen_intensity,
            (Property::SkyMapYaw, _) => &mut scene.sky.map.yaw,
            (Property::SkyMapPitch, _) => &mut scene.sky.map.pitch,
            (Property::SkyMapRoll, _) => &mut scene.sky.map.roll,
            (Property::NightMoon, _) => &mut scene.night.moon,
            (Property::NightStars, _) => &mut scene.night.stars,
            (Property::SkyTurbidity, _) => &mut scene.sky.turbidity,
            (Property::CloudHeight, _) => &mut scene.clouds.height,
            (Property::CloudOffsetX, _) => &mut scene.clouds.offset_x,
            (Property::CloudOffsetZ, _) => &mut scene.clouds.offset_z,
            (Property::WeatherRain, _) => &mut scene.weather.rain,
            (Property::FogDensity, _) => &mut scene.fog.density,
            (Property::FogHeightFalloff, _) => &mut scene.fog.height_falloff,
            (Property::FogBaseHeight, _) => &mut scene.fog.base_height,
            (Property::FogAnisotropy, _) => &mut scene.fog.anisotropy,
            (Property::WaterWaveHeight, _) => &mut scene.water.wave_height,
            (Property::WaterWaveFrequency, _) => &mut scene.water.wave_frequency,
            (Property::WaterClarity, _) => &mut scene.water.clarity,
            (Property::WaterMurk, _) => &mut scene.water.murk,
            (Property::WaterPlaneHeight, _) => &mut scene.water.plane.height,
            (Property::BlockLightStrength, _) => &mut scene.block_light.strength,
            (Property::PostSunStrength, _) => &mut scene.post.light_groups.sun.strength,
            (Property::PostSkyStrength, _) => &mut scene.post.light_groups.sky.strength,
            (Property::PostBlockStrength, _) => &mut scene.post.light_groups.block.strength,
            (
                Property::CameraPosition
                | Property::FogColor
                | Property::WaterColor
                | Property::ClipMin
                | Property::ClipMax
                | Property::PostSunColor
                | Property::PostSkyColor
                | Property::PostBlockColor
                | Property::SkyColor,
                Value::Scalar(_),
            ) => return,
        };
        if let Value::Scalar(x) = value {
            *field = x;
        }
    }
}

impl Serialize for Property {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.path())
    }
}

impl<'de> Deserialize<'de> for Property {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let path = String::deserialize(deserializer)?;
        Property::from_path(&path)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown property `{path}`")))
    }
}

/// A key's value: a number, or `[x, y, z]`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    /// A single number.
    Scalar(f32),
    /// Three numbers.
    Vec3(Vec3),
}

impl Value {
    /// Whether this is a number or a vector.
    pub fn kind(self) -> ValueKind {
        match self {
            Value::Scalar(_) => ValueKind::Scalar,
            Value::Vec3(_) => ValueKind::Vec3,
        }
    }

    fn is_finite(self) -> bool {
        match self {
            Value::Scalar(x) => x.is_finite(),
            Value::Vec3(v) => v.is_finite(),
        }
    }
}

/// How the segment from a key to the next one is interpolated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Interp {
    /// Hold this key's value until the next key.
    Step,
    /// Straight line (for the camera path: a straight segment at steady speed).
    Linear,
    /// Cubic Hermite with automatic, non-overshooting tangents; starts and ends at rest.
    #[default]
    Smooth,
    /// Cubic ease in and out (zero slope at both keys).
    Ease,
    /// Cubic Bézier (M20): this key's `out` handle and the next key's `in` handle; a missing
    /// handle takes the `smooth` tangent. The camera position path treats it as `smooth`.
    Bezier,
}

impl Interp {
    /// Every mode, in menu order.
    pub const ALL: [Interp; 5] = [
        Interp::Step,
        Interp::Linear,
        Interp::Smooth,
        Interp::Ease,
        Interp::Bezier,
    ];

    /// The name in files.
    pub fn key(self) -> &'static str {
        match self {
            Interp::Step => "step",
            Interp::Linear => "linear",
            Interp::Smooth => "smooth",
            Interp::Ease => "ease",
            Interp::Bezier => "bezier",
        }
    }
}

/// A key's Bézier handle (M20): the control point's offset from the key, in seconds and in
/// value. Scalar tracks use `dv.x`; vector tracks share `dt` and offset each component.
/// Written `[dt, dv]` or `[dt, dx, dy, dz]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Handle {
    /// Seconds from the key: negative for `in`, positive for `out`.
    pub dt: f64,
    /// Value offset from the key.
    pub dv: Vec3,
}

impl Handle {
    /// A handle `dt` seconds and `dv` away from its key.
    pub fn new(dt: f64, dv: Vec3) -> Self {
        Self { dt, dv }
    }

    fn numbers(self) -> Vec<f64> {
        if self.dv.y == 0.0 && self.dv.z == 0.0 {
            vec![self.dt, f64::from(self.dv.x)]
        } else {
            vec![
                self.dt,
                f64::from(self.dv.x),
                f64::from(self.dv.y),
                f64::from(self.dv.z),
            ]
        }
    }

    fn is_finite(self) -> bool {
        self.dt.is_finite() && self.dv.is_finite()
    }
}

impl Serialize for Handle {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.numbers().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Handle {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let n = Vec::<f64>::deserialize(deserializer)?;
        match n[..] {
            [dt, x] => Ok(Self::new(dt, Vec3::new(x as f32, 0.0, 0.0))),
            [dt, x, y, z] => Ok(Self::new(dt, Vec3::new(x as f32, y as f32, z as f32))),
            _ => Err(serde::de::Error::custom(
                "a handle is [dt, dv] or [dt, dx, dy, dz]",
            )),
        }
    }
}

/// One keyframe.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Key {
    /// Time in seconds.
    pub time: f64,
    /// Value at that time.
    pub value: Value,
    /// Interpolation of the segment that starts at this key.
    #[serde(default)]
    pub interp: Interp,
    /// Bézier handle towards the previous key (M20), used when that key is `bezier`.
    #[serde(default, rename = "in", skip_serializing_if = "Option::is_none")]
    pub in_handle: Option<Handle>,
    /// Bézier handle towards the next key (M20), used when this key is `bezier`.
    #[serde(default, rename = "out", skip_serializing_if = "Option::is_none")]
    pub out_handle: Option<Handle>,
}

impl Key {
    /// A key without handles.
    pub fn new(time: f64, value: Value, interp: Interp) -> Self {
        Self {
            time,
            value,
            interp,
            in_handle: None,
            out_handle: None,
        }
    }
}

/// The keys of one property.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Track {
    /// The animated property.
    pub property: Property,
    /// The stopwatch: a disabled track leaves the base scene's value.
    pub enabled: bool,
    /// `camera.position` only: spread the time between the first and last key evenly over
    /// the path's length. Every segment then follows the curve and key modes are ignored.
    #[serde(skip_serializing_if = "is_false")]
    pub constant_speed: bool,
    /// Keys sorted by time, at most one per time.
    pub keys: Vec<Key>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Track {
    /// An enabled track with no keys.
    pub fn new(property: Property) -> Self {
        Self {
            property,
            enabled: true,
            constant_speed: false,
            keys: Vec::new(),
        }
    }

    /// Adds `key`, replacing a key at the same time and keeping the keys sorted. Keys of the
    /// wrong kind or with non-finite numbers are ignored.
    pub fn set_key(&mut self, mut key: Key) {
        if key.value.kind() != self.property.kind() || !key.value.is_finite() {
            return;
        }
        key.in_handle = key.in_handle.filter(|h| h.is_finite());
        key.out_handle = key.out_handle.filter(|h| h.is_finite());
        match self.keys.binary_search_by(|k| k.time.total_cmp(&key.time)) {
            Ok(i) => self.keys[i] = key,
            Err(i) => self.keys.insert(i, key),
        }
    }

    /// Whether the track changes the scene (enabled and keyed).
    pub fn is_active(&self) -> bool {
        self.enabled && !self.keys.is_empty()
    }

    /// The track's value at `t` as evaluation uses it (angles normalised, the camera path
    /// for `camera.position`); `None` without keys. Ignores `enabled`.
    pub fn value_at(&self, t: f64) -> Option<Value> {
        match self.property {
            Property::CameraPosition => PositionPath::new(self).map(|p| Value::Vec3(p.sample(t))),
            p => match p.kind() {
                ValueKind::Vec3 => self.sample_vec3(t).map(Value::Vec3),
                ValueKind::Scalar => self
                    .sample_scalar(t)
                    .map(|y| Value::Scalar(normalise_angle(p, y) as f32)),
            },
        }
    }

    /// Scalar value at `t`, angles unwrapped but not normalised. `None` for vector tracks or
    /// without keys.
    fn sample_scalar(&self, t: f64) -> Option<f64> {
        if self.property.kind() != ValueKind::Scalar {
            return None;
        }
        sample_curve(&self.curve_points(0)?, t)
    }

    /// Vector value at `t`, each component interpolated on its own (not a spatial path).
    fn sample_vec3(&self, t: f64) -> Option<Vec3> {
        if self.property.kind() != ValueKind::Vec3 {
            return None;
        }
        let axis = |i: usize| sample_curve(&self.curve_points(i)?, t);
        Some(Vec3::new(axis(0)? as f32, axis(1)? as f32, axis(2)? as f32))
    }

    /// Component `axis` of every key as curve points (scalar angles unwrapped against the
    /// previous key); `None` when a key has the wrong kind.
    fn curve_points(&self, axis: usize) -> Option<Vec<CurvePoint>> {
        let mut prev: Option<f64> = None;
        self.keys
            .iter()
            .map(|k| {
                let y = match k.value {
                    Value::Scalar(x) if axis == 0 => {
                        let mut y = f64::from(x);
                        if let (true, Some(p)) = (self.property.wraps(), prev) {
                            y = p + wrap180(y - p);
                        }
                        prev = Some(y);
                        y
                    }
                    Value::Vec3(v) => f64::from(v[axis]),
                    Value::Scalar(_) => return None,
                };
                let h = |h: Option<Handle>| h.map(|h| (h.dt, f64::from(h.dv[axis])));
                Some(CurvePoint {
                    t: k.time,
                    y,
                    interp: k.interp,
                    in_h: h(k.in_handle),
                    out_h: h(k.out_handle),
                })
            })
            .collect()
    }

    /// The value at `t` as the graph editor draws it (M20): angles unwrapped, not
    /// normalised; scalars in `x`. The camera position follows its path. `None` without
    /// keys.
    pub fn graph_value(&self, t: f64) -> Option<Vec3> {
        match self.property {
            Property::CameraPosition => PositionPath::new(self).map(|p| p.sample(t)),
            p => match p.kind() {
                ValueKind::Vec3 => self.sample_vec3(t),
                ValueKind::Scalar => self.sample_scalar(t).map(|y| Vec3::new(y as f32, 0.0, 0.0)),
            },
        }
    }

    /// Every key's value as the graph editor draws it (angles unwrapped; scalars in `x`).
    pub fn graph_keys(&self) -> Vec<Vec3> {
        let Some(points) = self.curve_points(0) else {
            return Vec::new();
        };
        self.keys
            .iter()
            .zip(points)
            .map(|(k, p)| match k.value {
                Value::Scalar(_) => Vec3::new(p.y as f32, 0.0, 0.0),
                Value::Vec3(v) => v,
            })
            .collect()
    }

    /// The handles of key `i` as the curve uses them now (M20): `in` (towards the previous
    /// key) and `out` (towards the next). A side is `None` at the ends, next to a `step`
    /// segment and on the camera position track. Handles of other modes show their
    /// tangents (a third of the segment long), so [`Track::make_bezier`] keeps the curve.
    pub fn handles(&self, i: usize) -> (Option<Handle>, Option<Handle>) {
        if self.property == Property::CameraPosition || i >= self.keys.len() {
            return (None, None);
        }
        let dims = match self.property.kind() {
            ValueKind::Scalar => 1,
            ValueKind::Vec3 => 3,
        };
        let side = |segment: usize, incoming: bool| -> Option<Handle> {
            if segment + 1 >= self.keys.len() || self.keys[segment].interp == Interp::Step {
                return None;
            }
            let mut dt = 0.0;
            let mut dv = Vec3::ZERO;
            for axis in 0..dims {
                let points = self.curve_points(axis)?;
                let (a, b) = segment_handles(&points, segment);
                let (t, v) = if incoming { b } else { a };
                dt = t;
                dv[axis] = v as f32;
            }
            Some(Handle::new(dt, dv))
        };
        let incoming = i.checked_sub(1).and_then(|s| side(s, true));
        (incoming, side(i, false))
    }

    /// Turns the segment from key `i` to the next into `bezier`, with this key's `out` and
    /// the next key's `in` handle set to the tangents the segment has now, so the curve
    /// doesn't change. Does nothing for the last key, a `step` key, a `bezier` key or the
    /// camera position.
    pub fn make_bezier(&mut self, i: usize) {
        if self.property == Property::CameraPosition
            || i + 1 >= self.keys.len()
            || matches!(self.keys[i].interp, Interp::Step | Interp::Bezier)
        {
            return;
        }
        let out = self.handles(i).1;
        let next_in = self.handles(i + 1).0;
        self.keys[i].interp = Interp::Bezier;
        self.keys[i].out_handle = out;
        self.keys[i + 1].in_handle = next_in;
    }
}

/// One key of one component, as the curve maths sees it.
#[derive(Debug, Clone, Copy)]
struct CurvePoint {
    t: f64,
    y: f64,
    interp: Interp,
    in_h: Option<(f64, f64)>,
    out_h: Option<(f64, f64)>,
}

/// Keyframe tracks plus the frame rate, length and render range.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "RawTimeline")]
pub struct Timeline {
    /// Frames per second, one of [`FPS_CHOICES`].
    pub fps: u32,
    /// Length in seconds.
    pub duration: f64,
    /// Start of the render range in seconds.
    #[serde(rename = "in")]
    pub in_point: f64,
    /// End of the render range in seconds (exclusive: the frame at `out` isn't rendered).
    #[serde(rename = "out")]
    pub out_point: f64,
    /// At most one track per property.
    pub tracks: Vec<Track>,
}

impl Default for Timeline {
    fn default() -> Self {
        Self {
            fps: DEFAULT_FPS,
            duration: DEFAULT_DURATION,
            in_point: 0.0,
            out_point: DEFAULT_DURATION,
            tracks: Vec::new(),
        }
    }
}

impl Timeline {
    /// The track of `property`, if any.
    pub fn track(&self, property: Property) -> Option<&Track> {
        self.tracks.iter().find(|t| t.property == property)
    }

    /// The track of `property`, created (enabled, no keys) if missing.
    pub fn track_mut(&mut self, property: Property) -> &mut Track {
        let i = match self.tracks.iter().position(|t| t.property == property) {
            Some(i) => i,
            None => {
                self.tracks.push(Track::new(property));
                self.tracks.len() - 1
            }
        };
        &mut self.tracks[i]
    }

    /// Points the tracks of prop `old` at prop `new` (after a rename).
    pub fn rename_prop(&mut self, old: &str, new: &str) {
        let (old, new) = (PropName::new(old), PropName::new(new));
        for t in &mut self.tracks {
            if let Property::Prop(n, f) = t.property
                && n == old
            {
                t.property = Property::Prop(new, f);
            }
        }
    }

    /// Drops the tracks of prop `name` (after it was deleted).
    pub fn remove_prop(&mut self, name: &str) {
        let name = PropName::new(name);
        self.tracks
            .retain(|t| !matches!(t.property, Property::Prop(n, _) if n == name));
    }

    /// Time of frame `frame` (frame 0 is at time 0).
    pub fn frame_time(&self, frame: u32) -> f64 {
        f64::from(frame) / f64::from(self.fps.max(1))
    }

    /// The nearest frame to time `t` (never negative).
    pub fn frame_at(&self, t: f64) -> u32 {
        (t * f64::from(self.fps)).round().max(0.0) as u32
    }

    /// The frames from `in` to `out`, `out` excluded: 0–10 s at 30 fps is frames 0..300.
    pub fn frame_range(&self) -> Range<u32> {
        self.frame_at(self.in_point)..self.frame_at(self.out_point)
    }

    /// The `[timeline]` section as compact TOML: one line per key, as in the documented
    /// project-file example (`toml`'s own writer would give every key its own table). Reads
    /// back with `toml` into an equal timeline.
    pub fn to_toml_section(&self) -> String {
        use std::fmt::Write as _;
        let mut out = String::new();
        let _ = writeln!(out, "[timeline]");
        let _ = writeln!(out, "fps = {}", self.fps);
        let _ = writeln!(out, "duration = {}", toml_float(self.duration));
        let _ = writeln!(out, "in = {}", toml_float(self.in_point));
        let _ = writeln!(out, "out = {}", toml_float(self.out_point));
        for track in &self.tracks {
            let _ = writeln!(out, "\n[[timeline.tracks]]");
            let _ = writeln!(out, "property = \"{}\"", track.property.path());
            let _ = writeln!(out, "enabled = {}", track.enabled);
            if track.constant_speed {
                let _ = writeln!(out, "constant_speed = true");
            }
            if track.keys.is_empty() {
                let _ = writeln!(out, "keys = []");
                continue;
            }
            let _ = writeln!(out, "keys = [");
            for key in &track.keys {
                let value = match key.value {
                    Value::Scalar(x) => toml_float32(x),
                    Value::Vec3(v) => format!(
                        "[{}, {}, {}]",
                        toml_float32(v.x),
                        toml_float32(v.y),
                        toml_float32(v.z)
                    ),
                };
                let handle = |h: Handle| {
                    let n: Vec<String> = h
                        .numbers()
                        .into_iter()
                        .enumerate()
                        .map(|(i, x)| {
                            if i == 0 {
                                toml_float(x)
                            } else {
                                toml_float32(x as f32)
                            }
                        })
                        .collect();
                    format!("[{}]", n.join(", "))
                };
                let mut extra = String::new();
                if let Some(h) = key.in_handle {
                    extra += &format!(", in = {}", handle(h));
                }
                if let Some(h) = key.out_handle {
                    extra += &format!(", out = {}", handle(h));
                }
                let _ = writeln!(
                    out,
                    "  {{ time = {}, value = {value}, interp = \"{}\"{extra} }},",
                    toml_float(key.time),
                    key.interp.key()
                );
            }
            let _ = writeln!(out, "]");
        }
        out
    }

    /// The animated samples per pixel at `t` (M20): `engine.spp` rounded, at least 1;
    /// `None` when that track isn't active.
    pub fn spp_at(&self, t: f64) -> Option<u32> {
        let track = self.track(Property::EngineSpp).filter(|t| t.is_active())?;
        let y = track.sample_scalar(t)?;
        Some(y.round().clamp(1.0, f64::from(u32::MAX)) as u32)
    }

    /// The camera path, when `camera.position` is active.
    pub fn position_path(&self) -> Option<PositionPath> {
        self.track(Property::CameraPosition)
            .filter(|t| t.is_active())
            .and_then(PositionPath::new)
    }

    /// `base` with every active track applied at time `t` (seconds). Look at, when active,
    /// replaces yaw and pitch. Angles from tracks are normalised (yaw and azimuth to
    /// 0–360°, roll to −180…180°).
    pub fn scene_at(&self, base: &Scene, t: f64) -> Scene {
        let mut scene = base.clone();
        let mut look_at = None;
        for track in self.tracks.iter().filter(|t| t.is_active()) {
            let p = track.property;
            match p {
                Property::CameraPosition => {
                    if let Some(path) = PositionPath::new(track) {
                        scene.camera.position = path.sample(t);
                    }
                }
                Property::CameraLookAt => look_at = track.sample_vec3(t),
                _ => match p.kind() {
                    ValueKind::Vec3 => {
                        if let Some(v) = track.sample_vec3(t) {
                            p.set(&mut scene, Value::Vec3(v));
                        }
                    }
                    ValueKind::Scalar => {
                        if let Some(y) = track.sample_scalar(t) {
                            p.set(&mut scene, Value::Scalar(normalise_angle(p, y) as f32));
                        }
                    }
                },
            }
        }
        if let Some((yaw, pitch)) =
            look_at.and_then(|target| look_angles(scene.camera.position, target))
        {
            scene.camera.yaw = yaw;
            scene.camera.pitch = pitch;
        }
        scene
    }
}

/// Yaw and pitch (degrees, Minecraft convention) looking from `eye` at `target`; `None` when
/// they are closer than [`LOOK_AT_MIN_DISTANCE`] (the yaw/pitch tracks or base apply then).
pub fn look_angles(eye: Vec3, target: Vec3) -> Option<(f32, f32)> {
    let d = target - eye;
    let len = d.length();
    if len.is_nan() || len < LOOK_AT_MIN_DISTANCE {
        return None;
    }
    let yaw = (-d.x).atan2(d.z).to_degrees().rem_euclid(360.0);
    let pitch = (-d.y / len).clamp(-1.0, 1.0).asin().to_degrees();
    Some((yaw, pitch))
}

/// A TOML float that reads back to exactly `x` (shortest round-trip form; TOML spells the
/// special values `inf`, `-inf` and `nan`).
fn toml_float(x: f64) -> String {
    if x.is_nan() {
        "nan".to_owned()
    } else if x.is_infinite() {
        if x > 0.0 { "inf" } else { "-inf" }.to_owned()
    } else {
        format!("{x:?}")
    }
}

/// [`toml_float`] for `f32`: the shortest form that reads back to the same `f32`.
fn toml_float32(x: f32) -> String {
    if x.is_finite() {
        format!("{x:?}")
    } else {
        toml_float(f64::from(x))
    }
}

/// Maps an angle difference into (−180, 180]; exactly 180 stays positive.
fn wrap180(x: f64) -> f64 {
    x - 360.0 * ((x - 180.0) / 360.0).ceil()
}

fn normalise_angle(p: Property, y: f64) -> f64 {
    match p {
        Property::CameraYaw
        | Property::SunAzimuth
        | Property::SkyMapYaw
        | Property::Prop(_, PropField::Yaw) => y.rem_euclid(360.0),
        Property::CameraRoll | Property::SkyMapRoll => wrap180(y),
        _ => y,
    }
}

/// The segment containing `t`: `(i, u)` with `times[i] <= t < times[i + 1]` and `u` in
/// [0, 1). `None` before the first or from the last time on (hold).
fn segment_at(times: impl Fn(usize) -> f64, n: usize, t: f64) -> Option<(usize, f64)> {
    if n < 2 || t <= times(0) || t >= times(n - 1) {
        return None;
    }
    // Largest i with times(i) <= t.
    let (mut lo, mut hi) = (0, n - 1);
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if times(mid) <= t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let h = times(lo + 1) - times(lo);
    Some((lo, if h > 0.0 { (t - times(lo)) / h } else { 0.0 }))
}

/// Automatic slope at point `k` (per unit time): monotone Catmull-Rom (Fritsch–Carlson
/// clamp), zero at the ends and at local extremes.
fn auto_slope(points: &[CurvePoint], k: usize) -> f64 {
    if k == 0 || k + 1 >= points.len() {
        return 0.0;
    }
    let (t0, y0) = (points[k - 1].t, points[k - 1].y);
    let (t1, y1) = (points[k].t, points[k].y);
    let (t2, y2) = (points[k + 1].t, points[k + 1].y);
    if t1 <= t0 || t2 <= t1 {
        return 0.0;
    }
    let (d0, d1) = ((y1 - y0) / (t1 - t0), (y2 - y1) / (t2 - t1));
    if d0 * d1 <= 0.0 {
        return 0.0;
    }
    let m = (y2 - y0) / (t2 - t0);
    let limit = 3.0 * d0.abs().min(d1.abs());
    m.clamp(-limit, limit)
}

/// The control-point offsets of segment `i` as `((dt, dv) out of key i, (dt, dv) into key
/// i + 1)`, a third of the segment long for modes without handles. `bezier` handles are
/// clamped so time never runs backwards: `out` within 0…h, `in` within −h…0, and both
/// shortened together (slopes kept) when they add up to more than h.
fn segment_handles(points: &[CurvePoint], i: usize) -> ((f64, f64), (f64, f64)) {
    let (p0, p1) = (points[i], points[i + 1]);
    let h = p1.t - p0.t;
    let third = h / 3.0;
    let auto_out = (third, auto_slope(points, i) * third);
    let auto_in = (-third, -auto_slope(points, i + 1) * third);
    match p0.interp {
        Interp::Step | Interp::Ease => ((third, 0.0), (-third, 0.0)),
        Interp::Linear => {
            let d = (p1.y - p0.y) / 3.0;
            ((third, d), (-third, -d))
        }
        Interp::Smooth => (auto_out, auto_in),
        Interp::Bezier => {
            let clamp = |(dt, dv): (f64, f64), lo: f64, hi: f64| {
                let c = dt.clamp(lo, hi);
                // Keep the slope when the time offset is clamped.
                let dv = if dt != 0.0 { dv * c / dt } else { 0.0 };
                (c, dv)
            };
            let mut a = clamp(p0.out_h.unwrap_or(auto_out), 0.0, h.max(0.0));
            let mut b = clamp(p1.in_h.unwrap_or(auto_in), -h.max(0.0), 0.0);
            let total = a.0 - b.0;
            if total > h && total > 0.0 {
                let k = h / total;
                a = (a.0 * k, a.1 * k);
                b = (b.0 * k, b.1 * k);
            }
            (a, b)
        }
    }
}

/// A cubic Bézier through `(0, y0)`, `(x1, y1)`, `(x2, y2)`, `(h, y3)` sampled at time `x`
/// (0…h): finds the curve parameter whose time is `x` by bisection (time is monotone, see
/// [`segment_handles`]).
fn bezier_at(h: f64, (x1, y1): (f64, f64), (x2, y2): (f64, f64), y0: f64, y3: f64, x: f64) -> f64 {
    let cubic = |a: f64, b: f64, c: f64, d: f64, u: f64| {
        let v = 1.0 - u;
        v * v * v * a + 3.0 * v * v * u * b + 3.0 * v * u * u * c + u * u * u * d
    };
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..52 {
        let mid = 0.5 * (lo + hi);
        if cubic(0.0, x1, x2, h, mid) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    cubic(y0, y1, y2, y3, 0.5 * (lo + hi))
}

fn hermite(y0: f64, m0: f64, y1: f64, m1: f64, u: f64) -> f64 {
    let (u2, u3) = (u * u, u * u * u);
    (2.0 * u3 - 3.0 * u2 + 1.0) * y0
        + (u3 - 2.0 * u2 + u) * m0
        + (-2.0 * u3 + 3.0 * u2) * y1
        + (u3 - u2) * m1
}

fn smoothstep(u: f64) -> f64 {
    u * u * (3.0 - 2.0 * u)
}

/// Samples curve points (sorted by time) at `t`.
fn sample_curve(points: &[CurvePoint], t: f64) -> Option<f64> {
    let (first, last) = (points.first()?, points.last()?);
    let Some((i, u)) = segment_at(|i| points[i].t, points.len(), t) else {
        return Some(if t <= first.t { first.y } else { last.y });
    };
    let (p0, p1) = (points[i], points[i + 1]);
    let (y0, y1) = (p0.y, p1.y);
    Some(match p0.interp {
        Interp::Step => y0,
        Interp::Linear => y0 + (y1 - y0) * u,
        Interp::Ease => y0 + (y1 - y0) * smoothstep(u),
        Interp::Smooth => {
            let h = p1.t - p0.t;
            let (m0, m1) = (auto_slope(points, i), auto_slope(points, i + 1));
            hermite(y0, m0 * h, y1, m1 * h, u)
        }
        Interp::Bezier => {
            let h = p1.t - p0.t;
            let (a, b) = segment_handles(points, i);
            bezier_at(h, (a.0, y0 + a.1), (h + b.0, y1 + b.1), y0, y1, t - p0.t)
        }
    })
}

/// Shape of one camera-path segment.
#[derive(Debug, Clone, PartialEq)]
enum Shape {
    /// Holds the start point (a `step` key); the camera jumps at the next key.
    Hold,
    /// A straight line (a `linear` key).
    Line,
    /// Centripetal Catmull-Rom in Hermite form (`p0`, `m0`, `p1`, `m1` over u ∈ [0, 1]),
    /// with the cumulative chord length at `u = j / ARC_SAMPLES`.
    Curve {
        p0: Vec3,
        m0: Vec3,
        p1: Vec3,
        m1: Vec3,
        arc: Vec<f32>,
    },
}

#[derive(Debug, Clone, PartialEq)]
struct Segment {
    shape: Shape,
    /// Path length of the segment (0 for a hold).
    length: f32,
}

/// The camera's position path: built once from a `camera.position` track, sampled many times
/// (playback, the path overlay, rendering).
#[derive(Debug, Clone, PartialEq)]
pub struct PositionPath {
    times: Vec<f64>,
    points: Vec<Vec3>,
    interps: Vec<Interp>,
    constant_speed: bool,
    segments: Vec<Segment>,
    /// Path length from the first key to each key.
    distance: Vec<f64>,
}

impl PositionPath {
    /// Builds the path of a `camera.position` track; `None` without vec3 keys.
    pub fn new(track: &Track) -> Option<Self> {
        let mut times = Vec::new();
        let mut points = Vec::new();
        let mut interps = Vec::new();
        for k in &track.keys {
            let Value::Vec3(p) = k.value else { return None };
            times.push(k.time);
            points.push(p);
            interps.push(k.interp);
        }
        if points.is_empty() {
            return None;
        }
        let n = points.len();
        let at = |i: isize| -> Vec3 {
            // Phantom end points continue the first and last segment.
            if i < 0 {
                if n > 1 {
                    2.0 * points[0] - points[1]
                } else {
                    points[0]
                }
            } else if i as usize >= n {
                if n > 1 {
                    2.0 * points[n - 1] - points[n - 2]
                } else {
                    points[n - 1]
                }
            } else {
                points[i as usize]
            }
        };
        let mut segments = Vec::with_capacity(n.saturating_sub(1));
        for i in 0..n.saturating_sub(1) {
            let (a, b) = (points[i], points[i + 1]);
            let mode = if track.constant_speed {
                Interp::Smooth
            } else {
                interps[i]
            };
            let segment = match mode {
                Interp::Step => Segment {
                    shape: Shape::Hold,
                    length: 0.0,
                },
                Interp::Linear => Segment {
                    shape: Shape::Line,
                    length: a.distance(b),
                },
                Interp::Smooth | Interp::Ease | Interp::Bezier => {
                    let ii = i as isize;
                    curve_segment(at(ii - 1), a, b, at(ii + 2))
                }
            };
            segments.push(segment);
        }
        let mut distance = vec![0.0];
        for s in &segments {
            distance.push(distance.last().unwrap() + f64::from(s.length));
        }
        Some(Self {
            times,
            points,
            interps,
            constant_speed: track.constant_speed,
            segments,
            distance,
        })
    }

    /// Total path length from the first to the last key, in blocks.
    pub fn length(&self) -> f64 {
        *self.distance.last().unwrap_or(&0.0)
    }

    /// The key positions.
    pub fn key_points(&self) -> &[Vec3] {
        &self.points
    }

    /// Camera position at time `t`; holds the first/last key outside their range.
    pub fn sample(&self, t: f64) -> Vec3 {
        let n = self.points.len();
        if self.constant_speed {
            let (t0, t1) = (self.times[0], self.times[n - 1]);
            if n < 2 || t <= t0 || t1 <= t0 {
                return self.points[0];
            }
            if t >= t1 {
                return self.points[n - 1];
            }
            let s = self.length() * (t - t0) / (t1 - t0);
            return self.at_distance(s);
        }
        let Some((i, u)) = segment_at(|i| self.times[i], n, t) else {
            return if t <= self.times[0] {
                self.points[0]
            } else {
                self.points[n - 1]
            };
        };
        let segment = &self.segments[i];
        let fraction = match self.interps[i] {
            Interp::Step => 0.0,
            Interp::Linear => u,
            Interp::Ease => smoothstep(u),
            Interp::Smooth | Interp::Bezier => {
                // Distance along the path is a monotone Hermite curve over the keys'
                // distances, so the speed changes smoothly and never runs backwards.
                let points: Vec<CurvePoint> = self
                    .times
                    .iter()
                    .zip(&self.distance)
                    .map(|(&t, &d)| CurvePoint {
                        t,
                        y: d,
                        interp: Interp::Smooth,
                        in_h: None,
                        out_h: None,
                    })
                    .collect();
                let s = sample_curve(&points, t).unwrap_or(self.distance[i]);
                if segment.length > 0.0 {
                    ((s - self.distance[i]) / f64::from(segment.length)).clamp(0.0, 1.0)
                } else {
                    0.0
                }
            }
        };
        self.point_in(i, fraction as f32 * segment.length)
    }

    /// The point `s` blocks along the whole path.
    fn at_distance(&self, s: f64) -> Vec3 {
        let i = match self.distance.partition_point(|&d| d <= s) {
            0 => 0,
            k => (k - 1).min(self.segments.len().saturating_sub(1)),
        };
        if self.segments.is_empty() {
            return self.points[0];
        }
        let local = (s - self.distance[i]).clamp(0.0, f64::from(self.segments[i].length));
        self.point_in(i, local as f32)
    }

    /// The point `along` blocks into segment `i`.
    fn point_in(&self, i: usize, along: f32) -> Vec3 {
        let (a, b) = (self.points[i], self.points[i + 1]);
        let segment = &self.segments[i];
        match &segment.shape {
            Shape::Hold => a,
            Shape::Line => {
                if segment.length > 0.0 {
                    a.lerp(b, (along / segment.length).clamp(0.0, 1.0))
                } else {
                    a
                }
            }
            Shape::Curve {
                p0,
                m0,
                p1,
                m1,
                arc,
            } => {
                // Invert the arc-length table: the sample interval holding `along`, then lerp.
                let j = arc.partition_point(|&d| d < along).clamp(1, ARC_SAMPLES);
                let (d0, d1) = (arc[j - 1], arc[j]);
                let f = if d1 > d0 {
                    ((along - d0) / (d1 - d0)).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let u = ((j - 1) as f32 + f) / ARC_SAMPLES as f32;
                hermite_vec3(*p0, *m0, *p1, *m1, u)
            }
        }
    }
}

fn hermite_vec3(p0: Vec3, m0: Vec3, p1: Vec3, m1: Vec3, u: f32) -> Vec3 {
    let (u2, u3) = (u * u, u * u * u);
    p0 * (2.0 * u3 - 3.0 * u2 + 1.0)
        + m0 * (u3 - 2.0 * u2 + u)
        + p1 * (-2.0 * u3 + 3.0 * u2)
        + m1 * (u3 - u2)
}

/// Centripetal (α = 0.5) Catmull-Rom segment from `p1` to `p2`, in Hermite form.
fn curve_segment(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3) -> Segment {
    if p1.distance(p2) <= f32::EPSILON {
        return Segment {
            shape: Shape::Hold,
            length: 0.0,
        };
    }
    // Knot intervals |Δp|^0.5, kept away from 0 for coincident neighbours.
    let dt = |a: Vec3, b: Vec3| a.distance(b).sqrt().max(1e-4);
    let (t01, t12, t23) = (dt(p0, p1), dt(p1, p2), dt(p2, p3));
    let m1 = ((p1 - p0) / t01 - (p2 - p0) / (t01 + t12) + (p2 - p1) / t12) * t12;
    let m2 = ((p2 - p1) / t12 - (p3 - p1) / (t12 + t23) + (p3 - p2) / t23) * t12;
    let mut arc = Vec::with_capacity(ARC_SAMPLES + 1);
    arc.push(0.0);
    let mut prev = p1;
    for j in 1..=ARC_SAMPLES {
        let p = hermite_vec3(p1, m1, p2, m2, j as f32 / ARC_SAMPLES as f32);
        arc.push(arc[j - 1] + prev.distance(p));
        prev = p;
    }
    Segment {
        length: arc[ARC_SAMPLES],
        shape: Shape::Curve {
            p0: p1,
            m0: m1,
            p1: p2,
            m1: m2,
            arc,
        },
    }
}

/// The timeline as read from a file, before validation.
#[derive(Deserialize)]
#[serde(default)]
struct RawTimeline {
    fps: u32,
    duration: f64,
    /// `None` when the key is missing. Written as a plain number (not `Some(…)`), so RON
    /// (the app's saved state) reads back what [`Timeline`] writes.
    #[serde(rename = "in", deserialize_with = "plain_option")]
    in_point: Option<f64>,
    /// Like `in_point`.
    #[serde(rename = "out", deserialize_with = "plain_option")]
    out_point: Option<f64>,
    tracks: Vec<RawTrack>,
}

/// Reads a present value as `Some`; a missing key falls back to the struct default (`None`).
fn plain_option<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<f64>, D::Error> {
    f64::deserialize(deserializer).map(Some)
}

impl Default for RawTimeline {
    fn default() -> Self {
        Self {
            fps: DEFAULT_FPS,
            duration: DEFAULT_DURATION,
            in_point: None,
            out_point: None,
            tracks: Vec::new(),
        }
    }
}

#[derive(Deserialize)]
struct RawTrack {
    property: String,
    #[serde(default = "yes")]
    enabled: bool,
    #[serde(default)]
    constant_speed: bool,
    #[serde(default)]
    keys: Vec<Key>,
}

fn yes() -> bool {
    true
}

impl From<RawTimeline> for Timeline {
    fn from(raw: RawTimeline) -> Self {
        let fps = if FPS_CHOICES.contains(&raw.fps) {
            raw.fps
        } else {
            log::warn!(
                "timeline fps {} is not one of {FPS_CHOICES:?}; using {DEFAULT_FPS}",
                raw.fps
            );
            DEFAULT_FPS
        };
        let duration = if raw.duration.is_finite() && raw.duration > 0.0 {
            raw.duration
        } else {
            log::warn!(
                "timeline duration {} is not positive; using {DEFAULT_DURATION}",
                raw.duration
            );
            DEFAULT_DURATION
        };
        let clamp = |x: Option<f64>, default: f64, max: f64| {
            x.filter(|x| x.is_finite())
                .unwrap_or(default)
                .clamp(0.0, max)
        };
        let out_point = clamp(raw.out_point, duration, duration);
        let in_point = clamp(raw.in_point, 0.0, out_point);

        let mut tracks: Vec<Track> = Vec::new();
        for raw_track in raw.tracks {
            let Some(property) = Property::from_path(&raw_track.property) else {
                log::warn!(
                    "skipping timeline track with unknown property `{}`",
                    raw_track.property
                );
                continue;
            };
            if tracks.iter().any(|t| t.property == property) {
                log::warn!("skipping a second timeline track for `{}`", property.path());
                continue;
            }
            let mut track = Track {
                property,
                enabled: raw_track.enabled,
                constant_speed: raw_track.constant_speed && property == Property::CameraPosition,
                keys: Vec::with_capacity(raw_track.keys.len()),
            };
            // Later keys at the same time replace earlier ones.
            for key in raw_track.keys {
                if key.value.kind() != property.kind()
                    || !key.value.is_finite()
                    || !key.time.is_finite()
                {
                    log::warn!(
                        "skipping a key of `{}` at {} s: wrong or invalid value",
                        property.path(),
                        key.time
                    );
                    continue;
                }
                track.set_key(key);
            }
            tracks.push(track);
        }
        Self {
            fps,
            duration,
            in_point,
            out_point,
            tracks,
        }
    }
}

#[cfg(test)]
mod tests;
