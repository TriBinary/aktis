//! Raw and resource-location custom textures on the GPU (M19 task 3): a handmade pack
//! reads a raw 3D LUT, a raw 1D float ramp, a raw integer texture, an animated PNG from a
//! handmade resource pack and the block atlas by location; pixels are checked exactly.
//! Skips without a GPU. Every file here is written by the test.

use std::collections::BTreeMap;
use std::path::PathBuf;

use aktis_assets::{AssetSource, AssetStack};
use aktis_render::GpuContext;
use aktis_scene::Scene;
use aktis_sp::runner::ShaderPackRenderer;
use aktis_sp::uniforms::FrameInputs;
use aktis_sp::{Environment, ShaderPack};
use aktis_world::Light;

const W: u32 = 50;
const H: u32 = 8;

const FULL_VSH: &str = "#version 120\nvarying vec2 texcoord;\nvoid main() { gl_Position = ftransform(); texcoord = gl_MultiTexCoord0.xy; }\n";

/// Five bands, one per texture.
const FINAL_FSH: &str = "#version 130\n\
uniform sampler3D lut3d;\nuniform sampler1D ramp;\nuniform usampler2D ids;\nuniform sampler2D glow;\nuniform sampler2D atlasTex;\n\
varying vec2 texcoord;\n\
void main() {\n\
    int band = int(texcoord.x * 5.0);\n\
    vec4 c;\n\
    if (band == 0) c = texelFetch(lut3d, ivec3(1, 0, 1), 0);\n\
    else if (band == 1) c = vec4(texelFetch(ramp, 2, 0).r, 0.0, 0.0, 1.0);\n\
    else if (band == 2) c = vec4(float(texelFetch(ids, ivec2(1, 0), 0).r) / 255.0, 0.0, 0.0, 1.0);\n\
    else if (band == 3) c = texelFetch(glow, ivec2(1, 1), 0) * (textureSize(glow, 0) == ivec2(2, 2) ? 1.0 : 0.0);\n\
    else c = texelFetch(atlasTex, ivec2(0), 0);\n\
    gl_FragColor = vec4(c.rgb, 1.0);\n\
}\n";

const PROPERTIES: &str = "\
customTexture.lut3d = tex/lut.dat TEXTURE_3D RGBA8 2 2 2 RGBA UNSIGNED_BYTE\n\
customTexture.ramp = tex/ramp.bin TEXTURE_1D R32F 4 RED FLOAT\n\
customTexture.ids = /tex/ids.bin TEXTURE_2D R8UI 2 1 RED_INTEGER UNSIGNED_BYTE\n\
customTexture.glow = aktistest:textures/glow.png\n\
customTexture.atlasTex = minecraft:textures/atlas/blocks.png\n";

fn pack() -> ShaderPack {
    // LUT: texel (1, 0, 1) = index 1 + 0·2 + 1·4 = 5.
    let mut lut = vec![0u8; 2 * 2 * 2 * 4];
    lut[5 * 4..6 * 4].copy_from_slice(&[10, 20, 30, 255]);
    let ramp: Vec<u8> = [0.0f32, 0.2, 0.6, 1.0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let mut files: BTreeMap<String, Vec<u8>> = [
        ("shaders.properties", PROPERTIES),
        ("final.vsh", FULL_VSH),
        ("final.fsh", FINAL_FSH),
    ]
    .iter()
    .map(|(p, s)| (p.to_string(), s.as_bytes().to_vec()))
    .collect();
    files.insert("tex/lut.dat".into(), lut);
    files.insert("tex/ramp.bin".into(), ramp);
    files.insert("tex/ids.bin".into(), vec![5, 200, 77]); // one byte too many
    ShaderPack::from_files("textures".into(), files, &Environment::default())
}

/// A resource pack with `aktistest:textures/glow.png`: 2 × 4, animated (two 2 × 2 frames),
/// the first frame `top`, the second red.
struct ResourcePack(PathBuf);

impl ResourcePack {
    fn new(tag: &str, top: [u8; 3]) -> Self {
        let root = std::env::temp_dir().join(format!("aktis-sp-tex-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("assets/aktistest/textures");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(root.join("pack.mcmeta"), r#"{"pack":{"description":""}}"#).unwrap();
        image::RgbaImage::from_fn(2, 4, |_, y| {
            if y < 2 {
                image::Rgba([top[0], top[1], top[2], 255])
            } else {
                image::Rgba([250, 0, 0, 255])
            }
        })
        .save(dir.join("glow.png"))
        .unwrap();
        std::fs::write(dir.join("glow.png.mcmeta"), r#"{"animation": {}}"#).unwrap();
        Self(root)
    }

    fn stack(&self) -> AssetStack {
        let mut stack = AssetStack::new();
        stack
            .push(AssetSource::ResourcePack(self.0.clone()))
            .unwrap();
        stack
    }
}

impl Drop for ResourcePack {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn gpu() -> Option<GpuContext> {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
    if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
        eprintln!("software adapter ({}); skipping", adapter.get_info().name);
        return None;
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("textures test"),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .ok()?;
    Some(GpuContext { device, queue })
}

/// The middle pixel of each band.
fn bands(renderer: &mut ShaderPackRenderer, gpu: &GpuContext) -> Vec<[u8; 3]> {
    let scene = Scene::default();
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
    (0..5)
        .map(|b| {
            let i = (((H / 2) * W + b * 10 + 5) * 4) as usize;
            [px[i], px[i + 1], px[i + 2]]
        })
        .collect()
}

#[test]
fn raw_and_resource_location_textures_load() {
    let Some(gpu) = gpu() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let pack = pack();
    let rp = ResourcePack::new("a", [40, 80, 120]);
    let mut renderer = ShaderPackRenderer::with_assets(&gpu, &pack, Some(&rp.stack())).unwrap();
    assert!(renderer.errors().is_empty(), "{:?}", renderer.errors());
    let b = bands(&mut renderer, &gpu);
    assert_eq!(b[0], [10, 20, 30], "raw 3D LUT through sampler3D");
    assert_eq!(b[1], [153, 0, 0], "raw 1D R32F ramp (0.6)");
    assert_eq!(
        b[2],
        [200, 0, 0],
        "raw R8UI through usampler2D (long file cut)"
    );
    assert_eq!(
        b[3],
        [40, 80, 120],
        "resource location, first animation frame"
    );
    assert_eq!(
        b[4],
        [255, 0, 255],
        "block atlas by location (placeholder before a world)"
    );

    // Another world's assets: the resource texture is read again.
    let other = ResourcePack::new("b", [1, 2, 3]);
    renderer.reload_resource_textures(&gpu, &other.stack());
    assert_eq!(bands(&mut renderer, &gpu)[3], [1, 2, 3]);

    // Without assets the resource location keeps the sampler's usual source (black for a
    // name Aktis doesn't know).
    let mut bare = ShaderPackRenderer::new(&gpu, &pack).unwrap();
    assert!(bare.errors().is_empty(), "{:?}", bare.errors());
    assert_eq!(bands(&mut bare, &gpu)[3], [0, 0, 0]);
}
