//! Top-level application state and layout: project panel on the left, render and scene
//! settings on the right, viewport in the centre.

use std::path::PathBuf;
use std::sync::Arc;

use aktis_pt::{PathTracer, PtView};
use aktis_render::preview::PreviewRenderer;
use aktis_render::{GpuContext, RenderEngine};
use aktis_scene::{Camera, Scene};
use anyhow::Context;
use eframe::egui_wgpu;
use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::cli::{Args, LARGE_RADIUS};
use crate::denoising::{self, DenoiseSettings, Denoising};
use crate::fly::{FlyCamera, MoveKeys};
use crate::loader::{LoadPoll, LoadRequest, LoadStage, LoadTask, LoadedWorld, Reuse};
use crate::project::{PanelAction, ProjectPanel, ProjectSettings, Shown};
use crate::pt_panel::{self, ProgressClock, SavedPtSettings};
use crate::shader_pack::{self, PackWorld, SavedShaderPacks, ShaderPackChoice, ShaderPacks};
use crate::viewport::{Engines, Source, Viewport, pixel_size};

/// eframe storage key for [`Saved`].
const STORAGE_KEY: &str = "aktis";

/// The engine shown in the viewport.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
enum EngineChoice {
    /// Rasterized preview.
    #[default]
    Preview,
    /// Path tracer (the preview stands in while the camera moves).
    PathTracer,
    /// Shader-pack engine (the preview stands in until the pack is built).
    ShaderPack,
}

/// State kept between runs (eframe storage).
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    project: ProjectSettings,
    scene: Scene,
    speed: Option<f32>,
    engine: EngineChoice,
    path_tracer: SavedPtSettings,
    denoise: DenoiseSettings,
    shader_packs: SavedShaderPacks,
}

/// Summary of the uploaded world, for the project panel.
struct WorldInfo {
    name: String,
    radius: i32,
    quads: u64,
    draws: u64,
    gpu_mib: f64,
    /// Path-tracer GPU memory; `None` if its upload failed.
    pt_mib: Option<f64>,
    /// Resource packs on top of the jar.
    packs: usize,
    /// Problems with resource packs, shown under the stats.
    pack_warnings: Vec<String>,
    load_seconds: f32,
    /// Loaded from the project panel (not the command line), so it is reopened next run.
    from_panel: bool,
    /// What was loaded (the packs panel compares and reuses it for Apply).
    request: LoadRequest,
    /// The world's blocks, kept so Apply skips reading chunks.
    blocks: Reuse,
    /// This load reused the previous load's blocks.
    reused: bool,
    /// Texture array: layers, layer size, size without the cap, layers scaled down, bytes.
    textures: TextureInfo,
    /// What the shader-pack engine builds its geometry from.
    pack_world: Arc<PackWorld>,
}

/// Summary of a world's texture array.
#[derive(Debug, Clone, Copy)]
struct TextureInfo {
    layers: u32,
    size: u32,
    natural_size: u32,
    downscaled: u32,
    bytes: u64,
    /// Layers with a LabPBR normal / specular map.
    pbr: (u32, u32),
}

impl TextureInfo {
    fn of(t: &aktis_assets::TextureArray) -> Self {
        Self {
            layers: t.layer_count(),
            size: t.size(),
            natural_size: t.natural_size(),
            downscaled: t.downscaled(),
            bytes: t.bytes(),
            pbr: t.pbr_layer_counts(),
        }
    }

    /// "1250 × 128 px · 104 MiB", plus LabPBR map counts and "(37 scaled down from up to
    /// 512 px)" when they apply. Memory includes the PBR maps.
    fn label(&self) -> String {
        let mut s = format!(
            "{} × {} px · {:.0} MiB",
            self.layers,
            self.size,
            self.bytes as f64 / 1048576.0
        );
        if self.pbr != (0, 0) {
            s.push_str(&format!(
                ", LabPBR: {} normal, {} specular maps",
                self.pbr.0, self.pbr.1
            ));
        }
        if self.downscaled > 0 {
            s.push_str(&format!(
                " ({} scaled down from up to {} px)",
                self.downscaled, self.natural_size
            ));
        }
        s
    }
}

