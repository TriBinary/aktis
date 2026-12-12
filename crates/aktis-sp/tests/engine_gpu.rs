//! `ShaderPackEngine` through the `RenderEngine` trait (M5 task 10): a handmade pack whose
//! `final` writes `frameCounter`; checks the output, the warm-up count and that
//! `frameCounter` keeps counting across a reset. M7 task 4: a pack that writes the frame
//! clock (`frameTimeCounter`, `frameTime`) and the previous-frame camera into pixels.
//! Skips without a GPU.

use std::collections::BTreeMap;

use aktis_render::{FrameClock, FrameInput, GpuContext, RenderEngine};
use aktis_scene::Scene;
use aktis_sp::runner::ShaderPackRenderer;
use aktis_sp::{Environment, ShaderPack, ShaderPackEngine};

const PACK: &[(&str, &str)] = &[
    (
        "final.vsh",
        "#version 120\nvarying vec2 texcoord;\nvoid main() { gl_Position = ftransform(); texcoord = gl_MultiTexCoord0.xy; }\n",
    ),
    (
        "final.fsh",
        "#version 120\nuniform int frameCounter;\nvarying vec2 texcoord;\n\
         void main() { gl_FragColor = vec4(float(frameCounter) / 255.0, 0.5, 0.0, 1.0); }\n",
    ),
];

fn gpu() -> Option<GpuContext> {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
    // Software adapters (WARP on Windows CI, llvmpipe) count as "no GPU": they are too
    // slow for these tests and WARP has crashed under them. `shaders_compile_on_any_adapter`
    // in `aktis-pt/tests/pt_gpu.rs` still compiles the shaders there.
    if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
        eprintln!("software adapter ({}); skipping", adapter.get_info().name);
        return None;
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("engine test"),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .ok()?;
    Some(GpuContext { device, queue })
}

#[test]
fn engine_renders_and_warms_up() {
    let Some(gpu) = gpu() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let files: BTreeMap<String, Vec<u8>> = PACK
        .iter()
        .map(|(p, s)| (p.to_string(), s.as_bytes().to_vec()))
        .collect();
    let pack = ShaderPack::from_files("engine".into(), files, &Environment::default());
    let mut engine = ShaderPackEngine::default();
    engine.set_warm_up_frames(3);
    let scene = Scene::default();
    let input = FrameInput {
        scene: &scene,
        resolution: (8, 4),
        clock: aktis_render::FrameClock::STILL,
        shutter: &[],
    };
    assert!(engine.render(&gpu, &input).is_err(), "no renderer yet");
    // Built on another thread, as the app does.
    let renderer = std::thread::scope(|s| {
        s.spawn(|| ShaderPackRenderer::new(&gpu, &pack).unwrap())
            .join()
            .unwrap()
    });
    assert!(renderer.errors().is_empty(), "{:?}", renderer.errors());
    engine.set_renderer(Some(renderer));
    for frame in 0..3 {
        assert!(!engine.warm_up().unwrap().is_done());
        engine.render(&gpu, &input).unwrap();
        let out = engine.output().expect("output");
        assert_eq!(out.size, (8, 4));
        let px = aktis_render::readback::read_rgba8(&gpu, &out.texture).unwrap();
        assert_eq!(px[0], frame, "frameCounter");
        assert_eq!(px[1], 128);
    }
    assert!(engine.warm_up().unwrap().is_done());
    let generation = engine.output().unwrap().generation;
    // A new view: the warm-up starts over, frameCounter keeps counting.
    engine.reset();
    assert_eq!(engine.warm_up().unwrap().samples, 0);
    engine.render(&gpu, &input).unwrap();
    let out = engine.output().unwrap();
    let px = aktis_render::readback::read_rgba8(&gpu, &out.texture).unwrap();
    assert_eq!(px[0], 3);
    assert_eq!(out.generation, generation, "same size, same texture");
    // A new size recreates the output.
    engine
        .render(
            &gpu,
            &FrameInput {
                scene: &scene,
                resolution: (6, 6),
                clock: aktis_render::FrameClock::STILL,
                shutter: &[],
            },
        )
        .unwrap();
    let out = engine.output().unwrap();
    assert_eq!(out.size, (6, 6));
    assert_ne!(out.generation, generation);
}

