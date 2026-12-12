//! The session: world loads, re-centring, engine geometry and shader-pack builds. Shared
//! by every screen (ADR 0022).

use super::*;
use crate::strings::{fill, tr};

impl AktisApp {
    /// Starts a background load. `camera` is kept instead of the default placement; `reuse`
    /// skips reading chunks (only for a request with the same blocks). A request without a
    /// centre loads around the keyed camera at the playhead (M20 task 4).
    pub(in crate::app) fn start_load(
        &mut self,
        request: LoadRequest,
        from_panel: bool,
        camera: Option<Camera>,
        reuse: Option<Reuse>,
    ) {
        let keyed = self.keyed_camera_position(&self.timeline, &self.scene, self.playhead);
        self.start_load_at(request, from_panel, camera, reuse, keyed);
    }

    /// Where a Video project's keyed camera is at `t`: the position when its track is
    /// active, else `None`.
    pub(in crate::app) fn keyed_camera_position(
        &self,
        timeline: &aktis_scene::timeline::Timeline,
        scene: &Scene,
        t: f64,
    ) -> Option<glam::Vec3> {
        if self.mode != ProjectMode::Video {
            return None;
        }
        timeline.position_path()?;
        Some(timeline.scene_at(scene, t).camera.position)
    }

    /// [`Self::start_load`] with the keyed camera given: a request with no centre, chunk
    /// set or structure (Spawn) that reads its chunks loads around `keyed` instead of the
    /// spawn (M20 task 4). The world still counts as loaded with the Spawn centre, so it
    /// follows the camera when it re-centres and matches its project's request.
    pub(in crate::app) fn start_load_at(
        &mut self,
        request: LoadRequest,
        from_panel: bool,
        camera: Option<Camera>,
        reuse: Option<Reuse>,
        keyed: Option<glam::Vec3>,
    ) {
        let mut load = request.clone();
        if let Some((x, z)) = crate::loader::keyed_centre(&request, reuse.is_some(), keyed) {
            log::info!("loading around the keyed camera at {x}, {z}");
            load.center = Some((x, z));
        }
        log::info!(
            "loading {} (radius {}, y {}..{}, {} packs{})",
            request.world.display(),
            request.radius,
            request.min_y,
            request.max_y,
            request.packs.len(),
            if reuse.is_some() {
                ", reusing blocks"
            } else {
                ""
            }
        );
        let ctx = self.egui_ctx.clone();
        self.error = None;
        let prop_assets =
            crate::loader::prop_assets(self.project_root().as_deref(), &self.scene.props);
        // Replacing a running load drops (cancels) it.
        self.session.load = Some(PendingLoad {
            task: LoadTask::spawn(
                load,
                prop_assets.clone(),
                reuse,
                self.wanted_residency(),
                Some(Budget::new(request.memory_budget_gb, self.engines_in_use())),
                camera.as_ref().map(|c| c.position.floor().as_ivec3()),
                move || ctx.request_repaint(),
            ),
            request,
            prop_assets,
            from_panel,
            recentre: false,
            camera,
        });
    }
    /// Re-centring (M8 task 9, far-terrain.md → "Re-centring"): when the camera is more than
    /// half the detail radius (at least 2 chunks) from the detail area's centre, loads a new
    /// detail area (and far terrain) around it in the background, keeping the camera; the
    /// old world stays on screen until the new one is in. Not while loading, playing back
    /// or rendering jobs, and not when the user chose the centre or a chunk set.
    pub(in crate::app) fn maybe_recentre(&mut self, ctx: &egui::Context) {
        let Some(w) = &self.session.world else { return };
        // A chunk set is placed by hand and a structure is all there is: never re-centred
        // (M18 tasks 2 and 4).
        let auto_centre = w.request.chunks.is_none()
            && w.request.structure.is_none()
            && (w.request.center.is_none() || w.auto_centre);
        if !auto_centre
            || self.session.load.is_some()
            || self.moving()
            || self.live_reload.as_ref().is_some_and(|l| l.reloading())
            || self.queue_running
            || self.job_active()
            || self.playback.is_playing()
        {
            return;
        }
        let camera = self.shown_scene().camera;
        let Some(target) = crate::loader::recentre_target(camera.position, w.blocks.center) else {
            return;
        };
        let chunk = (target.0.div_euclid(16), target.1.div_euclid(16));
        if self.recentre_failed == Some(chunk) {
            return;
        }
        let request = LoadRequest {
            center: Some(target),
            ..w.request.clone()
        };
        log::info!(
            "re-centring the detail area on {}, {} (camera left it)",
            target.0,
            target.1
        );
        // The overlap is kept (M22 task 1).
        let seed = camera.position.floor().as_ivec3();
        self.start_move(request, seed, ctx);
    }
    /// Props use skin files or items the loaded world's assets lack (a skin was picked or
    /// downloaded, M17 task 4; an item picked, M20 task 6): reloads with the same blocks, keeping the camera. Not while
    /// loading, playing back or rendering jobs.
    pub(in crate::app) fn maybe_reload_prop_assets(&mut self) {
        let Some(w) = &self.session.world else { return };
        if self.session.load.is_some()
            || self.queue_running
            || self.job_active()
            || self.playback.is_playing()
        {
            return;
        }
        let wanted = crate::loader::prop_assets(self.project_root().as_deref(), &self.scene.props);
        // Skins and items no prop uses any more stay until the next load.
        if w.prop_assets.covers(&wanted) {
            return;
        }
        log::info!("reloading the world's assets for new prop skins or items");
        let (request, from_panel, blocks) = (w.request.clone(), w.from_panel, w.blocks.clone());
        let camera = Some(self.scene.camera.clone());
        self.start_load(request, from_panel, camera, Some(blocks));
    }
    pub(in crate::app) fn poll_load(&mut self) {
        let Some(pending) = &mut self.session.load else {
            return;
        };
        if let LoadPoll::Finished(result) = pending.task.poll() {
            let pending = self.session.load.take().expect("load is running");
            match result {
                Ok(w) => {
                    self.recentre_failed = None;
                    self.install_world(*w, &pending);
                }
                Err(e) => {
                    if pending.recentre
                        && let Some((x, z)) = pending.request.center
                    {
                        // Don't retry the same place every frame.
                        self.recentre_failed = Some((x.div_euclid(16), z.div_euclid(16)));
                    }
                    self.error = Some(format!("{e:#}"));
                }
            }
        }
    }
    /// Resolves the material overrides for the path tracer when they or the world changed
    /// (M14): the running job's frame's while one renders, else the shown scene's (M20:
    /// material values can be animated).
    pub(in crate::app) fn sync_materials(&mut self) {
        if self.session.world.is_none() {
            return;
        }
        let materials = match &self.session.job {
            Some(job) => job.materials(),
            None if self.timeline.tracks.is_empty() => self.scene.materials.clone(),
            None => self.shown_scene().materials,
        };
        let materials = &materials;
        let Some(w) = &self.session.world else {
            return;
        };
        let version = self.session.world_version;
        if self
            .session
            .materials
            .as_ref()
            .is_some_and(|(v, m)| *v == version && m == materials)
        {
            return;
        }
        let map =
            aktis_pt::materials::MaterialMap::resolve(materials, w.blocks.grid.states(), &w.tags);
        self.session.materials = Some((version, materials.clone()));
        self.session.path_tracer.set_materials(map);
    }

