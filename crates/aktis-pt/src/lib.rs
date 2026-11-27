//! Aktis path-tracing engine.
//!
//! Progressive, physically based rendering in wgpu compute shaders. Rays are traced through
//! the preview's quads sorted into a brick grid ([`accel`], ADR 0007); see
//! `docs/subsystems/path-tracer.md`.

pub mod accel;
mod engine;

pub use engine::{PathTracer, PtStats};

/// Path-tracer settings.
#[derive(Debug, Clone, PartialEq)]
pub struct PathTracerSettings {
    /// Samples per pixel to accumulate before the render counts as finished.
    pub target_spp: u32,
    /// Maximum ray bounces.
    pub max_bounces: u32,
}

impl Default for PathTracerSettings {
    fn default() -> Self {
        Self {
            target_spp: 256,
            max_bounces: 5,
        }
    }
}
