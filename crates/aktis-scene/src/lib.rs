//! Scene description for Aktis.
//!
//! A scene is plain, serializable data: camera, sun, sky and fog. Renderers read it;
//! they never own it. Every field is a value that a future animation system can
//! interpolate over time (see `docs/subsystems/scene.md`).

pub mod material;
pub mod post;
pub mod prop;
pub mod solar;
pub mod timeline;

pub use material::{BlockLight, MaterialGroup, MaterialOverride, MaterialTarget};
pub use post::{LightGroup, LightGroups, MAX_GROUP_STRENGTH, Post, Tonemapper};
pub use prop::{
    DyeRgb, EquipmentSlot, Prop, PropEquipment, PropField, PropKind, PropName, PropPose, SkinModel,
};

use glam::{IVec3, Vec3};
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
    /// Game-style cloud layer (M12 task 8, `[clouds]`).
    pub clouds: Clouds,
    /// Rain and snow (M19 task 5c, `[weather]`); shader packs only.
    pub weather: Weather,
    /// Moon and stars (M12 task 10, `[night]`).
    pub night: Night,
    /// Waves, colour, clarity, murk and the water plane (M13, `[water]`).
    pub water: Water,
    /// Glowing blocks' strength (M14 task 5, `[block_light]`).
    pub block_light: BlockLight,
    /// Cutaway box (M18 task 3, `[clip]`): only blocks inside it are drawn.
    pub clip: Clip,
    /// Material overrides (M14, `[[materials]]`), in order: among overrides of the same kind
    /// that match a block, the later one wins. At most [`material::MAX_MATERIALS`] are used.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub materials: Vec<MaterialOverride>,
    /// Placed players and armor stands (M17 task 4, `[[props]]`), names unique. At most
    /// [`prop::MAX_PROPS`] are drawn.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub props: Vec<Prop>,
    /// Tonemapping and other settings for the finished image (M15, `[post]`); changing them
    /// needs no new samples.
    pub post: Post,
}

/// A cutaway box (M18 task 3, ADR 0039): when on, every engine draws only the blocks inside
/// it (detail blocks, far terrain, entities and props); faces cut open stay open. Applied at
/// render time, without reloading. The corners are animatable (`clip.min`, `clip.max`) and
/// are rounded to whole blocks where used; either corner may be the larger.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Clip {
    /// Whether the box clips. Not animatable.
    pub enabled: bool,
    /// One corner block (x, y, z), inclusive.
    pub min: Vec3,
    /// The opposite corner block, inclusive.
    pub max: Vec3,
}

impl Clip {
    /// The kept blocks as an inclusive whole-block box `(lo, hi)`, corners rounded and
    /// ordered; `None` when off.
    pub fn blocks(&self) -> Option<(IVec3, IVec3)> {
        if !self.enabled {
            return None;
        }
        let (a, b) = (self.min.round().as_ivec3(), self.max.round().as_ivec3());
        Some((a.min(b), a.max(b)))
    }

    /// The kept space as a box of block faces `(lo, hi + 1)` in world coordinates; `None`
    /// when off.
    pub fn space(&self) -> Option<(Vec3, Vec3)> {
        self.blocks()
            .map(|(lo, hi)| (lo.as_vec3(), (hi + IVec3::ONE).as_vec3()))
    }

    /// Whether block `pos` is drawn (always when off).
    pub fn keeps(&self, pos: IVec3) -> bool {
        self.blocks()
            .is_none_or(|(lo, hi)| pos.cmpge(lo).all() && pos.cmple(hi).all())
    }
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
    /// from the image centre, [`Camera::fov_y`] across the image height. Not in shader packs.
    Fisheye,
    /// Stereographic: like a fisheye but keeping shapes, stretching towards the rim.
    /// Not in shader packs.
    Stereographic,
    /// A full 360° × 180° panorama (equirectangular), for a 2:1 canvas. Not in shader packs.
    Equirectangular,
    /// 360° across, perspective up and down ([`Camera::fov_y`]): a cylinder round the
    /// camera. Not in shader packs.
    PanoramicSlot,
    /// Omni-directional stereo, left eye: a 360° panorama whose rays start
    /// [`Camera::eye_separation`] / 2 to the left of the camera, turning with the view
    /// direction, for VR headsets. For a 2:1 canvas. Not in shader packs.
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

    /// Whether it is drawn with a single raster view (perspective, orthographic). The
    /// preview draws the others through six cube faces; shader packs draw them as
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
    /// Azimuth in degrees ([`SunMode::Manual`]; see [`Sun::position`]).
    pub azimuth: f32,
    /// Altitude above the horizon in degrees ([`SunMode::Manual`]).
    pub altitude: f32,
    /// Where the position comes from (M12): the two angles, or a place, date and time.
    /// Not animatable.
    pub mode: SunMode,
    /// [`SunMode::Time`]: degrees north (negative: south).
    pub latitude: f32,
    /// [`SunMode::Time`]: degrees east (negative: west); its 15° zone sets the clock.
    pub longitude: f32,
    /// [`SunMode::Time`]: `YYYY-MM-DD`; an invalid date reads as [`DEFAULT_DATE`].
    pub date: String,
    /// [`SunMode::Time`]: hours of the day (0–24) in the longitude's zone; animatable.
    pub time: f32,
    /// Radiance multiplier.
    pub intensity: f32,
    /// Apparent diameter of the sun disk in degrees (the real sun: 0.53). Larger values give
    /// softer shadows; `0` = a point light with perfectly hard shadows.
    pub angular_diameter: f32,
    /// How bright the sun disk looks to the camera, as a multiple of what its light gives
    /// (M12): `1` = as bright as it lights the scene. Doesn't change the lighting.
    pub seen_intensity: f32,
    /// Whether the camera sees the sun disk (M12). Hidden, it still lights the scene. Not
    /// animatable.
    pub draw_disc: bool,
}

