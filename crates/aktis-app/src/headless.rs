//! `aktis render` (M15 task 11, ADR 0032): renders a project without a window, through the
//! same job runner as the app ([`crate::job_runner`]) on a GPU device of its own. Loads the
//! project's world, gives the engines what the app would (material overrides, the moon and
//! clouds, the aperture and sky images, the far terrain, the shader pack), runs the job and
//! reports progress on stderr. Behaviour: `docs/subsystems/app.md` → "Command line".

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use aktis_pt::PathTracer;
use aktis_render::export::ImageFormat;
use aktis_render::preview::PreviewRenderer;
use aktis_render::{GpuContext, RenderEngine};
use aktis_sp::engine::ShaderPackEngine;
use eframe::egui_wgpu::wgpu;

use crate::cli::RenderArgs;
use crate::dumps::DumpPlan;
use crate::job::{JobKind, JobSpec, JobStatus, JobTarget};
use crate::job_runner::{JobEngines, JobRunner};
use crate::loader::{LoadPoll, LoadRequest, LoadTask, LoadedWorld, Residency};
use crate::output::OutputFormat;
use crate::project_dir::{self, Location};
use crate::project_file::{EngineChoice, ProjectFile, ProjectMode};
use crate::queue::{self, QueueStatus, RenderQueue};
use crate::render_history::{self, RenderEntry, RenderHistory};

/// Why `aktis render` stopped: exit code 2 for bad arguments, 1 for everything else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The arguments (or the project's settings they name) don't make sense.
    Args(String),
    /// Loading or rendering failed.
    Render(String),
}

impl Failure {
    /// The process exit code.
    pub fn code(&self) -> i32 {
        match self {
            Self::Args(_) => 2,
            Self::Render(_) => 1,
        }
    }

    /// The message.
    pub fn message(&self) -> &str {
        match self {
            Self::Args(m) | Self::Render(m) => m,
        }
    }
}

fn fail(e: impl std::fmt::Display) -> Failure {
    Failure::Render(e.to_string())
}

/// Runs `aktis render`; `Ok` when everything asked for was rendered.
pub fn run(args: RenderArgs) -> Result<(), Failure> {
    if !args.merge.is_empty() {
        return merge(&args);
    }
    let location =
        project_dir::locate(&args.project).map_err(|e| Failure::Args(format!("{e:#}")))?;
    let root = match &location {
        Location::Folder(root) => Some(root.clone()),
        Location::Legacy(_) => None,
    };
    if args.queue {
        let root = root.ok_or_else(|| Failure::Args("--queue needs a project folder".into()))?;
        return Stage::new(Some(root.clone()))?.run_queue(&root);
    }
    let mut stage = Stage::new(root.clone())?;
    let file = location.file();
    let text = std::fs::read_to_string(&file)
        .map_err(|e| Failure::Args(format!("{}: {e}", file.display())))?;
    let text = apply_sets(&text, &args.sets).map_err(Failure::Args)?;
    let mut project = ProjectFile::from_toml(&text)
        .map_err(|e| Failure::Args(format!("{}: {e}", file.display())))?;
    if let Some(spp) = args.spp {
        project.engine.spp = spp.clamp(crate::pt_panel::SPP_RANGE.0, crate::pt_panel::SPP_RANGE.1);
    }
    let name = project_name(&file);
    let job = plan_job(
        &project,
        root.as_deref(),
        &name,
        &args,
        stage.max_dimension(),
    )?;
    stage.run_planned(job)
}

/// `--merge`: sums the dumps and saves the image (and the summed dump).
fn merge(args: &RenderArgs) -> Result<(), Failure> {
    let out = args.out.as_deref().expect("checked by the parser");
    let format = image_format(out)
        .ok_or_else(|| Failure::Args(format!("--out {}: use .png, .jpg or .exr", out.display())))?;
    let dumps = crate::dumps::merge_files(&args.merge).map_err(Failure::Render)?;
    let project = crate::dumps::project_of(&dumps[0]).map_err(Failure::Render)?;
    let tiled = dumps[0].accumulation.tile.is_some();
    eprintln!(
        "merged {} dumps: {} spp in {:?}{}",
        args.merge.len(),
        crate::dumps::samples(&dumps),
        dumps[0].ranges,
        if tiled {
            format!(" ({} tiles)", dumps.len())
        } else {
            String::new()
        }
    );
    crate::dumps::save_images(&dumps, out, format, None, project.engine.denoise)
        .map_err(Failure::Render)?;
    eprintln!("wrote {}", out.display());
    if let Some(path) = &args.dump {
        for (i, dump) in dumps.iter().enumerate() {
            // Tiles: one file per tile next to it (`a.t01.dump`…).
            let file = if tiled {
                crate::dumps::tile_file(path, i)
            } else {
                path.clone()
            };
            dump.write(&file).map_err(fail)?;
            eprintln!("wrote {}", file.display());
        }
    }
    Ok(())
}

