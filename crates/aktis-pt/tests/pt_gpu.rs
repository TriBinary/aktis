//! GPU tests on handmade blocks. The albedo view against the rasterized preview (same mesh
//! and camera; the images must match pixel for pixel within rounding), and the path-traced
//! view against expected radiance from `aktis_pt::sky` (sky, a grey floor, a sun shadow,
//! exposure, reset, the sun disk), and the denoiser features. Skip
//! (pass) when no GPU adapter is available, e.g. on CI.

use std::path::{Path, PathBuf};

use aktis_assets::{AssetSource, AssetStack};
use aktis_pt::accel::QuadGrid;
use aktis_pt::brdf::{Material, Reflection, fresnel_conductor};
use aktis_pt::color::{EMISSION_RADIANCE, display, srgb_to_linear};
use aktis_pt::sky::SkyModel;
use aktis_pt::{Features, PathTracer, PtView};
use aktis_render::mesh::{MeshAssets, WorldMesh, mesh_entities, mesh_world};
use aktis_render::preview::PreviewRenderer;
use aktis_render::tonemap::Look;
use aktis_render::{FrameInput, GpuContext, RenderEngine, readback};
use aktis_scene::{Projection, Scene};
use aktis_world::{
    Billboard, BlockDisplay, BlockGrid, BlockState, Display, Entity, EntityKind, Selection,
};
use glam::{IVec3, Vec2, Vec3};

fn gpu() -> Option<GpuContext> {
    gpu_with(wgpu::Features::empty())
}

/// [`gpu`] with `features` where the adapter has them.
fn gpu_with(features: wgpu::Features) -> Option<GpuContext> {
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
    eprintln!("adapter: {:?}", adapter.get_info());
    // Software adapters (WARP on Windows CI, llvmpipe) count as "no GPU": they are too
    // slow for these tests and WARP has crashed under them. `shaders_compile_on_any_adapter`
    // in `aktis-pt/tests/pt_gpu.rs` still compiles the shaders there.
    if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
        eprintln!("software adapter ({}); skipping", adapter.get_info().name);
        return None;
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("aktis pt test device"),
        required_limits: adapter.limits(),
        required_features: adapter.features() & features,
        ..Default::default()
    }))
    .ok()?;
    Some(GpuContext { device, queue })
}

/// A temporary resource pack, removed on drop.
struct Pack(PathBuf);

impl Pack {
    /// A fresh folder per pack: tests run in parallel and several use the same pack name.
    fn new(name: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("aktis-pt-{name}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let pack = Self(root);
        pack.write("pack.mcmeta", r#"{"pack":{"description":""}}"#);
        pack
    }

    fn write(&self, rel: &str, data: &str) {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    }

    fn png(&self, name: &str, img: &image::RgbaImage) {
        let p = self
            .0
            .join(format!("assets/minecraft/textures/block/{name}.png"));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        img.save(p).unwrap();
    }

    /// Block `name` with one element of `faces` JSON, from..to in pixels.
    fn block(&self, name: &str, textures: &str, elements: &str) {
        self.write(
            &format!("assets/minecraft/blockstates/{name}.json"),
            &format!(r#"{{"variants": {{"": {{"model": "block/{name}"}}}}}}"#),
        );
        self.write(
            &format!("assets/minecraft/models/block/{name}.json"),
            &format!(r#"{{"textures": {textures}, "elements": {elements}}}"#),
        );
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Pack {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const CUBE_FACES: &str = r##"{
    "down":  {"texture": "#all", "cullface": "down"},
    "up":    {"texture": "#all", "cullface": "up"},
    "north": {"texture": "#all", "cullface": "north"},
    "south": {"texture": "#all", "cullface": "south"},
    "west":  {"texture": "#all", "cullface": "west"},
    "east":  {"texture": "#all", "cullface": "east"}}"##;

/// Meshes `blocks` (name, position relative to `base`) with `pack`.
fn world(pack: &Pack, base: IVec3, blocks: &[(&str, IVec3)]) -> (WorldMesh, MeshAssets) {
    let mut stack = AssetStack::new();
    stack
        .push(AssetSource::ResourcePack(pack.path().to_path_buf()))
        .unwrap();
    let mut grid = BlockGrid::new(Selection::new(base - 16, base + 31));
    for &(name, at) in blocks {
        let id = grid
            .states_mut()
            .intern(BlockState::new(format!("minecraft:{name}")))
            .unwrap();
        grid.set(base + at, id);
    }
    let assets = MeshAssets::build(&stack, grid.states());
    (mesh_world(&grid, &assets), assets)
}

fn render(gpu: &GpuContext, engine: &mut dyn RenderEngine, scene: &Scene, size: (u32, u32)) {
    engine.render(gpu, &FrameInput::still(scene, size)).unwrap();
}

/// Renders both engines and returns (preview, path tracer) RGBA8 pixels.
fn both(
    gpu: &GpuContext,
    mesh: &WorldMesh,
    assets: &MeshAssets,
    scene: &Scene,
    size: (u32, u32),
) -> (Vec<u8>, Vec<u8>) {
    let mut preview = PreviewRenderer::new(gpu);
    preview.upload_world(gpu, mesh, assets.textures()).unwrap();
    render(gpu, &mut preview, scene, size);
    let a = readback::read_rgba8(gpu, preview.output_texture().unwrap()).unwrap();

    let mut pt = PathTracer::new(gpu);
    pt.settings.view = PtView::Albedo;
    let grid = QuadGrid::build(mesh);
    pt.upload_world(gpu, &grid, mesh.origin, assets.textures())
        .unwrap();
    assert_eq!(pt.progress().unwrap().samples, 0);
    render(gpu, &mut pt, scene, size);
    assert!(pt.progress().unwrap().is_done(), "albedo view is one pass");
    let b = readback::read_rgba8(gpu, pt.output_texture().unwrap()).unwrap();
    (a, b)
}

/// Share of pixels where any channel differs by more than `tol`.
fn differing(a: &[u8], b: &[u8], tol: i32) -> f64 {
    let n = a
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .filter(|(p, q)| (0..3).any(|i| (i32::from(p[i]) - i32::from(q[i])).abs() > tol))
        .count();
    n as f64 / (a.len() / 4) as f64
}

fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * width + x) * 4) as usize;
    rgba[i..i + 4].try_into().unwrap()
}

fn red_pack() -> Pack {
    let pack = Pack::new("red");
    pack.block(
        "stone",
        r#"{"all": "block/red"}"#,
        &format!(r#"[{{"from": [0,0,0], "to": [16,16,16], "faces": {CUBE_FACES}}}]"#),
    );
    pack.png(
        "red",
        &image::RgbaImage::from_pixel(16, 16, image::Rgba([255, 0, 0, 255])),
    );
    pack
}

/// Builds the path tracer's and the preview's pipelines on whatever adapter there is,
/// software ones included (WARP on Windows CI, where `gpu()` skips). Nothing is rendered:
/// this only checks that each backend's shader compiler accepts the WGSL (DXC on DX12, or FXC
/// without `dxcompiler.dll`, rejects things Metal and naga allow; ADR 0055).
#[test]
fn shaders_compile_on_any_adapter() {
    let instance = wgpu::Instance::default();
    let Ok(adapter) =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
    else {
        eprintln!("no adapter; skipping");
        return;
    };
    eprintln!("adapter: {:?}", adapter.get_info());
    let Ok((device, queue)) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("aktis shader compile test device"),
        required_limits: adapter.limits(),
        ..Default::default()
    })) else {
        eprintln!("no device; skipping");
        return;
    };
    let gpu = GpuContext { device, queue };
    let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let _pt = PathTracer::new(&gpu);
    let _preview = PreviewRenderer::new(&gpu);
    let error = pollster::block_on(scope.pop());
    assert!(error.is_none(), "{error:?}");
}

#[test]
fn sky_only_before_a_world_is_uploaded() {
    let Some(gpu) = gpu() else { return };
    let mut pt = PathTracer::new(&gpu);
    pt.settings.view = PtView::Albedo;
    render(&gpu, &mut pt, &Scene::default(), (16, 8));
    assert_eq!(pt.output().unwrap().size, (16, 8));
    let rgba = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    let p = pixel(&rgba, 16, 3, 3);
    assert!(
        (i32::from(p[0]) - 135).abs() <= 2 && (i32::from(p[1]) - 184).abs() <= 2 && p[2] >= 253,
        "sky {p:?}"
    );
}

#[test]
fn red_cube_matches_the_preview() {
    let Some(gpu) = gpu() else { return };
    let pack = red_pack();
    // Origin far from 0 to exercise origin-relative positions.
    let base = IVec3::new(10_000, 64, -20_000);
    let (mesh, assets) = world(&pack, base, &[("stone", IVec3::ZERO)]);

    // Straight at the north face, and from a corner showing three faces.
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 0.5, -2.5);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 0.0;
    let (a, b) = both(&gpu, &mesh, &assets, &scene, (64, 64));
    let d = differing(&a, &b, 2);
    eprintln!("straight: {:.3} % differ", d * 100.0);
    assert!(d < 0.002, "{:.3} % of pixels differ", d * 100.0);
    // Centre: north face, shade 0.8 × 0.6 → ~184 red (same as the preview test).
    let c = pixel(&b, 64, 32, 32);
    assert!(
        (i32::from(c[0]) - 184).abs() <= 3 && c[1] < 3,
        "centre {c:?}"
    );

    let eye = base.as_vec3() + Vec3::new(3.0, 2.6, -2.2);
    let dir = (base.as_vec3() + Vec3::splat(0.5) - eye).normalize();
    scene.camera.position = eye;
    scene.camera.yaw = (-dir.x).atan2(dir.z).to_degrees();
    scene.camera.pitch = (-dir.y).asin().to_degrees();
    let (a, b) = both(&gpu, &mesh, &assets, &scene, (96, 72));
    // Edges may round differently (raster coverage vs one ray per pixel centre).
    let d = differing(&a, &b, 2);
    eprintln!("corner: {:.3} % differ", d * 100.0);
    assert!(d < 0.01, "{:.3} % of pixels differ", d * 100.0);
}

#[test]
fn rolled_camera_matches_the_preview_and_turns_the_image() {
    let Some(gpu) = gpu() else { return };
    let pack = red_pack();
    let base = IVec3::new(10_000, 64, -20_000);
    let (mesh, assets) = world(&pack, base, &[("stone", IVec3::ZERO)]);

    // Facing south with the cube off to the right (west), then rolled 90° clockwise.
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(2.0, 0.5, -3.5);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 0.0;
    let size = (64, 64);
    let (_, level) = both(&gpu, &mesh, &assets, &scene, size);
    scene.camera.roll = 90.0;
    let (preview, traced) = both(&gpu, &mesh, &assets, &scene, size);

    // Both engines agree on the rolled image (edges may round differently).
    let d = differing(&preview, &traced, 2);
    eprintln!("rolled: {:.3} % differ", d * 100.0);
    assert!(d < 0.01, "{:.3} % of pixels differ", d * 100.0);

    // The cube is right of centre when level and above centre when rolled.
    let red = |rgba: &[u8], x, y| {
        let c = pixel(rgba, 64, x, y);
        c[0] > 150 && c[1] < 40
    };
    assert!(red(&level, 49, 32) && !red(&level, 32, 14), "level");
    assert!(red(&traced, 32, 14) && !red(&traced, 49, 32), "rolled");

    // The rolled image is the level one turned 90° counter-clockwise: pixel (x, y) of the
    // rolled image is pixel (63 − y, x) of the level one.
    let mut turned = vec![0u8; level.len()];
    for y in 0..64u32 {
        for x in 0..64u32 {
            let src = ((x * 64 + (63 - y)) * 4) as usize;
            let dst = ((y * 64 + x) * 4) as usize;
            turned[dst..dst + 4].copy_from_slice(&level[src..src + 4]);
        }
    }
    let d = differing(&turned, &traced, 2);
    eprintln!("turned: {:.3} % differ", d * 100.0);
    assert!(d < 0.005, "{:.3} % of pixels differ", d * 100.0);
}

#[test]
fn lens_shift_matches_the_preview_and_moves_the_frame() {
    let Some(gpu) = gpu() else { return };
    let pack = red_pack();
    let base = IVec3::new(-9_000, 64, 4_000);
    let (mesh, assets) = world(&pack, base, &[("stone", IVec3::ZERO)]);
    // Facing south at the cube's height, the cube straight ahead.
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 0.5, -4.5);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 0.0;
    let size = (64, 64);
    let (_, centred) = both(&gpu, &mesh, &assets, &scene, size);
    scene.camera.shift_y = 0.25;
    let (preview, traced) = both(&gpu, &mesh, &assets, &scene, size);
    let d = differing(&preview, &traced, 2);
    eprintln!("shifted: {:.3} % differ", d * 100.0);
    assert!(d < 0.01, "{:.3} % of pixels differ", d * 100.0);
    // Up by a quarter of the height: the image content moves 16 px down.
    let mut moved = vec![0u8; centred.len()];
    for y in 16..64usize {
        let (src, dst) = ((y - 16) * 64 * 4, y * 64 * 4);
        moved[dst..dst + 64 * 4].copy_from_slice(&centred[src..src + 64 * 4]);
    }
    let d = differing(&moved[16 * 64 * 4..], &traced[16 * 64 * 4..], 2);
    eprintln!("moved: {:.3} % differ", d * 100.0);
    assert!(d < 0.01, "{:.3} % of pixels differ", d * 100.0);
}

/// Per image row that shows both lines of red blocks: the distance in pixels between the
/// left edges of its first and second red spans.
fn span_gaps(rgba: &[u8], size: u32) -> Vec<i32> {
    let red = |x: u32, y: u32| {
        let p = pixel(rgba, size, x, y);
        p[0] > 60 && p[0] > p[1].saturating_mul(2) && p[0] > p[2].saturating_mul(2)
    };
    (0..size)
        .filter_map(|y| {
            let starts: Vec<i32> = (0..size)
                .filter(|&x| red(x, y) && (x == 0 || !red(x - 1, y)))
                .map(|x| x as i32)
                .collect();
            (starts.len() == 2).then(|| starts[1] - starts[0])
        })
        .collect()
}

#[test]
fn orthographic_keeps_parallel_edges_parallel() {
    let Some(gpu) = gpu() else { return };
    let pack = red_pack();
    let base = IVec3::new(5_000, 64, -7_000);
    // Two lines of blocks running away from the camera (along +z), 5 blocks apart.
    let blocks: Vec<(&str, IVec3)> = (0..28)
        .flat_map(|z| {
            [
                ("stone", IVec3::new(0, 0, z)),
                ("stone", IVec3::new(-5, 0, z)),
            ]
        })
        .collect();
    let (mesh, assets) = world(&pack, base, &blocks);
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(-2.0, 8.0, -6.0);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 30.0;
    scene.camera.projection = Projection::Orthographic;
    scene.camera.ortho_height = 24.0;
    let size = 96;
    let (preview, traced) = both(&gpu, &mesh, &assets, &scene, (size, size));
    let d = differing(&preview, &traced, 2);
    eprintln!("orthographic: {:.3} % differ", d * 100.0);
    assert!(d < 0.01, "{:.3} % of pixels differ", d * 100.0);
    for (name, image) in [("preview", &preview), ("traced", &traced)] {
        let gaps = span_gaps(image, size);
        let (lo, hi) = (gaps.iter().min().unwrap(), gaps.iter().max().unwrap());
        eprintln!("{name}: {} rows, gaps {lo}..={hi}", gaps.len());
        assert!(gaps.len() > 30, "{name}: the lines fill the image");
        // 5 blocks at 4 px a block (24 blocks over 96 px), near and far alike.
        assert!(hi - lo <= 1 && (lo - 20).abs() <= 1, "{name}: {lo}..={hi}");
    }
    // The same camera in perspective: the lines meet in the distance.
    scene.camera.projection = Projection::Perspective;
    let (_, traced) = both(&gpu, &mesh, &assets, &scene, (size, size));
    let gaps = span_gaps(&traced, size);
    let (lo, hi) = (gaps.iter().min().unwrap(), gaps.iter().max().unwrap());
    eprintln!("perspective: gaps {lo}..={hi}");
    assert!(hi - lo > 5, "perspective converges: {lo}..={hi}");
}

#[test]
fn wide_projections_match_the_shared_camera() {
    let Some(gpu) = gpu() else { return };
    let pack = red_pack();
    let base = IVec3::new(-3_000, 64, 9_000);
    // 2³ cubes to the camera's sides, behind, above and below it.
    let corners = [
        IVec3::new(9, 0, 0),
        IVec3::new(-11, 2, 3),
        IVec3::new(1, 0, -12),
        IVec3::new(-2, 10, 1),
        IVec3::new(3, -9, 6),
        IVec3::new(-6, 1, 10),
    ];
    let blocks: Vec<(&str, IVec3)> = corners
        .iter()
        .flat_map(|&c| (0..8).map(move |i| ("stone", c + IVec3::new(i & 1, (i >> 1) & 1, i >> 2))))
        .collect();
    let (mesh, assets) = world(&pack, base, &blocks);
    let mut pt = PathTracer::new(&gpu);
    pt.settings.view = PtView::Albedo;
    let grid = QuadGrid::build(&mesh);
    pt.upload_world(&gpu, &grid, mesh.origin, assets.textures())
        .unwrap();
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 0.7, 0.3);
    scene.camera.yaw = 30.0;
    scene.camera.pitch = 20.0;
    scene.camera.roll = 10.0;
    // Wide apart, so the VR eyes see the near cubes from clearly different places.
    scene.camera.eye_separation = 3.0;
    let mut eyes = Vec::new();
    // Whether the CPU ray through a pixel centre hits one of the cubes.
    let hits = |origin: Vec3, dir: Vec3| {
        corners.iter().any(|&c| {
            let lo = (base + c).as_vec3() - mesh.origin.as_vec3();
            let hi = lo + Vec3::splat(2.0);
            let (a, b) = ((lo - origin) / dir, (hi - origin) / dir);
            let (near, far) = (a.min(b).max_element(), a.max(b).min_element());
            near <= far && far > 0.0
        })
    };
    for (projection, fov, size) in [
        (Projection::Fisheye, 200.0, (160, 90)),
        (Projection::Fisheye, 360.0, (160, 90)),
        (Projection::Stereographic, 220.0, (160, 90)),
        (Projection::Equirectangular, 70.0, (160, 80)),
        (Projection::PanoramicSlot, 100.0, (200, 60)),
        (Projection::OdsLeft, 70.0, (160, 80)),
        (Projection::OdsRight, 70.0, (160, 80)),
        (Projection::OdsStacked, 70.0, (160, 160)),
    ] {
        scene.camera.projection = projection;
        scene.camera.fov_y = fov;
        render(&gpu, &mut pt, &scene, size);
        let image = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
        let rig = aktis_render::camera::CameraRig::new(&scene.camera, mesh.origin, size);
        let (mut red_px, mut wrong) = (0, 0);
        for y in 0..size.1 {
            for x in 0..size.0 {
                let p = pixel(&image, size.0, x, y);
                let red =
                    p[0] > 60 && p[0] > p[1].saturating_mul(2) && p[0] > p[2].saturating_mul(2);
                let want = rig
                    .ray(glam::Vec2::new(x as f32 + 0.5, y as f32 + 0.5))
                    .is_some_and(|(o, d)| hits(o, d));
                red_px += usize::from(red);
                wrong += usize::from(red != want);
                if rig
                    .ray(glam::Vec2::new(x as f32 + 0.5, y as f32 + 0.5))
                    .is_none()
                {
                    assert_eq!(&p[..3], &[0, 0, 0], "{projection:?}: nothing beyond 360°");
                }
            }
        }
        let share = wrong as f64 / f64::from(size.0 * size.1);
        eprintln!(
            "{projection:?} {fov}°: {red_px} red px, {:.2} % disagree",
            share * 100.0
        );
        assert!(red_px > 40, "{projection:?}: the cubes show");
        assert!(
            share < 0.01,
            "{projection:?}: {:.2} % disagree",
            share * 100.0
        );
        if projection.is_stereo() {
            eyes.push(image);
        }
    }
    // The two eyes see different images, and the stacked one is left on top, right below.
    assert!(differing(&eyes[0], &eyes[1], 2) > 0.005, "the eyes differ");
    let half = eyes[0].len();
    assert!(
        differing(&eyes[2][..half], &eyes[0], 2) < 0.002,
        "top: left eye"
    );
    assert!(
        differing(&eyes[2][half..], &eyes[1], 2) < 0.002,
        "bottom: right eye"
    );
}

/// `n` passes of `view` with `shutter` (motion blur snapshots); the output's pixels.
fn shutter_passes(
    gpu: &GpuContext,
    pt: &mut PathTracer,
    scene: &Scene,
    shutter: &[aktis_scene::Camera],
    view: PtView,
    n: u32,
) -> Vec<u8> {
    pt.settings.view = view;
    pt.settings.target_spp = n;
    pt.reset();
    for _ in 0..n {
        let input = FrameInput {
            scene,
            resolution: (64, 32),
            clock: aktis_render::FrameClock::animation(3, 24),
            shutter,
        };
        pt.render(gpu, &input).unwrap();
    }
    readback::read_rgba8(gpu, pt.output_texture().unwrap()).unwrap()
}

#[test]
fn motion_blur_smears_along_the_motion_and_a_still_camera_is_unchanged() {
    let Some(gpu) = gpu() else { return };
    let pack = red_pack();
    let base = IVec3::new(2_000, 64, 2_000);
    let (mesh, assets) = world(&pack, base, &[("stone", IVec3::ZERO)]);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 0.5, -5.5);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 0.0;
    scene.camera.fov_y = 30.0;
    // The camera slides one block sideways (−x, its right) while the shutter is open.
    let shutter: Vec<_> = (0..aktis_render::SHUTTER_SAMPLES)
        .map(|i| {
            let mut c = scene.camera.clone();
            c.position.x += i as f32 / 7.0 - 0.5;
            c
        })
        .collect();
    // Share of the block in each pixel of the middle row: 1 − green of the linear albedo
    // feature (the block is pure red, the sky's albedo is white).
    let mut cover = |shutter: &[aktis_scene::Camera]| -> Vec<f32> {
        shutter_passes(&gpu, &mut pt, &scene, shutter, PtView::AlbedoAov, 64);
        let f = pt.read_features(&gpu).unwrap().expect("features");
        (0..64).map(|x| 1.0 - f.albedo[16 * 64 + x][1]).collect()
    };
    let partial = |c: &[f32]| c.iter().filter(|&&v| v > 0.1 && v < 0.9).count();
    let sharp = cover(&[]);
    let blurred = cover(&shutter);
    let (ps, pb) = (partial(&sharp), partial(&blurred));
    let (ss, sb): (f32, f32) = (sharp.iter().sum(), blurred.iter().sum());
    eprintln!("partial pixels: sharp {ps}, blurred {pb}; coverage {ss:.1} vs {sb:.1}");
    // One block at 5.5 blocks with a 30° field over 32 px is about 11 px: each edge smears
    // over that much, while the block keeps its width on average.
    assert!(ps <= 2, "sharp edges: {sharp:?}");
    assert!(pb >= 14, "smeared edges: {blurred:?}");
    assert!((ss - sb).abs() < 1.5, "{ss} vs {sb}");
    // Only sideways: the rows above and below the block stay sky.
    let rgba = shutter_passes(&gpu, &mut pt, &scene, &shutter, PtView::AlbedoAov, 8);
    assert!((0..64).all(|x| pixel(&rgba, 64, x, 1)[1] == 255));
    // A still camera (eight equal snapshots) renders exactly as without motion blur.
    let still = vec![scene.camera.clone(); aktis_render::SHUTTER_SAMPLES];
    let without = shutter_passes(&gpu, &mut pt, &scene, &[], PtView::Path, 4);
    let with = shutter_passes(&gpu, &mut pt, &scene, &still, PtView::Path, 4);
    assert!(without == with, "a still camera is unchanged");
    let moving = shutter_passes(&gpu, &mut pt, &scene, &shutter, PtView::Path, 4);
    assert!(moving != without);
}

#[test]
fn overlay_cutout_and_translucent_match_the_preview() {
    let Some(gpu) = gpu() else { return };
    let pack = Pack::new("mixed");
    // Grass-style block: red base with a coplanar green overlay that has holes.
    pack.block(
        "grassy",
        r#"{"base": "block/red", "overlay": "block/holes"}"#,
        r##"[{"from": [0,0,0], "to": [16,16,16], "faces": {"south": {"texture": "#base"}}},
             {"from": [0,0,0], "to": [16,16,16], "faces": {"south": {"texture": "#overlay"}}}]"##,
    );
    // Translucent blue pane in front of a block, and a cutout block beside it.
    pack.block(
        "glass",
        r#"{"all": "block/blue"}"#,
        &format!(r#"[{{"from": [0,0,0], "to": [16,16,16], "faces": {CUBE_FACES}}}]"#),
    );
    pack.block(
        "leaves",
        r#"{"all": "block/holes"}"#,
        &format!(r#"[{{"from": [0,0,0], "to": [16,16,16], "faces": {CUBE_FACES}}}]"#),
    );
    pack.png(
        "red",
        &image::RgbaImage::from_pixel(16, 16, image::Rgba([255, 0, 0, 255])),
    );
    // Checkerboard of 4×4 green squares and holes.
    let holes = image::RgbaImage::from_fn(16, 16, |x, y| {
        if (x / 4 + y / 4) % 2 == 0 {
            image::Rgba([0, 255, 0, 255])
        } else {
            image::Rgba([0, 0, 0, 0])
        }
    });
    pack.png("holes", &holes);
    pack.png(
        "blue",
        &image::RgbaImage::from_pixel(16, 16, image::Rgba([0, 0, 255, 128])),
    );

    let base = IVec3::new(0, 64, 0);
    let (mesh, assets) = world(
        &pack,
        base,
        &[
            ("grassy", IVec3::ZERO),
            ("glass", IVec3::new(1, 0, 1)),
            ("grassy", IVec3::new(1, 0, -1)),
            ("leaves", IVec3::new(-1, 0, 1)),
        ],
    );
    assert!(mesh.sections.iter().any(|s| !s.translucent.is_empty()));
    assert!(mesh.sections.iter().any(|s| !s.cutout.is_empty()));

    // South of everything, looking north.
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 0.5, 5.0);
    scene.camera.yaw = 180.0;
    scene.camera.pitch = 0.0;
    let (a, b) = both(&gpu, &mesh, &assets, &scene, (128, 96));
    let d = differing(&a, &b, 3);
    eprintln!("mixed: {:.3} % differ", d * 100.0);
    if let Ok(dir) = std::env::var("AKTIS_TEST_PNG_DIR") {
        let save = |name: &str, px: &[u8]| {
            image::RgbaImage::from_raw(128, 96, px.to_vec())
                .unwrap()
                .save(Path::new(&dir).join(name))
                .unwrap();
        };
        save("pt_gpu_mixed_preview.png", &a);
        save("pt_gpu_mixed_pt.png", &b);
    }
    assert!(d < 0.02, "{:.3} % of pixels differ", d * 100.0);
}

// ---- Path-traced view ----

/// A uniform grey block (sRGB 188 ≈ linear 0.5) as `stone`.
fn grey_pack() -> Pack {
    let pack = Pack::new("grey");
    pack.block(
        "stone",
        r#"{"all": "block/grey"}"#,
        &format!(r#"[{{"from": [0,0,0], "to": [16,16,16], "faces": {CUBE_FACES}}}]"#),
    );
    pack.png(
        "grey",
        &image::RgbaImage::from_pixel(16, 16, image::Rgba([188, 188, 188, 255])),
    );
    pack
}

/// A 16×16 floor of `stone` at y = 0 around `base`, plus `extra` blocks.
fn floor(pack: &Pack, base: IVec3, extra: &[IVec3]) -> (WorldMesh, MeshAssets) {
    let mut blocks: Vec<(&str, IVec3)> = (-8..8)
        .flat_map(|x| (-8..8).map(move |z| ("stone", IVec3::new(x, 0, z))))
        .collect();
    blocks.extend(extra.iter().map(|&p| ("stone", p)));
    world(pack, base, &blocks)
}

fn path_tracer(gpu: &GpuContext, mesh: &WorldMesh, assets: &MeshAssets) -> PathTracer {
    let mut pt = PathTracer::new(gpu);
    pt.upload_world(gpu, &QuadGrid::build(mesh), mesh.origin, assets.textures())
        .unwrap();
    pt
}

fn passes(gpu: &GpuContext, pt: &mut PathTracer, scene: &Scene, size: (u32, u32), n: u32) {
    for _ in 0..n {
        render(gpu, pt, scene, size);
    }
}

/// One 1-spp path-traced image of a noisy scene at `clock`, from a reset.
fn one_pass_at(
    gpu: &GpuContext,
    pt: &mut PathTracer,
    scene: &Scene,
    clock: aktis_render::FrameClock,
) -> Vec<u8> {
    pt.reset();
    pt.render(
        gpu,
        &FrameInput {
            scene,
            resolution: (64, 48),
            clock,
            shutter: &[],
        },
    )
    .unwrap();
    readback::read_rgba8(gpu, pt.output_texture().unwrap()).unwrap()
}

#[test]
fn animation_frames_get_their_own_noise() {
    use aktis_render::FrameClock;
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(0, 64, 0);
    let (mesh, assets) = floor(&pack, base, &[IVec3::new(0, 1, 0), IVec3::new(2, 1, 1)]);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.target_spp = 1;
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 6.0, -6.0);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 40.0;

    let still = one_pass_at(&gpu, &mut pt, &scene, FrameClock::STILL);
    let frame0 = one_pass_at(&gpu, &mut pt, &scene, FrameClock::animation(0, 30));
    let frame1 = one_pass_at(&gpu, &mut pt, &scene, FrameClock::animation(1, 30));
    let frame1_again = one_pass_at(&gpu, &mut pt, &scene, FrameClock::animation(1, 30));
    let frame2 = one_pass_at(&gpu, &mut pt, &scene, FrameClock::animation(2, 30));

    assert_eq!(
        frame1, frame1_again,
        "the same frame renders the same image"
    );
    assert_eq!(still, frame0, "frame 0 keeps the still image's seed");
    let d12 = differing(&frame1, &frame2, 2);
    let d01 = differing(&frame0, &frame1, 2);
    eprintln!(
        "frames 1/2: {:.1} % differ, 0/1: {:.1} %",
        d12 * 100.0,
        d01 * 100.0
    );
    assert!(d12 > 0.2 && d01 > 0.2, "each frame has its own noise");
    // Same picture underneath: the mean brightness barely moves.
    let (m1, m2) = (mean_rgb(&frame1), mean_rgb(&frame2));
    assert!(near3(m1, [m2[0], m2[1], m2[2]], 6), "{m1:?} vs {m2:?}");
}

