//! M7 close-out benchmark (opt-in): frame times of render jobs per engine at 1080p on a real
//! world, the shader-pack warm-up check and ffmpeg encode times. Prints a table; asserts
//! only that every job finishes.
//!
//! ```sh
//! AKTIS_BENCH=1 AKTIS_TEST_CLIENT_JAR=… AKTIS_TEST_WORLD=… \
//! AKTIS_BENCH_PACKS="…/BSL_v10.1.8.zip:…/ComplementaryReimagined_r5.10.zip" \
//! cargo test --release -p aktis-app bench -- --nocapture --test-threads 1
//! ```
//!
//! Optional: `AKTIS_TEST_RADIUS` (default 8), `AKTIS_BENCH_FRAMES` (default 30),
//! `AKTIS_BENCH_SPP` (default 256). Build with `--features denoise` to time denoised
//! path-tracer frames.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use aktis_render::{FrameInput, GpuContext, RenderEngine, readback};
use aktis_scene::Scene;
use aktis_scene::timeline::{Interp, Key, Property, Timeline, Value};
use eframe::egui_wgpu::wgpu;
use glam::Vec3;

use super::*;
use crate::job::{JobKind, JobTarget, PtJobSettings};
use crate::shader_pack::PackWorld;

fn gpu() -> Option<GpuContext> {
    let instance = wgpu::Instance::default();
    let adapter =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
            .ok()?;
    eprintln!("adapter: {}", adapter.get_info().name);
    // Software adapters (WARP on Windows CI, llvmpipe) count as "no GPU": they are too
    // slow for these tests and WARP has crashed under them. `shaders_compile_on_any_adapter`
    // in `aktis-pt/tests/pt_gpu.rs` still compiles the shaders there.
    if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
        eprintln!("software adapter ({}); skipping", adapter.get_info().name);
        return None;
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("aktis bench device"),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .ok()?;
    Some(GpuContext { device, queue })
}

fn env_num<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// A slow forward flight with a turn: `frames` frames at 30 fps from `eye`.
fn flight(eye: Vec3, frames: u32) -> (Scene, Timeline) {
    let mut scene = Scene::default();
    scene.camera.pitch = 25.0;
    scene.sun.altitude = 40.0;
    let mut tl = Timeline::default();
    let end = f64::from(frames) / 30.0;
    tl.duration = end.max(1.0);
    tl.out_point = end;
    let key = |t: f64, v: Value| Key {
        time: t,
        value: v,
        interp: Interp::Smooth,
        in_handle: None,
        out_handle: None,
    };
    let pos = tl.track_mut(Property::CameraPosition);
    pos.set_key(key(0.0, Value::Vec3(eye)));
    pos.set_key(key(end, Value::Vec3(eye + Vec3::new(-12.0, 0.0, 20.0))));
    let yaw = tl.track_mut(Property::CameraYaw);
    yaw.set_key(key(0.0, Value::Scalar(0.0)));
    yaw.set_key(key(end, Value::Scalar(30.0)));
    (scene, tl)
}

struct Row {
    engine: String,
    frames: usize,
    total: Duration,
    slowest: f64,
    /// The longest single `step` (how long the UI waits at worst).
    longest_step: Duration,
}

/// Runs one job and times it.
fn time_job(gpu: &GpuContext, engines: &mut JobEngines<'_>, spec: JobSpec, label: &str) -> Row {
    let started = Instant::now();
    let mut job = JobRunner::start(spec, engines);
    let mut longest_step = Duration::ZERO;
    while job.status().is_active() {
        let t = Instant::now();
        job.step(gpu, engines);
        longest_step = longest_step.max(t.elapsed());
    }
    assert_eq!(
        *job.status(),
        JobStatus::Done,
        "{label}: {:?}",
        job.status()
    );
    let total = started.elapsed();
    let t = job.frame_seconds();
    Row {
        engine: label.to_owned(),
        frames: t.len(),
        total,
        slowest: t.iter().copied().fold(0.0, f64::max),
        longest_step,
    }
}

