//! The workspace of the open project: its layout, the fly camera, undo/redo and the menu
//! bar. Video projects have the Animate and Deliver pages (M9 task 7), Image projects the
//! Image workspace (task 8).

mod deliver;
mod file;
mod header;
mod image;
mod inspector;
mod materials;
mod panels;
mod video;
mod viewport;

pub(in crate::app) use image::ImageState;
pub(in crate::app) use inspector::InspectorTab;
pub(in crate::app) use inspector::props::PropsState;
pub(in crate::app) use materials::MaterialsState;

use super::*;

impl AktisApp {
    /// The workspace: the bar (and notes under it), then the page. Video › Animate: timeline, transport
    /// bar, Project panel with Camera moves, Inspector, viewport. Video › Deliver: see
    /// `deliver.rs`. Image: see `image.rs`.
    pub(in crate::app) fn workspace_ui(&mut self, ui: &mut egui::Ui) {
        self.edit_shortcuts(ui.ctx());
        self.play_shortcut(ui.ctx());
        self.tick_playback(ui.ctx());
        self.sync_animated_spp();
        egui::Panel::top("bar")
            .exact_size(header::BAR_HEIGHT)
            .frame(theme::bar_frame(egui::Margin::symmetric(12, 0)))
            .show(ui, |ui| self.header_ui(ui));
        if !self.project_notes.is_empty() {
            egui::Panel::top("notes")
                .frame(theme::bar_frame(egui::Margin::symmetric(12, 6)))
                .show(ui, |ui| self.notes_ui(ui));
        }
        // Switching between Animate and Deliver fades the page in under the bar.
        let page = match self.mode {
            ProjectMode::Image => 0u8,
            ProjectMode::Video => 1 + self.video_page as u8,
        };
        let opacity = theme::fade_in_on_change(ui, egui::Id::unique("page_fade"), page);
        match (self.mode, self.video_page) {
            (ProjectMode::Image, _) => self.image_ui(ui),
            (ProjectMode::Video, VideoPage::Deliver) => self.deliver_ui(ui),
            (ProjectMode::Video, VideoPage::Animate) => self.animate_ui(ui),
        }
        ui.set_opacity(opacity);
        self.orbit_ui(ui.ctx());
        self.queue_add_ui(ui.ctx());
        // An edit becomes one undo step once it's finished: no mouse button held, no text
        // field being typed in.
        let ctx = ui.ctx();
        let settled = !ctx.input(|i| i.pointer.any_down()) && !ctx.egui_wants_keyboard_input();
        self.history.observe(
            &self.scene,
            &self.timeline,
            self.canvas,
            &self.views,
            &self.variants,
            settled,
        );
    }

