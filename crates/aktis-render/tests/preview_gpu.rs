//! GPU test: render a one-block world with the preview renderer and read the pixels back.
//! Skips (passes) when no GPU adapter is available, e.g. on CI.

use std::path::PathBuf;

use aktis_assets::{AssetSource, AssetStack};
use aktis_render::mesh::{MeshAssets, mesh_world};
use aktis_render::preview::PreviewRenderer;
use aktis_render::{FrameInput, GpuContext, RenderEngine, readback};
use aktis_scene::Scene;
use aktis_world::{BlockGrid, BlockState, Selection};
use glam::{IVec3, Vec3};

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
    eprintln!("adapter: {:?}", adapter.get_info());
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("aktis test device"),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .ok()?;
    Some(GpuContext { device, queue })
}

/// Temp pack: `minecraft:stone` is a full cube with a plain red texture.
struct Pack(PathBuf);

impl Pack {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("aktis-preview-gpu-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |rel: &str, data: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, data).unwrap();
        };
        write("pack.mcmeta", r#"{"pack":{"description":""}}"#);
        write(
            "assets/minecraft/blockstates/stone.json",
            r#"{"variants": {"": {"model": "block/stone"}}}"#,
        );
        write(
            "assets/minecraft/models/block/stone.json",
            r##"{"textures": {"all": "block/red"}, "elements": [{"from": [0,0,0], "to": [16,16,16],
                "faces": {
                "down":  {"texture": "#all", "cullface": "down"},
                "up":    {"texture": "#all", "cullface": "up"},
                "north": {"texture": "#all", "cullface": "north"},
                "south": {"texture": "#all", "cullface": "south"},
                "west":  {"texture": "#all", "cullface": "west"},
                "east":  {"texture": "#all", "cullface": "east"}}}]}"##,
        );
        let png = root.join("assets/minecraft/textures/block/red.png");
        std::fs::create_dir_all(png.parent().unwrap()).unwrap();
        image::RgbaImage::from_pixel(16, 16, image::Rgba([255, 0, 0, 255]))
            .save(png)
            .unwrap();
        Self(root)
    }
}

impl Drop for Pack {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * width + x) * 4) as usize;
    rgba[i..i + 4].try_into().unwrap()
}

fn near(a: [u8; 4], b: [u8; 3], tol: i32) -> bool {
    (0..3).all(|i| (i32::from(a[i]) - i32::from(b[i])).abs() <= tol)
}

#[test]
fn renders_a_red_cube_against_the_sky() {
    let Some(gpu) = gpu() else { return };
    let pack = Pack::new();
    let mut stack = AssetStack::new();
    stack
        .push(AssetSource::ResourcePack(pack.0.clone()))
        .unwrap();

    // Selection origin far from 0 to exercise origin-relative positions.
    let base = IVec3::new(10_000, 64, -20_000);
    let mut grid = BlockGrid::new(Selection::new(base - 16, base + 31));
    let stone = grid
        .states_mut()
        .intern(BlockState::new("minecraft:stone"))
        .unwrap();
    grid.set(base, stone);
    let assets = MeshAssets::build(&stack, grid.states());
    let mesh = mesh_world(&grid, &assets);

    let mut preview = PreviewRenderer::new(&gpu);
    // Before a world is uploaded only the sky is drawn.
    let mut scene = Scene::default();
    preview
        .render(
            &gpu,
            &FrameInput {
                scene: &scene,
                resolution: (64, 48),
                clock: aktis_render::FrameClock::STILL,
            },
        )
        .unwrap();
    let first = preview.output().unwrap();
    assert_eq!(first.size, (64, 48));

    preview
        .upload_world(&gpu, &mesh, assets.textures())
        .unwrap();
    assert_eq!(preview.stats().quads, 6);
    assert_eq!(preview.stats().draws, 1);

    // Camera 2.5 blocks north of the cube, looking south at its north face.
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 0.5, -2.5);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 0.0;
    scene.camera.fov_y = 70.0;
    preview
        .render(
            &gpu,
            &FrameInput {
                scene: &scene,
                resolution: (64, 64),
                clock: aktis_render::FrameClock::STILL,
            },
        )
        .unwrap();
    let out = preview.output().unwrap();
    assert_ne!(
        out.generation, first.generation,
        "resize must recreate the target"
    );

    let rgba = readback::read_rgba8(&gpu, preview.output_texture().unwrap()).unwrap();
    let center = pixel(&rgba, 64, 32, 32);
    let corner = pixel(&rgba, 64, 0, 0);
    eprintln!("center {center:?}, corner {corner:?}");
    // North face: shade 0.8 × (0.6 + 0.4 × 0) with the default sun (south-east, behind the
    // cube) → 0.48 linear red → ~184 in sRGB.
    assert!(near(center, [184, 0, 0], 12), "center {center:?}");
    // Sky colour (sRGB 0.53, 0.72, 1.0).
    assert!(near(corner, [135, 184, 255], 3), "corner {corner:?}");
}

