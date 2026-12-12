//! The New Project dialog (M9 task 5, ADR 0022), opened from Home's New Image / New Video
//! and File › New. Its values and rules are `crate::new_project`; Create makes the project
//! folder and opens it (asking to save the open project first).

use crate::strings::{fill, tr};
use aktis_assets::install::SaveEntry;

use super::*;
use crate::new_project::{self, DURATION_RANGE, NewProject};
use aktis_scene::timeline::FPS_CHOICES;

/// The dialog while it's open.
pub(in crate::app) struct NewProjectDialog {
    values: NewProject,
    /// Saves of `values.instance` (listed again when the instance changes).
    saves: (Option<PathBuf>, Vec<SaveEntry>),
    /// The "Start from" project as read, or why it couldn't be.
    base: Option<Result<ProjectFile, String>>,
}

impl AktisApp {
    /// Opens the dialog for `mode` in the last location used, with the Project panel's
    /// instance and world chosen.
    pub(in crate::app) fn open_new_project(&mut self, mode: ProjectMode) {
        let location = self
            .new_project_location
            .clone()
            .unwrap_or_else(new_project::default_location);
        let mut values = NewProject::new(mode, location);
        let settings = &self.project.settings;
        let instance = settings.instance.clone().filter(|dir| {
            self.project
                .instances()
                .iter()
                .any(|i| &i.game_dir == dir && i.has_client_jar())
        });
        values.world = instance.as_ref().and(settings.world.clone());
        values.instance = instance;
        self.new_project = Some(NewProjectDialog {
            values,
            saves: (None, Vec::new()),
            base: None,
        });
    }

