//! Shader-pack census: every program of a real pack's overworld through the compiler
//! (`aktis_sp::ProgramCompiler`: preprocess → patch → glslang → naga) and on to MSL and
//! HLSL, plus a GPU test and a listing of what the loader reads.
//!
//! Skipped unless `AKTIS_TEST_SHADERPACK` points at a pack (`.zip` or a folder holding
//! `shaders/`). Packs are never committed (their licences forbid it), so this only runs on
//! a developer machine:
//!
//! ```sh
//! AKTIS_TEST_SHADERPACK=path/to/BSL.zip cargo test --release -p aktis-sp --test pack_census -- --nocapture
//! ```
//!
//! `AKTIS_TEST_SP_OPTIONS=NAME=value,…` sets option values first.
//!
//! `AKTIS_TEST_SP_DUMP=<dir>` writes each stage's patched GLSL there
//! (`<program>.<ext>.glsl`, also for stages that fail).
//!
//! The census never fails on shader errors: it reports them (the M5 task 1 spike modes are
//! written up in `docs/subsystems/shader-packs.md`). `terrain_pipeline_on_gpu` fails if
//! `gbuffers_terrain` stops compiling or can't become a wgpu pipeline. `pack_listing`
//! prints dimensions, programs, options and properties.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use aktis_sp::programs::{ProgramKind, Stage};
use aktis_sp::{CompileError, Environment, ProgramCompiler, ShaderPack};

fn open_pack() -> Option<ShaderPack> {
    let Ok(path) = std::env::var("AKTIS_TEST_SHADERPACK") else {
        eprintln!("AKTIS_TEST_SHADERPACK not set; skipping");
        return None;
    };
    let mut pack =
        ShaderPack::open(Path::new(&path), &Environment::default()).expect("open shader pack");
    // `AKTIS_TEST_SP_OPTIONS=A=true,B=2` sets option values (M19 task 2).
    if let Ok(list) = std::env::var("AKTIS_TEST_SP_OPTIONS") {
        let values: aktis_sp::OptionValues = list
            .split(',')
            .filter_map(|kv| kv.split_once('='))
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .collect();
        pack.set_option_values(&values);
        println!("options: {:?}", pack.option_values());
    }
    Some(pack)
}

/// MSL and HLSL from a validated module; the first error, if any.
fn backends(
    module: &naga::Module,
    info: &naga::valid::ModuleInfo,
    stage: Stage,
) -> Result<(), String> {
    let stage = match stage {
        Stage::Fragment => naga::ShaderStage::Fragment,
        Stage::Compute => naga::ShaderStage::Compute,
        _ => naga::ShaderStage::Vertex,
    };
    // Overrides (the shadow-compare filter, ADR 0017) get their values first, as wgpu does
    // when it makes the pipeline; the filter on, the larger case.
    let mut constants = naga::back::PipelineConstants::default();
    if module
        .overrides
        .iter()
        .any(|(_, o)| o.id == Some(aktis_sp::compile::SHADOW_FILTER_CONSTANT))
    {
        constants.insert(aktis_sp::compile::SHADOW_FILTER_CONSTANT.to_string(), 1.0);
    }
    let (module, info) =
        naga::back::pipeline_constants::process_overrides(module, info, None, &constants)
            .map_err(|e| format!("overrides: {e}"))?;
    let (module, info) = (module.as_ref(), info.as_ref());
    let ep = Some((stage, "main".to_string()));
    let msl = naga::back::msl::PipelineOptions {
        entry_point: ep.clone(),
        ..Default::default()
    };
    naga::back::msl::write_string(module, info, &naga::back::msl::Options::default(), &msl)
        .map_err(|e| format!("MSL: {e}"))?;
    let mut hlsl = String::new();
    let opts = naga::back::hlsl::Options::default();
    let pipe = naga::back::hlsl::PipelineOptions { entry_point: ep };
    naga::back::hlsl::Writer::new(&mut hlsl, &opts, &pipe)
        .write(module, info, None)
        .map_err(|e| format!("HLSL: {e}"))?;
    Ok(())
}

