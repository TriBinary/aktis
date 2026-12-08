//! Opt-in test: render the area around spawn of a real save with both the preview and the path
//! tracer's albedo view from the app's overview camera, and compare them. Needs
//! `AKTIS_TEST_CLIENT_JAR`, `AKTIS_TEST_WORLD` and a GPU; skips otherwise.
//! `AKTIS_TEST_RADIUS` (default 4) sets the chunk radius; with `AKTIS_TEST_PNG_DIR` set, saves
//! `pt_real_preview.png`, `pt_real_pt.png` and `pt_real_diff.png` (differing pixels in
//! magenta) there. Then times the path-traced view (ms per sample at 1280×720 for 0, 2 and 5
//! bounces) and, with `AKTIS_TEST_PNG_DIR`, saves a 256-spp `pt_real_path.png`
//! (`AKTIS_TEST_FOG=<density>` adds height fog to the path view). Run in
//! `--release` for meaningful times.
//!
//! `AKTIS_TEST_PACKS` (separated like `PATH`, lowest priority first) adds resource packs and
//! `AKTIS_TEST_TEXTURE_SIZE` sets the layer cap (default 128). With LabPBR maps the path view
//! is also timed with PBR off, and `AKTIS_TEST_PNG_DIR` gets `pt_real_path_nopbr.png`,
//! `pt_real_normal_map.png` and `pt_real_specular_map.png` too.
//!
//! The selection's drawable entities (paintings, item frames, displays) are meshed too.
//! `AKTIS_TEST_CAMERA=x,y,z,yaw,pitch` replaces the overview camera. Built with the
//! `denoise` feature, the test also times denoising a 64-spp image at 1280×720 (readback and
//! OIDN) and, with `AKTIS_TEST_PNG_DIR`, saves `pt_real_64spp.png` and
//! `pt_real_64spp_denoised.png`.
//!
//! `AKTIS_TEST_FAR` (default 0) adds far terrain out to that radius (M8 task 7) to both
//! engines, so the comparison and the timings include it.

use std::path::Path;
use std::time::Instant;

