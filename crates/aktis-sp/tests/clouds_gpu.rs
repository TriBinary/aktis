//! `gbuffers_clouds` on the GPU (M19 task 5b): a handmade pack draws the scene's cloud layer
//! from a handmade cloud map (one cloud texel, one clear, repeating). The camera looks up from
//! below; the program writes the vertex shade, the cloud texture's alpha and `renderStage`,
//! so the test sees box bottoms (0.7) over cloud texels only, side faces at the edges, and
//! sky through the clear columns. `clouds=off`, clouds off in the scene and no cloud map
//! draw nothing. Skips without a GPU. Every shader and texture here is written by the test.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use aktis_assets::CloudMap;
use aktis_render::GpuContext;
use aktis_scene::Scene;
use aktis_sp::runner::ShaderPackRenderer;
use aktis_sp::sky::CelestialTextures;
use aktis_sp::uniforms::FrameInputs;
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
/// (shade, texture green × alpha, renderStage × 10) into colortex1 (cleared white): the
/// cloud texture is white and opaque under every face (the atlas placeholder is magenta).
const FSH: &str = "#version 120
uniform sampler2D texture;
uniform int renderStage;
varying vec2 tc;
varying vec4 glcolor;
void main() {
    gl_FragData[0] = vec4(glcolor.r, texture2D(texture, tc).g * texture2D(texture, tc).a, float(renderStage) * 10.0 / 255.0, 1.0);
}
/* DRAWBUFFERS:1 */
";
const FINAL_VSH: &str = "#version 120\nvarying vec2 texcoord;\n\
void main() { gl_Position = ftransform(); texcoord = gl_MultiTexCoord0.xy; }\n";
const FINAL_FSH: &str = "#version 120\nuniform sampler2D colortex1;\nvarying vec2 texcoord;\n\
void main() { gl_FragColor = vec4(texture2D(colortex1, texcoord).rgb, 1.0); }\n";

fn pack(properties: &str) -> ShaderPack {
    let files: BTreeMap<String, Vec<u8>> = [
        (
            "shaders.properties",
            format!("blend.gbuffers_clouds=off\n{properties}"),
        ),
        ("gbuffers_clouds.vsh", VSH.into()),
        ("gbuffers_clouds.fsh", FSH.into()),
        ("final.vsh", FINAL_VSH.into()),
        ("final.fsh", FINAL_FSH.into()),
    ]
    .into_iter()
    .map(|(p, s)| (p.to_string(), s.into_bytes()))
    .collect();
    ShaderPack::from_files("clouds".into(), files, &Environment::default())
}

fn gpu() -> Option<GpuContext> {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
    if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
        eprintln!("software adapter ({}); skipping", adapter.get_info().name);
        return None;
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("clouds test"),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .ok()?;
    Some(GpuContext { device, queue })
}

/// Distinct colours and the centre pixel, looking up from (x, 64, 6).
fn render(
    gpu: &GpuContext,
    pack: &ShaderPack,
    map: bool,
    enabled: bool,
    x: f32,
) -> (BTreeSet<[u8; 3]>, [u8; 3]) {
    let mut renderer = ShaderPackRenderer::new(gpu, pack).unwrap();
    assert!(renderer.errors().is_empty(), "{:?}", renderer.errors());
    // Texel 0 cloud, texel 1 clear: 12-block columns, cloud over x 0..12, 24..36, ….
    let textures = CelestialTextures {
        clouds: map.then(|| {
            Arc::new(CloudMap {
                size: (2, 1),
                cells: vec![255, 0],
            })
        }),
        ..CelestialTextures::default()
    };
    renderer.set_celestial(gpu, &textures);
    let mut scene = Scene::default();
    scene.clouds.enabled = enabled;
    scene.clouds.height = 100.0;
    scene.camera.position = Vec3::new(x, 64.0, 6.0);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = -89.0; // Minecraft pitch: negative looks up
    scene.camera.fov_y = 70.0;
    let inputs = FrameInputs {
        scene: &scene,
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
    let px = aktis_render::readback::read_rgba8(gpu, renderer.output().unwrap()).unwrap();
    let colors = px
        .chunks(4)
        .map(|p| [p[0], p[1], p[2]])
        .collect::<BTreeSet<_>>();
    let i = (((H / 2) * W + W / 2) * 4) as usize;
    (colors, [px[i], px[i + 1], px[i + 2]])
}

#[test]
fn clouds_draw_with_gbuffers_clouds() {
    let Some(gpu) = gpu() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    const SKY: [u8; 3] = [255, 255, 255];
    // (shade, white opaque texel, renderStage CLOUDS 20 × 10)
    const BOTTOM: [u8; 3] = [179, 255, 200];
    let sides = [[230, 255, 200], [204, 255, 200]];

    // Under the cloud column: its bottom; beside it the sky shows too.
    let (colors, centre) = render(&gpu, &pack(""), true, true, 6.0);
    assert_eq!(centre, BOTTOM);
    assert!(colors.contains(&SKY), "{colors:?}");
    assert!(
        colors
            .iter()
            .all(|c| *c == SKY || *c == BOTTOM || sides.contains(c)),
        "only sky, bottoms and sides: {colors:?}"
    );
    // Under a clear column: the sky straight up.
    assert_eq!(render(&gpu, &pack(""), true, true, 18.0).1, SKY);
    // `clouds=fast`: the flat layer, seen from below with the bottom shade.
    let (colors, centre) = render(&gpu, &pack("clouds=fast\n"), true, true, 6.0);
    assert_eq!(centre, BOTTOM);
    assert_eq!(colors, [SKY, BOTTOM].into(), "no sides when flat");

    // Nothing without clouds: the pack's `clouds=off`, the scene's clouds off, no map.
    for (properties, map, enabled) in [
        ("clouds=off\n", true, true),
        ("", true, false),
        ("", false, true),
    ] {
        let (colors, _) = render(&gpu, &pack(properties), map, enabled, 6.0);
        assert_eq!(
            colors,
            [SKY].into(),
            "{properties:?} map {map} enabled {enabled}"
        );
    }
}
