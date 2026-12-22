//! Runs one render job on the UI thread, a slice per UI frame, through the same engine
//! instances as the viewport (M7 task 9a). Behaviour: `docs/subsystems/app.md` → "Render
//! jobs".
//!
//! Each render waits for the GPU before the next, so a slice is 50 ms of GPU work and the
//! window stays responsive. Per frame: reset the engine, render (the preview once; the path tracer pass after pass
//! until its spp; a shader pack once, after 16 warm-up frames before the first frame and
//! after any gap, such as frames a resume skips),
//! then hand the image off: read back the engine's 8-bit image for the writer thread, or
//! for path-traced frames that are denoised, saved with more than 8 bits or copied to an
//! EXR, its radiance (through the denoiser worker when denoised; tonemapped and written on
//! the writer thread). Snapshots of a frame in progress go to the writer too (M15), and so do
//! render dumps (M15 task 6): of a path-traced frame in progress every
//! [`crate::dumps::DumpPlan::every`] and on [`JobRunner::dump_now`]; a frame whose dump
//! matches the job continues from it. The next frame renders while earlier ones are written
//! or denoised; at most [`MAX_IN_FLIGHT`] frames wait.
//!
//! A path-traced frame too large for the GPU renders in tiles (M15 task 9,
//! [`aktis_pt::tiles`]): one tile after the other to its spp, each read back, denoised on its
//! own (with a margin). A frame saved as PNG or EXR is streamed (M22 task 7, `streamed`):
//! each tile goes straight to the frame's files, which hold at most a row of tiles; a JPEG
//! frame is pasted into an [`Assembly`] and written when the last tile is in. A finished
//! tile is dumped at once (with a dump plan), so a resume skips it; snapshots are off.

use crate::strings::{fill, tr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use aktis_pt::denoise::{self, Denoiser, Stamp};
use aktis_pt::dump::Dump;
use aktis_pt::temporal::{TemporalDenoiser, TemporalFrame};
use aktis_pt::tiles::{self, Assembly, Tile, TilePlan};
use aktis_pt::{PathTracer, PathTracerSettings, PtView};
use aktis_render::export::{self, ExrLayer, HdrImage, ImageFormat};
use aktis_render::preview::PreviewRenderer;
use aktis_render::tonemap::Look;
use aktis_render::{EngineOutput, FrameInput, GpuContext, RenderEngine, readback};
use aktis_scene::Tonemapper;
use aktis_sp::engine::{ShaderPackEngine, WARM_UP_FRAMES};
use eframe::egui_wgpu::wgpu;

use crate::job::{self, JobSpec, JobStatus};

mod streamed;

use crate::project_file::EngineChoice;
use streamed::{FrameStreams, StreamPlan, StreamTile};

/// Frames rendered but not yet written (or denoised) before the next one waits.
pub const MAX_IN_FLIGHT: usize = 2;
/// Streamed tiles queued for the writer before a finished tile waits (M22 task 7).
pub const MAX_QUEUED_TILES: usize = 1;
/// GPU work per UI frame, so the window stays responsive.
pub const STEP_BUDGET: Duration = Duration::from_millis(50);

/// The engines a job renders with (the viewport's instances).
pub struct JobEngines<'a> {
    /// Rasterized preview.
    pub preview: &'a mut PreviewRenderer,
    /// Path tracer.
    pub pt: &'a mut PathTracer,
    /// Shader-pack engine.
    pub sp: &'a mut ShaderPackEngine,
}

impl JobEngines<'_> {
    fn get(&mut self, choice: EngineChoice) -> &mut dyn RenderEngine {
        match choice {
            EngineChoice::Preview => self.preview,
            EngineChoice::PathTracer => self.pt,
            EngineChoice::ShaderPack => self.sp,
        }
    }

    /// The job's engine output (what the viewport shows while the job holds the engines).
    pub fn output(&self, choice: EngineChoice) -> Option<EngineOutput> {
        match choice {
            EngineChoice::Preview => self.preview.output(),
            EngineChoice::PathTracer => self.pt.output(),
            EngineChoice::ShaderPack => self.sp.output(),
        }
    }
}

/// EXR layers of the render passes ([`aktis_pt::passes::Passes::exr_layers`]).
type PassLayers = Vec<aktis_pt::passes::ExrPass>;

/// An image for the writer thread.
enum WriteTask {
    /// An engine's 8-bit display image, read back from its output texture.
    Rgba {
        frame: u32,
        path: PathBuf,
        format: ImageFormat,
        size: (u32, u32),
        rgba: Vec<u8>,
    },
    /// A path-traced frame from its radiance (raw or denoised), tonemapped on the writer
    /// thread for the display formats (M15 task 1).
    Hdr {
        frame: u32,
        path: PathBuf,
        format: ImageFormat,
        image: HdrImage,
        /// The raw image when `image` is denoised: the EXR's `noisy` layer.
        noisy: Option<HdrImage>,
        /// The pass layers for EXRs (M15 task 3; empty without passes).
        passes: PassLayers,
        tonemapper: Tonemapper,
        /// Also write the frame as an EXR here ([`crate::job::FrameOutput::exr_copy`]).
        exr_copy: Option<PathBuf>,
        /// Also write the light passes as PNGs ([`crate::job::pass_png_path`], M21 task 10).
        pass_pngs: bool,
    },
    /// A progress snapshot (M15 task 5): a PNG; a failure is logged, the job goes on.
    Snapshot {
        path: PathBuf,
        size: (u32, u32),
        rgba: Vec<u8>,
    },
    /// A render dump of a frame (M15 task 6), compressed here; a failure is logged.
    Dump { path: PathBuf, dump: Box<Dump> },
    /// A finished frame's dump goes (after any dump of it queued before).
    RemoveDump(PathBuf),
    /// A tiled frame streamed to its files (M22 task 7); they open at its first tile.
    Begin(Box<StreamPlan>),
    /// A tile of the streamed frame.
    Tile(Box<StreamTile>),
    /// The streamed frame's last tile came: close its files (a frame result).
    End(u32),
    /// Close the streamed frame's files now (Stop), the missing tiles transparent; the
    /// answer goes to the sender.
    Stop(u32, Sender<Result<(), String>>),
}

/// Writes the light passes among `passes` (the EXR layers, exposure applied) as PNGs next
/// to the frame at `path`, through `tonemapper` (M21 task 10): the colours the path view
/// shows for that pass.
fn write_pass_pngs(path: &Path, passes: &PassLayers, tonemapper: Tonemapper) -> Result<(), String> {
    for show in aktis_pt::passes::Show::PASSES {
        if let Some((name, _, image)) = passes.iter().find(|(n, ..)| *n == show.name()) {
            write_atomic(&crate::job::pass_png_path(path, name), |part| {
                export::save_hdr(part, ImageFormat::Png, image, Some(tonemapper), &[])
            })?;
        }
    }
    Ok(())
}

