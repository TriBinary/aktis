//! Project panel: pick a Minecraft instance and a world, set the selection, and load it.
//! Choices are saved with eframe's storage (see `docs/subsystems/app.md` → "Project panel").

use crate::strings::{fill, tr};
use crate::theme;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use aktis_assets::install::{self, GameInstance, SaveEntry};
use aktis_world::structure::{StructureInfo, StructureOptions};
use aktis_world::{ChunkSet, World};
use glam::IVec3;
use serde::{Deserialize, Serialize};

use crate::budget::{self, Budget, MAX_BUDGET_GB};
use crate::cli::DEFAULT_RADIUS;
use crate::loader::LoadRequest;
use crate::packs::{self, PackChoice, PacksCache};
use crate::project_file::EngineChoice;
use crate::world_look::{UnknownBlocksChoice, WorldLook};
use aktis_assets::{
    DEFAULT_MAX_TEXTURE_SIZE, MAX_TEXTURE_SIZE_CAP, MIN_TEXTURE_SIZE_CAP, clamp_texture_size_cap,
    texture_array_bytes,
};

/// Lowest block of 1.18+ overworlds.
pub const WORLD_MIN_Y: i32 = -64;
/// Highest block of 1.18+ overworlds.
pub const WORLD_MAX_Y: i32 = 319;
/// Largest radius the panel offers.
const MAX_RADIUS: i32 = 128;
/// Largest far radius (chunks).
pub const MAX_FAR_RADIUS: i32 = 512;
/// Far radius of new projects and the panel's default (chunks).
pub const DEFAULT_FAR_RADIUS: i32 = 64;

/// Selection around a centre column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SelectionSettings {
    /// Block `(x, z)` centre; `None` = the world's spawn.
    pub center: Option<(i32, i32)>,
    /// Chunk radius around the centre: the detail radius.
    pub radius: i32,
    /// Far-terrain radius in chunks (0 = none; far terrain only beyond `radius`).
    pub far_radius: i32,
    /// Lowest block row loaded.
    pub min_y: i32,
    /// Highest block row loaded.
    pub max_y: i32,
    /// Memory budget in GB that may lower the radius (0 = Auto, ADR 0020).
    pub memory_budget_gb: u32,
    /// A free-shape selection (M18 task 2, ADR 0038): when set, these chunks are the detail
    /// area instead of `center` and `radius`, and the far terrain is a square around their
    /// bounding box's centre.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chunks: Option<ChunkSet>,
}

impl Default for SelectionSettings {
    fn default() -> Self {
        Self {
            center: None,
            radius: DEFAULT_RADIUS,
            far_radius: DEFAULT_FAR_RADIUS,
            min_y: WORLD_MIN_Y,
            max_y: WORLD_MAX_Y,
            memory_budget_gb: 0,
            chunks: None,
        }
    }
}

impl SelectionSettings {
    /// Clamps values into range and orders `min_y ≤ max_y`.
    pub fn normalized(&self) -> Self {
        let (a, b) = (
            self.min_y.clamp(WORLD_MIN_Y, WORLD_MAX_Y),
            self.max_y.clamp(WORLD_MIN_Y, WORLD_MAX_Y),
        );
        Self {
            center: self.center,
            radius: self.radius.clamp(0, MAX_RADIUS),
            far_radius: self.far_radius.clamp(0, MAX_FAR_RADIUS),
            min_y: a.min(b),
            max_y: a.max(b),
            memory_budget_gb: self.memory_budget_gb.min(MAX_BUDGET_GB),
            chunks: self.chunks.clone().filter(|c| !c.is_empty()),
        }
    }

    /// Chunks covered: the chunk set's, else `(2r + 1)²`.
    pub fn chunk_count(&self) -> i64 {
        if let Some(set) = &self.chunks {
            return set.len() as i64;
        }
        let side = 2 * i64::from(self.radius.max(0)) + 1;
        side * side
    }

    /// The centre chunk: the chunk set's bounding-box centre, else the chunk of `center`
    /// (`spawn` when `None`).
    pub fn center_chunk(&self, spawn: (i32, i32)) -> (i32, i32) {
        if let Some(c) = self.chunks.as_ref().and_then(ChunkSet::center) {
            return c;
        }
        let (x, z) = self.center.unwrap_or(spawn);
        (x.div_euclid(16), z.div_euclid(16))
    }
}

/// Everything the panel remembers between runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectSettings {
    /// Install folders the user added (scanned with `install::scan_dir`). Saved in the
    /// app's [`crate::recent::Library`]; read here only from saved state older than M9.
    #[serde(skip_serializing)]
    pub extra_dirs: Vec<PathBuf>,
    /// Chosen instance, identified by its game folder.
    pub instance: Option<PathBuf>,
    /// Chosen save folder.
    pub world: Option<PathBuf>,
    /// A structure file opened as the world (M18 task 4); `Some` = it replaces the save.
    pub structure: Option<PathBuf>,
    /// A grass floor under a structure.
    pub floor: bool,
    /// Selection to load.
    pub selection: SelectionSettings,
    /// Whether a world from the panel was shown when the app closed (reload it on start).
    pub reopen: bool,
    /// Resource packs per instance, keyed by game folder. Saved in the app's
    /// [`crate::recent::Library`]; read here only from saved state older than M9.
    #[serde(skip_serializing)]
    pub packs: BTreeMap<PathBuf, PackChoice>,
    /// Largest texture layer size in pixels (clamped on use).
    pub max_texture_size: u32,
    /// Biome blend and unknown blocks (M10).
    pub look: WorldLook,
    /// Reload chunks the game saves while the world is shown (M10 task 7).
    pub watch: bool,
    /// Load the instance's mod jars (M18 task 6).
    pub mods: bool,
}

