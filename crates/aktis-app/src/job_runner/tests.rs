use std::path::{Path, PathBuf};

use aktis_scene::Scene;
use aktis_scene::timeline::{Interp, Key, Property, Timeline, Value};
use eframe::egui_wgpu::wgpu;

use super::*;
use crate::job::{FrameOutput, JobKind, JobTarget, PtJobSettings};

/// A test's GPU, held one test at a time. Every test here builds all three engines, and
/// macOS CI's Metal compiler has failed the path tracer pipeline ("Compilation failed")
/// when several tests compiled it at once.
struct TestGpu {
    ctx: GpuContext,
    _turn: std::sync::MutexGuard<'static, ()>,
}

impl std::ops::Deref for TestGpu {
    type Target = GpuContext;
    fn deref(&self) -> &GpuContext {
        &self.ctx
    }
}

fn gpu() -> Option<TestGpu> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    // A failed test poisons the lock; the next one still gets its turn.
    let turn = TURN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let ctx = device()?;
    Some(TestGpu { ctx, _turn: turn })
}

fn device() -> Option<GpuContext> {
    let instance = wgpu::Instance::default();
    let adapter =
        match pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
        {
            Ok(a) => a,
            Err(e) => {
                eprintln!("no GPU adapter ({e}); skipping");
                return None;
            }
        };
    // Software adapters (WARP on Windows CI, llvmpipe) count as "no GPU": they are too
    // slow for these tests and WARP has crashed under them. `shaders_compile_on_any_adapter`
    // in `aktis-pt/tests/pt_gpu.rs` still compiles the shaders there.
    if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
        eprintln!("software adapter ({}); skipping", adapter.get_info().name);
        return None;
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("aktis job test device"),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .ok()?;
    Some(GpuContext { device, queue })
}

struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("aktis-jobrun-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Engines {
    preview: PreviewRenderer,
    pt: PathTracer,
    sp: ShaderPackEngine,
}

impl Engines {
    fn new(gpu: &GpuContext) -> Self {
        Self {
            preview: PreviewRenderer::new(gpu),
            pt: PathTracer::new(gpu),
            sp: ShaderPackEngine::default(),
        }
    }

    fn borrow(&mut self) -> JobEngines<'_> {
        JobEngines {
            preview: &mut self.preview,
            pt: &mut self.pt,
            sp: &mut self.sp,
        }
    }
}

/// A camera flying 1 block per frame along +x over `frames` frames at 30 fps.
fn moving_timeline(base: glam::Vec3, frames: u32) -> Timeline {
    let mut tl = Timeline::default();
    let end = f64::from(frames) / 30.0;
    tl.out_point = end;
    let track = tl.track_mut(Property::CameraPosition);
    for (t, p) in [(0.0, base), (end, base + glam::Vec3::X * frames as f32)] {
        track.set_key(Key {
            time: t,
            value: Value::Vec3(p),
            interp: Interp::Linear,
            in_handle: None,
            out_handle: None,
        });
    }
    tl
}

fn spec(
    engine: EngineChoice,
    scene: Scene,
    timeline: Timeline,
    size: (u32, u32),
    dir: &Path,
) -> JobSpec {
    JobSpec {
        kind: JobKind::Animation,
        engine,
        pt: PtJobSettings {
            spp: 4,
            bounces: 2,
            pbr: true,
            denoise: false,
            temporal_denoise: false,
            lighting: Default::default(),
        },
        scene,
        frames: timeline.frame_range(),
        timeline,
        size,
        target: JobTarget::Sequence {
            dir: dir.to_path_buf(),
            name: "test".into(),
        },
        skip_existing: false,
        shutter_angle: 0,
        output: FrameOutput::default(),
        dumps: None,
        seed_offset: 0,
        follow_camera: false,
    }
}

