//! Re-centring that keeps the overlap (M22 task 1, ADR 0051): when the camera leaves the
//! middle of the detail area, a worker moves the selection instead of loading it again.
//! The chunks both areas cover keep their blocks and their geometry in the kept mesh and
//! the engines' pools; only entering chunks are read (with their entities; players are
//! read whole), and leaving ones are freed. Far terrain reads only the chunks it lacks or
//! needs finer, takes coarser levels from the columns in hand and the detail area's
//! leaving chunks from their blocks; its engine geometry is built again whole.
//!
//! The assets are built again for the moved blocks with the same jar, mods and packs, so
//! new block states and biomes get entries. The cave mask is built again whole, and chunks
//! whose view changed are re-meshed with the entering and leaving ones and the ring round
//! them. The mesh origin stays put, so kept geometry stays valid.
//!
//! The engines keep their geometry only while their texture arrays still fit: when the
//! moved blocks need a texture the array lacks (a new block, sign text, a banner or a
//! head), or the selection moved more than [`MAX_ORIGIN_DRIFT`] blocks from the mesh
//! origin, or engine geometry is being built, the world is rebuilt from the moved blocks
//! like Apply, without reading chunks again.

use std::collections::HashSet;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Instant;

use aktis_assets::AssetStack;
use aktis_render::lod::FarMesh;
use aktis_render::mesh::{MeshAssets, WorldMesh, mesh_chunks_masked};
use aktis_world::lod::{FarArea, FarTerrain};
use aktis_world::{Dimension, Entity, EntityKind, Selection, World};
use glam::{IVec2, IVec3};

use super::*;

/// How far (blocks, along x or z) the selection's corner may move from the mesh origin
/// before the world is rebuilt round a new origin: quad positions are `f32` relative to
/// it, so far from it they lose precision.
pub(super) const MAX_ORIGIN_DRIFT: i32 = 4096;

/// A move in progress.
pub(super) struct MoveTask {
    /// The world version it moves.
    version: u64,
    /// The new centre (block x, z).
    center: (i32, i32),
    task: JoinHandle<anyhow::Result<Moved>>,
}

/// What a move worker needs, taken from the world on screen.
struct Input {
    /// The request with the new centre.
    request: LoadRequest,
    prop_assets: crate::loader::PropAssets,
    /// The blocks, entities and far terrain on screen.
    blocks: Reuse,
    /// The assets on screen, to compare the texture arrays with.
    assets: Arc<MeshAssets>,
    stack: Arc<AssetStack>,
    /// The kept mesh's origin.
    origin: IVec3,
    /// The camera's block, for the cave mask.
    seed: Option<IVec3>,
    /// Texture array layers the GPU allows: a grown array past them rebuilds.
    max_layers: u32,
    /// Far geometry to build: the preview's, the path tracer's, the shader pack's.
    far_for: (bool, bool, bool),
}

/// A move's result.
enum Moved {
    /// The moved world, to swap in.
    Patch(Box<MovePatch>),
    /// The world is rebuilt whole from these moved blocks (see the module docs).
    Full { blocks: Reuse, why: Why },
}

/// Why a move rebuilds the world whole (logged).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    /// The selection moved too far from the mesh origin.
    Origin,
    /// The moved blocks need textures the engines' array can't grow to hold (bigger
    /// layers, LabPBR maps, or past the GPU's layer limit).
    Textures,
    /// Engine geometry is being built, or something else holds the kept mesh.
    Busy,
}

/// A moved world, meshed where it changed.
struct MovePatch {
    /// The moved blocks, entities, far terrain and centre.
    blocks: Reuse,
    /// The entities the look shows.
    shown: Arc<Vec<Entity>>,
    assets: MeshAssets,
    /// Chunks read (detail and far).
    read: (usize, usize),
    /// The texture array grew: the engines upload it before the chunks.
    textures_grew: bool,
    /// The chunk columns `mesh` replaces: the entering, leaving and re-meshed ones.
    chunks: HashSet<IVec2>,
    mesh: WorldMesh,
    /// Far geometry for the preview, the path tracer and the shader pack.
    far: (
        Option<FarMesh>,
        Option<aktis_pt::far::FarField>,
        Option<aktis_sp::geometry::FarPackMesh>,
    ),
}

/// The chunk columns of `sel`.
fn chunk_set(sel: &Selection) -> HashSet<IVec2> {
    sel.chunks().map(|(x, z)| IVec2::new(x, z)).collect()
}

