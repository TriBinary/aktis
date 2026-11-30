//! Background world loading: read the selection, build block assets and mesh it on a worker
//! thread so the UI stays responsive. The GPU upload happens on the UI thread afterwards.
//!
//! A load can reuse the block grid of the world on screen ([`Reuse`]): then reading chunks is
//! skipped and only assets, meshes and the quad grid are rebuilt (Apply in the Resource Packs
//! section).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant;

use aktis_assets::AssetStack;
use aktis_pt::accel::QuadGrid;
use aktis_render::mesh::{MeshAssets, WorldMesh, mesh_entities, mesh_world};
use aktis_sp::sky::CelestialTextures;
use aktis_world::{BlockGrid, Dimension, Entity, Selection, World};
use anyhow::Context;
use glam::IVec3;

/// What to load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadRequest {
    /// Client jar with the vanilla assets.
    pub jar: PathBuf,
    /// Resource packs (zip or folder) stacked on the jar, lowest priority first.
    pub packs: Vec<PathBuf>,
    /// Largest texture layer size in pixels.
    pub max_texture_size: u32,
    /// Save folder.
    pub world: PathBuf,
    /// Chunk radius around the centre.
    pub radius: i32,
    /// Selection centre (block x, z); `None` = world spawn.
    pub center: Option<(i32, i32)>,
    /// Lowest block row to load.
    pub min_y: i32,
    /// Highest block row to load.
    pub max_y: i32,
}

impl LoadRequest {
    /// Whether `other` reads the same blocks (world and selection), so its block grid can be
    /// reused; jar and packs may differ.
    pub fn same_blocks(&self, other: &Self) -> bool {
        (
            &self.world,
            self.radius,
            self.center,
            self.min_y,
            self.max_y,
        ) == (
            &other.world,
            other.radius,
            other.center,
            other.min_y,
            other.max_y,
        )
    }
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
    /// The selection's drawable entities (paintings, item frames, displays).
    pub entities: Arc<Vec<Entity>>,
}

/// A loaded, meshed world ready for upload.
pub struct LoadedWorld {
    /// World name from `level.dat`.
    pub name: String,
    /// Centre of the selection (block position; y = spawn height or 64).
    pub center: IVec3,
    /// The selection's blocks (keep them to rebuild with other packs).
    pub grid: Arc<BlockGrid>,
    /// The selection's drawable entities (kept with the blocks).
    pub entities: Arc<Vec<Entity>>,
    /// The blocks came from a [`Reuse`] instead of the save.
    pub reused: bool,
    /// The meshed selection.
    pub mesh: WorldMesh,
    /// The mesh's quads sorted for the path tracer.
    pub quad_grid: QuadGrid,
    /// Block assets (owns the texture array to upload).
    pub assets: MeshAssets,
    /// Sun and moon textures for shader packs (from the jar and resource packs).
    pub celestial: CelestialTextures,
    /// Resource packs actually used (some may have been left out, see `pack_warnings`).
    pub packs_used: usize,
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
    /// the save (the caller checks [`LoadRequest::same_blocks`]). `wake` is called after every
    /// progress message (use it to request a repaint).
    pub fn spawn(
        request: LoadRequest,
        reuse: Option<Reuse>,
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
                let result = load(&request, reuse, &cancelled, |stage| {
                    send(Message::Stage(stage))
                })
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

fn load(
    req: &LoadRequest,
    reuse: Option<Reuse>,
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
        None => read_blocks(req, &mut stage)?,
    };
    let chunks_ms = start.elapsed().as_secs_f64() * 1e3;
    let grid = blocks.grid;
    let entities = blocks.entities;

    check()?;
    stage(LoadStage::Assets);
    let t = Instant::now();
    let (stack, warnings) = AssetStack::open(&req.jar, &req.packs)
        .with_context(|| format!("opening client jar {}", req.jar.display()))?;
    let packs_used = stack.by_priority().count() - 1;
    let assets =
        MeshAssets::build_with_entities(&stack, grid.states(), &entities, req.max_texture_size);
    if !assets.unknown_blocks().is_empty() {
        log::warn!(
            "{} block states have no model: {:?}",
            assets.unknown_blocks().len(),
            assets.unknown_blocks()
        );
    }
    let celestial = CelestialTextures::load(&stack);
    let assets_ms = t.elapsed().as_secs_f64() * 1e3;

    check()?;
    stage(LoadStage::Meshing);
    let t = Instant::now();
    let mut mesh = mesh_world(&grid, &assets);
    mesh_entities(&entities, &assets, &mut mesh);
    let mesh_ms = t.elapsed().as_secs_f64() * 1e3;

    check()?;
    stage(LoadStage::Grid);
    let t = Instant::now();
    let quad_grid = QuadGrid::build(&mesh);
    let grid_ms = t.elapsed().as_secs_f64() * 1e3;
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
        reused,
        mesh,
        quad_grid,
        assets,
        celestial,
        packs_used,
        pack_warnings: warnings.iter().map(ToString::to_string).collect(),
        seconds: start.elapsed().as_secs_f32(),
    })
}

