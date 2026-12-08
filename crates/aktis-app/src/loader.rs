//! Background world loading: read the selection, build block assets and mesh it on a worker
//! thread so the UI stays responsive. The GPU upload happens on the UI thread afterwards.
//!
//! A load can reuse the block grid of the world on screen ([`Reuse`]): then reading chunks is
//! skipped and only assets, meshes and the quad grid are rebuilt (Apply in the Resource Packs
//! section).
//!
//! Only the geometry the engines in use need is built ([`Residency`], ADR 0020): the mesh for
//! the preview and the path tracer, the quad grid for the path tracer. The shader-pack engine
//! meshes on its own build thread. When another engine is chosen later, [`MeshTask`] builds
//! its geometry from the kept blocks without reading the save again.
//!
//! With a [`Budget`] (M8 task 3, ADR 0020) the load first counts the save's chunks from region
//! headers and lowers the radius to the largest whose estimated peak fits ([`fit`]).
//! With a far radius (M8 task 6) it then reads the far terrain beyond the detail radius
//! into the grid's block-state table and, for the preview, meshes it ([`build_far_mesh`]);
//! for the path tracer it packs it ([`build_far_field`], M8 task 7).
//!
//! A request with [`LoadRequest::structure`] (M18 task 4, ADR 0040) reads a structure file
//! instead of a save ([`read_structure`]): no far terrain, no shrinking to the budget.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant;

use aktis_assets::{AssetStack, BiomeColors, BlockTags};
use aktis_pt::accel::QuadGrid;
use aktis_pt::far::FarField;
use aktis_render::lod::{FarMesh, LodPalette, mesh_far};
use aktis_render::mesh::{
    BiomeTinting, CaveMask, CaveSides, MeshAssets, WorldMesh, mesh_block_entities, mesh_entities,
    mesh_world,
};
use aktis_sp::sky::CelestialTextures;
use aktis_world::lod::{FarArea, FarTerrain};
use aktis_world::structure::{StructureInfo, StructureOptions, load_structure};
use aktis_world::{BlockGrid, ChunkSet, Dimension, Entity, Selection, World};
use anyhow::Context;
use glam::IVec3;

use crate::budget::{self, Budget, Fitted};

/// What props need loaded with the world's assets: skin files (M17 task 4; the prop's
/// `skin` key and the file in the project folder) and the items they hold or wear on the
/// head (M20 task 6; armour is always loaded). Sorted, without repeats.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PropAssets {
    /// (the prop's `skin` key, the file in the project folder).
    pub skins: Vec<(String, PathBuf)>,
    /// Item ids.
    pub items: Vec<String>,
}

impl PropAssets {
    /// Whether everything `wanted` names is here (extra skins and items may stay).
    pub fn covers(&self, wanted: &PropAssets) -> bool {
        wanted.skins.iter().all(|s| self.skins.contains(s))
            && wanted.items.iter().all(|i| self.items.contains(i))
    }
}

/// What `props` need: skin files in the project folder `root` (none without a folder) and
/// the non-armour items they hold or wear on the head.
pub fn prop_assets(root: Option<&Path>, props: &[aktis_scene::Prop]) -> PropAssets {
    use aktis_scene::{EquipmentSlot, PropKind};
    let mut skins: Vec<(String, PathBuf)> = match root {
        Some(root) => props
            .iter()
            .filter(|p| p.kind == PropKind::Player && !p.skin.is_empty())
            .map(|p| (p.skin.clone(), root.join(&p.skin)))
            .collect(),
        None => Vec::new(),
    };
    skins.sort();
    skins.dedup();
    let mut items: Vec<String> = props
        .iter()
        .filter(|p| !p.kind.is_mob())
        .flat_map(|p| {
            [
                EquipmentSlot::Head,
                EquipmentSlot::Mainhand,
                EquipmentSlot::Offhand,
            ]
            .map(|s| aktis_render::mesh::prop_item(p.equipment.item(s), None))
        })
        .flatten()
        .map(|i| i.id)
        .filter(|id| aktis_assets::armor_asset(id, None).is_none())
        .collect();
    items.sort();
    items.dedup();
    PropAssets { skins, items }
}

