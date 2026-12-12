//! Live reload (M10 task 7, `[world] watch`; chunk by chunk since M22 task 5, ADR 0051):
//! every 2 s the region files of the detail area and of the far area are checked. Chunks
//! the game saved again are read into a copy of the loaded blocks (and far terrain) on a
//! worker thread, which also rebuilds the cave mask and re-meshes the changed chunks with
//! the ring of chunks round them. The main thread then swaps those chunks into the kept
//! mesh and each resident engine's pools, so the rest of the world stays as it is.
//!
//! A patch is not safe when a chunk brings a block state or biome the load didn't have
//! (the assets index by id), when block entities in a changed chunk changed (their
//! textures are baked at load), when more than a quarter of the chunks changed, or while
//! engine geometry is being built: the world is then rebuilt from the new blocks like
//! Apply. Paused while a load, a video render or the queue runs.
//!
//! A structure file (M18 task 4) is watched by its modification time instead: when it
//! changes, the whole file is loaded again, keeping the camera.

use crate::strings::{fill, tr};
use std::collections::HashSet;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use aktis_render::lod::FarMesh;
use aktis_render::mesh::{CaveMask, MeshAssets, WorldMesh, chunk_of, mesh_chunks_masked};
use aktis_world::lod::FarTerrain;
use aktis_world::{BlockGrid, Dimension, Entity, RegionWatcher, Selection, World};
use glam::{IVec2, IVec3};

use super::*;

/// How often region files are checked.
const POLL: Duration = Duration::from_secs(2);

/// What is watched.
enum Watched {
    /// A save's region files.
    Save {
        world: Arc<World>,
        watcher: RegionWatcher,
        /// The far area's region files (M22 decision 11), without the detail chunks.
        far: Option<RegionWatcher>,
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
    /// Reading changed chunks and building their geometry.
    task: Option<JoinHandle<anyhow::Result<Reloaded>>>,
}

/// What a reload worker needs, taken from the world on screen.
struct Input {
    world: Arc<World>,
    grid: Arc<BlockGrid>,
    entities: Arc<Vec<Entity>>,
    assets: Arc<MeshAssets>,
    far: Option<Arc<FarTerrain>>,
    /// The kept mesh's origin.
    origin: IVec3,
    /// Saved chunks of the detail area and of the far area.
    near: Vec<(i32, i32)>,
    far_chunks: Vec<(i32, i32)>,
    /// Hide caves is on: the mask is rebuilt from `seed` (the camera's block).
    hide_caves: bool,
    seed: Option<IVec3>,
    /// Far geometry to build: the preview's, the path tracer's, the shader pack's.
    far_for: (bool, bool, bool),
}

/// A reload's result.
enum Reloaded {
    /// The changed chunks' geometry, to swap in.
    Patch(Box<Patch>),
    /// The world is rebuilt whole from these blocks and far terrain (see the module docs).
    Full {
        grid: Box<BlockGrid>,
        read: usize,
        far: Option<Arc<FarTerrain>>,
        why: Why,
    },
}

/// Why a reload rebuilds the world whole (logged).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    /// A chunk brings a block state or biome the load didn't have.
    NewIds,
    /// Block entities in a changed chunk changed.
    BlockEntities,
    /// Hide caves is on but the assets hold no mask to compare with.
    NoCaveMask,
    /// More than a quarter of the loaded chunks changed.
    TooManyChunks,
}

/// Changed chunks, meshed.
struct Patch {
    grid: BlockGrid,
    /// Chunks read again.
    read: usize,
    /// The chunk columns `mesh` replaces: the changed ones and the ring round them.
    chunks: HashSet<IVec2>,
    mesh: WorldMesh,
    /// The new cave mask, with Hide caves.
    mask: Option<Arc<CaveMask>>,
    /// New far terrain and its geometry, when far chunks were read again or the shader
    /// pack's far mesh (which covers the detail area) needs building again.
    far: Option<FarPatch>,
}

/// Far terrain read again, with the geometry of the engines that draw it.
struct FarPatch {
    /// Set when far chunks were read again.
    terrain: Option<Arc<FarTerrain>>,
    preview: Option<FarMesh>,
    path_tracer: Option<aktis_pt::far::FarField>,
    pack: Option<aktis_sp::geometry::FarPackMesh>,
}