/// A face drawn twice at the same depth, like the grass block's side overlay: the second
/// (alpha-tested) face must cover the first, as in the game.
#[test]
fn coplanar_overlay_draws_over_the_base_face() {
    let Some(gpu) = gpu() else { return };
    let root = std::env::temp_dir().join(format!("aktis-preview-overlay-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let write = |rel: &str, data: &str| {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    };
    write("pack.mcmeta", r#"{"pack":{"description":""}}"#);
    write(
        "assets/minecraft/blockstates/stone.json",
        r#"{"variants": {"": {"model": "block/stone"}}}"#,
    );
    write(
        "assets/minecraft/models/block/stone.json",
        r##"{"textures": {"base": "block/red", "overlay": "block/green"}, "elements": [
            {"from": [0,0,0], "to": [16,16,16], "faces": {"south": {"texture": "#base"}}},
            {"from": [0,0,0], "to": [16,16,16], "faces": {"south": {"texture": "#overlay"}}}]}"##,
    );
    let tex = root.join("assets/minecraft/textures/block");
    std::fs::create_dir_all(&tex).unwrap();
    image::RgbaImage::from_pixel(16, 16, image::Rgba([255, 0, 0, 255]))
        .save(tex.join("red.png"))
        .unwrap();
    // Green with one transparent pixel, so it is alpha-tested (cutout pass).
    let mut green = image::RgbaImage::from_pixel(16, 16, image::Rgba([0, 255, 0, 255]));
    green.put_pixel(0, 0, image::Rgba([0, 0, 0, 0]));
    green.save(tex.join("green.png")).unwrap();

    let mut stack = AssetStack::new();
    stack.push(AssetSource::ResourcePack(root.clone())).unwrap();
    let base = IVec3::new(0, 64, 0);
    let mut grid = BlockGrid::new(Selection::new(base - 16, base + 31));
    let stone = grid
        .states_mut()
        .intern(BlockState::new("minecraft:stone"))
        .unwrap();
    grid.set(base, stone);
    let assets = MeshAssets::build(&stack, grid.states());
    let mesh = mesh_world(&grid, &assets);
    let mut preview = PreviewRenderer::new(&gpu);
    preview
        .upload_world(&gpu, &mesh, assets.textures())
        .unwrap();

    // Three blocks south of the face, looking north at its centre.
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 0.5, 4.0);
    scene.camera.yaw = 180.0;
    scene.camera.pitch = 0.0;
    preview
        .render(
            &gpu,
            &FrameInput {
                scene: &scene,
                resolution: (32, 32),
                clock: aktis_render::FrameClock::STILL,
            },
        )
        .unwrap();
    let rgba = readback::read_rgba8(&gpu, preview.output_texture().unwrap()).unwrap();
    let c = pixel(&rgba, 32, 16, 16);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        c[1] > 100 && c[0] < 20,
        "centre should be the green overlay, got {c:?}"
    );
}

