//! The Home screen (M9 task 4, ADR 0022): New Image / New Video / Open…, the recent projects
//! as a grid or list with thumbnails, search, a mode filter and sort, each project's menu
//! (Open, Reveal, Duplicate, Rename, Remove from recents, Move to Trash, Locate…), dropping
//! a project on the window, and the Minecraft library page (`library.rs`).

mod library;
mod new_project;

pub(in crate::app) use new_project::NewProjectDialog;

use std::collections::HashMap;
use std::time::SystemTime;

use super::*;
use crate::recent::{Filter, Sort};

/// Recents per row in the grid are as wide as this (points).
const CARD_WIDTH: f32 = 216.0;
/// Thumbnails decoded per frame at most (the rest come on later frames).
const THUMBS_PER_FRAME: usize = 4;

/// Grid of cards or a compact list (saved).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::app) enum HomeView {
    /// Cards with large thumbnails.
    #[default]
    Grid,
    /// One row per project.
    List,
}

/// Home's saved choices.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(in crate::app) struct HomePrefs {
    /// Grid or list.
    pub(in crate::app) view: HomeView,
    /// Order of the recents.
    pub(in crate::app) sort: Sort,
}

/// Which page of Home is shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Page {
    #[default]
    Projects,
    Library,
}

/// A decoded `thumbnail.png`, kept until the file changes.
struct Thumb {
    modified: Option<SystemTime>,
    texture: Option<egui::TextureHandle>,
}

/// The Home screen's state (only [`HomePrefs`] is saved).
pub(in crate::app) struct HomeState {
    page: Page,
    filter: Filter,
    view: HomeView,
    thumbs: HashMap<PathBuf, Thumb>,
    /// Rename dialog: the project and the name being typed.
    rename: Option<(PathBuf, String)>,
    /// "Move to the Trash?" for this project.
    trash: Option<PathBuf>,
}

impl HomeState {
    /// Starts from the saved choices.
    pub(in crate::app) fn new(prefs: HomePrefs) -> Self {
        Self {
            page: Page::default(),
            filter: Filter {
                sort: prefs.sort,
                ..Filter::default()
            },
            view: prefs.view,
            thumbs: HashMap::new(),
            rename: None,
            trash: None,
        }
    }

    /// What's saved.
    pub(in crate::app) fn prefs(&self) -> HomePrefs {
        HomePrefs {
            view: self.view,
            sort: self.filter.sort,
        }
    }
}

/// Something done to a recent project from its card or menu.
enum CardAction {
    Open(PathBuf),
    Reveal(PathBuf),
    Duplicate(PathBuf),
    Rename(PathBuf),
    Remove(PathBuf),
    Trash(PathBuf),
    Locate(PathBuf),
}

/// The recent-projects entry for the project at `path` (a project folder or format-1
/// file), read from its file, dated `opened`.
fn read_entry(path: &Path, opened: u64) -> anyhow::Result<RecentProject> {
    let file = project_dir::locate(path)?.file();
    let project = ProjectFile::read(&file)?;
    Ok(RecentProject::new(&file, &project, opened))
}