/// A camera at `eye` looking straight down (or up).
fn vertical_camera(scene: &mut Scene, eye: Vec3, down: bool, fov: f32) {
    scene.camera.position = eye;
    scene.camera.yaw = 0.0;
    scene.camera.pitch = if down { 90.0 } else { -90.0 };
    scene.camera.fov_y = fov;
}

/// Mean of the displayed RGB values over all pixels: per-pixel noise (sky light is strongly
/// peaked around the sun) averages out across the image.
fn mean_rgb(rgba: &[u8]) -> [u8; 4] {
    let mut sum = [0u64; 3];
    for p in rgba.as_chunks::<4>().0 {
        for i in 0..3 {
            sum[i] += u64::from(p[i]);
        }
    }
    let n = (rgba.len() / 4) as u64;
    [
        (sum[0] / n) as u8,
        (sum[1] / n) as u8,
        (sum[2] / n) as u8,
        255,
    ]
}

fn near3(a: [u8; 4], b: [u8; 3], tol: i32) -> bool {
    (0..3).all(|i| (i32::from(a[i]) - i32::from(b[i])).abs() <= tol)
}

#[test]
fn path_view_sky_floor_and_exposure_match_expected_radiance() {
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(5_000, 64, 300);
    let (mesh, assets) = floor(&pack, base, &[]);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.target_spp = 64;

    // No sun: a flat floor sees only sky above, so it reflects albedo × sky irradiance / π.
    let mut scene = Scene::default();
    scene.sun.intensity = 0.0;
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 6.0, 0.5),
        true,
        30.0,
    );
    passes(&gpu, &mut pt, &scene, (32, 32), 64);
    assert!(pt.progress().unwrap().is_done());
    let rgba = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    let albedo = srgb_to_linear(188.0 / 255.0);
    let sky = SkyModel::new(&scene);
    let floor = sky.irradiance(Vec3::Y, 64) * albedo / std::f32::consts::PI;
    let want = display(floor, 0.0);
    // The whole image is floor; average it (64 samples per pixel of a peaked sky are noisy).
    let p = mean_rgb(&rgba);
    assert!(near3(p, want, 2), "floor {p:?}, want {want:?}");

    // One stop more exposure doubles the radiance before the tonemap.
    scene.camera.exposure = 1.0;
    pt.reset();
    passes(&gpu, &mut pt, &scene, (32, 32), 64);
    let rgba = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    let want = display(floor * 2.0, 0.0);
    let p = mean_rgb(&rgba);
    assert!(near3(p, want, 2), "exposed floor {p:?}, want {want:?}");

    // Looking up: the sky itself.
    scene.camera.exposure = 0.0;
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 6.0, 0.5),
        false,
        30.0,
    );
    pt.reset();
    passes(&gpu, &mut pt, &scene, (32, 32), 1);
    let rgba = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    let want = display(sky.radiance(Vec3::Y), 0.0);
    let p = pixel(&rgba, 32, 16, 16);
    assert!(near3(p, want, 1), "sky {p:?}, want {want:?}");
}

/// M15 task 8: under a frame budget several passes go into one `render`; the image is the
/// same as one pass per call (each pass keeps its own sample index), reached in fewer calls.
/// Run with GPU timestamps where the adapter has them and with the work-done fallback.
/// The budget is far above any pass time, so the count ramps up on slow GPUs too (macOS CI's
/// takes over 20 ms a pass); `timer.rs` tests how the count follows the budget.
#[test]
fn a_frame_budget_traces_several_passes_with_the_same_result() {
    for features in [wgpu::Features::empty(), wgpu::Features::TIMESTAMP_QUERY] {
        let Some(gpu) = gpu_with(features) else {
            return;
        };
        let pack = grey_pack();
        let base = IVec3::new(5_000, 64, 300);
        let (mesh, assets) = floor(&pack, base, &[IVec3::new(2, 1, 0)]);
        let mut scene = Scene::default();
        scene.camera.position = base.as_vec3() + Vec3::new(0.5, 3.0, -3.0);
        scene.camera.pitch = 30.0;
        let size = (32, 24);
        let target = 48;
        let budget = std::time::Duration::from_secs(10);

        let mut one = path_tracer(&gpu, &mesh, &assets);
        one.settings.target_spp = target;
        passes(&gpu, &mut one, &scene, size, target);
        let want = readback::read_rgba8(&gpu, one.output_texture().unwrap()).unwrap();

        let mut many = path_tracer(&gpu, &mesh, &assets);
        many.settings.target_spp = target;
        many.set_frame_budget(Some(budget));
        let mut calls = 0;
        while !many.progress().unwrap().is_done() {
            render(&gpu, &mut many, &scene, size);
            // Let the GPU finish so the timer's result is in by the next call.
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
            calls += 1;
            assert!(calls <= target, "never more calls than passes");
        }
        let per_pass = many.pass_time().expect("a measured batch");
        eprintln!(
            "timestamps {}: {target} passes in {calls} calls (now {} bands per call, {per_pass:?} each)",
            many.has_gpu_timer(),
            many.bands_per_frame()
        );
        assert!(
            per_pass > std::time::Duration::ZERO && per_pass < budget,
            "{per_pass:?}"
        );
        assert!(calls < target / 2, "{calls} calls for {target} passes");
        assert_eq!(many.progress().unwrap().samples, target);
        let got = readback::read_rgba8(&gpu, many.output_texture().unwrap()).unwrap();
        assert_eq!(got, want, "batched passes changed the image");
    }
}

/// ADR 0056: under a tiny budget each call traces one band of rows, so a pass spans several
/// calls; the image is still bit-identical to whole passes. A sample limit stops early, and
/// lifting it goes on to the target.
#[test]
fn a_tiny_budget_splits_passes_across_calls_with_the_same_result() {
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(5_000, 64, 300);
    let (mesh, assets) = floor(&pack, base, &[IVec3::new(2, 1, 0)]);
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 3.0, -3.0);
    scene.camera.pitch = 30.0;
    // 256 px wide: 256 rows per band under a budget, so 600 rows are 3 bands.
    let size = (256, 600);
    let target = 4;

    let mut one = path_tracer(&gpu, &mesh, &assets);
    one.settings.target_spp = target;
    passes(&gpu, &mut one, &scene, size, target);
    let want = readback::read_rgba8(&gpu, one.output_texture().unwrap()).unwrap();

    let mut sliced = path_tracer(&gpu, &mesh, &assets);
    sliced.settings.target_spp = target;
    sliced.set_frame_budget(Some(std::time::Duration::from_nanos(1)));
    sliced.set_sample_limit(Some(2));
    let mut calls = 0;
    let step = |pt: &mut PathTracer| {
        render(&gpu, pt, &scene, size);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
    };
    while sliced.progress().unwrap().samples < 2 {
        step(&mut sliced);
        calls += 1;
        assert!(calls <= 100, "never finished");
    }
    let bands = sliced.bands_per_pass();
    assert_eq!(bands, 3);
    assert_eq!(calls, 2 * bands, "one band per call");
    assert_eq!(
        sliced.progress().unwrap().samples,
        2,
        "stopped at the limit"
    );
    sliced.set_sample_limit(None);
    while !sliced.progress().unwrap().is_done() {
        step(&mut sliced);
    }
    assert_eq!(sliced.progress().unwrap().samples, target);
    let got = readback::read_rgba8(&gpu, sliced.output_texture().unwrap()).unwrap();
    assert_eq!(got, want, "passes split across calls changed the image");
}

/// M15 task 1: the radiance saved to an EXR is the accumulation's mean (× exposure), bit for
/// bit, with the coverage as alpha; tonemapped on the CPU it gives the displayed image.
#[test]
fn saved_radiance_equals_the_accumulation_and_tonemaps_to_the_display() {
    use aktis_render::export::{self, ImageFormat};
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(5_000, 64, 300);
    let (mesh, assets) = floor(&pack, base, &[]);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.target_spp = 8;
    let mut scene = Scene::default();
    scene.camera.exposure = 0.5;
    scene.post.tonemapper = aktis_scene::Tonemapper::Hable;
    // Looking at the horizon: floor below, sky above (transparent).
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 3.0, 0.5);
    scene.camera.pitch = 10.0;
    scene.sky.transparent = true;
    let size = (24, 16);
    passes(&gpu, &mut pt, &scene, size, 8);
    let input = pt.denoise_input(&gpu).unwrap().unwrap();
    let look = Look::of(&scene);
    let hdr = input.hdr(look.scale());
    assert!(hdr.rgba.iter().any(|p| p[3] == 0.0), "some sky");
    assert!(hdr.rgba.iter().any(|p| p[3] == 1.0), "some floor");

    let path = std::env::temp_dir().join(format!("aktis-pt-{}.exr", std::process::id()));
    export::save_hdr(&path, ImageFormat::Exr, &hdr, None, &[]).unwrap();
    let back = export::read_exr(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    assert_eq!(back, hdr);
    for (p, c) in back.rgba.iter().zip(&input.color) {
        for i in 0..3 {
            assert_eq!(p[i], c[i] * look.scale());
        }
    }
    let shown = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    let cpu = hdr.to_srgb8(Some(look.tonemapper));
    assert!(
        differing(&shown, &cpu, 1) == 0.0,
        "CPU tonemap differs from the display"
    );
    for (s, c) in shown.as_chunks::<4>().0.iter().zip(cpu.as_chunks::<4>().0) {
        assert!(s[3].abs_diff(c[3]) <= 1, "alpha {s:?} vs {c:?}");
    }
}

/// M15 task 2: each tonemapper draws the sky as the CPU curve says, in the pass and when
/// only the post settings change (no new samples).
#[test]
fn tonemappers_match_the_cpu_curves_and_post_changes_redraw_without_samples() {
    use aktis_pt::color::display_look;
    use aktis_scene::Tonemapper;
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(5_000, 64, 300);
    let (mesh, assets) = floor(&pack, base, &[]);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.target_spp = 4;
    let mut scene = Scene::default();
    scene.sun.intensity = 0.0;
    scene.camera.exposure = 1.5;
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 6.0, 0.5),
        false,
        30.0,
    );
    let sky = SkyModel::new(&scene).radiance(Vec3::Y);
    for mode in Tonemapper::ALL {
        scene.post.tonemapper = mode;
        pt.reset();
        passes(&gpu, &mut pt, &scene, (32, 32), 1);
        let rgba = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
        let want = display_look(sky, Look::of(&scene));
        let p = pixel(&rgba, 32, 16, 16);
        assert!(near3(p, want, 1), "{mode:?}: sky {p:?}, want {want:?}");
    }
    // A post change redraws the accumulation without a pass.
    let samples = pt.progress().unwrap().samples;
    for mode in Tonemapper::ALL {
        scene.post.tonemapper = mode;
        pt.apply_post(&gpu, &scene);
        assert_eq!(pt.look(), Look::of(&scene));
        let rgba = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
        let want = display_look(sky, Look::of(&scene));
        let p = pixel(&rgba, 32, 16, 16);
        assert!(
            near3(p, want, 1),
            "{mode:?} after apply_post: {p:?}, want {want:?}"
        );
    }
    assert_eq!(pt.progress().unwrap().samples, samples);
}

#[test]
fn light_groups_add_up_to_the_beauty_and_remix_without_samples() {
    use aktis_pt::color::display_look;
    use aktis_pt::passes::{NO_DEPTH, mix};
    let Some(gpu) = gpu() else { return };
    let pack = materials_pack();
    let base = IVec3::new(2_000, 64, -800);
    let mut blocks: Vec<(&str, IVec3)> = (-8..8)
        .flat_map(|x| (-8..8).map(move |z| ("stone", IVec3::new(x, 0, z))))
        .collect();
    blocks.push(("glow", IVec3::new(0, 1, 0)));
    let (mesh, assets) = world(&pack, base, &blocks);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.target_spp = 64;
    // Sun, sky and a glowing block; the floor's corners leave the frame to the sky.
    let mut scene = Scene::default();
    scene.sun.altitude = 50.0;
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 9.0, 0.5),
        true,
        100.0,
    );
    let size = (32, 32);
    passes(&gpu, &mut pt, &scene, size, 8);
    let reference = pt.denoise_input(&gpu).unwrap().unwrap();
    assert!(reference.passes.is_none() && !pt.has_passes());
    let reference_rgba = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();

    // Passes change nothing in the image: the same samples, split by light source.
    pt.settings.passes = true;
    pt.reset();
    passes(&gpu, &mut pt, &scene, size, 8);
    assert!(pt.has_passes());
    let input = pt.denoise_input(&gpu).unwrap().unwrap();
    assert_eq!(input.color, reference.color, "beauty with passes");
    assert_eq!(
        readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap(),
        reference_rgba
    );
    let p = input.passes.clone().unwrap();
    let mut totals = [0.0f32; 4];
    for i in 0..p.sun.len() {
        for c in 0..3 {
            let sum = p.sun[i][c] + p.sky[i][c] + p.block[i][c];
            let beauty = input.color[i][c];
            assert!(
                (sum - beauty).abs() <= 1e-4 * beauty.abs().max(1.0),
                "pixel {i}: groups {sum} vs beauty {beauty}"
            );
            assert!(
                p.emission[i][c] <= p.block[i][c] + 1e-6,
                "emission is block light"
            );
        }
        totals[0] += p.sun[i][0];
        totals[1] += p.sky[i][0];
        totals[2] += p.block[i][0];
        totals[3] += p.emission[i][0];
    }
    assert!(
        totals.iter().all(|&t| t > 0.0),
        "every layer has light: {totals:?}"
    );
    // Depth: the glow's top in the middle (7 blocks down), the floor beside it (8), the sky
    // in the corners.
    // (The glow spans about two pixels, so a few of the centre pixel's samples reach the
    // floor a block further down: the mean over the samples that hit.)
    let centre = p.depth[16 * 32 + 16];
    assert!((7.0..7.25).contains(&centre), "centre depth {centre}");
    let floor_depth = p.depth[16 * 32 + 14];
    assert!(
        (8.0..8.2).contains(&floor_depth),
        "floor depth {floor_depth}"
    );
    assert_eq!(p.depth[0], NO_DEPTH);

    // A remix redraws the accumulation without a pass and changes the stamp.
    let samples = pt.progress().unwrap().samples;
    let stamp = pt.stamp();
    assert_eq!(stamp.mix, 0);
    scene.post.light_groups.sky.strength = 0.0;
    scene.post.light_groups.block.strength = 2.0;
    scene.post.light_groups.block.color = Vec3::new(1.0, 0.5, 0.25);
    let look = Look::of(&scene);
    pt.apply_post(&gpu, &scene);
    assert_eq!(pt.progress().unwrap().samples, samples);
    assert_eq!(pt.stamp().accumulation, stamp.accumulation);
    assert_ne!(pt.stamp().mix, 0);
    let mixed = pt.denoise_input(&gpu).unwrap().unwrap();
    assert_eq!(mixed.color, p.mixed(look.groups));
    let check = |rgba: &[u8], p: &aktis_pt::passes::Passes, what: &str| {
        for i in 0..p.sun.len() {
            let want = display_look(
                Vec3::from(mix([p.sun[i], p.sky[i], p.block[i]], look.groups)),
                look,
            );
            let got = [rgba[4 * i], rgba[4 * i + 1], rgba[4 * i + 2], 255];
            assert!(
                near3(got, want, 1),
                "{what} pixel {i}: {got:?}, want {want:?}"
            );
        }
    };
    check(
        &readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap(),
        &p,
        "after apply_post",
    );
    // Later passes keep the mix.
    passes(&gpu, &mut pt, &scene, size, 1);
    let next = pt.denoise_input(&gpu).unwrap().unwrap().passes.unwrap();
    check(
        &readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap(),
        &next,
        "next pass",
    );

    // Show (M21 task 10): each pass alone, whatever the groups, equals its EXR layer
    // tonemapped; the samples stay, the stamp changes with the pass.
    scene.camera.exposure = 1.0;
    let look = Look::of(&scene);
    let samples = pt.progress().unwrap().samples;
    let mut keys = vec![pt.stamp().mix];
    for show in aktis_pt::passes::Show::PASSES {
        pt.settings.show = show;
        pt.apply_post(&gpu, &scene);
        assert_eq!(pt.progress().unwrap().samples, samples);
        assert_eq!(pt.stamp().accumulation, stamp.accumulation);
        keys.push(pt.stamp().mix);
        let input = pt.denoise_input(&gpu).unwrap().unwrap();
        let passes = input.passes.as_ref().unwrap();
        assert_eq!(
            input.color,
            passes.shown(show, look.groups),
            "{show:?} colour"
        );
        let layers = input.pass_layers(look.scale());
        let (_, _, layer) = layers.iter().find(|(n, ..)| *n == show.name()).unwrap();
        let rgba = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
        for (i, px) in layer.rgba.iter().enumerate() {
            let c = look.encode_exposed(Vec3::new(px[0], px[1], px[2])) * 255.0;
            let want = [c.x, c.y, c.z].map(|v| v.round() as u8);
            let got = [rgba[4 * i], rgba[4 * i + 1], rgba[4 * i + 2], 255];
            assert!(
                near3(got, want, 1),
                "{show:?} pixel {i}: {got:?}, want {want:?}"
            );
        }
    }
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), 5, "a stamp per pass and the mix");
    // A traced pass keeps showing the pass (the trace shader's own weighing).
    passes(&gpu, &mut pt, &scene, size, 1);
    let input = pt.denoise_input(&gpu).unwrap().unwrap();
    let layers = input.pass_layers(look.scale());
    let (_, _, layer) = layers.iter().find(|(n, ..)| *n == "emission").unwrap();
    let rgba = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    for (i, px) in layer.rgba.iter().enumerate() {
        let c = look.encode_exposed(Vec3::new(px[0], px[1], px[2])) * 255.0;
        let want = [c.x, c.y, c.z].map(|v| v.round() as u8);
        let got = [rgba[4 * i], rgba[4 * i + 1], rgba[4 * i + 2], 255];
        assert!(
            near3(got, want, 1),
            "traced emission pixel {i}: {got:?}, want {want:?}"
        );
    }
    // Back to the image: the mix again.
    pt.settings.show = aktis_pt::passes::Show::Image;
    pt.apply_post(&gpu, &scene);
    let back = pt.denoise_input(&gpu).unwrap().unwrap();
    assert_eq!(back.color, back.passes.as_ref().unwrap().mixed(look.groups));
}

#[test]
fn sun_shadow_falls_away_from_the_sun() {
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(-700, 64, 900);
    // A block on the floor; sun in the east at 45°, so its shadow covers the floor cell to
    // the west.
    let (mesh, assets) = floor(&pack, base, &[IVec3::new(0, 1, 0)]);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    let mut scene = Scene::default();
    scene.sun.azimuth = 90.0;
    scene.sun.altitude = 45.0;
    scene.sun.intensity = 1.0;
    scene.sky.intensity = 0.2;
    let size = (96, 96);
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 14.0, 0.5),
        true,
        40.0,
    );
    passes(&gpu, &mut pt, &scene, size, 64);
    let rgba = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();

    let rig = aktis_render::camera::CameraRig::new(&scene.camera, mesh.origin, size);
    let at = |local: Vec3| {
        let p = rig
            .project(base.as_vec3() + local - mesh.origin.as_vec3())
            .unwrap();
        pixel(&rgba, size.0, p.x as u32, p.y as u32)
    };
    let shadow = at(Vec3::new(-0.5, 1.0, 0.5));
    let east = at(Vec3::new(1.5, 1.0, 0.5));
    let open = at(Vec3::new(-0.5, 1.0, 3.5));
    eprintln!("shadow {shadow:?}, east {east:?}, open {open:?}");
    assert!(
        u32::from(shadow[0]) * 2 < u32::from(open[0]),
        "shadow {shadow:?} should be much darker than open floor {open:?}"
    );
    assert!(
        (i32::from(east[0]) - i32::from(open[0])).abs() <= 12,
        "the sunny side {east:?} should look like open floor {open:?}"
    );
    // Open floor: albedo × (sun · cos 45° + about the whole sky) / π.
    let albedo = srgb_to_linear(188.0 / 255.0);
    let sky = SkyModel::new(&scene);
    let irradiance = sky.sun_irradiance * sky.sun_dir.y + sky.irradiance(Vec3::Y, 64);
    let want = display(irradiance * albedo / std::f32::consts::PI, 0.0);
    assert!(
        near3(open, want, 8),
        "open floor {open:?}, want about {want:?}"
    );
}

#[test]
fn reset_discards_the_accumulation() {
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(0, 64, 0);
    let (mesh, assets) = floor(&pack, base, &[]);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.target_spp = 3;
    let mut scene = Scene::default();
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 6.0, 0.5),
        true,
        30.0,
    );
    passes(&gpu, &mut pt, &scene, (16, 16), 3);
    assert_eq!(pt.progress().unwrap().samples, 3);
    assert!(pt.progress().unwrap().is_done());

    // No light at all: after a reset the first pass must replace, not add to, the old sum.
    scene.sun.intensity = 0.0;
    scene.sky.intensity = 0.0;
    pt.reset();
    assert_eq!(pt.progress().unwrap().samples, 0);
    passes(&gpu, &mut pt, &scene, (16, 16), 1);
    let rgba = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    assert!(rgba.as_chunks::<4>().0.iter().all(|p| p[..3] == [0, 0, 0]));
}

#[test]
fn camera_sees_the_sun_disk_but_bounces_do_not_double_count_it() {
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(0, 64, 0);
    let (mesh, assets) = floor(&pack, base, &[]);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    // Sun straight up and large enough to cover the centre pixels.
    let mut scene = Scene::default();
    scene.sun.altitude = 90.0;
    scene.sun.angular_diameter = 10.0;
    let eye = base.as_vec3() + Vec3::new(0.5, 6.0, 0.5);
    vertical_camera(&mut scene, eye, false, 30.0);
    passes(&gpu, &mut pt, &scene, (32, 32), 4);
    let rgba = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    let centre = pixel(&rgba, 32, 16, 16);
    let edge = pixel(&rgba, 32, 1, 1);
    assert!(centre[..3].iter().all(|&c| c >= 250), "sun disk {centre:?}");
    assert!(edge[0] < 200, "sky beside the disk {edge:?}");

    // Looking down at the floor: sun + sky light, the disk counted once (via shadow rays).
    vertical_camera(&mut scene, eye, true, 30.0);
    pt.settings.target_spp = 64;
    pt.reset();
    passes(&gpu, &mut pt, &scene, (32, 32), 64);
    let rgba = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    let sky = SkyModel::new(&scene);
    let albedo = srgb_to_linear(188.0 / 255.0);
    let e = sky.sun_irradiance * sky.sun_dir.y + sky.irradiance(Vec3::Y, 64);
    let want = display(e * albedo / std::f32::consts::PI, 0.0);
    let p = mean_rgb(&rgba);
    assert!(
        near3(p, want, 3),
        "floor under a big sun {p:?}, want {want:?}"
    );
}

// ---- Night (M12 task 10) ----

#[test]
fn moonlight_lights_the_night_dimly_from_the_moon() {
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(300, 64, -40);
    // The sun 30° below the western horizon: the moon is 30° up in the east, so the
    // block's shadow covers the floor cell to its west.
    let (mesh, assets) = floor(&pack, base, &[IVec3::new(0, 1, 0)]);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.target_spp = 64;
    let mut scene = Scene::default();
    scene.sun.azimuth = 270.0;
    scene.sun.altitude = -30.0;
    let size = (96, 96);
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 14.0, 0.5),
        true,
        40.0,
    );
    let sky = SkyModel::new(&scene);
    assert!(
        sky.moon.is_some() && sky.light_dir.x > 0.8,
        "the moon is east"
    );

    // Dim: at the day's exposure the night is close to black.
    passes(&gpu, &mut pt, &scene, size, 16);
    let dark = mean_rgb(&readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap());
    assert!(dark[..3].iter().all(|&c| c < 25), "night at EV 0 {dark:?}");

    // Eight stops up: moon-lit floor, shadow west of the block.
    scene.camera.exposure = 8.0;
    pt.reset();
    passes(&gpu, &mut pt, &scene, size, 64);
    let rgba = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    let rig = aktis_render::camera::CameraRig::new(&scene.camera, mesh.origin, size);
    let at = |local: Vec3| {
        let p = rig
            .project(base.as_vec3() + local - mesh.origin.as_vec3())
            .unwrap();
        pixel(&rgba, size.0, p.x as u32, p.y as u32)
    };
    let shadow = at(Vec3::new(-0.5, 1.0, 0.5));
    let open = at(Vec3::new(-0.5, 1.0, 3.5));
    eprintln!("moonlit: shadow {shadow:?}, open {open:?}");
    assert!(
        u32::from(shadow[0]) * 2 < u32::from(open[0]),
        "moon shadow {shadow:?} vs open floor {open:?}"
    );
    // Open floor: albedo × (moon · sin 30° + the night glow) / π.
    let albedo = srgb_to_linear(188.0 / 255.0);
    let e = sky.light_irradiance * sky.light_dir.y + sky.irradiance(Vec3::Y, 64);
    let want = display(e * albedo / std::f32::consts::PI, 8.0);
    assert!(near3(open, want, 8), "open floor {open:?}, want {want:?}");

    // A new moon leaves only the glow: much darker.
    scene.night.phase = 4;
    pt.reset();
    passes(&gpu, &mut pt, &scene, size, 64);
    let new_moon = mean_rgb(&readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap());
    assert!(
        u32::from(new_moon[0]) * 2 < u32::from(open[0]),
        "new moon {new_moon:?} vs full {open:?}"
    );
}

#[test]
fn the_moon_shows_its_phase_and_stars_come_out_at_night() {
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(0, 64, 0);
    let (mesh, assets) = floor(&pack, base, &[]);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.target_spp = 4;
    // The moon overhead (sun straight down), large enough to fill the middle of the image;
    // no texture set, so the drawn moon.
    let mut scene = Scene::default();
    scene.sun.altitude = -90.0;
    scene.sun.angular_diameter = 20.0;
    scene.camera.exposure = 6.0;
    scene.night.stars = 0.0;
    let eye = base.as_vec3() + Vec3::new(0.5, 6.0, 0.5);
    vertical_camera(&mut scene, eye, false, 30.0);
    let size = (64, 64);
    let shot = |pt: &mut PathTracer, scene: &Scene| {
        pt.reset();
        passes(&gpu, pt, scene, size, 4);
        readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap()
    };
    let full = shot(&mut pt, &scene);
    let (left, middle, right) = (
        pixel(&full, 64, 26, 32),
        pixel(&full, 64, 32, 32),
        pixel(&full, 64, 38, 32),
    );
    let corner = pixel(&full, 64, 2, 2);
    eprintln!("full moon: {left:?} {middle:?} {right:?}, sky {corner:?}");
    assert!(
        middle[0] > 200 && left[0] > 200 && right[0] > 200,
        "lit disc"
    );
    assert!(corner[0] < 40, "night sky beside it {corner:?}");
    // First quarter: lit on the right only (the drawn moon has the texture's phases).
    scene.night.phase = 6;
    let quarter = shot(&mut pt, &scene);
    let (l, r) = (pixel(&quarter, 64, 26, 32), pixel(&quarter, 64, 38, 32));
    eprintln!("first quarter: {l:?} {r:?}");
    assert!(l[0] < 40 && r[0] > 200, "first quarter {l:?} {r:?}");
    // Hidden with the sun's disc.
    scene.sun.draw_disc = false;
    let hidden = shot(&mut pt, &scene);
    assert!(pixel(&hidden, 64, 38, 32)[0] < 40, "disc hidden");

    // Stars: looking up at a dark sky (no moon, so no glow either).
    scene.night.moon = 0.0;
    scene.camera.exposure = 10.0;
    scene.camera.fov_y = 90.0;
    let count = |rgba: &[u8]| rgba.as_chunks::<4>().0.iter().filter(|p| p[0] > 60).count();
    let starless = shot(&mut pt, &scene);
    scene.night.stars = 1.0;
    let starry = shot(&mut pt, &scene);
    scene.sun.altitude = 30.0; // by day there are none
    scene.camera.exposure = 0.0;
    let day = shot(&mut pt, &scene);
    let mut day_sky = scene.clone();
    day_sky.night.stars = 0.0;
    let day_without = shot(&mut pt, &day_sky);
    eprintln!(
        "bright pixels: starless {}, starry {}",
        count(&starless),
        count(&starry)
    );
    assert_eq!(count(&starless), 0, "no stars at Stars 0");
    assert!(count(&starry) >= 3, "stars at night");
    assert_eq!(day, day_without, "stars don't show by day");
}

