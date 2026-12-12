//! Project files (`project.aktis.toml` in a project folder, or a format-1
//! `<name>.aktis.toml`): everything a render needs (mode, canvas, world, packs, engine,
//! scene, and the timeline and output of a Video project or the views and variants of an
//! Image project)
//! in one TOML file. Format: `docs/subsystems/scene.md` → "Project file" and "Project
//! format 2"; behaviour: `docs/subsystems/app.md` → "Project files".

use crate::strings::{fill, tr};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use aktis_pt::PathTracerSettings;
use aktis_scene::Scene;
use aktis_scene::timeline::Timeline;
use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::loader::LoadRequest;
use crate::output::{Canvas, OutputSettings};
use crate::project::{SelectionSettings, WORLD_MAX_Y, WORLD_MIN_Y};
use crate::pt_panel::{BOUNCE_RANGE, SPP_RANGE};
use crate::world_look::{UnknownBlocksChoice, WorldLook};
use aktis_assets::{DEFAULT_MAX_TEXTURE_SIZE, clamp_texture_size_cap};
use aktis_world::ChunkSet;
use aktis_world::structure::StructureOptions;

/// Current format version (`[project] format`).
pub const FORMAT: u32 = 2;
/// File extension, without the leading dot.
pub const EXTENSION: &str = "aktis.toml";

/// What a project makes; fixed when it's created (ADR 0022).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProjectMode {
    /// Stills: views and a render history, no timeline.
    Image,
    /// Animations: timeline, playback, render queue and video output.
    #[default]
    Video,
}

impl ProjectMode {
    /// "Image" or "Video".
    pub fn label(self) -> &'static str {
        match self {
            Self::Image => tr().image,
            Self::Video => tr().video,
        }
    }

    /// Reads a `mode` value; `None` for anything else.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "image" => Some(Self::Image),
            "video" => Some(Self::Video),
            _ => None,
        }
    }
}

/// `[[views]]`: a saved camera position in an Image project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct View {
    /// Name shown in the list.
    pub name: String,
    /// Camera position in block coordinates.
    pub position: glam::Vec3,
    /// Yaw in degrees.
    pub yaw: f32,
    /// Pitch in degrees.
    pub pitch: f32,
    /// Roll in degrees.
    pub roll: f32,
    /// Vertical field of view in degrees.
    pub fov_y: f32,
    /// Projection (M11; missing = perspective).
    pub projection: aktis_scene::Projection,
    /// Orthographic view height in blocks (M11).
    pub ortho_height: f32,
    /// Distance between the eyes in blocks, VR projections (M11; missing = 0.065).
    pub eye_separation: f32,
    /// Lens radius in blocks (M11; missing in older files = 0, pinhole).
    pub aperture: f32,
    /// Focus distance in blocks (M11).
    pub focus_distance: f32,
    /// Lens shift in image heights (M11; missing = 0).
    pub shift_x: f32,
    /// Vertical lens shift (M11; missing = 0).
    pub shift_y: f32,
    /// Aperture shape (M11; missing = circle).
    pub aperture_shape: aktis_scene::ApertureShape,
    /// Aperture image, as in `scene.camera.aperture_mask` (M11; missing = none).
    pub aperture_mask: String,
    /// The view's picture in the project folder, `views/NNNN.png` (M21 task 2; missing =
    /// none). Not part of the camera: [`View::matches`] ignores it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub picture: String,
}

impl View {
    /// A view named `name` of `camera`'s placement and lens.
    pub fn of(name: String, camera: &aktis_scene::Camera) -> Self {
        Self {
            name,
            position: camera.position,
            yaw: camera.yaw,
            pitch: camera.pitch,
            roll: camera.roll,
            fov_y: camera.fov_y,
            projection: camera.projection,
            ortho_height: camera.ortho_height,
            eye_separation: camera.eye_separation,
            aperture: camera.aperture,
            focus_distance: camera.focus_distance,
            shift_x: camera.shift_x,
            shift_y: camera.shift_y,
            aperture_shape: camera.aperture_shape,
            aperture_mask: camera.aperture_mask.clone(),
            picture: String::new(),
        }
    }