/// Steps until `done` holds (at most `max` steps).
fn run_until(
    job: &mut JobRunner,
    gpu: &GpuContext,
    engines: &mut Engines,
    max: u32,
    done: impl Fn(&JobRunner) -> bool,
) {
    for _ in 0..max {
        if done(job) {
            return;
        }
        job.step(gpu, &mut engines.borrow());
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("condition not reached: {job:?}");
}

/// Steps until the job stops holding the engines.
fn run(job: &mut JobRunner, gpu: &GpuContext, engines: &mut Engines, max: u32) {
    run_until(job, gpu, engines, max, |j| !j.status().is_active());
}

/// Width and height from a PNG's IHDR chunk.
fn png_size(path: &Path) -> (u32, u32) {
    let bytes = std::fs::read(path).unwrap();
    let be = |i: usize| u32::from_be_bytes(bytes[i..i + 4].try_into().unwrap());
    (be(16), be(20))
}

#[test]
fn renders_every_frame_to_numbered_pngs() {
    let Some(gpu) = gpu() else { return };
    let t = Temp::new("frames");
    let mut engines = Engines::new(&gpu);
    let timeline = moving_timeline(glam::Vec3::new(0.0, 80.0, 0.0), 3);
    for engine in [EngineChoice::Preview, EngineChoice::PathTracer] {
        let s = spec(engine, Scene::default(), timeline.clone(), (40, 22), &t.0);
        let mut job = JobRunner::start(s, &mut engines.borrow());
        run(&mut job, &gpu, &mut engines, 500);
        assert_eq!(*job.status(), JobStatus::Done, "{engine:?}");
        assert_eq!(job.done(), 3);
        for n in 1..=3 {
            let path = t.0.join(format!("test_{n:04}.png"));
            assert_eq!(png_size(&path), (40, 22), "{}", path.display());
        }
        assert!(!t.0.join("test_0004.png").exists());
    }
    // The path tracer's settings are back as they were.
    assert_eq!(engines.pt.settings, PathTracerSettings::default());
}

/// A Follow camera job (M22 task 2) waits before each frame whose camera chunk isn't the
/// area's centre until the app says the world is there, and renders every frame.
#[test]
fn a_follow_camera_job_waits_for_each_new_chunk() {
    let Some(gpu) = gpu() else { return };
    let t = Temp::new("follow");
    let mut engines = Engines::new(&gpu);
    // x from 2 to 42 over 40 frames: chunks 0, 1 and 2.
    let timeline = moving_timeline(glam::Vec3::new(2.0, 80.0, 0.0), 40);
    let mut s = spec(
        EngineChoice::Preview,
        Scene::default(),
        timeline,
        (16, 9),
        &t.0,
    );
    s.follow_camera = true;
    let frames = s.frame_count();
    assert_eq!(s.area_at(s.frames.start), (0, 0));
    let mut job = JobRunner::start(s, &mut engines.borrow());
    let mut slides = Vec::new();
    for _ in 0..5000 {
        if !job.status().is_active() {
            break;
        }
        if let Some((frame, chunk)) = job.next_area() {
            // The frame doesn't start while the area is elsewhere (frames before it may
            // still be written).
            for _ in 0..20 {
                job.step(&gpu, &mut engines.borrow());
            }
            assert_eq!(job.next_area(), Some((frame, chunk)));
            assert_eq!(job.done(), frame - job.spec().frames.start);
            assert_eq!(job.spec().area_at(frame), chunk);
            slides.push((frame, chunk));
            job.set_area(chunk);
        }
        job.step(&gpu, &mut engines.borrow());
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(*job.status(), JobStatus::Done);
    assert_eq!(job.done(), frames);
    let chunks: Vec<_> = slides.iter().map(|s| s.1).collect();
    assert_eq!(chunks, [(0, 0), (1, 0), (2, 0)]);
    // Each slide waits for the first frame in its chunk.
    for (frame, chunk) in &slides[1..] {
        assert_ne!(job.spec().area_at(frame - 1), *chunk);
    }
}

#[test]
fn a_resume_renders_only_missing_frames() {
    let Some(gpu) = gpu() else { return };
    let t = Temp::new("resume");
    let mut engines = Engines::new(&gpu);
    let timeline = moving_timeline(glam::Vec3::new(0.0, 80.0, 0.0), 4);
    std::fs::write(t.0.join("test_0002.png"), b"kept").unwrap();
    let s = JobSpec {
        skip_existing: true,
        ..spec(
            EngineChoice::Preview,
            Scene::default(),
            timeline,
            (24, 16),
            &t.0,
        )
    };
    let mut job = JobRunner::start(s, &mut engines.borrow());
    assert_eq!(job.total(), 3);
    run(&mut job, &gpu, &mut engines, 500);
    assert_eq!(*job.status(), JobStatus::Done);
    assert_eq!(job.done(), 3);
    assert_eq!(std::fs::read(t.0.join("test_0002.png")).unwrap(), b"kept");
    assert_eq!(png_size(&t.0.join("test_0004.png")), (24, 16));
    // No temporary files left behind.
    let names: Vec<String> = std::fs::read_dir(&t.0)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(names.iter().all(|n| n.ends_with(".png")), "{names:?}");
}

#[test]
fn pause_finishes_the_frame_and_cancel_stops() {
    let Some(gpu) = gpu() else { return };
    let t = Temp::new("pause");
    let mut engines = Engines::new(&gpu);
    let timeline = moving_timeline(glam::Vec3::new(0.0, 80.0, 0.0), 200);
    let s = spec(
        EngineChoice::Preview,
        Scene::default(),
        timeline,
        (32, 18),
        &t.0,
    );
    let mut job = JobRunner::start(s, &mut engines.borrow());
    job.step(&gpu, &mut engines.borrow());
    job.pause();
    assert_eq!(*job.status(), JobStatus::Pausing);
    run_until(&mut job, &gpu, &mut engines, 500, |j| {
        *j.status() == JobStatus::Paused
    });
    let done = job.done();
    assert!(done < 200);
    // Paused: nothing more happens.
    for _ in 0..5 {
        job.step(&gpu, &mut engines.borrow());
    }
    assert_eq!(job.done(), done);
    job.resume();
    assert_eq!(*job.status(), JobStatus::Rendering);
    job.step(&gpu, &mut engines.borrow());
    job.cancel(&mut engines.borrow());
    assert_eq!(*job.status(), JobStatus::Cancelled);
    assert!(job.done() < 200);
    let files = std::fs::read_dir(&t.0).unwrap().count();
    assert!(files >= done as usize, "frames written so far stay");
}

#[test]
fn a_write_error_fails_the_job() {
    let Some(gpu) = gpu() else { return };
    let mut engines = Engines::new(&gpu);
    let timeline = moving_timeline(glam::Vec3::ZERO, 2);
    let missing = std::env::temp_dir().join("aktis-no-such-dir/deeper");
    let s = spec(
        EngineChoice::Preview,
        Scene::default(),
        timeline,
        (16, 16),
        &missing,
    );
    let mut job = JobRunner::start(s, &mut engines.borrow());
    run(&mut job, &gpu, &mut engines, 500);
    assert!(
        matches!(job.status(), JobStatus::Failed(e) if e.contains("can't write")),
        "{:?}",
        job.status()
    );
}

/// Opt-in (`AKTIS_TEST_CLIENT_JAR` + `AKTIS_TEST_WORLD`, radius 2 around spawn): renders a
/// 10-frame job at 320×180 with the preview and with the path tracer at 4 spp along a
/// moving camera, and checks names, sizes and that the frames differ.
#[test]
fn real_world_ten_frame_job() {
    let (Ok(jar), Ok(world)) = (
        std::env::var("AKTIS_TEST_CLIENT_JAR"),
        std::env::var("AKTIS_TEST_WORLD"),
    ) else {
        eprintln!("AKTIS_TEST_CLIENT_JAR / AKTIS_TEST_WORLD not set; skipping");
        return;
    };
    let Some(gpu) = gpu() else { return };
    let request = crate::loader::LoadRequest {
        jar: jar.into(),
        packs: Vec::new(),
        mods: Vec::new(),
        max_texture_size: aktis_assets::DEFAULT_MAX_TEXTURE_SIZE,
        world: world.into(),
        radius: 2,
        far_radius: 0,
        center: None,
        min_y: -64,
        max_y: 319,
        memory_budget_gb: 0,
        look: Default::default(),
        chunks: None,
        structure: None,
    };
    let all = crate::loader::Residency {
        preview: true,
        path_tracer: true,
    };
    let mut task =
        crate::loader::LoadTask::spawn(request, Default::default(), None, all, None, None, || {});
    let mut w = loop {
        match task.poll() {
            crate::loader::LoadPoll::Running => std::thread::sleep(Duration::from_millis(20)),
            crate::loader::LoadPoll::Finished(r) => break r.unwrap(),
        }
    };
    let mesh = w.mesh.take().expect("mesh asked for");
    let quad_grid = w.quad_grid.take().expect("quad grid asked for");
    let mut engines = Engines::new(&gpu);
    engines
        .preview
        .upload_world(&gpu, &mesh, w.assets.textures())
        .unwrap();
    engines
        .pt
        .upload_world(&gpu, &quad_grid, mesh.origin, w.assets.textures())
        .unwrap();
    let eye = w.center.as_vec3() + glam::Vec3::new(0.5, 30.0, 0.5);
    let mut scene = Scene::default();
    scene.camera.pitch = 45.0;
    let timeline = moving_timeline(eye, 10);
    let t = Temp::new("real");
    for engine in [EngineChoice::Preview, EngineChoice::PathTracer] {
        let dir = t.0.join(format!("{engine:?}"));
        std::fs::create_dir_all(&dir).unwrap();
        let s = spec(engine, scene.clone(), timeline.clone(), (320, 180), &dir);
        let started = Instant::now();
        let mut job = JobRunner::start(s, &mut engines.borrow());
        run(&mut job, &gpu, &mut engines, 20_000);
        assert_eq!(*job.status(), JobStatus::Done, "{engine:?}");
        eprintln!(
            "{engine:?}: 10 frames in {:.2} s",
            started.elapsed().as_secs_f64()
        );
        let frames: Vec<Vec<u8>> = (1..=10)
            .map(|n| {
                let path = dir.join(format!("test_{n:04}.png"));
                assert_eq!(png_size(&path), (320, 180));
                std::fs::read(&path).unwrap()
            })
            .collect();
        assert_ne!(frames[0], frames[9], "{engine:?}: the camera moved");
    }
}

/// M15 task 1: every format from both kinds of source (the preview's 8-bit image, the path
/// tracer's radiance), and an EXR copy beside a path-traced PNG with the noisy layer.
#[test]
fn writes_every_format_and_exr_copies() {
    let Some(gpu) = gpu() else { return };
    let t = Temp::new("formats");
    let mut engines = Engines::new(&gpu);
    let timeline = moving_timeline(glam::Vec3::new(0.0, 80.0, 0.0), 1);
    for engine in [EngineChoice::Preview, EngineChoice::PathTracer] {
        for format in ImageFormat::ALL {
            let dir = t.0.join(format!("{engine:?}-{format:?}"));
            std::fs::create_dir_all(&dir).unwrap();
            let mut s = spec(engine, Scene::default(), timeline.clone(), (20, 12), &dir);
            s.output.format = format;
            let mut job = JobRunner::start(s, &mut engines.borrow());
            run(&mut job, &gpu, &mut engines, 500);
            assert_eq!(*job.status(), JobStatus::Done, "{engine:?} {format:?}");
            let path = dir.join(format!("test_0001.{}", format.extension()));
            if format == ImageFormat::Exr {
                let image = export::read_exr(&path).unwrap();
                assert_eq!(image.size, (20, 12));
                assert!(image.rgba.iter().all(|p| p[3] == 1.0));
            } else {
                let image = ::image::open(&path).unwrap();
                assert_eq!((image.width(), image.height()), (20, 12));
                let want = match format {
                    ImageFormat::Png16 => ::image::ColorType::Rgba16,
                    ImageFormat::Jpeg => ::image::ColorType::Rgb8,
                    _ => ::image::ColorType::Rgba8,
                };
                assert_eq!(image.color(), want, "{engine:?} {format:?}");
            }
        }
    }

    // A path-traced still with an EXR copy: the PNG is the copy tonemapped. With denoise
    // (OIDN builds) the copy carries the raw image as `noisy`.
    let dir = t.0.join("copy");
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = spec(
        EngineChoice::PathTracer,
        Scene::default(),
        timeline.clone(),
        (20, 12),
        &dir,
    );
    s.kind = JobKind::Still;
    s.frames = 0..1;
    s.target = JobTarget::File(dir.join("0001.png"));
    s.output.exr_copy = true;
    s.pt.denoise = denoise::AVAILABLE;
    let mut job = JobRunner::start(s, &mut engines.borrow());
    run(&mut job, &gpu, &mut engines, 2000);
    assert_eq!(*job.status(), JobStatus::Done);
    let copy = export::read_exr(&dir.join("0001.exr")).unwrap();
    let png = ::image::open(dir.join("0001.png")).unwrap().to_rgba8();
    let tonemapped = copy.to_srgb8(Some(aktis_scene::Tonemapper::Aces));
    assert_eq!(png.into_raw(), tonemapped);
    if denoise::AVAILABLE {
        let noisy = export::read_exr_layer(&dir.join("0001.exr"), "noisy").unwrap();
        assert_eq!(noisy.size, (20, 12));
    }
}

/// M15 tasks 3–4: with passes an EXR frame holds the pass layers, unmixed, next to the
/// mixed beauty.
#[test]
fn exr_frames_hold_the_pass_layers() {
    let Some(gpu) = gpu() else { return };
    let t = Temp::new("passes");
    let mut engines = Engines::new(&gpu);
    let timeline = moving_timeline(glam::Vec3::new(0.0, 80.0, 0.0), 1);
    let mut scene = Scene::default();
    scene.post.light_groups.sky.strength = 0.5;
    let mut s = spec(EngineChoice::PathTracer, scene, timeline, (20, 12), &t.0);
    s.output.format = ImageFormat::Exr;
    s.pt.lighting.passes = true;
    s.pt.denoise = false;
    let mut job = JobRunner::start(s, &mut engines.borrow());
    run(&mut job, &gpu, &mut engines, 500);
    assert_eq!(*job.status(), JobStatus::Done);
    let path = t.0.join("test_0001.exr");
    let beauty = export::read_exr(&path).unwrap();
    let rgb = |name| export::read_exr_channels(&path, name, export::ExrLayer::RGB).unwrap();
    let (sun, sky, block) = (rgb("sun"), rgb("sky"), rgb("block"));
    for name in ["emission", "albedo"] {
        assert_eq!(rgb(name).size, (20, 12), "{name}");
    }
    let normal = export::read_exr_channels(&path, "normal", export::ExrLayer::XYZ).unwrap();
    let depth = export::read_exr_channels(&path, "depth", export::ExrLayer::Z).unwrap();
    assert_eq!((normal.size, depth.size), ((20, 12), (20, 12)));
    // No world: every sample reaches the sky, so there is no depth.
    assert!(
        depth
            .rgba
            .iter()
            .all(|p| p[0] == aktis_pt::passes::NO_DEPTH)
    );
    for i in 0..beauty.rgba.len() {
        for c in 0..3 {
            let want = sun.rgba[i][c] + 0.5 * sky.rgba[i][c] + block.rgba[i][c];
            let got = beauty.rgba[i][c];
            assert!(
                (got - want).abs() <= 1e-4 * want.max(1.0),
                "pixel {i}: {got} vs {want}"
            );
        }
    }
    assert!(sky.rgba.iter().any(|p| p[2] > 0.0));
}

/// M21 task 10: Pass PNGs are the EXR copy's light layers tonemapped, and the render
/// writes the image whatever the viewport shows (its Show comes back afterwards).
#[test]
fn pass_pngs_are_the_exr_layers_tonemapped() {
    let Some(gpu) = gpu() else { return };
    let t = Temp::new("pass_pngs");
    let mut engines = Engines::new(&gpu);
    engines.pt.settings.show = aktis_pt::passes::Show::Sun;
    let timeline = moving_timeline(glam::Vec3::new(0.0, 80.0, 0.0), 1);
    let mut scene = Scene::default();
    scene.camera.exposure = 0.5;
    let mut s = spec(EngineChoice::PathTracer, scene, timeline, (20, 12), &t.0);
    s.kind = JobKind::Still;
    s.frames = 0..1;
    s.target = JobTarget::File(t.0.join("0001.png"));
    s.output.exr_copy = true;
    s.output.pass_pngs = true;
    s.pt.lighting.passes = true;
    s.pt.denoise = false;
    let mut job = JobRunner::start(s, &mut engines.borrow());
    run(&mut job, &gpu, &mut engines, 500);
    assert_eq!(*job.status(), JobStatus::Done);
    assert_eq!(engines.pt.settings.show, aktis_pt::passes::Show::Sun);
    let exr = t.0.join("0001.exr");
    let tonemapper = Some(aktis_scene::Tonemapper::Aces);
    let png = |name: &str| ::image::open(t.0.join(name)).unwrap().to_rgba8().into_raw();
    let copy = export::read_exr(&exr).unwrap();
    assert_eq!(
        png("0001.png"),
        copy.to_srgb8(tonemapper),
        "the image, not the sun"
    );
    for show in aktis_pt::passes::Show::PASSES {
        let layer = export::read_exr_channels(&exr, show.name(), export::ExrLayer::RGB).unwrap();
        let file = format!("0001_{}.png", show.name());
        assert_eq!(png(&file), layer.to_srgb8(tonemapper), "{file}");
    }
}

/// M15 task 5: a 256-spp frame with a snapshot every 64 samples saves three (64, 128, 192;
/// the finished frame is the file itself).
#[test]
fn snapshots_every_n_samples() {
    let Some(gpu) = gpu() else { return };
    let t = Temp::new("snapshots");
    let mut engines = Engines::new(&gpu);
    let timeline = moving_timeline(glam::Vec3::new(0.0, 80.0, 0.0), 1);
    let mut s = spec(
        EngineChoice::PathTracer,
        Scene::default(),
        timeline,
        (16, 8),
        &t.0,
    );
    s.kind = JobKind::Still;
    s.frames = 0..1;
    s.target = JobTarget::File(t.0.join("0007.png"));
    s.pt.spp = 256;
    s.output.snapshot_every = 64;
    let mut job = JobRunner::start(s, &mut engines.borrow());
    run(&mut job, &gpu, &mut engines, 5000);
    assert_eq!(*job.status(), JobStatus::Done);
    let mut names: Vec<String> = std::fs::read_dir(&t.0)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "0007.png",
            "0007_s0064.png",
            "0007_s0128.png",
            "0007_s0192.png"
        ]
    );
    assert_eq!(png_size(&t.0.join("0007_s0128.png")), (16, 8));
}