impl Default for ProjectSettings {
    fn default() -> Self {
        Self {
            extra_dirs: Vec::new(),
            instance: None,
            world: None,
            structure: None,
            floor: true,
            selection: SelectionSettings::default(),
            reopen: false,
            packs: BTreeMap::new(),
            max_texture_size: DEFAULT_MAX_TEXTURE_SIZE,
            look: WorldLook::default(),
            watch: false,
            mods: true,
        }
    }
}

/// Texture sizes above this use a lot of GPU memory; the panel warns.
pub const LARGE_TEXTURE_SIZE: u32 = 256;

/// The world on screen, as the panel needs it.
#[derive(Debug, Clone, Copy)]
pub struct Shown<'a> {
    /// What was loaded.
    pub request: &'a LoadRequest,
    /// Texture layers it uses (for the memory estimate).
    pub texture_layers: u32,
    /// What its structure file held, when it is one (M18 task 4).
    pub structure: Option<&'a StructureInfo>,
}

impl ProjectSettings {
    /// The load request for the current choices, if an instance with a client jar and a world
    /// are chosen.
    pub fn request(&self, instances: &[GameInstance]) -> Option<LoadRequest> {
        let instance = instances
            .iter()
            .find(|i| Some(&i.game_dir) == self.instance.as_ref())?;
        let structure = self.structure.as_ref().filter(|f| f.is_file());
        let world = match structure {
            Some(file) => file,
            None if self.structure.is_some() => return None,
            None => self
                .world
                .as_ref()
                .filter(|w| w.join("level.dat").is_file())?,
        };
        if !instance.has_client_jar() {
            return None;
        }
        let sel = self.selection.normalized();
        Some(LoadRequest {
            jar: instance.client_jar.clone(),
            packs: self
                .packs
                .get(&instance.game_dir)
                .map(PackChoice::stack_order)
                .unwrap_or_default(),
            mods: self.mods_of(instance),
            max_texture_size: clamp_texture_size_cap(self.max_texture_size),
            world: world.clone(),
            radius: sel.radius,
            far_radius: sel.far_radius,
            center: sel.center,
            min_y: sel.min_y,
            max_y: sel.max_y,
            memory_budget_gb: sel.memory_budget_gb,
            chunks: sel.chunks.map(std::sync::Arc::new),
            look: self.look.normalized(),
            structure: structure.map(|_| StructureOptions { floor: self.floor }),
        })
    }
}

impl ProjectSettings {
    /// The mod jars a load from `instance` uses: its own, or none with Mods off.
    pub fn mods_of(&self, instance: &GameInstance) -> Vec<PathBuf> {
        if self.mods {
            instance.mods.clone()
        } else {
            Vec::new()
        }
    }
}

/// What the user asked for in the panel this frame.
#[derive(Debug, Clone, PartialEq)]
pub enum PanelAction {
    /// Load this selection.
    Load(LoadRequest),
    /// Reload the shown world with other packs (keep the camera).
    Apply(LoadRequest),
    /// Stop the running load.
    Cancel,
}

/// Facts about the chosen world, read from `level.dat`.
#[derive(Debug, Clone)]
struct WorldSummary {
    path: PathBuf,
    name: String,
    version: Option<String>,
    spawn: Option<IVec3>,
    /// Saved before 1.2 (McRegion, M22 task 8): its chunks can't be read.
    mc_region: bool,
}

/// Save folder and centre chunk the saved-chunk counts belong to.
type SavedChunksKey = (PathBuf, (i32, i32));

/// Panel state: saved settings plus the scanned instances and saves.
pub struct ProjectPanel {
    /// Saved choices.
    pub settings: ProjectSettings,
    instances: Vec<GameInstance>,
    saves: Vec<SaveEntry>,
    world_summary: Option<Result<WorldSummary, String>>,
    message: Option<String>,
    packs: PacksCache,
    /// Saved chunks per ring out to the largest far radius, for the memory estimate, keyed
    /// by save folder and centre chunk (region headers are read once per key).
    saved_chunks: Option<(SavedChunksKey, Result<Vec<u64>, String>)>,
    /// Saved chunks of the chunk set (M18 task 2), keyed by save folder and set.
    set_saved: Option<((PathBuf, ChunkSet), Result<u64, String>)>,
    /// Whether the game holds the chosen save open (`session.lock`), and when that was
    /// checked (again every few seconds).
    lock_check: Option<(PathBuf, std::time::Instant, bool)>,
}

impl ProjectPanel {
    /// Creates the panel and scans the default and saved install folders.
    pub fn new(settings: ProjectSettings) -> Self {
        let mut panel = Self {
            settings,
            instances: Vec::new(),
            saves: Vec::new(),
            world_summary: None,
            message: None,
            packs: PacksCache::default(),
            saved_chunks: None,
            set_saved: None,
            lock_check: None,
        };
        panel.rescan();
        panel
    }

    /// Scanned instances.
    pub fn instances(&self) -> &[GameInstance] {
        &self.instances
    }

