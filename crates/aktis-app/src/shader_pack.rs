//! The shader-pack engine in the app (M5 task 10): which pack is chosen per instance, the
//! background build (reading the pack, compiling its programs, building the world's pack
//! geometry, uploading), and the Render panel section. See `docs/subsystems/app.md` →
//! "Shader packs".

use crate::strings::{fill, tr};
use crate::theme;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant;

use aktis_render::mesh::MeshAssets;
use aktis_render::{GpuContext, RenderEngine};
use aktis_sp::atlas::Atlas;
use aktis_sp::menu::OptionMenu;

use crate::strings::Lang;
use aktis_sp::runner::ShaderPackRenderer;
use aktis_sp::sky::CelestialTextures;
use aktis_sp::{Environment, OptionValues, ShaderPack, ShaderPackEngine, geometry};
use aktis_world::{BlockGrid, Entity};
use anyhow::Context;
use glam::IVec2;
use serde::{Deserialize, Serialize};

use crate::packs::pack_name;

/// One instance's shader-pack choice (saved).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShaderPackChoice {
    /// The chosen pack; `None` = no pack.
    pub selected: Option<PathBuf>,
    /// Packs added with "Add pack…" from outside the instance's `shaderpacks/`.
    pub added: Vec<PathBuf>,
}

impl ShaderPackChoice {
    /// Packs to offer: `found` (the instance's `shaderpacks/`) plus added ones, sorted by
    /// name ignoring case, no duplicates.
    pub fn available(&self, found: &[PathBuf]) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = found.iter().chain(&self.added).cloned().collect();
        out.sort_by_key(|p| (pack_name(p).to_lowercase(), p.clone()));
        out.dedup();
        out
    }

    /// Remembers a pack from elsewhere and selects it.
    pub fn add(&mut self, pack: PathBuf) {
        if !self.added.contains(&pack) {
            self.added.push(pack.clone());
        }
        self.selected = Some(pack);
    }

    /// Forgets an added pack (and deselects it).
    pub fn forget(&mut self, pack: &Path) {
        self.added.retain(|p| p != pack);
        if self.selected.as_deref() == Some(pack) {
            self.selected = None;
        }
    }
}

/// Shader-pack choices per instance, keyed by game folder (an empty path when no instance
/// is chosen).
pub type SavedShaderPacks = BTreeMap<PathBuf, ShaderPackChoice>;

/// What is kept of a loaded world on the CPU (ADR 0020, amended by ADR 0051): the blocks,
/// drawable entities, block assets and the mesh. Every engine's geometry is derived from
/// the mesh when that engine needs it, chunk by chunk on a live reload.
pub struct PackWorld {
    /// The selection's blocks (light and block ids).
    pub grid: Arc<BlockGrid>,
    /// The selection's drawable entities (paintings, item frames, displays).
    pub entities: Arc<Vec<Entity>>,
    /// Block assets (the texture array the atlas is built from), shared with the engines'
    /// prop sources.
    pub assets: Arc<MeshAssets>,
    /// Sun and moon textures from the world's jar and resource packs.
    pub celestial: CelestialTextures,
    /// The world's jar, mods and resource packs, for custom textures given as resource
    /// locations (M19 task 3).
    pub stack: Arc<aktis_assets::AssetStack>,
    /// View distance in blocks (`far`): the selection's radius plus half a chunk.
    pub render_distance: f32,
    /// Far terrain around the selection (M8 task 6; drawn by the preview so far).
    pub far: Option<Arc<aktis_world::lod::FarTerrain>>,
    /// The meshed selection with its entities and block entities (M22, ADR 0051).
    pub mesh: Arc<aktis_render::mesh::WorldMesh>,
}

impl PackWorld {
    /// A prop source for this world (M17 task 4): meshes the scene's props with its assets,
    /// relative to its mesh origin (which stays put when the selection moves, M22 task 1).
    pub fn prop_source(&self) -> aktis_render::mesh::PropSource {
        aktis_render::mesh::PropSource::new(Arc::clone(&self.assets), self.mesh.origin)
    }
}

/// What a build is for: the pack and the world version (`None` = no world yet).
/// What a build is for: the pack, its option values and the world version (`None` = no
/// world geometry).
#[derive(Debug, Clone, PartialEq)]
struct BuildKey {
    pack: PathBuf,
    options: OptionValues,
    world: Option<u64>,
}

/// A pack read and compiled, ready to render.
struct Built {
    key: BuildKey,
    pack: ShaderPack,
    /// The pack's option menu at the built values, labelled in `menu_lang`.
    menu: OptionMenu,
    /// The UI language the menu's labels are in (M23 task 5).
    menu_lang: Lang,
    renderer: ShaderPackRenderer,
    /// Seconds spent compiling (0 when the compiled pack was reused).
    compile_seconds: f32,
    /// Seconds spent on geometry and upload.
    world_seconds: f32,
}