/// Where the sun's position comes from (M12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SunMode {
    /// [`Sun::altitude`] and [`Sun::azimuth`] as set.
    #[default]
    Manual,
    /// From [`Sun::latitude`], [`Sun::longitude`], [`Sun::date`] and [`Sun::time`]
    /// ([`solar::position`]).
    Time,
}

/// The date a [`SunMode::Time`] sun uses when [`Sun::date`] isn't one.
pub const DEFAULT_DATE: &str = "2026-06-21";

/// Sky appearance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sky {
    /// Which sky to draw (M12). Files without it use [`SkyKind::Preetham`]; new projects
    /// start with [`SkyKind::Nishita`]. Not animatable.
    pub model: SkyKind,
    /// Radiance multiplier for sky light (what lights the scene).
    pub intensity: f32,
    /// How bright the sky looks to the camera, as a multiple of its lighting (M12): `1` =
    /// as it lights the scene. Doesn't change the lighting.
    pub seen_intensity: f32,
    /// Atmospheric turbidity, the Haze slider: 2 = very clear, 3 = clear (default),
    /// 6 = hazy, 10 = very hazy. Clamped to 1.7–10. Preetham uses it directly; Nishita
    /// scales its aerosol (Mie) density by `(turbidity − 1) / 2`.
    pub turbidity: f32,
    /// [`SkyKind::Solid`]: the sky's colour (linear RGB radiance, × the intensities).
    pub color: Vec3,
    /// [`SkyKind::Gradient`]: colours by elevation, linear between stops (2–8 kept; sorted
    /// by elevation when read). Each stop's elevation and colour are animatable by index
    /// (`sky.gradient.<i>.elevation`, `.color`; M20).
    pub gradient: Vec<GradientStop>,
    /// Transparent background (M12): camera rays that reach the sky get alpha 0 (bounces
    /// still see the sky, so it keeps lighting the scene). Path tracer and preview; PNG and
    /// ProRes 4444 keep the alpha. Not animatable.
    pub transparent: bool,
    /// [`SkyKind::Hdri`], [`SkyKind::Skybox`]: the images and how they sit round the world
    /// (`[sky.map]`).
    pub map: SkyMap,
}

/// A game-style cloud layer (M12 task 8): the pack's `environment/clouds.png` laid flat,
/// each opaque texel a box `size` × `size` blocks across and `size / 3` high, translucent
/// white, repeating up to [`CLOUD_RANGE`] blocks round the camera. Path tracer (lit, casting
/// shadows), preview (flat boxes behind the world) and shader packs (`gbuffers_clouds`, M19
/// task 5b). Off in new projects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clouds {
    /// Draw them. Not animatable.
    pub enabled: bool,
    /// World y of the boxes' bottoms.
    pub height: f32,
    /// Blocks per texel across (12 in the game); the boxes are a third as high. At least
    /// [`MIN_CLOUD_SIZE`]. Not animatable.
    pub size: f32,
    /// World x of the texture's corner: keying it makes the clouds drift.
    pub offset_x: f32,
    /// World z of the texture's corner.
    pub offset_z: f32,
}

impl Default for Clouds {
    fn default() -> Self {
        Self {
            enabled: false,
            height: 192.0,
            size: 12.0,
            offset_x: 0.0,
            offset_z: 0.0,
        }
    }
}

/// Rain and snow (M19 task 5c, ADR 0043): how hard it rains. Only shader packs draw it, as
/// `rainStrength` / `wetness`, a darker sky and `gbuffers_weather` streaks (snow in cold
/// biomes); the preview and the path tracer ignore it. Clear in new projects.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Weather {
    /// 0 (clear) to 1 (full rain); read through [`Weather::rain`]. Animatable.
    pub rain: f32,
}

impl Weather {
    /// The rain strength, clamped to 0–1 (0 when not a number).
    pub fn rain(&self) -> f32 {
        if self.rain.is_nan() {
            0.0
        } else {
            self.rain.clamp(0.0, 1.0)
        }
    }
}

impl Clouds {
    /// Blocks per texel across, at least [`MIN_CLOUD_SIZE`].
    pub fn cell_size(&self) -> f32 {
        if self.size.is_finite() {
            self.size.max(MIN_CLOUD_SIZE)
        } else {
            12.0
        }
    }

    /// Height of a box: a third of [`Clouds::cell_size`] (4 blocks in the game).
    pub fn thickness(&self) -> f32 {
        self.cell_size() / 3.0
    }
}

/// Smallest [`Clouds::size`].
pub const MIN_CLOUD_SIZE: f32 = 1.0;

/// How far round the camera (horizontally, in blocks) the clouds reach.
pub const CLOUD_RANGE: f32 = 2048.0;

