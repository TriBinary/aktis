//! Render jobs (M7 task 9a): what a job renders (a snapshot taken when it starts), where its
//! frames go, and its progress. The GPU work is in [`crate::job_runner`]. Behaviour:
//! `docs/subsystems/app.md` → "Render jobs".

use crate::strings::{fill, tr};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

use aktis_render::FrameClock;
use aktis_render::export::ImageFormat;
use aktis_scene::Scene;
use aktis_scene::timeline::Timeline;
use serde::{Deserialize, Serialize};

use crate::project_file::EngineChoice;

/// Fewest digits in a frame number (`_0001`).
pub const MIN_DIGITS: usize = 4;

/// Animation or still.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum JobKind {
    /// Every frame from in to out, as a PNG sequence.
    Animation,
    /// The frame at the playhead, as one PNG.
    Still,
}

/// Where the frames go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum JobTarget {
    /// `<dir>/<name>_0001.png`… (animations).
    Sequence {
        /// The folder.
        dir: PathBuf,
        /// File name before the frame number.
        name: String,
    },
    /// One file (stills).
    File(PathBuf),
}

/// Path-tracer settings a job renders with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PtJobSettings {
    /// Samples per pixel per frame.
    pub spp: u32,
    /// Bounces.
    pub bounces: u32,
    /// LabPBR maps.
    pub pbr: bool,
    /// Denoise each frame (builds with OIDN).
    pub denoise: bool,
    /// Blend each denoised frame with the previous one (animations; M20 task 5).
    pub temporal_denoise: bool,
    /// Light and sun sampling (M14).
    pub lighting: crate::pt_panel::Lighting,
}

/// How a job's frames are written (M15).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameOutput {
    /// The file format of each frame.
    pub format: ImageFormat,
    /// Path tracer: also write each frame as an EXR next to it (`0004.png` → `0004.exr`;
    /// an Image project's renders, M15 answer 9).
    pub exr_copy: bool,
    /// Path tracer: save a PNG every this many samples while a frame renders (0 = none;
    /// M15 task 5), named [`snapshot_path`].
    pub snapshot_every: u32,
    /// Path tracer with passes: also write each light pass as a tonemapped PNG next to the
    /// frame, named [`pass_png_path`] (M21 task 10, `[engine] pass_pngs`).
    pub pass_pngs: bool,
}

/// Everything a job renders, copied when it starts: later edits don't change it.
#[derive(Debug, Clone, PartialEq)]
pub struct JobSpec {
    /// Animation or still.
    pub kind: JobKind,
    /// The engine.
    pub engine: EngineChoice,
    /// Path-tracer settings (used with [`EngineChoice::PathTracer`]).
    pub pt: PtJobSettings,
    /// The base scene.
    pub scene: Scene,
    /// The timeline.
    pub timeline: Timeline,
    /// Frames to render (a still: one frame).
    pub frames: Range<u32>,
    /// Pixel size.
    pub size: (u32, u32),
    /// Where the frames go.
    pub target: JobTarget,
    /// Leave out frames whose file already exists (resuming); else render every frame and
    /// replace the files.
    pub skip_existing: bool,
    /// Motion blur shutter angle in degrees (M11; 0 = off, always 0 for Image projects).
    pub shutter_angle: u32,
    /// File format, EXR copy and snapshots.
    pub output: FrameOutput,
    /// Path tracer: where and when frames in progress are dumped, and resumed from (M15
    /// task 6; `None`: never).
    pub dumps: Option<crate::dumps::DumpPlan>,
    /// Path tracer: added to every sample index (the command line's `--seed-offset`).
    pub seed_offset: u32,
    /// Each frame's detail area is centred on that frame's camera chunk (M22 task 2,
    /// `[output] follow_camera`): the world moves before a frame whose chunk differs.
    pub follow_camera: bool,
}

impl JobSpec {
    /// Number of frames.
    pub fn frame_count(&self) -> u32 {
        self.frames.len() as u32
    }

    /// Whether frames are blended over time (M20 task 5): a path-traced animation, denoised
    /// (in builds with OIDN), with temporal denoising on.
    pub fn wants_temporal(&self) -> bool {
        self.kind == JobKind::Animation
            && self.engine == EngineChoice::PathTracer
            && self.pt.denoise
            && self.pt.temporal_denoise
            && aktis_pt::denoise::AVAILABLE
    }