/// First line of an error, shortened (for the table).
fn short(e: &str) -> String {
    let line = e
        .lines()
        .find(|l| l.contains(": error:") || l.contains("error: "))
        .unwrap_or_else(|| e.lines().next().unwrap_or_default());
    line.trim().replace('|', "\\|").chars().take(200).collect()
}

#[test]
fn shader_pack_census() {
    let Some(pack) = open_pack() else { return };
    let dump = std::env::var_os("AKTIS_TEST_SP_DUMP").map(PathBuf::from);
    let compiler = ProgramCompiler::new().expect("compiler");
    let set = pack.programs("minecraft:overworld");
    println!("\n# Census: {} ({}/)\n", pack.name(), set.folder);
    println!(
        "| Program | Enabled | Result | Uniforms | Textures (used / declared) | Varyings | Draw buffers |"
    );
    println!("|---|---|---|---|---|---|---|");
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut failures: BTreeMap<String, usize> = BTreeMap::new();
    let start = std::time::Instant::now();
    // Drawable programs, then compute programs (M19 task 2).
    for (name, program) in set.programs.iter().chain(&set.computes) {
        if program.kind == ProgramKind::Other || !(program.is_graphics() || program.is_compute()) {
            continue;
        }
        let enabled = !set.disabled.contains(name);
        let result = compiler.compile(&pack, program);
        let (status, detail) = match &result {
            Ok(p) => {
                let mut status = "ok";
                let mut detail = String::new();
                for s in &p.stages {
                    if let Some(dir) = &dump {
                        std::fs::create_dir_all(dir).expect("dump dir");
                        let file = dir.join(format!("{name}.{}.glsl", s.stage.extension()));
                        std::fs::write(file, &s.glsl).expect("dump");
                    }
                    if let Err(e) = backends(&s.module, &s.info, s.stage) {
                        status = "backend";
                        detail = e;
                    }
                }
                (status, detail)
            }
            Err(e) => {
                let kind = match e {
                    CompileError::Preprocess { .. } => "preprocess",
                    CompileError::Patch { .. } => "patch",
                    CompileError::Layout { .. } => "layout",
                    CompileError::Glslang { .. } => "glslang",
                    CompileError::Naga { .. } => "naga",
                    CompileError::Unsupported { .. } => "unsupported",
                    CompileError::Init(_) => "init",
                    CompileError::MissingFeatures(_) => "features",
                };
                (kind, short(&e.to_string()))
            }
        };
        *counts.entry(status).or_default() += 1;
        if status != "ok" {
            *failures.entry(format!("{status}: {detail}")).or_default() += 1;
        }
        let (u, t, v, d) = match &result {
            Ok(p) => (
                p.layout.uniforms.len().to_string(),
                format!(
                    "{} / {}",
                    p.layout.textures.len(),
                    p.layout.textures.len() + p.layout.unused_textures.len()
                ),
                p.layout.varyings.len().to_string(),
                format!("{:?}", p.draw_buffers.as_deref().unwrap_or_default()),
            ),
            Err(_) => Default::default(),
        };
        let shown = if status == "ok" {
            "ok".to_string()
        } else {
            format!("{status}: {detail}")
        };
        println!(
            "| {name} | {} | {shown} | {u} | {t} | {v} | {d} |",
            if enabled { "yes" } else { "no" }
        );
    }
    println!(
        "\nResults: {counts:?} in {:.0} ms (preprocess to HLSL, all programs)",
        start.elapsed().as_secs_f64() * 1000.0
    );
    for (f, n) in &failures {
        println!("- {n} × {f}");
    }
}

/// Vertex format for an input of a given GLSL type (as the layout reports it).
fn vertex_format(ty: &str) -> wgpu::VertexFormat {
    use wgpu::VertexFormat as F;
    match ty {
        "float" => F::Float32,
        "vec2" => F::Float32x2,
        "vec3" => F::Float32x3,
        "vec4" => F::Float32x4,
        "int" => F::Sint32,
        "ivec2" => F::Sint32x2,
        "ivec3" => F::Sint32x3,
        "ivec4" => F::Sint32x4,
        "uint" => F::Uint32,
        "uvec2" => F::Uint32x2,
        other => panic!("unexpected vertex input type {other}"),
    }
}

