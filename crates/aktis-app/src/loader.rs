//! Background world loading: read the selection, build block assets and mesh it on a worker
//! thread so the UI stays responsive. The GPU upload happens on the UI thread afterwards.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant;

use aktis_assets::AssetStack;
use aktis_pt::accel::QuadGrid;
use aktis_render::mesh::{MeshAssets, WorldMesh, mesh_world};
use aktis_world::{Dimension, Selection, World};
use anyhow::Context;
use glam::IVec3;

/// What to load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadRequest {
    /// Client jar with the vanilla assets.
    pub jar: PathBuf,
    /// Resource packs (zip or folder) stacked on the jar, lowest priority first.
    pub packs: Vec<PathBuf>,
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

/// A loaded, meshed world ready for upload.
pub struct LoadedWorld {
    /// World name from `level.dat`.
    pub name: String,
    /// Centre of the selection (block position; y = spawn height or 64).
    pub center: IVec3,
    /// The meshed selection.
    pub mesh: WorldMesh,
    /// The mesh's quads sorted for the path tracer.
    pub quad_grid: QuadGrid,
    /// Block assets (owns the texture array to upload).
    pub assets: MeshAssets,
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
    /// Starts loading on a new thread. `wake` is called after every progress message (use it
    /// to request a repaint).
    pub fn spawn(request: LoadRequest, wake: impl Fn() + Send + 'static) -> Self {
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
                let result =
                    load(&request, &cancelled, |stage| send(Message::Stage(stage))).map(Box::new);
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

    check()?;
    stage(LoadStage::Assets);
    let (stack, warnings) = AssetStack::open(&req.jar, &req.packs)
        .with_context(|| format!("opening client jar {}", req.jar.display()))?;
    let packs_used = stack.by_priority().count() - 1;
    let assets = MeshAssets::build(&stack, grid.states());
    if !assets.unknown_blocks().is_empty() {
        log::warn!(
            "{} block states have no model: {:?}",
            assets.unknown_blocks().len(),
            assets.unknown_blocks()
        );
    }

    check()?;
    stage(LoadStage::Meshing);
    let mesh = mesh_world(&grid, &assets);

    check()?;
    stage(LoadStage::Grid);
    let quad_grid = QuadGrid::build(&mesh);
    Ok(LoadedWorld {
        name: info.name.clone(),
        center,
        mesh,
        quad_grid,
        assets,
        packs_used,
        pack_warnings: warnings.iter().map(ToString::to_string).collect(),
        seconds: start.elapsed().as_secs_f32(),
    })
}
