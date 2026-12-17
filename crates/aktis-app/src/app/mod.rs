//! Top-level application state: the `Session` (GPU, engines, world), the open project's
//! state and the `Screen` shown. Submodules hold the rest: `session` (loads, geometry,
//! shader-pack builds), `home` (the Home screen) and `workspace` (layout, panels, viewport,
//! project files, and the Video workspace's timeline, queue and encoding). See
//! `docs/subsystems/app.md` → "Modules".

use crate::strings::{fill, tr};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use crate::theme;

use aktis_pt::{PathTracer, PtView};
use aktis_render::preview::PreviewRenderer;
use aktis_render::tonemap::Look;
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
use crate::output::{Canvas, OutputFormat, OutputSettings, PreviewScale};
use crate::playback::{self, Playback};
use crate::project::{PanelAction, ProjectPanel, ProjectSettings, SelectionSettings, Shown};
use crate::project_dir;
use crate::project_file::{
    EngineChoice, EngineSection, PacksSection, ProjectFile, ProjectMode, Variant, View,
    WorldSection,
};
use crate::pt_panel::{self, ProgressClock, SavedPtSettings};
use crate::queue::{self, NewJob, QueueStatus, RenderQueue};
use crate::recent::{self, Library, RecentProject, Recents};
use crate::shader_pack::{self, PackWorld, SavedShaderPacks, ShaderPackChoice, ShaderPacks};
use crate::timeline_panel::{self, PanelState};
use crate::viewport::{Composition, Engines, FrameKey, Guides, Source, Viewport, frame_guide};
use aktis_render::catch_out_of_memory;

mod home;
mod live_reload;
mod move_area;
mod recovery;
mod session;
mod tabs;
mod updates;
mod workspace;

/// Which screen fills the window (ADR 0022).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Screen {
    /// Recent projects and the Minecraft library: the start screen.
    #[default]
    Home,
    /// The open project's workspace.
    Workspace,
}

/// A Video project's page (ADR 0022).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum VideoPage {
    /// Viewport, transport bar, timeline.
    #[default]
    Animate,
    /// Output settings and the render queue.
    Deliver,
}

impl VideoPage {
    fn label(self) -> &'static str {
        match self {
            Self::Animate => tr().animate,
            Self::Deliver => tr().deliver,
        }
    }
}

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
#[derive(Debug, Clone, PartialEq)]
enum ReplaceProject {
    /// Create the project the New Project dialog describes, and open it.
    Create(Box<crate::new_project::NewProject>),
    /// Open a project folder.
    Open,
    /// Open a project file: a format-1 file or a folder's `project.aktis.toml`.
    OpenFile,
    /// Open this project folder or format-1 file (a recent project from Home).
    OpenPath(PathBuf),
    /// Open a queued job's snapshot as an untitled project.
    Job(u64),
    /// Close the front project (its tab's ×, M21 task 7b).
    Close,
    /// A new untitled Image project on this structure file (dropped on Home, M18 task 4).
    Structure(PathBuf),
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
    /// Home's grid/list choice and sort order.
    home: home::HomePrefs,
    /// Where the New Project dialog last created a project.
    new_project_location: Option<PathBuf>,
    /// Written by builds that autosave (M9 task 9): an untitled session in this state isn't
    /// restored. Older state restores it once.
    autosave_era: bool,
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
    /// The canvas (also in the project file); `None` in saved state from before M9 task 6,
    /// which takes the open project file's.
    canvas: Option<Canvas>,
    /// The open project file (a project folder's `project.aktis.toml`, or a format-1
    /// file); `None` = untitled.
    project_path: Option<PathBuf>,
    /// The open project's world when it couldn't be loaded (see `AktisApp::world_override`).
    world_override: Option<(WorldSection, PacksSection)>,
    /// Playhead time in seconds.
    playhead: f64,
    /// Bottom panel: open, tab, collapsed groups, zoom.
    timeline_panel: PanelState,
    /// What fraction of the canvas the viewport renders at.
    preview_scale: PreviewScale,
    /// Guides drawn over the viewport's image.
    guides: Guides,
    /// The render queue.
    queue: RenderQueue,
    /// The ffmpeg chosen with "Choose…"; `None` = search automatically.
    ffmpeg_path: Option<PathBuf>,
    /// Edit › Reduce motion: no UI animations.
    reduce_motion: bool,
    /// The docked workspace's layout per mode (M21 task 7a).
    layouts: crate::layout::Layouts,
    /// The UI's language (M21 task 9); missing = English.
    lang: crate::strings::Lang,
    /// App updates: whether to check, the channel, the last check (ADR 0057).
    updates: crate::updates::UpdatePrefs,
}

