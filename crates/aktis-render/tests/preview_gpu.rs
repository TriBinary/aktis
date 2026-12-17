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
    // Software adapters (WARP on Windows CI, llvmpipe) count as "no GPU": they are too
    // slow for these tests and WARP has crashed under them. `shaders_compile_on_any_adapter`
    // in `aktis-pt/tests/pt_gpu.rs` still compiles the shaders there.
    if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
        eprintln!("software adapter ({}); skipping", adapter.get_info().name);
        return None;
    }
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
    /// A fresh folder per pack: tests run in parallel, and one test's drop would delete
    /// another's files.
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("aktis-preview-gpu-{}-{n}", std::process::id()));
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
                shutter: &[],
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
                shutter: &[],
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
    assert_eq!((center[3], corner[3]), (255, 255));

    // Transparent background (M12): the sky clears to alpha 0, the cube stays as it was,
    // also with a Nishita sky (no background pass).
    scene.sky.transparent = true;
    scene.sky.model = aktis_scene::SkyKind::Nishita;
    preview
        .render(&gpu, &FrameInput::still(&scene, (64, 64)))
        .unwrap();
    let clear = readback::read_rgba8(&gpu, preview.output_texture().unwrap()).unwrap();
    assert_eq!(pixel(&clear, 64, 32, 32), center);
    assert_eq!(pixel(&clear, 64, 0, 0), [0, 0, 0, 0]);
}

/// Wide projections draw through the six-face cube: a 360° panorama shows a block behind
/// the camera at its left and right edges, and a 360° fisheye leaves its corners black.
#[test]
fn wide_projections_show_what_is_behind_the_camera() {
    let Some(gpu) = gpu() else { return };
    let pack = Pack::new();
    let mut stack = AssetStack::new();
    stack
        .push(AssetSource::ResourcePack(pack.0.clone()))
        .unwrap();
    let base = IVec3::new(100, 64, 100);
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

    // Camera 1.5 blocks south of the cube, looking south: the cube is right behind it.
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 0.5, 2.0);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 0.0;
    scene.camera.projection = aktis_scene::Projection::Equirectangular;
    preview
        .render(&gpu, &FrameInput::still(&scene, (128, 64)))
        .unwrap();
    let rgba = readback::read_rgba8(&gpu, preview.output_texture().unwrap()).unwrap();
    let (edge, ahead) = (pixel(&rgba, 128, 1, 32), pixel(&rgba, 128, 64, 32));
    assert!(edge[0] > 120 && edge[1] < 30, "behind = edges: {edge:?}");
    assert!(near(ahead, [135, 184, 255], 3), "ahead is sky: {ahead:?}");

    scene.camera.projection = aktis_scene::Projection::Fisheye;
    scene.camera.fov_y = 360.0;
    preview
        .render(&gpu, &FrameInput::still(&scene, (96, 64)))
        .unwrap();
    let rgba = readback::read_rgba8(&gpu, preview.output_texture().unwrap()).unwrap();
    assert_eq!(
        pixel(&rgba, 96, 0, 0),
        [0, 0, 0, 255],
        "beyond 360° is black"
    );
    // The rim of the circle (straight behind) is the cube.
    let rim = pixel(&rgba, 96, 48, 1);
    assert!(rim[0] > 120 && rim[1] < 30, "rim {rim:?}");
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
                shutter: &[],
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
                    shutter: &[],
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

