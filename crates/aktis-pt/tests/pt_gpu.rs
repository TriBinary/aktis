//! GPU tests on handmade blocks. The albedo view against the rasterized preview (same mesh
//! and camera; the images must match pixel for pixel within rounding), and the path-traced
//! view against expected radiance from `aktis_pt::sky` (sky, a grey floor, a sun shadow,
//! exposure, reset, the sun disk). Skip
//! (pass) when no GPU adapter is available, e.g. on CI.

use std::path::{Path, PathBuf};

use aktis_assets::{AssetSource, AssetStack};
use aktis_pt::accel::QuadGrid;
use aktis_pt::color::{display, srgb_to_linear};
use aktis_pt::sky::SkyModel;
use aktis_pt::{PathTracer, PtView};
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
