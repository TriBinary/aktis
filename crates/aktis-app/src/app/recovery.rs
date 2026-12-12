//! Autosave, the quit prompt and recovery in the app (M9 task 9, ADR 0022). The timing and
//! files are `crate::autosave`.

use crate::strings::{fill, tr};
use std::time::{Instant, SystemTime};

use super::*;
use crate::autosave;

/// An autosave waiting for Recover / Discard.
pub(super) struct Recovery {
    /// The autosave file.
    path: PathBuf,
    /// What it holds.
    state: ProjectFile,
    /// When it was written.
    saved: SystemTime,
}

impl AktisApp {
    /// Once per frame: writes the autosave when it's due (not while a recovery waits for an
    /// answer, so the autosave being offered isn't overwritten).
    pub(super) fn autosave_tick(&mut self) {
        if self.recovery.is_some() {
            return;
        }
        let Some(path) = autosave::path_for(self.project_path.as_deref()) else {
            return;
        };
        let dirty = self.has_unsaved_changes();
        let mut autosaver = std::mem::take(&mut self.autosaver);
        let due = autosaver.check(dirty, Instant::now(), || self.project_snapshot());
        self.autosaver = autosaver;
        if let Some(state) = due {
            match autosave::write(&path, &state) {
                Ok(()) => log::info!("autosaved to {}", path.display()),
                Err(e) => log::warn!("autosave: {e:#}"),
            }
        }
    }

    /// Deletes the open project's autosave (Save, Don't Save, Discard) and restarts the timer.
    pub(super) fn discard_autosave(&mut self) {
        if let Some(path) = autosave::path_for(self.project_path.as_deref()) {
            autosave::remove(&path);
        }
        self.autosaver.reset();
    }

    /// An untitled project with the defaults (the world on screen stays).
    pub(super) fn reset_untitled(&mut self) {
        self.project_path = None;
        self.project_baseline = None;
        self.world_override = None;
        self.mode = ProjectMode::Video;
        self.views.clear();
        self.variants.clear();
        self.scene = Scene::default();
        self.timeline = Timeline::default();
        self.output = OutputSettings::default();
        self.canvas = Canvas::default();
        self.playhead = 0.0;
        self.camera_override = CameraOverride::default();
        self.history.reset(
            &self.scene,
            &self.timeline,
            self.canvas,
            &self.views,
            &self.variants,
        );
        self.reset_view_pictures(None);
    }

    /// Offers the autosave of the project whose file is `file` (`None` = untitled) when it's
    /// newer than the file.
    pub(super) fn offer_recovery(&mut self, file: Option<&Path>) {
        self.recovery = autosave::recovery(file).map(|(path, state, saved)| {
            log::info!("offering to recover {}", path.display());
            Recovery { path, state, saved }
        });
    }

    /// "Recover unsaved changes?" (Recover / Discard).
    pub(super) fn recovery_ui(&mut self, ctx: &egui::Context) {
        let Some(recovery) = &self.recovery else {
            return;
        };
        let name = project_dir::display_name(self.project_path.as_deref());
        let when = autosave::when(recovery.saved);
        let mut answer = None;
        theme::modal(ctx, egui::Id::unique("recover_autosave")).show(ctx, |ui| {
            ui.set_max_width(400.0);
            ui.heading(tr().recover_unsaved_changes);
            ui.weak(fill(tr().autosaved, &[("name", &name), ("when", &when)]));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add(theme::primary(tr().recover)).clicked() {
                    answer = Some(true);
                }
                if ui.button(tr().discard).clicked() {
                    answer = Some(false);
                }
            });
        });
        let Some(recover) = answer else { return };
        let recovery = self.recovery.take().expect("checked");
        if recover {
            log::info!("recovering {}", recovery.path.display());
            // The file stays the baseline, so the recovered changes show as unsaved.
            let baseline = self.project_baseline.clone();
            let path = self.project_path.clone();
            self.apply_project(recovery.state, path, true);
            self.project_baseline = baseline;
        } else {
            log::info!("discarding {}", recovery.path.display());
            autosave::remove(&recovery.path);
        }
    }

    /// Quitting with unsaved changes: "Save changes to … before quitting?" (Save / Don't
    /// Save / Cancel). The render queue's own question comes first.
    pub(super) fn quit_unsaved_ui(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested())
            && !self.allow_close
            && !self.queue_running
            && !self.quit_confirm
            && (self.has_unsaved_changes() || self.any_back_unsaved())
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            // A back project with changes comes to the front to be asked about.
            if !self.has_unsaved_changes() {
                self.front_next_unsaved();
            }
            self.quit_unsaved = true;
        }
        if !self.quit_unsaved {
            return;
        }
        let name = project_dir::display_name(self.project_path.as_deref());
        let mut answer = None;
        let modal = theme::modal(ctx, egui::Id::unique("quit_unsaved")).show(ctx, |ui| {
            ui.set_max_width(380.0);
            ui.heading(fill(tr().save_changes_to, &[("name", &name)]));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add(theme::primary(tr().save)).clicked() {
                    answer = Some(Some(true));
                }
                if ui.button(tr().don_t_save).clicked() {
                    answer = Some(Some(false));
                }
                if ui.button(tr().cancel).clicked() {
                    answer = Some(None);
                }
            });
        });
        if modal.should_close() && answer.is_none() {
            answer = Some(None);
        }
        let Some(choice) = answer else { return };
        self.quit_unsaved = false;
        let quit = match choice {
            Some(true) => self.save_project(),
            Some(false) => {
                self.discard_autosave();
                true
            }
            None => false,
        };
        // Then each other open project with changes, one at a time.
        if quit && self.front_next_unsaved() {
            self.quit_unsaved = true;
            return;
        }
        if quit {
            self.allow_close = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}