/// Moves the world's selection to the request's centre (runs on a worker thread).
fn move_world(i: Input) -> anyhow::Result<Moved> {
    let t = Instant::now();
    let req = &i.request;
    let (x, z) = req.center.expect("a move has a centre");
    let old = &*i.blocks.grid;
    let center = IVec3::new(x, i.blocks.center.y, z);
    let radius = i.blocks.radius;
    let sel = Selection::around(center, radius, req.min_y, req.max_y);
    let world = World::open(&req.world)?;
    let dim = Dimension::Overworld;
    let aktis_world::MovedArea {
        mut grid,
        entering,
        stats,
    } = world.move_area(dim, old, sel)?;
    // Far terrain: its ids join the moved grid's tables, which keep the old ones.
    let (far, far_read) = match &i.blocks.far {
        Some(far) => {
            let area = FarArea {
                center: (x.div_euclid(16), z.div_euclid(16)),
                detail_radius: radius,
                far_radius: req.far_radius,
            };
            let (states, biomes) = grid.tables_mut();
            let (far, read) = world.move_far(dim, far, area, old, states, biomes)?;
            (Some(Arc::new(far)), read)
        }
        None => (None, 0),
    };
    // Entities: the kept ones still inside, the entering chunks', and every player again.
    let mut entities: Vec<Entity> = i
        .blocks
        .entities
        .iter()
        .filter(|e| !matches!(e.kind, EntityKind::Player(_)))
        .filter(|e| sel.contains(e.pos.floor().as_ivec3()))
        .cloned()
        .collect();
    match world.load_entities_in(dim, &sel, &entering) {
        Ok((new, _)) => entities.extend(new),
        Err(e) => log::warn!("reading entities failed: {e}; drawing the kept ones"),
    }
    entities.extend(world.load_players(dim, &sel));
    let blocks = Reuse {
        center,
        grid: Arc::new(grid),
        entities: Arc::new(entities),
        far,
        ..i.blocks.clone()
    };
    let drift = (sel.min - i.origin).abs();
    if drift.x > MAX_ORIGIN_DRIFT || drift.z > MAX_ORIGIN_DRIFT {
        return Ok(Moved::Full {
            blocks,
            why: Why::Origin,
        });
    }
    let grid = &*blocks.grid;
    let shown = Arc::new(req.look.shown(&blocks.entities));
    let area = blocks.far.as_deref().map(FarTerrain::area).copied();
    // The array on the GPU grows when the moved blocks need more (M22 task 2).
    let old_textures = i.assets.textures();
    let assets = crate::loader::mesh_assets(
        req,
        &i.stack,
        grid,
        &shown,
        &i.prop_assets,
        area,
        i.seed,
        Some(old_textures),
    );
    let textures = assets.textures();
    if !textures.keeps_layers(old_textures) || textures.layer_count() > i.max_layers {
        return Ok(Moved::Full {
            blocks,
            why: Why::Textures,
        });
    }
    let textures_grew = textures.layer_count() > old_textures.layer_count();
    // Chunks to mesh: the entering ones, those whose cave view changed and those next to
    // a leaving one, with the ring round them (a block's faces reach the next chunk).
    let (was, now) = (chunk_set(old.selection()), chunk_set(&sel));
    let leaving: Vec<IVec2> = was.difference(&now).copied().collect();
    let mut seeds: Vec<IVec2> = entering.iter().map(|&(x, z)| IVec2::new(x, z)).collect();
    seeds.extend(&leaving);
    match (assets.cave_mask(), i.assets.cave_mask()) {
        (Some(new), Some(kept)) => seeds.extend(new.changed_chunks(&kept)),
        (Some(_), None) => seeds.extend(&now),
        _ => {}
    }
    let remesh: HashSet<IVec2> = seeds
        .iter()
        .flat_map(|&c| (-1..=1).flat_map(move |dz| (-1..=1).map(move |dx| c + IVec2::new(dx, dz))))
        .filter(|c| now.contains(c))
        .collect();
    let mask = assets.cave_mask();
    let terrain = blocks.far.as_deref();
    let (for_preview, for_pt, for_pack) = i.far_for;
    // The detail chunks and the far geometry don't depend on each other.
    let (mesh, far) = std::thread::scope(|scope| {
        let far = scope.spawn(|| {
            (
                for_preview
                    .then(|| crate::loader::build_far_mesh(terrain, grid, &assets))
                    .flatten(),
                for_pt
                    .then(|| crate::loader::build_far_field(terrain, grid, &assets, i.origin))
                    .flatten(),
                terrain.filter(|_| for_pack).map(|terrain| {
                    crate::shader_pack::pack_far_mesh(terrain, grid, &assets, i.origin)
                }),
            )
        });
        let mesh = mesh_chunks_masked(grid, &shown, &assets, mask.as_deref(), i.origin, &remesh);
        (mesh, far.join().expect("far geometry worker"))
    });
    let mut chunks = remesh;
    chunks.extend(leaving);
    log::info!(
        "re-centring: {} chunks read, {far_read} far chunks, {} re-meshed in {:.0} ms",
        stats.loaded,
        chunks.len(),
        t.elapsed().as_secs_f64() * 1e3
    );
    Ok(Moved::Patch(Box::new(MovePatch {
        blocks,
        shown,
        assets,
        read: (stats.loaded, far_read),
        textures_grew,
        chunks,
        mesh,
        far,
    })))
}