    /// Moves `camera` to this view (exposure is kept).
    pub fn apply(&self, camera: &mut aktis_scene::Camera) {
        camera.position = self.position;
        camera.yaw = self.yaw;
        camera.pitch = self.pitch;
        camera.roll = self.roll;
        camera.fov_y = self.fov_y;
        camera.projection = self.projection;
        camera.ortho_height = self.ortho_height;
        camera.eye_separation = self.eye_separation;
        camera.aperture = self.aperture;
        camera.focus_distance = self.focus_distance;
        camera.shift_x = self.shift_x;
        camera.shift_y = self.shift_y;
        camera.aperture_shape = self.aperture_shape;
        camera.aperture_mask = self.aperture_mask.clone();
    }

    /// Whether `camera` is on this view.
    pub fn matches(&self, camera: &aktis_scene::Camera) -> bool {
        Self {
            picture: self.picture.clone(),
            ..Self::of(self.name.clone(), camera)
        } == *self
    }
}

impl Default for View {
    fn default() -> Self {
        Self::of(String::new(), &aktis_scene::Camera::default())
    }
}

/// `[[variants]]`: an Image project's lighting variant (M21 task 1, ADR 0046): the sun,
/// sky and fog to render the same view with, for example at another time of day.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Variant {
    /// Name shown in the list and in its renders' labels.
    pub name: String,
    /// `[variants.sun]`, as the scene's `[sun]`.
    pub sun: aktis_scene::Sun,
    /// `[variants.sky]`, as the scene's `[sky]`.
    pub sky: aktis_scene::Sky,
    /// `[variants.fog]`, as the scene's `[fog]`.
    pub fog: aktis_scene::Fog,
}

impl Variant {
    /// A variant named `name` of `scene`'s sun, sky and fog.
    pub fn of(name: String, scene: &aktis_scene::Scene) -> Self {
        Self {
            name,
            sun: scene.sun.clone(),
            sky: scene.sky.clone(),
            fog: scene.fog.clone(),
        }
    }

    /// Gives `scene` this variant's sun, sky and fog (everything else is kept).
    pub fn apply(&self, scene: &mut aktis_scene::Scene) {
        scene.sun = self.sun.clone();
        scene.sky = self.sky.clone();
        scene.fog = self.fog.clone();
    }

    /// Whether `scene` has this variant's sun, sky and fog.
    pub fn matches(&self, scene: &aktis_scene::Scene) -> bool {
        self.sun == scene.sun && self.sky == scene.sky && self.fog == scene.fog
    }
}

/// The label of a render of `variant` from the view called `view`: "Gate · Dusk", or the
/// variant's name alone off any view.
pub fn variant_label(view: Option<&str>, variant: &Variant) -> String {
    match view {
        Some(view) => format!("{view} · {}", variant.name),
        None => variant.name.clone(),
    }
}

/// One render job per variant (Render variants): `base` with each variant's sun, sky and
/// fog, labelled with [`variant_label`], in the list's order.
pub fn variant_jobs(
    base: &ProjectFile,
    variants: &[Variant],
    view: Option<&str>,
) -> Vec<(String, ProjectFile)> {
    variants
        .iter()
        .map(|v| {
            let mut project = base.clone();
            v.apply(&mut project.scene);
            (variant_label(view, v), project)
        })
        .collect()
}

impl Default for Variant {
    fn default() -> Self {
        Self::of(String::new(), &aktis_scene::Scene::default())
    }
}

/// The engine shown in the viewport.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineChoice {
    /// Rasterized preview.
    #[default]
    Preview,
    /// Path tracer (the preview stands in while the camera moves).
    PathTracer,
    /// Shader-pack engine (the preview stands in until the pack is built).
    ShaderPack,
}

/// `[project]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Header {
    /// Format version; files from newer builds load with a warning.
    pub format: u32,
}

/// `[project]` as read: a missing `format` is format 1; `mode` is checked by hand so an
/// unknown value only warns.
#[derive(Default, Deserialize)]
#[serde(default)]
struct RawHeader {
    format: Option<u32>,
    mode: Option<String>,
}

