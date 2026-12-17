//! The workspace of the open project: its layout, the fly camera, undo/redo and the menu
//! bar. Video projects have the Animate and Deliver pages (M9 task 7), Image projects the
//! Image workspace (task 8).

mod deliver;
mod dock;
mod file;
mod header;
mod image;
mod inspector;
mod materials;
mod menus;
mod panels;
mod video;
mod viewport;

pub(in crate::app) use image::ImageState;
pub(in crate::app) use inspector::InspectorTab;
pub(in crate::app) use inspector::props::PropsState;
pub(in crate::app) use materials::MaterialsState;

use super::*;
use crate::strings::tr;
use crate::{framing, iso};
use aktis_scene::Projection;
use aktis_scene::timeline::Property;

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

    /// Video › Animate: the transport bar under the docked panes (Project, Camera moves,
    /// Inspector, Timeline, viewport; `dock.rs`).
    fn animate_ui(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("transport")
            .resizable(false)
            .show(ui, |ui| self.transport_ui(ui));
        self.pack_options_panel(ui);
        self.dock_ui(ui);
    }

    /// Right-drag look: hides and grabs the cursor for the drag and turns the camera by raw
    /// mouse motion (which keeps coming while the cursor is held still), then shows the cursor
    /// again where the drag started. With `orbit` (an orthographic camera) it orbits round
    /// the block in the middle of the view instead of turning in place. Returns whether the
    /// camera is being turned.
    pub(in crate::app) fn mouse_look(
        &mut self,
        ctx: &egui::Context,
        response: &egui::Response,
        orbit: bool,
    ) -> bool {
        if self.look_anchor.is_none() && response.drag_started_by(egui::PointerButton::Secondary) {
            let anchor = ctx
                .input(|i| i.pointer.press_origin())
                .or_else(|| response.interact_pointer_pos());
            if let Some(anchor) = anchor {
                self.look_anchor = Some(anchor);
                self.orbit_pivot = orbit.then(|| {
                    let grid = self.session.world.as_ref().map(|w| &*w.blocks.grid);
                    iso::target(grid, &self.shown_scene().camera)
                });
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
            let pivot = self.orbit_pivot;
            self.fly_camera(|fly, camera| match pivot {
                Some(pivot) => fly.orbit(camera, pivot, motion),
                None => fly.look(camera, motion),
            });
        }
        if !still_down {
            self.look_anchor = None;
            self.orbit_pivot = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(egui::CursorGrab::None));
            ctx.send_viewport_cmd(egui::ViewportCommand::CursorPosition(anchor));
            ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(true));
        }
        true
    }
    /// The viewport's view keys: F frames the loaded area, 1–4 the isometric corners, 5 the
    /// top-down map view. Each is one edit (undo step), keyed where the camera's tracks are
    /// on, like the Camera tab's buttons. `size` is the image size, for its aspect.
    pub(in crate::app) fn view_key(&mut self, key: ViewKey, size: (u32, u32)) {
        let shown = self.shown_scene();
        let grid = self.session.world.as_ref().map(|w| &*w.blocks.grid);
        let camera = match key {
            ViewKey::Frame => {
                let Some(grid) = grid else { return };
                let (lo, hi) = framing::area(grid);
                framing::frame(&shown.camera, lo, hi, size.0 as f32 / size.1.max(1) as f32)
            }
            ViewKey::Corner(corner) => {
                iso::preset(&shown.camera, corner, iso::target(grid, &shown.camera))
            }
            ViewKey::TopDown => iso::top_down(&shown.camera, iso::target(grid, &shown.camera)),
        };
        self.set_shown_camera(camera);
    }

    /// Makes `camera` the shown camera as one edit, the way the Camera tab does: keyed
    /// values at the playhead, the rest (projection included) on the base scene.
    pub(in crate::app) fn set_shown_camera(&mut self, camera: Camera) {
        let shown_before = self.shown_scene();
        let mut edit = shown_before.clone();
        edit.camera = camera;
        if edit.camera.projection != shown_before.camera.projection {
            self.scene.camera.projection = edit.camera.projection;
        }
        animate::route_unkeyed(&mut self.scene, &edit);
        animate::route_edit(
            &mut self.timeline,
            &mut self.scene,
            &shown_before,
            &edit,
            self.playhead,
        );
        self.camera_override = CameraOverride::default();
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
                    dismiss = ui.small_button(tr().dismiss).clicked();
                });
            });
        }
        if dismiss {
            self.project_notes.clear();
        }
    }
}

/// A viewport key that jumps the camera to a view ([`AktisApp::view_key`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum ViewKey {
    /// F: frame the loaded area.
    Frame,
    /// 1–4: an isometric corner (in `iso::Corner::ALL` order).
    Corner(iso::Corner),
    /// 5: straight down, north at the top.
    TopDown,
}

impl ViewKey {
    /// The view key pressed this frame without modifiers, if any.
    pub(in crate::app) fn from_input(i: &egui::InputState) -> Option<Self> {
        use egui::Key;
        if !i.modifiers.is_none() {
            return None;
        }
        let corners = [Key::Num1, Key::Num2, Key::Num3, Key::Num4];
        if i.key_pressed(Key::F) {
            return Some(Self::Frame);
        }
        if i.key_pressed(Key::Num5) {
            return Some(Self::TopDown);
        }
        corners
            .iter()
            .zip(iso::Corner::ALL)
            .find(|(k, _)| i.key_pressed(**k))
            .map(|(_, c)| Self::Corner(c))
    }
}

/// Where `cursor` lies on the image window of `camera` shown in `image_rect` at `size`
/// pixels: in half image heights from its centre, x right, y up, lens shift included
/// (as `CameraRig` measures it).
pub(in crate::app) fn image_window(
    cursor: egui::Pos2,
    image_rect: egui::Rect,
    size: (u32, u32),
    camera: &Camera,
) -> glam::Vec2 {
    let ndc = glam::Vec2::new(
        2.0 * (cursor.x - image_rect.left()) / image_rect.width().max(1.0) - 1.0,
        1.0 - 2.0 * (cursor.y - image_rect.top()) / image_rect.height().max(1.0),
    );
    let aspect = size.0 as f32 / size.1.max(1) as f32;
    glam::Vec2::new(ndc.x * aspect, ndc.y) + 2.0 * glam::Vec2::new(camera.shift_x, camera.shift_y)
}