    /// Video › Animate.
    fn animate_ui(&mut self, ui: &mut egui::Ui) {
        if self.timeline_panel.open {
            egui::Panel::bottom("timeline")
                .resizable(true)
                .default_size(280.0)
                .min_size(120.0)
                .show(ui, |ui| self.bottom_panel_ui(ui));
        } else {
            egui::Panel::bottom("timeline_bar")
                .resizable(false)
                .show(ui, |ui| self.bottom_panel_ui(ui));
        }
        egui::Panel::bottom("transport")
            .resizable(false)
            .show(ui, |ui| self.transport_ui(ui));
        egui::Panel::left("project")
            .default_size(theme::SIDE_WIDTH)
            .frame(theme::side_frame())
            .show(ui, |ui| {
                let job = self.job_active();
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.add_enabled_ui(!job, |ui| self.project_ui(ui));
                    theme::rule(ui);
                    self.camera_moves_ui(ui);
                });
            });
        egui::Panel::right("settings")
            .default_size(theme::INSPECTOR_WIDTH)
            .frame(theme::bar_frame(egui::Margin::ZERO))
            .show(ui, |ui| {
                self.inspector_ui(ui);
            });
        self.pack_options_panel(ui);
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| self.view_area_ui(ui));
    }

    /// Right-drag look: hides and grabs the cursor for the drag and turns the camera by raw
    /// mouse motion (which keeps coming while the cursor is held still), then shows the cursor
    /// again where the drag started. Returns whether the camera is being turned.
    pub(in crate::app) fn mouse_look(
        &mut self,
        ctx: &egui::Context,
        response: &egui::Response,
    ) -> bool {
        if self.look_anchor.is_none() && response.drag_started_by(egui::PointerButton::Secondary) {
            let anchor = ctx
                .input(|i| i.pointer.press_origin())
                .or_else(|| response.interact_pointer_pos());
            if let Some(anchor) = anchor {
                self.look_anchor = Some(anchor);
                ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(LOOK_GRAB));
                ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(false));
            }
        }
        let Some(anchor) = self.look_anchor else {
            return false;
        };
        let (motion, still_down) = ctx.input(|i| {
            let motion: egui::Vec2 = i
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::MouseMoved(d) => Some(*d),
                    _ => None,
                })
                .fold(egui::Vec2::ZERO, |a, d| a + d);
            (motion, i.pointer.secondary_down())
        });
        if motion != egui::Vec2::ZERO {
            self.fly_camera(|fly, camera| fly.look(camera, motion));
        }
        if !still_down {
            self.look_anchor = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(egui::CursorGrab::None));
            ctx.send_viewport_cmd(egui::ViewportCommand::CursorPosition(anchor));
            ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(true));
        }
        true
    }
    /// The scene shown: the timeline at the playhead, then the fly camera's override.
    pub(in crate::app) fn shown_scene(&self) -> Scene {
        animate::shown_scene(
            &self.timeline,
            &self.scene,
            self.playhead,
            &self.camera_override,
        )
    }
    /// Moves the shown camera with the fly camera; animated values go to the override, the
    /// rest to the base (`animate::apply_fly`).
    pub(in crate::app) fn fly_camera(&mut self, f: impl FnOnce(&FlyCamera, &mut Camera)) {
        let evaluated = self.timeline.scene_at(&self.scene, self.playhead).camera;
        let mut camera = evaluated.clone();
        self.camera_override.apply(&mut camera);
        f(&self.fly, &mut camera);
        animate::apply_fly(
            &self.timeline,
            &mut self.scene,
            &mut self.camera_override,
            &evaluated,
            &camera,
        );
        // Flying isn't an edit: it never becomes an undo step.
        self.history.absorb_camera(&self.scene.camera);
    }
    /// Cmd/Ctrl-Z and Shift-Cmd/Ctrl-Z. A text field being typed in keeps them for its own
    /// undo; nothing happens while a mouse button is held (an edit in progress).
    pub(in crate::app) fn edit_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() || self.confirm.is_some() {
            return;
        }
        // Shift-Cmd-Z before Cmd-Z: shortcuts ignore extra Shift.
        let (redo, undo, busy) = ctx.input_mut(|i| {
            (
                i.consume_shortcut(&SHORTCUT_REDO),
                i.consume_shortcut(&SHORTCUT_UNDO),
                i.pointer.any_down(),
            )
        });
        if busy {
            return;
        }
        if redo {
            self.undo_redo(true);
        } else if undo {
            self.undo_redo(false);
        }
    }
    /// Undo (`redo = false`) or Redo; the camera goes back on the timeline.
    pub(in crate::app) fn undo_redo(&mut self, redo: bool) {
        let changed = if redo {
            self.history.redo(
                &mut self.scene,
                &mut self.timeline,
                &mut self.canvas,
                &mut self.views,
                &mut self.variants,
            )
        } else {
            self.history.undo(
                &mut self.scene,
                &mut self.timeline,
                &mut self.canvas,
                &mut self.views,
                &mut self.variants,
            )
        };
        if changed {
            self.camera_override = CameraOverride::default();
            self.playhead = animate::snap(
                &self.timeline,
                self.playhead.clamp(0.0, self.timeline.duration),
            );
        }
    }
    /// The File and Edit menus.
    pub(in crate::app) fn menus_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        // Plain menu buttons, frameless like a menu bar's: a `MenuBar` would take the
        // whole row of the workspace bar.
        ui.scope(|ui| {
            ui.visuals_mut().button_frame = false;
            ui.menu_button("File", |ui| {
                let item = |ui: &mut egui::Ui, label: &str, shortcut: &egui::KeyboardShortcut| {
                    ui.add(egui::Button::new(label).shortcut_text(ctx.format_shortcut(shortcut)))
                        .clicked()
                };
                if ui.button("Home").clicked() {
                    self.screen = Screen::Home;
                }
                ui.separator();
                if item(ui, "New…", &SHORTCUT_NEW) {
                    self.open_new_project(self.mode);
                }
                if item(ui, "Open…", &SHORTCUT_OPEN) {
                    self.request_replace(ReplaceProject::Open);
                }
                if ui.button("Open File…").clicked() {
                    self.request_replace(ReplaceProject::OpenFile);
                }
                if ui.button("Open Structure…").clicked() {
                    self.choose_structure();
                }
                ui.separator();
                if item(ui, "Save", &SHORTCUT_SAVE) {
                    self.save_project();
                }
                if item(ui, "Save As…", &SHORTCUT_SAVE_AS) {
                    self.save_project_as();
                }
                if ui.button("Copy Settings From…").clicked() {
                    self.copy_settings = Some(crate::copy_settings::Dialog::default());
                }
                if ui.button("Save as Template…").clicked() {
                    let name = project_dir::display_name(self.project_path.as_deref());
                    self.save_template = Some((name, false));
                }
            });
            ui.menu_button("Edit", |ui| {
                let item = |ui: &mut egui::Ui,
                            enabled: bool,
                            label: &str,
                            shortcut: &egui::KeyboardShortcut| {
                    ui.add_enabled(
                        enabled,
                        egui::Button::new(label).shortcut_text(ctx.format_shortcut(shortcut)),
                    )
                    .clicked()
                };
                let can_undo = self.history.can_undo(
                    &self.scene,
                    &self.timeline,
                    self.canvas,
                    &self.views,
                    &self.variants,
                );
                let can_redo = self.history.can_redo(
                    &self.scene,
                    &self.timeline,
                    self.canvas,
                    &self.views,
                    &self.variants,
                );
                if item(ui, can_undo, "Undo", &SHORTCUT_UNDO) {
                    self.undo_redo(false);
                }
                if item(ui, can_redo, "Redo", &SHORTCUT_REDO) {
                    self.undo_redo(true);
                }
                ui.separator();
                if ui
                    .checkbox(&mut self.reduce_motion, "Reduce motion")
                    .changed()
                {
                    theme::set_reduce_motion(&ctx, self.reduce_motion);
                }
            });
        });
    }

    /// The project notes (missing world, read or write errors) with Dismiss.
    pub(in crate::app) fn notes_ui(&mut self, ui: &mut egui::Ui) {
        let mut dismiss = false;
        if !self.project_notes.is_empty() {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    for (error, text) in &self.project_notes {
                        if *error {
                            theme::error(ui, text);
                        } else {
                            theme::warn(ui, text);
                        }
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    dismiss = ui.small_button("Dismiss").clicked();
                });
            });
        }
        if dismiss {
            self.project_notes.clear();
        }
    }
}