/// `[project]` as written.
#[derive(Serialize)]
struct HeaderOut {
    format: u32,
    mode: ProjectMode,
}

/// `[output]` as read: format 1 (and a format-2 file without `[canvas]`) has the size here.
#[derive(Default, Deserialize)]
#[serde(default)]
struct RawOutput {
    width: Option<u32>,
    height: Option<u32>,
    #[serde(flatten)]
    settings: OutputSettings,
}

impl Default for Header {
    fn default() -> Self {
        Self { format: FORMAT }
    }
}

/// `[world]`: what to load.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorldSection {
    /// Game folder of the instance (selects it in the Project panel).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub game_folder: Option<PathBuf>,
    /// Client jar.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jar: Option<PathBuf>,
    /// Save folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub save: Option<PathBuf>,
    /// A structure file (`.nbt`, `.schem`, `.litematic`; M18 task 4, ADR 0040); present =
    /// it is the world in place of `save`, and the area settings aren't used.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub structure: Option<PathBuf>,
    /// A grass floor under a structure; missing = on, written only when off.
    #[serde(skip_serializing_if = "is_true")]
    pub floor: bool,
    /// Block `[x, z]` centre; omitted = spawn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub center: Option<[i32; 2]>,
    /// Chunk radius (the detail radius).
    pub radius: i32,
    /// A free-shape selection as row runs `[z, x0, x1]` (M18 task 2, ADR 0038); present =
    /// it replaces `center` and `radius`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chunks: Option<ChunkSet>,
    /// Far-terrain radius in chunks; missing = 0 (files from before M8 render as they did),
    /// new projects write the panel's (64 by default).
    #[serde(default)]
    pub far_radius: i32,
    /// Memory budget in GB, 0 = Auto (50 % of RAM); lowers the radius when a load wouldn't
    /// fit (ADR 0020).
    pub memory_budget_gb: u32,
    /// Lowest and highest block row.
    pub y_range: [i32; 2],
    /// Texture size cap in pixels.
    pub max_texture_size: u32,
    /// Biome blend radius in blocks, 0–7 (M10); missing = 2.
    pub biome_blend: u8,
    /// What blocks without a blockstate file show: `mark` or `hide` (M10); missing = mark.
    pub unknown_blocks: UnknownBlocksChoice,
    /// Draw the save's mobs (M17); missing = on.
    pub mobs: bool,
    /// Draw the save's armor stands (M17); missing = on.
    pub armor_stands: bool,
    /// Draw the save's players (M17); missing = off.
    pub players: bool,
    /// Hide faces only sealed caves see (M22 task 3); missing = off (older files mesh as
    /// they did), new projects write true.
    #[serde(default)]
    pub hide_caves: bool,
    /// Reload chunks the game saves while the world is shown (M10); missing = off.
    pub watch: bool,
    /// Load the instance's mod jars from `game_folder`'s `mods/` (M18 task 6); missing =
    /// on, written only when off.
    #[serde(skip_serializing_if = "is_true")]
    pub mods: bool,
}

impl Default for WorldSection {
    fn default() -> Self {
        let sel = SelectionSettings::default();
        Self {
            game_folder: None,
            jar: None,
            save: None,
            structure: None,
            floor: true,
            center: None,
            radius: sel.radius,
            chunks: None,
            far_radius: sel.far_radius,
            memory_budget_gb: sel.memory_budget_gb,
            y_range: [sel.min_y, sel.max_y],
            max_texture_size: DEFAULT_MAX_TEXTURE_SIZE,
            biome_blend: WorldLook::default().biome_blend,
            unknown_blocks: UnknownBlocksChoice::Mark,
            mobs: true,
            armor_stands: true,
            players: false,
            hide_caves: true,
            watch: false,
            mods: true,
        }
    }
}

impl WorldSection {
    /// The look settings (biome blend clamped).
    pub fn look(&self) -> WorldLook {
        WorldLook {
            biome_blend: self.biome_blend,
            unknown_blocks: self.unknown_blocks,
            mobs: self.mobs,
            armor_stands: self.armor_stands,
            players: self.players,
            hide_caves: self.hide_caves,
        }
        .normalized()
    }

