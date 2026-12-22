//! The Image workspace (M9 task 8, ADR 0022): Views (camera bookmarks) in the left panel,
//! ▶ Render Image (the canvas to the Render tab's sample count, in the background through a
//! still job), the Renders filmstrip (`render_history.rs`), showing a render, comparing two
//! with a split slider, Export…, and from render dumps (M15 task 6) Continue and Merge….
//! Views have pictures since M21 task 2 (`view_pictures.rs`); lighting variants and
//! Render variants since M21 task 1.

use crate::strings::{fill, tr};
use std::collections::{HashMap, VecDeque};
use std::time::Instant;

use super::viewport::overlay_text;
use super::*;
use crate::project_file::{self, Variant, View};
use crate::queue::NewJob;
use crate::render_history::{self, RenderEntry, RenderHistory};
use crate::view_pictures::ViewPictures;
use aktis_render::export::ImageFormat;

/// Longest side of a filmstrip thumbnail in pixels.
const THUMB_SIDE: u32 = 192;
/// Size of a view's picture in the Views list (points, 16:9).
const VIEW_PICTURE: egui::Vec2 = egui::vec2(48.0, 27.0);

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
    /// The tonemapper it renders with (recorded for exports from its EXR copy).
    tonemapper: aktis_scene::Tonemapper,
    /// Render time of the stopped render it continues (0 for a new render).
    prior_seconds: f64,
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
    /// A variant being renamed: its index and the name typed.
    variant_rename: Option<(usize, String)>,
    /// Render variants: the renders still to start after the running one, with labels.
    batch: VecDeque<(String, ProjectFile)>,
    /// Render variants: how many renders the batch has in all (0 = no batch).
    batch_total: usize,
    /// The views' pictures (M21 task 2).
    pictures: ViewPictures,
    /// Their textures, by picture name (names never change, so entries stay valid).
    view_textures: HashMap<String, Option<egui::TextureHandle>>,
    /// Merge… running on its worker (M21 task 11), one at a time.
    merging: Option<Merging>,
}

impl ImageState {
    /// Frees the full-size render textures (they reload when shown); for a project going
    /// to a back tab (M21 task 7b).
    pub(in crate::app) fn drop_full_textures(&mut self) {
        self.full.clear();
    }
}