impl AktisApp {
    /// The Home screen.
    pub(in crate::app) fn home_ui(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("home_nav")
            .resizable(false)
            .exact_size(180.0)
            .show(ui, |ui| self.home_nav_ui(ui));
        match self.home.page {
            Page::Projects => self.projects_ui(ui),
            Page::Library => {
                egui::CentralPanel::default().show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| self.library_ui(ui));
                });
            }
        }
        self.rename_ui(ui.ctx());
        self.trash_ui(ui.ctx());
    }

    fn home_nav_ui(&mut self, ui: &mut egui::Ui) {
        ui.add_space(8.0);
        ui.heading("Aktis");
        ui.add_space(12.0);
        let home = &mut self.home;
        let projects = home.page == Page::Projects;
        for (label, mode) in [
            ("All projects", None),
            ("Image", Some(ProjectMode::Image)),
            ("Video", Some(ProjectMode::Video)),
        ] {
            if ui
                .selectable_label(projects && home.filter.mode == mode, label)
                .clicked()
            {
                home.page = Page::Projects;
                home.filter.mode = mode;
            }
        }
        ui.separator();
        if ui
            .selectable_label(home.page == Page::Library, "Minecraft")
            .on_hover_text("Install folders and the resource and shader packs added to them")
            .clicked()
        {
            home.page = Page::Library;
        }
    }

    /// Whether a project is open in the workspace worth going back to.
    fn has_open_project(&self) -> bool {
        self.project_path.is_some() || self.session.world.is_some() || self.session.load.is_some()
    }

    /// The recent-projects path of the open project, if it has one.
    fn open_recent_path(&self) -> Option<PathBuf> {
        let file = self.project_path.as_deref()?;
        Some(project_dir::root_of(file).unwrap_or(file).to_owned())
    }

    fn projects_ui(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("home_bar").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button("New Image").clicked() {
                    self.open_new_project(ProjectMode::Image);
                }
                if ui.button("New Video").clicked() {
                    self.open_new_project(ProjectMode::Video);
                }
                if ui
                    .button("Open…")
                    .on_hover_text("Open a project folder (Cmd/Ctrl-O)")
                    .clicked()
                {
                    self.request_replace(ReplaceProject::Open);
                }
                if ui
                    .button("Open File…")
                    .on_hover_text(
                        "Open a project file: an older single-file project (.aktis.toml), \
                         or the project.aktis.toml inside a project folder",
                    )
                    .clicked()
                {
                    self.request_replace(ReplaceProject::OpenFile);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let home = &mut self.home;
                    ui.selectable_value(&mut home.view, HomeView::List, "List")
                        .on_hover_text("List");
                    ui.selectable_value(&mut home.view, HomeView::Grid, "Grid")
                        .on_hover_text("Grid");
                    egui::ComboBox::from_id_salt("home_sort")
                        .selected_text(match home.filter.sort {
                            Sort::LastOpened => "Last opened",
                            Sort::Name => "Name",
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut home.filter.sort,
                                Sort::LastOpened,
                                "Last opened",
                            );
                            ui.selectable_value(&mut home.filter.sort, Sort::Name, "Name");
                        });
                    ui.add(
                        egui::TextEdit::singleline(&mut home.filter.query)
                            .hint_text("Search projects…")
                            .desired_width(200.0),
                    );
                });
            });
            ui.add_space(4.0);
        });
        let mut actions = Vec::new();
        egui::CentralPanel::default().show(ui, |ui| {
            self.notes_ui(ui);
            egui::ScrollArea::vertical().show(ui, |ui| {
                if self.has_open_project() {
                    self.continue_ui(ui);
                    ui.add_space(12.0);
                }
                let filtered = self.home.filter
                    != Filter {
                        sort: self.home.filter.sort,
                        ..Filter::default()
                    };
                ui.heading(if filtered {
                    "Matching projects"
                } else {
                    "Recent"
                });
                ui.add_space(6.0);
                self.load_thumbnails(ui.ctx());
                let open = self.open_recent_path();
                let now = recent::now();
                let entries = self.recent.visible(&self.home.filter);
                if entries.is_empty() {
                    ui.weak(if self.recent.list.is_empty() {
                        "No projects yet. Make one with New Image or New Video, or open a project \
                         folder (you can also drop it on the window)."
                    } else {
                        "No recent project matches."
                    });
                }
                let thumbs = &self.home.thumbs;
                let thumb = |e: &RecentProject| {
                    thumbs
                        .get(&e.path)
                        .and_then(|t| t.texture.as_ref())
                        .cloned()
                };
                match self.home.view {
                    HomeView::Grid => {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
                            for e in &entries {
                                let is_open = open.as_deref() == Some(&e.path);
                                card_ui(ui, e, thumb(e), is_open, now, &mut actions);
                            }
                        });
                    }
                    HomeView::List => {
                        egui::Grid::new("home_list")
                            .striped(true)
                            .spacing([14.0, 6.0])
                            .show(ui, |ui| {
                                for e in &entries {
                                    let is_open = open.as_deref() == Some(&e.path);
                                    row_ui(ui, e, thumb(e), is_open, now, &mut actions);
                                }
                            });
                    }
                }
            });
        });
        for action in actions {
            self.card_action(action);
        }
    }

    /// The project open in the workspace, with Continue.
    fn continue_ui(&mut self, ui: &mut egui::Ui) {
        let name = project_dir::display_name(self.project_path.as_deref());
        let mut go = false;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.weak("Open project");
                    ui.label(egui::RichText::new(&name).strong().size(16.0));
                    let mut detail = format!(
                        "{} · {} × {}",
                        self.mode.label(),
                        self.canvas.width,
                        self.canvas.height
                    );
                    if let Some(w) = &self.session.world {
                        detail.push_str(&format!(" · {}", w.name));
                    } else if self.session.load.is_some() {
                        detail.push_str(" · loading…");
                    }
                    if self.has_unsaved_changes() {
                        detail.push_str(" · unsaved changes");
                    }
                    ui.label(detail);
                });
                ui.add_space(24.0);
                go = ui.button("Continue").clicked();
            });
        });
        if go {
            self.screen = Screen::Workspace;
        }
    }

    /// Decodes changed or new thumbnails of the listed projects, a few per frame.
    fn load_thumbnails(&mut self, ctx: &egui::Context) {
        let mut loaded = 0;
        for e in &self.recent.list {
            let file = e.path.join(project_dir::THUMBNAIL);
            let modified = std::fs::metadata(&file).and_then(|m| m.modified()).ok();
            if self
                .home
                .thumbs
                .get(&e.path)
                .is_some_and(|t| t.modified == modified)
            {
                continue;
            }
            if loaded == THUMBS_PER_FRAME {
                ctx.request_repaint();
                break;
            }
            loaded += 1;
            let texture = modified.and_then(|_| match image::open(&file) {
                Ok(img) => {
                    let rgba = img.to_rgba8();
                    let size = [rgba.width() as usize, rgba.height() as usize];
                    let color = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                    Some(ctx.load_texture(
                        format!("thumb:{}", e.path.display()),
                        color,
                        egui::TextureOptions::LINEAR,
                    ))
                }
                Err(err) => {
                    log::warn!("thumbnail {}: {err}", file.display());
                    None
                }
            });
            self.home
                .thumbs
                .insert(e.path.clone(), Thumb { modified, texture });
        }
    }

    fn card_action(&mut self, action: CardAction) {
        let result = match action {
            CardAction::Open(path) => {
                self.request_replace(ReplaceProject::OpenPath(path));
                Ok(())
            }
            CardAction::Reveal(path) => project_dir::reveal(&path),
            CardAction::Duplicate(path) => project_dir::duplicate(&path).and_then(|copy| {
                self.recent.touch(read_entry(&copy, recent::now())?);
                Ok(())
            }),
            CardAction::Rename(path) => {
                self.home.rename = Some((path.clone(), project_dir::stem(&path)));
                Ok(())
            }
            CardAction::Remove(path) => {
                self.recent.remove(&path);
                Ok(())
            }
            CardAction::Trash(path) => {
                self.home.trash = Some(path);
                Ok(())
            }
            CardAction::Locate(path) => self.locate(&path),
        };
        if let Err(e) = result {
            log::error!("{e:#}");
            self.project_notes = vec![(true, format!("{e:#}"))];
        }
    }

    /// Locate…: asks where a missing project went and points its entry there.
    fn locate(&mut self, old: &Path) -> anyhow::Result<()> {
        let mut dialog = rfd::FileDialog::new().set_title("Locate project");
        if let Some(dir) = old.ancestors().skip(1).find(|d| d.is_dir()) {
            dialog = dialog.set_directory(dir);
        }
        let legacy = old
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("toml"));
        let picked = if legacy {
            dialog.add_filter("Aktis project", &["toml"]).pick_file()
        } else {
            dialog.pick_folder()
        };
        let Some(picked) = picked else {
            return Ok(());
        };
        let opened = self
            .recent
            .list
            .iter()
            .find(|e| e.path == old)
            .map_or_else(recent::now, |e| e.opened);
        let entry = read_entry(&picked, opened)?;
        self.recent.replace(old, entry);
        Ok(())
    }

    /// The Rename dialog.
    fn rename_ui(&mut self, ctx: &egui::Context) {
        let Some((path, name)) = &mut self.home.rename else {
            return;
        };
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::unique("rename_project")).show(ctx, |ui| {
            ui.set_max_width(360.0);
            ui.heading("Rename project");
            let edit = ui.add(egui::TextEdit::singleline(name).desired_width(320.0));
            edit.request_focus();
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Rename").clicked() || enter {
                    answer = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    answer = Some(false);
                }
            });
        });
        if modal.should_close() && answer.is_none() {
            answer = Some(false);
        }
        let Some(rename) = answer else { return };
        let (old, name) = (path.clone(), name.trim().to_owned());
        self.home.rename = None;
        if !rename || name.is_empty() {
            return;
        }
        let result = project_dir::rename(&old, &name).and_then(|new| {
            let opened = self
                .recent
                .list
                .iter()
                .find(|e| e.path == old)
                .map_or_else(recent::now, |e| e.opened);
            self.recent.replace(&old, read_entry(&new, opened)?);
            // The open project keeps working under its new name.
            if self.open_recent_path().as_deref() == Some(old.as_path()) {
                self.project_path = Some(project_dir::locate(&new)?.file());
            }
            Ok(())
        });
        if let Err(e) = result {
            log::error!("rename failed: {e:#}");
            self.project_notes = vec![(true, format!("{e:#}"))];
        }
    }

    /// "Move to the Trash?" for a recent project.
    fn trash_ui(&mut self, ctx: &egui::Context) {
        let Some(path) = self.home.trash.clone() else {
            return;
        };
        let name = project_dir::stem(&path);
        let bin = if cfg!(windows) {
            "Recycle Bin"
        } else {
            "Trash"
        };
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::unique("trash_project")).show(ctx, |ui| {
            ui.set_max_width(380.0);
            ui.heading(format!("Move {name} to the {bin}?"));
            ui.label(format!(
                "The whole project, with its renders, goes to the {bin}: {}",
                path.display()
            ));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(format!("Move to {bin}")).clicked() {
                    answer = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    answer = Some(false);
                }
            });
        });
        if modal.should_close() && answer.is_none() {
            answer = Some(false);
        }
        let Some(confirm) = answer else { return };
        self.home.trash = None;
        if !confirm {
            return;
        }
        match project_dir::move_to_trash(&path) {
            Ok(()) => {
                log::info!("moved {} to the {bin}", path.display());
                self.recent.remove(&path);
                self.home.thumbs.remove(&path);
            }
            Err(e) => {
                log::error!("{e:#}");
                self.project_notes = vec![(true, format!("{e:#}"))];
            }
        }
    }

    /// A project dropped on the window opens (asking to save first); while files hover, a
    /// hint covers the window.
    pub(in crate::app) fn drop_ui(&mut self, ctx: &egui::Context) {
        let (hovering, dropped) = ctx.input(|i| {
            (
                !i.raw.hovered_files.is_empty(),
                i.raw
                    .dropped_files
                    .iter()
                    .map(|f| f.path().to_path_buf())
                    .find(|p| !p.as_os_str().is_empty()),
            )
        });
        if hovering {
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("drop_hint"),
            ));
            let rect = ctx.content_rect();
            painter.rect_filled(rect, 0.0, egui::Color32::from_black_alpha(160));
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Drop a project folder or .aktis.toml file to open it",
                egui::FontId::proportional(20.0),
                egui::Color32::WHITE,
            );
        }
        if let Some(path) = dropped {
            self.request_replace(ReplaceProject::OpenPath(path));
        }
    }
}

