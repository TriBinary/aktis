//! The Home screen (M9 task 4, ADR 0022; restyled in ADR 0023): the ΑΚΤΙΣ banner with the
//! Projects and Minecraft tabs, New image / New video / Open, the recent projects as a grid or
//! list with thumbnails, search, a mode filter and sort, each project's menu
//! (Open, Reveal, Duplicate, Rename, Remove from recents, Move to Trash, Locate…), dropping
//! a project on the window, and the Minecraft library page (`library.rs`).

mod library;
mod new_project;

pub(in crate::app) use new_project::NewProjectDialog;

use crate::strings::{fill, tr};
use std::collections::HashMap;
use std::time::SystemTime;

use super::*;
use crate::recent::{Filter, Sort};

/// Grid cards are at least this wide (points); the row's width is shared out between them.
const CARD_MIN_WIDTH: f32 = 200.0;
/// Home's left and right margin (points).
const PAGE_MARGIN: i8 = 44;
/// The banner's size (points).
const BANNER_SIZE: f32 = 96.0;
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
    /// The Home screen: the banner with Projects / Minecraft, then the page.
    pub(in crate::app) fn home_ui(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::BG)
                    .inner_margin(egui::Margin {
                        left: PAGE_MARGIN,
                        right: PAGE_MARGIN,
                        top: 28,
                        bottom: 0,
                    }),
            )
            .show(ui, |ui| {
                self.home_header_ui(ui);
                match self.home.page {
                    Page::Projects => self.projects_ui(ui),
                    Page::Library => {
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            ui.add_space(16.0);
                            self.library_ui(ui);
                            ui.add_space(24.0);
                        });
                    }
                }
            });
        self.rename_ui(ui.ctx());
        self.trash_ui(ui.ctx());
    }

    /// The banner on the left, the page tabs on the right, a rule under both.
    fn home_header_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(theme::banner(BANNER_SIZE));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Max), |ui| {
                ui.spacing_mut().item_spacing.x = 24.0;
                let home = &mut self.home;
                if theme::nav_tab(ui, home.page == Page::Library, tr().minecraft).clicked() {
                    home.page = Page::Library;
                }
                if theme::nav_tab(ui, home.page == Page::Projects, tr().projects).clicked() {
                    home.page = Page::Projects;
                }
                ui.add_space(12.0);
                self.updates_status_ui(ui);
            });
        });
        ui.add_space(14.0);
        theme::rule(ui);
    }

    /// Whether a project is open in the workspace worth going back to.
    fn has_open_project(&self) -> bool {
        self.project_path.is_some() || self.session.world.is_some() || self.session.load.is_some()
    }

    /// The recent-projects path of the open project, if it has one.
    pub(in crate::app) fn open_recent_path(&self) -> Option<PathBuf> {
        let file = self.project_path.as_deref()?;
        Some(project_dir::root_of(file).unwrap_or(file).to_owned())
    }

    fn projects_ui(&mut self, ui: &mut egui::Ui) {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.add(theme::primary(tr().new_image)).clicked() {
                self.open_new_project(ProjectMode::Image);
            }
            if ui.button(tr().new_video).clicked() {
                self.open_new_project(ProjectMode::Video);
            }
            if ui.button(tr().open).clicked() {
                self.request_replace(ReplaceProject::Open);
            }
            if ui.button(tr().open_file).clicked() {
                self.request_replace(ReplaceProject::OpenFile);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let home = &mut self.home;
                theme::segmented(
                    ui,
                    &mut home.view,
                    &[(HomeView::Grid, tr().grid), (HomeView::List, tr().list)],
                );
                egui::ComboBox::from_id_salt("home_sort")
                    .width(96.0)
                    .selected_text(match home.filter.sort {
                        Sort::LastOpened => tr().recent,
                        Sort::Name => tr().name,
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut home.filter.sort, Sort::LastOpened, tr().recent);
                        ui.selectable_value(&mut home.filter.sort, Sort::Name, tr().name);
                    });
                theme::segmented(
                    ui,
                    &mut home.filter.mode,
                    &[
                        (None, tr().all),
                        (Some(ProjectMode::Image), tr().image),
                        (Some(ProjectMode::Video), tr().video),
                    ],
                );
                ui.add(
                    egui::TextEdit::singleline(&mut home.filter.query)
                        .hint_text(tr().search)
                        .desired_width(200.0),
                );
            });
        });
        ui.add_space(8.0);
        let mut actions = Vec::new();
        self.notes_ui(ui);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.has_open_project() {
                    self.continue_ui(ui);
                }
                ui.add_space(14.0);
                ui.label(egui::RichText::new(tr().recent).color(theme::DIM));
                ui.add_space(8.0);
                self.load_thumbnails(ui.ctx());
                let open = self.open_recent_path();
                let now = recent::now();
                let entries = self.recent.visible(&self.home.filter);
                if entries.is_empty() {
                    ui.weak(if self.recent.list.is_empty() {
                        tr().no_projects
                    } else {
                        tr().no_matches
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
                        let gap = 18.0;
                        let avail = ui.available_width();
                        let cols = ((avail + gap) / (CARD_MIN_WIDTH + gap)).floor().max(1.0);
                        let width = ((avail - gap * (cols - 1.0)) / cols).floor();
                        for chunk in entries.chunks(cols as usize) {
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = gap;
                                for e in chunk {
                                    let is_open = open.as_deref() == Some(&e.path);
                                    card_ui(ui, e, thumb(e), width, is_open, now, &mut actions);
                                }
                            });
                            ui.add_space(gap);
                        }
                    }
                    HomeView::List => {
                        egui::Grid::new("home_list")
                            .spacing([20.0, 8.0])
                            .show(ui, |ui| {
                                for e in &entries {
                                    let is_open = open.as_deref() == Some(&e.path);
                                    row_ui(ui, e, thumb(e), is_open, now, &mut actions);
                                }
                            });
                    }
                }
                ui.add_space(24.0);
            });
        for action in actions {
            self.card_action(action);
        }
    }

    /// The project open in the workspace: thumbnail, name, details and Continue.
    fn continue_ui(&mut self, ui: &mut egui::Ui) {
        let name = project_dir::display_name(self.project_path.as_deref());
        let texture = self
            .open_recent_path()
            .and_then(|p| self.home.thumbs.get(&p))
            .and_then(|t| t.texture.clone());
        let mut go = false;
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let thumb = thumb_ui(ui, &name, texture, egui::vec2(96.0, 54.0), false);
            go |= thumb.clicked();
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.add_space(8.0);
                ui.label(theme::strong(&name).size(15.0));
                let mut detail = format!(
                    "{} · {} × {}",
                    self.mode.label(),
                    self.canvas.width,
                    self.canvas.height
                );
                if let Some(w) = &self.session.world {
                    detail.push_str(&format!(" · {}", w.name));
                } else if self.session.load.is_some() {
                    detail.push_str(tr().sp_loading);
                }
                if self.has_unsaved_changes() {
                    detail.push_str(tr().sp_unsaved);
                }
                ui.weak(detail);
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                go |= ui.add(theme::primary(tr().continue_label)).clicked();
            });
        });
        ui.add_space(10.0);
        theme::rule(ui);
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
        let mut dialog = rfd::FileDialog::new().set_title(tr().locate_project);
        if let Some(dir) = old.ancestors().skip(1).find(|d| d.is_dir()) {
            dialog = dialog.set_directory(dir);
        }
        let legacy = old
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("toml"));
        let picked = if legacy {
            dialog.add_filter(tr().aktis_project, &["toml"]).pick_file()
        } else {
            project_dir::pick_project(dialog)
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
        let modal = theme::modal(ctx, egui::Id::unique("rename_project")).show(ctx, |ui| {
            ui.set_max_width(360.0);
            ui.heading(tr().rename);
            let edit = ui.add(egui::TextEdit::singleline(name).desired_width(320.0));
            edit.request_focus();
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add(theme::primary(tr().rename)).clicked() || enter {
                    answer = Some(true);
                }
                if ui.button(tr().cancel).clicked() {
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
                let old_root = self.project_root();
                self.project_path = Some(project_dir::locate(&new)?.file());
                if let (Some(from), Some(to)) = (old_root, self.project_root()) {
                    self.view_pictures_moved(&from, &to);
                }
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
            tr().recycle_bin
        } else {
            tr().trash
        };
        let mut answer = None;
        let modal = theme::modal(ctx, egui::Id::unique("trash_project")).show(ctx, |ui| {
            ui.set_max_width(380.0);
            ui.heading(fill(tr().move_to_the, &[("name", &name), ("bin", &bin)]));
            ui.weak(path.display().to_string());
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui
                    .add(theme::primary(fill(tr().move_to, &[("bin", &bin)])))
                    .clicked()
                {
                    answer = Some(true);
                }
                if ui.button(tr().cancel).clicked() {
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

    /// A project dropped on the window opens (asking to save first), a structure file opens
    /// as the world (M18 task 4); while files hover, a hint covers the window.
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
            painter.rect_filled(rect, 0.0, theme::BG.gamma_multiply(0.92));
            painter.rect_stroke(
                rect.shrink(24.0),
                0.0,
                egui::Stroke::new(1.0, theme::DIM),
                egui::StrokeKind::Inside,
            );
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                tr().drop_to_open,
                egui::FontId::proportional(20.0),
                theme::INK,
            );
        }
        if let Some(path) = dropped {
            // A structure file (M18 task 4) becomes the workspace's world, or on Home a new
            // untitled Image project's.
            if aktis_world::structure::is_structure_file(&path) && path.is_file() {
                if self.screen == Screen::Workspace {
                    self.open_structure(path);
                } else {
                    self.request_replace(ReplaceProject::Structure(path));
                }
            } else {
                self.request_replace(ReplaceProject::OpenPath(path));
            }
        }
    }
}

/// "Image · 3840 × 2160" or "Video · 1920 × 1080 · 30 fps · 0:10".
fn summary(e: &RecentProject) -> String {
    let mut s = format!("{} · {} × {}", e.mode.label(), e.canvas.0, e.canvas.1);
    if let (Some(fps), Some(d)) = (e.fps, e.duration) {
        let secs = d.round() as u64;
        s.push_str(&fill(
            tr().sp_fps_and_length,
            &[
                ("fps", &fps),
                ("min", &(secs / 60)),
                ("sec", &format!("{:02}", secs % 60)),
            ],
        ));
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
        tr().move_to_recycle_bin_dots
    } else {
        tr().move_to_trash_dots
    };
    item(ui, exists, tr().open, CardAction::Open(e.path.clone()));
    item(ui, exists, tr().reveal, CardAction::Reveal(e.path.clone()));
    item(
        ui,
        exists,
        tr().duplicate,
        CardAction::Duplicate(e.path.clone()),
    );
    item(
        ui,
        exists,
        tr().rename_dots,
        CardAction::Rename(e.path.clone()),
    );
    if !exists {
        item(
            ui,
            true,
            tr().locate_dots,
            CardAction::Locate(e.path.clone()),
        );
    }
    ui.separator();
    item(
        ui,
        true,
        tr().remove_from_recent,
        CardAction::Remove(e.path.clone()),
    );
    if ui
        .add_enabled(exists && !is_open, egui::Button::new(bin))
        .clicked()
    {
        actions.push(CardAction::Trash(e.path.clone()));
        ui.close();
    }
}

/// A thumbnail (or an empty box in its place) of `size`, outlined, clickable.
fn thumb_ui(
    ui: &mut egui::Ui,
    name: &str,
    texture: Option<egui::TextureHandle>,
    size: egui::Vec2,
    is_open: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
    match texture {
        Some(t) => {
            egui::Image::new(&t).paint_at(ui, rect);
        }
        None => theme::placeholder(ui, rect),
    }
    let hover = theme::fade(ui.ctx(), response.id.with("hover"), response.hovered());
    let color = if is_open {
        theme::INK
    } else {
        theme::LINE.lerp_to_gamma(theme::INK, hover)
    };
    ui.painter().rect_stroke(
        rect,
        0.0,
        egui::Stroke::new(1.0, color),
        egui::StrokeKind::Inside,
    );
    theme::clickable(ui, response)
}

/// A grid card: thumbnail, then name and age, then mode and size; click opens, right-click
/// or ⋯ shows the menu; a missing project is greyed with Locate.
fn card_ui(
    ui: &mut egui::Ui,
    e: &RecentProject,
    texture: Option<egui::TextureHandle>,
    width: f32,
    is_open: bool,
    now: u64,
    actions: &mut Vec<CardAction>,
) {
    let exists = e.exists();
    let card = ui.vertical(|ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 4.0;
        let thumb = ui
            .add_enabled_ui(exists, |ui| {
                thumb_ui(
                    ui,
                    &e.name,
                    texture,
                    egui::vec2(width, width * 9.0 / 16.0),
                    is_open,
                )
            })
            .inner;
        if thumb.clicked() {
            actions.push(CardAction::Open(e.path.clone()));
        }
        thumb.on_hover_text(e.path.display().to_string());
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let mut name = egui::RichText::new(&e.name);
            if !exists {
                name = name.color(theme::DIM);
            }
            ui.add(egui::Label::new(name).truncate());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button(egui::RichText::new("⋯").color(theme::DIM), |ui| {
                    menu_ui(ui, e, is_open, actions)
                });
                if exists {
                    ui.weak(if is_open {
                        "open".to_owned()
                    } else {
                        recent::ago(e.opened, now)
                    });
                }
            });
        });
        if exists {
            ui.weak(summary(e));
        } else {
            ui.horizontal(|ui| {
                theme::warn(ui, tr().missing);
                if ui.small_button(tr().locate).clicked() {
                    actions.push(CardAction::Locate(e.path.clone()));
                }
            });
        }
    });
    card.response
        .interact(egui::Sense::click())
        .context_menu(|ui| menu_ui(ui, e, is_open, actions));
}