/// End to end on the real GPU: the pack's `gbuffers_terrain`, compiled by
/// `ProgramCompiler`, becomes a wgpu render pipeline with an automatic layout under wgpu's
/// *default* limits, so the backend (MSL on Metal) compiles it. Skipped without a pack or
/// without an adapter.
#[test]
fn terrain_pipeline_on_gpu() {
    let Some(pack) = open_pack() else { return };
    let compiler = ProgramCompiler::new().expect("compiler");
    let set = pack.programs("minecraft:overworld");
    let source = set.resolve("gbuffers_terrain").expect("a terrain program");
    let program = compiler
        .compile(&pack, source)
        .expect("gbuffers_terrain compiles");
    let l = &program.layout;
    eprintln!(
        "{}: {} uniforms ({} bytes), {} textures, {} varyings, inputs {:?}, outputs {:?}, draw buffers {:?}",
        program.name,
        l.uniforms.len(),
        l.uniform_block_size,
        l.textures.len(),
        l.varyings.len(),
        l.vertex_inputs
            .iter()
            .map(|v| (v.name.as_str(), v.location))
            .collect::<Vec<_>>(),
        l.fragment_outputs,
        program.draw_buffers
    );

    let instance = wgpu::Instance::default();
    let Ok(adapter) =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
    else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    eprintln!("adapter: {:?}", adapter.get_info().backend);
    let (device, _queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("aktis census device"),
        required_limits: wgpu::Limits::default(),
        ..Default::default()
    }))
    .expect("device");

    let mut attributes = Vec::new();
    let mut offset = 0;
    for v in &l.vertex_inputs {
        let format = vertex_format(&v.ty);
        attributes.push(wgpu::VertexAttribute {
            format,
            offset,
            shader_location: v.location,
        });
        offset += format.size();
    }
    let max = l
        .fragment_outputs
        .iter()
        .copied()
        .max()
        .map_or(0, |m| m as usize + 1);
    let mut targets = vec![None; max];
    for o in &l.fragment_outputs {
        targets[*o as usize] = Some(wgpu::ColorTargetState::from(
            wgpu::TextureFormat::Rgba16Float,
        ));
    }

    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = |stage: Stage| {
        let s = program.stage(stage).expect("stage");
        device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(&s.path),
            source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(s.module.clone())),
        })
    };
    let vs_module = module(Stage::Vertex);
    let fs_module = module(Stage::Fragment);
    let start = std::time::Instant::now();
    let _pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("gbuffers_terrain"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &vs_module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: offset.max(4),
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &attributes,
            })],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &fs_module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            targets: &targets,
        }),
        multiview_mask: None,
        cache: None,
    });
    let error = pollster::block_on(scope.pop());
    eprintln!(
        "pipeline created in {:.1} ms",
        start.elapsed().as_secs_f64() * 1000.0
    );
    assert!(error.is_none(), "pipeline error: {error:?}");
}