/// A load in progress and what to do when it finishes.
struct PendingLoad {
    task: LoadTask,
    request: LoadRequest,
    from_panel: bool,
    /// Camera to restore instead of the default placement (reopening the last session).
    camera: Option<Camera>,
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
    project: ProjectPanel,
    egui_ctx: egui::Context,
    render_state: egui_wgpu::RenderState,
    gpu: GpuContext,
    preview: PreviewRenderer,
    path_tracer: PathTracer,
    engine: EngineChoice,
    /// The shader-pack engine and its background build.
    shader_packs: ShaderPacks,
    /// Shader-pack choices per instance (saved).
    shader_pack_choices: SavedShaderPacks,
    /// The chosen instance's `shaderpacks/` contents and the game folder they belong to
    /// (`None` = list it again).
    shader_packs_found: Option<(PathBuf, Option<Vec<PathBuf>>)>,
    /// `--shaderpack`: the pack for this run (not saved), and the engine to save instead.
    shader_pack_override: Option<(PathBuf, EngineChoice)>,
    viewport: Viewport,
    /// Bumped whenever the preview's world changes.
    world_version: u64,
    world: Option<WorldInfo>,
    load: Option<PendingLoad>,
    /// Last load or render error, shown in the viewport.
    error: Option<String>,
    frame_rate: FrameRate,
    /// Where a right-drag look started (points); the cursor is held there while it lasts.
    look_anchor: Option<egui::Pos2>,
    /// Result of the last "Save PNG…": the file written, or an error message.
    export_status: Option<Result<PathBuf, String>>,
    /// The path tracer is paused (keeps its image, adds no samples).
    pt_paused: bool,
    /// Render time of the path tracer's current image.
    pt_clock: ProgressClock,
    /// Denoise settings (shown only in builds with OIDN).
    denoise_settings: DenoiseSettings,
    /// The denoiser worker and its latest result.
    denoising: Denoising,
}

/// Cursor grab while looking around. winit can lock the cursor in place on macOS; Windows
/// (and X11) only support confining it to the window, so there the cursor is put back where
/// the drag started when it ends.
const LOOK_GRAB: egui::CursorGrab = if cfg!(target_os = "macos") {
    egui::CursorGrab::Locked
} else {
    egui::CursorGrab::Confined
};

impl AktisApp {
    /// Creates the app on eframe's wgpu device, restores saved choices and starts loading:
    /// the world from `args` if given, else the last session's world.
    pub fn new(cc: &eframe::CreationContext<'_>, args: Args) -> anyhow::Result<Self> {
        let render_state = cc
            .wgpu_render_state
            .clone()
            .context("Aktis needs eframe's wgpu renderer")?;
        let gpu = GpuContext {
            device: render_state.device.clone(),
            queue: render_state.queue.clone(),
        };
        let saved: Saved = cc
            .storage
            .and_then(|s| eframe::get_value(s, STORAGE_KEY))
            .unwrap_or_default();
        let preview = PreviewRenderer::new(&gpu);
        let mut path_tracer = PathTracer::new(&gpu);
        path_tracer.settings = saved.path_tracer.to_settings();
        let mut app = Self {
            scene: saved.scene,
            fly: FlyCamera {
                speed: saved.speed.unwrap_or(FlyCamera::default().speed),
            },
            project: ProjectPanel::new(saved.project),
            egui_ctx: cc.egui_ctx.clone(),
            render_state,
            gpu,
            preview,
            path_tracer,
            engine: saved.engine,
            shader_packs: ShaderPacks::default(),
            shader_pack_choices: saved.shader_packs,
            shader_packs_found: None,
            shader_pack_override: None,
            viewport: Viewport::default(),
            world_version: 0,
            world: None,
            load: None,
            error: None,
            frame_rate: FrameRate::default(),
            look_anchor: None,
            export_status: None,
            pt_paused: false,
            pt_clock: ProgressClock::default(),
            denoise_settings: saved.denoise,
            denoising: Denoising::default(),
        };
        if let Some(pack) = args.shaderpack {
            app.shader_pack_override = Some((pack, app.engine));
            app.engine = EngineChoice::ShaderPack;
        }
        let sel = app.project.settings.selection.normalized();
        if let (Some(jar), Some(world)) = (args.jar, args.world) {
            if args.radius > LARGE_RADIUS {
                log::warn!(
                    "radius {} is above {LARGE_RADIUS}; loading may be slow",
                    args.radius
                );
            }
            let request = LoadRequest {
                jar,
                packs: args.packs,
                max_texture_size: aktis_assets::clamp_texture_size_cap(
                    app.project.settings.max_texture_size,
                ),
                world,
                radius: args.radius,
                center: args.center,
                min_y: sel.min_y,
                max_y: sel.max_y,
            };
            app.start_load(request, false, None, None);
        } else if app.project.settings.reopen {
            match app.project.settings.request(app.project.instances()) {
                Some(request) => {
                    let camera = Some(app.scene.camera.clone());
                    app.start_load(request, true, camera, None);
                }
                None => log::info!("last world is no longer available; not reopening it"),
            }
        }
        Ok(app)
    }