impl AktisApp {
    /// Starts moving the selection to `center` (block x, z), keeping the overlap; `seed` is
    /// the camera's block, for the cave mask.
    pub(in crate::app) fn start_move(
        &mut self,
        request: LoadRequest,
        seed: IVec3,
        ctx: &egui::Context,
    ) {
        let Some(w) = &self.session.world else { return };
        let center = request.center.expect("a move has a centre");
        let pw = &w.pack_world;
        let input = Input {
            request,
            prop_assets: w.prop_assets.clone(),
            blocks: w.blocks.clone(),
            assets: Arc::clone(&pw.assets),
            stack: Arc::clone(&pw.stack),
            origin: pw.mesh.origin,
            seed: Some(seed),
            max_layers: self.session.gpu.device.limits().max_texture_array_layers,
            far_for: (
                w.resident.preview,
                w.resident.path_tracer,
                self.session
                    .shader_packs
                    .renders_far(self.session.world_version),
            ),
        };
        let ctx = ctx.clone();
        self.move_task = Some(MoveTask {
            version: self.session.world_version,
            center,
            task: std::thread::spawn(move || {
                let result = move_world(input);
                ctx.request_repaint();
                result
            }),
        });
    }

    /// Whether a move is running.
    pub(in crate::app) fn moving(&self) -> bool {
        self.move_task.is_some()
    }

    /// Applies a finished move (call every frame).
    pub(in crate::app) fn poll_move(&mut self) {
        if !self
            .move_task
            .as_ref()
            .is_some_and(|m| m.task.is_finished())
        {
            return;
        }
        let m = self.move_task.take().expect("finished");
        let result = m.task.join();
        // A load started or the world changed meanwhile: the move is stale.
        if self.session.load.is_some() || m.version != self.session.world_version {
            return;
        }
        match result {
            Ok(Ok(moved)) => self.apply_move(moved, m.center),
            Ok(Err(e)) => {
                self.recentre_failed = Some((m.center.0.div_euclid(16), m.center.1.div_euclid(16)));
                self.error = Some(format!("{e:#}"));
            }
            Err(_) => log::error!("re-centring: worker panicked"),
        }
    }