/// Mean absolute channel difference (0–255) and share of pixels differing by more than 8.
fn diff(a: &[u8], b: &[u8]) -> (f64, f64) {
    let (mut sum, mut over, mut n) = (0u64, 0u64, 0u64);
    for (p, q) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
        let d: Vec<u32> = (0..3).map(|i| p[i].abs_diff(q[i]) as u32).collect();
        sum += d.iter().map(|&x| u64::from(x)).sum::<u64>();
        over += u64::from(d.iter().any(|&x| x > 8));
        n += 1;
    }
    (sum as f64 / (n * 3) as f64, over as f64 / n as f64)
}

/// Frame 0 after `warm` renders of the same frame, read back.
fn warmed(gpu: &GpuContext, sp: &mut ShaderPackEngine, scene: &Scene, warm: u32) -> Vec<u8> {
    sp.reset();
    let input = FrameInput {
        scene,
        resolution: (1920, 1080),
        clock: aktis_render::FrameClock::animation(0, 30),
        shutter: &[],
    };
    for _ in 0..warm {
        sp.render(gpu, &input).unwrap();
    }
    readback::read_rgba8(gpu, &sp.output().unwrap().texture).unwrap()
}

#[test]
fn m7_frame_times() {
    if std::env::var_os("AKTIS_BENCH").is_none() {
        eprintln!("AKTIS_BENCH not set; skipping");
        return;
    }
    let (Ok(jar), Ok(world)) = (
        std::env::var("AKTIS_TEST_CLIENT_JAR"),
        std::env::var("AKTIS_TEST_WORLD"),
    ) else {
        eprintln!("AKTIS_TEST_CLIENT_JAR / AKTIS_TEST_WORLD not set; skipping");
        return;
    };
    let Some(gpu) = gpu() else { return };
    let radius: i32 = env_num("AKTIS_TEST_RADIUS", 8);
    let frames: u32 = env_num("AKTIS_BENCH_FRAMES", 30);
    let spp: u32 = env_num("AKTIS_BENCH_SPP", 256);
    let packs: Vec<PathBuf> = std::env::var_os("AKTIS_BENCH_PACKS")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();

    let request = crate::loader::LoadRequest {
        jar: jar.into(),
        packs: Vec::new(),
        mods: Vec::new(),
        max_texture_size: aktis_assets::DEFAULT_MAX_TEXTURE_SIZE,
        world: world.into(),
        radius,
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
    eprintln!(
        "world {} radius {radius}: {} quads, loaded in {:.1} s",
        w.name, mesh.stats.quads, w.seconds
    );
    let mut preview = aktis_render::preview::PreviewRenderer::new(&gpu);
    preview
        .upload_world(&gpu, &mesh, w.assets.textures())
        .unwrap();
    let mut pt = PathTracer::new(&gpu);
    pt.upload_world(&gpu, &quad_grid, mesh.origin, w.assets.textures())
        .unwrap();
    let eye = w.center.as_vec3() + Vec3::new(0.5, 24.0, 0.5);
    drop(quad_grid);
    let pack_world = Arc::new(PackWorld {
        grid: Arc::clone(&w.grid),
        entities: Arc::clone(&w.shown_entities),
        assets: Arc::new(w.assets),
        celestial: w.celestial,
        stack: Arc::clone(&w.stack),
        render_distance: (radius as f32 + 0.5) * 16.0,
        far: None,
        mesh: Arc::new(mesh),
    });
    let mut sp = ShaderPackEngine::default();
    let (scene, timeline) = flight(eye, frames);
    let out = std::env::temp_dir().join(format!("aktis-bench-{}", std::process::id()));
    let spec = |engine: EngineChoice, name: &str, denoise: bool| {
        let dir = out.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        JobSpec {
            kind: JobKind::Animation,
            engine,
            pt: PtJobSettings {
                spp,
                bounces: 5,
                pbr: true,
                denoise,
                temporal_denoise: false,
                lighting: Default::default(),
            },
            scene: scene.clone(),
            timeline: timeline.clone(),
            frames: timeline.frame_range(),
            size: (1920, 1080),
            target: JobTarget::Sequence {
                dir,
                name: "f".into(),
            },
            skip_existing: false,
            shutter_angle: 0,
            output: crate::job::FrameOutput::default(),
            dumps: None,
            seed_offset: 0,
            follow_camera: false,
        }
    };

    let mut rows = Vec::new();
    {
        let mut engines = JobEngines {
            preview: &mut preview,
            pt: &mut pt,
            sp: &mut sp,
        };
        rows.push(time_job(
            &gpu,
            &mut engines,
            spec(EngineChoice::Preview, "preview", false),
            "Preview",
        ));
        rows.push(time_job(
            &gpu,
            &mut engines,
            spec(EngineChoice::PathTracer, "pt", false),
            &format!("Path tracer {spp} spp"),
        ));
        if aktis_pt::denoise::AVAILABLE {
            rows.push(time_job(
                &gpu,
                &mut engines,
                spec(EngineChoice::PathTracer, "pt_denoised", true),
                &format!("Path tracer {spp} spp + denoise"),
            ));
        }
    }
    let mut warm_rows = Vec::new();
    for pack in &packs {
        let name = crate::packs::pack_name(pack);
        let t = Instant::now();
        crate::shader_pack::build_now(
            &gpu,
            &mut sp,
            pack,
            &Default::default(),
            Arc::clone(&pack_world),
        )
        .unwrap();
        eprintln!("{name}: built in {:.1} s", t.elapsed().as_secs_f64());
        {
            let mut engines = JobEngines {
                preview: &mut preview,
                pt: &mut pt,
                sp: &mut sp,
            };
            rows.push(time_job(
                &gpu,
                &mut engines,
                spec(EngineChoice::ShaderPack, &name, false),
                &name,
            ));
        }
        // Warm-up: frame 0 after 16 renders against 16 again (noise floor) and 64.
        let first_scene = timeline.scene_at(&scene, 0.0);
        let a = warmed(&gpu, &mut sp, &first_scene, 16);
        let b = warmed(&gpu, &mut sp, &first_scene, 16);
        let c = warmed(&gpu, &mut sp, &first_scene, 64);
        warm_rows.push((name, diff(&a, &b), diff(&a, &c)));
    }

    eprintln!(
        "\n| Engine | Frames | Wall time | Per frame (wall) | Slowest frame | Longest UI step |"
    );
    eprintln!("|---|---|---|---|---|---|");
    for r in &rows {
        eprintln!(
            "| {} | {} | {:.1} s | {:.0} ms | {:.0} ms | {:.0} ms |",
            r.engine,
            r.frames,
            r.total.as_secs_f64(),
            r.total.as_secs_f64() * 1e3 / r.frames.max(1) as f64,
            r.slowest * 1e3,
            r.longest_step.as_secs_f64() * 1e3
        );
    }
    if !warm_rows.is_empty() {
        eprintln!("\n| Pack | 16 vs 16: mean diff, pixels > 8 | 16 vs 64: mean diff, pixels > 8 |");
        eprintln!("|---|---|---|");
        for (name, same, more) in &warm_rows {
            eprintln!(
                "| {name} | {:.2}, {:.2} % | {:.2}, {:.2} % |",
                same.0,
                same.1 * 100.0,
                more.0,
                more.1 * 100.0
            );
        }
    }

    // Encoding the preview's frames with each preset.
    if let Ok(ffmpeg) = crate::ffmpeg::find(None) {
        eprintln!("\n| Preset | Encode time ({frames} frames 1080p) | File size |");
        eprintln!("|---|---|---|");
        for format in [
            crate::output::OutputFormat::Mp4H264,
            crate::output::OutputFormat::Mp4H265,
            crate::output::OutputFormat::MovProres,
        ] {
            let Some(codec) = ffmpeg.codec(format) else {
                continue;
            };
            let output = out.join(format!("bench.{}", format.extension()));
            let input = crate::ffmpeg::EncodeInput {
                codec,
                quality: format.default_quality(),
                fps: 30,
                size: [1920, 1080],
                pattern: crate::job::frame_pattern(
                    &out.join("preview"),
                    "f",
                    timeline.frame_range().end - 1,
                ),
                start_number: 1,
                frames,
                output: output.clone(),
                alpha: false,
            };
            let t = Instant::now();
            crate::ffmpeg::Encoder::spawn(&ffmpeg.path, &input)
                .unwrap()
                .wait()
                .unwrap();
            eprintln!(
                "| {} ({}) | {:.1} s | {:.1} MB |",
                format.label(),
                codec.name(),
                t.elapsed().as_secs_f64(),
                std::fs::metadata(&output).unwrap().len() as f64 / 1e6
            );
        }
    }
    let _ = std::fs::remove_dir_all(&out);
}