/// M15 task 6: a kept dump continues into the image of a straight render; a frame that
/// finishes deletes its dump; a dump of another project is not used.
#[test]
fn frames_continue_from_their_dumps() {
    use aktis_pt::dump::Dump;
    let Some(gpu) = gpu() else { return };
    let t = Temp::new("dumps");
    let mut engines = Engines::new(&gpu);
    let still = |spp: u32, file: &str, keep: bool, hash: u64| {
        let mut s = spec(
            EngineChoice::PathTracer,
            Scene::default(),
            Timeline::default(),
            (24, 16),
            &t.0,
        );
        s.kind = JobKind::Still;
        s.frames = 0..1;
        s.target = JobTarget::File(t.0.join(file));
        s.pt.spp = spp;
        s.dumps = Some(crate::dumps::DumpPlan {
            dir: t.0.join("dumps"),
            file: None,
            every: Some(Duration::ZERO),
            keep,
            hash,
            project: "[engine]\n".into(),
        });
        s
    };
    let mut render = |s: JobSpec| {
        let mut job = JobRunner::start(s, &mut engines.borrow());
        run(&mut job, &gpu, &mut engines, 2000);
        assert_eq!(*job.status(), JobStatus::Done);
        job.wait_for_writes();
    };
    let dump_of = |file: &str| t.0.join("dumps").join(file.replace(".png", ".dump"));

    // 8 spp, dump kept; then 16 from it; and 16 straight.
    render(still(8, "a.png", true, 7));
    let half = Dump::read(&dump_of("a.png"), true).unwrap();
    assert_eq!(half.samples(), 8);
    assert_eq!(half.ranges, aktis_pt::dump::one_range(0, 8));
    assert_eq!(half.project, "[engine]\n");
    render(still(16, "a.png", false, 7));
    assert!(
        !dump_of("a.png").exists(),
        "a finished frame drops its dump"
    );
    render(still(16, "b.png", false, 7));
    let continued = std::fs::read(t.0.join("a.png")).unwrap();
    assert_eq!(continued, std::fs::read(t.0.join("b.png")).unwrap());

    // A doctored dump (beauty zeroed) is continued from: the image is darker. With another
    // hash it is ignored and replaced.
    let mut dark = half.clone();
    for (i, v) in dark.accumulation.accum.iter_mut().enumerate() {
        if i % dark.accumulation.layers as usize == 0 {
            v[0] = 0.0;
            v[1] = 0.0;
            v[2] = 0.0;
        }
    }
    dark.write(&dump_of("c.png")).unwrap();
    render(still(16, "c.png", false, 7));
    let mean = |file: &str| {
        let img = image::open(t.0.join(file)).unwrap().to_rgb8();
        img.pixels()
            .map(|p| u64::from(p[0]) + u64::from(p[1]))
            .sum::<u64>()
    };
    assert!(mean("c.png") < mean("b.png"), "the doctored dump was used");
    dark.write(&dump_of("d.png")).unwrap();
    render(still(16, "d.png", false, 99));
    assert_eq!(
        std::fs::read(t.0.join("d.png")).unwrap(),
        continued,
        "another project's dump is ignored"
    );
}