/// A Merge… running on its worker ([`crate::dumps::spawn_merge`]).
pub(in crate::app) struct Merging {
    /// The project folder it saves into.
    root: PathBuf,
    /// The render file it makes (reserved when it started).
    file: String,
    /// Dumps picked.
    count: usize,
    started: Instant,
    result: std::sync::mpsc::Receiver<Result<crate::dumps::Merged, String>>,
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

/// A view's picture (or an empty box), outlined, white for the view the camera is on;
/// clickable.
fn view_picture_ui(
    ui: &mut egui::Ui,
    name: &str,
    texture: Option<egui::TextureHandle>,
    on: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(VIEW_PICTURE, egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
    match texture {
        Some(t) => {
            let size = t.resolution_vec2();
            let fit = (VIEW_PICTURE.x / size.x).min(VIEW_PICTURE.y / size.y);
            let inner = egui::Rect::from_center_size(rect.center(), size * fit);
            ui.painter().rect_filled(rect, 0.0, theme::FIELD);
            egui::Image::new(&t).paint_at(ui, inner);
        }
        None => theme::placeholder(ui, rect),
    }
    let hover = theme::fade(ui.ctx(), response.id.with("hover"), response.hovered());
    let color = if on {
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

/// Something the filmstrip asks for.
enum StripAction {
    Show(String),
    Compare(String),
    Pin(String, bool),
    Delete(String),
    Continue(String),
    Merge,
}

impl AktisApp {
    /// The open project's folder, if it has one.
    pub(in crate::app) fn project_root(&self) -> Option<PathBuf> {
        self.project_path
            .as_deref()
            .and_then(project_dir::root_of)
            .map(Path::to_owned)
    }

    /// Starts the view pictures over for a project opened from `source` (New, Open,
    /// untitled; `None` = no folder).
    pub(in crate::app) fn reset_view_pictures(&mut self, source: Option<PathBuf>) {
        self.image.pictures.reset(source);
        self.image.view_textures.clear();
    }

    /// The open project's folder was renamed from `from` to `to`.
    pub(in crate::app) fn view_pictures_moved(&mut self, from: &Path, to: &Path) {
        self.image.pictures.moved(from, to);
    }

    /// Writes the views' pictures into the project folder `root` (Save, Save As).
    pub(in crate::app) fn write_view_pictures(&mut self, root: &Path) {
        if let Err(e) = self.image.pictures.write(root, &self.views) {
            log::warn!("view pictures: {e:#}");
            self.project_notes.push((true, format!("{e:#}")));
        }
    }

    /// A picture of the viewport for a view, or none while a render holds the engines.
    fn take_view_picture(&mut self) -> String {
        match self.shown_pixels() {
            Some((w, h, rgba)) => self.image.pictures.add(&self.views, w, h, &rgba),
            None => String::new(),
        }
    }

    /// The texture of the view picture `name`, made the first time it's drawn.
    fn view_texture(&mut self, ctx: &egui::Context, name: &str) -> Option<egui::TextureHandle> {
        if name.is_empty() {
            return None;
        }
        if let Some(t) = self.image.view_textures.get(name) {
            return t.clone();
        }
        let texture = self.image.pictures.get(name).map(|p| {
            let color = egui::ColorImage::from_rgba_unmultiplied(
                [p.width as usize, p.height as usize],
                &p.rgba,
            );
            ctx.load_texture(format!("view:{name}"), color, egui::TextureOptions::LINEAR)
        });
        self.image
            .view_textures
            .insert(name.to_owned(), texture.clone());
        texture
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
        self.pack_options_panel(ui);
        // Project, Views, Inspector, Renders and the viewport are docked (`dock.rs`).
        self.dock_ui(ui);
    }

    /// The Image workspace's viewport pane: the engine, or a render or comparison picked in
    /// the Renders strip.
    pub(in crate::app) fn image_viewport_ui(&mut self, ui: &mut egui::Ui) {
        let showing = self.image.showing.clone();
        match showing {
            _ if self.engines_busy() => self.view_area_ui(ui),
            Showing::Live => self.view_area_ui(ui),
            Showing::Render(file) => self.render_view_ui(ui, &file),
            Showing::Compare { a, b, split } => self.compare_ui(ui, &a, &b, split),
        }
    }

    /// The header's right side: ▶ Render Image, or progress with Stop and Cancel.
    pub(in crate::app) fn render_image_controls(&mut self, ui: &mut egui::Ui) {
        if self.image.render.is_none() {
            let busy = self.job_active();
            if ui.add_enabled(!busy, theme::primary(tr().render)).clicked() {
                self.render_image();
            }
            return;
        }
        if ui.button(tr().cancel).on_hover_text(tr().discard).clicked() {
            self.discard_render();
            return;
        }
        let pt = self
            .image
            .render
            .as_ref()
            .is_some_and(|r| r.engine == EngineChoice::PathTracer);
        if pt
            && ui
                .button(tr().stop)
                .on_hover_text(tr().keep_what_s_done)
                .clicked()
        {
            self.stop_render();
            return;
        }
        let mut text = tr().rendering.to_owned();
        if pt
            && self.session.job.is_some()
            && let Some(p) = self.session.path_tracer.progress()
        {
            text = fill(tr().spp, &[("samples", &p.samples), ("target", &p.target)]);
            if let Some(c) = p.converged {
                text += &format!(" · {}", crate::pt_panel::done_text(c));
            }
            if let Some((tile, count)) = self.session.job.as_ref().and_then(|j| j.tile_progress()) {
                text = fill(
                    tr().tile,
                    &[("tile", &tile), ("count", &count), ("text", &text)],
                );
            }
        } else if self.session.job.is_none() {
            text = tr().preparing.to_owned();
        }
        if self.image.batch_total > 1 {
            let at = self.image.batch_total - self.image.batch.len();
            text = format!("{at} / {} · {text}", self.image.batch_total);
        }
        ui.label(theme::num(text).color(theme::DIM));
        ui.spinner();
    }

    /// ▶ Render Image: queues a still of the canvas into `renders/` and starts it. An untitled
    /// project is saved first (the renders live in its folder).
    fn render_image(&mut self) {
        if self.project_root().is_none() && !self.save_project() {
            return;
        }
        self.image.batch.clear();
        self.image.batch_total = 0;
        let project = self.job_snapshot();
        let view = self.current_view();
        self.start_still(project, view);
    }

    /// Render variants: one render of the current view per variant, one after another (an
    /// untitled project is saved first).
    fn render_variants(&mut self) {
        if self.project_root().is_none() && !self.save_project() {
            return;
        }
        let view = self.current_view();
        let mut jobs: VecDeque<_> =
            project_file::variant_jobs(&self.job_snapshot(), &self.variants, view.as_deref())
                .into();
        self.image.batch_total = jobs.len();
        if let Some((label, project)) = jobs.pop_front() {
            self.image.batch = jobs;
            self.start_still(project, Some(label));
        }
    }

    /// Queues a still of `project` into `renders/`, labelled `label`, and starts it.
    fn start_still(&mut self, project: ProjectFile, label: Option<String>) {
        let Some(root) = self.project_root() else {
            return;
        };
        self.sync_image_history();
        let dir = root.join(render_history::FOLDER);
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.project_notes = vec![(
                true,
                fill(tr().can_t_create, &[("dir", &dir.display()), ("e", &e)]),
            )];
            return;
        }
        let file = self.image.history.next_file();
        let view = label;
        let added = self.queue.add(
            &project,
            NewJob {
                name: file.trim_end_matches(".png").to_owned(),
                kind: JobKind::Still,
                still_frame: 0,
                target: JobTarget::File(dir.join(&file)),
                video: None,
                replace: true,
                history: true,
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
                    tonemapper: project.scene.post.tonemapper,
                    prior_seconds: 0.0,
                });
                self.start_queue();
            }
            Err(e) => {
                self.image.batch.clear();
                self.project_notes = vec![(true, e)];
            }
        }
    }

    /// Cancel: ends the render and deletes what it wrote (its dumps included).
    fn discard_render(&mut self) {
        let target = self
            .project_root()
            .zip(self.image.render.as_ref().map(|r| r.file.clone()));
        let continuing = self
            .image
            .render
            .as_ref()
            .is_some_and(|r| r.prior_seconds > 0.0);
        self.cancel_and_wait();
        // A continued render keeps the dumps it started from (its entry stays as it was).
        if let Some((root, file)) = target.filter(|_| !continuing) {
            for dump in render_history::dump_files(&root, &file) {
                if let Err(e) = std::fs::remove_file(&dump)
                    && e.kind() != std::io::ErrorKind::NotFound
                {
                    log::warn!("can't delete {}: {e}", dump.display());
                }
            }
        }
        self.image_job_ended(None, &JobStatus::Cancelled);
    }

    /// Cancels the queue's job and waits until its writes (a dump) are on disk.
    fn cancel_and_wait(&mut self) {
        if let Some(job) = &mut self.session.job {
            let mut engines = JobEngines {
                preview: &mut self.session.preview,
                pt: &mut self.session.path_tracer,
                sp: &mut self.session.shader_packs.engine,
            };
            job.cancel(&mut engines);
            job.wait_for_writes();
        }
        self.cancel_queue();
    }

    /// Continue: renders a stopped render on to its spp from its dump, into the same file.
    fn continue_render(&mut self, file: &str) {
        let Some(root) = self.project_root() else {
            return;
        };
        let Some(entry) = self.image.history.get(file).cloned() else {
            return;
        };
        // A tiled render's tiles share the project: any of its dumps will do.
        let dump = render_history::dump_files(&root, file)
            .into_iter()
            .next()
            .unwrap_or_else(|| render_history::dump_path(&root, file));
        let project = match aktis_pt::dump::Dump::read(&dump, false)
            .map_err(|e| e.to_string())
            .and_then(|d| crate::dumps::project_of(&d).map(|p| (p, d.frame)))
        {
            Ok(p) => p,
            Err(e) => {
                self.project_notes = vec![(true, fill(tr().can_t_continue, &[("e", &e)]))];
                return;
            }
        };
        let (project, frame) = project;
        let added = self.queue.add(
            &project,
            NewJob {
                name: file.trim_end_matches(".png").to_owned(),
                kind: JobKind::Still,
                still_frame: frame,
                target: JobTarget::File(RenderHistory::path(&root, file)),
                video: None,
                replace: true,
                history: true,
            },
        );
        match added {
            Ok(id) => {
                log::info!("continue render {file}");
                self.image.render = Some(PendingRender {
                    job: id,
                    file: file.to_owned(),
                    engine: EngineChoice::PathTracer,
                    view: entry.view,
                    started: Instant::now(),
                    partial: false,
                    tonemapper: project.scene.post.tonemapper,
                    prior_seconds: entry.seconds.max(f64::MIN_POSITIVE),
                });
                self.image.showing = Showing::Live;
                self.start_queue();
            }
            Err(e) => self.project_notes = vec![(true, e)],
        }
    }

    /// Merge…: sums the render dumps picked (of one image, from other runs or machines) into
    /// a new render, on a worker ([`Self::poll_merge`] takes the result).
    fn merge_dumps(&mut self) {
        let Some(root) = self.project_root() else {
            return;
        };
        let Some(paths) = rfd::FileDialog::new()
            .set_title(tr().merge_render_dumps)
            .add_filter(tr().render_dump, &[aktis_pt::dump::EXTENSION])
            .set_directory(root.join(crate::dumps::FOLDER))
            .pick_files()
        else {
            return;
        };
        let file = self.image.history.next_file();
        self.image.merging = Some(Merging {
            result: crate::dumps::spawn_merge(paths.clone(), root.clone(), file.clone()),
            root,
            file,
            count: paths.len(),
            started: Instant::now(),
        });
    }

    /// Takes a finished Merge… from its worker: adds the render to the history and shows it.
    /// Runs every frame, whichever screen is shown.
    pub(in crate::app) fn poll_merge(&mut self, ctx: &egui::Context) {
        let Some(merging) = self.image.merging.as_ref() else {
            return;
        };
        let result = match merging.result.try_recv() {
            Ok(r) => r,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err("the merge stopped".to_owned()),
        };
        let merging = self.image.merging.take().expect("checked above");
        let merged = match result {
            Ok(m) => m,
            Err(e) => {
                self.project_notes = vec![(true, fill(tr().can_t_merge, &[("e", &e)]))];
                return;
            }
        };
        // The project was closed or switched meanwhile: its files stay, unlisted.
        if self.image.root.as_deref() != Some(merging.root.as_path()) {
            log::warn!(
                "merge into {} finished after its project closed",
                merging.root.display()
            );
            return;
        }
        log::info!(
            "merged {} dump(s) into {} at {} spp",
            merging.count,
            merging.file,
            merged.spp
        );
        let dropped = self.image.history.add(RenderEntry {
            file: merging.file.clone(),
            engine: EngineChoice::PathTracer,
            spp: Some(merged.spp),
            size: merged.size,
            seconds: merging.started.elapsed().as_secs_f64(),
            view: None,
            created: crate::recent::now(),
            pinned: false,
            partial: false,
            tonemapper: Some(merged.tonemapper),
        });
        self.history_dropped(&merging.root, &dropped);
        self.image.showing = Showing::Render(merging.file);
    }

    /// Deletes the renders the history dropped and saves the history.
    fn history_dropped(&mut self, root: &Path, dropped: &[String]) {
        render_history::delete_files(root, dropped);
        for f in dropped {
            self.image.thumbs.remove(f);
            self.image.full.remove(f);
        }
        if let Err(e) = self.image.history.write(root) {
            log::warn!("{e:#}");
        }
    }

    /// Stop: saves the path tracer's image as it is (with its EXR copy), then ends the job.
    fn stop_render(&mut self) {
        let (Some(root), Some(render)) = (self.project_root(), self.image.render.as_mut()) else {
            return;
        };
        let path = RenderHistory::path(&root, &render.file);
        let Some(job) = self.session.job.as_mut() else {
            return;
        };
        let gpu = &self.session.gpu;
        // The accumulation too, for Continue.
        let engines = JobEngines {
            preview: &mut self.session.preview,
            pt: &mut self.session.path_tracer,
            sp: &mut self.session.shader_packs.engine,
        };
        if let Err(e) = job.dump_now(gpu, &engines) {
            log::warn!("stop: {e}");
        }
        // The image as far as it got: a tiled render's done tiles and its current one. A
        // streamed render finishes its own files (M22 task 7).
        let streamed = job.stop_streamed(gpu, &engines);
        match &streamed {
            Ok(true) => render.partial = true,
            Ok(false) => {}
            Err(e) => log::warn!("stop: {e}"),
        }
        let partial = match streamed {
            Ok(false) => job.partial_image(gpu, &engines),
            _ => Ok(None),
        };
        match partial {
            Ok(Some((image, passes, tonemapper))) => {
                use aktis_render::export::{ImageFormat, save_hdr};
                let copy = render_history::float_copy(&root, &render.file);
                let saved = save_hdr(&path, ImageFormat::Png, &image, Some(tonemapper), &[])
                    .and_then(|()| {
                        save_hdr(
                            &copy,
                            ImageFormat::Exr,
                            &image,
                            None,
                            &aktis_pt::passes::exr_refs(&passes),
                        )
                    });
                match saved {
                    Ok(()) => render.partial = true,
                    Err(e) => log::warn!("stop: {e}"),
                }
            }
            Ok(None) => {}
            Err(e) => log::warn!("stop: {e}"),
        }
        self.cancel_and_wait();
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
        self.record_image_render(status);
        // Render variants goes on after a finished render; Stop, Cancel or a failure end it.
        match self.image.batch.pop_front() {
            Some((label, project)) if *status == JobStatus::Done => {
                self.start_still(project, Some(label));
            }
            _ => {
                self.image.batch.clear();
                self.image.batch_total = 0;
            }
        }
    }

    /// Adds the ended render to the history (when kept) and shows it.
    fn record_image_render(&mut self, status: &JobStatus) {
        let Some(render) = self.image.render.take() else {
            return;
        };
        self.queue.remove(render.job);
        let Some(root) = self.project_root() else {
            return;
        };
        let keep = match status {
            JobStatus::Done => true,
            JobStatus::Cancelled => render.partial,
            JobStatus::Failed(e) => {
                self.project_notes = vec![(true, fill(tr().render_failed, &[("e", &e)]))];
                false
            }
            _ => false,
        };
        if !keep {
            return;
        }
        let path = RenderHistory::path(&root, &render.file);
        let size = ::image::image_dimensions(&path).unwrap_or(self.canvas.size());
        // A continued render replaces its stopped entry (keeping its pin).
        let pinned = self
            .image
            .history
            .remove(&render.file)
            .is_some_and(|old| old.pinned);
        self.image.thumbs.remove(&render.file);
        self.image.full.remove(&render.file);
        let spp = (render.engine == EngineChoice::PathTracer)
            .then(|| self.session.path_tracer.progress().map(|p| p.samples))
            .flatten();
        let dropped = self.image.history.add(RenderEntry {
            file: render.file.clone(),
            engine: render.engine,
            spp,
            size,
            seconds: render.prior_seconds + render.started.elapsed().as_secs_f64(),
            view: render.view,
            created: crate::recent::now(),
            pinned,
            partial: render.partial,
            tonemapper: (render.engine == EngineChoice::PathTracer).then_some(render.tonemapper),
        });
        self.history_dropped(&root, &dropped);
        self.image.showing = Showing::Render(render.file);
    }

    /// The name of the view the camera is on, if any.
    fn current_view(&self) -> Option<String> {
        let c = &self.scene.camera;
        self.views
            .iter()
            .find(|v| v.matches(c))
            .map(|v| v.name.clone())
    }

    /// Views: saved cameras with a picture each; click to go there. Saving, updating,
    /// renaming and deleting are undo steps (the views are in the history).
    pub(in crate::app) fn views_ui(&mut self, ui: &mut egui::Ui) {
        theme::section(ui, tr().views);
        let ctx = ui.ctx().clone();
        let current = self.current_view();
        let mut go = None;
        let mut update = None;
        let mut delete = None;
        let mut rename_done = None;
        let textures: Vec<_> = (0..self.views.len())
            .map(|i| {
                let picture = self.views[i].picture.clone();
                self.view_texture(&ctx, &picture)
            })
            .collect();
        for (i, (v, texture)) in self.views.iter().zip(textures).enumerate() {
            ui.horizontal(|ui| {
                let on = current.as_deref() == Some(v.name.as_str());
                if view_picture_ui(ui, &v.name, texture, on).clicked() {
                    go = Some(i);
                }
                if let Some((at, name)) = &mut self.image.rename
                    && *at == i
                {
                    let r = ui.add(egui::TextEdit::singleline(name).desired_width(110.0));
                    r.request_focus();
                    if r.lost_focus() {
                        rename_done = Some((i, name.trim().to_owned()));
                    }
                    return;
                }
                if ui.selectable_label(on, &v.name).clicked() {
                    go = Some(i);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.menu_button(egui::RichText::new("⋯").color(theme::DIM), |ui| {
                        if ui.button(tr().update).clicked() {
                            update = Some(i);
                            ui.close();
                        }
                        if ui.button(tr().rename).clicked() {
                            self.image.rename = Some((i, v.name.clone()));
                            ui.close();
                        }
                        if ui.button(tr().delete).clicked() {
                            delete = Some(i);
                            ui.close();
                        }
                    });
                });
            });
        }
        if self.views.is_empty() {
            ui.weak(tr().none);
        }
        if ui.button(tr().save_view).clicked() {
            let n = (1..)
                .find(|n| !self.views.iter().any(|v| v.name == format!("View {n}")))
                .expect("a free number");
            let picture = self.take_view_picture();
            let mut view = View::of(fill(tr().view_n, &[("n", &n)]), &self.scene.camera);
            view.picture = picture;
            self.views.push(view);
        }
        if let Some(i) = go {
            self.views[i].apply(&mut self.scene.camera);
            self.image.showing = Showing::Live;
        }
        if let Some(i) = update {
            let picture = self.take_view_picture();
            let name = self.views[i].name.clone();
            let mut view = View::of(name, &self.scene.camera);
            view.picture = picture;
            self.views[i] = view;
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

    /// Variants (M21 task 1): saved sun, sky and fog; click to use one; Render variants
    /// renders the current view once per variant. Edits are undo steps.
    pub(in crate::app) fn variants_ui(&mut self, ui: &mut egui::Ui) {
        theme::section(ui, tr().variants);
        let mut go = None;
        let mut update = None;
        let mut delete = None;
        let mut rename_done = None;
        for (i, v) in self.variants.iter().enumerate() {
            ui.horizontal(|ui| {
                if let Some((at, name)) = &mut self.image.variant_rename
                    && *at == i
                {
                    let r = ui.add(egui::TextEdit::singleline(name).desired_width(160.0));
                    r.request_focus();
                    if r.lost_focus() {
                        rename_done = Some((i, name.trim().to_owned()));
                    }
                    return;
                }
                if ui
                    .selectable_label(v.matches(&self.scene), &v.name)
                    .clicked()
                {
                    go = Some(i);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.menu_button(egui::RichText::new("⋯").color(theme::DIM), |ui| {
                        if ui.button(tr().update).clicked() {
                            update = Some(i);
                            ui.close();
                        }
                        if ui.button(tr().rename).clicked() {
                            self.image.variant_rename = Some((i, v.name.clone()));
                            ui.close();
                        }
                        if ui.button(tr().delete).clicked() {
                            delete = Some(i);
                            ui.close();
                        }
                    });
                });
            });
        }
        if self.variants.is_empty() {
            ui.weak(tr().none);
        }
        ui.horizontal(|ui| {
            if ui.button(tr().save_variant).clicked() {
                let n = (1..)
                    .find(|n| {
                        !self
                            .variants
                            .iter()
                            .any(|v| v.name == format!("Variant {n}"))
                    })
                    .expect("a free number");
                self.variants
                    .push(Variant::of(fill(tr().variant_n, &[("n", &n)]), &self.scene));
            }
            let can = !self.variants.is_empty() && !self.job_active();
            if ui
                .add_enabled(can, egui::Button::new(tr().render_variants))
                .clicked()
            {
                self.render_variants();
            }
        });
        if let Some(i) = go {
            self.variants[i].apply(&mut self.scene);
            self.image.showing = Showing::Live;
        }
        if let Some(i) = update {
            let name = self.variants[i].name.clone();
            self.variants[i] = Variant::of(name, &self.scene);
        }
        if let Some((i, name)) = rename_done {
            if !name.is_empty() {
                self.variants[i].name = name;
            }
            self.image.variant_rename = None;
        }
        if let Some(i) = delete {
            self.variants.remove(i);
            self.image.variant_rename = None;
        }
    }

    /// The Renders strip: Live, Export…, then the renders newest first.
    pub(in crate::app) fn filmstrip_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut action = None;
        let shown_file = match &self.image.showing {
            Showing::Render(f) => Some(f.clone()),
            Showing::Compare { b, .. } => Some(b.clone()),
            Showing::Live => None,
        };
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(tr().renders).color(theme::DIM));
            if ui
                .selectable_label(self.image.showing == Showing::Live, tr().live)
                .on_hover_text(tr().esc)
                .clicked()
            {
                self.image.showing = Showing::Live;
            }
            let root = self.image.root.clone();
            ui.add_enabled_ui(shown_file.is_some(), |ui| {
                ui.menu_button(tr().export, |ui| {
                    let (Some(f), Some(root)) = (&shown_file, &root) else {
                        return;
                    };
                    let size = self.image.history.get(f).map(|e| e.size);
                    for format in ImageFormat::ALL {
                        // JPEG stops at 16 384 px (M22 task 7).
                        let too_large = format == ImageFormat::Jpeg
                            && size.is_some_and(|s| !crate::output::jpeg_fits(s));
                        let can = !too_large && render_history::can_export(root, f, format);
                        let why = if too_large {
                            tr().too_large_for_jpeg
                        } else {
                            tr().needs_a_path_traced_render
                        };
                        let item = ui
                            .add_enabled(can, egui::Button::new(format.label()))
                            .on_disabled_hover_text(why);
                        if item.clicked() {
                            ui.close();
                            self.export_render(f, format);
                        }
                    }
                });
            });
            if self.image.merging.is_some() {
                ui.spinner();
                ui.label(egui::RichText::new(tr().merging).color(theme::DIM));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.weak(fill(
                    tr().last_kept_right_click_to_compare,
                    &[("keep", &(render_history::KEEP))],
                ));
            });
        });
        ui.add_space(4.0);
        let Some(root) = self.image.root.clone() else {
            ui.weak(tr().save_the_project_to_keep_renders);
            return;
        };
        if self.image.history.renders.is_empty() {
            ui.weak(tr().no_renders);
            return;
        }
        let busy = self.job_active();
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
                                    egui::Button::new(tr().compare),
                                )
                                .clicked()
                            {
                                action = Some(StripAction::Compare(r.file.clone()));
                                ui.close();
                            }
                            let stopped = r.partial
                                && r.engine == EngineChoice::PathTracer
                                && !render_history::dump_files(&root, &r.file).is_empty();
                            if stopped
                                && ui
                                    .add_enabled(!busy, egui::Button::new(tr().continue_label))
                                    .clicked()
                            {
                                action = Some(StripAction::Continue(r.file.clone()));
                                ui.close();
                            }
                            let merging = self.image.merging.is_some();
                            if ui
                                .add_enabled(!busy && !merging, egui::Button::new(tr().merge_dots))
                                .clicked()
                            {
                                action = Some(StripAction::Merge);
                                ui.close();
                            }
                            let pin = if r.pinned { tr().unpin } else { tr().pin };
                            if ui.button(pin).clicked() {
                                action = Some(StripAction::Pin(r.file.clone(), !r.pinned));
                                ui.close();
                            }
                            if ui.button(tr().move_to_trash).clicked() {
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
                                text.push_str(&fill(tr().sp_spp, &[("spp", &spp)]));
                            }
                            if r.pinned {
                                text.push_str(tr().sp_pinned);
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
                        // Its EXR copy and snapshots go with it.
                        for companion in render_history::companions(&root, &f) {
                            if let Err(e) = project_dir::move_to_trash(&companion) {
                                log::warn!("{e:#}");
                            }
                        }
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
            Some(StripAction::Continue(f)) => self.continue_render(&f),
            Some(StripAction::Merge) => self.merge_dumps(),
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
        let size = tex.resolution();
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
            &fill(tr().esc_live_view, &[("label", &label)]),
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
        let size = ta.resolution();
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
            &fill(tr().b_drag_to_compare_esc_live, &[("name", &(name(b)))]),
            egui::Color32::WHITE,
        );
        if response.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        if let Showing::Compare { split: s, .. } = &mut self.image.showing {
            *s = split;
        }
    }

    /// Export: saves a render as `format` where the user picks (M15 task 1).
    fn export_render(&mut self, file: &str, format: ImageFormat) {
        let Some(root) = self.image.root.clone() else {
            return;
        };
        let Some(entry) = self.image.history.get(file).cloned() else {
            return;
        };
        let ext = format.extension();
        let name = format!(
            "{} {}.{ext}",
            file_stem(&project_dir::display_name(self.project_path.as_deref())),
            file.trim_end_matches(".png")
        );
        let Some(to) = rfd::FileDialog::new()
            .set_title(tr().export_render)
            .add_filter(format.label(), &[ext])
            .set_file_name(name)
            .save_file()
        else {
            return;
        };
        let to = with_extension(to, ext);
        match render_history::export(&root, &entry, format, &to) {
            Ok(()) => log::info!("exported {file} to {}", to.display()),
            Err(e) => self.project_notes = vec![(true, format!("{e:#}"))],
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
        s.push_str(&fill(tr().sp_spp, &[("spp", &spp)]));
    }
    if r.partial {
        s.push_str(tr().sp_stopped);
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