    /// Sets the look settings.
    pub fn set_look(&mut self, look: WorldLook) {
        let look = look.normalized();
        self.biome_blend = look.biome_blend;
        self.unknown_blocks = look.unknown_blocks;
        self.mobs = look.mobs;
        self.armor_stands = look.armor_stands;
        self.players = look.players;
        self.hide_caves = look.hide_caves;
    }

    /// The selection, clamped.
    pub fn selection(&self) -> SelectionSettings {
        SelectionSettings {
            center: self.center.map(|[x, z]| (x, z)),
            radius: self.radius,
            far_radius: self.far_radius,
            min_y: self.y_range[0],
            max_y: self.y_range[1],
            memory_budget_gb: self.memory_budget_gb,
            chunks: self.chunks.clone(),
        }
        .normalized()
    }

    /// Fills the selection fields from `sel`.
    pub fn set_selection(&mut self, sel: &SelectionSettings) {
        let sel = sel.normalized();
        self.center = sel.center.map(|(x, z)| [x, z]);
        self.radius = sel.radius;
        self.chunks = sel.chunks;
        self.far_radius = sel.far_radius;
        self.memory_budget_gb = sel.memory_budget_gb;
        self.y_range = [sel.min_y, sel.max_y];
    }
}

/// `[packs]`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PacksSection {
    /// Enabled resource packs, highest priority first.
    pub enabled: Vec<PathBuf>,
}

/// `[engine]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineSection {
    /// Engine in the viewport and for renders.
    pub kind: EngineChoice,
    /// Path-tracer samples per pixel.
    pub spp: u32,
    /// Path-tracer bounces.
    pub bounces: u32,
    /// Path tracer: use LabPBR maps.
    pub pbr: bool,
    /// Path tracer: denoise.
    pub denoise: bool,
    /// Path tracer, Video projects: blend each denoised frame of an animation render with
    /// the previous one (M20 task 5, ADR 0045).
    pub temporal_denoise: bool,
    /// Path tracer: `lights`, `light_cell`, `sun`, `tint_cap` (M14).
    #[serde(flatten)]
    pub lighting: crate::pt_panel::Lighting,
    /// Path tracer, Image renders: save a PNG every this many samples (0 = off; M15
    /// task 5).
    pub snapshot_every: u32,
    /// Path tracer: dump the accumulation of a render in progress every this many minutes
    /// (0 = only on Stop and quit; M15 task 6).
    pub dump_every: u32,
    /// Path tracer with passes: also write each light pass as a PNG next to a render's
    /// frames (`0001_sun.png`; M21 task 10).
    pub pass_pngs: bool,
    /// Shader pack (zip or folder); `None` = none chosen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shader_pack: Option<PathBuf>,
    /// Shader-pack option values per pack (M19 task 1, ADR 0041): pack file name
    /// (`"BSL_v10.1.8.zip"`, not the path, so a project moves between machines) → the
    /// options that differ from the pack's defaults (`"true"`/`"false"` for on/off ones).
    /// A pack's table, even empty, means the project has used it.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub shader_options: BTreeMap<String, aktis_sp::OptionValues>,
}

impl Default for EngineSection {
    fn default() -> Self {
        let pt = PathTracerSettings::default();
        Self {
            kind: EngineChoice::default(),
            spp: pt.target_spp,
            bounces: pt.max_bounces,
            pbr: pt.pbr,
            denoise: true,
            temporal_denoise: false,
            lighting: crate::pt_panel::Lighting::of(&pt),
            snapshot_every: 0,
            dump_every: crate::dumps::DEFAULT_EVERY_MINUTES,
            pass_pngs: false,
            shader_pack: None,
            shader_options: BTreeMap::new(),
        }
    }
}