impl Saved {
    /// Moves the library into place: from `library`, or for saved state older than M9 from
    /// the Project panel's and shader packs' lists (read, never written again).
    /// Returns whether skins are downloaded.
    fn seed_library(&mut self) -> bool {
        let library = self.library.take().unwrap_or_else(|| Library {
            extra_dirs: std::mem::take(&mut self.project.extra_dirs),
            packs: std::mem::take(&mut self.project.packs),
            shader_packs: std::mem::take(&mut self.shader_packs),
            download_skins: false,
        });
        self.project.extra_dirs = library.extra_dirs;
        self.project.packs = library.packs;
        self.shader_packs = library.shader_packs;
        library.download_skins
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
    /// Mod jars between the jar and the packs (M18 task 6).
    mods: Vec<std::path::PathBuf>,
    /// Problems with resource packs, shown under the stats.
    pack_warnings: Vec<String>,
    load_seconds: f32,
    /// Loaded from the project panel (not the command line), so it is reopened next run.
    from_panel: bool,
    /// What was loaded (the packs panel compares and reuses it for Apply).
    request: LoadRequest,
    /// The prop skins and items loaded with it (M17 task 4, M20 task 6); a change reloads
    /// with the same blocks.
    prop_assets: crate::loader::PropAssets,
    /// Item ids of the world's jar, mods and packs, for the props' item pickers (M20).
    items: Arc<Vec<String>>,
    /// The world's blocks, kept so Apply skips reading chunks.
    blocks: Reuse,
    /// This load reused the previous load's blocks.
    reused: bool,
    /// Texture array: layers, layer size, size without the cap, layers scaled down, bytes.
    textures: TextureInfo,
    /// Block tags for material overrides (M14).
    tags: Arc<aktis_assets::BlockTags>,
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
        let mut s = fill(
            tr().px_mib,
            &[
                ("layers", &self.layers),
                ("size", &self.size),
                ("bytes", &format!("{:.0}", self.bytes as f64 / 1048576.0)),
            ],
        );
        if self.pbr != (0, 0) {
            s.push_str(&fill(
                tr().labpbr_normal_specular_maps,
                &[("normal", &self.pbr.0), ("specular", &self.pbr.1)],
            ));
        }
        if self.downscaled > 0 {
            s.push_str(&fill(
                tr().sp_scaled_down_from_up_to_px,
                &[
                    ("downscaled", &self.downscaled),
                    ("natural_size", &self.natural_size),
                ],
            ));
        }
        s
    }
}

/// A load in progress and what to do when it finishes.
struct PendingLoad {
    task: LoadTask,
    request: LoadRequest,
    /// The prop skins it loads (M17 task 4).
    prop_assets: crate::loader::PropAssets,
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
            Some(dt) if dt > 0.0 => fill(
                tr().fps_ms,
                &[
                    ("fps", &format!("{:.0}", 1.0 / dt)),
                    ("ms", &format!("{:.1}", dt * 1000.0)),
                ],
            ),
            _ => "idle".to_owned(),
        }
    }
}

/// What outlives a screen: the GPU, the three engines, the viewport, the world they draw and
/// the loads, mesh builds and job that change it. The Home screen and every workspace share
/// it (ADR 0022).
struct Session {
    render_state: egui_wgpu::RenderState,
    gpu: GpuContext,
    preview: PreviewRenderer,
    path_tracer: PathTracer,
    /// The shader-pack engine and its background build.
    shader_packs: ShaderPacks,
    viewport: Viewport,
    /// Bumped whenever the preview's world changes.
    world_version: u64,
    /// The material overrides and world version the path tracer's material map was
    /// resolved for (M14).
    materials: Option<(u64, Vec<aktis_scene::MaterialOverride>)>,
    world: Option<WorldInfo>,
    load: Option<PendingLoad>,
    /// Geometry being built for an engine chosen after the load (ADR 0020).
    mesh_task: Option<MeshTask>,
    /// The denoiser worker and its latest result.
    denoising: Denoising,
    /// The runner of the current job once it renders.
    job: Option<JobRunner>,
    /// The running encode and its job.
    encoder: Option<(u64, Encoder)>,
}