/// What the loader makes of the pack (M5 task 2): dimensions, the overworld's programs
/// (enabled, fallbacks), options and the properties Aktis reads.
#[test]
fn pack_listing() {
    let Ok(path) = std::env::var("AKTIS_TEST_SHADERPACK") else {
        eprintln!("AKTIS_TEST_SHADERPACK not set; skipping");
        return;
    };
    let start = std::time::Instant::now();
    let pack = ShaderPack::open(Path::new(&path), &Environment::default()).expect("open pack");
    let elapsed = start.elapsed();
    println!(
        "\n# {}: {} files, opened in {:.1} ms",
        pack.name(),
        pack.files().count(),
        elapsed.as_secs_f64() * 1000.0
    );
    println!("dimensions: {:?}", pack.dimensions());

    let set = pack.programs("minecraft:overworld");
    println!(
        "\n## Programs in {}/ ({} found)",
        set.folder,
        set.programs.len()
    );
    println!("disabled at default options: {:?}", set.disabled);
    for (name, _) in aktis_sp::programs::PROGRAMS {
        let shown = match set.resolve(name) {
            Some(p) if p.name == *name => "itself".to_string(),
            Some(p) => format!("→ {}", p.name),
            None => "not drawn".to_string(),
        };
        println!("- {name}: {shown}");
    }
    for group in aktis_sp::programs::PASS_GROUPS {
        let passes: Vec<_> = set.passes(group).iter().map(|p| p.name.as_str()).collect();
        if !passes.is_empty() {
            println!("- {group} passes: {passes:?}");
        }
        let computes: Vec<String> = set
            .pass_indices(group)
            .into_iter()
            .flat_map(|i| set.computes_for(&aktis_sp::programs::pass_name(group, i)))
            .map(|p| p.name.clone())
            .collect();
        if !computes.is_empty() {
            println!("- {group} compute programs: {computes:?}");
        }
    }
    let other: Vec<_> = set
        .programs
        .values()
        .filter(|p| p.kind == aktis_sp::programs::ProgramKind::Other)
        .map(|p| p.name.as_str())
        .collect();
    println!("- unknown programs (ignored): {other:?}");

    let o = pack.options();
    println!(
        "\n## Options: {} on/off, {} values, {} ambiguous {:?}",
        o.booleans.len(),
        o.values.len(),
        o.ambiguous.len(),
        o.ambiguous
    );
    let on: Vec<_> = o
        .booleans
        .values()
        .filter(|b| b.default)
        .map(|b| b.name.as_str())
        .collect();
    println!("on by default: {on:?}");
    for name in ["shadowMapResolution", "shadowDistance", "sunPathRotation"] {
        if let Some(v) = o.values.get(name) {
            println!("{name} = {} (of {:?})", v.default, v.allowed);
        }
    }

    let p = pack.properties();
    println!(
        "\n## Properties: {} entries, {} custom uniforms/variables",
        p.entries.len(),
        p.custom_uniforms.len()
    );
    for prefix in ["texture.", "alphaTest.", "blend."] {
        let items: Vec<_> = p.with_prefix(prefix).collect();
        println!("{prefix}* = {items:?}");
    }
    let uniforms: Vec<_> = p
        .custom_uniforms
        .iter()
        .filter(|u| u.uniform)
        .map(|u| u.name.as_str())
        .collect();
    println!("custom uniforms: {uniforms:?}");

    assert!(
        set.resolve("gbuffers_terrain").is_some(),
        "terrain has a program"
    );
    assert!(set.get("final").is_some() || set.passes("composite").is_empty());
}

/// Every uniform the pack's enabled overworld programs declare gets a value (M5 task 6):
/// built-ins from a default scene, the pack's custom uniforms, and the per-draw matrices.
/// Prints what's left at zero; fails if a custom uniform doesn't parse or evaluate.
#[test]
fn uniforms_cover_the_pack() {
    use aktis_sp::uniforms::{CustomUniforms, DrawKind, FrameInputs, frame, write_block};
    let Some(pack) = open_pack() else { return };
    let scene = aktis_scene::Scene::default();
    let mut u = frame(&FrameInputs {
        scene: &scene,
        resolution: (1280, 720),
        frame_counter: 0,
        frame_time_counter: 0.0,
        frame_time: 1.0 / 60.0,
        previous_camera: None,
        render_distance: 128.0,
        eye_light: aktis_world::Light::FALLBACK,
        eye_in_water: false,
        atlas_size: (1024, 1024),
        shadow_distance: 160.0,
        shadow_interval: 2.0,
        far_distance: 0.0,
        far_uniform: None,
        biome: None,
    });
    let (custom, parse_errors) = CustomUniforms::parse(&pack.properties().custom_uniforms);
    let eval_errors = custom.evaluate(&mut u);
    println!(
        "\n# Uniforms: {} built-in + custom values, {} custom entries",
        u.iter().count(),
        custom.len()
    );
    for name in [
        "timeAngle",
        "timeBrightness",
        "shadowFade",
        "framemod8",
        "isCold",
    ] {
        if let Some(v) = u.get(name) {
            println!("{name} = {v:?}");
        }
    }
    let compiler = ProgramCompiler::new().expect("compiler");
    let set = pack.programs("minecraft:overworld");
    let mut all_missing = std::collections::BTreeSet::new();
    for (name, program) in &set.programs {
        if set.disabled.contains(name) || program.kind == ProgramKind::Other {
            continue;
        }
        let Ok(p) = compiler.compile(&pack, program) else {
            continue;
        };
        let kind = if name.starts_with("gbuffers_sky") {
            DrawKind::Sky
        } else if name.starts_with("gbuffers_") || name.starts_with("shadow") {
            DrawKind::Terrain {
                mesh_origin: glam::IVec3::ZERO,
            }
        } else {
            DrawKind::FullScreen
        };
        let block = write_block(&p.layout, &u.with_draw(kind));
        if !block.missing.is_empty() || !block.mismatched.is_empty() {
            println!(
                "{name}: missing {:?}, mismatched {:?}",
                block.missing, block.mismatched
            );
        }
        all_missing.extend(block.missing);
    }
    println!("missing anywhere: {all_missing:?}");
    assert!(parse_errors.is_empty(), "{parse_errors:?}");
    assert!(eval_errors.is_empty(), "{eval_errors:?}");
}