/// M8 task 6: far terrain starts exactly where the detail area ends. A flat detail area
/// (stone up to y 63, chunks −1..=1) inside a far ring whose columns rise to y 80: seen from
/// inside, looking south, the ground runs into the far terrain's wall with no sky between,
/// and the sky starts at the far top's edge (y 81 at the ring's first block, z 32).
#[test]
fn far_terrain_meets_the_detail_area_without_a_gap() {
    use aktis_render::camera::CameraRig;
    use aktis_render::lod::{LodPalette, mesh_far};
    use aktis_world::lod::{Column, FarArea, FarTerrain, side};

    let Some(gpu) = gpu() else { return };
    let pack = Pack::new();
    let mut stack = AssetStack::new();
    stack
        .push(AssetSource::ResourcePack(pack.0.clone()))
        .unwrap();
    let center = IVec3::new(8, 64, 8);
    let mut grid = BlockGrid::new(Selection::around(center, 1, -64, 319));
    let stone = grid
        .states_mut()
        .intern(BlockState::new("minecraft:stone"))
        .unwrap();
    for x in -16..32 {
        for z in -16..32 {
            for y in 56..64 {
                grid.set(IVec3::new(x, y, z), stone);
            }
        }
    }
    let assets = MeshAssets::build(&stack, grid.states());
    let mesh = mesh_world(&grid, &assets);
    let area = FarArea {
        center: (0, 0),
        detail_radius: 1,
        far_radius: 6,
    };
    let high = Column {
        top: 80,
        state: stone,
        floor: 80,
        floor_state: aktis_world::AIR,
        biome: aktis_world::PLAINS,
    };
    let mut chunks = Vec::new();
    for cz in -6..=6 {
        for cx in -6..=6 {
            if let Some(level) = area.level(cx, cz) {
                chunks.push((cx, cz, level, vec![high; side(level) * side(level)]));
            }
        }
    }
    let far = FarTerrain::from_chunks(area, chunks);
    // Far stone in green, so it tells apart from the red detail stone.
    let mut colors = vec![LodPalette::GREY; grid.states().len()];
    colors[usize::from(stone)] = [0.0, 1.0, 0.0];
    let palette = LodPalette::from_colors(colors, vec![false; grid.states().len()]);
    let far_mesh = mesh_far(&far, &palette);

    let mut preview = PreviewRenderer::new(&gpu);
    preview
        .upload_world(&gpu, &mesh, assets.textures())
        .unwrap();
    let mut scene = Scene::default();
    scene.camera.position = Vec3::new(8.5, 70.0, 8.5);
    scene.camera.yaw = 0.0; // looking +z (south)
    scene.camera.pitch = 0.0;
    scene.camera.fov_y = 70.0;
    let (w, h) = (96u32, 96u32);
    let render = |preview: &mut PreviewRenderer| {
        preview
            .render(
                &gpu,
                &FrameInput {
                    scene: &scene,
                    resolution: (w, h),
                    clock: aktis_render::FrameClock::STILL,
                    shutter: &[],
                },
            )
            .unwrap();
        readback::read_rgba8(&gpu, preview.output_texture().unwrap()).unwrap()
    };
    let sky = |p: [u8; 4]| near(p, [135, 184, 255], 6);
    let column = |rgba: &[u8]| (0..h).map(|y| pixel(rgba, w, w / 2, y)).collect::<Vec<_>>();

    // Without far terrain the sky shows down to the detail area's edge.
    let before = column(&render(&mut preview));
    let row_of = |p: Vec3| {
        let rig = CameraRig::new(&scene.camera, mesh.origin, (w, h));
        let c = rig.view_proj() * (p - mesh.origin.as_vec3()).extend(1.0);
        ((0.5 - 0.5 * c.y / c.w) * h as f32) as u32
    };
    let horizon = h / 2;
    assert!(
        sky(before[horizon as usize + 1]),
        "no far terrain yet: sky below the horizon"
    );

    preview.upload_far(&gpu, &far_mesh, mesh.origin);
    let stats = preview.stats();
    assert!(stats.far_quads > 0 && stats.far_bytes > 0);
    let rgba = render(&mut preview);
    if let Ok(dir) = std::env::var("AKTIS_TEST_PNG_DIR") {
        let path = std::path::Path::new(&dir).join("preview_far_edge.png");
        aktis_render::export::write_png(&path, w, h, &rgba).unwrap();
        eprintln!("saved {}", path.display());
    }
    let after = column(&rgba);
    let top_edge = row_of(Vec3::new(8.5, 81.0, 32.0));
    eprintln!("far top edge at row {top_edge}");
    assert!(top_edge + 2 < horizon, "the far wall rises above the eye");
    for (y, p) in after.iter().enumerate() {
        let y = y as u32;
        if y + 1 < top_edge {
            assert!(sky(*p), "row {y} above the far top should be sky: {p:?}");
        } else if y > top_edge + 1 {
            assert!(
                !sky(*p),
                "row {y} below the far top shows sky (a gap): {p:?}"
            );
        }
    }
    // The wall right above the horizon is far terrain (green), the ground below detail (red).
    let wall = after[horizon as usize - 2];
    assert!(wall[1] > wall[0], "far wall {wall:?}");
    let ground = after[h as usize - 2];
    assert!(ground[0] > ground[1], "detail ground {ground:?}");

    preview.clear_far();
    assert_eq!(preview.stats().far_quads, 0);
}

