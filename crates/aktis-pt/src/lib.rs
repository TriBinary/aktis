//! Aktis path-tracing engine.
//!
//! Progressive, physically based rendering in wgpu compute shaders. Rays are traced through
//! the preview's quads sorted into a brick grid ([`accel`], ADR 0007); see
//! `docs/subsystems/path-tracer.md`.

pub mod accel;
pub mod color;
mod engine;
pub mod sky;

pub use engine::{MAX_PIXELS_PER_DISPATCH, PathTracer, PtStats, band_rows};

/// What the path tracer shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PtView {
    /// Path-traced lighting: sun with shadows, sky, diffuse bounces; accumulates samples.
    #[default]
    Path,
    /// Debug: the preview's colours, traced (one pass), to check geometry against the preview.
    Albedo,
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
}

impl Default for PathTracerSettings {
    fn default() -> Self {
        Self {
            view: PtView::Path,
            target_spp: 256,
            max_bounces: 5,
        }
    }
}
