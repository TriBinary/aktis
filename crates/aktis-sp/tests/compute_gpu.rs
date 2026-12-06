//! Compute passes and images on the GPU (M19 task 2): a handmade pack with `setup`, `begin`,
//! `shadowcomp` and composite compute programs, a custom image and `colorimg` /
//! `shadowcolorimg` writes; pixels are checked exactly. Skips without a GPU. Every shader
//! here is written by the test.

use std::collections::BTreeMap;

use aktis_render::GpuContext;
use aktis_scene::Scene;
use aktis_sp::runner::ShaderPackRenderer;
use aktis_sp::uniforms::FrameInputs;
use aktis_sp::{Environment, ShaderPack};
use aktis_world::Light;

const W: u32 = 64;
const H: u32 = 48;

const FULL_VSH: &str = "#version 120\nvarying vec2 texcoord;\nvoid main() { gl_Position = ftransform(); texcoord = gl_MultiTexCoord0.xy; }\n";

const PACK: &[(&str, &str)] = &[
    (
        "shaders.properties",
        "image.counter = countertex red_integer r32ui unsigned_int false false 1 1\n",
    ),
    // Once per build (and resize): the counter starts at 10.
    (
        "setup.csh",
        "#version 430\nlayout(local_size_x = 1) in;\nlayout(r32ui) uniform uimage2D counter;\n\
         void main() { imageStore(counter, ivec2(0), uvec4(10u)); }\n",
    ),
    // Every frame: +1 (read-write, one invocation).
    (
        "begin.csh",
        "#version 430\nlayout(local_size_x = 1) in;\nconst ivec3 workGroups = ivec3(1, 1, 1);\n\
         layout(r32ui) uniform uimage2D counter;\n\
         void main() { uint v = imageLoad(counter, ivec2(0)).r; imageStore(counter, ivec2(0), uvec4(v + 1u)); }\n",
    ),
    // After the shadow clear (white): shadowcolor0 = blue 0.75 over the whole 64² map.
    (
        "shadowcomp.csh",
        "#version 430\nlayout(local_size_x = 8, local_size_y = 8) in;\n\
         const int shadowMapResolution = 64;\n\
         layout(rgba8) uniform writeonly image2D shadowcolorimg0;\n\
         void main() { imageStore(shadowcolorimg0, ivec2(gl_GlobalInvocationID.xy), vec4(0.0, 0.0, 0.75, 1.0)); }\n",
    ),
    // Half the render size each way: green into the lower-left quarter of colortex2.
    (
        "composite.csh",
        "#version 430\nlayout(local_size_x = 8, local_size_y = 8) in;\n\
         const vec2 workGroupsRender = vec2(0.5, 0.5);\n\
         layout(rgba8) uniform writeonly image2D colorimg2;\n\
         void main() {\n    ivec2 p = ivec2(gl_GlobalInvocationID.xy);\n\
             if (any(greaterThanEqual(p, imageSize(colorimg2) / 2))) return;\n\
             imageStore(colorimg2, p, vec4(0.0, 1.0, 0.0, 1.0));\n}\n",
    ),
    // Samples colortex2 and writes it as an image: reads the contents from before.
    (
        "composite_a.csh",
        "#version 430\nlayout(local_size_x = 8, local_size_y = 8) in;\n\
         uniform sampler2D colortex2;\nlayout(rgba8) uniform image2D colorimg2;\n\
         void main() {\n    ivec2 p = ivec2(gl_GlobalInvocationID.xy);\n\
             if (any(greaterThanEqual(p, imageSize(colorimg2)))) return;\n\
             vec4 c = texelFetch(colortex2, p, 0);\n\
             imageStore(colorimg2, p, vec4(0.5, c.g * 0.5, 0.0, 1.0));\n}\n",
    ),
    ("composite.vsh", FULL_VSH),
    (
        "composite.fsh",
        "#version 120\nuniform sampler2D colortex2;\nuniform sampler2D shadowcolor0;\nvarying vec2 texcoord;\n\
         void main() {\n    /* DRAWBUFFERS:0 */\n\
             gl_FragData[0] = vec4(texture2D(colortex2, texcoord).rg, texture2D(shadowcolor0, vec2(0.5)).b, 1.0);\n}\n",
    ),
    ("final.vsh", FULL_VSH),
    (
        "final.fsh",
        "#version 130\nuniform sampler2D colortex0;\nuniform usampler2D countertex;\nvarying vec2 texcoord;\n\
         void main() {\n    vec4 c = texture2D(colortex0, texcoord);\n\
             if (texcoord.x < 0.1) c.r = float(texelFetch(countertex, ivec2(0), 0).r) / 255.0;\n\
             gl_FragColor = vec4(c.rgb, 1.0);\n}\n",
    ),
];