#[test]
fn too_many_textures_skip_the_program_instead_of_panicking() {
    // wgpu's default limits: 16 sampled textures per stage (some Windows/Vulkan devices
    // stop there). Samplers are shared (M6 task 1), so only the texture count can overflow.
    let gpu = (|| {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
        // Software adapters count as "no GPU", as in `gpu()`.
        if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
            return None;
        }
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("default-limits test"),
            required_limits: wgpu::Limits::default(),
            ..Default::default()
        }))
        .ok()?;
        Some(GpuContext { device, queue })
    })();
    let Some(gpu) = gpu else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let limit = gpu.device.limits().max_sampled_textures_per_shader_stage as usize;
    // Buffers and depth textures a final pass may read: 19 names, above 16.
    let names: Vec<String> = (0..16)
        .map(|i| format!("colortex{i}"))
        .chain((0..3).map(|i| format!("depthtex{i}")))
        .collect();
    assert!(names.len() > limit, "default limits allow {limit} textures");
    let decls: String = names
        .iter()
        .map(|n| format!("uniform sampler2D {n};\n"))
        .collect();
    let sum: String = names
        .iter()
        .map(|n| format!(" + texture2D({n}, texcoord)"))
        .collect();
    let fsh = format!(
        "#version 120\n{decls}varying vec2 texcoord;\nvoid main() {{ gl_FragColor = vec4(0.0){sum}; }}\n"
    );
    let files: BTreeMap<String, Vec<u8>> = [
        ("final.vsh".to_owned(), PACK[0].1.as_bytes().to_vec()),
        ("final.fsh".to_owned(), fsh.into_bytes()),
    ]
    .into();
    let pack = ShaderPack::from_files("textures".into(), files, &Environment::default());
    let renderer = ShaderPackRenderer::new(&gpu, &pack).unwrap();
    assert!(renderer.program_names().is_empty());
    assert!(
        renderer
            .errors()
            .iter()
            .any(|e| e.contains("19 textures") && e.contains("per stage")),
        "{:?}",
        renderer.errors()
    );
}

/// Left half: `frameTimeCounter / 4`, `frameTime × 8`, camera movement since the previous
/// frame / 8. Right half: how far the view direction turned (`gbufferModelView` vs
/// `gbufferPreviousModelView`).
const CLOCK_FSH: &str = "#version 120\n\
uniform float frameTimeCounter;\nuniform float frameTime;\n\
uniform vec3 cameraPosition;\nuniform vec3 previousCameraPosition;\n\
uniform mat4 gbufferModelView;\nuniform mat4 gbufferPreviousModelView;\n\
varying vec2 texcoord;\n\
void main() {\n\
  if (texcoord.x < 0.5) {\n\
    gl_FragColor = vec4(frameTimeCounter / 4.0, frameTime * 8.0,\n\
                        length(cameraPosition - previousCameraPosition) / 8.0, 1.0);\n\
  } else {\n\
    gl_FragColor = vec4(length(gbufferModelView[2].xyz - gbufferPreviousModelView[2].xyz), 0.0, 0.0, 1.0);\n\
  }\n\
}\n";