/// The camera-path overlay: a line and key dots over the sky, hidden behind blocks, and
/// gone again once cleared.
#[test]
fn draws_the_camera_path_overlay() {
    use aktis_render::path_overlay::PathOverlay;
    let Some(gpu) = gpu() else { return };
    let pack = Pack::new();
    let mut stack = AssetStack::new();
    stack
        .push(AssetSource::ResourcePack(pack.0.clone()))
        .unwrap();
    let base = IVec3::new(10_000, 64, -20_000);
    let mut grid = BlockGrid::new(Selection::new(base - 16, base + 31));
    let stone = grid
        .states_mut()
        .intern(BlockState::new("minecraft:stone"))
        .unwrap();
    grid.set(base, stone);
    let assets = MeshAssets::build(&stack, grid.states());
    let mesh = mesh_world(&grid, &assets);
    let mut preview = PreviewRenderer::new(&gpu);
    preview
        .upload_world(&gpu, &mesh, assets.textures())
        .unwrap();

    // Camera 2.5 blocks north of the cube looking south; the cube covers the centre.
    let mut scene = Scene::default();
    let eye = base.as_vec3() + Vec3::new(0.5, 0.5, -2.5);
    scene.camera.position = eye;
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 0.0;
    scene.camera.fov_y = 70.0;
    let far = 8.0;
    preview.set_overlay(Some(PathOverlay {
        // A horizontal line across the image behind the cube.
        points: vec![
            eye + Vec3::new(-20.0, 0.0, far),
            eye + Vec3::new(20.0, 0.0, far),
        ],
        // One key above the centre (highlighted), one below.
        keys: vec![
            eye + Vec3::new(0.0, 2.0, far),
            eye + Vec3::new(0.0, -2.0, far),
        ],
        highlight: Some(0),
    }));
    let render = |preview: &mut PreviewRenderer| {
        preview
            .render(
                &gpu,
                &FrameInput {
                    scene: &scene,
                    resolution: (64, 64),
                    clock: aktis_render::FrameClock::STILL,
                },
            )
            .unwrap();
        readback::read_rgba8(&gpu, preview.output_texture().unwrap()).unwrap()
    };
    let rgba = render(&mut preview);
    // Line colour: linear (1.0, 0.65, 0.05) → sRGB (255, 210, 63).
    let line = [255, 210, 63];
    let on_line = |rgba: &[u8], x: u32| (30..=33).any(|y| near(pixel(rgba, 64, x, y), line, 4));
    assert!(on_line(&rgba, 2), "line over the sky at the left edge");
    assert!(on_line(&rgba, 61), "line over the sky at the right edge");
    assert!(
        !on_line(&rgba, 32),
        "the cube hides the line: {:?}",
        pixel(&rgba, 64, 32, 32)
    );
    // Keys: tan(35°) ≈ 0.7, so 2 blocks up at distance 8 is 0.25 / 0.7 ≈ 0.36 of the half
    // height above the centre: y ≈ 32 − 11.4.
    let highlight = [89, 160, 255]; // linear (0.1, 0.35, 1.0)
    assert!(
        near(pixel(&rgba, 64, 32, 21), highlight, 4),
        "highlighted key {:?}",
        pixel(&rgba, 64, 32, 21)
    );
    assert!(
        near(pixel(&rgba, 64, 32, 43), line, 4),
        "other key {:?}",
        pixel(&rgba, 64, 32, 43)
    );

    preview.set_overlay(None);
    let rgba = render(&mut preview);
    assert!(!on_line(&rgba, 2), "cleared overlay");
    assert!(near(pixel(&rgba, 64, 2, 2), [135, 184, 255], 3));
}

/// M8 task 3: uploads inside `catch_out_of_memory` pass their value through when the GPU has
/// the memory (an actual out-of-memory failure can't be provoked safely in a test).
#[test]
fn out_of_memory_scope_passes_successful_uploads_through() {
    let Some(gpu) = gpu() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let buffer = aktis_render::catch_out_of_memory(&gpu.device, || {
        gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("oom scope test"),
            size: 1 << 20,
            usage: wgpu::BufferUsages::VERTEX,
            mapped_at_creation: false,
        })
    })
    .expect("1 MiB fits");
    assert_eq!(buffer.size(), 1 << 20);
}