/// M15 task 9: a still too large for the (capped) tile limit renders in tiles into the same
/// image as a whole render; its tiles' dumps resume it tile by tile; Stop's image holds the
/// tiles done and the rest is transparent; with denoise the tiles are denoised one by one.
#[test]
fn tiled_frames_equal_whole_frames_and_resume_by_tile() {
    let Some(gpu) = gpu() else { return };
    let t = Temp::new("tiles");
    let mut engines = Engines::new(&gpu);
    let still = |spp: u32, file: &str, dumps: Option<bool>| {
        let mut s = spec(
            EngineChoice::PathTracer,
            Scene::default(),
            Timeline::default(),
            (40, 30),
            &t.0,
        );
        s.kind = JobKind::Still;
        s.frames = 0..1;
        s.target = JobTarget::File(t.0.join(file));
        s.output.format = ImageFormat::Exr;
        s.pt.spp = spp;
        s.dumps = dumps.map(|keep| crate::dumps::DumpPlan {
            dir: t.0.join("dumps"),
            file: None,
            every: None,
            keep,
            hash: 5,
            project: "[engine]\n".into(),
        });
        s
    };
    let render = |engines: &mut Engines, s: JobSpec| {
        let mut job = JobRunner::start(s, &mut engines.borrow());
        run(&mut job, &gpu, engines, 4000);
        assert_eq!(*job.status(), JobStatus::Done);
        job.wait_for_writes();
    };
    let read = |file: &str| export::read_exr(&t.0.join(file)).unwrap();

    render(&mut engines, still(16, "whole.exr", None));
    engines.pt.set_max_tile_side(Some(24));
    render(&mut engines, still(16, "tiled.exr", None));
    assert_eq!(read("tiled.exr").rgba, read("whole.exr").rgba);

    // 8 spp with the tiles' dumps kept, then on to 16 from them.
    render(&mut engines, still(8, "a.exr", Some(true)));
    let tile_dumps = crate::dumps::tile_files(&t.0.join("dumps").join("a.dump"));
    assert_eq!(tile_dumps.len(), 4, "{tile_dumps:?}");
    let first = aktis_pt::dump::Dump::read(&tile_dumps[0], false).unwrap();
    assert_eq!(first.samples(), 8);
    assert_eq!(first.accumulation.tile.unwrap().image, (40, 30));
    render(&mut engines, still(16, "a.exr", Some(false)));
    assert_eq!(read("a.exr").rgba, read("whole.exr").rgba);
    assert!(
        crate::dumps::tile_files(&t.0.join("dumps").join("a.dump")).is_empty(),
        "a finished frame drops its tiles' dumps"
    );

    // Stop in the second tile (2048 spp: more than one step renders): the streamed file is
    // finished with the first tile and the second as far as it got, the other tiles
    // transparent.
    let mut job = JobRunner::start(still(2048, "b.exr", None), &mut engines.borrow());
    run_until(&mut job, &gpu, &mut engines, 4000, |j| {
        j.tile_progress() == Some((2, 4))
    });
    while engines.pt.progress().map_or(0, |p| p.samples) < 2 {
        job.step(&gpu, &mut engines.borrow());
    }
    assert!(job.overview().is_some());
    assert_eq!(
        job.partial_image(&gpu, &engines.borrow()).unwrap(),
        None,
        "a streamed frame keeps no image"
    );
    assert!(job.stop_streamed(&gpu, &engines.borrow()).unwrap());
    job.cancel(&mut engines.borrow());
    job.wait_for_writes();
    assert_eq!(engines.pt.tile(), None, "the engine renders whole again");
    let stopped = read("b.exr");
    assert_eq!(stopped.size, (40, 30));
    let plan = TilePlan::new((40, 30), tiles::Limit::of_device(24, u64::MAX, 1), 0);
    let at = |t: usize| {
        let c = plan.tiles[t].core;
        (c.y * 40 + c.x) as usize
    };
    assert!(stopped.rgba[at(0)][3] > 0.0, "the first tile is in");
    assert!(stopped.rgba[at(1)][3] > 0.0, "the current tile is in");
    assert_eq!(stopped.rgba[at(3)], [0.0; 4], "the last tile isn't");
    assert!(!t.0.join("b.exr.part").exists());

    // Cancel without Stop leaves no file.
    let mut job = JobRunner::start(still(2048, "gone.exr", None), &mut engines.borrow());
    run_until(&mut job, &gpu, &mut engines, 4000, |j| {
        j.tile_progress() == Some((2, 4))
    });
    job.cancel(&mut engines.borrow());
    job.wait_for_writes();
    assert!(!t.0.join("gone.exr").exists() && !t.0.join("gone.exr.part").exists());

    // A JPEG frame is put together in memory: Stop takes its image from there.
    let mut j = still(1 << 20, "d.jpg", None);
    j.output.format = ImageFormat::Jpeg;
    let mut job = JobRunner::start(j, &mut engines.borrow());
    while engines.pt.progress().map_or(0, |p| p.samples) < 2 {
        job.step(&gpu, &mut engines.borrow());
    }
    assert_eq!(job.tile_progress(), Some((1, 4)));
    assert!(!job.stop_streamed(&gpu, &engines.borrow()).unwrap());
    let (image, _, _) = job.partial_image(&gpu, &engines.borrow()).unwrap().unwrap();
    assert_eq!(image.size, (40, 30));
    assert!(image.rgba[0][3] > 0.0, "the current tile is in");
    assert_eq!(*image.rgba.last().unwrap(), [0.0; 4], "the last tile isn't");
    job.cancel(&mut engines.borrow());

    // Denoised per tile (OIDN builds): the image is complete and has its noisy layer.
    if denoise::AVAILABLE {
        let mut s = still(16, "c.exr", None);
        s.pt.denoise = true;
        render(&mut engines, s);
        let c = read("c.exr");
        assert_eq!(c.size, (40, 30));
        assert!(c.rgba.iter().all(|p| p[3] > 0.0));
        let noisy = export::read_exr_layer(&t.0.join("c.exr"), "noisy").unwrap();
        assert_eq!(noisy.rgba, read("whole.exr").rgba);
    }
    engines.pt.set_max_tile_side(None);
}