/// The writer thread's answer for a frame: the frame written, or the frame and the error.
type WriteResult = Result<u32, (u32, String)>;

/// Writes one task; `Some` result for frames, `None` for snapshots and dumps.
fn write_task(task: WriteTask) -> Option<WriteResult> {
    match task {
        WriteTask::Rgba {
            frame,
            path,
            format,
            size,
            rgba,
        } => Some(
            write_atomic(&path, |part| export::save_rgba8(part, format, size, &rgba))
                .map(|()| frame)
                .map_err(|e| (frame, e)),
        ),
        WriteTask::Hdr {
            frame,
            path,
            format,
            image,
            noisy,
            passes,
            tonemapper,
            exr_copy,
            pass_pngs,
        } => {
            let extra: Vec<ExrLayer<'_>> = noisy
                .as_ref()
                .map(|n| ExrLayer::rgba("noisy", n))
                .into_iter()
                .chain(aktis_pt::passes::exr_refs(&passes))
                .collect();
            let layers = if format == ImageFormat::Exr {
                &extra[..]
            } else {
                &[]
            };
            let result = write_atomic(&path, |part| {
                export::save_hdr(part, format, &image, Some(tonemapper), layers)
            })
            .and_then(|()| match &exr_copy {
                Some(copy) => write_atomic(copy, |part| {
                    export::save_hdr(part, ImageFormat::Exr, &image, None, &extra)
                }),
                None => Ok(()),
            })
            .and_then(|()| {
                if !pass_pngs {
                    return Ok(());
                }
                write_pass_pngs(&path, &passes, tonemapper)
            });
            Some(result.map(|()| frame).map_err(|e| (frame, e)))
        }
        WriteTask::Dump { path, dump } => {
            match dump.write(&path) {
                Ok(()) => log::info!(
                    "dumped frame {} at {} spp to {}",
                    dump.frame,
                    dump.samples(),
                    path.display()
                ),
                Err(e) => log::warn!("render dump: {e}"),
            }
            None
        }
        WriteTask::RemoveDump(path) => {
            if let Err(e) = std::fs::remove_file(&path)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                log::warn!("can't delete {}: {e}", path.display());
            }
            None
        }
        // Streamed frames go through `write_streamed`.
        WriteTask::Begin(_) | WriteTask::Tile(_) | WriteTask::End(_) | WriteTask::Stop(..) => None,
        WriteTask::Snapshot { path, size, rgba } => {
            if let Err(e) =
                write_atomic(&path, |part| export::write_png(part, size.0, size.1, &rgba))
            {
                log::warn!("snapshot: {e}");
            }
            None
        }
    }
}

/// Writes `task`, the streamed frame's tasks through `streamed`; the answer as
/// [`write_task`]'s.
fn write_streamed(streamed: &mut Option<FrameStreams>, task: WriteTask) -> Option<WriteResult> {
    match task {
        WriteTask::Begin(plan) => {
            *streamed = Some(FrameStreams::new(*plan));
            None
        }
        WriteTask::Tile(tile) => {
            let frame = tile.frame;
            let stream = streamed.as_mut().filter(|s| s.frame() == frame)?;
            match stream.tile(&tile) {
                Ok(()) => None,
                Err(e) => {
                    *streamed = None;
                    Some(Err((frame, e)))
                }
            }
        }
        WriteTask::End(frame) => {
            let stream = streamed.take_if(|s| s.frame() == frame)?;
            Some(stream.finish().map(|()| frame).map_err(|e| (frame, e)))
        }
        WriteTask::Stop(frame, done) => {
            let result = match streamed.take_if(|s| s.frame() == frame) {
                Some(stream) => stream.finish(),
                None => Err(format!("frame {frame} isn't being written")),
            };
            let _ = done.send(result);
            None
        }
        task => write_task(task),
    }
}

/// The writer: its tasks, its answers, its thread, and the streamed tiles sent to it and
/// not written yet.
type Writer = (
    Sender<WriteTask>,
    Receiver<WriteResult>,
    std::thread::JoinHandle<()>,
    Arc<AtomicUsize>,
);

fn spawn_writer() -> Writer {
    let (tx, tasks) = mpsc::channel::<WriteTask>();
    let (results_tx, results) = mpsc::channel();
    let queued = Arc::new(AtomicUsize::new(0));
    let taken = Arc::clone(&queued);
    let thread = std::thread::Builder::new()
        .name("aktis frame writer".into())
        .spawn(move || {
            // The streamed frame; dropping it (the job ended first) deletes its files.
            let mut streamed: Option<FrameStreams> = None;
            for task in tasks {
                let tile = matches!(task, WriteTask::Tile(_));
                let result = write_streamed(&mut streamed, task);
                if tile {
                    taken.fetch_sub(1, Ordering::Relaxed);
                }
                if let Some(result) = result
                    && results_tx.send(result).is_err()
                {
                    break;
                }
            }
        })
        .expect("spawning the frame writer thread");
    (tx, results, thread, queued)
}

/// Writes a file under a temporary name (`<file>.part`), then renames it, so a frame cut
/// off by a crash never looks finished to a resume.
fn write_atomic(
    path: &Path,
    write: impl FnOnce(&Path) -> Result<(), export::ExportError>,
) -> Result<(), String> {
    let part = streamed::part_path(path);
    let fail = |e: String| fill(tr().can_t_write, &[("path", &path.display()), ("e", &e)]);
    write(&part).map_err(|e| fail(e.to_string()))?;
    std::fs::rename(&part, path).map_err(|e| fail(e.to_string()))
}

/// The frame (or tile) with the denoiser.
#[derive(Debug)]
struct Denoising {
    stamp: Stamp,
    frame: u32,
    /// Exposure and tonemapper of the frame.
    look: Look,
    /// The raw image (alpha and the EXR's `noisy` layer).
    raw: HdrImage,
    /// The pass layers for EXRs.
    passes: PassLayers,
    /// A tile of a tiled frame: which, and for the last tile the frame's assembly (the
    /// frame is written when it comes back; earlier tiles paste into the current frame's).
    /// A streamed frame has no assembly.
    tile: Option<(Tile, Option<Box<Assembly>>)>,
    /// The tile is its frame's last.
    last: bool,
    /// With temporal denoising: what the blend needs besides the denoised image.
    guide: Option<Guide>,
}

/// A frame's features and camera, for temporal denoising (M20 task 5).
#[derive(Debug)]
struct Guide {
    albedo: Vec<[f32; 3]>,
    normal: Vec<[f32; 3]>,
    depth: Vec<f32>,
    camera: aktis_scene::Camera,
}

/// Temporal denoising in a job (M20 task 5, ADR 0045): the pass, built at the first frame,
/// and the frame its history holds.
struct Temporal {
    pass: Option<TemporalDenoiser>,
    last: Option<u32>,
}

