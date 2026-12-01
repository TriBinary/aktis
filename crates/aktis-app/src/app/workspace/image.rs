//! The Image workspace (M9 task 8, ADR 0022): Views (camera bookmarks) in the left panel,
//! ▶ Render Image (the canvas to the Render tab's sample count, in the background through a
//! still job), the Renders filmstrip (`render_history.rs`), showing a render, comparing two
//! with a split slider, and Export….

use std::collections::HashMap;
use std::time::Instant;

use super::viewport::overlay_text;
use super::*;
use crate::project_file::View;
use crate::queue::NewJob;
use crate::render_history::{self, RenderEntry, RenderHistory};

/// Longest side of a filmstrip thumbnail in pixels.
const THUMB_SIDE: u32 = 192;

/// What the viewport area shows in an Image project.
#[derive(Debug, Clone, Default, PartialEq)]
enum Showing {
    /// The live view of the engine.
    #[default]
    Live,
    /// A finished render.
    Render(String),
    /// Two renders split at `split` (0–1 of the width): A left, B right.
    Compare { a: String, b: String, split: f32 },
}

/// A Render Image in progress.
struct PendingRender {
    /// Its job in the queue (hidden in Image projects).
    job: u64,
    /// Its file in `renders/`.
    file: String,
    engine: EngineChoice,
    view: Option<String>,
    started: Instant,
    /// Stop kept the image as far as it got.
    partial: bool,
}

/// The Image workspace's state (the render history is saved in the project folder).
#[derive(Default)]
pub(in crate::app) struct ImageState {
    /// The project folder the history belongs to.
    root: Option<PathBuf>,
    history: RenderHistory,
    showing: Showing,
    render: Option<PendingRender>,
    thumbs: HashMap<String, Option<egui::TextureHandle>>,
    /// Full-size textures of the renders on screen, by file.
    full: HashMap<String, Option<egui::TextureHandle>>,
    /// A view being renamed: its index and the name typed.
    rename: Option<(usize, String)>,
}

/// Decodes a PNG into a texture, shrunk to `max_side` when given.
fn load_texture(
    ctx: &egui::Context,
    path: &Path,
    max_side: Option<u32>,
) -> Option<egui::TextureHandle> {
    let img = match ::image::open(path) {
        Ok(img) => img.to_rgba8(),
        Err(e) => {
            log::warn!("{}: {e}", path.display());
            return None;
        }
    };
    let (w, h) = img.dimensions();
    let (w, h, rgba) = match max_side {
        Some(max) => project_dir::downscale(w, h, img.as_raw(), max),
        None => (w, h, img.into_raw()),
    };
    let color = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
    Some(ctx.load_texture(
        format!("render:{}:{}", path.display(), max_side.unwrap_or(0)),
        color,
        egui::TextureOptions::LINEAR,
    ))
}

/// Something the filmstrip asks for.
enum StripAction {
    Show(String),
    Compare(String),
    Pin(String, bool),
    Delete(String),
}

impl AktisApp {
    /// The open project's folder, if it has one.
    fn project_root(&self) -> Option<PathBuf> {
        self.project_path
            .as_deref()
            .and_then(project_dir::root_of)
            .map(Path::to_owned)
    }

    /// Reads the render history when the project folder changed.
    fn sync_image_history(&mut self) {
        let root = self.project_root();
        if root == self.image.root {
            return;
        }
        self.image.history = match &root {
            Some(r) => RenderHistory::read(r).unwrap_or_else(|e| {
                log::warn!("{e:#}");
                RenderHistory::default()
            }),
            None => RenderHistory::default(),
        };
        self.image.root = root;
        self.image.showing = Showing::Live;
        self.image.thumbs.clear();
        self.image.full.clear();
    }

