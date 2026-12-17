//! The native macOS menu bar (M23 task 6): File, Edit and Window live in the system menu
//! bar there, with an Aktis app menu, instead of in the workspace bar. Other systems keep
//! the in-window menus (`app/workspace/mod.rs`) and get a [`MenuBar`] that does nothing.
//!
//! Both kinds of menu name what was chosen with a [`MenuAction`], which the app runs in one
//! place. Each frame the app hands the bar a [`MenuState`] (greyed items, check marks, pane
//! titles); the bar changes only what differs and is rebuilt when the language changes.
//! Behaviour: `docs/subsystems/app.md` → "Menus".

use crate::layout::Pane;
use crate::strings::Lang;

/// Whether File, Edit and Window are in the system menu bar (macOS) rather than the window.
pub(crate) const NATIVE: bool = cfg!(target_os = "macos");

/// A menu item, from either kind of menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuAction {
    /// File › Home.
    Home,
    /// File › New….
    New,
    /// File › Open….
    Open,
    /// File › Open File….
    OpenFile,
    /// File › Open Structure….
    OpenStructure,
    /// File › Save.
    Save,
    /// File › Save As….
    SaveAs,
    /// File › Copy Settings From….
    CopySettings,
    /// File › Save as Template….
    SaveTemplate,
    /// Edit › Undo.
    Undo,
    /// Edit › Redo.
    Redo,
    /// Edit › Reduce motion (toggles).
    ReduceMotion,
    /// Edit › Language › a language.
    Lang(Lang),
    /// Edit › Updates › Check Now (ADR 0057).
    CheckUpdates,
    /// Edit › Updates › Check automatically (toggles).
    AutoUpdates,
    /// Edit › Updates › Beta versions (toggles).
    BetaUpdates,
    /// Edit › Updates › Restart to Update.
    RestartToUpdate,
    /// Window › a pane (toggles).
    Pane(Pane),
    /// Window › Reset Layout.
    ResetLayout,
    /// Aktis › Quit Aktis: closes the window, so unsaved changes and a running queue are
    /// asked about as for the window's close button. Only in the macOS menu bar.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Quit,
}

/// What the menus show this frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MenuState {
    /// A workspace is shown (not Home).
    pub workspace: bool,
    /// A text field is being typed in: Undo and Redo go to it.
    pub typing: bool,
    /// The project has something to undo.
    pub can_undo: bool,
    /// The project has something to redo.
    pub can_redo: bool,
    /// Edit › Reduce motion is on.
    pub reduce_motion: bool,
    /// The UI's language.
    pub lang: Lang,
    /// This build checks for updates: Edit › Updates works.
    pub updates: bool,
    /// Edit › Updates › Check automatically is on.
    pub auto_updates: bool,
    /// Edit › Updates › Beta versions is on.
    pub beta_updates: bool,
    /// An update is ready: Restart to Update works.
    pub update_ready: bool,
    /// The workspace is docked (Image, or Video › Animate): the Window menu works.
    pub docked: bool,
    /// The closable panes with their titles and whether each is open.
    pub panes: Vec<(Pane, &'static str, bool)>,
}

impl MenuState {
    /// Whether `action` can be chosen. File's New, Open and Save work on Home too, as their
    /// shortcuts always have.
    pub fn enabled(&self, action: MenuAction) -> bool {
        use MenuAction::*;
        match action {
            Home | OpenStructure | CopySettings | SaveTemplate => self.workspace,
            Undo => self.typing || (self.workspace && self.can_undo),
            Redo => self.typing || (self.workspace && self.can_redo),
            Pane(_) | ResetLayout => self.workspace && self.docked,
            CheckUpdates | AutoUpdates | BetaUpdates => self.updates,
            RestartToUpdate => self.update_ready,
            New | Open | OpenFile | Save | SaveAs | ReduceMotion | Lang(_) | Quit => true,
        }
    }
}

#[cfg(target_os = "macos")]
pub(crate) use macos::MenuBar;

/// The menu bar on systems without a native one: nothing.
#[cfg(not(target_os = "macos"))]
pub(crate) struct MenuBar;

#[cfg(not(target_os = "macos"))]
impl MenuBar {
    /// Nothing to build.
    pub fn new(_ctx: &egui::Context) -> Self {
        Self
    }

    /// Nothing to show.
    pub fn sync(&mut self, _state: &MenuState) {}