    /// Swaps a moved world in, or rebuilds it from the moved blocks when that isn't safe.
    fn apply_move(&mut self, moved: Moved, center: (i32, i32)) {
        let patch = match moved {
            Moved::Full { blocks, why } => return self.rebuild_moved(blocks, center, why),
            Moved::Patch(p) => *p,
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
            return self.rebuild_moved(patch.blocks, center, Why::Busy);
        };
        let t = Instant::now();
        let sel = *patch.blocks.grid.selection();
        pw.grid = Arc::clone(&patch.blocks.grid);
        pw.entities = patch.shown;
        pw.assets = Arc::new(patch.assets);
        pw.far = patch.blocks.far.clone();
        // Props are meshed with the new assets, still round the kept origin.
        let props = pw.prop_source();
        self.session.preview.set_prop_source(Some(props.clone()));
        self.session.path_tracer.set_prop_source(Some(props));
        // A grown texture array goes up first; the kept geometry's layers stay valid.
        if patch.textures_grew {
            let gpu = &self.session.gpu;
            let textures = pw.assets.textures();
            w.textures = TextureInfo::of(textures);
            if w.resident.preview
                && let Err(e) = self.session.preview.set_textures(gpu, textures)
            {
                log::info!("re-centring: rebuilding the world ({e})");
                let blocks = patch.blocks.clone();
                return self.rebuild_moved(blocks, center, Why::Textures);
            }
            if w.resident.path_tracer
                && let Err(e) = self.session.path_tracer.set_textures(gpu, textures)
            {
                log::info!("re-centring: rebuilding the world ({e})");
                let blocks = patch.blocks.clone();
                return self.rebuild_moved(blocks, center, Why::Textures);
            }
            self.session.shader_packs.set_textures(gpu, version, pw);
        }
        let mesh = Arc::get_mut(&mut pw.mesh).expect("checked above");
        mesh.replace_chunks(&patch.chunks, patch.mesh);
        mesh.selection = Some(sel);
        w.blocks = patch.blocks;
        w.request.center = Some(center);
        w.auto_centre = true;
        let (far_mesh, far_field, far_pack) = patch.far;
        let gpu = &self.session.gpu;
        if w.resident.preview {
            self.session.preview.update_world(gpu, mesh, &patch.chunks);
            match &far_mesh {
                Some(far) => self.session.preview.upload_far(gpu, far, mesh.origin),
                None => self.session.preview.clear_far(),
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
                log::info!("re-centring: rebuilding the world ({e})");
                let blocks = w.blocks.clone();
                return self.rebuild_moved(blocks, center, Why::Busy);
            }
            match &far_field {
                Some(field) => {
                    if let Err(e) = self.session.path_tracer.upload_far(gpu, field) {
                        log::error!("path tracer far terrain upload failed: {e}");
                        self.session.path_tracer.clear_far();
                    }
                }
                None => self.session.path_tracer.clear_far(),
            }
            w.pt_mib = Some(self.session.path_tracer.stats().gpu_bytes as f64 / 1048576.0);
        }
        w.quads = Some(mesh.stats.quads as u64);
        self.session
            .shader_packs
            .update_world(gpu, version, pw, &patch.chunks, far_pack.as_ref());
        // New block states: material overrides resolve again; the watched area moved.
        self.session.materials = None;
        self.live_reload = None;
        self.recentre_failed = None;
        log::info!(
            "re-centring on {}, {}: {} chunks and {} far chunks read, {} chunks swapped in \
             in {:.0} ms",
            center.0,
            center.1,
            patch.read.0,
            patch.read.1,
            patch.chunks.len(),
            t.elapsed().as_secs_f64() * 1e3
        );
        self.session.viewport.invalidate();
    }

    /// A Follow camera job waits for frame `frame` (M22 task 2): moves the detail area to
    /// `chunk`, that frame's camera chunk, unless a load or a move runs; once it is there
    /// and the job's engine is ready, tells the job. Call before each job step.
    pub(in crate::app) fn follow_job_camera(
        &mut self,
        frame: u32,
        chunk: (i32, i32),
        ctx: &egui::Context,
    ) {
        if self.session.load.is_some() || self.moving() {
            return;
        }
        let Some(job) = &self.session.job else { return };
        let camera = job.spec().scene_at(frame).camera.position;
        let Some(w) = &self.session.world else { return };
        if w.request.chunks.is_some() || w.request.structure.is_some() {
            // A chunk set or a structure is all there is (M18).
            if let Some(job) = &mut self.session.job {
                job.stop_following();
            }
            return;
        }
        let at = (
            w.blocks.center.x.div_euclid(16),
            w.blocks.center.z.div_euclid(16),
        );
        if at != chunk {
            // Asked already and still elsewhere: the move or its rebuild failed.
            if self.follow_asked == Some(chunk) {
                self.follow_asked = None;
                let why = self
                    .error
                    .take()
                    .unwrap_or_else(|| tr().loading_the_world_failed.to_owned());
                return self.abort_job(fill(tr().moving_the_area_failed, &[("e", &why)]));
            }
            let request = LoadRequest {
                center: Some((chunk.0 * 16 + 8, chunk.1 * 16 + 8)),
                ..w.request.clone()
            };
            log::info!(
                "job: moving the detail area to chunk {}, {} for frame {frame}",
                chunk.0,
                chunk.1
            );
            self.follow_asked = Some(chunk);
            self.recentre_failed = None;
            return self.start_move(request, camera.floor().as_ivec3(), ctx);
        }
        // A rebuilt world builds the job's engine geometry or shader pack again.
        let ready = match self.queue_engine {
            Some(EngineChoice::ShaderPack) => match &self.queue_pack {
                Some((pack, options)) => match self.session.shader_packs.ready_for(
                    pack,
                    options,
                    self.session.world_version,
                ) {
                    None => false,
                    Some(Ok(())) => true,
                    Some(Err(e)) => {
                        return self.abort_job(fill(tr().shader_pack_2, &[("e", &e)]));
                    }
                },
                None => true,
            },
            Some(kind) => self.engine_resident(kind),
            None => true,
        };
        if ready && let Some(job) = &mut self.session.job {
            self.follow_asked = None;
            job.set_area(chunk);
        }
    }