/// The project's name for file names: its folder's, else its file's without the extension.
fn project_name(file: &Path) -> String {
    let name = match project_dir::root_of(file) {
        Some(root) => root.file_name(),
        None => file.file_name(),
    }
    .map(|n| n.to_string_lossy().into_owned())
    .unwrap_or_default();
    let suffix = format!(".{}", crate::project_file::EXTENSION);
    let stem = match name.to_lowercase().strip_suffix(&suffix) {
        Some(stem) => name[..stem.len()].to_owned(),
        None => name,
    };
    project_dir::safe_name(&stem)
}

/// The image format of `path`'s extension: `.png`, `.jpg`/`.jpeg`, `.exr`.
pub fn image_format(path: &Path) -> Option<ImageFormat> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    match ext.as_str() {
        "png" => Some(ImageFormat::Png),
        "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
        "exr" => Some(ImageFormat::Exr),
        _ => None,
    }
}

/// The video format of `path`'s extension (`.mp4`, `.mov`): `current` when it matches, else
/// H.264 or ProRes.
fn video_format(path: &Path, current: OutputFormat) -> Option<OutputFormat> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    match ext.as_str() {
        "mp4" | "mov" if current.is_video() && current.extension() == ext => Some(current),
        "mp4" => Some(OutputFormat::Mp4H264),
        "mov" => Some(OutputFormat::MovProres),
        _ => None,
    }
}

/// A TOML value from `--set`'s text: TOML when it parses as a value, else the text as a
/// string (`--set sky.model=hdri` needs no quotes).
pub fn parse_value(text: &str) -> toml::Value {
    toml::from_str::<toml::Table>(&format!("v = {text}"))
        .ok()
        .and_then(|mut t| t.remove("v"))
        .unwrap_or_else(|| toml::Value::String(text.to_owned()))
}

/// The project text with each `--set` applied: `key` a dotted path of tables (created when
/// missing) ending at the value.
pub fn apply_sets(text: &str, sets: &[(String, String)]) -> Result<String, String> {
    if sets.is_empty() {
        return Ok(text.to_owned());
    }
    let mut doc: toml::Table = toml::from_str(text).map_err(|e| format!("the project: {e}"))?;
    for (key, value) in sets {
        let parts: Vec<&str> = key.split('.').map(str::trim).collect();
        if parts.iter().any(|p| p.is_empty()) {
            return Err(format!("--set {key}: empty part in the key"));
        }
        let (last, tables) = parts.split_last().expect("split gives one part at least");
        let mut table = &mut doc;
        for part in tables {
            let entry = table
                .entry(part.to_string())
                .or_insert_with(|| toml::Value::Table(Default::default()));
            table = entry
                .as_table_mut()
                .ok_or_else(|| format!("--set {key}: {part} isn't a table"))?;
        }
        table.insert(last.to_string(), parse_value(value));
    }
    toml::to_string(&doc).map_err(|e| format!("--set: {e}"))
}

/// What a single-project run renders.
struct PlannedJob {
    project: ProjectFile,
    spec: JobSpec,
    /// ffmpeg makes this from the frames.
    video: Option<PathBuf>,
    /// An Image project's history render: the file name in `renders/`.
    history: Option<String>,
}