/// M10 task 4: the same grass block takes a different colour in two biomes (looking straight
/// down at its tinted white top).
#[test]
fn grass_takes_its_biomes_colour() {
    use aktis_assets::{BiomeColors, BiomeInfo};
    use aktis_render::mesh::BiomeTinting;

    let Some(gpu) = gpu() else { return };
    let pack = Pack::new();
    let write = |rel: &str, data: &str| {
        let p = pack.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    };
    write(
        "assets/minecraft/blockstates/grass_block.json",
        r#"{"variants": {"": {"model": "block/grass_block"}}}"#,
    );
    write(
        "assets/minecraft/models/block/grass_block.json",
        r##"{"textures": {"all": "block/white"}, "elements": [{"from": [0,0,0], "to": [16,16,16],
            "faces": {"up": {"texture": "#all", "cullface": "up", "tintindex": 0},
                      "down": {"texture": "#all", "cullface": "down"}}}]}"##,
    );
    let png = pack.0.join("assets/minecraft/textures/block/white.png");
    image::RgbaImage::from_pixel(16, 16, image::Rgba([255; 4]))
        .save(png)
        .unwrap();
    let mut stack = AssetStack::new();
    stack
        .push(AssetSource::ResourcePack(pack.0.clone()))
        .unwrap();

    let base = IVec3::new(0, 64, 0);
    let mut colors = BiomeColors::default();
    for (name, grass) in [
        ("minecraft:a", [255, 40, 40]),
        ("minecraft:b", [40, 40, 255]),
    ] {
        colors.insert(
            name,
            BiomeInfo {
                grass: Some(grass),
                ..BiomeInfo::PLAINS
            },
        );
    }
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 3.0, 0.5);
    scene.camera.pitch = 89.9; // straight down
    scene.camera.fov_y = 30.0;
    let centre_in = |biome: &str| {
        let mut grid = BlockGrid::new(Selection::new(base - 16, base + 31));
        let grass = grid
            .states_mut()
            .intern(BlockState::new("minecraft:grass_block"))
            .unwrap();
        grid.set(base, grass);
        grid.biome_map_mut().fill(IVec3::new(0, 4, 0), biome);
        let mut assets = MeshAssets::build(&stack, grid.states());
        assets.set_biomes(Some(BiomeTinting::new(
            &colors,
            grid.biome_map().biomes(),
            2,
        )));
        let mesh = mesh_world(&grid, &assets);
        let mut preview = PreviewRenderer::new(&gpu);
        preview
            .upload_world(&gpu, &mesh, assets.textures())
            .unwrap();
        preview
            .render(
                &gpu,
                &FrameInput {
                    scene: &scene,
                    resolution: (32, 32),
                    clock: aktis_render::FrameClock::STILL,
                    shutter: &[],
                },
            )
            .unwrap();
        let rgba = readback::read_rgba8(&gpu, preview.output_texture().unwrap()).unwrap();
        pixel(&rgba, 32, 16, 16)
    };
    let a = centre_in("minecraft:a");
    let b = centre_in("minecraft:b");
    eprintln!("biome a {a:?}, biome b {b:?}");
    assert!(a[0] > a[2] + 60, "reddish in a: {a:?}");
    assert!(b[2] > b[0] + 60, "bluish in b: {b:?}");
}

/// M12: the Nishita sky behind the world in the preview, looked up in its baked map and
/// shown like the path tracer (ACES, sRGB).
#[test]
fn draws_the_nishita_sky_behind_the_world() {
    let Some(gpu) = gpu() else { return };
    let mut preview = PreviewRenderer::new(&gpu);
    let mut scene = Scene::default();
    scene.sky.model = aktis_scene::SkyKind::Nishita;
    scene.sun.azimuth = 200.0;
    scene.sun.altitude = 20.0;
    scene.camera.yaw = 30.0;
    scene.camera.pitch = -20.0;
    scene.camera.fov_y = 60.0;
    let size = (32, 32);
    preview
        .render(&gpu, &FrameInput::still(&scene, size))
        .unwrap();
    let rgba = readback::read_rgba8(&gpu, preview.output_texture().unwrap()).unwrap();
    let model = aktis_render::sky::SkyModel::new(&scene);
    let rig = aktis_render::camera::CameraRig::new(&scene.camera, IVec3::ZERO, size);
    let shown = |l: Vec3| -> [u8; 3] {
        let x = l.max(Vec3::ZERO);
        let t =
            (x * (2.51 * x + 0.03) / (x * (2.43 * x + 0.59) + 0.14)).clamp(Vec3::ZERO, Vec3::ONE);
        let s = |c: f32| {
            let v = if c <= 0.003_130_8 {
                c * 12.92
            } else {
                1.055 * c.powf(1.0 / 2.4) - 0.055
            };
            (v * 255.0).round() as u8
        };
        [s(t.x), s(t.y), s(t.z)]
    };
    for (x, y) in [(16, 16), (2, 3), (29, 28)] {
        let dir = rig.ray_dir(glam::Vec2::new(x as f32 + 0.5, y as f32 + 0.5));
        let want = shown(model.radiance(dir));
        let got = pixel(&rgba, size.0, x, y);
        assert!(
            near(got, want, 4),
            "pixel {x},{y}: {got:?} vs {want:?} (not the flat sky {:?})",
            [135, 184, 255]
        );
    }
}