/// A whole project file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProjectFile {
    /// `[project]`.
    pub header: Header,
    /// `[project] mode`.
    pub mode: ProjectMode,
    /// `[world]`.
    pub world: WorldSection,
    /// `[packs]`.
    pub packs: PacksSection,
    /// `[engine]`.
    pub engine: EngineSection,
    /// The base scene: `[camera]`, `[sun]`, `[sky]`, `[fog]` at the top level.
    pub scene: Scene,
    /// `[timeline]` (Video projects; default in Image projects).
    pub timeline: Timeline,
    /// `[canvas]`.
    pub canvas: Canvas,
    /// `[output]` (Video projects; default in Image projects).
    pub output: OutputSettings,
    /// `[[views]]` (Image projects; empty in Video projects).
    pub views: Vec<View>,
    /// `[[variants]]` (M21 task 1; Image projects; empty in Video projects).
    pub variants: Vec<Variant>,
}

/// Reading form: the scene tables sit at the top level.
#[derive(Default, Deserialize)]
#[serde(default)]
struct RawFile {
    project: RawHeader,
    canvas: Option<Canvas>,
    views: Vec<View>,
    variants: Vec<Variant>,
    world: WorldSection,
    packs: PacksSection,
    engine: EngineSection,
    timeline: Timeline,
    output: RawOutput,
    #[serde(flatten)]
    scene: Scene,
}

/// Writing form of everything before `[timeline]`.
#[derive(Serialize)]
struct Head<'a> {
    project: HeaderOut,
    canvas: Canvas,
    world: &'a WorldSection,
    packs: &'a PacksSection,
    engine: &'a EngineSection,
    #[serde(flatten)]
    scene: &'a Scene,
}

/// Writing form of a Video project's `[output]`.
#[derive(Serialize)]
struct VideoTail<'a> {
    output: &'a OutputSettings,
}

/// Writing form of an Image project's views and variants.
#[derive(Serialize)]
struct ImageTail<'a> {
    #[serde(skip_serializing_if = "<[View]>::is_empty")]
    views: &'a [View],
    #[serde(skip_serializing_if = "<[Variant]>::is_empty")]
    variants: &'a [Variant],
}

/// Whether any track of `timeline` has a key.
fn has_keys(timeline: &Timeline) -> bool {
    timeline.tracks.iter().any(|t| !t.keys.is_empty())
}

fn non_empty(p: Option<PathBuf>) -> Option<PathBuf> {
    p.filter(|p| !p.as_os_str().is_empty())
}

impl ProjectFile {
    /// Parses a project file. Missing tables and fields take their defaults; empty paths
    /// read as none; out-of-range values are clamped.
    pub fn from_toml(text: &str) -> Result<Self, toml::de::Error> {
        Self::parse(text, None)
    }

    /// Parses a render-queue job's snapshot: like [`Self::from_toml`], but a format-1
    /// snapshot is always a Video project, so a job without keys keeps its output
    /// settings (jobs are written as Video projects, see [`Self::for_job`]).
    pub fn from_job_toml(text: &str) -> Result<Self, toml::de::Error> {
        Self::parse(text, Some(ProjectMode::Video))
    }

    /// This project as a render-queue snapshot: a Video project with everything kept (a
    /// job renders the timeline and writes the output, whatever the editor's mode).
    pub fn for_job(mut self) -> Self {
        self.mode = ProjectMode::Video;
        self.views.clear();
        self.variants.clear();
        self
    }

