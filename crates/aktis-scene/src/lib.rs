//! Scene description for Aktis.
//!
//! A scene is plain, serializable data: camera, sun, sky and fog. Renderers read it;
//! they never own it. Every field is a value that a future animation system can
//! interpolate over time (see `docs/subsystems/scene.md`).

pub mod timeline;

use glam::Vec3;
use serde::{Deserialize, Serialize};

/// Focus distance of a new camera, in blocks.
pub const DEFAULT_FOCUS_DISTANCE: f32 = 16.0;

/// Smallest focus distance, in blocks; the path tracer clamps to it.
pub const MIN_FOCUS_DISTANCE: f32 = 0.05;

/// View height of a new orthographic camera, in blocks.
pub const DEFAULT_ORTHO_HEIGHT: f32 = 32.0;

/// Smallest orthographic view height, in blocks; every engine clamps to it.
pub const MIN_ORTHO_HEIGHT: f32 = 0.1;

/// Distance between the eyes of a new VR camera, in blocks (a person's, 6.5 cm).
pub const DEFAULT_EYE_SEPARATION: f32 = 0.065;

/// Everything needed to describe how a world should be rendered.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Scene {
    /// Camera placement and lens.
    pub camera: Camera,
    /// Sun direction and strength.
    pub sun: Sun,
    /// Sky appearance.
    pub sky: Sky,
    /// Atmospheric fog.
    pub fog: Fog,
}

/// Camera placement and lens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Camera {
    /// Position in world (block) coordinates.
    pub position: Vec3,
    /// Yaw in degrees (Minecraft convention).
    pub yaw: f32,
    /// Pitch in degrees (Minecraft convention).
    pub pitch: f32,
    /// Roll in degrees around the view direction: positive turns the camera clockwise as
    /// seen through it, so the horizon tilts counter-clockwise in the image. `0` = level.
    pub roll: f32,
    /// How the camera maps directions to the image (M11; ADR 0025). Not animatable.
    pub projection: Projection,
    /// Vertical field of view in degrees: of the image for [`Projection::Perspective`]
    /// (below 180), [`Projection::Fisheye`] and [`Projection::Stereographic`] (up to 360),
    /// and of the strip for [`Projection::PanoramicSlot`].
    pub fov_y: f32,
    /// View height in blocks for [`Projection::Orthographic`] (the width follows the
    /// canvas), at least [`MIN_ORTHO_HEIGHT`].
    pub ortho_height: f32,
    /// Distance between the eyes in blocks for the VR projections
    /// ([`Projection::OdsLeft`], [`Projection::OdsRight`], [`Projection::OdsStacked`]).
    pub eye_separation: f32,
    /// Exposure in stops (EV): the path tracer scales radiance by `2^exposure` before
    /// tonemapping. `0` = no change. The preview ignores it.
    pub exposure: f32,
    /// Lens radius in blocks for depth of field (thin lens). `0` = pinhole: everything is
    /// sharp. Path tracer only.
    pub aperture: f32,
    /// Distance in blocks along the view direction that is in focus when
    /// [`Camera::aperture`] is above 0. Path tracer only.
    pub focus_distance: f32,
    /// Horizontal lens shift in image heights (positive moves the frame right, the view
    /// direction stays): an off-axis projection, in every engine. `0` = centred.
    pub shift_x: f32,
    /// Vertical lens shift in image heights (positive moves the frame up, so a level camera
    /// sees higher up a tall building without tilting its verticals).
    pub shift_y: f32,
    /// Shape of the lens opening, which the blur of bright points (bokeh) takes; the
    /// aperture is its outer radius. Not animatable.
    pub aperture_shape: ApertureShape,
    /// Greyscale PNG used when [`Camera::aperture_shape`] is
    /// [`ApertureShape::Mask`]: a path relative to the project folder (`lens/…`), or
    /// absolute. Empty = none (the lens is then a circle).
    pub aperture_mask: String,
}