/// The night sky (M12 task 10): the moon, opposite the sun, lights the scene once the sun
/// is below the horizon; stars fade in as the sun goes from −6° to −12°. Path tracer only
/// (shader packs get `moonPhase`). `moon` and `stars` are animatable (M20); `phase` isn't.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Night {
    /// Moonlight as a multiple of the default (a full moon gives 1/400 of the sun's
    /// light). Also scales the faint night-sky glow. `0` = no moon.
    pub moon: f32,
    /// Star brightness as a multiple of the default. `0` = no stars.
    pub stars: f32,
    /// Moon phase with [`SunMode::Manual`], Minecraft's numbering: 0 full, 1 waning
    /// gibbous, 2 last quarter, 3 waning crescent, 4 new, 5 waxing crescent, 6 first
    /// quarter, 7 waxing gibbous. [`SunMode::Time`] takes it from the date instead (see
    /// [`Scene::moon_phase`]).
    pub phase: u8,
}

impl Default for Night {
    fn default() -> Self {
        Self {
            moon: 1.0,
            stars: 1.0,
            phase: 0,
        }
    }
}

/// Number of moon phases ([`Night::phase`] is below it).
pub const MOON_PHASES: u8 = 8;

/// An image sky (M12): the file and its orientation. `yaw` is animatable, and since M20
/// `pitch` and `roll` too.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkyMap {
    /// The image (`.hdr`, `.exr`; or a PNG), relative to the project folder (imported
    /// maps live in `sky/`) or absolute. Empty = none.
    pub path: String,
    /// How the image maps to directions.
    pub projection: MapProjection,
    /// [`SkyKind::Skybox`]: the six face images (paths like [`SkyMap::path`]), in
    /// [`SKYBOX_FACES`] order. Each is seen from inside the cube with the sky's up at the
    /// top (the up and down faces continue the north face: up's bottom edge meets north's
    /// top).
    pub faces: [String; 6],
    /// Degrees the map turns clockwise seen from above: 90 puts its centre in the east.
    pub yaw: f32,
    /// Degrees the map's centre tilts up.
    pub pitch: f32,
    /// Degrees the map rolls about its centre's direction.
    pub roll: f32,
    /// Mirror the map left to right.
    pub mirror: bool,
}

impl Default for SkyMap {
    fn default() -> Self {
        Self {
            path: String::new(),
            projection: MapProjection::Equirectangular,
            faces: Default::default(),
            yaw: 0.0,
            pitch: 0.0,
            roll: 0.0,
            mirror: false,
        }
    }
}

/// The skybox faces in [`SkyMap::faces`] order: `(direction it faces, name)`; the names are
/// the file names "Choose folder…" looks for, with `right left top bottom front back` as
/// another set in the same order.
pub const SKYBOX_FACES: [(&str, &str); 6] = [
    ("east (+x)", "px"),
    ("west (−x)", "nx"),
    ("up (+y)", "py"),
    ("down (−y)", "ny"),
    ("south (+z)", "pz"),
    ("north (−z)", "nz"),
];

/// How an image sky maps to directions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MapProjection {
    /// Longitude across (centre column = the map's centre direction, east to its right),
    /// latitude down (top row straight up): a 2:1 panorama.
    #[default]
    Equirectangular,
    /// A light probe: the whole sphere in a disc, the centre looking at the map's centre
    /// direction, the rim straight behind; the distance from the centre grows with the
    /// angle (Debevec's angular map).
    Angular,
}

/// One colour of a gradient sky.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GradientStop {
    /// Degrees above the horizon, −90 (straight down) to 90 (straight up).
    pub elevation: f32,
    /// Linear RGB radiance.
    pub color: Vec3,
}

impl Default for GradientStop {
    fn default() -> Self {
        Self {
            elevation: 0.0,
            color: Vec3::ONE,
        }
    }
}

/// Fewest stops a gradient sky keeps.
pub const MIN_GRADIENT_STOPS: usize = 2;
/// Most stops a gradient sky keeps.
pub const MAX_GRADIENT_STOPS: usize = 8;

/// The gradient a new gradient sky starts with: a pale horizon under a blue zenith.
pub fn default_gradient() -> Vec<GradientStop> {
    vec![
        GradientStop {
            elevation: 0.0,
            color: Vec3::new(0.45, 0.55, 0.65),
        },
        GradientStop {
            elevation: 90.0,
            color: Vec3::new(0.1, 0.25, 0.6),
        },
    ]
}

impl Sky {
    /// The gradient's stops, sorted by elevation (clamped to ±90°), at most
    /// [`MAX_GRADIENT_STOPS`]; fewer than [`MIN_GRADIENT_STOPS`] give the default
    /// gradient. Engines read the gradient through this.
    pub fn gradient_stops(&self) -> Vec<GradientStop> {
        let mut stops: Vec<GradientStop> = self
            .gradient
            .iter()
            .filter(|s| s.elevation.is_finite() && s.color.is_finite())
            .map(|s| GradientStop {
                elevation: s.elevation.clamp(-90.0, 90.0),
                color: s.color.max(Vec3::ZERO),
            })
            .take(MAX_GRADIENT_STOPS)
            .collect();
        if stops.len() < MIN_GRADIENT_STOPS {
            return default_gradient();
        }
        stops.sort_by(|a, b| a.elevation.total_cmp(&b.elevation));
        stops
    }
}