/// The step a build is at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildStage {
    /// Reading the pack's files.
    Reading,
    /// Compiling programs and building pipelines.
    Compiling,
    /// Building the atlas and meshing the world.
    Geometry,
    /// Turning the mesh into the pack's vertices and uploading them, section by section.
    Uploading,
}

impl BuildStage {
    fn label(self) -> &'static str {
        match self {
            Self::Reading => tr().reading,
            Self::Compiling => tr().compiling,
            Self::Geometry => tr().building_geometry_for,
            Self::Uploading => tr().uploading,
        }
    }
}

enum Message {
    Stage(BuildStage),
    Done(anyhow::Result<Box<Built>>),
}

/// A build running on a worker thread. Dropping it cancels: the worker stops at the next
/// step (compiling, once started, finishes first) and its result is discarded.
struct BuildTask {
    key: BuildKey,
    rx: Receiver<Message>,
    stage: BuildStage,
    cancel: Arc<AtomicBool>,
}

impl Drop for BuildTask {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl BuildTask {
    fn spawn(
        gpu: GpuContext,
        key: BuildKey,
        world: Option<Arc<PackWorld>>,
        reuse: Option<(ShaderPack, ShaderPackRenderer)>,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::clone(&cancel);
        let job_key = key.clone();
        std::thread::Builder::new()
            .name("aktis-shader-pack".into())
            .spawn(move || {
                let send = |m: Message| {
                    let _ = tx.send(m);
                    wake();
                };
                let result = build(&gpu, job_key, world, reuse, &cancelled, |s| {
                    send(Message::Stage(s))
                })
                .map(Box::new);
                match &result {
                    Err(_) if cancelled.load(Ordering::Relaxed) => {}
                    Err(e) => log::error!("shader pack: {e:#}"),
                    Ok(_) => {}
                }
                send(Message::Done(result));
            })
            .expect("spawn shader-pack thread");
        Self {
            key,
            rx,
            stage: BuildStage::Reading,
            cancel,
        }
    }

    fn poll(&mut self) -> Option<anyhow::Result<Box<Built>>> {
        loop {
            match self.rx.try_recv() {
                Ok(Message::Stage(s)) => self.stage = s,
                Ok(Message::Done(r)) => return Some(r),
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    return Some(Err(anyhow::anyhow!("shader-pack thread stopped")));
                }
            }
        }
    }
}