/// Longest side of [`Overview`].
pub const OVERVIEW_SIDE: u32 = 1024;

/// A small picture of a tiled frame, filled in as its tiles are done, for the viewport
/// (M15 task 9).
#[derive(Debug, Clone)]
pub struct Overview {
    /// The whole image's size.
    pub image: (u32, u32),
    /// The picture's size (the image scaled to at most [`OVERVIEW_SIDE`]).
    pub size: (u32, u32),
    /// sRGB RGBA, tonemapped; transparent where no tile is done.
    pub rgba: Vec<u8>,
    /// Changes whenever a tile is pasted.
    pub version: u64,
}

impl Overview {
    fn new(image: (u32, u32)) -> Self {
        let long = image.0.max(image.1).max(1);
        let scale = (f64::from(OVERVIEW_SIDE) / f64::from(long)).min(1.0);
        let side = |v: u32| ((f64::from(v) * scale).round() as u32).max(1);
        let size = (side(image.0), side(image.1));
        Self {
            image,
            size,
            rgba: vec![0; size.0 as usize * size.1 as usize * 4],
            version: 0,
        }
    }

    /// Paints `tile`'s core from `src` (an image of its render rectangle, radiance ×
    /// exposure), tonemapped with `tonemapper`.
    fn paste(&mut self, tile: &Tile, src: &HdrImage, tonemapper: Tonemapper) {
        let (w, h) = self.size;
        let source = |o: u32, n: u32, full: u32| {
            ((2 * u64::from(o) + 1) * u64::from(full) / (2 * u64::from(n))) as u32
        };
        let core = tile.core;
        let mut at = Vec::new();
        let mut picked = Vec::new();
        for oy in 0..h {
            let y = source(oy, h, self.image.1);
            if y < core.y || y >= core.y + core.height {
                continue;
            }
            for ox in 0..w {
                let x = source(ox, w, self.image.0);
                if x < core.x || x >= core.x + core.width {
                    continue;
                }
                let s = (y - tile.render.y) as usize * src.size.0 as usize
                    + (x - tile.render.x) as usize;
                at.push((oy * w + ox) as usize);
                picked.push(src.rgba[s]);
            }
        }
        let n = picked.len() as u32;
        let rgba = HdrImage {
            size: (n, 1),
            rgba: picked,
        }
        .to_srgb8(Some(tonemapper));
        for (i, px) in at.into_iter().zip(rgba.as_chunks::<4>().0) {
            self.rgba[i * 4..i * 4 + 4].copy_from_slice(px);
        }
        self.version += 1;
    }
}

/// The frame being rendered.
#[derive(Debug, Clone, Copy)]
struct Current {
    frame: u32,
    started: Instant,
    /// Renders left for this frame (shader packs: the warm-up before the first frame).
    renders_left: u32,
    /// Rendered completely, waiting to be handed off (the denoiser is busy).
    finished: bool,
    /// Started, continued from a dump or last dumped at (for the periodic dumps).
    dumped: Instant,
    /// The tile being rendered (index into the job's tile plan; 0 when untiled).
    tile: usize,
}

/// One running (or finished) job.
pub struct JobRunner {
    spec: JobSpec,
    status: JobStatus,
    /// The frames this run renders ([`JobSpec::frames_to_render`]).
    todo: Vec<u32>,
    /// Index into `todo` of the next frame to start.
    next: usize,
    /// The last frame started (a shader pack warms up again after a gap).
    last_started: Option<u32>,
    /// Path tracer: the material overrides of the last frame started (M20: they can be
    /// animated). A frame whose overrides differ waits a step, so the app resolves them
    /// ([`JobRunner::materials`]) before it renders.
    last_materials: Option<Vec<aktis_scene::MaterialOverride>>,
    /// The frame just started needs other material overrides: stop this step.
    materials_changed: bool,
    current: Option<Current>,
    /// Frames handed off and not written yet, with their start time.
    in_flight: Vec<(u32, Instant)>,
    /// The frame with the denoiser (one at a time: the worker skips older queued inputs).
    denoising: Option<Denoising>,
    denoiser: Option<Denoiser>,
    writer: Option<Sender<WriteTask>>,
    written: Receiver<WriteResult>,
    /// The writer thread, joined by [`Self::wait_for_writes`].
    writer_thread: Option<std::thread::JoinHandle<()>>,
    /// Streamed tiles the writer hasn't written yet: a finished tile waits while one is
    /// queued, so tiles don't pile up in memory.
    queued_tiles: Arc<AtomicUsize>,
    done: u32,
    /// Seconds from start to file of each written frame, in order written.
    frame_seconds: Vec<f64>,
    /// Rendering time before the current stretch (pauses don't count).
    elapsed: Duration,
    active_since: Option<Instant>,
    /// The path tracer's settings and frame budget before the job (restored when it ends;
    /// a job traces one pass per `render`, so it can save snapshots between them).
    saved_pt: Option<(PathTracerSettings, Option<Duration>)>,
    /// The tiles of a tiled path-traced job (M15 task 9), planned at the first frame;
    /// `None` when frames render whole.
    tiles: Option<TilePlan>,
    /// Whether the tiles were planned.
    planned: bool,
    /// The current tiled frame put together so far (not when streamed).
    assembly: Option<Assembly>,
    /// Tiled frames are streamed to their files (PNG and EXR; M22 task 7).
    streaming: bool,
    /// The streamed frame whose files the writer was told about.
    begun: Option<u32>,
    /// Temporal denoising (path-traced, denoised animation jobs with it on).
    temporal: Option<Temporal>,
    /// A small picture of the current tiled frame.
    overview: Option<Overview>,
    /// The chunk the world's detail area is centred on, as the app last said
    /// ([`Self::set_area`]); `None` until it says. Only a [`JobSpec::follow_camera`] job
    /// looks at it.
    area: Option<(i32, i32)>,
}

impl std::fmt::Debug for JobRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobRunner")
            .field("status", &self.status)
            .field("next", &self.next)
            .field("done", &self.done)
            .finish_non_exhaustive()
    }
}

