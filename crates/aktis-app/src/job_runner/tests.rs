use std::path::{Path, PathBuf};

use aktis_scene::Scene;
use aktis_scene::timeline::{Interp, Key, Property, Timeline, Value};
use eframe::egui_wgpu::wgpu;

use super::*;
use crate::job::{JobKind, JobTarget, PtJobSettings};

fn gpu() -> Option<GpuContext> {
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
        max_texture_size: aktis_assets::DEFAULT_MAX_TEXTURE_SIZE,
        world: world.into(),
        radius: 2,
        far_radius: 0,
        center: None,
        min_y: -64,
        max_y: 319,
        memory_budget_gb: 0,
        look: Default::default(),
    };
    let all = crate::loader::Residency {
        preview: true,
        path_tracer: true,
    };
    let mut task = crate::loader::LoadTask::spawn(request, None, all, None, || {});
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
