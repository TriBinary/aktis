//! The File, Edit and Window menus: in the workspace bar, or on macOS in the system menu
//! bar (M23 task 6, `crate::menu_bar`). Both name a [`MenuAction`], run here.

use super::*;
use crate::layout::{self, Pane};
use crate::menu_bar::{MenuAction, MenuState};
use crate::strings::{Lang, tr};

impl AktisApp {
    /// What the menus show this frame.
    pub(in crate::app) fn menu_state(&mut self, ctx: &egui::Context) -> MenuState {
        let workspace = self.screen == Screen::Workspace;
        let mode = self.mode;
        let (can_undo, can_redo) = if workspace {
            let args = (
                &self.scene,
                &self.timeline,
                self.canvas,
                &self.views,
                &self.variants,
            );
            (
                self.history
                    .can_undo(args.0, args.1, args.2, args.3, args.4),
                self.history
                    .can_redo(args.0, args.1, args.2, args.3, args.4),
            )
        } else {
            (false, false)
        };
        let panes = Pane::ALL
            .into_iter()
            .filter(|p| p.closable())
            .map(|p| {
                let open = self.layouts.with(mode, |s| layout::is_open(s, p));
                (p, p.title(mode), open)
            })
            .collect();
        MenuState {
            workspace,
            typing: ctx.egui_wants_keyboard_input(),
            can_undo,
            can_redo,
            reduce_motion: self.reduce_motion,
            lang: crate::strings::lang(),
            updates: self.updates.enabled(),
            auto_updates: self.updates.prefs.check == Some(true),
            beta_updates: self.updates.channel() == aktis_update::Channel::Beta,
            update_ready: self.updates.ready(),
            docked: mode == ProjectMode::Image || self.video_page == VideoPage::Animate,
            panes,
        }
    }

    /// The native menu bar (macOS): shows this frame's state and runs what was chosen.
    /// While a dialog is open only Quit, Reduce motion and Language work, as the dialog
    /// covers the in-window menus elsewhere.
    pub(in crate::app) fn menu_bar_tick(&mut self, ctx: &egui::Context) {
        if !crate::menu_bar::NATIVE {
            return;
        }
        let state = self.menu_state(ctx);
        self.menu_bar.sync(&state);
        let dialog = self.confirm.is_some() || ctx.memory(|m| m.top_modal_layer().is_some());
        for action in self.menu_bar.take_actions() {
            let always = matches!(
                action,
                MenuAction::Quit | MenuAction::ReduceMotion | MenuAction::Lang(_)
            );
            if (always || !dialog) && state.enabled(action) {
                self.run_menu_action(ctx, action, &state, true);
            }
        }
    }

    /// Runs a menu item. `native`: chosen in the system menu bar, whose ⌘Z / ⇧⌘Z reach a
    /// text field being typed in as its own undo and redo.
    pub(in crate::app) fn run_menu_action(
        &mut self,
        ctx: &egui::Context,
        action: MenuAction,
        state: &MenuState,
        native: bool,
    ) {
        match action {
            MenuAction::Home => self.screen = Screen::Home,
            MenuAction::New => self.open_new_project(self.mode),
            MenuAction::Open => self.request_replace(ReplaceProject::Open),
            MenuAction::OpenFile => self.request_replace(ReplaceProject::OpenFile),
            MenuAction::OpenStructure => self.choose_structure(),
            MenuAction::Save => {
                self.save_project();
            }
            MenuAction::SaveAs => {
                self.save_project_as();
            }
            MenuAction::CopySettings => {
                self.copy_settings = Some(crate::copy_settings::Dialog::default());
            }
            MenuAction::SaveTemplate => {
                let name = project_dir::display_name(self.project_path.as_deref());
                self.save_template = Some((name, false));
            }
            MenuAction::Undo | MenuAction::Redo => {
                let redo = action == MenuAction::Redo;
                if native && state.typing {
                    // The menu took the key from the text field: hand it back.
                    let mut modifiers = egui::Modifiers::COMMAND;
                    if redo {
                        modifiers = modifiers.plus(egui::Modifiers::SHIFT);
                    }
                    ctx.input_mut(|i| {
                        i.events.push(egui::Event::Key {
                            key: egui::Key::Z,
                            physical_key: Some(egui::Key::Z),
                            pressed: true,
                            repeat: false,
                            modifiers,
                        });
                    });
                } else if !ctx.input(|i| i.pointer.any_down()) {
                    self.undo_redo(redo);
                }
            }
            MenuAction::ReduceMotion => {
                self.reduce_motion = !self.reduce_motion;
                theme::set_reduce_motion(ctx, self.reduce_motion);
            }
            MenuAction::Lang(lang) => crate::strings::set_lang(lang),
            MenuAction::CheckUpdates => self.updates.check_now(ctx),
            MenuAction::AutoUpdates => {
                self.updates.set_automatic(ctx, !state.auto_updates);
            }
            MenuAction::BetaUpdates => self.updates.set_beta(!state.beta_updates),
            MenuAction::RestartToUpdate => self.updates.restart(ctx),
            MenuAction::Pane(pane) => {
                self.layouts.with(self.mode, |s| {
                    if layout::is_open(s, pane) {
                        if let Some(path) = s.find_tab(&pane) {
                            s.remove_tab(path);
                        }
                    } else {
                        layout::reopen(s, pane);
                    }
                });
            }
            MenuAction::ResetLayout => self.layouts.reset(self.mode),
            MenuAction::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        }
    }