    /// The scene of `frame`.
    pub fn scene_at(&self, frame: u32) -> Scene {
        self.timeline
            .scene_at(&self.scene, self.timeline.frame_time(frame))
    }

    /// The path tracer's samples per pixel for `frame`: the timeline's `engine.spp` there
    /// when it's animated (M20), else the job's.
    pub fn spp_at(&self, frame: u32) -> u32 {
        self.timeline
            .spp_at(self.timeline.frame_time(frame))
            .map_or(self.pt.spp, |n| {
                n.clamp(crate::pt_panel::SPP_RANGE.0, crate::pt_panel::SPP_RANGE.1)
            })
    }

    /// The motion blur snapshots of `frame` (see [`crate::playback::shutter`]).
    pub fn shutter_at(&self, frame: u32) -> Vec<aktis_scene::Camera> {
        crate::playback::shutter(&self.timeline, &self.scene, frame, self.shutter_angle)
    }

    /// The chunk (x, z) of `frame`'s camera: where a [`Self::follow_camera`] job centres
    /// the detail area for it, with no slack.
    pub fn area_at(&self, frame: u32) -> (i32, i32) {
        let p = self.scene_at(frame).camera.position;
        (
            (p.x.floor() as i32).div_euclid(16),
            (p.z.floor() as i32).div_euclid(16),
        )
    }

    /// The engines' clock for `frame`.
    pub fn clock(&self, frame: u32) -> FrameClock {
        FrameClock::animation(frame, self.timeline.fps)
    }

    /// The file `frame` is written to.
    pub fn path(&self, frame: u32) -> PathBuf {
        match &self.target {
            JobTarget::File(path) => path.clone(),
            JobTarget::Sequence { dir, name } => {
                let last = self.frames.end.saturating_sub(1);
                frame_path(dir, name, frame, last, self.output.format.extension())
            }
        }
    }

    /// A JPEG job larger than [`crate::output::MAX_JPEG_SIDE`] writes PNG instead (M22 task
    /// 7): only PNG and EXR are streamed, and JPEG stops there. A `.jpg` file target becomes
    /// `.png`. Logs when it changes anything.
    pub fn jpeg_to_png(&mut self) {
        if self.output.format != ImageFormat::Jpeg || crate::output::jpeg_fits(self.size) {
            return;
        }
        self.output.format = ImageFormat::Png;
        if let JobTarget::File(path) = &mut self.target {
            path.set_extension(ImageFormat::Png.extension());
        }
        log::warn!(
            "job: JPEG stops at {} px; writing {}×{} as PNG ({})",
            crate::output::MAX_JPEG_SIDE,
            self.size.0,
            self.size.1,
            self.path(self.frames.start).display()
        );
    }

    /// The EXR copy of `frame` ([`FrameOutput::exr_copy`]), if the job writes one.
    pub fn exr_copy_path(&self, frame: u32) -> Option<PathBuf> {
        let path = self.path(frame);
        (self.output.exr_copy && self.engine == EngineChoice::PathTracer)
            .then(|| path.with_extension("exr"))
            .filter(|p| *p != path)
    }

    /// Whether frames also write pass PNGs ([`FrameOutput::pass_pngs`]): the path tracer
    /// with passes on.
    pub fn writes_pass_pngs(&self) -> bool {
        self.output.pass_pngs && self.engine == EngineChoice::PathTracer && self.pt.lighting.passes
    }

    /// The dump of `frame` (path tracer with a [`Self::dumps`] plan).
    pub fn dump_path(&self, frame: u32) -> Option<PathBuf> {
        self.tile_dump_path(frame, None)
    }

    /// The dump of tile `tile` of `frame` (M15 task 9), or of the whole frame (`None`).
    pub fn tile_dump_path(&self, frame: u32, tile: Option<usize>) -> Option<PathBuf> {
        let plan = self.dumps.as_ref()?;
        (self.engine == EngineChoice::PathTracer).then(|| plan.tile_path(&self.path(frame), tile))
    }

    /// The frames this run renders: all of them, or those without a file when
    /// [`Self::skip_existing`].
    pub fn frames_to_render(&self) -> Vec<u32> {
        self.frames
            .clone()
            .filter(|&f| !self.skip_existing || !self.path(f).is_file())
            .collect()
    }