/// "Image · 3840 × 2160" or "Video · 1920 × 1080 · 30 fps · 0:10".
fn summary(e: &RecentProject) -> String {
    let mut s = format!("{} · {} × {}", e.mode.label(), e.canvas.0, e.canvas.1);
    if let (Some(fps), Some(d)) = (e.fps, e.duration) {
        let secs = d.round() as u64;
        s.push_str(&format!(" · {fps} fps · {}:{:02}", secs / 60, secs % 60));
    }
    s
}

/// The project's menu (card ⋯ button and right-click).
fn menu_ui(ui: &mut egui::Ui, e: &RecentProject, is_open: bool, actions: &mut Vec<CardAction>) {
    let exists = e.exists();
    let mut item = |ui: &mut egui::Ui, enabled: bool, label: &str, action: CardAction| {
        if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
            actions.push(action);
            ui.close();
        }
    };
    let bin = if cfg!(windows) {
        "Move to Recycle Bin…"
    } else {
        "Move to Trash…"
    };
    item(ui, exists, "Open", CardAction::Open(e.path.clone()));
    item(ui, exists, "Reveal", CardAction::Reveal(e.path.clone()));
    item(
        ui,
        exists,
        "Duplicate",
        CardAction::Duplicate(e.path.clone()),
    );
    item(ui, exists, "Rename…", CardAction::Rename(e.path.clone()));
    if !exists {
        item(ui, true, "Locate…", CardAction::Locate(e.path.clone()));
    }
    ui.separator();
    item(
        ui,
        true,
        "Remove from Recents",
        CardAction::Remove(e.path.clone()),
    );
    let response = ui.add_enabled(exists && !is_open, egui::Button::new(bin));
    let response = if is_open {
        response.on_disabled_hover_text("It's the open project.")
    } else {
        response
    };
    if response.clicked() {
        actions.push(CardAction::Trash(e.path.clone()));
        ui.close();
    }
}