impl JobRunner {
    /// Starts `spec`: the path tracer takes the job's settings (path view) until the job
    /// ends, and the preview drops its path overlay.
    pub fn start(mut spec: JobSpec, engines: &mut JobEngines<'_>) -> Self {
        spec.jpeg_to_png();
        let mut saved_pt = None;
        if spec.engine == EngineChoice::PathTracer {
            saved_pt = Some((engines.pt.settings.clone(), engines.pt.frame_budget()));
            engines.pt.set_frame_budget(None);
            // The viewport's preview limit doesn't apply to jobs (it sets it again each frame).
            engines.pt.set_sample_limit(None);
            engines.pt.set_seed_offset(spec.seed_offset);
            let s = &mut engines.pt.settings;
            s.view = PtView::Path;
            s.target_spp = spec.pt.spp;
            s.max_bounces = spec.pt.bounces;
            s.pbr = spec.pt.pbr;
            spec.pt.lighting.apply(s);
            // Renders write the image; the viewport's Show is put back afterwards.
            s.show = aktis_pt::passes::Show::Image;
        }
        let temporal = spec.wants_temporal().then_some(Temporal {
            pass: None,
            last: None,
        });
        engines.pt.set_depth_feature(temporal.is_some());
        engines.preview.set_overlay(None);
        let (writer, written, writer_thread, queued_tiles) = spawn_writer();
        let todo = spec.frames_to_render();
        log::info!(
            "job: {} of {} frame(s) {:?} at {}×{} with {:?} → {}",
            todo.len(),
            spec.frame_count(),
            spec.frames,
            spec.size.0,
            spec.size.1,
            spec.engine,
            spec.path(spec.frames.start).display()
        );
        Self {
            todo,
            next: 0,
            last_started: None,
            last_materials: None,
            materials_changed: false,
            spec,
            status: JobStatus::Rendering,
            current: None,
            in_flight: Vec::new(),
            denoising: None,
            denoiser: None,
            writer: Some(writer),
            written,
            writer_thread: Some(writer_thread),
            queued_tiles,
            done: 0,
            frame_seconds: Vec::new(),
            elapsed: Duration::ZERO,
            active_since: Some(Instant::now()),
            saved_pt,
            tiles: None,
            planned: false,
            assembly: None,
            streaming: false,
            begun: None,
            temporal,
            overview: None,
            area: None,
        }
    }

    /// A [`JobSpec::follow_camera`] job about to start a frame whose camera chunk isn't
    /// the area's centre: the frame and that chunk. The job waits until the app has moved the world
    /// there and called [`Self::set_area`] (or [`Self::stop_following`]).
    pub fn next_area(&self) -> Option<(u32, (i32, i32))> {
        if !self.spec.follow_camera
            || self.current.is_some()
            || !matches!(self.status, JobStatus::Rendering)
        {
            return None;
        }
        let frame = *self.todo.get(self.next)?;
        let wanted = self.spec.area_at(frame);
        (self.area != Some(wanted)).then_some((frame, wanted))
    }

    /// The world's detail area is centred on `chunk` now.
    pub fn set_area(&mut self, chunk: (i32, i32)) {
        self.area = Some(chunk);
    }

    /// The world can't move (a chunk set or a structure): frames render where it is.
    pub fn stop_following(&mut self) {
        if self.spec.follow_camera {
            log::info!("job: this world can't follow the camera");
            self.spec.follow_camera = false;
        }
    }

    /// Fails the job with `message` (the app couldn't prepare a frame).
    pub fn abort(&mut self, message: String, engines: &mut JobEngines<'_>) {
        if self.status.is_active() {
            self.fail(message, engines);
        }
    }

    /// The tile being rendered and the tile count, 1-based, while a tiled frame renders.
    pub fn tile_progress(&self) -> Option<(usize, usize)> {
        let plan = self.tiles.as_ref()?;
        let cur = self.current?;
        Some((cur.tile + 1, plan.tiles.len()))
    }

    /// The tile being rendered of a tiled frame.
    pub fn current_tile(&self) -> Option<Tile> {
        let plan = self.tiles.as_ref()?;
        Some(plan.tiles[self.current?.tile])
    }

    /// The picture of the tiled frame being rendered, with the tiles done so far.
    pub fn overview(&self) -> Option<&Overview> {
        self.overview.as_ref().filter(|_| self.current.is_some())
    }

    /// The material overrides the path tracer needs now: those of the frame being rendered,
    /// else of the next one to start (M20: material values can be animated).
    pub fn materials(&self) -> Vec<aktis_scene::MaterialOverride> {
        let frame = self
            .current
            .map(|c| c.frame)
            .or_else(|| self.todo.get(self.next).copied())
            .unwrap_or(self.spec.frames.start);
        self.spec.scene_at(frame).materials
    }

    /// The job's snapshot.
    pub fn spec(&self) -> &JobSpec {
        &self.spec
    }

    /// What it is doing.
    pub fn status(&self) -> &JobStatus {
        &self.status
    }

    /// Frames written.
    pub fn done(&self) -> u32 {
        self.done
    }

    /// Frames this run renders (frames a resume skips don't count).
    pub fn total(&self) -> u32 {
        self.todo.len() as u32
    }

    /// Rendering time so far (pauses excluded).
    pub fn elapsed(&self) -> Duration {
        self.elapsed + self.active_since.map_or(Duration::ZERO, |t| t.elapsed())
    }

    /// Seconds from start to file of each frame written so far.
    #[cfg(test)]
    pub fn frame_seconds(&self) -> &[f64] {
        &self.frame_seconds
    }

    /// Time left ([`job::eta`]).
    pub fn eta(&self) -> Option<Duration> {
        job::eta(self.elapsed(), self.done, self.total())
    }

    /// Pause: the frame in progress finishes, then the job waits.
    pub fn pause(&mut self) {
        if self.status == JobStatus::Rendering {
            self.status = JobStatus::Pausing;
        }
    }

    /// Continues a paused (or pausing) job.
    pub fn resume(&mut self) {
        if matches!(self.status, JobStatus::Paused | JobStatus::Pausing) {
            self.status = JobStatus::Rendering;
            self.active_since.get_or_insert_with(Instant::now);
        }
    }

    /// Stops at once; frames already written stay (those being written still finish).
    pub fn cancel(&mut self, engines: &mut JobEngines<'_>) {
        if self.status.is_active() {
            log::info!("job cancelled after {} frame(s)", self.done);
            self.status = JobStatus::Cancelled;
            self.end(engines);
        }
    }