    /// The Image workspace below the header.
    pub(in crate::app) fn image_ui(&mut self, ui: &mut egui::Ui) {
        self.sync_image_history();
        let ctx = ui.ctx().clone();
        if !ctx.egui_wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.image.showing = Showing::Live;
        }
        egui::Panel::bottom("renders")
            .resizable(true)
            .default_size(150.0)
            .min_size(90.0)
            .show(ui, |ui| self.filmstrip_ui(ui));
        egui::Panel::left("project").show(ui, |ui| {
            let job = self.job_active();
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_enabled_ui(!job, |ui| self.project_ui(ui));
                ui.separator();
                self.views_ui(ui);
            });
        });
        egui::Panel::right("settings").show(ui, |ui| self.inspector_ui(ui));
        let showing = self.image.showing.clone();
        let busy = self.engines_busy();
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| match showing {
                _ if busy => self.viewport_ui(ui),
                Showing::Live => self.viewport_ui(ui),
                Showing::Render(file) => self.render_view_ui(ui, &file),
                Showing::Compare { a, b, split } => self.compare_ui(ui, &a, &b, split),
            });
    }

    /// The header's right side: ▶ Render Image, or progress with Stop and Cancel.
    pub(in crate::app) fn render_image_controls(&mut self, ui: &mut egui::Ui) {
        if self.image.render.is_none() {
            let busy = self.job_active();
            if ui
                .add_enabled(!busy, egui::Button::new("Render Image"))
                .on_hover_text(
                    "Renders the canvas with the selected engine (path tracer: to the Render \
                     tab's samples) in the background; the result joins the Renders strip.",
                )
                .on_disabled_hover_text("A render is running")
                .clicked()
            {
                self.render_image();
            }
            return;
        }
        if ui
            .button("Cancel")
            .on_hover_text("Stop and throw the image away")
            .clicked()
        {
            self.cancel_queue();
            self.image_job_ended(None, &JobStatus::Cancelled);
            return;
        }
        let pt = self
            .image
            .render
            .as_ref()
            .is_some_and(|r| r.engine == EngineChoice::PathTracer);
        if pt
            && ui
                .button("Stop")
                .on_hover_text("Stop now and keep the image as far as it got")
                .clicked()
        {
            self.stop_render();
            return;
        }
        let mut text = "Rendering".to_owned();
        if pt
            && self.session.job.is_some()
            && let Some(p) = self.session.path_tracer.progress()
        {
            text = format!("Rendering {} / {} spp", p.samples, p.target);
        } else if self.session.job.is_none() {
            text = "Preparing…".to_owned();
        }
        ui.spinner();
        ui.label(text);
    }

    /// ▶ Render Image: queues a still of the canvas into `renders/` and starts it. An untitled
    /// project is saved first (the renders live in its folder).
    fn render_image(&mut self) {
        if self.project_root().is_none() && !self.save_project() {
            return;
        }
        let Some(root) = self.project_root() else {
            return;
        };
        self.sync_image_history();
        let dir = root.join(render_history::FOLDER);
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.project_notes = vec![(true, format!("can't create {}: {e}", dir.display()))];
            return;
        }
        let file = self.image.history.next_file();
        let project = self.job_snapshot();
        let view = self.current_view();
        let added = self.queue.add(
            &project,
            NewJob {
                name: file.trim_end_matches(".png").to_owned(),
                kind: JobKind::Still,
                still_frame: 0,
                target: JobTarget::File(dir.join(&file)),
                video: None,
                replace: true,
            },
        );
        match added {
            Ok(id) => {
                log::info!("render image {file}");
                self.image.render = Some(PendingRender {
                    job: id,
                    file,
                    engine: project.engine.kind,
                    view,
                    started: Instant::now(),
                    partial: false,
                });
                self.start_queue();
            }
            Err(e) => self.project_notes = vec![(true, e)],
        }
    }

    /// Stop: saves the path tracer's image as it is, then ends the job.
    fn stop_render(&mut self) {
        let (Some(root), Some(render)) = (self.project_root(), self.image.render.as_mut()) else {
            return;
        };
        let path = RenderHistory::path(&root, &render.file);
        let output = self
            .session
            .job
            .as_ref()
            .and_then(|_| self.session.path_tracer.output());
        if let Some(out) = output {
            match aktis_render::export::save_png(&self.session.gpu, &out.texture, &path) {
                Ok(()) => render.partial = true,
                Err(e) => log::warn!("stop: {e}"),
            }
        }
        self.cancel_queue();
        self.image_job_ended(None, &JobStatus::Cancelled);
    }

    /// Called when a queue job ends: a Render Image's result joins the history (Done, or
    /// stopped with its image kept) and its hidden job leaves the queue.
    pub(in crate::app) fn image_job_ended(&mut self, id: Option<u64>, status: &JobStatus) {
        let Some(render) = self.image.render.as_ref() else {
            return;
        };
        if id.is_some_and(|id| id != render.job) {
            return;
        }
        let render = self.image.render.take().expect("checked");
        self.queue.remove(render.job);
        let Some(root) = self.project_root() else {
            return;
        };
        let keep = match status {
            JobStatus::Done => true,
            JobStatus::Cancelled => render.partial,
            JobStatus::Failed(e) => {
                self.project_notes = vec![(true, format!("Render failed: {e}"))];
                false
            }
            _ => false,
        };
        if !keep {
            return;
        }
        let path = RenderHistory::path(&root, &render.file);
        let size = ::image::image_dimensions(&path).unwrap_or(self.canvas.size());
        let spp = (render.engine == EngineChoice::PathTracer)
            .then(|| self.session.path_tracer.progress().map(|p| p.samples))
            .flatten();
        let dropped = self.image.history.add(RenderEntry {
            file: render.file.clone(),
            engine: render.engine,
            spp,
            size,
            seconds: render.started.elapsed().as_secs_f64(),
            view: render.view,
            created: crate::recent::now(),
            pinned: false,
            partial: render.partial,
        });
        render_history::delete_files(&root, &dropped);
        for f in &dropped {
            self.image.thumbs.remove(f);
            self.image.full.remove(f);
        }
        if let Err(e) = self.image.history.write(&root) {
            log::warn!("{e:#}");
        }
        self.image.showing = Showing::Render(render.file);
    }

    /// The name of the view the camera is on, if any.
    fn current_view(&self) -> Option<String> {
        let c = &self.scene.camera;
        self.views
            .iter()
            .find(|v| {
                v.position == c.position
                    && v.yaw == c.yaw
                    && v.pitch == c.pitch
                    && v.roll == c.roll
                    && v.fov_y == c.fov_y
            })
            .map(|v| v.name.clone())
    }

    /// Views: saved cameras; click to go there.
    fn views_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Views");
        let current = self.current_view();
        let mut go = None;
        let mut delete = None;
        let mut rename_done = None;
        for (i, v) in self.views.iter().enumerate() {
            ui.horizontal(|ui| {
                if let Some((at, name)) = &mut self.image.rename
                    && *at == i
                {
                    let r = ui.add(egui::TextEdit::singleline(name).desired_width(120.0));
                    r.request_focus();
                    if r.lost_focus() {
                        rename_done = Some((i, name.trim().to_owned()));
                    }
                    return;
                }
                let on = current.as_deref() == Some(v.name.as_str());
                if ui
                    .selectable_label(on, &v.name)
                    .on_hover_text("Move the camera here")
                    .clicked()
                {
                    go = Some(i);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Delete").on_hover_text("Delete").clicked() {
                        delete = Some(i);
                    }
                    if ui.small_button("Rename").clicked() {
                        self.image.rename = Some((i, v.name.clone()));
                    }
                });
            });
        }
        if self.views.is_empty() {
            ui.weak("Save camera positions to come back to them.");
        }
        if ui
            .button("Save view")
            .on_hover_text("Saves the camera (position, direction, roll, FOV)")
            .clicked()
        {
            let c = &self.scene.camera;
            let n = (1..)
                .find(|n| !self.views.iter().any(|v| v.name == format!("View {n}")))
                .expect("a free number");
            self.views.push(View {
                name: format!("View {n}"),
                position: c.position,
                yaw: c.yaw,
                pitch: c.pitch,
                roll: c.roll,
                fov_y: c.fov_y,
            });
        }
        if let Some(i) = go {
            let v = &self.views[i];
            let c = &mut self.scene.camera;
            c.position = v.position;
            c.yaw = v.yaw;
            c.pitch = v.pitch;
            c.roll = v.roll;
            c.fov_y = v.fov_y;
            self.image.showing = Showing::Live;
        }
        if let Some((i, name)) = rename_done {
            if !name.is_empty() {
                self.views[i].name = name;
            }
            self.image.rename = None;
        }
        if let Some(i) = delete {
            self.views.remove(i);
            self.image.rename = None;
        }
    }

    /// The Renders strip: Live, Export…, then the renders newest first.
    fn filmstrip_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut action = None;
        let shown_file = match &self.image.showing {
            Showing::Render(f) => Some(f.clone()),
            Showing::Compare { b, .. } => Some(b.clone()),
            Showing::Live => None,
        };
        ui.horizontal(|ui| {
            ui.strong("Renders");
            if ui
                .selectable_label(self.image.showing == Showing::Live, "Live")
                .on_hover_text("The engine's live view (Esc)")
                .clicked()
            {
                self.image.showing = Showing::Live;
            }
            if ui
                .add_enabled(shown_file.is_some(), egui::Button::new("Export…"))
                .on_hover_text("Save the shown render as a PNG anywhere")
                .clicked()
                && let Some(f) = &shown_file
            {
                self.export_render(f);
            }
            ui.weak(format!(
                "Keeps the last {} (pinned ones too) · right-click a render to compare",
                render_history::KEEP
            ));
        });
        let Some(root) = self.image.root.clone() else {
            ui.weak("Save the project to keep renders in its folder.");
            return;
        };
        if self.image.history.renders.is_empty() {
            ui.weak("Render Image puts finished renders here.");
            return;
        }
        egui::ScrollArea::horizontal().show(ui, |ui| {
            ui.horizontal(|ui| {
                for r in self.image.history.renders.iter().rev() {
                    let thumb = self
                        .image
                        .thumbs
                        .entry(r.file.clone())
                        .or_insert_with(|| {
                            load_texture(
                                &ctx,
                                &RenderHistory::path(&root, &r.file),
                                Some(THUMB_SIDE),
                            )
                        })
                        .clone();
                    ui.vertical(|ui| {
                        let size = egui::vec2(128.0, 72.0);
                        let selected = shown_file.as_deref() == Some(r.file.as_str());
                        let response = match thumb {
                            Some(t) => ui.add(
                                egui::Button::image(egui::Image::new(&t).fit_to_exact_size(size))
                                    .selected(selected),
                            ),
                            None => {
                                ui.add_sized(size, egui::Button::new("missing").selected(selected))
                            }
                        };
                        if response.clicked() {
                            action = Some(StripAction::Show(r.file.clone()));
                        }
                        response.on_hover_text(entry_label(r)).context_menu(|ui| {
                            if ui
                                .add_enabled(
                                    shown_file.is_some() && !selected,
                                    egui::Button::new("Compare with the shown render"),
                                )
                                .clicked()
                            {
                                action = Some(StripAction::Compare(r.file.clone()));
                                ui.close();
                            }
                            let pin = if r.pinned {
                                "Unpin"
                            } else {
                                "Pin (always keep)"
                            };
                            if ui.button(pin).clicked() {
                                action = Some(StripAction::Pin(r.file.clone(), !r.pinned));
                                ui.close();
                            }
                            if ui.button("Move to Trash").clicked() {
                                action = Some(StripAction::Delete(r.file.clone()));
                                ui.close();
                            }
                        });
                        ui.horizontal(|ui| {
                            let mut text = format!(
                                "#{}",
                                r.file.trim_end_matches(".png").trim_start_matches('0')
                            );
                            if let Some(spp) = r.spp {
                                text.push_str(&format!(" · {spp} spp"));
                            }
                            if r.pinned {
                                text.push_str(" · pinned");
                            }
                            ui.small(text);
                        });
                    });
                }
            });
        });
        match action {
            Some(StripAction::Show(f)) => self.image.showing = Showing::Render(f),
            Some(StripAction::Compare(b)) => {
                if let Some(a) = shown_file {
                    self.image.showing = Showing::Compare { a, b, split: 0.5 };
                }
            }
            Some(StripAction::Pin(f, on)) => {
                self.image.history.set_pinned(&f, on);
                if let Err(e) = self.image.history.write(&root) {
                    log::warn!("{e:#}");
                }
            }
            Some(StripAction::Delete(f)) => {
                let path = RenderHistory::path(&root, &f);
                match project_dir::move_to_trash(&path) {
                    Ok(()) => {
                        self.image.history.remove(&f);
                        self.image.thumbs.remove(&f);
                        self.image.full.remove(&f);
                        if let Err(e) = self.image.history.write(&root) {
                            log::warn!("{e:#}");
                        }
                        self.image.showing = Showing::Live;
                    }
                    Err(e) => self.project_notes = vec![(true, format!("{e:#}"))],
                }
            }
            None => {}
        }
    }

    /// The full-size texture of `file`, loaded once.
    fn full_texture(&mut self, ctx: &egui::Context, file: &str) -> Option<egui::TextureHandle> {
        let root = self.image.root.clone()?;
        // Keep only what's on screen (two renders at most).
        if !self.image.full.contains_key(file) && self.image.full.len() >= 2 {
            self.image.full.clear();
        }
        self.image
            .full
            .entry(file.to_owned())
            .or_insert_with(|| load_texture(ctx, &RenderHistory::path(&root, file), None))
            .clone()
    }

    /// One finished render, fitted to the panel.
    fn render_view_ui(&mut self, ui: &mut egui::Ui, file: &str) {
        let rect = ui.available_rect_before_wrap();
        ui.allocate_rect(rect, egui::Sense::hover());
        ui.painter()
            .rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
        let ctx = ui.ctx().clone();
        let Some(tex) = self.full_texture(&ctx, file) else {
            return;
        };
        let size = tex.size();
        let image_rect =
            crate::viewport::frame_guide(rect, (size[0] as u32, size[1] as u32)).unwrap_or(rect);
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        ui.painter()
            .image(tex.id(), image_rect, uv, egui::Color32::WHITE);
        let label = self
            .image
            .history
            .get(file)
            .map(entry_label)
            .unwrap_or_default();
        overlay_text(
            &ui.painter_at(rect),
            rect.left_top() + egui::vec2(8.0, 8.0),
            egui::Align2::LEFT_TOP,
            &format!("{label}  ·  Esc: live view"),
            egui::Color32::WHITE,
        );
    }

    /// A on the left of the split, B on the right; drag to move the split.
    fn compare_ui(&mut self, ui: &mut egui::Ui, a: &str, b: &str, split: f32) {
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        ui.painter()
            .rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
        let ctx = ui.ctx().clone();
        let (Some(ta), Some(tb)) = (self.full_texture(&ctx, a), self.full_texture(&ctx, b)) else {
            return;
        };
        let size = ta.size();
        let frame =
            crate::viewport::frame_guide(rect, (size[0] as u32, size[1] as u32)).unwrap_or(rect);
        let mut split = split;
        if (response.dragged() || response.clicked())
            && let Some(p) = response.interact_pointer_pos()
        {
            split = ((p.x - frame.left()) / frame.width()).clamp(0.0, 1.0);
        }
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        ui.painter().image(ta.id(), frame, uv, egui::Color32::WHITE);
        let x = frame.left() + frame.width() * split;
        let right = egui::Rect::from_min_max(egui::pos2(x, frame.top()), frame.max);
        ui.painter()
            .with_clip_rect(right)
            .image(tb.id(), frame, uv, egui::Color32::WHITE);
        ui.painter().line_segment(
            [egui::pos2(x, frame.top()), egui::pos2(x, frame.bottom())],
            egui::Stroke::new(2.0, egui::Color32::WHITE),
        );
        let name = |f: &str| format!("#{}", f.trim_end_matches(".png").trim_start_matches('0'));
        let painter = ui.painter_at(rect);
        overlay_text(
            &painter,
            frame.left_top() + egui::vec2(8.0, 8.0),
            egui::Align2::LEFT_TOP,
            &format!("A {}", name(a)),
            egui::Color32::WHITE,
        );
        overlay_text(
            &painter,
            frame.right_top() + egui::vec2(-8.0, 8.0),
            egui::Align2::RIGHT_TOP,
            &format!("B {}  ·  drag to compare, Esc: live", name(b)),
            egui::Color32::WHITE,
        );
        if response.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        if let Showing::Compare { split: s, .. } = &mut self.image.showing {
            *s = split;
        }
    }

    /// Export…: copies a render to a PNG the user picks.
    fn export_render(&mut self, file: &str) {
        let Some(root) = self.image.root.clone() else {
            return;
        };
        let name = format!(
            "{} {}.png",
            file_stem(&project_dir::display_name(self.project_path.as_deref())),
            file.trim_end_matches(".png")
        );
        let Some(to) = rfd::FileDialog::new()
            .set_title("Export render")
            .add_filter("PNG image", &["png"])
            .set_file_name(name)
            .save_file()
        else {
            return;
        };
        let to = with_png_extension(to);
        if let Err(e) = std::fs::copy(RenderHistory::path(&root, file), &to) {
            self.project_notes = vec![(true, format!("can't export to {}: {e}", to.display()))];
        } else {
            log::info!("exported {file} to {}", to.display());
        }
    }
}

/// "#4 · Path tracer · 256 spp · 1920 × 1080 · 12 s · Gate".
fn entry_label(r: &RenderEntry) -> String {
    let mut s = format!(
        "#{} · {}",
        r.file.trim_end_matches(".png").trim_start_matches('0'),
        queue::engine_label(r.engine)
    );
    if let Some(spp) = r.spp {
        s.push_str(&format!(" · {spp} spp"));
    }
    if r.partial {
        s.push_str(" (stopped)");
    }
    s.push_str(&format!(
        " · {} × {} · {}",
        r.size.0,
        r.size.1,
        crate::job::format_duration(std::time::Duration::from_secs_f64(r.seconds))
    ));
    if let Some(v) = &r.view {
        s.push_str(&format!(" · {v}"));
    }
    s
}
