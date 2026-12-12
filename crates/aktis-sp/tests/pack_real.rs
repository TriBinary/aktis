//! Opt-in test: a real shader pack renders a real world (M5 task 9). Needs
//! `AKTIS_TEST_CLIENT_JAR`, `AKTIS_TEST_WORLD`, `AKTIS_TEST_SHADERPACK` and a GPU; skips
//! otherwise. Uses the app's overview camera (40 blocks east, 30 up and 40 south of spawn,
//! looking at spawn) unless `AKTIS_TEST_CAMERA=x,y,z,yaw,pitch` is set; `AKTIS_TEST_RADIUS`
//! (default 4) is the chunk radius, `AKTIS_TEST_SUN=azimuth,altitude` moves the sun,
//! `AKTIS_TEST_FRAMES` (default 16) sets the warm-up frames. Renders 1280×720 and, with
//! `AKTIS_TEST_PNG_DIR`, saves `pack_real.png` (look at it: that's the check). Prints the
//! timings, the pack's errors and the unset uniforms. Run with `--release`.
//! `AKTIS_TEST_FAR` (default 0) adds far terrain out to that radius (M8 task 8): the pack is
//! compiled with `DISTANT_HORIZONS` and draws it with its `dh_*` programs.
//! `AKTIS_TEST_SP_OPTIONS=NAME=value,…` sets pack options (M24 task 1: coloured-light
//! options such as Complementary's `COLORED_LIGHTING=256`).

use std::path::Path;
use std::time::Instant;

use aktis_assets::{AssetSource, AssetStack, DEFAULT_MAX_TEXTURE_SIZE};
use aktis_render::GpuContext;
use aktis_render::mesh::{MeshAssets, mesh_entities, mesh_world};
use aktis_scene::{Camera, Scene};
use aktis_sp::atlas::Atlas;
use aktis_sp::runner::ShaderPackRenderer;
use aktis_sp::sky::CelestialTextures;
use aktis_sp::uniforms::FrameInputs;
use aktis_sp::{Environment, ShaderPack, geometry};
use aktis_world::{Dimension, Selection, World};
use glam::Vec3;

const SIZE: (u32, u32) = (1280, 720);

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