fn build(
    gpu: &GpuContext,
    key: BuildKey,
    world: Option<Arc<PackWorld>>,
    reuse: Option<(ShaderPack, ShaderPackRenderer)>,
    cancel: &AtomicBool,
    mut stage: impl FnMut(BuildStage),
) -> anyhow::Result<Built> {
    let check = || {
        if cancel.load(Ordering::Relaxed) {
            anyhow::bail!("cancelled");
        }
        Ok(())
    };
    let path = &key.pack;
    let t = Instant::now();
    let reused = reuse.is_some();
    let (pack, mut renderer) = match reuse {
        Some(r) => r,
        None => {
            stage(BuildStage::Reading);
            // Far terrain is drawn through the pack's Distant Horizons programs, as Iris does
            // with Distant Horizons: every program sees `DISTANT_HORIZONS` (M8 task 8).
            let env = Environment {
                distant_horizons: world.as_ref().is_some_and(|w| w.far.is_some()),
                ..Environment::default()
            };
            let pack = ShaderPack::open(path, &env)
                .with_context(|| format!("opening {}", path.display()))?
                .with_option_values(&key.options);
            check()?;
            stage(BuildStage::Compiling);
            let assets = world.as_ref().map(|w| &*w.stack);
            let renderer = ShaderPackRenderer::with_assets(gpu, &pack, assets)
                .context("starting the compiler")?;
            log::info!(
                "shader pack {}: {} programs in {:.2} s, {} problems",
                pack.name(),
                renderer.program_names().len(),
                t.elapsed().as_secs_f32(),
                renderer.errors().len()
            );
            (pack, renderer)
        }
    };
    let compile_seconds = if reused {
        0.0
    } else {
        t.elapsed().as_secs_f32()
    };
    let t = Instant::now();
    if let Some(w) = world {
        check()?;
        stage(BuildStage::Geometry);
        let atlas = Atlas::from_array(
            w.assets.textures(),
            gpu.device.limits().max_texture_dimension_2d,
        )
        .context("building the block atlas")?;
        // Stream the kept mesh (ADR 0051) section by section into pack vertices and
        // vertex buffers, so the whole world's pack vertices never sit on the CPU.
        let world_mesh = &w.mesh;
        let origin = world_mesh.origin;
        check()?;
        stage(BuildStage::Uploading);
        let ids = pack.block_ids();
        let entity_ids = pack.entity_ids();
        let builder = geometry::SectionBuilder::new(&w.grid, &atlas, &ids, &entity_ids);
        // A GPU that can't hold the vertices fails the build with a message instead of
        // ending the app (ADR 0020).
        let uploaded = aktis_render::catch_out_of_memory(&gpu.device, || {
            let mut upload = ShaderPackRenderer::begin_world(gpu, world_mesh.origin);
            for (i, section) in world_mesh.sections.iter().enumerate() {
                if i % 1024 == 0 {
                    check()?;
                }
                upload.push(gpu, &builder.section(section, world_mesh.origin));
            }
            renderer.finish_world(gpu, upload, &atlas);
            anyhow::Ok(())
        });
        match uploaded {
            Ok(result) => result?,
            Err(e) => {
                renderer.clear_world();
                anyhow::bail!("the GPU can't hold this world's shader-pack geometry ({e})");
            }
        }
        // Far terrain for the pack's dh_* programs (packs without them show none).
        if let (Some(far), true) = (&w.far, renderer.has_dh_programs()) {
            check()?;
            let t = Instant::now();
            let far_mesh = pack_far_mesh(far, &w.grid, &w.assets, origin);
            let distance = far.area().far_radius as f32 * 16.0;
            if let Err(e) = aktis_render::catch_out_of_memory(&gpu.device, || {
                let sel = w.grid.selection();
                renderer.upload_far(gpu, origin, &far_mesh, distance, (sel.min, sel.max))
            }) {
                renderer.clear_far();
                log::error!("shader pack: the GPU can't hold the far terrain ({e})");
            }
            log::info!(
                "shader pack {}: far terrain, {:.1} MiB on the GPU in {:.2} s",
                pack.name(),
                renderer.far_gpu_bytes() as f64 / 1048576.0,
                t.elapsed().as_secs_f32()
            );
        }
        renderer.set_celestial(gpu, &w.celestial);
        if reused {
            renderer.reload_resource_textures(gpu, &w.stack);
        }
        log::info!(
            "shader pack {}: world geometry in {:.2} s",
            pack.name(),
            t.elapsed().as_secs_f32()
        );
    }
    let menu_lang = crate::strings::lang();
    let menu = pack.menu_for(menu_lang.minecraft_code());
    Ok(Built {
        key,
        pack,
        menu,
        menu_lang,
        renderer,
        compile_seconds,
        world_seconds: t.elapsed().as_secs_f32(),
    })
}

/// Far terrain for a pack's `dh_*` programs, positions relative to `origin` (the detail
/// mesh's). It covers the detail area too, from `grid`, as Distant Horizons covers the
/// loaded chunks (packs hide the detail terrain past `far` and the far terrain within it).
pub fn pack_far_mesh(
    far: &aktis_world::lod::FarTerrain,
    grid: &BlockGrid,
    assets: &MeshAssets,
    origin: glam::IVec3,
) -> geometry::FarPackMesh {
    let palette = aktis_render::lod::LodPalette::build_for(assets, grid.states());
    let far_all = far.with_detail_area(grid);
    geometry::FarPackMesh::build(
        &aktis_render::lod::mesh_far(&far_all, &palette),
        grid.states(),
        origin,
    )
}

/// Builds `pack` with `options` for `world` on the calling thread and puts it into `engine`
/// (tests and benchmarks; the app builds on a worker with [`ShaderPacks::sync`]; `aktis
/// render`).
pub fn build_now(
    gpu: &GpuContext,
    engine: &mut ShaderPackEngine,
    pack: &Path,
    options: &OptionValues,
    world: Arc<PackWorld>,
) -> anyhow::Result<()> {
    let grid = Arc::clone(&world.grid);
    let distance = world.render_distance;
    let biomes = world.assets.biomes().cloned();
    let source = world.prop_source();
    let built = build(
        gpu,
        BuildKey {
            pack: pack.to_path_buf(),
            options: options.clone(),
            world: Some(0),
        },
        Some(world),
        None,
        &AtomicBool::new(false),
        |_| {},
    )?;
    engine.set_renderer(Some(built.renderer));
    engine.set_world(Some(grid), distance);
    engine.set_biomes(biomes);
    engine.set_prop_source(Some(source));
    Ok(())
}