    /// Fails the running job with `message`.
    fn abort_job(&mut self, message: String) {
        if let Some(job) = &mut self.session.job {
            let mut engines = crate::job_runner::JobEngines {
                preview: &mut self.session.preview,
                pt: &mut self.session.path_tracer,
                sp: &mut self.session.shader_packs.engine,
            };
            job.abort(message, &mut engines);
        }
    }

    /// Rebuilds the world from moved blocks (no chunks read), keeping the camera.
    fn rebuild_moved(&mut self, blocks: Reuse, center: (i32, i32), why: Why) {
        let Some(w) = &self.session.world else { return };
        log::info!("re-centring: rebuilding the world ({why:?})");
        let request = LoadRequest {
            center: Some(center),
            ..w.request.clone()
        };
        let from_panel = w.from_panel;
        let camera = Some(self.scene.camera.clone());
        let error = self.error.take();
        self.start_load(request, from_panel, camera, Some(blocks));
        self.error = error;
        if let Some(l) = &mut self.session.load {
            l.recentre = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::live_reload::tests::{write_jar_with, write_save};

    /// Moving the selection reads only the entering chunks, and the kept mesh with the
    /// patch swapped in equals a fresh load's mesh of the moved area; a block state the
    /// first area lacked (dirt) gets an entry and its texture is appended to the array
    /// without rebuilding (M22 task 2).
    #[test]
    fn a_moved_area_meshes_like_a_fresh_load() {
        let dir = std::env::temp_dir().join(format!("aktis-move-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (save, jar) = (dir.join("save"), dir.join("client.jar"));
        write_jar_with(&jar, true);
        // Chunks 0..=4 × 0..=2: stone, dirt from x = 3, an empty chunk at (1, 1).
        let chunks: Vec<((i32, i32), &str)> = (0..3)
            .flat_map(|z| (0..5).map(move |x| (x, z)))
            .map(|c| {
                let block = match c {
                    (1, 1) => "air",
                    (x, _) if x >= 3 => "dirt",
                    _ => "stone",
                };
                (c, block)
            })
            .collect();
        write_save(&save, &chunks);
        let request = |center: (i32, i32)| LoadRequest {
            jar: jar.clone(),
            packs: Vec::new(),
            mods: Vec::new(),
            max_texture_size: aktis_assets::DEFAULT_MAX_TEXTURE_SIZE,
            world: save.clone(),
            radius: 1,
            far_radius: 0,
            center: Some(center),
            min_y: 60,
            max_y: 90,
            memory_budget_gb: 0,
            look: crate::world_look::WorldLook {
                hide_caves: true,
                ..Default::default()
            },
            chunks: None,
            structure: None,
        };
        let world = World::open(&save).unwrap();
        let stack = Arc::new(AssetStack::open(&jar, &[]).unwrap().0);
        let props = crate::loader::PropAssets::default();
        // A fresh load round block (x, 70, z): its blocks, assets and mesh.
        let fresh = |center: (i32, i32)| {
            let sel = Selection::around(IVec3::new(center.0, 70, center.1), 1, 60, 90);
            let (grid, _) = world.load(Dimension::Overworld, &sel, |_, _| {}).unwrap();
            let req = request(center);
            let assets =
                crate::loader::mesh_assets(&req, &stack, &grid, &[], &props, None, None, None);
            let mesh = aktis_render::mesh::mesh_world(&grid, &assets);
            (grid, assets, mesh)
        };
        let (grid, assets, mut kept) = fresh((24, 24));
        let (grid, assets) = (Arc::new(grid), Arc::new(assets));
        let input = |origin: IVec3| Input {
            request: request((40, 24)),
            prop_assets: props.clone(),
            blocks: Reuse {
                name: String::new(),
                center: IVec3::new(24, 70, 24),
                grid: Arc::clone(&grid),
                entities: Arc::new(Vec::new()),
                radius: 1,
                fitted: None,
                far: None,
                structure: None,
            },
            assets: Arc::clone(&assets),
            stack: Arc::clone(&stack),
            origin,
            seed: None,
            max_layers: 2048,
            far_for: (true, true, true),
        };
        // Too far from the mesh origin: rebuilt from the moved blocks.
        let far_origin = kept.origin - IVec3::new(MAX_ORIGIN_DRIFT + 1, 0, 0);
        assert!(matches!(
            move_world(input(far_origin)).unwrap(),
            Moved::Full {
                why: Why::Origin,
                ..
            }
        ));
        let Moved::Patch(patch) = move_world(input(kept.origin)).unwrap() else {
            panic!("expected a patch");
        };
        // A slide of one chunk east (M22 task 2): only the entering column x = 3 is read
        // (2 × radius + 1 chunks) and the column x = 0 is dropped.
        assert_eq!(patch.read, (3, 0));
        let moved_sel = patch.blocks.grid.selection();
        assert_eq!((moved_sel.min.x, moved_sel.max.x), (16, 63));
        let mut swapped: Vec<_> = patch.chunks.iter().map(|c| (c.x, c.y)).collect();
        swapped.sort_by_key(|&(x, z)| (z, x));
        assert!(swapped.contains(&(0, 1)) && swapped.contains(&(3, 1)));
        // Dirt entered: its texture is appended after the old layers (M22 task 2).
        assert!(patch.textures_grew);
        assert!(patch.assets.textures().keeps_layers(assets.textures()));
        kept.replace_chunks(&patch.chunks, patch.mesh);
        let (grid, fresh_assets, mut moved) = fresh((40, 24));
        assert_eq!(patch.blocks.grid.selection(), grid.selection());
        // A fresh array sorts dirt before stone: compare by texture.
        let layer_map: std::collections::HashMap<u16, u16> = ["stone", "dirt"]
            .into_iter()
            .map(|b| {
                let loc = aktis_assets::ResourceLocation::parse(&format!("block/{b}")).unwrap();
                let layer = |a: &MeshAssets| a.textures().layer(&loc) as u16;
                (layer(&fresh_assets), layer(&patch.assets))
            })
            .collect();
        assert!(layer_map.iter().any(|(a, b)| a != b), "the orders differ");
        for s in &mut moved.sections {
            for pass in [&mut s.opaque, &mut s.cutout, &mut s.translucent] {
                for v in &mut pass.vertices {
                    v.layer = layer_map.get(&v.layer).copied().unwrap_or(v.layer);
                }
            }
        }
        assert_eq!(kept.sections, moved.sections);
        assert_eq!(kept.stats.quads, moved.stats.quads);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Opt-in (`AKTIS_TEST_CLIENT_JAR` + `AKTIS_TEST_WORLD`; `AKTIS_TEST_RADIUS` default 8,
    /// `AKTIS_TEST_FAR` default 64): flies a camera 640 blocks east of spawn in 8-block steps
    /// and re-centres as the app does (M8 task 9): each time `recentre_target` fires, the
    /// area is loaded fresh (as before M22 task 1) and moved (preview far geometry), and
    /// both times are printed. The moved area must hold the camera and the moved mesh as
    /// many quads as the fresh one.
    #[test]
    fn real_world_recentring_flight() {
        use crate::loader::tests::run_wanting;
        use crate::loader::{Residency, recentre_target};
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
        let first = run_wanting(req.clone(), None, preview_only).unwrap();
        eprintln!(
            "first load {:.2} s around {}",
            t.elapsed().as_secs_f32(),
            first.center
        );
        let stack = Arc::clone(&first.stack);
        let mut blocks = Reuse {
            name: first.name.clone(),
            center: first.center,
            grid: Arc::clone(&first.grid),
            entities: Arc::clone(&first.entities),
            radius: first.radius,
            fitted: first.fitted.clone(),
            far: first.far.clone(),
            structure: None,
        };
        let start = first.center.as_vec3();
        let mut mesh = first.mesh.expect("always meshed");
        let mut assets = Arc::new(first.assets);
        let (mut moves, mut rebuilds) = (0, 0);
        for step in 1..=80 {
            let camera = start + glam::Vec3::new(step as f32 * 8.0, 40.0, 0.0);
            let Some(target) = recentre_target(camera, blocks.center) else {
                continue;
            };
            let request = LoadRequest {
                center: Some(target),
                ..req.clone()
            };
            let t = Instant::now();
            let fresh = run_wanting(request.clone(), None, preview_only).unwrap();
            let full = t.elapsed().as_secs_f32();
            let t = Instant::now();
            let moved = move_world(Input {
                request,
                prop_assets: Default::default(),
                blocks: blocks.clone(),
                assets: Arc::clone(&assets),
                stack: Arc::clone(&stack),
                origin: mesh.origin,
                seed: None,
                max_layers: 2048,
                far_for: (true, false, false),
            })
            .unwrap();
            let p = match moved {
                Moved::Patch(p) => p,
                Moved::Full { blocks: moved, why } => {
                    // Rebuilt from the moved blocks, as the app does.
                    let w = run_wanting(
                        LoadRequest {
                            center: Some(target),
                            ..req.clone()
                        },
                        Some(moved),
                        preview_only,
                    )
                    .unwrap();
                    eprintln!(
                        "camera x {:.0}: re-centred on {target:?}: fresh load {full:.2} s, \
                         move and rebuild ({why:?}) {:.2} s",
                        camera.x,
                        t.elapsed().as_secs_f32()
                    );
                    rebuilds += 1;
                    let fresh_quads = fresh.mesh.as_ref().map_or(0, |m| m.stats.quads);
                    mesh = w.mesh.expect("always meshed");
                    assert_eq!(mesh.stats.quads, fresh_quads);
                    blocks = Reuse {
                        center: w.center,
                        grid: Arc::clone(&w.grid),
                        entities: Arc::clone(&w.entities),
                        far: w.far.clone(),
                        ..blocks
                    };
                    assets = Arc::new(w.assets);
                    continue;
                }
            };
            mesh.replace_chunks(&p.chunks, p.mesh);
            mesh.selection = Some(*p.blocks.grid.selection());
            let quick = t.elapsed().as_secs_f32();
            moves += 1;
            eprintln!(
                "camera x {:.0}: re-centred on {target:?}: fresh load {full:.2} s, move {quick:.2} \
                 s ({} + {} far chunks read, {} chunks swapped, {} quads)",
                camera.x,
                p.read.0,
                p.read.1,
                p.chunks.len(),
                mesh.stats.quads
            );
            assert_eq!((p.blocks.center.x, p.blocks.center.z), target);
            assert!(recentre_target(camera, p.blocks.center).is_none());
            let fresh_quads = fresh.mesh.as_ref().map_or(0, |m| m.stats.quads);
            assert_eq!(mesh.stats.quads, fresh_quads);
            blocks = p.blocks;
            assets = Arc::new(p.assets);
        }
        eprintln!("{moves} moves kept the overlap, {rebuilds} rebuilt");
        assert!(
            moves + rebuilds >= 2,
            "the flight should re-centre more than once"
        );
    }

    /// The process's memory: its macOS footprint (`footprint`), else its resident size.
    fn footprint_bytes() -> Option<u64> {
        let pid = std::process::id().to_string();
        if let Ok(out) = std::process::Command::new("footprint").arg(&pid).output() {
            let text = String::from_utf8_lossy(&out.stdout);
            let after = text.split("Footprint:").nth(1)?;
            let mut words = after.split_whitespace();
            let n: f64 = words.next()?.parse().ok()?;
            let unit = match words.next()? {
                "B" => 1.0,
                "KB" => 1024.0,
                "MB" => 1024.0 * 1024.0,
                "GB" => 1024.0 * 1024.0 * 1024.0,
                _ => return None,
            };
            return Some((n * unit) as u64);
        }
        let out = std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", &pid])
            .output()
            .ok()?;
        let kib: u64 = String::from_utf8_lossy(&out.stdout).trim().parse().ok()?;
        Some(kib * 1024)
    }

    /// M22 task 2, opt-in (`AKTIS_TEST_CLIENT_JAR` + `AKTIS_TEST_WORLD`;
    /// `AKTIS_TEST_RADIUS` default 8, `AKTIS_TEST_FAR` default 64): streams chunks along a
    /// ~2 000-block flight east of spawn in 4-block steps, sliding the area as the app does
    /// (`recentre_target`, then a move; rebuilt from the moved blocks when the move can't
    /// keep the geometry). Prints each slide and the process's peak memory, which must
    /// stay under the memory budget's estimate for the area (the preview's costs).
    #[test]
    fn real_world_streaming_flight() {
        use crate::budget::Budget;
        use crate::loader::tests::run_wanting;
        use crate::loader::{Residency, recentre_target};
        use crate::project_file::EngineChoice;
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
        let (radius, far_radius) = (
            env_i32("AKTIS_TEST_RADIUS", 8),
            env_i32("AKTIS_TEST_FAR", 64),
        );
        let req = LoadRequest {
            mods: Vec::new(),
            jar: jar.into(),
            packs: Vec::new(),
            max_texture_size: aktis_assets::DEFAULT_MAX_TEXTURE_SIZE,
            world: std::path::PathBuf::from(&world),
            radius,
            far_radius,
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
        let save = World::open(std::path::Path::new(&world)).unwrap();
        let budget = Budget::new(0, [EngineChoice::Preview]);
        let estimate = |center: IVec3| {
            let chunk = (center.x.div_euclid(16), center.z.div_euclid(16));
            let rings = save
                .chunk_rings(Dimension::Overworld, chunk, far_radius.max(radius))
                .unwrap();
            budget.total(&rings, radius, far_radius)
        };
        let t = Instant::now();
        let first = run_wanting(req.clone(), None, preview_only).unwrap();
        eprintln!(
            "first load {:.2} s around {}",
            t.elapsed().as_secs_f32(),
            first.center
        );
        let stack = Arc::clone(&first.stack);
        let mut blocks = Reuse {
            name: first.name.clone(),
            center: first.center,
            grid: Arc::clone(&first.grid),
            entities: Arc::clone(&first.entities),
            radius: first.radius,
            fitted: first.fitted.clone(),
            far: first.far.clone(),
            structure: None,
        };
        let start = first.center.as_vec3();
        let mut mesh = first.mesh.expect("always meshed");
        let mut assets = Arc::new(first.assets);
        let mut most = estimate(blocks.center);
        let mut peak = footprint_bytes().unwrap_or(0);
        let (mut slides, mut rebuilds, mut seconds) = (0, 0, 0.0);
        let mib = |b: u64| b as f64 / 1048576.0;
        for step in 1..=500 {
            let camera = start + glam::Vec3::new(step as f32 * 4.0, 40.0, 0.0);
            let Some(target) = recentre_target(camera, blocks.center) else {
                continue;
            };
            let request = LoadRequest {
                center: Some(target),
                ..req.clone()
            };
            let t = Instant::now();
            let moved = move_world(Input {
                request: request.clone(),
                prop_assets: Default::default(),
                blocks: blocks.clone(),
                assets: Arc::clone(&assets),
                stack: Arc::clone(&stack),
                origin: mesh.origin,
                seed: Some(camera.floor().as_ivec3()),
                max_layers: 2048,
                far_for: (true, false, false),
            })
            .unwrap();
            let (read, why) = match moved {
                Moved::Patch(p) => {
                    mesh.replace_chunks(&p.chunks, p.mesh);
                    mesh.selection = Some(*p.blocks.grid.selection());
                    blocks = p.blocks;
                    assets = Arc::new(p.assets);
                    (p.read, None)
                }
                Moved::Full { blocks: moved, why } => {
                    // Rebuilt from the moved blocks, as the app does.
                    let w = run_wanting(request, Some(moved), preview_only).unwrap();
                    mesh = w.mesh.expect("always meshed");
                    blocks = Reuse {
                        center: w.center,
                        grid: Arc::clone(&w.grid),
                        entities: Arc::clone(&w.entities),
                        far: w.far.clone(),
                        ..blocks
                    };
                    assets = Arc::new(w.assets);
                    rebuilds += 1;
                    ((0, 0), Some(why))
                }
            };
            let took = t.elapsed().as_secs_f64();
            seconds += took;
            slides += 1;
            assert!(recentre_target(camera, blocks.center).is_none());
            most = most.max(estimate(blocks.center));
            let now = footprint_bytes().unwrap_or(0);
            peak = peak.max(now);
            eprintln!(
                "camera x {:.0}: slid to {target:?} in {:.0} ms ({} + {} far chunks read{}), \
                 {:.0} MiB, {} layers",
                camera.x - start.x,
                took * 1e3,
                read.0,
                read.1,
                why.map(|w| format!(", rebuilt: {w:?}")).unwrap_or_default(),
                mib(now),
                assets.textures().layer_count()
            );
        }
        eprintln!(
            "{slides} slides ({rebuilds} rebuilt), {:.0} ms each; peak {:.0} MiB, estimate {:.0} MiB",
            seconds * 1e3 / f64::from(slides.max(1)),
            mib(peak),
            mib(most)
        );
        assert!(slides >= 20, "the flight should slide often");
        assert!(
            peak <= most,
            "peak memory {:.0} MiB passed the estimate {:.0} MiB",
            mib(peak),
            mib(most)
        );
    }
}
