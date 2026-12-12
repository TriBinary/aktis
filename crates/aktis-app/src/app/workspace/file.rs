//! Project files from the workspace: snapshots, unsaved changes, New/Open/Save, the title.

use super::*;
use crate::strings::{fill, tr};

impl AktisApp {
    /// The current state as a project file: the open project's world when it couldn't be
    /// loaded, else the world being loaded, else the world on screen, else the Project
    /// panel's choices. Normalized for the mode (an Image project has no timeline).
    pub(in crate::app) fn project_snapshot(&self) -> ProjectFile {
        let (world, packs) = self
            .world_override
            .clone()
            .unwrap_or_else(|| self.world_sections());
        let pt = &self.session.path_tracer.settings;
        ProjectFile {
            header: Default::default(),
            mode: self.mode,
            world,
            packs,
            engine: EngineSection {
                kind: self.engine,
                spp: pt.target_spp,
                bounces: pt.max_bounces,
                pbr: pt.pbr,
                denoise: self.denoise_settings.enabled,
                temporal_denoise: self.denoise_settings.temporal,
                lighting: crate::pt_panel::Lighting::of(pt),
                snapshot_every: self.snapshot_every,
                dump_every: self.dump_every,
                pass_pngs: self.pass_pngs,
                shader_pack: self.chosen_shader_pack(),
                shader_options: self.shader_options.clone(),
            },
            scene: self.scene.clone(),
            timeline: self.timeline.clone(),
            canvas: self.canvas,
            output: self.output.clone(),
            views: self.views.clone(),
            variants: self.variants.clone(),
        }
        .normalized()
    }
    /// The current state as a render-queue snapshot: not normalized, so the timeline and
    /// output settings go with the job whatever the project's mode.
    pub(in crate::app) fn job_snapshot(&self) -> ProjectFile {
        ProjectFile {
            timeline: self.timeline.clone(),
            output: self.output.clone(),
            ..self.project_snapshot()
        }
        .for_job()
    }
    /// `[world]` and `[packs]` for the world being loaded or shown, else the panel's choices.
    pub(in crate::app) fn world_sections(&self) -> (WorldSection, PacksSection) {
        let request = self.session.load.as_ref().map(|l| &l.request).or(self
            .session
            .world
            .as_ref()
            .map(|w| &w.request));
        let mut world = WorldSection::default();
        if let Some(r) = request {
            world.game_folder = self.project.instance_for_jar(&r.jar);
            world.jar = Some(r.jar.clone());
            match r.structure {
                Some(options) => {
                    world.structure = Some(r.world.clone());
                    world.floor = options.floor;
                    world.save = self.project.settings.world.clone();
                }
                None => world.save = Some(r.world.clone()),
            }
            world.set_selection(&SelectionSettings {
                center: r.center,
                radius: r.radius,
                far_radius: r.far_radius,
                min_y: r.min_y,
                max_y: r.max_y,
                memory_budget_gb: r.memory_budget_gb,
                chunks: r.chunks.as_deref().cloned(),
            });
            world.max_texture_size = r.max_texture_size;
            world.set_look(r.look);
            world.watch = self.project.settings.watch;
            world.mods = self.project.settings.mods;
            let packs = PacksSection {
                enabled: r.packs.iter().rev().cloned().collect(),
            };
            return (world, packs);
        }
        let settings = &self.project.settings;
        world.game_folder = settings.instance.clone();
        world.jar = self.project.chosen_jar();
        world.save = settings.world.clone();
        world.structure = settings.structure.clone();
        world.floor = settings.floor;
        world.set_selection(&settings.selection);
        world.max_texture_size = aktis_assets::clamp_texture_size_cap(settings.max_texture_size);
        world.set_look(settings.look);
        world.watch = settings.watch;
        world.mods = settings.mods;
        let packs = PacksSection {
            enabled: settings
                .instance
                .as_ref()
                .and_then(|i| settings.packs.get(i))
                .map(|c| c.enabled.clone())
                .unwrap_or_default(),
        };
        (world, packs)
    }
    /// Whether New/Open would lose work: a saved project that differs from its file, or an
    /// untitled one with keys on its timeline.
    pub(in crate::app) fn has_unsaved_changes(&self) -> bool {
        match &self.project_baseline {
            Some(file) => self.project_snapshot() != *file,
            None if self.project_path.is_some() => true,
            None => timeline_has_keys(&self.timeline) || !self.queue.jobs.is_empty(),
        }
    }
    pub(in crate::app) fn file_shortcuts(&mut self, ctx: &egui::Context) {
        // Shift-Cmd-S before Cmd-S: shortcuts ignore extra Shift.
        let (new, open, save_as, save) = ctx.input_mut(|i| {
            (
                i.consume_shortcut(&SHORTCUT_NEW),
                i.consume_shortcut(&SHORTCUT_OPEN),
                i.consume_shortcut(&SHORTCUT_SAVE_AS),
                i.consume_shortcut(&SHORTCUT_SAVE),
            )
        });
        if self.confirm.is_some() {
            return;
        }
        if new {
            self.open_new_project(self.mode);
        } else if open {
            self.request_replace(ReplaceProject::Open);
        } else if save_as {
            self.save_project_as();
        } else if save {
            self.save_project();
        }
    }
    /// New/Open: since M21 task 7b the project opens in a new tab and the open one stays
    /// (`tabs.rs`), so nothing is asked; not while a render runs.
    pub(in crate::app) fn request_replace(&mut self, action: ReplaceProject) {
        if self.job_active() {
            self.project_notes = vec![(false, tr().a_render_is_running.to_owned())];
            return;
        }
        self.replace_project(action);
    }
    /// Projects double-clicked in Finder (M23 task 4, ADR 0047): each opens in a new tab,
    /// or its tab comes to the front; nothing is asked.
    pub(in crate::app) fn open_finder_documents(&mut self) {
        for path in crate::open_documents::take() {
            log::info!("opening {} from Finder", path.display());
            self.request_replace(ReplaceProject::OpenPath(path));
        }
    }
    /// The "Save changes?" dialog for closing a project.
    pub(in crate::app) fn confirm_ui(&mut self, ctx: &egui::Context) {
        let Some(action) = self.confirm.clone() else {
            return;
        };
        let name = project_dir::display_name(self.project_path.as_deref());
        let mut answer = None;
        let modal = theme::modal(ctx, egui::Id::unique("unsaved_changes")).show(ctx, |ui| {
            ui.set_max_width(360.0);
            ui.heading(fill(tr().save_changes_to, &[("name", &name)]));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add(theme::primary(tr().save)).clicked() {
                    answer = Some(true);
                }
                if ui.button(tr().don_t_save).clicked() {
                    answer = Some(false);
                }
                if ui.button(tr().cancel).clicked() {
                    self.confirm = None;
                }
            });
        });
        if modal.should_close() && answer.is_none() {
            self.confirm = None;
        }
        if let Some(save) = answer {
            self.confirm = None;
            if !save {
                self.discard_autosave();
            }
            if !save || self.save_project() {
                self.replace_project(action);
            }
        }
    }
    /// Opens the project folder or project file at `path` and shows its workspace; on an
    /// error the screen stays and a note says why.
    fn open_path(&mut self, path: &Path) {
        let read = project_dir::locate(path).and_then(|location| {
            let file = location.file();
            ProjectFile::read(&file).map(|project| (project, file))
        });
        match read {
            Ok((project, file)) => {
                // Already open: bring its tab to the front.
                match self.open_tab_of(&file) {
                    Some(None) => {
                        self.screen = Screen::Workspace;
                        return;
                    }
                    Some(Some(i)) => {
                        self.switch_project(i);
                        return;
                    }
                    None => {}
                }
                if !self.make_room_for_project() {
                    return;
                }
                self.apply_project(project, Some(file.clone()), true);
                self.offer_recovery(Some(&file));
                self.screen = Screen::Workspace;
            }
            Err(e) => {
                log::error!("open failed: {e:#}");
                self.project_notes = vec![(true, format!("{e:#}"))];
            }
        }
    }

    /// The opened project's render queue: its folder's `queue.toml`, else empty (a format-1
    /// file has none).
    fn load_queue(&mut self, file: &Path) {
        let Some(root) = project_dir::root_of(file) else {
            self.queue = RenderQueue::default();
            self.queue_written = None;
            return;
        };
        self.queue = match RenderQueue::read(root) {
            Ok(queue) => queue.unwrap_or_default(),
            Err(e) => {
                log::warn!("{e:#}");
                self.project_notes.push((
                    true,
                    fill(
                        tr().the_render_queue_couldn_t_be,
                        &[("e", &format!("{:#}", e))],
                    ),
                ));
                RenderQueue::default()
            }
        };
        self.queue_written = Some((root.to_owned(), self.queue.clone()));
    }

    /// Writes the queue to the open project folder's `queue.toml` when it changed: at once
    /// when jobs or their status changed, at most every 2 s for progress alone.
    pub(in crate::app) fn sync_queue_file(&mut self) {
        let Some(root) = self.project_path.as_deref().and_then(project_dir::root_of) else {
            return;
        };
        let (same_root, last) = match &self.queue_written {
            Some((r, q)) => (r == root, Some(q)),
            None => (false, None),
        };
        if same_root && last == Some(&self.queue) {
            return;
        }
        let shape = |q: &RenderQueue| -> Vec<(u64, QueueStatus)> {
            q.jobs.iter().map(|j| (j.id, j.status.clone())).collect()
        };
        let urgent = !same_root || last.is_none_or(|q| shape(q) != shape(&self.queue));
        let due = self
            .queue_written_at
            .is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(2));
        if !urgent && !due {
            return;
        }
        let root = root.to_owned();
        if let Err(e) = self.queue.write(&root) {
            log::warn!("{e:#}");
        }
        self.queue_written = Some((root, self.queue.clone()));
        self.queue_written_at = Some(std::time::Instant::now());
    }

    pub(in crate::app) fn replace_project(&mut self, action: ReplaceProject) {
        match action {
            ReplaceProject::Create(values) => self.create_project(&values),
            ReplaceProject::OpenPath(path) => self.open_path(&path),
            ReplaceProject::Open | ReplaceProject::OpenFile => {
                let mut dialog = rfd::FileDialog::new();
                if let Some(dir) = self.project_dir_parent() {
                    dialog = dialog.set_directory(dir);
                }
                let picked = if action == ReplaceProject::Open {
                    project_dir::pick_project(dialog.set_title(tr().open_project))
                } else {
                    dialog
                        .set_title(tr().open_project_file)
                        .add_filter(tr().aktis_project, &["toml"])
                        .pick_file()
                };
                if let Some(path) = picked {
                    self.open_path(&path);
                }
            }
            ReplaceProject::Close => self.close_front_project(),
            ReplaceProject::Job(id) => match self.queue.get(id).map(|j| j.project()) {
                Some(Ok(file)) => {
                    if self.make_room_for_project() {
                        self.apply_project(file, None, true);
                    }
                }
                Some(Err(e)) => self.project_notes = vec![(true, e)],
                None => {}
            },
            ReplaceProject::Structure(path) => {
                if !self.make_room_for_project() {
                    return;
                }
                self.autosaver.reset();
                self.reset_untitled();
                self.mode = ProjectMode::Image;
                self.screen = Screen::Workspace;
                self.open_structure(path);
            }
        }
    }

    /// Opens a structure file as the project's world (M18 task 4, ADR 0040), like choosing
    /// a save: the Project panel shows it and it loads with the chosen instance's jar. The
    /// camera frames it. Without an instance it waits, with a note.
    pub(in crate::app) fn open_structure(&mut self, path: PathBuf) {
        log::info!("opening structure {}", path.display());
        self.world_override = None;
        self.project.settings.structure = Some(path);
        match self.project.settings.request(self.project.instances()) {
            Some(request) => self.start_load(request, true, None, None),
            None => {
                self.project_notes =
                    vec![(false, tr().choose_an_instance_in_the_project.to_owned())];
            }
        }
    }

    /// File › Open Structure…: picks a structure file and opens it.
    pub(in crate::app) fn choose_structure(&mut self) {
        let mut dialog = rfd::FileDialog::new()
            .set_title(tr().open_structure)
            .add_filter(tr().structure, &["nbt", "schem", "litematic"]);
        if let Some(dir) = self
            .project
            .settings
            .structure
            .as_deref()
            .and_then(std::path::Path::parent)
        {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.pick_file() {
            self.open_structure(path);
        }
    }

    /// Takes an opened project: scene, timeline, output and engine settings, the Project
    /// panel's choices, and loads its world when the jar and save exist (warnings otherwise).
    /// `path` is `None` for a queued job's snapshot (it opens untitled). `keep_camera`: the
    /// load keeps the project's camera; otherwise it places the camera as for a new world
    /// (a project just created on another world).
    pub(in crate::app) fn apply_project(
        &mut self,
        file: ProjectFile,
        path: Option<PathBuf>,
        keep_camera: bool,
    ) {
        match &path {
            Some(p) => log::info!("opening project {}", p.display()),
            None => log::info!("opening a queued job as an untitled project"),
        }
        let mut notes = Vec::new();
        self.autosaver.reset();
        self.mode = file.mode;
        self.views = file.views.clone();
        self.variants = file.variants.clone();
        self.scene = file.scene.clone();
        self.timeline = file.timeline.clone();
        self.canvas = file.canvas;
        self.camera_override = CameraOverride::default();
        self.playhead = animate::snap(&self.timeline, self.timeline.in_point);
        self.history.reset(
            &self.scene,
            &self.timeline,
            self.canvas,
            &self.views,
            &self.variants,
        );
        self.reset_view_pictures(
            path.as_deref()
                .and_then(project_dir::root_of)
                .map(Path::to_owned),
        );
        self.playback.pause();
        self.output = file.output.clone();
        self.apply_render_settings(&file.engine);
        self.shader_pack_override = None;
        self.shader_options = file.engine.shader_options.clone();
        self.shader_options_applied = self.shader_options.clone();
        self.shader_options_edited = None;
        self.shader_options_seeded.clear();
        self.pack_options.path.clear();
        self.session.viewport.invalidate();

        // Project panel: the instance by game folder, else by jar.
        let instance = file.world.game_folder.clone().or_else(|| {
            file.world
                .jar
                .as_ref()
                .and_then(|j| self.project.instance_for_jar(j))
        });
        if let Some(dir) = &file.world.game_folder
            && !self.project.has_instance(dir)
        {
            notes.push(fill(
                tr().minecraft_instance_not_found_in_the,
                &[("dir", &dir.display())],
            ));
        }
        self.project.set_choices(
            instance.clone(),
            file.world.save.clone(),
            file.world.selection(),
            file.world.max_texture_size,
            file.world.look(),
            file.world.watch,
            file.packs.enabled.clone(),
        );
        self.project.settings.structure = file.world.structure.clone();
        self.project.settings.floor = file.world.floor;
        self.project.settings.mods = file.world.mods;

        // Shader pack: the instance's choice.
        let key = instance.unwrap_or_default();
        if let Some(pack) = &file.engine.shader_pack
            && !pack.exists()
        {
            notes.push(fill(
                tr().shader_pack_not_found,
                &[("pack", &pack.display())],
            ));
        }
        let choice = self.shader_pack_choices.entry(key.clone()).or_default();
        choice.selected = file.engine.shader_pack.clone();
        if let Some(pack) = &file.engine.shader_pack
            && !pack.starts_with(key.join("shaderpacks"))
            && !choice.added.contains(pack)
        {
            choice.added.push(pack.clone());
        }
        self.shader_packs_found = None;

        match file.request() {
            Ok(request) => {
                self.world_override = None;
                let shown = self.session.load.is_none()
                    && self
                        .session
                        .world
                        .as_ref()
                        .is_some_and(|w| w.request == request);
                if !shown {
                    let camera = keep_camera.then(|| file.scene.camera.clone());
                    self.start_load(request, true, camera, None);
                }
            }
            Err(missing) => {
                notes.extend(missing);
                notes.push(tr().opened_without_its_world_choose_one.to_owned());
                self.world_override = Some((file.world.clone(), file.packs.clone()));
            }
        }
        for note in &notes {
            log::warn!("{note}");
        }
        self.project_notes = notes.into_iter().map(|n| (false, n)).collect();
        self.project_baseline = path.is_some().then(|| self.project_snapshot());
        if let Some(p) = &path {
            self.load_queue(p);
        }
        if let Some(p) = &path {
            self.recent
                .touch(RecentProject::new(p, &file, recent::now()));
        }
        self.project_path = path;
    }
    /// Save: writes the open project, or asks where (Save As) when untitled. A format-1
    /// file is saved as a project folder beside it, leaving the file alone. Returns whether
    /// it was written.
    pub(in crate::app) fn save_project(&mut self) -> bool {
        match self.project_path.clone() {
            Some(path) => match project_dir::root_of(&path) {
                Some(root) => self.write_project(root.to_owned()),
                None => {
                    let root = project_dir::folder_for_legacy(&path);
                    let written = self.write_project(root.clone());
                    if written {
                        self.project_notes.push((
                            false,
                            fill(
                                tr().saved_to_old_file_kept,
                                &[("root", &root.display()), ("path", &path.display())],
                            ),
                        ));
                    }
                    written
                }
            },
            None => self.save_project_as(),
        }
    }
    /// The folder holding the open project (its parent folder for a project folder), for
    /// file dialogs.
    pub(in crate::app) fn project_dir_parent(&self) -> Option<PathBuf> {
        let path = self.project_path.as_deref()?;
        let dir = project_dir::root_of(path).unwrap_or(path).parent()?;
        Some(dir.to_owned())
    }
    /// Save As: asks for a name and place, then writes the project folder `<name>.aktis`
    /// there. Returns whether it was written.
    pub(in crate::app) fn save_project_as(&mut self) -> bool {
        let name = match &self.project_path {
            Some(p) => project_dir::display_name(Some(p)),
            None => {
                let world = self
                    .session
                    .world
                    .as_ref()
                    .map_or("aktis", |w| w.name.as_str());
                file_stem(world)
            }
        };
        let mut dialog = rfd::FileDialog::new()
            .set_title(tr().save_project_folder)
            .set_file_name(name);
        if let Some(dir) = self.project_dir_parent() {
            dialog = dialog.set_directory(dir);
        }
        match dialog.save_file() {
            Some(path) => self.write_project(project_dir::folder_for_pick(&path)),
            None => false,
        }
    }
    /// Writes the project folder `root` (the file, then the thumbnail when an image is
    /// shown) and makes it the open project.
    pub(in crate::app) fn write_project(&mut self, root: PathBuf) -> bool {
        let file = self.project_snapshot();
        match project_dir::save(&root, &file) {
            Ok(path) => {
                log::info!("saved project {}", path.display());
                // Saved: the old autosave (an untitled one too) has nothing left to recover.
                self.discard_autosave();
                crate::autosave::remove(&root.join(project_dir::AUTOSAVE));
                self.project_notes.retain(|(error, _)| !error);
                self.write_view_pictures(&root);
                if let Some((w, h, rgba)) = self.shown_pixels()
                    && let Err(e) = project_dir::write_thumbnail(&root, w, h, &rgba)
                {
                    log::warn!("thumbnail: {e:#}");
                }
                self.recent
                    .touch(RecentProject::new(&path, &file, recent::now()));
                self.project_path = Some(path);
                self.project_baseline = Some(file);
                true
            }
            Err(e) => {
                log::error!("save failed: {e:#}");
                self.project_notes.push((true, format!("{e:#}")));
                false
            }
        }
    }
    /// Takes `engine`'s render settings (engine, samples, bounces, PBR, lighting, denoise,
    /// snapshots, dumps, pass PNGs); the shader pack and its options are left alone.
    pub(in crate::app) fn apply_render_settings(&mut self, engine: &EngineSection) {
        self.engine = engine.kind;
        let pt = &mut self.session.path_tracer.settings;
        pt.target_spp = engine.spp;
        pt.max_bounces = engine.bounces;
        pt.pbr = engine.pbr;
        engine.lighting.apply(pt);
        self.denoise_settings.enabled = engine.denoise;
        self.denoise_settings.temporal = engine.temporal_denoise;
        self.snapshot_every = engine.snapshot_every;
        self.dump_every = engine.dump_every;
        self.pass_pngs = engine.pass_pngs;
    }

    /// File › Copy Settings From… (M21 task 4): pick a project, tick groups, Copy. The
    /// scene's groups are one undo step; Render and Output, like other engine settings,
    /// aren't undone.
    pub(in crate::app) fn copy_settings_ui(&mut self, ctx: &egui::Context) {
        use crate::copy_settings::Group;
        let Some(mut dialog) = self.copy_settings.take() else {
            return;
        };
        let open = self.open_recent_path();
        let entries: Vec<(PathBuf, String)> = self
            .recent
            .list
            .iter()
            .filter(|e| e.exists() && Some(&e.path) != open.as_ref())
            .map(|e| (e.path.clone(), e.name.clone()))
            .collect();
        let mut picked = None;
        let mut answer = None;
        let modal = theme::modal(ctx, egui::Id::unique("copy_settings")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading(tr().copy_settings);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let label = dialog.source.as_ref().map_or(tr().choose.to_owned(), |p| {
                    entries
                        .iter()
                        .find(|(e, _)| e == p)
                        .map_or_else(|| project_dir::display_name(Some(p)), |(_, n)| n.clone())
                });
                egui::ComboBox::from_id_salt("copy_settings_source")
                    .selected_text(label)
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        for (path, name) in &entries {
                            if ui
                                .selectable_label(dialog.source.as_ref() == Some(path), name)
                                .clicked()
                            {
                                picked = Some(path.clone());
                            }
                        }
                        if entries.is_empty() {
                            ui.weak(tr().no_projects);
                        }
                    });
                if ui.button(tr().open_dots).clicked()
                    && let Some(dir) = project_dir::pick_project(
                        rfd::FileDialog::new().set_title(tr().copy_settings_from),
                    )
                {
                    picked = Some(dir);
                }
            });
            if let Some(Err(e)) = &dialog.read {
                theme::warn(ui, e.as_str());
            }
            let source_mode = match &dialog.read {
                Some(Ok(p)) => Some(p.mode),
                _ => None,
            };
            ui.add_space(4.0);
            ui.add_enabled_ui(source_mode.is_some(), |ui| {
                for (i, g) in Group::ALL.into_iter().enumerate() {
                    let applies = source_mode.is_none_or(|m| g.applies(self.mode, m));
                    ui.add_enabled(applies, egui::Checkbox::new(&mut dialog.on[i], g.label()))
                        .on_disabled_hover_text(tr().video_to_video);
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let ok = !dialog.chosen(self.mode).is_empty();
                if ui.add_enabled(ok, theme::primary(tr().copy)).clicked() {
                    answer = Some(true);
                }
                if ui.button(tr().cancel).clicked() {
                    answer = Some(false);
                }
            });
        });
        if let Some(path) = picked {
            dialog.read = Some(
                project_dir::locate(&path)
                    .and_then(|l| ProjectFile::read(&l.file()))
                    .map_err(|e| format!("{e:#}")),
            );
            dialog.source = Some(path);
        }
        if modal.should_close() && answer.is_none() {
            answer = Some(false);
        }
        match answer {
            None => self.copy_settings = Some(dialog),
            Some(false) => {}
            Some(true) => {
                let groups = dialog.chosen(self.mode);
                if let (Some(Ok(source)), Some(path)) = (&dialog.read, &dialog.source) {
                    self.copy_settings_from(source, path, &groups);
                }
            }
        }
    }

    /// Copies `groups` from `source` (read from `path`) into the open project.
    fn copy_settings_from(
        &mut self,
        source: &ProjectFile,
        path: &Path,
        groups: &[crate::copy_settings::Group],
    ) {
        use crate::copy_settings::Group;
        let mut file = self.project_snapshot();
        crate::copy_settings::copy(&mut file, source, groups);
        self.scene = file.scene.clone();
        if groups.contains(&Group::Camera) {
            self.camera_override = CameraOverride::default();
        }
        if groups.contains(&Group::Render) {
            self.apply_render_settings(&file.engine);
        }
        if groups.contains(&Group::Output) {
            self.output = file.output.clone();
        }
        // The sky images the copied sky names come along.
        if groups.contains(&Group::Sky)
            && let Ok(project_dir::Location::Folder(from)) = project_dir::locate(path)
        {
            match self.project_root() {
                Some(to) => {
                    if let Err(e) = crate::template::copy_scene_files(&file, &from, &to) {
                        self.project_notes.push((true, format!("{e:#}")));
                    }
                }
                None if crate::template::names_files(&file) => self
                    .project_notes
                    .push((false, tr().save_the_project_to_keep_its.to_owned())),
                None => {}
            }
        }
        log::info!("copied {groups:?} from {}", path.display());
        self.session.viewport.invalidate();
    }

    /// The Save as template dialog: a name (a taken one replaces that template) and World.
    pub(in crate::app) fn save_template_ui(&mut self, ctx: &egui::Context) {
        let Some((name, world)) = &mut self.save_template else {
            return;
        };
        let dir = crate::template::dir();
        let mut answer = None;
        let modal = theme::modal(ctx, egui::Id::unique("save_template")).show(ctx, |ui| {
            ui.set_max_width(360.0);
            ui.heading(tr().save_as_template);
            let edit = ui.add(egui::TextEdit::singleline(name).desired_width(320.0));
            edit.request_focus();
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.checkbox(world, tr().world);
            let taken = dir
                .as_deref()
                .is_some_and(|d| crate::template::path(d, name.trim()).is_dir());
            if taken {
                theme::warn(ui, tr().replaces_the_template);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let ok = !name.trim().is_empty() && dir.is_some();
                if ui.add_enabled(ok, theme::primary(tr().save)).clicked() || (ok && enter) {
                    answer = Some(true);
                }
                if ui.button(tr().cancel).clicked() {
                    answer = Some(false);
                }
            });
        });
        if modal.should_close() && answer.is_none() {
            answer = Some(false);
        }
        let Some(save) = answer else { return };
        let (name, world) = (name.trim().to_owned(), *world);
        self.save_template = None;
        let Some(dir) = dir.filter(|_| save) else {
            return;
        };
        let template = crate::template::of(&self.project_snapshot(), world);
        let from = self.project_root();
        match crate::template::save(&dir, &name, &template, from.as_deref()) {
            Ok(root) => log::info!("saved template {}", root.display()),
            Err(e) => {
                log::error!("save template failed: {e:#}");
                self.project_notes.push((true, format!("{e:#}")));
            }
        }
    }

    /// "flyover.aktis.toml • — Aktis" (• = unsaved changes).
    pub(in crate::app) fn update_title(&mut self, ctx: &egui::Context) {
        let name = project_dir::display_name(self.project_path.as_deref());
        let dot = if self.has_unsaved_changes() {
            " •"
        } else {
            ""
        };
        let title = fill(tr().window_title, &[("name", &name), ("dot", &dot)]);
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }
}