#[test]
fn frame_clock_drives_time_and_previous_matrices() {
    let Some(gpu) = gpu() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let files: BTreeMap<String, Vec<u8>> = [
        ("final.vsh".to_owned(), PACK[0].1.as_bytes().to_vec()),
        ("final.fsh".to_owned(), CLOCK_FSH.as_bytes().to_vec()),
    ]
    .into();
    let pack = ShaderPack::from_files("clock".into(), files, &Environment::default());
    let renderer = ShaderPackRenderer::new(&gpu, &pack).unwrap();
    assert!(renderer.errors().is_empty(), "{:?}", renderer.errors());
    let mut engine = ShaderPackEngine::default();
    engine.set_renderer(Some(renderer));

    let mut scene = Scene::default();
    scene.camera.position = glam::Vec3::new(0.0, 80.0, 0.0);
    scene.camera.yaw = 0.0;
    let frame = |engine: &mut ShaderPackEngine, scene: &Scene, clock: FrameClock| {
        engine
            .render(
                &gpu,
                &FrameInput {
                    scene,
                    resolution: (8, 2),
                    clock,
                    shutter: &[],
                },
            )
            .unwrap();
        let px =
            aktis_render::readback::read_rgba8(&gpu, &engine.output().unwrap().texture).unwrap();
        // (time, frameTime, moved, turned)
        (px[0], px[1], px[2], px[4 * 6])
    };
    let near = |a: u8, b: u8| (i32::from(a) - i32::from(b)).abs() <= 1;

    // A still: time 0, 1/60 s per frame, previous = this frame.
    let (t, dt, moved, turned) = frame(&mut engine, &scene, FrameClock::STILL);
    assert!(
        t == 0 && near(dt, 34) && moved == 0 && turned == 0,
        "still: {t} {dt} {moved} {turned}"
    );

    // Frame 0 of a 30 fps animation: no previous frame yet.
    let (t, dt, moved, turned) = frame(&mut engine, &scene, FrameClock::animation(0, 30));
    assert!(
        t == 0 && near(dt, 68) && moved == 0 && turned == 0,
        "frame 0: {t} {dt} {moved} {turned}"
    );

    // Frame 1 moved 2 blocks and turned 30°: the previous camera is frame 0's.
    scene.camera.position.x += 2.0;
    scene.camera.yaw = 30.0;
    let (t, dt, moved, turned) = frame(&mut engine, &scene, FrameClock::animation(1, 30));
    assert!(near(t, 2), "frameTimeCounter 1/30 s: {t}");
    assert!(near(dt, 68) && near(moved, 64), "frame 1: {dt} {moved}");
    // |Δ view z| for a 30° turn = 2 sin 15° ≈ 0.518 → 132.
    assert!(near(turned, 132), "turned {turned}");

    // A jump (frame 3 after 1): previous = this frame again.
    scene.camera.position.x += 4.0;
    let (_, _, moved, turned) = frame(&mut engine, &scene, FrameClock::animation(3, 30));
    assert!(moved == 0 && turned == 0, "jump: {moved} {turned}");
    // Rendering frame 3 again (as the warm-up does) doesn't count as moving either.
    let (_, _, moved, _) = frame(&mut engine, &scene, FrameClock::animation(3, 30));
    assert_eq!(moved, 0);
    // Frame 4 follows 3: moved 4 blocks.
    scene.camera.position.x += 4.0;
    let (_, _, moved, _) = frame(&mut engine, &scene, FrameClock::animation(4, 30));
    assert!(near(moved, 128), "frame 4: {moved}");

    // frameTimeCounter wraps after an hour, as in the game: 3601 s reads 1 s.
    let (t, _, _, _) = frame(&mut engine, &scene, FrameClock::animation(3601 * 30, 30));
    assert!(near(t, 64), "wrapped: {t}");
}