/// What the Render panel shows about the build.
#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    /// No pack chosen.
    NoPack,
    /// A build is running: its step and the pack's name.
    Working(BuildStage, String),
    /// Ready: pack name, programs built, compile and geometry seconds.
    Ready {
        /// Pack file or folder name.
        name: String,
        /// Programs in the frame.
        programs: usize,
        /// Seconds compiling (0 when reused).
        compile_seconds: f32,
        /// Seconds building and uploading the world's geometry.
        world_seconds: f32,
        /// The world has far terrain: `Some(true)` when the pack draws it, `Some(false)` when
        /// it has no Distant Horizons programs; `None` without far terrain.
        far: Option<bool>,
    },
    /// The build failed.
    Failed(String),
}

/// The shader-pack engine, its build and its status.
#[derive(Default)]
pub struct ShaderPacks {
    /// The engine the viewport renders with once a pack is built.
    pub engine: ShaderPackEngine,
    /// What the engine's renderer was built for, and the pack it came from.
    built: Option<(BuildKey, ShaderPack, f32, f32, OptionMenu)>,
    /// The UI language the built menu's labels are in.
    menu_lang: Lang,
    task: Option<BuildTask>,
    /// A failed build (not retried until the pack or world changes, or Reload).
    failed: Option<(BuildKey, String)>,
    /// The next build compiles again even if the pack was built (Reload).
    force: bool,
    /// The world being built for has far terrain (M8 task 8).
    world_has_far: bool,
}

impl ShaderPacks {
    /// Makes the engine match `pack` with its option values and `world` (with its
    /// version), starting a background build when they changed. Call every frame while the
    /// Shader Pack engine is selected. `wake` requests a repaint when the build moves on.
    pub fn sync(
        &mut self,
        gpu: &GpuContext,
        pack: Option<(&Path, &OptionValues)>,
        world: Option<(u64, &Arc<PackWorld>)>,
        wake: impl Fn() + Send + 'static,
    ) {
        let Some((path, options)) = pack else {
            self.task = None;
            self.failed = None;
            if self.built.take().is_some() {
                self.engine.set_renderer(None);
            }
            return;
        };
        let key = BuildKey {
            pack: path.to_path_buf(),
            options: options.clone(),
            world: world.map(|(v, _)| v),
        };
        let up_to_date = !self.force
            && (self.built.as_ref().is_some_and(|b| b.0 == key)
                || self.task.as_ref().is_some_and(|t| t.key == key)
                || self.failed.as_ref().is_some_and(|f| f.0 == key));
        if up_to_date {
            return;
        }
        // Reuse the compiled pack when only the world changed and it needs no other
        // `DISTANT_HORIZONS` (defined while the world has far terrain, M8 task 8). New
        // option values compile again (M19 task 1).
        let far = world.is_some_and(|(_, w)| w.far.is_some());
        self.world_has_far = far;
        let reuse = match self.built.take() {
            Some((old, pack, ..))
                if old.pack == key.pack
                    && old.options == key.options
                    && !self.force
                    && pack.macros().contains_key("DISTANT_HORIZONS") == far =>
            {
                self.engine.take_renderer().map(|r| (pack, r))
            }
            Some(_) => {
                self.engine.set_renderer(None);
                None
            }
            None => None,
        };
        self.force = false;
        self.failed = None;
        log::info!(
            "shader pack: building {}{}",
            pack_name(path),
            if reuse.is_some() {
                " (reusing the compiled programs)"
            } else {
                ""
            }
        );
        // Replacing a running task drops (cancels) it.
        self.task = Some(BuildTask::spawn(
            gpu.clone(),
            key,
            world.map(|(_, w)| Arc::clone(w)),
            reuse,
            wake,
        ));
    }

    /// Picks up a finished build. `world` (with its version) gives the engine its grid and
    /// view distance. Returns true when the engine changed (the viewport should render
    /// again).
    pub fn poll(&mut self, world: Option<(u64, &Arc<PackWorld>)>) -> bool {
        let Some(task) = &mut self.task else {
            return false;
        };
        let Some(result) = task.poll() else {
            return false;
        };
        let key = task.key.clone();
        self.task = None;
        match result {
            Ok(b) => {
                self.engine.set_renderer(Some(b.renderer));
                match world {
                    Some((version, w)) if b.key.world == Some(version) => {
                        self.engine
                            .set_world(Some(Arc::clone(&w.grid)), w.render_distance);
                        self.engine.set_biomes(w.assets.biomes().cloned());
                        self.engine.set_prop_source(Some(w.prop_source()));
                    }
                    _ => {
                        self.engine.set_world(None, 128.0);
                        self.engine.set_biomes(None);
                        self.engine.set_prop_source(None);
                    }
                }
                self.built = Some((b.key, b.pack, b.compile_seconds, b.world_seconds, b.menu));
                self.menu_lang = b.menu_lang;
            }
            Err(e) => self.failed = Some((key, format!("{e:#}"))),
        }
        true
    }