/// Every item id in `stack` (M20 task 6, the props' item pickers): `assets/<ns>/items/`
/// (1.21.4+), else `assets/<ns>/models/item/`, sorted.
pub fn item_ids(stack: &AssetStack) -> Vec<String> {
    let namespaces = stack.namespaces().unwrap_or_default();
    let list = |dir: &str| -> Vec<String> {
        namespaces
            .iter()
            .flat_map(|ns| {
                let prefix = format!("assets/{ns}/{dir}/");
                stack
                    .list(&prefix)
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|p| {
                        let name = p.strip_prefix(&prefix)?.strip_suffix(".json")?;
                        (!name.contains('/')).then(|| format!("{ns}:{name}"))
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    let mut ids = list("items");
    if ids.is_empty() {
        ids = list("models/item");
    }
    ids.sort();
    ids.dedup();
    ids
}

/// What to load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadRequest {
    /// Client jar with the vanilla assets.
    pub jar: PathBuf,
    /// Resource packs (zip or folder) stacked on the jar, lowest priority first.
    pub packs: Vec<PathBuf>,
    /// The instance's mod jars (M18 task 6), between the jar and the packs, lowest priority
    /// first; empty with the Mods switch off. A change reuses the blocks (Apply).
    pub mods: Vec<PathBuf>,
    /// Largest texture layer size in pixels.
    pub max_texture_size: u32,
    /// Save folder, or the structure file when [`Self::structure`] is set.
    pub world: PathBuf,
    /// Chunk radius around the centre (the detail radius).
    pub radius: i32,
    /// Far-terrain radius in chunks (0 = none), beyond the detail radius (M8 task 6).
    pub far_radius: i32,
    /// Selection centre (block x, z); `None` = world spawn.
    pub center: Option<(i32, i32)>,
    /// Lowest block row to load.
    pub min_y: i32,
    /// Highest block row to load.
    pub max_y: i32,
    /// Memory budget in GB, 0 = Auto (ADR 0020): the radius shrinks to fit it.
    pub memory_budget_gb: u32,
    /// A free-shape selection (M18 task 2): these chunks instead of `center` and `radius`;
    /// far terrain is a square around their bounding box's centre. Never empty.
    pub chunks: Option<Arc<ChunkSet>>,
    /// Biome blend and unknown blocks (M10); a change reuses the blocks (Apply).
    pub look: crate::world_look::WorldLook,
    /// `world` is a structure file, built with these options (M18 task 4); the selection
    /// fields are then unused.
    pub structure: Option<StructureOptions>,
}

impl LoadRequest {
    /// Whether `other` reads the same blocks (world, selection and budget), so its block
    /// grid can be reused; jar and packs may differ.
    pub fn same_blocks(&self, other: &Self) -> bool {
        (
            &self.world,
            self.radius,
            self.far_radius,
            self.center,
            self.min_y,
            self.max_y,
            self.memory_budget_gb,
            &self.chunks,
            self.structure,
        ) == (
            &other.world,
            other.radius,
            other.far_radius,
            other.center,
            other.min_y,
            other.max_y,
            other.memory_budget_gb,
            &other.chunks,
            other.structure,
        )
    }
}

/// Which engines' world geometry is on the GPU (or wanted there), ADR 0020. The shader-pack
/// engine's geometry is managed by [`crate::shader_pack::ShaderPacks`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Residency {
    /// The preview's vertex buffers (Preview and Path Tracer engines: the path tracer shows
    /// the preview while the camera moves).
    pub preview: bool,
    /// The path tracer's quads and quad grid.
    pub path_tracer: bool,
}

impl Residency {
    /// What `engine` needs.
    pub fn for_engine(engine: crate::project_file::EngineChoice) -> Self {
        use crate::project_file::EngineChoice;
        Self {
            preview: matches!(engine, EngineChoice::Preview | EngineChoice::PathTracer),
            path_tracer: engine == EngineChoice::PathTracer,
        }
    }

    /// Both sets together.
    pub fn union(self, other: Self) -> Self {
        Self {
            preview: self.preview || other.preview,
            path_tracer: self.path_tracer || other.path_tracer,
        }
    }

    /// What `self` wants that `held` doesn't have.
    pub fn missing_from(self, held: Self) -> Self {
        Self {
            preview: self.preview && !held.preview,
            path_tracer: self.path_tracer && !held.path_tracer,
        }
    }

    /// Whether nothing is wanted.
    pub fn is_empty(self) -> bool {
        !self.preview && !self.path_tracer
    }
}

/// What to change on the GPU: `(free, build)` — the geometry held but no longer `wanted`,
/// and the geometry `wanted` but not held. Path-tracer data that failed to upload for this
/// world (`pt_failed`) isn't built again.
pub fn residency_plan(
    wanted: Residency,
    held: Residency,
    pt_failed: bool,
) -> (Residency, Residency) {
    let free = held.missing_from(wanted);
    let have = Residency {
        path_tracer: held.path_tracer || pt_failed,
        ..held
    };
    (free, wanted.missing_from(have))
}

/// The blocks of a loaded world, kept so a later load with other packs can skip reading
/// chunks.
#[derive(Clone)]
pub struct Reuse {
    /// World name from `level.dat`.
    pub name: String,
    /// Centre of the selection.
    pub center: IVec3,
    /// The selection's blocks.
    pub grid: Arc<BlockGrid>,
    /// The selection's drawable entities (paintings, frames, displays, mobs, armor stands
    /// and players), before the look's switches.
    pub entities: Arc<Vec<Entity>>,
    /// Chunk radius actually loaded (the request's, or lower to fit the memory budget).
    pub radius: i32,
    /// What the memory budget did, if the load checked it.
    pub fitted: Option<Fitted>,
    /// Far terrain around the selection, if the request had a far radius (M8 task 6).
    pub far: Option<Arc<FarTerrain>>,
    /// What the structure file held, when the world is one (M18 task 4).
    pub structure: Option<StructureInfo>,
}

/// A loaded, meshed world ready for upload.
pub struct LoadedWorld {
    /// World name from `level.dat`.
    pub name: String,
    /// Centre of the selection (block position; y = spawn height or 64).
    pub center: IVec3,
    /// The selection's blocks (keep them to rebuild with other packs).
    pub grid: Arc<BlockGrid>,
    /// The selection's drawable entities (kept with the blocks), before the look's switches.
    pub entities: Arc<Vec<Entity>>,
    /// The entities the look shows: the ones meshed.
    pub shown_entities: Arc<Vec<Entity>>,
    /// Chunk radius actually loaded (≤ the request's, see `fitted`).
    pub radius: i32,
    /// What the memory budget did, if the load checked it.
    pub fitted: Option<Fitted>,
    /// Far terrain (kept with the blocks).
    pub far: Option<Arc<FarTerrain>>,
    /// The far terrain meshed for the preview, if the preview was asked for.
    pub far_mesh: Option<FarMesh>,
    /// The far terrain packed for the path tracer, if it was asked for (M8 task 7).
    pub far_field: Option<FarField>,
    /// The blocks came from a [`Reuse`] instead of the save.
    pub reused: bool,
    /// What the structure file held, when the world is one (M18 task 4).
    pub structure: Option<StructureInfo>,
    /// The meshed selection (always built; kept by the app with the blocks, ADR 0051).
    pub mesh: Option<WorldMesh>,
    /// The mesh's quads sorted for the path tracer, if it was asked for.
    pub quad_grid: Option<QuadGrid>,
    /// The engine geometry the load was asked to build.
    pub wanted: Residency,
    /// Block assets (owns the texture array to upload).
    pub assets: MeshAssets,
    /// Sun and moon textures for shader packs (from the jar and resource packs).
    pub celestial: CelestialTextures,
    /// The jar, mods and resource packs the world was loaded with: shader packs read
    /// custom textures given as resource locations from it (M19 task 3).
    pub stack: Arc<AssetStack>,
    /// The moon's phase textures for the path tracer (M12 task 10); `None` if not found.
    pub moon: Option<Arc<aktis_assets::MoonPhases>>,
    /// The cloud map for both engines (M12 task 8); `None` if not found.
    pub clouds: Option<Arc<aktis_assets::CloudMap>>,
    /// Block tags of the jar, the mods and the save's datapacks, for material overrides
    /// (M14).
    pub tags: Arc<BlockTags>,
    /// Resource packs actually used (some may have been left out, see `pack_warnings`).
    pub packs_used: usize,
    /// Mod jars actually used (one that couldn't be opened is left out), lowest first.
    pub mods_used: Vec<PathBuf>,
    /// Problems with resource packs, for the user (also logged).
    pub pack_warnings: Vec<String>,
    /// Wall-clock time spent on the worker.
    pub seconds: f32,
}

/// Progress of a running load.
#[derive(Debug, Clone, PartialEq)]
pub enum LoadStage {
    /// Reading chunks: done / total.
    Chunks(usize, usize),
    /// Reading far terrain: done / total far chunks.
    FarTerrain(usize, usize),
    /// Loading models and textures.
    Assets,
    /// Building meshes.
    Meshing,
    /// Sorting quads into the path tracer's grid.
    Grid,
}

enum Message {
    Stage(LoadStage),
    Done(anyhow::Result<Box<LoadedWorld>>),
}

/// Result of polling a [`LoadTask`].
pub enum LoadPoll {
    /// Still running (see [`LoadTask::stage`]).
    Running,
    /// Finished (successfully or not).
    Finished(anyhow::Result<Box<LoadedWorld>>),
}

/// A load running on a worker thread. Dropping it cancels the load: the worker stops at the
/// next stage boundary (a chunk read in progress still finishes) and its result is discarded.
pub struct LoadTask {
    rx: Receiver<Message>,
    stage: LoadStage,
    cancel: Arc<AtomicBool>,
}

impl Drop for LoadTask {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl LoadTask {
    /// Starts loading on a new thread. With `reuse`, its blocks are used instead of reading
    /// the save (the caller checks [`LoadRequest::same_blocks`]). With `budget`, the radius
    /// shrinks to the largest whose estimate fits it (ADR 0020). `wake` is called after every
    /// progress message (use it to request a repaint). `prop_assets` are read into the
    /// texture array (a missing or bad file is logged and the prop gets the default skin).
    /// `seed`: the camera's block, whose cave stays shown with Hide caves (M22 task 3).
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(
        request: LoadRequest,
        prop_assets: PropAssets,
        reuse: Option<Reuse>,
        wanted: Residency,
        budget: Option<Budget>,
        seed: Option<IVec3>,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::clone(&cancel);
        std::thread::Builder::new()
            .name("aktis-loader".into())
            .spawn(move || {
                let send = |m: Message| {
                    // The UI may have dropped the task; nothing to do then.
                    let _ = tx.send(m);
                    wake();
                };
                let result = load(
                    &request,
                    &prop_assets,
                    reuse,
                    wanted,
                    budget,
                    seed,
                    &cancelled,
                    |stage| send(Message::Stage(stage)),
                )
                .map(Box::new);
                match &result {
                    Err(_) if cancelled.load(Ordering::Relaxed) => {
                        log::info!("loading {} cancelled", request.world.display());
                    }
                    Err(e) => log::error!("loading {} failed: {e:#}", request.world.display()),
                    Ok(_) => {}
                }
                send(Message::Done(result));
            })
            .expect("spawn loader thread");
        Self {
            rx,
            stage: LoadStage::Chunks(0, 0),
            cancel,
        }
    }

    /// The latest stage seen by [`Self::poll`].
    pub fn stage(&self) -> &LoadStage {
        &self.stage
    }

    /// Drains progress messages without blocking.
    pub fn poll(&mut self) -> LoadPoll {
        loop {
            match self.rx.try_recv() {
                Ok(Message::Stage(s)) => self.stage = s,
                Ok(Message::Done(r)) => return LoadPoll::Finished(r),
                Err(TryRecvError::Empty) => return LoadPoll::Running,
                Err(TryRecvError::Disconnected) => {
                    return LoadPoll::Finished(Err(anyhow::anyhow!("loader thread stopped")));
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn load(
    req: &LoadRequest,
    prop_assets: &PropAssets,
    reuse: Option<Reuse>,
    wanted: Residency,
    budget: Option<Budget>,
    seed: Option<IVec3>,
    cancel: &AtomicBool,
    mut stage: impl FnMut(LoadStage),
) -> anyhow::Result<LoadedWorld> {
    let check = || {
        if cancel.load(Ordering::Relaxed) {
            anyhow::bail!("cancelled");
        }
        Ok(())
    };
    let start = Instant::now();
    let reused = reuse.is_some();
    let blocks = match reuse {
        Some(r) => {
            log::info!(
                "reusing {} loaded sections of '{}'",
                r.grid.section_count(),
                r.name
            );
            r
        }
        None => read_blocks(req, budget, &mut stage)?,
    };
    let chunks_ms = start.elapsed().as_secs_f64() * 1e3;
    let grid = blocks.grid;
    let entities = blocks.entities;
    // The look's Mobs / Armor stands / Players switches (M17).
    let shown_entities = Arc::new(req.look.shown(&entities));
    let (radius, fitted, far) = (blocks.radius, blocks.fitted, blocks.far);
    let structure = blocks.structure;

    check()?;
    stage(LoadStage::Assets);
    let t = Instant::now();
    let (stack, warnings) = AssetStack::open_with_mods(&req.jar, &req.mods, &req.packs)
        .with_context(|| format!("opening client jar {}", req.jar.display()))?;
    let mods_used: Vec<PathBuf> = stack.mods().map(Path::to_path_buf).collect();
    let packs_used = stack.by_priority().count() - 1 - mods_used.len();
    // Player-head skins (M16 task 4): cached, or downloaded when the user allows it.
    let mut skins = crate::skins::gather(
        &grid,
        &shown_entities,
        crate::skins::downloads(),
        crate::skins::cache_dir().as_deref(),
        &crate::skins::Http::new(),
    );
    // Prop skins (M17 task 4), from the project's skins/ folder.
    for (key, file) in &prop_assets.skins {
        match std::fs::read(file)
            .map_err(anyhow::Error::from)
            .and_then(|png| Ok(aktis_assets::decode_skin(&png)?))
        {
            Ok(img) => skins.insert_prop_skin(key, img),
            Err(e) => log::warn!("prop skin {}: {e:#}", file.display()),
        }
    }
    let mut assets = MeshAssets::build_with_prop_items(
        &stack,
        &grid,
        &shown_entities,
        &skins,
        &prop_assets.items,
        req.max_texture_size,
    );
    assets.set_unknown_blocks(req.look.unknown_blocks.to_mesh());
    // Biome colours from the jar, the mods (M18 task 6) and the save's datapacks (M10).
    let datapacks = BiomeColors::datapacks(&req.world);
    let colors = BiomeColors::load(&stack, &datapacks);
    // Block tags for material overrides (M14), read the same way.
    let tags = Arc::new(BlockTags::load(&stack, &datapacks));
    assets.set_biomes(Some(BiomeTinting::new(
        &colors,
        grid.biome_map().biomes(),
        req.look.biome_blend,
    )));
    // Hide caves (M22 task 3): after the unknown-block choice, which changes what closes a
    // cell. Kept with the assets, so later meshes (shader packs, engine switches) agree.
    if req.look.hide_caves {
        let sides = cave_sides(grid.selection(), far.as_deref().map(FarTerrain::area));
        assets.set_cave_mask(Some(Arc::new(CaveMask::build(&grid, &assets, sides, seed))));
    }
    if !assets.unknown_blocks().is_empty() {
        log::warn!(
            "{} block states have no model: {:?}",
            assets.unknown_blocks().len(),
            assets.unknown_blocks()
        );
    }
    let celestial = CelestialTextures::load(&stack);
    let moon = aktis_assets::MoonPhases::load(&stack).map(Arc::new);
    let clouds = aktis_assets::CloudMap::load(&stack).map(Arc::new);
    let assets_ms = t.elapsed().as_secs_f64() * 1e3;

    let (mesh_ms, mut grid_ms);
    // The mesh is kept whatever the engines (ADR 0051).
    let (mesh, quad_grid) = {
        check()?;
        stage(LoadStage::Meshing);
        let t = Instant::now();
        let mesh = build_mesh(&grid, &shown_entities, &assets);
        mesh_ms = t.elapsed().as_secs_f64() * 1e3;
        grid_ms = 0.0;
        let quad_grid = if wanted.path_tracer {
            check()?;
            stage(LoadStage::Grid);
            let t = Instant::now();
            let q = QuadGrid::build(&mesh);
            grid_ms = t.elapsed().as_secs_f64() * 1e3;
            Some(q)
        } else {
            None
        };
        (Some(mesh), quad_grid)
    };
    let far_mesh = if wanted.preview {
        build_far_mesh(far.as_deref(), &grid, &assets)
    } else {
        None
    };
    let far_field = match (&mesh, wanted.path_tracer) {
        (Some(mesh), true) => build_far_field(far.as_deref(), &grid, &assets, mesh.origin),
        _ => None,
    };
    log::info!(
        "load stages: {} {chunks_ms:.0} ms, assets {assets_ms:.0} ms, meshing {mesh_ms:.0} ms, \
         quad grid {grid_ms:.0} ms",
        if reused { "reuse blocks" } else { "chunks" },
    );
    Ok(LoadedWorld {
        name: blocks.name,
        center: blocks.center,
        grid,
        entities,
        shown_entities,
        radius,
        fitted,
        far,
        far_mesh,
        far_field,
        reused,
        structure,
        mesh,
        quad_grid,
        wanted,
        assets,
        celestial,
        stack: Arc::new(stack),
        moon,
        clouds,
        tags,
        packs_used,
        mods_used,
        pack_warnings: warnings.iter().map(ToString::to_string).collect(),
        seconds: start.elapsed().as_secs_f32(),
    })
}

/// The centre a load should use instead of the spawn (M20 task 4): the keyed camera's block
/// x, z, for a request without a centre, chunk set or structure whose chunks are read (not
/// reused). `None` otherwise.
pub fn keyed_centre(
    request: &LoadRequest,
    reuse: bool,
    keyed: Option<glam::Vec3>,
) -> Option<(i32, i32)> {
    let p = keyed.filter(|p| p.is_finite())?;
    (request.center.is_none() && request.chunks.is_none() && request.structure.is_none() && !reuse)
        .then(|| (p.x.floor() as i32, p.z.floor() as i32))
}

/// Where to re-centre the detail area (M8 task 9): `Some(block x, z)` of the camera when its
/// chunk is more than `max(radius / 2, 2)` chunks (Chebyshev) from the chunk of `center`,
/// the detail area's centre; `None` while it's close enough.
pub fn recentre_target(camera: glam::Vec3, center: IVec3, radius: i32) -> Option<(i32, i32)> {
    let (x, z) = (camera.x.floor() as i32, camera.z.floor() as i32);
    let d = (x.div_euclid(16) - center.x.div_euclid(16))
        .abs()
        .max((z.div_euclid(16) - center.z.div_euclid(16)).abs());
    (d > (radius / 2).max(2)).then_some((x, z))
}

/// The sides of `selection` the cave fill starts from (M22 task 3): those far terrain
/// doesn't reach past. Far boxes stand down to the world's bottom right outside the
/// selection, so caves cut by a covered side can't be seen.
pub(crate) fn cave_sides(selection: &Selection, far: Option<&FarArea>) -> CaveSides {
    let Some(area) = far else {
        return CaveSides::ALL;
    };
    if area.far_radius <= area.detail_radius {
        return CaveSides::ALL;
    }
    // The far square's outer edges, in blocks.
    let (cx, cz, r) = (area.center.0, area.center.1, area.far_radius);
    let (lo_x, hi_x) = ((cx - r) * 16, (cx + r + 1) * 16 - 1);
    let (lo_z, hi_z) = ((cz - r) * 16, (cz + r + 1) * 16 - 1);
    CaveSides {
        min_x: selection.min.x <= lo_x,
        max_x: selection.max.x >= hi_x,
        min_z: selection.min.z <= lo_z,
        max_z: selection.max.z >= hi_z,
    }
}

/// Meshes far terrain for the preview with colours from `assets` (`None` without far
/// terrain).
pub fn build_far_mesh(
    far: Option<&FarTerrain>,
    grid: &BlockGrid,
    assets: &MeshAssets,
) -> Option<FarMesh> {
    let far = far?;
    let t = Instant::now();
    let palette = LodPalette::build_for(assets, grid.states());
    let mesh = mesh_far(far, &palette);
    log::info!(
        "far mesh: {} quads, {:.1} MiB in {:.0} ms",
        mesh.quad_count(),
        mesh.heap_bytes() as f64 / 1048576.0,
        t.elapsed().as_secs_f64() * 1e3
    );
    Some(mesh)
}

/// Packs far terrain for the path tracer with colours from `assets`, positions relative to
/// the detail mesh's `origin` (`None` without far terrain).
pub fn build_far_field(
    far: Option<&FarTerrain>,
    grid: &BlockGrid,
    assets: &MeshAssets,
    origin: IVec3,
) -> Option<FarField> {
    let far = far?;
    let t = Instant::now();
    let palette = LodPalette::build_for(assets, grid.states());
    let field = FarField::build(far, &palette, origin, aktis_render::mesh::WATER);
    log::info!(
        "far field for the path tracer: {:.1} MiB in {:.0} ms",
        field.bytes() as f64 / 1048576.0,
        t.elapsed().as_secs_f64() * 1e3
    );
    Some(field)
}

/// Meshes blocks, entities and block entities (the same for every engine).
pub fn build_mesh(grid: &BlockGrid, entities: &[Entity], assets: &MeshAssets) -> WorldMesh {
    let mut mesh = mesh_world(grid, assets);
    mesh_entities(entities, assets, &mut mesh);
    mesh_block_entities(grid, assets, &mut mesh);
    mesh
}

/// Geometry built by a [`MeshTask`] for engines chosen after the load.
pub struct EngineGeometry {
    /// What it was built for.
    pub wanted: Residency,
    /// The kept mesh it was built from.
    pub mesh: Arc<WorldMesh>,
    /// The quad grid, if the path tracer is wanted.
    pub quad_grid: Option<QuadGrid>,
    /// The far terrain's preview mesh, if the world has far terrain.
    pub far_mesh: Option<FarMesh>,
    /// The far terrain for the path tracer, if it's wanted and the world has far terrain.
    pub far_field: Option<FarField>,
}

/// Builds engine geometry from a kept world on a worker thread (ADR 0020), e.g. when the
/// Path Tracer is chosen after the world was loaded for a shader pack. Dropping it cancels
/// (the result is discarded; a mesh being built still finishes).
pub struct MeshTask {
    rx: Receiver<EngineGeometry>,
    /// The world version it builds for.
    pub world_version: u64,
    /// What it builds.
    pub wanted: Residency,
    cancel: Arc<AtomicBool>,
}

impl Drop for MeshTask {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl MeshTask {
    /// Starts building `wanted` for `world` (version `world_version`).
    pub fn spawn(
        world: Arc<crate::shader_pack::PackWorld>,
        world_version: u64,
        wanted: Residency,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::clone(&cancel);
        std::thread::Builder::new()
            .name("aktis-mesher".into())
            .spawn(move || {
                let t = Instant::now();
                // The kept mesh (ADR 0051): switching engines doesn't mesh again.
                let mesh = Arc::clone(&world.mesh);
                let far_mesh = build_far_mesh(world.far.as_deref(), &world.grid, &world.assets);
                let far_field = if wanted.path_tracer {
                    build_far_field(
                        world.far.as_deref(),
                        &world.grid,
                        &world.assets,
                        mesh.origin,
                    )
                } else {
                    None
                };
                drop(world);
                if cancelled.load(Ordering::Relaxed) {
                    return;
                }
                let quad_grid = wanted.path_tracer.then(|| QuadGrid::build(&mesh));
                if cancelled.load(Ordering::Relaxed) {
                    return;
                }
                log::info!(
                    "engine geometry ({wanted:?}) built in {:.2} s",
                    t.elapsed().as_secs_f32()
                );
                let _ = tx.send(EngineGeometry {
                    wanted,
                    mesh,
                    quad_grid,
                    far_mesh,
                    far_field,
                });
                wake();
            })
            .expect("spawn mesher thread");
        Self {
            rx,
            world_version,
            wanted,
            cancel,
        }
    }

    /// The finished geometry, once.
    pub fn poll(&mut self) -> Option<EngineGeometry> {
        self.rx.try_recv().ok()
    }
}

/// Opens the save and reads the request's selection.
fn read_blocks(
    req: &LoadRequest,
    budget: Option<Budget>,
    stage: &mut impl FnMut(LoadStage),
) -> anyhow::Result<Reuse> {
    if let Some(options) = req.structure {
        return read_structure(req, options, budget, stage);
    }
    let world = World::open(&req.world)
        .with_context(|| format!("opening world {}", req.world.display()))?;
    let info = world.info();
    let spawn = info.spawn.unwrap_or(IVec3::new(0, 64, 0));
    let set = req.chunks.as_deref().filter(|s| !s.is_empty());
    // A chunk set (M18 task 2) is centred on its bounding box; its "radius" reaches the box's
    // edge (render distance, the Loaded box).
    let center = match (set.and_then(ChunkSet::center), req.center) {
        (Some((cx, cz)), _) => IVec3::new(cx * 16 + 8, spawn.y, cz * 16 + 8),
        (None, Some((x, z))) => IVec3::new(x, spawn.y, z),
        (None, None) => spawn,
    };
    let fitted = budget
        .map(|b| match set {
            Some(set) => fit_set(&world, set, req.far_radius, b),
            None => fit(&world, center, req.radius, req.far_radius, b),
        })
        .transpose()?;
    if let Some(f) = &fitted {
        log::info!(
            "memory estimate: {} saved chunks within radius {} and far terrain (~{}) need ~{} of the {} budget",
            f.chunks,
            f.radius,
            budget::gb_label(f.far_estimate),
            budget::gb_label(f.estimate),
            budget::gb_label(f.budget)
        );
        if let Some(m) = f.message() {
            log::warn!("{m}");
        }
    }
    let (radius, selection) = match set {
        Some(set) => (
            set_radius(set),
            set.selection(req.min_y, req.max_y).expect("not empty"),
        ),
        None => {
            let radius = fitted.as_ref().map_or(req.radius, |f| f.radius);
            (
                radius,
                Selection::around(center, radius, req.min_y, req.max_y),
            )
        }
    };
    let mut last = Instant::now();
    let progress = |done, total| {
        if done == total || last.elapsed().as_millis() > 50 {
            last = Instant::now();
            stage(LoadStage::Chunks(done, total));
        }
    };
    let (grid, stats) = match set {
        Some(set) => world.load_only(Dimension::Overworld, &selection, set, progress),
        None => world.load(Dimension::Overworld, &selection, progress),
    }
    .context("reading chunks")?;
    log::info!(
        "loaded {} chunks ({} missing, {} not generated, {} failed)",
        stats.loaded,
        stats.missing,
        stats.not_full,
        stats.failed
    );
    let mut grid = grid;
    let far = if req.far_radius > radius || (set.is_some() && req.far_radius > 0) {
        // Around a chunk set the far square has no detail radius: it leaves out the set's
        // chunks instead.
        let area = FarArea {
            center: (center.x.div_euclid(16), center.z.div_euclid(16)),
            detail_radius: if set.is_some() { -1 } else { radius },
            far_radius: req.far_radius,
        };
        let t = Instant::now();
        let mut last = Instant::now();
        // Far blocks and biomes join the detail grid's tables, so one palette covers both.
        let (states, biomes) = grid.tables_mut();
        let progress = |done, total| {
            if done == total || last.elapsed().as_millis() > 50 {
                last = Instant::now();
                stage(LoadStage::FarTerrain(done, total));
            }
        };
        let (far, _) = match set {
            Some(set) => {
                world.load_far_around(Dimension::Overworld, &area, set, states, biomes, progress)
            }
            None => world.load_far(Dimension::Overworld, &area, states, biomes, progress),
        }
        .context("reading far terrain")?;
        log::info!(
            "far terrain to radius {}: {} columns, {:.1} MiB in {:.0} ms",
            req.far_radius,
            far.column_count(),
            far.heap_bytes() as f64 / 1048576.0,
            t.elapsed().as_secs_f64() * 1e3
        );
        Some(Arc::new(far))
    } else {
        None
    };
    // Entities are optional: a broken entity folder only loses entities.
    let mut entities = match world.load_entities(Dimension::Overworld, &selection) {
        Ok((entities, stats)) => {
            log::info!(
                "loaded {} entities ({} other types skipped, {} invalid, {} failed chunks)",
                stats.kept,
                stats.skipped,
                stats.invalid,
                stats.failed_chunks
            );
            entities
        }
        Err(e) => {
            log::warn!("reading entities failed: {e}; drawing none");
            Vec::new()
        }
    };
    // Players (M17) come from level.dat and the player files, not the entity regions.
    let players = world.load_players(Dimension::Overworld, &selection);
    log::info!("loaded {} players in the selection", players.len());
    entities.extend(players);
    if let Some(set) = set {
        entities.retain(|e| in_set(set, e.pos));
    }
    Ok(Reuse {
        name: info.name.clone(),
        center,
        grid: Arc::new(grid),
        entities: Arc::new(entities),
        radius,
        fitted,
        far,
        structure: None,
    })
}

/// Reads a structure file as the world (M18 task 4, ADR 0040). The centre is the
/// structure's middle; the "radius" reaches the grid's edge (floor included). Over the
/// memory budget it only warns.
fn read_structure(
    req: &LoadRequest,
    options: StructureOptions,
    budget: Option<Budget>,
    stage: &mut impl FnMut(LoadStage),
) -> anyhow::Result<Reuse> {
    stage(LoadStage::Chunks(0, 1));
    let world = load_structure(&req.world, options)
        .with_context(|| format!("reading structure {}", req.world.display()))?;
    stage(LoadStage::Chunks(1, 1));
    let bounds = world.bounds();
    let center = (bounds.min + bounds.max).div_euclid(IVec3::splat(2));
    let sel = *world.grid.selection();
    let reach = (sel.max - center).max(center - sel.min);
    let radius = (reach.x.max(reach.z) + 15) / 16;
    let fitted = budget.map(|b| structure_estimate(&sel, b));
    if let Some(m) = fitted.as_ref().and_then(Fitted::message) {
        log::warn!("{m}");
    }
    let info = world.info;
    Ok(Reuse {
        name: info.name.clone(),
        center,
        grid: Arc::new(world.grid),
        entities: Arc::new(world.entities),
        radius,
        fitted,
        far: None,
        structure: Some(info),
    })
}

/// The memory estimate of a structure's grid: its chunk columns, counted by the share of a
/// full-height chunk (24 sections) its height takes.
pub fn structure_estimate(sel: &Selection, budget: Budget) -> Fitted {
    let columns = sel.chunks().count() as u64;
    let sections = (sel.max.y.div_euclid(16) - sel.min.y.div_euclid(16) + 1) as u64;
    let chunks = (columns * sections).div_ceil(24);
    let estimate = budget.estimate(chunks);
    Fitted {
        requested: 0,
        radius: 0,
        chunks,
        estimate,
        far_estimate: 0,
        budget: budget.bytes,
    }
}

/// Whether position `pos` lies in a chunk of `set`.
fn in_set(set: &ChunkSet, pos: glam::DVec3) -> bool {
    set.contains_block(pos.x.floor() as i32, pos.z.floor() as i32)
}

/// How far a chunk set reaches from its centre chunk, in chunks (Chebyshev, to the
/// bounding box's farthest edge).
pub fn set_radius(set: &ChunkSet) -> i32 {
    match (set.center(), set.bounds()) {
        (Some((cx, cz)), Some(((x0, z0), (x1, z1)))) => {
            (cx - x0).max(x1 - cx).max(cz - z0).max(z1 - cz)
        }
        _ => 0,
    }
}

/// The memory estimate of a chunk set (M18 task 2): all its saved chunks (a set is never
/// shrunk to fit; [`Fitted::over`] says when it doesn't) and the far terrain around it.
pub fn fit_set(
    world: &World,
    set: &ChunkSet,
    far_radius: i32,
    budget: Budget,
) -> anyhow::Result<Fitted> {
    let center = set.center().unwrap_or_default();
    let saved = world
        .saved_chunks(Dimension::Overworld, set)
        .context("counting the save's chunks")?;
    let rings = world
        .chunk_rings(Dimension::Overworld, center, far_radius.max(0))
        .context("counting the save's chunks")?;
    let far = budget.far_around(&rings, set, center, far_radius);
    Ok(Fitted {
        requested: 0,
        radius: 0,
        chunks: saved,
        estimate: budget.estimate(saved) + far,
        far_estimate: far,
        budget: budget.bytes,
    })
}

/// The detail radius to load for `budget`: the largest up to `requested` whose saved
/// chunks (from region headers), plus the far terrain out to `far_radius`, fit.
pub fn fit(
    world: &World,
    center: IVec3,
    requested: i32,
    far_radius: i32,
    budget: Budget,
) -> anyhow::Result<Fitted> {
    let chunk = (center.x.div_euclid(16), center.z.div_euclid(16));
    let rings = world
        .chunk_rings(
            Dimension::Overworld,
            chunk,
            requested.max(far_radius).max(0),
        )
        .context("counting the save's chunks")?;
    let radius = budget.fit(&rings, requested, far_radius);
    let chunks = budget::detail_chunks(&rings, radius);
    Ok(Fitted {
        requested,
        radius,
        chunks,
        estimate: budget.total(&rings, radius, far_radius),
        far_estimate: budget.far(&rings, radius, far_radius),
        budget: budget.bytes,
    })
}

#[cfg(test)]
mod bench;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use aktis_world::BlockState;
    use std::path::Path;

    #[test]
    fn far_terrain_closes_the_cave_sides_it_covers() {
        // Detail radius 2 around chunk (0, 0): blocks −32..=47.
        let sel = Selection::around(glam::IVec3::new(8, 0, 8), 2, -64, 319);
        assert_eq!(cave_sides(&sel, None), CaveSides::ALL, "no far terrain");
        let area = FarArea {
            center: (0, 0),
            detail_radius: 2,
            far_radius: 8,
        };
        assert_eq!(cave_sides(&sel, Some(&area)), CaveSides::NONE);
        // A chunk set wider than the far square along +x: that side stays open.
        let wide = Selection::new(
            glam::IVec3::new(-32, -64, -32),
            glam::IVec3::new(200, 319, 47),
        );
        let set_area = FarArea {
            detail_radius: -1,
            ..area
        };
        assert_eq!(
            cave_sides(&wide, Some(&set_area)),
            CaveSides {
                max_x: true,
                ..CaveSides::NONE
            }
        );
    }

    /// Unique, self-cleaning temp folder.
    /// A temporary folder, removed on drop.
    pub(crate) struct Temp(pub(crate) PathBuf);

    impl Temp {
        pub(crate) fn new(tag: &str) -> Self {
            use std::sync::atomic::AtomicU32;
            static N: AtomicU32 = AtomicU32::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let p =
                std::env::temp_dir().join(format!("aktis-loader-{tag}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }

        pub(crate) fn write(&self, rel: &str, data: &str) {
            let p = self.0.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, data).unwrap();
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A folder standing in for the client jar: `stone` is a full cube. Textures are missing
    /// on purpose (they map to the missing-texture layer); geometry is what's compared.
    pub(crate) fn jar(t: &Temp) -> PathBuf {
        t.write(
            "jar/assets/minecraft/blockstates/stone.json",
            r#"{"variants": {"": {"model": "block/stone"}}}"#,
        );
        t.write(
            "jar/assets/minecraft/models/block/stone.json",
            r##"{"textures": {"all": "block/stone"}, "elements": [{"from": [0,0,0], "to": [16,16,16],
                "faces": {"up": {"texture": "#all", "cullface": "up"},
                          "down": {"texture": "#all", "cullface": "down"},
                          "north": {"texture": "#all", "cullface": "north"},
                          "south": {"texture": "#all", "cullface": "south"},
                          "west": {"texture": "#all", "cullface": "west"},
                          "east": {"texture": "#all", "cullface": "east"}}}]}"##,
        );
        t.0.join("jar")
    }

    /// A pack that turns stone into a bottom slab (top face not culled by the block above).
    fn slab_pack(t: &Temp) -> PathBuf {
        t.write("slab/pack.mcmeta", r#"{"pack":{"description":"Slab"}}"#);
        t.write(
            "slab/assets/minecraft/models/block/stone.json",
            r##"{"textures": {"all": "block/stone"}, "elements": [{"from": [0,0,0], "to": [16,8,16],
                "faces": {"up": {"texture": "#all"}, "down": {"texture": "#all", "cullface": "down"}}}]}"##,
        );
        t.0.join("slab")
    }

    #[test]
    fn prop_assets_list_held_items_but_not_armour_or_mob_gear() {
        use aktis_scene::{Prop, PropKind};
        let mut steve = Prop::new(PropKind::Player, "Steve", glam::Vec3::ZERO);
        steve.skin = "skins/steve.png".into();
        steve.equipment.mainhand = "diamond_sword".into();
        steve.equipment.head = "iron_helmet".into();
        steve.equipment.chest = "iron_chestplate".into();
        let mut stand = Prop::new(PropKind::ArmorStand, "Stand", glam::Vec3::ZERO);
        stand.equipment.offhand = "minecraft:diamond_sword".into();
        stand.equipment.head = "carved_pumpkin".into();
        let mut cow = Prop::new(PropKind::Cow, "Cow", glam::Vec3::ZERO);
        cow.equipment.mainhand = "stick".into();
        let props = [steve, stand, cow];
        let wanted = prop_assets(Some(Path::new("/p")), &props);
        assert_eq!(
            wanted.items,
            ["minecraft:carved_pumpkin", "minecraft:diamond_sword"]
        );
        assert_eq!(
            wanted.skins,
            [(
                "skins/steve.png".to_owned(),
                PathBuf::from("/p/skins/steve.png")
            )]
        );
        assert!(wanted.covers(&wanted));
        assert!(wanted.covers(&PropAssets::default()));
        let fewer = PropAssets {
            items: vec!["minecraft:diamond_sword".into()],
            ..wanted.clone()
        };
        assert!(!fewer.covers(&wanted));
        assert!(prop_assets(None, &props).skins.is_empty());
    }

    #[test]
    fn item_ids_come_from_item_definitions_or_item_models() {
        let t = Temp::new("item-ids");
        t.write("old/assets/minecraft/models/item/stick.json", "{}");
        t.write("old/assets/minecraft/models/item/handheld/x.json", "{}");
        let (stack, _) = AssetStack::open(&t.0.join("old"), &[]).unwrap();
        assert_eq!(item_ids(&stack), ["minecraft:stick"]);
        t.write("new/assets/minecraft/items/stick.json", "{}");
        t.write("new/assets/minecraft/items/apple.json", "{}");
        t.write("new/assets/minecraft/models/item/ignored.json", "{}");
        t.write("new/assets/mod/items/gear.json", "{}");
        let (stack, _) = AssetStack::open(&t.0.join("new"), &[]).unwrap();
        assert_eq!(
            item_ids(&stack),
            ["minecraft:apple", "minecraft:stick", "mod:gear"]
        );
    }

    /// Two stacked stone blocks.
    pub(crate) fn blocks() -> Reuse {
        let mut grid = BlockGrid::new(Selection::new(IVec3::splat(-8), IVec3::splat(23)));
        let stone = grid
            .states_mut()
            .intern(BlockState::new("minecraft:stone"))
            .unwrap();
        grid.set(IVec3::ZERO, stone);
        grid.set(IVec3::Y, stone);
        Reuse {
            name: "Handmade".into(),
            center: IVec3::ZERO,
            grid: Arc::new(grid),
            entities: Arc::default(),
            radius: 0,
            fitted: None,
            far: None,
            structure: None,
        }
    }

    fn request(jar: &Path, packs: Vec<PathBuf>) -> LoadRequest {
        LoadRequest {
            jar: jar.to_path_buf(),
            packs,
            mods: Vec::new(),
            max_texture_size: aktis_assets::DEFAULT_MAX_TEXTURE_SIZE,
            // Never opened when blocks are reused: loading it would fail.
            world: PathBuf::from("/no/such/save"),
            radius: 0,
            far_radius: 0,
            center: Some((0, 0)),
            min_y: -8,
            max_y: 23,
            memory_budget_gb: 0,
            look: Default::default(),
            chunks: None,
            structure: None,
        }
    }

    const ALL: Residency = Residency {
        preview: true,
        path_tracer: true,
    };

    fn run(req: LoadRequest, reuse: Option<Reuse>) -> anyhow::Result<Box<LoadedWorld>> {
        let mut task = LoadTask::spawn(req, Default::default(), reuse, ALL, None, None, || {});
        loop {
            if let LoadPoll::Finished(r) = task.poll() {
                return r;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn same_mesh(a: &WorldMesh, b: &WorldMesh) -> bool {
        a.origin == b.origin && a.sections == b.sections && a.stats.quads == b.stats.quads
    }

    /// The kept world of [`blocks`] with the handmade [`jar`]'s assets.
    pub(crate) fn pack_world(t: &Temp) -> Arc<crate::shader_pack::PackWorld> {
        let b = blocks();
        let (stack, _) = AssetStack::open(&jar(t), &[]).unwrap();
        let assets = MeshAssets::build_for_grid(
            &stack,
            &b.grid,
            &b.entities,
            &aktis_assets::Skins::new(),
            aktis_assets::DEFAULT_MAX_TEXTURE_SIZE,
        );
        let mesh = Arc::new(build_mesh(&b.grid, &b.entities, &assets));
        Arc::new(crate::shader_pack::PackWorld {
            grid: b.grid,
            entities: b.entities,
            assets: Arc::new(assets),
            celestial: CelestialTextures::load(&stack),
            stack: Arc::new(stack),
            render_distance: 24.0,
            far: None,
            mesh,
        })
    }

    fn run_wanting(
        req: LoadRequest,
        reuse: Option<Reuse>,
        wanted: Residency,
    ) -> anyhow::Result<Box<LoadedWorld>> {
        let mut task = LoadTask::spawn(req, Default::default(), reuse, wanted, None, None, || {});
        loop {
            if let LoadPoll::Finished(r) = task.poll() {
                return r;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    #[test]
    fn a_set_reaches_its_box_edge() {
        assert_eq!(set_radius(&ChunkSet::square((5, -3), 4)), 4);
        // Box x 0..=5, z 0..=1: centre (2, 0), farthest edge 3 away.
        assert_eq!(set_radius(&ChunkSet::from_runs([[0, 0, 5], [1, 0, 0]])), 3);
        assert_eq!(set_radius(&ChunkSet::new()), 0);
        let set = ChunkSet::square((0, 0), 0);
        assert!(in_set(&set, glam::DVec3::new(15.9, 70.0, 0.0)));
        assert!(!in_set(&set, glam::DVec3::new(-0.1, 70.0, 0.0)));
    }

    #[test]
    fn spawn_loads_centre_on_the_keyed_camera() {
        let spawn = LoadRequest {
            center: None,
            ..request(Path::new("/a.jar"), vec![])
        };
        let cam = Some(glam::Vec3::new(-20.5, 70.0, 300.2));
        assert_eq!(keyed_centre(&spawn, false, cam), Some((-21, 300)));
        assert_eq!(keyed_centre(&spawn, false, None), None, "no keyed camera");
        assert_eq!(keyed_centre(&spawn, true, cam), None, "reused blocks stay");
        let chosen = LoadRequest {
            center: Some((5, 5)),
            ..spawn.clone()
        };
        assert_eq!(
            keyed_centre(&chosen, false, cam),
            None,
            "the user's centre wins"
        );
        let set = LoadRequest {
            chunks: Some(Arc::new(ChunkSet::square((0, 0), 1))),
            ..spawn.clone()
        };
        assert_eq!(
            keyed_centre(&set, false, cam),
            None,
            "a chunk set is placed by hand"
        );
        let nan = Some(glam::Vec3::NAN);
        assert_eq!(keyed_centre(&spawn, false, nan), None);
    }

    #[test]
    fn recentring_waits_until_the_camera_is_half_a_radius_out() {
        let c = IVec3::new(8, 64, 8); // chunk (0, 0)
        let at = |x: f32, z: f32| glam::Vec3::new(x, 80.0, z);
        // Radius 8: up to 4 chunks away stays.
        assert_eq!(recentre_target(at(4.0 * 16.0 + 15.9, 0.0), c, 8), None);
        assert_eq!(recentre_target(at(5.0 * 16.0, -3.0), c, 8), Some((80, -3)));
        assert_eq!(
            recentre_target(at(8.5, -5.0 * 16.0 - 0.5), c, 8),
            Some((8, -81))
        );
        // Small radii still allow 2 chunks of slack.
        assert_eq!(recentre_target(at(2.0 * 16.0 + 1.0, 0.0), c, 1), None);
        assert_eq!(recentre_target(at(3.0 * 16.0, 0.0), c, 1), Some((48, 0)));
        // Negative coordinates round towards −∞ (chunk −1 holds x −16..−1).
        let neg = IVec3::new(-1, 64, -1); // chunk (−1, −1)
        assert_eq!(recentre_target(at(-4.0 * 16.0 - 1.0, -1.0), neg, 8), None);
        assert!(recentre_target(at(-5.0 * 16.0 - 17.0, -1.0), neg, 8).is_some());
    }

    #[test]
    fn residency_follows_the_engine() {
        use crate::project_file::EngineChoice;
        let preview = Residency::for_engine(EngineChoice::Preview);
        let pt = Residency::for_engine(EngineChoice::PathTracer);
        let sp = Residency::for_engine(EngineChoice::ShaderPack);
        assert_eq!(
            preview,
            Residency {
                preview: true,
                path_tracer: false
            }
        );
        // The path tracer shows the preview while the camera moves.
        assert_eq!(pt, ALL);
        assert!(sp.is_empty());
        assert_eq!(sp.union(pt), ALL);
        assert_eq!(
            pt.missing_from(preview),
            Residency {
                preview: false,
                path_tracer: true
            }
        );
        assert!(preview.missing_from(pt).is_empty());
    }

    #[test]
    fn residency_plan_frees_unused_and_builds_missing_geometry() {
        let none = Residency::default();
        let preview = Residency {
            preview: true,
            path_tracer: false,
        };
        let pt_only = Residency {
            preview: false,
            path_tracer: true,
        };
        // Preview → Path Tracer: build only the path tracer's data.
        assert_eq!(residency_plan(ALL, preview, false), (none, pt_only));
        // Path Tracer → Shader Pack: free both, build nothing.
        assert_eq!(residency_plan(none, ALL, false), (ALL, none));
        // Path Tracer → Preview: free the path tracer only.
        assert_eq!(residency_plan(preview, ALL, false), (pt_only, none));
        // Shader Pack → Path Tracer: build both.
        assert_eq!(residency_plan(ALL, none, false), (none, ALL));
        // A path tracer that couldn't hold the world isn't retried.
        assert_eq!(residency_plan(ALL, preview, true), (none, none));
        assert_eq!(residency_plan(ALL, none, true), (none, preview));
    }

    #[test]
    fn a_load_builds_only_the_wanted_geometry() {
        let t = Temp::new("wanted");
        let jar = jar(&t);
        let sp = run_wanting(request(&jar, vec![]), Some(blocks()), Residency::default()).unwrap();
        // The mesh is always built (ADR 0051); the quad grid only for the path tracer.
        assert!(sp.mesh.is_some() && sp.quad_grid.is_none());
        let preview = Residency {
            preview: true,
            path_tracer: false,
        };
        let p = run_wanting(request(&jar, vec![]), Some(blocks()), preview).unwrap();
        assert_eq!(p.mesh.as_ref().unwrap().stats.quads, 10);
        assert!(p.quad_grid.is_none());
    }

    #[test]
    fn mesh_task_builds_what_a_load_builds() {
        let t = Temp::new("meshtask");
        let full = run(request(&jar(&t), vec![]), Some(blocks())).unwrap();
        for wanted in [
            ALL,
            Residency {
                preview: true,
                path_tracer: false,
            },
        ] {
            let mut task = MeshTask::spawn(pack_world(&t), 7, wanted, || {});
            assert_eq!((task.world_version, task.wanted), (7, wanted));
            let g = loop {
                if let Some(g) = task.poll() {
                    break g;
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            };
            assert_eq!(g.wanted, wanted);
            assert!(same_mesh(&g.mesh, full.mesh.as_ref().unwrap()));
            assert_eq!(g.quad_grid.is_some(), wanted.path_tracer);
        }
    }

    #[test]
    fn same_blocks_ignores_jar_and_packs() {
        let a = request(Path::new("/a.jar"), vec![]);
        let mut b = request(Path::new("/b.jar"), vec![PathBuf::from("/p.zip")]);
        assert!(a.same_blocks(&b));
        b.look = crate::world_look::WorldLook {
            biome_blend: 0,
            unknown_blocks: crate::world_look::UnknownBlocksChoice::Hide,
            mobs: false,
            players: true,
            ..Default::default()
        };
        assert!(a.same_blocks(&b), "the look is applied to reused blocks");
        b.radius = 1;
        assert!(!a.same_blocks(&b));
        let mut c = a.clone();
        c.world = PathBuf::from("/other");
        assert!(!a.same_blocks(&c));
        c = a.clone();
        c.min_y = 0;
        assert!(!a.same_blocks(&c));
    }

    #[test]
    fn reused_blocks_give_the_same_mesh_as_building_directly() {
        let t = Temp::new("reuse");
        let jar = jar(&t);
        let slab = slab_pack(&t);
        let blocks = blocks();

        let vanilla = run(request(&jar, vec![]), Some(blocks.clone())).unwrap();
        assert!(vanilla.reused);
        assert_eq!(vanilla.name, "Handmade");
        assert!(Arc::ptr_eq(&vanilla.grid, &blocks.grid));
        // Two cubes: 10 faces (the shared ones are culled).
        assert_eq!(vanilla.mesh.as_ref().unwrap().stats.quads, 10);

        // Apply a pack on the reused blocks: matches meshing those blocks with the pack
        // from scratch (no state from the first build leaks in).
        let packed = run(request(&jar, vec![slab.clone()]), Some(blocks.clone())).unwrap();
        let (stack, _) = AssetStack::open(&jar, &[slab]).unwrap();
        let direct_assets = MeshAssets::build(&stack, blocks.grid.states());
        let direct = mesh_world(&blocks.grid, &direct_assets);
        assert!(same_mesh(packed.mesh.as_ref().unwrap(), &direct));
        assert_eq!(packed.packs_used, 1);
        // Two slabs with a top and a bottom face each: a slab's top isn't a full face, so it
        // doesn't hide the bottom of the slab above.
        assert_eq!(packed.mesh.as_ref().unwrap().stats.quads, 4);
        assert!(!same_mesh(
            packed.mesh.as_ref().unwrap(),
            vanilla.mesh.as_ref().unwrap()
        ));
        assert_eq!(packed.quad_grid.as_ref().unwrap().stats().quads, 4);

        // Back to vanilla: identical to the first build.
        let again = run(request(&jar, vec![]), Some(blocks)).unwrap();
        assert!(same_mesh(
            again.mesh.as_ref().unwrap(),
            vanilla.mesh.as_ref().unwrap()
        ));
    }

    /// A handmade mod jar adding `testmod:block`: blockstate, cube model and a 16 px texture.
    fn mod_jar(t: &Temp) -> PathBuf {
        use std::io::Write;
        let path = t.0.join("mods/testmod.jar");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(16, 16, image::Rgba([200, 30, 30, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let mut w = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let opts = zip::write::SimpleFileOptions::default();
        for (name, data) in [
            (
                "assets/testmod/blockstates/block.json",
                br#"{"variants": {"": {"model": "testmod:block/block"}}}"#.to_vec(),
            ),
            (
                "assets/testmod/models/block/block.json",
                br##"{"textures": {"all": "testmod:block/block"}, "elements": [{"from": [0,0,0], "to": [16,16,16],
                    "faces": {"up": {"texture": "#all", "cullface": "up"}, "down": {"texture": "#all", "cullface": "down"},
                              "north": {"texture": "#all"}, "south": {"texture": "#all"},
                              "west": {"texture": "#all"}, "east": {"texture": "#all"}}}]}"##
                    .to_vec(),
            ),
            ("assets/testmod/textures/block/block.png", png),
            ("fabric.mod.json", br#"{"id":"testmod"}"#.to_vec()),
        ] {
            w.start_file(name, opts).unwrap();
            w.write_all(&data).unwrap();
        }
        w.finish().unwrap();
        path
    }

    #[test]
    fn a_mod_block_draws_with_the_mods_assets() {
        let t = Temp::new("mods");
        let jar = jar(&t);
        let modded = mod_jar(&t);
        let mut blocks = blocks();
        let mut grid = (*blocks.grid).clone();
        let id = grid
            .states_mut()
            .intern(BlockState::new("testmod:block"))
            .unwrap();
        grid.set(IVec3::new(3, 0, 0), id);
        blocks.grid = Arc::new(grid);

        let without = run(request(&jar, vec![]), Some(blocks.clone())).unwrap();
        assert_eq!(without.assets.unknown_blocks(), ["testmod:block"]);
        assert!(without.mods_used.is_empty());

        let with = run(
            LoadRequest {
                mods: vec![modded.clone()],
                ..request(&jar, vec![])
            },
            Some(blocks),
        )
        .unwrap();
        assert!(with.assets.unknown_blocks().is_empty());
        assert_eq!(with.mods_used, [modded]);
        assert_eq!(with.packs_used, 0, "a mod isn't a pack");
        assert!(with.pack_warnings.is_empty());
        let texture = aktis_assets::ResourceLocation::parse("testmod:block/block").unwrap();
        assert_ne!(
            with.assets.textures().layer(&texture),
            aktis_assets::MISSING_LAYER,
            "the mod's texture is in the array"
        );
        // Ten stone faces plus the mod block's six.
        assert_eq!(with.mesh.as_ref().unwrap().stats.quads, 16);
    }

    /// A gzip vanilla structure (`.nbt`): 2 × 2 × 1 with two stone blocks.
    pub(crate) fn structure_file(t: &Temp) -> PathBuf {
        use fastnbt::Value;
        let ints = |v: [i32; 3]| Value::List(v.iter().map(|&i| Value::Int(i)).collect());
        let compound = |e: Vec<(&str, Value)>| {
            Value::Compound(e.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
        };
        let block = |pos| compound(vec![("pos", ints(pos)), ("state", Value::Int(0))]);
        let root = compound(vec![
            ("size", ints([2, 2, 1])),
            (
                "palette",
                Value::List(vec![compound(vec![(
                    "Name",
                    Value::String("minecraft:stone".into()),
                )])]),
            ),
            (
                "blocks",
                Value::List(vec![block([0, 0, 0]), block([1, 1, 0])]),
            ),
        ]);
        let raw = fastnbt::to_bytes(&root).unwrap();
        let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut z, &raw).unwrap();
        let path = t.0.join("hut.nbt");
        std::fs::write(&path, z.finish().unwrap()).unwrap();
        path
    }

    #[test]
    fn a_structure_file_loads_as_the_world() {
        let t = Temp::new("structure");
        let jar = jar(&t);
        let file = structure_file(&t);
        let req = LoadRequest {
            world: file.clone(),
            structure: Some(StructureOptions { floor: false }),
            ..request(&jar, vec![])
        };
        let w = run(req.clone(), None).unwrap();
        let info = w.structure.as_ref().expect("structure info");
        assert_eq!((w.name.as_str(), info.size), ("hut", IVec3::new(2, 2, 1)));
        assert!(w.far.is_none() && w.fitted.is_none());
        // Two separate stone blocks: every face shows.
        assert_eq!(w.mesh.as_ref().unwrap().stats.quads, 12);
        let origin = aktis_world::structure::ORIGIN;
        assert_eq!(w.center, origin);
        assert_eq!(
            *w.grid.selection(),
            Selection::new(origin, origin + IVec3::new(1, 1, 0))
        );

        // With the floor: grass under it, and a reach that covers the floor.
        let floored = run(
            LoadRequest {
                structure: Some(StructureOptions::default()),
                ..req.clone()
            },
            None,
        )
        .unwrap();
        assert_eq!(floored.radius, 3);
        assert_eq!(
            floored.grid.state(origin - IVec3::Y).name,
            aktis_world::structure::FLOOR_BLOCK
        );
        assert!(!req.same_blocks(&LoadRequest {
            structure: Some(StructureOptions::default()),
            ..req.clone()
        }));
    }

    #[test]
    fn a_structure_estimate_counts_its_share_of_full_chunks() {
        let mut b = Budget {
            bytes: 0,
            per_chunk: 1 << 20,
            per_far_column: 0,
        };
        // The fixed share plus 100 chunks.
        b.bytes = b.estimate(100);
        // 4 × 4 chunk columns, one section tall: 16 sections → 1 full chunk (24 sections).
        let small = structure_estimate(&Selection::new(IVec3::ZERO, IVec3::new(63, 15, 63)), b);
        assert_eq!(small.chunks, 1);
        assert!(!small.over());
        // 48 × 48 columns × 24 sections → 2304 chunks: over.
        let big = structure_estimate(&Selection::new(IVec3::ZERO, IVec3::new(767, 383, 767)), b);
        assert_eq!(big.chunks, 48 * 48);
        assert!(big.over() && big.message().is_some());
    }

    #[test]
    fn without_reuse_the_save_is_read() {
        let t = Temp::new("noreuse");
        let err = run(request(&jar(&t), vec![]), None).err().unwrap();
        assert!(format!("{err:#}").contains("opening world"), "{err:#}");
    }

    /// Opt-in (`AKTIS_TEST_CLIENT_JAR` + `AKTIS_TEST_WORLD`, radius `AKTIS_TEST_RADIUS`,
    /// default 4; optional packs in `AKTIS_TEST_PACKS`, separated like `PATH`): prints a full
    /// load against a rebuild that reuses its blocks. Run with `--release --nocapture`.
    #[test]
    fn real_world_reuse_timing() {
        let (Ok(jar), Ok(world)) = (
            std::env::var("AKTIS_TEST_CLIENT_JAR"),
            std::env::var("AKTIS_TEST_WORLD"),
        ) else {
            eprintln!("AKTIS_TEST_CLIENT_JAR / AKTIS_TEST_WORLD not set; skipping");
            return;
        };
        let radius = std::env::var("AKTIS_TEST_RADIUS")
            .ok()
            .and_then(|r| r.parse().ok())
            .unwrap_or(4);
        let packs: Vec<PathBuf> = std::env::var_os("AKTIS_TEST_PACKS")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        let req = LoadRequest {
            jar: jar.into(),
            mods: Vec::new(),
            packs: Vec::new(),
            max_texture_size: aktis_assets::DEFAULT_MAX_TEXTURE_SIZE,
            world: world.into(),
            radius,
            far_radius: 0,
            center: None,
            min_y: -64,
            max_y: 319,
            memory_budget_gb: 0,
            look: Default::default(),
            chunks: None,
            structure: None,
        };
        let full = run(req.clone(), None).unwrap();
        let blocks = Reuse {
            name: full.name.clone(),
            center: full.center,
            grid: Arc::clone(&full.grid),
            entities: Arc::clone(&full.entities),
            radius: full.radius,
            fitted: None,
            far: None,
            structure: None,
        };
        let rebuilt = run(
            LoadRequest {
                packs: packs.clone(),
                ..req.clone()
            },
            Some(blocks),
        )
        .unwrap();
        eprintln!(
            "radius {radius}: full load {:.2} s ({} quads), reuse with {} packs {:.2} s ({} quads, \
             warnings {:?})",
            full.seconds,
            full.mesh.as_ref().unwrap().stats.quads,
            packs.len(),
            rebuilt.seconds,
            rebuilt.mesh.as_ref().unwrap().stats.quads,
            rebuilt.pack_warnings
        );
        if packs.is_empty() {
            assert!(same_mesh(
                full.mesh.as_ref().unwrap(),
                rebuilt.mesh.as_ref().unwrap()
            ));
        }
    }

    /// Opt-in (`AKTIS_TEST_WORLD`, radius `AKTIS_TEST_RADIUS`, default 64): with a 4 GB budget
    /// and the Path Tracer the radius shrinks to the largest that fits, one more ring
    /// wouldn't, and the counts match a full ring count. Prints the result.
    #[test]
    fn real_world_budget_lowers_the_radius() {
        let Ok(path) = std::env::var("AKTIS_TEST_WORLD") else {
            eprintln!("AKTIS_TEST_WORLD not set; skipping");
            return;
        };
        let requested: i32 = std::env::var("AKTIS_TEST_RADIUS")
            .ok()
            .and_then(|r| r.parse().ok())
            .unwrap_or(64);
        let world = World::open(&path).unwrap();
        let center = world.info().spawn.unwrap_or(IVec3::new(0, 64, 0));
        let budget = Budget {
            bytes: crate::budget::budget_bytes(4, None),
            per_chunk: crate::budget::peak_per_chunk(crate::project_file::EngineChoice::PathTracer),
            per_far_column: crate::budget::far_per_column(
                crate::project_file::EngineChoice::PathTracer,
            ),
        };
        let t = Instant::now();
        let f = fit(&world, center, requested, 0, budget).unwrap();
        eprintln!("{f:?} in {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
        assert!(f.radius <= requested && f.estimate <= f.budget);
        if f.lowered() {
            let one_more = fit(
                &world,
                center,
                f.radius + 1,
                0,
                Budget {
                    bytes: u64::MAX,
                    ..budget
                },
            )
            .unwrap();
            assert!(
                budget.estimate(one_more.chunks) > budget.bytes,
                "{one_more:?}"
            );
        }
        let all = fit(
            &world,
            center,
            f.radius,
            0,
            Budget {
                bytes: u64::MAX,
                ..budget
            },
        )
        .unwrap();
        assert_eq!(all.chunks, f.chunks);
    }

    /// Opt-in (`AKTIS_TEST_CLIENT_JAR` + `AKTIS_TEST_WORLD`; `AKTIS_TEST_RADIUS` default 8,
    /// `AKTIS_TEST_FAR` default 64): flies a camera 640 blocks east of spawn in 8-block steps
    /// and re-centres as the app does (M8 task 9): each time `recentre_target` fires, a full
    /// load around the camera (preview geometry and far terrain). Every new detail area must
    /// contain the camera with half a radius of slack; prints the load times.
    #[test]
    fn real_world_recentring_flight() {
        let (Ok(jar), Ok(world)) = (
            std::env::var("AKTIS_TEST_CLIENT_JAR"),
            std::env::var("AKTIS_TEST_WORLD"),
        ) else {
            eprintln!("AKTIS_TEST_CLIENT_JAR / AKTIS_TEST_WORLD not set; skipping");
            return;
        };
        let env_i32 = |n: &str, d: i32| {
            std::env::var(n)
                .ok()
                .and_then(|r| r.parse().ok())
                .unwrap_or(d)
        };
        let req = LoadRequest {
            mods: Vec::new(),
            jar: jar.into(),
            packs: Vec::new(),
            max_texture_size: aktis_assets::DEFAULT_MAX_TEXTURE_SIZE,
            world: world.into(),
            radius: env_i32("AKTIS_TEST_RADIUS", 8),
            far_radius: env_i32("AKTIS_TEST_FAR", 64),
            center: None,
            min_y: -64,
            max_y: 319,
            memory_budget_gb: 0,
            look: Default::default(),
            chunks: None,
            structure: None,
        };
        let preview_only = Residency {
            preview: true,
            path_tracer: false,
        };
        let t = Instant::now();
        let mut w = run_wanting(req.clone(), None, preview_only).unwrap();
        eprintln!(
            "first load {:.2} s around {}",
            t.elapsed().as_secs_f32(),
            w.center
        );
        let start = w.center.as_vec3();
        let mut loads = 0;
        for step in 1..=80 {
            let camera = start + glam::Vec3::new(step as f32 * 8.0, 40.0, 0.0);
            let Some(target) = recentre_target(camera, w.center, w.radius) else {
                continue;
            };
            let t = Instant::now();
            w = run_wanting(
                LoadRequest {
                    center: Some(target),
                    ..req.clone()
                },
                None,
                preview_only,
            )
            .unwrap();
            loads += 1;
            let far = w.far.as_ref().map_or(0, |f| f.column_count());
            eprintln!(
                "camera x {:.0}: re-centred on {target:?} in {:.2} s ({} quads, {far} far columns)",
                camera.x,
                t.elapsed().as_secs_f32(),
                w.mesh.as_ref().map_or(0, |m| m.stats.quads)
            );
            assert_eq!((w.center.x, w.center.z), target);
            assert!(recentre_target(camera, w.center, w.radius).is_none());
        }
        assert!(loads >= 2, "the flight should re-centre more than once");
    }
}
