//! Project files (`<name>.aktis.toml`): everything a render needs (world, packs, engine,
//! scene, timeline, output) in one TOML file. Format: `docs/subsystems/scene.md` →
//! "Project file"; behaviour: `docs/subsystems/app.md` → "Project files".

use std::path::{Path, PathBuf};

use aktis_pt::PathTracerSettings;
use aktis_scene::Scene;
use aktis_scene::timeline::Timeline;
use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::loader::LoadRequest;
use crate::output::OutputSettings;
use crate::project::{SelectionSettings, WORLD_MAX_Y, WORLD_MIN_Y};
use crate::pt_panel::{BOUNCE_RANGE, SPP_RANGE};
use aktis_assets::{DEFAULT_MAX_TEXTURE_SIZE, clamp_texture_size_cap};

/// Current format version (`[project] format`).
pub const FORMAT: u32 = 1;
/// File extension, without the leading dot.
pub const EXTENSION: &str = "aktis.toml";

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
    /// Block `[x, z]` centre; omitted = spawn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub center: Option<[i32; 2]>,
    /// Chunk radius (the detail radius).
    pub radius: i32,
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
}

impl Default for WorldSection {
    fn default() -> Self {
        let sel = SelectionSettings::default();
        Self {
            game_folder: None,
            jar: None,
            save: None,
            center: None,
            radius: sel.radius,
            far_radius: sel.far_radius,
            memory_budget_gb: sel.memory_budget_gb,
            y_range: [sel.min_y, sel.max_y],
            max_texture_size: DEFAULT_MAX_TEXTURE_SIZE,
        }
    }
}

impl WorldSection {
    /// The selection, clamped.
    pub fn selection(&self) -> SelectionSettings {
        SelectionSettings {
            center: self.center.map(|[x, z]| (x, z)),
            radius: self.radius,
            far_radius: self.far_radius,
            min_y: self.y_range[0],
            max_y: self.y_range[1],
            memory_budget_gb: self.memory_budget_gb,
        }
        .normalized()
    }

    /// Fills the selection fields from `sel`.
    pub fn set_selection(&mut self, sel: &SelectionSettings) {
        let sel = sel.normalized();
        self.center = sel.center.map(|(x, z)| [x, z]);
        self.radius = sel.radius;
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    /// Shader pack (zip or folder); `None` = none chosen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shader_pack: Option<PathBuf>,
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
            shader_pack: None,
        }
    }
}

/// A whole project file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProjectFile {
    /// `[project]`.
    pub header: Header,
    /// `[world]`.
    pub world: WorldSection,
    /// `[packs]`.
    pub packs: PacksSection,
    /// `[engine]`.
    pub engine: EngineSection,
    /// The base scene: `[camera]`, `[sun]`, `[sky]`, `[fog]` at the top level.
    pub scene: Scene,
    /// `[timeline]`.
    pub timeline: Timeline,
    /// `[output]`.
    pub output: OutputSettings,
}

/// Reading form: the scene tables sit at the top level.
#[derive(Default, Deserialize)]
#[serde(default)]
struct RawFile {
    project: Header,
    world: WorldSection,
    packs: PacksSection,
    engine: EngineSection,
    timeline: Timeline,
    output: OutputSettings,
    #[serde(flatten)]
    scene: Scene,
}

/// Writing form of everything before `[timeline]`.
#[derive(Serialize)]
struct Head<'a> {
    project: &'a Header,
    world: &'a WorldSection,
    packs: &'a PacksSection,
    engine: &'a EngineSection,
    #[serde(flatten)]
    scene: &'a Scene,
}

/// Writing form of everything after `[timeline]`.
#[derive(Serialize)]
struct Tail<'a> {
    output: &'a OutputSettings,
}

fn non_empty(p: Option<PathBuf>) -> Option<PathBuf> {
    p.filter(|p| !p.as_os_str().is_empty())
}

