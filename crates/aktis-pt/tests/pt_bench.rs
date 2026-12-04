//! Opt-in benchmark: a generated radius-8 world (hills, caves, trees, translucent "ice" at sea
//! level; handmade textures, no Mojang assets) rendered by the path tracer at 1280×720.
//! Prints build/upload sizes and times, and ms per sample pass for the path and albedo views.
//!
//! ```sh
//! AKTIS_BENCH=1 cargo test --release -p aktis-pt --test pt_bench -- --nocapture
//! ```
//!
//! With the `denoise` feature it also times denoising a 16 spp image (readback, OIDN,
//! display).
//!
//! Skips unless `AKTIS_BENCH` is set (and passes without a GPU). With `AKTIS_TEST_PNG_DIR`
//! set it also saves a 256-spp image, `pt_bench_256spp.png`, there.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use aktis_assets::{AssetSource, AssetStack};
use aktis_pt::accel::QuadGrid;
use aktis_pt::{PathTracer, PtView};
use aktis_render::mesh::{MeshAssets, mesh_world};
use aktis_render::tonemap::Look;
use aktis_render::{FrameInput, GpuContext, RenderEngine};
use aktis_scene::{Camera, Scene};
use aktis_world::{BlockGrid, BlockState, Selection};
use glam::{IVec3, Vec3};

const SIZE: (u32, u32) = (1280, 720);
const RADIUS: i32 = 8;
const SEA: i32 = 62;