/// Props (M17 task 4, ADR 0037): the engine meshes the scene's props with its prop source
/// and draws them with `gbuffers_entities` (M19 task 5); moving the prop away leaves the
/// sky.
#[test]
fn props_are_drawn_as_entities() {
    use aktis_render::mesh::{MeshAssets, PropSource, mesh_world};
    use aktis_scene::{Prop, PropKind};
    use aktis_sp::atlas::Atlas;
    use aktis_sp::block_ids::BlockIdMap;
    use aktis_world::{BlockGrid, Selection};
    use glam::{IVec3, Vec3};
    use std::sync::Arc;
    let Some(gpu) = gpu() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    const VSH: &str = "#version 120\nvarying vec2 texcoord;\nvarying vec4 glcolor;\n\
         void main() { gl_Position = ftransform(); texcoord = (gl_TextureMatrix[0] * gl_MultiTexCoord0).xy; glcolor = gl_Color; }\n";
    const FSH: &str = "#version 120\nuniform sampler2D texture;\nvarying vec2 texcoord;\nvarying vec4 glcolor;\n\
         void main() {\n    /* DRAWBUFFERS:0 */\n    gl_FragData[0] = texture2D(texture, texcoord) * glcolor;\n}\n";
    let files: BTreeMap<String, Vec<u8>> = [
        ("gbuffers_terrain.vsh", VSH),
        ("gbuffers_terrain.fsh", FSH),
        ("gbuffers_entities.vsh", VSH),
        ("gbuffers_entities.fsh", FSH),
        (
            "final.vsh",
            "#version 120\nvarying vec2 texcoord;\nvoid main() { gl_Position = ftransform(); texcoord = gl_MultiTexCoord0.xy; }\n",
        ),
        (
            "final.fsh",
            "#version 120\nuniform sampler2D colortex0;\nvarying vec2 texcoord;\n\
             void main() { gl_FragColor = texture2D(colortex0, texcoord); }\n",
        ),
    ]
    .iter()
    .map(|(p, s)| (p.to_string(), s.as_bytes().to_vec()))
    .collect();
    let pack = ShaderPack::from_files("props".into(), files, &Environment::default());

    // An empty world; the prop's blue skin is in the texture array.
    let grid = Arc::new(BlockGrid::new(Selection::new(
        IVec3::splat(-16),
        IVec3::splat(15),
    )));
    let mut skins = aktis_assets::Skins::new();
    let mut blue = aktis_assets::RgbaImage::new(64, 64);
    for y in 0..64 {
        for x in 0..64 {
            blue.set(x, y, [0, 0, 255, 255]);
        }
    }
    skins.insert_prop_skin("skins/blue.png", blue);
    let stack = aktis_assets::AssetStack::new();
    let assets = Arc::new(MeshAssets::build_for_grid(&stack, &grid, &[], &skins, 64));
    let mesh = mesh_world(&grid, &assets);
    let atlas = Atlas::from_array(assets.textures(), 8192).unwrap();
    let pack_mesh = aktis_sp::geometry::build(
        &mesh,
        &grid,
        &atlas,
        &BlockIdMap::default(),
        &Default::default(),
    );
    let mut renderer = ShaderPackRenderer::new(&gpu, &pack).unwrap();
    assert!(renderer.errors().is_empty(), "{:?}", renderer.errors());
    renderer.upload_world(&gpu, &pack_mesh, &atlas);
    let mut engine = ShaderPackEngine::default();
    engine.set_renderer(Some(renderer));
    engine.set_world(Some(Arc::clone(&grid)), 32.0);
    engine.set_prop_source(Some(PropSource::new(assets, mesh.origin)));

    let mut scene = Scene::default();
    let mut prop = Prop::new(PropKind::Player, "P", Vec3::new(0.5, 0.0, 3.0));
    prop.skin = "skins/blue.png".into();
    scene.props = vec![prop];
    scene.camera.position = Vec3::new(0.5, 1.2, 0.0);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 0.0;
    let centre = |engine: &mut ShaderPackEngine, scene: &Scene| {
        let input = FrameInput {
            scene,
            resolution: (32, 32),
            clock: FrameClock::STILL,
            shutter: &[],
        };
        engine.render(&gpu, &input).unwrap();
        let out = engine.output().unwrap();
        let px = aktis_render::readback::read_rgba8(&gpu, &out.texture).unwrap();
        let i = (16 * 32 + 16) * 4;
        [px[i], px[i + 1], px[i + 2]]
    };
    let c = centre(&mut engine, &scene);
    assert!(
        c[2] > 60 && c[0] < 10 && c[1] < 10,
        "centre {c:?} is the blue prop"
    );
    scene.props[0].position.x += 10.0;
    let c = centre(&mut engine, &scene);
    assert!(c[2] < 60 || c[0] > 10, "centre {c:?} no longer the prop");
}
