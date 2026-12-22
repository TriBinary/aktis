//! The updater's UI (ADR 0057): the first-start question, the status on Home's banner row
//! and Edit › Updates (in `workspace/menus.rs` and `crate::menu_bar`). The updater itself is
//! `crate::updates`.

use super::*;
use crate::updates::Status;

impl AktisApp {
    /// Takes the updater's news and asks the first-start question on Home.
    pub(in crate::app) fn updates_tick(&mut self, ctx: &egui::Context) {
        self.updates.tick(ctx);
        if let Some(e) = self.updates.failed_swap.take() {
            self.project_notes = vec![(true, fill(tr().update_failed_error, &[("error", &e)]))];
        }
        if self.screen != Screen::Home || !self.updates.should_ask() {
            return;
        }
        let mut answer = None;
        let modal = theme::modal(ctx, egui::Id::unique("check_for_updates")).show(ctx, |ui| {
            ui.set_max_width(360.0);
            ui.heading(tr().check_for_updates);
            ui.weak(tr().aktis_asks_github_once_a_day);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add(theme::primary(tr().check)).clicked() {
                    answer = Some(Some(true));
                }
                if ui.button(tr().dont_check).clicked() {
                    answer = Some(Some(false));
                }
            });
        });
        if modal.should_close() && answer.is_none() {
            // Dismissed: asked again next start.
            answer = Some(None);
        }
        if let Some(check) = answer {
            self.updates.answer(ctx, check);
        }
    }

    /// The update's status on Home's banner row (right to left: drawn before the text it
    /// sits after). Nothing while idle.
    pub(in crate::app) fn updates_status_ui(&mut self, ui: &mut egui::Ui) {
        match self.updates.status().clone() {
            Status::Idle | Status::Checking => {}
            Status::UpToDate => {
                ui.weak(tr().up_to_date);
            }
            Status::Downloading {
                version,
                done,
                total,
            } => {
                let percent = done * 100 / total.max(1);
                ui.weak(fill(
                    tr().downloading_version,
                    &[("version", &version), ("percent", &percent)],
                ));
            }
            Status::Ready { version } => {
                if ui.add(theme::primary(tr().restart_to_update)).clicked() {
                    self.updates.restart(ui.ctx());
                }
                ui.weak(fill(tr().aktis_version, &[("version", &version)]));
            }
            Status::Available {
                version,
                file,
                page,
            } => {
                let target = file
                    .map(|f| f.into_os_string())
                    .or_else(|| (!page.is_empty()).then(|| page.into()));
                if let Some(target) = target
                    && ui.button(tr().open).clicked()
                {
                    crate::updates::open(&target);
                }
                ui.weak(fill(tr().aktis_version_is_out, &[("version", &version)]));
            }
            Status::Failed(error) => {
                theme::warn(ui, fill(tr().update_failed_error, &[("error", &error)]));
            }
        }
    }
}