/// Builds the job for `project`: an Image project's still (a history render, or `--out`),
/// a Video project's animation (the Deliver destination, or `--out`).
fn plan_job(
    project: &ProjectFile,
    root: Option<&Path>,
    name: &str,
    args: &RenderArgs,
    max_dimension: u32,
) -> Result<PlannedJob, Failure> {
    let mut job_project = project.clone().for_job();
    let mut video = None;
    let mut history = None;
    let mut format = None;
    let (kind, target) = match project.mode {
        ProjectMode::Image => {
            let target = match &args.out {
                Some(out) => {
                    format = Some(image_format(out).ok_or_else(|| {
                        Failure::Args(format!("--out {}: use .png, .jpg or .exr", out.display()))
                    })?);
                    JobTarget::File(out.clone())
                }
                None => {
                    let root = root.ok_or_else(|| {
                        Failure::Args("a project file outside a project folder needs --out".into())
                    })?;
                    let mut renders =
                        RenderHistory::read(root).map_err(|e| fail(format!("{e:#}")))?;
                    let file = renders.next_file();
                    let dir = root.join(render_history::FOLDER);
                    std::fs::create_dir_all(&dir)
                        .map_err(|e| fail(format!("{}: {e}", dir.display())))?;
                    let target = JobTarget::File(dir.join(&file));
                    history = Some(file);
                    target
                }
            };
            (JobKind::Still, target)
        }
        ProjectMode::Video => {
            let target = match &args.out {
                Some(out) => {
                    if let Some(f) = video_format(out, project.output.format) {
                        job_project.output.format = f;
                        video = Some(out.clone());
                        sequence_beside(out, "_frames")
                    } else if let Some(f) = image_format(out) {
                        format = Some(f);
                        let stem = out
                            .file_stem()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_else(|| name.to_owned());
                        JobTarget::Sequence {
                            dir: out.parent().unwrap_or(Path::new(".")).to_owned(),
                            name: stem,
                        }
                    } else {
                        return Err(Failure::Args(format!(
                            "--out {}: use .png, .jpg, .exr, .mp4 or .mov",
                            out.display()
                        )));
                    }
                }
                None => {
                    let dest = crate::output::destination(
                        project.output.path.as_deref(),
                        root,
                        name,
                        project.output.format,
                    )
                    .ok_or_else(|| {
                        Failure::Args("the project has no Deliver destination; use --out".into())
                    })?;
                    if project.output.format.is_video() {
                        video = Some(dest.clone());
                        sequence_beside(&dest, "_frames")
                    } else {
                        JobTarget::Sequence {
                            dir: dest,
                            name: name.to_owned(),
                        }
                    }
                }
            };
            (JobKind::Animation, target)
        }
    };
    let text = job_project
        .to_toml()
        .map_err(|e| fail(format!("can't snapshot the project: {e}")))?;
    let mut spec = queue::spec_from(&job_project, kind, 0, target, false, max_dimension);
    if let Some(frames) = &args.frames {
        if project.mode == ProjectMode::Image {
            return Err(Failure::Args("--frames is for Video projects".into()));
        }
        let all = spec.frames.clone();
        if frames.end > all.end {
            return Err(Failure::Args(format!(
                "--frames: the animation has {} frames",
                all.end
            )));
        }
        spec.frames = frames.clone();
        if video.is_some() {
            return Err(Failure::Args(
                "--frames renders part of an animation: use an image --out, not a video".into(),
            ));
        }
    }
    if let Some(f) = format {
        spec.output.format = f;
    }
    if history.is_some() {
        spec.output.exr_copy = true;
        spec.output.snapshot_every = project.engine.snapshot_every;
    }
    spec.seed_offset = args.seed_offset;
    if args.dump.is_some() && spec.frame_count() != 1 {
        return Err(Failure::Args(
            "--dump is for one frame: an Image project or --frames <n>".into(),
        ));
    }
    if args.dump.is_some() && spec.engine != EngineChoice::PathTracer {
        return Err(Failure::Args("--dump needs the path tracer".into()));
    }
    if spec.engine == EngineChoice::PathTracer {
        let base = root.map(Path::to_owned).or_else(|| {
            args.dump
                .as_ref()
                .and_then(|d| d.parent().map(Path::to_owned))
        });
        if let Some(base) = base {
            let mut plan = DumpPlan::new(
                &base,
                &job_project,
                text.clone(),
                spec.size,
                project.engine.dump_every,
            );
            if let Some(dump) = &args.dump {
                plan.file = Some(dump.clone());
                plan.keep = true;
            }
            spec.dumps = Some(plan);
        }
    }
    Ok(PlannedJob {
        project: job_project,
        spec,
        video,
        history,
    })
}