#[test]
fn shader_pack_renders_a_real_world() {
    let (Some(jar), Some(save), Some(pack_path)) = (
        env("AKTIS_TEST_CLIENT_JAR"),
        env("AKTIS_TEST_WORLD"),
        env("AKTIS_TEST_SHADERPACK"),
    ) else {
        eprintln!(
            "AKTIS_TEST_CLIENT_JAR / AKTIS_TEST_WORLD / AKTIS_TEST_SHADERPACK not set; skipping"
        );
        return;
    };
    let instance = wgpu::Instance::default();
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("pack_real"),
        required_limits: adapter.limits(),
        // Compute passes and images, as the app asks for them.
        required_features: adapter.features() & aktis_sp::OPTIONAL_FEATURES,
        ..Default::default()
    }))
    .expect("device");
    let gpu = GpuContext { device, queue };
    let radius = env("AKTIS_TEST_RADIUS")
        .and_then(|r| r.parse().ok())
        .unwrap_or(4);
    let frames: u32 = env("AKTIS_TEST_FRAMES")
        .and_then(|r| r.parse().ok())
        .unwrap_or(16);

    // World and geometry.
    let t = Instant::now();
    let world = World::open(&save).unwrap();
    let spawn = world.info().spawn.unwrap_or_default();
    let sel = Selection::around(spawn, radius, -64, 319);
    let (mut grid, _) = world.load(Dimension::Overworld, &sel, |_, _| {}).unwrap();
    let far_radius: i32 = env("AKTIS_TEST_FAR")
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
    let (entities, _) = world.load_entities(Dimension::Overworld, &sel).unwrap();
    let mut stack = AssetStack::new();
    stack.push(AssetSource::ClientJar(jar.into())).unwrap();
    let assets =
        MeshAssets::build_with_entities(&stack, grid.states(), &entities, DEFAULT_MAX_TEXTURE_SIZE);
    let mut mesh = mesh_world(&grid, &assets);
    mesh_entities(&entities, &assets, &mut mesh);
    let atlas = Atlas::from_array(
        assets.textures(),
        gpu.device.limits().max_texture_dimension_2d,
    )
    .unwrap();
    let t_world = t.elapsed();

    // Pack.
    let t = Instant::now();
    let env_ = Environment {
        distant_horizons: far.is_some(),
        ..Environment::default()
    };
    let mut pack = ShaderPack::open(Path::new(&pack_path), &env_).unwrap();
    if let Some(options) = env("AKTIS_TEST_SP_OPTIONS") {
        let values = options
            .split(',')
            .filter_map(|kv| kv.split_once('='))
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .collect();
        pack.set_option_values(&values);
        eprintln!("options: {:?}", pack.option_values());
    }
    let ids = pack.block_ids();
    let pack_mesh = geometry::build(&mesh, &grid, &atlas, &ids, &pack.entity_ids());
    let mut renderer = ShaderPackRenderer::new(&gpu, &pack).unwrap();
    renderer.upload_world(&gpu, &pack_mesh, &atlas);
    if let (Some(far), true) = (&far, renderer.has_dh_programs()) {
        let palette = aktis_render::lod::LodPalette::build_for(&assets, grid.states());
        let far_mesh = geometry::FarPackMesh::build(
            &aktis_render::lod::mesh_far(&far.with_detail_area(&grid), &palette),
            grid.states(),
            mesh.origin,
        );
        let sel = grid.selection();
        renderer.upload_far(
            &gpu,
            mesh.origin,
            &far_mesh,
            far_radius as f32 * 16.0,
            (sel.min, sel.max),
        );
        println!(
            "far terrain to radius {far_radius}: {:.1} MiB on the GPU",
            renderer.far_gpu_bytes() as f64 / 1048576.0
        );
    }
    renderer.set_celestial(&gpu, &CelestialTextures::load(&stack));
    let t_pack = t.elapsed();
    println!(
        "\n# {} on {} (radius {radius}): world {t_world:?}, pack build {t_pack:?}, {} programs",
        pack.name(),
        world.info().name,
        renderer.program_names().len()
    );
    for e in renderer.errors() {
        println!("- {e}");
    }

    // Camera and sun.
    let target = spawn.as_vec3();
    let eye = target + Vec3::new(40.0, 30.0, 40.0);
    let dir = (target - eye).normalize();
    let mut camera = Camera {
        position: eye,
        yaw: (-dir.x).atan2(dir.z).to_degrees(),
        pitch: (-dir.y).asin().to_degrees(),
        ..Camera::default()
    };
    if let Some(c) = env("AKTIS_TEST_CAMERA") {
        let v: Vec<f32> = c.split(',').map(|x| x.trim().parse().unwrap()).collect();
        camera.position = Vec3::new(v[0], v[1], v[2]);
        camera.yaw = v[3];
        camera.pitch = v[4];
    }
    let mut scene = Scene {
        camera,
        ..Scene::default()
    };
    if let Some(s) = env("AKTIS_TEST_SUN") {
        let v: Vec<f32> = s.split(',').map(|x| x.trim().parse().unwrap()).collect();
        scene.sun.azimuth = v[0];
        scene.sun.altitude = v[1];
    }
    let eye_block = scene.camera.position.floor().as_ivec3();
    let eye_in_water = grid.state(eye_block).name == "minecraft:water";

    // Warm-up frames, then the image.
    let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let t = Instant::now();
    for f in 0..frames {
        renderer
            .render(
                &gpu,
                &FrameInputs {
                    scene: &scene,
                    resolution: SIZE,
                    frame_counter: f,
                    frame_time_counter: 0.0,
                    frame_time: 1.0 / 60.0,
                    previous_camera: None,
                    render_distance: (radius as f32 + 0.5) * 16.0,
                    eye_light: grid.light(eye_block),
                    eye_in_water,
                    atlas_size: renderer.atlas_size(),
                    shadow_distance: renderer.shadow_distance(),
                    shadow_interval: renderer.shadow_interval(),
                    far_distance: renderer.far_distance(),
                    // As the engine: the distance to the detail area's nearest edge.
                    far_uniform: far.as_ref().map(|_| {
                        let p = scene.camera.position;
                        let (lo, hi) = (sel.min.as_vec3(), sel.max.as_vec3() + Vec3::ONE);
                        (p.x - lo.x)
                            .min(hi.x - p.x)
                            .min(p.z - lo.z)
                            .min(hi.z - p.z)
                            .max(0.0)
                    }),
                    biome: None,
                },
            )
            .unwrap();
    }
    let pixels = aktis_render::readback::read_rgba8(&gpu, renderer.output().unwrap()).unwrap();
    let t_frames = t.elapsed();
    assert!(
        pollster::block_on(scope.pop()).is_none(),
        "wgpu validation error"
    );
    println!(
        "{frames} frames at {}×{} in {t_frames:?} ({:.1} ms per frame)",
        SIZE.0,
        SIZE.1,
        t_frames.as_secs_f64() * 1000.0 / f64::from(frames)
    );
    if let Some(dir) = env("AKTIS_TEST_PNG_DIR") {
        let path = Path::new(&dir).join("pack_real.png");
        aktis_render::export::write_png(&path, SIZE.0, SIZE.1, &pixels).unwrap();
        println!("saved {}", path.display());
    }
    // Not a black or single-colour image.
    let first = &pixels[..4];
    assert!(
        pixels.chunks(4).any(|p| p != first),
        "the image is one colour"
    );
}
