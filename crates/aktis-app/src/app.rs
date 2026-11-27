//! Top-level application state and layout: settings panel on the right, viewport in the
//! centre.

use aktis_pt::PathTracer;
use aktis_render::preview::PreviewRenderer;
use aktis_render::{GpuContext, RenderEngine};
use aktis_scene::Scene;
use aktis_sp::ShaderPackEngine;
use anyhow::Context;
use eframe::egui_wgpu;
use glam::Vec3;

use crate::cli::{Args, LARGE_RADIUS};
use crate::fly::{FlyCamera, MoveKeys};
use crate::loader::{LoadPoll, LoadRequest, LoadStage, LoadTask, LoadedWorld};
use crate::viewport::{Viewport, pixel_size};

/// Summary of the uploaded world, for the settings panel.
struct WorldInfo {
    name: String,
    radius: i32,
    quads: u64,
    draws: u64,
    gpu_mib: f64,
    load_seconds: f32,
}

/// Smoothed frame rate, measured only while the viewport redraws continuously.
#[derive(Default)]
struct FrameRate {
    /// Exponential moving average of the frame time in seconds; `None` when idle.
    avg_dt: Option<f32>,
}

impl FrameRate {
    fn update(&mut self, active: bool, dt: f32) {
        self.avg_dt = match (active, self.avg_dt) {
            (false, _) => None,
            (true, None) => Some(dt),
            (true, Some(avg)) => Some(avg + (dt - avg) * 0.1),
        };
    }

    fn label(&self) -> String {
        match self.avg_dt {
            Some(dt) if dt > 0.0 => format!("{:.0} FPS ({:.1} ms)", 1.0 / dt, dt * 1000.0),
            _ => "idle".to_owned(),
        }
    }
}

/// Top-level application state.
pub struct AktisApp {
    scene: Scene,
    fly: FlyCamera,
    render_state: egui_wgpu::RenderState,
    gpu: GpuContext,
    preview: PreviewRenderer,
    /// Engines that aren't built yet (shown greyed out).
    planned_engines: Vec<Box<dyn RenderEngine>>,
    viewport: Viewport,
    /// Bumped whenever the preview's world changes.
    world_version: u64,
    world: Option<WorldInfo>,
    load: Option<(LoadTask, i32)>,
    /// Last load or render error, shown in the viewport.
    error: Option<String>,
    frame_rate: FrameRate,
    radius_warning: bool,
}

impl AktisApp {
    /// Creates the app on eframe's wgpu device and starts loading the world from `args`.
    pub fn new(cc: &eframe::CreationContext<'_>, args: Args) -> anyhow::Result<Self> {
        let render_state = cc
            .wgpu_render_state
            .clone()
            .context("Aktis needs eframe's wgpu renderer")?;
        let gpu = GpuContext {
            device: render_state.device.clone(),
            queue: render_state.queue.clone(),
        };
        let preview = PreviewRenderer::new(&gpu);
        let mut app = Self {
            scene: Scene::default(),
            fly: FlyCamera::default(),
            render_state,
            gpu,
            preview,
            planned_engines: vec![
                Box::new(PathTracer::default()),
                Box::new(ShaderPackEngine::default()),
            ],
            viewport: Viewport::default(),
            world_version: 0,
            world: None,
            load: None,
            error: None,
            frame_rate: FrameRate::default(),
            radius_warning: args.radius > LARGE_RADIUS,
        };
        if let (Some(jar), Some(world)) = (args.jar, args.world) {
            if app.radius_warning {
                log::warn!(
                    "radius {} is above {LARGE_RADIUS}; loading may be slow",
                    args.radius
                );
            }
            let ctx = cc.egui_ctx.clone();
            let task = LoadTask::spawn(
                LoadRequest {
                    jar,
                    world,
                    radius: args.radius,
                    center: args.center,
                },
                move || ctx.request_repaint(),
            );
            app.load = Some((task, args.radius));
        }
        Ok(app)
    }