// ---- Clouds (M12 task 8) ----

#[test]
fn cloud_shadow_lands_where_the_sun_predicts() {
    use aktis_assets::CloudMap;
    use aktis_render::sky::clouds::CloudLayer;
    use std::sync::Arc;
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(-200, 64, 500);
    let (mesh, assets) = floor(&pack, base, &[]);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.target_spp = 64;
    // One cloudy texel in an 8 × 8 map: a 3 × 3 × 1 box near the floor's centre, its bottom
    // 5 blocks above the floor; the sun 45° up in the east puts its shadow 5–6 blocks west.
    let mut cells = vec![0u8; 64];
    cells[0] = 255;
    let map = Arc::new(CloudMap {
        size: (8, 8),
        cells,
    });
    let mut scene = Scene::default();
    scene.sun.azimuth = 90.0;
    scene.sun.altitude = 45.0;
    scene.sky.intensity = 0.2;
    scene.clouds.size = 3.0;
    scene.clouds.height = base.y as f32 + 6.0;
    // Corners a quarter block off the floor's grid, so no sampled cell centre sits on the
    // shadow's edge.
    scene.clouds.offset_x = base.x as f32 - 1.25;
    scene.clouds.offset_z = base.z as f32 - 1.25;
    let size = (96, 96);
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(-2.0, 4.5, 0.5),
        true,
        120.0,
    );
    let shoot = |pt: &mut PathTracer, scene: &Scene| {
        pt.reset();
        passes(&gpu, pt, scene, size, 64);
        readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap()
    };
    // Clouds off: the same image with or without a map (no random numbers drawn).
    let plain = shoot(&mut pt, &scene);
    pt.set_cloud_map(&gpu, Some(map.clone()));
    assert_eq!(plain, shoot(&mut pt, &scene), "clouds off change nothing");

    scene.clouds.enabled = true;
    let rgba = shoot(&mut pt, &scene);
    let layer = CloudLayer::new(&scene.clouds, map.size, mesh.origin).unwrap();
    let rig = aktis_render::camera::CameraRig::new(&scene.camera, mesh.origin, size);
    let sun = scene.sun.direction();
    let eye = Vec2::new(rig.eye.x, rig.eye.z);
    let mut shaded = Vec::new();
    let mut lit = Vec::new();
    for x in -7..4 {
        for z in -3..4 {
            let world = base.as_vec3() + Vec3::new(x as f32 + 0.5, 1.0, z as f32 + 0.5);
            let local = world - mesh.origin.as_vec3();
            let tr = layer.transmittance(&map, eye, local, sun, 1e9);
            let Some(p) = rig.project(local) else {
                continue;
            };
            let v = pixel(&rgba, size.0, p.x as u32, p.y as u32)[0];
            if tr < 0.5 {
                shaded.push((x, z, v));
            } else {
                lit.push((x, z, v));
            }
        }
    }
    eprintln!("cloud shadow {shaded:?}\nlit {lit:?}");
    assert!(shaded.len() >= 4, "the predicted shadow is on the floor");
    assert!(shaded.iter().all(|s| s.0 < -2), "west of the cloud");
    let brightest_shade = shaded.iter().map(|s| s.2).max().unwrap();
    let darkest_lit = lit.iter().map(|s| s.2).min().unwrap();
    assert!(
        u32::from(brightest_shade) + 20 < u32::from(darkest_lit),
        "every predicted shadow cell {brightest_shade} is darker than every lit one {darkest_lit}"
    );
    // Looking up from below: the cloud's underside, lit by the sky and the floor, is seen
    // against the sky.
    let mut up = scene.clone();
    vertical_camera(
        &mut up,
        base.as_vec3() + Vec3::new(0.0, 3.0, 0.0),
        false,
        60.0,
    );
    let below = shoot(&mut pt, &up);
    up.clouds.enabled = false;
    let sky = shoot(&mut pt, &up);
    assert!(
        differing(&below, &sky, 8) > 0.05,
        "the cloud shows from below"
    );
}

// ---- Materials ----

/// Grey `stone`, translucent blue `glass` (alpha 128), a zero-thickness horizontal `sheet`
/// at half height with only a downward face and a 4×4-texel checkerboard of holes, and a grey
/// `glow` cube whose element emits light level 15.
fn materials_pack() -> Pack {
    let pack = grey_pack();
    pack.block(
        "glass",
        r#"{"all": "block/blue"}"#,
        &format!(r#"[{{"from": [0,0,0], "to": [16,16,16], "faces": {CUBE_FACES}}}]"#),
    );
    pack.block(
        "sheet",
        r#"{"all": "block/holes"}"#,
        r##"[{"from": [0,8,0], "to": [16,8,16], "faces": {"down": {"texture": "#all"}}}]"##,
    );
    pack.block(
        "glow",
        r#"{"all": "block/grey"}"#,
        &format!(
            r#"[{{"from": [0,0,0], "to": [16,16,16], "light_emission": 15, "faces": {CUBE_FACES}}}]"#
        ),
    );
    pack.png(
        "blue",
        &image::RgbaImage::from_pixel(16, 16, image::Rgba([0, 0, 255, 128])),
    );
    pack.png(
        "holes",
        &image::RgbaImage::from_fn(16, 16, |x, y| {
            if (x / 4 + y / 4) % 2 == 0 {
                image::Rgba([0, 255, 0, 255])
            } else {
                image::Rgba([0, 0, 0, 0])
            }
        }),
    );
    pack
}

/// The floor plus `name` blocks at height `y` over x, z in `-r..=r`.
fn floor_with_roof(
    pack: &Pack,
    base: IVec3,
    name: &str,
    y: i32,
    r: i32,
) -> (WorldMesh, MeshAssets) {
    let mut blocks: Vec<(&str, IVec3)> = (-8..8)
        .flat_map(|x| (-8..8).map(move |z| ("stone", IVec3::new(x, 0, z))))
        .collect();
    for x in -r..=r {
        for z in -r..=r {
            blocks.push((name, IVec3::new(x, y, z)));
        }
    }
    world(pack, base, &blocks)
}

/// Only sunlight, straight down, as a point light.
fn overhead_sun_only(scene: &mut Scene) {
    scene.sun.altitude = 90.0;
    scene.sun.angular_diameter = 0.0;
    scene.sky.intensity = 0.0;
}

#[test]
fn sunlight_through_glass_is_tinted() {
    let Some(gpu) = gpu() else { return };
    let pack = materials_pack();
    let base = IVec3::new(100, 64, 100);
    let (mesh, assets) = floor_with_roof(&pack, base, "glass", 3, 3);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.target_spp = 64;
    let mut scene = Scene::default();
    overhead_sun_only(&mut scene);

    // Under the glass roof, looking down at the floor: direct sunlight only first (no
    // bounces), then with light bouncing between the floor and the glass.
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 2.5, 0.5),
        true,
        30.0,
    );
    pt.settings.max_bounces = 0;
    passes(&gpu, &mut pt, &scene, (32, 32), 64);
    let direct = mean_rgb(&readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap());
    pt.settings.max_bounces = 5;
    pt.reset();
    passes(&gpu, &mut pt, &scene, (32, 32), 64);
    let under = mean_rgb(&readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap());

    // Open floor beside the roof.
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(6.5, 2.5, 6.5),
        true,
        30.0,
    );
    pt.reset();
    passes(&gpu, &mut pt, &scene, (32, 32), 64);
    let open = mean_rgb(&readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap());
    eprintln!("under glass: direct {direct:?}, with bounces {under:?}; open {open:?}");

    // Two blue faces (top and bottom of the roof), each passing (1 − alpha) × blue.
    let sky = SkyModel::new(&scene);
    let albedo = srgb_to_linear(188.0 / 255.0);
    let pass = 1.0 - 128.0 / 255.0;
    let t = Vec3::new(0.0, 0.0, pass * pass);
    let want = display(sky.sun_irradiance * t * albedo / std::f32::consts::PI, 0.0);
    assert!(
        near3(direct, want, 2),
        "direct light under glass {direct:?}, want {want:?}"
    );
    // Bounces between the blue floor and the glass add more blue, never red or green.
    assert!(
        under[0] < 4 && under[1] < 4,
        "red/green must be filtered out: {under:?}"
    );
    assert!(
        under[2] > direct[2],
        "bounced light {under:?} vs direct {direct:?}"
    );
    // The open floor is lit by white-ish sunlight, far brighter than under the glass.
    assert!(
        open[0] > 150 && open[1] > 150 && open[2] > under[2],
        "open {open:?}"
    );
}

#[test]
fn cutout_holes_let_sunlight_through() {
    let Some(gpu) = gpu() else { return };
    let pack = materials_pack();
    let base = IVec3::new(-300, 64, 40);
    let (mesh, assets) = floor_with_roof(&pack, base, "sheet", 3, 3);
    assert!(mesh.sections.iter().any(|s| !s.cutout.is_empty()));
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.target_spp = 16;
    let mut scene = Scene::default();
    overhead_sun_only(&mut scene);
    // Under the sheet (at y = 3.5), looking down: a checkerboard of sunlight on the floor.
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 3.0, 0.5),
        true,
        90.0,
    );
    passes(&gpu, &mut pt, &scene, (64, 64), 16);
    let rgba = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    let px = rgba.as_chunks::<4>().0;
    let bright = px.iter().filter(|p| p[0] > 120).count() as f64 / px.len() as f64;
    let dark = px.iter().filter(|p| p[0] < 30).count() as f64 / px.len() as f64;
    eprintln!(
        "lit {:.0} %, shadowed {:.0} %",
        bright * 100.0,
        dark * 100.0
    );
    assert!(
        bright > 0.3 && dark > 0.3,
        "lit {bright:.2}, shadowed {dark:.2}"
    );
}

#[test]
fn emissive_blocks_glow_and_light_their_surroundings() {
    let Some(gpu) = gpu() else { return };
    let pack = materials_pack();
    let base = IVec3::new(0, 64, -500);
    let mut blocks: Vec<(&str, IVec3)> = (-8..8)
        .flat_map(|x| (-8..8).map(move |z| ("stone", IVec3::new(x, 0, z))))
        .collect();
    blocks.push(("glow", IVec3::new(0, 1, 0)));
    let (mesh, assets) = world(&pack, base, &blocks);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.target_spp = 64;
    // No sun, no sky: the only light is the glowing block.
    let mut scene = Scene::default();
    scene.sun.intensity = 0.0;
    scene.sky.intensity = 0.0;
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 6.0, 0.5),
        true,
        8.0,
    );
    passes(&gpu, &mut pt, &scene, (16, 16), 4);
    let rgba = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    // The glow's top face: albedo × level 15 emission; nothing else reaches it.
    let albedo = srgb_to_linear(188.0 / 255.0);
    let want = display(Vec3::splat(albedo * EMISSION_RADIANCE), 0.0);
    let p = mean_rgb(&rgba);
    assert!(near3(p, want, 2), "glowing face {p:?}, want {want:?}");

    // Floor beside it receives its light through bounces.
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(1.5, 4.0, 0.5),
        true,
        8.0,
    );
    pt.reset();
    passes(&gpu, &mut pt, &scene, (16, 16), 64);
    let floor = mean_rgb(&readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap());
    // Far away (7 blocks) it is much darker.
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(-6.5, 4.0, -6.5),
        true,
        8.0,
    );
    pt.reset();
    passes(&gpu, &mut pt, &scene, (16, 16), 64);
    let far = mean_rgb(&readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap());
    eprintln!("floor beside {floor:?}, far {far:?}");
    assert!(floor[0] > 40, "floor beside the glow {floor:?}");
    assert!(
        far[0] < floor[0] / 2,
        "far floor {far:?} vs beside {floor:?}"
    );
}

// ---- Export ----

#[test]
fn saved_png_matches_the_rendered_image() {
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(0, 64, 0);
    let (mesh, assets) = floor(&pack, base, &[IVec3::new(0, 1, 0)]);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.target_spp = 8;
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(4.0, 4.0, -3.0);
    scene.camera.yaw = 45.0;
    scene.camera.pitch = 30.0;
    passes(&gpu, &mut pt, &scene, (40, 30), 8);

    let out = pt.output().unwrap();
    let path = std::env::temp_dir().join(format!("aktis-pt-export-{}.png", std::process::id()));
    aktis_render::export::save_png(&gpu, &out.texture, &path).unwrap();
    let saved = image::open(&path).unwrap().to_rgba8();
    let _ = std::fs::remove_file(&path);
    assert_eq!(saved.dimensions(), (40, 30));
    let shown = readback::read_rgba8(&gpu, &out.texture).unwrap();
    assert_eq!(
        saved.into_raw(),
        shown,
        "the PNG must hold exactly the displayed pixels"
    );
}

#[test]
fn large_images_are_traced_in_bands_covering_every_row() {
    let Some(gpu) = gpu() else { return };
    // 1100×1000 pixels: more than one band (aktis_pt's MAX_PIXELS_PER_DISPATCH), with an odd
    // last band. Sky only: every pixel must be sky-coloured, none left black.
    let size = (1100, 1000);
    assert!(size.1 > aktis_pt::band_rows(size.0) * 2);
    let mut pt = PathTracer::new(&gpu);
    let scene = Scene::default();
    render(&gpu, &mut pt, &scene, size);
    let rgba = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    let black = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .position(|p| p[..3] == [0, 0, 0]);
    assert_eq!(black, None, "pixel {black:?} was never traced");
}

/// Renders one pass of `view` and returns the RGBA8 output.
fn view_pixels(
    gpu: &GpuContext,
    mesh: &WorldMesh,
    assets: &MeshAssets,
    scene: &Scene,
    view: PtView,
    size: (u32, u32),
) -> Vec<u8> {
    let mut pt = PathTracer::new(gpu);
    pt.settings.view = view;
    let grid = QuadGrid::build(mesh);
    pt.upload_world(gpu, &grid, mesh.origin, assets.textures())
        .unwrap();
    render(gpu, &mut pt, scene, size);
    assert!(pt.progress().unwrap().is_done(), "{view:?} is one pass");
    readback::read_rgba8(gpu, pt.output_texture().unwrap()).unwrap()
}

#[test]
fn map_views_show_labpbr_texels_exactly() {
    let Some(gpu) = gpu() else { return };
    let pack = red_pack();
    // `stone` (block/red) gets maps split down the middle of the texture; `plain` has none.
    let half = |l: [u8; 4], r: [u8; 4]| {
        image::RgbaImage::from_fn(16, 16, |x, _| image::Rgba(if x < 8 { l } else { r }))
    };
    pack.png("red_n", &half([200, 100, 220, 255], [60, 180, 128, 255]));
    pack.png("red_s", &half([255, 231, 64, 255], [17, 40, 200, 254]));
    pack.block(
        "plain",
        r#"{"all": "block/white"}"#,
        &format!(r#"[{{"from": [0,0,0], "to": [16,16,16], "faces": {CUBE_FACES}}}]"#),
    );
    pack.png(
        "white",
        &image::RgbaImage::from_pixel(16, 16, image::Rgba([255, 255, 255, 255])),
    );
    let base = IVec3::new(-300, 70, 512);
    let (mesh, assets) = world(
        &pack,
        base,
        &[("stone", IVec3::ZERO), ("plain", IVec3::new(1, 0, 0))],
    );
    assert!(assets.textures().has_pbr());

    // Straight at the north faces (looking south, so +x is on the screen's left).
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 0.5, -2.5);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 0.0;
    let size = (64, 64);

    let n = view_pixels(&gpu, &mesh, &assets, &scene, PtView::NormalMap, size);
    // The texture's left half shows on the screen's left (u grows to the right).
    assert_eq!(pixel(&n, 64, 28, 32), [200, 100, 220, 255]);
    assert_eq!(pixel(&n, 64, 37, 32), [60, 180, 128, 255]);
    // No map: the default normal texel. Nothing hit: black.
    assert_eq!(pixel(&n, 64, 12, 32), [128, 128, 255, 255]);
    assert_eq!(pixel(&n, 64, 32, 2), [0, 0, 0, 255]);

    let s = view_pixels(&gpu, &mesh, &assets, &scene, PtView::SpecularMap, size);
    assert_eq!(pixel(&s, 64, 28, 32), [255, 231, 64, 255]);
    assert_eq!(pixel(&s, 64, 37, 32), [17, 40, 200, 255]);
    assert_eq!(pixel(&s, 64, 12, 32), [0, 0, 0, 255]);

    // A world without any maps binds the defaults.
    let plain_pack = red_pack();
    let (mesh, assets) = world(&plain_pack, base, &[("stone", IVec3::ZERO)]);
    assert!(!assets.textures().has_pbr());
    let n = view_pixels(&gpu, &mesh, &assets, &scene, PtView::NormalMap, size);
    assert_eq!(pixel(&n, 64, 32, 32), [128, 128, 255, 255]);
    let s = view_pixels(&gpu, &mesh, &assets, &scene, PtView::SpecularMap, size);
    assert_eq!(pixel(&s, 64, 32, 32), [0, 0, 0, 255]);
}

/// The grey floor pack with a normal map of one texel everywhere.
fn grey_pack_with_normal(texel: [u8; 4]) -> Pack {
    let pack = grey_pack();
    pack.png(
        "grey_n",
        &image::RgbaImage::from_pixel(16, 16, image::Rgba(texel)),
    );
    pack
}

#[test]
fn meshed_faces_have_tangent_frames_along_their_texture_axes() {
    // No GPU needed: the quads the mesher makes, through the CPU mirror of the shader.
    let pack = grey_pack();
    let (mesh, _) = world(&pack, IVec3::ZERO, &[("stone", IVec3::ZERO)]);
    let grid = QuadGrid::build(&mesh);
    let frame_facing = |n: Vec3| {
        let q = grid
            .quads()
            .iter()
            .find(|q| q.normal().normalize().dot(n) > 0.99)
            .expect("face");
        q.tangent_frame()
    };
    let near = |a: Vec3, b: Vec3| (a - b).length() < 1e-3;
    // Up: default UVs [x1, z1, x2, z2] → u along +x, v along +z.
    let up = frame_facing(Vec3::Y);
    assert!(near(up.t, Vec3::X) && near(up.b, Vec3::Z), "{up:?}");
    // North (−z): u = 16 − x (along −x), v = 16 − y (down the face, −y).
    let north = frame_facing(-Vec3::Z);
    assert!(
        near(north.t, -Vec3::X) && near(north.b, -Vec3::Y),
        "{north:?}"
    );
    // East (+x): u = 16 − z (along −z), v down.
    let east = frame_facing(Vec3::X);
    assert!(near(east.t, -Vec3::Z) && near(east.b, -Vec3::Y), "{east:?}");
}

#[test]
fn normal_maps_tilt_sunlight_on_the_floor() {
    let Some(gpu) = gpu() else { return };
    let base = IVec3::new(-2_000, 64, 900);
    // Only the sun, as a point, 45° high; no bounces: the floor's radiance is
    // albedo × E × (n·l) / π exactly, and the image is uniform.
    let render_floor = |texel: Option<[u8; 4]>, azimuth: f32, exposure: f32| {
        let pack = match texel {
            Some(t) => grey_pack_with_normal(t),
            None => grey_pack(),
        };
        let (mesh, assets) = floor(&pack, base, &[]);
        assert_eq!(assets.textures().has_pbr(), texel.is_some());
        let mut pt = path_tracer(&gpu, &mesh, &assets);
        pt.settings.max_bounces = 0;
        let mut scene = Scene::default();
        scene.sun.altitude = 45.0;
        scene.sun.azimuth = azimuth;
        scene.sun.angular_diameter = 0.0;
        scene.sky.intensity = 0.0;
        scene.camera.exposure = exposure;
        vertical_camera(
            &mut scene,
            base.as_vec3() + Vec3::new(0.5, 4.0, 0.5),
            true,
            30.0,
        );
        passes(&gpu, &mut pt, &scene, (16, 16), 4);
        mean_rgb(&readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap())
    };
    // 45° tilts (x or y = ±0.7071 → 218 / 37, z = 0.7071).
    let towards_east = [218, 128, 255, 255];
    let towards_west = [37, 128, 255, 255];
    let towards_south = [128, 218, 255, 255]; // +y = +v = +z on a top face

    // Sun in the east (+x): a normal tilted 45° towards it faces it head-on, so the floor
    // gets 1 / cos 45° = √2 times the flat floor's light: the flat floor at +0.5 EV.
    let flat_brighter = render_floor(None, 90.0, 0.5);
    let tilted = render_floor(Some(towards_east), 90.0, 0.0);
    assert!(
        near3(
            tilted,
            [flat_brighter[0], flat_brighter[1], flat_brighter[2]],
            2
        ),
        "tilted {tilted:?} vs flat +0.5 EV {flat_brighter:?}"
    );
    let flat = render_floor(None, 90.0, 0.0);
    assert!(tilted[0] > flat[0] + 10, "tilted {tilted:?} flat {flat:?}");
    // Tilted away (perpendicular to the sun): no direct light.
    let away = render_floor(Some(towards_west), 90.0, 0.0);
    assert!(near3(away, [0, 0, 0], 1), "away {away:?}");
    // The map's +y axis (DirectX "down") points along +v = +z (south) on a top face.
    let south = render_floor(Some(towards_south), 180.0, 0.0);
    assert!(
        near3(
            south,
            [flat_brighter[0], flat_brighter[1], flat_brighter[2]],
            2
        ),
        "south {south:?} vs flat +0.5 EV {flat_brighter:?}"
    );
    // A flat normal map changes nothing.
    let flat_map = render_floor(Some([128, 128, 255, 255]), 90.0, 0.0);
    assert!(
        near3(flat_map, [flat[0], flat[1], flat[2]], 1),
        "{flat_map:?} vs {flat:?}"
    );
}

/// The grey floor pack with a specular map of one texel everywhere.
fn grey_pack_with_specular(texel: [u8; 4]) -> Pack {
    let pack = grey_pack();
    pack.png(
        "grey_s",
        &image::RgbaImage::from_pixel(16, 16, image::Rgba(texel)),
    );
    pack
}

/// Mean of the displayed RGB over a (2r+1)² square around (x, y).
fn mean_around(rgba: &[u8], width: u32, x: u32, y: u32, r: u32) -> [u8; 4] {
    let mut sum = [0u32; 3];
    let mut n = 0;
    for yy in y - r..=y + r {
        for xx in x - r..=x + r {
            let p = pixel(rgba, width, xx, yy);
            for i in 0..3 {
                sum[i] += u32::from(p[i]);
            }
            n += 1;
        }
    }
    [
        (sum[0] / n) as u8,
        (sum[1] / n) as u8,
        (sum[2] / n) as u8,
        255,
    ]
}

#[test]
fn smooth_albedo_metal_mirrors_the_sky() {
    let Some(gpu) = gpu() else { return };
    // Smoothness 255, F0 = albedo (green 255): a mirror tinted by the grey albedo.
    let pack = grey_pack_with_specular([255, 255, 0, 255]);
    let base = IVec3::new(700, 64, -700);
    let (mesh, assets) = floor(&pack, base, &[]);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    let mut scene = Scene::default();
    scene.sun.intensity = 0.0;
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 6.0, 0.5),
        true,
        30.0,
    );
    passes(&gpu, &mut pt, &scene, (32, 32), 16);
    let rgba = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    // Looking straight down, the centre reflects the zenith: F = Schlick(albedo, 1) = albedo.
    let albedo = srgb_to_linear(188.0 / 255.0);
    let want = display(SkyModel::new(&scene).radiance(Vec3::Y) * albedo, 0.0);
    let p = mean_around(&rgba, 32, 16, 16, 1);
    eprintln!("mirror {p:?}, want {want:?}");
    assert!(near3(p, want, 2), "mirror {p:?}, want {want:?}");
}

#[test]
fn smooth_gold_reflects_the_sun_once() {
    let Some(gpu) = gpu() else { return };
    // Gold (green 231), smoothness 255: the sun's reflection must have exactly the disk's
    // radiance × gold's Fresnel × the albedo tint. Counting both light strategies without
    // MIS would double it; dropping one would lose it.
    let pack = grey_pack_with_specular([255, 231, 0, 255]);
    let base = IVec3::new(-900, 64, 40);
    let (mesh, assets) = floor(&pack, base, &[]);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.target_spp = 128;
    let mut scene = Scene::default();
    scene.sun.altitude = 45.0;
    scene.sun.azimuth = 90.0; // east, +x
    scene.sun.angular_diameter = 10.0;
    scene.sky.intensity = 0.0;
    // Looking east, 45° down at the floor: the mirror direction is the sun.
    scene.camera.position = base.as_vec3() + Vec3::new(-3.0, 4.0, 0.5);
    scene.camera.yaw = -90.0;
    scene.camera.pitch = 45.0;
    scene.camera.fov_y = 30.0;
    let sky = SkyModel::new(&scene);
    let (n, k) = aktis_assets::Metal::Gold.n_k();
    let f = aktis_pt::brdf::fresnel_conductor(
        Vec3::from(n),
        Vec3::from(k),
        std::f32::consts::FRAC_1_SQRT_2,
    );
    let albedo = srgb_to_linear(188.0 / 255.0);
    let expected = sky.sun_disk_radiance() * f * albedo;
    // Exposure that puts the brightest channel at 0.5 before the tonemap (mid-range).
    scene.camera.exposure = (0.5 / expected.max_element()).log2();
    let want = display(expected, scene.camera.exposure);
    passes(&gpu, &mut pt, &scene, (32, 32), 128);
    let rgba = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    let p = mean_around(&rgba, 32, 16, 16, 1);
    eprintln!("gold highlight {p:?}, want {want:?}");
    assert!(near3(p, want, 4), "highlight {p:?}, want {want:?}");
    assert!(p[0] > p[2], "gold is warm: {p:?}");
    // Far from the reflection, a smooth metal under a black sky stays dark.
    let edge = pixel(&rgba, 32, 1, 30);
    assert!(edge[0] < 20, "away from the highlight: {edge:?}");
}

#[test]
fn emission_map_glows_only_where_the_map_says() {
    let Some(gpu) = gpu() else { return };
    // `_s` alpha 127 (emission 0.5) on one half of the texture (u < 0.5), 255 (none) on the
    // other; a `glow` block (light level 15) uses the same texture.
    let pack = grey_pack();
    pack.png(
        "grey_s",
        &image::RgbaImage::from_fn(16, 16, |x, _| {
            image::Rgba([0, 0, 0, if x < 8 { 127 } else { 255 }])
        }),
    );
    pack.block(
        "glow",
        r#"{"all": "block/grey"}"#,
        &format!(
            r#"[{{"from": [0,0,0], "to": [16,16,16], "light_emission": 15, "faces": {CUBE_FACES}}}]"#
        ),
    );
    let base = IVec3::new(-900, 64, 900);
    let mut blocks: Vec<(&str, IVec3)> = (-8..8)
        .flat_map(|x| (-8..8).map(move |z| ("stone", IVec3::new(x, 0, z))))
        .collect();
    blocks.push(("glow", IVec3::new(3, 1, 3)));
    let (mesh, assets) = world(&pack, base, &blocks);
    assert!(assets.textures().has_pbr());
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    // No sun, no sky: the floor's light is its own emission (bounce rays from a flat floor
    // only see the black sky).
    let mut scene = Scene::default();
    scene.sun.intensity = 0.0;
    scene.sky.intensity = 0.0;
    // One floor block (−5, 0, −5), away from the glow block, nearly fills the view.
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(-4.5, 6.0, -4.5),
        true,
        10.0,
    );
    passes(&gpu, &mut pt, &scene, (32, 32), 4);
    let rgba = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    let albedo = srgb_to_linear(188.0 / 255.0);
    let half = display(Vec3::splat(albedo * 0.5 * EMISSION_RADIANCE), 0.0);
    // Columns well inside each half of the texture (the split runs through the image centre).
    let a = mean_around(&rgba, 32, 8, 16, 2);
    let b = mean_around(&rgba, 32, 24, 16, 2);
    eprintln!("emission map halves {a:?} {b:?}, want {half:?} and black");
    let (glow, dark) = if a[0] > b[0] { (a, b) } else { (b, a) };
    assert!(near3(glow, half, 2), "glowing half {glow:?}, want {half:?}");
    assert!(near3(dark, [0, 0, 0], 1), "dark half {dark:?}");

    // The glow block's top: light level 15 beats the map's 0.5 on both halves.
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(3.5, 7.0, 3.5),
        true,
        10.0,
    );
    pt.reset();
    passes(&gpu, &mut pt, &scene, (32, 32), 4);
    let rgba = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    let full = display(Vec3::splat(albedo * EMISSION_RADIANCE), 0.0);
    for x in [8, 24] {
        let p = mean_around(&rgba, 32, x, 16, 2);
        assert!(
            near3(p, full, 2),
            "glow block at column {x}: {p:?}, want {full:?}"
        );
    }
}

