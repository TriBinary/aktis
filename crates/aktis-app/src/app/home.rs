//! The Home screen (ADR 0022). For now a list of recent projects to open (M9 task 3); the
//! full screen with New Image / New Video, thumbnails and the Minecraft library is task 4.

use super::*;

impl AktisApp {
    /// Recent projects, each with Open; Back returns to the open project, which stays open
    /// (with its world) while Home is shown.
    pub(in crate::app) fn home_ui(&mut self, ui: &mut egui::Ui) {
        let mut open = None;
        let mut back = false;
        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Recent projects");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    back = ui
                        .button(format!(
                            "Back to {}",
                            project_dir::display_name(self.project_path.as_deref())
                        ))
                        .clicked();
                });
            });
            self.notes_ui(ui);
            ui.separator();
            if self.recent.list.is_empty() {
                ui.weak("No recent projects yet: projects appear here once opened or saved.");
            }
            egui::ScrollArea::vertical().show(ui, |ui| {
                egui::Grid::new("recent_projects")
                    .striped(true)
                    .spacing([16.0, 6.0])
                    .show(ui, |ui| {
                        for entry in &self.recent.list {
                            let exists = entry.path.exists();
                            ui.add_enabled_ui(exists, |ui| {
                                if ui.button("Open").clicked() {
                                    open = Some(entry.path.clone());
                                }
                            });
                            ui.label(egui::RichText::new(&entry.name).strong());
                            ui.label(match entry.mode {
                                ProjectMode::Image => "Image",
                                ProjectMode::Video => "Video",
                            });
                            ui.label(format!("{} × {}", entry.canvas.0, entry.canvas.1));
                            ui.label(entry.world.as_deref().unwrap_or("—"));
                            if exists {
                                ui.weak(entry.path.display().to_string());
                            } else {
                                ui.weak(format!("Missing: {}", entry.path.display()));
                            }
                            ui.end_row();
                        }
                    });
            });
        });
        if back {
            self.screen = Screen::Workspace;
        }
        if let Some(path) = open {
            self.request_replace(ReplaceProject::OpenPath(path));
        }
    }
}
