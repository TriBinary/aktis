//! Background world loading: read the selection, build block assets and mesh it on a worker
//! thread so the UI stays responsive. The GPU upload happens on the UI thread afterwards.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant;

use aktis_assets::{AssetSource, AssetStack};
use aktis_render::mesh::{MeshAssets, WorldMesh, mesh_world};
use aktis_world::{Dimension, Selection, World};
use anyhow::Context;
use glam::IVec3;

/// What to load.
#[derive(Debug, Clone)]
pub struct LoadRequest {
    /// Client jar with the vanilla assets.
    pub jar: PathBuf,
    /// Save folder.
    pub world: PathBuf,
    /// Chunk radius around the centre.
    pub radius: i32,
    /// Selection centre (block x, z); `None` = world spawn.
    pub center: Option<(i32, i32)>,
}

/// A loaded, meshed world ready for upload.
pub struct LoadedWorld {
    /// World name from `level.dat`.
    pub name: String,
    /// Centre of the selection (block position; y = spawn height or 64).
    pub center: IVec3,
    /// The meshed selection.
    pub mesh: WorldMesh,
    /// Block assets (owns the texture array to upload).
    pub assets: MeshAssets,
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

/// A load running on a worker thread.
pub struct LoadTask {
    rx: Receiver<Message>,
    stage: LoadStage,
}

impl LoadTask {
    /// Starts loading on a new thread. `wake` is called after every progress message (use it
    /// to request a repaint).
    pub fn spawn(request: LoadRequest, wake: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = channel();
        std::thread::Builder::new()
            .name("aktis-loader".into())
            .spawn(move || {
                let send = |m: Message| {
                    // The UI may have dropped the task; nothing to do then.
                    let _ = tx.send(m);
                    wake();
                };
                let result = load(&request, |stage| send(Message::Stage(stage))).map(Box::new);
                if let Err(e) = &result {
                    log::error!("loading {} failed: {e:#}", request.world.display());
                }
                send(Message::Done(result));
            })
            .expect("spawn loader thread");
        Self {
            rx,
            stage: LoadStage::Chunks(0, 0),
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

fn load(req: &LoadRequest, mut stage: impl FnMut(LoadStage)) -> anyhow::Result<LoadedWorld> {
    let start = Instant::now();
    let world = World::open(&req.world)
        .with_context(|| format!("opening world {}", req.world.display()))?;
    let info = world.info();
    let spawn = info.spawn.unwrap_or(IVec3::new(0, 64, 0));
    let center = match req.center {
        Some((x, z)) => IVec3::new(x, spawn.y, z),
        None => spawn,
    };
    // Full build height of 1.18+ overworlds (Task 10 makes this configurable).
    let selection = Selection::around(center, req.radius, -64, 319);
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

    stage(LoadStage::Assets);
    let mut stack = AssetStack::new();
    stack
        .push(AssetSource::ClientJar(req.jar.clone()))
        .with_context(|| format!("opening client jar {}", req.jar.display()))?;
    let assets = MeshAssets::build(&stack, grid.states());
    if !assets.unknown_blocks().is_empty() {
        log::warn!(
            "{} block states have no model: {:?}",
            assets.unknown_blocks().len(),
            assets.unknown_blocks()
        );
    }

    stage(LoadStage::Meshing);
    let mesh = mesh_world(&grid, &assets);
    Ok(LoadedWorld {
        name: info.name.clone(),
        center,
        mesh,
        assets,
        seconds: start.elapsed().as_secs_f32(),
    })
}