#[test]
fn pbr_off_renders_like_a_world_without_maps() {
    let Some(gpu) = gpu() else { return };
    // Smooth gold that also glows: PBR changes the image a lot.
    let mapped = grey_pack_with_specular([255, 231, 0, 200]);
    let plain = grey_pack();
    let base = IVec3::new(1_300, 64, 1_300);
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 4.0, 4.5);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 40.0;
    let size = (32, 32);
    let image = |pt: &mut PathTracer| {
        pt.reset();
        passes(&gpu, pt, &scene, size, 4);
        readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap()
    };

    let (mesh, assets) = floor(&plain, base, &[IVec3::new(0, 1, 0)]);
    let mut reference = path_tracer(&gpu, &mesh, &assets);
    assert!(!reference.has_pbr_maps());
    let want = image(&mut reference);

    let (mesh, assets) = floor(&mapped, base, &[IVec3::new(0, 1, 0)]);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    assert!(pt.has_pbr_maps() && pt.settings.pbr);
    let on = image(&mut pt);
    assert_ne!(on, want, "PBR on must change the image");
    // Switched off without re-uploading: the same bytes as the world without maps.
    pt.settings.pbr = false;
    assert_eq!(image(&mut pt), want, "PBR off differs from no maps");
    // And back on.
    pt.settings.pbr = true;
    assert_eq!(image(&mut pt), on);
}

/// Renders `n` passes of `view` (after a reset) and reads the denoiser features back.
fn features_after(
    gpu: &GpuContext,
    pt: &mut PathTracer,
    scene: &Scene,
    view: PtView,
    size: (u32, u32),
    n: u32,
) -> Features {
    pt.settings.view = view;
    pt.settings.target_spp = n;
    pt.reset();
    passes(gpu, pt, scene, size, n);
    pt.read_features(gpu)
        .unwrap()
        .expect("features after a pass")
}

/// The depth feature (M20 task 5): the first hit's distance from the eye, `NO_DEPTH` over the
/// sky, recorded only when asked for.
#[test]
fn the_depth_feature_holds_the_first_hits_distance() {
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(-300, 64, 300);
    let (mesh, assets) = floor(&pack, base, &[]);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    let mut scene = Scene::default();
    // 5 blocks above the floor's top, looking down with a 30° field of view.
    let eye = base.as_vec3() + Vec3::new(0.5, 6.0, 0.5);
    vertical_camera(&mut scene, eye, true, 30.0);
    let size = (16, 16);
    features_after(&gpu, &mut pt, &scene, PtView::Path, size, 2);
    assert!(pt.read_depth(&gpu).unwrap().is_none(), "off by default");

    pt.set_depth_feature(true);
    features_after(&gpu, &mut pt, &scene, PtView::Path, size, 4);
    let depth = pt.read_depth(&gpu).unwrap().expect("depth");
    assert_eq!(depth.len(), 256);
    // 5 straight down, at most 5 / cos(15° × √2) towards the corners.
    for (i, &d) in depth.iter().enumerate() {
        assert!((4.99..5.35).contains(&d), "pixel {i}: {d}");
    }
    let centre = depth[8 * 16 + 8];
    assert!(centre < 5.02, "{centre}");

    vertical_camera(&mut scene, eye, false, 30.0);
    features_after(&gpu, &mut pt, &scene, PtView::Path, size, 2);
    let depth = pt.read_depth(&gpu).unwrap().expect("depth");
    assert!(depth.iter().all(|&d| d == aktis_pt::passes::NO_DEPTH));
    // Not in other views.
    features_after(&gpu, &mut pt, &scene, PtView::AlbedoAov, size, 1);
    assert!(pt.read_depth(&gpu).unwrap().is_none());
}

fn assert_all_near(what: &str, values: &[[f32; 3]], want: [f32; 3], tol: f32) {
    for (i, v) in values.iter().enumerate() {
        assert!(
            (0..3).all(|c| (v[c] - want[c]).abs() <= tol),
            "{what} at pixel {i}: {v:?}, want {want:?}"
        );
    }
}

#[test]
fn features_hold_the_first_hits_albedo_and_normal() {
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(-300, 64, 300);
    let (mesh, assets) = floor(&pack, base, &[]);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    let mut scene = Scene::default();
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 6.0, 0.5),
        true,
        30.0,
    );
    let size = (16, 16);
    let grey = srgb_to_linear(188.0 / 255.0);

    let f = features_after(&gpu, &mut pt, &scene, PtView::Path, size, 4);
    assert_eq!(f.size, size);
    assert_eq!((f.albedo.len(), f.normal.len()), (256, 256));
    assert_all_near("albedo", &f.albedo, [grey; 3], 2e-3);
    assert_all_near("normal", &f.normal, [0.0, 1.0, 0.0], 1e-5);

    // The AOV views accumulate the same features; the normal view shows n × 0.5 + 0.5.
    let aov = features_after(&gpu, &mut pt, &scene, PtView::AlbedoAov, size, 4);
    assert_eq!(aov, f);
    let rgba = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    let shown = display_albedo(grey);
    assert!(
        rgba.as_chunks::<4>().0.iter().all(|p| p[..3] == [shown; 3]),
        "albedo AOV view {:?}, want {shown}",
        &rgba[..4]
    );
    features_after(&gpu, &mut pt, &scene, PtView::NormalAov, size, 1);
    let rgba = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    assert!(
        rgba.as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[..3] == [128, 255, 128]),
        "normal AOV view {:?}",
        &rgba[..4]
    );

    // Looking up at the sky: albedo 1, normal 0.
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 6.0, 0.5),
        false,
        30.0,
    );
    let sky = features_after(&gpu, &mut pt, &scene, PtView::Path, size, 1);
    assert_all_near("sky albedo", &sky.albedo, [1.0; 3], 0.0);
    assert_all_near("sky normal", &sky.normal, [0.0; 3], 0.0);
}

/// The 8-bit value the albedo views show for a linear albedo.
fn display_albedo(linear: f32) -> u8 {
    let s = if linear <= 0.003_130_8 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as u8
}

#[test]
fn reset_restarts_the_features() {
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(-400, 64, 400);
    let (mesh, assets) = floor(&pack, base, &[]);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    assert_eq!(
        pt.read_features(&gpu).unwrap(),
        None,
        "nothing rendered yet"
    );
    let mut scene = Scene::default();
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 6.0, 0.5),
        true,
        30.0,
    );
    pt.settings.target_spp = 3;
    passes(&gpu, &mut pt, &scene, (16, 16), 3);
    assert!(pt.read_features(&gpu).unwrap().is_some());
    pt.reset();
    assert_eq!(pt.read_features(&gpu).unwrap(), None, "reset drops them");

    // The first pass after a reset replaces the floor's features with the sky's.
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 6.0, 0.5),
        false,
        30.0,
    );
    passes(&gpu, &mut pt, &scene, (16, 16), 1);
    let f = pt.read_features(&gpu).unwrap().unwrap();
    assert_all_near("albedo", &f.albedo, [1.0; 3], 0.0);
    assert_all_near("normal", &f.normal, [0.0; 3], 0.0);
}

#[test]
fn metal_albedo_feature_is_its_reflectance_at_normal_incidence() {
    let Some(gpu) = gpu() else { return };
    // Iron (green 230), half smooth.
    let texel = [128, 230, 0, 255];
    let pack = grey_pack_with_specular(texel);
    let base = IVec3::new(-500, 64, 500);
    let (mesh, assets) = floor(&pack, base, &[]);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    assert!(pt.has_pbr_maps());
    let mut scene = Scene::default();
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 6.0, 0.5),
        true,
        30.0,
    );
    let grey = srgb_to_linear(188.0 / 255.0);
    let Reflection::Conductor { n, k } = Material::from_labpbr(Vec3::splat(grey), texel).reflection
    else {
        panic!("iron is a conductor");
    };
    let want = (fresnel_conductor(n, k, 1.0) * grey).to_array();
    let f = features_after(&gpu, &mut pt, &scene, PtView::Path, (16, 16), 2);
    assert_all_near("iron albedo", &f.albedo, want, 2e-3);
    // With maps bound, the floor's normal comes from the default `_n` texel (128, 128, 255),
    // which decodes to x = y = 1/255: a 0.2° tilt.
    assert_all_near("normal", &f.normal, [0.0, 1.0, 0.0], 5e-3);

    // With PBR off the floor is plain Lambert again: the albedo is the texture colour.
    pt.settings.pbr = false;
    let f = features_after(&gpu, &mut pt, &scene, PtView::Path, (16, 16), 2);
    assert_all_near("albedo, PBR off", &f.albedo, [grey; 3], 2e-3);
}

#[test]
fn glass_tints_the_albedo_feature_of_what_lies_behind() {
    let Some(gpu) = gpu() else { return };
    let pack = materials_pack();
    let base = IVec3::new(-600, 64, 600);
    let (mesh, assets) = floor_with_roof(&pack, base, "glass", 3, 3);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    let mut scene = Scene::default();
    // Above the glass roof, looking down through its two faces at the floor.
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 6.5, 0.5),
        true,
        30.0,
    );
    let size = (32, 32);
    let n = 64;
    let f = features_after(&gpu, &mut pt, &scene, PtView::Path, size, n);
    // Each blue face (alpha a) is the first surface with probability a (albedo blue);
    // otherwise the path passes it, tinted blue, down to the grey floor.
    let a = 128.0 / 255.0;
    let grey = srgb_to_linear(188.0 / 255.0);
    let want_blue = a + (1.0 - a) * a + (1.0 - a) * (1.0 - a) * grey;
    let mean_blue = f.albedo.iter().map(|v| v[2]).sum::<f32>() / f.albedo.len() as f32;
    eprintln!("glass albedo feature: mean blue {mean_blue}, want {want_blue}");
    assert!(
        (mean_blue - want_blue).abs() < 0.02,
        "{mean_blue} vs {want_blue}"
    );
    assert!(f.albedo.iter().all(|v| v[0] == 0.0 && v[1] == 0.0));
    // Every first surface faces up (glass top, glass bottom seen from above, floor).
    assert_all_near("normal", &f.normal, [0.0, 1.0, 0.0], 1e-5);

    // The AOV view makes the same random choices as the path view.
    let aov = features_after(&gpu, &mut pt, &scene, PtView::AlbedoAov, size, n);
    assert_eq!(aov, f);
}

/// Exposure of the denoiser test scene: −2 EV puts the sunlit floor in the mid tones, where
/// noise shows (at 0 EV it sits on the tonemap's shoulder).
const DENOISE_EV: f32 = -2.0;

/// Displayed value (0–1, before 8-bit rounding) of a linear radiance at [`DENOISE_EV`]: the
/// error metric for the denoiser test, so bright sky and sun don't dominate it.
fn shown(c: [f32; 3]) -> Vec3 {
    aktis_pt::color::linear_to_srgb(aktis_pt::color::aces(Vec3::from(c) * DENOISE_EV.exp2()))
}

fn display_rmse(a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
    let sum: f32 = a
        .iter()
        .zip(b)
        .map(|(x, y)| (shown(*x) - shown(*y)).length_squared())
        .sum();
    (sum / (a.len() * 3) as f32).sqrt()
}

/// A floor with a few stone blocks and a blue glass block: sun shadows, sky light, bounces.
fn denoise_scene(base: IVec3) -> (Pack, WorldMesh, MeshAssets) {
    let pack = materials_pack();
    let mut blocks: Vec<(&str, IVec3)> = (-8..8)
        .flat_map(|x| (-8..8).map(move |z| ("stone", IVec3::new(x, 0, z))))
        .collect();
    for p in [
        IVec3::new(0, 1, 0),
        IVec3::new(0, 2, 0),
        IVec3::new(2, 1, 1),
        IVec3::new(-2, 1, -1),
    ] {
        blocks.push(("stone", p));
    }
    blocks.push(("glass", IVec3::new(1, 1, -2)));
    let (mesh, assets) = world(&pack, base, &blocks);
    (pack, mesh, assets)
}

fn denoise_camera(scene: &mut Scene, base: IVec3) {
    scene.camera.position = base.as_vec3() + Vec3::new(5.0, 5.0, 5.0);
    scene.camera.yaw = 135.0;
    scene.camera.pitch = 35.0;
    scene.camera.fov_y = 60.0;
    scene.camera.exposure = DENOISE_EV;
}

#[test]
fn denoised_image_is_much_closer_to_the_reference() {
    let Some(gpu) = gpu() else { return };
    if !aktis_pt::denoise::AVAILABLE {
        eprintln!("skipped: built without the `denoise` feature");
        return;
    }
    let base = IVec3::new(800, 64, 800);
    let (_pack, mesh, assets) = denoise_scene(base);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    let mut scene = Scene::default();
    denoise_camera(&mut scene, base);
    let size = (96, 96);

    pt.settings.target_spp = 4096;
    passes(&gpu, &mut pt, &scene, size, 4096);
    let reference = pt.denoise_input(&gpu).unwrap().unwrap().color;

    pt.reset();
    passes(&gpu, &mut pt, &scene, size, 4);
    let noisy = pt.denoise_input(&gpu).unwrap().unwrap();
    let denoised = aktis_pt::denoise::denoise(&noisy).unwrap();
    let before = display_rmse(&noisy.color, &reference);
    let after = display_rmse(&denoised.color, &reference);
    eprintln!(
        "4 spp vs 4096 spp reference: RMSE {before:.4} noisy, {after:.4} denoised ({:?})",
        denoised.elapsed
    );
    if let Ok(dir) = std::env::var("AKTIS_TEST_PNG_DIR") {
        let save = |name: &str, c: &[[f32; 3]]| {
            let img = image::RgbaImage::from_fn(size.0, size.1, |x, y| {
                let v = shown(c[(y * size.0 + x) as usize]) * 255.0;
                image::Rgba([v.x.round() as u8, v.y.round() as u8, v.z.round() as u8, 255])
            });
            img.save(Path::new(&dir).join(name)).unwrap();
        };
        save("denoise_reference_4096spp.png", &reference);
        save("denoise_noisy_4spp.png", &noisy.color);
        save("denoise_denoised_4spp.png", &denoised.color);
    }
    // Measured on Metal: 0.0223 → 0.0071 (3.1×); keep some margin for other GPUs.
    assert!(after < before / 2.5, "RMSE {before} → {after}");
    // For scale: the raw error after more samples.
    for spp in [16, 64, 256] {
        pt.reset();
        pt.settings.target_spp = spp;
        passes(&gpu, &mut pt, &scene, size, spp);
        let raw = pt.denoise_input(&gpu).unwrap().unwrap().color;
        eprintln!(
            "  raw {spp} spp: RMSE {:.4}",
            display_rmse(&raw, &reference)
        );
    }
}

#[test]
fn denoised_images_are_shown_only_for_their_own_accumulation() {
    let Some(gpu) = gpu() else { return };
    let base = IVec3::new(900, 64, 900);
    let (_pack, mesh, assets) = denoise_scene(base);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    let mut scene = Scene::default();
    denoise_camera(&mut scene, base);
    let size = (32, 24);
    pt.settings.target_spp = 8;
    passes(&gpu, &mut pt, &scene, size, 2);
    let raw = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    let input = pt.denoise_input(&gpu).unwrap().unwrap();
    assert_eq!(input.stamp, pt.stamp());
    assert_eq!(input.color.len(), 32 * 24);

    // A made-up "denoised" image (no OIDN needed): a horizontal ramp.
    let ramp: Vec<[f32; 3]> = (0..32 * 24).map(|i| [(i % 32) as f32 / 8.0; 3]).collect();
    let image = aktis_pt::denoise::DenoisedImage {
        size,
        color: ramp.clone(),
        stamp: input.stamp,
        elapsed: std::time::Duration::ZERO,
    };
    assert!(
        pt.show_denoised(
            &gpu,
            &image,
            Look {
                exposure: 1.0,
                ..Look::default()
            }
        )
        .unwrap()
    );
    assert!(pt.showing_denoised());
    let out = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    for (i, p) in out.as_chunks::<4>().0.iter().enumerate() {
        let want = display(Vec3::from(ramp[i]), 1.0);
        assert!(
            (0..3).all(|c| (i32::from(p[c]) - i32::from(want[c])).abs() <= 1),
            "pixel {i}: {p:?}, want {want:?}"
        );
    }

    // Back to the accumulation: the same image as the last pass drew.
    pt.show_raw(&gpu, Look::of(&scene));
    assert!(!pt.showing_denoised());
    let again = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    assert!(differing(&raw, &again, 1) == 0.0, "raw view changed");

    // Stale results are refused: another pass, a reset, another size.
    passes(&gpu, &mut pt, &scene, size, 1);
    assert!(
        !pt.show_denoised(
            &gpu,
            &image,
            Look {
                exposure: 0.0,
                ..Look::default()
            }
        )
        .unwrap(),
        "after a pass"
    );
    let mut fresh = image.clone();
    fresh.stamp = pt.stamp();
    pt.reset();
    assert!(
        !pt.show_denoised(
            &gpu,
            &fresh,
            Look {
                exposure: 0.0,
                ..Look::default()
            }
        )
        .unwrap(),
        "after a reset"
    );
    passes(&gpu, &mut pt, &scene, (16, 16), 1);
    fresh.stamp = pt.stamp();
    assert!(
        !pt.show_denoised(
            &gpu,
            &fresh,
            Look {
                exposure: 0.0,
                ..Look::default()
            }
        )
        .unwrap(),
        "other size"
    );

    // Only the path view has a colour to denoise.
    pt.settings.view = PtView::Albedo;
    pt.reset();
    passes(&gpu, &mut pt, &scene, size, 1);
    assert_eq!(pt.denoise_input(&gpu).unwrap(), None);
}

// ---- Glowing blocks as lights ----

/// Mean linear radiance per pixel of the path view after `spp` passes.
fn linear_image(
    gpu: &GpuContext,
    pt: &mut PathTracer,
    scene: &Scene,
    size: (u32, u32),
    spp: u32,
) -> Vec<[f32; 3]> {
    pt.settings.target_spp = spp;
    pt.reset();
    passes(gpu, pt, scene, size, spp);
    pt.denoise_input(gpu).unwrap().unwrap().color
}

fn mean_luma(img: &[[f32; 3]]) -> f32 {
    img.iter().map(|c| (c[0] + c[1] + c[2]) / 3.0).sum::<f32>() / img.len() as f32
}

fn linear_rmse(a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
    let sum: f32 = a
        .iter()
        .zip(b)
        .map(|(x, y)| (Vec3::from(*x) - Vec3::from(*y)).length_squared())
        .sum();
    (sum / (a.len() * 3) as f32).sqrt()
}

#[test]
fn light_sampling_matches_hit_only_light_with_far_less_noise() {
    let Some(gpu) = gpu() else { return };
    let plain = materials_pack();
    plain.block(
        "glow_glass",
        r#"{"all": "block/blue"}"#,
        &format!(
            r#"[{{"from": [0,0,0], "to": [16,16,16], "light_emission": 15, "faces": {CUBE_FACES}}}]"#
        ),
    );
    // The same blocks with a LabPBR specular map (rough dielectric, F0 ≈ 0.16): MIS with GGX.
    let pbr = materials_pack();
    pbr.png(
        "grey_s",
        &image::RgbaImage::from_pixel(16, 16, image::Rgba([150, 40, 0, 255])),
    );
    let base = IVec3::new(-900, 64, 900);
    for (name, pack, light) in [
        ("plain", &plain, "glow"),
        ("pbr", &pbr, "glow"),
        ("translucent", &plain, "glow_glass"),
    ] {
        let mut blocks: Vec<(&str, IVec3)> = (-8..8)
            .flat_map(|x| (-8..8).map(move |z| ("stone", IVec3::new(x, 0, z))))
            .collect();
        blocks.push((light, IVec3::new(0, 1, 0)));
        let (mesh, assets) = world(pack, base, &blocks);
        let mut pt = path_tracer(&gpu, &mesh, &assets);
        // Five faces: the bottom one is culled against the floor.
        assert_eq!(
            pt.light_count(),
            5,
            "{name}: the glowing cube's faces are lights"
        );
        // No sun or sky; looking down at the floor 5 blocks from the light (out of view),
        // where it covers a small solid angle and bounces rarely find it.
        let mut scene = Scene::default();
        scene.sun.intensity = 0.0;
        scene.sky.intensity = 0.0;
        vertical_camera(
            &mut scene,
            base.as_vec3() + Vec3::new(5.5, 4.0, 0.5),
            true,
            30.0,
        );
        let size = (32, 32);

        // Light sampling adds direct light at the last vertex too, which hit-only paths only
        // reach with one bounce more: compare 3 bounces with 4.
        pt.settings.light_mode = aktis_pt::LightMode::One;
        pt.settings.max_bounces = 3;
        let reference = linear_image(&gpu, &mut pt, &scene, size, 4096);
        let sampled = linear_image(&gpu, &mut pt, &scene, size, 16);
        pt.settings.light_mode = aktis_pt::LightMode::None;
        pt.settings.max_bounces = 4;
        // Hit-only is noisy here: more samples so its mean is good to ~1 %.
        let hit_only = linear_image(&gpu, &mut pt, &scene, size, 16384);
        let hit_only_16 = linear_image(&gpu, &mut pt, &scene, size, 16);

        let (m_ref, m_hit) = (mean_luma(&reference), mean_luma(&hit_only));
        let (e_sampled, e_hit) = (
            linear_rmse(&sampled, &reference),
            linear_rmse(&hit_only_16, &reference),
        );
        eprintln!(
            "{name}: mean {m_ref:.5} sampled (4096 spp) vs {m_hit:.5} hit-only (16384 spp); \
             16 spp RMSE {e_sampled:.4} sampled vs {e_hit:.4} hit-only"
        );
        assert!(m_ref > 1e-4, "{name}: the floor must be lit ({m_ref})");
        // Same light on average (unbiased, no double counting) …
        assert!(
            (m_ref - m_hit).abs() < 0.03 * m_hit,
            "{name}: {m_ref} vs {m_hit}"
        );
        // … with far less noise.
        assert!(e_sampled < e_hit / 3.0, "{name}: {e_sampled} vs {e_hit}");
    }
}

#[test]
fn worlds_without_glowing_blocks_have_no_lights() {
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let (mesh, assets) = floor(&pack, IVec3::new(0, 64, 0), &[]);
    let pt = path_tracer(&gpu, &mesh, &assets);
    assert_eq!(pt.light_count(), 0);
    assert_eq!(PathTracer::new(&gpu).light_count(), 0);
}

// ---- Fluids ----

/// `grey_pack` plus water: a model without elements (like the game) and a still texture.
fn water_pack() -> Pack {
    let pack = grey_pack();
    pack.write(
        "assets/minecraft/blockstates/water.json",
        r#"{"variants": {"": {"model": "block/water"}}}"#,
    );
    pack.write(
        "assets/minecraft/models/block/water.json",
        r#"{"textures": {"particle": "block/water_still"}}"#,
    );
    pack.png(
        "water_still",
        &image::RgbaImage::from_fn(16, 16, |x, y| {
            let v = 150 + ((x + y) % 4) as u8 * 20;
            image::Rgba([v, v, v, 170])
        }),
    );
    pack
}

#[test]
fn sloped_water_matches_the_preview() {
    let Some(gpu) = gpu() else { return };
    let pack = water_pack();
    let base = IVec3::new(400, 64, -400);
    // A stone floor; a source at the corner flowing east and south (levels 1–3), so the
    // surface slopes and the sides are trapezoids.
    let mut blocks: Vec<(String, IVec3)> = (-4..6)
        .flat_map(|x| (-4..6).map(move |z| ("stone".to_owned(), IVec3::new(x, 0, z))))
        .collect();
    for (x, z) in [(0, 0), (1, 0), (2, 0), (0, 1), (1, 1), (0, 2), (3, 0)] {
        let level = (x + z).min(3);
        blocks.push((format!("water[level={level}]"), IVec3::new(x, 1, z)));
    }
    let mut stack = AssetStack::new();
    stack
        .push(AssetSource::ResourcePack(pack.path().to_path_buf()))
        .unwrap();
    let mut grid = BlockGrid::new(Selection::new(base - 16, base + 31));
    for (name, at) in &blocks {
        let state = match name.split_once("[level=") {
            Some((n, rest)) => {
                BlockState::new(format!("minecraft:{n}")).with("level", rest.trim_end_matches(']'))
            }
            None => BlockState::new(format!("minecraft:{name}")),
        };
        let id = grid.states_mut().intern(state).unwrap();
        grid.set(base + *at, id);
    }
    let assets = MeshAssets::build(&stack, grid.states());
    let mesh = mesh_world(&grid, &assets);
    let quad_grid = QuadGrid::build(&mesh);
    assert!(
        quad_grid.stats().skewed > 0,
        "the sloped surface must produce non-parallelogram quads"
    );

    // From the south-east, looking down at the water.
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(4.5, 4.0, 5.0);
    scene.camera.yaw = 150.0;
    scene.camera.pitch = 35.0;
    let (a, b) = both(&gpu, &mesh, &assets, &scene, (128, 96));
    let d = differing(&a, &b, 3);
    eprintln!("sloped water: {:.3} % differ", d * 100.0);
    if let Ok(dir) = std::env::var("AKTIS_TEST_PNG_DIR") {
        let save = |name: &str, px: &[u8]| {
            image::RgbaImage::from_raw(128, 96, px.to_vec())
                .unwrap()
                .save(Path::new(&dir).join(name))
                .unwrap();
        };
        save("pt_gpu_water_preview.png", &a);
        save("pt_gpu_water_pt.png", &b);
    }
    assert!(d < 0.02, "{:.3} % of pixels differ", d * 100.0);
}

#[test]
fn flowing_water_faces_are_traced_as_water() {
    let Some(gpu) = gpu() else { return };
    let base = IVec3::new(460, 64, -400);
    // A sloped pool (levels 0–3 over stone), meshed with and without a flowing texture: the
    // flowing faces must refract and absorb like still ones (M13 task 5).
    let mesh_with = |pack: &Pack| {
        let mut stack = AssetStack::new();
        stack
            .push(AssetSource::ResourcePack(pack.path().to_path_buf()))
            .unwrap();
        let mut grid = BlockGrid::new(Selection::new(base - 16, base + 31));
        let stone = grid
            .states_mut()
            .intern(BlockState::new("minecraft:stone"))
            .unwrap();
        for x in -4..6 {
            for z in -4..6 {
                grid.set(base + IVec3::new(x, 0, z), stone);
            }
        }
        for (x, z) in [(0, 0), (1, 0), (2, 0), (0, 1), (1, 1), (0, 2), (3, 0)] {
            let level = (x + z).min(3).to_string();
            let id = grid
                .states_mut()
                .intern(BlockState::new("minecraft:water").with("level", &level))
                .unwrap();
            grid.set(base + IVec3::new(x, 1, z), id);
        }
        let assets = MeshAssets::build(&stack, grid.states());
        (mesh_world(&grid, &assets), assets)
    };
    let still_pack = water_pack();
    let flow_pack = water_pack();
    flow_pack.png(
        "water_flow",
        &image::RgbaImage::from_fn(32, 32, |x, y| {
            let v = 150 + ((x + y) % 4) as u8 * 20;
            image::Rgba([v, v, v, 170])
        }),
    );
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(4.5, 4.0, 5.0);
    scene.camera.yaw = 150.0;
    scene.camera.pitch = 35.0;
    let mut images = Vec::new();
    for pack in [&still_pack, &flow_pack] {
        let (mesh, assets) = mesh_with(pack);
        let flow = assets
            .textures()
            .layer(&aktis_assets::ResourceLocation::parse("minecraft:block/water_flow").unwrap());
        let uses_flow = mesh
            .sections
            .iter()
            .flat_map(|s| &s.translucent.vertices)
            .any(|v| u32::from(v.layer) == flow);
        assert_eq!(uses_flow, std::ptr::eq(pack, &flow_pack), "flowing faces");
        let mut pt = path_tracer(&gpu, &mesh, &assets);
        assert!(pt.has_water());
        images.push(linear_image(&gpu, &mut pt, &scene, (48, 32), 64));
    }
    let rmse = linear_rmse(&images[0], &images[1]);
    eprintln!(
        "still vs flowing texture: rmse {rmse}, mean {}",
        mean_luma(&images[0])
    );
    assert!(rmse < 0.03 * mean_luma(&images[0]), "{rmse}");
}

// ---- Water material ----