    /// Draws the dialog; Create asks to replace the open project.
    pub(in crate::app) fn new_project_ui(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.new_project.take() else {
            return;
        };
        let max = self.session.gpu.device.limits().max_texture_dimension_2d;
        let mut answer = None;
        let modal = theme::modal(ctx, egui::Id::unique("new_project")).show(ctx, |ui| {
            ui.set_width(620.0);
            ui.heading(tr().new_project);
            ui.add_space(8.0);
            let v = &mut dialog.values;
            let mut mode = v.mode;
            if theme::segmented(
                ui,
                &mut mode,
                &[
                    (ProjectMode::Image, tr().image),
                    (ProjectMode::Video, tr().video),
                ],
            ) {
                v.set_mode(mode);
            }
            theme::rule(ui);
            ui.columns(2, |cols| {
                presets_ui(&mut cols[0], &mut dialog.values);
                self.fields_ui(&mut cols[1], &mut dialog, max);
            });
            theme::rule(ui);
            let problem = dialog.values.problem();
            // One line either way, so the dialog keeps its height.
            let (text, color) = match &problem {
                Some(p) => (p.to_string(), theme::WARN),
                None => (dialog.values.target().display().to_string(), theme::DIM),
            };
            ui.add(egui::Label::new(egui::RichText::new(text).color(color)).truncate());
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(problem.is_none(), theme::primary(tr().create))
                    .clicked()
                {
                    answer = Some(true);
                }
                if ui.button(tr().cancel).clicked() {
                    answer = Some(false);
                }
            });
            // Enter creates, unless a list is open.
            if answer.is_none()
                && problem.is_none()
                && !egui::Popup::is_any_open(ui.ctx())
                && ui.input(|i| i.key_pressed(egui::Key::Enter))
            {
                answer = Some(true);
            }
        });
        if modal.should_close() && answer.is_none() {
            answer = Some(false);
        }
        match answer {
            None => self.new_project = Some(dialog),
            Some(false) => {}
            Some(true) => {
                self.new_project_location = Some(dialog.values.location.clone());
                self.request_replace(ReplaceProject::Create(Box::new(dialog.values)));
            }
        }
    }

    /// The right column: name, location, size, Video's timing, world, Start from.
    fn fields_ui(&mut self, ui: &mut egui::Ui, dialog: &mut NewProjectDialog, max: u32) {
        let v = &mut dialog.values;
        egui::Grid::new("new_project_fields")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                ui.label(tr().name);
                ui.add(egui::TextEdit::singleline(&mut v.name).desired_width(200.0));
                ui.end_row();

                ui.label(tr().location);
                ui.horizontal(|ui| {
                    ui.label(folder_label(&v.location))
                        .on_hover_text(v.location.display().to_string());
                    if ui.small_button(tr().choose).clicked()
                        && let Some(dir) = rfd::FileDialog::new()
                            .set_title(tr().where_to_save_the_project)
                            .set_directory(&v.location)
                            .pick_folder()
                    {
                        v.location = dir;
                    }
                });
                ui.end_row();

                ui.label(tr().size);
                ui.horizontal(|ui| {
                    let mut w = v.width;
                    if ui
                        .add(
                            egui::DragValue::new(&mut w)
                                .range(crate::output::MIN_SIDE..=crate::output::max_side(v.mode))
                                .suffix(tr().sp_px),
                        )
                        .changed()
                    {
                        v.set_width(w);
                    }
                    ui.label("×");
                    let mut h = v.height;
                    if ui
                        .add(
                            egui::DragValue::new(&mut h)
                                .range(crate::output::MIN_SIDE..=crate::output::max_side(v.mode))
                                .suffix(tr().sp_px),
                        )
                        .changed()
                    {
                        v.set_height(h);
                    }
                    ui.toggle_value(&mut v.lock_aspect, tr().lock);
                    if ui.small_button(tr().swap).clicked() {
                        v.swap();
                    }
                });
                ui.end_row();

                ui.label("");
                ui.vertical(|ui| {
                    ui.weak(v.aspect_label());
                    if v.width > max || v.height > max {
                        theme::warn(ui, fill(tr().over_the_gpu_limit_of_px, &[("max", &max)]));
                    }
                });
                ui.end_row();

                // Image projects keep the Video rows' space (drawn invisible), so the dialog
                // doesn't change size when the mode does.
                if v.mode == ProjectMode::Video {
                    video_rows(ui, &mut v.fps, &mut v.duration);
                } else {
                    ui.set_invisible();
                    let (mut fps, mut duration) = (v.fps, v.duration);
                    video_rows(ui, &mut fps, &mut duration);
                }
            });
        theme::section(ui, tr().world);
        self.world_pickers_ui(ui, dialog);
        ui.add_space(6.0);
        self.start_from_ui(ui, dialog);
    }

    fn world_pickers_ui(&mut self, ui: &mut egui::Ui, dialog: &mut NewProjectDialog) {
        let v = &mut dialog.values;
        let instances = self.project.instances();
        let label = v
            .instance
            .as_ref()
            .and_then(|dir| instances.iter().find(|i| &i.game_dir == dir))
            .map_or_else(|| tr().none.to_owned(), crate::project::instance_label);
        egui::ComboBox::from_id_salt("new_project_instance")
            .selected_text(label)
            .width(260.0)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(v.instance.is_none(), tr().none)
                    .clicked()
                {
                    v.instance = None;
                    v.world = None;
                }
                for i in instances {
                    let enabled = i.has_client_jar();
                    let selected = v.instance.as_ref() == Some(&i.game_dir);
                    let r = ui.add_enabled(
                        enabled,
                        egui::Button::selectable(selected, crate::project::instance_label(i)),
                    );
                    if r.on_disabled_hover_text(tr().no_client_jar).clicked() && !selected {
                        v.instance = Some(i.game_dir.clone());
                        v.world = None;
                    }
                }
            });
        let Some(instance) = v.instance.clone() else {
            return;
        };
        if dialog.saves.0.as_ref() != Some(&instance) {
            let saves = instances
                .iter()
                .find(|i| i.game_dir == instance)
                .and_then(|i| i.saves().ok())
                .unwrap_or_default();
            dialog.saves = (Some(instance), saves);
        }
        let saves = &dialog.saves.1;
        let label = v
            .world
            .as_ref()
            .and_then(|w| saves.iter().find(|s| &s.path == w))
            .map_or(tr().choose, |s| s.name.as_str());
        egui::ComboBox::from_id_salt("new_project_world")
            .selected_text(label)
            .width(260.0)
            .show_ui(ui, |ui| {
                if saves.is_empty() {
                    ui.weak(tr().no_worlds);
                }
                for s in saves {
                    ui.selectable_value(&mut v.world, Some(s.path.clone()), &s.name);
                }
            });
    }

    fn start_from_ui(&mut self, ui: &mut egui::Ui, dialog: &mut NewProjectDialog) {
        let v = &mut dialog.values;
        let templates = crate::template::dir()
            .map(|d| crate::template::list(&d))
            .unwrap_or_default();
        let entries: Vec<(PathBuf, String)> = self
            .recent
            .list
            .iter()
            .filter(|e| e.exists())
            .map(|e| (e.path.clone(), e.name.clone()))
            .collect();
        let label = v
            .start_from
            .as_ref()
            .and_then(|p| templates.iter().chain(&entries).find(|(e, _)| e == p))
            .map_or(tr().blank, |(_, n)| n.as_str());
        let mut picked = None;
        ui.horizontal(|ui| {
            ui.label(tr().start_from);
            egui::ComboBox::from_id_salt("new_project_base")
                .selected_text(label)
                .width(200.0)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(v.start_from.is_none(), tr().blank)
                        .clicked()
                    {
                        picked = Some(None);
                    }
                    if !templates.is_empty() {
                        ui.separator();
                        ui.weak(tr().templates);
                        for (path, name) in &templates {
                            if ui
                                .selectable_label(v.start_from.as_ref() == Some(path), name)
                                .clicked()
                            {
                                picked = Some(Some(path.clone()));
                            }
                        }
                        ui.separator();
                        ui.weak(tr().projects);
                    }
                    for (path, name) in &entries {
                        if ui
                            .selectable_label(v.start_from.as_ref() == Some(path), name)
                            .clicked()
                        {
                            picked = Some(Some(path.clone()));
                        }
                    }
                })
                .response
                .on_hover_text(tr().not_camera_keys_or_views);
        });
        if let Some(path) = picked {
            v.start_from = path.clone();
            dialog.base = path.map(|p| {
                project_dir::locate(&p)
                    .and_then(|l| ProjectFile::read(&l.file()))
                    .map_err(|e| format!("{e:#}"))
            });
            // Its world becomes the dialog's choice; a template's canvas and mode too.
            if let Some(Ok(base)) = &dialog.base {
                v.instance = base.world.game_folder.clone();
                v.world = base.world.save.clone();
                if templates
                    .iter()
                    .any(|(t, _)| Some(t) == v.start_from.as_ref())
                {
                    v.take_template(base);
                }
            }
        }
        if let Some(Err(e)) = &dialog.base {
            theme::warn(ui, e);
        }
    }

    /// Create: makes the project folder from the dialog's values and opens it (in a new tab
    /// when a project is open, M21 task 7b).
    pub(in crate::app) fn create_project(&mut self, values: &NewProject) {
        // Refused before anything is written when no tab is free.
        if self.keeps_front() && self.tabs.is_full() {
            self.make_room_for_project();
            return;
        }
        let base = values.start_from.as_ref().and_then(|p| {
            project_dir::locate(p)
                .and_then(|l| ProjectFile::read(&l.file()))
                .map_err(|e| log::warn!("start from {}: {e:#}", p.display()))
                .ok()
        });
        let world = values
            .instance
            .as_ref()
            .zip(values.world.as_ref())
            .and_then(|(game, save)| {
                let instance = self
                    .project
                    .instances()
                    .iter()
                    .find(|i| &i.game_dir == game)?;
                let settings = &self.project.settings;
                let packs = settings
                    .packs
                    .get(game)
                    .map(|c| c.enabled.clone())
                    .unwrap_or_default();
                Some(new_project::world_sections(
                    game,
                    &instance.client_jar,
                    save,
                    &settings.selection,
                    settings.max_texture_size,
                    settings.look,
                    &packs,
                ))
            });
        let mut file = values.build(base.as_ref(), world);
        // On the world already shown, the new project starts from the current view;
        // elsewhere the load places the camera as for any new world.
        let shown = self
            .session
            .world
            .as_ref()
            .is_some_and(|w| file.request().is_ok_and(|r| r == w.request));
        if shown {
            file.scene.camera = self.scene.camera.clone();
        }
        match project_dir::save(&values.target(), &file) {
            Ok(path) => {
                log::info!("created project {}", path.display());
                // The sky images the scene names come along from the base's folder.
                let base_root =
                    values
                        .start_from
                        .as_deref()
                        .and_then(|p| match project_dir::locate(p) {
                            Ok(project_dir::Location::Folder(root)) => Some(root),
                            _ => None,
                        });
                if let Some(from) = base_root
                    && let Err(e) =
                        crate::template::copy_scene_files(&file, &from, &values.target())
                {
                    log::warn!("start from: {e:#}");
                }
                let no_world = file.world.save.is_none();
                if !self.make_room_for_project() {
                    return;
                }
                self.apply_project(file, Some(path), shown);
                if no_world {
                    self.project_notes =
                        vec![(false, tr().no_world_choose_one_and_press.to_owned())];
                }
                self.screen = Screen::Workspace;
            }
            Err(e) => {
                log::error!("create failed: {e:#}");
                self.project_notes = vec![(true, format!("{e:#}"))];
            }
        }
    }
}