    /// Starts a background load. `camera` is kept instead of the default placement; `reuse`
    /// skips reading chunks (only for a request with the same blocks).
    fn start_load(
        &mut self,
        request: LoadRequest,
        from_panel: bool,
        camera: Option<Camera>,
        reuse: Option<Reuse>,
    ) {
        log::info!(
            "loading {} (radius {}, y {}..{}, {} packs{})",
            request.world.display(),
            request.radius,
            request.min_y,
            request.max_y,
            request.packs.len(),
            if reuse.is_some() {
                ", reusing blocks"
            } else {
                ""
            }
        );
        let ctx = self.egui_ctx.clone();
        self.error = None;
        // Replacing a running load drops (cancels) it.
        self.load = Some(PendingLoad {
            task: LoadTask::spawn(request.clone(), reuse, move || ctx.request_repaint()),
            request,
            from_panel,
            camera,
        });
    }

    fn poll_load(&mut self) {
        let Some(pending) = &mut self.load else {
            return;
        };
        if let LoadPoll::Finished(result) = pending.task.poll() {
            let pending = self.load.take().expect("load is running");
            match result {
                Ok(w) => self.install_world(*w, &pending),
                Err(e) => self.error = Some(format!("{e:#}")),
            }
        }
    }

    fn install_world(&mut self, w: LoadedWorld, pending: &PendingLoad) {
        if let Err(e) = self
            .preview
            .upload_world(&self.gpu, &w.mesh, w.assets.textures())
        {
            log::error!("upload failed: {e}");
            self.error = Some(format!("Can't show this world: {e}"));
            return;
        }
        // The preview works without the path tracer, so a failure here only disables it.
        let pt_mib = match self.path_tracer.upload_world(
            &self.gpu,
            &w.quad_grid,
            w.mesh.origin,
            w.assets.textures(),
        ) {
            Ok(()) => Some(self.path_tracer.stats().gpu_bytes as f64 / 1048576.0),
            Err(e) => {
                log::error!("path tracer upload failed: {e}");
                self.path_tracer.clear_world();
                None
            }
        };
        let stats = self.preview.stats();
        log::info!(
            "world '{}' ready in {:.1} s: {} quads, {:.1} MiB on the GPU",
            w.name,
            w.seconds,
            stats.quads,
            stats.gpu_bytes as f64 / 1048576.0
        );
        let pack_world = Arc::new(PackWorld {
            mesh: w.mesh,
            grid: Arc::clone(&w.grid),
            assets: w.assets,
            celestial: w.celestial,
            render_distance: (pending.request.radius as f32 + 0.5) * 16.0,
        });
        if let Some(camera) = &pending.camera {
            self.scene.camera = camera.clone();
        } else {
            self.scene.camera = overview_camera(w.center.as_vec3(), &self.scene.camera);
        }
        self.world = Some(WorldInfo {
            blocks: Reuse {
                name: w.name.clone(),
                center: w.center,
                grid: w.grid,
                entities: w.entities,
            },
            reused: w.reused,
            textures: TextureInfo::of(pack_world.assets.textures()),
            pack_world,
            name: w.name,
            radius: pending.request.radius,
            quads: stats.quads,
            draws: stats.draws,
            gpu_mib: stats.gpu_bytes as f64 / 1048576.0,
            pt_mib,
            packs: w.packs_used,
            pack_warnings: w.pack_warnings,
            load_seconds: w.seconds,
            from_panel: pending.from_panel,
            request: pending.request.clone(),
        });
        self.world_version += 1;
        self.error = pt_mib.is_none().then(|| {
            "The path tracer can't hold this world (see the log); the preview still works."
                .to_owned()
        });
    }