/// The frames of the video at `video`: `<stem><suffix>/<stem>_0001.png`… next to it.
fn sequence_beside(video: &Path, suffix: &str) -> JobTarget {
    let stem = video
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "aktis".into());
    JobTarget::Sequence {
        dir: video
            .parent()
            .unwrap_or(Path::new("."))
            .join(format!("{stem}{suffix}")),
        name: stem,
    }
}

/// The GPU, the engines and the world they hold.
struct Stage {
    gpu: GpuContext,
    preview: PreviewRenderer,
    pt: PathTracer,
    sp: ShaderPackEngine,
    /// The project folder (relative aperture and sky images are read from it).
    root: Option<PathBuf>,
    /// The world on the engines: its request and the engine it was uploaded for.
    world: Option<(LoadRequest, EngineChoice, LoadedWorldData)>,
}

/// What stays of a loaded world after the upload.
struct LoadedWorldData {
    grid: Arc<aktis_world::BlockGrid>,
    tags: Arc<aktis_assets::BlockTags>,
    pack_world: Arc<crate::shader_pack::PackWorld>,
    /// The shader pack built for it.
    pack: Option<(PathBuf, aktis_sp::OptionValues)>,
    /// The prop skins loaded with it (M17 task 4).
    prop_assets: crate::loader::PropAssets,
    /// The detail area's centre (block).
    center: glam::IVec3,
}

/// A GPU device of its own, with every limit the adapter has and timestamps when there.
fn gpu() -> Result<GpuContext, Failure> {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .map_err(|e| fail(format!("no GPU adapter: {e}")))?;
    let info = adapter.get_info();
    eprintln!("GPU: {} ({:?})", info.name, info.backend);
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("aktis render device"),
        required_limits: adapter.limits(),
        required_features: adapter.features()
            & (wgpu::Features::TIMESTAMP_QUERY | aktis_sp::OPTIONAL_FEATURES),
        ..Default::default()
    }))
    .map_err(|e| fail(format!("can't open the GPU: {e}")))?;
    Ok(GpuContext { device, queue })
}

impl Stage {
    fn new(root: Option<PathBuf>) -> Result<Self, Failure> {
        let gpu = gpu()?;
        Ok(Self {
            preview: PreviewRenderer::new(&gpu),
            pt: PathTracer::new(&gpu),
            sp: ShaderPackEngine::default(),
            gpu,
            root,
            world: None,
        })
    }

    fn max_dimension(&self) -> u32 {
        self.gpu.device.limits().max_texture_dimension_2d
    }

    /// Loads `project`'s world for `engine` (unless it's on the engines already) and gives
    /// the engines the job's scene data.
    fn prepare(&mut self, project: &ProjectFile, spec: &JobSpec) -> Result<(), Failure> {
        self.prepare_world(project, spec, None)?;
        let scene = &spec.scene;
        let root = self.root.as_deref();
        let mask = crate::lens::resolve(&scene.camera.aperture_mask, root)
            .map(|p| crate::lens::load(&p))
            .transpose()
            .map_err(|e| fail(format!("aperture image: {e}")))?;
        self.pt.set_aperture_mask(mask);
        let resolve = |p: &str| crate::sky_map::resolve(p, root);
        let sky = match scene.sky.model {
            aktis_scene::SkyKind::Hdri => resolve(&scene.sky.map.path)
                .map(|p| crate::sky_map::load(&p, scene.sky.map.projection))
                .transpose(),
            aktis_scene::SkyKind::Skybox => scene
                .sky
                .map
                .faces
                .iter()
                .map(|f| resolve(f))
                .collect::<Option<Vec<_>>>()
                .map(|faces| crate::sky_map::load_skybox(&faces))
                .transpose(),
            _ => Ok(None),
        }
        .map_err(|e| fail(format!("sky image: {e}")))?;
        self.pt.set_sky_image(sky.clone());
        self.preview.set_sky_image(sky);
        Ok(())
    }