/// How the camera maps directions to the image (M11; ADR 0025).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Projection {
    /// A pinhole camera with [`Camera::fov_y`] (the default).
    #[default]
    Perspective,
    /// Parallel rays, [`Camera::ortho_height`] blocks tall, starting on the camera's plane:
    /// what lies behind the camera is cut away. Lines that are parallel in the world stay
    /// parallel in the image.
    Orthographic,
    /// Equidistant fisheye: the angle from the view direction grows evenly with the distance
    /// from the image centre, [`Camera::fov_y`] across the image height. Path tracer only.
    Fisheye,
    /// Stereographic: like a fisheye but keeping shapes, stretching towards the rim.
    /// Path tracer only.
    Stereographic,
    /// A full 360° × 180° panorama (equirectangular), for a 2:1 canvas. Path tracer only.
    Equirectangular,
    /// 360° across, perspective up and down ([`Camera::fov_y`]): a cylinder round the
    /// camera. Path tracer only.
    PanoramicSlot,
    /// Omni-directional stereo, left eye: a 360° panorama whose rays start
    /// [`Camera::eye_separation`] / 2 to the left of the camera, turning with the view
    /// direction, for VR headsets. For a 2:1 canvas. Path tracer only.
    OdsLeft,
    /// Omni-directional stereo, right eye.
    OdsRight,
    /// Both eyes in one image, left on top, right below: for a 1:1 canvas.
    OdsStacked,
}

impl Projection {
    /// Every projection, in UI order.
    pub const ALL: [Projection; 9] = [
        Projection::Perspective,
        Projection::Orthographic,
        Projection::Fisheye,
        Projection::Stereographic,
        Projection::Equirectangular,
        Projection::PanoramicSlot,
        Projection::OdsLeft,
        Projection::OdsRight,
        Projection::OdsStacked,
    ];

    /// Whether it is one of the VR (omni-directional stereo) projections.
    pub fn is_stereo(self) -> bool {
        matches!(
            self,
            Projection::OdsLeft | Projection::OdsRight | Projection::OdsStacked
        )
    }

    /// Width ÷ height of the canvas a 360° projection needs: 2 for equirectangular and one
    /// eye, 1 for both eyes stacked; `None` for the others.
    pub fn canvas_ratio(self) -> Option<u32> {
        match self {
            Projection::Equirectangular | Projection::OdsLeft | Projection::OdsRight => Some(2),
            Projection::OdsStacked => Some(1),
            _ => None,
        }
    }

    /// Whether the preview and shader packs can draw it; they draw the others as
    /// perspective.
    pub fn is_raster(self) -> bool {
        matches!(self, Projection::Perspective | Projection::Orthographic)
    }
}

/// Shape of the lens opening (M11; ADR 0025).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApertureShape {
    /// A round opening (the default).
    #[default]
    Circle,
    /// A regular hexagon with flat top and bottom.
    Hexagon,
    /// A regular pentagon with a corner at the top.
    Pentagon,
    /// A five-pointed star with a point at the top.
    Star,
    /// A soft round opening, densest in the middle (a Gaussian, σ = 0.4 radius).
    Gaussian,
    /// A user-picked greyscale image ([`Camera::aperture_mask`]).
    Mask,
}

impl ApertureShape {
    /// Every shape, in UI order.
    pub const ALL: [ApertureShape; 6] = [
        ApertureShape::Circle,
        ApertureShape::Hexagon,
        ApertureShape::Pentagon,
        ApertureShape::Star,
        ApertureShape::Gaussian,
        ApertureShape::Mask,
    ];
}

/// Sun direction and strength.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sun {
    /// Azimuth in degrees.
    pub azimuth: f32,
    /// Altitude above the horizon in degrees.
    pub altitude: f32,
    /// Radiance multiplier.
    pub intensity: f32,
    /// Apparent diameter of the sun disk in degrees (the real sun: 0.53). Larger values give
    /// softer shadows; `0` = a point light with perfectly hard shadows.
    pub angular_diameter: f32,
}

/// Sky appearance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sky {
    /// Radiance multiplier for sky light.
    pub intensity: f32,
    /// Atmospheric turbidity for the analytic sky (Preetham): 2 = very clear, 3 = clear
    /// (default), 6 = hazy, 10 = very hazy. Clamped to 1.7–10.
    pub turbidity: f32,
}

