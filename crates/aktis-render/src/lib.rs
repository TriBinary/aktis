//! Shared GPU layer for Aktis.
//!
//! Responsibilities (see `docs/subsystems/render-core.md`):
//! - Own the wgpu device and queue (shared with the egui viewport).
//! - Define the [`RenderEngine`] trait that both engines implement.
//! - Mesh world data on the CPU ([`mesh`]), upload it to the GPU, read rendered images back
//!   and save them ([`export`]).

pub mod camera;
pub mod export;
pub mod fog;
pub mod mesh;
pub mod preview;
pub mod readback;
pub mod textures;

use aktis_scene::Scene;

/// The wgpu device and queue used by every engine.
#[derive(Debug, Clone)]
pub struct GpuContext {
    /// Logical GPU device.
    pub device: wgpu::Device,
    /// Command queue for `device`.
    pub queue: wgpu::Queue,
}

/// Everything an engine needs to produce one frame or one progressive pass.
#[derive(Debug)]
pub struct FrameInput<'a> {
    /// The scene to render.
    pub scene: &'a Scene,
    /// Output resolution in pixels (width, height).
    pub resolution: (u32, u32),
}

/// Errors produced by render engines.
#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    /// The engine needs data that has not been uploaded yet (e.g. no world loaded).
    #[error("missing input: {0}")]
    MissingInput(&'static str),
    /// The feature is part of the roadmap but not implemented yet.
    #[error("not implemented yet: {0}")]
    NotImplemented(&'static str),
    /// The device can't hold the data (e.g. too many texture array layers).
    #[error("GPU limit exceeded: {what} needs {needed}, the device allows {available}")]
    DeviceLimit {
        /// What hit the limit.
        what: &'static str,
        /// Amount required.
        needed: u64,
        /// Device limit.
        available: u64,
    },
    /// A GPU operation failed (mapping, polling).
    #[error("GPU error: {0}")]
    Gpu(String),
}

/// An engine's current output image, ready to show in the UI.
#[derive(Debug, Clone)]
pub struct EngineOutput {
    /// View of the output colour texture for display: sRGB-encoded values in a non-sRGB
    /// format (`Rgba8Unorm`), so samplers return them undecoded, which is what egui expects.
    pub view: wgpu::TextureView,
    /// The output texture itself (`Rgba8*`, `COPY_SRC`), for readback and export
    /// ([`export::save_png`]).
    pub texture: wgpu::Texture,
    /// Size in pixels.
    pub size: (u32, u32),
    /// Changes whenever the texture is recreated (e.g. on resize), so the UI knows to
    /// re-register it.
    pub generation: u64,
}

/// How far a progressive engine's accumulation has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// Samples per pixel accumulated so far.
    pub samples: u32,
    /// Samples per pixel at which the image counts as finished.
    pub target: u32,
}

impl Progress {
    /// The target has been reached; further passes aren't needed.
    pub fn is_done(&self) -> bool {
        self.samples >= self.target
    }
}

/// A rendering backend: the rasterized preview, the path tracer and the shader-pack engine.
///
/// Two kinds exist:
/// - **One-shot** engines ([`RenderEngine::progress`] returns `None`): each `render` call
///   produces a finished frame.
/// - **Progressive** engines (`progress` returns `Some`): each `render` call adds one sample
///   pass to an accumulation for the current input. The caller calls [`RenderEngine::reset`]
///   whenever the input (scene, resolution, world) changes, and keeps calling `render` until
///   [`Progress::is_done`].
/// - **Real-time with warm-up** ([`RenderEngine::warm_up`] returns `Some`): each `render`
///   call produces a finished frame, but temporal effects need several frames of a still
///   view to settle. The caller renders every frame while the input changes, calls
///   [`RenderEngine::reset`] when it changed, and keeps rendering a still view until the
///   warm-up is done.
pub trait RenderEngine {
    /// Human-readable engine name shown in the UI.
    fn name(&self) -> &'static str;

    /// Renders one frame (or one progressive sample pass) for `input`. The output texture
    /// is (re)created at `input.resolution` when the size changes.
    fn render(&mut self, gpu: &GpuContext, input: &FrameInput<'_>) -> Result<(), RenderError>;

    /// The latest output image, if the engine has rendered one.
    fn output(&self) -> Option<EngineOutput> {
        None
    }

    /// Progressive engines: discards the accumulated samples, so the next `render` starts a
    /// new image. One-shot engines ignore it (the default).
    fn reset(&mut self) {}

    /// Progressive engines: samples accumulated and the target. `None` (the default) marks a
    /// one-shot engine.
    fn progress(&self) -> Option<Progress> {
        None
    }

    /// Real-time engines with a warm-up: frames rendered for the current input since the
    /// last [`RenderEngine::reset`], and how many a still view needs. `None` (the default)
    /// for other engines.
    fn warm_up(&self) -> Option<Progress> {
        None
    }
}