fn gpu() -> Option<GpuContext> {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
    if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
        eprintln!("software adapter ({}); skipping", adapter.get_info().name);
        return None;
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("compute test"),
        required_limits: adapter.limits(),
        required_features: adapter.features() & aktis_sp::OPTIONAL_FEATURES,
        ..Default::default()
    }))
    .ok()?;
    Some(GpuContext { device, queue })
}

fn render(renderer: &mut ShaderPackRenderer, gpu: &GpuContext, size: (u32, u32)) -> Vec<u8> {
    let scene = Scene::default();
    let inputs = FrameInputs {
        scene: &scene,
        resolution: size,
        frame_counter: 0,
        frame_time_counter: 0.0,
        frame_time: 1.0 / 60.0,
        previous_camera: None,
        render_distance: 64.0,
        eye_light: Light::FALLBACK,
        eye_in_water: false,
        atlas_size: renderer.atlas_size(),
        shadow_distance: renderer.shadow_distance(),
        shadow_interval: renderer.shadow_interval(),
        far_distance: 0.0,
        far_uniform: None,
        biome: None,
    };
    renderer.render(gpu, &inputs).unwrap();
    aktis_render::readback::read_rgba8(gpu, renderer.output().unwrap()).unwrap()
}

#[test]
fn compute_passes_and_images_run_in_order() {
    let Some(gpu) = gpu() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let files: BTreeMap<String, Vec<u8>> = PACK
        .iter()
        .map(|(p, s)| (p.to_string(), s.as_bytes().to_vec()))
        .collect();
    let pack = ShaderPack::from_files("compute".into(), files, &Environment::default());
    let mut renderer = ShaderPackRenderer::new(&gpu, &pack).unwrap();
    assert!(renderer.errors().is_empty(), "{:?}", renderer.errors());
    assert_eq!(
        renderer.program_names(),
        [
            "setup",
            "begin",
            "shadowcomp",
            "composite",
            "composite_a",
            "composite",
            "final"
        ]
    );
    assert!(!renderer.has_shadow_pass(), "no shadow programs");

    let mut counters = Vec::new();
    let mut pixels = Vec::new();
    for _ in 0..3 {
        pixels = render(&mut renderer, &gpu, (W, H));
        counters.push(pixels[((H / 2 * W + 1) * 4) as usize]);
    }
    if let Ok(dir) = std::env::var("AKTIS_TEST_PNG_DIR") {
        let path = std::path::Path::new(&dir).join("compute_handmade.png");
        aktis_render::export::write_png(&path, W, H, &pixels).unwrap();
    }
    // Setup once (10), begin every frame (+1); the image keeps its contents.
    assert_eq!(counters, [11, 12, 13]);
    let px = |x: u32, y: u32| {
        let i = ((y * W + x) * 4) as usize;
        [pixels[i], pixels[i + 1], pixels[i + 2]]
    };
    // The output is top-down, GL images bottom-up: the computed quarter is bottom left.
    // R 0.5 (composite_a everywhere), G 0.5 where composite.csh wrote green (read through
    // the copy made before composite_a), B 0.75 from shadowcomp.
    assert_eq!(px(W / 4, H * 3 / 4), [128, 128, 191], "quarter");
    assert_eq!(px(W * 3 / 4, H * 3 / 4), [128, 0, 191], "right of it");
    assert_eq!(px(W / 4, H / 4), [128, 0, 191], "above it");
    // The quarter's edges: x < 32, y (GL) < 24.
    assert_eq!(px(W / 2 - 1, H - 1)[1], 128);
    assert_eq!(px(W / 2, H - 1)[1], 0);
    assert_eq!(px(W / 4, H / 2)[1], 128);
    assert_eq!(px(W / 4, H / 2 - 1)[1], 0);

    // A resize runs setup again; the fixed-size image isn't made again.
    let pixels = render(&mut renderer, &gpu, (W / 2, H / 2));
    assert_eq!(pixels[((H / 4 * W / 2) * 4) as usize], 11);
}
