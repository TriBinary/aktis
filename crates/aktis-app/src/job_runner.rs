//! Runs one render job on the UI thread, a slice per UI frame, through the same engine
//! instances as the viewport (M7 task 9a). Behaviour: `docs/subsystems/app.md` → "Render
//! jobs".
//!
//! Each render waits for the GPU before the next, so a slice is 50 ms of GPU work and the
//! window stays responsive. Per frame: reset the engine, render (the preview once; the path tracer pass after pass
//! until its spp; a shader pack once, after 16 warm-up frames before the first frame and
//! after any gap, such as frames a resume skips),
//! then hand the image off: read back and queue for the PNG writer thread, or with Denoise
//! read back the path tracer's radiance for the denoiser worker (its result is tonemapped
//! and written on the writer thread). The next frame renders while earlier ones are written
//! or denoised; at most [`MAX_IN_FLIGHT`] frames wait.

use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use aktis_pt::denoise::{self, DenoisedImage, Denoiser, Stamp};
use aktis_pt::{PathTracer, PathTracerSettings, PtView};
use aktis_render::preview::PreviewRenderer;
use aktis_render::{EngineOutput, FrameInput, GpuContext, RenderEngine, readback};
use aktis_sp::engine::{ShaderPackEngine, WARM_UP_FRAMES};
use eframe::egui_wgpu::wgpu;
use glam::Vec3;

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

/// An image for the writer thread.
enum WriteTask {
    /// Tonemapped RGBA8 read back from the engine.
    Rgba {
        frame: u32,
        path: std::path::PathBuf,
        size: (u32, u32),
        rgba: Vec<u8>,
    },
    /// A denoised path-tracer image, tonemapped on the writer thread.
    Denoised {
        frame: u32,
        path: std::path::PathBuf,
        image: DenoisedImage,
        exposure: f32,
    },
}

/// The writer thread's answer: the frame written, or the frame and the error.
type WriteResult = Result<u32, (u32, String)>;

fn spawn_writer() -> (Sender<WriteTask>, Receiver<WriteResult>) {
    let (tx, tasks) = mpsc::channel::<WriteTask>();
    let (results_tx, results) = mpsc::channel();
    std::thread::Builder::new()
        .name("aktis frame writer".into())
        .spawn(move || {
            for task in tasks {
                let (frame, path, size, rgba) = match task {
                    WriteTask::Rgba {
                        frame,
                        path,
                        size,
                        rgba,
                    } => (frame, path, size, rgba),
                    WriteTask::Denoised {
                        frame,
                        path,
                        image,
                        exposure,
                    } => {
                        let rgba = image
                            .color
                            .iter()
                            .flat_map(|&c| {
                                let [r, g, b] = aktis_pt::color::display(Vec3::from(c), exposure);
                                [r, g, b, 255]
                            })
                            .collect();
                        (frame, path, image.size, rgba)
                    }
                };
                let result = write_frame(&path, size, &rgba)
                    .map(|()| frame)
                    .map_err(|e| (frame, format!("can't write {}: {e}", path.display())));
                if results_tx.send(result).is_err() {
                    break;
                }
            }
        })
        .expect("spawning the frame writer thread");
    (tx, results)
}

/// Writes the PNG under a temporary name, then renames it, so a frame cut off by a crash
/// never looks finished to a resume.
fn write_frame(path: &std::path::Path, size: (u32, u32), rgba: &[u8]) -> Result<(), String> {
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = std::path::PathBuf::from(part);
    aktis_render::export::write_png(&part, size.0, size.1, rgba).map_err(|e| e.to_string())?;
    std::fs::rename(&part, path).map_err(|e| e.to_string())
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
    denoising: Option<(Stamp, u32, f32)>,
    denoiser: Option<Denoiser>,
    writer: Option<Sender<WriteTask>>,
    written: Receiver<WriteResult>,
    done: u32,
    /// Seconds from start to file of each written frame, in order written.
    frame_seconds: Vec<f64>,
    /// Rendering time before the current stretch (pauses don't count).
    elapsed: Duration,
    active_since: Option<Instant>,
    /// The path tracer's settings before the job (restored when it ends).
    saved_pt: Option<PathTracerSettings>,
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
            saved_pt = Some(engines.pt.settings.clone());
            let s = &mut engines.pt.settings;
            s.view = PtView::Path;
            s.target_spp = spec.pt.spp;
            s.max_bounces = spec.pt.bounces;
            s.pbr = spec.pt.pbr;
            spec.pt.lighting.apply(s);
        }
        engines.preview.set_overlay(None);
        let (writer, written) = spawn_writer();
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
                    cur.finished = match engine.progress() {
                        Some(p) => p.is_done(),
                        None => cur.renders_left == 0,
                    };
                    self.current = Some(cur);
                }
                None => {
                    let ending = self.next >= self.todo.len();
                    let holding = !matches!(self.status, JobStatus::Rendering);
                    if ending || holding || self.in_flight.len() >= MAX_IN_FLIGHT {
                        break;
                    }
                    self.start_frame(engines);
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

    fn start_frame(&mut self, engines: &mut JobEngines<'_>) {
        let frame = self.todo[self.next];
        self.next += 1;
        engines.get(self.spec.engine).reset();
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
            finished: false,
        });
    }

    /// Sends a rendered frame to the denoiser or the writer.
    fn hand_off(
        &mut self,
        gpu: &GpuContext,
        engines: &mut JobEngines<'_>,
        cur: Current,
    ) -> Result<(), String> {
        let path = self.spec.path(cur.frame);
        if self.spec.engine == EngineChoice::PathTracer
            && self.spec.pt.denoise
            && denoise::AVAILABLE
        {
            let input = engines
                .pt
                .denoise_input(gpu)
                .map_err(|e| format!("reading frame {} back failed: {e}", cur.frame))?
                .ok_or("the path tracer has no image to denoise")?;
            let exposure = self.spec.scene_at(cur.frame).camera.exposure;
            self.denoising = Some((input.stamp, cur.frame, exposure));
            self.denoiser
                .get_or_insert_with(Denoiser::new)
                .submit(input);
        } else {
            let out = engines
                .output(self.spec.engine)
                .ok_or("the engine has no image")?;
            let rgba = readback::read_rgba8(gpu, &out.texture)
                .map_err(|e| format!("reading frame {} back failed: {e}", cur.frame))?;
            self.send(WriteTask::Rgba {
                frame: cur.frame,
                path,
                size: out.size,
                rgba,
            })?;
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
            let (stamp, frame, exposure) = self.denoising.take().ok_or("unexpected denoise")?;
            let image = result.map_err(|e| format!("denoising frame {frame} failed: {e}"))?;
            if image.stamp != stamp {
                return Err(format!("denoiser returned another image for frame {frame}"));
            }
            self.send(WriteTask::Denoised {
                frame,
                path: self.spec.path(frame),
                image,
                exposure,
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
        if let Some(settings) = self.saved_pt.take() {
            engines.pt.settings = settings;
        }
        engines.get(self.spec.engine).reset();
    }
}

#[cfg(test)]
mod bench;
#[cfg(test)]
mod tests;
