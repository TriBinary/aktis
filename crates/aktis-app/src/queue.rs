//! The render queue (M7 task 9b): jobs as project snapshots, their order and status, saved
//! as `queue.toml` in the project folder (M9 task 7; an untitled project's with the app). Running them is the app's job ([`crate::job_runner`] per job, world and
//! shader-pack switching in `app.rs`). Behaviour: `docs/subsystems/app.md` → "Render queue".

use crate::strings::tr;
use serde::{Deserialize, Serialize};

use crate::job::{FrameOutput, JobKind, JobSpec, JobTarget, PtJobSettings};
use crate::loader::LoadRequest;
use crate::project_file::{EngineChoice, ProjectFile};

/// Where a queued job stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum QueueStatus {
    /// Waiting for Start.
    Queued,
    /// Loading its world or building its shader pack.
    Preparing,
    /// Rendering (or pausing).
    Rendering,
    /// Paused by the user.
    Paused,
    /// ffmpeg is encoding the frames.
    Encoding,
    /// Every frame written.
    Done,
    /// Stopped by an error.
    Failed(String),
    /// Stopped by Cancel.
    Cancelled,
    /// The app closed while it ran; Start resumes it.
    Interrupted,
}

impl QueueStatus {
    /// Whether Start picks it up.
    pub fn is_waiting(&self) -> bool {
        matches!(self, Self::Queued | Self::Interrupted)
    }

    /// Whether it is the queue's current job.
    pub fn is_running(&self) -> bool {
        matches!(
            self,
            Self::Preparing | Self::Rendering | Self::Paused | Self::Encoding
        )
    }

    /// Whether it has stopped for good (Run again puts it back).
    pub fn is_finished(&self) -> bool {
        matches!(self, Self::Done | Self::Failed(_) | Self::Cancelled)
    }

    /// Label for the job row.
    pub fn label(&self) -> &str {
        match self {
            Self::Queued => tr().queued,
            Self::Preparing => tr().loading,
            Self::Rendering => tr().rendering,
            Self::Paused => tr().paused,
            Self::Encoding => tr().encoding,
            Self::Done => tr().done,
            Self::Failed(_) => tr().failed,
            Self::Cancelled => tr().cancelled,
            Self::Interrupted => tr().interrupted,
        }
    }
}

/// One job: a snapshot of the project (in the project-file format) and where its frames go.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueuedJob {
    /// Unique within the queue.
    pub id: u64,
    /// Shown in the list (the frames' file name).
    pub name: String,
    /// Animation or still.
    pub kind: JobKind,
    /// The project as `*.aktis.toml` text, taken at Add.
    pub project: String,
    /// The still's frame (the playhead at Add).
    pub still_frame: u32,
    /// For the list: the engine, the output size and the frames (from the snapshot).
    pub engine: EngineChoice,
    /// Output size asked for.
    pub size: (u32, u32),
    /// Frames from in to out (a still: its frame).
    pub frames: std::ops::Range<u32>,
    /// Where the frames go.
    pub target: JobTarget,
    /// The video ffmpeg makes from the frames (`None` = a PNG sequence); format, quality
    /// and Keep frames come from the snapshot's `[output]`.
    #[serde(default)]
    pub video: Option<std::path::PathBuf>,
    /// The next run only encodes (Encode again: the frames are on disk).
    #[serde(default)]
    pub encode_only: bool,
    /// An Image project's render into `renders/` (M15): path-traced frames also write an
    /// EXR copy, and progress snapshots follow `[engine] snapshot_every`.
    #[serde(default)]
    pub history: bool,
    /// The next run renders every frame, replacing files (cleared once it starts, so a
    /// resume keeps what that run wrote).
    pub replace: bool,
    /// Where it stands.
    pub status: QueueStatus,
    /// Frames written in its last run.
    pub frames_done: u32,
}

impl QueuedJob {
    /// The snapshot as a project.
    pub fn project(&self) -> Result<ProjectFile, String> {
        ProjectFile::from_job_toml(&self.project).map_err(|e| format!("broken job snapshot: {e}"))
    }

    /// What the next run renders, at most `max_dimension` pixels per side.
    pub fn spec(&self, max_dimension: u32) -> Result<JobSpec, String> {
        let p = self.project()?;
        let mut spec = spec_from(
            &p,
            self.kind,
            self.still_frame,
            self.target.clone(),
            !self.replace,
            max_dimension,
        );
        if self.history {
            spec.output.exr_copy = true;
            spec.output.snapshot_every = p.engine.snapshot_every;
        }
        Ok(spec)
    }
}

