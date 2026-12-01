//! Top-level application state and layout: project panel on the left, render and scene
//! settings on the right, viewport in the centre.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use aktis_pt::{PathTracer, PtView};
use aktis_render::preview::PreviewRenderer;
use aktis_render::{GpuContext, RenderEngine};
use aktis_scene::timeline::Timeline;
use aktis_scene::{Camera, Scene};
use anyhow::Context;
use eframe::egui_wgpu;
use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::animate::{self, CameraOverride};
use crate::budget::{Budget, Fitted};
use crate::cli::Args;
use crate::denoising::{self, DenoiseSettings, Denoising};
use crate::ffmpeg::{self, Encoder, Ffmpeg};
use crate::fly::{FlyCamera, MoveKeys};
use crate::history::History;
use crate::job::{JobKind, JobStatus, JobTarget};
use crate::job_runner::{JobEngines, JobRunner};
use crate::loader::{
    LoadPoll, LoadRequest, LoadStage, LoadTask, LoadedWorld, MeshTask, Residency, Reuse,
    residency_plan,
};
use crate::orbit::Orbit;
use crate::output::{self, OutputFormat, OutputSettings, RenderSize};
use crate::playback::{self, Playback};
use crate::project::{PanelAction, ProjectPanel, ProjectSettings, SelectionSettings, Shown};
use crate::project_dir;
use crate::project_file::{
    EngineChoice, EngineSection, PacksSection, ProjectFile, ProjectMode, View, WorldSection,
};
use crate::pt_panel::{self, ProgressClock, SavedPtSettings};
use crate::queue::{self, NewJob, QueueStatus, RenderQueue};
use crate::recent::{self, Library, RecentProject, Recents};
use crate::shader_pack::{self, PackWorld, SavedShaderPacks, ShaderPackChoice, ShaderPacks};
use crate::timeline_panel::{self, PanelState};
use crate::viewport::{Engines, FrameKey, Source, Viewport, frame_guide, pixel_size};
use aktis_render::catch_out_of_memory;

/// eframe storage key for [`Saved`].
const STORAGE_KEY: &str = "aktis";

/// File menu shortcuts.
const SHORTCUT_NEW: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::N);
const SHORTCUT_OPEN: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::O);
const SHORTCUT_SAVE: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::S);
const SHORTCUT_SAVE_AS: egui::KeyboardShortcut = egui::KeyboardShortcut::new(
    egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
    egui::Key::S,
);

/// Edit menu shortcuts.
const SHORTCUT_UNDO: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Z);
const SHORTCUT_REDO: egui::KeyboardShortcut = egui::KeyboardShortcut::new(
    egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
    egui::Key::Z,
);

/// A File menu action that replaces the project, so it asks about unsaved changes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReplaceProject {
    New,
    /// Open a project folder.
    Open,
    /// Open a project file: a format-1 file or a folder's `project.aktis.toml`.
    OpenFile,
    /// Open a queued job's snapshot as an untitled project.
    Job(u64),
}

/// An animation job waiting for "frames already there: Replace / Keep / Cancel".
struct PendingAdd {
    project: ProjectFile,
    name: String,
    kind: JobKind,
    frame: u32,
    target: JobTarget,
    video: Option<PathBuf>,
    existing: usize,
}

/// State kept between runs (eframe storage).
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    project: ProjectSettings,
    /// Install folders and pack lists shared by every project; `None` in saved state from
    /// before M9, which is seeded from `project` and `shader_packs`.
    library: Option<Library>,
    /// Recent projects, most recent first.
    recent: Recents,
    /// The open project's mode.
    mode: ProjectMode,
    /// The open Image project's views.
    views: Vec<View>,
    scene: Scene,
    speed: Option<f32>,
    engine: EngineChoice,
    path_tracer: SavedPtSettings,
    denoise: DenoiseSettings,
    /// Shader-pack lists from before M9 (now in `library`); read, never written.
    #[serde(skip_serializing)]
    shader_packs: SavedShaderPacks,
    /// The timeline being edited (also in the project file).
    timeline: Timeline,
    /// Output settings (also in the project file).
    output: OutputSettings,
    /// The open project file (a project folder's `project.aktis.toml`, or a format-1
    /// file); `None` = untitled.
    project_path: Option<PathBuf>,
    /// The open project's world when it couldn't be loaded (see `AktisApp::world_override`).
    world_override: Option<(WorldSection, PacksSection)>,
    /// Playhead time in seconds.
    playhead: f64,
    /// Bottom panel: open, tab, collapsed groups, zoom.
    timeline_panel: PanelState,
    /// What size the viewport renders at.
    render_size: RenderSize,
    /// The render queue.
    queue: RenderQueue,
    /// The ffmpeg chosen with "Choose…"; `None` = search automatically.
    ffmpeg_path: Option<PathBuf>,
}

impl Saved {
    /// Moves the library into place: from `library`, or for saved state older than M9 from
    /// the Project panel's and shader packs' lists (read, never written again).
    fn seed_library(&mut self) {
        let library = self.library.take().unwrap_or_else(|| Library {
            extra_dirs: std::mem::take(&mut self.project.extra_dirs),
            packs: std::mem::take(&mut self.project.packs),
            shader_packs: std::mem::take(&mut self.shader_packs),
        });
        self.project.extra_dirs = library.extra_dirs;
        self.project.packs = library.packs;
        self.shader_packs = library.shader_packs;
    }
}