    /// Rescans install folders, then the chosen instance's saves.
    pub fn rescan(&mut self) {
        let mut all = install::discover();
        for dir in &self.settings.extra_dirs {
            match install::scan_dir(dir) {
                Ok(found) => all.extend(found),
                Err(e) => log::warn!("skipping {}: {e}", dir.display()),
            }
        }
        all.sort_by(|a, b| a.game_dir.cmp(&b.game_dir));
        all.dedup_by(|a, b| a.game_dir == b.game_dir);
        log::info!("found {} Minecraft instances", all.len());
        self.instances = all;
        self.packs.clear();
        self.refresh_saves();
    }

    fn refresh_saves(&mut self) {
        self.saves = self
            .chosen_instance()
            .and_then(|i| i.saves().ok())
            .unwrap_or_default();
        self.refresh_world_summary();
    }

    fn refresh_world_summary(&mut self) {
        self.world_summary = self.settings.world.as_ref().map(|path| {
            World::open(path)
                .map(|w| WorldSummary {
                    path: path.clone(),
                    name: w.info().name.clone(),
                    version: w.info().version_name.clone(),
                    spawn: w.info().spawn,
                    mc_region: w.info().format_version == Some(aktis_world::MC_REGION),
                })
                .map_err(|e| e.to_string())
        });
    }

    /// Saved chunks per ring 0..=512 around chunk `center` of the chosen world, from region
    /// headers; cached until the world or centre chunk changes.
    fn saved_chunks(&mut self, center: (i32, i32)) -> Option<&Result<Vec<u64>, String>> {
        let path = self.settings.world.clone()?;
        let key = (path, center);
        if self.saved_chunks.as_ref().is_none_or(|(k, _)| *k != key) {
            let counted = World::open(&key.0)
                .and_then(|w| {
                    w.chunk_rings(aktis_world::Dimension::Overworld, key.1, MAX_FAR_RADIUS)
                })
                .map_err(|e| e.to_string());
            self.saved_chunks = Some((key, counted));
        }
        self.saved_chunks.as_ref().map(|(_, c)| c)
    }

    /// How many chunks of `set` the chosen world has saved; cached until the world or the
    /// set changes.
    fn set_saved(&mut self, set: &ChunkSet) -> Option<Result<u64, String>> {
        let path = self.settings.world.clone()?;
        if self
            .set_saved
            .as_ref()
            .is_none_or(|((p, s), _)| *p != path || s != set)
        {
            let counted = World::open(&path)
                .and_then(|w| w.saved_chunks(aktis_world::Dimension::Overworld, set))
                .map_err(|e| e.to_string());
            self.set_saved = Some(((path, set.clone()), counted));
        }
        self.set_saved.as_ref().map(|(_, c)| c.clone())
    }

    /// Whether `dir` is one of the scanned instances' game folders.
    pub fn has_instance(&self, dir: &Path) -> bool {
        self.instances.iter().any(|i| i.game_dir == dir)
    }

    /// Game folder of an instance whose client jar is `jar`, preferring the chosen one.
    pub fn instance_for_jar(&self, jar: &Path) -> Option<PathBuf> {
        if let Some(i) = self.chosen_instance().filter(|i| i.client_jar == jar) {
            return Some(i.game_dir.clone());
        }
        self.instances
            .iter()
            .find(|i| i.client_jar == jar)
            .map(|i| i.game_dir.clone())
    }

    /// Client jar of the chosen instance, if it has one.
    pub fn chosen_jar(&self) -> Option<PathBuf> {
        self.chosen_instance()
            .filter(|i| i.has_client_jar())
            .map(|i| i.client_jar.clone())
    }

    /// Takes a project file's choices: instance, world, selection, texture cap, look,
    /// watching and the instance's enabled packs (highest priority first). Packs outside the
    /// instance's `resourcepacks/` are added to its list so they stay available when
    /// disabled.
    #[allow(clippy::too_many_arguments)]
    pub fn set_choices(
        &mut self,
        instance: Option<PathBuf>,
        world: Option<PathBuf>,
        selection: SelectionSettings,
        max_texture_size: u32,
        look: WorldLook,
        watch: bool,
        packs: Vec<PathBuf>,
    ) {
        if let Some(dir) = &instance {
            let folder = dir.join("resourcepacks");
            let choice = self.settings.packs.entry(dir.clone()).or_default();
            for pack in &packs {
                if !pack.starts_with(&folder) && !choice.added.contains(pack) {
                    choice.added.push(pack.clone());
                }
            }
            choice.enabled = packs;
        }
        self.settings.instance = instance;
        self.settings.world = world;
        self.settings.selection = selection.normalized();
        self.settings.max_texture_size = max_texture_size;
        self.settings.look = look.normalized();
        self.settings.watch = watch;
        self.packs.clear();
        self.refresh_saves();
    }

    fn chosen_instance(&self) -> Option<&GameInstance> {
        let dir = self.settings.instance.as_ref()?;
        self.instances.iter().find(|i| &i.game_dir == dir)
    }

    /// The message from the last "Add folder…" (no instances found, or why it failed).
    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    /// Forgets an install folder added by hand and rescans.
    pub fn remove_folder(&mut self, dir: &Path) {
        self.settings.extra_dirs.retain(|d| d != dir);
        self.rescan();
    }

    /// Forgets a resource pack added from outside an instance's `resourcepacks/` (it's
    /// disabled too).
    pub fn forget_pack(&mut self, game: &Path, pack: &Path) {
        if let Some(choice) = self.settings.packs.get_mut(game) {
            choice.added.retain(|p| p != pack);
            choice.enabled.retain(|p| p != pack);
        }
        self.packs.clear();
    }