    /// Frees the world's pack geometry while another engine is in use (ADR 0020): a running
    /// build is cancelled and the built renderer drops its vertex buffers but keeps its
    /// compiled programs, so the next [`Self::sync`] only rebuilds the geometry.
    pub fn release_world(&mut self) {
        self.task = None;
        let Some(built) = &mut self.built else {
            return;
        };
        if built.0.world.is_none() {
            return;
        }
        built.0.world = None;
        if let Some(mut renderer) = self.engine.take_renderer() {
            renderer.clear_world();
            self.engine.set_renderer(Some(renderer));
        }
        self.engine.set_world(None, 128.0);
        self.engine.set_biomes(None);
        self.engine.set_prop_source(None);
        log::info!("shader pack: world geometry freed while another engine is in use");
    }

    /// Whether a build is running (a live reload then rebuilds the world whole).
    pub fn building(&self) -> bool {
        self.task.is_some()
    }

    /// Whether the built renderer holds world version `version`'s geometry and draws far
    /// terrain through the pack's Distant Horizons programs.
    pub fn renders_far(&self, version: u64) -> bool {
        self.holds_world(version) && self.engine.renderer().is_some_and(|r| r.has_dh_programs())
    }

    fn holds_world(&self, version: u64) -> bool {
        self.built
            .as_ref()
            .is_some_and(|b| b.0.world == Some(version))
    }

    /// Replaces the pack geometry of chunk columns `chunks` with their sections of `w`'s
    /// mesh, and the far terrain with `far` when given (a live reload, M22 task 5; ADR
    /// 0051). Does nothing when the renderer doesn't hold world version `version`.
    pub fn update_world(
        &mut self,
        gpu: &GpuContext,
        version: u64,
        w: &PackWorld,
        chunks: &HashSet<IVec2>,
        far: Option<&geometry::FarPackMesh>,
    ) {
        if !self.holds_world(version) {
            return;
        }
        let Some((_, pack, ..)) = &self.built else {
            return;
        };
        let ids = pack.block_ids();
        let Some(renderer) = self.engine.renderer() else {
            return;
        };
        let Some(atlas) = renderer.atlas_layout() else {
            return;
        };
        let origin = w.mesh.origin;
        let builder = geometry::SectionBuilder::new(&w.grid, atlas, &ids, renderer.entity_ids());
        let mut sorted: Vec<IVec2> = chunks.iter().copied().collect();
        sorted.sort_by_key(|c| (c.y, c.x));
        let sections: Vec<_> = sorted
            .into_iter()
            .map(|c| {
                let built = w.mesh.chunk(c).iter().map(|s| builder.section(s, origin));
                (c, built.collect())
            })
            .collect();
        drop(builder);
        let renderer = self.engine.renderer_mut().expect("checked above");
        renderer.update_world(gpu, sections);
        if let Some(far_mesh) = far
            && renderer.has_dh_programs()
        {
            let distance = w
                .far
                .as_ref()
                .map_or(0.0, |f| f.area().far_radius as f32 * 16.0);
            let sel = w.grid.selection();
            if let Err(e) = aktis_render::catch_out_of_memory(&gpu.device, || {
                renderer.upload_far(gpu, origin, far_mesh, distance, (sel.min, sel.max))
            }) {
                renderer.clear_far();
                log::error!("shader pack: the GPU can't hold the far terrain ({e})");
            }
        }
        self.engine
            .set_world(Some(Arc::clone(&w.grid)), w.render_distance);
        // A moved selection (M22 task 1) brings new assets.
        self.engine.set_biomes(w.assets.biomes().cloned());
        self.engine.set_prop_source(Some(w.prop_source()));
    }

    /// Gives the renderer `w`'s grown texture array as its atlas, keeping the pack
    /// geometry (M22 task 2): the atlas keeps the old grid while the new layers fit its
    /// empty tiles. When they don't, the world geometry is released and built again on
    /// the next [`Self::sync`]. Does nothing when the renderer doesn't hold world version
    /// `version`.
    pub fn set_textures(&mut self, gpu: &GpuContext, version: u64, w: &PackWorld) {
        if !self.holds_world(version) {
            return;
        }
        let Some(renderer) = self.engine.renderer_mut() else {
            return;
        };
        let max = gpu.device.limits().max_texture_dimension_2d;
        let grown = renderer
            .atlas_layout()
            .and_then(|old| Atlas::grown(w.assets.textures(), old, max));
        match grown {
            Some(atlas) => renderer.set_atlas(gpu, &atlas),
            None => {
                log::info!("shader pack: the grown textures need a new atlas; rebuilding");
                self.release_world();
            }
        }
    }