    /// `legacy_mode`: the mode of a format-1 file; `None` = decide by its keys.
    fn parse(text: &str, legacy_mode: Option<ProjectMode>) -> Result<Self, toml::de::Error> {
        let raw: RawFile = toml::from_str(text)?;
        // A file without `[project] format` is from before format 2 had one to miss.
        let format = raw.project.format.unwrap_or(1);
        if format > FORMAT {
            log::warn!(
                "project format {format} is newer than this build's {FORMAT}; unknown parts are skipped"
            );
        }
        let mode = if format < 2 {
            // Format 1 had no mode: an animation if it has keys, else a still.
            if let Some(mode) = legacy_mode {
                mode
            } else if has_keys(&raw.timeline) {
                ProjectMode::Video
            } else {
                ProjectMode::Image
            }
        } else {
            match raw.project.mode.as_deref().map(ProjectMode::parse) {
                Some(Some(mode)) => mode,
                _ => {
                    log::warn!(
                        "project mode {:?} isn't image or video; opening as video",
                        raw.project.mode
                    );
                    ProjectMode::Video
                }
            }
        };
        let mut world = raw.world;
        world.game_folder = non_empty(world.game_folder);
        world.jar = non_empty(world.jar);
        world.save = non_empty(world.save);
        world.structure = non_empty(world.structure);
        let sel = world.selection();
        world.set_selection(&sel);
        world.max_texture_size = clamp_texture_size_cap(world.max_texture_size);
        let look = world.look();
        world.set_look(look);
        let mut engine = raw.engine;
        engine.spp = engine.spp.clamp(SPP_RANGE.0, SPP_RANGE.1);
        engine.bounces = engine.bounces.clamp(BOUNCE_RANGE.0, BOUNCE_RANGE.1);
        engine.snapshot_every = engine.snapshot_every.min(SPP_RANGE.1);
        engine.dump_every = engine.dump_every.min(crate::dumps::MAX_EVERY_MINUTES);
        engine.lighting = {
            let mut pt = PathTracerSettings::default();
            engine.lighting.apply(&mut pt);
            crate::pt_panel::Lighting::of(&pt)
        };
        engine.shader_pack = non_empty(engine.shader_pack);
        let from_output = Canvas {
            width: raw.output.width.unwrap_or(Canvas::default().width),
            height: raw.output.height.unwrap_or(Canvas::default().height),
        };
        let canvas = match raw.canvas {
            Some(canvas) if format >= 2 => canvas,
            _ => from_output,
        }
        .clamped_for(mode);
        let (timeline, output, views, variants) = match mode {
            ProjectMode::Video => (
                raw.timeline,
                raw.output.settings.clamped(),
                Vec::new(),
                Vec::new(),
            ),
            ProjectMode::Image => (
                Timeline::default(),
                OutputSettings::default(),
                raw.views,
                raw.variants,
            ),
        };
        Ok(Self {
            header: Header { format: FORMAT },
            mode,
            world,
            packs: PacksSection {
                enabled: raw
                    .packs
                    .enabled
                    .into_iter()
                    .filter(|p| !p.as_os_str().is_empty())
                    .collect(),
            },
            engine,
            scene: raw.scene,
            timeline,
            canvas,
            output,
            views,
            variants,
        })
    }

    /// The file as it would read back: an Image project drops its timeline and output
    /// settings, a Video project its views; the canvas is clamped for the mode. The app compares projects in
    /// this form, so what a project's mode doesn't keep never counts as a change.
    pub fn normalized(mut self) -> Self {
        match self.mode {
            ProjectMode::Video => {
                self.views.clear();
                self.variants.clear();
            }
            ProjectMode::Image => {
                self.timeline = Timeline::default();
                self.output = OutputSettings::default();
            }
        }
        self.output = self.output.clamped();
        self.canvas = self.canvas.clamped_for(self.mode);
        self
    }

    /// Writes the file: sections in the documented order, keys one per line.
    pub fn to_toml(&self) -> Result<String, toml::ser::Error> {
        let head = toml::to_string_pretty(&Head {
            project: HeaderOut {
                format: FORMAT,
                mode: self.mode,
            },
            canvas: self.canvas,
            world: &self.world,
            packs: &self.packs,
            engine: &self.engine,
            scene: &self.scene,
        })?;
        let head = compact_chunks(&head, self.world.chunks.as_ref());
        let body = match self.mode {
            ProjectMode::Video => {
                let tail = toml::to_string_pretty(&VideoTail {
                    output: &self.output,
                })?;
                format!(
                    "{}\n\n{}\n{}",
                    head.trim_end(),
                    self.timeline.to_toml_section(),
                    tail.trim_end()
                )
            }
            ProjectMode::Image if self.views.is_empty() && self.variants.is_empty() => {
                head.trim_end().to_owned()
            }
            ProjectMode::Image => {
                let tail = toml::to_string_pretty(&ImageTail {
                    views: &self.views,
                    variants: &self.variants,
                })?;
                format!("{}\n\n{}", head.trim_end(), tail.trim_end())
            }
        };
        Ok(body + "\n")
    }