/// The sky model (M12; see `docs/subsystems/path-tracer.md` → "Sky and sun").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkyKind {
    /// Preetham et al. 1999, the analytic daylight sky (the default for files from before
    /// M12): fades to black by 6° below the horizon.
    #[default]
    Preetham,
    /// Nishita-style single scattering through a Rayleigh, Mie and ozone atmosphere: real
    /// twilight colours.
    Nishita,
    /// One colour everywhere ([`Sky::color`]).
    Solid,
    /// Colours by elevation ([`Sky::gradient`]).
    Gradient,
    /// A high-dynamic-range image ([`Sky::map`]: an equirectangular or angular map).
    Hdri,
    /// Six face images of a cube round the world ([`SkyMap::faces`]).
    Skybox,
}

impl SkyKind {
    /// Every sky model, in UI order.
    pub const ALL: [SkyKind; 6] = [
        SkyKind::Nishita,
        SkyKind::Preetham,
        SkyKind::Hdri,
        SkyKind::Skybox,
        SkyKind::Solid,
        SkyKind::Gradient,
    ];

    /// Whether the sky is an image ([`Sky::map`]).
    pub fn is_image(self) -> bool {
        matches!(self, SkyKind::Hdri | SkyKind::Skybox)
    }

    /// Whether the sky comes from the atmosphere models (Preetham, Nishita), which have a
    /// night with moon and stars, rather than from a colour or an image.
    pub fn is_atmosphere(self) -> bool {
        matches!(self, SkyKind::Preetham | SkyKind::Nishita)
    }
}

/// Atmospheric height fog: extinction `density · e^(−height_falloff · (y − base_height))` per
/// block, thinning out above `base_height` and thickening below it, plus up to
/// [`MAX_FOG_LAYERS`] horizontal [`FogLayer`]s (M12 task 9) with the same colour and
/// anisotropy.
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
    /// Horizontal layers added to the height fog (`[[fog.layers]]`, M12 task 9); only the
    /// first [`MAX_FOG_LAYERS`] count. Each layer's height, thickness and density are
    /// animatable by index (`fog.layers.<i>.<field>`; M20).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<FogLayer>,
}

/// A horizontal fog layer (M12 task 9): extinction `density · e^(−((y − height) /
/// thickness)²)` per block, densest at `height` and falling to 1/e at `thickness` above and
/// below it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FogLayer {
    /// World y of the layer's middle.
    pub height: f32,
    /// Blocks from the middle to where the density is 1/e of it (at least
    /// [`MIN_FOG_LAYER_THICKNESS`]).
    pub thickness: f32,
    /// Extinction per block in the middle.
    pub density: f32,
}

impl Default for FogLayer {
    fn default() -> Self {
        Self {
            height: 64.0,
            thickness: 4.0,
            density: 0.05,
        }
    }
}

/// Most fog layers the engines use.
pub const MAX_FOG_LAYERS: usize = 4;

/// Smallest [`FogLayer::thickness`].
pub const MIN_FOG_LAYER_THICKNESS: f32 = 0.5;

/// Water (M13, `[water]`): the surface's waves, the colour and clarity of the water body,
/// scattering inside it (murk) and an endless water plane. A file without the table gets
/// [`Water::default`], the look from before M13 (still water, biome colour, clarity 8);
/// new projects start with [`WaveMode::Noise`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Water {
    /// How the surface moves. Not animatable.
    pub waves: WaveMode,
    /// Wave height in blocks (the noise's amplitude; it tilts the surface normal, the
    /// surface itself stays flat). At least 0.
    pub wave_height: f32,
    /// Waves per block of the largest wave (the noise frequency): 0.4 ≈ one wave every 2.5
    /// blocks. Clamped to [`MIN_WAVE_FREQUENCY`]–[`MAX_WAVE_FREQUENCY`].
    pub wave_frequency: f32,
    /// Where the water colour comes from. Not animatable.
    pub color_mode: WaterColorMode,
    /// [`WaterColorMode::Custom`]: the water colour (linear RGB, 0–1) everywhere.
    pub color: Vec3,
    /// Blocks of water after which light is filtered by the water colour once (the
    /// absorption distance). At least [`MIN_WATER_CLARITY`].
    pub clarity: f32,
    /// Scattering per block inside water (murky water, path tracer only); `0` = clear. At
    /// least 0.
    pub murk: f32,
    /// The endless water plane (`[water.plane]`).
    pub plane: WaterPlane,
}

/// The endless water plane (M13 task 2): water at a set height out to the horizon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WaterPlane {
    /// Draw it. Not animatable.
    pub enabled: bool,
    /// World y of the top water block: the surface lies at the height a source block's
    /// top has, `height + 1 −` [`WATER_SOURCE_DROP`] (vanilla sea level: 62).
    pub height: f32,
    /// Only where no terrain is loaded (outside the detail area and the far terrain).
    /// Not animatable.
    pub outside_only: bool,
}

/// How far a water source's top lies below its block top, in blocks: 114/1024, the 1/9 of
/// the game rounded as the detail mesh stores it.
pub const WATER_SOURCE_DROP: f32 = 114.0 / 1024.0;

/// Smallest [`Water::wave_frequency`].
pub const MIN_WAVE_FREQUENCY: f32 = 0.01;

/// Largest [`Water::wave_frequency`].
pub const MAX_WAVE_FREQUENCY: f32 = 8.0;

/// Smallest [`Water::clarity`].
pub const MIN_WATER_CLARITY: f32 = 0.1;