    /// Compiles the chosen pack again on the next [`Self::sync`] (after editing its files).
    pub fn reload(&mut self) {
        self.force = true;
    }

    /// What to show about the build.
    pub fn status(&self) -> Status {
        if let Some(t) = &self.task {
            return Status::Working(t.stage, pack_name(&t.key.pack));
        }
        if let Some((_, e)) = &self.failed {
            return Status::Failed(e.clone());
        }
        match (&self.built, self.engine.renderer()) {
            (Some((key, _, compile, world, _)), Some(r)) => Status::Ready {
                name: pack_name(&key.pack),
                programs: r.program_names().len(),
                compile_seconds: *compile,
                world_seconds: *world,
                far: self.world_has_far.then(|| r.has_dh_programs()),
            },
            _ => Status::NoPack,
        }
    }

    /// Problems the pack reported (failed programs, unsupported passes).
    pub fn errors(&self) -> &[String] {
        self.engine.renderer().map_or(&[], |r| r.errors())
    }

    /// Whether the engine holds `pack` with `options` built for world version
    /// `world_version`: `Some(Ok)` when ready, `Some(Err)` when that build failed, `None`
    /// while it isn't there yet (the render queue waits on this).
    pub fn ready_for(
        &self,
        pack: &Path,
        options: &OptionValues,
        world_version: u64,
    ) -> Option<Result<(), String>> {
        let key = BuildKey {
            pack: pack.to_path_buf(),
            options: options.clone(),
            world: Some(world_version),
        };
        if self.built.as_ref().is_some_and(|b| b.0 == key) && self.engine.is_ready() {
            return Some(Ok(()));
        }
        match &self.failed {
            Some((k, e)) if *k == key => Some(Err(e.clone())),
            _ => None,
        }
    }

    /// The built pack's name.
    pub fn built_name(&self) -> Option<String> {
        self.built.as_ref().map(|b| pack_name(&b.0.pack))
    }

    /// Labels the built pack's option menu in `lang` when it's in another language (M23
    /// task 5): the pack's lang file for that language, falling back to `en_us.lang`.
    pub fn relabel_menu(&mut self, lang: Lang) {
        if self.menu_lang == lang {
            return;
        }
        self.menu_lang = lang;
        if let Some(b) = &mut self.built {
            b.4 = b.1.menu_for(lang.minecraft_code());
        }
    }

    /// The last pack built from `path` and its option menu, whatever its option values or
    /// world; `None` before one is built.
    pub fn built_pack(&self, path: &Path) -> Option<(&ShaderPack, &OptionMenu)> {
        self.built
            .as_ref()
            .filter(|b| b.0.pack == path)
            .map(|b| (&b.1, &b.4))
    }
}

/// What the Render panel's shader-pack section asks the app to do.
#[derive(Debug, Default)]
pub struct PanelAction {
    /// Compile the pack again.
    pub reload: bool,
    /// Open or close the pack options panel.
    pub toggle_options: bool,
}

/// The Options row of the shader-pack section: how many options differ from the pack's
/// defaults, and whether the options panel is open.
#[derive(Debug, Clone, Copy)]
pub struct OptionsRow {
    /// Options changed in this project.
    pub changed: usize,
    /// The options panel is open.
    pub open: bool,
}

