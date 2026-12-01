//! The workspace header (M9 task 6, ADR 0022): ⌂ Home, the project's name and mode, and the
//! canvas chip whose popover changes the canvas (presets, custom size, aspect lock, swap).
//! Engine and Render move here with the per-mode workspaces (tasks 7–8).

use super::*;

impl AktisApp {
    /// The header row under the menu bar.
    pub(in crate::app) fn header_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui
                .button("⌂ Home")
                .on_hover_text("Recent projects; this project stays open")
                .clicked()
            {
                self.screen = Screen::Home;
            }
            ui.separator();
            let name = project_dir::display_name(self.project_path.as_deref());
            let dot = if self.has_unsaved_changes() {
                " •"
            } else {
                ""
            };
            ui.label(egui::RichText::new(format!("{name}{dot}")).strong());
            mode_badge(ui, self.mode);
            ui.separator();
            let chip = ui
                .button(format!("{} × {} ▾", self.canvas.width, self.canvas.height))
                .on_hover_text("Canvas: the size renders have");
            let job = self.job_active();
            egui::Popup::from_toggle_button_response(&chip)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    ui.add_enabled_ui(!job, |ui| self.canvas_popup_ui(ui));
                });
            if self.mode == ProjectMode::Video {
                let secs = self.timeline.duration.round() as u64;
                ui.weak(format!(
                    "{} fps · {}:{:02}",
                    self.timeline.fps,
                    secs / 60,
                    secs % 60
                ));
            }
        });
    }

    /// The canvas popover: the mode's presets, custom width × height with 🔗 and ⟲.
    fn canvas_popup_ui(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(260.0);
        let before = self.canvas;
        ui.strong("Canvas");
        for p in crate::new_project::presets(self.mode) {
            let selected = self.canvas.size() == (p.width, p.height);
            let text = format!("{}  {} × {}", p.label, p.width, p.height);
            if ui.selectable_label(selected, text).clicked() {
                self.canvas = Canvas::new(p.width, p.height);
            }
        }
        ui.separator();
        ui.horizontal(|ui| {
            let mut w = self.canvas.width;
            if ui
                .add(egui::DragValue::new(&mut w).range(16..=16384).suffix(" px"))
                .changed()
            {
                self.canvas = self.canvas.with_width(w, self.canvas_lock, self.mode);
            }
            ui.label("×");
            let mut h = self.canvas.height;
            if ui
                .add(egui::DragValue::new(&mut h).range(16..=16384).suffix(" px"))
                .changed()
            {
                self.canvas = self.canvas.with_height(h, self.canvas_lock, self.mode);
            }
            ui.toggle_value(&mut self.canvas_lock, "🔗")
                .on_hover_text("Keep the aspect ratio");
            if ui
                .small_button("⟲")
                .on_hover_text("Swap width and height")
                .clicked()
            {
                self.canvas = self.canvas.swapped();
            }
        });
        ui.weak(format!("Aspect {}", self.canvas.aspect_label()));
        if self.mode == ProjectMode::Video {
            ui.weak("Video sizes are rounded up to even.");
        }
        let max = self.session.gpu.device.limits().max_texture_dimension_2d;
        let fitted = self.canvas.fitted(max);
        if fitted != self.canvas.size() {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!(
                    "Larger than this GPU allows ({max} px per side): renders at {} × {}.",
                    fitted.0, fitted.1
                ),
            );
        }
        ui.weak("The vertical field of view stays: a wider canvas shows more at the sides.");
        if self.canvas != before {
            self.session.viewport.invalidate();
        }
    }
}

/// "IMAGE" or "VIDEO" in a small coloured frame.
fn mode_badge(ui: &mut egui::Ui, mode: ProjectMode) {
    let color = match mode {
        ProjectMode::Image => egui::Color32::from_rgb(70, 140, 210),
        ProjectMode::Video => egui::Color32::from_rgb(200, 110, 60),
    };
    egui::Frame::new()
        .fill(color.gamma_multiply(0.25))
        .stroke(egui::Stroke::new(1.0, color))
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(mode.label().to_uppercase())
                    .small()
                    .color(color),
            );
        });
}