/// The pipeline runner builds every program of the pack and renders a frame of an empty
/// world without wgpu validation errors (M5 task 7). Prints build time, programs and errors.
#[test]
fn runner_builds_the_pack() {
    use aktis_sp::runner::ShaderPackRenderer;
    use aktis_sp::uniforms::FrameInputs;
    let Some(pack) = open_pack() else { return };
    let instance = wgpu::Instance::default();
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("census runner"),
        required_limits: adapter.limits(),
        required_features: adapter.features() & aktis_sp::OPTIONAL_FEATURES,
        ..Default::default()
    }))
    .expect("device");
    let gpu = aktis_render::GpuContext { device, queue };
    let start = std::time::Instant::now();
    let mut renderer = ShaderPackRenderer::new(&gpu, &pack).expect("renderer");
    println!(
        "\n# Runner: {} programs built in {:.2} s: {:?}",
        renderer.program_names().len(),
        start.elapsed().as_secs_f64(),
        renderer.program_names()
    );
    let worst = renderer
        .program_bindings()
        .iter()
        .map(|b| (b.samplers, b.textures))
        .max();
    for b in renderer.program_bindings() {
        println!(
            "  {}: {} textures, {} samplers",
            b.name, b.textures, b.samplers
        );
    }
    println!("most samplers / textures in one program: {worst:?}");
    for e in renderer.errors() {
        println!("- {e}");
    }
    if let Ok(jar) = std::env::var("AKTIS_TEST_CLIENT_JAR") {
        let mut stack = aktis_assets::AssetStack::new();
        stack
            .push(aktis_assets::AssetSource::ClientJar(jar.into()))
            .unwrap();
        renderer.set_celestial(&gpu, &aktis_sp::sky::CelestialTextures::load(&stack));
    }
    let mut scene = aktis_scene::Scene::default();
    // Looking towards the sun, a little above the horizon.
    scene.camera.yaw = 180.0 + scene.sun.azimuth;
    scene.camera.pitch = -10.0;
    let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let start = std::time::Instant::now();
    for f in 0..2 {
        renderer
            .render(
                &gpu,
                &FrameInputs {
                    scene: &scene,
                    resolution: (320, 180),
                    frame_counter: f,
                    frame_time_counter: 0.0,
                    frame_time: 1.0 / 60.0,
                    previous_camera: None,
                    render_distance: 128.0,
                    eye_light: aktis_world::Light::FALLBACK,
                    eye_in_water: false,
                    atlas_size: renderer.atlas_size(),
                    shadow_distance: renderer.shadow_distance(),
                    shadow_interval: renderer.shadow_interval(),
                    far_distance: 0.0,
                    far_uniform: None,
                    biome: None,
                },
            )
            .expect("frame");
    }
    let error = pollster::block_on(scope.pop());
    let pixels = aktis_render::readback::read_rgba8(&gpu, renderer.output().unwrap()).unwrap();
    println!(
        "2 frames in {:.1} ms; centre pixel {:?}",
        start.elapsed().as_secs_f64() * 1000.0,
        &pixels[((90 * 320 + 160) * 4) as usize..((90 * 320 + 160) * 4 + 4) as usize]
    );
    if let Ok(dir) = std::env::var("AKTIS_TEST_PNG_DIR") {
        let path = std::path::Path::new(&dir).join("runner_pack_sky.png");
        aktis_render::export::write_png(&path, 320, 180, &pixels).unwrap();
        println!("saved {}", path.display());
    }
    assert!(error.is_none(), "{error:?}");
}