/// The game's plains (and ocean) water colour, `#3F76E4`, as linear RGB.
pub const PLAINS_WATER_LINEAR: Vec3 = Vec3::new(0.049_707, 0.181_164, 0.775_822);

/// How the water surface moves (M13 task 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaveMode {
    /// A flat surface (the look from before M13; the default for older files).
    #[default]
    Still,
    /// Procedural noise normals that never repeat (new projects).
    Noise,
    /// The same noise wrapped to a tile [`WAVE_TILE`] waves across, so it repeats.
    Tiled,
}

impl WaveMode {
    /// Every mode, in UI order.
    pub const ALL: [WaveMode; 3] = [WaveMode::Noise, WaveMode::Tiled, WaveMode::Still];
}

/// Waves across one tile of [`WaveMode::Tiled`] (the noise lattice wraps after this many
/// cells of the largest wave).
pub const WAVE_TILE: u32 = 8;

/// Where the water colour comes from (M13 task 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaterColorMode {
    /// Each block's biome water colour, blended like the game's (M10); the water plane takes
    /// the plains colour.
    #[default]
    Biome,
    /// [`Water::color`] everywhere.
    Custom,
}

impl Default for Water {
    fn default() -> Self {
        Self {
            waves: WaveMode::Still,
            wave_height: 0.1,
            wave_frequency: 0.4,
            color_mode: WaterColorMode::Biome,
            color: PLAINS_WATER_LINEAR,
            clarity: 8.0,
            murk: 0.0,
            plane: WaterPlane::default(),
        }
    }
}

impl Default for WaterPlane {
    fn default() -> Self {
        Self {
            enabled: false,
            height: 62.0,
            outside_only: true,
        }
    }
}

impl Water {
    /// The wave height to use: 0 for [`WaveMode::Still`], else [`Water::wave_height`] made
    /// finite and at least 0.
    pub fn wave_amplitude(&self) -> f32 {
        if self.waves == WaveMode::Still || !self.wave_height.is_finite() {
            0.0
        } else {
            self.wave_height.max(0.0)
        }
    }

    /// [`Water::wave_frequency`] clamped to [`MIN_WAVE_FREQUENCY`]–[`MAX_WAVE_FREQUENCY`].
    pub fn frequency(&self) -> f32 {
        if self.wave_frequency.is_finite() {
            self.wave_frequency
                .clamp(MIN_WAVE_FREQUENCY, MAX_WAVE_FREQUENCY)
        } else {
            0.4
        }
    }

    /// [`Water::clarity`], at least [`MIN_WATER_CLARITY`].
    pub fn absorption_distance(&self) -> f32 {
        if self.clarity.is_finite() {
            self.clarity.max(MIN_WATER_CLARITY)
        } else {
            8.0
        }
    }

    /// [`Water::murk`], finite and at least 0.
    pub fn scattering(&self) -> f32 {
        if self.murk.is_finite() {
            self.murk.max(0.0)
        } else {
            0.0
        }
    }

    /// The custom colour clamped to 0–1, or `None` in [`WaterColorMode::Biome`].
    pub fn custom_color(&self) -> Option<Vec3> {
        (self.color_mode == WaterColorMode::Custom).then(|| self.color.clamp(Vec3::ZERO, Vec3::ONE))
    }

    /// The water plane's colour: the custom colour, or the plains colour.
    pub fn plane_color(&self) -> Vec3 {
        self.custom_color().unwrap_or(PLAINS_WATER_LINEAR)
    }
}

impl WaterPlane {
    /// World y of the plane's surface: `height + 1 −` [`WATER_SOURCE_DROP`].
    pub fn surface_y(&self) -> f32 {
        self.height + 1.0 - WATER_SOURCE_DROP
    }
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
    /// `(azimuth, altitude)` in degrees: as set, or from the place, date and time
    /// ([`SunMode::Time`]). Engines read this (or [`Sun::direction`]), never the two fields.
    pub fn position(&self) -> (f32, f32) {
        match self.mode {
            SunMode::Manual => (self.azimuth, self.altitude),
            SunMode::Time => {
                let date = solar::parse_date(&self.date)
                    .or_else(|| solar::parse_date(DEFAULT_DATE))
                    .expect("the default date parses");
                let (az, alt) = solar::position(
                    f64::from(self.latitude.clamp(-90.0, 90.0)),
                    f64::from(self.longitude),
                    date,
                    f64::from(self.time),
                );
                (az as f32, alt as f32)
            }
        }
    }

    /// Unit vector pointing towards the sun ([`Sun::position`]). Azimuth is measured
    /// clockwise from north (0 = north/−Z, 90 = east/+X); altitude is the angle above the
    /// horizon.
    pub fn direction(&self) -> Vec3 {
        let (azimuth, altitude) = self.position();
        let (az, alt) = (azimuth.to_radians(), altitude.to_radians());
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
            mode: SunMode::Manual,
            latitude: 45.0,
            longitude: 0.0,
            date: DEFAULT_DATE.to_owned(),
            time: 12.0,
            intensity: 1.0,
            angular_diameter: 0.53,
            seen_intensity: 1.0,
            draw_disc: true,
        }
    }
}