/// Draws the shader-pack section: pack picker, Add pack…, Rescan, Reload, Options, status
/// and errors. `found` is the instance's `shaderpacks/` contents (`None` without an
/// instance); Rescan clears it so the caller lists the folder again. `options` is `None`
/// while no pack is chosen.
pub fn ui(
    ui: &mut egui::Ui,
    choice: &mut ShaderPackChoice,
    found: &mut Option<Vec<PathBuf>>,
    override_pack: Option<&Path>,
    options: Option<OptionsRow>,
    status: &Status,
    errors: &[String],
) -> PanelAction {
    let mut action = PanelAction::default();
    if let Some(p) = override_pack {
        theme::row(ui, tr().pack, |ui| {
            ui.label(pack_name(p))
                .on_hover_text(fill(tr().path_from_command_line, &[("path", &p.display())]))
        });
    } else {
        let available = choice.available(found.as_deref().unwrap_or_default());
        let current = choice
            .selected
            .as_deref()
            .map_or_else(|| tr().none.to_owned(), pack_name);
        let mut forget = None;
        theme::row(ui, tr().pack, |ui| {
            egui::ComboBox::from_id_salt("shader_pack")
                .selected_text(current)
                .width(ui.available_width())
                .truncate()
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut choice.selected, None, tr().none);
                    for p in &available {
                        ui.horizontal(|ui| {
                            ui.selectable_value(
                                &mut choice.selected,
                                Some(p.clone()),
                                pack_name(p),
                            )
                            .on_hover_text(p.display().to_string());
                            if choice.added.contains(p)
                                && ui.small_button("✕").on_hover_text(tr().forget).clicked()
                            {
                                forget = Some(p.clone());
                            }
                        });
                    }
                });
        });
        if let Some(p) = forget {
            choice.forget(&p);
        }
        if available.is_empty() {
            theme::row(ui, "", |ui| {
                ui.weak(if found.is_some() {
                    tr().no_packs_in_shaderpacks
                } else {
                    tr().no_instance
                })
            });
        }
        theme::row(ui, "", |ui| {
            ui.menu_button(tr().add, |ui| {
                let picked = if ui.button(tr().zip_file_dots).clicked() {
                    rfd::FileDialog::new()
                        .set_title(tr().shader_pack)
                        .add_filter(tr().shader_pack, &["zip"])
                        .pick_file()
                } else if ui.button(tr().folder_dots).clicked() {
                    rfd::FileDialog::new()
                        .set_title(tr().shader_pack_folder)
                        .pick_folder()
                } else {
                    None
                };
                if let Some(p) = picked {
                    choice.add(p);
                    ui.close();
                }
            });
            if ui.button(tr().rescan).clicked() {
                *found = None;
            }
            let has_pack = choice.selected.is_some();
            if ui
                .add_enabled(has_pack, egui::Button::new(tr().reload))
                .on_hover_text(tr().compile_again)
                .clicked()
            {
                action.reload = true;
            }
        });
    }
    if override_pack.is_some()
        && theme::row(ui, "", |ui| ui.button(tr().reload))
            .inner
            .on_hover_text(tr().compile_again)
            .clicked()
    {
        action.reload = true;
    }
    if let Some(o) = options {
        theme::row(ui, tr().options, |ui| {
            let text = match o.changed {
                0 => tr().defaults.to_owned(),
                1 => tr().n_1_changed.to_owned(),
                n => fill(tr().changed, &[("n", &n)]),
            };
            if ui.selectable_label(o.open, text).clicked() {
                action.toggle_options = true;
            }
        });
    }
    match status {
        Status::NoPack => {}
        Status::Working(stage, name) => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(format!("{} {name}", stage.label()));
            });
        }
        Status::Ready {
            programs,
            compile_seconds,
            world_seconds,
            far,
            ..
        } => {
            let mut s = fill(tr().programs, &[("programs", &programs)]);
            if *compile_seconds > 0.0 {
                s.push_str(&format!(" · {compile_seconds:.1} s"));
            }
            if *world_seconds > 0.0 {
                s.push_str(&fill(
                    tr().sp_world_s,
                    &[("world_seconds", &format!("{:.1}", world_seconds))],
                ));
            }
            ui.weak(s);
            match far {
                Some(true) => {
                    ui.weak(tr().far_terrain_distant_horizons);
                }
                Some(false) => {
                    theme::warn(ui, tr().no_far_terrain_no_distant_horizons);
                }
                None => {}
            }
        }
        Status::Failed(e) => {
            theme::error(ui, e);
        }
    }
    if !errors.is_empty() {
        egui::CollapsingHeader::new(
            egui::RichText::new(fill(tr().problems, &[("errors", &errors.len())]))
                .color(theme::WARN),
        )
        .id_salt("shader pack problems")
        .show(ui, |ui| {
            for e in errors {
                ui.label(egui::RichText::new(e).small().monospace());
            }
        });
    }
    action
}