/// `materials_pack` (stone, glass, glow…) plus water and a black block `dark`.
fn water_materials_pack() -> Pack {
    let pack = materials_pack();
    pack.write(
        "assets/minecraft/blockstates/water.json",
        r#"{"variants": {"": {"model": "block/water"}}}"#,
    );
    pack.write(
        "assets/minecraft/models/block/water.json",
        r#"{"textures": {"particle": "block/water_still"}}"#,
    );
    pack.png(
        "water_still",
        &image::RgbaImage::from_pixel(16, 16, image::Rgba([180, 180, 180, 170])),
    );
    pack.block(
        "dark",
        r#"{"all": "block/black"}"#,
        &format!(r#"[{{"from": [0,0,0], "to": [16,16,16], "faces": {CUBE_FACES}}}]"#),
    );
    pack.png(
        "black",
        &image::RgbaImage::from_pixel(16, 16, image::Rgba([0, 0, 0, 255])),
    );
    pack
}

/// Absorption coefficient of the mesher's water tint.
fn water_sigma() -> Vec3 {
    let t = aktis_render::mesh::WATER.map(|c| srgb_to_linear(f32::from(c) / 255.0));
    aktis_pt::water::absorption(Vec3::from(t))
}

/// Interior surface height of a wide pool of sources (8/9 in the mesh's 1/1024 steps).
fn pool_surface() -> f32 {
    (8.0f32 / 9.0 * 1024.0).round() / 1024.0
}

fn mean_rgb_linear(img: &[[f32; 3]]) -> Vec3 {
    img.iter().map(|c| Vec3::from(*c)).sum::<Vec3>() / img.len() as f32
}

#[test]
fn sunlight_through_flat_water_is_absorbed_both_ways() {
    let Some(gpu) = gpu() else { return };
    let pack = water_materials_pack();
    let base = IVec3::new(-200, 64, -200);
    // Grey floor, a pool of water two blocks deep over its middle.
    let mut blocks: Vec<(&str, IVec3)> = (-8..8)
        .flat_map(|x| (-8..8).map(move |z| ("stone", IVec3::new(x, 0, z))))
        .collect();
    for x in -5..=5 {
        for z in -5..=5 {
            blocks.push(("water", IVec3::new(x, 1, z)));
            blocks.push(("water", IVec3::new(x, 2, z)));
        }
    }
    let (mesh, assets) = world(&pack, base, &blocks);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    assert!(pt.has_water());
    let mut scene = Scene::default();
    overhead_sun_only(&mut scene);
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 6.0, 0.5),
        true,
        8.0,
    );
    pt.settings.max_bounces = 0;
    let img = linear_image(&gpu, &mut pt, &scene, (16, 16), 256);
    let got = mean_rgb_linear(&img);

    // Camera ray: refracts in (1 − F0), crosses depth d to the floor and back up the same
    // way for the sun's shadow ray: (1 − F0)² · e^(−2σd) · albedo · E / π.
    let d = 1.0 + pool_surface();
    let f0 = aktis_pt::water::fresnel_dielectric(1.0, 1.0 / aktis_pt::water::WATER_IOR);
    let albedo = srgb_to_linear(188.0 / 255.0);
    let sun = SkyModel::new(&scene).sun_irradiance;
    let want = sun * albedo / std::f32::consts::PI
        * (1.0 - f0).powi(2)
        * aktis_pt::water::transmittance(water_sigma(), 2.0 * d);
    eprintln!("floor under 2 blocks of water: {got} (want {want})");
    for c in 0..3 {
        assert!(
            (got[c] - want[c]).abs() <= 0.02 * want[c].max(1e-3),
            "channel {c}: {got} vs {want}"
        );
    }
    // Blue survives best, red least.
    assert!(got.z > got.y && got.y > got.x);
}

#[test]
fn water_reflects_a_glowing_wall_by_fresnel_at_a_grazing_angle() {
    let Some(gpu) = gpu() else { return };
    let pack = water_materials_pack();
    let base = IVec3::new(-200, 64, 300);
    // Black floor, one layer of water, a glowing wall beyond the pool's far edge.
    let mut blocks: Vec<(&str, IVec3)> = (-6..=6)
        .flat_map(|x| (-4..=9).map(move |z| ("dark", IVec3::new(x, 0, z))))
        .collect();
    for x in -5..=5 {
        for z in -3..=7 {
            blocks.push(("water", IVec3::new(x, 1, z)));
        }
    }
    for x in -6..=6 {
        for y in 1..=6 {
            blocks.push(("glow", IVec3::new(x, y, 8)));
        }
    }
    let (mesh, assets) = world(&pack, base, &blocks);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    let mut scene = Scene::default();
    scene.sun.intensity = 0.0;
    scene.sky.intensity = 0.0;
    // One block above the water, looking south 15° down: 75° from the surface normal.
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 1.0 + pool_surface() + 1.0, 0.5);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 15.0;
    scene.camera.fov_y = 2.0;
    let img = linear_image(&gpu, &mut pt, &scene, (16, 16), 256);
    let got = mean_rgb_linear(&img);

    // Reflected with probability F into the wall (L = albedo × level 15 emission); refracted
    // rays end on the black floor. F averaged over the pixel rows (74°–76°).
    let n = 64;
    let f = (0..n)
        .map(|i| {
            let deg = 74.0 + 2.0 * (i as f32 + 0.5) / n as f32;
            aktis_pt::water::fresnel_dielectric(
                deg.to_radians().cos(),
                1.0 / aktis_pt::water::WATER_IOR,
            )
        })
        .sum::<f32>()
        / n as f32;
    let le = srgb_to_linear(188.0 / 255.0) * EMISSION_RADIANCE;
    let want = f * le;
    eprintln!("grazing reflection: {got} (want {want}, F = {f})");
    for c in 0..3 {
        assert!((got[c] - want).abs() <= 0.04 * want, "{got} vs {want}");
    }
}

#[test]
fn an_underwater_camera_sees_through_absorbing_water() {
    let Some(gpu) = gpu() else { return };
    let pack = water_materials_pack();
    let base = IVec3::new(300, 64, 300);
    // A pool three blocks deep over a black floor, a glowing wall at its south end.
    let mut blocks: Vec<(&str, IVec3)> = (-6..=6)
        .flat_map(|x| (-4..=7).map(move |z| ("dark", IVec3::new(x, 0, z))))
        .collect();
    for x in -5..=5 {
        for z in -3..=5 {
            for y in 1..=3 {
                blocks.push(("water", IVec3::new(x, y, z)));
            }
        }
    }
    for x in -6..=6 {
        for y in 1..=5 {
            blocks.push(("glow", IVec3::new(x, y, 6)));
        }
    }
    let (mesh, assets) = world(&pack, base, &blocks);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    let mut scene = Scene::default();
    scene.sun.intensity = 0.0;
    scene.sky.intensity = 0.0;
    // In the middle of the water, looking south (horizontally) at the wall 5.5 blocks away.
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 2.5, 0.5);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 0.0;
    scene.camera.fov_y = 4.0;
    pt.settings.max_bounces = 0;
    let img = linear_image(&gpu, &mut pt, &scene, (16, 16), 16);
    let got = mean_rgb_linear(&img);
    let le = srgb_to_linear(188.0 / 255.0) * EMISSION_RADIANCE;
    let want = le * aktis_pt::water::transmittance(water_sigma(), 5.5);
    eprintln!("underwater: {got} (want {want})");
    for c in 0..3 {
        assert!(
            (got[c] - want[c]).abs() <= 0.02 * want[c],
            "channel {c}: {got} vs {want}"
        );
    }
}

// ---- Water: waves, clarity and colour, murk, the water plane (M13) ----

/// Like `linear_image`, with every pass at `clock`.
fn linear_image_at(
    gpu: &GpuContext,
    pt: &mut PathTracer,
    scene: &Scene,
    size: (u32, u32),
    spp: u32,
    clock: aktis_render::FrameClock,
) -> Vec<[f32; 3]> {
    pt.settings.target_spp = spp;
    pt.reset();
    for _ in 0..spp {
        pt.render(
            gpu,
            &FrameInput {
                scene,
                resolution: size,
                clock,
                shutter: &[],
            },
        )
        .unwrap();
    }
    pt.denoise_input(gpu).unwrap().unwrap().color
}

#[test]
fn waves_break_up_a_reflection_and_follow_the_clock() {
    use aktis_render::FrameClock;
    use aktis_scene::WaveMode;
    let Some(gpu) = gpu() else { return };
    let pack = water_materials_pack();
    let base = IVec3::new(-700, 64, 300);
    // Black floor, one layer of water, a glowing wall with dark stripes beyond the pool.
    let mut blocks: Vec<(&str, IVec3)> = (-8..=8)
        .flat_map(|x| (-4..=13).map(move |z| ("dark", IVec3::new(x, 0, z))))
        .collect();
    for x in -7..=7 {
        for z in -3..=11 {
            blocks.push(("water", IVec3::new(x, 1, z)));
        }
    }
    for x in -8..=8 {
        for y in 1..=8 {
            blocks.push((
                if (x + y) % 2 == 0 { "glow" } else { "dark" },
                IVec3::new(x, y, 12),
            ));
        }
    }
    let (mesh, assets) = world(&pack, base, &blocks);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.max_bounces = 0;
    let mut scene = Scene::default();
    scene.sun.intensity = 0.0;
    scene.sky.intensity = 0.0;
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 1.0 + pool_surface() + 1.5, 0.5);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 12.0;
    scene.camera.fov_y = 20.0;
    let size = (48, 32);

    // Three seconds in, with a still image's random seed (frame None), so only the waves
    // can change the image.
    let later = FrameClock {
        time: 3.0,
        frame: None,
        ..FrameClock::STILL
    };
    let still = linear_image(&gpu, &mut pt, &scene, size, 64);
    // Still water ignores the clock.
    let still_later = linear_image_at(&gpu, &mut pt, &scene, size, 64, later);
    assert_eq!(still, still_later, "still water ignores the clock");

    scene.water.waves = WaveMode::Noise;
    let noise = linear_image(&gpu, &mut pt, &scene, size, 64);
    let noise_later = linear_image_at(&gpu, &mut pt, &scene, size, 64, later);
    let moved = linear_rmse(&noise, &noise_later);
    eprintln!(
        "waves: still vs noise rmse {}, t 0 vs 3 s rmse {moved}; means {} {}",
        linear_rmse(&still, &noise),
        mean_luma(&still),
        mean_luma(&noise)
    );
    assert!(
        linear_rmse(&still, &noise) > 0.05 * mean_luma(&still),
        "waves change the image"
    );
    assert!(
        moved > 0.05 * mean_luma(&noise),
        "waves move with the timeline"
    );
    // The reflection's energy stays about the same (Fresnel at slightly other angles).
    let ratio = mean_luma(&noise) / mean_luma(&still);
    assert!(ratio > 0.6 && ratio < 1.6, "{ratio}");
    if let Ok(dir) = std::env::var("AKTIS_TEST_PNG_DIR") {
        for (name, img) in [
            ("pt_gpu_waves_still.png", &still),
            ("pt_gpu_waves_noise.png", &noise),
        ] {
            let px: Vec<u8> = img
                .iter()
                .flat_map(|c| {
                    let d = display(Vec3::from(*c), 0.0);
                    [d[0], d[1], d[2], 255]
                })
                .collect();
            image::RgbaImage::from_raw(size.0, size.1, px)
                .unwrap()
                .save(Path::new(&dir).join(name))
                .unwrap();
        }
    }
}

/// A pool three blocks deep over a black floor with a glowing wall at its south end; the
/// camera in the water, looking south at the wall 5.5 blocks away (as
/// `an_underwater_camera_sees_through_absorbing_water`).
fn underwater_wall(pack: &Pack, base: IVec3) -> (WorldMesh, MeshAssets, Scene) {
    let mut blocks: Vec<(&str, IVec3)> = (-6..=6)
        .flat_map(|x| (-4..=7).map(move |z| ("dark", IVec3::new(x, 0, z))))
        .collect();
    for x in -5..=5 {
        for z in -3..=5 {
            for y in 1..=3 {
                blocks.push(("water", IVec3::new(x, y, z)));
            }
        }
    }
    for x in -6..=6 {
        for y in 1..=5 {
            blocks.push(("glow", IVec3::new(x, y, 6)));
        }
    }
    let (mesh, assets) = world(pack, base, &blocks);
    let mut scene = Scene::default();
    scene.sun.intensity = 0.0;
    scene.sky.intensity = 0.0;
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 2.5, 0.5);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 0.0;
    scene.camera.fov_y = 4.0;
    (mesh, assets, scene)
}

#[test]
fn clarity_and_a_custom_colour_set_the_absorption() {
    use aktis_scene::WaterColorMode;
    let Some(gpu) = gpu() else { return };
    let pack = water_materials_pack();
    let base = IVec3::new(340, 64, 300);
    let (mesh, assets, mut scene) = underwater_wall(&pack, base);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.max_bounces = 0;
    let le = srgb_to_linear(188.0 / 255.0) * EMISSION_RADIANCE;
    let check = |got: Vec3, want: Vec3, what: &str| {
        eprintln!("{what}: {got} (want {want})");
        for c in 0..3 {
            assert!(
                (got[c] - want[c]).abs() <= 0.02 * want[c].max(1e-4),
                "{what}, channel {c}: {got} vs {want}"
            );
        }
    };
    // Biome colour, clarity 3: the tint's absorption over 3 blocks instead of 8.
    scene.water.clarity = 3.0;
    let t = aktis_render::mesh::WATER.map(|c| srgb_to_linear(f32::from(c) / 255.0));
    let sigma = aktis_pt::water::absorption_over(Vec3::from(t), 3.0);
    let got = mean_rgb_linear(&linear_image(&gpu, &mut pt, &scene, (16, 16), 16));
    check(
        got,
        le * aktis_pt::water::transmittance(sigma, 5.5),
        "biome, clarity 3",
    );
    // A custom green, clarity 12.
    scene.water.color_mode = WaterColorMode::Custom;
    scene.water.color = Vec3::new(0.3, 0.8, 0.4);
    scene.water.clarity = 12.0;
    let sigma = aktis_pt::water::absorption_over(scene.water.color, 12.0);
    let got = mean_rgb_linear(&linear_image(&gpu, &mut pt, &scene, (16, 16), 16));
    check(
        got,
        le * aktis_pt::water::transmittance(sigma, 5.5),
        "custom, clarity 12",
    );
    assert!(got.y > got.z && got.z > got.x, "green water: {got}");
}

#[test]
fn murky_water_shows_light_shafts() {
    let Some(gpu) = gpu() else { return };
    let pack = water_materials_pack();
    let base = IVec3::new(-500, 64, -500);
    // A pool six blocks deep with black walls and floor under a black roof that has a 2 × 2
    // hole over its middle; the sun straight overhead.
    let mut blocks: Vec<(&str, IVec3)> = Vec::new();
    for x in -8..=8 {
        for z in -8..=8 {
            blocks.push(("dark", IVec3::new(x, 0, z)));
            let edge = x.abs() == 8 || z.abs() == 8;
            for y in 1..=6 {
                blocks.push((if edge { "dark" } else { "water" }, IVec3::new(x, y, z)));
            }
            if !(0..=1).contains(&x) || !(0..=1).contains(&z) {
                blocks.push(("dark", IVec3::new(x, 7, z)));
            }
        }
    }
    let (mesh, assets) = world(&pack, base, &blocks);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.max_bounces = 2;
    let mut scene = Scene::default();
    overhead_sun_only(&mut scene);
    // In the water five blocks north of the hole, looking south at it horizontally.
    scene.camera.position = base.as_vec3() + Vec3::new(1.0, 3.5, -4.0);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 0.0;
    scene.camera.fov_y = 30.0;
    let size = (32, 16);
    // The shaft's columns (the hole spans x 0–2, 5 blocks ahead: about ±11° of the
    // centre) against columns well to the side.
    let columns = |img: &[[f32; 3]]| {
        let col = |x0: usize, x1: usize| {
            let mut sum = 0.0;
            for y in 0..size.1 as usize {
                for x in x0..x1 {
                    let c = img[y * size.0 as usize + x];
                    sum += c[0] + c[1] + c[2];
                }
            }
            sum / ((x1 - x0) * size.1 as usize) as f32
        };
        (col(14, 18), (col(0, 4) + col(28, 32)) / 2.0)
    };
    let clear = linear_image(&gpu, &mut pt, &scene, size, 128);
    scene.water.murk = 0.15;
    let murky = linear_image(&gpu, &mut pt, &scene, size, 128);
    let (clear_shaft, clear_side) = columns(&clear);
    let (shaft, side) = columns(&murky);
    eprintln!("light shaft: clear {clear_shaft} / {clear_side}, murky {shaft} / {side}");
    assert!(
        shaft > 3.0 * side.max(1e-4),
        "the shaft stands out in murky water"
    );
    assert!(
        shaft > 5.0 * clear_shaft.max(1e-5),
        "clear water shows no shaft"
    );
}

/// One stone block far below the camera, so the path tracer has a world (its grid box is
/// small); the camera 30 blocks above the plane looking at the horizon.
fn plane_scene(pack: &Pack, base: IVec3) -> (WorldMesh, MeshAssets, Scene) {
    let (mesh, assets) = world(pack, base, &[("stone", IVec3::ZERO)]);
    let mut scene = Scene::default();
    scene.sun.altitude = 60.0;
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 30.0, 0.5);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 0.0;
    scene.camera.fov_y = 20.0;
    scene.water.plane.enabled = true;
    scene.water.plane.height = base.y as f32 - 1.0;
    (mesh, assets, scene)
}

#[test]
fn the_water_plane_reaches_the_horizon() {
    let Some(gpu) = gpu() else { return };
    let pack = water_materials_pack();
    let base = IVec3::new(900, 64, 900);
    let (mesh, assets, mut scene) = plane_scene(&pack, base);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.max_bounces = 1;
    let size = (32, 32);
    let with = linear_image(&gpu, &mut pt, &scene, size, 32);
    scene.water.plane.enabled = false;
    let without = linear_image(&gpu, &mut pt, &scene, size, 32);
    let row = |img: &[[f32; 3]], y: usize| {
        img[y * 32..(y + 1) * 32]
            .iter()
            .map(|c| Vec3::from(*c))
            .sum::<Vec3>()
            / 32.0
    };
    // The horizon is the middle of the image (the plane is 30 blocks down, so its edge is
    // 0.0° below the level view at infinity; water starts at row 16).
    for y in 0..14 {
        let (a, b) = (row(&with, y), row(&without, y));
        assert!(
            (a - b).abs().max_element() <= 0.02 * b.max_element(),
            "sky row {y}: {a} vs {b}"
        );
    }
    // Near the horizon water reflects the sky almost fully (Fresnel at grazing angles), so
    // the path view only differs a few degrees down.
    for y in 22..32 {
        let (a, b) = (row(&with, y), row(&without, y));
        eprintln!("row {y}: water {a}, no plane {b}");
        assert!(
            (a - b).abs().max_element() > 0.1 * b.max_element(),
            "row {y} below the horizon shows water: {a} vs {b}"
        );
    }
    // The albedo view shows the water's colour on every row below the horizon line.
    pt.settings.view = PtView::Albedo;
    scene.water.plane.enabled = true;
    render(&gpu, &mut pt, &scene, size);
    let with = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    scene.water.plane.enabled = false;
    render(&gpu, &mut pt, &scene, size);
    let without = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    for y in 0..32u32 {
        let (a, b) = (pixel(&with, 32, 16, y), pixel(&without, 32, 16, y));
        if y < 16 {
            assert_eq!(a, b, "albedo row {y} is sky");
        } else {
            assert!(
                (0..3).any(|c| (i32::from(a[c]) - i32::from(b[c])).abs() > 10),
                "albedo row {y} is water: {a:?} vs {b:?}"
            );
        }
    }
}

#[test]
fn the_water_plane_stays_out_of_the_loaded_area_when_asked() {
    let Some(gpu) = gpu() else { return };
    let pack = water_materials_pack();
    let base = IVec3::new(950, 64, -950);
    // A stone floor a block below the plane's surface; looking straight down at it.
    let (mesh, assets) = floor(&pack, base, &[]);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.max_bounces = 0;
    let mut scene = Scene::default();
    overhead_sun_only(&mut scene);
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 8.0, 0.5),
        true,
        10.0,
    );
    scene.water.plane.enabled = true;
    scene.water.plane.height = base.y as f32 + 1.0;
    // Outside only (the default): the floor as without a plane.
    let dry = mean_rgb_linear(&linear_image(&gpu, &mut pt, &scene, (16, 16), 16));
    scene.water.plane.enabled = false;
    let none = mean_rgb_linear(&linear_image(&gpu, &mut pt, &scene, (16, 16), 16));
    assert!(
        (dry - none).abs().max_element() < 0.01 * none.max_element(),
        "{dry} vs {none}"
    );
    // Everywhere: the floor seen through 1 + 910/1024 − 1 blocks of water, both ways.
    scene.water.plane.enabled = true;
    scene.water.plane.outside_only = false;
    let wet = mean_rgb_linear(&linear_image(&gpu, &mut pt, &scene, (16, 16), 64));
    let d = 1.0 + pool_surface() - 1.0;
    let f0 = aktis_pt::water::fresnel_dielectric(1.0, 1.0 / aktis_pt::water::WATER_IOR);
    let plains = aktis_scene::PLAINS_WATER_LINEAR;
    let want = none
        * (1.0 - f0).powi(2)
        * aktis_pt::water::transmittance(aktis_pt::water::absorption(plains), 2.0 * d);
    eprintln!("floor under the plane: {wet} (want {want})");
    for c in 0..3 {
        assert!(
            (wet[c] - want[c]).abs() <= 0.03 * want[c],
            "channel {c}: {wet} vs {want}"
        );
    }
}

// ---- Fog ----

/// A glowing (or `dark`) wall 13 × 6 blocks at z = 6, nothing else; camera at (0.5, 3.5, 0.5)
/// looking south (horizontally) at it, 5.5 blocks away, with a narrow lens.
fn fog_wall(base: IVec3, block: &str) -> (Pack, WorldMesh, MeshAssets, Scene) {
    let pack = water_materials_pack();
    let blocks: Vec<(&str, IVec3)> = (-6..=6)
        .flat_map(|x| (1..=6).map(move |y| (block, IVec3::new(x, y, 6))))
        .collect();
    let (mesh, assets) = world(&pack, base, &blocks);
    let mut scene = Scene::default();
    scene.sun.intensity = 0.0;
    scene.sky.intensity = 0.0;
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 3.5, 0.5);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 0.0;
    scene.camera.fov_y = 2.0;
    // Fog thinning out upwards, `density` at the camera's height.
    scene.fog.base_height = scene.camera.position.y;
    (pack, mesh, assets, scene)
}

#[test]
fn black_fog_absorbs_like_a_known_slab() {
    let Some(gpu) = gpu() else { return };
    let base = IVec3::new(600, 64, -600);
    let (_pack, mesh, assets, mut scene) = fog_wall(base, "glow");
    scene.fog.density = 0.1;
    scene.fog.height_falloff = 0.2;
    scene.fog.color = Vec3::ZERO;
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    let got = mean_rgb_linear(&linear_image(&gpu, &mut pt, &scene, (16, 16), 256));
    // Level rays through the fog: transmittance e^(−σ · 5.5), σ at the camera height.
    let fog = aktis_render::fog::FogModel::new(&scene.fog, mesh.origin.y);
    let y = scene.camera.position.y - mesh.origin.y as f32;
    let t = fog.transmittance(y, 0.0, 5.5);
    let want = srgb_to_linear(188.0 / 255.0) * EMISSION_RADIANCE * t;
    eprintln!("black fog: {got} (want {want}, T = {t})");
    for c in 0..3 {
        assert!((got[c] - want).abs() <= 0.02 * want, "{got} vs {want}");
    }
    // Without fog, the full emission.
    scene.fog.density = 0.0;
    let clear = mean_rgb_linear(&linear_image(&gpu, &mut pt, &scene, (16, 16), 4));
    assert!((clear.x - want / t).abs() < 1e-3 * want / t, "{clear}");
}

#[test]
fn black_fog_layers_absorb_as_their_optical_depth_says() {
    use aktis_scene::FogLayer;
    let Some(gpu) = gpu() else { return };
    let base = IVec3::new(650, 64, -600);
    let (_pack, mesh, assets, mut scene) = fog_wall(base, "glow");
    // Looking straight up at a uniform sky through two black layers (no height fog): the
    // sky dims by e^(−τ), τ from the layers' erf optical depth (M12 task 9).
    scene.sky.model = aktis_scene::SkyKind::Solid;
    scene.sky.color = Vec3::splat(0.5);
    scene.sky.intensity = 1.0;
    scene.camera.pitch = -90.0;
    scene.fog.density = 0.0;
    scene.fog.color = Vec3::ZERO;
    let eye = scene.camera.position.y;
    scene.fog.layers = vec![
        FogLayer {
            height: eye + 8.0,
            thickness: 3.0,
            density: 0.15,
        },
        FogLayer {
            height: eye + 20.0,
            thickness: 2.0,
            density: 0.1,
        },
    ];
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    let got = mean_rgb_linear(&linear_image(&gpu, &mut pt, &scene, (16, 16), 256));
    let fog = aktis_render::fog::FogModel::new(&scene.fog, mesh.origin.y);
    let t = fog.transmittance(eye - mesh.origin.y as f32, 1.0, f32::INFINITY);
    let want = 0.5 * t;
    eprintln!("black fog layers: {got} (want {want}, T = {t})");
    assert!(t > 0.2 && t < 0.6, "a test that sees the layers: T = {t}");
    for c in 0..3 {
        assert!((got[c] - want).abs() <= 0.02 * want, "{got} vs {want}");
    }
    // Without layers: the plain sky.
    scene.fog.layers.clear();
    let clear = mean_rgb_linear(&linear_image(&gpu, &mut pt, &scene, (16, 16), 4));
    assert!((clear.x - 0.5).abs() < 1e-3, "{clear}");
}

#[test]
fn sunlit_fog_scatters_by_the_phase_function_and_is_shadowed_by_the_fog() {
    let Some(gpu) = gpu() else { return };
    let base = IVec3::new(700, 64, -600);
    let (_pack, mesh, assets, mut scene) = fog_wall(base, "dark");
    scene.fog.density = 0.1;
    scene.fog.height_falloff = 0.5;
    scene.fog.color = Vec3::ONE;
    scene.fog.anisotropy = 0.6;
    // Sun in the east, 30° up, as a point: shadow rays from the fog run sideways and up,
    // past the wall; the camera looks south.
    scene.sun.intensity = 1.0;
    scene.sun.azimuth = 90.0;
    scene.sun.altitude = 30.0;
    scene.sun.angular_diameter = 0.0;
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.max_bounces = 0;
    let got = mean_rgb_linear(&linear_image(&gpu, &mut pt, &scene, (16, 16), 1024));

    // Single scattering along a level ray in front of a black wall:
    // E · p(cos θ) · T_sun · (1 − e^(−σ D)), T_sun = transmittance up to the sun.
    let fog = aktis_render::fog::FogModel::new(&scene.fog, mesh.origin.y);
    let y = scene.camera.position.y - mesh.origin.y as f32;
    let sun_dir = scene.sun.direction();
    let view = scene.camera.forward();
    let phase = aktis_render::fog::hg_phase(view.dot(sun_dir), fog.g);
    let t_sun = fog.transmittance(y, sun_dir.y, f32::INFINITY);
    let scattered = 1.0 - fog.transmittance(y, 0.0, 5.5);
    let want = SkyModel::new(&scene).sun_irradiance * phase * t_sun * scattered;
    eprintln!("sunlit fog: {got} (want {want}; phase {phase}, T_sun {t_sun})");
    for c in 0..3 {
        assert!(
            (got[c] - want[c]).abs() <= 0.03 * want[c],
            "channel {c}: {got} vs {want}"
        );
    }
}

#[test]
fn preview_fades_to_the_fog_colour() {
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(800, 64, -600);
    let blocks: Vec<(&str, IVec3)> = (-6..=6)
        .flat_map(|x| (1..=6).map(move |y| ("stone", IVec3::new(x, y, 6))))
        .collect();
    let (mesh, assets) = world(&pack, base, &blocks);
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 3.5, 0.5);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 0.0;
    scene.camera.fov_y = 2.0;
    let mut preview = PreviewRenderer::new(&gpu);
    preview
        .upload_world(&gpu, &mesh, assets.textures())
        .unwrap();
    render(&gpu, &mut preview, &scene, (8, 8));
    let clear = readback::read_rgba8(&gpu, preview.output_texture().unwrap()).unwrap();

    scene.fog.density = 0.2;
    scene.fog.height_falloff = 0.05;
    scene.fog.base_height = scene.camera.position.y;
    scene.fog.color = Vec3::new(1.0, 0.5, 0.25);
    render(&gpu, &mut preview, &scene, (8, 8));
    let foggy = readback::read_rgba8(&gpu, preview.output_texture().unwrap()).unwrap();

    let fog = aktis_render::fog::FogModel::new(&scene.fog, mesh.origin.y);
    let y = scene.camera.position.y - mesh.origin.y as f32;
    let t = fog.transmittance(y, 0.0, 5.5);
    let sky = aktis_pt::color::SKY_SRGB.map(srgb_to_linear);
    let fog_rgb = fog.albedo * Vec3::from(sky);
    let p = |px: &[u8]| {
        let c = pixel(px, 8, 4, 4);
        Vec3::new(
            srgb_to_linear(f32::from(c[0]) / 255.0),
            srgb_to_linear(f32::from(c[1]) / 255.0),
            srgb_to_linear(f32::from(c[2]) / 255.0),
        )
    };
    let want = fog_rgb.lerp(p(&clear), t);
    let got = p(&foggy);
    eprintln!("preview fog: {got} (want {want}, T = {t})");
    assert!((got - want).abs().max_element() < 0.01, "{got} vs {want}");
}