fn gpu() -> Option<GpuContext> {
    let instance = wgpu::Instance::default();
    let adapter =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
            .ok()?;
    eprintln!(
        "adapter: {} ({:?})",
        adapter.get_info().name,
        adapter.get_info().backend
    );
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

/// Deterministic hash → [0, 1).
fn hash(x: i32, y: i32, z: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ (z as u32).wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// Smooth value noise in [0, 1) at `p` (lattice spacing 1).
fn noise(p: Vec3) -> f32 {
    let i = p.floor();
    let f = p - i;
    let s = f * f * (Vec3::splat(3.0) - 2.0 * f);
    let (x, y, z) = (i.x as i32, i.y as i32, i.z as i32);
    let mut v = 0.0;
    for (dx, wx) in [(0, 1.0 - s.x), (1, s.x)] {
        for (dy, wy) in [(0, 1.0 - s.y), (1, s.y)] {
            for (dz, wz) in [(0, 1.0 - s.z), (1, s.z)] {
                v += wx * wy * wz * hash(x + dx, y + dy, z + dz);
            }
        }
    }
    v
}

fn height(x: i32, z: i32) -> i32 {
    let p = Vec3::new(x as f32, 0.0, z as f32);
    let h = 52.0 + 28.0 * noise(p / 48.0) + 8.0 * noise(p / 13.0 + 100.0);
    h as i32
}

fn cave(x: i32, y: i32, z: i32) -> bool {
    let p = Vec3::new(x as f32, y as f32 * 1.6, z as f32);
    noise(p / 14.0) > 0.68
}

/// Temporary pack with noisy self-made textures.
struct Pack(PathBuf);

impl Pack {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("aktis-pt-bench-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |rel: &str, data: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, data).unwrap();
        };
        write("pack.mcmeta", r#"{"pack":{"description":""}}"#);
        let faces = |top: &str, side: &str, bottom: &str| {
            format!(
                r##"[{{"from": [0,0,0], "to": [16,16,16], "faces": {{
                "down": {{"texture": "#{bottom}", "cullface": "down"}},
                "up": {{"texture": "#{top}", "cullface": "up"}},
                "north": {{"texture": "#{side}", "cullface": "north"}},
                "south": {{"texture": "#{side}", "cullface": "south"}},
                "west": {{"texture": "#{side}", "cullface": "west"}},
                "east": {{"texture": "#{side}", "cullface": "east"}}}}}}]"##
            )
        };
        for (name, textures, elements) in [
            ("stone", r#"{"a": "block/stone"}"#, faces("a", "a", "a")),
            (
                "grass_block",
                r#"{"t": "block/grass", "s": "block/dirt"}"#,
                faces("t", "s", "s"),
            ),
            ("oak_log", r#"{"a": "block/log"}"#, faces("a", "a", "a")),
            (
                "oak_leaves",
                r#"{"a": "block/leaves"}"#,
                faces("a", "a", "a"),
            ),
            ("ice", r#"{"a": "block/ice"}"#, faces("a", "a", "a")),
        ] {
            write(
                &format!("assets/minecraft/blockstates/{name}.json"),
                &format!(r#"{{"variants": {{"": {{"model": "block/{name}"}}}}}}"#),
            );
            write(
                &format!("assets/minecraft/models/block/{name}.json"),
                &format!(r#"{{"textures": {textures}, "elements": {elements}}}"#),
            );
        }
        let tex = root.join("assets/minecraft/textures/block");
        std::fs::create_dir_all(&tex).unwrap();
        let noisy = |name: &str, base: [u8; 4], holes: bool| {
            let img = image::RgbaImage::from_fn(16, 16, |x, y| {
                let n = hash(x as i32, y as i32, name.len() as i32);
                if holes && n < 0.35 {
                    return image::Rgba([0, 0, 0, 0]);
                }
                let k = 0.8 + 0.4 * n;
                image::Rgba([
                    (f32::from(base[0]) * k).min(255.0) as u8,
                    (f32::from(base[1]) * k).min(255.0) as u8,
                    (f32::from(base[2]) * k).min(255.0) as u8,
                    base[3],
                ])
            });
            img.save(tex.join(format!("{name}.png"))).unwrap();
        };
        noisy("stone", [125, 125, 125, 255], false);
        noisy("grass", [95, 159, 53, 255], false);
        noisy("dirt", [134, 96, 67, 255], false);
        noisy("log", [102, 81, 50, 255], false);
        noisy("leaves", [60, 120, 40, 255], true);
        noisy("ice", [140, 180, 255, 160], false);
        Self(root)
    }
}

impl Drop for Pack {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Generates the world: stone with caves, grass on top, ice over water-level dips, trees.
fn generate(grid: &mut BlockGrid) {
    let mut id = |name: &str| {
        grid.states_mut()
            .intern(BlockState::new(format!("minecraft:{name}")))
            .unwrap()
    };
    let (stone, grass, log, leaves, ice) = (
        id("stone"),
        id("grass_block"),
        id("oak_log"),
        id("oak_leaves"),
        id("ice"),
    );
    let sel = *grid.selection();
    for x in sel.min.x..=sel.max.x {
        for z in sel.min.z..=sel.max.z {
            let h = height(x, z);
            for y in sel.min.y..=h {
                if y < h - 3 && y > sel.min.y && cave(x, y, z) {
                    continue;
                }
                grid.set(IVec3::new(x, y, z), if y == h { grass } else { stone });
            }
            if h < SEA {
                grid.set(IVec3::new(x, SEA, z), ice);
            } else if hash(x, 7, z) < 0.006 && x > sel.min.x + 2 && x < sel.max.x - 2 {
                for y in h + 1..=h + 4 {
                    grid.set(IVec3::new(x, y, z), log);
                }
                for dx in -2..=2 {
                    for dz in -2..=2 {
                        for dy in 3..=5 {
                            if dx * dx + dz * dz + (dy - 4) * (dy - 4) <= 5 && (dx, dz) != (0, 0) {
                                grid.set(IVec3::new(x + dx, h + dy, z + dz), leaves);
                            }
                        }
                    }
                }
            }
        }
    }
}

fn time_passes(gpu: &GpuContext, pt: &mut PathTracer, scene: &Scene, n: u32) -> Duration {
    let input = FrameInput::still(scene, SIZE);
    // Warm-up (pipeline compilation, first allocation).
    pt.render(gpu, &input).unwrap();
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    pt.reset();
    let t = Instant::now();
    for _ in 0..n {
        pt.render(gpu, &input).unwrap();
    }
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    t.elapsed() / n
}

fn overview(target: Vec3, offset: Vec3) -> Camera {
    let eye = target + offset;
    let dir = (target - eye).normalize();
    Camera {
        position: eye,
        yaw: (-dir.x).atan2(dir.z).to_degrees(),
        pitch: (-dir.y).asin().to_degrees(),
        ..Camera::default()
    }
}

#[test]
fn bench_generated_world() {
    if std::env::var("AKTIS_BENCH").is_err() {
        eprintln!("AKTIS_BENCH not set; skipping (run in --release)");
        return;
    }
    let Some(gpu) = gpu() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let pack = Pack::new();
    let t = Instant::now();
    let mut grid = BlockGrid::new(Selection::around(IVec3::ZERO, RADIUS, -64, 319));
    generate(&mut grid);
    let t_gen = t.elapsed();
    let mut stack = AssetStack::new();
    stack
        .push(AssetSource::ResourcePack(pack.0.clone()))
        .unwrap();
    let assets = MeshAssets::build(&stack, grid.states());
    let t = Instant::now();
    let mesh = mesh_world(&grid, &assets);
    let t_mesh = t.elapsed();
    let quad_grid = QuadGrid::build(&mesh);
    let s = quad_grid.stats();
    let mut pt = PathTracer::new(&gpu);
    let t = Instant::now();
    pt.upload_world(&gpu, &quad_grid, mesh.origin, assets.textures())
        .unwrap();
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let t_upload = t.elapsed();
    eprintln!(
        "world: radius {RADIUS}, generated in {t_gen:?}, meshed in {t_mesh:?}: {} quads \
         ({} culled)",
        mesh.stats.quads, mesh.stats.culled
    );
    eprintln!(
        "quad grid: {} filled / {} bricks, {} cells, {} list entries, {:.1} MiB, build {:?}; \
         GPU upload {:.1} MiB in {t_upload:?}",
        s.filled_bricks,
        s.bricks,
        s.cells,
        s.list_entries,
        s.bytes as f64 / 1048576.0,
        s.build_time,
        pt.stats().gpu_bytes as f64 / 1048576.0
    );

    let centre = Vec3::new(0.5, height(0, 0) as f32, 0.5);
    for (name, offset) in [
        ("overview (40, 30, 40)", Vec3::new(40.0, 30.0, 40.0)),
        ("high (90, 70, 90)", Vec3::new(90.0, 70.0, 90.0)),
    ] {
        let scene = Scene {
            camera: overview(centre, offset),
            ..Scene::default()
        };
        pt.settings.view = PtView::Albedo;
        let albedo = time_passes(&gpu, &mut pt, &scene, 8);
        pt.settings.view = PtView::Path;
        let mut line = format!("{name}: albedo {:.2} ms/pass", albedo.as_secs_f64() * 1e3);
        for bounces in [0, 2, 5] {
            pt.settings.max_bounces = bounces;
            let path = time_passes(&gpu, &mut pt, &scene, 16);
            line += &format!(
                " | path {bounces} bounces {:.2} ms/spp",
                path.as_secs_f64() * 1e3
            );
        }
        eprintln!("{}×{} {line}", SIZE.0, SIZE.1);
    }
    // Denoising (with the `denoise` feature): readback and OIDN on the CPU, 16 spp image.
    if aktis_pt::denoise::AVAILABLE {
        let scene = Scene {
            camera: overview(centre, Vec3::new(40.0, 30.0, 40.0)),
            ..Scene::default()
        };
        pt.settings.max_bounces = 5;
        pt.settings.target_spp = 16;
        pt.reset();
        let input = FrameInput {
            scene: &scene,
            resolution: SIZE,
            clock: aktis_render::FrameClock::STILL,
            shutter: &[],
        };
        for _ in 0..16 {
            pt.render(&gpu, &input).unwrap();
        }
        // Let the passes finish first, so the readback time doesn't include them.
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let start = Instant::now();
        let job = pt.denoise_input(&gpu).unwrap().unwrap();
        let readback = start.elapsed();
        // First run creates the device and loads the weights; the second is the steady cost.
        let first = aktis_pt::denoise::denoise(&job).unwrap();
        let denoiser = aktis_pt::denoise::Denoiser::new();
        denoiser.submit(job.clone());
        denoiser
            .recv_timeout(Duration::from_secs(60))
            .unwrap()
            .unwrap();
        denoiser.submit(job);
        let steady = denoiser
            .recv_timeout(Duration::from_secs(60))
            .unwrap()
            .unwrap();
        let start = Instant::now();
        assert!(
            pt.show_denoised(
                &gpu,
                &steady,
                Look {
                    exposure: 0.0,
                    ..Look::default()
                }
            )
            .unwrap()
        );
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let show = start.elapsed();
        eprintln!(
            "{}×{} denoise: readback {:.1} ms | OIDN {:.0} ms (first call {:.0} ms, with device) | upload + display {:.1} ms",
            SIZE.0,
            SIZE.1,
            readback.as_secs_f64() * 1e3,
            steady.elapsed.as_secs_f64() * 1e3,
            first.elapsed.as_secs_f64() * 1e3,
            show.as_secs_f64() * 1e3
        );
    }
    // With AKTIS_TEST_PNG_DIR set, save a converged image (256 spp, 5 bounces) to look at.
    if let Ok(dir) = std::env::var("AKTIS_TEST_PNG_DIR") {
        let mut scene = Scene {
            camera: overview(centre, Vec3::new(40.0, 30.0, 40.0)),
            ..Scene::default()
        };
        scene.sun.altitude = 35.0;
        pt.settings.max_bounces = 5;
        pt.settings.target_spp = 256;
        pt.reset();
        let input = FrameInput {
            scene: &scene,
            resolution: SIZE,
            clock: aktis_render::FrameClock::STILL,
            shutter: &[],
        };
        for _ in 0..256 {
            pt.render(&gpu, &input).unwrap();
        }
        let path = std::path::Path::new(&dir).join("pt_bench_256spp.png");
        aktis_render::export::save_png(&gpu, &pt.output().unwrap().texture, &path).unwrap();
        eprintln!("saved {}", path.display());
    }
    assert!(
        mesh.stats.quads > 100_000,
        "the generated world is too small"
    );
}