/// The chunks that may change in a patch: a quarter of the loaded ones.
fn patch_limit(loaded: usize) -> usize {
    loaded / 4
}

/// Reads the saved chunks and builds what to swap in (runs on a worker thread).
fn reload(i: Input) -> anyhow::Result<Reloaded> {
    let t = Instant::now();
    let old = &*i.grid;
    let mut grid = old.clone();
    let read = if i.near.is_empty() {
        0
    } else {
        i.world
            .reload_chunks(Dimension::Overworld, &mut grid, &i.near)?
            .loaded
    };
    let far = match (&i.far, i.far_chunks.is_empty()) {
        (Some(far), false) => {
            let (states, biomes) = grid.tables_mut();
            let far =
                i.world
                    .reload_far(Dimension::Overworld, far, &i.far_chunks, states, biomes)?;
            Some(Arc::new(far))
        }
        _ => None,
    };
    let full = |grid, why| {
        Ok(Reloaded::Full {
            grid: Box::new(grid),
            read,
            far: far.clone(),
            why,
        })
    };
    if grid.states().len() != old.states().len()
        || grid.biome_map().biomes().len() != old.biome_map().biomes().len()
    {
        return full(grid, Why::NewIds);
    }
    let sel = *grid.selection();
    let changed: HashSet<IVec2> = i
        .near
        .iter()
        .map(|&(x, z)| IVec2::new(x, z))
        .filter(|&c| in_selection(&sel, c))
        .collect();
    if block_entities_in(old, &changed) != block_entities_in(&grid, &changed) {
        return full(grid, Why::BlockEntities);
    }
    // Hide caves: the mask is built again whole, and chunks whose view changed count too.
    let mut remesh = changed.clone();
    let mask = if i.hide_caves {
        let area = i.far.as_deref().map(FarTerrain::area);
        let sides = crate::loader::cave_sides(&sel, area);
        let mask = CaveMask::build(&grid, &i.assets, sides, i.seed);
        match i.assets.cave_mask() {
            Some(old) => remesh.extend(mask.changed_chunks(&old)),
            None => return full(grid, Why::NoCaveMask),
        }
        Some(Arc::new(mask))
    } else {
        None
    };
    let loaded: HashSet<IVec2> = old.sections().map(|(k, _)| chunk_of(k)).collect();
    if remesh.len() > patch_limit(loaded.len().max(changed.len())) {
        return full(grid, Why::TooManyChunks);
    }
    // The ring: a block's faces and an entity's quads reach the next chunk.
    let chunks: HashSet<IVec2> = remesh
        .iter()
        .flat_map(|&c| (-1..=1).flat_map(move |dz| (-1..=1).map(move |dx| c + IVec2::new(dx, dz))))
        .filter(|&c| in_selection(&sel, c))
        .collect();
    let current = i.assets.cave_mask();
    let mask_used = match &mask {
        Some(m) => Some(&**m),
        None => current.as_deref(),
    };
    let mesh = mesh_chunks_masked(&grid, &i.entities, &i.assets, mask_used, i.origin, &chunks);
    // Far geometry: what far chunks changed, and the pack's (it covers the detail area).
    let (for_preview, for_pt, for_pack) = i.far_for;
    let terrain = far.as_ref().or(i.far.as_ref());
    let far_patch = match terrain {
        Some(terrain) if far.is_some() || (for_pack && !changed.is_empty()) => {
            let read_again = far.is_some();
            Some(FarPatch {
                terrain: far.clone(),
                preview: (read_again && for_preview)
                    .then(|| crate::loader::build_far_mesh(Some(terrain), &grid, &i.assets))
                    .flatten(),
                path_tracer: (read_again && for_pt)
                    .then(|| {
                        crate::loader::build_far_field(Some(terrain), &grid, &i.assets, i.origin)
                    })
                    .flatten(),
                pack: for_pack.then(|| {
                    crate::shader_pack::pack_far_mesh(terrain, &grid, &i.assets, i.origin)
                }),
            })
        }
        _ => None,
    };
    log::info!(
        "live reload: {read} chunks read, {} far chunks, {} re-meshed in {:.0} ms",
        i.far_chunks.len(),
        chunks.len(),
        t.elapsed().as_secs_f64() * 1e3
    );
    Ok(Reloaded::Patch(Box::new(Patch {
        grid,
        read,
        chunks,
        mesh,
        mask,
        far: far_patch,
    })))
}