/// The job spec for project `p`.
pub fn spec_from(
    p: &ProjectFile,
    kind: JobKind,
    still_frame: u32,
    target: JobTarget,
    skip_existing: bool,
    max_dimension: u32,
) -> JobSpec {
    JobSpec {
        kind,
        engine: p.engine.kind,
        pt: PtJobSettings {
            spp: p.engine.spp,
            bounces: p.engine.bounces,
            pbr: p.engine.pbr,
            denoise: p.engine.denoise,
            temporal_denoise: p.engine.temporal_denoise,
            lighting: p.engine.lighting,
        },
        scene: p.scene.clone(),
        timeline: p.timeline.clone(),
        frames: match kind {
            JobKind::Animation => p.timeline.frame_range(),
            JobKind::Still => still_frame..still_frame + 1,
        },
        // The path tracer renders images past the GPU's limits in tiles (M15 task 9); the
        // other engines render them smaller.
        size: if p.engine.kind == EngineChoice::PathTracer {
            p.canvas.size()
        } else {
            p.canvas.fitted(max_dimension)
        },
        target,
        skip_existing,
        // Motion blur is for Video projects only (answer 4).
        shutter_angle: match p.mode {
            crate::project_file::ProjectMode::Video => p.output.shutter_angle,
            crate::project_file::ProjectMode::Image => 0,
        },
        // The format of the frames: the image sequence's, else PNG (for ffmpeg).
        output: FrameOutput {
            format: p.output.format.frames(),
            pass_pngs: p.engine.pass_pngs,
            ..FrameOutput::default()
        },
        dumps: None,
        seed_offset: 0,
        follow_camera: p.output.follow_camera,
    }
}

/// What [`RenderQueue::add`] needs besides the project.
#[derive(Debug, Clone, PartialEq)]
pub struct NewJob {
    /// The frames' file name.
    pub name: String,
    /// Animation or still.
    pub kind: JobKind,
    /// The still's frame.
    pub still_frame: u32,
    /// Where the frames go.
    pub target: JobTarget,
    /// The video file (animations with a video format).
    pub video: Option<std::path::PathBuf>,
    /// The first run replaces frames already there.
    pub replace: bool,
    /// An Image project's render into `renders/` ([`QueuedJob::history`]).
    pub history: bool,
}

/// The ordered jobs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RenderQueue {
    /// Top to bottom.
    pub jobs: Vec<QueuedJob>,
    next_id: u64,
}

/// The queue file in a project folder.
pub const FILE_NAME: &str = "queue.toml";

