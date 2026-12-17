//! Shared GPU layer for Aktis.
//!
//! Responsibilities (see `docs/subsystems/render-core.md`):
//! - Own the wgpu device and queue (shared with the egui viewport).
//! - Define the [`RenderEngine`] trait that both engines implement.
//! - Mesh world data on the CPU ([`mesh`]), upload it to the GPU, read rendered images back
//!   and save them ([`export`]).

pub mod camera;
pub mod cube_view;
pub mod export;
pub mod fog;
pub mod lod;
pub mod map;
pub mod mesh;
pub mod path_overlay;
pub mod pool;
pub mod preview;
pub mod readback;
pub mod sky;
pub mod textures;
pub mod tonemap;
pub mod water;

use aktis_scene::{Camera, Scene};

/// Camera snapshots across an open shutter for motion blur (M11 task 8, ADR 0025): the app
/// evaluates the timeline at this many evenly spaced times and passes the cameras in
/// [`FrameInput::shutter`].
pub const SHUTTER_SAMPLES: usize = 8;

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
    /// Time of this frame: [`FrameClock::STILL`] for a still image, or an animation frame.
    pub clock: FrameClock,
    /// Motion blur (M11): the camera at [`SHUTTER_SAMPLES`] evenly spaced times while the
    /// shutter is open, first to last; empty for none. The path tracer gives each sample a
    /// random time and interpolates between neighbours (only the camera's placement moves:
    /// lens, field of view and the rest come from `scene`); it ignores snapshots that are
    /// all the same, so a still camera renders exactly as without. The preview and shader
    /// packs ignore them.
    pub shutter: &'a [Camera],
}

impl<'a> FrameInput<'a> {
    /// A still image of `scene` at `resolution` ([`FrameClock::STILL`]).
    pub fn still(scene: &'a Scene, resolution: (u32, u32)) -> Self {
        Self {
            scene,
            resolution,
            clock: FrameClock::STILL,
            shutter: &[],
        }
    }
}

/// When a frame happens (ADR 0018): engines read time from here, never from the timeline.
///
/// The path tracer mixes `frame` into its random seed (each animation frame gets its own
/// noise); shader packs use `time` for `frameTimeCounter`, `delta` for `frameTime`, and keep
/// the previous frame's matrices when `frame` follows the last one. The preview ignores it.
/// An engine doesn't reset itself when the clock changes: the caller resets it, as for a
/// scene change.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameClock {
    /// Seconds since the start of the animation (0 for a still).
    pub time: f64,
    /// Seconds per frame (1/60 for a still, 1/fps in an animation).
    pub delta: f32,
    /// Frame index from 0 in an animation; `None` for a still.
    pub frame: Option<u32>,
}

impl FrameClock {
    /// A still image: time 0, 60 fps, no frame index (today's behaviour).
    pub const STILL: Self = Self {
        time: 0.0,
        delta: 1.0 / 60.0,
        frame: None,
    };

    /// Frame `frame` of an animation at `fps` frames per second (at least 1).
    pub fn animation(frame: u32, fps: u32) -> Self {
        let fps = fps.max(1);
        Self {
            time: f64::from(frame) / f64::from(fps),
            delta: 1.0 / fps as f32,
            frame: Some(frame),
        }
    }

    /// Whether this frame directly follows `previous` (consecutive animation frames).
    pub fn follows(&self, previous: Option<u32>) -> bool {
        matches!((previous, self.frame), (Some(p), Some(f)) if p.checked_add(1) == Some(f))
    }
}

impl Default for FrameClock {
    fn default() -> Self {
        Self::STILL
    }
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
    /// The GPU ran out of memory for an allocation ([`catch_out_of_memory`]).
    #[error("out of GPU memory: {0}")]
    OutOfMemory(String),
}

/// Runs `f` inside a wgpu out-of-memory error scope: an allocation the GPU can't make
/// (e.g. a world's vertex buffers) comes back as [`RenderError::OutOfMemory`] instead of
/// reaching the device's uncaptured-error handler, which would end the app (M8 task 3,
/// ADR 0020). The scope covers only this thread's calls.
pub fn catch_out_of_memory<T>(
    device: &wgpu::Device,
    f: impl FnOnce() -> T,
) -> Result<T, RenderError> {
    let scope = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let value = f();
    match pollster::block_on(scope.pop()) {
        Some(e) => Err(RenderError::OutOfMemory(e.to_string())),
        None => Ok(value),
    }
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
    /// Samples per pixel accumulated so far (with adaptive sampling: passes traced, the
    /// most any pixel has).
    pub samples: u32,
    /// Samples per pixel at which the image counts as finished (with adaptive sampling: the
    /// most a pixel gets).
    pub target: u32,
    /// With adaptive sampling (M15 task 7): the pixels that need no more samples, as last
    /// counted.
    pub converged: Option<Converged>,
}

impl Progress {
    /// The target has been reached, or every pixel has converged; further passes aren't
    /// needed.
    pub fn is_done(&self) -> bool {
        self.samples >= self.target || self.converged.is_some_and(|c| c.all())
    }
}

/// How many pixels of an adaptively sampled image are done (M15 task 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Converged {
    /// Pixels below the noise threshold.
    pub done: u32,
    /// Pixels in the image.
    pub pixels: u32,
}

impl Converged {
    /// Every pixel is done.
    pub fn all(&self) -> bool {
        self.done >= self.pixels
    }

    /// The share of pixels done, 0–1.
    pub fn fraction(&self) -> f32 {
        if self.pixels == 0 {
            1.0
        } else {
            self.done as f32 / self.pixels as f32
        }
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

    /// Progressive engines: shows the current image with `scene`'s post settings
    /// ([`aktis_scene::Scene::post`] and the exposure) without new samples, if they changed
    /// (M15). Others ignore it (the default): they render the new look on their next frame.
    fn apply_post(&mut self, _gpu: &GpuContext, _scene: &Scene) {}

    /// Progressive engines: stop adding samples at `limit` for now (fewer than the target),
    /// or `None` to go on to the target. The viewport's preview renders a few samples this
    /// way until the user asks for the full render (ADR 0056). Others ignore it (the
    /// default).
    fn set_sample_limit(&mut self, _limit: Option<u32>) {}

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

    /// Gives the engine what it needs to draw the scene's props (M17 task 4, ADR 0037):
    /// from then on each `render` meshes `input.scene.props` when they change and draws
    /// them beside the world. `None` drops the props. Engines without props ignore it (the
    /// default).
    fn set_prop_source(&mut self, _source: Option<mesh::PropSource>) {}
}

#[cfg(test)]
mod clock_tests {
    use super::*;

    #[test]
    fn frame_clock() {
        assert_eq!(FrameClock::default(), FrameClock::STILL);
        let c = FrameClock::animation(45, 30);
        assert_eq!((c.time, c.frame), (1.5, Some(45)));
        assert!((c.delta - 1.0 / 30.0).abs() < 1e-9);
        assert!(c.follows(Some(44)));
        assert!(!c.follows(Some(45)) && !c.follows(Some(43)) && !c.follows(None));
        assert!(!FrameClock::STILL.follows(Some(0)));
        assert!(!FrameClock::animation(0, 30).follows(Some(u32::MAX)));
        assert_eq!(FrameClock::animation(3, 0).delta, 1.0, "fps clamped to 1");
    }
}