    /// Adds an install folder (a launcher's data folder, its instances folder or one instance)
    /// and rescans; a folder without instances leaves a [`Self::message`].
    pub fn add_folder(&mut self, dir: PathBuf) {
        match install::scan_dir(&dir) {
            Ok(found) if !found.is_empty() => {
                self.message = None;
                if self.settings.instance.is_none() {
                    self.settings.instance = Some(found[0].game_dir.clone());
                }
                if !self.settings.extra_dirs.contains(&dir) {
                    self.settings.extra_dirs.push(dir);
                }
                self.rescan();
            }
            Ok(_) => self.message = Some(fill(tr().no_instances_in, &[("dir", &dir.display())])),
            Err(e) => self.message = Some(e.to_string()),
        }
    }

    /// Whether the game holds the save at `path` open, checked at most every 5 s.
    fn session_locked(&mut self, path: &Path) -> bool {
        let now = std::time::Instant::now();
        match &self.lock_check {
            Some((p, at, locked))
                if p == path && now.duration_since(*at) < std::time::Duration::from_secs(5) =>
            {
                *locked
            }
            _ => {
                let locked = aktis_world::session_locked(path);
                self.lock_check = Some((path.to_path_buf(), now, locked));
                locked
            }
        }
    }

    /// Draws the panel. `loading` is true while a load runs; `camera` is the current camera
    /// position (for "Use camera position"); `shown` is the world on screen
    /// (Apply reloads it with the chosen packs when it is this instance's jar and world).
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        loading: bool,
        camera: glam::Vec3,
        shown: Option<Shown<'_>>,
        engines: &[EngineChoice],
    ) -> Option<PanelAction> {
        let mut action = None;

        theme::section(ui, tr().world);
        let current = self
            .chosen_instance()
            .map_or_else(|| tr().choose.to_owned(), instance_label);
        let mut picked = None;
        theme::row(ui, tr().instance, |ui| {
            egui::ComboBox::from_id_salt("instance")
                .selected_text(current)
                .width(ui.available_width())
                .truncate()
                .show_ui(ui, |ui| {
                    for inst in &self.instances {
                        let selected = Some(&inst.game_dir) == self.settings.instance.as_ref();
                        let resp = ui.add_enabled(
                            inst.has_client_jar(),
                            egui::Button::selectable(selected, instance_label(inst)),
                        );
                        let resp = resp.on_disabled_hover_text(tr().no_client_jar);
                        if resp.clicked() {
                            picked = Some(inst.game_dir.clone());
                        }
                    }
                    if self.instances.is_empty() {
                        ui.weak(tr().none_found);
                    }
                });
        });
        if let Some(dir) = picked
            && self.settings.instance.as_ref() != Some(&dir)
        {
            self.settings.instance = Some(dir);
            self.settings.world = None;
            self.refresh_saves();
        }
        theme::row(ui, "", |ui| {
            if ui
                .small_button(tr().add_folder)
                .on_hover_text(tr().a_launcher_folder_or_one_instance)
                .clicked()
                && let Some(dir) = rfd::FileDialog::new()
                    .set_title(tr().choose_a_minecraft_or_prism_launcher)
                    .pick_folder()
            {
                self.add_folder(dir);
            }
            if ui.small_button(tr().rescan).clicked() {
                self.rescan();
            }
        });
        if let Some(m) = &self.message {
            theme::warn(ui, m);
        }

        let current = self
            .settings
            .world
            .as_deref()
            .map_or_else(|| tr().choose.to_owned(), folder_name);
        let mut picked = None;
        let enabled = self.chosen_instance().is_some();
        theme::row(ui, tr().save, |ui| {
            ui.add_enabled_ui(enabled, |ui| {
                egui::ComboBox::from_id_salt("world")
                    .selected_text(current)
                    .width(ui.available_width())
                    .truncate()
                    .show_ui(ui, |ui| {
                        for save in &self.saves {
                            let selected = Some(&save.path) == self.settings.world.as_ref();
                            if ui.selectable_label(selected, &save.name).clicked() {
                                picked = Some(save.path.clone());
                            }
                        }
                        if self.saves.is_empty() {
                            ui.weak(tr().no_saves);
                        }
                    });
            });
        });
        if let Some(path) = picked
            && (self.settings.world.as_ref() != Some(&path) || self.settings.structure.is_some())
        {
            self.settings.world = Some(path);
            self.settings.structure = None;
            self.settings.selection.center = None;
            self.refresh_world_summary();
        }
        // A structure file (M18 task 4) is the world in place of the save.
        if let Some(file) = self.settings.structure.clone() {
            let mut clear = false;
            theme::row(ui, tr().structure, |ui| {
                ui.label(file_label(&file))
                    .on_hover_text(file.display().to_string());
                clear = ui.small_button(tr().clear).clicked();
            });
            let info = shown
                .filter(|s| s.request.world == file)
                .and_then(|s| s.structure);
            if let Some(info) = info {
                theme::row(ui, "", |ui| {
                    ui.weak(format!(
                        "{} · {} × {} × {}",
                        info.format.label(),
                        info.size.x,
                        info.size.y,
                        info.size.z
                    ))
                });
            } else if !file.is_file() {
                theme::warn(ui, tr().file_not_found);
            }
            if clear {
                self.settings.structure = None;
            }
        }
        let summary_path = match &self.world_summary {
            Some(Ok(w)) if Some(&w.path) == self.settings.world.as_ref() => Some(w.path.clone()),
            _ => None,
        };
        let open_in_game = summary_path.is_some_and(|p| self.session_locked(&p));
        let mc_region = matches!(
            &self.world_summary,
            Some(Ok(w)) if w.mc_region && Some(&w.path) == self.settings.world.as_ref()
        );
        let spawn = match &self.world_summary {
            Some(Ok(w)) if Some(&w.path) == self.settings.world.as_ref() => {
                theme::row(ui, "", |ui| {
                    ui.weak(format!(
                        "{} · {}",
                        w.name,
                        w.version.as_deref().unwrap_or("?")
                    ))
                });
                w.spawn
            }
            Some(Err(e)) => {
                theme::error(ui, e);
                None
            }
            _ => None,
        };

        if open_in_game {
            theme::warn(ui, tr().open_in_minecraft);
        }
        if mc_region {
            theme::warn(ui, tr().made_before_1_2_not_supported);
        }
        if let Some(instance) = self.chosen_instance().cloned() {
            theme::rule(ui);
            let this_world = shown.filter(|s| {
                s.request.jar == instance.client_jar
                    && Some(&s.request.world)
                        == self
                            .settings
                            .structure
                            .as_ref()
                            .or(self.settings.world.as_ref())
            });
            let mut chosen = None;
            egui::CollapsingHeader::new(egui::RichText::new(tr().resource_packs).color(theme::DIM))
                .id_salt("resource_packs")
                .default_open(true)
                .show(ui, |ui| {
                    let choice = self
                        .settings
                        .packs
                        .entry(instance.game_dir.clone())
                        .or_default();
                    packs::ui(ui, &instance, choice, &mut self.packs);
                    let packs = choice.stack_order();
                    let size = texture_size_ui(
                        ui,
                        &mut self.settings.max_texture_size,
                        shown.map(|s| s.texture_layers),
                    );
                    chosen = Some((packs, size));
                });
            if !instance.mods.is_empty() {
                theme::row(ui, tr().mods, |ui| {
                    ui.checkbox(&mut self.settings.mods, "")
                        .on_hover_text(fill(tr().mod_jars, &[("mods", &instance.mods.len())]))
                });
            }
            look_ui(ui, &mut self.settings.look);
            theme::row(ui, tr().live_reload_2, |ui| {
                ui.checkbox(&mut self.settings.watch, "")
                    .on_hover_text(tr().reads_chunks_again_when_the_game)
            });
            if let Some(s) = this_world {
                let (packs, max_texture_size) = chosen.unwrap_or_else(|| {
                    (
                        self.settings
                            .packs
                            .get(&instance.game_dir)
                            .map(PackChoice::stack_order)
                            .unwrap_or_default(),
                        clamp_texture_size_cap(self.settings.max_texture_size),
                    )
                });
                let wanted = LoadRequest {
                    packs,
                    mods: self.settings.mods_of(&instance),
                    max_texture_size,
                    look: self.settings.look.normalized(),
                    ..s.request.clone()
                };
                let pending = &wanted != s.request;
                theme::row(ui, "", |ui| {
                    if ui
                        .add_enabled(pending && !loading, egui::Button::new(tr().apply))
                        .clicked()
                    {
                        action = Some(PanelAction::Apply(wanted));
                    }
                });
            }
        }
        theme::rule(ui);
        theme::section(ui, tr().area);
        if self.settings.structure.is_some() {
            theme::row(ui, tr().floor, |ui| {
                ui.checkbox(&mut self.settings.floor, "")
                    .on_hover_text(tr().grass_under_the_structure)
            });
            budget_ui(ui, &mut self.settings.selection.memory_budget_gb);
        } else {
            let sel = &mut self.settings.selection;
            if let Some(set) = &sel.chunks {
                // A chunk set from the map (M18 task 2) replaces Centre and Radius.
                let n = set.len();
                let mut clear = false;
                theme::row(ui, tr().chunks, |ui| {
                    ui.label(format!("{n}"));
                    clear = ui.small_button(tr().clear).clicked();
                });
                if clear {
                    sel.chunks = None;
                }
            }
            let has_set = sel.chunks.is_some();
            ui.add_enabled_ui(!has_set, |ui| {
                let mut custom = sel.center.is_some();
                theme::row(ui, tr().centre, |ui| {
                    if theme::segmented(
                        ui,
                        &mut custom,
                        &[(false, tr().spawn), (true, tr().custom)],
                    ) {
                        sel.center = if custom {
                            let s = spawn.unwrap_or_default();
                            Some((s.x, s.z))
                        } else {
                            None
                        };
                    }
                });
                match &mut sel.center {
                    Some((x, z)) => {
                        theme::row(ui, "X  Z", |ui| {
                            ui.add(egui::DragValue::new(x).speed(4));
                            ui.add(egui::DragValue::new(z).speed(4));
                        });
                        theme::row(ui, "", |ui| {
                            if ui.small_button(tr().from_camera).clicked() {
                                sel.center =
                                    Some((camera.x.floor() as i32, camera.z.floor() as i32));
                            }
                        });
                    }
                    None => {
                        if let Some(s) = spawn {
                            theme::row(ui, "", |ui| ui.weak(format!("{}, {}", s.x, s.z)));
                        }
                    }
                }
                theme::row(ui, tr().radius, |ui| {
                    ui.add(
                        egui::DragValue::new(&mut sel.radius)
                            .range(0..=MAX_RADIUS)
                            .suffix(tr().sp_chunks),
                    )
                    .on_hover_text(tr().full_detail)
                });
            });
            theme::row(ui, tr().far, |ui| {
                ui.add(
                    egui::DragValue::new(&mut sel.far_radius)
                        .range(0..=MAX_FAR_RADIUS)
                        .suffix(tr().sp_chunks),
                )
                .on_hover_text("Coarse terrain beyond the radius. 0 = off")
            });
            theme::row(ui, tr().height, |ui| {
                ui.add(egui::DragValue::new(&mut sel.min_y).range(WORLD_MIN_Y..=WORLD_MAX_Y));
                ui.weak("to");
                ui.add(egui::DragValue::new(&mut sel.max_y).range(WORLD_MIN_Y..=WORLD_MAX_Y));
            });
            budget_ui(ui, &mut sel.memory_budget_gb);
            let sel = sel.normalized();
            let center = sel.center_chunk(spawn.map_or((0, 0), |s| (s.x, s.z)));
            let budget = Budget::new(sel.memory_budget_gb, engines.iter().copied());
            let set_saved = sel.chunks.as_ref().and_then(|set| self.set_saved(set));
            match (self.saved_chunks(center), set_saved) {
                (Some(Ok(rings)), Some(Ok(saved))) => {
                    let set = sel.chunks.as_ref().expect("counted");
                    set_estimate_ui(ui, set, saved, center, sel.far_radius, rings, budget);
                }
                (_, Some(Err(e))) => {
                    ui.weak(fill(tr().chunks_4, &[("chunk_count", &sel.chunk_count())]));
                    theme::warn(ui, fill(tr().can_t_count_chunks, &[("e", &e)]));
                }
                (Some(Ok(rings)), None) => estimate_ui(ui, &sel, rings, budget),
                (Some(Err(e)), _) => {
                    ui.weak(fill(tr().chunks_4, &[("chunk_count", &sel.chunk_count())]));
                    theme::warn(ui, fill(tr().can_t_count_chunks, &[("e", &e)]));
                }
                _ => {
                    ui.weak(fill(tr().chunks_4, &[("chunk_count", &sel.chunk_count())]));
                }
            }
        }
        ui.add_space(6.0);
        if loading {
            if ui.button(tr().cancel).clicked() {
                action = Some(PanelAction::Cancel);
            }
        } else {
            let request = self.settings.request(&self.instances);
            let width = ui.available_width();
            if ui
                .add_enabled(
                    request.is_some(),
                    theme::primary(tr().load).min_size(egui::vec2(width, 26.0)),
                )
                .on_disabled_hover_text(tr().choose_an_instance_and_a_save_2)
                .clicked()
            {
                action = request.map(PanelAction::Load);
            }
        }
        action
    }
}

