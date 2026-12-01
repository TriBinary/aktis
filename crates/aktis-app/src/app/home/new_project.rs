//! The New Project dialog (M9 task 5, ADR 0022), opened from Home's New Image / New Video
//! and File › New. Its values and rules are `crate::new_project`; Create makes the project
//! folder and opens it (asking to save the open project first).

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
        let modal = egui::Modal::new(egui::Id::unique("new_project")).show(ctx, |ui| {
            ui.set_width(620.0);
            ui.heading("New project");
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let v = &mut dialog.values;
                for mode in [ProjectMode::Image, ProjectMode::Video] {
                    if ui
                        .selectable_label(v.mode == mode, mode.label())
                        .on_hover_text(match mode {
                            ProjectMode::Image => "Stills: views and a render history",
                            ProjectMode::Video => "Animations: timeline, render queue and video",
                        })
                        .clicked()
                    {
                        v.set_mode(mode);
                    }
                }
            });
            ui.separator();
            ui.columns(2, |cols| {
                presets_ui(&mut cols[0], &mut dialog.values);
                self.fields_ui(&mut cols[1], &mut dialog, max);
            });
            ui.separator();
            let problem = dialog.values.problem();
            if let Some(p) = &problem {
                ui.colored_label(ui.visuals().warn_fg_color, p);
            } else {
                ui.weak(format!("Creates {}", dialog.values.target().display()));
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(problem.is_none(), egui::Button::new("Create"))
                    .clicked()
                {
                    answer = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    answer = Some(false);
                }
            });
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
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut v.name).desired_width(200.0));
                ui.end_row();

                ui.label("Location");
                ui.horizontal(|ui| {
                    ui.label(folder_label(&v.location))
                        .on_hover_text(v.location.display().to_string());
                    if ui.small_button("Choose…").clicked()
                        && let Some(dir) = rfd::FileDialog::new()
                            .set_title("Where to save the project")
                            .set_directory(&v.location)
                            .pick_folder()
                    {
                        v.location = dir;
                    }
                });
                ui.end_row();

                ui.label("Size");
                ui.horizontal(|ui| {
                    let mut w = v.width;
                    if ui
                        .add(egui::DragValue::new(&mut w).range(16..=16384).suffix(" px"))
                        .changed()
                    {
                        v.set_width(w);
                    }
                    ui.label("×");
                    let mut h = v.height;
                    if ui
                        .add(egui::DragValue::new(&mut h).range(16..=16384).suffix(" px"))
                        .changed()
                    {
                        v.set_height(h);
                    }
                    ui.toggle_value(&mut v.lock_aspect, "Lock")
                        .on_hover_text("Keep the aspect ratio");
                    if ui.small_button("Swap").on_hover_text("Swap width and height").clicked() {
                        v.swap();
                    }
                });
                ui.end_row();

                ui.label("");
                ui.vertical(|ui| {
                    ui.weak(format!("Aspect {}", v.aspect_label()));
                    if v.mode == ProjectMode::Video {
                        ui.weak("Video sizes are rounded up to even (codecs need it).");
                    }
                    if v.width > max || v.height > max {
                        ui.colored_label(
                            ui.visuals().warn_fg_color,
                            format!(
                                "Larger than this GPU's {max} px: renders use the largest size with the same aspect."
                            ),
                        );
                    }
                });
                ui.end_row();

                if v.mode == ProjectMode::Video {
                    ui.label("Frame rate");
                    ui.horizontal(|ui| {
                        for fps in FPS_CHOICES {
                            ui.selectable_value(&mut v.fps, fps, format!("{fps}"));
                        }
                        ui.label("fps");
                    });
                    ui.end_row();

                    ui.label("Duration");
                    ui.add(
                        egui::DragValue::new(&mut v.duration)
                            .range(DURATION_RANGE.0..=DURATION_RANGE.1)
                            .speed(0.1)
                            .max_decimals(2)
                            .suffix(" s"),
                    );
                    ui.end_row();
                }
            });
        ui.add_space(6.0);
        ui.strong("World (optional)");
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
            .map_or_else(
                || "None: choose later".to_owned(),
                crate::project::instance_label,
            );
        egui::ComboBox::from_id_salt("new_project_instance")
            .selected_text(label)
            .width(260.0)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(v.instance.is_none(), "None: choose later")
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
                    if r.on_disabled_hover_text("Launch this version once in Minecraft")
                        .clicked()
                        && !selected
                    {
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
            .map_or("Choose a world", |s| s.name.as_str());
        egui::ComboBox::from_id_salt("new_project_world")
            .selected_text(label)
            .width(260.0)
            .show_ui(ui, |ui| {
                if saves.is_empty() {
                    ui.weak("No worlds in this instance");
                }
                for s in saves {
                    ui.selectable_value(&mut v.world, Some(s.path.clone()), &s.name);
                }
            });
    }

    fn start_from_ui(&mut self, ui: &mut egui::Ui, dialog: &mut NewProjectDialog) {
        let v = &mut dialog.values;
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
            .and_then(|p| entries.iter().find(|(e, _)| e == p))
            .map_or("Blank", |(_, n)| n.as_str());
        let mut picked = None;
        ui.horizontal(|ui| {
            ui.label("Start from");
            egui::ComboBox::from_id_salt("new_project_base")
                .selected_text(label)
                .width(200.0)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(v.start_from.is_none(), "Blank")
                        .clicked()
                    {
                        picked = Some(None);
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
                .on_hover_text(
                    "Takes the world, packs, engine settings and lighting (sun, sky, fog) of \
                     another project; not its camera, timeline or views",
                );
        });
        if let Some(path) = picked {
            v.start_from = path.clone();
            dialog.base = path.map(|p| {
                project_dir::locate(&p)
                    .and_then(|l| ProjectFile::read(&l.file()))
                    .map_err(|e| format!("{e:#}"))
            });
            // Its world becomes the dialog's choice.
            if let Some(Ok(base)) = &dialog.base {
                v.instance = base.world.game_folder.clone();
                v.world = base.world.save.clone();
            }
        }
        if let Some(Err(e)) = &dialog.base {
            ui.colored_label(ui.visuals().warn_fg_color, e);
        }
    }

    /// Create: makes the project folder from the dialog's values and opens it.
    pub(in crate::app) fn create_project(&mut self, values: &NewProject) {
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
                let no_world = file.world.save.is_none();
                self.apply_project(file, Some(path), shown);
                if no_world {
                    self.project_notes = vec![(
                        false,
                        "New project without a world: choose one in the Project panel and press Load."
                            .to_owned(),
                    )];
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

/// The left column: the mode's presets, then Custom.
fn presets_ui(ui: &mut egui::Ui, v: &mut NewProject) {
    ui.strong("Presets");
    let current = v.preset();
    for p in new_project::presets(v.mode) {
        let text = format!("{}  {} × {}", p.label, p.width, p.height);
        if ui.selectable_label(current == Some(*p), text).clicked() {
            v.set_preset(*p);
        }
    }
    ui.add_enabled(false, egui::Button::selectable(current.is_none(), "Custom"))
        .on_disabled_hover_text("Type any size on the right");
}

/// A folder's name, or its whole path when it has none.
fn folder_label(p: &Path) -> String {
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}