/// Whether chunk column `c` overlaps `sel`.
fn in_selection(sel: &Selection, c: IVec2) -> bool {
    let (lo, hi) = (
        sel.min.div_euclid(IVec3::splat(16)),
        sel.max.div_euclid(IVec3::splat(16)),
    );
    (lo.x..=hi.x).contains(&c.x) && (lo.z..=hi.z).contains(&c.y)
}

/// The block entities of `grid` in chunk columns `chunks`, in position order.
fn block_entities_in<'a>(
    grid: &'a BlockGrid,
    chunks: &HashSet<IVec2>,
) -> Vec<&'a aktis_world::BlockEntity> {
    grid.block_entities()
        .filter(|b| chunks.contains(&IVec2::new(b.pos.x.div_euclid(16), b.pos.z.div_euclid(16))))
        .collect()
}

/// The far area's chunks outside the detail area, as a box for a [`RegionWatcher`]; `None`
/// without far chunks.
fn far_box(far: &FarTerrain) -> Option<Selection> {
    let a = far.area();
    if a.far_radius <= a.detail_radius {
        return None;
    }
    let (cx, cz, r) = (a.center.0, a.center.1, a.far_radius);
    Some(Selection::new(
        IVec3::new((cx - r) * 16, 0, (cz - r) * 16),
        IVec3::new((cx + r + 1) * 16 - 1, 0, (cz + r + 1) * 16 - 1),
    ))
}

