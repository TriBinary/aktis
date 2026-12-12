//! Opt-in test (M22 task 3): hide unseen cave faces on a real save and check the image from
//! the surface doesn't change. Needs `AKTIS_TEST_CLIENT_JAR` and `AKTIS_TEST_WORLD`; skips
//! otherwise. `AKTIS_TEST_RADIUS` (default 8) sets the chunk radius. Prints the quads with
//! and without the cave mask (sides open, and closed as under far terrain), the mask's time
//! and size; with a GPU, renders the preview from three cameras above ground with and
//! without the open-sides mask and compares the pixels.

use std::time::Instant;

use aktis_assets::{AssetSource, AssetStack};
use aktis_render::mesh::{CaveMask, CaveSides, MeshAssets, WorldMesh, mesh_world};
use aktis_render::preview::PreviewRenderer;
use aktis_render::{FrameInput, GpuContext, RenderEngine, readback};
use aktis_scene::Scene;
use aktis_world::{Dimension, Selection, World};
use glam::Vec3;

fn quads_by_height(mesh: &WorldMesh) -> [usize; 3] {
    let mut bands = [0usize; 3];
    for s in &mesh.sections {
        let q = s.opaque.quad_count() + s.cutout.quad_count() + s.translucent.quad_count();
        bands[match s.key.y * 16 {
            y if y < 0 => 0,
            y if y < 64 => 1,
            _ => 2,
        }] += q;
    }
    bands
}

#[test]
fn hiding_caves_keeps_the_surface_image() {
    let (Ok(jar), Ok(save)) = (
        std::env::var("AKTIS_TEST_CLIENT_JAR"),
        std::env::var("AKTIS_TEST_WORLD"),
    ) else {
        eprintln!("AKTIS_TEST_CLIENT_JAR / AKTIS_TEST_WORLD not set; skipping");
        return;
    };
    let radius = std::env::var("AKTIS_TEST_RADIUS")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(8);
    let world = World::open(&save).unwrap();
    let spawn = world.info().spawn.unwrap_or_default();
    let sel = Selection::around(spawn, radius, -64, 319);
    let (grid, stats) = world.load(Dimension::Overworld, &sel, |_, _| {}).unwrap();
    let mut stack = AssetStack::new();
    stack.push(AssetSource::ClientJar(jar.into())).unwrap();
    let mut assets = MeshAssets::build(&stack, grid.states());

    let t = Instant::now();
    let all = mesh_world(&grid, &assets);
    let t_all = t.elapsed();
    let t = Instant::now();
    let mask = CaveMask::build(&grid, &assets, CaveSides::ALL, None);
    let t_mask = t.elapsed();
    let mask_bytes = mask.heap_bytes();
    assets.set_cave_mask(Some(std::sync::Arc::new(mask)));
    let t = Instant::now();
    let hidden = mesh_world(&grid, &assets);
    let t_hidden = t.elapsed();
    eprintln!(
        "radius {radius}: {} chunks | all {} quads ({t_all:?}), hiding caves {} quads ({t_hidden:?}), {:.1} % fewer, {} hidden | mask {t_mask:?}, {:.1} MiB ({:.1} KiB per chunk)",
        stats.loaded,
        all.stats.quads,
        hidden.stats.quads,
        100.0 * (1.0 - hidden.stats.quads as f64 / all.stats.quads as f64),
        hidden.stats.hidden,
        mask_bytes as f64 / 1048576.0,
        mask_bytes as f64 / 1024.0 / stats.loaded.max(1) as f64,
    );
    eprintln!(
        "quads by height (below 0, 0..64, 64+): all {:?}, hiding caves {:?}",
        quads_by_height(&all),
        quads_by_height(&hidden)
    );
    assert!(hidden.stats.quads < all.stats.quads, "fewer quads");
    // Sides closed, as when far terrain surrounds the selection (no image check: without far
    // terrain the cut caves show at the edge).
    let closed = CaveMask::build(&grid, &assets, CaveSides::NONE, None);
    assets.set_cave_mask(Some(std::sync::Arc::new(closed)));
    let top_only = mesh_world(&grid, &assets);
    eprintln!(
        "sides closed: {} quads, {:.1} % fewer; by height {:?}",
        top_only.stats.quads,
        100.0 * (1.0 - top_only.stats.quads as f64 / all.stats.quads as f64),
        quads_by_height(&top_only)
    );
    assert!(top_only.stats.quads <= hidden.stats.quads);

    let instance = wgpu::Instance::default();
    let Ok(adapter) =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
    else {
        eprintln!("no GPU adapter; skipping the image check");
        return;
    };
    if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
        eprintln!("software adapter; skipping the image check");
        return;
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .unwrap();
    let gpu = GpuContext { device, queue };
    let render = |mesh: &WorldMesh, scene: &Scene| {
        let mut preview = PreviewRenderer::new(&gpu);
        preview.upload_world(&gpu, mesh, assets.textures()).unwrap();
        let input = FrameInput {
            scene,
            resolution: (960, 540),
            clock: aktis_render::FrameClock::STILL,
            shutter: &[],
        };
        preview.render(&gpu, &input).unwrap();
        readback::read_rgba8(&gpu, preview.output_texture().unwrap()).unwrap()
    };
    let s = spawn.as_vec3();
    // Looking at spawn from the south-east, along the ground, and straight down.
    for (eye, target) in [
        (s + Vec3::new(40.0, 30.0, 40.0), s),
        (
            s + Vec3::new(0.0, 6.0, 0.0),
            s + Vec3::new(100.0, 0.0, 30.0),
        ),
        (s + Vec3::new(0.5, 120.0, 0.5), s),
    ] {
        let mut scene = Scene::default();
        let dir = (target - eye).normalize();
        scene.camera.position = eye;
        scene.camera.yaw = (-dir.x).atan2(dir.z).to_degrees();
        scene.camera.pitch = (-dir.y).asin().to_degrees();
        let (a, b) = (render(&all, &scene), render(&hidden, &scene));
        let again = render(&all, &scene);
        // Off by more than one step in a channel (the same mesh drawn twice can differ by
        // one step where translucent water blends).
        let count = |x: &[u8], y: &[u8], tol: u8| {
            x.chunks(4)
                .zip(y.chunks(4))
                .filter(|(p, q)| p.iter().zip(q.iter()).any(|(u, v)| u.abs_diff(*v) > tol))
                .count()
        };
        let differ = count(&a, &b, 1);
        eprintln!(
            "camera at {eye}: {differ} of {} pixels differ by more than 1 (any difference: {}; the same mesh twice: {})",
            a.len() / 4,
            count(&a, &b, 0),
            count(&a, &again, 0)
        );
        assert_eq!(differ, 0, "the surface image changed");
    }
}
