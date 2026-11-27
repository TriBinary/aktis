//! Opt-in test: render the area around spawn of a real save with both the preview and the path
//! tracer's albedo view from the app's overview camera, and compare them. Needs
//! `AKTIS_TEST_CLIENT_JAR`, `AKTIS_TEST_WORLD` and a GPU; skips otherwise.
//! `AKTIS_TEST_RADIUS` (default 4) sets the chunk radius; with `AKTIS_TEST_PNG_DIR` set, saves
//! `pt_real_preview.png`, `pt_real_pt.png` and `pt_real_diff.png` (differing pixels in
//! magenta) there. Then times the path-traced view (ms per sample at 1280×720 for 0, 2 and 5
//! bounces) and, with `AKTIS_TEST_PNG_DIR`, saves a 256-spp `pt_real_path.png`. Run in
//! `--release` for meaningful times.

use std::path::Path;
use std::time::Instant;

use aktis_assets::{AssetSource, AssetStack};
use aktis_pt::accel::QuadGrid;
use aktis_pt::{PathTracer, PtView};
use aktis_render::mesh::{MeshAssets, mesh_world};
use aktis_render::preview::PreviewRenderer;
use aktis_render::{FrameInput, GpuContext, RenderEngine, readback};
use aktis_scene::{Camera, Scene};
use aktis_world::{Dimension, Selection, World};
use glam::Vec3;

const SIZE: (u32, u32) = (1280, 720);
/// A pixel differs when any channel is off by more than this.
const TOLERANCE: i32 = 16;

fn gpu() -> Option<GpuContext> {
    let instance = wgpu::Instance::default();
    let adapter =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
            .ok()?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("aktis pt real test device"),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .ok()?;
    Some(GpuContext { device, queue })
}

#[test]
fn albedo_view_matches_preview_on_real_world() {
    let (Ok(jar), Ok(save)) = (
        std::env::var("AKTIS_TEST_CLIENT_JAR"),
        std::env::var("AKTIS_TEST_WORLD"),
    ) else {
        eprintln!("AKTIS_TEST_CLIENT_JAR / AKTIS_TEST_WORLD not set; skipping");
        return;
    };
    let Some(gpu) = gpu() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let radius = std::env::var("AKTIS_TEST_RADIUS")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(4);

    let world = World::open(&save).unwrap();
    let spawn = world.info().spawn.unwrap_or_default();
    let sel = Selection::around(spawn, radius, -64, 319);
    let (grid, _) = world.load(Dimension::Overworld, &sel, |_, _| {}).unwrap();
    let mut stack = AssetStack::new();
    stack.push(AssetSource::ClientJar(jar.into())).unwrap();
    let assets = MeshAssets::build(&stack, grid.states());
    let mesh = mesh_world(&grid, &assets);
    let quad_grid = QuadGrid::build(&mesh);

    // The app's overview camera.
    let target = spawn.as_vec3();
    let eye = target + Vec3::new(40.0, 30.0, 40.0);
    let dir = (target - eye).normalize();
    let scene = Scene {
        camera: Camera {
            position: eye,
            yaw: (-dir.x).atan2(dir.z).to_degrees(),
            pitch: (-dir.y).asin().to_degrees(),
            ..Camera::default()
        },
        ..Scene::default()
    };
    let input = FrameInput {
        scene: &scene,
        resolution: SIZE,
    };

    let mut preview = PreviewRenderer::new(&gpu);
    preview
        .upload_world(&gpu, &mesh, assets.textures())
        .unwrap();
    preview.render(&gpu, &input).unwrap();
    let a = readback::read_rgba8(&gpu, preview.output_texture().unwrap()).unwrap();

    let mut pt = PathTracer::new(&gpu);
    pt.settings.view = PtView::Albedo;
    pt.upload_world(&gpu, &quad_grid, mesh.origin, assets.textures())
        .unwrap();
    // Warm-up pass (pipeline compilation), then a timed one.
    pt.render(&gpu, &input).unwrap();
    readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    pt.reset();
    let t = Instant::now();
    pt.render(&gpu, &input).unwrap();
    let b = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    let pass = t.elapsed();

    let mut diff = Vec::with_capacity(a.len());
    let mut differing = 0usize;
    for (p, q) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
        let off = (0..3).any(|i| (i32::from(p[i]) - i32::from(q[i])).abs() > TOLERANCE);
        differing += usize::from(off);
        diff.extend_from_slice(if off { &[255, 0, 255, 255] } else { p });
    }
    let share = differing as f64 / (a.len() / 4) as f64;
    eprintln!(
        "radius {radius}: {} quads, {:.1} MiB path-tracer GPU memory | {}×{} albedo pass {:?} \
         (incl. readback) | {:.2} % of pixels differ by > {TOLERANCE}",
        pt.stats().quads,
        pt.stats().gpu_bytes as f64 / 1048576.0,
        SIZE.0,
        SIZE.1,
        pass,
        share * 100.0
    );
    if let Ok(dir) = std::env::var("AKTIS_TEST_PNG_DIR") {
        let save = |name: &str, px: Vec<u8>| {
            image::RgbaImage::from_raw(SIZE.0, SIZE.1, px)
                .unwrap()
                .save(Path::new(&dir).join(name))
                .unwrap();
        };
        save("pt_real_preview.png", a);
        save("pt_real_pt.png", b);
        save("pt_real_diff.png", diff);
        eprintln!("saved pt_real_*.png in {dir}");
    }
    // Path-traced view: time per sample pass (blocking at the end of each batch).
    pt.settings.view = PtView::Path;
    for bounces in [0, 2, 5] {
        pt.settings.max_bounces = bounces;
        pt.reset();
        pt.render(&gpu, &input).unwrap();
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let t = Instant::now();
        for _ in 0..16 {
            pt.render(&gpu, &input).unwrap();
        }
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        eprintln!(
            "path view, {bounces} bounces: {:.2} ms/spp",
            t.elapsed().as_secs_f64() * 1e3 / 16.0
        );
    }
    if let Ok(dir) = std::env::var("AKTIS_TEST_PNG_DIR") {
        pt.settings.target_spp = 256;
        pt.reset();
        for _ in 0..256 {
            pt.render(&gpu, &input).unwrap();
        }
        let path = Path::new(&dir).join("pt_real_path.png");
        aktis_render::export::save_png(&gpu, &pt.output().unwrap().texture, &path).unwrap();
        eprintln!("saved {}", path.display());
    }

    // Texture filtering differs slightly (one ray per pixel and an estimated mip level versus
    // hardware derivatives); geometry differences would show up as much larger areas.
    assert!(share < 0.05, "{:.2} % of pixels differ", share * 100.0);
}