impl LiveReload {
    /// Whether a reload worker is running.
    pub(super) fn reloading(&self) -> bool {
        self.task.is_some()
    }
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
            let far = w
                .blocks
                .far
                .as_deref()
                .and_then(far_box)
                .map(|b| world.watch(Dimension::Overworld, &b));
            log::info!("live reload: watching {}", watcher.dir().display());
            self.live_reload = Some(LiveReload {
                version,
                watched: Watched::Save {
                    world,
                    watcher,
                    far,
                },
                next_poll: Instant::now() + POLL,
                task: None,
            });
        }
        let busy = self.session.load.is_some() || self.job_active() || self.moving();
        let live = self.live_reload.as_mut().expect("set above");
        if live.task.as_ref().is_some_and(JoinHandle::is_finished) {
            let result = live.task.take().expect("finished").join();
            match result {
                Ok(Ok(reloaded)) if !busy => self.apply_reload(reloaded),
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
        let (world, watcher, far_watcher) = match &mut live.watched {
            Watched::Save {
                world,
                watcher,
                far,
            } => (world, watcher, far),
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
        let mut near = watcher.poll();
        // A chunk set (M18 task 2) reads only its own chunks again.
        if let Some(set) = &w.request.chunks {
            near.retain(|&c| set.contains(c));
        }
        let mut far_chunks = far_watcher
            .as_mut()
            .map(RegionWatcher::poll)
            .unwrap_or_default();
        if let Some(far) = &w.blocks.far {
            far_chunks.retain(|&(x, z)| !far.in_detail(x, z) && far.area().level(x, z).is_some());
        }
        if near.is_empty() && far_chunks.is_empty() {
            return;
        }
        log::info!(
            "live reload: {} saved chunks and {} far chunks changed",
            near.len(),
            far_chunks.len()
        );
        let pw = &w.pack_world;
        let input = Input {
            world: Arc::clone(world),
            grid: Arc::clone(&w.blocks.grid),
            entities: Arc::clone(&pw.entities),
            assets: Arc::clone(&pw.assets),
            far: w.blocks.far.clone(),
            origin: pw.mesh.origin,
            near,
            far_chunks,
            hide_caves: w.request.look.hide_caves,
            seed: Some(self.scene.camera.position.floor().as_ivec3()),
            far_for: (
                w.resident.preview,
                w.resident.path_tracer,
                self.session.shader_packs.renders_far(version),
            ),
        };
        let ctx = ctx.clone();
        live.task = Some(std::thread::spawn(move || {
            let result = reload(input);
            ctx.request_repaint();
            result
        }));
    }

    /// Swaps a reload's chunks in, or rebuilds the world when that isn't safe.
    fn apply_reload(&mut self, reloaded: Reloaded) {
        let patch = match reloaded {
            Reloaded::Full {
                grid,
                read,
                far,
                why,
            } => {
                log::info!("live reload: rebuilding the world ({why:?})");
                return self.rebuild_from(*grid, read, far);
            }
            Reloaded::Patch(p) => *p,
        };
        let version = self.session.world_version;
        let building = self.session.mesh_task.is_some() || self.session.shader_packs.building();
        let Some(w) = &mut self.session.world else {
            return;
        };
        // Nothing else may hold the kept world while its mesh changes.
        let world = (!building)
            .then(|| Arc::get_mut(&mut w.pack_world))
            .flatten()
            .filter(|pw| Arc::strong_count(&pw.mesh) == 1 && Arc::weak_count(&pw.mesh) == 0);
        let Some(pw) = world else {
            let far = patch.far.and_then(|f| f.terrain);
            log::info!("live reload: rebuilding the world (engine geometry is being built)");
            return self.rebuild_from(patch.grid, patch.read, far);
        };
        let t = Instant::now();
        if patch.mask.is_some() {
            pw.assets.replace_cave_mask(patch.mask);
        }
        let grid = Arc::new(patch.grid);
        pw.grid = Arc::clone(&grid);
        w.blocks.grid = grid;
        let far = patch.far;
        if let Some(terrain) = far.as_ref().and_then(|f| f.terrain.clone()) {
            pw.far = Some(Arc::clone(&terrain));
            w.blocks.far = Some(terrain);
        }
        let mesh = Arc::get_mut(&mut pw.mesh).expect("checked above");
        mesh.replace_chunks(&patch.chunks, patch.mesh);
        let gpu = &self.session.gpu;
        if w.resident.preview {
            self.session.preview.update_world(gpu, mesh, &patch.chunks);
            if let Some(far_mesh) = far.as_ref().and_then(|f| f.preview.as_ref()) {
                self.session.preview.upload_far(gpu, far_mesh, mesh.origin);
            }
            let stats = self.session.preview.stats();
            w.preview = Some((stats.draws, stats.gpu_bytes as f64 / 1048576.0));
            w.far_quads = (stats.far_quads > 0).then_some(stats.far_quads);
        }
        if w.resident.path_tracer {
            let textures = pw.assets.textures();
            if let Err(e) =
                self.session
                    .path_tracer
                    .update_world(gpu, mesh, &patch.chunks, textures)
            {
                // The grid is in place: the rebuild reads nothing.
                log::info!("live reload: rebuilding the world ({e})");
                let grid = (*w.blocks.grid).clone();
                return self.rebuild_from(grid, patch.read, None);
            }
            if let Some(field) = far.as_ref().and_then(|f| f.path_tracer.as_ref())
                && let Err(e) = self.session.path_tracer.upload_far(gpu, field)
            {
                log::error!("path tracer far terrain upload failed: {e}");
                self.session.path_tracer.clear_far();
            }
            w.pt_mib = Some(self.session.path_tracer.stats().gpu_bytes as f64 / 1048576.0);
        }
        w.quads = Some(mesh.stats.quads as u64);
        self.session.shader_packs.update_world(
            gpu,
            version,
            pw,
            &patch.chunks,
            far.as_ref().and_then(|f| f.pack.as_ref()),
        );
        log::info!(
            "live reload: {} chunks swapped in in {:.0} ms",
            patch.chunks.len(),
            t.elapsed().as_secs_f64() * 1e3
        );
        self.session.viewport.invalidate();
    }

    /// Rebuilds the world on screen from reloaded blocks (and far terrain, when far chunks
    /// were read again), keeping the camera and request.
    fn rebuild_from(&mut self, grid: BlockGrid, chunks: usize, far: Option<Arc<FarTerrain>>) {
        let Some(w) = &self.session.world else { return };
        let reuse = Reuse {
            grid: Arc::new(grid),
            far: far.or_else(|| w.blocks.far.clone()),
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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use fastnbt::Value;
    use std::io::Write;
    use std::path::{Path, PathBuf};

    struct Temp(PathBuf);

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn compound(entries: Vec<(&str, Value)>) -> Value {
        Value::Compound(entries.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }

    /// A save whose region `r.0.0` holds `chunks`, each one section at y 64–79 filled with
    /// one block.
    pub(in crate::app) fn write_save(save: &Path, chunks: &[((i32, i32), &str)]) {
        std::fs::create_dir_all(save.join("region")).unwrap();
        let level = compound(vec![(
            "Data",
            compound(vec![("LevelName", Value::String("Reload".into()))]),
        )]);
        let mut gz = flate2::write::GzEncoder::new(
            std::fs::File::create(save.join("level.dat")).unwrap(),
            flate2::Compression::fast(),
        );
        gz.write_all(&fastnbt::to_bytes(&level).unwrap()).unwrap();
        gz.finish().unwrap();
        let mut region = vec![0u8; 8192];
        for (i, &((cx, cz), block)) in chunks.iter().enumerate() {
            let chunk = compound(vec![
                ("Status", Value::String("minecraft:full".into())),
                ("DataVersion", Value::Int(4189)),
                (
                    "sections",
                    Value::List(vec![compound(vec![
                        ("Y", Value::Byte(4)),
                        (
                            "block_states",
                            compound(vec![(
                                "palette",
                                Value::List(vec![compound(vec![(
                                    "Name",
                                    Value::String(format!("minecraft:{block}")),
                                )])]),
                            )]),
                        ),
                    ])]),
                ),
            ]);
            let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
            z.write_all(&fastnbt::to_bytes(&chunk).unwrap()).unwrap();
            let z = z.finish().unwrap();
            let sector = 2 + i;
            let entry = ((cx & 31) + (cz & 31) * 32) as usize * 4;
            region[entry..entry + 4].copy_from_slice(&[0, 0, sector as u8, 1]);
            region.resize(sector * 4096, 0);
            region.extend_from_slice(&(z.len() as u32 + 1).to_be_bytes());
            region.push(2);
            region.extend_from_slice(&z);
            region.resize((sector + 1) * 4096, 0);
        }
        std::fs::write(save.join("region/r.0.0.mca"), region).unwrap();
    }

    /// A client jar where stone and dirt are full cubes (no textures).
    pub(in crate::app) fn write_jar(jar: &Path) {
        write_jar_with(jar, false);
    }

    /// [`write_jar`]; `textured` gives each block its own 16 px texture (stone grey, dirt
    /// brown) instead of the one missing texture they share.
    pub(in crate::app) fn write_jar_with(jar: &Path, textured: bool) {
        let mut zip = zip::ZipWriter::new(std::fs::File::create(jar).unwrap());
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (block, rgb) in [("stone", [128, 128, 128]), ("dirt", [134, 96, 67])] {
            let texture = if textured { block } else { "x" };
            let files = [
                (
                    format!("assets/minecraft/blockstates/{block}.json"),
                    format!(r#"{{"variants": {{"": {{"model": "block/{block}"}}}}}}"#),
                ),
                (
                    format!("assets/minecraft/models/block/{block}.json"),
                    r##"{"textures": {"all": "block/TEX"}, "elements": [{"from": [0,0,0],
                        "to": [16,16,16], "faces": {"up": {"texture": "#all", "cullface": "up"},
                        "down": {"texture": "#all", "cullface": "down"},
                        "north": {"texture": "#all", "cullface": "north"},
                        "south": {"texture": "#all", "cullface": "south"},
                        "west": {"texture": "#all", "cullface": "west"},
                        "east": {"texture": "#all", "cullface": "east"}}}]}"##
                        .replace("TEX", texture),
                ),
            ];
            for (name, text) in files {
                zip.start_file(name, opts).unwrap();
                zip.write_all(text.as_bytes()).unwrap();
            }
            if textured {
                let img = image::RgbaImage::from_pixel(
                    16,
                    16,
                    image::Rgba([rgb[0], rgb[1], rgb[2], 255]),
                );
                let mut png = std::io::Cursor::new(Vec::new());
                img.write_to(&mut png, image::ImageFormat::Png).unwrap();
                zip.start_file(format!("assets/minecraft/textures/block/{block}.png"), opts)
                    .unwrap();
                zip.write_all(&png.into_inner()).unwrap();
            }
        }
        zip.finish().unwrap();
    }

    /// 3×3 chunks of stone, loaded and meshed with Hide caves; the save can then be
    /// rewritten with other blocks in some chunks.
    struct Fixture {
        _t: Temp,
        save: PathBuf,
        world: Arc<World>,
        grid: Arc<BlockGrid>,
        assets: Arc<MeshAssets>,
        mesh: WorldMesh,
    }

    const ALL: [(i32, i32); 9] = [
        (0, 0),
        (1, 0),
        (2, 0),
        (0, 1),
        (1, 1),
        (2, 1),
        (0, 2),
        (1, 2),
        (2, 2),
    ];

    fn fixture(tag: &str) -> Fixture {
        let dir = std::env::temp_dir().join(format!("aktis-reload-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let t = Temp(dir.clone());
        let (save, jar) = (dir.join("save"), dir.join("client.jar"));
        write_jar(&jar);
        write_save(&save, &ALL.map(|c| (c, "stone")));
        let world = Arc::new(World::open(&save).unwrap());
        let sel = Selection::new(IVec3::new(0, 60, 0), IVec3::new(47, 90, 47));
        let (grid, _) = world.load(Dimension::Overworld, &sel, |_, _| {}).unwrap();
        let (stack, _) = aktis_assets::AssetStack::open(&jar, &[]).unwrap();
        let mut assets = MeshAssets::build(&stack, grid.states());
        let sides = crate::loader::cave_sides(&sel, None);
        assets.set_cave_mask(Some(Arc::new(CaveMask::build(&grid, &assets, sides, None))));
        let mesh = aktis_render::mesh::mesh_world(&grid, &assets);
        Fixture {
            _t: t,
            save,
            world,
            grid: Arc::new(grid),
            assets: Arc::new(assets),
            mesh,
        }
    }

    impl Fixture {
        /// Saves `changed` with `block` and reloads them.
        fn reload(&self, changed: &[(i32, i32)], block: &str) -> Reloaded {
            let chunks: Vec<_> = ALL
                .iter()
                .map(|&c| (c, if changed.contains(&c) { block } else { "stone" }))
                .collect();
            write_save(&self.save, &chunks);
            reload(Input {
                world: Arc::clone(&self.world),
                grid: Arc::clone(&self.grid),
                entities: Arc::new(Vec::new()),
                assets: Arc::clone(&self.assets),
                far: None,
                origin: self.mesh.origin,
                near: changed.to_vec(),
                far_chunks: Vec::new(),
                hide_caves: true,
                seed: None,
                far_for: (true, true, true),
            })
            .unwrap()
        }
    }

    #[test]
    fn a_saved_chunk_is_patched_like_a_fresh_mesh() {
        let f = fixture("patch");
        let Reloaded::Patch(patch) = f.reload(&[(0, 0)], "air") else {
            panic!("expected a patch");
        };
        assert_eq!(patch.read, 1);
        // The emptied chunk and the ring round it, inside the selection.
        let mut chunks: Vec<_> = patch.chunks.iter().map(|c| (c.x, c.y)).collect();
        chunks.sort();
        assert_eq!(chunks, [(0, 0), (0, 1), (1, 0), (1, 1)]);
        assert!(patch.far.is_none());
        let mut kept = f.mesh.clone();
        kept.replace_chunks(&patch.chunks, patch.mesh);
        let mut assets = MeshAssets::build(
            &aktis_assets::AssetStack::open(&f._t.0.join("client.jar"), &[])
                .unwrap()
                .0,
            patch.grid.states(),
        );
        assets.set_cave_mask(patch.mask.clone());
        let fresh = aktis_render::mesh::mesh_world(&patch.grid, &assets);
        assert_eq!(kept.sections, fresh.sections);
        assert_eq!(kept.stats.quads, fresh.stats.quads);
    }

    #[test]
    fn unsafe_patches_rebuild_the_world() {
        let f = fixture("full");
        let why = |r: Reloaded| match r {
            Reloaded::Full { why, .. } => Some(why),
            Reloaded::Patch(_) => None,
        };
        assert_eq!(why(f.reload(&[(1, 1)], "dirt")), Some(Why::NewIds));
        assert_eq!(
            why(f.reload(&[(0, 0), (1, 1), (2, 2)], "air")),
            Some(Why::TooManyChunks)
        );
        assert_eq!(why(f.reload(&[(1, 1), (2, 2)], "air")), None);
    }
}
