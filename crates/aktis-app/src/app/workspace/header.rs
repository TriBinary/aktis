//! The workspace bar (M9 tasks 6–7, ADR 0022; one bar since ADR 0023): the ΑΚΤΙΣ mark (Home),
//! the File and Edit menus, the project's name and mode, the canvas chip whose popover
//! changes the canvas (presets, custom size, aspect lock, swap), the engine, and in Video
//! projects the Animate / Deliver pages and Render.

use super::*;

/// The bar's height (points).
pub(in crate::app) const BAR_HEIGHT: f32 = 38.0;

impl AktisApp {
    /// The one bar at the top of the workspace.
    pub(in crate::app) fn header_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let hover_id = egui::Id::unique("home_mark_hover");
            let hover = ui.ctx().animate_bool_with_time(
                hover_id,
                ui.ctx()
                    .data(|d| d.get_temp::<bool>(hover_id).unwrap_or(false)),
                theme::MOTION,
            );
            let mark = ui.add(
                egui::Label::new(
                    theme::banner(20.0).color(theme::DIM.lerp_to_gamma(theme::INK, hover)),
                )
                .sense(egui::Sense::click()),
            );
            mark.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, "Home"));
            let mark = theme::clickable(ui, mark).on_hover_text("Home");
            ui.ctx()
                .data_mut(|d| d.insert_temp(hover_id, mark.hovered()));
            if mark.clicked() {
                self.screen = Screen::Home;
            }
            divider(ui);
            self.menus_ui(ui);
            divider(ui);
            if self.tabs.len() > 1 {
                // Several open projects (M21 task 7b): one tab each.
                self.project_tabs_ui(ui);
            } else {
                let name = project_dir::display_name(self.project_path.as_deref());
                ui.label(theme::strong(name));
                if self.has_unsaved_changes() {
                    ui.label(egui::RichText::new("•").color(theme::DIM))
                        .on_hover_text("Unsaved");
                }
            }
            ui.weak(self.mode.label());
            let chip = ui.button(theme::num(format!(
                "{} × {}",
                self.canvas.width, self.canvas.height
            )));
            let job = self.job_active();
            egui::Popup::from_toggle_button_response(&chip)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    ui.add_enabled_ui(!job, |ui| self.canvas_popup_ui(ui));
                });
            if self.mode == ProjectMode::Video {
                let secs = self.timeline.duration.round() as u64;
                ui.label(
                    theme::num(format!(
                        "{} fps · {}:{:02}",
                        self.timeline.fps,
                        secs / 60,
                        secs % 60
                    ))
                    .color(theme::DIM),
                );
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if self.mode == ProjectMode::Image {
                    self.render_image_controls(ui);
                } else {
                    if ui.add(theme::primary("Render")).clicked() {
                        self.video_page = VideoPage::Deliver;
                    }
                    theme::segmented(
                        ui,
                        &mut self.video_page,
                        &[
                            (VideoPage::Animate, VideoPage::Animate.label()),
                            (VideoPage::Deliver, VideoPage::Deliver.label()),
                        ],
                    );
                }
                divider(ui);
                ui.add_enabled_ui(!job, |ui| self.engine_choice_ui(ui));
            });
        });
    }

    /// Preview / Path tracer / Shader pack.
    fn engine_choice_ui(&mut self, ui: &mut egui::Ui) {
        let changed = theme::segmented(
            ui,
            &mut self.engine,
            &[
                (EngineChoice::Preview, "Preview"),
                (EngineChoice::PathTracer, "Path tracer"),
                (EngineChoice::ShaderPack, "Shader pack"),
            ],
        );
        if changed {
            self.session.viewport.invalidate();
            self.inspector_tab = InspectorTab::Render;
        }
    }

    /// The canvas popover: the mode's presets, custom width × height, Lock and Swap.
    fn canvas_popup_ui(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(260.0);
        let before = self.canvas;
        ui.label(egui::RichText::new("Canvas").color(theme::DIM));
        for p in crate::new_project::presets(self.mode) {
            let selected = self.canvas.size() == (p.width, p.height);
            let text = format!("{}  {} × {}", p.label, p.width, p.height);
            if ui.selectable_label(selected, text).clicked() {
                self.canvas = Canvas::new(p.width, p.height);
            }
        }
        theme::rule(ui);
        ui.horizontal(|ui| {
            let mut w = self.canvas.width;
            if ui
                .add(egui::DragValue::new(&mut w).range(16..=16384).suffix(" px"))
                .changed()
            {
                self.canvas = self.canvas.with_width(w, self.canvas_lock, self.mode);
            }
            ui.weak("×");
            let mut h = self.canvas.height;
            if ui
                .add(egui::DragValue::new(&mut h).range(16..=16384).suffix(" px"))
                .changed()
            {
                self.canvas = self.canvas.with_height(h, self.canvas_lock, self.mode);
            }
            ui.toggle_value(&mut self.canvas_lock, "Lock");
            if ui.small_button("Swap").clicked() {
                self.canvas = self.canvas.swapped();
            }
        });
        ui.weak(self.canvas.aspect_label());
        let max = self.session.gpu.device.limits().max_texture_dimension_2d;
        let fitted = self.canvas.fitted(max);
        // The path tracer tiles instead (M15 task 9).
        if fitted != self.canvas.size() && self.engine != EngineChoice::PathTracer {
            theme::warn(
                ui,
                format!("Over the GPU limit: renders at {} × {}", fitted.0, fitted.1),
            );
        }
        if self.canvas != before {
            self.session.viewport.invalidate();
        }
    }
}

/// A short vertical rule between groups in the bar.
fn divider(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(1.0, 18.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, theme::LINE);
}