#[test]
fn preview_fades_through_fog_layers_too() {
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(850, 64, -600);
    let blocks: Vec<(&str, IVec3)> = (-6..=6)
        .flat_map(|x| (1..=6).map(move |y| ("stone", IVec3::new(x, y, 6))))
        .collect();
    let (mesh, assets) = world(&pack, base, &blocks);
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 3.5, 0.5);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 0.0;
    scene.camera.fov_y = 2.0;
    let mut preview = PreviewRenderer::new(&gpu);
    preview
        .upload_world(&gpu, &mesh, assets.textures())
        .unwrap();
    render(&gpu, &mut preview, &scene, (8, 8));
    let clear = readback::read_rgba8(&gpu, preview.output_texture().unwrap()).unwrap();

    // A layer only (no height fog), 1 block below the camera's height; a cyan fog colour,
    // far from the grey stone.
    scene.fog.color = Vec3::new(0.0, 1.0, 1.0);
    scene.fog.layers = vec![aktis_scene::FogLayer {
        height: scene.camera.position.y - 1.0,
        thickness: 2.0,
        density: 0.3,
    }];
    render(&gpu, &mut preview, &scene, (8, 8));
    let foggy = readback::read_rgba8(&gpu, preview.output_texture().unwrap()).unwrap();

    let fog = aktis_render::fog::FogModel::new(&scene.fog, mesh.origin.y);
    let y = scene.camera.position.y - mesh.origin.y as f32;
    let t = fog.transmittance(y, 0.0, 5.5);
    let sky = aktis_pt::color::SKY_SRGB.map(srgb_to_linear);
    let fog_rgb = fog.albedo * Vec3::from(sky);
    let p = |px: &[u8]| {
        let c = pixel(px, 8, 4, 4);
        Vec3::new(
            srgb_to_linear(f32::from(c[0]) / 255.0),
            srgb_to_linear(f32::from(c[1]) / 255.0),
            srgb_to_linear(f32::from(c[2]) / 255.0),
        )
    };
    let want = fog_rgb.lerp(p(&clear), t);
    let got = p(&foggy);
    eprintln!("preview fog layer: {got} (want {want}, T = {t})");
    assert!(t < 0.6, "the layer shows: T = {t}");
    assert!((got - want).abs().max_element() < 0.01, "{got} vs {want}");
}

/// An asymmetric block (a step: full-width bottom half, back quarter on top) with a gradient
/// texture, in two blockstate variants: `facing=north` and `facing=east` (y 90).
fn step_pack() -> Pack {
    let pack = Pack::new("step");
    pack.write(
        "assets/minecraft/blockstates/step.json",
        r#"{"variants": {"facing=north": {"model": "block/step"},
            "facing=east": {"model": "block/step", "y": 90}}}"#,
    );
    let faces = r##"{"down": {"texture": "#all"}, "up": {"texture": "#all"},
        "north": {"texture": "#all"}, "south": {"texture": "#all"},
        "west": {"texture": "#all"}, "east": {"texture": "#all"}}"##;
    pack.write(
        "assets/minecraft/models/block/step.json",
        &format!(
            r##"{{"textures": {{"all": "block/gradient"}}, "elements": [
                {{"from": [0,0,0], "to": [16,8,16], "faces": {faces}}},
                {{"from": [0,8,8], "to": [16,16,16], "faces": {faces}}}]}}"##
        ),
    );
    pack.png(
        "gradient",
        &image::RgbaImage::from_fn(16, 16, |x, y| {
            image::Rgba([(x * 16) as u8, (y * 16) as u8, 200, 255])
        }),
    );
    pack
}

#[test]
fn rotated_block_display_matches_the_placed_block() {
    let Some(gpu) = gpu() else { return };
    let pack = step_pack();
    let base = IVec3::new(-3_000, 70, 5_000);
    let mut stack = AssetStack::new();
    stack
        .push(AssetSource::ResourcePack(pack.path().to_path_buf()))
        .unwrap();
    let state = |facing: &str| {
        let mut s = BlockState::new("minecraft:step");
        s.properties.insert("facing".into(), facing.into());
        s
    };
    let selection = Selection::new(base - 16, base + 31);

    // By hand: the east-facing variant placed in the grid.
    let mut grid = BlockGrid::new(selection);
    let id = grid.states_mut().intern(state("east")).unwrap();
    grid.set(base, id);
    let placed_assets = MeshAssets::build(&stack, grid.states());
    let placed = mesh_world(&grid, &placed_assets);

    // A block display of the north-facing variant, turned 90° clockwise (seen from above)
    // about the block centre: the same rotation as the blockstate's y 90.
    let turn = glam::Mat4::from_translation(Vec3::splat(0.5))
        * glam::Mat4::from_rotation_y(-std::f32::consts::FRAC_PI_2)
        * glam::Mat4::from_translation(Vec3::splat(-0.5));
    let display = Entity {
        id: "minecraft:block_display".into(),
        pos: base.as_dvec3(),
        rotation: [0.0, 0.0],
        kind: EntityKind::BlockDisplay(BlockDisplay {
            state: state("north"),
            display: Display {
                transformation: turn,
                billboard: Billboard::Fixed,
            },
        }),
    };
    // Control: the north-facing variant placed unrotated must look different.
    let mut grid = BlockGrid::new(selection);
    let id = grid.states_mut().intern(state("north")).unwrap();
    grid.set(base, id);
    let north_assets = MeshAssets::build(&stack, grid.states());
    let north = mesh_world(&grid, &north_assets);

    let empty = BlockGrid::new(selection);
    let entities = [display];
    let display_assets = MeshAssets::build_with_entities(&stack, empty.states(), &entities, 128);
    let mut shown = mesh_world(&empty, &display_assets);
    let stats = mesh_entities(&entities, &display_assets, &mut shown);
    assert_eq!(stats.quads, placed.stats.quads);

    // Two views showing the step's sides, top and the gradient's orientation.
    let mut scene = Scene::default();
    for (eye, size) in [
        (Vec3::new(2.2, 1.9, -1.3), (96, 72)),
        (Vec3::new(-1.1, 1.6, 2.0), (80, 80)),
    ] {
        let eye = base.as_vec3() + eye;
        let dir = (base.as_vec3() + Vec3::splat(0.5) - eye).normalize();
        scene.camera.position = eye;
        scene.camera.yaw = (-dir.x).atan2(dir.z).to_degrees();
        scene.camera.pitch = (-dir.y).asin().to_degrees();
        let (_, a) = both(&gpu, &placed, &placed_assets, &scene, size);
        let (_, b) = both(&gpu, &shown, &display_assets, &scene, size);
        let d = differing(&a, &b, 2);
        eprintln!(
            "block display vs placed: {:.3} % of pixels differ",
            d * 100.0
        );
        assert!(d < 0.005, "{:.3} % of pixels differ", d * 100.0);
        // The block fills a good part of the view (not just sky on both): pixels unlike
        // the sky in the top-left corner.
        let sky = pixel(&a, size.0, 0, 0);
        let sky_img: Vec<u8> = std::iter::repeat_n(sky, a.len() / 4).flatten().collect();
        let block = differing(&a, &sky_img, 10);
        eprintln!("block covers {:.1} % of the view", block * 100.0);
        assert!(block > 0.05, "block covers only {:.1} %", block * 100.0);
        let (_, c) = both(&gpu, &north, &north_assets, &scene, size);
        let control = differing(&a, &c, 2);
        eprintln!(
            "unrotated block differs in {:.1} % of pixels",
            control * 100.0
        );
        assert!(control > 0.02);
    }
}

/// Output resolution (M7 task 8): the engines render at whatever size a frame asks for, so
/// the viewport can render 1920×1080 while it is smaller, then go back to its own size and
/// again to 1920×1080 with the same image.
#[test]
fn engines_render_at_the_output_size_between_viewport_frames() {
    let Some(gpu) = gpu() else { return };
    let pack = red_pack();
    let base = IVec3::new(10_000, 64, -20_000);
    let (mesh, assets) = world(&pack, base, &[("stone", IVec3::ZERO)]);
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 0.5, -2.5);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 0.0;

    let mut preview = PreviewRenderer::new(&gpu);
    preview
        .upload_world(&gpu, &mesh, assets.textures())
        .unwrap();
    let mut pt = PathTracer::new(&gpu);
    pt.settings.view = PtView::Albedo;
    let grid = QuadGrid::build(&mesh);
    pt.upload_world(&gpu, &grid, mesh.origin, assets.textures())
        .unwrap();

    let output = (1920, 1080);
    let viewport = (320, 180);
    let frame = |engine: &mut dyn RenderEngine, size: (u32, u32)| -> Vec<u8> {
        engine.reset();
        render(&gpu, engine, &scene, size);
        let out = engine.output().unwrap();
        assert_eq!(out.size, size, "{} at {size:?}", engine.name());
        readback::read_rgba8(&gpu, &out.texture).unwrap()
    };
    for engine in [
        &mut preview as &mut dyn RenderEngine,
        &mut pt as &mut dyn RenderEngine,
    ] {
        let first = frame(engine, output);
        assert_eq!(first.len(), 1920 * 1080 * 4);
        let small = frame(engine, viewport);
        assert_eq!(small.len(), 320 * 180 * 4);
        let again = frame(engine, output);
        assert_eq!(
            first,
            again,
            "{}: same image at the output size",
            engine.name()
        );
        // The cube's north face fills the centre at both sizes (same framing).
        let red = |rgba: &[u8], w: u32, h: u32| pixel(rgba, w, w / 2, h / 2)[0] > 150;
        assert!(red(&first, 1920, 1080) && red(&small, 320, 180));
        // 16:9 at both sizes: the face spans the same share of the height.
        let rows = |rgba: &[u8], w: u32, h: u32| {
            (0..h)
                .filter(|&y| {
                    let p = pixel(rgba, w, w / 2, y);
                    p[0] > 150 && p[1] < 60
                })
                .count() as f64
                / f64::from(h)
        };
        let (a, b) = (rows(&first, 1920, 1080), rows(&small, 320, 180));
        assert!((a - b).abs() < 0.02, "{}: {a} vs {b}", engine.name());
    }
}

// ---- Far terrain (M8 task 7) ----

/// A far ring around the 3 × 3 chunks of `world`'s grid at `base` (a multiple of 16):
/// detail radius 1, far radius 6. Columns rise and fall with x and z between y 60 and 76
/// (relative to `base`), those below 66 under water at 66; chunk (2, 0) east of the
/// centre is missing.
fn far_ring(
    base: IVec3,
    palette_len: usize,
) -> (aktis_world::lod::FarTerrain, aktis_render::lod::LodPalette) {
    use aktis_world::lod::{Column, FarArea, FarTerrain, side};
    const LAND: u16 = 1;
    let water = palette_len as u16; // a state id past the grid's: the palette's water
    let center = (base.x.div_euclid(16), base.z.div_euclid(16));
    let area = FarArea {
        center,
        detail_radius: 1,
        far_radius: 6,
    };
    let mut chunks = Vec::new();
    for cz in center.1 - 6..=center.1 + 6 {
        for cx in center.0 - 6..=center.0 + 6 {
            let Some(level) = area.level(cx, cz) else {
                continue;
            };
            if (cx - center.0, cz - center.1) == (2, 0) {
                continue;
            }
            let n = side(level);
            let s = 16 / n as i32;
            let cols = (0..n * n)
                .map(|k| {
                    let x = cx * 16 + (k % n) as i32 * s;
                    let z = cz * 16 + (k / n) as i32 * s;
                    let h = base.y - 4 + ((x * 7 + z * 13).rem_euclid(17)) as i32;
                    if h < base.y + 2 {
                        Column {
                            top: (base.y + 2) as i16,
                            state: water,
                            floor: h as i16,
                            floor_state: LAND,
                            biome: aktis_world::PLAINS,
                        }
                    } else {
                        Column {
                            top: h as i16,
                            state: LAND,
                            floor: h as i16,
                            floor_state: aktis_world::AIR,
                            biome: aktis_world::PLAINS,
                        }
                    }
                })
                .collect();
            chunks.push((cx, cz, level, cols));
        }
    }
    let mut colors = vec![aktis_render::lod::LodPalette::GREY; palette_len + 1];
    colors[usize::from(LAND)] = [0.2, 0.5, 0.1];
    colors[usize::from(water)] = [0.05, 0.15, 0.6];
    let mut wet = vec![false; palette_len + 1];
    wet[usize::from(water)] = true;
    (
        FarTerrain::from_chunks(area, chunks),
        aktis_render::lod::LodPalette::from_colors(colors, wet),
    )
}

#[test]
fn far_terrain_albedo_matches_the_preview() {
    let Some(gpu) = gpu() else { return };
    let pack = red_pack();
    let base = IVec3::new(1600, 64, -3200);
    let blocks: Vec<(&str, IVec3)> = (-8..8)
        .flat_map(|x| (-8..8).map(move |z| ("stone", IVec3::new(x, -1, z))))
        .collect();
    let (mesh, assets) = world(&pack, base, &blocks);
    let (far, palette) = far_ring(base, 2);
    let far_mesh = aktis_render::lod::mesh_far(&far, &palette);
    let field =
        aktis_pt::far::FarField::build(&far, &palette, mesh.origin, aktis_render::mesh::WATER);

    let mut preview = PreviewRenderer::new(&gpu);
    preview
        .upload_world(&gpu, &mesh, assets.textures())
        .unwrap();
    preview.upload_far(&gpu, &far_mesh, mesh.origin);
    let mut pt = PathTracer::new(&gpu);
    pt.settings.view = PtView::Albedo;
    pt.upload_world(
        &gpu,
        &QuadGrid::build(&mesh),
        mesh.origin,
        assets.textures(),
    )
    .unwrap();
    pt.upload_far(&gpu, &field).unwrap();
    assert_eq!(pt.stats().far_bytes, field.bytes());

    // From above the detail area, looking out over the ring in two directions.
    let mut scene = Scene::default();
    for (yaw, pitch) in [(30.0, 25.0), (200.0, 12.0)] {
        scene.camera.position = base.as_vec3() + Vec3::new(0.5, 30.0, 0.5);
        scene.camera.yaw = yaw;
        scene.camera.pitch = pitch;
        scene.camera.fov_y = 70.0;
        let size = (128, 96);
        render(&gpu, &mut preview, &scene, size);
        let a = readback::read_rgba8(&gpu, preview.output_texture().unwrap()).unwrap();
        render(&gpu, &mut pt, &scene, size);
        let b = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
        if let Ok(dir) = std::env::var("AKTIS_TEST_PNG_DIR") {
            for (name, px) in [("preview", &a), ("albedo", &b)] {
                let path = Path::new(&dir).join(format!("pt_far_{name}_{yaw}.png"));
                image::RgbaImage::from_raw(size.0, size.1, px.clone())
                    .unwrap()
                    .save(&path)
                    .unwrap();
            }
        }
        let sky = [135u8, 184, 255];
        let terrain = b
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| !near3(**p, sky, 3))
            .count() as f64
            / (b.len() / 4) as f64;
        let d = differing(&a, &b, 3);
        eprintln!(
            "yaw {yaw}: {:.2} % differ, {:.0} % terrain",
            d * 100.0,
            terrain * 100.0
        );
        assert!(terrain > 0.3, "the far ring fills much of the view");
        // Edges round differently (raster coverage vs one ray per pixel centre); the
        // translucent water blends the same way in both.
        assert!(d < 0.03, "{:.2} % of pixels differ", d * 100.0);
    }
}

/// A far ring around the 3 × 3 chunks at `base` (detail radius 1, far radius 5), a plateau
/// 20 blocks up whose chunks with even `cx + cz` are open from 15 blocks up down to the
/// ground at `base` (M22 task 4): roofs over a floor, seen from inside the detail area.
/// With `gaps` false the same plateau is solid.
fn far_overhangs(
    base: IVec3,
    palette_len: usize,
    gaps: bool,
) -> (aktis_world::lod::FarTerrain, aktis_render::lod::LodPalette) {
    use aktis_world::lod::{Column, FarArea, FarTerrain, Gap, side};
    let (land, roof, ground) = (
        palette_len as u16,
        palette_len as u16 + 1,
        palette_len as u16 + 2,
    );
    let center = (base.x.div_euclid(16), base.z.div_euclid(16));
    let area = FarArea {
        center,
        detail_radius: 1,
        far_radius: 5,
    };
    let mut chunks = Vec::new();
    for cz in center.1 - 5..=center.1 + 5 {
        for cx in center.0 - 5..=center.0 + 5 {
            let Some(level) = area.level(cx, cz) else {
                continue;
            };
            let n = side(level) * side(level);
            let col = Column {
                top: (base.y + 20) as i16,
                state: land,
                floor: (base.y + 20) as i16,
                floor_state: aktis_world::AIR,
                biome: aktis_world::PLAINS,
            };
            let open = gaps && (cx + cz).rem_euclid(2) == 0;
            let gaps: Vec<Gap> = if open {
                (0..n as u16)
                    .map(|column| Gap {
                        column,
                        hi: (base.y + 15) as i16,
                        lo: (base.y + 1) as i16,
                        roof,
                        ground,
                    })
                    .collect()
            } else {
                Vec::new()
            };
            chunks.push((cx, cz, level, vec![col; n], gaps));
        }
    }
    let mut colors = vec![aktis_render::lod::LodPalette::GREY; palette_len + 3];
    colors[usize::from(land)] = [0.2, 0.5, 0.1];
    colors[usize::from(roof)] = [0.6, 0.1, 0.1];
    colors[usize::from(ground)] = [0.7, 0.6, 0.1];
    (
        FarTerrain::from_chunks_with_gaps(area, chunks),
        aktis_render::lod::LodPalette::from_colors(colors, vec![false; palette_len + 3]),
    )
}

#[test]
fn far_overhangs_match_the_preview() {
    let Some(gpu) = gpu() else { return };
    let pack = red_pack();
    let base = IVec3::new(-800, 64, 1600);
    let blocks: Vec<(&str, IVec3)> = (-8..8)
        .flat_map(|x| (-8..8).map(move |z| ("stone", IVec3::new(x, -1, z))))
        .collect();
    let (mesh, assets) = world(&pack, base, &blocks);
    let states = 8; // past the grid's few states
    let (far, palette) = far_overhangs(base, states, true);
    let (solid, _) = far_overhangs(base, states, false);
    assert!(far.gap_count() > 0);
    let far_mesh = aktis_render::lod::mesh_far(&far, &palette);
    let field =
        aktis_pt::far::FarField::build(&far, &palette, mesh.origin, aktis_render::mesh::WATER);
    let solid_field =
        aktis_pt::far::FarField::build(&solid, &palette, mesh.origin, aktis_render::mesh::WATER);

    let mut preview = PreviewRenderer::new(&gpu);
    preview
        .upload_world(&gpu, &mesh, assets.textures())
        .unwrap();
    preview.upload_far(&gpu, &far_mesh, mesh.origin);
    let mut pt = PathTracer::new(&gpu);
    pt.settings.view = PtView::Albedo;
    pt.upload_world(
        &gpu,
        &QuadGrid::build(&mesh),
        mesh.origin,
        assets.textures(),
    )
    .unwrap();

    // From inside the detail area at 8 blocks, under the roofs' height: looking out level,
    // up at the undersides and down at the floors.
    let mut scene = Scene::default();
    for (yaw, pitch) in [(0.0, 0.0), (90.0, 20.0), (225.0, -15.0)] {
        scene.camera.position = base.as_vec3() + Vec3::new(0.5, 8.0, 0.5);
        scene.camera.yaw = yaw;
        scene.camera.pitch = pitch;
        scene.camera.fov_y = 70.0;
        let size = (128, 96);
        render(&gpu, &mut preview, &scene, size);
        let a = readback::read_rgba8(&gpu, preview.output_texture().unwrap()).unwrap();
        pt.upload_far(&gpu, &field).unwrap();
        render(&gpu, &mut pt, &scene, size);
        let b = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
        pt.upload_far(&gpu, &solid_field).unwrap();
        render(&gpu, &mut pt, &scene, size);
        let c = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
        if let Ok(dir) = std::env::var("AKTIS_TEST_PNG_DIR") {
            for (name, px) in [("preview", &a), ("albedo", &b), ("solid", &c)] {
                let path = Path::new(&dir).join(format!("pt_overhang_{name}_{yaw}.png"));
                image::RgbaImage::from_raw(size.0, size.1, px.clone())
                    .unwrap()
                    .save(&path)
                    .unwrap();
            }
        }
        let d = differing(&a, &b, 3);
        let shown = differing(&b, &c, 3);
        eprintln!(
            "yaw {yaw}: {:.2} % differ from the preview, {:.0} % from the solid plateau",
            d * 100.0,
            shown * 100.0
        );
        assert!(shown > 0.05, "the overhangs show");
        assert!(d < 0.03, "{:.2} % of pixels differ", d * 100.0);
    }
}

#[test]
fn far_terrain_shades_the_detail_area() {
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(-1600, 64, 800);
    let (mesh, assets) = floor(&pack, base, &[]);
    // A wall of far columns 60 blocks high all round; the sun low in the east (8°).
    let area = aktis_world::lod::FarArea {
        center: (base.x.div_euclid(16), base.z.div_euclid(16)),
        detail_radius: 1,
        far_radius: 3,
    };
    let wall = aktis_world::lod::Column {
        top: (base.y + 60) as i16,
        state: 1,
        floor: (base.y + 60) as i16,
        floor_state: aktis_world::AIR,
        biome: aktis_world::PLAINS,
    };
    let mut chunks = Vec::new();
    for cz in area.center.1 - 3..=area.center.1 + 3 {
        for cx in area.center.0 - 3..=area.center.0 + 3 {
            if let Some(level) = area.level(cx, cz) {
                let n = aktis_world::lod::side(level);
                chunks.push((cx, cz, level, vec![wall; n * n]));
            }
        }
    }
    let far = aktis_world::lod::FarTerrain::from_chunks(area, chunks);
    let palette = aktis_render::lod::LodPalette::from_colors(vec![[0.5; 3]; 2], vec![false; 2]);
    let field =
        aktis_pt::far::FarField::build(&far, &palette, mesh.origin, aktis_render::mesh::WATER);

    let mut scene = Scene::default();
    scene.sun.azimuth = 90.0;
    scene.sun.altitude = 8.0;
    scene.sun.intensity = 1.0;
    scene.sky.intensity = 0.2;
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 12.0, 0.5),
        true,
        40.0,
    );
    let size = (64, 64);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    passes(&gpu, &mut pt, &scene, size, 32);
    let open = mean_rgb(&readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap());
    pt.upload_far(&gpu, &field).unwrap();
    passes(&gpu, &mut pt, &scene, size, 32);
    let walled = mean_rgb(&readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap());
    eprintln!("floor without far terrain {open:?}, inside the far wall {walled:?}");
    // The wall blocks the sun and most of the sky.
    assert!(
        u32::from(walled[0]) * 2 < u32::from(open[0]),
        "the floor should be much darker inside the wall: {walled:?} vs {open:?}"
    );
    pt.clear_far();
    assert_eq!(pt.stats().far_bytes, 0);
}

/// Mean over rows `rows` of the largest jump in brightness between neighbouring pixels in
/// columns `cols`: a sharp silhouette against the sky jumps in one pixel, a blurred one
/// spreads the jump over several.
fn edge_jump(
    rgba: &[u8],
    width: u32,
    rows: std::ops::Range<u32>,
    cols: std::ops::Range<u32>,
) -> f32 {
    let luma = |x: u32, y: u32| {
        let p = pixel(rgba, width, x, y);
        f32::from(p[0]) + f32::from(p[1]) + f32::from(p[2])
    };
    let n = rows.len() as f32;
    rows.map(|y| {
        cols.clone()
            .skip(1)
            .map(|x| (luma(x, y) - luma(x - 1, y)).abs())
            .fold(0.0, f32::max)
    })
    .sum::<f32>()
        / n
}

#[test]
fn depth_of_field_keeps_the_focus_plane_sharp_and_blurs_behind() {
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(2_000, 64, -1_500);
    // Two pillars against the sky, the camera facing south (+z) at x 0.5: a near one 7.5
    // blocks ahead on the image's left (east), a far one 23.5 blocks ahead on the right.
    let mut blocks = Vec::new();
    for y in 0..4 {
        blocks.push(("stone", IVec3::new(3, y, 8)));
        blocks.push(("stone", IVec3::new(-8, y, 24)));
    }
    let (mesh, assets) = world(&pack, base, &blocks);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 2.0, 0.5);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 0.0;
    scene.camera.fov_y = 40.0;
    scene.sun.intensity = 0.0;
    let size = (128, 64);
    let image = |pt: &mut PathTracer, scene: &Scene, spp: u32| {
        pt.reset();
        passes(&gpu, pt, scene, size, spp);
        readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap()
    };

    let pinhole = image(&mut pt, &scene, 1);
    // Aperture 0 is today's pinhole image, whatever the focus distance.
    scene.camera.focus_distance = 3.0;
    assert_eq!(
        image(&mut pt, &scene, 1),
        pinhole,
        "aperture 0 is the pinhole"
    );

    let rows = 26..38;
    let (near, far) = (0..64, 64..128);
    let sharp = image(&mut pt, &scene, 128);
    scene.camera.aperture = 0.5;
    scene.camera.focus_distance = 7.5;
    let dof = image(&mut pt, &scene, 128);
    let (near_sharp, near_dof) = (
        edge_jump(&sharp, size.0, rows.clone(), near.clone()),
        edge_jump(&dof, size.0, rows.clone(), near),
    );
    let (far_sharp, far_dof) = (
        edge_jump(&sharp, size.0, rows.clone(), far.clone()),
        edge_jump(&dof, size.0, rows, far),
    );
    eprintln!("edge jumps: near {near_sharp} → {near_dof}, far {far_sharp} → {far_dof}");
    // The far pillar's blur circle is about 8 px wide; the near one is in focus.
    assert!(near_dof > 0.8 * near_sharp, "the focus plane stays sharp");
    assert!(far_dof < 0.5 * far_sharp, "behind the focus plane blurs");
}

/// Pixels above half the image's (3×3 box-blurred) maximum.
fn bright_mask(values: &[f32], size: u32) -> Vec<bool> {
    let n = size as i32;
    let at = |x: i32, y: i32| values[(y.clamp(0, n - 1) * n + x.clamp(0, n - 1)) as usize];
    let blurred: Vec<f32> = (0..n * n)
        .map(|i| {
            let (x, y) = (i % n, i / n);
            let mut s = 0.0;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    s += at(x + dx, y + dy);
                }
            }
            s / 9.0
        })
        .collect();
    let max = blurred.iter().copied().fold(0.0, f32::max);
    blurred.iter().map(|&v| v > 0.5 * max).collect()
}

/// Intersection over union of two masks.
fn iou(a: &[bool], b: &[bool]) -> f32 {
    let both = a.iter().zip(b).filter(|(x, y)| **x && **y).count();
    let either = a.iter().zip(b).filter(|(x, y)| **x || **y).count();
    both as f32 / either.max(1) as f32
}

#[test]
fn bokeh_takes_the_aperture_shape() {
    use aktis_pt::lens::LensMask;
    use aktis_render::camera::concentric_disk;
    use aktis_scene::ApertureShape;
    use glam::Vec2;

    let Some(gpu) = gpu() else { return };
    let pack = materials_pack();
    let base = IVec3::new(-3_000, 64, 700);
    // One glowing block 30 blocks south of the camera, in a black sky.
    let (mesh, assets) = world(&pack, base, &[("glow", IVec3::new(0, 0, 30))]);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    let mut scene = Scene::default();
    scene.sun.intensity = 0.0;
    scene.sky.intensity = 0.0;
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 0.5, 0.5);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 0.0;
    scene.camera.fov_y = 40.0;
    scene.camera.aperture = 0.6;
    scene.camera.focus_distance = 4.0;
    let n = 128u32;

    // Expected: a pixel sees the block's front face (29.5 blocks ahead) through lens point
    // u when it lies u × K pixels from the block's image (K = aperture × (1 − F/D) / pixel
    // size at F), so the bokeh is the lens shape, upright, convolved with the block's image.
    let pixel_at = |t: f32| 2.0 * (20f32).to_radians().tan() * t / n as f32;
    let (focus, depth) = (4.0, 29.5);
    let k = 0.6 * (1.0 - focus / depth) / pixel_at(focus);
    let half = 0.5 / pixel_at(depth);
    let expected = |lens: &dyn Fn(Vec2) -> Vec2| -> Vec<bool> {
        let points: Vec<Vec2> = (0..64 * 64)
            .map(|i| {
                lens(Vec2::new(
                    ((i % 64) as f32 + 0.5) / 64.0,
                    ((i / 64) as f32 + 0.5) / 64.0,
                ))
            })
            .collect();
        let centre = n as f32 / 2.0;
        let cover: Vec<f32> = (0..n * n)
            .map(|i| {
                let p = Vec2::new((i % n) as f32 + 0.5, (i / n) as f32 + 0.5);
                points
                    .iter()
                    .filter(|u| {
                        let at = Vec2::new(centre + u.x * k, centre - u.y * k);
                        (p - at).abs().max_element() <= half
                    })
                    .count() as f32
            })
            .collect();
        bright_mask(&cover, n)
    };
    let star_mask = LensMask::shape(ApertureShape::Star).unwrap();
    let want_star = expected(&|u| star_mask.sample(u));
    let want_circle = expected(&|u| concentric_disk(u));

    let shot = |pt: &mut PathTracer, scene: &mut Scene, shape: ApertureShape| {
        scene.camera.aperture_shape = shape;
        let img = linear_image(&gpu, pt, scene, (n, n), 1024);
        let luma: Vec<f32> = img.iter().map(|c| c[0] + c[1] + c[2]).collect();
        bright_mask(&luma, n)
    };
    let star = shot(&mut pt, &mut scene, ApertureShape::Star);
    let circle = shot(&mut pt, &mut scene, ApertureShape::Circle);
    let (star_ok, star_vs_circle) = (iou(&star, &want_star), iou(&star, &want_circle));
    let (circle_ok, circle_vs_star) = (iou(&circle, &want_circle), iou(&circle, &want_star));
    eprintln!(
        "IoU star {star_ok:.2} (vs circle {star_vs_circle:.2}), \
         circle {circle_ok:.2} (vs star {circle_vs_star:.2})"
    );
    assert!(
        star_ok > 0.8 && circle_ok > 0.8,
        "each bokeh matches its shape"
    );
    assert!(
        star_vs_circle < star_ok - 0.15,
        "the star's bokeh isn't round"
    );
    assert!(
        circle_vs_star < circle_ok - 0.15,
        "the circle's bokeh isn't a star"
    );

    // A user mask that is open only in its left half gives a half bokeh on the left.
    let mut luma = vec![0u8; 256 * 256];
    for y in 0..256 {
        for x in 0..128 {
            luma[y * 256 + x] = 255;
        }
    }
    let half_mask = LensMask::from_luma(&luma).unwrap();
    let want_half = expected(&|u| half_mask.sample(u));
    pt.set_aperture_mask(Some(half_mask));
    let half_shot = shot(&mut pt, &mut scene, ApertureShape::Mask);
    let half_ok = iou(&half_shot, &want_half);
    eprintln!("IoU half mask {half_ok:.2}");
    assert!(half_ok > 0.8, "the user's mask shapes the bokeh");
    // Without a mask, the Mask shape falls back to a circle.
    pt.set_aperture_mask(None);
    assert!(
        iou(
            &shot(&mut pt, &mut scene, ApertureShape::Mask),
            &want_circle
        ) > 0.8
    );
}