/// A thumbnail (or the mode's name in its place) of `size`, clickable.
fn thumb_ui(
    ui: &mut egui::Ui,
    e: &RecentProject,
    texture: Option<egui::TextureHandle>,
    size: egui::Vec2,
) -> egui::Response {
    match texture {
        Some(t) => ui.add(
            egui::Image::new(&t)
                .fit_to_exact_size(size)
                .maintain_aspect_ratio(true)
                .sense(egui::Sense::click()),
        ),
        None => {
            let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
            ui.painter()
                .rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                e.mode.label().to_uppercase(),
                egui::FontId::proportional(13.0),
                ui.visuals().weak_text_color(),
            );
            response
        }
    }
}

/// A grid card: thumbnail, name, mode and canvas, world, date; click opens, right-click or
/// ⋯ shows the menu; a missing project is greyed with Locate….
fn card_ui(
    ui: &mut egui::Ui,
    e: &RecentProject,
    texture: Option<egui::TextureHandle>,
    is_open: bool,
    now: u64,
    actions: &mut Vec<CardAction>,
) {
    let exists = e.exists();
    let frame = egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(CARD_WIDTH);
        ui.add_enabled_ui(exists, |ui| {
            let thumb = thumb_ui(
                ui,
                e,
                texture,
                egui::vec2(CARD_WIDTH, CARD_WIDTH * 9.0 / 16.0),
            );
            if thumb.clicked() {
                actions.push(CardAction::Open(e.path.clone()));
            }
            thumb.on_hover_text(e.path.display().to_string());
        });
        ui.horizontal(|ui| {
            let mut name = egui::RichText::new(&e.name).strong();
            if !exists {
                name = name.weak();
            }
            ui.label(name);
            if is_open {
                ui.weak("(open)");
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button("…", |ui| menu_ui(ui, e, is_open, actions));
            });
        });
        ui.weak(summary(e));
        if exists {
            ui.weak(format!(
                "{} · {}",
                e.world.as_deref().unwrap_or("no world"),
                recent::ago(e.opened, now)
            ));
        } else {
            ui.horizontal(|ui| {
                ui.colored_label(ui.visuals().warn_fg_color, "Missing");
                if ui.small_button("Locate…").clicked() {
                    actions.push(CardAction::Locate(e.path.clone()));
                }
            });
        }
    });
    frame
        .response
        .interact(egui::Sense::click())
        .context_menu(|ui| menu_ui(ui, e, is_open, actions));
}