    /// Never anything chosen.
    pub fn take_actions(&mut self) -> Vec<MenuAction> {
        Vec::new()
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::sync::{Arc, Mutex};

    use muda::accelerator::{Accelerator, Code, Modifiers};
    use muda::{
        AboutMetadataBuilder, CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem,
        Submenu,
    };

    use super::{MenuAction, MenuState};
    use crate::strings::{Lang, fill};

    /// Chosen items' IDs, waiting for the next frame.
    static CHOSEN: Mutex<Vec<MenuId>> = Mutex::new(Vec::new());

    /// The system menu bar and the items it changes.
    pub(crate) struct MenuBar {
        /// The menu bar; replaced when the language changes.
        menu: Menu,
        /// Items with a fixed text, greyed as [`MenuState::enabled`] says.
        items: Vec<(MenuItem, MenuAction)>,
        /// Check items: Reduce motion, the languages and the panes.
        checks: Vec<(CheckMenuItem, MenuAction)>,
        /// What the bar shows; `None` until the first sync.
        shown: Option<MenuState>,
    }

    impl MenuBar {
        /// Builds the bar in the current language and installs it; chosen items wake `ctx`.
        pub fn new(ctx: &egui::Context) -> Self {
            let ctx = ctx.clone();
            MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
                if let Ok(mut chosen) = CHOSEN.lock() {
                    chosen.push(event.id);
                }
                ctx.request_repaint();
            })));
            let mut bar = Self {
                menu: Menu::new(),
                items: Vec::new(),
                checks: Vec::new(),
                shown: None,
            };
            bar.build(crate::strings::lang());
            bar
        }

        /// Shows `state`: rebuilds for a new language, else changes only what differs.
        pub fn sync(&mut self, state: &MenuState) {
            if self.shown.as_ref() == Some(state) {
                return;
            }
            let rebuild = self.shown.as_ref().is_some_and(|shown| {
                shown.lang != state.lang || shown.panes.len() != state.panes.len()
            });
            if rebuild {
                self.build(state.lang);
                self.shown = None;
            }
            for (item, action) in &self.items {
                let enabled = state.enabled(*action);
                if self
                    .shown
                    .as_ref()
                    .is_none_or(|s| s.enabled(*action) != enabled)
                {
                    item.set_enabled(enabled);
                }
            }
            for (item, action) in &self.checks {
                let checked = match action {
                    MenuAction::ReduceMotion => state.reduce_motion,
                    MenuAction::Lang(lang) => state.lang == *lang,
                    MenuAction::AutoUpdates => state.auto_updates,
                    MenuAction::BetaUpdates => state.beta_updates,
                    MenuAction::Pane(pane) => {
                        state.panes.iter().any(|(p, _, open)| p == pane && *open)
                    }
                    _ => false,
                };
                if item.is_checked() != checked {
                    item.set_checked(checked);
                }
                let enabled = state.enabled(*action);
                if item.is_enabled() != enabled {
                    item.set_enabled(enabled);
                }
                if let MenuAction::Pane(pane) = action
                    && let Some((_, title, _)) = state.panes.iter().find(|(p, ..)| p == pane)
                    && item.text() != *title
                {
                    item.set_text(title);
                }
            }
            self.shown = Some(state.clone());
        }

        /// The items chosen since the last call, oldest first.
        pub fn take_actions(&mut self) -> Vec<MenuAction> {
            let ids = CHOSEN
                .lock()
                .map(|mut c| std::mem::take(&mut *c))
                .unwrap_or_default();
            ids.iter()
                .filter_map(|id| {
                    self.items
                        .iter()
                        .map(|(item, action)| (item.id(), *action))
                        .chain(
                            self.checks
                                .iter()
                                .map(|(item, action)| (item.id(), *action)),
                        )
                        .find(|(item_id, _)| *item_id == id)
                        .map(|(_, action)| action)
                })
                .collect()
        }

        /// Builds every menu in `lang`'s words and installs the bar. The panes start
        /// unnamed; the next sync names them.
        fn build(&mut self, lang: Lang) {
            let t = lang.strings();
            self.items.clear();
            self.checks.clear();
            let cmd = |code| Some(Accelerator::new(Modifiers::META, code));
            let cmd_shift = |code| Some(Accelerator::new(Modifiers::META | Modifiers::SHIFT, code));
            let mut item = |text: &str, action, accelerator| {
                let item = MenuItem::new(text, true, accelerator);
                self.items.push((item.clone(), action));
                item
            };

            let quit = item(
                &fill(t.quit_name, &[("name", &"Aktis")]),
                MenuAction::Quit,
                cmd(Code::KeyQ),
            );
            let home = item(t.home, MenuAction::Home, None);
            let new = item(t.new_dots, MenuAction::New, cmd(Code::KeyN));
            let open = item(t.open_dots, MenuAction::Open, cmd(Code::KeyO));
            let open_file = item(t.open_file_dots, MenuAction::OpenFile, None);
            let open_structure = item(t.open_structure_dots, MenuAction::OpenStructure, None);
            let save = item(t.save, MenuAction::Save, cmd(Code::KeyS));
            let save_as = item(t.save_as_dots, MenuAction::SaveAs, cmd_shift(Code::KeyS));
            let copy_settings = item(t.copy_settings_from_dots, MenuAction::CopySettings, None);
            let save_template = item(t.save_as_template_dots, MenuAction::SaveTemplate, None);
            let undo = item(t.undo, MenuAction::Undo, cmd(Code::KeyZ));
            let redo = item(t.redo, MenuAction::Redo, cmd_shift(Code::KeyZ));
            let reset_layout = item(t.reset_layout, MenuAction::ResetLayout, None);
            let check_now = item(t.check_now, MenuAction::CheckUpdates, None);
            let restart = item(t.restart_to_update_2, MenuAction::RestartToUpdate, None);

            let mut check = |text: &str, action| {
                let item = CheckMenuItem::new(text, true, false, None);
                self.checks.push((item.clone(), action));
                item
            };
            let reduce_motion = check(t.reduce_motion, MenuAction::ReduceMotion);
            let auto_updates = check(t.check_automatically, MenuAction::AutoUpdates);
            let beta_updates = check(t.beta_versions, MenuAction::BetaUpdates);
            let langs: Vec<CheckMenuItem> = Lang::ALL
                .into_iter()
                .map(|l| check(l.name(), MenuAction::Lang(l)))
                .collect();
            let panes: Vec<CheckMenuItem> = crate::layout::Pane::ALL
                .into_iter()
                .filter(|p| p.closable())
                .map(|p| check("", MenuAction::Pane(p)))
                .collect();

            let sep = PredefinedMenuItem::separator;
            let about = PredefinedMenuItem::about(
                Some(&fill(t.about_name, &[("name", &"Aktis")])),
                Some(
                    AboutMetadataBuilder::new()
                        .name(Some("Aktis"))
                        .version(Some(env!("CARGO_PKG_VERSION")))
                        .build(),
                ),
            );
            let hide = PredefinedMenuItem::hide(Some(&fill(t.hide_name, &[("name", &"Aktis")])));
            let hide_others = PredefinedMenuItem::hide_others(Some(t.hide_others));
            let show_all = PredefinedMenuItem::show_all(Some(t.show_all));
            let minimize = PredefinedMenuItem::minimize(Some(t.minimize));

            let app_menu = Submenu::new("Aktis", true);
            let file = Submenu::new(t.file, true);
            let edit = Submenu::new(t.edit, true);
            let language = Submenu::new(t.language, true);
            let updates = Submenu::new(t.updates, true);
            let window = Submenu::new(t.window, true);
            let built = (|| -> muda::Result<()> {
                app_menu.append_items(&[
                    &about,
                    &sep(),
                    &hide,
                    &hide_others,
                    &show_all,
                    &sep(),
                    &quit,
                ])?;
                file.append_items(&[
                    &home,
                    &sep(),
                    &new,
                    &open,
                    &open_file,
                    &open_structure,
                    &sep(),
                    &save,
                    &save_as,
                    &copy_settings,
                    &save_template,
                ])?;
                for l in &langs {
                    language.append(l)?;
                }
                updates.append_items(&[
                    &check_now,
                    &sep(),
                    &auto_updates,
                    &beta_updates,
                    &sep(),
                    &restart,
                ])?;
                edit.append_items(&[&undo, &redo, &sep(), &reduce_motion, &language, &updates])?;
                window.append_items(&[&minimize, &sep()])?;
                for p in &panes {
                    window.append(p)?;
                }
                window.append_items(&[&sep(), &reset_layout])?;
                let menu = Menu::new();
                menu.append_items(&[&app_menu, &file, &edit, &window])?;
                menu.init_for_nsapp();
                window.set_as_windows_menu_for_nsapp();
                self.menu = menu;
                Ok(())
            })();
            if let Err(e) = built {
                log::warn!("menu bar: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_greys_what_needs_a_workspace() {
        let home = MenuState::default();
        for action in [
            MenuAction::Home,
            MenuAction::OpenStructure,
            MenuAction::CopySettings,
            MenuAction::SaveTemplate,
            MenuAction::Undo,
            MenuAction::Redo,
            MenuAction::Pane(Pane::Project),
            MenuAction::ResetLayout,
            MenuAction::CheckUpdates,
            MenuAction::AutoUpdates,
            MenuAction::RestartToUpdate,
        ] {
            assert!(!home.enabled(action), "{action:?}");
        }
        for action in [
            MenuAction::New,
            MenuAction::Open,
            MenuAction::Save,
            MenuAction::SaveAs,
            MenuAction::ReduceMotion,
            MenuAction::Lang(Lang::En),
            MenuAction::Quit,
        ] {
            assert!(home.enabled(action), "{action:?}");
        }
    }

    #[test]
    fn typing_keeps_undo_for_the_text_field() {
        let state = MenuState {
            typing: true,
            ..MenuState::default()
        };
        assert!(state.enabled(MenuAction::Undo));
        assert!(state.enabled(MenuAction::Redo));
        let workspace = MenuState {
            workspace: true,
            can_undo: true,
            ..MenuState::default()
        };
        assert!(workspace.enabled(MenuAction::Undo));
        assert!(!workspace.enabled(MenuAction::Redo));
        assert!(!workspace.enabled(MenuAction::ResetLayout));
    }
}
