//! `gbuffers_weather` on the GPU (M19 task 5c): a handmade pack draws the scene's rain with
//! handmade rain and snow textures (flat colours, so the streak UVs don't matter). The camera
//! stands in the open (no world) looking level; the program writes the vertex alpha, the
//! texture's green and `renderStage`, so the test sees rain streaks with the rain strength as
//! alpha, snow in a cold biome, and nothing without rain or textures. Skips without a GPU.
//! Every shader and texture here is written by the test.

use std::collections::{BTreeMap, BTreeSet};

use aktis_render::GpuContext;
use aktis_scene::Scene;
use aktis_sp::runner::ShaderPackRenderer;
use aktis_sp::sky::CelestialTextures;
use aktis_sp::uniforms::{CameraBiome, FrameInputs};
use aktis_sp::{Environment, ShaderPack};
use aktis_world::Light;
use glam::Vec3;

const W: u32 = 160;
const H: u32 = 120;

const VSH: &str = "#version 120
varying vec2 tc;
varying vec4 glcolor;
void main() { gl_Position = ftransform(); tc = gl_MultiTexCoord0.xy; glcolor = gl_Color; }
";
/// (vertex alpha, texture green, renderStage × 10) into colortex1 (cleared white).
const FSH: &str = "#version 120
uniform sampler2D texture;
uniform int renderStage;
uniform float rainStrength;
uniform float wetness;
varying vec2 tc;
varying vec4 glcolor;
void main() {
    gl_FragData[0] = vec4(glcolor.a, texture2D(texture, tc).g, float(renderStage) * 10.0 / 255.0, 1.0);
}
/* DRAWBUFFERS:1 */
";
const FINAL_VSH: &str = "#version 120\nvarying vec2 texcoord;\n\
void main() { gl_Position = ftransform(); texcoord = gl_MultiTexCoord0.xy; }\n";
/// The picture, with `rainStrength` and `wetness` in the top-left pixel.
const FINAL_FSH: &str = "#version 120\nuniform sampler2D colortex1;\nuniform float rainStrength;\n\
uniform float wetness;\nvarying vec2 texcoord;\n\
void main() {\n\
    if (gl_FragCoord.x < 1.0 && gl_FragCoord.y > 119.0) { gl_FragColor = vec4(rainStrength, wetness, 0.0, 1.0); return; }\n\
    gl_FragColor = vec4(texture2D(colortex1, texcoord).rgb, 1.0);\n\
}\n";

fn pack() -> ShaderPack {
    let files: BTreeMap<String, Vec<u8>> = [
        (
            "shaders.properties",
            "blend.gbuffers_weather=off\n".to_string(),
        ),
        ("gbuffers_weather.vsh", VSH.into()),
        ("gbuffers_weather.fsh", FSH.into()),
        ("final.vsh", FINAL_VSH.into()),
        ("final.fsh", FINAL_FSH.into()),
    ]
    .into_iter()
    .map(|(p, s)| (p.to_string(), s.into_bytes()))
    .collect();
    ShaderPack::from_files("weather".into(), files, &Environment::default())
}

fn gpu() -> Option<GpuContext> {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
    if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
        eprintln!("software adapter ({}); skipping", adapter.get_info().name);
        return None;
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("weather test"),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .ok()?;
    Some(GpuContext { device, queue })
}

/// A flat 4 × 4 texture of green `g`, opaque.
fn flat(g: u8) -> (Vec<u8>, u32, u32) {
    ([0, g, 0, 255].repeat(16), 4, 4)
}

struct Frame {
    colors: BTreeSet<[u8; 3]>,
    centre: [u8; 3],
    /// (rainStrength, wetness) × 255.
    rain: [u8; 2],
}

fn render(gpu: &GpuContext, rain: f32, textures: bool, biome: Option<CameraBiome>) -> Frame {
    let mut renderer = ShaderPackRenderer::new(gpu, &pack()).unwrap();
    assert!(renderer.errors().is_empty(), "{:?}", renderer.errors());
    let celestial = CelestialTextures {
        rain: textures.then(|| flat(128)),
        snow: textures.then(|| flat(64)),
        ..CelestialTextures::default()
    };
    renderer.set_celestial(gpu, &celestial);
    let mut scene = Scene::default();
    scene.weather.rain = rain;
    scene.camera.position = Vec3::new(0.5, 64.5, 0.5);
    scene.camera.yaw = 180.0;
    scene.camera.pitch = 0.0;
    scene.camera.fov_y = 70.0;
    let inputs = FrameInputs {
        scene: &scene,
        resolution: (W, H),
        frame_counter: 0,
        frame_time_counter: 1.25,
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
        biome,
    };
    renderer.render(gpu, &inputs).unwrap();
    let px = aktis_render::readback::read_rgba8(gpu, renderer.output().unwrap()).unwrap();
    let at = |x: u32, y: u32| {
        let i = ((y * W + x) * 4) as usize;
        [px[i], px[i + 1], px[i + 2]]
    };
    let colors = (0..H)
        .flat_map(|y| (0..W).map(move |x| (x, y)))
        .filter(|&(x, y)| (x, y) != (0, 0))
        .map(|(x, y)| at(x, y))
        .collect();
    let corner = at(0, 0);
    Frame {
        colors,
        centre: at(W / 2, H / 2),
        rain: [corner[0], corner[1]],
    }
}

#[test]
fn rain_and_snow_draw_with_gbuffers_weather() {
    let Some(gpu) = gpu() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    const SKY: [u8; 3] = [255, 255, 255];
    // The column straight ahead, 1 block away: alpha rain × (0.5 + 0.5 × 0.99).
    let alpha = |rain: f32| (rain * 0.995 * 255.0).round() as u8;

    // Full rain: the rain texture with renderStage RAIN_SNOW (21).
    let f = render(&gpu, 1.0, true, None);
    assert_eq!(f.centre, [alpha(1.0), 128, 210]);
    assert_eq!(f.rain, [255, 255], "rainStrength and wetness");
    assert!(
        f.colors.iter().all(|c| *c == SKY || c[1..] == [128, 210]),
        "only sky and rain: {:?}",
        f.colors
    );
    // Half rain: half the alpha.
    let f = render(&gpu, 0.5, true, None);
    assert_eq!(f.centre, [alpha(0.5), 128, 210]);
    assert_eq!(f.rain, [128, 128]);
    // A cold biome snows.
    let cold = CameraBiome::new("minecraft:snowy_plains", 0.0, 0.5, true);
    assert_eq!(
        render(&gpu, 1.0, true, Some(cold)).centre,
        [alpha(1.0), 64, 210]
    );
    // Nothing without rain or without the textures.
    for (rain, textures) in [(0.0, true), (1.0, false)] {
        let f = render(&gpu, rain, textures, None);
        assert_eq!(f.colors, [SKY].into(), "rain {rain} textures {textures}");
    }
}