    /// Right-drag look: hides and grabs the cursor for the drag and turns the camera by raw
    /// mouse motion (which keeps coming while the cursor is held still), then shows the cursor
    /// again where the drag started. Returns whether the camera is being turned.
    fn mouse_look(&mut self, ctx: &egui::Context, response: &egui::Response) -> bool {
        if self.look_anchor.is_none() && response.drag_started_by(egui::PointerButton::Secondary) {
            let anchor = ctx
                .input(|i| i.pointer.press_origin())
                .or_else(|| response.interact_pointer_pos());
            if let Some(anchor) = anchor {
                self.look_anchor = Some(anchor);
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
        self.fly.look(&mut self.scene.camera, motion);
        if !still_down {
            self.look_anchor = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(egui::CursorGrab::None));
            ctx.send_viewport_cmd(egui::ViewportCommand::CursorPosition(anchor));
            ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(true));
        }
        true
    }

    /// Game folder of the chosen instance (the key for shader-pack choices; empty without
    /// one).
    fn instance_key(&self) -> PathBuf {
        self.project.settings.instance.clone().unwrap_or_default()
    }

    /// The shader pack to render with: `--shaderpack`, else the instance's choice.
    fn chosen_shader_pack(&self) -> Option<PathBuf> {
        match &self.shader_pack_override {
            Some((p, _)) => Some(p.clone()),
            None => self
                .shader_pack_choices
                .get(&self.instance_key())
                .and_then(|c| c.selected.clone()),
        }
    }

    /// Picks up a finished shader-pack build and, with the Shader Pack engine selected,
    /// starts one when the pack or the world changed.
    fn sync_shader_pack(&mut self) {
        let world = self
            .world
            .as_ref()
            .map(|w| (self.world_version, &w.pack_world));
        if self.shader_packs.poll(world) {
            self.viewport.invalidate();
        }
        // Wait for a running load: its world would make the build start over.
        if self.engine == EngineChoice::ShaderPack && self.load.is_none() {
            let pack = self.chosen_shader_pack();
            let ctx = self.egui_ctx.clone();
            let world = self
                .world
                .as_ref()
                .map(|w| (self.world_version, &w.pack_world));
            self.shader_packs
                .sync(&self.gpu, pack.as_deref(), world, move || {
                    ctx.request_repaint()
                });
        }
    }

    /// The Render panel's shader-pack section.
    fn shader_pack_ui(&mut self, ui: &mut egui::Ui) {
        let key = self.instance_key();
        // List the instance's shaderpacks/ when the instance changed or after Rescan.
        if self
            .shader_packs_found
            .as_ref()
            .is_none_or(|(k, found)| k != &key || found.is_none() && !k.as_os_str().is_empty())
        {
            let found = (!key.as_os_str().is_empty())
                .then(|| aktis_sp::find_packs(&key.join("shaderpacks")));
            self.shader_packs_found = Some((key.clone(), found));
        }
        let status = self.shader_packs.status();
        let errors = self.shader_packs.errors().to_vec();
        let found = &mut self.shader_packs_found.as_mut().expect("listed").1;
        let choice: &mut ShaderPackChoice = self.shader_pack_choices.entry(key).or_default();
        let action = shader_pack::ui(
            ui,
            choice,
            found,
            self.shader_pack_override.as_ref().map(|(p, _)| p.as_path()),
            &status,
            &errors,
        );
        if action.reload {
            self.shader_packs.reload();
        }
    }

    fn project_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Project");
        let loading = self.load.is_some();
        let shown = self
            .world
            .as_ref()
            .map(|w| (w.request.clone(), w.textures.layers));
        let shown = shown.as_ref().map(|(request, layers)| Shown {
            request,
            texture_layers: *layers,
        });
        match self
            .project
            .ui(ui, loading, self.scene.camera.position, shown)
        {
            Some(PanelAction::Load(request)) => self.start_load(request, true, None, None),
            Some(PanelAction::Apply(request)) => {
                let from_panel = self.world.as_ref().is_none_or(|w| w.from_panel);
                let reuse = self
                    .world
                    .as_ref()
                    .filter(|w| w.request.same_blocks(&request))
                    .map(|w| w.blocks.clone());
                let camera = Some(self.scene.camera.clone());
                self.start_load(request, from_panel, camera, reuse);
            }
            Some(PanelAction::Cancel) => {
                self.load = None;
                log::info!("load cancelled");
            }
            None => {}
        }