#[test]
fn draws_the_cloud_layer_over_the_flat_sky() {
    let Some(gpu) = gpu() else { return };
    let mut preview = PreviewRenderer::new(&gpu);
    // A 2 × 1 map: column x 0–12 cloud, 12–24 clear, repeating; bottoms at y = 100.
    preview.set_cloud_map(
        &gpu,
        Some(std::sync::Arc::new(aktis_assets::CloudMap {
            size: (2, 1),
            cells: vec![255, 0],
        })),
    );
    let mut scene = Scene::default();
    assert_eq!(scene.sky.model, aktis_scene::SkyKind::Preetham);
    scene.clouds.enabled = true;
    scene.clouds.height = 100.0;
    scene.camera.pitch = -90.0; // straight up
    scene.camera.fov_y = 10.0;
    let size = (16, 16);
    let centre = |preview: &mut PreviewRenderer, scene: &Scene| {
        preview
            .render(&gpu, &FrameInput::still(scene, size))
            .unwrap();
        let rgba = readback::read_rgba8(&gpu, preview.output_texture().unwrap()).unwrap();
        pixel(&rgba, size.0, 8, 8)
    };
    let flat = [135, 184, 255];
    // Under the cloud: its underside (0.5 × 0.6 with the sun above) at alpha 0.8 over the sky.
    scene.camera.position = Vec3::new(6.0, 0.0, 6.0);
    let s = |c: f32| {
        let v = if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (v * 255.0).round() as u8
    };
    let lin = |c: u8| {
        let c = f32::from(c) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let want = flat.map(|c| s(lin(c) * 0.2 + 0.3 * 0.8));
    let under = centre(&mut preview, &scene);
    assert!(
        near(under, want, 3),
        "under the cloud {under:?}, want {want:?}"
    );
    // One column east: clear.
    scene.camera.position.x = 18.0;
    let clear = centre(&mut preview, &scene);
    assert!(near(clear, flat, 2), "between clouds {clear:?}");
    // Off: the flat sky everywhere.
    scene.camera.position.x = 6.0;
    scene.clouds.enabled = false;
    let off = centre(&mut preview, &scene);
    assert!(near(off, flat, 2), "clouds off {off:?}");
}

// ---- Water (M13) ----

/// `Pack::new` plus `minecraft:water` with a plain light-grey, translucent still texture.
fn water_pack() -> Pack {
    let pack = Pack::new();
    let write = |rel: &str, data: &str| {
        let p = pack.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    };
    write(
        "assets/minecraft/blockstates/water.json",
        r#"{"variants": {"": {"model": "block/water"}}}"#,
    );
    write(
        "assets/minecraft/models/block/water.json",
        r#"{"textures": {"particle": "block/water_still"}}"#,
    );
    let png = pack
        .0
        .join("assets/minecraft/textures/block/water_still.png");
    image::RgbaImage::from_pixel(16, 16, image::Rgba([200, 200, 200, 170]))
        .save(png)
        .unwrap();
    pack
}

fn water_mesh(
    pack: &Pack,
    base: IVec3,
    blocks: &[(&str, IVec3)],
) -> (aktis_render::mesh::WorldMesh, MeshAssets) {
    let mut stack = AssetStack::new();
    stack
        .push(AssetSource::ResourcePack(pack.0.clone()))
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

fn draw(
    gpu: &GpuContext,
    preview: &mut PreviewRenderer,
    scene: &Scene,
    size: (u32, u32),
) -> Vec<u8> {
    preview
        .render(gpu, &FrameInput::still(scene, size))
        .unwrap();
    readback::read_rgba8(gpu, preview.output_texture().unwrap()).unwrap()
}

#[test]
fn water_shows_from_below_in_the_custom_colour() {
    let Some(gpu) = gpu() else { return };
    let pack = water_pack();
    let base = IVec3::new(-3000, 64, 700);
    // A 7 × 7 pool two blocks deep with nothing around it; the camera in it, looking up.
    let blocks: Vec<(&str, IVec3)> = (-3..=3)
        .flat_map(|x| {
            (-3..=3).flat_map(move |z| (0..2).map(move |y| ("water", IVec3::new(x, y, z))))
        })
        .collect();
    let (mesh, assets) = water_mesh(&pack, base, &blocks);
    let mut preview = PreviewRenderer::new(&gpu);
    preview
        .upload_world(&gpu, &mesh, assets.textures())
        .unwrap();
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 0.8, 0.5);
    scene.camera.pitch = -90.0;
    scene.camera.fov_y = 30.0;
    let below = draw(&gpu, &mut preview, &scene, (32, 32));
    let c = pixel(&below, 32, 16, 16);
    eprintln!("surface from below: {c:?}");
    // Sky (135, 184, 255) blended with the water's tinted texture: no longer the plain sky.
    assert!(
        !near(c, [135, 184, 255], 6),
        "the surface shows from below: {c:?}"
    );
    assert!(c[2] > c[0], "blue water: {c:?}");

    scene.water.color_mode = aktis_scene::WaterColorMode::Custom;
    scene.water.color = Vec3::new(1.0, 0.0, 0.0);
    let red = pixel(&draw(&gpu, &mut preview, &scene, (32, 32)), 32, 16, 16);
    eprintln!("custom red from below: {red:?}");
    assert!(
        red[0] > c[0] && red[2] < c[2],
        "custom colour: {red:?} vs {c:?}"
    );

    // Waves shade the surface unevenly (seen from above, with the glint).
    scene.water = aktis_scene::Water::default();
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 6.0, 0.5);
    scene.camera.pitch = 90.0;
    scene.camera.fov_y = 60.0;
    let still = draw(&gpu, &mut preview, &scene, (32, 32));
    scene.water.waves = aktis_scene::WaveMode::Noise;
    scene.water.wave_height = 0.4;
    let wavy = draw(&gpu, &mut preview, &scene, (32, 32));
    let changed = still
        .chunks(4)
        .zip(wavy.chunks(4))
        .filter(|(a, b)| a != b)
        .count();
    eprintln!("waves change {changed} of 1024 pixels");
    assert!(changed > 100, "{changed}");
}

