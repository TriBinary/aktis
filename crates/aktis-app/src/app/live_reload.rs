//! Live reload (M10 task 7, `[world] watch`): every 2 s the region files of the detail area
//! are checked; chunks the game saved again are read into a copy of the loaded blocks on a
//! worker thread, and the world is rebuilt from those blocks like Apply (no other chunk is
//! read; far terrain isn't refreshed). Paused while a load, a video render or the queue runs.
//!
//! A structure file (M18 task 4) is watched by its modification time instead: when it
//! changes, the whole file is loaded again, keeping the camera.

use crate::strings::{fill, tr};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use aktis_world::{BlockGrid, Dimension, RegionWatcher, World};

use super::*;

/// How often region files are checked.
const POLL: Duration = Duration::from_secs(2);

/// What is watched.
enum Watched {
    /// A save's region files.
    Save {
        world: Arc<World>,
        watcher: RegionWatcher,
    },
    /// A structure file, by its modification time when loaded.
    Structure(Option<std::time::SystemTime>),
}

/// Watching the loaded world.
pub(super) struct LiveReload {
    /// The world version watched (a new load starts a new watcher).
    version: u64,
    watched: Watched,
    next_poll: Instant,
    /// Reading changed chunks: the new blocks and how many chunks were read.
    task: Option<JoinHandle<anyhow::Result<(BlockGrid, usize)>>>,
}

impl AktisApp {
    /// Runs live reload for this frame (see the module docs).
    pub(in crate::app) fn live_reload_tick(&mut self, ctx: &egui::Context) {
        let Some(w) = &self.session.world else {
            self.live_reload = None;
            return;
        };
        if !self.project.settings.watch {
            self.live_reload = None;
            return;
        }
        let version = self.session.world_version;
        if self
            .live_reload
            .as_ref()
            .is_none_or(|l| l.version != version)
        {
            if w.request.structure.is_some() {
                log::info!("live reload: watching {}", w.request.world.display());
                self.live_reload = Some(LiveReload {
                    version,
                    watched: Watched::Structure(modified(&w.request.world)),
                    next_poll: Instant::now() + POLL,
                    task: None,
                });
                return;
            }
            let world = match World::open(&w.request.world) {
                Ok(world) => Arc::new(world),
                Err(e) => {
                    log::warn!("live reload: {e}");
                    self.project.settings.watch = false;
                    return;
                }
            };
            let watcher = world.watch(Dimension::Overworld, w.blocks.grid.selection());
            log::info!("live reload: watching {}", watcher.dir().display());
            self.live_reload = Some(LiveReload {
                version,
                watched: Watched::Save { world, watcher },
                next_poll: Instant::now() + POLL,
                task: None,
            });
        }
        let busy = self.session.load.is_some() || self.job_active();
        let live = self.live_reload.as_mut().expect("set above");
        if live.task.as_ref().is_some_and(JoinHandle::is_finished) {
            let result = live.task.take().expect("finished").join();
            match result {
                Ok(Ok((grid, chunks))) if !busy => self.rebuild_from(grid, chunks),
                Ok(Ok(_)) => {} // A load or job started meanwhile: the next poll retries.
                Ok(Err(e)) => {
                    self.error = Some(fill(tr().live_reload, &[("e", &format!("{:#}", e))]))
                }
                Err(_) => log::error!("live reload: worker panicked"),
            }
            return;
        }
        if busy || live.task.is_some() {
            return;
        }
        let now = Instant::now();
        if now < live.next_poll {
            ctx.request_repaint_after(live.next_poll - now);
            return;
        }
        live.next_poll = now + POLL;
        ctx.request_repaint_after(POLL);
        let (world, watcher) = match &mut live.watched {
            Watched::Save { world, watcher } => (world, watcher),
            Watched::Structure(seen) => {
                let now = modified(&w.request.world);
                if now.is_some() && now != *seen {
                    *seen = now;
                    log::info!("live reload: {} changed", w.request.world.display());
                    let (request, from_panel) = (w.request.clone(), w.from_panel);
                    let camera = Some(self.scene.camera.clone());
                    self.start_load(request, from_panel, camera, None);
                }
                return;
            }
        };
        let mut changed = watcher.poll();
        // A chunk set (M18 task 2) reads only its own chunks again.
        if let Some(set) = &w.request.chunks {
            changed.retain(|&c| set.contains(c));
        }
        if changed.is_empty() {
            return;
        }
        log::info!("live reload: {} saved chunks changed", changed.len());
        let grid = Arc::clone(&w.blocks.grid);
        let world = Arc::clone(world);
        let ctx = ctx.clone();
        live.task = Some(std::thread::spawn(move || {
            let mut grid = (*grid).clone();
            let stats = world.reload_chunks(Dimension::Overworld, &mut grid, &changed);
            ctx.request_repaint();
            Ok((grid, stats?.loaded))
        }));
    }

    /// Rebuilds the world on screen from reloaded blocks, keeping the camera and request.
    fn rebuild_from(&mut self, grid: BlockGrid, chunks: usize) {
        let Some(w) = &self.session.world else { return };
        let reuse = Reuse {
            grid: Arc::new(grid),
            ..w.blocks.clone()
        };
        let (request, from_panel, auto_centre) = (w.request.clone(), w.from_panel, w.auto_centre);
        log::info!("live reload: rebuilding with {chunks} chunks read again");
        let camera = Some(self.scene.camera.clone());
        let error = self.error.take();
        self.start_load(request, from_panel, camera, Some(reuse));
        self.error = error;
        if let Some(l) = &mut self.session.load {
            // A re-centred world keeps following the camera.
            l.recentre = auto_centre;
        }
    }
}

/// A file's modification time, if it can be read.
fn modified(path: &std::path::Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}