    /// The job's files that already exist.
    pub fn existing_files(&self) -> Vec<PathBuf> {
        self.frames
            .clone()
            .map(|f| self.path(f))
            .filter(|p| p.is_file())
            .collect()
    }
}

/// `<dir>/<name>_NNNN.<ext>` for `frame`: numbered from the frame index + 1, with
/// [`MIN_DIGITS`] digits or as many as the last frame's number needs.
pub fn frame_path(dir: &Path, name: &str, frame: u32, last_frame: u32, ext: &str) -> PathBuf {
    let width = digits(last_frame.saturating_add(1)).max(MIN_DIGITS);
    dir.join(format!("{name}_{:0width$}.{ext}", u64::from(frame) + 1))
}

/// A progress snapshot of the frame at `path` after `samples` samples (M15 task 5):
/// `0004.png` → `0004_s0064.png` (at least four digits), always a PNG.
pub fn snapshot_path(path: &Path, samples: u32) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!("{stem}_s{samples:04}.png"))
}

/// A light pass of the frame at `path` (M21 task 10): `0004.png` → `0004_sun.png`, always
/// a PNG; `pass` is the EXR layer name ([`aktis_pt::passes::Show::name`]).
pub fn pass_png_path(path: &Path, pass: &str) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!("{stem}_{pass}.png"))
}

/// The samples at which a frame of `target` samples saves a snapshot every `every`: the
/// multiples of `every` below the target (the finished frame is the file itself).
pub fn snapshot_due(samples: u32, every: u32, target: u32) -> bool {
    every > 0 && samples > 0 && samples < target && samples.is_multiple_of(every)
}

/// The ffmpeg input pattern matching [`frame_path`]: `<dir>/<name>_%04d.png` (as many
/// digits as the job's frame names have).
pub fn frame_pattern(dir: &Path, name: &str, last_frame: u32) -> PathBuf {
    let width = digits(last_frame.saturating_add(1)).max(MIN_DIGITS);
    dir.join(format!("{name}_%0{width}d.png"))
}

fn digits(n: u32) -> usize {
    n.max(1).ilog10() as usize + 1
}

/// What a job is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobStatus {
    /// Rendering frames.
    Rendering,
    /// Pause asked: finishing the frame in progress.
    Pausing,
    /// Paused between frames.
    Paused,
    /// Every frame written.
    Done,
    /// Stopped by an error (the message).
    Failed(String),
    /// Stopped by Cancel.
    Cancelled,
}

impl JobStatus {
    /// Whether the job still holds the engines (rendering, pausing or paused).
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Rendering | Self::Pausing | Self::Paused)
    }

    /// Short label for the job row.
    pub fn label(&self) -> &str {
        match self {
            Self::Rendering => tr().rendering,
            Self::Pausing => tr().pausing_dots,
            Self::Paused => tr().paused,
            Self::Done => tr().done,
            Self::Failed(_) => tr().failed,
            Self::Cancelled => tr().cancelled,
        }
    }
}

/// Time left: the mean time per finished frame × the frames left. `None` before the first
/// frame is done.
pub fn eta(elapsed: Duration, done: u32, total: u32) -> Option<Duration> {
    if done == 0 {
        return None;
    }
    let left = total.saturating_sub(done);
    Some(elapsed.mul_f64(f64::from(left) / f64::from(done)))
}

/// `1:02:03`, `2:03` or `5 s`.
pub fn format_duration(d: Duration) -> String {
    let s = d.as_secs();
    match (s / 3600, s / 60 % 60, s % 60) {
        (0, 0, s) => format!("{s} s"),
        (0, m, s) => format!("{m}:{s:02}"),
        (h, m, s) => format!("{h}:{m:02}:{s:02}"),
    }
}

/// The log line for a finished frame: `frame 37/300 · 4.1 s` (n counts from 1 within the
/// job).
pub fn frame_log_line(n: u32, total: u32, seconds: f64) -> String {
    fill(
        tr().frame_s,
        &[
            ("n", &n),
            ("total", &total),
            ("seconds", &format!("{:.1}", seconds)),
        ],
    )
}

#[cfg(test)]
mod tests;