/// A list row: small thumbnail, name, mode and size, world, age, ⋯.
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
        if thumb_ui(ui, &e.name, texture, egui::vec2(64.0, 36.0), is_open).clicked() {
            actions.push(CardAction::Open(e.path.clone()));
        }
    });
    let mut name = egui::RichText::new(&e.name);
    if !exists {
        name = name.color(theme::DIM);
    }
    let label = ui.add(egui::Label::new(name).sense(egui::Sense::click()));
    let label = if exists {
        theme::clickable(ui, label)
    } else {
        label
    };
    if label.clicked() && exists {
        actions.push(CardAction::Open(e.path.clone()));
    }
    label
        .on_hover_text(e.path.display().to_string())
        .context_menu(|ui| menu_ui(ui, e, is_open, actions));
    ui.weak(summary(e));
    ui.weak(e.world.as_deref().unwrap_or("—"));
    if exists {
        ui.weak(if is_open {
            "open".to_owned()
        } else {
            recent::ago(e.opened, now)
        });
    } else if ui.small_button(tr().locate).clicked() {
        actions.push(CardAction::Locate(e.path.clone()));
    }
    ui.menu_button(egui::RichText::new("⋯").color(theme::DIM), |ui| {
        menu_ui(ui, e, is_open, actions)
    });
    ui.end_row();
}