#[test]
fn the_preview_water_plane_reaches_the_horizon_outside_the_detail_area() {
    let Some(gpu) = gpu() else { return };
    let pack = water_pack();
    let base = IVec3::new(5000, 64, 5000);
    // A 5 × 5 stone floor whose top lies 0.89 blocks below the plane's surface.
    let blocks: Vec<(&str, IVec3)> = (-2..=2)
        .flat_map(|x| (-2..=2).map(move |z| ("stone", IVec3::new(x, 0, z))))
        .collect();
    let (mesh, assets) = water_mesh(&pack, base, &blocks);
    let mut preview = PreviewRenderer::new(&gpu);
    preview
        .upload_world(&gpu, &mesh, assets.textures())
        .unwrap();
    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 30.0, 0.5);
    scene.camera.pitch = 0.0;
    scene.camera.fov_y = 20.0;
    scene.water.plane.height = base.y as f32 + 1.0;
    let without = draw(&gpu, &mut preview, &scene, (32, 32));
    scene.water.plane.enabled = true;
    let with = draw(&gpu, &mut preview, &scene, (32, 32));
    for y in 0..32 {
        let (a, b) = (pixel(&with, 32, 16, y), pixel(&without, 32, 16, y));
        if y < 16 {
            assert_eq!(a, b, "row {y} is sky");
        } else {
            assert!(
                !near(a, [b[0], b[1], b[2]], 10),
                "row {y} is water: {a:?} vs {b:?}"
            );
        }
    }
    // Straight down onto the floor: outside only (the default) leaves it dry; everywhere
    // covers it.
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 6.0, 0.5);
    scene.camera.pitch = 90.0;
    scene.camera.fov_y = 10.0;
    let dry = pixel(&draw(&gpu, &mut preview, &scene, (32, 32)), 32, 16, 16);
    scene.water.plane.outside_only = false;
    let wet = pixel(&draw(&gpu, &mut preview, &scene, (32, 32)), 32, 16, 16);
    scene.water.plane.enabled = false;
    let none = pixel(&draw(&gpu, &mut preview, &scene, (32, 32)), 32, 16, 16);
    eprintln!("floor: dry {dry:?}, wet {wet:?}, no plane {none:?}");
    assert_eq!(dry, none);
    assert_ne!(wet, none);
}

// ---- Translucent sorting (M14 task 8) ----