/// Atmospheric height fog: extinction `density · e^(−height_falloff · (y − base_height))` per
/// block, thinning out above `base_height` and thickening below it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fog {
    /// Extinction per block at `base_height` (0.02 ≈ light halves every 35 blocks); `0.0`
    /// disables fog.
    pub density: f32,
    /// How fast the fog thins out with height, per block (0.1: 1/e every 10 blocks).
    /// Clamped to at least 0.01 so the fog has a top.
    pub height_falloff: f32,
    /// World height (y) where the extinction equals `density`.
    pub base_height: f32,
    /// Scattering colour (linear RGB, 0–1): the share of light the fog scatters instead of
    /// absorbing; white = bright haze, black = smoke that only absorbs.
    pub color: Vec3,
    /// Henyey–Greenstein anisotropy −0.95…0.95: > 0 scatters forward (bright halo around the
    /// sun and light shafts towards it), 0 evenly, < 0 back.
    pub anisotropy: f32,
}

impl Camera {
    /// Unit view direction. Minecraft convention: yaw 0 looks south (+Z), 90 west (−X),
    /// 180 north, 270 east; pitch +90 looks straight down, −90 straight up.
    pub fn forward(&self) -> Vec3 {
        let (yaw, pitch) = (self.yaw.to_radians(), self.pitch.to_radians());
        Vec3::new(
            -yaw.sin() * pitch.cos(),
            -pitch.sin(),
            yaw.cos() * pitch.cos(),
        )
    }

    /// Unit vector to the camera's right, parallel to the ground. Ignores roll (the fly
    /// camera strafes along the ground); see [`Camera::basis`] for the image axes.
    pub fn right(&self) -> Vec3 {
        let yaw = self.yaw.to_radians();
        Vec3::new(-yaw.cos(), 0.0, -yaw.sin())
    }

    /// The image axes `(forward, right, up)`: orthonormal unit vectors, right-handed
    /// (`right × up = −forward`), with roll applied. At roll 0, `right` is parallel to the
    /// ground; looking straight up or down it falls back to [`Camera::right`].
    pub fn basis(&self) -> (Vec3, Vec3, Vec3) {
        let forward = self.forward();
        let right = forward
            .cross(Vec3::Y)
            .try_normalize()
            .unwrap_or_else(|| self.right());
        let up = right.cross(forward);
        let (sin, cos) = self.roll.to_radians().sin_cos();
        (forward, right * cos - up * sin, up * cos + right * sin)
    }
}

impl Sun {
    /// Unit vector pointing towards the sun. Azimuth is measured clockwise from north
    /// (0 = north/−Z, 90 = east/+X); altitude is the angle above the horizon.
    pub fn direction(&self) -> Vec3 {
        let (az, alt) = (self.azimuth.to_radians(), self.altitude.to_radians());
        Vec3::new(az.sin() * alt.cos(), alt.sin(), -az.cos() * alt.cos())
    }
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            position: Vec3::new(0.0, 80.0, 0.0),
            yaw: 0.0,
            pitch: 20.0,
            roll: 0.0,
            projection: Projection::Perspective,
            fov_y: 70.0,
            ortho_height: DEFAULT_ORTHO_HEIGHT,
            eye_separation: DEFAULT_EYE_SEPARATION,
            exposure: 0.0,
            aperture: 0.0,
            focus_distance: DEFAULT_FOCUS_DISTANCE,
            shift_x: 0.0,
            shift_y: 0.0,
            aperture_shape: ApertureShape::Circle,
            aperture_mask: String::new(),
        }
    }
}

impl Default for Sun {
    fn default() -> Self {
        Self {
            azimuth: 135.0,
            altitude: 45.0,
            intensity: 1.0,
            angular_diameter: 0.53,
        }
    }
}

impl Default for Sky {
    fn default() -> Self {
        Self {
            intensity: 1.0,
            turbidity: 3.0,
        }
    }
}

impl Default for Fog {
    fn default() -> Self {
        Self {
            density: 0.0,
            height_falloff: 0.1,
            base_height: 63.0,
            color: Vec3::ONE,
            anisotropy: 0.6,
        }
    }
}