/// M22 task 7: streamed tiled frames (16-bit PNG, its EXR copy with the pass layers, the
/// pass PNGs) and a tiled JPEG (put together in memory) equal the whole frames; the writer
/// never holds more than a row of tiles per PNG and a tile per EXR.
#[test]
fn streamed_tiled_frames_equal_whole_frames() {
    let Some(gpu) = gpu() else { return };
    let t = Temp::new("streamed");
    let mut engines = Engines::new(&gpu);
    let still = |file: &str, format: ImageFormat| {
        let timeline = moving_timeline(glam::Vec3::new(0.0, 80.0, 0.0), 1);
        let mut scene = Scene::default();
        scene.camera.exposure = 0.5;
        let mut s = spec(EngineChoice::PathTracer, scene, timeline, (41, 29), &t.0);
        s.kind = JobKind::Still;
        s.frames = 0..1;
        s.target = JobTarget::File(t.0.join(file));
        s.output.format = format;
        s.output.exr_copy = true;
        s.output.pass_pngs = true;
        s.pt.lighting.passes = true;
        s.pt.spp = 8;
        s
    };
    let render = |engines: &mut Engines, s: JobSpec| {
        let mut job = JobRunner::start(s, &mut engines.borrow());
        run(&mut job, &gpu, engines, 4000);
        assert_eq!(*job.status(), JobStatus::Done);
        job.wait_for_writes();
    };
    let png16 = |name: &str| {
        ::image::open(t.0.join(name))
            .unwrap()
            .to_rgba16()
            .into_raw()
    };
    let png8 = |name: &str| ::image::open(t.0.join(name)).unwrap().to_rgba8().into_raw();
    let layer = |name: &str, layer: &str| {
        export::read_exr_channels(&t.0.join(name), layer, export::ExrLayer::RGB).unwrap()
    };

    render(&mut engines, still("whole.png", ImageFormat::Png16));
    render(&mut engines, still("whole.jpg", ImageFormat::Jpeg));
    engines.pt.set_max_tile_side(Some(16));
    streamed::PEAK_BUFFERED.store(0, Ordering::Relaxed);
    render(&mut engines, still("tiled.png", ImageFormat::Png16));
    render(&mut engines, still("tiled.jpg", ImageFormat::Jpeg));
    engines.pt.set_max_tile_side(None);

    assert_eq!(png16("tiled.png"), png16("whole.png"));
    assert_eq!(
        export::read_exr(&t.0.join("tiled.exr")).unwrap(),
        export::read_exr(&t.0.join("whole.exr")).unwrap()
    );
    for show in aktis_pt::passes::Show::PASSES {
        let name = show.name();
        assert_eq!(layer("tiled.exr", name), layer("whole.exr", name), "{name}");
        let file = |stem: &str| format!("{stem}_{name}.png");
        assert_eq!(png8(&file("tiled")), png8(&file("whole")), "{name}");
    }
    assert_eq!(png8("tiled.jpg"), png8("whole.jpg"));
    let leftovers: Vec<_> = std::fs::read_dir(&t.0)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().is_some_and(|x| x == "part"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");

    // 41 × 29 in 14 × 15 tiles: a band of a 16-bit PNG is 41 × 15 × 8 bytes, of an 8-bit
    // pass PNG 41 × 15 × 4; an EXR tile is 14 × 15 pixels of its channels (fewer than 64).
    let peak = streamed::PEAK_BUFFERED.load(Ordering::Relaxed);
    let passes = aktis_pt::passes::Show::PASSES.len() as u64;
    let bands = 41 * 15 * 8 + passes * 41 * 15 * 4;
    let exr_tile = 14 * 15 * 4 * 64;
    assert!(peak > 0 && peak <= bands + exr_tile, "{peak}");
}

/// The process's resident memory in KiB (`ps`; `None` where there is none, as on Windows).
fn resident_kib() -> Option<u64> {
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

/// M22 task 7, opt-in (`AKTIS_TEST_BIG_RENDER=1`; minutes, and several GB of disk): a
/// 32 768² still at 1 spp streams to a PNG and its EXR copy, and the writer never holds more
/// than a row of tiles of the PNG and one tile of the EXR. Prints the peak resident memory.
#[test]
fn big_renders_stream_within_a_row_of_tiles() {
    if std::env::var_os("AKTIS_TEST_BIG_RENDER").is_none() {
        eprintln!("set AKTIS_TEST_BIG_RENDER=1 to run");
        return;
    }
    let Some(gpu) = gpu() else { return };
    let t = Temp::new("big");
    let mut engines = Engines::new(&gpu);
    const SIDE: u32 = 32768;
    let mut s = spec(
        EngineChoice::PathTracer,
        Scene::default(),
        moving_timeline(glam::Vec3::new(0.0, 80.0, 0.0), 1),
        (SIDE, SIDE),
        &t.0,
    );
    s.kind = JobKind::Still;
    s.frames = 0..1;
    s.target = JobTarget::File(t.0.join("big.png"));
    s.output.exr_copy = true;
    s.pt.spp = 1;
    streamed::PEAK_BUFFERED.store(0, Ordering::Relaxed);
    let started = Instant::now();
    let mut job = JobRunner::start(s, &mut engines.borrow());
    let peak = std::cell::Cell::new(resident_kib().unwrap_or(0));
    let steps = std::cell::Cell::new(0u32);
    run_until(&mut job, &gpu, &mut engines, 10_000_000, |j| {
        steps.set(steps.get() + 1);
        if steps.get().is_multiple_of(16) {
            peak.set(peak.get().max(resident_kib().unwrap_or(0)));
        }
        !j.status().is_active()
    });
    assert_eq!(*job.status(), JobStatus::Done);
    let tile = job.tiles.as_ref().expect("tiled").tiles[0].core;
    job.wait_for_writes();
    assert_eq!(png_size(&t.0.join("big.png")), (SIDE, SIDE));
    let buffered = streamed::PEAK_BUFFERED.load(Ordering::Relaxed);
    let band = u64::from(SIDE) * u64::from(tile.height) * 4;
    let exr_tile = tile.pixels() * 16;
    eprintln!(
        "{SIDE}² in {}×{} tiles: {:.0} s; writer held at most {} MiB (bound {} MiB); peak \
         resident {} MiB; PNG {} MiB, EXR {} MiB",
        tile.width,
        tile.height,
        started.elapsed().as_secs_f64(),
        buffered >> 20,
        (band + exr_tile) >> 20,
        peak.get() >> 10,
        std::fs::metadata(t.0.join("big.png")).map_or(0, |m| m.len() >> 20),
        std::fs::metadata(t.0.join("big.exr")).map_or(0, |m| m.len() >> 20),
    );
    assert!(
        buffered <= band + exr_tile,
        "{buffered} > {}",
        band + exr_tile
    );
}

/// A handmade world for the path tracer: a stone floor (a noisy grey texture) from −8 to 23
/// with a few columns, meshed as the app does.
fn floor_world(gpu: &GpuContext, engines: &mut Engines, t: &crate::loader::tests::Temp) {
    use aktis_world::{BlockGrid, BlockState, Selection};
    let jar = crate::loader::tests::jar(t);
    let mut seed = 12345u32;
    let stone = ::image::RgbaImage::from_fn(16, 16, |_, _| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let v = 80 + (seed >> 24) as u8 / 2;
        ::image::Rgba([v, v, v, 255])
    });
    let png = jar.join("assets/minecraft/textures/block/stone.png");
    std::fs::create_dir_all(png.parent().unwrap()).unwrap();
    stone.save(png).unwrap();
    let mut grid = BlockGrid::new(Selection::new(
        glam::IVec3::splat(-8),
        glam::IVec3::splat(23),
    ));
    let id = grid
        .states_mut()
        .intern(BlockState::new("minecraft:stone"))
        .unwrap();
    for x in -8..24 {
        for z in -8..24 {
            grid.set(glam::IVec3::new(x, 0, z), id);
        }
    }
    for (x, z) in [(2, 6), (5, 9), (8, 5), (11, 10)] {
        for y in 1..4 {
            grid.set(glam::IVec3::new(x, y, z), id);
        }
    }
    let (stack, _) = aktis_assets::AssetStack::open(&jar, &[]).unwrap();
    let assets = aktis_render::mesh::MeshAssets::build_for_grid(
        &stack,
        &grid,
        &[],
        &aktis_assets::Skins::new(),
        aktis_assets::DEFAULT_MAX_TEXTURE_SIZE,
    );
    let mesh = std::sync::Arc::new(crate::loader::build_mesh(&grid, &[], &assets));
    let world = std::sync::Arc::new(crate::shader_pack::PackWorld {
        grid: std::sync::Arc::new(grid),
        entities: std::sync::Arc::default(),
        assets: std::sync::Arc::new(assets),
        celestial: aktis_sp::sky::CelestialTextures::load(&stack),
        stack: std::sync::Arc::new(stack),
        render_distance: 24.0,
        far: None,
        mesh,
    });
    let wanted = crate::loader::Residency {
        preview: false,
        path_tracer: true,
    };
    let mut task = crate::loader::MeshTask::spawn(std::sync::Arc::clone(&world), 1, wanted, || {});
    let g = loop {
        if let Some(g) = task.poll() {
            break g;
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    engines
        .pt
        .upload_world(
            gpu,
            g.quad_grid.as_ref().unwrap(),
            g.mesh.origin,
            world.assets.textures(),
        )
        .unwrap();
}

/// Mean absolute difference of the RGB values of consecutive PNG frames `1..=n` in `dir`.
fn flicker(dir: &Path, n: u32) -> f64 {
    let frames: Vec<Vec<u8>> = (1..=n)
        .map(|i| {
            ::image::open(dir.join(format!("test_{i:04}.png")))
                .unwrap()
                .to_rgb8()
                .into_raw()
        })
        .collect();
    let mut sum = 0.0;
    let mut count = 0.0;
    for w in frames.windows(2) {
        for (a, b) in w[0].iter().zip(&w[1]) {
            sum += f64::from((i16::from(*a) - i16::from(*b)).unsigned_abs());
            count += 1.0;
        }
    }
    sum / count
}

/// M20 task 5: temporal denoising calms the flicker of a slow pan over a handmade floor:
/// the mean frame-to-frame difference drops by at least half (OIDN builds; measured on Metal:
/// 7.9 → 2.5 per channel).
#[test]
fn temporal_denoising_lowers_frame_to_frame_flicker() {
    let Some(gpu) = gpu() else { return };
    if !denoise::AVAILABLE {
        return;
    }
    let t = crate::loader::tests::Temp::new("temporal-job");
    let mut engines = Engines::new(&gpu);
    floor_world(&gpu, &mut engines, &t);
    let mut scene = Scene::default();
    scene.camera.pitch = 40.0;
    scene.camera.yaw = -30.0;
    // A slow pan: 0.02 blocks a frame, so the picture barely moves and the difference
    // between frames is mostly noise.
    const FRAMES: u32 = 8;
    let mut timeline = moving_timeline(glam::Vec3::new(0.5, 9.0, -4.0), FRAMES);
    let track = timeline.track_mut(Property::CameraPosition);
    let end = track.keys[1].time;
    track.set_key(Key {
        time: end,
        value: Value::Vec3(glam::Vec3::new(0.5 + 0.02 * FRAMES as f32, 9.0, -4.0)),
        interp: Interp::Linear,
        in_handle: None,
        out_handle: None,
    });
    let mut diffs = Vec::new();
    for temporal in [false, true] {
        let dir = t.0.join(format!("temporal-{temporal}"));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = spec(
            EngineChoice::PathTracer,
            scene.clone(),
            timeline.clone(),
            (64, 48),
            &dir,
        );
        s.pt.spp = 2;
        s.pt.denoise = true;
        s.pt.temporal_denoise = temporal;
        assert_eq!(s.wants_temporal(), temporal);
        let mut job = JobRunner::start(s, &mut engines.borrow());
        run(&mut job, &gpu, &mut engines, 20_000);
        assert_eq!(*job.status(), JobStatus::Done);
        diffs.push(flicker(&dir, FRAMES));
    }
    eprintln!(
        "flicker: {:.3} per channel → {:.3} with temporal",
        diffs[0], diffs[1]
    );
    assert!(diffs[1] < diffs[0] * 0.5, "{diffs:?}");
    // The job gives the engine back without the depth feature.
    assert!(engines.pt.read_depth(&gpu).unwrap().is_none());
}