    /// A Follow camera job waits for `frame` (M22 task 2): loads the world again with its
    /// detail area centred on `chunk`, that frame's camera chunk, unless it is already.
    /// `Ok(false)` when the world can't move (a chunk set or a structure).
    fn follow(
        &mut self,
        project: &ProjectFile,
        spec: &JobSpec,
        frame: u32,
        chunk: (i32, i32),
    ) -> Result<bool, Failure> {
        let request = project
            .request()
            .map_err(|missing| Failure::Render(missing.join(" ")))?;
        if request.chunks.is_some() || request.structure.is_some() {
            return Ok(false);
        }
        let at = self
            .world
            .as_ref()
            .map(|(_, _, d)| (d.center.x.div_euclid(16), d.center.z.div_euclid(16)));
        if at != Some(chunk) {
            eprintln!("moving the detail area to chunk {}, {}", chunk.0, chunk.1);
            self.prepare_world(project, spec, Some((frame, chunk)))?;
        }
        Ok(true)
    }

    /// The world part of [`Self::prepare`]: the world (centred on `follow`'s chunk, seeded
    /// at its frame's camera, when given), the path tracer's materials and the shader pack.
    fn prepare_world(
        &mut self,
        project: &ProjectFile,
        spec: &JobSpec,
        follow: Option<(u32, (i32, i32))>,
    ) -> Result<(), Failure> {
        let mut request = project
            .request()
            .map_err(|missing| Failure::Render(missing.join(" ")))?;
        // A followed area is part of what's loaded.
        if let Some((_, (x, z))) = follow {
            request.center = Some((x * 16 + 8, z * 16 + 8));
        }
        let first = follow.map_or(spec.frames.start, |(frame, _)| frame);
        let engine = spec.engine;
        let skins = crate::loader::prop_assets(self.root.as_deref(), &spec.scene.props);
        let loaded = self
            .world
            .as_ref()
            .is_some_and(|(r, e, d)| *r == request && *e == engine && d.prop_assets == skins);
        if !loaded {
            self.world = None;
            self.preview.clear_world();
            self.pt.clear_world();
            self.sp.set_renderer(None);
            // A Spawn world loads around the keyed camera at the job's first frame (M20
            // task 4); the request itself stays as the project wrote it.
            let mut load = request.clone();
            let keyed = spec
                .timeline
                .position_path()
                .map(|_| spec.scene_at(spec.frames.start).camera.position);
            if follow.is_none()
                && let Some(centre) = crate::loader::keyed_centre(&request, false, keyed)
            {
                load.center = Some(centre);
            }
            // Hide caves keeps the cave the job starts in (M22 task 3).
            let seed = spec.scene_at(first).camera.position.floor().as_ivec3();
            let world = load_world(load, skins.clone(), engine, Some(seed))?;
            let mut data = self.upload(world, engine)?;
            data.prop_assets = skins;
            self.world = Some((request, engine, data));
        }
        let (_, _, data) = self.world.as_mut().expect("just loaded");
        let scene = &spec.scene;
        if engine == EngineChoice::PathTracer {
            self.pt
                .set_materials(aktis_pt::materials::MaterialMap::resolve(
                    &scene.materials,
                    data.grid.states(),
                    &data.tags,
                ));
        }
        if engine == EngineChoice::ShaderPack {
            let pack = project
                .engine
                .shader_pack
                .clone()
                .ok_or_else(|| Failure::Args("the project names no shader pack".into()))?;
            let options = project
                .engine
                .shader_options
                .get(&crate::packs::pack_name(&pack))
                .cloned()
                .unwrap_or_default();
            let wanted = (pack, options);
            if data.pack.as_ref() != Some(&wanted) {
                let (pack, options) = wanted;
                eprintln!("building shader pack {}", pack.display());
                crate::shader_pack::build_now(
                    &self.gpu,
                    &mut self.sp,
                    &pack,
                    &options,
                    Arc::clone(&data.pack_world),
                )
                .map_err(|e| fail(format!("shader pack: {e:#}")))?;
                data.pack = Some((pack, options));
            }
        }
        Ok(())
    }