/// `Pack::new` plus `minecraft:red_glass` and `minecraft:blue_glass`: full cubes with plain
/// half-transparent red and blue textures.
fn glass_pack() -> Pack {
    let pack = Pack::new();
    let write = |rel: &str, data: &str| {
        let p = pack.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    };
    for (name, rgb) in [("red_glass", [255, 0, 0]), ("blue_glass", [0, 0, 255])] {
        write(
            &format!("assets/minecraft/blockstates/{name}.json"),
            &format!(r#"{{"variants": {{"": {{"model": "block/{name}"}}}}}}"#),
        );
        write(
            &format!("assets/minecraft/models/block/{name}.json"),
            &format!(
                r##"{{"textures": {{"all": "block/{name}"}}, "elements": [{{"from": [0,0,0], "to": [16,16,16],
                "faces": {{"down": {{"texture": "#all"}}, "up": {{"texture": "#all"}},
                "north": {{"texture": "#all"}}, "south": {{"texture": "#all"}},
                "west": {{"texture": "#all"}}, "east": {{"texture": "#all"}}}}}}]}}"##
            ),
        );
        let png = pack
            .0
            .join(format!("assets/minecraft/textures/block/{name}.png"));
        image::RgbaImage::from_pixel(16, 16, image::Rgba([rgb[0], rgb[1], rgb[2], 128]))
            .save(png)
            .unwrap();
    }
    pack
}

#[test]
fn translucent_faces_blend_back_to_front_from_either_side() {
    let Some(gpu) = gpu() else { return };
    let pack = glass_pack();
    // Section-aligned, so `gap` 2 keeps both cubes in one section and 16 puts them in two.
    let base = IVec3::new(1600, 64, 1600);
    for gap in [2, 16] {
        let blocks = [
            ("red_glass", IVec3::ZERO),
            ("blue_glass", IVec3::new(0, 0, gap)),
        ];
        let (mesh, assets) = water_mesh(&pack, base, &blocks);
        let mut preview = PreviewRenderer::new(&gpu);
        preview
            .upload_world(&gpu, &mesh, assets.textures())
            .unwrap();
        let mut scene = Scene::default();
        scene.fog.density = 0.0;
        // A black background and the sun overhead: north and south faces shade alike.
        scene.sky.intensity = 0.0;
        scene.sun.altitude = 90.0;
        scene.camera.pitch = 0.0;
        scene.camera.fov_y = 10.0;
        // From the north (red in front), then from the south (blue in front).
        let mut seen = Vec::new();
        for (z, yaw) in [(-4.0, 0.0), (gap as f32 + 5.0, 180.0)] {
            scene.camera.position = base.as_vec3() + Vec3::new(0.5, 0.5, z);
            scene.camera.yaw = yaw;
            let c = pixel(&draw(&gpu, &mut preview, &scene, (16, 16)), 16, 8, 8);
            seen.push(c);
        }
        eprintln!(
            "gap {gap}: from the north {:?}, from the south {:?}",
            seen[0], seen[1]
        );
        assert!(
            seen[0][0] > seen[0][2],
            "red in front from the north: {:?}",
            seen[0]
        );
        assert!(
            seen[1][2] > seen[1][0],
            "blue in front from the south: {:?}",
            seen[1]
        );
    }
}

/// The clip box (M18 task 3): a block inside it draws, a block outside it doesn't.
#[test]
fn the_clip_box_hides_blocks_outside_it() {
    let Some(gpu) = gpu() else { return };
    let pack = Pack::new();
    let mut stack = AssetStack::new();
    stack
        .push(AssetSource::ResourcePack(pack.0.clone()))
        .unwrap();
    let base = IVec3::new(-3_000, 70, 4_000);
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

    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(0.5, 0.5, -2.5);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 0.0;
    scene.camera.fov_y = 70.0;
    let mut centre = |scene: &Scene| {
        preview
            .render(&gpu, &FrameInput::still(scene, (64, 64)))
            .unwrap();
        let rgba = readback::read_rgba8(&gpu, preview.output_texture().unwrap()).unwrap();
        pixel(&rgba, 64, 32, 32)
    };
    // A box of exactly the block keeps it.
    scene.clip = aktis_scene::Clip {
        enabled: true,
        min: base.as_vec3(),
        max: base.as_vec3(),
    };
    let kept = centre(&scene);
    assert!(near(kept, [184, 0, 0], 12), "kept {kept:?}");
    // One block further south: the cube is cut away and the sky shows.
    scene.clip.min.z += 1.0;
    scene.clip.max.z += 1.0;
    let cut = centre(&scene);
    assert!(near(cut, [135, 184, 255], 3), "cut {cut:?}");
    // Off: the box is ignored.
    scene.clip.enabled = false;
    assert_eq!(centre(&scene), kept);
}

