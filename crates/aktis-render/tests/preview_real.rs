//! Opt-in GPU test: mesh and upload the area around spawn of a real save, render one frame
//! looking at spawn from above. Needs `AKTIS_TEST_CLIENT_JAR`, `AKTIS_TEST_WORLD` and a GPU;
//! skips otherwise. `AKTIS_TEST_RADIUS` (default 4) sets the chunk radius; `AKTIS_TEST_PNG`
//! saves the frame to that path. `AKTIS_TEST_FAR` (default 0) adds far terrain out to that
//! radius (M8 task 6); `AKTIS_TEST_CAMERA=x,y,z,yaw,pitch` replaces the camera.

use std::time::Instant;

use aktis_assets::{AssetSource, AssetStack};
use aktis_render::mesh::{MeshAssets, mesh_world};
use aktis_render::preview::PreviewRenderer;
use aktis_render::{FrameInput, GpuContext, RenderEngine, readback};
use aktis_scene::Scene;
use aktis_world::{Dimension, Selection, World};
use glam::Vec3;

#[test]
fn renders_real_world() {
    let (Ok(jar), Ok(save)) = (
        std::env::var("AKTIS_TEST_CLIENT_JAR"),
        std::env::var("AKTIS_TEST_WORLD"),
    ) else {
        eprintln!("AKTIS_TEST_CLIENT_JAR / AKTIS_TEST_WORLD not set; skipping");
        return;
    };
    let instance = wgpu::Instance::default();
    let Ok(adapter) =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
    else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .unwrap();
    let gpu = GpuContext { device, queue };
    let radius = std::env::var("AKTIS_TEST_RADIUS")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(4);

    let world = World::open(&save).unwrap();
    let spawn = world.info().spawn.unwrap_or_default();
    let sel = Selection::around(spawn, radius, -64, 319);
    let (mut grid, _) = world.load(Dimension::Overworld, &sel, |_, _| {}).unwrap();
    let far_radius: i32 = std::env::var("AKTIS_TEST_FAR")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(0);
    let far = (far_radius > radius).then(|| {
        let area = aktis_world::lod::FarArea {
            center: (spawn.x.div_euclid(16), spawn.z.div_euclid(16)),
            detail_radius: radius,
            far_radius,
        };
        let (states, biomes) = grid.tables_mut();
        world
            .load_far(Dimension::Overworld, &area, states, biomes, |_, _| {})
            .unwrap()
            .0
    });
    let mut stack = AssetStack::new();
    stack.push(AssetSource::ClientJar(jar.into())).unwrap();
    let assets = MeshAssets::build(&stack, grid.states());
    let mesh = mesh_world(&grid, &assets);
    let far_mesh = far.as_ref().map(|far| {
        let palette = aktis_render::lod::LodPalette::build_for(&assets, grid.states());
        aktis_render::lod::mesh_far(far, &palette)
    });

    let mut preview = PreviewRenderer::new(&gpu);
    let t = Instant::now();
    preview
        .upload_world(&gpu, &mesh, assets.textures())
        .unwrap();
    if let Some(far_mesh) = &far_mesh {
        preview.upload_far(&gpu, far_mesh, mesh.origin);
    }
    let t_upload = t.elapsed();

    // 40 blocks south-east of spawn and 30 up, looking back at it.
    let mut scene = Scene::default();
    let eye = spawn.as_vec3() + Vec3::new(40.0, 30.0, 40.0);
    let to_spawn = (spawn.as_vec3() - eye).normalize();
    scene.camera.position = eye;
    scene.camera.yaw = (-to_spawn.x).atan2(to_spawn.z).to_degrees();
    scene.camera.pitch = (-to_spawn.y).asin().to_degrees();
    if let Some(c) = std::env::var("AKTIS_TEST_CAMERA").ok().and_then(|c| {
        let v: Vec<f32> = c.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        (v.len() == 5).then_some(v)
    }) {
        scene.camera.position = Vec3::new(c[0], c[1], c[2]);
        scene.camera.yaw = c[3];
        scene.camera.pitch = c[4];
    }
    let size = (1280, 720);
    preview
        .render(
            &gpu,
            &FrameInput {
                scene: &scene,
                resolution: size,
                clock: aktis_render::FrameClock::STILL,
                shutter: &[],
            },
        )
        .unwrap();
    // Time a few more frames (submission + GPU via readback of the last one).
    let t = Instant::now();
    for _ in 0..10 {
        preview
            .render(
                &gpu,
                &FrameInput {
                    scene: &scene,
                    resolution: size,
                    clock: aktis_render::FrameClock::STILL,
                    shutter: &[],
                },
            )
            .unwrap();
    }
    let rgba = readback::read_rgba8(&gpu, preview.output_texture().unwrap()).unwrap();
    let t_frames = t.elapsed() / 10;
    let stats = preview.stats();
    eprintln!(
        "radius {radius}, far {far_radius}: {} quads, {} far quads, {} draws, {:.1} MiB GPU | upload {t_upload:?}, ~{t_frames:?}/frame at {}×{}",
        stats.quads,
        stats.far_quads,
        stats.draws,
        stats.gpu_bytes as f64 / 1048576.0,
        size.0,
        size.1
    );
    if let Ok(path) = std::env::var("AKTIS_TEST_PNG") {
        image::RgbaImage::from_raw(size.0, size.1, rgba.clone())
            .unwrap()
            .save(&path)
            .unwrap();
        eprintln!("saved {path}");
    }
    // The frame must not be all sky.
    let sky = rgba
        .chunks(4)
        .filter(|p| (i32::from(p[2]) - 255).abs() < 3 && (i32::from(p[0]) - 135).abs() < 3)
        .count();
    assert!(sky < rgba.len() / 4 / 2, "frame is mostly sky");
}
