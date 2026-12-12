//! Video-workspace parts: playback, the Orbit helper, the bottom panel (timeline and
//! render queue), jobs and video encoding.

use super::*;
use crate::strings::{fill, tr};

impl AktisApp {
    /// The camera-path overlay: only with the Preview engine selected and the Timeline tab
    /// open.
    pub(in crate::app) fn path_overlay(&self) -> Option<aktis_render::path_overlay::PathOverlay> {
        let timeline_shown =
            self.timeline_panel.open && self.timeline_panel.tab == timeline_panel::Tab::Timeline;
        if self.engine != EngineChoice::Preview || !timeline_shown {
            return None;
        }
        playback::path_overlay(&self.timeline, self.playhead)
    }
    /// Opens the Orbit dialog around the selection's centre at the camera's height (without
    /// a world: 32 blocks ahead of the camera).
    pub(in crate::app) fn open_orbit_dialog(&mut self) {
        let camera = self.shown_scene().camera;
        let centre = match &self.session.world {
            Some(w) => {
                let c = w.blocks.center.as_vec3() + Vec3::new(0.5, 0.0, 0.5);
                Vec3::new(c.x, camera.position.y, c.z)
            }
            None => {
                let f = camera.forward();
                let ahead = Vec3::new(f.x, 0.0, f.z).normalize_or(Vec3::Z) * 32.0;
                camera.position + ahead
            }
        };
        self.orbit_dialog = Some(Orbit::around(centre, &camera, self.playhead));
    }
    /// Whether the render queue runs (the engines, world and shader pack belong to it;
    /// Render, Output, the Project panel, playback and New/Open are locked).
    pub(in crate::app) fn job_active(&self) -> bool {
        self.queue_running || self.engines_busy()
    }
    /// Runs the queue for this frame: the job's slice of work, its status in the list, and
    /// between jobs the next one's world load and shader-pack build.
    pub(in crate::app) fn step_queue(&mut self, ctx: &egui::Context) {
        if let Some((id, encoder)) = &self.session.encoder {
            match encoder.try_result() {
                None => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(200));
                    return;
                }
                Some(result) => {
                    let id = *id;
                    self.session.encoder = None;
                    self.finish_encode(id, result);
                }
            }
        }
        // A Follow camera job's next frame needs the area moved first (M22 task 2).
        if let Some((frame, chunk)) = self.session.job.as_ref().and_then(|j| j.next_area()) {
            self.follow_job_camera(frame, chunk, ctx);
        }
        if let Some(job) = &mut self.session.job {
            let mut engines = JobEngines {
                preview: &mut self.session.preview,
                pt: &mut self.session.path_tracer,
                sp: &mut self.session.shader_packs.engine,
            };
            job.step(&self.session.gpu, &mut engines);
            let status = job.status().clone();
            let done = job.done();
            if let Some(entry) = self.queue_job.and_then(|id| self.queue.get_mut(id)) {
                entry.frames_done = done;
                entry.status = match &status {
                    JobStatus::Rendering | JobStatus::Pausing => QueueStatus::Rendering,
                    JobStatus::Paused => QueueStatus::Paused,
                    JobStatus::Done => QueueStatus::Done,
                    JobStatus::Failed(e) => QueueStatus::Failed(e.clone()),
                    JobStatus::Cancelled => QueueStatus::Cancelled,
                };
            }
            match status {
                JobStatus::Rendering | JobStatus::Pausing => {
                    ctx.request_repaint();
                    return;
                }
                JobStatus::Paused => return,
                ended => {
                    // The viewport's scheduler takes the engines back.
                    self.session.job = None;
                    let id = self.queue_job.take();
                    self.session.viewport.invalidate();
                    self.image_job_ended(id, &ended);
                    if ended == JobStatus::Cancelled {
                        self.finish_queue();
                        return;
                    }
                    // A video job encodes its frames next.
                    if let Some(id) = id.filter(|&id| {
                        ended == JobStatus::Done
                            && self.queue.get(id).is_some_and(|j| j.video.is_some())
                    }) {
                        self.start_encode(id);
                        return;
                    }
                }
            }
        }
        if !self.queue_running {
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        let id = match self.queue_job.or_else(|| self.queue.next_waiting()) {
            Some(id) => id,
            None => return self.finish_queue(),
        };
        self.queue_job = Some(id);
        let Some(entry) = self.queue.get(id).cloned() else {
            self.queue_job = None;
            return;
        };
        let project = match entry.project() {
            Ok(p) => p,
            Err(e) => return self.fail_queued(id, e),
        };
        let request = match project.request() {
            Ok(r) => r,
            Err(missing) => return self.fail_queued(id, missing.join(" ")),
        };
        if entry.encode_only {
            // Encode again: the frames are on disk; no world or engine needed.
            return self.start_encode(id);
        }
        if let Some(e) = self.queue.get_mut(id) {
            e.status = QueueStatus::Preparing;
        }
        // The job's world: wait for a running load, else load it if it isn't on screen.
        if self.session.load.is_some() {
            return;
        }
        let shown = self.session.world.as_ref().map(|w| &w.request);
        if queue::needs_load(&request, shown) {
            if self.queue_loading.as_ref() == Some(&request) {
                // Loaded and still not on screen: the load failed.
                let why = self
                    .error
                    .clone()
                    .unwrap_or_else(|| tr().loading_the_world_failed.to_owned());
                self.queue_loading = None;
                return self.fail_queued(id, why);
            }
            // The job's keyed camera at its in point (M20 task 4).
            let keyed = self.keyed_camera_position(
                &project.timeline,
                &project.scene,
                project.timeline.in_point,
            );
            self.start_queue_load(request.clone(), keyed);
            self.queue_loading = Some(request);
            return;
        }
        self.queue_loading = None;
        // The job's engine geometry (built on demand, ADR 0020).
        self.queue_engine = Some(project.engine.kind);
        if project.engine.kind != EngineChoice::ShaderPack
            && !self.engine_resident(project.engine.kind)
        {
            return;
        }
        // The job's shader pack: built for this world before rendering.
        if project.engine.kind == EngineChoice::ShaderPack {
            let Some(pack) = project.engine.shader_pack.clone() else {
                return self.fail_queued(id, tr().the_job_names_no_shader_pack.to_owned());
            };
            let options = project
                .engine
                .shader_options
                .get(&crate::packs::pack_name(&pack))
                .cloned()
                .unwrap_or_default();
            self.queue_pack = Some((pack.clone(), options.clone()));
            match self
                .session
                .shader_packs
                .ready_for(&pack, &options, self.session.world_version)
            {
                None => return,
                Some(Err(e)) => {
                    return self.fail_queued(id, fill(tr().shader_pack_2, &[("e", &e)]));
                }
                Some(Ok(())) => {}
            }
        }
        let max = self.session.gpu.device.limits().max_texture_dimension_2d;
        let mut spec = match entry.spec(max) {
            Ok(spec) => spec,
            Err(e) => return self.fail_queued(id, e),
        };
        // Path-traced frames dump into the project folder and continue from their dumps.
        if spec.engine == EngineChoice::PathTracer
            && let Some(root) = self.project_root()
        {
            spec.dumps = Some(crate::dumps::DumpPlan::new(
                &root,
                &project,
                entry.project.clone(),
                spec.size,
                project.engine.dump_every,
            ));
        }
        // A video's `<name>_frames/` folder doesn't exist before its first run.
        if let JobTarget::Sequence { dir, .. } = &spec.target
            && let Err(e) = std::fs::create_dir_all(dir)
        {
            return self.fail_queued(
                id,
                fill(tr().can_t_create, &[("dir", &dir.display()), ("e", &e)]),
            );
        }
        if let Some(e) = self.queue.get_mut(id) {
            e.replace = false;
            e.status = QueueStatus::Rendering;
            e.frames_done = 0;
        }
        self.playback.pause();
        let mut engines = JobEngines {
            preview: &mut self.session.preview,
            pt: &mut self.session.path_tracer,
            sp: &mut self.session.shader_packs.engine,
        };
        self.follow_asked = None;
        self.session.job = Some(JobRunner::start(spec, &mut engines));
        self.session.viewport.invalidate();
        ctx.request_repaint();
    }
    /// Starts ffmpeg over job `id`'s frames (all must be on disk).
    pub(in crate::app) fn start_encode(&mut self, id: u64) {
        let Some(entry) = self.queue.get(id).cloned() else {
            return;
        };
        let (project, spec) = match entry.project().and_then(|p| Ok((p, entry.spec(u32::MAX)?))) {
            Ok(x) => x,
            Err(e) => return self.fail_queued(id, e),
        };
        let (Some(video), JobTarget::Sequence { dir, name }) = (entry.video.clone(), &spec.target)
        else {
            return self.fail_queued(id, tr().the_job_has_no_video_to.to_owned());
        };
        if !project.output.format.is_video() {
            return self.fail_queued(id, tr().the_job_s_format_isn_t.to_owned());
        }
        let (ffmpeg, codec) = match &self.ffmpeg {
            Ok(f) => match f.codec(project.output.format) {
                Some(codec) => (f.path.clone(), codec),
                None => {
                    let why = fill(
                        tr().the_ffmpeg_in_use_can_t,
                        &[("format", &project.output.format.label())],
                    );
                    return self.fail_queued(id, why);
                }
            },
            Err(e) => {
                let why = format!("{e}. {}", ffmpeg::install_hint());
                return self.fail_queued(id, why);
            }
        };
        let missing = spec
            .frames
            .clone()
            .filter(|&f| !spec.path(f).is_file())
            .count();
        if missing > 0 {
            return self.fail_queued(
                id,
                fill(
                    tr().frame_s_missing_in_run_again,
                    &[("missing", &missing), ("dir", &dir.display())],
                ),
            );
        }
        let first = spec.path(spec.frames.start);
        let dims = ::image::ImageReader::open(&first)
            .map_err(::image::ImageError::IoError)
            .and_then(|r| r.into_dimensions());
        let size = match dims {
            Ok((w, h)) => [w, h],
            Err(e) => return self.fail_queued(id, format!("{}: {e}", first.display())),
        };
        let input = ffmpeg::EncodeInput {
            codec,
            quality: project.output.quality,
            fps: project.timeline.fps,
            size,
            pattern: crate::job::frame_pattern(dir, name, spec.frames.end.saturating_sub(1)),
            start_number: u64::from(spec.frames.start) + 1,
            frames: spec.frame_count(),
            output: video,
            alpha: spec.scene.sky.transparent,
        };
        match Encoder::spawn(&ffmpeg, &input) {
            Ok(encoder) => {
                if let Some(e) = self.queue.get_mut(id) {
                    e.status = QueueStatus::Encoding;
                    e.encode_only = false;
                }
                self.queue_job = Some(id);
                self.session.encoder = Some((id, encoder));
            }
            Err(e) => self.fail_queued(id, e),
        }
    }
    /// ffmpeg finished for job `id`: Done (frames deleted unless Keep frames) or Failed (the
    /// frames stay for Encode again).
    pub(in crate::app) fn finish_encode(&mut self, id: u64, result: Result<(), String>) {
        self.queue_job = None;
        let Some(entry) = self.queue.get(id).cloned() else {
            return;
        };
        if let Err(e) = result {
            return self.fail_queued(id, e);
        }
        let keep = entry
            .project()
            .map(|p| p.output.keep_frames)
            .unwrap_or(true);
        if let (false, Ok(spec)) = (keep, entry.spec(u32::MAX)) {
            for f in spec.frames.clone() {
                let _ = std::fs::remove_file(spec.path(f));
            }
            if let JobTarget::Sequence { dir, .. } = &spec.target {
                // Only if nothing else is in it.
                let _ = std::fs::remove_dir(dir);
            }
        }
        log::info!(
            "render queue: encoded {}",
            entry.video.as_deref().unwrap_or(Path::new("?")).display()
        );
        if let Some(e) = self.queue.get_mut(id) {
            e.status = QueueStatus::Done;
        }
    }
    /// Loads a job's world, keeping the editor's camera; `keyed` is where the job's keyed
    /// camera starts (a Spawn world loads around it).
    pub(in crate::app) fn start_queue_load(&mut self, request: LoadRequest, keyed: Option<Vec3>) {
        let from_panel = self.session.world.as_ref().is_none_or(|w| w.from_panel);
        let reuse = self
            .session
            .world
            .as_ref()
            .filter(|w| w.request.same_blocks(&request))
            .map(|w| w.blocks.clone());
        let camera = Some(self.scene.camera.clone());
        self.start_load_at(request, from_panel, camera, reuse, keyed);
    }
    /// Marks job `id` failed; the queue goes on with the next one.
    pub(in crate::app) fn fail_queued(&mut self, id: u64, message: String) {
        log::error!("render queue: job failed: {message}");
        if let Some(e) = self.queue.get_mut(id) {
            e.status = QueueStatus::Failed(message);
        }
        self.queue_job = None;
    }
    /// Start: runs the waiting jobs from the top.
    pub(in crate::app) fn start_queue(&mut self) {
        if self.queue_running || self.queue.next_waiting().is_none() {
            return;
        }
        log::info!("render queue: start");
        self.queue_running = true;
        self.editor_world = self
            .session
            .load
            .as_ref()
            .map(|l| l.request.clone())
            .or_else(|| self.session.world.as_ref().map(|w| w.request.clone()));
    }
    /// The queue stopped (no waiting jobs, or Cancel): the editor's world and shader pack
    /// come back if a job changed them.
    pub(in crate::app) fn finish_queue(&mut self) {
        log::info!("render queue: stopped");
        self.queue_running = false;
        self.queue_job = None;
        self.queue_loading = None;
        self.queue_pack = None;
        self.queue_engine = None;
        if let Some(e) = self
            .queue
            .jobs
            .iter_mut()
            .find(|j| j.status == QueueStatus::Preparing)
        {
            e.status = QueueStatus::Queued;
        }
        if let Some(request) = self.editor_world.take() {
            let shown = self.session.world.as_ref().map(|w| &w.request);
            let loading = self.session.load.as_ref().map(|l| &l.request);
            if loading != Some(&request) && queue::needs_load(&request, shown) {
                let keyed = self.keyed_camera_position(&self.timeline, &self.scene, self.playhead);
                self.start_queue_load(request, keyed);
            }
        }
        self.session.viewport.invalidate();
    }
    /// Cancel: stops the running (or preparing) job and the queue.
    pub(in crate::app) fn cancel_queue(&mut self) {
        if let Some((_, encoder)) = self.session.encoder.take() {
            encoder.kill();
        }
        if let Some(job) = &mut self.session.job {
            let mut engines = JobEngines {
                preview: &mut self.session.preview,
                pt: &mut self.session.path_tracer,
                sp: &mut self.session.shader_packs.engine,
            };
            job.cancel(&mut engines);
        }
        if let Some(e) = self.queue_job.and_then(|id| self.queue.get_mut(id)) {
            e.status = QueueStatus::Cancelled;
        }
        self.session.job = None;
        self.finish_queue();
    }
    /// File name for a job's frames: the project's name, else the world's.
    pub(in crate::app) fn job_name(&self) -> String {
        let project = self.project_path.as_ref().map(|p| {
            let name = project_dir::display_name(Some(p));
            let suffix = format!(".{}", crate::project_file::EXTENSION);
            match name.to_lowercase().strip_suffix(&suffix) {
                Some(stem) => name[..stem.len()].to_owned(),
                None => name,
            }
        });
        let world = self.session.world.as_ref().map(|w| w.name.clone());
        file_stem(&project.or(world).unwrap_or_else(|| "aktis".to_owned()))
    }
    /// "Add animation…" / "Add still…": asks where the frames go, then queues a snapshot of
    /// the project (asking about frames already there).
    pub(in crate::app) fn add_job(&mut self, kind: JobKind) {
        let frame = self.timeline.frame_at(self.playhead);
        let mut name = self.job_name();
        let mut video = None;
        let format = self.output.format;
        // A set destination (or the project's exports folder) needs no dialog.
        let root = self
            .project_path
            .as_deref()
            .and_then(project_dir::root_of)
            .map(Path::to_owned);
        let dest = (kind == JobKind::Animation)
            .then(|| {
                crate::output::destination(
                    self.output.path.as_deref(),
                    root.as_deref(),
                    &name,
                    format,
                )
            })
            .flatten();
        let target = match kind {
            JobKind::Animation if let Some(dest) = dest => {
                let made = if format.is_video() {
                    dest.parent().map(std::fs::create_dir_all)
                } else {
                    Some(std::fs::create_dir_all(&dest))
                };
                if let Some(Err(e)) = made {
                    self.project_notes = vec![(
                        true,
                        fill(tr().can_t_create_2, &[("dest", &dest.display()), ("e", &e)]),
                    )];
                    return;
                }
                if format.is_video() {
                    name = file_stem(
                        &dest
                            .file_stem()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                    );
                    let dir = dest
                        .parent()
                        .unwrap_or(Path::new("."))
                        .join(format!("{name}_frames"));
                    video = Some(dest);
                    JobTarget::Sequence {
                        dir,
                        name: name.clone(),
                    }
                } else {
                    JobTarget::Sequence {
                        dir: dest,
                        name: name.clone(),
                    }
                }
            }
            JobKind::Animation if format.is_video() => {
                let ext = format.extension();
                let mut dialog = rfd::FileDialog::new()
                    .set_title(tr().save_video)
                    .add_filter(format.label(), &[ext])
                    .set_file_name(format!("{name}.{ext}"));
                if let Some(dir) = self.output.path.as_ref().and_then(|p| p.parent()) {
                    dialog = dialog.set_directory(dir);
                }
                let Some(path) = dialog.save_file() else {
                    return;
                };
                let path = with_extension(path, ext);
                self.output.path = Some(path.clone());
                // Frames go next to the video: `<video>_frames/<video>_0001.png`.
                name = file_stem(
                    &path
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                );
                let dir = path
                    .parent()
                    .unwrap_or(Path::new("."))
                    .join(format!("{name}_frames"));
                video = Some(path);
                JobTarget::Sequence {
                    dir,
                    name: name.clone(),
                }
            }
            JobKind::Animation => {
                let mut dialog = rfd::FileDialog::new().set_title(tr().folder_for_the_frames);
                if let Some(dir) = self.output.path.as_ref().filter(|p| p.is_dir()) {
                    dialog = dialog.set_directory(dir);
                }
                let Some(dir) = dialog.pick_folder() else {
                    return;
                };
                self.output.path = Some(dir.clone());
                JobTarget::Sequence {
                    dir,
                    name: name.clone(),
                }
            }
            JobKind::Still => {
                // The image sequence's format, else PNG (M15).
                let still = format.frames();
                let ext = still.extension();
                let picked = rfd::FileDialog::new()
                    .set_title(tr().save_still)
                    .add_filter(still.label(), &[ext])
                    .set_file_name(format!("{name}_{:04}.{ext}", frame + 1))
                    .save_file();
                let Some(path) = picked else { return };
                JobTarget::File(with_extension(path, ext))
            }
        };
        let project = self.job_snapshot();
        let existing = queue::spec_from(&project, kind, frame, target.clone(), false, u32::MAX)
            .existing_files()
            .len();
        let add = PendingAdd {
            project,
            name,
            kind,
            frame,
            target,
            video,
            existing,
        };
        match kind {
            // The save dialog already asked about replacing the file.
            JobKind::Still => self.push_job(add, true),
            JobKind::Animation if existing > 0 => self.queue_add = Some(add),
            JobKind::Animation => self.push_job(add, false),
        }
    }
    pub(in crate::app) fn push_job(&mut self, add: PendingAdd, replace: bool) {
        match self.queue.add(
            &add.project,
            NewJob {
                name: add.name,
                kind: add.kind,
                still_frame: add.frame,
                target: add.target,
                video: add.video,
                replace,
                history: false,
            },
        ) {
            Ok(_) => log::info!("render queue: job added"),
            Err(e) => self.project_notes = vec![(true, e)],
        }
    }
    /// "N frames are already there" when adding an animation: Replace, Keep or Cancel.
    pub(in crate::app) fn queue_add_ui(&mut self, ctx: &egui::Context) {
        let Some(add) = &self.queue_add else { return };
        let count = add.existing;
        let mut answer = None;
        let modal = theme::modal(ctx, egui::Id::unique("replace_frames")).show(ctx, |ui| {
            ui.set_max_width(400.0);
            ui.heading(if count == 1 {
                tr().one_frame_already_there.to_owned()
            } else {
                fill(tr().frames_already_there, &[("count", &count)])
            });
            if let JobTarget::Sequence { dir, name } = &add.target {
                ui.label(fill(
                    tr().has_files_named_png,
                    &[("dir", &dir.display()), ("name", name)],
                ));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui
                    .add(theme::primary(tr().replace))
                    .on_hover_text(tr().render_every_frame)
                    .clicked()
                {
                    answer = Some(Some(true));
                }
                if ui
                    .button(tr().keep)
                    .on_hover_text(tr().render_only_missing_frames)
                    .clicked()
                {
                    answer = Some(Some(false));
                }
                if ui.button(tr().cancel).clicked() {
                    answer = Some(None);
                }
            });
        });
        if modal.should_close() && answer.is_none() {
            answer = Some(None);
        }
        if let Some(choice) = answer {
            let add = self.queue_add.take().expect("checked");
            if let Some(replace) = choice {
                self.push_job(add, replace);
            }
        }
    }
    /// The Render queue tab: Add, Start, the job list.
    pub(in crate::app) fn queue_ui(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let empty_range = self.timeline.frame_range().is_empty();
            if ui
                .add_enabled(!empty_range, egui::Button::new(tr().add_animation))
                .on_disabled_hover_text(tr().no_frames_between_in_and_out)
                .clicked()
            {
                self.add_job(JobKind::Animation);
            }
            if ui
                .button(tr().add_still)
                .on_hover_text(tr().the_frame_at_the_playhead)
                .clicked()
            {
                self.add_job(JobKind::Still);
            }
            ui.separator();
            if self.queue_running {
                if ui
                    .button(tr().cancel)
                    .on_hover_text(tr().written_frames_stay)
                    .clicked()
                {
                    self.cancel_queue();
                }
            } else {
                let can_start = self.queue.next_waiting().is_some() && self.session.load.is_none();
                if ui
                    .add_enabled(can_start, theme::primary(tr().start))
                    .on_disabled_hover_text(if self.session.load.is_some() {
                        tr().loading
                    } else {
                        tr().no_jobs
                    })
                    .clicked()
                {
                    self.start_queue();
                }
            }
            if self
                .queue
                .jobs
                .iter()
                .any(|j| j.status == QueueStatus::Done)
                && ui.button(tr().clear_finished).clicked()
            {
                self.queue.clear_finished();
            }
        });
        theme::rule(ui);
        if self.queue.jobs.is_empty() {
            ui.weak(tr().no_jobs);
            return;
        }
        enum Action {
            Up(u64),
            Down(u64),
            Duplicate(u64),
            Remove(u64),
            Again(u64),
            Encode(u64),
            Open(u64),
            Pause,
            Resume,
        }
        let mut action = None;
        let busy = self.job_active();
        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("render_queue")
                .num_columns(8)
                .spacing([16.0, 6.0])
                .show(ui, |ui| {
                    for h in [
                        tr().name,
                        tr().kind,
                        tr().frames,
                        tr().engine,
                        tr().size,
                        tr().output,
                        tr().status,
                        "",
                    ] {
                        ui.label(egui::RichText::new(h).color(theme::DIM));
                    }
                    ui.end_row();
                    let last = self.queue.jobs.len().saturating_sub(1);
                    for (i, job) in self.queue.jobs.iter().enumerate() {
                        ui.label(&job.name);
                        ui.label(match job.kind {
                            JobKind::Animation => tr().animation,
                            JobKind::Still => tr().still,
                        });
                        ui.label(match job.kind {
                            JobKind::Animation if !job.frames.is_empty() => format!(
                                "{}–{} ({})",
                                job.frames.start + 1,
                                job.frames.end,
                                job.frames.len()
                            ),
                            JobKind::Animation => "none".to_owned(),
                            JobKind::Still => {
                                fill(tr().frame, &[("still_frame", &(job.still_frame + 1))])
                            }
                        });
                        ui.label(queue::engine_label(job.engine));
                        ui.label(format!("{} × {}", job.size.0, job.size.1));
                        let target = match (&job.video, &job.target) {
                            (Some(video), _) => video.display().to_string(),
                            (None, JobTarget::Sequence { dir, name }) => {
                                format!("{}/{name}_####.png", dir.display())
                            }
                            (None, JobTarget::File(p)) => p.display().to_string(),
                        };
                        ui.add(egui::Label::new(egui::RichText::new(&target).weak()).truncate())
                            .on_hover_text(&target);
                        // Status: a bar for the running job.
                        let running = self.queue_job == Some(job.id);
                        match (&self.session.job, running) {
                            (Some(runner), true) if job.status != QueueStatus::Preparing => {
                                let (done, total) = (runner.done(), runner.total());
                                let mut text = format!("{} · {done} / {total}", job.status.label());
                                if let Some(eta) = runner.eta() {
                                    text.push_str(&fill(
                                        tr().sp_left,
                                        &[("time", &(crate::job::format_duration(eta)))],
                                    ));
                                }
                                ui.add(
                                    egui::ProgressBar::new(done as f32 / total.max(1) as f32)
                                        .desired_width(240.0)
                                        .fill(theme::LINE_STRONG)
                                        .corner_radius(0.0)
                                        .text(text),
                                )
                                .on_hover_text(fill(
                                    tr().elapsed,
                                    &[(
                                        "elapsed",
                                        &(crate::job::format_duration(runner.elapsed())),
                                    )],
                                ));
                            }
                            _ => {
                                let label = match &job.status {
                                    QueueStatus::Done
                                    | QueueStatus::Cancelled
                                    | QueueStatus::Interrupted
                                        if job.frames_done > 0 =>
                                    {
                                        fill(
                                            tr().written,
                                            &[
                                                ("status", &job.status.label()),
                                                ("frames_done", &job.frames_done),
                                            ],
                                        )
                                    }
                                    s => s.label().to_owned(),
                                };
                                let r = ui.label(label);
                                if let QueueStatus::Failed(e) = &job.status {
                                    r.on_hover_text(e);
                                }
                            }
                        }
                        ui.horizontal(|ui| {
                            let id = job.id;
                            let fixed = job.status.is_running();
                            if running && job.status == QueueStatus::Rendering {
                                if ui.small_button(tr().pause).clicked() {
                                    action = Some(Action::Pause);
                                }
                            } else if running
                                && job.status == QueueStatus::Paused
                                && ui.small_button(tr().resume).clicked()
                            {
                                action = Some(Action::Resume);
                            }
                            if ui
                                .add_enabled(i > 0 && !fixed, egui::Button::new("⏶").small())
                                .clicked()
                            {
                                action = Some(Action::Up(id));
                            }
                            if ui
                                .add_enabled(i < last && !fixed, egui::Button::new("⏷").small())
                                .clicked()
                            {
                                action = Some(Action::Down(id));
                            }
                            if ui.small_button(tr().duplicate).clicked() {
                                action = Some(Action::Duplicate(id));
                            }
                            if job.status.is_finished()
                                && ui
                                    .small_button(tr().run_again)
                                    .on_hover_text(tr().skips_frames_on_disk)
                                    .clicked()
                            {
                                action = Some(Action::Again(id));
                            }
                            if job.video.is_some()
                                && matches!(
                                    job.status,
                                    QueueStatus::Failed(_) | QueueStatus::Cancelled
                                )
                                && ui.small_button(tr().encode_again).clicked()
                            {
                                action = Some(Action::Encode(id));
                            }
                            if ui
                                .add_enabled(!busy, egui::Button::new(tr().open).small())
                                .on_hover_text(tr().open_as_an_untitled_project)
                                .clicked()
                            {
                                action = Some(Action::Open(id));
                            }
                            if ui
                                .add_enabled(!fixed, egui::Button::new(tr().remove).small())
                                .clicked()
                            {
                                action = Some(Action::Remove(id));
                            }
                        });
                        ui.end_row();
                    }
                });
        });
        // The latest failure's message (each failed row shows its own on hover).
        if let Some((name, e)) = self.queue.jobs.iter().rev().find_map(|j| match &j.status {
            QueueStatus::Failed(e) => Some((&j.name, e)),
            _ => None,
        }) {
            theme::error(ui, format!("{name}: {e}"));
        }
        match action {
            Some(Action::Up(id)) => self.queue.shift(id, -1),
            Some(Action::Down(id)) => self.queue.shift(id, 1),
            Some(Action::Duplicate(id)) => self.queue.duplicate(id),
            Some(Action::Remove(id)) => self.queue.remove(id),
            Some(Action::Again(id)) => self.queue.run_again(id),
            Some(Action::Encode(id)) => self.queue.encode_again(id),
            Some(Action::Open(id)) => self.request_replace(ReplaceProject::Job(id)),
            Some(Action::Pause) => {
                if let Some(job) = &mut self.session.job {
                    job.pause();
                }
            }
            Some(Action::Resume) => {
                if let Some(job) = &mut self.session.job {
                    job.resume();
                }
                ui.ctx().request_repaint();
            }
            None => {}
        }
    }
    /// The Orbit dialog: Create writes the keys (one undo step), Cancel closes it.
    pub(in crate::app) fn orbit_ui(&mut self, ctx: &egui::Context) {
        let Some(orbit) = &mut self.orbit_dialog else {
            return;
        };
        let mut open = true;
        let mut create = false;
        let mut cancel = false;
        let step = 1.0 / f64::from(self.timeline.fps.max(1));
        egui::Window::new(tr().orbit)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                egui::Grid::new("orbit_fields")
                    .num_columns(2)
                    .spacing([8.0, 4.0])
                    .show(ui, |ui| {
                        ui.label(tr().centre);
                        ui.horizontal(|ui| {
                            for (axis, v) in ["x ", "y ", "z "].into_iter().zip([
                                &mut orbit.center.x,
                                &mut orbit.center.y,
                                &mut orbit.center.z,
                            ]) {
                                ui.add(egui::DragValue::new(v).speed(0.1).prefix(axis));
                            }
                        });
                        ui.end_row();
                        ui.label(tr().radius);
                        ui.add(
                            egui::DragValue::new(&mut orbit.radius)
                                .range(0.5..=10_000.0)
                                .speed(0.1)
                                .suffix(tr().sp_blocks),
                        );
                        ui.end_row();
                        ui.label(tr().height);
                        ui.add(
                            egui::DragValue::new(&mut orbit.height)
                                .speed(0.1)
                                .suffix(tr().sp_blocks),
                        )
                        .on_hover_text(tr().above_the_centre);
                        ui.end_row();
                        ui.label(tr().start_angle);
                        ui.add(
                            egui::DragValue::new(&mut orbit.start_angle)
                                .range(0.0..=360.0)
                                .speed(0.5)
                                .suffix("°"),
                        )
                        .on_hover_text(tr().n_0_deg_south_90_deg_west);
                        ui.end_row();
                        ui.label(tr().turns);
                        ui.add(
                            egui::DragValue::new(&mut orbit.turns)
                                .range(-100.0..=100.0)
                                .speed(0.05),
                        )
                        .on_hover_text("Positive = clockwise from above");
                        ui.end_row();
                        ui.label(tr().start);
                        ui.add(
                            egui::DragValue::new(&mut orbit.start)
                                .range(0.0..=crate::orbit::MAX_DURATION)
                                .speed(step)
                                .suffix(" s")
                                .max_decimals(3),
                        );
                        ui.end_row();
                        ui.label(tr().duration);
                        ui.add(
                            egui::DragValue::new(&mut orbit.duration)
                                .range(step..=crate::orbit::MAX_DURATION)
                                .speed(step)
                                .suffix(" s")
                                .max_decimals(3),
                        );
                        ui.end_row();
                    });
                ui.weak(tr().replaces_camera_keys_in_this_range);
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    create = ui
                        .add_enabled(orbit.is_valid(), theme::primary(tr().create))
                        .clicked();
                    cancel = ui.button(tr().cancel).clicked();
                });
            });
        if create {
            orbit.apply(&mut self.timeline);
            self.camera_override = CameraOverride::default();
            log::info!("orbit: {orbit:?}");
        }
        if create || cancel || !open {
            self.orbit_dialog = None;
        }
    }
    /// The bottom panel: tab bar, and the Timeline or Render queue tab when open.
    pub(in crate::app) fn bottom_panel_ui(&mut self, ui: &mut egui::Ui) {
        // Video projects have the queue on Deliver; the bottom panel is the timeline.
        let video = self.mode == ProjectMode::Video;
        if video {
            self.timeline_panel.tab = timeline_panel::Tab::Timeline;
        }
        timeline_panel::tab_bar(ui, &mut self.timeline_panel, !video);
        if !self.timeline_panel.open {
            return;
        }
        if self.timeline_panel.tab == timeline_panel::Tab::Queue {
            self.queue_ui(ui);
            return;
        }
        let shown = self.shown_scene();
        let mut spp = timeline_panel::EngineSpp {
            value: self.session.path_tracer.settings.target_spp,
            new_base: None,
        };
        let response = timeline_panel::ui(
            ui,
            &mut self.timeline_panel,
            &mut self.timeline,
            &mut self.scene,
            &mut self.playhead,
            &shown,
            &mut spp,
            &mut self.playback,
            video,
        );
        if let Some(n) = spp.new_base {
            self.session.path_tracer.settings.target_spp = n;
        }
        if response.playhead_moved {
            // Moving the playhead puts the camera back on the timeline.
            self.camera_override = CameraOverride::default();
            self.playback.seek(self.playhead);
        }
        if response.orbit && !self.job_active() {
            self.open_orbit_dialog();
        }
    }
    /// K: Play/Pause (Space is the fly camera's). Not while a text field has the keyboard.
    /// Video projects: the path tracer's samples follow an animated `engine.spp` at the
    /// playhead (M20 task 3). A running job sets its own per frame.
    pub(in crate::app) fn sync_animated_spp(&mut self) {
        if self.session.job.is_some() || self.mode != ProjectMode::Video {
            return;
        }
        if let Some(n) = self.timeline.spp_at(self.playhead) {
            let n = n.clamp(crate::pt_panel::SPP_RANGE.0, crate::pt_panel::SPP_RANGE.1);
            self.session.path_tracer.settings.target_spp = n;
        }
    }

    /// The transport bar under the viewport (Video › Animate).
    pub(in crate::app) fn transport_ui(&mut self, ui: &mut egui::Ui) {
        let job = self.job_active();
        ui.add_enabled_ui(!job, |ui| {
            if timeline_panel::transport(
                ui,
                &mut self.timeline_panel,
                &self.timeline,
                &mut self.playhead,
                &mut self.playback,
            ) {
                self.camera_override = CameraOverride::default();
                self.playback.seek(self.playhead);
            }
        });
    }

    /// Camera moves at the bottom of the left panel (Video › Animate): helpers that write
    /// camera keys.
    pub(in crate::app) fn camera_moves_ui(&mut self, ui: &mut egui::Ui) {
        theme::section(ui, tr().camera_moves);
        if ui
            .add_enabled(!self.job_active(), egui::Button::new(tr().orbit_dots))
            .on_hover_text(tr().circle_around_a_point)
            .clicked()
        {
            self.open_orbit_dialog();
        }
    }

    pub(in crate::app) fn play_shortcut(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() || self.confirm.is_some() || self.job_active() {
            return;
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::K)) {
            self.playhead = self.playback.toggle(&self.timeline, self.playhead);
            self.camera_override = CameraOverride::default();
        }
    }
    /// Advances playback by the wall-clock time since the last frame; while playing, the
    /// camera follows the timeline and frames keep coming.
    pub(in crate::app) fn tick_playback(&mut self, ctx: &egui::Context) {
        if self.job_active() {
            // The engines belong to the job: no playback meanwhile.
            self.playback.pause();
        }
        if !self.playback.is_playing() {
            self.last_tick = None;
            return;
        }
        let now = std::time::Instant::now();
        let dt = self
            .last_tick
            .map_or(0.0, |last| now.duration_since(last).as_secs_f64());
        self.last_tick = Some(now);
        if let Some(t) = self
            .playback
            .advance(&self.timeline, dt, self.timeline_panel.looping)
            && t != self.playhead
        {
            self.playhead = t;
            self.camera_override = CameraOverride::default();
        }
        ctx.request_repaint();
    }
    /// Format, quality and Keep frames for animation jobs, and the ffmpeg in use.
    pub(in crate::app) fn format_ui(&mut self, ui: &mut egui::Ui) {
        let before = self.output.format;
        theme::row(ui, tr().format, |ui| {
            egui::ComboBox::from_id_salt("output_format")
                .selected_text(self.output.format.label())
                .show_ui(ui, |ui| {
                    for f in OutputFormat::ALL {
                        let why = ffmpeg::unavailable(&self.ffmpeg, f, self.scene.sky.transparent);
                        ui.add_enabled_ui(why.is_none(), |ui| {
                            ui.selectable_value(&mut self.output.format, f, f.label())
                        })
                        .response
                        .on_disabled_hover_text(why.unwrap_or_default());
                    }
                })
                .response
                .on_hover_text(tr().stills_are_always_png);
        });
        if self.output.format != before {
            self.output.quality = self.output.format.default_quality();
        }
        if self.scene.sky.transparent && !self.output.format.keeps_alpha() {
            theme::row(ui, "", |ui| theme::warn(ui, tr().drops_transparency));
        }
        if self.output.format.has_quality() {
            theme::row(ui, tr().crf, |ui| {
                theme::slider(ui, egui::Slider::new(&mut self.output.quality, 0..=51))
                    .on_hover_text("Lower = better. 18 looks lossless")
            });
        }
        if self.output.format.is_video() {
            theme::row(ui, "", |ui| {
                ui.checkbox(&mut self.output.keep_frames, tr().keep_frames)
            });
        }
        theme::row(ui, "", |ui| {
            ui.checkbox(&mut self.output.follow_camera, tr().follow_camera)
        });
        theme::row(ui, "ffmpeg", |ui| {
            match &self.ffmpeg {
                Ok(f) => {
                    ui.weak(&f.version)
                        .on_hover_text(f.path.display().to_string());
                }
                Err(_) => {
                    theme::warn(ui, tr().not_found).on_hover_text(ffmpeg::install_hint());
                }
            }
            let mut changed = false;
            if ui.small_button(tr().choose).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .set_title(tr().choose_ffmpeg)
                    .pick_file()
            {
                self.ffmpeg_choice = Some(path);
                changed = true;
            }
            if self.ffmpeg_choice.is_some() && ui.small_button(tr().auto).clicked() {
                self.ffmpeg_choice = None;
                changed = true;
            }
            if changed {
                self.ffmpeg = ffmpeg::find(self.ffmpeg_choice.as_deref());
            }
        });
        if let Err(e) = &self.ffmpeg {
            ui.weak(e.as_str());
            ui.weak(ffmpeg::install_hint());
        }
    }
}