    fn poll_load(&mut self) {
        let Some((task, radius)) = &mut self.load else {
            return;
        };
        let radius = *radius;
        if let LoadPoll::Finished(result) = task.poll() {
            self.load = None;
            match result {
                Ok(w) => self.install_world(*w, radius),
                Err(e) => self.error = Some(format!("{e:#}")),
            }
        }
    }

    fn install_world(&mut self, w: LoadedWorld, radius: i32) {
        if let Err(e) = self
            .preview
            .upload_world(&self.gpu, &w.mesh, w.assets.textures())
        {
            log::error!("upload failed: {e}");
            self.error = Some(format!("Can't show this world: {e}"));
            return;
        }
        let stats = self.preview.stats();
        log::info!(
            "world '{}' ready in {:.1} s: {} quads, {:.1} MiB on the GPU",
            w.name,
            w.seconds,
            stats.quads,
            stats.gpu_bytes as f64 / 1048576.0
        );
        // Start 40 blocks south-east of the centre and 30 up, looking at it.
        let target = w.center.as_vec3();
        let eye = target + Vec3::new(40.0, 30.0, 40.0);
        let dir = (target - eye).normalize();
        let cam = &mut self.scene.camera;
        cam.position = eye;
        cam.yaw = (-dir.x).atan2(dir.z).to_degrees().rem_euclid(360.0);
        cam.pitch = (-dir.y).asin().to_degrees();
        self.world = Some(WorldInfo {
            name: w.name,
            radius,
            quads: stats.quads,
            draws: stats.draws,
            gpu_mib: stats.gpu_bytes as f64 / 1048576.0,
            load_seconds: w.seconds,
        });
        self.world_version += 1;
        self.error = None;
    }

    fn settings_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Render");
        let _ = ui.radio(true, self.preview.name());
        for engine in &self.planned_engines {
            ui.add_enabled(false, egui::RadioButton::new(false, engine.name()))
                .on_disabled_hover_text("Not built yet");
        }

