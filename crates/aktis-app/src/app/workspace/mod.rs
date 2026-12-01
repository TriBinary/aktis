//! The workspace of the open project: its layout, the fly camera, undo/redo and the menu
//! bar. Video projects have the Animate and Deliver pages (M9 task 7); Image projects keep
//! the earlier layout until the Image workspace (task 8).

mod deliver;
mod file;
mod header;
mod inspector;
mod panels;
mod video;
mod viewport;

pub(in crate::app) use inspector::InspectorTab;

use super::*;

impl AktisApp {
    /// The workspace: menu bar and header, then the page. Video › Animate: timeline, transport
    /// bar, Project panel with Camera moves, Inspector, viewport. Video › Deliver: see
    /// `deliver.rs`. Image (until task 8): the timeline and render queue tabs, Project panel,
    /// Inspector, viewport.
    pub(in crate::app) fn workspace_ui(&mut self, ui: &mut egui::Ui) {
        self.edit_shortcuts(ui.ctx());
        self.play_shortcut(ui.ctx());
        self.tick_playback(ui.ctx());
        egui::Panel::top("menu").show(ui, |ui| self.menu_ui(ui));
        egui::Panel::top("header").show(ui, |ui| self.header_ui(ui));
        let video = self.mode == ProjectMode::Video;
        if video && self.video_page == VideoPage::Deliver {
            self.deliver_ui(ui);
        } else {
            self.animate_ui(ui, video);
        }
        self.orbit_ui(ui.ctx());
        self.queue_add_ui(ui.ctx());
        // An edit becomes one undo step once it's finished: no mouse button held, no text
        // field being typed in.
        let ctx = ui.ctx();
        let settled = !ctx.input(|i| i.pointer.any_down()) && !ctx.egui_wants_keyboard_input();
        self.history
            .observe(&self.scene, &self.timeline, self.canvas, settled);
    }

    /// Video › Animate, or an Image project's layout until task 8.
    fn animate_ui(&mut self, ui: &mut egui::Ui, video: bool) {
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
        if video {
            egui::Panel::bottom("transport")
                .resizable(false)
                .show(ui, |ui| self.transport_ui(ui));
        }
        egui::Panel::left("project").show(ui, |ui| {
            let job = self.job_active();
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_enabled_ui(!job, |ui| self.project_ui(ui));
                if video {
                    ui.separator();
                    self.camera_moves_ui(ui);
                }
            });
        });
        egui::Panel::right("settings").show(ui, |ui| {
            self.inspector_ui(ui);
        });
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| self.viewport_ui(ui));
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
            self.history
                .redo(&mut self.scene, &mut self.timeline, &mut self.canvas)
        } else {
            self.history
                .undo(&mut self.scene, &mut self.timeline, &mut self.canvas)
        };
        if changed {
            self.camera_override = CameraOverride::default();
            self.playhead = animate::snap(
                &self.timeline,
                self.playhead.clamp(0.0, self.timeline.duration),
            );
        }
    }
    /// The menu bar and the project notes under it.
    pub(in crate::app) fn menu_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                let item = |ui: &mut egui::Ui, label: &str, shortcut: &egui::KeyboardShortcut| {
                    ui.add(egui::Button::new(label).shortcut_text(ctx.format_shortcut(shortcut)))
                        .clicked()
                };
                if ui
                    .button("Home")
                    .on_hover_text("Shows the recent projects; this project stays open.")
                    .clicked()
                {
                    self.screen = Screen::Home;
                }
                ui.separator();
                if item(ui, "New…", &SHORTCUT_NEW) {
                    self.open_new_project(self.mode);
                }
                if item(ui, "Open…", &SHORTCUT_OPEN) {
                    self.request_replace(ReplaceProject::Open);
                }
                if ui
                    .button("Open Project File…")
                    .on_hover_text(
                        "Opens a project file: an older single-file project (.aktis.toml), \
                         or the project.aktis.toml inside a project folder.",
                    )
                    .clicked()
                {
                    self.request_replace(ReplaceProject::OpenFile);
                }
                ui.separator();
                if item(ui, "Save", &SHORTCUT_SAVE) {
                    self.save_project();
                }
                if item(ui, "Save As…", &SHORTCUT_SAVE_AS) {
                    self.save_project_as();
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
                let can_undo = self
                    .history
                    .can_undo(&self.scene, &self.timeline, self.canvas);
                let can_redo = self
                    .history
                    .can_redo(&self.scene, &self.timeline, self.canvas);
                if item(ui, can_undo, "Undo", &SHORTCUT_UNDO) {
                    self.undo_redo(false);
                }
                if item(ui, can_redo, "Redo", &SHORTCUT_REDO) {
                    self.undo_redo(true);
                }
            });
        });
        self.notes_ui(ui);
    }

    /// The project notes (missing world, read or write errors) with Dismiss.
    pub(in crate::app) fn notes_ui(&mut self, ui: &mut egui::Ui) {
        let mut dismiss = false;
        if !self.project_notes.is_empty() {
            for (error, text) in &self.project_notes {
                let color = if *error {
                    egui::Color32::from_rgb(255, 120, 120)
                } else {
                    ui.visuals().warn_fg_color
                };
                ui.colored_label(color, text);
            }
            dismiss = ui.small_button("Dismiss").clicked();
            ui.add_space(2.0);
        }
        if dismiss {
            self.project_notes.clear();
        }
    }
}