impl Default for Sky {
    fn default() -> Self {
        Self {
            model: SkyKind::Preetham,
            intensity: 1.0,
            seen_intensity: 1.0,
            turbidity: 3.0,
            color: Vec3::new(0.15, 0.3, 0.6),
            gradient: default_gradient(),
            transparent: false,
            map: SkyMap::default(),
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
            layers: Vec::new(),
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

    /// The moon phase, 0–7 (0 full, 4 new; see [`Night::phase`]): [`Night::phase`] with
    /// [`SunMode::Manual`], from the date and time ([`solar::moon_phase`]) with
    /// [`SunMode::Time`].
    pub fn moon_phase(&self) -> u8 {
        match self.sun.mode {
            SunMode::Manual => self.night.phase % MOON_PHASES,
            SunMode::Time => {
                let date = solar::parse_date(&self.sun.date)
                    .or_else(|| solar::parse_date(DEFAULT_DATE))
                    .expect("the default date parses");
                solar::moon_phase(
                    f64::from(self.sun.longitude),
                    date,
                    f64::from(self.sun.time),
                )
            }
        }
    }

    /// Whether `self` and `other` are equal apart from [`Scene::post`]: they need the same
    /// samples, only shown differently (M15).
    pub fn eq_except_post(&self, other: &Self) -> bool {
        if self.post == other.post {
            return self == other;
        }
        let mut a = self.clone();
        a.post = other.post;
        a == *other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn post_changes_dont_count_for_eq_except_post() {
        let a = Scene::default();
        let mut b = a.clone();
        b.post.tonemapper = Tonemapper::Agx;
        assert!(a.eq_except_post(&b) && a != b);
        b.camera.yaw += 1.0;
        assert!(!a.eq_except_post(&b));
        // Files without `[post]` keep ACES.
        let old = Scene::from_toml("[camera]\nyaw = 10.0\n").unwrap();
        assert_eq!(old.post.tonemapper, Tonemapper::Aces);
    }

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
                layers: Vec::new(),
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
    fn fog_layers_round_trip_and_are_left_out_when_empty() {
        let mut scene = Scene::default();
        assert!(
            !scene.to_toml().unwrap().contains("layers"),
            "no empty list written"
        );
        scene.fog.layers = vec![
            FogLayer::default(),
            FogLayer {
                height: 90.0,
                thickness: 10.0,
                density: 0.01,
            },
        ];
        let text = scene.to_toml().unwrap();
        assert!(text.contains("[[fog.layers]]"), "{text}");
        assert_eq!(Scene::from_toml(&text).unwrap(), scene);
        let s = Scene::from_toml("[[fog.layers]]\nheight = 70.0\n").unwrap();
        assert_eq!(
            s.fog.layers,
            vec![FogLayer {
                height: 70.0,
                ..FogLayer::default()
            }]
        );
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
        assert_eq!(scene.sky.model, SkyKind::Preetham, "files from before M12");
        assert_eq!(
            (
                scene.sun.seen_intensity,
                scene.sun.draw_disc,
                scene.sky.seen_intensity
            ),
            (1.0, true, 1.0)
        );
    }

    #[test]
    fn gradient_round_trips_and_is_cleaned_up() {
        let mut scene = Scene::default();
        scene.sky.model = SkyKind::Gradient;
        scene.sky.gradient = vec![
            GradientStop {
                elevation: 45.0,
                color: Vec3::new(0.1, 0.2, 0.3),
            },
            GradientStop {
                elevation: -20.0,
                color: Vec3::new(0.5, 0.4, 0.3),
            },
        ];
        let text = scene.to_toml().unwrap();
        assert!(text.contains("[[sky.gradient]]"), "{text}");
        assert_eq!(Scene::from_toml(&text).unwrap(), scene);
        let stops = scene.sky.gradient_stops();
        assert_eq!(stops[0].elevation, -20.0, "sorted");
        scene.sky.gradient.truncate(1);
        assert_eq!(
            scene.sky.gradient_stops(),
            default_gradient(),
            "too few stops"
        );
        scene.sky.gradient = vec![GradientStop::default(); 12];
        scene.sky.gradient[3].elevation = 400.0;
        let stops = scene.sky.gradient_stops();
        assert_eq!(stops.len(), MAX_GRADIENT_STOPS);
        assert_eq!(stops.last().unwrap().elevation, 90.0, "clamped");
    }

    #[test]
    fn sun_from_time_round_trips_and_drives_the_direction() {
        let mut scene = Scene::default();
        assert_eq!(scene.sun.position(), (135.0, 45.0), "manual by default");
        scene.sun.mode = SunMode::Time;
        scene.sun.latitude = 51.48;
        scene.sun.longitude = 0.0;
        scene.sun.date = "2026-06-21".to_owned();
        scene.sun.time = 12.0;
        let (az, alt) = scene.sun.position();
        assert!(
            (alt - 61.96).abs() < 0.2 && (az - 180.0).abs() < 2.0,
            "{az} {alt}"
        );
        let d = scene.sun.direction();
        assert!((d.y - alt.to_radians().sin()).abs() < 1e-5 && d.z > 0.9 * alt.to_radians().cos());
        let text = scene.to_toml().unwrap();
        assert!(text.contains("mode = \"time\"") && text.contains("date = \"2026-06-21\""));
        assert_eq!(Scene::from_toml(&text).unwrap(), scene);
        // A broken date falls back to the default one.
        scene.sun.date = "June".to_owned();
        let fallback = scene.sun.position();
        scene.sun.date = DEFAULT_DATE.to_owned();
        assert_eq!(fallback, scene.sun.position());
        let old = Scene::from_toml("[sun]\naltitude = 10.0\n").unwrap();
        assert_eq!(old.sun.mode, SunMode::Manual);
    }

    #[test]
    fn clouds_round_trip_and_stay_off_in_old_files() {
        let mut scene = Scene::default();
        assert!(!scene.clouds.enabled, "off by default");
        assert_eq!(scene.clouds.thickness(), 4.0);
        scene.clouds = Clouds {
            enabled: true,
            height: 150.0,
            size: 6.0,
            offset_x: 30.0,
            offset_z: -7.5,
        };
        let text = scene.to_toml().unwrap();
        assert!(
            text.contains("[clouds]") && text.contains("enabled = true"),
            "{text}"
        );
        assert_eq!(Scene::from_toml(&text).unwrap(), scene);
        scene.clouds.size = 0.0;
        assert_eq!(scene.clouds.cell_size(), MIN_CLOUD_SIZE);
        let old = Scene::from_toml("[sky]\nintensity = 1.0\n").unwrap();
        assert_eq!(old.clouds, Clouds::default());
    }

    #[test]
    fn weather_round_trips_clamps_and_is_clear_in_old_files() {
        let mut scene = Scene::default();
        assert_eq!(scene.weather.rain(), 0.0, "clear by default");
        scene.weather.rain = 0.75;
        let text = scene.to_toml().unwrap();
        assert!(
            text.contains("[weather]") && text.contains("rain = 0.75"),
            "{text}"
        );
        assert_eq!(Scene::from_toml(&text).unwrap(), scene);
        for (raw, rain) in [(-1.0, 0.0), (2.0, 1.0), (f32::NAN, 0.0)] {
            assert_eq!(Weather { rain: raw }.rain(), rain, "{raw}");
        }
        let old = Scene::from_toml("[sky]\nintensity = 1.0\n").unwrap();
        assert_eq!(old.weather, Weather::default());
        // Keyable as `weather.rain`.
        let p = timeline::Property::WeatherRain;
        assert_eq!(p.path(), "weather.rain");
        assert_eq!(
            timeline::Property::ALL.iter().filter(|&&q| q == p).count(),
            1
        );
    }

    #[test]
    fn night_round_trips_and_the_phase_follows_the_mode() {
        let mut scene = Scene::default();
        assert_eq!(scene.night, Night::default());
        assert_eq!(scene.moon_phase(), 0, "full moon by default");
        scene.night = Night {
            moon: 2.0,
            stars: 0.5,
            phase: 6,
        };
        let text = scene.to_toml().unwrap();
        assert!(
            text.contains("[night]") && text.contains("phase = 6"),
            "{text}"
        );
        assert_eq!(Scene::from_toml(&text).unwrap(), scene);
        assert_eq!(scene.moon_phase(), 6);
        // From time: the date decides (2024-01-25 was a full moon, the 11th a new one).
        scene.sun.mode = SunMode::Time;
        scene.sun.date = "2024-01-25".to_owned();
        assert_eq!(scene.moon_phase(), 0);
        scene.sun.date = "2024-01-11".to_owned();
        assert_eq!(scene.moon_phase(), 4);
        let old = Scene::from_toml("[sun]\naltitude = 10.0\n").unwrap();
        assert_eq!(old.night, Night::default());
    }

    #[test]
    fn sky_model_round_trips() {
        let mut scene = Scene::default();
        scene.sky.model = SkyKind::Nishita;
        let text = scene.to_toml().unwrap();
        assert!(text.contains("model = \"nishita\""), "{text}");
        assert_eq!(Scene::from_toml(&text).unwrap(), scene);
        scene.sky.transparent = true;
        let text = scene.to_toml().unwrap();
        assert!(text.contains("transparent = true"), "{text}");
        assert_eq!(Scene::from_toml(&text).unwrap(), scene);
        let old = Scene::from_toml("[sky]\nintensity = 1.0\n").unwrap();
        assert!(!old.sky.transparent, "old files keep their sky");
        assert_eq!(old.sky.map, SkyMap::default());
        scene.sky.model = SkyKind::Hdri;
        scene.sky.map = SkyMap {
            path: "sky/studio.exr".to_owned(),
            projection: MapProjection::Angular,
            yaw: 90.0,
            pitch: -5.0,
            roll: 2.5,
            mirror: true,
            ..SkyMap::default()
        };
        let text = scene.to_toml().unwrap();
        assert!(text.contains("[sky.map]"), "{text}");
        assert!(text.contains("projection = \"angular\""), "{text}");
        assert_eq!(Scene::from_toml(&text).unwrap(), scene);
        scene.sky.model = SkyKind::Skybox;
        scene.sky.map.faces = ["px", "nx", "py", "ny", "pz", "nz"].map(|f| format!("sky/{f}.png"));
        let text = scene.to_toml().unwrap();
        assert!(text.contains("model = \"skybox\""), "{text}");
        assert_eq!(Scene::from_toml(&text).unwrap(), scene);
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

    #[test]
    fn the_clip_box_keeps_whole_blocks_and_round_trips() {
        let old = Scene::from_toml("[sun]\naltitude = 40.0\n").unwrap();
        assert_eq!(old.clip, Clip::default());
        assert!(!old.clip.enabled && old.clip.blocks().is_none());
        assert!(old.clip.keeps(IVec3::splat(1000)), "off keeps everything");
        // Corners in either order, rounded to whole blocks.
        let clip = Clip {
            enabled: true,
            min: Vec3::new(10.4, 80.0, -2.6),
            max: Vec3::new(-5.0, 60.5, 3.0),
        };
        assert_eq!(
            clip.blocks(),
            Some((IVec3::new(-5, 61, -3), IVec3::new(10, 80, 3)))
        );
        assert_eq!(
            clip.space(),
            Some((Vec3::new(-5.0, 61.0, -3.0), Vec3::new(11.0, 81.0, 4.0)))
        );
        assert!(clip.keeps(IVec3::new(-5, 61, 3)) && clip.keeps(IVec3::new(10, 80, -3)));
        assert!(!clip.keeps(IVec3::new(11, 70, 0)) && !clip.keeps(IVec3::new(0, 60, 0)));
        let scene = Scene {
            clip,
            ..Scene::default()
        };
        let text = scene.to_toml().unwrap();
        assert!(text.contains("[clip]\nenabled = true"), "{text}");
        assert_eq!(Scene::from_toml(&text).unwrap(), scene);
    }

    #[test]
    fn materials_round_trip_and_old_files_have_none() {
        let old = Scene::from_toml("[sun]\naltitude = 40.0\n").unwrap();
        assert!(old.materials.is_empty());
        assert_eq!(old.block_light, BlockLight::default());
        let mut scene = Scene::default();
        assert!(!scene.to_toml().unwrap().contains("materials"));
        scene.materials = MaterialOverride::new_project_defaults();
        scene.materials.push(MaterialOverride {
            emission: Some(2.0),
            smoothness: Some(0.8),
            metalness: Some(1.0),
            ..MaterialOverride::new(MaterialTarget::Block("minecraft:stone".into()))
        });
        scene.materials.push(MaterialOverride {
            subsurface: Some(0.3),
            ..MaterialOverride::new(MaterialTarget::Tag("minecraft:leaves".into()))
        });
        scene.block_light.strength = 2.5;
        let text = scene.to_toml().unwrap();
        assert!(text.contains("target = \"group:glass\""), "{text}");
        assert!(text.contains("target = \"#minecraft:leaves\""), "{text}");
        assert!(
            !text.contains("emission = 0"),
            "unset fields left out: {text}"
        );
        assert_eq!(Scene::from_toml(&text).unwrap(), scene);
        // Ids without a namespace read as minecraft.
        let s = Scene::from_toml("[[materials]]\ntarget = \"stone\"\nemission = 1.0\n").unwrap();
        assert_eq!(
            s.materials[0].target,
            MaterialTarget::Block("minecraft:stone".into())
        );
        assert!(Scene::from_toml("[[materials]]\ntarget = \"group:nope\"\n").is_err());
    }

    #[test]
    fn water_round_trips_and_old_files_keep_still_water() {
        let old = Scene::from_toml("[sun]\naltitude = 10.0\n").unwrap();
        assert_eq!(old.water, Water::default());
        assert_eq!(old.water.waves, WaveMode::Still);
        assert_eq!(old.water.wave_amplitude(), 0.0);
        assert_eq!(old.water.absorption_distance(), 8.0);
        assert!(!old.water.plane.enabled);

        let mut scene = Scene::default();
        scene.water.waves = WaveMode::Tiled;
        scene.water.color_mode = WaterColorMode::Custom;
        scene.water.color = Vec3::new(0.1, 0.4, 0.2);
        scene.water.murk = 0.2;
        scene.water.plane.enabled = true;
        scene.water.plane.outside_only = false;
        let text = scene.to_toml().unwrap();
        assert!(
            text.contains("[water]") && text.contains("waves = \"tiled\""),
            "{text}"
        );
        assert!(text.contains("[water.plane]"), "{text}");
        assert_eq!(Scene::from_toml(&text).unwrap(), scene);
    }

    #[test]
    fn water_values_are_cleaned_up() {
        let mut w = Water {
            waves: WaveMode::Noise,
            wave_height: -1.0,
            wave_frequency: 100.0,
            clarity: 0.0,
            murk: f32::NAN,
            ..Water::default()
        };
        assert_eq!(w.wave_amplitude(), 0.0);
        assert_eq!(w.frequency(), MAX_WAVE_FREQUENCY);
        assert_eq!(w.absorption_distance(), MIN_WATER_CLARITY);
        assert_eq!(w.scattering(), 0.0);
        assert_eq!(w.custom_color(), None);
        assert_eq!(w.plane_color(), PLAINS_WATER_LINEAR);
        w.color_mode = WaterColorMode::Custom;
        w.color = Vec3::new(2.0, -1.0, 0.5);
        assert_eq!(w.custom_color(), Some(Vec3::new(1.0, 0.0, 0.5)));
        // Plains water #3F76E4 in linear RGB.
        let srgb = |c: f32| ((c / 255.0 + 0.055) / 1.055).powf(2.4);
        let plains = Vec3::new(srgb(63.0), srgb(118.0), srgb(228.0));
        assert!(
            (plains - PLAINS_WATER_LINEAR).abs().max_element() < 1e-5,
            "{plains}"
        );
        // A source block's top: 62 + 910/1024.
        assert_eq!(WaterPlane::default().surface_y(), 62.0 + 910.0 / 1024.0);
    }
}