    /// Does up to [`STEP_BUDGET`] of work. Call once per UI frame while
    /// [`JobStatus::is_active`].
    pub fn step(&mut self, gpu: &GpuContext, engines: &mut JobEngines<'_>) {
        if !self.status.is_active() {
            return;
        }
        if let Err(e) = self.collect(gpu) {
            return self.fail(e, engines);
        }
        let deadline = Instant::now() + STEP_BUDGET;
        loop {
            match self.current {
                Some(mut cur) if cur.finished => {
                    if self.denoising.is_some() {
                        break; // wait for the denoiser
                    }
                    if self.tiles.is_some() {
                        if self.queued_tiles.load(Ordering::Relaxed) >= MAX_QUEUED_TILES {
                            break; // wait for the writer
                        }
                        match self.tile_done(gpu, engines, &mut cur) {
                            Ok(true) => self.current = None,
                            Ok(false) => self.current = Some(cur),
                            Err(e) => return self.fail(e, engines),
                        }
                    } else {
                        if let Err(e) = self.hand_off(gpu, engines, cur) {
                            return self.fail(e, engines);
                        }
                        self.current = None;
                    }
                }
                Some(mut cur) => {
                    let scene = self.spec.scene_at(cur.frame);
                    let shutter = self.spec.shutter_at(cur.frame);
                    let input = FrameInput {
                        scene: &scene,
                        resolution: self.spec.size,
                        clock: self.spec.clock(cur.frame),
                        shutter: &shutter,
                    };
                    let engine = engines.get(self.spec.engine);
                    if let Err(e) = engine.render(gpu, &input) {
                        return self.fail(format!("render failed: {e}"), engines);
                    }
                    // Wait for the GPU: `render` only submits, so without this the slice
                    // would queue a whole frame of passes ahead of the GPU and the read-back
                    // would then block the UI for seconds (and risk a GPU timeout on Windows).
                    if let Err(e) = gpu.device.poll(wgpu::PollType::wait_indefinitely()) {
                        return self.fail(format!("waiting for the GPU failed: {e}"), engines);
                    }
                    cur.renders_left = cur.renders_left.saturating_sub(1);
                    let progress = engine.progress();
                    cur.finished = match progress {
                        Some(p) => p.is_done(),
                        None => cur.renders_left == 0,
                    };
                    let every = self.spec.dumps.as_ref().and_then(|d| d.every);
                    if !cur.finished && every.is_some_and(|e| cur.dumped.elapsed() >= e) {
                        cur.dumped = Instant::now();
                        let tile = self.tiles.as_ref().map(|_| cur.tile);
                        if let Err(e) = self.dump(gpu, engines, cur.frame, tile) {
                            return self.fail(e, engines);
                        }
                    }
                    if let Some(p) = progress
                        && self.tiles.is_none()
                        && job::snapshot_due(p.samples, self.spec.output.snapshot_every, p.target)
                        && let Err(e) = self.snapshot(gpu, engines, cur.frame, p.samples)
                    {
                        return self.fail(e, engines);
                    }
                    self.current = Some(cur);
                }
                None => {
                    let ending = self.next >= self.todo.len();
                    let holding = !matches!(self.status, JobStatus::Rendering);
                    if ending || holding || self.in_flight.len() >= MAX_IN_FLIGHT {
                        break;
                    }
                    if self.next_area().is_some() {
                        break; // the app moves the world first
                    }
                    self.start_frame(gpu, engines);
                    if std::mem::take(&mut self.materials_changed) {
                        break; // the app resolves the frame's materials first
                    }
                }
            }
            if Instant::now() >= deadline {
                break;
            }
        }
        if self.current.is_none() && self.in_flight.is_empty() {
            if self.next >= self.todo.len() {
                let t = &self.frame_seconds;
                log::info!(
                    "job done: {} frame(s) in {} ({:.2} s per frame)",
                    self.done,
                    job::format_duration(self.elapsed()),
                    t.iter().sum::<f64>() / t.len().max(1) as f64
                );
                self.status = JobStatus::Done;
                self.end(engines);
            } else if self.status == JobStatus::Pausing {
                self.status = JobStatus::Paused;
                self.stop_clock();
            }
        }
    }

    fn start_frame(&mut self, gpu: &GpuContext, engines: &mut JobEngines<'_>) {
        let frame = self.todo[self.next];
        self.next += 1;
        let pt = self.spec.engine == EngineChoice::PathTracer;
        if pt {
            // Animated samples and material values (M20).
            engines.pt.settings.target_spp = self.spec.spp_at(frame);
            let materials = self.spec.scene_at(frame).materials;
            self.materials_changed = self
                .last_materials
                .as_ref()
                .is_some_and(|m| *m != materials);
            self.last_materials = Some(materials);
        }
        engines.get(self.spec.engine).reset();
        if pt && !self.planned {
            self.planned = true;
            let margin = if self.spec.pt.denoise && denoise::AVAILABLE {
                tiles::DENOISE_MARGIN
            } else {
                0
            };
            let plan = TilePlan::new(self.spec.size, engines.pt.tile_limit(gpu), margin);
            if plan.is_tiled() {
                log::info!(
                    "job: {}×{} renders in {} tiles",
                    self.spec.size.0,
                    self.spec.size.1,
                    plan.tiles.len()
                );
                self.tiles = Some(plan);
                self.streaming = self.spec.output.format != ImageFormat::Jpeg;
                // Tiles are denoised one by one: no temporal blend.
                if self.temporal.take().is_some() {
                    log::info!("job: tiled frames aren't blended over time");
                    engines.pt.set_depth_feature(false);
                }
            }
        }
        let first = self.tiles.as_ref().map(|p| p.tiles[0]);
        if pt {
            engines.pt.set_tile(first);
        }
        if first.is_some() {
            if !self.streaming {
                self.assembly = Some(Assembly::new(self.spec.size));
            }
            self.overview = Some(Overview::new(self.spec.size));
        }
        let resumed = pt
            && self.load_dump(gpu, engines.pt, frame, first.map(|_| 0))
            && engines.pt.progress().is_some_and(|p| p.is_done());
        let follows = self.last_started.is_some_and(|f| f + 1 == frame);
        self.last_started = Some(frame);
        let renders = if self.spec.engine == EngineChoice::ShaderPack && !follows {
            WARM_UP_FRAMES
        } else {
            1
        };
        self.current = Some(Current {
            frame,
            started: Instant::now(),
            renders_left: renders,
            finished: resumed,
            dumped: Instant::now(),
            tile: 0,
        });
    }

    /// A tile of a tiled frame is rendered: dumps it (with a dump plan, for a resume), reads
    /// it back and pastes it (through the denoiser when denoised), then starts the next
    /// tile; returns whether this was the frame's last tile (handed off).
    fn tile_done(
        &mut self,
        gpu: &GpuContext,
        engines: &mut JobEngines<'_>,
        cur: &mut Current,
    ) -> Result<bool, String> {
        let plan = self.tiles.as_ref().ok_or("no tiles")?;
        let tile = plan.tiles[cur.tile];
        let count = plan.tiles.len();
        let last = cur.tile + 1 == count;
        self.dump(gpu, engines, cur.frame, Some(cur.tile))?;
        let input = engines
            .pt
            .denoise_input(gpu)
            .map_err(|e| format!("reading frame {} back failed: {e}", cur.frame))?
            .ok_or("the path tracer has no image")?;
        let look = Look::of(&self.spec.scene_at(cur.frame));
        let raw = input.hdr(look.scale());
        let passes = input.pass_layers(look.scale());
        if self.streaming {
            self.begin_stream(cur.frame, look)?;
        }
        if self.spec.pt.denoise && denoise::AVAILABLE {
            let assembly = if last && !self.streaming {
                Some(Box::new(self.assembly.take().ok_or("no tiled frame")?))
            } else {
                None
            };
            self.denoising = Some(Denoising {
                stamp: input.stamp,
                frame: cur.frame,
                look,
                raw,
                passes,
                tile: Some((tile, assembly)),
                last,
                guide: None,
            });
            self.denoiser
                .get_or_insert_with(Denoiser::new)
                .submit(input);
        } else {
            if let Some(o) = &mut self.overview {
                o.paste(&tile, &raw, look.tonemapper);
            }
            if self.streaming {
                self.stream_tile(cur.frame, tile, raw, None, passes, last)?;
            } else {
                self.assembly
                    .as_mut()
                    .ok_or("no tiled frame")?
                    .paste(&tile, &raw, None, &passes);
                if last {
                    let assembly = self.assembly.take().ok_or("no tiled frame")?;
                    self.finish_tiled(cur.frame, assembly, look)?;
                }
            }
        }
        if last {
            self.in_flight.push((cur.frame, cur.started));
            return Ok(true);
        }
        cur.tile += 1;
        let next = self.tiles.as_ref().ok_or("no tiles")?.tiles[cur.tile];
        engines.pt.set_tile(Some(next));
        engines.pt.reset();
        cur.finished = self.load_dump(gpu, engines.pt, cur.frame, Some(cur.tile))
            && engines.pt.progress().is_some_and(|p| p.is_done());
        cur.dumped = Instant::now();
        Ok(false)
    }