use aktis_assets::{AssetStack, DEFAULT_MAX_TEXTURE_SIZE};
use aktis_pt::accel::QuadGrid;
use aktis_pt::{PathTracer, PtView};
use aktis_render::mesh::{MeshAssets, mesh_entities, mesh_world};
use aktis_render::preview::PreviewRenderer;
use aktis_render::tonemap::Look;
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
    // Software adapters (WARP on Windows CI, llvmpipe) count as "no GPU": they are too
    // slow for these tests and WARP has crashed under them. `shaders_compile_on_any_adapter`
    // in `aktis-pt/tests/pt_gpu.rs` still compiles the shaders there.
    if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
        eprintln!("software adapter ({}); skipping", adapter.get_info().name);
        return None;
    }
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
    let (mut grid, _) = world.load(Dimension::Overworld, &sel, |_, _| {}).unwrap();
    let (entities, _) = world.load_entities(Dimension::Overworld, &sel).unwrap();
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
    let packs: Vec<std::path::PathBuf> = std::env::var_os("AKTIS_TEST_PACKS")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    let (stack, warnings) = AssetStack::open(jar.as_ref(), &packs).unwrap();
    for w in &warnings {
        eprintln!("pack warning: {w}");
    }
    let cap = std::env::var("AKTIS_TEST_TEXTURE_SIZE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_MAX_TEXTURE_SIZE);
    let assets = MeshAssets::build_with_entities(&stack, grid.states(), &entities, cap);
    let t = assets.textures();
    eprintln!(
        "{} packs: {} layers of {} px, {:.1} MiB incl. PBR, LabPBR maps (normal, specular): {:?}",
        packs.len(),
        t.layer_count(),
        t.size(),
        t.bytes() as f64 / 1048576.0,
        t.pbr_layer_counts()
    );
    let mut mesh = mesh_world(&grid, &assets);
    let entity_stats = mesh_entities(&entities, &assets, &mut mesh);
    eprintln!("entities: {entity_stats:?}");
    let quad_grid = QuadGrid::build(&mesh);
    let far_parts = far.as_ref().map(|far| {
        let palette = aktis_render::lod::LodPalette::build_for(&assets, grid.states());
        let field =
            aktis_pt::far::FarField::build(far, &palette, mesh.origin, aktis_render::mesh::WATER);
        // Far lights (M22 task 6): glowing far columns by their light level, as the engine
        // makes them without material overrides.
        let t = std::time::Instant::now();
        let emitters = field.lights.emitters(|_, level| f32::from(level) / 15.0);
        let set = aktis_pt::lights::LightSet::build_with_far(Vec::new(), emitters, Some(8));
        eprintln!(
            "far lights: {} of {} columns glow, light set {:.0} ms, far grid {:?} cells; \
             light source {:.1} MiB",
            set.far_len(),
            field.lights.tops.len(),
            t.elapsed().as_secs_f64() * 1e3,
            set.far_grid().map(|g| g.dims),
            field.lights.bytes() as f64 / 1048576.0
        );
        (aktis_render::lod::mesh_far(far, &palette), field)
    });

    // The app's overview camera.
    let target = spawn.as_vec3();
    let eye = target + Vec3::new(40.0, 30.0, 40.0);
    let dir = (target - eye).normalize();
    let mut camera = Camera {
        position: eye,
        yaw: (-dir.x).atan2(dir.z).to_degrees(),
        pitch: (-dir.y).asin().to_degrees(),
        ..Camera::default()
    };
    if let Ok(c) = std::env::var("AKTIS_TEST_CAMERA") {
        let v: Vec<f32> = c.split(',').map(|x| x.trim().parse().unwrap()).collect();
        assert_eq!(v.len(), 5, "AKTIS_TEST_CAMERA=x,y,z,yaw,pitch");
        camera.position = Vec3::new(v[0], v[1], v[2]);
        camera.yaw = v[3];
        camera.pitch = v[4];
    }
    let scene = Scene {
        camera,
        ..Scene::default()
    };
    let input = FrameInput {
        scene: &scene,
        resolution: SIZE,
        clock: aktis_render::FrameClock::STILL,
        shutter: &[],
    };

    let mut preview = PreviewRenderer::new(&gpu);
    preview
        .upload_world(&gpu, &mesh, assets.textures())
        .unwrap();
    if let Some((far_mesh, _)) = &far_parts {
        preview.upload_far(&gpu, far_mesh, mesh.origin);
    }
    preview.render(&gpu, &input).unwrap();
    let a = readback::read_rgba8(&gpu, preview.output_texture().unwrap()).unwrap();

    let mut pt = PathTracer::new(&gpu);
    pt.settings.view = PtView::Albedo;
    pt.upload_world(&gpu, &quad_grid, mesh.origin, assets.textures())
        .unwrap();
    if let Some((_, field)) = &far_parts {
        pt.upload_far(&gpu, field).unwrap();
        eprintln!(
            "far terrain to radius {far_radius}: {:.1} MiB for the path tracer",
            field.bytes() as f64 / 1048576.0
        );
    }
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
    // Path-traced view: time per sample pass (blocking at the end of each batch). With
    // AKTIS_TEST_FOG=<density>, through height fog based at sea level (y 63, falloff 0.05).
    let mut path_scene = scene.clone();
    if let Some(density) = std::env::var("AKTIS_TEST_FOG")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
    {
        path_scene.fog.density = density;
        path_scene.fog.height_falloff = 0.05;
        path_scene.fog.base_height = 63.0;
        eprintln!("fog: density {density} at y 63, falloff 0.05");
    }
    let input = FrameInput {
        scene: &path_scene,
        resolution: SIZE,
        clock: aktis_render::FrameClock::STILL,
        shutter: &[],
    };
    pt.settings.view = PtView::Path;
    let has_maps = pt.has_pbr_maps();
    let runs: &[(u32, bool)] = if has_maps {
        &[
            (0, true),
            (2, true),
            (5, true),
            (0, false),
            (2, false),
            (5, false),
        ]
    } else {
        &[(0, true), (2, true), (5, true)]
    };
    for &(bounces, pbr) in runs {
        pt.settings.max_bounces = bounces;
        pt.settings.pbr = pbr;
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
            "path view, {bounces} bounces{}: {:.2} ms/spp",
            if has_maps && !pbr { ", PBR off" } else { "" },
            t.elapsed().as_secs_f64() * 1e3 / 16.0
        );
    }
    // Glowing quads sampled as lights, and what that costs (5 bounces, light sampling off).
    eprintln!("lights: {} glowing quads", pt.light_count());
    if pt.light_count() > 0 {
        pt.settings.max_bounces = 5;
        pt.settings.pbr = true;
        pt.settings.light_mode = aktis_pt::LightMode::None;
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
            "path view, 5 bounces, light sampling off: {:.2} ms/spp",
            t.elapsed().as_secs_f64() * 1e3 / 16.0
        );
        pt.settings.light_mode = aktis_pt::LightMode::One;
    }
    if aktis_pt::denoise::AVAILABLE {
        // A typical "quick look": 64 spp at 5 bounces, then readback + OIDN (CPU).
        pt.settings.view = PtView::Path;
        pt.settings.max_bounces = 5;
        pt.settings.pbr = true;
        pt.settings.target_spp = 64;
        pt.reset();
        for _ in 0..64 {
            pt.render(&gpu, &input).unwrap();
        }
        // Finish the sample passes first so only the readback is timed.
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let t = Instant::now();
        let noisy = pt.denoise_input(&gpu).unwrap().unwrap();
        let readback = t.elapsed();
        let denoised = aktis_pt::denoise::denoise(&noisy).unwrap();
        eprintln!(
            "denoise {}×{}: readback {readback:?}, OIDN {:?}",
            SIZE.0, SIZE.1, denoised.elapsed
        );
        if let Ok(dir) = std::env::var("AKTIS_TEST_PNG_DIR") {
            aktis_render::export::save_png(
                &gpu,
                &pt.output().unwrap().texture,
                &Path::new(&dir).join("pt_real_64spp.png"),
            )
            .unwrap();
            pt.show_denoised(&gpu, &denoised, Look::of(&path_scene))
                .unwrap();
            aktis_render::export::save_png(
                &gpu,
                &pt.output().unwrap().texture,
                &Path::new(&dir).join("pt_real_64spp_denoised.png"),
            )
            .unwrap();
            eprintln!("saved pt_real_64spp*.png");
        }
    }
    if let Ok(dir) = std::env::var("AKTIS_TEST_PNG_DIR") {
        pt.settings.target_spp = 256;
        pt.settings.max_bounces = 5;
        let mut images = vec![("pt_real_path.png", PtView::Path, true)];
        if has_maps {
            images.extend([
                ("pt_real_path_nopbr.png", PtView::Path, false),
                ("pt_real_normal_map.png", PtView::NormalMap, true),
                ("pt_real_specular_map.png", PtView::SpecularMap, true),
            ]);
        }
        for (name, view, pbr) in images {
            pt.settings.view = view;
            pt.settings.pbr = pbr;
            pt.reset();
            let passes = if view.is_progressive() { 256 } else { 1 };
            for _ in 0..passes {
                pt.render(&gpu, &input).unwrap();
            }
            let path = Path::new(&dir).join(name);
            aktis_render::export::save_png(&gpu, &pt.output().unwrap().texture, &path).unwrap();
            eprintln!("saved {}", path.display());
        }
    }

    // Texture filtering differs slightly (one ray per pixel and an estimated mip level versus
    // hardware derivatives); geometry differences would show up as much larger areas.
    assert!(share < 0.05, "{:.2} % of pixels differ", share * 100.0);
}