    /// Reads and parses `path`.
    pub fn read(path: &Path) -> anyhow::Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("can't read {}", path.display()))?;
        Self::from_toml(&text).with_context(|| format!("{} is not a valid project", path.display()))
    }

    /// Writes to `path` through a temporary file next to it, so a failed write never leaves
    /// half a project.
    pub fn write(&self, path: &Path) -> anyhow::Result<()> {
        let text = self.to_toml().context("can't write the project")?;
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        std::fs::write(&tmp, text).with_context(|| format!("can't write {}", tmp.display()))?;
        std::fs::rename(&tmp, path).with_context(|| format!("can't write {}", path.display()))
    }

    /// The load request for `[world]` and `[packs]`, or what's missing (one message each).
    /// Missing resource packs aren't checked here: the load reports them.
    pub fn request(&self) -> Result<LoadRequest, Vec<String>> {
        let mut missing = Vec::new();
        match &self.world.jar {
            Some(jar) if jar.is_file() => {}
            Some(jar) => missing.push(fill(tr().client_jar_not_found, &[("jar", &jar.display())])),
            None => missing.push(tr().the_project_names_no_client_jar.to_owned()),
        }
        match (&self.world.structure, &self.world.save) {
            (Some(file), _) if file.is_file() => {}
            (Some(file), _) => {
                missing.push(fill(tr().structure_not_found, &[("file", &file.display())]))
            }
            (None, Some(save)) if save.join("level.dat").is_file() => {}
            (None, Some(save)) => {
                missing.push(fill(tr().world_not_found, &[("world", &save.display())]))
            }
            (None, None) => missing.push(tr().the_project_names_no_world.to_owned()),
        }
        if !missing.is_empty() {
            return Err(missing);
        }
        let sel = self.world.selection();
        Ok(LoadRequest {
            jar: self.world.jar.clone().expect("checked"),
            packs: self.packs.enabled.iter().rev().cloned().collect(),
            mods: match &self.world.game_folder {
                Some(dir) if self.world.mods => aktis_assets::install::mod_jars(dir),
                _ => Vec::new(),
            },
            max_texture_size: clamp_texture_size_cap(self.world.max_texture_size),
            world: self
                .world
                .structure
                .clone()
                .or_else(|| self.world.save.clone())
                .expect("checked"),
            radius: sel.radius,
            far_radius: sel.far_radius,
            center: sel.center,
            min_y: sel.min_y.clamp(WORLD_MIN_Y, WORLD_MAX_Y),
            max_y: sel.max_y.clamp(WORLD_MIN_Y, WORLD_MAX_Y),
            memory_budget_gb: sel.memory_budget_gb,
            chunks: sel.chunks.map(std::sync::Arc::new),
            look: self.world.look(),
            structure: self.world.structure.as_ref().map(|_| StructureOptions {
                floor: self.world.floor,
            }),
        })
    }
}

/// For `skip_serializing_if`: a switch that is on by default.
fn is_true(b: &bool) -> bool {
    *b
}

/// `[world] chunks` with one run per line (`[z, x0, x1],`), not the pretty printer's one
/// number per line.
fn compact_chunks(text: &str, chunks: Option<&ChunkSet>) -> String {
    let Some(set) = chunks else {
        return text.to_owned();
    };
    let Some(start) = text.find("\nchunks = [\n") else {
        return text.to_owned();
    };
    let Some(len) = text[start + 1..].find("\n]\n") else {
        return text.to_owned();
    };
    let end = start + 1 + len + 3;
    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..=start]);
    out.push_str("chunks = [\n");
    for [z, x0, x1] in set.runs() {
        out.push_str(&format!("    [{z}, {x0}, {x1}],\n"));
    }
    out.push_str("]\n");
    out.push_str(&text[end..]);
    out
}

/// The file name shown in the title bar: `flyover.aktis.toml`, or "Untitled".
pub fn display_name(path: Option<&Path>) -> String {
    path.and_then(Path::file_name).map_or_else(
        || tr().untitled.to_owned(),
        |n| n.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
mod tests;