/// A list row: small thumbnail, name, mode and canvas, world, date, ⋯.
fn row_ui(
    ui: &mut egui::Ui,
    e: &RecentProject,
    texture: Option<egui::TextureHandle>,
    is_open: bool,
    now: u64,
    actions: &mut Vec<CardAction>,
) {
    let exists = e.exists();
    ui.add_enabled_ui(exists, |ui| {
        if thumb_ui(ui, e, texture, egui::vec2(64.0, 36.0)).clicked() {
            actions.push(CardAction::Open(e.path.clone()));
        }
    });
    let mut name = egui::RichText::new(&e.name).strong();
    if !exists {
        name = name.weak();
    }
    let label = ui.add(egui::Label::new(name).sense(egui::Sense::click()));
    if label.clicked() && exists {
        actions.push(CardAction::Open(e.path.clone()));
    }
    label
        .on_hover_text(e.path.display().to_string())
        .context_menu(|ui| menu_ui(ui, e, is_open, actions));
    ui.label(summary(e));
    ui.label(e.world.as_deref().unwrap_or("—"));
    if exists {
        ui.weak(if is_open {
            "open".to_owned()
        } else {
            recent::ago(e.opened, now)
        });
    } else if ui.small_button("Locate…").clicked() {
        actions.push(CardAction::Locate(e.path.clone()));
    }
    ui.menu_button("…", |ui| menu_ui(ui, e, is_open, actions));
    ui.end_row();
}
