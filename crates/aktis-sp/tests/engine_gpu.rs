//! `ShaderPackEngine` through the `RenderEngine` trait (M5 task 10): a handmade pack whose
//! `final` writes `frameCounter`; checks the output, the warm-up count and that
//! `frameCounter` keeps counting across a reset. Skips without a GPU.

use std::collections::BTreeMap;

use aktis_render::{FrameInput, GpuContext, RenderEngine};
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
