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