/// Video's rows of the fields grid: frame rate and duration.
fn video_rows(ui: &mut egui::Ui, fps: &mut u32, duration: &mut f64) {
    ui.label(tr().frame_rate);
    ui.horizontal(|ui| {
        let options: Vec<(u32, String)> = FPS_CHOICES.iter().map(|f| (*f, f.to_string())).collect();
        let options: Vec<(u32, &str)> = options.iter().map(|(f, s)| (*f, s.as_str())).collect();
        theme::segmented(ui, fps, &options);
        ui.weak("fps");
    });
    ui.end_row();

    ui.label(tr().duration);
    ui.add(
        egui::DragValue::new(duration)
            .range(DURATION_RANGE.0..=DURATION_RANGE.1)
            .speed(0.1)
            .max_decimals(2)
            .suffix(" s"),
    );
    ui.end_row();
}

/// A preset's line in the list.
fn preset_text(p: &new_project::Preset) -> String {
    format!("{}  {} × {}", p.label, p.width, p.height)
}

/// The left column: the mode's presets, then Custom. Blank lines keep it as tall as the
/// other mode's list.
fn presets_ui(ui: &mut egui::Ui, v: &mut NewProject) {
    ui.label(egui::RichText::new(tr().presets).color(theme::DIM));
    let current = v.preset();
    let presets = new_project::presets(v.mode);
    for p in &presets {
        if ui
            .selectable_label(current == Some(*p), preset_text(p))
            .clicked()
        {
            v.set_preset(*p);
        }
    }
    ui.add_enabled(
        false,
        egui::Button::selectable(current.is_none(), tr().custom),
    );
    let other = match v.mode {
        ProjectMode::Image => ProjectMode::Video,
        ProjectMode::Video => ProjectMode::Image,
    };
    let extra = new_project::presets(other).into_iter().skip(presets.len());
    ui.scope(|ui| {
        ui.set_invisible();
        for p in extra {
            let _ = ui.selectable_label(false, preset_text(&p));
        }
    });
}

/// A folder's name, or its whole path when it has none.
fn folder_label(p: &Path) -> String {
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}