impl RenderQueue {
    /// Reads `queue.toml` from the project folder `root` (restored: running jobs become
    /// Interrupted); `Ok(None)` when there is none.
    pub fn read(root: &std::path::Path) -> anyhow::Result<Option<Self>> {
        use anyhow::Context;
        let path = root.join(FILE_NAME);
        if !path.is_file() {
            return Ok(None);
        }
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("can't read {}", path.display()))?;
        let queue: Self = toml::from_str(&text)
            .with_context(|| format!("{} is not a valid queue", path.display()))?;
        Ok(Some(queue.restored()))
    }

    /// Writes `queue.toml` into the project folder `root` through a temporary file; an empty
    /// queue removes the file.
    pub fn write(&self, root: &std::path::Path) -> anyhow::Result<()> {
        use anyhow::Context;
        let path = root.join(FILE_NAME);
        if self.jobs.is_empty() {
            if path.exists() {
                std::fs::remove_file(&path)
                    .with_context(|| format!("can't remove {}", path.display()))?;
            }
            return Ok(());
        }
        let text = toml::to_string_pretty(self).context("can't write the queue")?;
        let tmp = root.join(format!("{FILE_NAME}.tmp"));
        std::fs::write(&tmp, text).with_context(|| format!("can't write {}", tmp.display()))?;
        std::fs::rename(&tmp, &path).with_context(|| format!("can't write {}", path.display()))
    }

    /// After reading the saved queue: jobs that were running are Interrupted.
    pub fn restored(mut self) -> Self {
        for job in &mut self.jobs {
            if job.status.is_running() {
                job.status = QueueStatus::Interrupted;
            }
        }
        self.next_id = self.jobs.iter().map(|j| j.id + 1).max().unwrap_or(0);
        self
    }

    /// Adds a job at the bottom and returns its id. `project` is copied as text, so later
    /// edits don't reach it.
    pub fn add(&mut self, project: &ProjectFile, job: NewJob) -> Result<u64, String> {
        let NewJob {
            name,
            kind,
            still_frame,
            target,
            video,
            replace,
            history,
        } = job;
        let text = project
            .to_toml()
            .map_err(|e| format!("can't snapshot the project: {e}"))?;
        let id = self.next_id;
        self.next_id += 1;
        let spec = spec_from(project, kind, still_frame, target.clone(), false, u32::MAX);
        self.jobs.push(QueuedJob {
            id,
            name,
            kind,
            project: text,
            still_frame,
            engine: spec.engine,
            size: project.canvas.size(),
            frames: spec.frames,
            target,
            video: video.filter(|_| kind == JobKind::Animation),
            encode_only: false,
            history,
            replace,
            status: QueueStatus::Queued,
            frames_done: 0,
        });
        Ok(id)
    }

    /// The job with `id`.
    pub fn get(&self, id: u64) -> Option<&QueuedJob> {
        self.jobs.iter().find(|j| j.id == id)
    }

    /// The job with `id`, mutable.
    pub fn get_mut(&mut self, id: u64) -> Option<&mut QueuedJob> {
        self.jobs.iter_mut().find(|j| j.id == id)
    }

    fn index(&self, id: u64) -> Option<usize> {
        self.jobs.iter().position(|j| j.id == id)
    }

    /// The first job Start would run.
    pub fn next_waiting(&self) -> Option<u64> {
        self.jobs
            .iter()
            .find(|j| j.status.is_waiting())
            .map(|j| j.id)
    }

    /// Moves a job up (`-1`) or down (`+1`); the running job and its place stay put.
    pub fn shift(&mut self, id: u64, by: isize) {
        let Some(i) = self.index(id) else { return };
        let j = i as isize + by;
        if j < 0 || j as usize >= self.jobs.len() {
            return;
        }
        let j = j as usize;
        if self.jobs[i].status.is_running() || self.jobs[j].status.is_running() {
            return;
        }
        self.jobs.swap(i, j);
    }

    /// Adds a copy right below, queued, as a new run (resuming over what's on disk).
    pub fn duplicate(&mut self, id: u64) {
        let Some(i) = self.index(id) else { return };
        let mut copy = self.jobs[i].clone();
        copy.id = self.next_id;
        self.next_id += 1;
        copy.status = QueueStatus::Queued;
        copy.frames_done = 0;
        copy.encode_only = false;
        self.jobs.insert(i + 1, copy);
    }

    /// Removes a job that isn't running.
    pub fn remove(&mut self, id: u64) {
        if let Some(i) = self
            .index(id)
            .filter(|&i| !self.jobs[i].status.is_running())
        {
            self.jobs.remove(i);
        }
    }

    /// Puts a finished job back as queued; its next run skips frames already on disk.
    pub fn run_again(&mut self, id: u64) {
        if let Some(job) = self.get_mut(id).filter(|j| j.status.is_finished()) {
            job.status = QueueStatus::Queued;
            job.frames_done = 0;
            job.encode_only = false;
        }
    }

    /// Puts a finished video job back to encode only (its frames are on disk).
    pub fn encode_again(&mut self, id: u64) {
        if let Some(job) = self
            .get_mut(id)
            .filter(|j| j.video.is_some() && j.status.is_finished())
        {
            job.status = QueueStatus::Queued;
            job.encode_only = true;
        }
    }

    /// Removes the jobs that are done.
    pub fn clear_finished(&mut self) {
        self.jobs.retain(|j| j.status != QueueStatus::Done);
    }
}

/// Whether a job needing `wanted` must load it first: the world on screen is another one
/// (world, selection, packs or texture cap differ) or there is none.
pub fn needs_load(wanted: &LoadRequest, shown: Option<&LoadRequest>) -> bool {
    shown != Some(wanted)
}

/// Engine label for the list.
pub fn engine_label(engine: EngineChoice) -> &'static str {
    match engine {
        EngineChoice::Preview => tr().preview,
        EngineChoice::PathTracer => tr().path_tracer,
        EngineChoice::ShaderPack => tr().shader_pack,
    }
}

#[cfg(test)]
mod tests;