/// Summary of the uploaded world, for the project panel.
struct WorldInfo {
    name: String,
    /// Radius loaded (lower than the request's when the memory budget lowered it).
    radius: i32,
    /// What the memory budget did on this load.
    fitted: Option<Fitted>,
    /// The centre came from re-centring (M8 task 9), so it may move again.
    auto_centre: bool,
    /// Far-terrain quads in the preview, while they're on the GPU.
    far_quads: Option<u64>,
    /// Quads of the meshed world (`None` until a mesh was built for an engine).
    quads: Option<u64>,
    /// Preview draws per frame and GPU memory, while its geometry is on the GPU.
    preview: Option<(u64, f64)>,
    /// Path-tracer GPU memory, while its data is on the GPU.
    pt_mib: Option<f64>,
    /// The path tracer couldn't hold this world (not retried until the next load).
    pt_failed: bool,
    /// Which engines' geometry is on the GPU.
    resident: Residency,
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
    /// Started by re-centring (M8 task 9): the centre follows the camera, not the user.
    recentre: bool,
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
    /// Geometry being built for an engine chosen after the load (ADR 0020).
    mesh_task: Option<MeshTask>,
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
    /// The keyframe timeline (M7; edited from task 5 on).
    timeline: Timeline,
    /// Output resolution, format and destination (M7; used from task 8 on).
    output: OutputSettings,
    /// The open project file (a project folder's `project.aktis.toml`, or a format-1
    /// file); `None` = untitled.
    project_path: Option<PathBuf>,
    /// The open project's mode (fixed per project; ADR 0022).
    mode: ProjectMode,
    /// The open Image project's views (kept and saved; edited from M9 task 8).
    views: Vec<View>,
    /// Recent projects (saved).
    recent: Recents,
    /// What the open project file holds (as last opened or saved), to tell whether there
    /// are unsaved changes; `None` for an untitled project.
    project_baseline: Option<ProjectFile>,
    /// The project's world and packs when they couldn't be loaded: Save writes these
    /// instead of the world on screen until the user loads a world.
    world_override: Option<(WorldSection, PacksSection)>,
    /// Messages about the open project (missing world, read or write errors); `true` =
    /// error. Shown under the menu bar until dismissed.
    project_notes: Vec<(bool, String)>,
    /// New/Open waiting for the "Save changes?" answer.
    confirm: Option<ReplaceProject>,
    /// The window title last sent.
    title: String,
    /// Playhead time in seconds (on a frame); the scene shown is the timeline here.
    playhead: f64,
    /// The fly camera's moves of animated camera values ("Camera not keyed").
    camera_override: CameraOverride,
    /// Bottom panel state.
    timeline_panel: PanelState,
    /// What size the viewport renders at (saved with the app).
    render_size: RenderSize,
    /// Undo/redo of the base scene and the timeline (not saved).
    history: History,
    /// Timeline playback.
    playback: Playback,
    /// When playback last advanced (`None` while paused).
    last_tick: Option<std::time::Instant>,
    /// The Orbit dialog's values while it is open.
    orbit_dialog: Option<Orbit>,
    /// The render queue (saved with the app).
    queue: RenderQueue,
    /// Start was pressed and the queue hasn't stopped.
    queue_running: bool,
    /// The chunk a re-centring load failed at (not retried until the camera moves on).
    recentre_failed: Option<(i32, i32)>,
    /// The queue's current job (preparing or rendering).
    queue_job: Option<u64>,
    /// The runner of the current job once it renders.
    job: Option<JobRunner>,
    /// The world load the queue started for its job.
    queue_loading: Option<LoadRequest>,
    /// The current job's shader pack (built instead of the editor's while the queue runs).
    queue_pack: Option<PathBuf>,
    /// The current job's engine: its geometry is kept on the GPU while the queue prepares
    /// or renders it, whichever engine the viewport shows (ADR 0020).
    queue_engine: Option<EngineChoice>,
    /// The editor's world when Start was pressed (loaded back when the queue stops).
    editor_world: Option<LoadRequest>,
    /// An animation job waiting for Replace / Keep / Cancel.
    queue_add: Option<PendingAdd>,
    /// "Stop rendering and quit?" is open.
    quit_confirm: bool,
    /// Quit was confirmed: let the window close.
    allow_close: bool,
    /// The ffmpeg chosen with "Choose…" (saved); `None` = search.
    ffmpeg_choice: Option<PathBuf>,
    /// The ffmpeg in use, or why there is none.
    ffmpeg: Result<Ffmpeg, String>,
    /// The running encode and its job.
    encoder: Option<(u64, Encoder)>,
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
        let mut saved: Saved = cc
            .storage
            .and_then(|s| eframe::get_value(s, STORAGE_KEY))
            .unwrap_or_default();
        saved.seed_library();
        let preview = PreviewRenderer::new(&gpu);
        let history = History::new(&saved.scene, &saved.timeline);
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
            mesh_task: None,
            error: None,
            frame_rate: FrameRate::default(),
            look_anchor: None,
            export_status: None,
            pt_paused: false,
            pt_clock: ProgressClock::default(),
            denoise_settings: saved.denoise,
            denoising: Denoising::default(),
            timeline: saved.timeline,
            output: saved.output,
            project_baseline: None,
            project_path: saved.project_path,
            mode: saved.mode,
            views: saved.views,
            recent: saved.recent,
            world_override: saved.world_override,
            project_notes: Vec::new(),
            confirm: None,
            title: String::new(),
            playhead: saved.playhead,
            camera_override: CameraOverride::default(),
            timeline_panel: saved.timeline_panel,
            render_size: saved.render_size,
            history,
            playback: Playback::default(),
            last_tick: None,
            orbit_dialog: None,
            queue: saved.queue.restored(),
            queue_running: false,
            recentre_failed: None,
            queue_job: None,
            job: None,
            queue_loading: None,
            queue_pack: None,
            queue_engine: None,
            editor_world: None,
            queue_add: None,
            quit_confirm: false,
            allow_close: false,
            ffmpeg: ffmpeg::find(saved.ffmpeg_path.as_deref()),
            ffmpeg_choice: saved.ffmpeg_path,
            encoder: None,
        };
        match &app.ffmpeg {
            Ok(f) => log::info!("ffmpeg {} at {}", f.version, f.path.display()),
            Err(e) => log::info!("video encoding unavailable: {e}"),
        }
        app.playhead = animate::snap(
            &app.timeline,
            app.playhead.clamp(0.0, app.timeline.duration),
        );
        // Compare the restored session with the file on disk (the session may hold unsaved
        // changes from the last run).
        if let Some(path) = &app.project_path {
            match ProjectFile::read(path) {
                Ok(file) => app.project_baseline = Some(file),
                Err(e) => {
                    log::warn!("last project: {e:#}");
                    app.project_notes.push((
                        false,
                        format!(
                            "The project file can't be read any more ({e:#}); Save writes it again."
                        ),
                    ));
                }
            }
        }
        if let Some(pack) = args.shaderpack {
            app.shader_pack_override = Some((pack, app.engine));
            app.engine = EngineChoice::ShaderPack;
        }
        let sel = app.project.settings.selection.normalized();
        if let (Some(jar), Some(world)) = (args.jar, args.world) {
            let request = LoadRequest {
                jar,
                packs: args.packs,
                max_texture_size: aktis_assets::clamp_texture_size_cap(
                    app.project.settings.max_texture_size,
                ),
                world,
                radius: args.radius,
                far_radius: args.far_radius.unwrap_or(sel.far_radius),
                center: args.center,
                min_y: sel.min_y,
                max_y: sel.max_y,
                memory_budget_gb: args.memory_budget_gb.unwrap_or(sel.memory_budget_gb),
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
            task: LoadTask::spawn(
                request.clone(),
                reuse,
                self.wanted_residency(),
                Some(Budget::new(request.memory_budget_gb, self.engines_in_use())),
                move || ctx.request_repaint(),
            ),
            request,
            from_panel,
            recentre: false,
            camera,
        });
    }

    /// Re-centring (M8 task 9, far-terrain.md → "Re-centring"): when the camera is more than
    /// half the detail radius (at least 2 chunks) from the detail area's centre, loads a new
    /// detail area (and far terrain) around it in the background, keeping the camera; the
    /// old world stays on screen until the new one is in. Not while loading, playing back
    /// or rendering jobs, and not when the user chose the centre.
    fn maybe_recentre(&mut self) {
        let Some(w) = &self.world else { return };
        let auto_centre = w.request.center.is_none() || w.auto_centre;
        if !auto_centre
            || self.load.is_some()
            || self.queue_running
            || self.job_active()
            || self.playback.is_playing()
        {
            return;
        }
        let camera = self.shown_scene().camera;
        let Some(target) =
            crate::loader::recentre_target(camera.position, w.blocks.center, w.radius)
        else {
            return;
        };
        let chunk = (target.0.div_euclid(16), target.1.div_euclid(16));
        if self.recentre_failed == Some(chunk) {
            return;
        }
        let request = LoadRequest {
            center: Some(target),
            ..w.request.clone()
        };
        log::info!(
            "re-centring the detail area on {}, {} (camera left it)",
            target.0,
            target.1
        );
        let from_panel = w.from_panel;
        let error = self.error.take();
        self.start_load(request, from_panel, Some(camera), None);
        self.error = error;
        if let Some(l) = &mut self.load {
            l.recentre = true;
        }
    }

    fn poll_load(&mut self) {
        let Some(pending) = &mut self.load else {
            return;
        };
        if let LoadPoll::Finished(result) = pending.task.poll() {
            let pending = self.load.take().expect("load is running");
            match result {
                Ok(w) => {
                    self.recentre_failed = None;
                    self.install_world(*w, &pending);
                }
                Err(e) => {
                    if pending.recentre
                        && let Some((x, z)) = pending.request.center
                    {
                        // Don't retry the same place every frame.
                        self.recentre_failed = Some((x.div_euclid(16), z.div_euclid(16)));
                    }
                    self.error = Some(format!("{e:#}"));
                }
            }
        }
    }

    fn install_world(&mut self, w: LoadedWorld, pending: &PendingLoad) {
        // The previous world's geometry goes first, so both are never on the GPU together.
        self.mesh_task = None;
        self.preview.clear_world();
        self.path_tracer.clear_world();
        self.shader_packs.release_world();
        let pack_world = Arc::new(PackWorld {
            grid: Arc::clone(&w.grid),
            entities: Arc::clone(&w.entities),
            assets: w.assets,
            celestial: w.celestial,
            render_distance: (w.radius as f32 + 0.5) * 16.0,
            far: w.far.clone(),
        });
        if let Some(camera) = &pending.camera {
            self.scene.camera = camera.clone();
        } else {
            self.scene.camera = overview_camera(w.center.as_vec3(), &self.scene.camera);
        }
        log::info!("world '{}' loaded in {:.1} s", w.name, w.seconds);
        self.world = Some(WorldInfo {
            blocks: Reuse {
                name: w.name.clone(),
                center: w.center,
                grid: w.grid,
                entities: w.entities,
                radius: w.radius,
                fitted: w.fitted.clone(),
                far: w.far.clone(),
            },
            reused: w.reused,
            fitted: w.fitted,
            textures: TextureInfo::of(pack_world.assets.textures()),
            pack_world,
            name: w.name,
            radius: w.radius,
            auto_centre: pending.recentre,
            far_quads: None,
            quads: None,
            preview: None,
            pt_mib: None,
            pt_failed: false,
            resident: Residency::default(),
            packs: w.packs_used,
            pack_warnings: w.pack_warnings,
            load_seconds: w.seconds,
            from_panel: pending.from_panel,
            request: pending.request.clone(),
        });
        self.world_version += 1;
        self.error = None;
        if let Some(mesh) = w.mesh {
            let wanted = Residency {
                preview: true,
                path_tracer: w.quad_grid.is_some(),
            };
            self.upload_geometry(
                wanted,
                &mesh,
                w.quad_grid.as_ref(),
                (w.far_mesh.as_ref(), w.far_field.as_ref()),
            );
        }
    }

    /// The geometry the viewport's engine and the queue's current job need (ADR 0020).
    fn wanted_residency(&self) -> Residency {
        self.engines_in_use()
            .into_iter()
            .map(Residency::for_engine)
            .fold(Residency::default(), Residency::union)
    }

    /// The engines in use: the viewport's and the queue's current job's (the memory budget
    /// sizes a load for the costliest).
    fn engines_in_use(&self) -> Vec<EngineChoice> {
        let job = self
            .job
            .as_ref()
            .map(|j| j.spec().engine)
            .or(self.queue_engine);
        std::iter::once(self.engine).chain(job).collect()
    }

    /// Whether `engine`'s geometry for the world on screen is on the GPU (shader packs are
    /// checked by the queue with `ShaderPacks::ready_for`).
    fn engine_resident(&self, engine: EngineChoice) -> bool {
        let need = Residency::for_engine(engine);
        self.world.as_ref().is_some_and(|w| {
            // Asking only for `need` frees nothing that matters here; only the build counts.
            residency_plan(need, w.resident, w.pt_failed).1.is_empty()
        })
    }

    /// Uploads freshly built geometry for `wanted` and records what is on the GPU.
    fn upload_geometry(
        &mut self,
        wanted: Residency,
        mesh: &aktis_render::mesh::WorldMesh,
        quad_grid: Option<&aktis_pt::accel::QuadGrid>,
        (far_mesh, far_field): (
            Option<&aktis_render::lod::FarMesh>,
            Option<&aktis_pt::far::FarField>,
        ),
    ) {
        let Some(w) = &mut self.world else {
            return;
        };
        w.quads = Some(mesh.stats.quads as u64);
        let textures = w.pack_world.assets.textures();
        // Uploads run in an out-of-memory error scope: a GPU that can't hold the world
        // disables that engine with a message instead of ending the app (ADR 0020).
        let device = &self.gpu.device;
        if wanted.preview {
            match catch_out_of_memory(device, || {
                self.preview.upload_world(&self.gpu, mesh, textures)
            })
            .and_then(|r| r)
            {
                Ok(()) => {
                    // Far terrain is drawn by the preview (M8 task 6); without GPU memory
                    // for it the detail area still shows.
                    if let Some(far) = far_mesh
                        && let Err(e) = catch_out_of_memory(device, || {
                            self.preview.upload_far(&self.gpu, far, mesh.origin)
                        })
                    {
                        log::error!("far terrain upload failed: {e}");
                        self.preview.clear_far();
                        self.error = Some(format!("Can't show the far terrain: {e}"));
                    }
                    let stats = self.preview.stats();
                    w.preview = Some((stats.draws, stats.gpu_bytes as f64 / 1048576.0));
                    w.far_quads = (stats.far_quads > 0).then_some(stats.far_quads);
                    w.resident.preview = true;
                }
                Err(e) => {
                    log::error!("upload failed: {e}");
                    self.preview.clear_world();
                    self.error = Some(format!("Can't show this world: {e}"));
                }
            }
        }
        if let (true, Some(grid)) = (wanted.path_tracer, quad_grid) {
            // The preview works without the path tracer, so a failure only disables it.
            match catch_out_of_memory(device, || {
                self.path_tracer
                    .upload_world(&self.gpu, grid, mesh.origin, textures)
            })
            .and_then(|r| r)
            {
                Ok(()) => {
                    // Far terrain (M8 task 7); without memory for it the near world still
                    // renders.
                    if let Some(field) = far_field
                        && let Err(e) = catch_out_of_memory(device, || {
                            self.path_tracer.upload_far(&self.gpu, field)
                        })
                        .and_then(|r| r)
                    {
                        log::error!("path tracer far terrain upload failed: {e}");
                        self.path_tracer.clear_far();
                        self.error =
                            Some(format!("The path tracer can't show the far terrain: {e}"));
                    }
                    w.pt_mib = Some(self.path_tracer.stats().gpu_bytes as f64 / 1048576.0);
                    w.resident.path_tracer = true;
                }
                Err(e) => {
                    log::error!("path tracer upload failed: {e}");
                    self.path_tracer.clear_world();
                    w.pt_failed = true;
                    self.error = Some(
                        "The path tracer can't hold this world (see the log); the preview \
                         still works."
                            .to_owned(),
                    );
                }
            }
        }
        log::info!(
            "world '{}' on the GPU: preview {:?}, path tracer {:?} MiB",
            w.name,
            w.preview.map(|p| p.1.round()),
            w.pt_mib.map(f64::round)
        );
        self.viewport.invalidate();
    }

    /// Keeps on the GPU exactly the geometry the engines in use need (ADR 0020): frees the
    /// rest and builds what is missing on a worker thread from the kept blocks.
    fn sync_residency(&mut self) {
        // A finished build for the world on screen.
        if let Some(task) = &mut self.mesh_task
            && let Some(geometry) = task.poll()
        {
            let version = task.world_version;
            self.mesh_task = None;
            if version == self.world_version {
                let wanted = geometry
                    .wanted
                    .missing_from(self.world.as_ref().map(|w| w.resident).unwrap_or_default());
                self.upload_geometry(
                    wanted,
                    &geometry.mesh,
                    geometry.quad_grid.as_ref(),
                    (geometry.far_mesh.as_ref(), geometry.far_field.as_ref()),
                );
            }
        }
        let job_engine = self
            .job
            .as_ref()
            .map(|j| j.spec().engine)
            .or(self.queue_engine);
        let pack_wanted = self.engine == EngineChoice::ShaderPack
            || job_engine == Some(EngineChoice::ShaderPack)
            || self.queue_pack.is_some();
        if !pack_wanted {
            self.shader_packs.release_world();
        }
        // A running load brings its own geometry.
        if self.load.is_some() {
            return;
        }
        let wanted = self.wanted_residency();
        let Some(w) = &mut self.world else {
            self.mesh_task = None;
            return;
        };
        let (free, missing) = residency_plan(wanted, w.resident, w.pt_failed);
        let mut freed = false;
        if free.preview {
            self.preview.clear_world();
            w.resident.preview = false;
            w.preview = None;
            w.far_quads = None;
            freed = true;
        }
        if free.path_tracer {
            self.path_tracer.clear_world();
            w.resident.path_tracer = false;
            w.pt_mib = None;
            freed = true;
        }
        if freed {
            log::info!(
                "freed engine geometry no longer in use: now {:?}",
                w.resident
            );
            self.viewport.invalidate();
        }
        if missing.is_empty() {
            self.mesh_task = None;
        } else if self
            .mesh_task
            .as_ref()
            .is_none_or(|t| t.world_version != self.world_version || t.wanted != missing)
        {
            let ctx = self.egui_ctx.clone();
            self.mesh_task = Some(MeshTask::spawn(
                Arc::clone(&w.pack_world),
                self.world_version,
                missing,
                move || ctx.request_repaint(),
            ));
        }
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
        if motion != egui::Vec2::ZERO {
            self.fly_camera(|fly, camera| fly.look(camera, motion));
        }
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
        if let Some(pack) = &self.queue_pack {
            return Some(pack.clone());
        }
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
        let wanted = self.engine == EngineChoice::ShaderPack || self.queue_pack.is_some();
        if wanted && self.load.is_none() {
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

    /// The scene shown: the timeline at the playhead, then the fly camera's override.
    fn shown_scene(&self) -> Scene {
        animate::shown_scene(
            &self.timeline,
            &self.scene,
            self.playhead,
            &self.camera_override,
        )
    }

    /// Moves the shown camera with the fly camera; animated values go to the override, the
    /// rest to the base (`animate::apply_fly`).
    fn fly_camera(&mut self, f: impl FnOnce(&FlyCamera, &mut Camera)) {
        let evaluated = self.timeline.scene_at(&self.scene, self.playhead).camera;
        let mut camera = evaluated.clone();
        self.camera_override.apply(&mut camera);
        f(&self.fly, &mut camera);
        animate::apply_fly(
            &self.timeline,
            &mut self.scene,
            &mut self.camera_override,
            &evaluated,
            &camera,
        );
        // Flying isn't an edit: it never becomes an undo step.
        self.history.absorb_camera(&self.scene.camera);
    }

    /// The camera-path overlay: only with the Preview engine selected and the Timeline tab
    /// open.
    fn path_overlay(&self) -> Option<aktis_render::path_overlay::PathOverlay> {
        let timeline_shown =
            self.timeline_panel.open && self.timeline_panel.tab == timeline_panel::Tab::Timeline;
        if self.engine != EngineChoice::Preview || !timeline_shown {
            return None;
        }
        playback::path_overlay(&self.timeline, self.playhead)
    }

    /// Opens the Orbit dialog around the selection's centre at the camera's height (without
    /// a world: 32 blocks ahead of the camera).
    fn open_orbit_dialog(&mut self) {
        let camera = self.shown_scene().camera;
        let centre = match &self.world {
            Some(w) => {
                let c = w.blocks.center.as_vec3() + Vec3::new(0.5, 0.0, 0.5);
                Vec3::new(c.x, camera.position.y, c.z)
            }
            None => {
                let f = camera.forward();
                let ahead = Vec3::new(f.x, 0.0, f.z).normalize_or(Vec3::Z) * 32.0;
                camera.position + ahead
            }
        };
        self.orbit_dialog = Some(Orbit::around(centre, &camera, self.playhead));
    }

    /// Whether the render queue runs (the engines, world and shader pack belong to it;
    /// Render, Output, the Project panel, playback and New/Open are locked).
    fn job_active(&self) -> bool {
        self.queue_running || self.engines_busy()
    }

    /// Whether a job's runner holds the engines (the viewport shows its frame).
    fn engines_busy(&self) -> bool {
        self.job.as_ref().is_some_and(|j| j.status().is_active())
    }

    /// Runs the queue for this frame: the job's slice of work, its status in the list, and
    /// between jobs the next one's world load and shader-pack build.
    fn step_queue(&mut self, ctx: &egui::Context) {
        if let Some((id, encoder)) = &self.encoder {
            match encoder.try_result() {
                None => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(200));
                    return;
                }
                Some(result) => {
                    let id = *id;
                    self.encoder = None;
                    self.finish_encode(id, result);
                }
            }
        }
        if let Some(job) = &mut self.job {
            let mut engines = JobEngines {
                preview: &mut self.preview,
                pt: &mut self.path_tracer,
                sp: &mut self.shader_packs.engine,
            };
            job.step(&self.gpu, &mut engines);
            let status = job.status().clone();
            let done = job.done();
            if let Some(entry) = self.queue_job.and_then(|id| self.queue.get_mut(id)) {
                entry.frames_done = done;
                entry.status = match &status {
                    JobStatus::Rendering | JobStatus::Pausing => QueueStatus::Rendering,
                    JobStatus::Paused => QueueStatus::Paused,
                    JobStatus::Done => QueueStatus::Done,
                    JobStatus::Failed(e) => QueueStatus::Failed(e.clone()),
                    JobStatus::Cancelled => QueueStatus::Cancelled,
                };
            }
            match status {
                JobStatus::Rendering | JobStatus::Pausing => {
                    ctx.request_repaint();
                    return;
                }
                JobStatus::Paused => return,
                ended => {
                    // The viewport's scheduler takes the engines back.
                    self.job = None;
                    let id = self.queue_job.take();
                    self.viewport.invalidate();
                    if ended == JobStatus::Cancelled {
                        self.finish_queue();
                        return;
                    }
                    // A video job encodes its frames next.
                    if let Some(id) = id.filter(|&id| {
                        ended == JobStatus::Done
                            && self.queue.get(id).is_some_and(|j| j.video.is_some())
                    }) {
                        self.start_encode(id);
                        return;
                    }
                }
            }
        }
        if !self.queue_running {
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        let id = match self.queue_job.or_else(|| self.queue.next_waiting()) {
            Some(id) => id,
            None => return self.finish_queue(),
        };
        self.queue_job = Some(id);
        let Some(entry) = self.queue.get(id).cloned() else {
            self.queue_job = None;
            return;
        };
        let project = match entry.project() {
            Ok(p) => p,
            Err(e) => return self.fail_queued(id, e),
        };
        let request = match project.request() {
            Ok(r) => r,
            Err(missing) => return self.fail_queued(id, missing.join(" ")),
        };
        if entry.encode_only {
            // Encode again: the frames are on disk; no world or engine needed.
            return self.start_encode(id);
        }
        if let Some(e) = self.queue.get_mut(id) {
            e.status = QueueStatus::Preparing;
        }
        // The job's world: wait for a running load, else load it if it isn't on screen.
        if self.load.is_some() {
            return;
        }
        let shown = self.world.as_ref().map(|w| &w.request);
        if queue::needs_load(&request, shown) {
            if self.queue_loading.as_ref() == Some(&request) {
                // Loaded and still not on screen: the load failed.
                let why = self
                    .error
                    .clone()
                    .unwrap_or_else(|| "loading the world failed".to_owned());
                self.queue_loading = None;
                return self.fail_queued(id, why);
            }
            self.start_queue_load(request.clone());
            self.queue_loading = Some(request);
            return;
        }
        self.queue_loading = None;
        // The job's engine geometry (built on demand, ADR 0020).
        self.queue_engine = Some(project.engine.kind);
        if project.engine.kind != EngineChoice::ShaderPack
            && !self.engine_resident(project.engine.kind)
        {
            return;
        }
        // The job's shader pack: built for this world before rendering.
        if project.engine.kind == EngineChoice::ShaderPack {
            let Some(pack) = project.engine.shader_pack.clone() else {
                return self.fail_queued(id, "The job names no shader pack.".to_owned());
            };
            self.queue_pack = Some(pack.clone());
            match self.shader_packs.ready_for(&pack, self.world_version) {
                None => return,
                Some(Err(e)) => return self.fail_queued(id, format!("shader pack: {e}")),
                Some(Ok(())) => {}
            }
        }
        let max = self.gpu.device.limits().max_texture_dimension_2d;
        let spec = match entry.spec(max) {
            Ok(spec) => spec,
            Err(e) => return self.fail_queued(id, e),
        };
        // A video's `<name>_frames/` folder doesn't exist before its first run.
        if let JobTarget::Sequence { dir, .. } = &spec.target
            && let Err(e) = std::fs::create_dir_all(dir)
        {
            return self.fail_queued(id, format!("can't create {}: {e}", dir.display()));
        }
        if let Some(e) = self.queue.get_mut(id) {
            e.replace = false;
            e.status = QueueStatus::Rendering;
            e.frames_done = 0;
        }
        self.playback.pause();
        let mut engines = JobEngines {
            preview: &mut self.preview,
            pt: &mut self.path_tracer,
            sp: &mut self.shader_packs.engine,
        };
        self.job = Some(JobRunner::start(spec, &mut engines));
        self.viewport.invalidate();
        ctx.request_repaint();
    }

    /// Starts ffmpeg over job `id`'s frames (all must be on disk).
    fn start_encode(&mut self, id: u64) {
        let Some(entry) = self.queue.get(id).cloned() else {
            return;
        };
        let (project, spec) = match entry.project().and_then(|p| Ok((p, entry.spec(u32::MAX)?))) {
            Ok(x) => x,
            Err(e) => return self.fail_queued(id, e),
        };
        let (Some(video), JobTarget::Sequence { dir, name }) = (entry.video.clone(), &spec.target)
        else {
            return self.fail_queued(id, "The job has no video to encode.".to_owned());
        };
        if !project.output.format.is_video() {
            return self.fail_queued(id, "The job's format isn't a video.".to_owned());
        }
        let ffmpeg = match &self.ffmpeg {
            Ok(f) => f.path.clone(),
            Err(e) => {
                let why = format!("{e}. {}", ffmpeg::install_hint());
                return self.fail_queued(id, why);
            }
        };
        let missing = spec
            .frames
            .clone()
            .filter(|&f| !spec.path(f).is_file())
            .count();
        if missing > 0 {
            return self.fail_queued(
                id,
                format!(
                    "{missing} frame(s) missing in {}; Run again renders them.",
                    dir.display()
                ),
            );
        }
        let input = ffmpeg::EncodeInput {
            format: project.output.format,
            quality: project.output.quality,
            fps: project.timeline.fps,
            pattern: crate::job::frame_pattern(dir, name, spec.frames.end.saturating_sub(1)),
            start_number: u64::from(spec.frames.start) + 1,
            frames: spec.frame_count(),
            output: video,
        };
        match Encoder::spawn(&ffmpeg, &input) {
            Ok(encoder) => {
                if let Some(e) = self.queue.get_mut(id) {
                    e.status = QueueStatus::Encoding;
                    e.encode_only = false;
                }
                self.queue_job = Some(id);
                self.encoder = Some((id, encoder));
            }
            Err(e) => self.fail_queued(id, e),
        }
    }

    /// ffmpeg finished for job `id`: Done (frames deleted unless Keep frames) or Failed (the
    /// frames stay for Encode again).
    fn finish_encode(&mut self, id: u64, result: Result<(), String>) {
        self.queue_job = None;
        let Some(entry) = self.queue.get(id).cloned() else {
            return;
        };
        if let Err(e) = result {
            return self.fail_queued(id, e);
        }
        let keep = entry
            .project()
            .map(|p| p.output.keep_frames)
            .unwrap_or(true);
        if let (false, Ok(spec)) = (keep, entry.spec(u32::MAX)) {
            for f in spec.frames.clone() {
                let _ = std::fs::remove_file(spec.path(f));
            }
            if let JobTarget::Sequence { dir, .. } = &spec.target {
                // Only if nothing else is in it.
                let _ = std::fs::remove_dir(dir);
            }
        }
        log::info!(
            "render queue: encoded {}",
            entry.video.as_deref().unwrap_or(Path::new("?")).display()
        );
        if let Some(e) = self.queue.get_mut(id) {
            e.status = QueueStatus::Done;
        }
    }

    /// Loads a job's world, keeping the editor's camera.
    fn start_queue_load(&mut self, request: LoadRequest) {
        let from_panel = self.world.as_ref().is_none_or(|w| w.from_panel);
        let reuse = self
            .world
            .as_ref()
            .filter(|w| w.request.same_blocks(&request))
            .map(|w| w.blocks.clone());
        let camera = Some(self.scene.camera.clone());
        self.start_load(request, from_panel, camera, reuse);
    }

    /// Marks job `id` failed; the queue goes on with the next one.
    fn fail_queued(&mut self, id: u64, message: String) {
        log::error!("render queue: job failed: {message}");
        if let Some(e) = self.queue.get_mut(id) {
            e.status = QueueStatus::Failed(message);
        }
        self.queue_job = None;
    }

    /// Start: runs the waiting jobs from the top.
    fn start_queue(&mut self) {
        if self.queue_running || self.queue.next_waiting().is_none() {
            return;
        }
        log::info!("render queue: start");
        self.queue_running = true;
        self.editor_world = self
            .load
            .as_ref()
            .map(|l| l.request.clone())
            .or_else(|| self.world.as_ref().map(|w| w.request.clone()));
    }

    /// The queue stopped (no waiting jobs, or Cancel): the editor's world and shader pack
    /// come back if a job changed them.
    fn finish_queue(&mut self) {
        log::info!("render queue: stopped");
        self.queue_running = false;
        self.queue_job = None;
        self.queue_loading = None;
        self.queue_pack = None;
        self.queue_engine = None;
        if let Some(e) = self
            .queue
            .jobs
            .iter_mut()
            .find(|j| j.status == QueueStatus::Preparing)
        {
            e.status = QueueStatus::Queued;
        }
        if let Some(request) = self.editor_world.take() {
            let shown = self.world.as_ref().map(|w| &w.request);
            let loading = self.load.as_ref().map(|l| &l.request);
            if loading != Some(&request) && queue::needs_load(&request, shown) {
                self.start_queue_load(request);
            }
        }
        self.viewport.invalidate();
    }

    /// Cancel: stops the running (or preparing) job and the queue.
    fn cancel_queue(&mut self) {
        if let Some((_, encoder)) = self.encoder.take() {
            encoder.kill();
        }
        if let Some(job) = &mut self.job {
            let mut engines = JobEngines {
                preview: &mut self.preview,
                pt: &mut self.path_tracer,
                sp: &mut self.shader_packs.engine,
            };
            job.cancel(&mut engines);
        }
        if let Some(e) = self.queue_job.and_then(|id| self.queue.get_mut(id)) {
            e.status = QueueStatus::Cancelled;
        }
        self.job = None;
        self.finish_queue();
    }

    /// File name for a job's frames: the project's name, else the world's.
    fn job_name(&self) -> String {
        let project = self.project_path.as_ref().map(|p| {
            let name = project_dir::display_name(Some(p));
            let suffix = format!(".{}", crate::project_file::EXTENSION);
            match name.to_lowercase().strip_suffix(&suffix) {
                Some(stem) => name[..stem.len()].to_owned(),
                None => name,
            }
        });
        let world = self.world.as_ref().map(|w| w.name.clone());
        file_stem(&project.or(world).unwrap_or_else(|| "aktis".to_owned()))
    }

    /// "Add animation…" / "Add still…": asks where the frames go, then queues a snapshot of
    /// the project (asking about frames already there).
    fn add_job(&mut self, kind: JobKind) {
        let frame = self.timeline.frame_at(self.playhead);
        let mut name = self.job_name();
        let mut video = None;
        let format = self.output.format;
        let target = match kind {
            JobKind::Animation if format.is_video() => {
                let ext = format.extension();
                let mut dialog = rfd::FileDialog::new()
                    .set_title("Save video")
                    .add_filter(format.label(), &[ext])
                    .set_file_name(format!("{name}.{ext}"));
                if let Some(dir) = self.output.path.as_ref().and_then(|p| p.parent()) {
                    dialog = dialog.set_directory(dir);
                }
                let Some(path) = dialog.save_file() else {
                    return;
                };
                let path = with_extension(path, ext);
                self.output.path = Some(path.clone());
                // Frames go next to the video: `<video>_frames/<video>_0001.png`.
                name = file_stem(
                    &path
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                );
                let dir = path
                    .parent()
                    .unwrap_or(Path::new("."))
                    .join(format!("{name}_frames"));
                video = Some(path);
                JobTarget::Sequence {
                    dir,
                    name: name.clone(),
                }
            }
            JobKind::Animation => {
                let mut dialog = rfd::FileDialog::new().set_title("Folder for the frames");
                if let Some(dir) = self.output.path.as_ref().filter(|p| p.is_dir()) {
                    dialog = dialog.set_directory(dir);
                }
                let Some(dir) = dialog.pick_folder() else {
                    return;
                };
                self.output.path = Some(dir.clone());
                JobTarget::Sequence {
                    dir,
                    name: name.clone(),
                }
            }
            JobKind::Still => {
                let picked = rfd::FileDialog::new()
                    .set_title("Save still")
                    .add_filter("PNG image", &["png"])
                    .set_file_name(format!("{name}_{:04}.png", frame + 1))
                    .save_file();
                let Some(path) = picked else { return };
                JobTarget::File(with_png_extension(path))
            }
        };
        let project = self.job_snapshot();
        let existing = queue::spec_from(&project, kind, frame, target.clone(), false, u32::MAX)
            .existing_files()
            .len();
        let add = PendingAdd {
            project,
            name,
            kind,
            frame,
            target,
            video,
            existing,
        };
        match kind {
            // The save dialog already asked about replacing the file.
            JobKind::Still => self.push_job(add, true),
            JobKind::Animation if existing > 0 => self.queue_add = Some(add),
            JobKind::Animation => self.push_job(add, false),
        }
    }

    fn push_job(&mut self, add: PendingAdd, replace: bool) {
        match self.queue.add(
            &add.project,
            NewJob {
                name: add.name,
                kind: add.kind,
                still_frame: add.frame,
                target: add.target,
                video: add.video,
                replace,
            },
        ) {
            Ok(_) => log::info!("render queue: job added"),
            Err(e) => self.project_notes = vec![(true, e)],
        }
    }

    /// "N frames are already there" when adding an animation: Replace, Keep or Cancel.
    fn queue_add_ui(&mut self, ctx: &egui::Context) {
        let Some(add) = &self.queue_add else { return };
        let count = add.existing;
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::unique("replace_frames")).show(ctx, |ui| {
            ui.set_max_width(400.0);
            ui.heading(format!(
                "{count} frame{} already there",
                if count == 1 { " is" } else { "s are" }
            ));
            if let JobTarget::Sequence { dir, name } = &add.target {
                ui.label(format!(
                    "{} has files named {name}_####.png.",
                    dir.display()
                ));
            }
            ui.label("Replace renders every frame again; Keep renders only the missing ones.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Replace").clicked() {
                    answer = Some(Some(true));
                }
                if ui.button("Keep").clicked() {
                    answer = Some(Some(false));
                }
                if ui.button("Cancel").clicked() {
                    answer = Some(None);
                }
            });
        });
        if modal.should_close() && answer.is_none() {
            answer = Some(None);
        }
        if let Some(choice) = answer {
            let add = self.queue_add.take().expect("checked");
            if let Some(replace) = choice {
                self.push_job(add, replace);
            }
        }
    }

    /// The Render queue tab: Add, Start, the job list.
    fn queue_ui(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let empty_range = self.timeline.frame_range().is_empty();
            if ui
                .add_enabled(!empty_range, egui::Button::new("Add animation…"))
                .on_hover_text(
                    "Queues a snapshot of the project: frames in to out as PNG files in a folder.",
                )
                .on_disabled_hover_text("In and out are the same: there are no frames to render.")
                .clicked()
            {
                self.add_job(JobKind::Animation);
            }
            if ui
                .button("Add still…")
                .on_hover_text(
                    "Queues a snapshot of the project: the frame at the playhead as one PNG.",
                )
                .clicked()
            {
                self.add_job(JobKind::Still);
            }
            ui.separator();
            if self.queue_running {
                if ui
                    .button("Cancel")
                    .on_hover_text("Stops the running job and the queue; frames written stay.")
                    .clicked()
                {
                    self.cancel_queue();
                }
            } else {
                let can_start = self.queue.next_waiting().is_some() && self.load.is_none();
                if ui
                    .add_enabled(can_start, egui::Button::new("Start"))
                    .on_hover_text(
                        "Renders the queued jobs from the top, loading their worlds as needed.",
                    )
                    .on_disabled_hover_text(if self.load.is_some() {
                        "Wait for the load to finish."
                    } else {
                        "No queued jobs."
                    })
                    .clicked()
                {
                    self.start_queue();
                }
            }
            if self
                .queue
                .jobs
                .iter()
                .any(|j| j.status == QueueStatus::Done)
                && ui.button("Clear finished").clicked()
            {
                self.queue.clear_finished();
            }
        });
        ui.separator();
        if self.queue.jobs.is_empty() {
            ui.weak("No jobs yet. Add the project as an animation or a still, then press Start.");
            return;
        }
        enum Action {
            Up(u64),
            Down(u64),
            Duplicate(u64),
            Remove(u64),
            Again(u64),
            Encode(u64),
            Open(u64),
            Pause,
            Resume,
        }
        let mut action = None;
        let busy = self.job_active();
        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("render_queue")
                .num_columns(8)
                .striped(true)
                .spacing([12.0, 4.0])
                .show(ui, |ui| {
                    for h in [
                        "Name", "Kind", "Frames", "Engine", "Size", "Output", "Status", "",
                    ] {
                        ui.strong(h);
                    }
                    ui.end_row();
                    let last = self.queue.jobs.len().saturating_sub(1);
                    for (i, job) in self.queue.jobs.iter().enumerate() {
                        ui.label(&job.name);
                        ui.label(match job.kind {
                            JobKind::Animation => "Animation",
                            JobKind::Still => "Still",
                        });
                        ui.label(match job.kind {
                            JobKind::Animation if !job.frames.is_empty() => format!(
                                "{}–{} ({})",
                                job.frames.start + 1,
                                job.frames.end,
                                job.frames.len()
                            ),
                            JobKind::Animation => "none".to_owned(),
                            JobKind::Still => format!("frame {}", job.still_frame + 1),
                        });
                        ui.label(queue::engine_label(job.engine));
                        ui.label(format!("{} × {}", job.size.0, job.size.1));
                        let target = match (&job.video, &job.target) {
                            (Some(video), _) => video.display().to_string(),
                            (None, JobTarget::Sequence { dir, name }) => {
                                format!("{}/{name}_####.png", dir.display())
                            }
                            (None, JobTarget::File(p)) => p.display().to_string(),
                        };
                        ui.add(egui::Label::new(egui::RichText::new(&target).weak()).truncate())
                            .on_hover_text(&target);
                        // Status: a bar for the running job.
                        let running = self.queue_job == Some(job.id);
                        match (&self.job, running) {
                            (Some(runner), true) if job.status != QueueStatus::Preparing => {
                                let (done, total) = (runner.done(), runner.total());
                                let mut text = format!("{} · {done} / {total}", job.status.label());
                                if let Some(eta) = runner.eta() {
                                    text.push_str(&format!(
                                        " · {} left",
                                        crate::job::format_duration(eta)
                                    ));
                                }
                                ui.add(
                                    egui::ProgressBar::new(done as f32 / total.max(1) as f32)
                                        .desired_width(240.0)
                                        .text(text),
                                )
                                .on_hover_text(format!(
                                    "{} elapsed",
                                    crate::job::format_duration(runner.elapsed())
                                ));
                            }
                            _ => {
                                let label = match &job.status {
                                    QueueStatus::Done
                                    | QueueStatus::Cancelled
                                    | QueueStatus::Interrupted
                                        if job.frames_done > 0 =>
                                    {
                                        format!(
                                            "{} · {} written",
                                            job.status.label(),
                                            job.frames_done
                                        )
                                    }
                                    s => s.label().to_owned(),
                                };
                                let r = ui.label(label);
                                if let QueueStatus::Failed(e) = &job.status {
                                    r.on_hover_text(e);
                                }
                            }
                        }
                        ui.horizontal(|ui| {
                            let id = job.id;
                            let fixed = job.status.is_running();
                            if running && job.status == QueueStatus::Rendering {
                                if ui.small_button("Pause").clicked() {
                                    action = Some(Action::Pause);
                                }
                            } else if running
                                && job.status == QueueStatus::Paused
                                && ui.small_button("Resume").clicked()
                            {
                                action = Some(Action::Resume);
                            }
                            if ui
                                .add_enabled(i > 0 && !fixed, egui::Button::new("▲").small())
                                .on_hover_text("Move up")
                                .clicked()
                            {
                                action = Some(Action::Up(id));
                            }
                            if ui
                                .add_enabled(i < last && !fixed, egui::Button::new("▼").small())
                                .on_hover_text("Move down")
                                .clicked()
                            {
                                action = Some(Action::Down(id));
                            }
                            if ui.small_button("Duplicate").clicked() {
                                action = Some(Action::Duplicate(id));
                            }
                            if job.status.is_finished()
                                && ui
                                    .small_button("Run again")
                                    .on_hover_text(
                                        "Queues it again; frames already on disk are skipped.",
                                    )
                                    .clicked()
                            {
                                action = Some(Action::Again(id));
                            }
                            if job.video.is_some()
                                && matches!(
                                    job.status,
                                    QueueStatus::Failed(_) | QueueStatus::Cancelled
                                )
                                && ui
                                    .small_button("Encode again")
                                    .on_hover_text("Runs ffmpeg again over the frames on disk.")
                                    .clicked()
                            {
                                action = Some(Action::Encode(id));
                            }
                            if ui
                                .add_enabled(!busy, egui::Button::new("Open as project").small())
                                .on_hover_text(
                                    "Loads this snapshot into the editor as an untitled project.",
                                )
                                .clicked()
                            {
                                action = Some(Action::Open(id));
                            }
                            if ui
                                .add_enabled(!fixed, egui::Button::new("Remove").small())
                                .clicked()
                            {
                                action = Some(Action::Remove(id));
                            }
                        });
                        ui.end_row();
                    }
                });
        });
        // The latest failure's message (each failed row shows its own on hover).
        if let Some((name, e)) = self.queue.jobs.iter().rev().find_map(|j| match &j.status {
            QueueStatus::Failed(e) => Some((&j.name, e)),
            _ => None,
        }) {
            ui.colored_label(
                egui::Color32::from_rgb(255, 120, 120),
                format!("{name}: {e}"),
            );
        }
        match action {
            Some(Action::Up(id)) => self.queue.shift(id, -1),
            Some(Action::Down(id)) => self.queue.shift(id, 1),
            Some(Action::Duplicate(id)) => self.queue.duplicate(id),
            Some(Action::Remove(id)) => self.queue.remove(id),
            Some(Action::Again(id)) => self.queue.run_again(id),
            Some(Action::Encode(id)) => self.queue.encode_again(id),
            Some(Action::Open(id)) => self.request_replace(ReplaceProject::Job(id)),
            Some(Action::Pause) => {
                if let Some(job) = &mut self.job {
                    job.pause();
                }
            }
            Some(Action::Resume) => {
                if let Some(job) = &mut self.job {
                    job.resume();
                }
                ui.ctx().request_repaint();
            }
            None => {}
        }
    }

    /// Closing the window while the queue runs asks first; quitting interrupts the job
    /// (it resumes on the next Start).
    fn quit_ui(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested()) && self.queue_running && !self.allow_close
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.quit_confirm = true;
        }
        if !self.quit_confirm {
            return;
        }
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::unique("quit_while_rendering")).show(ctx, |ui| {
            ui.set_max_width(380.0);
            ui.heading("Stop rendering and quit?");
            ui.label("The render queue is running. Its job resumes on the next Start, skipping the frames already written.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Quit").clicked() {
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
        match answer {
            Some(true) => {
                if let Some((_, encoder)) = self.encoder.take() {
                    encoder.kill();
                }
                if let Some(job) = &mut self.job {
                    let mut engines = JobEngines {
                        preview: &mut self.preview,
                        pt: &mut self.path_tracer,
                        sp: &mut self.shader_packs.engine,
                    };
                    job.cancel(&mut engines);
                }
                self.job = None;
                if let Some(e) = self.queue_job.and_then(|id| self.queue.get_mut(id)) {
                    e.status = QueueStatus::Interrupted;
                }
                self.queue_running = false;
                self.quit_confirm = false;
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Some(false) => self.quit_confirm = false,
            None => {}
        }
    }

    /// The viewport while a job holds the engines: its frame, fitted, and its progress. The
    /// camera can't be flown.
    fn job_viewport_ui(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        ui.allocate_rect(rect, egui::Sense::hover());
        let Some(job) = &self.job else { return };
        let engines = JobEngines {
            preview: &mut self.preview,
            pt: &mut self.path_tracer,
            sp: &mut self.shader_packs.engine,
        };
        if let Some(out) = engines.output(job.spec().engine) {
            let size = out.size;
            let (image_rect, smooth) =
                crate::viewport::display(rect, ui.ctx().pixels_per_point(), size, true);
            let id = self.viewport.show_output(&self.render_state, out, smooth);
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            ui.painter().image(id, image_rect, uv, egui::Color32::WHITE);
            paint_frame_guide(ui.painter(), rect, size);
        }
        let mut text = format!(
            "Render job · {} · frame {} / {}",
            job.status().label(),
            (job.done() + 1).min(job.total()),
            job.total()
        );
        if let Some(p) = self
            .path_tracer
            .progress()
            .filter(|_| job.spec().engine == EngineChoice::PathTracer)
        {
            text.push_str(&format!(" · {} / {} spp", p.samples, p.target));
        }
        overlay_text(
            &ui.painter_at(rect),
            rect.left_top() + egui::vec2(8.0, 8.0),
            egui::Align2::LEFT_TOP,
            &text,
            egui::Color32::WHITE,
        );
    }

    /// The Orbit dialog: Create writes the keys (one undo step), Cancel closes it.
    fn orbit_ui(&mut self, ctx: &egui::Context) {
        let Some(orbit) = &mut self.orbit_dialog else {
            return;
        };
        let mut open = true;
        let mut create = false;
        let mut cancel = false;
        let step = 1.0 / f64::from(self.timeline.fps.max(1));
        egui::Window::new("Orbit")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                egui::Grid::new("orbit_fields")
                    .num_columns(2)
                    .spacing([8.0, 4.0])
                    .show(ui, |ui| {
                        ui.label("Centre");
                        ui.horizontal(|ui| {
                            for (axis, v) in ["x ", "y ", "z "].into_iter().zip([
                                &mut orbit.center.x,
                                &mut orbit.center.y,
                                &mut orbit.center.z,
                            ]) {
                                ui.add(egui::DragValue::new(v).speed(0.1).prefix(axis));
                            }
                        });
                        ui.end_row();
                        ui.label("Radius");
                        ui.add(
                            egui::DragValue::new(&mut orbit.radius)
                                .range(0.5..=10_000.0)
                                .speed(0.1)
                                .suffix(" blocks"),
                        );
                        ui.end_row();
                        ui.label("Height");
                        ui.add(
                            egui::DragValue::new(&mut orbit.height)
                                .speed(0.1)
                                .suffix(" blocks"),
                        )
                        .on_hover_text("Camera height above the centre");
                        ui.end_row();
                        ui.label("Start angle");
                        ui.add(
                            egui::DragValue::new(&mut orbit.start_angle)
                                .range(0.0..=360.0)
                                .speed(0.5)
                                .suffix("°"),
                        )
                        .on_hover_text("0° = south of the centre, 90° = west");
                        ui.end_row();
                        ui.label("Turns");
                        ui.add(
                            egui::DragValue::new(&mut orbit.turns)
                                .range(-100.0..=100.0)
                                .speed(0.05),
                        )
                        .on_hover_text(
                            "Positive: clockwise seen from above; negative: counter-clockwise",
                        );
                        ui.end_row();
                        ui.label("Start");
                        ui.add(
                            egui::DragValue::new(&mut orbit.start)
                                .range(0.0..=crate::orbit::MAX_DURATION)
                                .speed(step)
                                .suffix(" s")
                                .max_decimals(3),
                        );
                        ui.end_row();
                        ui.label("Duration");
                        ui.add(
                            egui::DragValue::new(&mut orbit.duration)
                                .range(step..=crate::orbit::MAX_DURATION)
                                .speed(step)
                                .suffix(" s")
                                .max_decimals(3),
                        );
                        ui.end_row();
                    });
                ui.weak(
                    "Replaces Position and Look at keys from start to end. The timeline grows \
                     if the orbit runs past its end.",
                );
                ui.horizontal(|ui| {
                    create = ui
                        .add_enabled(orbit.is_valid(), egui::Button::new("Create"))
                        .clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
        if create {
            orbit.apply(&mut self.timeline);
            self.camera_override = CameraOverride::default();
            log::info!("orbit: {orbit:?}");
        }
        if create || cancel || !open {
            self.orbit_dialog = None;
        }
    }

    /// The bottom panel: tab bar, and the Timeline or Render queue tab when open.
    fn bottom_panel_ui(&mut self, ui: &mut egui::Ui) {
        timeline_panel::tab_bar(ui, &mut self.timeline_panel);
        if !self.timeline_panel.open {
            return;
        }
        if self.timeline_panel.tab == timeline_panel::Tab::Queue {
            self.queue_ui(ui);
            return;
        }
        let shown = self.shown_scene();
        let response = timeline_panel::ui(
            ui,
            &mut self.timeline_panel,
            &mut self.timeline,
            &mut self.scene,
            &mut self.playhead,
            &shown,
            &mut self.playback,
        );
        if response.playhead_moved {
            // Moving the playhead puts the camera back on the timeline.
            self.camera_override = CameraOverride::default();
            self.playback.seek(self.playhead);
        }
        if response.orbit && !self.job_active() {
            self.open_orbit_dialog();
        }
    }

    /// The current state as a project file: the open project's world when it couldn't be
    /// loaded, else the world being loaded, else the world on screen, else the Project
    /// panel's choices. Normalized for the mode (an Image project has no timeline).
    fn project_snapshot(&self) -> ProjectFile {
        let (world, packs) = self
            .world_override
            .clone()
            .unwrap_or_else(|| self.world_sections());
        let pt = &self.path_tracer.settings;
        ProjectFile {
            header: Default::default(),
            mode: self.mode,
            world,
            packs,
            engine: EngineSection {
                kind: self.engine,
                spp: pt.target_spp,
                bounces: pt.max_bounces,
                pbr: pt.pbr,
                denoise: self.denoise_settings.enabled,
                shader_pack: self.chosen_shader_pack(),
            },
            scene: self.scene.clone(),
            timeline: self.timeline.clone(),
            output: self.output.clone(),
            views: self.views.clone(),
        }
        .normalized()
    }

    /// The current state as a render-queue snapshot: not normalized, so the timeline and
    /// output settings go with the job whatever the project's mode.
    fn job_snapshot(&self) -> ProjectFile {
        ProjectFile {
            timeline: self.timeline.clone(),
            output: self.output.clone(),
            ..self.project_snapshot()
        }
        .for_job()
    }

    /// `[world]` and `[packs]` for the world being loaded or shown, else the panel's choices.
    fn world_sections(&self) -> (WorldSection, PacksSection) {
        let request = self
            .load
            .as_ref()
            .map(|l| &l.request)
            .or(self.world.as_ref().map(|w| &w.request));
        let mut world = WorldSection::default();
        if let Some(r) = request {
            world.game_folder = self.project.instance_for_jar(&r.jar);
            world.jar = Some(r.jar.clone());
            world.save = Some(r.world.clone());
            world.set_selection(&SelectionSettings {
                center: r.center,
                radius: r.radius,
                far_radius: r.far_radius,
                min_y: r.min_y,
                max_y: r.max_y,
                memory_budget_gb: r.memory_budget_gb,
            });
            world.max_texture_size = r.max_texture_size;
            let packs = PacksSection {
                enabled: r.packs.iter().rev().cloned().collect(),
            };
            return (world, packs);
        }
        let settings = &self.project.settings;
        world.game_folder = settings.instance.clone();
        world.jar = self.project.chosen_jar();
        world.save = settings.world.clone();
        world.set_selection(&settings.selection);
        world.max_texture_size = aktis_assets::clamp_texture_size_cap(settings.max_texture_size);
        let packs = PacksSection {
            enabled: settings
                .instance
                .as_ref()
                .and_then(|i| settings.packs.get(i))
                .map(|c| c.enabled.clone())
                .unwrap_or_default(),
        };
        (world, packs)
    }

    /// Whether New/Open would lose work: a saved project that differs from its file, or an
    /// untitled one with keys on its timeline.
    fn has_unsaved_changes(&self) -> bool {
        match &self.project_baseline {
            Some(file) => self.project_snapshot() != *file,
            None if self.project_path.is_some() => true,
            None => timeline_has_keys(&self.timeline),
        }
    }

    fn file_shortcuts(&mut self, ctx: &egui::Context) {
        // Shift-Cmd-S before Cmd-S: shortcuts ignore extra Shift.
        let (new, open, save_as, save) = ctx.input_mut(|i| {
            (
                i.consume_shortcut(&SHORTCUT_NEW),
                i.consume_shortcut(&SHORTCUT_OPEN),
                i.consume_shortcut(&SHORTCUT_SAVE_AS),
                i.consume_shortcut(&SHORTCUT_SAVE),
            )
        });
        if self.confirm.is_some() {
            return;
        }
        if new {
            self.request_replace(ReplaceProject::New);
        } else if open {
            self.request_replace(ReplaceProject::Open);
        } else if save_as {
            self.save_project_as();
        } else if save {
            self.save_project();
        }
    }

    /// Cmd/Ctrl-Z and Shift-Cmd/Ctrl-Z. A text field being typed in keeps them for its own
    /// undo; nothing happens while a mouse button is held (an edit in progress).
    fn edit_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() || self.confirm.is_some() {
            return;
        }
        // Shift-Cmd-Z before Cmd-Z: shortcuts ignore extra Shift.
        let (redo, undo, busy) = ctx.input_mut(|i| {
            (
                i.consume_shortcut(&SHORTCUT_REDO),
                i.consume_shortcut(&SHORTCUT_UNDO),
                i.pointer.any_down(),
            )
        });
        if busy {
            return;
        }
        if redo {
            self.undo_redo(true);
        } else if undo {
            self.undo_redo(false);
        }
    }

    /// K: Play/Pause (Space is the fly camera's). Not while a text field has the keyboard.
    fn play_shortcut(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() || self.confirm.is_some() || self.job_active() {
            return;
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::K)) {
            self.playhead = self.playback.toggle(&self.timeline, self.playhead);
            self.camera_override = CameraOverride::default();
        }
    }

    /// Advances playback by the wall-clock time since the last frame; while playing, the
    /// camera follows the timeline and frames keep coming.
    fn tick_playback(&mut self, ctx: &egui::Context) {
        if self.job_active() {
            // The engines belong to the job: no playback meanwhile.
            self.playback.pause();
        }
        if !self.playback.is_playing() {
            self.last_tick = None;
            return;
        }
        let now = std::time::Instant::now();
        let dt = self
            .last_tick
            .map_or(0.0, |last| now.duration_since(last).as_secs_f64());
        self.last_tick = Some(now);
        if let Some(t) = self
            .playback
            .advance(&self.timeline, dt, self.timeline_panel.looping)
            && t != self.playhead
        {
            self.playhead = t;
            self.camera_override = CameraOverride::default();
        }
        ctx.request_repaint();
    }

    /// Undo (`redo = false`) or Redo; the camera goes back on the timeline.
    fn undo_redo(&mut self, redo: bool) {
        let changed = if redo {
            self.history.redo(&mut self.scene, &mut self.timeline)
        } else {
            self.history.undo(&mut self.scene, &mut self.timeline)
        };
        if changed {
            self.camera_override = CameraOverride::default();
            self.playhead = animate::snap(
                &self.timeline,
                self.playhead.clamp(0.0, self.timeline.duration),
            );
        }
    }

    /// The menu bar and the project notes under it.
    fn menu_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                let item = |ui: &mut egui::Ui, label: &str, shortcut: &egui::KeyboardShortcut| {
                    ui.add(egui::Button::new(label).shortcut_text(ctx.format_shortcut(shortcut)))
                        .clicked()
                };
                if item(ui, "New", &SHORTCUT_NEW) {
                    self.request_replace(ReplaceProject::New);
                }
                if item(ui, "Open…", &SHORTCUT_OPEN) {
                    self.request_replace(ReplaceProject::Open);
                }
                if ui
                    .button("Open Project File…")
                    .on_hover_text(
                        "Opens a project file: an older single-file project (.aktis.toml), \
                         or the project.aktis.toml inside a project folder.",
                    )
                    .clicked()
                {
                    self.request_replace(ReplaceProject::OpenFile);
                }
                ui.separator();
                if item(ui, "Save", &SHORTCUT_SAVE) {
                    self.save_project();
                }
                if item(ui, "Save As…", &SHORTCUT_SAVE_AS) {
                    self.save_project_as();
                }
            });
            ui.menu_button("Edit", |ui| {
                let item = |ui: &mut egui::Ui,
                            enabled: bool,
                            label: &str,
                            shortcut: &egui::KeyboardShortcut| {
                    ui.add_enabled(
                        enabled,
                        egui::Button::new(label).shortcut_text(ctx.format_shortcut(shortcut)),
                    )
                    .clicked()
                };
                let can_undo = self.history.can_undo(&self.scene, &self.timeline);
                let can_redo = self.history.can_redo(&self.scene, &self.timeline);
                if item(ui, can_undo, "Undo", &SHORTCUT_UNDO) {
                    self.undo_redo(false);
                }
                if item(ui, can_redo, "Redo", &SHORTCUT_REDO) {
                    self.undo_redo(true);
                }
            });
        });
        let mut dismiss = false;
        if !self.project_notes.is_empty() {
            for (error, text) in &self.project_notes {
                let color = if *error {
                    egui::Color32::from_rgb(255, 120, 120)
                } else {
                    ui.visuals().warn_fg_color
                };
                ui.colored_label(color, text);
            }
            dismiss = ui.small_button("Dismiss").clicked();
            ui.add_space(2.0);
        }
        if dismiss {
            self.project_notes.clear();
        }
    }

    /// New/Open: asks about unsaved changes first.
    fn request_replace(&mut self, action: ReplaceProject) {
        if self.job_active() {
            self.project_notes = vec![(
                false,
                "Finish or cancel the render job before opening another project.".to_owned(),
            )];
            return;
        }
        if self.has_unsaved_changes() {
            self.confirm = Some(action);
        } else {
            self.replace_project(action);
        }
    }

    /// The "Save changes?" dialog for a pending New/Open.
    fn confirm_ui(&mut self, ctx: &egui::Context) {
        let Some(action) = self.confirm else { return };
        let name = project_dir::display_name(self.project_path.as_deref());
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::unique("unsaved_changes")).show(ctx, |ui| {
            ui.set_max_width(360.0);
            ui.heading(format!("Save changes to {name}?"));
            ui.label("Your changes are lost if you don't save them.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    answer = Some(true);
                }
                if ui.button("Don't Save").clicked() {
                    answer = Some(false);
                }
                if ui.button("Cancel").clicked() {
                    self.confirm = None;
                }
            });
        });
        if modal.should_close() && answer.is_none() {
            self.confirm = None;
        }
        if let Some(save) = answer {
            self.confirm = None;
            if !save || self.save_project() {
                self.replace_project(action);
            }
        }
    }

    fn replace_project(&mut self, action: ReplaceProject) {
        match action {
            ReplaceProject::New => {
                // Keeps the world, packs, engine and scene: a new animation of this view.
                self.project_path = None;
                self.project_baseline = None;
                self.mode = ProjectMode::Video;
                self.views.clear();
                self.timeline = Timeline::default();
                self.output = OutputSettings::default();
                self.world_override = None;
                self.project_notes.clear();
                self.camera_override = CameraOverride::default();
                self.playhead = 0.0;
                self.playback.pause();
                self.history.reset(&self.scene, &self.timeline);
                log::info!("new project");
            }
            ReplaceProject::Open | ReplaceProject::OpenFile => {
                let mut dialog = rfd::FileDialog::new();
                if let Some(dir) = self.project_dir_parent() {
                    dialog = dialog.set_directory(dir);
                }
                let picked = if action == ReplaceProject::Open {
                    dialog.set_title("Open project folder").pick_folder()
                } else {
                    dialog
                        .set_title("Open project file")
                        .add_filter("Aktis project", &["toml"])
                        .pick_file()
                };
                let Some(path) = picked else { return };
                let read = project_dir::locate(&path).and_then(|location| {
                    let file = location.file();
                    ProjectFile::read(&file).map(|project| (project, file))
                });
                match read {
                    Ok((project, file)) => self.apply_project(project, Some(file)),
                    Err(e) => {
                        log::error!("open failed: {e:#}");
                        self.project_notes = vec![(true, format!("{e:#}"))];
                    }
                }
            }
            ReplaceProject::Job(id) => match self.queue.get(id).map(|j| j.project()) {
                Some(Ok(file)) => self.apply_project(file, None),
                Some(Err(e)) => self.project_notes = vec![(true, e)],
                None => {}
            },
        }
    }

    /// Takes an opened project: scene, timeline, output and engine settings, the Project
    /// panel's choices, and loads its world when the jar and save exist (warnings otherwise).
    /// `path` is `None` for a queued job's snapshot (it opens untitled).
    fn apply_project(&mut self, file: ProjectFile, path: Option<PathBuf>) {
        match &path {
            Some(p) => log::info!("opening project {}", p.display()),
            None => log::info!("opening a queued job as an untitled project"),
        }
        let mut notes = Vec::new();
        self.mode = file.mode;
        self.views = file.views.clone();
        if file.mode == ProjectMode::Image {
            // Until the Image workspace (M9 task 8), Image projects open in today's layout.
            notes.push(
                "Image project: its timeline and Output format aren't saved (Image projects keep only stills)."
                    .to_owned(),
            );
        }
        self.scene = file.scene.clone();
        self.timeline = file.timeline.clone();
        self.camera_override = CameraOverride::default();
        self.playhead = animate::snap(&self.timeline, self.timeline.in_point);
        self.history.reset(&self.scene, &self.timeline);
        self.playback.pause();
        self.output = file.output.clone();
        self.engine = file.engine.kind;
        self.shader_pack_override = None;
        let pt = &mut self.path_tracer.settings;
        pt.target_spp = file.engine.spp;
        pt.max_bounces = file.engine.bounces;
        pt.pbr = file.engine.pbr;
        self.denoise_settings.enabled = file.engine.denoise;
        self.viewport.invalidate();

        // Project panel: the instance by game folder, else by jar.
        let instance = file.world.game_folder.clone().or_else(|| {
            file.world
                .jar
                .as_ref()
                .and_then(|j| self.project.instance_for_jar(j))
        });
        if let Some(dir) = &file.world.game_folder
            && !self.project.has_instance(dir)
        {
            notes.push(format!(
                "Minecraft instance not found in the Project panel: {} (add its folder there to choose other worlds).",
                dir.display()
            ));
        }
        self.project.set_choices(
            instance.clone(),
            file.world.save.clone(),
            file.world.selection(),
            file.world.max_texture_size,
            file.packs.enabled.clone(),
        );

        // Shader pack: the instance's choice.
        let key = instance.unwrap_or_default();
        if let Some(pack) = &file.engine.shader_pack
            && !pack.exists()
        {
            notes.push(format!("Shader pack not found: {}", pack.display()));
        }
        let choice = self.shader_pack_choices.entry(key.clone()).or_default();
        choice.selected = file.engine.shader_pack.clone();
        if let Some(pack) = &file.engine.shader_pack
            && !pack.starts_with(key.join("shaderpacks"))
            && !choice.added.contains(pack)
        {
            choice.added.push(pack.clone());
        }
        self.shader_packs_found = None;

        match file.request() {
            Ok(request) => {
                self.world_override = None;
                let shown = self.load.is_none()
                    && self.world.as_ref().is_some_and(|w| w.request == request);
                if !shown {
                    self.start_load(request, true, Some(file.scene.camera.clone()), None);
                }
            }
            Err(missing) => {
                notes.extend(missing);
                notes.push(
                    "The scene, timeline and settings are open. Choose a world in the Project panel and press Load."
                        .to_owned(),
                );
                self.world_override = Some((file.world.clone(), file.packs.clone()));
            }
        }
        for note in &notes {
            log::warn!("{note}");
        }
        self.project_notes = notes.into_iter().map(|n| (false, n)).collect();
        self.project_baseline = path.is_some().then(|| self.project_snapshot());
        if let Some(p) = &path {
            self.recent
                .touch(RecentProject::new(p, &file, recent::now()));
        }
        self.project_path = path;
    }

    /// Save: writes the open project, or asks where (Save As) when untitled. A format-1
    /// file is saved as a project folder beside it, leaving the file alone. Returns whether
    /// it was written.
    fn save_project(&mut self) -> bool {
        match self.project_path.clone() {
            Some(path) => match project_dir::root_of(&path) {
                Some(root) => self.write_project(root.to_owned()),
                None => {
                    let root = project_dir::folder_for_legacy(&path);
                    let written = self.write_project(root.clone());
                    if written {
                        self.project_notes.push((
                            false,
                            format!(
                                "Saved as the project folder {}; the old file {} is unchanged.",
                                root.display(),
                                path.display()
                            ),
                        ));
                    }
                    written
                }
            },
            None => self.save_project_as(),
        }
    }

    /// The folder holding the open project (its parent folder for a project folder), for
    /// file dialogs.
    fn project_dir_parent(&self) -> Option<PathBuf> {
        let path = self.project_path.as_deref()?;
        let dir = project_dir::root_of(path).unwrap_or(path).parent()?;
        Some(dir.to_owned())
    }

    /// Save As: asks for a name and place, then writes the project folder `<name>.aktis`
    /// there. Returns whether it was written.
    fn save_project_as(&mut self) -> bool {
        let name = match &self.project_path {
            Some(p) => project_dir::display_name(Some(p)),
            None => {
                let world = self.world.as_ref().map_or("aktis", |w| w.name.as_str());
                file_stem(world)
            }
        };
        let mut dialog = rfd::FileDialog::new()
            .set_title("Save project folder")
            .set_file_name(name);
        if let Some(dir) = self.project_dir_parent() {
            dialog = dialog.set_directory(dir);
        }
        match dialog.save_file() {
            Some(path) => self.write_project(project_dir::folder_for_pick(&path)),
            None => false,
        }
    }

    /// Writes the project folder `root` (the file, then the thumbnail when an image is
    /// shown) and makes it the open project.
    fn write_project(&mut self, root: PathBuf) -> bool {
        let file = self.project_snapshot();
        match project_dir::save(&root, &file) {
            Ok(path) => {
                log::info!("saved project {}", path.display());
                self.project_notes.retain(|(error, _)| !error);
                if let Some((w, h, rgba)) = self.shown_pixels()
                    && let Err(e) = project_dir::write_thumbnail(&root, w, h, &rgba)
                {
                    log::warn!("thumbnail: {e:#}");
                }
                self.recent
                    .touch(RecentProject::new(&path, &file, recent::now()));
                self.project_path = Some(path);
                self.project_baseline = Some(file);
                true
            }
            Err(e) => {
                log::error!("save failed: {e:#}");
                self.project_notes.push((true, format!("{e:#}")));
                false
            }
        }
    }

    /// The image the viewport shows for the selected engine, read back from the GPU, or
    /// `None` (nothing rendered yet, or a job holds the engines).
    fn shown_pixels(&self) -> Option<(u32, u32, Vec<u8>)> {
        if self.engines_busy() {
            return None;
        }
        let output = match self.engine {
            EngineChoice::Preview => self.preview.output(),
            EngineChoice::PathTracer => self.path_tracer.output(),
            EngineChoice::ShaderPack => self.shader_packs.engine.output(),
        }?;
        match aktis_render::readback::read_rgba8(&self.gpu, &output.texture) {
            Ok(rgba) => Some((output.texture.width(), output.texture.height(), rgba)),
            Err(e) => {
                log::warn!("thumbnail readback: {e}");
                None
            }
        }
    }

    /// "flyover.aktis.toml • — Aktis" (• = unsaved changes).
    fn update_title(&mut self, ctx: &egui::Context) {
        let name = project_dir::display_name(self.project_path.as_deref());
        let dot = if self.has_unsaved_changes() {
            " •"
        } else {
            ""
        };
        let title = format!("{name}{dot} — Aktis");
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    fn project_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Project");
        let shown_camera_position = self.shown_scene().camera.position;
        let loading = self.load.is_some();
        let shown = self
            .world
            .as_ref()
            .map(|w| (w.request.clone(), w.textures.layers));
        let shown = shown.as_ref().map(|(request, layers)| Shown {
            request,
            texture_layers: *layers,
        });
        let engines = self.engines_in_use();
        match self
            .project
            .ui(ui, loading, shown_camera_position, shown, &engines)
        {
            Some(PanelAction::Load(request)) => {
                self.world_override = None;
                self.start_load(request, true, None, None);
            }
            Some(PanelAction::Apply(request)) => {
                self.world_override = None;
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
                ui.label("Centre");
                let c = w.blocks.center;
                if w.request.center.is_none() || w.auto_centre {
                    ui.label(format!("{}, {} (follows the camera)", c.x, c.z)).on_hover_text(
                        "When the camera goes more than half the detail radius from the centre, \
                         a new detail area loads around it (not during playback or render jobs, \
                         or with a custom Centre)",
                    );
                } else {
                    ui.label(format!("{}, {}", c.x, c.z));
                }
                ui.end_row();
                ui.label("Detail radius");
                let radius = ui.label(format!("{} chunks", w.radius));
                if let Some(f) = &w.fitted {
                    radius.on_hover_text(format!(
                        "{} saved chunks; estimated peak {} of the {} memory budget",
                        f.chunks,
                        crate::budget::gb_label(f.estimate),
                        crate::budget::gb_label(f.budget)
                    ));
                }
                ui.end_row();
                ui.label("Quads");
                ui.label(match w.quads {
                    Some(q) => format!("{:.2} M", q as f64 / 1e6),
                    None => "—".to_owned(),
                });
                ui.end_row();
                ui.label("Preview");
                ui.label(match w.preview {
                    Some((draws, mib)) => format!("{mib:.0} MiB · {draws} draws"),
                    None => "not loaded".to_owned(),
                })
                .on_hover_text("GPU memory of the preview's geometry (far terrain included); only kept for the Preview and Path Tracer engines");
                ui.end_row();
                if let Some(far) = &w.pack_world.far {
                    ui.label("Far terrain");
                    ui.label(match w.far_quads {
                        Some(q) => format!(
                            "radius {} · {:.2} M columns · {:.2} M quads",
                            far.area().far_radius,
                            far.column_count() as f64 / 1e6,
                            q as f64 / 1e6
                        ),
                        None => format!(
                            "radius {} · {:.2} M columns",
                            far.area().far_radius,
                            far.column_count() as f64 / 1e6
                        ),
                    })
                    .on_hover_text("Drawn by the preview and the path tracer; shader packs don't draw it yet");
                    ui.end_row();
                }
                ui.label("Path tracer");
                ui.label(match (w.pt_mib, w.pt_failed) {
                    (Some(mib), _) => format!("{mib:.0} MiB"),
                    (None, true) => "unavailable".to_owned(),
                    (None, false) => "not loaded".to_owned(),
                })
                .on_hover_text("GPU memory of the path tracer's geometry; only kept while it is in use");
                ui.end_row();
                ui.label("Shader pack");
                ui.label(
                    match self
                        .shader_packs
                        .engine
                        .renderer()
                        .map(|r| r.world_gpu_bytes())
                        .filter(|&b| b > 0)
                    {
                        Some(b) => format!("{:.0} MiB", b as f64 / 1048576.0),
                        None => "not loaded".to_owned(),
                    },
                )
                .on_hover_text("GPU memory of the shader pack's geometry; only kept while it is in use");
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
            if let Some(m) = w.fitted.as_ref().and_then(Fitted::message) {
                ui.colored_label(ui.visuals().warn_fg_color, m);
            }
            for warning in &w.pack_warnings {
                ui.colored_label(ui.visuals().warn_fg_color, warning);
            }
            if !w.from_panel {
                ui.weak("From the command line");
            }
        }
    }
    fn settings_ui(&mut self, ui: &mut egui::Ui) {
        // The panels edit the shown scene; changes go to keys or the base (`animate`).
        let shown_before = self.shown_scene();
        let mut edit = shown_before.clone();
        let job = self.job_active();
        ui.add_enabled_ui(!job, |ui| self.render_settings_ui(ui, &mut edit));
        if job {
            ui.weak("Render and Output are locked while the render job holds the engines.");
        }

        ui.separator();
        ui.heading("Camera");
        let cam = &mut edit.camera;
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
        ui.add(egui::Slider::new(&mut edit.sun.altitude, -10.0..=90.0).text("Altitude"));
        ui.add(egui::Slider::new(&mut edit.sun.azimuth, 0.0..=360.0).text("Azimuth"));
        ui.add(
            egui::Slider::new(&mut edit.sun.angular_diameter, 0.0..=10.0)
                .text("Size (°)"),
        )
        .on_hover_text("Apparent sun diameter: 0.53° is the real sun; larger = softer shadows. Path tracer only.");
        ui.add(egui::Slider::new(&mut edit.sky.turbidity, 1.7..=10.0).text("Haze"))
            .on_hover_text(
                "Atmospheric turbidity: 2 very clear, 3 clear, 6 hazy. Path tracer only.",
            );

        ui.separator();
        ui.heading("Fog");
        fog_ui(ui, &mut edit.fog);

        ui.separator();
        ui.collapsing("Controls", |ui| {
            ui.label("W A S D: move");
            ui.label("Space / Shift: up / down");
            ui.label("Ctrl: move faster");
            ui.label("Right-drag: look around");
            ui.label("Scroll: change speed");
        });
        animate::route_edit(
            &mut self.timeline,
            &mut self.scene,
            &shown_before,
            &edit,
            self.playhead,
        );
    }

    /// The Render section (engine, its controls, Save PNG) and the Output section.
    fn render_settings_ui(&mut self, ui: &mut egui::Ui, edit: &mut Scene) {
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
                &mut edit.camera.exposure,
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
        self.output_ui(ui);
    }

    /// "Save PNG…": saves the selected engine's current image at viewport size.
    /// The Output section: render size and output resolution.
    fn output_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Output");
        let before = (self.render_size, self.output.size());
        ui.horizontal(|ui| {
            ui.label("Render size");
            ui.selectable_value(&mut self.render_size, RenderSize::Output, "Output")
                .on_hover_text(
                    "The engines render at the output resolution, shown scaled to fit the \
                     viewport; Save PNG saves that size.",
                );
            ui.selectable_value(&mut self.render_size, RenderSize::Viewport, "Viewport")
                .on_hover_text("The engines render at the viewport's own pixel size.");
        });
        let preset = output::PRESETS
            .iter()
            .position(|&p| p == self.output.size());
        let label = |size: (u32, u32)| format!("{} × {}", size.0, size.1);
        let mut custom = preset.is_none();
        egui::ComboBox::from_id_salt("output_resolution")
            .selected_text(match preset {
                Some(i) => label(output::PRESETS[i]),
                None => "Custom".to_owned(),
            })
            .show_ui(ui, |ui| {
                for p in output::PRESETS {
                    if ui
                        .selectable_label(self.output.size() == p, label(p))
                        .clicked()
                    {
                        (self.output.width, self.output.height) = p;
                        custom = false;
                    }
                }
                if ui.selectable_label(custom, "Custom").clicked() {
                    custom = true;
                }
            });
        if custom {
            ui.horizontal(|ui| {
                let max = self.gpu.device.limits().max_texture_dimension_2d;
                let range = output::MIN_SIDE..=max.min(output::MAX_SIDE);
                ui.add(egui::DragValue::new(&mut self.output.width).range(range.clone()));
                ui.label("×");
                ui.add(egui::DragValue::new(&mut self.output.height).range(range));
            })
            .response
            .on_hover_text("Even numbers (video codecs need them); odd values round up.");
            self.output.width = output::even_side(self.output.width);
            self.output.height = output::even_side(self.output.height);
        }
        let max = self.gpu.device.limits().max_texture_dimension_2d;
        let fitted = self.output.fitted(max);
        if fitted != self.output.size() {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!(
                    "Larger than this GPU allows ({max} px per side): renders at {} × {}.",
                    fitted.0, fitted.1
                ),
            );
        }
        if (self.render_size, self.output.size()) != before {
            self.viewport.invalidate();
        }
        self.format_ui(ui);
    }

    /// Format, quality and Keep frames for animation jobs, and the ffmpeg in use.
    fn format_ui(&mut self, ui: &mut egui::Ui) {
        let have_ffmpeg = self.ffmpeg.is_ok();
        let before = self.output.format;
        egui::ComboBox::from_label("Format")
            .selected_text(self.output.format.label())
            .show_ui(ui, |ui| {
                for f in OutputFormat::ALL {
                    let enabled = !f.is_video() || have_ffmpeg;
                    ui.add_enabled_ui(enabled, |ui| {
                        ui.selectable_value(&mut self.output.format, f, f.label())
                    })
                    .response
                    .on_disabled_hover_text("Needs ffmpeg (see below).");
                }
            })
            .response
            .on_hover_text("What animation jobs write (stills are always PNG).");
        if self.output.format != before {
            self.output.quality = self.output.format.default_quality();
        }
        if self.output.format.has_quality() {
            ui.add(egui::Slider::new(&mut self.output.quality, 0..=51).text("Quality (CRF)"))
                .on_hover_text("Lower is better and larger; 18 looks lossless for H.264.");
        }
        if self.output.format.is_video() {
            ui.checkbox(&mut self.output.keep_frames, "Keep frames")
                .on_hover_text("Keep the PNG frames next to the video after encoding.");
        }
        ui.horizontal_wrapped(|ui| {
            match &self.ffmpeg {
                Ok(f) => {
                    ui.weak(format!("ffmpeg {}", f.version))
                        .on_hover_text(f.path.display().to_string());
                }
                Err(e) => {
                    ui.colored_label(ui.visuals().warn_fg_color, e)
                        .on_hover_text(ffmpeg::install_hint());
                }
            }
            let mut changed = false;
            if ui
                .small_button("Choose…")
                .on_hover_text("Pick the ffmpeg executable to use.")
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .set_title("Choose ffmpeg")
                    .pick_file()
            {
                self.ffmpeg_choice = Some(path);
                changed = true;
            }
            if self.ffmpeg_choice.is_some()
                && ui
                    .small_button("Automatic")
                    .on_hover_text("Search PATH and the usual install folders again.")
                    .clicked()
            {
                self.ffmpeg_choice = None;
                changed = true;
            }
            if changed {
                self.ffmpeg = ffmpeg::find(self.ffmpeg_choice.as_deref());
            }
        });
        if !have_ffmpeg {
            ui.weak(ffmpeg::install_hint());
        }
    }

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
                 pack: once its warm-up frames are done) at the render size: the output \
                 resolution, or the viewport's size (Output section).",
            )
            .clicked();
        if clicked && let Some(out) = output {
            // Save PNG saves what is shown: with "Denoised" selected, denoise first if needed.
            let exposure = self.shown_scene().camera.exposure;
            let denoised = self.engine == EngineChoice::PathTracer
                && self.denoising.prepare_export(
                    &self.gpu,
                    &mut self.path_tracer,
                    &self.denoise_settings,
                    exposure,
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
                // The path overlay is for the screen only: render the preview without it.
                if self.engine == EngineChoice::Preview && self.preview.overlay().is_some() {
                    let overlay = self.preview.overlay().cloned();
                    self.preview.set_overlay(None);
                    let scene = self.shown_scene();
                    let rendered = self.preview.render(
                        &self.gpu,
                        &aktis_render::FrameInput {
                            scene: &scene,
                            resolution: out.size,
                            clock: playback::clock(&self.timeline, self.playhead),
                        },
                    );
                    self.preview.set_overlay(overlay);
                    // The next frame draws the overlay again.
                    self.viewport.invalidate();
                    if let Err(e) = rendered {
                        log::error!("export failed: {e}");
                    }
                }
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
        if self.engines_busy() {
            return self.job_viewport_ui(ui);
        }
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
            self.fly_camera(|fly, camera| fly.step(camera, keys, dt));
        }
        // Playback counts as camera movement (the path tracer waits behind the preview).
        let active = moving || looking || self.playback.is_playing();
        self.frame_rate.update(active, dt);
        if active {
            ctx.request_repaint();
        }

        // Render and show.
        let max_dim = self.gpu.device.limits().max_texture_dimension_2d;
        let size = match self.render_size {
            RenderSize::Output => self.output.fitted(max_dim),
            RenderSize::Viewport => pixel_size(rect, ctx.pixels_per_point(), max_dim),
        };
        let fit = self.render_size == RenderSize::Output;
        let (image_rect, smooth) =
            crate::viewport::display(rect, ctx.pixels_per_point(), size, fit);
        let shown_scene = self.shown_scene();
        let exposure = shown_scene.camera.exposure;
        let overlay = self.path_overlay();
        self.preview.set_overlay(overlay.clone());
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
        let key = FrameKey {
            scene: shown_scene,
            size,
            world_version: self.world_version,
            clock: playback::clock(&self.timeline, self.playhead),
            overlay,
        };
        match self
            .viewport
            .render(&self.render_state, &self.gpu, engines, key, active, smooth)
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
                    ui.painter().image(id, image_rect, uv, egui::Color32::WHITE);
                    if fit {
                        paint_frame_guide(ui.painter(), rect, size);
                    }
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
                    exposure,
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
                LoadStage::FarTerrain(done, total) => {
                    format!("Loading far terrain {done} / {total}…")
                }
                LoadStage::Assets => "Loading block models and textures…".to_owned(),
                LoadStage::Meshing => "Building meshes…".to_owned(),
                LoadStage::Grid => "Preparing the path tracer…".to_owned(),
            };
            Some((text, egui::Color32::WHITE))
        } else if self.mesh_task.is_some() {
            Some((
                "Building the world's geometry for this engine…".to_owned(),
                egui::Color32::WHITE,
            ))
        } else if self.engine == EngineChoice::ShaderPack && !self.shader_packs.engine.is_ready() {
            match self.shader_packs.status() {
                shader_pack::Status::Working(..) | shader_pack::Status::Ready { .. } => {
                    let name = self
                        .chosen_shader_pack()
                        .map(|p| crate::packs::pack_name(&p))
                        .unwrap_or_default();
                    Some((format!("Preparing {name}…"), egui::Color32::WHITE))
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
        self.key_camera_ui(ui, rect);
    }

    /// "Camera not keyed" with a Key camera button, while the fly camera has moved values
    /// the timeline animates.
    fn key_camera_ui(&mut self, ui: &mut egui::Ui, viewport: egui::Rect) {
        if self.camera_override.is_empty() {
            return;
        }
        let area = egui::Rect::from_center_size(
            viewport.center_top() + egui::vec2(0.0, 52.0),
            egui::vec2(300.0, 34.0),
        );
        let mut clicked = false;
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(area)
                .layout(egui::Layout::top_down(egui::Align::Center)),
            |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Camera not keyed");
                        clicked = ui
                            .button("Key camera")
                            .on_hover_text(
                                "Sets keys for the camera's position, yaw and pitch at the \
                                 playhead (position only with Look at). Moving the playhead \
                                 puts the camera back on the timeline instead.",
                            )
                            .clicked();
                    });
                });
            },
        );
        if clicked {
            let camera = self.shown_scene().camera;
            animate::key_camera(
                &mut self.timeline,
                &mut self.camera_override,
                &camera,
                self.playhead,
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

/// Whether any track of `timeline` has keys.
fn timeline_has_keys(timeline: &Timeline) -> bool {
    timeline.tracks.iter().any(|t| !t.keys.is_empty())
}

/// `name` made file-safe (letters, digits, `-`, `_` and spaces), or "aktis" when nothing is
/// left.
fn file_stem(name: &str) -> String {
    let safe: String = name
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
    if safe.trim().is_empty() {
        "aktis".to_owned()
    } else {
        safe.trim().to_owned()
    }
}

/// Suggested file name for a saved image: the world name made file-safe, plus the sample
/// count for path-traced images (`None` = preview) and whether the image is denoised.
fn default_image_name(world: &str, samples: Option<u32>, denoised: bool) -> String {
    let stem = file_stem(world);
    match samples {
        Some(n) if denoised => format!("{stem} {n}spp denoised.png"),
        Some(n) => format!("{stem} {n}spp.png"),
        None => format!("{stem} preview.png"),
    }
}

/// Adds `.png` unless the path already ends in it (any case).
fn with_png_extension(path: PathBuf) -> PathBuf {
    with_extension(path, "png")
}

/// Draws `text` on a dark translucent box anchored at `pos`.
/// Darkens the viewport outside the output frame and outlines it (screen only; never in
/// saved images).
fn paint_frame_guide(painter: &egui::Painter, rect: egui::Rect, output: (u32, u32)) {
    let Some(frame) = frame_guide(rect, output) else {
        return;
    };
    let shade = egui::Color32::from_black_alpha(140);
    for bar in [
        egui::Rect::from_min_max(rect.min, egui::pos2(rect.max.x, frame.min.y)),
        egui::Rect::from_min_max(egui::pos2(rect.min.x, frame.max.y), rect.max),
        egui::Rect::from_min_max(
            egui::pos2(rect.min.x, frame.min.y),
            egui::pos2(frame.min.x, frame.max.y),
        ),
        egui::Rect::from_min_max(
            egui::pos2(frame.max.x, frame.min.y),
            egui::pos2(rect.max.x, frame.max.y),
        ),
    ] {
        if bar.width() > 0.0 && bar.height() > 0.0 {
            painter.rect_filled(bar, 0.0, shade);
        }
    }
    painter.rect_stroke(
        frame,
        0.0,
        egui::Stroke::new(1.0, egui::Color32::from_white_alpha(90)),
        egui::StrokeKind::Inside,
    );
}

/// `path` with `.<ext>` unless it already ends in it (any case).
fn with_extension(path: PathBuf, ext: &str) -> PathBuf {
    let has = path
        .extension()
        .is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case(ext));
    if has {
        path
    } else {
        let mut s = path.into_os_string();
        s.push(format!(".{ext}"));
        PathBuf::from(s)
    }
}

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
            library: Some(Library {
                extra_dirs: self.project.settings.extra_dirs.clone(),
                packs: self.project.settings.packs.clone(),
                shader_packs: self.shader_pack_choices.clone(),
            }),
            recent: self.recent.clone(),
            mode: self.mode,
            views: self.views.clone(),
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
            timeline: self.timeline.clone(),
            output: self.output.clone(),
            project_path: self.project_path.clone(),
            world_override: self.world_override.clone(),
            playhead: self.playhead,
            timeline_panel: self.timeline_panel.clone(),
            render_size: self.render_size,
            queue: self.queue.clone(),
            ffmpeg_path: self.ffmpeg_choice.clone(),
        };
        eframe::set_value(storage, STORAGE_KEY, &saved);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_load();
        self.maybe_recentre();
        self.sync_residency();
        self.sync_shader_pack();
        self.quit_ui(ui.ctx());
        self.step_queue(ui.ctx());
        self.file_shortcuts(ui.ctx());
        self.edit_shortcuts(ui.ctx());
        self.play_shortcut(ui.ctx());
        self.tick_playback(ui.ctx());
        egui::Panel::top("menu").show(ui, |ui| self.menu_ui(ui));
        if self.timeline_panel.open {
            egui::Panel::bottom("timeline")
                .resizable(true)
                .default_size(280.0)
                .min_size(120.0)
                .show(ui, |ui| self.bottom_panel_ui(ui));
        } else {
            egui::Panel::bottom("timeline_bar")
                .resizable(false)
                .show(ui, |ui| self.bottom_panel_ui(ui));
        }
        self.confirm_ui(ui.ctx());
        self.orbit_ui(ui.ctx());
        self.queue_add_ui(ui.ctx());
        self.update_title(ui.ctx());
        egui::Panel::left("project").show(ui, |ui| {
            let job = self.job_active();
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_enabled_ui(!job, |ui| self.project_ui(ui));
            });
        });
        egui::Panel::right("settings").show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| self.settings_ui(ui));
        });
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| self.viewport_ui(ui));
        // An edit becomes one undo step once it's finished: no mouse button held, no text
        // field being typed in.
        let ctx = ui.ctx();
        let settled = !ctx.input(|i| i.pointer.any_down()) && !ctx.egui_wants_keyboard_input();
        self.history.observe(&self.scene, &self.timeline, settled);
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

    /// eframe writes the saved state with `ron::ser::to_string` and reads it with
    /// `ron::from_str` (`eframe::set_value` / `get_value`); a decode error silently resets
    /// everything to defaults, so the state must read back exactly as written.
    #[test]
    fn saved_state_round_trips_through_ron() {
        use aktis_scene::timeline::{Interp, Key, Property, Value};
        let mut timeline = Timeline {
            in_point: 1.5,
            out_point: 8.0,
            ..Timeline::default()
        };
        timeline.track_mut(Property::SunAltitude).set_key(Key {
            time: 2.0,
            value: Value::Scalar(30.0),
            interp: Interp::Ease,
        });
        let path = timeline.track_mut(Property::CameraPosition);
        path.constant_speed = true;
        path.set_key(Key {
            time: 0.0,
            value: Value::Vec3(Vec3::new(1.0, 64.0, -3.5)),
            interp: Interp::Linear,
        });
        let saved = Saved {
            engine: EngineChoice::ShaderPack,
            speed: Some(12.0),
            timeline,
            playhead: 3.25,
            project_path: Some(PathBuf::from("/tmp/a.aktis.toml")),
            ..Saved::default()
        };
        let text = ron::ser::to_string(&saved).unwrap();
        let back: Saved = ron::from_str(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
        assert_eq!(back.engine, EngineChoice::ShaderPack);
        assert_eq!(back.timeline, saved.timeline);
        assert_eq!(ron::ser::to_string(&back).unwrap(), text);

        let default = ron::ser::to_string(&Saved::default()).unwrap();
        let back: Saved = ron::from_str(&default).unwrap_or_else(|e| panic!("{e}\n{default}"));
        assert_eq!(ron::ser::to_string(&back).unwrap(), default);
    }

    /// Saved state from before M9 keeps its install folders and pack lists under
    /// `project` and `shader_packs`; they seed the library once, and are then only written
    /// as `library`.
    #[test]
    fn old_saved_state_seeds_the_library() {
        let mut old = Saved::default();
        old.project.extra_dirs = vec![PathBuf::from("/games/prism")];
        let game = PathBuf::from("/games/prism/instances/26.3/minecraft");
        old.project.packs.insert(
            game.clone(),
            crate::packs::PackChoice {
                enabled: vec![PathBuf::from("/packs/pbr.zip")],
                ..Default::default()
            },
        );
        old.shader_packs.insert(
            game.clone(),
            ShaderPackChoice {
                selected: Some(PathBuf::from("/packs/BSL.zip")),
                added: Vec::new(),
            },
        );
        // Written the way a 0.1.0 build wrote it: lists inside `project`, no `library`.
        let text = ron::ser::to_string(&old).unwrap();
        assert!(!text.contains("extra_dirs"), "no longer written: {text}");
        let text = text.replacen(
            "project:(",
            "project:(extra_dirs:[\"/games/prism\"],packs:{\"/games/prism/instances/26.3/minecraft\":(enabled:[\"/packs/pbr.zip\"])},",
            1,
        );
        let text = text.replacen(
            "denoise:",
            "shader_packs:{\"/games/prism/instances/26.3/minecraft\":(selected:Some(\"/packs/BSL.zip\"))},denoise:",
            1,
        );
        let mut back: Saved = ron::from_str(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
        assert_eq!(back.library, None);
        back.seed_library();
        assert_eq!(back.project.extra_dirs, old.project.extra_dirs);
        assert_eq!(back.project.packs, old.project.packs);
        assert_eq!(back.shader_packs, old.shader_packs);

        // A saved `library` wins over the old fields.
        let mut new = Saved {
            library: Some(Library {
                extra_dirs: vec![PathBuf::from("/other")],
                ..Library::default()
            }),
            ..Saved::default()
        };
        new.project.extra_dirs = vec![PathBuf::from("/ignored")];
        new.seed_library();
        assert_eq!(new.project.extra_dirs, [PathBuf::from("/other")]);
    }

    #[test]
    fn file_stems_and_timeline_keys() {
        assert_eq!(file_stem(" My: World "), "My_ World");
        assert_eq!(file_stem("///"), "___");
        assert_eq!(file_stem("  "), "aktis");
        let mut timeline = Timeline::default();
        assert!(!timeline_has_keys(&timeline));
        timeline.track_mut(aktis_scene::timeline::Property::SunAltitude);
        assert!(
            !timeline_has_keys(&timeline),
            "an empty track isn't work to lose"
        );
        timeline
            .track_mut(aktis_scene::timeline::Property::SunAltitude)
            .set_key(aktis_scene::timeline::Key {
                time: 1.0,
                value: aktis_scene::timeline::Value::Scalar(10.0),
                interp: aktis_scene::timeline::Interp::Smooth,
            });
        assert!(timeline_has_keys(&timeline));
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