/// A live reload (M22 task 5): rewriting only the changed chunks' ranges draws exactly what
/// a fresh upload of the new mesh draws, also when a chunk outgrows the pages' room.
#[test]
fn updating_changed_chunks_draws_like_a_fresh_upload() {
    use aktis_render::mesh::{mesh_chunks, mesh_entities};
    use std::collections::HashSet;
    let Some(gpu) = gpu() else { return };
    let pack = glass_pack();
    for (rel, data) in [
        (
            "assets/minecraft/blockstates/water.json",
            r#"{"variants": {"": {"model": "block/water"}}}"#,
        ),
        (
            "assets/minecraft/models/block/water.json",
            r#"{"textures": {"particle": "block/water_still"}}"#,
        ),
    ] {
        let p = pack.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    }
    image::RgbaImage::from_pixel(16, 16, image::Rgba([200, 200, 200, 170]))
        .save(
            pack.0
                .join("assets/minecraft/textures/block/water_still.png"),
        )
        .unwrap();
    let mut stack = AssetStack::new();
    stack
        .push(AssetSource::ResourcePack(pack.0.clone()))
        .unwrap();
    let base = IVec3::new(-32, 60, -32);
    let mut grid = BlockGrid::new(Selection::new(base, base + IVec3::new(63, 15, 63)));
    let id = |grid: &mut BlockGrid, name: &str| {
        grid.states_mut()
            .intern(BlockState::new(format!("minecraft:{name}")))
            .unwrap()
    };
    let [stone, red, blue, water] =
        ["stone", "red_glass", "blue_glass", "water"].map(|n| id(&mut grid, n));
    for x in 0..64 {
        for z in 0..64 {
            let p = base + IVec3::new(x, 0, z);
            grid.set(p, stone);
            if (x + z) % 7 == 0 {
                grid.set(p + IVec3::Y, if x % 2 == 0 { red } else { blue });
            }
            if (20..28).contains(&x) && (30..40).contains(&z) {
                grid.set(p + IVec3::Y, water);
            }
        }
    }
    let assets = MeshAssets::build(&stack, grid.states());
    let mut kept = mesh_world(&grid, &assets);
    let start = kept.clone();

    let mut scene = Scene::default();
    scene.camera.position = base.as_vec3() + Vec3::new(30.0, 14.0, -6.0);
    scene.camera.yaw = 20.0;
    scene.camera.pitch = 35.0;
    scene.camera.fov_y = 80.0;
    let mut partial = PreviewRenderer::new(&gpu);
    partial
        .upload_world(&gpu, &kept, assets.textures())
        .unwrap();
    let size = (128, 96);
    draw(&gpu, &mut partial, &scene, size);

    let mut failures = Vec::new();
    for step in 0..2 {
        // Step 0 makes small changes; step 1 fills a chunk with glass columns, more quads
        // than the pages' spare room (but see the vertex limit below).
        let changed: Vec<glam::IVec2> = if step == 0 {
            grid.set(base + IVec3::new(5, 0, 5), water);
            grid.set(base + IVec3::new(40, 1, 40), stone);
            grid.set(base + IVec3::new(41, 2, 40), red);
            vec![(base + 5).truncate_xz(), (base + 40).truncate_xz()]
        } else {
            for x in 16..32 {
                for z in 0..16 {
                    for y in 1..8 {
                        let glass = if (x + y + z) % 2 == 0 { red } else { blue };
                        grid.set(base + IVec3::new(x, y, z), glass);
                    }
                }
            }
            vec![(base + IVec3::new(16, 0, 0)).truncate_xz()]
        };
        let chunks: HashSet<glam::IVec2> = changed
            .iter()
            .flat_map(|c| {
                let c = glam::IVec2::new(c.x.div_euclid(16), c.y.div_euclid(16));
                (-1..=1).flat_map(move |dz| (-1..=1).map(move |dx| c + glam::IVec2::new(dx, dz)))
            })
            .collect();
        kept.replace_chunks(&chunks, mesh_chunks(&grid, &[], &assets, &chunks));
        partial.update_world(&gpu, &kept, &chunks);
        // macOS CI's virtual GPU keeps only 16 bits of a draw's base vertex, so there a page
        // with more vertices draws wrongly, in a fresh upload too.
        let translucent: usize = kept
            .sections
            .iter()
            .map(|s| s.translucent.vertices.len())
            .sum();
        assert!(translucent <= 1 << 16, "{translucent} vertices");

        let mut fresh_mesh = mesh_world(&grid, &assets);
        mesh_entities(&[], &assets, &mut fresh_mesh);
        let mut fresh = PreviewRenderer::new(&gpu);
        fresh
            .upload_world(&gpu, &fresh_mesh, assets.textures())
            .unwrap();
        assert_eq!(partial.stats().quads, fresh.stats().quads, "step {step}");
        assert_eq!(partial.stats().draws, fresh.stats().draws, "step {step}");
        for yaw in [20.0, 200.0] {
            scene.camera.yaw = yaw;
            let a = draw(&gpu, &mut partial, &scene, size);
            let b = draw(&gpu, &mut fresh, &scene, size);
            if a == b {
                continue;
            }
            // Narrow it down: save both images (CI keeps them), and compare other ways to
            // reach the same geometry with the fresh upload.
            let name = format!("chunk_update_step{step}_yaw{yaw}");
            save_failed(&format!("{name}_updated"), &a, size);
            save_failed(&format!("{name}_fresh"), &b, size);
            let all: HashSet<glam::IVec2> = kept.chunks().map(|(c, _)| c).collect();
            let mut report = vec![format!("step {step}, yaw {yaw}:")];
            let mut note = |what: &str, image: Vec<u8>| {
                let d = difference(&image, &b, size.0);
                report.push(format!("  {what} / fresh: {d}"));
            };
            note("updated", a);
            note("updated, redrawn", draw(&gpu, &mut partial, &scene, size));
            note("fresh, redrawn", draw(&gpu, &mut fresh, &scene, size));
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
            // Another size in between makes new colour and depth targets.
            draw(&gpu, &mut partial, &scene, (64, 48));
            note(
                "updated, new targets",
                draw(&gpu, &mut partial, &scene, size),
            );
            let mut other = PreviewRenderer::new(&gpu);
            other.upload_world(&gpu, &kept, assets.textures()).unwrap();
            note("updated mesh in full", draw(&gpu, &mut other, &scene, size));
            other.update_world(&gpu, &kept, &HashSet::new());
            note(
                "... draw list rebuilt",
                draw(&gpu, &mut other, &scene, size),
            );
            other.update_world(&gpu, &kept, &all);
            note(
                "... every chunk rewritten",
                draw(&gpu, &mut other, &scene, size),
            );
            let mut other = PreviewRenderer::new(&gpu);
            other.upload_world(&gpu, &start, assets.textures()).unwrap();
            other.update_world(&gpu, &kept, &all);
            note(
                "one update, never drawn before",
                draw(&gpu, &mut other, &scene, size),
            );
            partial.update_world(&gpu, &kept, &all);
            note(
                "updated, every chunk rewritten",
                draw(&gpu, &mut partial, &scene, size),
            );
            failures.push(report.join("\n"));
        }
        scene.camera.yaw = 20.0;
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Writes an image of a failed comparison to `target/tmp/<name>.png`, which CI uploads.
fn save_failed(name: &str, rgba: &[u8], (width, height): (u32, u32)) {
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.png"));
    if let Err(e) = image::save_buffer(&path, rgba, width, height, image::ColorType::Rgba8) {
        eprintln!("can't save {}: {e}", path.display());
    }
}

/// How two RGBA images differ: pixels, the largest channel difference and the area.
fn difference(a: &[u8], b: &[u8], width: u32) -> String {
    let (mut pixels, mut most) = (0, 0);
    let (mut min, mut max) = ((u32::MAX, u32::MAX), (0, 0));
    let (a, b) = (a.as_chunks::<4>().0, b.as_chunks::<4>().0);
    for (i, (p, q)) in a.iter().zip(b).enumerate() {
        let d = p.iter().zip(q).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
        if d > 0 {
            let (x, y) = (i as u32 % width, i as u32 / width);
            pixels += 1;
            most = most.max(d);
            min = (min.0.min(x), min.1.min(y));
            max = (max.0.max(x), max.1.max(y));
        }
    }
    if pixels == 0 {
        return "same".into();
    }
    format!("{pixels} pixels differ by up to {most}/255, in {min:?}..={max:?}")
}

trait TruncateXz {
    fn truncate_xz(self) -> glam::IVec2;
}

impl TruncateXz for IVec3 {
    fn truncate_xz(self) -> glam::IVec2 {
        glam::IVec2::new(self.x, self.z)
    }
}