impl ProjectFile {
    /// Parses a project file. Missing tables and fields take their defaults; empty paths
    /// read as none; out-of-range values are clamped.
    pub fn from_toml(text: &str) -> Result<Self, toml::de::Error> {
        let raw: RawFile = toml::from_str(text)?;
        if raw.project.format > FORMAT {
            log::warn!(
                "project format {} is newer than this build's {FORMAT}; unknown parts are skipped",
                raw.project.format
            );
        }
        let mut world = raw.world;
        world.game_folder = non_empty(world.game_folder);
        world.jar = non_empty(world.jar);
        world.save = non_empty(world.save);
        let sel = world.selection();
        world.set_selection(&sel);
        world.max_texture_size = clamp_texture_size_cap(world.max_texture_size);
        let mut engine = raw.engine;
        engine.spp = engine.spp.clamp(SPP_RANGE.0, SPP_RANGE.1);
        engine.bounces = engine.bounces.clamp(BOUNCE_RANGE.0, BOUNCE_RANGE.1);
        engine.shader_pack = non_empty(engine.shader_pack);
        Ok(Self {
            header: Header { format: FORMAT },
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
            timeline: raw.timeline,
            output: raw.output.clamped(),
        })
    }

    /// Writes the file: sections in the documented order, keys one per line.
    pub fn to_toml(&self) -> Result<String, toml::ser::Error> {
        let head = toml::to_string_pretty(&Head {
            project: &self.header,
            world: &self.world,
            packs: &self.packs,
            engine: &self.engine,
            scene: &self.scene,
        })?;
        let tail = toml::to_string_pretty(&Tail {
            output: &self.output,
        })?;
        Ok(format!(
            "{}\n\n{}\n{}",
            head.trim_end(),
            self.timeline.to_toml_section(),
            tail.trim_end()
        ) + "\n")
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
            Some(jar) => missing.push(format!("Client jar not found: {}", jar.display())),
            None => missing.push("The project names no client jar.".to_owned()),
        }
        match &self.world.save {
            Some(save) if save.join("level.dat").is_file() => {}
            Some(save) => missing.push(format!("World not found: {}", save.display())),
            None => missing.push("The project names no world.".to_owned()),
        }
        if !missing.is_empty() {
            return Err(missing);
        }
        let sel = self.world.selection();
        Ok(LoadRequest {
            jar: self.world.jar.clone().expect("checked"),
            packs: self.packs.enabled.iter().rev().cloned().collect(),
            max_texture_size: clamp_texture_size_cap(self.world.max_texture_size),
            world: self.world.save.clone().expect("checked"),
            radius: sel.radius,
            far_radius: sel.far_radius,
            center: sel.center,
            min_y: sel.min_y.clamp(WORLD_MIN_Y, WORLD_MAX_Y),
            max_y: sel.max_y.clamp(WORLD_MIN_Y, WORLD_MAX_Y),
            memory_budget_gb: sel.memory_budget_gb,
        })
    }
}

/// `path` with `.aktis.toml` added unless it already ends in it (any case).
pub fn with_extension(path: PathBuf) -> PathBuf {
    let lower = path.to_string_lossy().to_lowercase();
    if lower.ends_with(&format!(".{EXTENSION}")) {
        path
    } else {
        let mut s = path.into_os_string();
        // "flyover.toml" → "flyover.aktis.toml" rather than "flyover.toml.aktis.toml".
        if lower.ends_with(".toml") {
            let trimmed = s.to_string_lossy();
            let stem = trimmed[..trimmed.len() - ".toml".len()].to_owned();
            s = stem.into();
        }
        s.push(format!(".{EXTENSION}"));
        PathBuf::from(s)
    }
}

/// The file name shown in the title bar: `flyover.aktis.toml`, or "Untitled".
pub fn display_name(path: Option<&Path>) -> String {
    path.and_then(Path::file_name).map_or_else(
        || "Untitled".to_owned(),
        |n| n.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
mod tests;