    pub(in crate::app) fn install_world(&mut self, w: LoadedWorld, pending: &PendingLoad) {
        // The previous world's geometry goes first, so both are never on the GPU together.
        self.session.mesh_task = None;
        self.session.preview.clear_world();
        self.session.path_tracer.clear_world();
        self.session.shader_packs.release_world();
        self.session.path_tracer.set_moon_phases(w.moon.clone());
        let gpu = &self.session.gpu;
        self.session
            .path_tracer
            .set_cloud_map(gpu, w.clouds.clone());
        self.session.preview.set_cloud_map(gpu, w.clouds.clone());
        let pack_world_stack = Arc::clone(&w.stack);
        // The mesh is kept with the blocks (ADR 0051).
        let mesh = Arc::new(w.mesh.unwrap_or_default());
        let pack_world = Arc::new(PackWorld {
            grid: Arc::clone(&w.grid),
            entities: Arc::clone(&w.shown_entities),
            assets: Arc::new(w.assets),
            celestial: w.celestial,
            stack: Arc::clone(&w.stack),
            render_distance: (w.radius as f32 + 0.5) * 16.0,
            far: w.far.clone(),
            mesh: Arc::clone(&mesh),
        });
        // Props are meshed by each engine from the kept assets (ADR 0037).
        let props = pack_world.prop_source();
        self.session.preview.set_prop_source(Some(props.clone()));
        self.session.path_tracer.set_prop_source(Some(props));
        if let Some(camera) = &pending.camera {
            self.scene.camera = camera.clone();
        } else if let Some(s) = &w.structure {
            let min = aktis_world::structure::ORIGIN.as_vec3();
            self.scene.camera = structure_camera(min, min + s.size.as_vec3(), &self.scene.camera);
        } else {
            self.scene.camera = overview_camera(w.center.as_vec3(), &self.scene.camera);
        }
        log::info!("world '{}' loaded in {:.1} s", w.name, w.seconds);
        self.session.world = Some(WorldInfo {
            blocks: Reuse {
                name: w.name.clone(),
                center: w.center,
                grid: w.grid,
                entities: w.entities,
                radius: w.radius,
                fitted: w.fitted.clone(),
                far: w.far.clone(),
                structure: w.structure.clone(),
            },
            reused: w.reused,
            fitted: w.fitted,
            textures: TextureInfo::of(pack_world.assets.textures()),
            tags: w.tags,
            pack_world,
            name: w.name,
            radius: w.radius,
            auto_centre: pending.recentre,
            far_quads: None,
            quads: None,
            preview: None,
            pt_mib: None,
            pt_failed: false,
            resident: Residency::default(),
            packs: w.packs_used,
            mods: w.mods_used,
            pack_warnings: w.pack_warnings,
            load_seconds: w.seconds,
            from_panel: pending.from_panel,
            request: pending.request.clone(),
            prop_assets: pending.prop_assets.clone(),
            items: Arc::new(crate::loader::item_ids(&pack_world_stack)),
        });
        self.session.world_version += 1;
        self.error = None;
        if w.wanted.preview || w.quad_grid.is_some() {
            let wanted = Residency {
                preview: w.wanted.preview,
                path_tracer: w.quad_grid.is_some(),
            };
            self.upload_geometry(
                wanted,
                &mesh,
                w.quad_grid.as_ref(),
                (w.far_mesh.as_ref(), w.far_field.as_ref()),
            );
        }
    }
    /// The geometry the viewport's engine and the queue's current job need (ADR 0020).
    pub(in crate::app) fn wanted_residency(&self) -> Residency {
        self.engines_in_use()
            .into_iter()
            .map(Residency::for_engine)
            .fold(Residency::default(), Residency::union)
    }
    /// The engines in use: the viewport's and the queue's current job's (the memory budget
    /// sizes a load for the costliest).
    pub(in crate::app) fn engines_in_use(&self) -> Vec<EngineChoice> {
        let job = self
            .session
            .job
            .as_ref()
            .map(|j| j.spec().engine)
            .or(self.queue_engine);
        std::iter::once(self.engine).chain(job).collect()
    }
    /// Whether `engine`'s geometry for the world on screen is on the GPU (shader packs are
    /// checked by the queue with `ShaderPacks::ready_for`).
    pub(in crate::app) fn engine_resident(&self, engine: EngineChoice) -> bool {
        let need = Residency::for_engine(engine);
        self.session.world.as_ref().is_some_and(|w| {
            // Asking only for `need` frees nothing that matters here; only the build counts.
            residency_plan(need, w.resident, w.pt_failed).1.is_empty()
        })
    }
    /// Uploads freshly built geometry for `wanted` and records what is on the GPU.
    pub(in crate::app) fn upload_geometry(
        &mut self,
        wanted: Residency,
        mesh: &aktis_render::mesh::WorldMesh,
        quad_grid: Option<&aktis_pt::accel::QuadGrid>,
        (far_mesh, far_field): (
            Option<&aktis_render::lod::FarMesh>,
            Option<&aktis_pt::far::FarField>,
        ),
    ) {
        let Some(w) = &mut self.session.world else {
            return;
        };
        w.quads = Some(mesh.stats.quads as u64);
        let textures = w.pack_world.assets.textures();
        // Uploads run in an out-of-memory error scope: a GPU that can't hold the world
        // disables that engine with a message instead of ending the app (ADR 0020).
        let device = &self.session.gpu.device;
        if wanted.preview {
            match catch_out_of_memory(device, || {
                self.session
                    .preview
                    .upload_world(&self.session.gpu, mesh, textures)
            })
            .and_then(|r| r)
            {
                Ok(()) => {
                    // Far terrain is drawn by the preview (M8 task 6); without GPU memory
                    // for it the detail area still shows.
                    if let Some(far) = far_mesh
                        && let Err(e) = catch_out_of_memory(device, || {
                            self.session
                                .preview
                                .upload_far(&self.session.gpu, far, mesh.origin)
                        })
                    {
                        log::error!("far terrain upload failed: {e}");
                        self.session.preview.clear_far();
                        self.error = Some(fill(tr().can_t_show_the_far_terrain, &[("e", &e)]));
                    }
                    let stats = self.session.preview.stats();
                    w.preview = Some((stats.draws, stats.gpu_bytes as f64 / 1048576.0));
                    w.far_quads = (stats.far_quads > 0).then_some(stats.far_quads);
                    w.resident.preview = true;
                }
                Err(e) => {
                    log::error!("upload failed: {e}");
                    self.session.preview.clear_world();
                    self.error = Some(fill(tr().can_t_show_this_world, &[("e", &e)]));
                }
            }
        }
        if let (true, Some(grid)) = (wanted.path_tracer, quad_grid) {
            // The preview works without the path tracer, so a failure only disables it.
            match catch_out_of_memory(device, || {
                self.session.path_tracer.upload_world(
                    &self.session.gpu,
                    grid,
                    mesh.origin,
                    textures,
                )
            })
            .and_then(|r| r)
            {
                Ok(()) => {
                    // Far terrain (M8 task 7); without memory for it the near world still
                    // renders.
                    if let Some(field) = far_field
                        && let Err(e) = catch_out_of_memory(device, || {
                            self.session
                                .path_tracer
                                .upload_far(&self.session.gpu, field)
                        })
                        .and_then(|r| r)
                    {
                        log::error!("path tracer far terrain upload failed: {e}");
                        self.session.path_tracer.clear_far();
                        self.error = Some(fill(tr().the_path_tracer_can_t_show, &[("e", &e)]));
                    }
                    w.pt_mib = Some(self.session.path_tracer.stats().gpu_bytes as f64 / 1048576.0);
                    w.resident.path_tracer = true;
                }
                Err(e) => {
                    log::error!("path tracer upload failed: {e}");
                    self.session.path_tracer.clear_world();
                    w.pt_failed = true;
                    self.error = Some(tr().too_large_for_the_path_tracer.to_owned());
                }
            }
        }
        log::info!(
            "world '{}' on the GPU: preview {:?}, path tracer {:?} MiB",
            w.name,
            w.preview.map(|p| p.1.round()),
            w.pt_mib.map(f64::round)
        );
        self.session.viewport.invalidate();
    }
    /// Keeps on the GPU exactly the geometry the engines in use need (ADR 0020): frees the
    /// rest and builds what is missing on a worker thread from the kept blocks.
    pub(in crate::app) fn sync_residency(&mut self) {
        // A finished build for the world on screen.
        if let Some(task) = &mut self.session.mesh_task
            && let Some(geometry) = task.poll()
        {
            let version = task.world_version;
            self.session.mesh_task = None;
            if version == self.session.world_version {
                let wanted = geometry.wanted.missing_from(
                    self.session
                        .world
                        .as_ref()
                        .map(|w| w.resident)
                        .unwrap_or_default(),
                );
                self.upload_geometry(
                    wanted,
                    &geometry.mesh,
                    geometry.quad_grid.as_ref(),
                    (geometry.far_mesh.as_ref(), geometry.far_field.as_ref()),
                );
            }
        }
        let job_engine = self
            .session
            .job
            .as_ref()
            .map(|j| j.spec().engine)
            .or(self.queue_engine);
        let pack_wanted = self.engine == EngineChoice::ShaderPack
            || job_engine == Some(EngineChoice::ShaderPack)
            || self.queue_pack.is_some();
        if !pack_wanted {
            self.session.shader_packs.release_world();
        }
        // A running load brings its own geometry.
        if self.session.load.is_some() {
            return;
        }
        let wanted = self.wanted_residency();
        let Some(w) = &mut self.session.world else {
            self.session.mesh_task = None;
            return;
        };
        let (free, missing) = residency_plan(wanted, w.resident, w.pt_failed);
        let mut freed = false;
        if free.preview {
            self.session.preview.clear_world();
            w.resident.preview = false;
            w.preview = None;
            w.far_quads = None;
            freed = true;
        }
        if free.path_tracer {
            self.session.path_tracer.clear_world();
            w.resident.path_tracer = false;
            w.pt_mib = None;
            freed = true;
        }
        if freed {
            log::info!(
                "freed engine geometry no longer in use: now {:?}",
                w.resident
            );
            self.session.viewport.invalidate();
        }
        if missing.is_empty() {
            self.session.mesh_task = None;
        } else if self
            .session
            .mesh_task
            .as_ref()
            .is_none_or(|t| t.world_version != self.session.world_version || t.wanted != missing)
        {
            let ctx = self.egui_ctx.clone();
            self.session.mesh_task = Some(MeshTask::spawn(
                Arc::clone(&w.pack_world),
                self.session.world_version,
                missing,
                move || ctx.request_repaint(),
            ));
        }
    }
    /// Game folder of the chosen instance (the key for shader-pack choices; empty without
    /// one).
    pub(in crate::app) fn instance_key(&self) -> PathBuf {
        self.project.settings.instance.clone().unwrap_or_default()
    }
    /// The shader pack to render with: `--shaderpack`, else the instance's choice.
    pub(in crate::app) fn chosen_shader_pack(&self) -> Option<PathBuf> {
        if let Some((pack, _)) = &self.queue_pack {
            return Some(pack.clone());
        }
        match &self.shader_pack_override {
            Some((p, _)) => Some(p.clone()),
            None => self
                .shader_pack_choices
                .get(&self.instance_key())
                .and_then(|c| c.selected.clone()),
        }
    }
    /// The option values builds of `pack` use: the queued job's, else the project's as of
    /// [`crate::pack_options::REBUILD_DELAY`] after the last edit (M19 task 1).
    pub(in crate::app) fn build_shader_options(&self, pack: &Path) -> aktis_sp::OptionValues {
        if let Some((_, options)) = &self.queue_pack {
            return options.clone();
        }
        self.shader_options_applied
            .get(&crate::packs::pack_name(pack))
            .cloned()
            .unwrap_or_default()
    }
    /// Seeds a pack's option values from Iris's `shaderpacks/<pack>.txt` the first time the
    /// project uses the pack (it has no table for it yet); the file is never written.
    fn seed_shader_options(&mut self, pack: &Path) {
        let name = crate::packs::pack_name(pack);
        if self.shader_options.contains_key(&name)
            || !self.shader_options_seeded.insert(name.clone())
        {
            return;
        }
        let mut txt = pack.as_os_str().to_owned();
        txt.push(".txt");
        let Ok(text) = std::fs::read(&txt) else {
            return;
        };
        // Java properties files are ISO-8859-1.
        let text: String = text.iter().map(|&c| char::from(c)).collect();
        let values = aktis_sp::options::parse_iris_options(&text);
        if values.is_empty() {
            return;
        }
        log::info!(
            "shader pack {name}: {} option values from {}",
            values.len(),
            std::path::Path::new(&txt).display()
        );
        self.shader_options.insert(name.clone(), values.clone());
        self.shader_options_applied.insert(name, values);
    }
    /// Hands edited option values to the build once
    /// [`crate::pack_options::REBUILD_DELAY`] has passed since the last edit.
    fn settle_shader_options(&mut self) {
        let Some(at) = self.shader_options_edited else {
            return;
        };
        let wait = crate::pack_options::REBUILD_DELAY - at.elapsed().as_secs_f32();
        if wait > 0.0 {
            self.egui_ctx
                .request_repaint_after(std::time::Duration::from_secs_f32(wait));
            return;
        }
        self.shader_options_applied = self.shader_options.clone();
        self.shader_options_edited = None;
    }
    /// Picks up a finished shader-pack build and, with the Shader Pack engine selected,
    /// starts one when the pack, its option values or the world changed.
    pub(in crate::app) fn sync_shader_pack(&mut self) {
        self.settle_shader_options();
        self.session
            .shader_packs
            .relabel_menu(crate::strings::lang());
        let world = self
            .session
            .world
            .as_ref()
            .map(|w| (self.session.world_version, &w.pack_world));
        if self.session.shader_packs.poll(world) {
            self.session.viewport.invalidate();
        }
        // Wait for a running load: its world would make the build start over.
        let wanted = self.engine == EngineChoice::ShaderPack || self.queue_pack.is_some();
        if wanted && self.session.load.is_none() {
            let pack = self.chosen_shader_pack();
            if let Some(p) = &pack
                && self.queue_pack.is_none()
            {
                self.seed_shader_options(p);
            }
            let options = pack
                .as_deref()
                .map(|p| self.build_shader_options(p))
                .unwrap_or_default();
            let ctx = self.egui_ctx.clone();
            let world = self
                .session
                .world
                .as_ref()
                .map(|w| (self.session.world_version, &w.pack_world));
            self.session.shader_packs.sync(
                &self.session.gpu,
                pack.as_deref().map(|p| (p, &options)),
                world,
                move || ctx.request_repaint(),
            );
        }
    }
    /// Whether a job's runner holds the engines (the viewport shows its frame).
    pub(in crate::app) fn engines_busy(&self) -> bool {
        self.session
            .job
            .as_ref()
            .is_some_and(|j| j.status().is_active())
    }
    /// The image the viewport shows for the selected engine, read back from the GPU, or
    /// `None` (nothing rendered yet, or a job holds the engines).
    pub(in crate::app) fn shown_pixels(&self) -> Option<(u32, u32, Vec<u8>)> {
        if self.engines_busy() {
            return None;
        }
        let output = match self.engine {
            EngineChoice::Preview => self.session.preview.output(),
            EngineChoice::PathTracer => self.session.path_tracer.output(),
            EngineChoice::ShaderPack => self.session.shader_packs.engine.output(),
        }?;
        match aktis_render::readback::read_rgba8(&self.session.gpu, &output.texture) {
            Ok(rgba) => Some((output.texture.width(), output.texture.height(), rgba)),
            Err(e) => {
                log::warn!("thumbnail readback: {e}");
                None
            }
        }
    }
}