    /// Writes a tiled frame whose tiles are all pasted, and drops its tiles' dumps unless
    /// the plan keeps them.
    fn finish_tiled(&mut self, frame: u32, assembly: Assembly, look: Look) -> Result<(), String> {
        let Assembly {
            raw,
            denoised,
            passes,
            ..
        } = assembly;
        let (image, noisy) = match denoised {
            Some(d) => (d, Some(raw)),
            None => (raw, None),
        };
        self.send(WriteTask::Hdr {
            frame,
            path: self.spec.path(frame),
            format: self.spec.output.format,
            image,
            noisy,
            passes,
            tonemapper: look.tonemapper,
            exr_copy: self.spec.exr_copy_path(frame),
            pass_pngs: self.spec.writes_pass_pngs(),
        })?;
        self.remove_tile_dumps(frame)
    }

    /// Tells the writer about the streamed frame `frame` (once).
    fn begin_stream(&mut self, frame: u32, look: Look) -> Result<(), String> {
        if self.begun == Some(frame) {
            return Ok(());
        }
        let plan = self.tiles.as_ref().ok_or("no tiles")?;
        let core = plan.tiles[0].core;
        self.send(WriteTask::Begin(Box::new(StreamPlan {
            frame,
            path: self.spec.path(frame),
            format: self.spec.output.format,
            image: self.spec.size,
            tile: core.size(),
            tonemapper: look.tonemapper,
            exr_copy: self.spec.exr_copy_path(frame),
            pass_pngs: self.spec.writes_pass_pngs(),
        })))?;
        self.begun = Some(frame);
        Ok(())
    }

    /// Sends a tile of the streamed frame `frame` to its files; after the `last` one the
    /// files close and the tiles' dumps go.
    fn stream_tile(
        &mut self,
        frame: u32,
        tile: Tile,
        image: HdrImage,
        noisy: Option<HdrImage>,
        passes: PassLayers,
        last: bool,
    ) -> Result<(), String> {
        self.queued_tiles.fetch_add(1, Ordering::Relaxed);
        self.send(WriteTask::Tile(Box::new(StreamTile {
            frame,
            tile,
            image,
            noisy,
            passes,
        })))?;
        if last {
            self.send(WriteTask::End(frame))?;
            self.begun = None;
            self.remove_tile_dumps(frame)?;
        }
        Ok(())
    }

    /// Stop of a streamed frame (M22 task 7): its files are finished with the tiles done,
    /// the tile with the denoiser (raw) and the current tile as far as it got, the rest
    /// transparent. Blocks until the writer has written them; returns whether there was
    /// a streamed frame. Cancel the job afterwards.
    pub fn stop_streamed(
        &mut self,
        gpu: &GpuContext,
        engines: &JobEngines<'_>,
    ) -> Result<bool, String> {
        if !self.streaming {
            return Ok(false);
        }
        // The frame whose files are open: the one with a tile at the denoiser (its last tile
        // may be there while the next frame starts), else the one being rendered.
        let pending = self.denoising.take().filter(|d| d.tile.is_some());
        let Some(frame) = pending
            .as_ref()
            .map(|d| d.frame)
            .or(self.current.map(|c| c.frame))
        else {
            return Ok(false);
        };
        let look = Look::of(&self.spec.scene_at(frame));
        let denoised = self.spec.pt.denoise && denoise::AVAILABLE;
        self.begin_stream(frame, look)?;
        if let Some(d) = pending
            && let Some((tile, _)) = d.tile
        {
            let noisy = denoised.then(|| d.raw.clone());
            self.stream_tile(frame, tile, d.raw, noisy, d.passes, false)?;
        }
        if let Some(tile) = self.current_tile()
            && self.current.is_some_and(|c| c.frame == frame)
            && let Some(input) = engines
                .pt
                .denoise_input(gpu)
                .map_err(|e| format!("reading frame {frame} back failed: {e}"))?
        {
            let raw = input.hdr(look.scale());
            let noisy = denoised.then(|| raw.clone());
            let passes = input.pass_layers(look.scale());
            self.stream_tile(frame, tile, raw, noisy, passes, false)?;
        }
        let (tx, rx) = mpsc::channel();
        self.send(WriteTask::Stop(frame, tx))?;
        self.begun = None;
        rx.recv()
            .map_err(|_| "the frame writer stopped".to_owned())??;
        Ok(true)
    }

    /// Drops the tiles' dumps of `frame` unless the dump plan keeps them.
    fn remove_tile_dumps(&self, frame: u32) -> Result<(), String> {
        let count = self.tiles.as_ref().map_or(0, |p| p.tiles.len());
        if self.spec.dumps.as_ref().is_some_and(|p| !p.keep) {
            for i in 0..count {
                if let Some(path) = self.spec.tile_dump_path(frame, Some(i)) {
                    self.send(WriteTask::RemoveDump(path))?;
                }
            }
        }
        Ok(())
    }