    /// Puts a loaded world on the engine that renders it.
    fn upload(
        &mut self,
        mut w: LoadedWorld,
        engine: EngineChoice,
    ) -> Result<LoadedWorldData, Failure> {
        let gpu = &self.gpu;
        self.pt.set_moon_phases(w.moon.clone());
        self.pt.set_cloud_map(gpu, w.clouds.clone());
        self.preview.set_cloud_map(gpu, w.clouds.clone());
        let textures = w.assets.textures();
        let mesh = Arc::new(w.mesh.take().ok_or_else(|| fail("the world has no mesh"))?);
        match engine {
            EngineChoice::Preview => {
                self.preview
                    .upload_world(gpu, &mesh, textures)
                    .map_err(fail)?;
                if let Some(far) = &w.far_mesh {
                    self.preview.upload_far(gpu, far, mesh.origin);
                }
            }
            EngineChoice::PathTracer => {
                let grid = w
                    .quad_grid
                    .take()
                    .ok_or_else(|| fail("the world has no path-tracer geometry"))?;
                self.pt
                    .upload_world(gpu, &grid, mesh.origin, textures)
                    .map_err(fail)?;
                if let Some(field) = &w.far_field {
                    self.pt.upload_far(gpu, field).map_err(fail)?;
                }
            }
            EngineChoice::ShaderPack => {}
        }
        let pack_world = Arc::new(crate::shader_pack::PackWorld {
            grid: Arc::clone(&w.grid),
            entities: Arc::clone(&w.shown_entities),
            assets: Arc::new(w.assets),
            celestial: w.celestial,
            stack: Arc::clone(&w.stack),
            render_distance: (w.radius as f32 + 0.5) * 16.0,
            far: w.far.clone(),
            mesh,
        });
        // Props are meshed by each engine (ADR 0037).
        self.preview.set_prop_source(Some(pack_world.prop_source()));
        self.pt.set_prop_source(Some(pack_world.prop_source()));
        Ok(LoadedWorldData {
            center: w.center,
            grid: w.grid,
            tags: w.tags,
            pack_world,
            pack: None,
            prop_assets: Default::default(),
        })
    }

    /// Resolves `materials` against the loaded world for the path tracer.
    fn set_materials(&mut self, materials: &[aktis_scene::MaterialOverride]) {
        if let Some((_, _, data)) = &self.world {
            self.pt
                .set_materials(aktis_pt::materials::MaterialMap::resolve(
                    materials,
                    data.grid.states(),
                    &data.tags,
                ));
        }
    }