/// M12 task 6: the seen multipliers change only what the camera sees directly: a lit floor
/// stays byte for byte the same, the sky above it brightens, and a hidden disc still lights.
#[test]
fn seen_brightness_leaves_lit_surfaces_unchanged() {
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(300, 64, -40);
    let (mesh, assets) = floor(&pack, base, &[]);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    let size = (48, 48);
    let mut scene = Scene::default();
    // Level camera just above the floor: sky in the top half, floor in the bottom rows.
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 3.0, 0.5);
    scene.camera.pitch = 0.0;
    scene.camera.fov_y = 70.0;
    scene.sun.azimuth = 180.0; // south, in front of the camera (yaw 0 looks south)
    scene.sun.altitude = 20.0;
    scene.sun.angular_diameter = 5.0;
    let mut render_with = |scene: &Scene| {
        pt.reset();
        passes(&gpu, &mut pt, scene, size, 16);
        readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap()
    };
    let plain = render_with(&scene);
    scene.sky.seen_intensity = 3.0;
    scene.sun.seen_intensity = 5.0;
    let seen = render_with(&scene);
    scene.sun.draw_disc = false;
    let hidden = render_with(&scene);
    let row = |img: &[u8], y: u32| {
        img[(y * size.0 * 4) as usize..((y + 1) * size.0 * 4) as usize].to_vec()
    };
    for y in 40..48 {
        assert_eq!(row(&plain, y), row(&seen, y), "floor row {y} changed");
        assert_eq!(
            row(&plain, y),
            row(&hidden, y),
            "floor row {y}: a hidden disc still lights"
        );
    }
    let top = |img: &[u8]| mean_rgb(&img[..(size.0 * 4 * 8) as usize]);
    let (a, b) = (top(&plain), top(&seen));
    assert!(b[2] > a[2] + 20, "sky looks brighter: {a:?} → {b:?}");
    // The disc (20° up, straight ahead, 5° wide): bright with it, gone without.
    let rig = aktis_render::camera::CameraRig::new(&scene.camera, mesh.origin, size);
    let sun = scene.sun.direction();
    let at = rig
        .project(rig.eye + sun * 1000.0)
        .expect("the sun is in view");
    let (x, y) = (at.x as u32, at.y as u32);
    let p = |img: &[u8]| pixel(img, size.0, x, y);
    assert!(
        p(&seen)[0] > p(&hidden)[0],
        "disc {:?} vs hidden {:?}",
        p(&seen),
        p(&hidden)
    );
}

#[test]
fn transparent_background_gives_alpha_0_over_the_sky_and_keeps_it_when_denoised() {
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(-300, 64, 500);
    let (mesh, assets) = floor(&pack, base, &[]);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    let size = (48, 48);
    let mut scene = Scene::default();
    // Level camera above the floor: sky in the top rows, floor in the bottom rows.
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 3.0, 0.5);
    scene.camera.pitch = 0.0;
    scene.camera.fov_y = 70.0;
    let render_with = |pt: &mut PathTracer, scene: &Scene| {
        pt.reset();
        passes(&gpu, pt, scene, size, 16);
        readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap()
    };
    let opaque = render_with(&mut pt, &scene);
    assert!(opaque.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    scene.sky.transparent = true;
    let clear = render_with(&mut pt, &scene);
    let alpha = |img: &[u8], rows: std::ops::Range<u32>| -> Vec<u8> {
        rows.flat_map(|y| (0..size.0).map(move |x| (x, y)))
            .map(|(x, y)| pixel(img, size.0, x, y)[3])
            .collect()
    };
    assert!(alpha(&clear, 0..8).iter().all(|&a| a == 0), "sky");
    assert!(alpha(&clear, 40..48).iter().all(|&a| a == 255), "floor");
    // Lit surfaces keep their colour: the sky still lights them.
    let row =
        |img: &[u8], y: u32| img[(y * size.0 * 4) as usize..][..(size.0 * 4) as usize].to_vec();
    for y in 40..48 {
        assert_eq!(row(&opaque, y), row(&clear, y), "floor row {y}");
    }
    // The PNG keeps the alpha.
    let out = pt.output().unwrap();
    let path = std::env::temp_dir().join(format!("aktis-pt-alpha-{}.png", std::process::id()));
    aktis_render::export::save_png(&gpu, &out.texture, &path).unwrap();
    let saved = image::open(&path).unwrap().to_rgba8();
    let _ = std::fs::remove_file(&path);
    assert_eq!(saved.into_raw(), clear);
    // A denoised image (the input colour itself) keeps the raw alpha.
    let input = pt.denoise_input(&gpu).unwrap().unwrap();
    let image = aktis_pt::denoise::DenoisedImage {
        size,
        color: input.color.clone(),
        stamp: input.stamp,
        elapsed: std::time::Duration::ZERO,
    };
    assert!(pt.show_denoised(&gpu, &image, Look::of(&scene)).unwrap());
    let denoised = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    for (a, b) in clear
        .as_chunks::<4>()
        .0
        .iter()
        .zip(denoised.as_chunks::<4>().0)
    {
        assert_eq!(a[3], b[3], "alpha kept");
        assert!((0..3).all(|c| (i32::from(a[c]) - i32::from(b[c])).abs() <= 1));
    }
    // Fog: the sky shows through partly (alpha = 1 − transmittance), never fully.
    scene.fog.density = 0.02;
    scene.fog.base_height = base.y as f32 + 3.0;
    scene.fog.height_falloff = 0.01;
    pt.reset();
    passes(&gpu, &mut pt, &scene, size, 64);
    let foggy = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    let horizon = alpha(&foggy, 22..26);
    let mean = horizon.iter().map(|&a| f32::from(a)).sum::<f32>() / horizon.len() as f32;
    assert!(
        mean > 100.0,
        "fog towards the horizon is nearly opaque: {mean}"
    );
    let top = alpha(&foggy, 0..2);
    let top_mean = top.iter().map(|&a| f32::from(a)).sum::<f32>() / top.len() as f32;
    assert!(
        top_mean > 0.0 && top_mean < mean,
        "less fog upwards: {top_mean} vs {mean}"
    );
}

/// A map-frame equirectangular sky map: `dim` everywhere but a bright cap round `dir`.
fn spot_sky(size: (u32, u32), dir: Vec3, cos: f32, bright: f32, dim: f32) -> aktis_pt::sky::EnvMap {
    let texels = (0..size.1)
        .flat_map(|y| (0..size.0).map(move |x| (x, y)))
        .map(|(x, y)| {
            let d = aktis_pt::sky::equirect_dir(
                (x as f32 + 0.5) / size.0 as f32,
                (y as f32 + 0.5) / size.1 as f32,
            );
            Vec3::splat(if d.dot(dir) > cos { bright } else { dim })
        })
        .collect();
    aktis_pt::sky::EnvMap::new(size, texels)
}

#[test]
fn hdri_spot_lights_from_its_direction_with_less_noise_when_importance_sampled() {
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(700, 64, -700);
    let pillar = [1, 2, 3].map(|y| IVec3::new(0, y, 0));
    let (mesh, assets) = floor(&pack, base, &pillar);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.target_spp = 4096;
    let size = (48, 48);
    let mut scene = Scene::default();
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 14.0, 0.5),
        true,
        50.0,
    );
    scene.sun.intensity = 0.0;
    scene.sky.model = aktis_scene::SkyKind::Hdri;
    // The spot sits 45° up in the map's centre direction; yaw 90 turns it east.
    scene.sky.map.yaw = 90.0;
    let up45 = Vec3::new(0.0, 1.0, -1.0).normalize();
    pt.set_sky_image(Some(std::sync::Arc::new(spot_sky(
        (256, 128),
        up45,
        0.995,
        150.0,
        0.02,
    ))));
    let mean = |pt: &mut PathTracer, n: u32| {
        pt.reset();
        passes(&gpu, pt, &scene, size, n);
        pt.denoise_input(&gpu).unwrap().unwrap().color
    };
    let reference = mean(&mut pt, 2048);
    // The pillar's shadow falls west, away from the spot; east of it the floor is lit.
    let rig = aktis_render::camera::CameraRig::new(&scene.camera, mesh.origin, size);
    let at = |dx: f32| {
        let p = (base - mesh.origin).as_vec3() + Vec3::new(0.5 + dx, 1.0, 0.5);
        let px = rig.project(p).unwrap();
        reference[(px.y as u32 * size.0 + px.x as u32) as usize][1]
    };
    let (west, east) = (at(-2.0), at(2.0));
    assert!(east > 5.0 * west, "lit east {east} vs shadowed west {west}");
    // Equal samples: importance sampling is much closer to the reference than finding the
    // spot by bounces alone.
    let rms = |img: &[[f32; 3]]| {
        let sum: f64 = img
            .iter()
            .zip(&reference)
            .map(|(a, b)| f64::from((a[1] - b[1]).powi(2)))
            .sum();
        (sum / img.len() as f64).sqrt()
    };
    let sampled = rms(&mean(&mut pt, 16));
    pt.set_env_sampling(false);
    let bounced = rms(&mean(&mut pt, 16));
    eprintln!("rms at 16 spp: importance-sampled {sampled:.4}, BRDF only {bounced:.4}");
    assert!(sampled * 3.0 < bounced, "{sampled} vs {bounced}");
    // Without importance sampling it converges to the same image (MIS keeps it unbiased).
    let slow = mean(&mut pt, 4096);
    let total = |img: &[[f32; 3]]| img.iter().map(|c| f64::from(c[1])).sum::<f64>();
    let (a, b) = (total(&reference), total(&slow));
    assert!((a - b).abs() < 0.03 * a, "same mean: {a} vs {b}");
}

// ---- Materials & lighting (M14) ----

/// The material map for `blocks` as `world` interns them (air first, then each name in order
/// of first use), with `overrides`.
fn material_map(
    blocks: &[(&str, IVec3)],
    overrides: &[aktis_scene::MaterialOverride],
) -> aktis_pt::materials::MaterialMap {
    let mut names = vec!["minecraft:air".to_owned()];
    for (name, _) in blocks {
        let full = format!("minecraft:{name}");
        if !names.contains(&full) {
            names.push(full);
        }
    }
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    aktis_pt::materials::MaterialMap::resolve_names(
        overrides,
        &refs,
        &aktis_assets::BlockTags::default(),
    )
}

fn override_of(target: &str) -> aktis_scene::MaterialOverride {
    aktis_scene::MaterialOverride::new(aktis_scene::MaterialTarget::parse(target).unwrap())
}

/// `grey_pack` plus `rock` (grey cube), `glow`, `clear` (a fully clear cutout cube) and
/// `leaf` (opaque grey cube).
fn m14_pack() -> Pack {
    let pack = materials_pack();
    for name in ["rock", "leaf"] {
        pack.block(
            name,
            r#"{"all": "block/grey"}"#,
            &format!(r#"[{{"from": [0,0,0], "to": [16,16,16], "faces": {CUBE_FACES}}}]"#),
        );
    }
    pack.block(
        "clear",
        r#"{"all": "block/clear"}"#,
        &format!(r#"[{{"from": [0,0,0], "to": [16,16,16], "faces": {CUBE_FACES}}}]"#),
    );
    pack.png(
        "clear",
        &image::RgbaImage::from_pixel(16, 16, image::Rgba([255, 255, 255, 0])),
    );
    pack
}

fn floor_blocks(r: i32) -> Vec<(&'static str, IVec3)> {
    (-r..r)
        .flat_map(|x| (-r..r).map(move |z| ("stone", IVec3::new(x, 0, z))))
        .collect()
}

#[test]
fn an_emission_override_makes_stone_glow_and_light_the_floor() {
    let Some(gpu) = gpu() else { return };
    let pack = m14_pack();
    let base = IVec3::new(700, 64, -700);
    let mut blocks = floor_blocks(8);
    blocks.push(("rock", IVec3::new(0, 1, 0)));
    let (mesh, assets) = world(&pack, base, &blocks);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    assert_eq!(pt.light_count(), 0, "no glow without the override");
    let glow = aktis_scene::MaterialOverride {
        emission: Some(1.0),
        ..override_of("rock")
    };
    pt.set_materials(material_map(&blocks, &[glow]));
    let mut scene = Scene::default();
    scene.sun.intensity = 0.0;
    scene.sky.intensity = 0.0;
    // The rock's top face: albedo × level-15 emission.
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 6.0, 0.5),
        true,
        8.0,
    );
    passes(&gpu, &mut pt, &scene, (16, 16), 4);
    assert_eq!(pt.light_count(), 5, "the rock's five faces are lights");
    let albedo = srgb_to_linear(188.0 / 255.0);
    let want = display(Vec3::splat(albedo * EMISSION_RADIANCE), 0.0);
    let p = mean_rgb(&readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap());
    assert!(near3(p, want, 2), "glowing rock {p:?}, want {want:?}");
    // The floor beside it is lit; without the override it is black.
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(1.5, 4.0, 0.5),
        true,
        8.0,
    );
    pt.reset();
    passes(&gpu, &mut pt, &scene, (16, 16), 64);
    let lit = mean_rgb(&readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap());
    pt.set_materials(material_map(&blocks, &[]));
    passes(&gpu, &mut pt, &scene, (16, 16), 4);
    let dark = mean_rgb(&readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap());
    eprintln!("floor beside the rock: {lit:?} glowing, {dark:?} plain");
    assert!(lit[0] > 40, "{lit:?}");
    assert_eq!(dark[..3], [0, 0, 0]);
    assert_eq!(pt.light_count(), 0);
}

/// Row (from the top, fractional) where the image's mean brightness per row first rises
/// past half of its brightest row.
fn edge_row(img: &[[f32; 3]], size: (u32, u32)) -> f32 {
    let rows: Vec<f32> = (0..size.1)
        .map(|y| {
            let row = &img[(y * size.0) as usize..((y + 1) * size.0) as usize];
            row.iter().map(|c| c[0] + c[1] + c[2]).sum::<f32>() / size.0 as f32
        })
        .collect();
    let half = rows.iter().cloned().fold(0.0, f32::max) * 0.5;
    for y in 1..rows.len() {
        if rows[y] >= half && rows[y - 1] < half {
            return (y - 1) as f32 + (half - rows[y - 1]) / (rows[y] - rows[y - 1]) + 0.5;
        }
    }
    panic!("no edge in {rows:?}");
}

#[test]
fn refractive_glass_shifts_the_image_behind_it_as_snell_predicts() {
    let Some(gpu) = gpu() else { return };
    let pack = m14_pack();
    let base = IVec3::new(-700, 64, 700);
    // A floor glowing for x < 0 and plain for x ≥ 0, under a 1-block layer of clear glass.
    let mut blocks: Vec<(&str, IVec3)> = (-8..8)
        .flat_map(|x| {
            (-8..8).map(move |z| (if x < 0 { "glow" } else { "stone" }, IVec3::new(x, 0, z)))
        })
        .collect();
    for x in -8..8 {
        for z in -8..8 {
            blocks.push(("clear", IVec3::new(x, 2, z)));
        }
    }
    let (mesh, assets) = world(&pack, base, &blocks);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.max_bounces = 0;
    let mut scene = Scene::default();
    scene.sun.intensity = 0.0;
    scene.sky.intensity = 0.0;
    // Parallel rays at 45° down along +x, aimed at the edge (x = 0) on the floor's top.
    scene.camera.projection = Projection::Orthographic;
    scene.camera.ortho_height = 4.0;
    scene.camera.yaw = -90.0;
    scene.camera.pitch = 45.0;
    let target = base.as_vec3() + Vec3::new(0.0, 1.0, 0.5);
    scene.camera.position = target - scene.camera.forward() * 6.0;
    let size = (32, 128);
    let plain = edge_row(&linear_image(&gpu, &mut pt, &scene, size, 64), size);
    let glass = aktis_scene::MaterialOverride {
        refractive: Some(true),
        ior: Some(1.52),
        ..override_of("clear")
    };
    pt.set_materials(material_map(&blocks, &[glass]));
    let bent = edge_row(&linear_image(&gpu, &mut pt, &scene, size, 64), size);
    // Through a slab 1 block thick a ray at 45° travels tan 45° − tan θt less along x; seen
    // along the image's up axis that is × sin 45°.
    let theta_t = (45f32.to_radians().sin() / 1.52).asin();
    let shift_blocks = (1.0 - theta_t.tan()) * 45f32.to_radians().sin();
    let want = shift_blocks * size.1 as f32 / 4.0;
    eprintln!(
        "edge row {plain:.2} plain, {bent:.2} through glass: shift {:.2}, want {want:.2}",
        plain - bent
    );
    assert!(
        ((plain - bent) - want).abs() < 1.0,
        "shift {} rows, want {want}",
        plain - bent
    );
}

#[test]
fn sunlight_through_a_leaf_lights_its_shadow_side() {
    let Some(gpu) = gpu() else { return };
    let pack = m14_pack();
    let base = IVec3::new(400, 64, 400);
    // A lone leaf block in the sun: nothing below lights its underside but light through it.
    let blocks = vec![("leaf", IVec3::new(0, 3, 0))];
    let (mesh, assets) = world(&pack, base, &blocks);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.max_bounces = 4;
    let mut scene = Scene::default();
    overhead_sun_only(&mut scene);
    // From below, looking up at the leaf's bottom face (in its own shadow).
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 1.5, 0.5),
        false,
        20.0,
    );
    let size = (16, 16);
    let without = mean_luma(&linear_image(&gpu, &mut pt, &scene, size, 512));
    let sss = aktis_scene::MaterialOverride {
        subsurface: Some(0.5),
        ..override_of("leaf")
    };
    pt.set_materials(material_map(&blocks, &[sss]));
    let with = mean_luma(&linear_image(&gpu, &mut pt, &scene, size, 512));
    eprintln!("leaf underside: {without:.4} without, {with:.4} with subsurface scattering");
    assert!(without < 1e-4, "dark without: {without}");
    // Twice through the leaf: in through the top (sss · albedo · E / π inside), out through
    // the bottom, which sees the top face with a view factor of about 0.2, plus light
    // bouncing inside: roughly 0.2–0.4 × sss² × albedo² × E / π.
    let sky = SkyModel::new(&scene);
    let albedo = srgb_to_linear(188.0 / 255.0);
    let bound =
        0.25 * albedo * albedo * sky.sun_irradiance.element_sum() / 3.0 / std::f32::consts::PI;
    assert!(
        with > 0.15 * bound && with < 0.5 * bound,
        "{with} vs 0.2–0.4 × {bound}"
    );
}

/// A 32 × 32 floor with glowing blocks every 4 blocks (64 of them).
fn many_lights(pack: &Pack, base: IVec3) -> (WorldMesh, MeshAssets) {
    let mut blocks = floor_blocks(16);
    for x in (-16..16).step_by(4) {
        for z in (-16..16).step_by(4) {
            blocks.push(("glow", IVec3::new(x, 1, z)));
        }
    }
    world(pack, base, &blocks)
}

fn dark_scene(eye: Vec3, fov: f32) -> Scene {
    let mut scene = Scene::default();
    scene.sun.intensity = 0.0;
    scene.sky.intensity = 0.0;
    vertical_camera(&mut scene, eye, true, fov);
    scene
}

#[test]
fn the_light_grid_lowers_noise_and_keeps_the_light() {
    let Some(gpu) = gpu() else { return };
    let pack = m14_pack();
    let base = IVec3::new(-1500, 64, -1500);
    let (mesh, assets) = many_lights(&pack, base);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    assert_eq!(pt.light_count(), 64 * 5);
    // Direct light only: what the light choice decides.
    pt.settings.max_bounces = 0;
    let scene = dark_scene(base.as_vec3() + Vec3::new(2.5, 6.0, 2.5), 60.0);
    let size = (32, 32);
    pt.settings.light_cell = 4;
    let reference = linear_image(&gpu, &mut pt, &scene, size, 2048);
    let grid = linear_image(&gpu, &mut pt, &scene, size, 16);
    pt.settings.light_cell = 0;
    let global_ref = linear_image(&gpu, &mut pt, &scene, size, 2048);
    let global = linear_image(&gpu, &mut pt, &scene, size, 16);
    let (m_grid, m_global) = (mean_luma(&reference), mean_luma(&global_ref));
    // The floor only: pixels that see a lamp (or its edge) are noisy from the pixel
    // jitter, whatever the light choice.
    let floor_rmse = |img: &[[f32; 3]]| {
        let luma = |c: &[f32; 3]| (c[0] + c[1] + c[2]) / 3.0;
        let top = reference.iter().map(luma).fold(0.0, f32::max);
        let (sum, n) = img
            .iter()
            .zip(&reference)
            .filter(|(_, r)| luma(r) < 0.1 * top)
            .fold((0.0, 0), |(s, n), (x, y)| {
                (
                    s + (Vec3::from(*x) - Vec3::from(*y)).length_squared(),
                    n + 1,
                )
            });
        (sum / (n * 3) as f32).sqrt()
    };
    let (e_grid, e_global) = (floor_rmse(&grid), floor_rmse(&global));
    eprintln!(
        "mean {m_grid:.5} grid vs {m_global:.5} global; 16 spp RMSE {e_grid:.4} vs {e_global:.4}"
    );
    assert!(
        (m_grid - m_global).abs() < 0.02 * m_global,
        "{m_grid} vs {m_global}"
    );
    assert!(e_grid < 0.6 * e_global, "{e_grid} vs {e_global}");
}

#[test]
fn light_modes_converge_and_block_light_strength_scales_the_glow() {
    let Some(gpu) = gpu() else { return };
    let pack = m14_pack();
    let base = IVec3::new(1500, 64, 1500);
    let (mesh, assets) = many_lights(&pack, base);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.max_bounces = 2;
    let mut scene = dark_scene(base.as_vec3() + Vec3::new(2.5, 6.0, 2.5), 60.0);
    let size = (16, 16);
    let mut means = Vec::new();
    for (mode, spp) in [
        (aktis_pt::LightMode::One, 2048),
        (aktis_pt::LightMode::OneBlock, 1024),
        (aktis_pt::LightMode::All, 128),
        (aktis_pt::LightMode::None, 16384),
    ] {
        pt.settings.light_mode = mode;
        // Without light samples the last vertex sees no direct light: one bounce more.
        pt.settings.max_bounces = if mode == aktis_pt::LightMode::None {
            3
        } else {
            2
        };
        means.push((
            mode,
            mean_luma(&linear_image(&gpu, &mut pt, &scene, size, spp)),
        ));
    }
    eprintln!("{means:?}");
    let one = means[0].1;
    for &(mode, m) in &means[1..] {
        assert!((m - one).abs() < 0.03 * one, "{mode:?}: {m} vs {one}");
    }
    pt.settings.light_mode = aktis_pt::LightMode::One;
    pt.settings.max_bounces = 2;
    scene.block_light.strength = 2.0;
    let double = mean_luma(&linear_image(&gpu, &mut pt, &scene, size, 2048));
    assert!(
        (double - 2.0 * one).abs() < 0.03 * one,
        "{double} vs 2 × {one}"
    );
    scene.block_light.strength = 0.0;
    assert_eq!(
        mean_luma(&linear_image(&gpu, &mut pt, &scene, size, 4)),
        0.0
    );
}

#[test]
fn sun_modes_converge_without_refraction() {
    let Some(gpu) = gpu() else { return };
    let pack = m14_pack();
    let base = IVec3::new(2500, 64, -2500);
    let (mesh, assets) = floor_with_roof(&pack, base, "stone", 3, 1);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.max_bounces = 3;
    let mut scene = Scene::default();
    scene.sun.altitude = 50.0;
    scene.sun.angular_diameter = 5.0;
    scene.camera.position = base.as_vec3() + Vec3::new(-5.0, 6.0, -5.0);
    scene.camera.yaw = -45.0;
    scene.camera.pitch = 35.0;
    let size = (24, 24);
    let mut means = Vec::new();
    for mode in aktis_pt::SunMode::ALL {
        pt.settings.sun_mode = mode;
        means.push((
            mode,
            mean_luma(&linear_image(&gpu, &mut pt, &scene, size, 1024)),
        ));
    }
    eprintln!("{means:?}");
    let fast = means[0].1;
    for &(mode, m) in &means[1..] {
        assert!((m - fast).abs() < 0.01 * fast, "{mode:?}: {m} vs {fast}");
    }
}

#[test]
fn high_quality_sun_lights_the_floor_under_glass_through_refracted_paths() {
    let Some(gpu) = gpu() else { return };
    let pack = m14_pack();
    let base = IVec3::new(-2500, 64, 2500);
    let (mesh, assets) = floor_with_roof(&pack, base, "clear", 3, 6);
    let blocks: Vec<(&str, IVec3)> = vec![("stone", IVec3::ZERO), ("clear", IVec3::ZERO)];
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.set_materials(material_map(
        &blocks,
        &[aktis_scene::MaterialOverride {
            refractive: Some(true),
            ..override_of("clear")
        }],
    ));
    pt.settings.max_bounces = 1;
    let mut scene = Scene::default();
    scene.sun.altitude = 90.0;
    // A big sun, so refracted bounces find it often enough to converge.
    scene.sun.angular_diameter = 40.0;
    scene.sky.intensity = 0.0;
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 2.5, 0.5),
        true,
        30.0,
    );
    let size = (8, 8);
    pt.settings.sun_mode = aktis_pt::SunMode::Fast;
    let fast = mean_luma(&linear_image(&gpu, &mut pt, &scene, size, 256));
    pt.settings.sun_mode = aktis_pt::SunMode::HighQuality;
    let hq = mean_luma(&linear_image(&gpu, &mut pt, &scene, size, 8192));
    // A flat slab bends nothing on the way through: the refracted paths carry about the
    // light the unbent shadow rays did.
    eprintln!("floor under glass: {fast:.4} fast, {hq:.4} high quality");
    assert!(fast > 0.05);
    assert!((hq - fast).abs() < 0.1 * fast, "{hq} vs {fast}");
}

