//! Project files from the workspace: snapshots, unsaved changes, New/Open/Save, the title.

use super::*;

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
                shader_pack: self.chosen_shader_pack(),
            },
            scene: self.scene.clone(),
            timeline: self.timeline.clone(),
            output: self.output.clone(),
            views: self.views.clone(),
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
            world.save = Some(r.world.clone());
            world.set_selection(&SelectionSettings {
                center: r.center,
                radius: r.radius,
                far_radius: r.far_radius,
                min_y: r.min_y,
                max_y: r.max_y,
                memory_budget_gb: r.memory_budget_gb,
            });
            world.max_texture_size = r.max_texture_size;
            let packs = PacksSection {
                enabled: r.packs.iter().rev().cloned().collect(),
            };
            return (world, packs);
        }
        let settings = &self.project.settings;
        world.game_folder = settings.instance.clone();
        world.jar = self.project.chosen_jar();
        world.save = settings.world.clone();
        world.set_selection(&settings.selection);
        world.max_texture_size = aktis_assets::clamp_texture_size_cap(settings.max_texture_size);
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
            None => timeline_has_keys(&self.timeline),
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
            self.request_replace(ReplaceProject::New(self.mode));
        } else if open {
            self.request_replace(ReplaceProject::Open);
        } else if save_as {
            self.save_project_as();
        } else if save {
            self.save_project();
        }
    }
    /// New/Open: asks about unsaved changes first.
    pub(in crate::app) fn request_replace(&mut self, action: ReplaceProject) {
        if self.job_active() {
            self.project_notes = vec![(
                false,
                "Finish or cancel the render job before opening another project.".to_owned(),
            )];
            return;
        }
        if self.has_unsaved_changes() {
            self.confirm = Some(action);
        } else {
            self.replace_project(action);
        }
    }
    /// The "Save changes?" dialog for a pending New/Open.
    pub(in crate::app) fn confirm_ui(&mut self, ctx: &egui::Context) {
        let Some(action) = self.confirm.clone() else {
            return;
        };
        let name = project_dir::display_name(self.project_path.as_deref());
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::unique("unsaved_changes")).show(ctx, |ui| {
            ui.set_max_width(360.0);
            ui.heading(format!("Save changes to {name}?"));
            ui.label("Your changes are lost if you don't save them.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    answer = Some(true);
                }
                if ui.button("Don't Save").clicked() {
                    answer = Some(false);
                }
                if ui.button("Cancel").clicked() {
                    self.confirm = None;
                }
            });
        });
        if modal.should_close() && answer.is_none() {
            self.confirm = None;
        }
        if let Some(save) = answer {
            self.confirm = None;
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
                self.apply_project(project, Some(file));
                self.screen = Screen::Workspace;
            }
            Err(e) => {
                log::error!("open failed: {e:#}");
                self.project_notes = vec![(true, format!("{e:#}"))];
            }
        }
    }

    pub(in crate::app) fn replace_project(&mut self, action: ReplaceProject) {
        match action {
            ReplaceProject::New(mode) => {
                // Keeps the world, packs, engine and scene: a new project of this view.
                self.project_path = None;
                self.project_baseline = None;
                self.mode = mode;
                self.views.clear();
                self.timeline = Timeline::default();
                self.output = OutputSettings::default();
                self.world_override = None;
                self.project_notes.clear();
                self.camera_override = CameraOverride::default();
                self.playhead = 0.0;
                self.playback.pause();
                self.history.reset(&self.scene, &self.timeline);
                self.screen = Screen::Workspace;
                log::info!("new {} project", mode.label().to_lowercase());
            }
            ReplaceProject::OpenPath(path) => self.open_path(&path),
            ReplaceProject::Open | ReplaceProject::OpenFile => {
                let mut dialog = rfd::FileDialog::new();
                if let Some(dir) = self.project_dir_parent() {
                    dialog = dialog.set_directory(dir);
                }
                let picked = if action == ReplaceProject::Open {
                    dialog.set_title("Open project folder").pick_folder()
                } else {
                    dialog
                        .set_title("Open project file")
                        .add_filter("Aktis project", &["toml"])
                        .pick_file()
                };
                if let Some(path) = picked {
                    self.open_path(&path);
                }
            }
            ReplaceProject::Job(id) => match self.queue.get(id).map(|j| j.project()) {
                Some(Ok(file)) => self.apply_project(file, None),
                Some(Err(e)) => self.project_notes = vec![(true, e)],
                None => {}
            },
        }
    }
    /// Takes an opened project: scene, timeline, output and engine settings, the Project
    /// panel's choices, and loads its world when the jar and save exist (warnings otherwise).
    /// `path` is `None` for a queued job's snapshot (it opens untitled).
    pub(in crate::app) fn apply_project(&mut self, file: ProjectFile, path: Option<PathBuf>) {
        match &path {
            Some(p) => log::info!("opening project {}", p.display()),
            None => log::info!("opening a queued job as an untitled project"),
        }
        let mut notes = Vec::new();
        self.mode = file.mode;
        self.views = file.views.clone();
        if file.mode == ProjectMode::Image {
            // Until the Image workspace (M9 task 8), Image projects open in today's layout.
            notes.push(
                "Image project: its timeline and Output format aren't saved (Image projects keep only stills)."
                    .to_owned(),
            );
        }
        self.scene = file.scene.clone();
        self.timeline = file.timeline.clone();
        self.camera_override = CameraOverride::default();
        self.playhead = animate::snap(&self.timeline, self.timeline.in_point);
        self.history.reset(&self.scene, &self.timeline);
        self.playback.pause();
        self.output = file.output.clone();
        self.engine = file.engine.kind;
        self.shader_pack_override = None;
        let pt = &mut self.session.path_tracer.settings;
        pt.target_spp = file.engine.spp;
        pt.max_bounces = file.engine.bounces;
        pt.pbr = file.engine.pbr;
        self.denoise_settings.enabled = file.engine.denoise;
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
            notes.push(format!(
                "Minecraft instance not found in the Project panel: {} (add its folder there to choose other worlds).",
                dir.display()
            ));
        }
        self.project.set_choices(
            instance.clone(),
            file.world.save.clone(),
            file.world.selection(),
            file.world.max_texture_size,
            file.packs.enabled.clone(),
        );

        // Shader pack: the instance's choice.
        let key = instance.unwrap_or_default();
        if let Some(pack) = &file.engine.shader_pack
            && !pack.exists()
        {
            notes.push(format!("Shader pack not found: {}", pack.display()));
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
                    self.start_load(request, true, Some(file.scene.camera.clone()), None);
                }
            }
            Err(missing) => {
                notes.extend(missing);
                notes.push(
                    "The scene, timeline and settings are open. Choose a world in the Project panel and press Load."
                        .to_owned(),
                );
                self.world_override = Some((file.world.clone(), file.packs.clone()));
            }
        }
        for note in &notes {
            log::warn!("{note}");
        }
        self.project_notes = notes.into_iter().map(|n| (false, n)).collect();
        self.project_baseline = path.is_some().then(|| self.project_snapshot());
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
                            format!(
                                "Saved as the project folder {}; the old file {} is unchanged.",
                                root.display(),
                                path.display()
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
            .set_title("Save project folder")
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
                self.project_notes.retain(|(error, _)| !error);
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
    /// "flyover.aktis.toml • — Aktis" (• = unsaved changes).
    pub(in crate::app) fn update_title(&mut self, ctx: &egui::Context) {
        let name = project_dir::display_name(self.project_path.as_deref());
        let dot = if self.has_unsaved_changes() {
            " •"
        } else {
            ""
        };
        let title = format!("{name}{dot} — Aktis");
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }
}
