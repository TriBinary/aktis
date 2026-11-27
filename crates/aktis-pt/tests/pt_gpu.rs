//! GPU tests: the path tracer's albedo view against the rasterized preview on handmade
//! blocks. Both engines get the same mesh and camera; their images must match pixel for
//! pixel (within rounding). Skip (pass) when no GPU adapter is available, e.g. on CI.

use std::path::{Path, PathBuf};

use aktis_assets::{AssetSource, AssetStack};
use aktis_pt::PathTracer;
use aktis_pt::accel::QuadGrid;
use aktis_render::mesh::{MeshAssets, WorldMesh, mesh_world};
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
        label: Some("aktis pt test device"),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .ok()?;
    Some(GpuContext { device, queue })
}

/// A temporary resource pack, removed on drop.
struct Pack(PathBuf);

impl Pack {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("aktis-pt-{name}-{}", std::process::id()));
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
    engine
        .render(
            gpu,
            &FrameInput {
                scene,
                resolution: size,
            },
        )
        .unwrap();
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

#[test]
fn sky_only_before_a_world_is_uploaded() {
    let Some(gpu) = gpu() else { return };
    let mut pt = PathTracer::new(&gpu);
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