    /// The image of the frame being rendered as far as it got (Stop): the raw radiance ×
    /// exposure with its pass layers and the tonemapper; for a tiled frame the tiles done
    /// (also one with the denoiser) and the current one, the rest transparent. `None` without
    /// a path-traced image.
    pub fn partial_image(
        &self,
        gpu: &GpuContext,
        engines: &JobEngines<'_>,
    ) -> Result<Option<(HdrImage, PassLayers, Tonemapper)>, String> {
        if self.spec.engine != EngineChoice::PathTracer || self.streaming {
            return Ok(None);
        }
        let frame = self.current.map_or(self.spec.frames.start, |c| c.frame);
        let look = Look::of(&self.spec.scene_at(frame));
        let input = engines
            .pt
            .denoise_input(gpu)
            .map_err(|e| format!("reading frame {frame} back failed: {e}"))?;
        let pending = self
            .denoising
            .as_ref()
            .and_then(|d| d.tile.as_ref().map(|(tile, last)| (d, tile, last)));
        let base = self
            .assembly
            .clone()
            .or_else(|| pending.and_then(|(_, _, last)| last.as_deref().cloned()));
        let Some(mut assembly) = base else {
            let image = input.map(|i| {
                (
                    i.hdr(look.scale()),
                    i.pass_layers(look.scale()),
                    look.tonemapper,
                )
            });
            return Ok(image);
        };
        if let Some((d, tile, _)) = pending {
            assembly.paste(tile, &d.raw, None, &d.passes);
        }
        if let (Some(tile), Some(input)) = (self.current_tile(), input) {
            assembly.paste(
                &tile,
                &input.hdr(look.scale()),
                None,
                &input.pass_layers(look.scale()),
            );
        }
        Ok(Some((assembly.raw, assembly.passes, look.tonemapper)))
    }

    /// Loads `frame`'s dump (or its tile `tile`'s) into the path tracer when there is one of
    /// this job (same project hash, frame, size and tile, its samples from the job's seed
    /// offset on, no more than its spp); returns whether it did. Another render's dump is
    /// left to be replaced.
    fn load_dump(
        &self,
        gpu: &GpuContext,
        pt: &mut PathTracer,
        frame: u32,
        tile: Option<usize>,
    ) -> bool {
        let (Some(plan), Some(path)) = (&self.spec.dumps, self.spec.tile_dump_path(frame, tile))
        else {
            return false;
        };
        if !path.is_file() {
            return false;
        }
        let dump = match Dump::read(&path, true) {
            Ok(d) => d,
            Err(e) => {
                log::warn!("{e}; starting frame {frame} over");
                return false;
            }
        };
        let start = self.spec.seed_offset;
        let placement = dump.accumulation.tile;
        let fits = dump.hash == plan.hash
            && dump.frame == frame
            && placement.map(|t| t.tile) == pt.tile()
            && placement.map_or(dump.accumulation.size, |t| t.image) == self.spec.size
            && dump.ranges == aktis_pt::dump::one_range(start, dump.samples())
            && dump.samples() <= self.spec.spp_at(frame);
        if !fits {
            log::warn!(
                "{} is of another render; starting frame {frame} over",
                path.display()
            );
            return false;
        }
        match pt.load_accumulation(gpu, &dump.accumulation) {
            Ok(()) => {
                log::info!(
                    "frame {frame}: continuing from {} spp ({})",
                    dump.samples(),
                    path.display()
                );
                true
            }
            Err(e) => {
                log::warn!("{}: {e}; starting frame {frame} over", path.display());
                false
            }
        }
    }

    /// Sends a dump of the path tracer's accumulation of `frame` (or of its tile `tile`) to
    /// the writer (with a dump plan and a pass done).
    fn dump(
        &self,
        gpu: &GpuContext,
        engines: &JobEngines<'_>,
        frame: u32,
        tile: Option<usize>,
    ) -> Result<(), String> {
        let (Some(plan), Some(path)) = (&self.spec.dumps, self.spec.tile_dump_path(frame, tile))
        else {
            return Ok(());
        };
        let Some(accumulation) = engines
            .pt
            .read_accumulation(gpu)
            .map_err(|e| format!("reading frame {frame} for a dump failed: {e}"))?
        else {
            return Ok(());
        };
        let start = self.spec.seed_offset;
        self.send(WriteTask::Dump {
            path,
            dump: Box::new(Dump {
                hash: plan.hash,
                frame,
                ranges: aktis_pt::dump::one_range(start, accumulation.samples),
                project: plan.project.clone(),
                accumulation,
            }),
        })
    }