        if let Some(w) = &self.world {
            ui.separator();
            ui.heading("Loaded");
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
                ui.label("Path tracer");
                ui.label(match w.pt_mib {
                    Some(mib) => format!("{mib:.0} MiB"),
                    None => "unavailable".to_owned(),
                });
                ui.end_row();
                ui.label("Packs");
                ui.label(match w.packs {
                    0 => "vanilla".to_owned(),
                    n => n.to_string(),
                });
                ui.end_row();
                ui.label("Textures");
                ui.label(w.textures.label());
                ui.end_row();
                ui.label("Load time");
                ui.label(if w.reused {
                    format!("{:.1} s (blocks reused)", w.load_seconds)
                } else {
                    format!("{:.1} s", w.load_seconds)
                });
                ui.end_row();
            });
            for warning in &w.pack_warnings {
                ui.colored_label(ui.visuals().warn_fg_color, warning);
            }
            if !w.from_panel {
                ui.weak("From the command line");
            }
        }
    }
    fn settings_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Render");
        let before = self.engine;
        ui.radio_value(&mut self.engine, EngineChoice::Preview, self.preview.name());
        ui.radio_value(
            &mut self.engine,
            EngineChoice::PathTracer,
            self.path_tracer.name(),
        )
        .on_hover_text("The preview is shown while the camera moves.");
        ui.radio_value(
            &mut self.engine,
            EngineChoice::ShaderPack,
            self.shader_packs.engine.name(),
        )
        .on_hover_text(
            "An OptiFine/Iris shader pack, such as BSL or Complementary. Default options only.",
        );
        let mut changed = self.engine != before;
        if self.engine == EngineChoice::ShaderPack {
            self.shader_pack_ui(ui);
        }
        if self.engine == EngineChoice::PathTracer {
            let progress = self.path_tracer.progress();
            let has_maps = self.path_tracer.has_pbr_maps();
            let action = pt_panel::ui(
                ui,
                &mut self.path_tracer.settings,
                has_maps,
                &mut self.scene.camera.exposure,
                &mut self.pt_paused,
                progress,
                &self.pt_clock,
            );
            changed |= action.invalidate;
            if action.restart {
                self.path_tracer.reset();
                ui.ctx().request_repaint();
            }
            if self.path_tracer.settings.view == PtView::Path {
                let before = self.denoise_settings;
                let action = denoising::ui(
                    ui,
                    &mut self.denoise_settings,
                    self.denoising.status(),
                    denoising::can_denoise_now(progress, self.pt_paused),
                );
                if action.now {
                    self.denoising.denoise_now(&self.gpu, &self.path_tracer);
                }
                if action.now || self.denoise_settings != before {
                    ui.ctx().request_repaint();
                }
            }
        }
        if changed {
            self.viewport.invalidate();
        }
        self.export_ui(ui);

        ui.separator();
        ui.heading("Camera");
        let cam = &mut self.scene.camera;
        ui.label(format!(
            "Position {:.1}, {:.1}, {:.1}",
            cam.position.x, cam.position.y, cam.position.z
        ));
        ui.label(format!("Yaw {:.1}°, pitch {:.1}°", cam.yaw, cam.pitch));
        ui.add(egui::Slider::new(&mut cam.roll, -180.0..=180.0).text("Roll (°)"))
            .on_hover_text(
                "Tilts the camera around its view direction; positive turns it clockwise. \
                 0 = level. The fly camera keeps the roll.",
            );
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
        ui.add(
            egui::Slider::new(&mut self.scene.sun.angular_diameter, 0.0..=10.0)
                .text("Size (°)"),
        )
        .on_hover_text("Apparent sun diameter: 0.53° is the real sun; larger = softer shadows. Path tracer only.");
        ui.add(egui::Slider::new(&mut self.scene.sky.turbidity, 1.7..=10.0).text("Haze"))
            .on_hover_text(
                "Atmospheric turbidity: 2 very clear, 3 clear, 6 hazy. Path tracer only.",
            );

        ui.separator();
        ui.heading("Fog");
        fog_ui(ui, &mut self.scene.fog);

        ui.separator();
        ui.collapsing("Controls", |ui| {
            ui.label("W A S D: move");
            ui.label("Space / Shift: up / down");
            ui.label("Ctrl: move faster");
            ui.label("Right-drag: look around");
            ui.label("Scroll: change speed");
        });
    }

    /// "Save PNG…": saves the selected engine's current image at viewport size.
    fn export_ui(&mut self, ui: &mut egui::Ui) {
        let (output, samples) = match self.engine {
            EngineChoice::Preview => (self.preview.output(), None),
            EngineChoice::PathTracer => (
                self.path_tracer.output(),
                self.path_tracer.progress().map(|p| p.samples),
            ),
            EngineChoice::ShaderPack => (self.shader_packs.engine.output(), None),
        };
        // Shader packs: only once the still view has warmed up.
        let warming = self.engine == EngineChoice::ShaderPack
            && self
                .shader_packs
                .engine
                .warm_up()
                .is_some_and(|w| !w.is_done());
        let clicked = ui
            .add_enabled(output.is_some() && !warming, egui::Button::new("Save PNG…"))
            .on_hover_text(
                "Saves the image shown for the selected engine (path tracer: its current \
                 samples, denoised first when Denoise shows the denoised image; shader \
                 pack: once its warm-up frames are done) at the viewport's size.",
            )
            .clicked();
        if clicked && let Some(out) = output {
            // Save PNG saves what is shown: with "Denoised" selected, denoise first if needed.
            let denoised = self.engine == EngineChoice::PathTracer
                && self.denoising.prepare_export(
                    &self.gpu,
                    &mut self.path_tracer,
                    &self.denoise_settings,
                    self.scene.camera.exposure,
                );
            let world = self.world.as_ref().map_or("aktis", |w| w.name.as_str());
            let name = match (self.engine, self.shader_packs.built_name()) {
                (EngineChoice::ShaderPack, Some(pack)) => shader_pack::image_name(world, &pack),
                _ => default_image_name(world, samples, denoised),
            };
            let picked = rfd::FileDialog::new()
                .set_title("Save image")
                .add_filter("PNG image", &["png"])
                .set_file_name(name)
                .save_file();
            if let Some(path) = picked {
                let path = with_png_extension(path);
                self.export_status = Some(
                    aktis_render::export::save_png(&self.gpu, &out.texture, &path)
                        .map(|()| path)
                        .map_err(|e| {
                            log::error!("export failed: {e}");
                            e.to_string()
                        }),
                );
            }
        }
        match &self.export_status {
            Some(Ok(path)) => {
                ui.weak(format!("Saved {}", path.display()));
            }
            Some(Err(e)) => {
                ui.colored_label(egui::Color32::from_rgb(255, 120, 120), e);
            }
            None => {}
        }
    }

    fn viewport_ui(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        let ctx = ui.ctx().clone();

        // Input → camera.
        let (keys, raw_dt, scroll) = ui.input(|i| {
            (
                MoveKeys::from_input(i),
                i.unstable_dt,
                i.smooth_scroll_delta.y,
            )
        });
        let dt = raw_dt.min(0.1);
        let keys = if ctx.egui_wants_keyboard_input() {
            MoveKeys::default()
        } else {
            keys
        };
        let looking = self.mouse_look(&ctx, &response);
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
        let engines = Engines {
            preview: &mut self.preview,
            active: match self.engine {
                EngineChoice::Preview => None,
                EngineChoice::PathTracer => Some(&mut self.path_tracer as &mut dyn RenderEngine),
                // The preview stands in until the pack is built.
                EngineChoice::ShaderPack if self.shader_packs.engine.is_ready() => {
                    Some(&mut self.shader_packs.engine as &mut dyn RenderEngine)
                }
                EngineChoice::ShaderPack => None,
            },
            paused: self.pt_paused,
        };
        let mut shown_source = Source::Preview;
        let mut shown_progress = None;
        let mut shown_warm_up = None;
        let key = (self.scene.clone(), size, self.world_version);
        match self
            .viewport
            .render(&self.render_state, &self.gpu, engines, key, active)
        {
            Ok(shown) => {
                shown_source = shown.source;
                shown_progress = shown.progress;
                shown_warm_up = shown.warm_up;
                if self.engine == EngineChoice::PathTracer {
                    self.pt_clock
                        .update(shown.progress, std::time::Duration::from_secs_f32(raw_dt));
                }
                if let Some(id) = shown.texture {
                    let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                    ui.painter().image(id, rect, uv, egui::Color32::WHITE);
                }
                if shown.wants_redraw {
                    ctx.request_repaint();
                }
                let denoise_active = self.engine == EngineChoice::PathTracer
                    && self.path_tracer.settings.view == PtView::Path;
                if self.denoising.frame(
                    &self.gpu,
                    &mut self.path_tracer,
                    &self.denoise_settings,
                    self.scene.camera.exposure,
                    denoise_active,
                ) {
                    ctx.request_repaint_after(std::time::Duration::from_millis(30));
                }
            }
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
                "{}  ·  {}  ·  speed {:.1} blocks/s",
                self.frame_rate.label(),
                match (shown_source, shown_progress) {
                    (Source::Active, _) if self.engine == EngineChoice::ShaderPack => {
                        let mut s = format!(
                            "{} · {}",
                            self.shader_packs.engine.name(),
                            self.shader_packs.built_name().unwrap_or_default()
                        );
                        if let Some(w) = shown_warm_up.filter(|w| !w.is_done()) {
                            s.push_str(&format!(" · warming up {} / {}", w.samples, w.target));
                        }
                        s
                    }
                    (Source::Active, Some(p)) if p.target > 1 => format!(
                        "{} {} / {} spp{}{}",
                        self.path_tracer.name(),
                        p.samples,
                        p.target,
                        if self.pt_paused { " (paused)" } else { "" },
                        if self.path_tracer.showing_denoised() {
                            " · denoised"
                        } else {
                            ""
                        }
                    ),
                    (Source::Active, _) => self.path_tracer.name().to_owned(),
                    (Source::Preview, _) => self.preview.name().to_owned(),
                },
                self.fly.speed
            ),
            egui::Color32::WHITE,
        );
        let message = if let Some(e) = &self.error {
            Some((e.clone(), egui::Color32::from_rgb(255, 120, 120)))
        } else if let Some(pending) = &self.load {
            let text = match pending.task.stage() {
                LoadStage::Chunks(done, total) => format!("Loading chunks {done} / {total}…"),
                LoadStage::Assets => "Loading block models and textures…".to_owned(),
                LoadStage::Meshing => "Building meshes…".to_owned(),
                LoadStage::Grid => "Preparing the path tracer…".to_owned(),
            };
            Some((text, egui::Color32::WHITE))
        } else if self.engine == EngineChoice::ShaderPack && !self.shader_packs.engine.is_ready() {
            match self.shader_packs.status() {
                shader_pack::Status::Working(..) | shader_pack::Status::Ready { .. } => {
                    let name = self
                        .chosen_shader_pack()
                        .map(|p| crate::packs::pack_name(&p))
                        .unwrap_or_default();
                    Some((
                        format!("Preparing {name}… (the preview is shown meanwhile)"),
                        egui::Color32::WHITE,
                    ))
                }
                shader_pack::Status::NoPack => Some((
                    "Choose a shader pack in the Render panel.".to_owned(),
                    egui::Color32::WHITE,
                )),
                shader_pack::Status::Failed(_) => Some((
                    "The shader pack couldn't be built; see the Render panel.".to_owned(),
                    egui::Color32::from_rgb(255, 120, 120),
                )),
            }
        } else if self.world.is_none() {
            Some((
                "Choose a Minecraft instance and a world in the Project panel, then press Load."
                    .to_owned(),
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

/// The Fog section: height fog settings (`scene.fog`). Changing them restarts the path
/// tracer like any scene change.
fn fog_ui(ui: &mut egui::Ui, fog: &mut aktis_scene::Fog) {
    ui.add(
        egui::Slider::new(&mut fog.density, 0.0..=0.5)
            .logarithmic(true)
            .smallest_positive(0.001)
            .text("Density"),
    )
    .on_hover_text(
        "How thick the fog is at the base height (extinction per block); 0 = no fog. The \
         path tracer scatters light in it (haze, light shafts); the preview fades to it.",
    );
    ui.add_enabled_ui(fog.density > 0.0, |ui| {
        ui.add(
            egui::Slider::new(&mut fog.height_falloff, 0.01..=1.0)
                .logarithmic(true)
                .text("Height falloff"),
        )
        .on_hover_text("How fast the fog thins out going up: 0.1 = to 1/e every 10 blocks.");
        ui.add(egui::Slider::new(&mut fog.base_height, -64.0..=320.0).text("Base height"))
            .on_hover_text(
                "World height (y) where the density applies; thicker below, thinner above.",
            );
        ui.horizontal(|ui| {
            let mut c = fog.color.to_array();
            if ui.color_edit_button_rgb(&mut c).changed() {
                fog.color = Vec3::from(c);
            }
            ui.label("Colour");
        })
        .response
        .on_hover_text(
            "Share of light the fog scatters per colour (the rest it absorbs): white = bright \
             haze, dark = smoke.",
        );
        ui.add(egui::Slider::new(&mut fog.anisotropy, -0.9..=0.9).text("Forward scattering"))
            .on_hover_text(
                "Henyey–Greenstein g: above 0 the fog glows around the sun and shows shafts \
                 towards it; 0 scatters evenly. Path tracer only.",
            );
    });
}

/// Suggested file name for a saved image: the world name made file-safe, plus the sample
/// count for path-traced images (`None` = preview) and whether the image is denoised.
fn default_image_name(world: &str, samples: Option<u32>, denoised: bool) -> String {
    let safe: String = world
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let stem = if safe.trim().is_empty() {
        "aktis".to_owned()
    } else {
        safe.trim().to_owned()
    };
    match samples {
        Some(n) if denoised => format!("{stem} {n}spp denoised.png"),
        Some(n) => format!("{stem} {n}spp.png"),
        None => format!("{stem} preview.png"),
    }
}

/// Adds `.png` unless the path already ends in it (any case).
fn with_png_extension(path: PathBuf) -> PathBuf {
    let is_png = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"));
    if is_png {
        path
    } else {
        let mut s = path.into_os_string();
        s.push(".png");
        PathBuf::from(s)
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

/// A camera 40 blocks south-east of `target` and 30 up, looking at it (other lens settings
/// kept from `base`).
fn overview_camera(target: Vec3, base: &Camera) -> Camera {
    let eye = target + Vec3::new(40.0, 30.0, 40.0);
    let dir = (target - eye).normalize();
    Camera {
        position: eye,
        yaw: (-dir.x).atan2(dir.z).to_degrees().rem_euclid(360.0),
        pitch: (-dir.y).asin().to_degrees(),
        ..base.clone()
    }
}

impl eframe::App for AktisApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let mut project = self.project.settings.clone();
        project.reopen = self.world.as_ref().is_some_and(|w| w.from_panel);
        let saved = Saved {
            project,
            scene: self.scene.clone(),
            speed: Some(self.fly.speed),
            // `--shaderpack` isn't remembered: save the engine chosen before it.
            engine: match &self.shader_pack_override {
                Some((_, before)) if self.engine == EngineChoice::ShaderPack => *before,
                _ => self.engine,
            },
            path_tracer: SavedPtSettings::from_settings(&self.path_tracer.settings),
            denoise: self.denoise_settings,
            shader_packs: self.shader_pack_choices.clone(),
        };
        eframe::set_value(storage, STORAGE_KEY, &saved);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_load();
        self.sync_shader_pack();
        egui::Panel::left("project").show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| self.project_ui(ui));
        });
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
    fn overview_camera_looks_at_target() {
        let target = Vec3::new(-480.0, 66.0, 320.0);
        let cam = overview_camera(target, &Camera::default());
        let to_target = (target - cam.position).normalize();
        assert!(cam.forward().abs_diff_eq(to_target, 1e-5));
        assert_eq!(cam.fov_y, Camera::default().fov_y);
    }

    #[test]
    fn image_names_are_file_safe() {
        assert_eq!(
            default_image_name("My World", Some(256), false),
            "My World 256spp.png"
        );
        assert_eq!(
            default_image_name("My World", Some(256), true),
            "My World 256spp denoised.png"
        );
        assert_eq!(
            default_image_name("a/b:c*", None, false),
            "a_b_c_ preview.png"
        );
        assert_eq!(default_image_name("  ", Some(1), false), "aktis 1spp.png");
        assert_eq!(default_image_name("Höhle", None, true), "Höhle preview.png");
    }

    #[test]
    fn png_extension_is_added_once() {
        assert_eq!(with_png_extension("a/b".into()), PathBuf::from("a/b.png"));
        assert_eq!(
            with_png_extension("a/b.PNG".into()),
            PathBuf::from("a/b.PNG")
        );
        assert_eq!(
            with_png_extension("a/b.jpg".into()),
            PathBuf::from("a/b.jpg.png")
        );
    }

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