/// Top-level application state.
/// What the middle of the workspace shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum ViewArea {
    /// The engines' live view.
    Viewport,
    /// The chunk map.
    Map,
}

pub struct AktisApp {
    /// The native menu bar (macOS, M23 task 6); does nothing elsewhere.
    menu_bar: crate::menu_bar::MenuBar,
    /// The GPU, the engines and the world they draw (shared by every screen).
    session: Session,
    /// The screen shown (not saved: the app starts on Home).
    screen: Screen,
    /// The Home screen's state (filters, thumbnails, open dialogs).
    home: home::HomeState,
    /// The New Project dialog while it's open.
    new_project: Option<home::NewProjectDialog>,
    /// File › Save as template… while open (M21 task 3): the name typed and World.
    save_template: Option<(String, bool)>,
    /// File › Copy Settings From… while open (M21 task 4).
    copy_settings: Option<crate::copy_settings::Dialog>,
    /// Edit › Reduce motion (saved): UI animations off.
    reduce_motion: bool,
    /// The docked workspace's layout per mode (M21 task 7a, `crate::layout`).
    layouts: crate::layout::Layouts,
    /// The open projects' tabs (M21 task 7b): the projects behind the front one.
    tabs: tabs::Tabs<tabs::BackProject>,
    /// Where the last project was created (saved); `None` = `~/Aktis Projects`.
    new_project_location: Option<PathBuf>,
    scene: Scene,
    fly: FlyCamera,
    project: ProjectPanel,
    egui_ctx: egui::Context,
    engine: EngineChoice,
    /// Shader-pack choices per instance (saved).
    shader_pack_choices: SavedShaderPacks,
    /// The chosen instance's `shaderpacks/` contents and the game folder they belong to
    /// (`None` = list it again).
    shader_packs_found: Option<(PathBuf, Option<Vec<PathBuf>>)>,
    /// The loaded world's saved player, read once per world version (Camera tab, M10).
    player: Option<(u64, Option<aktis_world::Player>)>,
    /// Live reload of the loaded world (`[world] watch`), while it's on.
    live_reload: Option<live_reload::LiveReload>,
    /// `--shaderpack`: the pack for this run (not saved), and the engine to save instead.
    shader_pack_override: Option<(PathBuf, EngineChoice)>,
    /// Shader-pack option values per pack file name (`[engine] shader_options`, M19
    /// task 1).
    shader_options: BTreeMap<String, aktis_sp::OptionValues>,
    /// The values builds use: `shader_options` as it was
    /// [`crate::pack_options::REBUILD_DELAY`] after the last edit.
    shader_options_applied: BTreeMap<String, aktis_sp::OptionValues>,
    /// When the options were last edited, until the build has them.
    shader_options_edited: Option<Instant>,
    /// Packs whose Iris options file was looked for this session.
    shader_options_seeded: std::collections::BTreeSet<String>,
    /// The pack options panel (open, screen).
    pack_options: crate::pack_options::PanelState,
    /// Last load or render error, shown in the viewport.
    error: Option<String>,
    frame_rate: FrameRate,
    /// Where a right-drag look started (points); the cursor is held there while it lasts.
    look_anchor: Option<egui::Pos2>,
    /// The point an orthographic right-drag orbits round, while one is on.
    orbit_pivot: Option<Vec3>,
    /// Viewport or Map in the middle of the workspace (M18; not saved).
    view_area: ViewArea,
    /// The chunk map's tiles, worker and view (M18 task 1).
    map: crate::map_view::MapView,
    /// The Camera tab's focus Pick is on: the next click in the viewport sets the focus.
    focus_pick: bool,
    /// Materials › Inspect is on (M21 task 5): the next click in the viewport inspects.
    inspect_pick: bool,
    /// The block Inspect last showed, until closed.
    inspected: Option<crate::inspect::BlockInfo>,
    /// The aperture image the path tracer holds (resolved path; `None`: none).
    aperture_mask_loaded: Option<PathBuf>,
    /// The image sky the engines hold: its file (or six skybox faces) and projection
    /// (M12 tasks 2, 3).
    sky_map_loaded: Option<(Vec<PathBuf>, aktis_scene::MapProjection)>,
    /// Result of the last "Save PNG…": the file written, or an error message.
    export_status: Option<Result<PathBuf, String>>,
    /// The path tracer is paused (keeps its image, adds no samples).
    pt_paused: bool,
    /// Samples the viewport's path tracer renders after the camera stops, until Render (ADR
    /// 0056).
    pt_preview_spp: u32,
    /// Render time of the path tracer's current image.
    pt_clock: ProgressClock,
    /// Denoise settings (shown only in builds with OIDN).
    denoise_settings: DenoiseSettings,
    /// Image renders: a progress snapshot every this many samples (0 = off; M15 task 5,
    /// `[engine] snapshot_every`).
    snapshot_every: u32,
    /// Path-traced renders: dump the accumulation every this many minutes (0 = only on Stop
    /// and quit; M15 task 6, `[engine] dump_every`).
    dump_every: u32,
    /// Path tracer with passes: renders also write pass PNGs (M21 task 10, `[engine]
    /// pass_pngs`).
    pass_pngs: bool,
    /// The texture of a tiled render's picture ([`crate::job_runner::Overview`]) and its
    /// version.
    job_overview: Option<(u64, egui::TextureHandle)>,
    /// The keyframe timeline (M7; edited from task 5 on).
    timeline: Timeline,
    /// Output format and destination (M7).
    output: OutputSettings,
    /// The canvas: the size renders and the viewport's frame have (M9).
    canvas: Canvas,
    /// The open project file (a project folder's `project.aktis.toml`, or a format-1
    /// file); `None` = untitled.
    project_path: Option<PathBuf>,
    /// The open project's mode (fixed per project; ADR 0022).
    mode: ProjectMode,
    /// The open Image project's views (kept and saved; edited from M9 task 8).
    views: Vec<View>,
    /// The open Image project's lighting variants (M21 task 1).
    variants: Vec<Variant>,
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
    /// What fraction of the canvas the viewport renders at (saved with the app).
    preview_scale: PreviewScale,
    /// Composition guides and safe areas over the viewport (saved with the app).
    guides: Guides,
    /// The canvas popover's aspect lock (not saved).
    canvas_lock: bool,
    /// The Inspector's tab (not saved).
    inspector_tab: workspace::InspectorTab,
    /// Inspector › Materials: search and selection (not saved).
    materials_state: workspace::MaterialsState,
    /// The Props tab's list choice, Place and skin download (M17 task 4).
    props_state: workspace::PropsState,
    /// A Video project's page (not saved).
    video_page: VideoPage,
    /// The Image workspace's state (its render history is in the project folder).
    image: workspace::ImageState,
    /// When to autosave (M9 task 9).
    autosaver: crate::autosave::Autosaver,
    /// An autosave waiting for Recover / Discard.
    recovery: Option<recovery::Recovery>,
    /// "Save changes … before quitting?" is open.
    quit_unsaved: bool,
    /// Undo/redo of the base scene, the timeline and the canvas (not saved).
    history: History,
    /// Timeline playback.
    playback: Playback,
    /// When playback last advanced (`None` while paused).
    last_tick: Option<std::time::Instant>,
    /// The Orbit dialog's values while it is open.
    orbit_dialog: Option<Orbit>,
    /// What `queue.toml` last got: the project folder and the queue written there.
    queue_written: Option<(PathBuf, RenderQueue)>,
    /// When `queue.toml` was last written (progress is written at most every 2 s).
    queue_written_at: Option<std::time::Instant>,
    /// The render queue: the open project's (`queue.toml`), or an untitled one's (saved with
    /// the app).
    queue: RenderQueue,
    /// Start was pressed and the queue hasn't stopped.
    queue_running: bool,
    /// The chunk a re-centring load failed at (not retried until the camera moves on).
    recentre_failed: Option<(i32, i32)>,
    /// Re-centring that keeps the overlap (M22 task 1), while it runs.
    move_task: Option<move_area::MoveTask>,
    /// The chunk a Follow camera job last asked the area to move to (M22 task 2); found
    /// still elsewhere once the move or load is over, the job fails.
    follow_asked: Option<(i32, i32)>,
    /// The queue's current job (preparing or rendering).
    queue_job: Option<u64>,
    /// The world load the queue started for its job.
    queue_loading: Option<LoadRequest>,
    /// The current job's shader pack and its option values (built instead of the editor's
    /// while the queue runs).
    queue_pack: Option<(PathBuf, aktis_sp::OptionValues)>,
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
    /// App updates (ADR 0057).
    updates: crate::updates::Updates,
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
        crate::theme::install(&cc.egui_ctx);
        crate::open_documents::set_context(&cc.egui_ctx);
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
        crate::strings::set_lang(saved.lang);
        crate::skins::set_downloads(saved.seed_library());
        let preview = PreviewRenderer::new(&gpu);
        let saved_canvas = saved.canvas;
        let saved_autosave_era = saved.autosave_era;
        let history = History::new(
            &saved.scene,
            &saved.timeline,
            saved_canvas.unwrap_or_default(),
            &saved.views,
            &[],
        );
        let mut path_tracer = PathTracer::new(&gpu);
        path_tracer.settings = saved.path_tracer.to_settings();
        // Several passes per displayed frame while the GPU has room (M15 task 8).
        path_tracer.set_frame_budget(Some(VIEWPORT_PASS_BUDGET));
        log::info!(
            "path tracer pass timing: {}",
            if path_tracer.has_gpu_timer() {
                "GPU timestamps"
            } else {
                "work-done callbacks"
            }
        );
        let mut app = Self {
            menu_bar: crate::menu_bar::MenuBar::new(&cc.egui_ctx),
            screen: Screen::default(),
            home: home::HomeState::new(saved.home),
            new_project: None,
            save_template: None,
            copy_settings: None,
            reduce_motion: saved.reduce_motion,
            layouts: saved.layouts,
            tabs: tabs::Tabs::default(),
            new_project_location: saved.new_project_location,
            session: Session {
                render_state,
                gpu,
                preview,
                path_tracer,
                shader_packs: ShaderPacks::default(),
                viewport: Viewport::default(),
                world_version: 0,
                materials: None,
                world: None,
                load: None,
                mesh_task: None,
                denoising: Denoising::default(),
                job: None,
                encoder: None,
            },
            scene: saved.scene,
            fly: FlyCamera {
                speed: saved.speed.unwrap_or(FlyCamera::default().speed),
            },
            project: ProjectPanel::new(saved.project),
            egui_ctx: cc.egui_ctx.clone(),
            engine: saved.engine,
            shader_pack_choices: saved.shader_packs,
            shader_packs_found: None,
            player: None,
            live_reload: None,
            shader_pack_override: None,
            shader_options: BTreeMap::new(),
            shader_options_applied: BTreeMap::new(),
            shader_options_edited: None,
            shader_options_seeded: Default::default(),
            pack_options: Default::default(),
            error: None,
            frame_rate: FrameRate::default(),
            look_anchor: None,
            orbit_pivot: None,
            view_area: ViewArea::Viewport,
            map: crate::map_view::MapView::default(),
            focus_pick: false,
            inspect_pick: false,
            inspected: None,
            aperture_mask_loaded: None,
            sky_map_loaded: None,
            export_status: None,
            pt_paused: false,
            pt_preview_spp: saved.path_tracer.preview_spp(),
            pt_clock: ProgressClock::default(),
            denoise_settings: saved.denoise,
            snapshot_every: 0,
            dump_every: crate::dumps::DEFAULT_EVERY_MINUTES,
            pass_pngs: false,
            job_overview: None,
            timeline: saved.timeline,
            output: saved.output,
            canvas: saved_canvas.unwrap_or_default(),
            project_baseline: None,
            project_path: saved.project_path,
            mode: saved.mode,
            views: saved.views,
            variants: Vec::new(),
            recent: saved.recent,
            world_override: saved.world_override,
            project_notes: Vec::new(),
            confirm: None,
            title: String::new(),
            playhead: saved.playhead,
            camera_override: CameraOverride::default(),
            timeline_panel: saved.timeline_panel,
            preview_scale: saved.preview_scale,
            guides: saved.guides,
            canvas_lock: false,
            inspector_tab: workspace::InspectorTab::default(),
            materials_state: workspace::MaterialsState::default(),
            props_state: workspace::PropsState::default(),
            video_page: VideoPage::default(),
            image: workspace::ImageState::default(),
            autosaver: crate::autosave::Autosaver::default(),
            recovery: None,
            quit_unsaved: false,
            history,
            playback: Playback::default(),
            last_tick: None,
            orbit_dialog: None,
            queue: saved.queue.restored(),
            queue_written: None,
            queue_written_at: None,
            queue_running: false,
            recentre_failed: None,
            move_task: None,
            follow_asked: None,
            queue_job: None,
            queue_loading: None,
            queue_pack: None,
            queue_engine: None,
            editor_world: None,
            queue_add: None,
            quit_confirm: false,
            allow_close: false,
            ffmpeg: ffmpeg::find(saved.ffmpeg_path.as_deref()),
            ffmpeg_choice: saved.ffmpeg_path,
            updates: crate::updates::Updates::new(saved.updates),
        };
        match &app.ffmpeg {
            Ok(f) => log::info!("ffmpeg {} at {}", f.version, f.path.display()),
            Err(e) => log::info!("video encoding unavailable: {e}"),
        }
        app.playhead = animate::snap(
            &app.timeline,
            app.playhead.clamp(0.0, app.timeline.duration),
        );
        // The last project opens from its file (M9 task 9): what's on disk is the truth, and
        // an autosave newer than the file is offered for recovery. A world on the command
        // line opens an untitled project instead.
        let cli_world = args.jar.is_some() && args.world.is_some();
        // A launch by double-clicking a project in Finder (M23 task 4) opens that project
        // on the first frame instead of the last one.
        let from_finder = crate::open_documents::has_pending();
        let mut reopened = false;
        if !cli_world
            && !from_finder
            && let Some(path) = app.project_path.clone()
        {
            match ProjectFile::read(&path) {
                Ok(file) => {
                    // 0.1.0 kept one queue in app.ron: without a queue.toml it stays.
                    let saved_queue = app.queue.clone();
                    app.apply_project(file, Some(path.clone()), true);
                    let has_file = project_dir::root_of(&path)
                        .is_some_and(|r| r.join(queue::FILE_NAME).is_file());
                    if !has_file && app.queue.jobs.is_empty() {
                        app.queue = saved_queue;
                    }
                    app.offer_recovery(Some(&path));
                    reopened = true;
                }
                Err(e) => {
                    log::warn!("last project: {e:#}");
                    app.project_notes.push((
                        false,
                        fill(
                            tr().project_file_unreadable_save_writes_it,
                            &[("e", &format!("{:#}", e))],
                        ),
                    ));
                }
            }
        } else if from_finder {
            // The double-clicked project takes the place of an empty untitled one.
            app.reset_untitled();
        } else if !cli_world && saved_autosave_era {
            // An untitled session isn't restored: quitting asked to save it, and a crash
            // left its autosave, offered here.
            app.reset_untitled();
            app.offer_recovery(None);
        }
        if let Some(pack) = args.shaderpack {
            app.shader_pack_override = Some((pack, app.engine));
            app.engine = EngineChoice::ShaderPack;
        }
        let sel = app.project.settings.selection.normalized();
        if let (Some(jar), Some(world)) = (args.jar, args.world) {
            // A world on the command line skips Home.
            app.screen = Screen::Workspace;
            // A structure file on the command line opens like a save (M18 task 4).
            let structure = aktis_world::structure::is_structure_file(&world)
                .then(aktis_world::structure::StructureOptions::default);
            let request = LoadRequest {
                jar,
                packs: args.packs,
                mods: args.mods,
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
                chunks: None,
                look: app.project.settings.look.normalized(),
                structure,
            };
            app.start_load(request, false, None, None);
        } else if app.project.settings.reopen && !reopened && !from_finder {
            match app.project.settings.request(app.project.instances()) {
                Some(request) => {
                    // An untitled session starts fresh (the camera is placed); before M9
                    // task 9 it was restored, camera included.
                    let camera = (!saved_autosave_era).then(|| app.scene.camera.clone());
                    app.start_load(request, true, camera, None);
                }
                None => log::info!("last world is no longer available; not reopening it"),
            }
        }
        theme::set_reduce_motion(&cc.egui_ctx, app.reduce_motion);
        Ok(app)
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
        let modal = theme::modal(ctx, egui::Id::unique("quit_while_rendering")).show(ctx, |ui| {
            ui.set_max_width(380.0);
            ui.heading(tr().stop_rendering_and_quit);
            ui.weak(tr().the_job_resumes_on_the_next);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add(theme::primary(tr().quit)).clicked() {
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
        match answer {
            Some(true) => {
                if let Some((_, encoder)) = self.session.encoder.take() {
                    encoder.kill();
                }
                if let Some(job) = &mut self.session.job {
                    let mut engines = JobEngines {
                        preview: &mut self.session.preview,
                        pt: &mut self.session.path_tracer,
                        sp: &mut self.session.shader_packs.engine,
                    };
                    // The frame in progress continues from its dump on the next Start.
                    if let Err(e) = job.dump_now(&self.session.gpu, &engines) {
                        log::warn!("quit: {e}");
                    }
                    job.cancel(&mut engines);
                    job.wait_for_writes();
                }
                self.session.job = None;
                if let Some(e) = self.queue_job.and_then(|id| self.queue.get_mut(id)) {
                    e.status = QueueStatus::Interrupted;
                }
                self.queue_running = false;
                self.quit_confirm = false;
                // Closing again asks about unsaved changes next (`quit_unsaved_ui`).
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Some(false) => self.quit_confirm = false,
            None => {}
        }
    }
}

/// Whether any track of `timeline` has keys.
fn timeline_has_keys(timeline: &Timeline) -> bool {
    timeline.tracks.iter().any(|t| !t.keys.is_empty())
}

/// `name` made file-safe (letters, digits, `-`, `_` and spaces), or "aktis" when nothing is
/// left.
/// GPU time per displayed frame the viewport's path tracer may spend on passes (M15
/// answer 16).
const VIEWPORT_PASS_BUDGET: std::time::Duration = std::time::Duration::from_millis(12);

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

/// The first camera on a structure (M18 task 4): from the south-east, 30° down, far enough
/// that the box `min..max` (block corners) fits the vertical field of view; an orthographic
/// camera gets a view height that fits it.
fn structure_camera(min: Vec3, max: Vec3, base: &Camera) -> Camera {
    let center = (min + max) * 0.5;
    let radius = ((max - min).length() * 0.5).max(1.0);
    let half_fov = (base.fov_y.clamp(10.0, 120.0) * 0.5).to_radians();
    let distance = radius / half_fov.sin() * 1.05;
    let pitch = 30.0f32.to_radians();
    let back = Vec3::new(
        pitch.cos() * std::f32::consts::FRAC_1_SQRT_2,
        pitch.sin(),
        pitch.cos() * std::f32::consts::FRAC_1_SQRT_2,
    );
    let mut camera = overview_camera(center, base);
    let eye = center + back * distance;
    let dir = (center - eye).normalize();
    camera.position = eye;
    camera.yaw = (-dir.x).atan2(dir.z).to_degrees().rem_euclid(360.0);
    camera.pitch = (-dir.y).asin().to_degrees();
    if base.projection == aktis_scene::Projection::Orthographic {
        camera.ortho_height = (radius * 2.1).max(aktis_scene::MIN_ORTHO_HEIGHT);
    }
    camera
}

impl eframe::App for AktisApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        // Progress waits up to 2 s for `queue.toml`; write it now (also on quit).
        self.queue_written_at = None;
        self.sync_queue_file();
        let mut project = self.project.settings.clone();
        project.reopen = self.session.world.as_ref().is_some_and(|w| w.from_panel);
        let saved = Saved {
            project,
            library: Some(Library {
                extra_dirs: self.project.settings.extra_dirs.clone(),
                packs: self.project.settings.packs.clone(),
                shader_packs: self.shader_pack_choices.clone(),
                download_skins: crate::skins::downloads(),
            }),
            recent: self.recent.clone(),
            home: self.home.prefs(),
            new_project_location: self.new_project_location.clone(),
            autosave_era: true,
            mode: self.mode,
            views: self.views.clone(),
            scene: self.scene.clone(),
            speed: Some(self.fly.speed),
            // `--shaderpack` isn't remembered: save the engine chosen before it.
            engine: match &self.shader_pack_override {
                Some((_, before)) if self.engine == EngineChoice::ShaderPack => *before,
                _ => self.engine,
            },
            path_tracer: SavedPtSettings::from_settings(&self.session.path_tracer.settings)
                .with_preview_spp(self.pt_preview_spp),
            denoise: self.denoise_settings,
            shader_packs: self.shader_pack_choices.clone(),
            timeline: self.timeline.clone(),
            output: self.output.clone(),
            canvas: Some(self.canvas),
            project_path: self.project_path.clone(),
            world_override: self.world_override.clone(),
            playhead: self.playhead,
            timeline_panel: self.timeline_panel.clone(),
            preview_scale: self.preview_scale,
            guides: self.guides,
            queue: self.queue.clone(),
            ffmpeg_path: self.ffmpeg_choice.clone(),
            reduce_motion: self.reduce_motion,
            layouts: self.layouts.clone(),
            lang: crate::strings::lang(),
            updates: self.updates.prefs.clone(),
        };
        eframe::set_value(storage, STORAGE_KEY, &saved);
    }

    fn on_exit(&mut self) {
        // A ready update is applied now (ADR 0057).
        self.updates.on_exit();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        theme::begin_frame(ui.ctx());
        self.poll_load();
        self.poll_move();
        self.maybe_recentre(ui.ctx());
        self.maybe_reload_prop_assets();
        self.sync_prop_download();
        self.live_reload_tick(ui.ctx());
        self.sync_residency();
        self.sync_shader_pack();
        self.sync_materials();
        self.quit_ui(ui.ctx());
        self.quit_unsaved_ui(ui.ctx());
        self.recovery_ui(ui.ctx());
        self.updates_tick(ui.ctx());
        self.autosave_tick();
        // The queue runs whichever screen is shown: its job belongs to the session.
        self.step_queue(ui.ctx());
        self.poll_merge(ui.ctx());
        self.new_project_ui(ui.ctx());
        self.confirm_ui(ui.ctx());
        self.save_template_ui(ui.ctx());
        self.copy_settings_ui(ui.ctx());
        self.update_title(ui.ctx());
        self.file_shortcuts(ui.ctx());
        self.open_finder_documents();
        self.menu_bar_tick(ui.ctx());
        self.sync_queue_file();
        // A new screen fades in.
        let opacity =
            theme::fade_in_on_change(ui, egui::Id::unique("screen_fade"), self.screen as u8);
        match self.screen {
            Screen::Home => self.home_ui(ui),
            Screen::Workspace => self.workspace_ui(ui),
        }
        ui.set_opacity(opacity);
        self.drop_ui(ui.ctx());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_structure_camera_sees_the_whole_box() {
        let (min, max) = (Vec3::new(0.0, 64.0, 0.0), Vec3::new(31.0, 80.0, 9.0));
        let cam = structure_camera(min, max, &Camera::default());
        let center = (min + max) * 0.5;
        assert!(
            cam.forward()
                .abs_diff_eq((center - cam.position).normalize(), 1e-5)
        );
        assert!((cam.pitch - 30.0).abs() < 1e-3, "{}", cam.pitch);
        // From the south-east: the eye is east (+x) and south (+z) of the centre.
        assert!(cam.position.x > center.x && cam.position.z > center.z);
        // Every corner is inside the vertical field of view.
        let half = (Camera::default().fov_y * 0.5).to_radians();
        for i in 0..8 {
            let corner = Vec3::new(
                if i & 1 == 0 { min.x } else { max.x },
                if i & 2 == 0 { min.y } else { max.y },
                if i & 4 == 0 { min.z } else { max.z },
            );
            let to = (corner - cam.position).normalize();
            assert!(to.dot(cam.forward()) > half.cos(), "corner {corner}");
        }
    }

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
            in_handle: None,
            out_handle: None,
        });
        let path = timeline.track_mut(Property::CameraPosition);
        path.constant_speed = true;
        path.set_key(Key {
            time: 0.0,
            value: Value::Vec3(Vec3::new(1.0, 64.0, -3.5)),
            interp: Interp::Linear,
            in_handle: None,
            out_handle: None,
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
                in_handle: None,
                out_handle: None,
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