    /// Dumps the path-traced frame in progress (before Stop, or quitting); returns whether
    /// there was one. The writer writes it: call [`Self::wait_for_writes`] after the job
    /// ends when the app is about to quit.
    pub fn dump_now(&self, gpu: &GpuContext, engines: &JobEngines<'_>) -> Result<bool, String> {
        match self.current {
            Some(cur)
                if !cur.finished
                    && self.spec.engine == EngineChoice::PathTracer
                    && self.spec.dumps.is_some() =>
            {
                let tile = self.tiles.as_ref().map(|_| cur.tile);
                self.dump(gpu, engines, cur.frame, tile)?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// Blocks until the writer has written everything sent to it (after the job ended).
    pub fn wait_for_writes(&mut self) {
        if self.writer.is_none()
            && let Some(thread) = self.writer_thread.take()
        {
            let _ = thread.join();
        }
    }

    /// Sends a progress snapshot of the frame being rendered to the writer (M15 task 5).
    fn snapshot(
        &self,
        gpu: &GpuContext,
        engines: &JobEngines<'_>,
        frame: u32,
        samples: u32,
    ) -> Result<(), String> {
        let out = engines
            .output(self.spec.engine)
            .ok_or("the engine has no image")?;
        let rgba = readback::read_rgba8(gpu, &out.texture)
            .map_err(|e| format!("reading a snapshot of frame {frame} failed: {e}"))?;
        self.send(WriteTask::Snapshot {
            path: job::snapshot_path(&self.spec.path(frame), samples),
            size: out.size,
            rgba,
        })
    }

    /// Sends a rendered frame to the denoiser or the writer. Path-traced frames go from
    /// their radiance when they are denoised, saved in a format with more than 8 bits, or
    /// get an EXR copy; everything else from the engine's 8-bit output.
    fn hand_off(
        &mut self,
        gpu: &GpuContext,
        engines: &mut JobEngines<'_>,
        cur: Current,
    ) -> Result<(), String> {
        let path = self.spec.path(cur.frame);
        let format = self.spec.output.format;
        let exr_copy = self.spec.exr_copy_path(cur.frame);
        let pt = self.spec.engine == EngineChoice::PathTracer;
        let denoise = pt && self.spec.pt.denoise && denoise::AVAILABLE;
        if pt
            && (denoise
                || format.wants_radiance()
                || exr_copy.is_some()
                || self.spec.writes_pass_pngs())
        {
            let input = engines
                .pt
                .denoise_input(gpu)
                .map_err(|e| format!("reading frame {} back failed: {e}", cur.frame))?
                .ok_or("the path tracer has no image")?;
            let look = Look::of(&self.spec.scene_at(cur.frame));
            let raw = input.hdr(look.scale());
            let passes = input.pass_layers(look.scale());
            if denoise {
                let guide = match &self.temporal {
                    Some(_) => Some(Guide {
                        albedo: input.features.albedo.clone(),
                        normal: input.features.normal.clone(),
                        depth: engines
                            .pt
                            .read_depth(gpu)
                            .map_err(|e| format!("reading frame {} back failed: {e}", cur.frame))?
                            .unwrap_or_else(|| {
                                vec![aktis_pt::passes::NO_DEPTH; input.features.albedo.len()]
                            }),
                        camera: self.spec.scene_at(cur.frame).camera,
                    }),
                    None => None,
                };
                self.denoising = Some(Denoising {
                    stamp: input.stamp,
                    frame: cur.frame,
                    look,
                    raw,
                    passes,
                    tile: None,
                    last: false,
                    guide,
                });
                self.denoiser
                    .get_or_insert_with(Denoiser::new)
                    .submit(input);
            } else {
                self.send(WriteTask::Hdr {
                    frame: cur.frame,
                    path,
                    format,
                    image: raw,
                    noisy: None,
                    passes,
                    tonemapper: look.tonemapper,
                    exr_copy,
                    pass_pngs: self.spec.writes_pass_pngs(),
                })?;
            }
        } else {
            let out = engines
                .output(self.spec.engine)
                .ok_or("the engine has no image")?;
            let rgba = readback::read_rgba8(gpu, &out.texture)
                .map_err(|e| format!("reading frame {} back failed: {e}", cur.frame))?;
            self.send(WriteTask::Rgba {
                frame: cur.frame,
                path,
                format,
                size: out.size,
                rgba,
            })?;
        }
        // The frame's dump: kept (the command line's --dump) or deleted.
        if pt && let Some(plan) = &self.spec.dumps {
            if plan.keep {
                self.dump(gpu, engines, cur.frame, None)?;
            } else if let Some(path) = self.spec.dump_path(cur.frame) {
                self.send(WriteTask::RemoveDump(path))?;
            }
        }
        self.in_flight.push((cur.frame, cur.started));
        Ok(())
    }

    fn send(&self, task: WriteTask) -> Result<(), String> {
        self.writer
            .as_ref()
            .and_then(|w| w.send(task).ok())
            .ok_or_else(|| "the frame writer stopped".to_owned())
    }

    /// Takes finished denoising and writes.
    fn collect(&mut self, gpu: &GpuContext) -> Result<(), String> {
        if let Some(result) = self.denoiser.as_ref().and_then(Denoiser::try_recv) {
            let Denoising {
                stamp,
                frame,
                look,
                raw,
                passes,
                tile,
                last: last_tile,
                guide,
            } = self.denoising.take().ok_or("unexpected denoise")?;
            let image = result.map_err(|e| format!("denoising frame {frame} failed: {e}"))?;
            if image.stamp != stamp {
                return Err(format!("denoiser returned another image for frame {frame}"));
            }
            if let Some((tile, last)) = tile {
                let denoised = image.hdr(look.scale(), &raw);
                if let Some(o) = &mut self.overview {
                    o.paste(&tile, &denoised, look.tonemapper);
                }
                if self.streaming {
                    self.stream_tile(frame, tile, denoised, Some(raw), passes, last_tile)?;
                    return self.collect_written();
                }
                match last {
                    Some(mut assembly) => {
                        assembly.paste(&tile, &raw, Some(&denoised), &passes);
                        self.finish_tiled(frame, *assembly, look)?;
                    }
                    None => self.assembly.as_mut().ok_or("no tiled frame")?.paste(
                        &tile,
                        &raw,
                        Some(&denoised),
                        &passes,
                    ),
                }
                return self.collect_written();
            }
            let mut denoised = image.hdr(look.scale(), &raw);
            if let Some(guide) = guide {
                self.blend_temporal(gpu, frame, &mut denoised, &guide)?;
            }
            self.send(WriteTask::Hdr {
                frame,
                path: self.spec.path(frame),
                format: self.spec.output.format,
                image: denoised,
                noisy: Some(raw),
                passes,
                tonemapper: look.tonemapper,
                exr_copy: self.spec.exr_copy_path(frame),
                pass_pngs: self.spec.writes_pass_pngs(),
            })?;
        }
        self.collect_written()
    }

    /// Temporal denoising: blends `image` (frame `frame`, denoised) with the history, which
    /// is dropped first when the frames don't follow on (a resume skipped some).
    fn blend_temporal(
        &mut self,
        gpu: &GpuContext,
        frame: u32,
        image: &mut HdrImage,
        guide: &Guide,
    ) -> Result<(), String> {
        let Some(t) = &mut self.temporal else {
            return Ok(());
        };
        let pass = t.pass.get_or_insert_with(|| TemporalDenoiser::new(gpu));
        if t.last.is_none_or(|last| last + 1 != frame) {
            pass.reset();
        }
        t.last = Some(frame);
        image.rgba = pass
            .blend(
                gpu,
                &TemporalFrame {
                    size: image.size,
                    color: &image.rgba,
                    albedo: &guide.albedo,
                    normal: &guide.normal,
                    depth: &guide.depth,
                    camera: &guide.camera,
                },
            )
            .map_err(|e| format!("temporal denoising of frame {frame} failed: {e}"))?;
        Ok(())
    }

    /// Takes the writer's answers.
    fn collect_written(&mut self) -> Result<(), String> {
        while let Ok(result) = self.written.try_recv() {
            let frame = result.map_err(|(_, e)| e)?;
            let started = self
                .in_flight
                .iter()
                .position(|&(f, _)| f == frame)
                .map(|i| self.in_flight.remove(i).1);
            self.done += 1;
            let seconds = started.map_or(0.0, |t| t.elapsed().as_secs_f64());
            self.frame_seconds.push(seconds);
            log::info!("{}", job::frame_log_line(self.done, self.total(), seconds));
        }
        Ok(())
    }

    fn fail(&mut self, message: String, engines: &mut JobEngines<'_>) {
        log::error!("job failed: {message}");
        self.status = JobStatus::Failed(message);
        self.end(engines);
    }

    fn stop_clock(&mut self) {
        if let Some(t) = self.active_since.take() {
            self.elapsed += t.elapsed();
        }
    }

    /// Gives the engines back: restores the path tracer's settings and resets the engine.
    fn end(&mut self, engines: &mut JobEngines<'_>) {
        self.stop_clock();
        self.current = None;
        self.denoiser = None;
        self.denoising = None;
        self.assembly = None;
        self.overview = None;
        // Closing the channel ends the writer once queued frames are written.
        self.writer = None;
        if let Some((settings, budget)) = self.saved_pt.take() {
            engines.pt.settings = settings;
            engines.pt.set_frame_budget(budget);
            engines.pt.set_seed_offset(0);
            engines.pt.set_tile(None);
        }
        self.temporal = None;
        engines.pt.set_depth_feature(false);
        engines.get(self.spec.engine).reset();
    }
}

#[cfg(test)]
mod bench;
#[cfg(test)]
mod tests;