    fn engines(&mut self) -> JobEngines<'_> {
        JobEngines {
            preview: &mut self.preview,
            pt: &mut self.pt,
            sp: &mut self.sp,
        }
    }

    /// Runs `spec` (a job of `project`) to the end, with progress on stderr; `Ok` when
    /// every frame was written.
    fn render(&mut self, project: &ProjectFile, spec: JobSpec) -> Result<(), Failure> {
        if let JobTarget::Sequence { dir, .. } = &spec.target {
            std::fs::create_dir_all(dir).map_err(|e| fail(format!("{}: {e}", dir.display())))?;
        }
        let pt = spec.engine == EngineChoice::PathTracer;
        let still = spec.frame_count() == 1;
        let gpu = self.gpu.clone();
        let mut job = JobRunner::start(spec, &mut self.engines());
        let total = job.total();
        eprintln!("rendering {total} frame(s)");
        let (mut done, mut tenth) = (0, 0);
        let started = Instant::now();
        let mut materials = Some(job.spec().scene.materials.clone());
        while job.status().is_active() {
            // Follow camera (M22 task 2): the next frame's area first.
            if let Some((frame, chunk)) = job.next_area() {
                match self.follow(project, job.spec(), frame, chunk) {
                    Ok(true) => job.set_area(chunk),
                    Ok(false) => job.stop_following(),
                    Err(e) => {
                        job.abort(e.message().to_owned(), &mut self.engines());
                        break;
                    }
                }
                // A world loaded again resolves the frame's overrides again.
                materials = None;
            }
            // Animated material values (M20): each frame's overrides before it renders.
            if pt {
                let now = job.materials();
                if materials.as_ref() != Some(&now) {
                    self.set_materials(&now);
                    materials = Some(now);
                }
            }
            job.step(&gpu, &mut self.engines());
            if job.done() != done {
                done = job.done();
                eprintln!(
                    "frame {done}/{total} · {}",
                    crate::job::format_duration(started.elapsed())
                );
            } else if still
                && pt
                && let Some(p) = self.pt.progress()
            {
                let mut fraction = p.samples as f32 / p.target.max(1) as f32;
                if let Some(c) = p.converged {
                    fraction = fraction.max(c.fraction());
                }
                // Tiled: the share of all tiles, and which tile.
                let mut tile = String::new();
                if let Some((t, count)) = job.tile_progress() {
                    fraction = ((t - 1) as f32 + fraction.min(1.0)) / count as f32;
                    tile = format!("tile {t}/{count} · ");
                }
                let now = (fraction * 10.0).floor() as u32;
                if now > tenth && now < 10 {
                    tenth = now;
                    eprintln!("{} % · {tile}{} / {} spp", now * 10, p.samples, p.target);
                }
            } else {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        job.wait_for_writes();
        match job.status() {
            JobStatus::Done => Ok(()),
            JobStatus::Failed(e) => Err(fail(e)),
            other => Err(fail(format!("the job stopped: {}", other.label()))),
        }
    }

    /// Encodes the frames of `spec` into `video` with ffmpeg; deletes them after unless the
    /// project keeps them.
    fn encode(&self, project: &ProjectFile, spec: &JobSpec, video: &Path) -> Result<(), Failure> {
        let JobTarget::Sequence { dir, name } = &spec.target else {
            return Err(fail("a video needs an image sequence"));
        };
        let ffmpeg = crate::ffmpeg::find(None)
            .map_err(|e| fail(format!("{e}. {}", crate::ffmpeg::install_hint())))?;
        let codec = ffmpeg.codec(project.output.format).ok_or_else(|| {
            fail(format!(
                "this ffmpeg can't encode {}",
                project.output.format.label()
            ))
        })?;
        let first = spec.path(spec.frames.start);
        let (w, h) = ::image::image_dimensions(&first)
            .map_err(|e| fail(format!("{}: {e}", first.display())))?;
        let input = crate::ffmpeg::EncodeInput {
            codec,
            quality: project.output.quality,
            fps: project.timeline.fps,
            size: [w, h],
            pattern: crate::job::frame_pattern(dir, name, spec.frames.end.saturating_sub(1)),
            start_number: u64::from(spec.frames.start) + 1,
            frames: spec.frame_count(),
            output: video.to_owned(),
            alpha: spec.scene.sky.transparent,
        };
        eprintln!("encoding {}", video.display());
        crate::ffmpeg::Encoder::spawn(&ffmpeg.path, &input)
            .and_then(|e| e.wait())
            .map_err(fail)?;
        if !project.output.keep_frames {
            for f in spec.frames.clone() {
                let _ = std::fs::remove_file(spec.path(f));
            }
            let _ = std::fs::remove_dir(dir);
        }
        eprintln!("wrote {}", video.display());
        Ok(())
    }

    /// A single-project run: prepare, render, encode, add the history entry.
    fn run_planned(&mut self, job: PlannedJob) -> Result<(), Failure> {
        let PlannedJob {
            project,
            spec,
            video,
            history,
        } = job;
        let mut spec = spec;
        spec.jpeg_to_png();
        self.prepare(&project, &spec)?;
        let started = Instant::now();
        let out = spec.path(spec.frames.start);
        let engine = spec.engine;
        let size = spec.size;
        self.render(&project, spec.clone())?;
        if let Some(video) = &video {
            self.encode(&project, &spec, video)?;
        } else if spec.frame_count() == 1 {
            eprintln!("wrote {}", out.display());
        }
        if let (Some(file), Some(root)) = (history, self.root.clone()) {
            add_history(
                &root,
                &file,
                engine,
                &spec,
                size,
                started.elapsed(),
                &project,
            );
        }
        Ok(())
    }

    /// `--queue`: the project folder's waiting jobs, top to bottom, as the app's Start runs
    /// them; the queue file records how each went.
    fn run_queue(&mut self, root: &Path) -> Result<(), Failure> {
        let mut queue = RenderQueue::read(root)
            .map_err(|e| fail(format!("{e:#}")))?
            .unwrap_or_default();
        let waiting: Vec<u64> = queue
            .jobs
            .iter()
            .filter(|j| j.status.is_waiting())
            .map(|j| j.id)
            .collect();
        eprintln!("{} waiting job(s)", waiting.len());
        let mut failed = 0;
        for id in waiting {
            let entry = queue.get(id).cloned().expect("listed above");
            eprintln!("job {}", entry.name);
            let result = self.run_queued(&entry, root);
            let e = queue.get_mut(id).expect("listed above");
            match result {
                Ok(frames) => {
                    e.status = QueueStatus::Done;
                    e.frames_done = frames;
                    e.replace = false;
                    e.encode_only = false;
                }
                Err(err) => {
                    eprintln!("job {} failed: {}", entry.name, err.message());
                    e.status = QueueStatus::Failed(err.message().to_owned());
                    failed += 1;
                }
            }
            queue.write(root).map_err(|e| fail(format!("{e:#}")))?;
        }
        if failed > 0 {
            return Err(fail(format!("{failed} job(s) failed")));
        }
        Ok(())
    }

    /// One queue job; returns the frames written.
    fn run_queued(&mut self, entry: &queue::QueuedJob, root: &Path) -> Result<u32, Failure> {
        let project = entry.project().map_err(Failure::Render)?;
        let mut spec = entry.spec(self.max_dimension()).map_err(Failure::Render)?;
        if entry.encode_only {
            let video = entry
                .video
                .as_deref()
                .ok_or_else(|| fail("no video to encode"))?;
            self.encode(&project, &spec, video)?;
            return Ok(0);
        }
        if spec.engine == EngineChoice::PathTracer {
            spec.dumps = Some(DumpPlan::new(
                root,
                &project,
                entry.project.clone(),
                spec.size,
                project.engine.dump_every,
            ));
        }
        self.prepare(&project, &spec)?;
        let started = Instant::now();
        let frames = spec.frames_to_render().len() as u32;
        self.render(&project, spec.clone())?;
        if let Some(video) = &entry.video
            && project.output.format.is_video()
        {
            self.encode(&project, &spec, video)?;
        }
        if entry.history
            && let JobTarget::File(path) = &spec.target
            && let Some(file) = path.file_name().map(|f| f.to_string_lossy().into_owned())
        {
            add_history(
                root,
                &file,
                spec.engine,
                &spec,
                spec.size,
                started.elapsed(),
                &project,
            );
        }
        Ok(frames)
    }
}

/// Loads `request`'s world with the geometry `engine` renders, reporting the stages.
fn load_world(
    request: LoadRequest,
    prop_assets: crate::loader::PropAssets,
    engine: EngineChoice,
    seed: Option<glam::IVec3>,
) -> Result<LoadedWorld, Failure> {
    eprintln!("loading {}", request.world.display());
    let started = Instant::now();
    let mut task = LoadTask::spawn(
        request,
        prop_assets,
        None,
        Residency::for_engine(engine),
        None,
        seed,
        || {},
    );
    loop {
        match task.poll() {
            LoadPoll::Running => std::thread::sleep(Duration::from_millis(20)),
            LoadPoll::Finished(result) => {
                let w = result.map_err(|e| fail(format!("loading the world failed: {e:#}")))?;
                eprintln!(
                    "loaded '{}' in {}",
                    w.name,
                    crate::job::format_duration(started.elapsed())
                );
                return Ok(*w);
            }
        }
    }
}

/// Adds a finished history render to the project's `renders/index.toml`.
fn add_history(
    root: &Path,
    file: &str,
    engine: EngineChoice,
    spec: &JobSpec,
    size: (u32, u32),
    took: Duration,
    project: &ProjectFile,
) {
    let mut history = match RenderHistory::read(root) {
        Ok(h) => h,
        Err(e) => {
            log::warn!("{e:#}");
            return;
        }
    };
    let pt = engine == EngineChoice::PathTracer;
    // Keep the numbering ahead of the file written.
    while history.next_file().as_str() < file {}
    let dropped = history.add(RenderEntry {
        file: file.to_owned(),
        engine,
        spp: pt.then_some(spec.pt.spp),
        size,
        seconds: took.as_secs_f64(),
        view: None,
        created: crate::recent::now(),
        pinned: false,
        partial: false,
        tonemapper: pt.then_some(project.scene.post.tonemapper),
    });
    render_history::delete_files(root, &dropped);
    if let Err(e) = history.write(root) {
        log::warn!("{e:#}");
    }
}

#[cfg(test)]
mod tests;
