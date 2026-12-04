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

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use aktis_pt::denoise::{self, Denoiser, Stamp};
use aktis_pt::dump::Dump;
use aktis_pt::{PathTracer, PathTracerSettings, PtView};
use aktis_render::export::{self, ExrLayer, HdrImage, ImageFormat};
use aktis_render::preview::PreviewRenderer;
use aktis_render::tonemap::Look;
use aktis_render::{EngineOutput, FrameInput, GpuContext, RenderEngine, readback};
use aktis_scene::Tonemapper;
use aktis_sp::engine::{ShaderPackEngine, WARM_UP_FRAMES};
use eframe::egui_wgpu::wgpu;

use crate::job::{self, JobSpec, JobStatus};
use crate::project_file::EngineChoice;

/// Frames rendered but not yet written (or denoised) before the next one waits.
pub const MAX_IN_FLIGHT: usize = 2;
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

type Writer = (
    Sender<WriteTask>,
    Receiver<WriteResult>,
    std::thread::JoinHandle<()>,
);

fn spawn_writer() -> Writer {
    let (tx, tasks) = mpsc::channel::<WriteTask>();
    let (results_tx, results) = mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("aktis frame writer".into())
        .spawn(move || {
            for task in tasks {
                if let Some(result) = write_task(task)
                    && results_tx.send(result).is_err()
                {
                    break;
                }
            }
        })
        .expect("spawning the frame writer thread");
    (tx, results, thread)
}

/// Writes a file under a temporary name (`<file>.part`), then renames it, so a frame cut
/// off by a crash never looks finished to a resume.
fn write_atomic(
    path: &Path,
    write: impl FnOnce(&Path) -> Result<(), export::ExportError>,
) -> Result<(), String> {
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let fail = |e: String| format!("can't write {}: {e}", path.display());
    write(&part).map_err(|e| fail(e.to_string()))?;
    std::fs::rename(&part, path).map_err(|e| fail(e.to_string()))
}

/// The frame with the denoiser.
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
    done: u32,
    /// Seconds from start to file of each written frame, in order written.
    frame_seconds: Vec<f64>,
    /// Rendering time before the current stretch (pauses don't count).
    elapsed: Duration,
    active_since: Option<Instant>,
    /// The path tracer's settings and frame budget before the job (restored when it ends;
    /// a job traces one pass per `render`, so it can save snapshots between them).
    saved_pt: Option<(PathTracerSettings, Option<Duration>)>,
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
    pub fn start(spec: JobSpec, engines: &mut JobEngines<'_>) -> Self {
        let mut saved_pt = None;
        if spec.engine == EngineChoice::PathTracer {
            saved_pt = Some((engines.pt.settings.clone(), engines.pt.frame_budget()));
            engines.pt.set_frame_budget(None);
            engines.pt.set_seed_offset(spec.seed_offset);
            let s = &mut engines.pt.settings;
            s.view = PtView::Path;
            s.target_spp = spec.pt.spp;
            s.max_bounces = spec.pt.bounces;
            s.pbr = spec.pt.pbr;
            spec.pt.lighting.apply(s);
        }
        engines.preview.set_overlay(None);
        let (writer, written, writer_thread) = spawn_writer();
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
            spec,
            status: JobStatus::Rendering,
            current: None,
            in_flight: Vec::new(),
            denoising: None,
            denoiser: None,
            writer: Some(writer),
            written,
            writer_thread: Some(writer_thread),
            done: 0,
            frame_seconds: Vec::new(),
            elapsed: Duration::ZERO,
            active_since: Some(Instant::now()),
            saved_pt,
        }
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
        if let Err(e) = self.collect() {
            return self.fail(e, engines);
        }
        let deadline = Instant::now() + STEP_BUDGET;
        loop {
            match self.current {
                Some(cur) if cur.finished => {
                    if self.denoising.is_some() {
                        break; // wait for the denoiser
                    }
                    if let Err(e) = self.hand_off(gpu, engines, cur) {
                        return self.fail(e, engines);
                    }
                    self.current = None;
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
                        if let Err(e) = self.dump(gpu, engines, cur.frame) {
                            return self.fail(e, engines);
                        }
                    }
                    if let Some(p) = progress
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
                    self.start_frame(gpu, engines);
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
        engines.get(self.spec.engine).reset();
        let resumed = self.spec.engine == EngineChoice::PathTracer
            && self.load_dump(gpu, engines.pt, frame)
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
        });
    }

    /// Loads `frame`'s dump into the path tracer when there is one of this job (same project
    /// hash, frame and size, its samples from the job's seed offset on, no more than its
    /// spp); returns whether it did. Another render's dump is left to be replaced.
    fn load_dump(&self, gpu: &GpuContext, pt: &mut PathTracer, frame: u32) -> bool {
        let (Some(plan), Some(path)) = (&self.spec.dumps, self.spec.dump_path(frame)) else {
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
        let fits = dump.hash == plan.hash
            && dump.frame == frame
            && dump.accumulation.size == self.spec.size
            && dump.ranges == aktis_pt::dump::one_range(start, dump.samples())
            && dump.samples() <= self.spec.pt.spp;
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

    /// Sends a dump of the path tracer's accumulation of `frame` to the writer (with a dump
    /// plan and a pass done).
    fn dump(&self, gpu: &GpuContext, engines: &JobEngines<'_>, frame: u32) -> Result<(), String> {
        let (Some(plan), Some(path)) = (&self.spec.dumps, self.spec.dump_path(frame)) else {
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
                self.dump(gpu, engines, cur.frame)?;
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
        if pt && (denoise || format.wants_radiance() || exr_copy.is_some()) {
            let input = engines
                .pt
                .denoise_input(gpu)
                .map_err(|e| format!("reading frame {} back failed: {e}", cur.frame))?
                .ok_or("the path tracer has no image")?;
            let look = Look::of(&self.spec.scene_at(cur.frame));
            let raw = input.hdr(look.scale());
            let passes = input.pass_layers(look.scale());
            if denoise {
                self.denoising = Some(Denoising {
                    stamp: input.stamp,
                    frame: cur.frame,
                    look,
                    raw,
                    passes,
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
                self.dump(gpu, engines, cur.frame)?;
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
    fn collect(&mut self) -> Result<(), String> {
        if let Some(result) = self.denoiser.as_ref().and_then(Denoiser::try_recv) {
            let Denoising {
                stamp,
                frame,
                look,
                raw,
                passes,
            } = self.denoising.take().ok_or("unexpected denoise")?;
            let image = result.map_err(|e| format!("denoising frame {frame} failed: {e}"))?;
            if image.stamp != stamp {
                return Err(format!("denoiser returned another image for frame {frame}"));
            }
            self.send(WriteTask::Hdr {
                frame,
                path: self.spec.path(frame),
                format: self.spec.output.format,
                image: image.hdr(look.scale(), &raw),
                noisy: Some(raw),
                passes,
                tonemapper: look.tonemapper,
                exr_copy: self.spec.exr_copy_path(frame),
            })?;
        }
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
        // Closing the channel ends the writer once queued frames are written.
        self.writer = None;
        if let Some((settings, budget)) = self.saved_pt.take() {
            engines.pt.settings = settings;
            engines.pt.set_frame_budget(budget);
            engines.pt.set_seed_offset(0);
        }
        engines.get(self.spec.engine).reset();
    }
}

#[cfg(test)]
mod bench;
#[cfg(test)]
mod tests;
