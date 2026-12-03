//! Aktis path-tracing engine.
//!
//! Progressive, physically based rendering in wgpu compute shaders. Rays are traced through
//! the preview's quads sorted into a brick grid ([`accel`], ADR 0007); see
//! `docs/subsystems/path-tracer.md`.

pub mod accel;
pub mod brdf;
pub mod color;
pub mod denoise;
mod engine;
pub mod far;
pub mod lens;
pub mod lights;
pub mod shading;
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
    /// debug views show the maps either way.
    pub pbr: bool,
    /// Sample glowing quads as lights (shadow rays with MIS, ADR 0012). Off, they light the
    /// scene only when bounces hit them: same image on average, much noisier. For tests and
    /// comparisons; not in the app's UI.
    pub light_sampling: bool,
}

impl Default for PathTracerSettings {
    fn default() -> Self {
        Self {
            view: PtView::Path,
            target_spp: 256,
            max_bounces: 5,
            pbr: true,
            light_sampling: true,
        }
    }
}
