//! Aktis path-tracing engine.
//!
//! Progressive, physically based rendering in wgpu compute shaders. Rays are traced through
//! the preview's quads sorted into a brick grid ([`accel`], ADR 0007); see
//! `docs/subsystems/path-tracer.md`.

pub mod accel;
pub mod adaptive;
pub mod brdf;
pub mod color;
pub mod denoise;
pub mod dump;
mod engine;
pub mod far;
pub mod lens;
pub mod lights;
pub mod materials;
pub mod passes;
pub mod props;
pub mod shading;
pub mod temporal;
pub mod tiles;
pub mod timer;
pub mod water;

/// The daylight skies, shared with the preview (moved to `aktis-render` in M12).
pub use aktis_render::sky;

pub use engine::{Features, MAX_PIXELS_PER_DISPATCH, PathTracer, PtStats, band_rows};

/// What the path tracer shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PtView {
    /// Path-traced lighting: sun with shadows, sky, diffuse bounces; accumulates samples.
    #[default]
    Path,
    /// Debug: the preview's colours, traced (one pass), to check geometry against the preview.
    Albedo,
    /// Debug: the LabPBR `_n` texel of the first surface, shown as stored (RGB = normal x, y
    /// and AO), one pass. Surfaces without a map show the default (128, 128, 255).
    NormalMap,
    /// Debug: the LabPBR `_s` texel of the first surface, shown as stored (RGB = smoothness,
    /// F0/metal, porosity/SSS), one pass. Surfaces without a map show (0, 0, 0).
    SpecularMap,
    /// Debug: the denoiser's albedo feature (first-hit reflectance, see [`Features`]),
    /// accumulated like the path view.
    AlbedoAov,
    /// Debug: the denoiser's normal feature (first-hit shading normal in world space, shown as
    /// `n × 0.5 + 0.5`, not sRGB-encoded), accumulated like the path view.
    NormalAov,
}

impl PtView {
    /// Whether the view accumulates samples (the path view and the AOV views; the other debug
    /// views take one pass).
    pub fn is_progressive(self) -> bool {
        matches!(self, PtView::Path | PtView::AlbedoAov | PtView::NormalAov)
    }
}

/// How glowing blocks are sampled as lights (M14 task 5; Chunky's emitter sampling
/// strategies, behaviour read only).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum LightMode {
    /// No light samples: glowing blocks light the scene only when bounces hit them.
    None,
    /// One shadow ray per shading point, to a point on one quad of one light block (picked
    /// from the light grid).
    #[default]
    One,
    /// A shadow ray to every quad of one light block.
    OneBlock,
    /// A shadow ray to every glowing quad (slow with many lights).
    All,
}

impl LightMode {
    /// Every mode, in UI order.
    pub const ALL: [LightMode; 4] = [
        LightMode::None,
        LightMode::One,
        LightMode::OneBlock,
        LightMode::All,
    ];

    /// The code the shader reads (`frame.lights.w`).
    pub fn code(self) -> u32 {
        match self {
            LightMode::None => 0,
            LightMode::One => 1,
            LightMode::OneBlock => 2,
            LightMode::All => 3,
        }
    }
}

/// How the sun (or moon) is sampled (M14 task 6; Chunky's sun sampling strategies,
/// behaviour read only).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SunMode {
    /// Shadow rays only; bounces that reach the disk add nothing (without PBR), refraction
    /// is ignored by shadow rays (no caustics).
    #[default]
    Fast,
    /// Shadow rays and bounces that reach the disk, combined by MIS (also without PBR).
    Importance,
    /// Like importance, but water and refractive glass block the shadow rays and paths that
    /// refract on their way to the disk count it: caustics, with more noise.
    HighQuality,
}

impl SunMode {
    /// Every mode, in UI order.
    pub const ALL: [SunMode; 3] = [SunMode::Fast, SunMode::Importance, SunMode::HighQuality];

    /// The code the shader reads (`frame.config2.x`).
    pub fn code(self) -> u32 {
        match self {
            SunMode::Fast => 0,
            SunMode::Importance => 1,
            SunMode::HighQuality => 2,
        }
    }
}

/// Default light-grid cell size in blocks.
pub const DEFAULT_LIGHT_CELL: u32 = 8;
/// Light-grid cell sizes the settings allow.
pub const LIGHT_CELL_RANGE: std::ops::RangeInclusive<u32> = 2..=32;
/// Largest transmissivity cap.
pub const MAX_TRANSMISSIVITY_CAP: f32 = 3.0;

/// Path-tracer settings. Changing them requires a reset (the app invalidates the viewport).
#[derive(Debug, Clone, PartialEq)]
pub struct PathTracerSettings {
    /// What to show.
    pub view: PtView,
    /// Samples per pixel to accumulate before the render counts as finished.
    pub target_spp: u32,
    /// Maximum diffuse bounces after the first hit (0 = direct light only).
    pub max_bounces: u32,
    /// Use the LabPBR maps (normal mapping, specular materials, emission maps) in the path
    /// view, when the world has them. Off renders exactly like a world without maps; the map
    /// debug views show the maps either way. Material overrides apply either way.
    pub pbr: bool,
    /// How glowing blocks are sampled as lights (ADR 0012, ADR 0029). [`LightMode::None`]
    /// lights the scene only when bounces hit them: same image on average, much noisier.
    pub light_mode: LightMode,
    /// Light-grid cell size in blocks ([`LIGHT_CELL_RANGE`]); 0 = no grid, every pick from
    /// the global list (for tests and comparisons; not in the app's UI).
    pub light_cell: u32,
    /// How the sun is sampled.
    pub sun_mode: SunMode,
    /// How much brighter than its tint coloured refractive glass may let light through:
    /// 1–[`MAX_TRANSMISSIVITY_CAP`] (1 = the tint as is).
    pub transmissivity_cap: f32,
    /// Render passes (M15 task 3): also accumulate sun, sky and block light, emission and
    /// depth as layers (see [`passes`]), so the light groups can be mixed afterwards and
    /// saved as EXR layers. Off by default: 5× the accumulation memory.
    pub passes: bool,
    /// What the path view shows with [`Self::passes`] on (M21 task 10): the image or one
    /// light pass. Only redraws the samples; ignored without passes.
    pub show: passes::Show,
    /// Adaptive sampling (M15 task 7, [`adaptive`]): pixels stop getting samples once their
    /// noise is below [`Self::noise`]; [`Self::target_spp`] is then the most a pixel gets.
    pub adaptive: bool,
    /// Adaptive sampling's noise threshold: relative standard error of a pixel's mean
    /// luminance ([`adaptive::NOISE_RANGE`]).
    pub noise: f32,
}

impl Default for PathTracerSettings {
    fn default() -> Self {
        Self {
            view: PtView::Path,
            target_spp: 256,
            max_bounces: 5,
            pbr: true,
            light_mode: LightMode::One,
            light_cell: DEFAULT_LIGHT_CELL,
            sun_mode: SunMode::Fast,
            transmissivity_cap: 1.0,
            passes: false,
            show: passes::Show::Image,
            adaptive: false,
            noise: adaptive::DEFAULT_NOISE,
        }
    }
}