/// A file's name for a label.
fn file_label(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// Memory budget: Auto (half of the RAM) or a number of GB.
fn budget_ui(ui: &mut egui::Ui, gb: &mut u32) {
    theme::row(ui, tr().memory, |ui| {
        let mut custom = *gb > 0;
        let auto = fill(
            tr().auto_2,
            &[(
                "total_ram",
                &(budget::gb_label(budget::budget_bytes(0, budget::total_ram()))),
            )],
        );
        if theme::segmented(ui, &mut custom, &[(false, &auto), (true, tr().custom)]) {
            *gb = if custom {
                // Start from the Auto value, rounded down.
                (budget::budget_bytes(0, budget::total_ram()) / 1_000_000_000).max(1) as u32
            } else {
                0
            };
        }
    })
    .response
    .on_hover_text(tr().larger_loads_shrink_the_radius_to);
    if *gb > 0 {
        theme::row(ui, "", |ui| {
            ui.add(
                egui::DragValue::new(gb)
                    .range(1..=budget::MAX_BUDGET_GB)
                    .suffix(tr().sp_gb),
            )
        });
    }
}

/// Chunk counts and the memory estimate for `sel`, and the radius a load would use.
fn estimate_ui(ui: &mut egui::Ui, sel: &SelectionSettings, rings: &[u64], budget: Budget) {
    let saved = budget::detail_chunks(rings, sel.radius);
    let far = budget.far(rings, sel.radius, sel.far_radius);
    let far_text = if far > 0 {
        fill(tr().sp_far_terrain, &[("memory", &(budget::gb_label(far)))])
    } else {
        String::new()
    };
    theme::row(ui, "", |ui| {
        ui.weak(fill(
            tr().chunks_about_2,
            &[
                ("chunk_count", &sel.chunk_count()),
                (
                    "total",
                    &(budget::gb_label(budget.total(rings, sel.radius, sel.far_radius))),
                ),
            ],
        ))
        .on_hover_text(fill(
            tr().saved_chunks_peak_of_budget,
            &[
                ("saved", &saved),
                ("far_text", &far_text),
                ("budget", &(budget::gb_label(budget.bytes))),
            ],
        ))
    });
    let fits = budget.fit(rings, sel.radius, sel.far_radius);
    if fits < sel.radius {
        let chunks = budget::detail_chunks(rings, fits);
        theme::warn(
            ui,
            fill(
                tr().over_budget_loads_radius_chunks_about,
                &[
                    ("fits", &fits),
                    ("chunks", &chunks),
                    (
                        "total",
                        &(budget::gb_label(budget.total(rings, fits, sel.far_radius))),
                    ),
                ],
            ),
        );
    }
}

/// Chunk count and memory estimate of a chunk set (`saved` of its chunks saved, `rings`
/// around its centre chunk `center`); a set is never shrunk, so over the budget only warns.
fn set_estimate_ui(
    ui: &mut egui::Ui,
    set: &ChunkSet,
    saved: u64,
    center: (i32, i32),
    far_radius: i32,
    rings: &[u64],
    budget: Budget,
) {
    let far = budget.far_around(rings, set, center, far_radius);
    let total = budget.estimate(saved) + far;
    theme::row(ui, "", |ui| {
        ui.weak(fill(
            tr().chunks_about,
            &[
                ("chunks", &set.len()),
                ("memory", &(budget::gb_label(total))),
            ],
        ))
        .on_hover_text(fill(
            tr().saved_chunks_peak_far_terrain_of,
            &[
                ("saved", &saved),
                ("far", &(budget::gb_label(far))),
                ("budget", &(budget::gb_label(budget.bytes))),
            ],
        ))
    });
    if total > budget.bytes {
        theme::warn(
            ui,
            fill(
                tr().over_the_budget,
                &[("budget", &(budget::gb_label(budget.bytes)))],
            ),
        );
    }
}

/// Texture size picker with a GPU memory estimate (`layers` from the world on screen).
/// Returns the clamped size.
fn texture_size_ui(ui: &mut egui::Ui, size: &mut u32, layers: Option<u32>) -> u32 {
    *size = clamp_texture_size_cap(*size);
    theme::row(ui, tr().textures, |ui| {
        egui::ComboBox::from_id_salt("max_texture_size")
            .selected_text(fill(tr().px_2, &[("size", &size)]))
            .show_ui(ui, |ui| {
                let mut s = MIN_TEXTURE_SIZE_CAP;
                while s <= MAX_TEXTURE_SIZE_CAP {
                    ui.selectable_value(size, s, fill(tr().px_n, &[("size", &s)]));
                    s *= 2;
                }
            });
    })
    .response
    .on_hover_text(tr().larger_textures_are_scaled_down_to);
    if let Some(layers) = layers {
        let mib = texture_array_bytes(layers, *size) as f64 / f64::from(1 << 20);
        theme::row(ui, "", |ui| {
            ui.weak(fill(tr().mib_per_map, &[("mib", &format!("{:.0}", mib))]))
                .on_hover_text(fill(tr().layers, &[("layers", &layers)]))
        });
    }
    if *size > LARGE_TEXTURE_SIZE {
        theme::warn(ui, tr().uses_a_lot_of_gpu_memory);
    }
    *size
}

/// The World section's look controls: biome blend radius, unknown blocks, entities and
/// Hide caves.
fn look_ui(ui: &mut egui::Ui, look: &mut WorldLook) {
    theme::row(ui, tr().biome_blend, |ui| {
        ui.add(
            egui::DragValue::new(&mut look.biome_blend)
                .range(0..=aktis_render::mesh::BiomeTinting::MAX_RADIUS)
                .suffix(tr().sp_blocks),
        )
    });
    theme::row(ui, tr().unknown, |ui| {
        theme::segmented(
            ui,
            &mut look.unknown_blocks,
            &[
                (UnknownBlocksChoice::Mark, tr().mark),
                (UnknownBlocksChoice::Hide, tr().hide),
            ],
        )
    })
    .response
    .on_hover_text(tr().blocks_without_a_model);
    theme::row(ui, tr().mobs, |ui| ui.checkbox(&mut look.mobs, ""));
    theme::row(ui, tr().armor_stands, |ui| {
        ui.checkbox(&mut look.armor_stands, "")
    });
    theme::row(ui, tr().players, |ui| ui.checkbox(&mut look.players, ""));
    theme::row(ui, tr().hide_caves, |ui| {
        ui.checkbox(&mut look.hide_caves, "")
    })
    .response
    .on_hover_text(tr().skips_faces_only_sealed_caves_show);
}

/// "26.3 (Minecraft)" or "Fabric · 1.21.4 (Prism)".
pub fn instance_label(i: &GameInstance) -> String {
    let launcher = i.launcher.label();
    if i.name == i.version {
        format!("{} ({launcher})", i.name)
    } else {
        format!("{} · {} ({launcher})", i.name, i.version)
    }
}

fn folder_name(p: &Path) -> String {
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use aktis_assets::install::LauncherKind;

    #[test]
    fn set_choices_takes_a_project_and_keeps_outside_packs_available() {
        let mut panel = ProjectPanel {
            settings: ProjectSettings::default(),
            instances: Vec::new(),
            saves: Vec::new(),
            world_summary: None,
            message: None,
            packs: PacksCache::default(),
            saved_chunks: None,
            set_saved: None,
            lock_check: None,
        };
        let game = PathBuf::from("/games/26.3/minecraft");
        let inside = game.join("resourcepacks/pbr.zip");
        let outside = PathBuf::from("/elsewhere/extra");
        panel.set_choices(
            Some(game.clone()),
            Some(game.join("saves/Test")),
            SelectionSettings {
                center: Some((5, -7)),
                radius: 500,
                far_radius: 9999,
                min_y: 100,
                max_y: 0,
                memory_budget_gb: 99_999,
                chunks: None,
            },
            64,
            WorldLook {
                biome_blend: 30,
                unknown_blocks: UnknownBlocksChoice::Hide,
                ..WorldLook::default()
            },
            true,
            vec![outside.clone(), inside.clone()],
        );
        let s = &panel.settings;
        assert_eq!(s.instance.as_ref(), Some(&game));
        assert_eq!(s.world, Some(game.join("saves/Test")));
        assert_eq!(
            s.selection,
            SelectionSettings {
                center: Some((5, -7)),
                radius: MAX_RADIUS,
                far_radius: MAX_FAR_RADIUS,
                min_y: 0,
                max_y: 100,
                memory_budget_gb: MAX_BUDGET_GB,
                chunks: None,
            },
            "normalised"
        );
        assert_eq!(s.max_texture_size, 64);
        assert_eq!(s.look.biome_blend, 7, "clamped");
        assert_eq!(s.look.unknown_blocks, UnknownBlocksChoice::Hide);
        assert!(s.watch);
        let choice = &s.packs[&game];
        assert_eq!(choice.enabled, [outside.clone(), inside]);
        assert_eq!(
            choice.added,
            [outside],
            "only the pack outside resourcepacks/"
        );
        // Opening it again doesn't add it twice.
        panel.set_choices(
            Some(game.clone()),
            None,
            SelectionSettings::default(),
            128,
            WorldLook::default(),
            false,
            vec![],
        );
        assert_eq!(panel.settings.packs[&game].added.len(), 1);
        assert!(panel.settings.packs[&game].enabled.is_empty());
    }

    #[test]
    fn selection_normalizes() {
        let s = SelectionSettings {
            center: Some((1, 2)),
            radius: 1000,
            far_radius: -3,
            min_y: 400,
            max_y: -100,
            memory_budget_gb: 16,
            chunks: None,
        }
        .normalized();
        assert_eq!(s.memory_budget_gb, 16);
        assert_eq!(s.far_radius, 0);
        assert_eq!(s.radius, MAX_RADIUS);
        assert_eq!((s.min_y, s.max_y), (WORLD_MIN_Y, WORLD_MAX_Y));
        assert_eq!(SelectionSettings::default().chunk_count(), 17 * 17);
        // A chunk set counts its chunks and centres on its box; an empty one is no set.
        let set = SelectionSettings {
            chunks: Some(ChunkSet::from_runs([[2, -4, 0], [5, 0, 0]])),
            ..SelectionSettings::default()
        };
        assert_eq!(set.chunk_count(), 6);
        assert_eq!(set.center_chunk((0, 0)), (-2, 3));
        assert_eq!(
            SelectionSettings::default().center_chunk((-17, 40)),
            (-2, 2)
        );
        let empty = SelectionSettings {
            chunks: Some(ChunkSet::new()),
            ..SelectionSettings::default()
        };
        assert_eq!(empty.normalized().chunks, None);
    }

    #[test]
    fn old_saved_settings_get_the_default_texture_size() {
        let s: ProjectSettings = serde_json::from_str(r#"{"reopen": true}"#).unwrap();
        assert_eq!(s.max_texture_size, DEFAULT_MAX_TEXTURE_SIZE);
        assert!(s.reopen);
    }

    #[test]
    fn request_needs_instance_jar_and_world() {
        let tmp = std::env::temp_dir().join(format!("aktis-project-{}", std::process::id()));
        let game = tmp.join("game");
        let save = game.join("saves/Test");
        std::fs::create_dir_all(&save).unwrap();
        let jar = tmp.join("client.jar");
        let instance = GameInstance {
            name: "26.3".into(),
            launcher: LauncherKind::Vanilla,
            version: "26.3".into(),
            game_dir: game.clone(),
            client_jar: jar.clone(),
            mods: Vec::new(),
        };
        let mut s = ProjectSettings {
            instance: Some(game.clone()),
            world: Some(save.clone()),
            ..ProjectSettings::default()
        };
        let instances = [instance];
        // No jar and no level.dat yet.
        assert_eq!(s.request(&instances), None);
        std::fs::write(&jar, b"").unwrap();
        assert_eq!(s.request(&instances), None);
        std::fs::write(save.join("level.dat"), b"").unwrap();
        s.selection.min_y = 100;
        s.selection.max_y = 0;
        let r = s.request(&instances).unwrap();
        assert_eq!((r.jar, r.world), (jar, save));
        assert_eq!((r.min_y, r.max_y, r.radius), (0, 100, DEFAULT_RADIUS));
        assert!(r.packs.is_empty());
        // Packs come from this instance's choice, lowest priority first.
        let mut choice = PackChoice::default();
        choice.enable(Path::new("/p/low.zip"));
        choice.enable(Path::new("/p/high"));
        s.packs.insert(game.clone(), choice);
        s.packs.insert(tmp.join("other"), PackChoice::default());
        assert_eq!(
            s.request(&instances).unwrap().packs,
            [PathBuf::from("/p/low.zip"), PathBuf::from("/p/high")]
        );
        // Texture size: default 128, clamped to a power of two in range.
        assert_eq!(s.request(&instances).unwrap().max_texture_size, 128);
        s.max_texture_size = 300;
        assert_eq!(s.request(&instances).unwrap().max_texture_size, 256);
        s.max_texture_size = 0;
        assert_eq!(s.request(&instances).unwrap().max_texture_size, 16);
        // Unknown instance.
        s.instance = Some(tmp.join("elsewhere"));
        assert_eq!(s.request(&instances), None);
        std::fs::remove_dir_all(&tmp).unwrap();
    }
}