/// Opens the save and reads the request's selection.
fn read_blocks(req: &LoadRequest, stage: &mut impl FnMut(LoadStage)) -> anyhow::Result<Reuse> {
    let world = World::open(&req.world)
        .with_context(|| format!("opening world {}", req.world.display()))?;
    let info = world.info();
    let spawn = info.spawn.unwrap_or(IVec3::new(0, 64, 0));
    let center = match req.center {
        Some((x, z)) => IVec3::new(x, spawn.y, z),
        None => spawn,
    };
    let selection = Selection::around(center, req.radius, req.min_y, req.max_y);
    let mut last = Instant::now();
    let (grid, stats) = world
        .load(Dimension::Overworld, &selection, |done, total| {
            if done == total || last.elapsed().as_millis() > 50 {
                last = Instant::now();
                stage(LoadStage::Chunks(done, total));
            }
        })
        .context("reading chunks")?;
    log::info!(
        "loaded {} chunks ({} missing, {} not generated, {} failed)",
        stats.loaded,
        stats.missing,
        stats.not_full,
        stats.failed
    );
    // Entities are optional: a broken entity folder only loses entities.
    let entities = match world.load_entities(Dimension::Overworld, &selection) {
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
    Ok(Reuse {
        name: info.name.clone(),
        center,
        grid: Arc::new(grid),
        entities: Arc::new(entities),
    })
}

#[cfg(test)]
mod bench;

#[cfg(test)]
mod tests {
    use super::*;
    use aktis_world::BlockState;
    use std::path::Path;

    /// Unique, self-cleaning temp folder.
    struct Temp(PathBuf);

    impl Temp {
        fn new(tag: &str) -> Self {
            use std::sync::atomic::AtomicU32;
            static N: AtomicU32 = AtomicU32::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let p =
                std::env::temp_dir().join(format!("aktis-loader-{tag}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }

        fn write(&self, rel: &str, data: &str) {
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
    fn jar(t: &Temp) -> PathBuf {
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

    /// Two stacked stone blocks.
    fn blocks() -> Reuse {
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
        }
    }

    fn request(jar: &Path, packs: Vec<PathBuf>) -> LoadRequest {
        LoadRequest {
            jar: jar.to_path_buf(),
            packs,
            max_texture_size: aktis_assets::DEFAULT_MAX_TEXTURE_SIZE,
            // Never opened when blocks are reused: loading it would fail.
            world: PathBuf::from("/no/such/save"),
            radius: 0,
            center: Some((0, 0)),
            min_y: -8,
            max_y: 23,
        }
    }

    fn run(req: LoadRequest, reuse: Option<Reuse>) -> anyhow::Result<Box<LoadedWorld>> {
        let mut task = LoadTask::spawn(req, reuse, || {});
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

    #[test]
    fn same_blocks_ignores_jar_and_packs() {
        let a = request(Path::new("/a.jar"), vec![]);
        let mut b = request(Path::new("/b.jar"), vec![PathBuf::from("/p.zip")]);
        assert!(a.same_blocks(&b));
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
        assert_eq!(vanilla.mesh.stats.quads, 10);

        // Apply a pack on the reused blocks: matches meshing those blocks with the pack
        // from scratch (no state from the first build leaks in).
        let packed = run(request(&jar, vec![slab.clone()]), Some(blocks.clone())).unwrap();
        let (stack, _) = AssetStack::open(&jar, &[slab]).unwrap();
        let direct_assets = MeshAssets::build(&stack, blocks.grid.states());
        let direct = mesh_world(&blocks.grid, &direct_assets);
        assert!(same_mesh(&packed.mesh, &direct));
        assert_eq!(packed.packs_used, 1);
        // Two slabs with a top and a bottom face each: a slab's top isn't a full face, so it
        // doesn't hide the bottom of the slab above.
        assert_eq!(packed.mesh.stats.quads, 4);
        assert!(!same_mesh(&packed.mesh, &vanilla.mesh));
        assert_eq!(packed.quad_grid.stats().quads, 4);

        // Back to vanilla: identical to the first build.
        let again = run(request(&jar, vec![]), Some(blocks)).unwrap();
        assert!(same_mesh(&again.mesh, &vanilla.mesh));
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
            packs: Vec::new(),
            max_texture_size: aktis_assets::DEFAULT_MAX_TEXTURE_SIZE,
            world: world.into(),
            radius,
            center: None,
            min_y: -64,
            max_y: 319,
        };
        let full = run(req.clone(), None).unwrap();
        let blocks = Reuse {
            name: full.name.clone(),
            center: full.center,
            grid: Arc::clone(&full.grid),
            entities: Arc::clone(&full.entities),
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
            full.mesh.stats.quads,
            packs.len(),
            rebuilt.seconds,
            rebuilt.mesh.stats.quads,
            rebuilt.pack_warnings
        );
        if packs.is_empty() {
            assert!(same_mesh(&full.mesh, &rebuilt.mesh));
        }
    }
}