/// `grey_pack` whose `glow_map` block has light level 0 but a LabPBR emission map.
fn map_glow_pack() -> Pack {
    let pack = grey_pack();
    pack.block(
        "lamp",
        r#"{"all": "block/lamp"}"#,
        &format!(r#"[{{"from": [0,0,0], "to": [16,16,16], "faces": {CUBE_FACES}}}]"#),
    );
    pack.png(
        "lamp",
        &image::RgbaImage::from_pixel(16, 16, image::Rgba([188, 188, 188, 255])),
    );
    pack.png(
        "lamp_s",
        &image::RgbaImage::from_pixel(16, 16, image::Rgba([0, 0, 0, 200])),
    );
    pack
}

#[test]
fn map_only_emitters_are_sampled_as_lights() {
    let Some(gpu) = gpu() else { return };
    let pack = map_glow_pack();
    let base = IVec3::new(3000, 64, 3000);
    let mut blocks = floor_blocks(8);
    blocks.push(("lamp", IVec3::new(0, 1, 0)));
    let (mesh, assets) = world(&pack, base, &blocks);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    assert!(pt.has_pbr_maps());
    assert_eq!(
        pt.light_count(),
        5,
        "the map-only lamp's faces are lights with PBR"
    );
    let scene = dark_scene(base.as_vec3() + Vec3::new(3.5, 4.0, 0.5), 20.0);
    pt.settings.max_bounces = 2;
    let size = (16, 16);
    let reference = linear_image(&gpu, &mut pt, &scene, size, 2048);
    let sampled = linear_image(&gpu, &mut pt, &scene, size, 16);
    pt.settings.light_mode = aktis_pt::LightMode::None;
    pt.settings.max_bounces = 3;
    let hit_ref = linear_image(&gpu, &mut pt, &scene, size, 16384);
    let hit = linear_image(&gpu, &mut pt, &scene, size, 16);
    let (m, m_hit) = (mean_luma(&reference), mean_luma(&hit_ref));
    let (e, e_hit) = (
        linear_rmse(&sampled, &reference),
        linear_rmse(&hit, &reference),
    );
    eprintln!("wall by a map lamp: {m:.5} vs {m_hit:.5}; RMSE {e:.4} vs {e_hit:.4}");
    assert!(m > 1e-3);
    assert!((m - m_hit).abs() < 0.03 * m_hit, "{m} vs {m_hit}");
    assert!(e < e_hit / 2.0, "{e} vs {e_hit}");
    // With PBR off the map doesn't glow and nothing is a light.
    pt.settings.pbr = false;
    pt.settings.light_mode = aktis_pt::LightMode::One;
    passes(&gpu, &mut pt, &scene, size, 1);
    assert_eq!(pt.light_count(), 0);
}

/// M15 task 6: 64 samples, dumped and loaded into a fresh engine, then 64 more give the
/// image of 128 straight, bit for bit; two dumps of 64 at seed offsets 0 and 64 merge into
/// the same 128-sample means.
#[test]
fn dumps_resume_and_merge_into_the_straight_render() {
    use aktis_pt::dump::{Accumulation, Dump};
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(5_000, 64, 300);
    let (mesh, assets) = floor(&pack, base, &[IVec3::new(2, 1, 0), IVec3::new(0, 1, 2)]);
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 3.0, -3.0);
    scene.camera.pitch = 30.0;
    let size = (32, 24);
    for with_passes in [false, true] {
        let fresh = |spp: u32, offset: u32| {
            let mut pt = path_tracer(&gpu, &mesh, &assets);
            pt.settings.target_spp = spp;
            pt.settings.passes = with_passes;
            pt.set_seed_offset(offset);
            pt
        };
        let mut straight = fresh(128, 0);
        passes(&gpu, &mut straight, &scene, size, 128);
        let want = straight.read_accumulation(&gpu).unwrap().unwrap();
        let want_rgba = readback::read_rgba8(&gpu, straight.output_texture().unwrap()).unwrap();

        // Resume: 64, dump (through the file format), load, 64 more.
        let mut first = fresh(128, 0);
        passes(&gpu, &mut first, &scene, size, 64);
        let half = first.read_accumulation(&gpu).unwrap().unwrap();
        assert_eq!(half.samples, 64);
        let dump = Dump {
            hash: 1,
            frame: 0,
            ranges: aktis_pt::dump::one_range(0, 64),
            project: String::new(),
            accumulation: half,
        };
        let back = Dump::decode(&dump.encode().unwrap(), true).unwrap();
        assert_eq!(back, dump);
        let mut second = fresh(128, 0);
        second.load_accumulation(&gpu, &back.accumulation).unwrap();
        assert_eq!(second.progress().unwrap().samples, 64);
        passes(&gpu, &mut second, &scene, size, 64);
        assert!(second.progress().unwrap().is_done());
        let resumed = second.read_accumulation(&gpu).unwrap().unwrap();
        assert_eq!(resumed, want, "passes {with_passes}: resumed sums differ");
        let rgba = readback::read_rgba8(&gpu, second.output_texture().unwrap()).unwrap();
        assert_eq!(rgba, want_rgba);

        // Merge: two machines, 64 samples each at seed offsets 0 and 64.
        let part = |offset: u32| -> Accumulation {
            let mut pt = fresh(64, offset);
            passes(&gpu, &mut pt, &scene, size, 64);
            pt.read_accumulation(&gpu).unwrap().unwrap()
        };
        let mut merged = part(64);
        merged.add(&part(0)).unwrap();
        assert_eq!(merged.samples, 128);
        let a = merged.denoise_input(&Look::default(), Default::default());
        let b = want.denoise_input(&Look::default(), Default::default());
        for (x, y) in a.color.iter().zip(&b.color) {
            for i in 0..3 {
                assert!(
                    (x[i] - y[i]).abs() <= 1e-4 * y[i].abs().max(1.0),
                    "merged {x:?} vs straight {y:?}"
                );
            }
        }
        // A dump of other layers can't be loaded.
        let mut other = fresh(128, 0);
        other.settings.passes = !with_passes;
        assert!(other.load_accumulation(&gpu, &want).is_err());
    }
}

/// M15 task 9: an image rendered as 2×2 tiles (with denoise margins) and pasted together
/// equals the untiled render bit for bit, passes included; a tile's dump loads into that
/// tile only.
#[test]
fn tiled_renders_equal_the_untiled_render() {
    use aktis_pt::tiles::{Assembly, TilePlan};
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(5_000, 64, 300);
    let (mesh, assets) = floor(&pack, base, &[IVec3::new(2, 1, 0), IVec3::new(0, 1, 2)]);
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 3.0, -3.0);
    scene.camera.pitch = 30.0;
    scene.camera.shift_x = 0.1;
    let size = (40, 30);
    let look = Look::of(&scene);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    pt.settings.target_spp = 8;
    pt.settings.passes = true;
    passes(&gpu, &mut pt, &scene, size, 8);
    let want = pt.denoise_input(&gpu).unwrap().unwrap();
    let want_raw = want.hdr(look.scale());
    let want_passes = want.pass_layers(look.scale());

    pt.set_max_tile_side(Some(28));
    let plan = TilePlan::new(size, pt.tile_limit(&gpu), 4);
    assert_eq!(plan.tiles.len(), 4, "{plan:?}");
    let mut assembly = Assembly::new(size);
    let mut first_tile = None;
    for tile in &plan.tiles {
        pt.set_tile(Some(*tile));
        passes(&gpu, &mut pt, &scene, size, 8);
        assert_eq!(pt.output().unwrap().size, tile.render.size());
        let acc = pt.read_accumulation(&gpu).unwrap().unwrap();
        assert_eq!(acc.tile.unwrap().tile, *tile);
        assert_eq!(acc.tile.unwrap().image, size);
        first_tile.get_or_insert(acc.clone());
        let input = acc.denoise_input(&look, Default::default());
        assembly.paste(
            tile,
            &input.hdr(look.scale()),
            None,
            &input.pass_layers(look.scale()),
        );
    }
    assert_eq!(assembly.raw.rgba, want_raw.rgba, "tiled beauty differs");
    for ((name, _, a), (_, _, b)) in assembly.passes.iter().zip(&want_passes) {
        assert_eq!(a.rgba, b.rgba, "tiled {name} differs");
    }
    // A tile's dump goes back into its tile, not into another or the whole image.
    let acc = first_tile.unwrap();
    pt.set_tile(Some(plan.tiles[0]));
    pt.load_accumulation(&gpu, &acc).unwrap();
    assert_eq!(pt.progress().unwrap().samples, 8);
    pt.set_tile(Some(plan.tiles[1]));
    assert!(pt.load_accumulation(&gpu, &acc).is_err());
    pt.set_tile(None);
    assert!(pt.load_accumulation(&gpu, &acc).is_err());
}

/// M15 task 7: adaptive sampling stops clean pixels (the sky) early and keeps tracing noisy
/// ones (the shadowed floor): fewer samples in all for no more error than a uniform render
/// of as many samples, and the pixels it stopped are within their threshold.
#[test]
fn adaptive_sampling_reaches_the_error_with_fewer_samples() {
    use aktis_pt::adaptive::{self, luminance};
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(5_000, 64, 300);
    let (mesh, assets) = floor(
        &pack,
        base,
        &[
            IVec3::new(2, 1, 0),
            IVec3::new(0, 1, 2),
            IVec3::new(0, 2, 2),
        ],
    );
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 2.5, -3.0);
    scene.camera.pitch = 15.0;
    let size = (32, 24);
    let pixels = (size.0 * size.1) as usize;
    let lum = |acc: &aktis_pt::dump::Accumulation| -> Vec<(f32, f32)> {
        acc.accum
            .chunks_exact(acc.layers as usize)
            .map(|px| {
                let n = px[0][3].max(1.0);
                (
                    luminance([px[0][0] / n, px[0][1] / n, px[0][2] / n]),
                    px[0][3],
                )
            })
            .collect()
    };
    let run = |spp: u32, adaptive_noise: Option<f32>| {
        let mut pt = path_tracer(&gpu, &mesh, &assets);
        pt.settings.target_spp = spp;
        if let Some(noise) = adaptive_noise {
            pt.settings.adaptive = true;
            pt.settings.noise = noise;
        }
        let mut passes_done = 0;
        while !pt.progress().unwrap().is_done() {
            render(&gpu, &mut pt, &scene, size);
            passes_done += 1;
        }
        (
            pt.read_accumulation(&gpu).unwrap().unwrap(),
            pt.progress().unwrap(),
            passes_done,
        )
    };
    let (reference, _, _) = run(4096, None);
    let reference = lum(&reference);
    // The 98th percentile of the pixels' relative errors: adaptive sampling evens the noise
    // out, so its worst pixels are much better than a uniform render's.
    let error = |got: &[(f32, f32)]| -> f64 {
        let mut e: Vec<f64> = got
            .iter()
            .zip(&reference)
            .map(|(g, r)| f64::from((g.0 - r.0).abs() / r.0.max(adaptive::FLOOR)))
            .collect();
        e.sort_by(f64::total_cmp);
        e[e.len() * 98 / 100]
    };

    let noise = 0.03;
    let (acc, progress, traced) = run(1024, Some(noise));
    assert_eq!(acc.layers, 2, "beauty and the squared-luminance layer");
    let got = lum(&acc);
    let total: f64 = got.iter().map(|p| f64::from(p.1)).sum();
    let converged = progress.converged.expect("counted");
    eprintln!(
        "adaptive: {traced} passes, {:.0} spp on average, {:.1} % done, error {:.4}",
        total / pixels as f64,
        converged.fraction() * 100.0,
        error(&got)
    );
    assert!(got.iter().all(|p| p.1 >= adaptive::MIN_SAMPLES as f32));
    assert!(got.iter().any(|p| p.1 < 64.0), "some pixels stopped early");
    // With a loose threshold every pixel is done early: the count (from a read-back that
    // lags a pass or two, M21 task 11) ends the render before the target.
    let (_, loose, _) = run(1024, Some(*adaptive::NOISE_RANGE.end()));
    eprintln!(
        "adaptive, loose: ended at {} / {} spp",
        loose.samples, loose.target
    );
    assert!(loose.converged.expect("counted").all());
    assert!(loose.samples < 1024, "the count ended the render");
    assert!(
        total < 1024.0 * pixels as f64 * 0.75,
        "fewer samples in all"
    );

    // A uniform render of the same samples in all is noisier.
    let even = (total / pixels as f64).round() as u32;
    let (uniform, _, _) = run(even, None);
    let uniform_error = error(&lum(&uniform));
    eprintln!("uniform at {even} spp: error {uniform_error:.4}");
    assert!(error(&got) < uniform_error);

    // Stopped pixels are close to the reference (relative error a few standard errors).
    let stopped: Vec<f32> = got
        .iter()
        .zip(&reference)
        .filter(|(g, _)| g.1 < 1024.0)
        .map(|(g, r)| (g.0 - r.0).abs() / r.0.max(adaptive::FLOOR))
        .collect();
    let close = stopped.iter().filter(|e| **e < 4.0 * noise).count();
    assert!(
        close as f64 >= stopped.len() as f64 * 0.95,
        "{close} of {} stopped pixels within 4× the threshold",
        stopped.len()
    );
}

/// Props (M17 task 4): a player prop with a blue skin file is traced beside the grid, the
/// albedo view matches the preview, and moving the prop moves it in the image.
#[test]
fn props_are_traced_and_match_the_preview() {
    use aktis_render::mesh::PropSource;
    use aktis_scene::{Prop, PropKind};
    use std::sync::Arc;
    let Some(gpu) = gpu() else { return };
    let pack = red_pack();
    let mut stack = AssetStack::new();
    stack
        .push(AssetSource::ResourcePack(pack.path().to_path_buf()))
        .unwrap();
    let base = IVec3::new(2_000, 64, -3_000);
    let mut grid = BlockGrid::new(Selection::new(base - 16, base + 31));
    let id = grid
        .states_mut()
        .intern(BlockState::new("minecraft:stone"))
        .unwrap();
    grid.set(base, id);
    let mut skins = aktis_assets::Skins::new();
    let mut blue = aktis_assets::RgbaImage::new(64, 64);
    for y in 0..64 {
        for x in 0..64 {
            blue.set(x, y, [0, 0, 255, 255]);
        }
    }
    skins.insert_prop_skin("skins/blue.png", blue);
    let assets = Arc::new(MeshAssets::build_for_grid(&stack, &grid, &[], &skins, 64));
    let mesh = mesh_world(&grid, &assets);

    let mut scene = Scene::default();
    let mut prop = Prop::new(
        PropKind::Player,
        "P",
        base.as_vec3() + Vec3::new(3.5, 0.0, 0.5),
    );
    prop.skin = "skins/blue.png".into();
    scene.props = vec![prop];
    scene.camera.position = base.as_vec3() + Vec3::new(3.5, 1.2, -3.0);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 0.0;
    let size = (64, 64);

    let mut preview = PreviewRenderer::new(&gpu);
    preview
        .upload_world(&gpu, &mesh, assets.textures())
        .unwrap();
    preview.set_prop_source(Some(PropSource::new(assets.clone(), mesh.origin)));
    render(&gpu, &mut preview, &scene, size);
    let a = readback::read_rgba8(&gpu, preview.output_texture().unwrap()).unwrap();

    let mut pt = PathTracer::new(&gpu);
    pt.settings.view = PtView::Albedo;
    pt.upload_world(
        &gpu,
        &QuadGrid::build(&mesh),
        mesh.origin,
        assets.textures(),
    )
    .unwrap();
    pt.set_prop_source(Some(PropSource::new(assets.clone(), mesh.origin)));
    render(&gpu, &mut pt, &scene, size);
    let b = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    if let Ok(dir) = std::env::var("AKTIS_TEST_PNG_DIR") {
        let save = |name: &str, px: &[u8]| {
            image::RgbaImage::from_raw(64, 64, px.to_vec())
                .unwrap()
                .save(Path::new(&dir).join(name))
                .unwrap();
        };
        save("pt_gpu_prop_preview.png", &a);
        save("pt_gpu_prop_pt.png", &b);
    }
    let c = pixel(&b, 64, 32, 32);
    assert!(
        c[2] > 100 && c[0] < 10 && c[1] < 10,
        "centre {c:?} is the blue prop"
    );
    let d = differing(&a, &b, 2);
    assert!(d < 0.01, "{:.3} % of pixels differ", d * 100.0);

    // Moving the prop away (no world change) leaves the sky.
    scene.props[0].position.x += 10.0;
    render(&gpu, &mut pt, &scene, size);
    let b = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
    let c = pixel(&b, 64, 32, 32);
    assert!(c[2] < 100 || c[0] > 10, "centre {c:?} no longer the prop");
}

/// The clip box (M18 task 3): a block cut away neither shows nor casts its shadow.
#[test]
fn a_clipped_block_casts_no_shadow() {
    let Some(gpu) = gpu() else { return };
    let pack = grey_pack();
    let base = IVec3::new(500, 64, -1_200);
    let (mesh, assets) = floor(&pack, base, &[IVec3::new(0, 1, 0)]);
    let mut pt = path_tracer(&gpu, &mesh, &assets);
    let mut scene = Scene::default();
    scene.sun.azimuth = 90.0;
    scene.sun.altitude = 45.0;
    scene.sun.intensity = 1.0;
    scene.sky.intensity = 0.2;
    let size = (96, 96);
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 14.0, 0.5),
        true,
        40.0,
    );
    let rig = aktis_render::camera::CameraRig::new(&scene.camera, mesh.origin, size);
    let sample = |pt: &mut PathTracer, scene: &Scene| {
        pt.reset();
        passes(&gpu, pt, scene, size, 48);
        let rgba = readback::read_rgba8(&gpu, pt.output_texture().unwrap()).unwrap();
        let at = |local: Vec3| {
            let p = rig
                .project(base.as_vec3() + local - mesh.origin.as_vec3())
                .unwrap();
            pixel(&rgba, size.0, p.x as u32, p.y as u32)
        };
        // West of the block (its shadow), on its top cell, and open floor.
        (
            at(Vec3::new(-0.5, 1.0, 0.5)),
            at(Vec3::new(0.5, 2.0, 0.5)),
            at(Vec3::new(-0.5, 1.0, 3.5)),
        )
    };
    let (shadow, _, open) = sample(&mut pt, &scene);
    assert!(
        u32::from(shadow[0]) * 2 < u32::from(open[0]),
        "{shadow:?} {open:?}"
    );

    // Keep only the floor layer: the block is gone, so is its shadow.
    scene.clip = aktis_scene::Clip {
        enabled: true,
        min: (base + IVec3::new(-8, 0, -8)).as_vec3(),
        max: (base + IVec3::new(7, 0, 7)).as_vec3(),
    };
    let (shadow, top, open) = sample(&mut pt, &scene);
    eprintln!("clipped: shadow {shadow:?}, top {top:?}, open {open:?}");
    assert!(
        (i32::from(shadow[0]) - i32::from(open[0])).abs() <= 12,
        "no shadow {shadow:?} vs open {open:?}"
    );
    // The block's sunlit top is gone. Cut faces stay open: the floor's top face under it
    // was culled when meshing, so the camera looks into a dark hole.
    assert!(
        u32::from(top[0]) * 4 < u32::from(open[0]),
        "where the block was {top:?} vs open {open:?}"
    );
}

// ---- Far lights (M22 task 6) ----

/// A grey floor and a roof 5 blocks above it on chunk (`base` / 16), and a ring of far lava
/// level with the floor in the eight chunks round it (level 0), whose glowing tops light the
/// roof's underside. `glow`: the lava's light level; `near`: a glowing block on the floor
/// too, so shading points have both a light-grid and a far-grid list.
fn floor_in_far_lava(gpu: &GpuContext, base: IVec3, glow: u8, near: bool) -> PathTracer {
    let pack = materials_pack();
    let mut blocks: Vec<(&str, IVec3)> = (-8..8)
        .flat_map(|x| {
            (-8..8).flat_map(move |z| {
                [
                    ("stone", IVec3::new(x, 0, z)),
                    ("stone", IVec3::new(x, 6, z)),
                ]
            })
        })
        .collect();
    if near {
        blocks.push(("glow", IVec3::new(4, 1, 4)));
    }
    let (mesh, assets) = world(&pack, base, &blocks);
    let area = aktis_world::lod::FarArea {
        center: (base.x.div_euclid(16), base.z.div_euclid(16)),
        detail_radius: 0,
        far_radius: 1,
    };
    let lava = aktis_world::lod::Column {
        top: base.y as i16,
        state: 1,
        floor: base.y as i16,
        floor_state: aktis_world::AIR,
        biome: aktis_world::PLAINS,
    };
    let mut chunks = Vec::new();
    for cz in area.center.1 - 1..=area.center.1 + 1 {
        for cx in area.center.0 - 1..=area.center.0 + 1 {
            if let Some(level) = area.level(cx, cz) {
                let n = aktis_world::lod::side(level);
                chunks.push((cx, cz, level, vec![lava; n * n]));
            }
        }
    }
    let far = aktis_world::lod::FarTerrain::from_chunks(area, chunks);
    let palette = aktis_render::lod::LodPalette::from_colors(
        vec![[0.5; 3], [0.8, 0.3, 0.05]],
        vec![false; 2],
    )
    .with_light(vec![0, glow]);
    let field =
        aktis_pt::far::FarField::build(&far, &palette, mesh.origin, aktis_render::mesh::WATER);
    let mut pt = path_tracer(gpu, &mesh, &assets);
    pt.upload_far(gpu, &field).unwrap();
    pt
}

#[test]
fn far_lava_lights_the_terrain_round_it() {
    let Some(gpu) = gpu() else { return };
    // The floor fills chunk (−100, 50) exactly.
    let base = IVec3::new(-1592, 64, 808);
    let mut scene = Scene::default();
    scene.sun.intensity = 0.0;
    scene.sky.intensity = 0.0;
    // Looking up at the roof's underside.
    vertical_camera(
        &mut scene,
        base.as_vec3() + Vec3::new(0.5, 3.0, 0.5),
        false,
        60.0,
    );
    let size = (32, 32);

    let mut dark = floor_in_far_lava(&gpu, base, 0, false);
    assert_eq!(dark.light_count(), 0);
    let m_dark = mean_luma(&linear_image(&gpu, &mut dark, &scene, size, 64));
    assert_eq!(
        m_dark, 0.0,
        "nothing lights the roof without the lava's glow"
    );
    for near in [false, true] {
        let mut pt = floor_in_far_lava(&gpu, base, 15, near);
        assert_eq!(
            pt.light_count(),
            if near { 5 } else { 0 },
            "the count is the near quads only"
        );
        // As in light_sampling_matches_hit_only_light_with_far_less_noise: 3 bounces with light
        // samples against 4 hit-only.
        pt.settings.light_mode = aktis_pt::LightMode::One;
        pt.settings.max_bounces = 3;
        let reference = linear_image(&gpu, &mut pt, &scene, size, 4096);
        let sampled = linear_image(&gpu, &mut pt, &scene, size, 16);
        pt.settings.light_mode = aktis_pt::LightMode::None;
        pt.settings.max_bounces = 4;
        let hit_only = linear_image(&gpu, &mut pt, &scene, size, 8192);
        let hit_only_16 = linear_image(&gpu, &mut pt, &scene, size, 16);

        let (m_ref, m_hit) = (mean_luma(&reference), mean_luma(&hit_only));
        let (e_sampled, e_hit) = (
            linear_rmse(&sampled, &reference),
            linear_rmse(&hit_only_16, &reference),
        );
        eprintln!(
            "far lava (near light {near}): mean {m_ref:.5} sampled (4096 spp) vs {m_hit:.5} \
         hit-only (8192 spp); 16 spp RMSE {e_sampled:.4} sampled vs {e_hit:.4} hit-only"
        );
        assert!(m_ref > 1e-3, "the far lava lights the roof ({m_ref})");
        // The same light on average (no double counting at far hits) …
        assert!((m_ref - m_hit).abs() < 0.03 * m_hit, "{m_ref} vs {m_hit}");
        // … with less noise (the lava ring is big, so bounces find it often too).
        assert!(e_sampled < 0.7 * e_hit, "{e_sampled} vs {e_hit}");
        // Mode all leaves far lights to bounces: still the same mean.
        pt.settings.light_mode = aktis_pt::LightMode::All;
        pt.settings.max_bounces = 4;
        let all = mean_luma(&linear_image(&gpu, &mut pt, &scene, size, 8192));
        assert!(
            (all - m_hit).abs() < 0.03 * m_hit,
            "mode all {all} vs {m_hit}"
        );
    }
}

/// A live reload (M22 task 5): patching the changed chunks into the pools traces the same
/// image as uploading the new mesh, bit for bit without glowing blocks and within noise
/// with one (the light set then lists quads at other indices).
#[test]
fn updating_changed_chunks_traces_like_a_fresh_upload() {
    use aktis_render::mesh::mesh_chunks;
    use std::collections::HashSet;
    let Some(gpu) = gpu() else { return };
    let pack = materials_pack();
    let mut stack = AssetStack::new();
    stack
        .push(AssetSource::ResourcePack(pack.path().to_path_buf()))
        .unwrap();
    let base = IVec3::new(-32, 64, -32);
    for glowing in [false, true] {
        let mut grid = BlockGrid::new(Selection::new(base, base + IVec3::new(63, 15, 63)));
        let [stone, glow] = ["stone", "glow"].map(|n| {
            grid.states_mut()
                .intern(BlockState::new(format!("minecraft:{n}")))
                .unwrap()
        });
        for x in 0..64 {
            for z in 0..64 {
                grid.set(base + IVec3::new(x, 0, z), stone);
                if (x * 7 + z * 3) % 11 == 0 {
                    grid.set(base + IVec3::new(x, 1 + (x % 3), z), stone);
                }
            }
        }
        let assets = MeshAssets::build(&stack, grid.states());
        let mut kept = mesh_world(&grid, &assets);
        let mut patched = path_tracer(&gpu, &kept, &assets);
        // The change: a tower in chunk (0, 0), many quads more than the pools hold.
        for y in 1..14 {
            for x in 2..14 {
                if (x + y) % 3 != 0 {
                    grid.set(IVec3::new(x, 64 + y, 5), stone);
                }
            }
        }
        if glowing {
            grid.set(IVec3::new(4, 66, 4), glow);
        }
        let chunks: HashSet<glam::IVec2> = (-1..=1)
            .flat_map(|dz| (-1..=1).map(move |dx| glam::IVec2::new(dx, dz)))
            .collect();
        kept.replace_chunks(&chunks, mesh_chunks(&grid, &[], &assets, &chunks));
        patched
            .update_world(&gpu, &kept, &chunks, assets.textures())
            .unwrap();
        let fresh_mesh = mesh_world(&grid, &assets);
        let mut fresh = path_tracer(&gpu, &fresh_mesh, &assets);
        assert_eq!(patched.stats().quads, fresh.stats().quads);
        let mut scene = Scene::default();
        scene.camera.position = Vec3::new(8.0, 75.0, -14.0);
        scene.camera.yaw = 10.0;
        scene.camera.pitch = 30.0;
        scene.camera.fov_y = 70.0;
        if glowing {
            scene.sun.intensity = 0.0;
            scene.sky.intensity = 0.1;
        }
        let n = if glowing { 64 } else { 4 };
        passes(&gpu, &mut patched, &scene, (96, 64), n);
        passes(&gpu, &mut fresh, &scene, (96, 64), n);
        let a = readback::read_rgba8(&gpu, patched.output_texture().unwrap()).unwrap();
        let b = readback::read_rgba8(&gpu, fresh.output_texture().unwrap()).unwrap();
        if glowing {
            let (ma, mb) = (mean_rgb(&a), mean_rgb(&b));
            eprintln!("glowing: patched mean {ma:?}, fresh mean {mb:?}");
            assert!(near3(ma, [mb[0], mb[1], mb[2]], 2), "{ma:?} vs {mb:?}");
            assert!(differing(&a, &b, 40) < 0.02);
        } else {
            let off = a.iter().zip(&b).filter(|(x, y)| x != y).count();
            assert_eq!(off, 0, "{off} bytes differ");
        }
    }
}

/// A moved selection (M22 task 1): the grid's box moves with it (a coarse array of
/// another size and corner), the kept chunks keep their pools, and the image matches an
/// upload of the moved area's mesh bit for bit.
#[test]
fn a_moved_selection_traces_like_a_fresh_upload() {
    use aktis_render::mesh::mesh_chunks_masked;
    use std::collections::HashSet;
    let Some(gpu) = gpu() else { return };
    let pack = materials_pack();
    let mut stack = AssetStack::new();
    stack
        .push(AssetSource::ResourcePack(pack.path().to_path_buf()))
        .unwrap();
    // The same blocks wherever a selection covers them.
    let blocks = |min: IVec3| {
        let mut grid = BlockGrid::new(Selection::new(min, min + IVec3::new(63, 15, 63)));
        let stone = grid
            .states_mut()
            .intern(BlockState::new("minecraft:stone"))
            .unwrap();
        for x in min.x..min.x + 64 {
            for z in min.z..min.z + 64 {
                grid.set(IVec3::new(x, 64, z), stone);
                if (x.rem_euclid(7) * 7 + z.rem_euclid(5) * 3) % 11 == 0 {
                    grid.set(IVec3::new(x, 65 + x.rem_euclid(3), z), stone);
                }
            }
        }
        grid
    };
    let (a, b) = (IVec3::new(-32, 64, -32), IVec3::new(0, 64, -32));
    let old = blocks(a);
    let assets = MeshAssets::build(&stack, old.states());
    let mut kept = mesh_world(&old, &assets);
    let mut patched = path_tracer(&gpu, &kept, &assets);
    // Chunk columns -2 and -1 leave, 2 and 3 enter (z -2..=1).
    let moved = blocks(b);
    let column = |x: i32| (-3..=2).map(move |z| glam::IVec2::new(x, z));
    let remesh: HashSet<glam::IVec2> = [-1, 0, 1, 2, 3]
        .into_iter()
        .flat_map(column)
        .filter(|c| (0..=3).contains(&c.x) && (-2..=1).contains(&c.y))
        .collect();
    let part = mesh_chunks_masked(&moved, &[], &assets, None, kept.origin, &remesh);
    let mut chunks = remesh;
    chunks.extend(
        [-2, -1]
            .into_iter()
            .flat_map(column)
            .filter(|c| (-2..=1).contains(&c.y)),
    );
    kept.replace_chunks(&chunks, part);
    kept.selection = Some(*moved.selection());
    patched
        .update_world(&gpu, &kept, &chunks, assets.textures())
        .unwrap();
    // The fresh upload keeps the old origin too: section vertices don't depend on it.
    let mut fresh_mesh = mesh_world(&moved, &assets);
    fresh_mesh.origin = kept.origin;
    let mut fresh = path_tracer(&gpu, &fresh_mesh, &assets);
    assert_eq!(patched.stats().quads, fresh.stats().quads);
    let mut scene = Scene::default();
    scene.camera.position = Vec3::new(40.0, 80.0, -40.0);
    scene.camera.yaw = 20.0;
    scene.camera.pitch = 35.0;
    scene.camera.fov_y = 80.0;
    passes(&gpu, &mut patched, &scene, (96, 64), 4);
    passes(&gpu, &mut fresh, &scene, (96, 64), 4);
    let a = readback::read_rgba8(&gpu, patched.output_texture().unwrap()).unwrap();
    let b = readback::read_rgba8(&gpu, fresh.output_texture().unwrap()).unwrap();
    let off = a.iter().zip(&b).filter(|(x, y)| x != y).count();
    assert_eq!(off, 0, "{off} bytes differ");
}