/// Suggested file name for a shader-pack image: `<world> <pack>.png` (the pack's file name
/// without `.zip`), file-safe.
pub fn image_name(world: &str, pack: &str) -> String {
    let pack = pack
        .strip_suffix(".zip")
        .or_else(|| pack.strip_suffix(".ZIP"))
        .unwrap_or(pack);
    let safe = |s: &str| -> String {
        s.trim()
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || matches!(c, '-' | '_' | ' ' | '.') {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    };
    let world = match safe(world) {
        w if w.trim().is_empty() => "aktis".to_owned(),
        w => w,
    };
    format!("{world} {}.png", safe(pack))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn choice_lists_found_and_added() {
        let mut c = ShaderPackChoice::default();
        c.add(p("/x/Zeta.zip"));
        assert_eq!(c.selected, Some(p("/x/Zeta.zip")));
        let found = [p("/s/beta"), p("/s/Alpha.zip"), p("/x/Zeta.zip")];
        assert_eq!(
            c.available(&found),
            [p("/s/Alpha.zip"), p("/s/beta"), p("/x/Zeta.zip")]
        );
        c.forget(&p("/x/Zeta.zip"));
        assert_eq!(c.selected, None);
        assert!(c.added.is_empty());
    }

    #[test]
    fn choice_round_trips_and_tolerates_missing_fields() {
        let mut saved = SavedShaderPacks::new();
        saved.entry(p("/game")).or_default().add(p("/x/BSL.zip"));
        let json = serde_json::to_string(&saved).unwrap();
        assert_eq!(
            serde_json::from_str::<SavedShaderPacks>(&json).unwrap(),
            saved
        );
        assert_eq!(
            serde_json::from_str::<ShaderPackChoice>("{}").unwrap(),
            ShaderPackChoice::default()
        );
    }

    #[test]
    fn image_names_drop_zip_and_stay_file_safe() {
        assert_eq!(
            image_name("Test", "BSL_v10.1.8.zip"),
            "Test BSL_v10.1.8.png"
        );
        assert_eq!(image_name("a/b", "My Pack"), "a_b My Pack.png");
        assert_eq!(image_name(" ", "x.ZIP"), "aktis x.png");
    }

    /// Polls until the running build finishes.
    fn finish(s: &mut ShaderPacks, world: Option<(u64, &Arc<PackWorld>)>) {
        for _ in 0..5000 {
            if s.poll(world) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        panic!("build didn't finish");
    }

    #[test]
    fn released_geometry_is_rebuilt_without_compiling_again() {
        use eframe::egui_wgpu::wgpu;
        let _turn = crate::gpu_turn::take();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .unwrap();
        let gpu = GpuContext { device, queue };
        let t = crate::loader::tests::Temp::new("sp-release");
        // A pack with only `final` still gets the world's vertex buffers.
        t.write(
            "pack/shaders/final.vsh",
            "#version 120\nvoid main() { gl_Position = ftransform(); }\n",
        );
        t.write(
            "pack/shaders/final.fsh",
            "#version 120\n//#define DIM // Dim\nvoid main() {\n#ifdef DIM\n\
             gl_FragColor = vec4(0.5);\n#else\ngl_FragColor = vec4(1.0);\n#endif\n}\n",
        );
        let pack = t.0.join("pack");
        let world = crate::loader::tests::pack_world(&t);
        let none = OptionValues::new();
        let mut s = ShaderPacks::default();
        s.sync(&gpu, Some((&pack, &none)), Some((1, &world)), || {});
        finish(&mut s, Some((1, &world)));
        assert_eq!(s.ready_for(&pack, &none, 1), Some(Ok(())));
        let bytes = s.engine.renderer().unwrap().world_gpu_bytes();
        assert!(bytes > 0, "the world's vertices are on the GPU");

        // Another engine in use: geometry freed, compiled programs kept.
        s.release_world();
        assert_eq!(s.engine.renderer().unwrap().world_gpu_bytes(), 0);
        assert_eq!(s.ready_for(&pack, &none, 1), None);
        assert!(matches!(s.status(), Status::Ready { .. }));
        s.release_world(); // twice is harmless

        // Back to the Shader Pack engine: only the geometry is built again.
        s.sync(&gpu, Some((&pack, &none)), Some((1, &world)), || {});
        finish(&mut s, Some((1, &world)));
        assert_eq!(s.ready_for(&pack, &none, 1), Some(Ok(())));
        assert_eq!(s.engine.renderer().unwrap().world_gpu_bytes(), bytes);
        match s.status() {
            Status::Ready {
                compile_seconds, ..
            } => assert_eq!(compile_seconds, 0.0, "the compiled pack was reused"),
            other => panic!("{other:?}"),
        }

        // A changed option compiles the pack again with the new value (M19 task 1).
        let dim: OptionValues = [("DIM".to_owned(), "true".to_owned())].into();
        s.sync(&gpu, Some((&pack, &dim)), Some((1, &world)), || {});
        assert!(matches!(s.status(), Status::Working(..)));
        finish(&mut s, Some((1, &world)));
        assert_eq!(s.ready_for(&pack, &dim, 1), Some(Ok(())));
        assert_eq!(s.ready_for(&pack, &none, 1), None);
        assert_eq!(s.built_pack(&pack).unwrap().0.option_values(), &dim);
        match s.status() {
            Status::Ready {
                compile_seconds, ..
            } => assert!(compile_seconds > 0.0, "compiled again"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn without_a_pack_nothing_builds() {
        let mut s = ShaderPacks::default();
        assert_eq!(s.status(), Status::NoPack);
        assert!(!s.poll(None));
        assert!(s.errors().is_empty() && s.built_name().is_none());
    }
}