/// Errors produced while reading or writing scene files.
#[derive(Debug, thiserror::Error)]
pub enum SceneError {
    /// The scene file could not be parsed.
    #[error(transparent)]
    Parse(#[from] toml::de::Error),
    /// The scene could not be serialized.
    #[error(transparent)]
    Serialize(#[from] toml::ser::Error),
}

impl Scene {
    /// Parses a scene from TOML (the `.aktis` scene file format).
    pub fn from_toml(text: &str) -> Result<Self, SceneError> {
        Ok(toml::from_str(text)?)
    }

    /// Serializes the scene to TOML.
    pub fn to_toml(&self) -> Result<String, SceneError> {
        Ok(toml::to_string_pretty(self)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toml_roundtrip() {
        let scene = Scene::default();
        let text = scene.to_toml().unwrap();
        assert_eq!(Scene::from_toml(&text).unwrap(), scene);
        let foggy = Scene {
            fog: Fog {
                density: 0.05,
                height_falloff: 0.2,
                base_height: 70.0,
                color: Vec3::new(0.9, 0.8, 0.7),
                anisotropy: -0.3,
            },
            ..Scene::default()
        };
        assert_eq!(Scene::from_toml(&foggy.to_toml().unwrap()).unwrap(), foggy);
    }

    #[test]
    fn old_fog_sections_load_with_defaults() {
        // Before M4 the fog section had only `density` (unused); old files stay fog-free.
        let s = Scene::from_toml("[fog]\ndensity = 0.0\n").unwrap();
        assert_eq!(s.fog, Fog::default());
        let s = Scene::from_toml("[fog]\ndensity = 0.03\n").unwrap();
        assert_eq!(
            s.fog,
            Fog {
                density: 0.03,
                ..Fog::default()
            }
        );
        assert_eq!(Scene::from_toml("").unwrap().fog.density, 0.0);
    }

    #[test]
    fn camera_and_sun_directions() {
        let close = |a: Vec3, b: Vec3| (a - b).abs().max_element() < 1e-5;
        let mut cam = Camera {
            pitch: 0.0,
            ..Camera::default()
        };
        assert!(close(cam.forward(), Vec3::Z));
        assert!(close(cam.right(), Vec3::NEG_X)); // facing south, right is west
        cam.yaw = 90.0;
        assert!(close(cam.forward(), Vec3::NEG_X));
        assert!(close(cam.right(), Vec3::NEG_Z));
        cam.pitch = 90.0;
        assert!(close(cam.forward(), Vec3::NEG_Y));
        // right × up = forward-ish check: right and forward are perpendicular.
        cam.pitch = 30.0;
        assert!(cam.forward().dot(cam.right()).abs() < 1e-5);

        let sun = |azimuth, altitude| Sun {
            azimuth,
            altitude,
            ..Sun::default()
        };
        assert!(close(sun(0.0, 0.0).direction(), Vec3::NEG_Z));
        assert!(close(sun(90.0, 0.0).direction(), Vec3::X));
        assert!(close(sun(0.0, 90.0).direction(), Vec3::Y));
    }

    #[test]
    fn new_fields_default_in_old_files() {
        let scene = Scene::from_toml(
            "[camera]\nfov_y = 50.0\n[sun]\naltitude = 20.0\n[sky]\nintensity = 0.5\n",
        )
        .unwrap();
        assert_eq!((scene.camera.fov_y, scene.camera.exposure), (50.0, 0.0));
        assert_eq!(
            (scene.camera.aperture, scene.camera.focus_distance),
            (0.0, DEFAULT_FOCUS_DISTANCE),
            "files from before M11 are pinhole"
        );
        assert_eq!(scene.camera.aperture_shape, ApertureShape::Circle);
        assert_eq!((scene.camera.shift_x, scene.camera.shift_y), (0.0, 0.0));
        assert!(scene.camera.aperture_mask.is_empty());
        assert_eq!(
            (scene.camera.projection, scene.camera.ortho_height),
            (Projection::Perspective, DEFAULT_ORTHO_HEIGHT)
        );
        assert_eq!(scene.camera.eye_separation, DEFAULT_EYE_SEPARATION);
        assert_eq!(
            (scene.sun.altitude, scene.sun.angular_diameter),
            (20.0, 0.53)
        );
        assert_eq!((scene.sky.intensity, scene.sky.turbidity), (0.5, 3.0));
    }

    #[test]
    fn lens_round_trips() {
        let mut scene = Scene::default();
        scene.camera.aperture = 0.25;
        scene.camera.focus_distance = 42.5;
        scene.camera.shift_x = -0.25;
        scene.camera.shift_y = 0.4;
        scene.camera.aperture_shape = ApertureShape::Mask;
        scene.camera.aperture_mask = "lens/bokeh.png".to_owned();
        scene.camera.projection = Projection::Orthographic;
        scene.camera.ortho_height = 48.5;
        let text = scene.to_toml().unwrap();
        assert!(text.contains("projection = \"orthographic\""), "{text}");
        let mut slot = scene.clone();
        slot.camera.projection = Projection::PanoramicSlot;
        assert!(
            slot.to_toml()
                .unwrap()
                .contains("projection = \"panoramic_slot\"")
        );
        slot.camera.projection = Projection::OdsStacked;
        slot.camera.eye_separation = 0.1;
        let stereo = slot.to_toml().unwrap();
        assert!(stereo.contains("projection = \"ods_stacked\""), "{stereo}");
        assert_eq!(Scene::from_toml(&stereo).unwrap(), slot);
        let back = Scene::from_toml(&text).unwrap();
        assert_eq!(back.camera, scene.camera);
    }

    #[test]
    fn roll_defaults_to_zero_and_round_trips() {
        // Files from before M7 have no roll.
        let old = Scene::from_toml("[camera]\nyaw = 45.0\npitch = 10.0\n").unwrap();
        assert_eq!(old.camera.roll, 0.0);
        assert_eq!(Camera::default().roll, 0.0);
        let mut scene = Scene::default();
        scene.camera.roll = -12.5;
        let text = scene.to_toml().unwrap();
        assert!(text.contains("roll = -12.5"), "{text}");
        assert_eq!(Scene::from_toml(&text).unwrap(), scene);
    }

    #[test]
    fn basis_applies_roll() {
        let close = |a: Vec3, b: Vec3| (a - b).abs().max_element() < 1e-5;
        let mut cam = Camera {
            yaw: 0.0, // facing south (+Z)
            pitch: 0.0,
            ..Camera::default()
        };
        let (f, r, u) = cam.basis();
        assert!(close(f, Vec3::Z) && close(r, Vec3::NEG_X) && close(u, Vec3::Y));
        // Roll 90°: clockwise as seen through the camera, so the image's top points to
        // where its right was.
        cam.roll = 90.0;
        let (f, r, u) = cam.basis();
        assert!(close(f, Vec3::Z), "{f}");
        assert!(close(u, Vec3::NEG_X), "{u}");
        assert!(close(r, Vec3::NEG_Y), "{r}");
        // Any yaw, pitch and roll: orthonormal and right-handed.
        for (yaw, pitch, roll) in [
            (33.0, -40.0, 17.0),
            (200.0, 89.5, -135.0),
            (5.0, 90.0, 30.0),
        ] {
            let (f, r, u) = Camera {
                yaw,
                pitch,
                roll,
                ..Camera::default()
            }
            .basis();
            assert!((f.length() - 1.0).abs() < 1e-5 && (r.length() - 1.0).abs() < 1e-5);
            assert!(f.dot(r).abs() < 1e-5 && f.dot(u).abs() < 1e-5 && r.dot(u).abs() < 1e-5);
            assert!(close(r.cross(u), -f), "{yaw} {pitch} {roll}");
        }
    }

    #[test]
    fn default_camera_looks_slightly_down() {
        let f = Camera::default().forward();
        assert!(f.y < -0.3 && f.y > -0.4, "{f}");
    }

    #[test]
    fn missing_fields_use_defaults() {
        let scene = Scene::from_toml("[sun]\naltitude = 10.0\n").unwrap();
        assert_eq!(scene.sun.altitude, 10.0);
        assert_eq!(scene.camera, Camera::default());
    }
}
