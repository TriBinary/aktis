//! The sky programs on the GPU (M5 task 8): a handmade pack's `gbuffers_skybasic` and
//! `gbuffers_skytextured` draw the disc, sun and moon; pixels are checked where they
//! project. Skips without a GPU. Shaders and textures are written by the test.

use std::collections::BTreeMap;

use aktis_render::GpuContext;
use aktis_scene::Scene;
use aktis_sp::runner::ShaderPackRenderer;
use aktis_sp::sky::CelestialTextures;
use aktis_sp::uniforms::{FrameInputs, Value, frame};
use aktis_sp::{Environment, ShaderPack};
use aktis_world::Light;
use glam::{Mat4, Vec3, Vec4};

const W: u32 = 96;
const H: u32 = 64;

const VSH: &str = "#version 120\nvarying vec2 texcoord;\nvarying vec4 glcolor;\n\
    void main() { gl_Position = ftransform(); texcoord = gl_MultiTexCoord0.xy; glcolor = gl_Color; }\n";

const PACK: &[(&str, &str)] = &[
    ("gbuffers_skybasic.vsh", VSH),
    (
        "gbuffers_skybasic.fsh",
        "#version 120\nuniform int renderStage;\nvarying vec2 texcoord;\nvarying vec4 glcolor;\n\
         void main() {\n    /* DRAWBUFFERS:0 */\n\
             gl_FragData[0] = renderStage == MC_RENDER_STAGE_SKY ? vec4(glcolor.rgb * 0.5, 1.0) : vec4(1.0, 1.0, 0.0, glcolor.a);\n}\n",
    ),
    ("gbuffers_skytextured.vsh", VSH),
    (
        "gbuffers_skytextured.fsh",
        "#version 120\nuniform sampler2D texture;\nuniform int renderStage;\nvarying vec2 texcoord;\nvarying vec4 glcolor;\n\
         void main() {\n    vec4 c = texture2D(texture, texcoord) * glcolor;\n    /* DRAWBUFFERS:0 */\n\
             gl_FragData[0] = (renderStage == MC_RENDER_STAGE_SUN || renderStage == MC_RENDER_STAGE_MOON) ? c : vec4(1.0, 0.0, 0.0, 1.0);\n}\n",
    ),
    (
        "final.vsh",
        "#version 120\nvarying vec2 texcoord;\nvoid main() { gl_Position = ftransform(); texcoord = gl_MultiTexCoord0.xy; }\n",
    ),
    (
        "final.fsh",
        "#version 120\nuniform sampler2D colortex0;\nuniform sampler2D depthtex0;\nvarying vec2 texcoord;\n\
         void main() { gl_FragColor = texture2D(depthtex0, texcoord).r < 1.0 ? vec4(1.0, 0.0, 1.0, 1.0) : texture2D(colortex0, texcoord); }\n",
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
        label: Some("sky test"),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .ok()?;
    Some(GpuContext { device, queue })
}

struct Shot {
    pixels: Vec<u8>,
    view_proj: Mat4,
    camera: Vec3,
    sky: Vec3,
    /// `fogColor`: what colortex0 clears to.
    fog: Vec3,
}

impl Shot {
    fn px(&self, p: (u32, u32)) -> [u8; 4] {
        let i = ((p.1 * W + p.0) * 4) as usize;
        [
            self.pixels[i],
            self.pixels[i + 1],
            self.pixels[i + 2],
            self.pixels[i + 3],
        ]
    }

    /// Pixel (top-down) of a direction from the camera.
    fn project(&self, dir: Vec3) -> (u32, u32) {
        let c = self.view_proj * Vec4::from((dir * 50.0, 1.0));
        let ndc = c.truncate() / c.w;
        let x = ((ndc.x * 0.5 + 0.5) * W as f32) as u32;
        let y = ((0.5 - ndc.y * 0.5) * H as f32) as u32;
        (x.min(W - 1), y.min(H - 1))
    }
}

fn render(renderer: &mut ShaderPackRenderer, gpu: &GpuContext, scene: &Scene) -> Shot {
    let inputs = FrameInputs {
        scene,
        resolution: (W, H),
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
    let pixels = aktis_render::readback::read_rgba8(gpu, renderer.output().unwrap()).unwrap();
    if let Ok(dir) = std::env::var("AKTIS_TEST_PNG_DIR") {
        let name = if scene.sun.altitude >= 0.0 {
            "sky_day.png"
        } else {
            "sky_night.png"
        };
        aktis_render::export::write_png(&std::path::Path::new(&dir).join(name), W, H, &pixels)
            .unwrap();
    }
    let u = frame(&inputs);
    let m4 = |n: &str| match u.get(n) {
        Some(Value::Mat4(m)) => *m,
        _ => panic!("{n}"),
    };
    let sky = match u.get("skyColor") {
        Some(Value::Vec3(c)) => *c,
        _ => panic!(),
    };
    let fog = match u.get("fogColor") {
        Some(Value::Vec3(c)) => *c,
        _ => panic!(),
    };
    Shot {
        pixels,
        view_proj: m4("gbufferProjection") * m4("gbufferModelView"),
        camera: scene.camera.position,
        sky,
        fog,
    }
}

#[test]
fn sky_disc_sun_and_moon() {
    let Some(gpu) = gpu() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let files: BTreeMap<String, Vec<u8>> = PACK
        .iter()
        .map(|(p, s)| (p.to_string(), s.as_bytes().to_vec()))
        .collect();
    let pack = ShaderPack::from_files("sky".into(), files, &Environment::default());
    let mut renderer = ShaderPackRenderer::new(&gpu, &pack).unwrap();
    assert!(renderer.errors().is_empty(), "{:?}", renderer.errors());
    assert_eq!(
        renderer.program_names(),
        [
            "gbuffers_skybasic",
            "gbuffers_skybasic",
            "gbuffers_skytextured",
            "gbuffers_skytextured",
            "final"
        ]
    );
    // Sun: orange; moon: a 4 × 2 grid of phases, white but for the full moon (phase 0, top
    // left) blue, the third quarter (phase 2) green on its left half only and the new moon
    // (phase 4, bottom left) black.
    let sun = ([200u8, 100, 0, 255].repeat(16 * 16), 16, 16);
    let mut moon = vec![0u8; 64 * 32 * 4];
    for y in 0..32 {
        for x in 0..64 {
            let c: [u8; 4] = match (x / 16, y / 16) {
                (0, 0) => [0, 100, 220, 255],
                (2, 0) if x % 16 < 8 => [0, 200, 0, 255],
                (2, 0) | (0, 1) => [0, 0, 0, 255],
                _ => [255, 255, 255, 255],
            };
            moon[(y * 64 + x) * 4..(y * 64 + x) * 4 + 4].copy_from_slice(&c);
        }
    }
    renderer.set_celestial(
        &gpu,
        &CelestialTextures {
            sun: Some(sun.clone()),
            moon: Some((moon, 64, 32)),
            ..CelestialTextures::default()
        },
    );
    let near = |a: u8, b: f32| (f32::from(a) - b).abs() <= 3.0;
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round();

    // Day: looking north, 15° up; the sun north at 25° altitude.
    let mut scene = Scene::default();
    scene.camera.position = Vec3::new(0.0, 80.0, 0.0);
    scene.camera.yaw = 180.0;
    scene.camera.pitch = -15.0;
    scene.camera.fov_y = 70.0;
    scene.sun.azimuth = 0.0;
    scene.sun.altitude = 25.0;
    let day = render(&mut renderer, &gpu, &scene);
    let _ = day.camera;
    // Above the sun and away from it: the disc, half the sky colour (renderStage SKY).
    let up = day.px(day.project(Vec3::new(0.6, 0.75, -0.3).normalize()));
    let half = day.sky * 0.5;
    assert!(
        near(up[0], q(half.x)) && near(up[1], q(half.y)) && near(up[2], q(half.z)),
        "disc {up:?} vs {half}"
    );
    // Below the horizon: the clear, `fogColor` (the disc only covers the sky above).
    let below = day.px(day.project(Vec3::new(0.3, -0.2, -1.0).normalize()));
    assert!(
        near(below[0], q(day.fog.x))
            && near(below[1], q(day.fog.y))
            && near(below[2], q(day.fog.z)),
        "below horizon {below:?}"
    );
    // The sun: its texture added to the disc (additive), raw texture values.
    let sun_dir = scene.sun.direction();
    let s = day.px(day.project(sun_dir));
    let expect = [
        q(half.x + 200.0 / 255.0),
        q(half.y + 100.0 / 255.0),
        q(half.z),
    ];
    assert!(
        s[..3].iter().zip(expect).all(|(&a, e)| near(a, e)),
        "sun {s:?} vs {expect:?}"
    );
    // No depth was written (final would show magenta).
    assert!(
        day.pixels.chunks(4).all(|p| p[..3] != [255, 0, 255]),
        "the sky wrote depth"
    );

    // Night: the sun south below the horizon; the moon is north, 30° up.
    scene.sun.azimuth = 180.0;
    scene.sun.altitude = -30.0;
    let night = render(&mut renderer, &gpu, &scene);
    let m = night.px(night.project(-scene.sun.direction()));
    let half = night.sky * 0.5;
    let expect = [
        q(half.x),
        q(half.y + 100.0 / 255.0),
        q(half.z + 220.0 / 255.0),
    ];
    assert!(
        m[..3].iter().zip(expect).all(|(&a, e)| near(a, e)),
        "full moon {m:?} vs {expect:?}"
    );
    assert!(night.pixels.chunks(4).all(|p| p[..3] != [255, 0, 255]));

    // The scene's phase picks the grid cell (M19 task 6). Pixels lit by a colour: those
    // brighter than the disc by most of it in one channel.
    let lit = |shot: &Shot, channel: usize, by: f32| {
        let base = [half.x, half.y, half.z][channel];
        shot.pixels
            .chunks(4)
            .filter(|p| f32::from(p[channel]) > q(base + by * 0.8))
            .count()
    };
    let full = lit(&night, 2, 220.0 / 255.0);
    assert!(full > 50, "full moon pixels {full}");
    scene.night.phase = 2;
    let quarter = render(&mut renderer, &gpu, &scene);
    let green = lit(&quarter, 1, 200.0 / 255.0);
    assert_eq!(lit(&quarter, 2, 220.0 / 255.0), 0, "not the full moon");
    let ratio = green as f32 / full as f32;
    assert!(
        (0.35..0.65).contains(&ratio),
        "a quarter moon lights half: {green} / {full}"
    );
    // A new moon adds nothing: the same picture as no moon at all.
    scene.night.phase = 4;
    let new = render(&mut renderer, &gpu, &scene);
    renderer.set_celestial(
        &gpu,
        &CelestialTextures {
            sun: Some(sun),
            ..CelestialTextures::default()
        },
    );
    let none = render(&mut renderer, &gpu, &scene);
    assert!(new.pixels == none.pixels, "the new moon drew something");
}