    /// The File, Edit and Window menus in the workspace bar (not on macOS, where they're in
    /// the system menu bar). Plain menu buttons, frameless like a menu bar's: a `MenuBar`
    /// would take the whole row of the workspace bar.
    pub(in crate::app) fn menus_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let state = self.menu_state(&ctx);
        let mut chosen = None;
        let item = |ui: &mut egui::Ui,
                    chosen: &mut Option<MenuAction>,
                    action: MenuAction,
                    label: &str,
                    shortcut: Option<&egui::KeyboardShortcut>| {
            let mut button = egui::Button::new(label);
            if let Some(shortcut) = shortcut {
                button = button.shortcut_text(ctx.format_shortcut(shortcut));
            }
            if ui.add_enabled(state.enabled(action), button).clicked() {
                *chosen = Some(action);
            }
        };
        ui.scope(|ui| {
            ui.visuals_mut().button_frame = false;
            ui.menu_button(tr().file, |ui| {
                let c = &mut chosen;
                item(ui, c, MenuAction::Home, tr().home, None);
                ui.separator();
                item(ui, c, MenuAction::New, tr().new_dots, Some(&SHORTCUT_NEW));
                item(
                    ui,
                    c,
                    MenuAction::Open,
                    tr().open_dots,
                    Some(&SHORTCUT_OPEN),
                );
                item(ui, c, MenuAction::OpenFile, tr().open_file_dots, None);
                item(
                    ui,
                    c,
                    MenuAction::OpenStructure,
                    tr().open_structure_dots,
                    None,
                );
                ui.separator();
                item(ui, c, MenuAction::Save, tr().save, Some(&SHORTCUT_SAVE));
                item(
                    ui,
                    c,
                    MenuAction::SaveAs,
                    tr().save_as_dots,
                    Some(&SHORTCUT_SAVE_AS),
                );
                item(
                    ui,
                    c,
                    MenuAction::CopySettings,
                    tr().copy_settings_from_dots,
                    None,
                );
                item(
                    ui,
                    c,
                    MenuAction::SaveTemplate,
                    tr().save_as_template_dots,
                    None,
                );
            });
            ui.menu_button(tr().edit, |ui| {
                let c = &mut chosen;
                item(ui, c, MenuAction::Undo, tr().undo, Some(&SHORTCUT_UNDO));
                item(ui, c, MenuAction::Redo, tr().redo, Some(&SHORTCUT_REDO));
                ui.separator();
                let mut on = state.reduce_motion;
                if ui.checkbox(&mut on, tr().reduce_motion).changed() {
                    *c = Some(MenuAction::ReduceMotion);
                }
                ui.menu_button(tr().language, |ui| {
                    for lang in Lang::ALL {
                        if ui.radio(state.lang == lang, lang.name()).clicked() {
                            *c = Some(MenuAction::Lang(lang));
                        }
                    }
                });
                ui.add_enabled_ui(state.updates, |ui| {
                    ui.menu_button(tr().updates, |ui| {
                        item(ui, c, MenuAction::CheckUpdates, tr().check_now, None);
                        ui.separator();
                        let mut on = state.auto_updates;
                        if ui.checkbox(&mut on, tr().check_automatically).changed() {
                            *c = Some(MenuAction::AutoUpdates);
                        }
                        let mut on = state.beta_updates;
                        if ui.checkbox(&mut on, tr().beta_versions).changed() {
                            *c = Some(MenuAction::BetaUpdates);
                        }
                        ui.separator();
                        item(
                            ui,
                            c,
                            MenuAction::RestartToUpdate,
                            tr().restart_to_update_2,
                            None,
                        );
                    });
                });
            });
            // Only the Image workspace and Video › Animate are docked.
            ui.add_enabled_ui(state.docked, |ui| {
                ui.menu_button(tr().window, |ui| {
                    for (pane, title, open) in &state.panes {
                        let mut open = *open;
                        if ui.checkbox(&mut open, *title).clicked() {
                            chosen = Some(MenuAction::Pane(*pane));
                        }
                    }
                    ui.separator();
                    if ui.button(tr().reset_layout).clicked() {
                        chosen = Some(MenuAction::ResetLayout);
                        ui.close();
                    }
                });
            });
        });
        if let Some(action) = chosen {
            self.run_menu_action(&ctx, action, &state, false);
        }
    }
}