/// The pack's option menu (M19 task 1): screens, sliders, profiles and labels, then each
/// profile applied: files rewritten, programs enabled, and how many of the enabled
/// overworld programs compile, against the defaults.
#[test]
fn option_menu_of_the_pack() {
    use aktis_sp::menu::MenuItem;
    let Some(mut pack) = open_pack() else { return };
    let menu = pack.menu();
    let items: usize = menu.screens.values().map(Vec::len).sum();
    let labelled = pack
        .options()
        .booleans
        .keys()
        .chain(pack.options().values.keys())
        .filter(|n| menu.lang.option(n) != **n)
        .count();
    println!(
        "\n# {}: {} screens, {} items, {} sliders, {} profiles, {} of {} options labelled",
        pack.name(),
        menu.screens.len(),
        items,
        menu.sliders.len(),
        menu.profiles.len(),
        labelled,
        pack.options().booleans.len() + pack.options().values.len()
    );
    let main: Vec<String> = menu.screens[""]
        .iter()
        .map(|i| match i {
            MenuItem::Option(n) => menu.lang.option(n),
            MenuItem::Screen(n) => format!("[{}]", menu.lang.screen(n)),
            MenuItem::Empty => "<empty>".into(),
            MenuItem::Profile => "<profile>".into(),
        })
        .collect();
    println!("main screen: {main:?}");
    // Every screen but the main one is reachable from the main one.
    let mut reached = std::collections::BTreeSet::from([String::new()]);
    let mut queue = vec![String::new()];
    while let Some(s) = queue.pop() {
        for i in &menu.screens[&s] {
            if let MenuItem::Screen(n) = i
                && reached.insert(n.clone())
            {
                queue.push(n.clone());
            }
        }
    }
    let unreached: Vec<_> = menu
        .screens
        .keys()
        .filter(|s| !reached.contains(*s))
        .collect();
    println!("screens not linked from the main screen: {unreached:?}");

    let compiler = ProgramCompiler::new().unwrap();
    let compile_all = |pack: &ShaderPack| {
        let set = pack.programs("minecraft:overworld");
        let mut ok = 0;
        let mut failed = Vec::new();
        for (name, p) in &set.programs {
            if set.disabled.contains(name) || p.kind == ProgramKind::Other {
                continue;
            }
            match compiler.compile(pack, p) {
                Ok(_) => ok += 1,
                Err(_) => failed.push(name.clone()),
            }
        }
        (ok, failed)
    };
    let (ok, failed) = compile_all(&pack);
    println!("defaults: {ok} programs compile, failing {failed:?}");
    for profile in menu.profiles.clone() {
        let values = menu.apply_profile(&profile.name, pack.options(), &Default::default());
        pack.set_option_values(&values);
        assert_eq!(
            menu.current_profile(pack.options(), pack.option_values()),
            Some(profile.name.as_str()),
            "a profile applied is the current one (unless an earlier one matches)"
        );
        let (ok, failed) = compile_all(&pack);
        println!(
            "profile {} ({}): {} values, {ok} programs compile, failing {failed:?}",
            profile.name,
            menu.lang.profile(&profile.name),
            pack.option_values().len(),
        );
    }
}