        ui.separator();
        ui.heading("World");
        match (&self.world, &self.load) {
            (_, Some(_)) => {
                ui.label("Loading…");
            }
            (Some(w), None) => {
                egui::Grid::new("world_info").num_columns(2).show(ui, |ui| {
                    ui.label("Name");
                    ui.label(&w.name);
                    ui.end_row();
                    ui.label("Radius");
                    ui.label(format!("{} chunks", w.radius));
                    ui.end_row();
                    ui.label("Quads");
                    ui.label(format!("{:.2} M", w.quads as f64 / 1e6));
                    ui.end_row();
                    ui.label("Draws");
                    ui.label(w.draws.to_string());
                    ui.end_row();
                    ui.label("GPU memory");
                    ui.label(format!("{:.0} MiB", w.gpu_mib));
                    ui.end_row();
                    ui.label("Load time");
                    ui.label(format!("{:.1} s", w.load_seconds));
                    ui.end_row();
                });
            }
            (None, None) => {
                ui.label("None. Start with --jar and --world (see aktis --help).");
            }
        }
        if self.radius_warning {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!("Radius above {LARGE_RADIUS} chunks: slow to load, lots of memory."),
            );
        }

        ui.separator();
        ui.heading("Camera");
        let cam = &mut self.scene.camera;
        ui.label(format!(
            "Position {:.1}, {:.1}, {:.1}",
            cam.position.x, cam.position.y, cam.position.z
        ));
        ui.label(format!("Yaw {:.1}°, pitch {:.1}°", cam.yaw, cam.pitch));
        ui.add(egui::Slider::new(&mut cam.fov_y, 30.0..=110.0).text("FOV"));
        ui.add(
            egui::Slider::new(&mut self.fly.speed, 0.5..=500.0)
                .logarithmic(true)
                .text("Speed"),
        );

        ui.separator();
        ui.heading("Sun");
        ui.add(egui::Slider::new(&mut self.scene.sun.altitude, -10.0..=90.0).text("Altitude"));
        ui.add(egui::Slider::new(&mut self.scene.sun.azimuth, 0.0..=360.0).text("Azimuth"));

        ui.separator();
        ui.collapsing("Controls", |ui| {
            ui.label("W A S D: move");
            ui.label("Space / Shift: up / down");
            ui.label("Ctrl: move faster");
            ui.label("Right-drag: look around");
            ui.label("Scroll: change speed");
        });
    }

    fn viewport_ui(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        let ctx = ui.ctx().clone();

        // Input → camera.
        let (keys, dt, scroll) = ui.input(|i| {
            (
                MoveKeys::from_input(i),
                i.unstable_dt.min(0.1),
                i.smooth_scroll_delta.y,
            )
        });
        let keys = if ctx.egui_wants_keyboard_input() {
            MoveKeys::default()
        } else {
            keys
        };
        let looking = response.dragged_by(egui::PointerButton::Secondary);
        if looking {
            self.fly.look(&mut self.scene.camera, response.drag_delta());
            ctx.set_cursor_icon(egui::CursorIcon::None);
        }
        if response.hovered() && scroll != 0.0 {
            self.fly.scroll(scroll);
        }
        let moving = keys.any();
        if moving {
            self.fly.step(&mut self.scene.camera, keys, dt);
        }
        let active = moving || looking;
        self.frame_rate.update(active, dt);
        if active {
            ctx.request_repaint();
        }

        // Render and show.
        let max_dim = self.gpu.device.limits().max_texture_dimension_2d;
        let size = pixel_size(rect, ctx.pixels_per_point(), max_dim);
        match self.viewport.render(
            &self.render_state,
            &self.gpu,
            &mut self.preview,
            &self.scene,
            size,
            self.world_version,
        ) {
            Ok(Some(id)) => {
                let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                ui.painter().image(id, rect, uv, egui::Color32::WHITE);
            }
            Ok(None) => {}
            Err(e) => {
                log::error!("render failed: {e}");
                self.error = Some(format!("Render failed: {e}"));
            }
        }

        // Overlays.
        let painter = ui.painter_at(rect);
        overlay_text(
            &painter,
            rect.left_top() + egui::vec2(8.0, 8.0),
            egui::Align2::LEFT_TOP,
            &format!(
                "{}  ·  speed {:.1} blocks/s",
                self.frame_rate.label(),
                self.fly.speed
            ),
            egui::Color32::WHITE,
        );
        let message = if let Some(e) = &self.error {
            Some((e.clone(), egui::Color32::from_rgb(255, 120, 120)))
        } else if let Some((task, _)) = &self.load {
            let text = match task.stage() {
                LoadStage::Chunks(done, total) => format!("Loading chunks {done} / {total}…"),
                LoadStage::Assets => "Loading block models and textures…".to_owned(),
                LoadStage::Meshing => "Building meshes…".to_owned(),
            };
            Some((text, egui::Color32::WHITE))
        } else if self.world.is_none() {
            Some((
                "No world loaded. Run: aktis --jar <client.jar> --world <save folder>".to_owned(),
                egui::Color32::WHITE,
            ))
        } else {
            None
        };
        if let Some((text, color)) = message {
            overlay_text(
                &painter,
                rect.center(),
                egui::Align2::CENTER_CENTER,
                &text,
                color,
            );
        }
    }
}

/// Draws `text` on a dark translucent box anchored at `pos`.
fn overlay_text(
    painter: &egui::Painter,
    pos: egui::Pos2,
    anchor: egui::Align2,
    text: &str,
    color: egui::Color32,
) {
    let galley = painter.layout_no_wrap(text.to_owned(), egui::FontId::proportional(14.0), color);
    let rect = anchor.anchor_size(pos, galley.size());
    painter.rect_filled(rect.expand(4.0), 4.0, egui::Color32::from_black_alpha(160));
    painter.galley(rect.min, galley, color);
}

impl eframe::App for AktisApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_load();
        egui::Panel::right("settings").show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| self.settings_ui(ui));
        });
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| self.viewport_ui(ui));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_rate_is_idle_until_active() {
        let mut f = FrameRate::default();
        assert_eq!(f.label(), "idle");
        f.update(true, 0.01);
        assert_eq!(f.label(), "100 FPS (10.0 ms)");
        f.update(false, 1.0);
        assert_eq!(f.label(), "idle");
    }
}
