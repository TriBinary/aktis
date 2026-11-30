//! The shadow pass on the GPU (M6 task 3): a handmade pack draws a handmade world into the
//! shadow map and reads it back in its terrain program, and pixels are checked where
//! shadows must fall. Skips without a GPU. Every shader, model and texture here is written
//! by the test.

use std::collections::BTreeMap;
use std::path::PathBuf;

use aktis_assets::{AssetSource, AssetStack};
use aktis_render::GpuContext;
use aktis_render::mesh::{MeshAssets, mesh_world};
use aktis_scene::Scene;
use aktis_sp::atlas::Atlas;
use aktis_sp::block_ids::BlockIdMap;
use aktis_sp::runner::ShaderPackRenderer;
use aktis_sp::uniforms::{FrameInputs, Value, frame};
use aktis_sp::{Environment, ShaderPack, geometry};
use aktis_world::{BlockGrid, BlockState, Light, Selection};
use glam::{IVec3, Mat4, Vec3, Vec4};

const W: u32 = 320;
const H: u32 = 240;

const SHADOW_VSH: &str = "#version 120
varying vec2 texcoord;
void main() { gl_Position = ftransform(); texcoord = gl_MultiTexCoord0.xy; }
";
/// The shadow program: depth, plus the texture's colour into shadowcolor0.
const SHADOW_FSH: &str = "#version 120
#include \"/lib/settings.glsl\"
uniform sampler2D tex;
varying vec2 texcoord;
void main() { gl_FragData[0] = texture2D(tex, texcoord); }
/* DRAWBUFFERS:0 */
";
const SHADOW_CONSTS: &str = "const int shadowMapResolution = 512; // [512 1024]
const float shadowDistance = 32.0; // [32.0 64.0]
";
/// The terrain program writes what the shadow map says about each pixel:
/// R = lit by shadowtex0 (everything), G = lit by shadowtex1 (no translucents),
/// B = shadowcolor0's blue.
const TERRAIN_VSH: &str = "#version 120
uniform mat4 shadowModelView;
uniform mat4 shadowProjection;
varying vec4 shadowPos;
void main() {
    gl_Position = ftransform();
    // gl_Vertex is camera-relative and the model-view is the camera rotation alone, so
    // gl_Vertex.xyz is the player-space position shadowModelView takes.
    shadowPos = shadowProjection * shadowModelView * vec4(gl_Vertex.xyz, 1.0);
}
";
const TERRAIN_FSH: &str = "#version 120
uniform sampler2D shadowtex0;
uniform sampler2D shadowtex1;
uniform sampler2D shadowcolor0;
varying vec4 shadowPos;
void main() {
    vec3 c = shadowPos.xyz / shadowPos.w * 0.5 + 0.5;
    float z = c.z - 0.002;
    float lit0 = float(z <= texture2D(shadowtex0, c.xy).r);
    float lit1 = float(z <= texture2D(shadowtex1, c.xy).r);
    gl_FragData[0] = vec4(lit0, lit1, texture2D(shadowcolor0, c.xy).b, 1.0);
}
/* DRAWBUFFERS:0 */
";

struct ResourcePack(PathBuf);

impl ResourcePack {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("aktis-sp-shadow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let p = Self(root);
        p.write("pack.mcmeta", r#"{"pack":{"description":""}}"#);
        p.write(
            "assets/minecraft/models/block/cube.json",
            r##"{"elements": [{"from": [0,0,0], "to": [16,16,16], "faces": {
                "down": {"texture": "#all", "cullface": "down"}, "up": {"texture": "#all", "cullface": "up"},
                "north": {"texture": "#all", "cullface": "north"}, "south": {"texture": "#all", "cullface": "south"},
                "west": {"texture": "#all", "cullface": "west"}, "east": {"texture": "#all", "cullface": "east"}}}]}"##,
        );
        for name in ["stone", "glass"] {
            p.write(
                &format!("assets/minecraft/models/block/{name}.json"),
                &format!(r#"{{"parent": "block/cube", "textures": {{"all": "block/{name}"}}}}"#),
            );
            p.write(
                &format!("assets/minecraft/blockstates/{name}.json"),
                &format!(r#"{{"variants": {{"": {{"model": "block/{name}"}}}}}}"#),
            );
        }
        p.write(
            "assets/minecraft/models/block/water.json",
            r#"{"textures": {"particle": "block/water_still"}}"#,
        );
        p.write(
            "assets/minecraft/blockstates/water.json",
            r#"{"variants": {"": {"model": "block/water"}}}"#,
        );
        let png = |name: &str, f: &dyn Fn(u32, u32) -> [u8; 4]| {
            let path =
                p.0.join(format!("assets/minecraft/textures/block/{name}.png"));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            image::RgbaImage::from_fn(16, 16, |x, y| image::Rgba(f(x, y)))
                .save(path)
                .unwrap();
        };
        png("stone", &|_, _| [100, 100, 100, 255]);
        // Glass: a transparent checkerboard of 4-texel squares (cutout), opaque green elsewhere.
        png("glass", &|x, y| {
            if (x / 4 + y / 4) % 2 == 0 {
                [0, 0, 0, 0]
            } else {
                [0, 200, 0, 255]
            }
        });
        png("water_still", &|_, _| [60, 90, 200, 180]);
        p
    }

    fn write(&self, rel: &str, data: &str) {
        let path = self.0.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, data).unwrap();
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
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("shadow test"),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .ok()?;
    Some(GpuContext { device, queue })
}

#[test]
fn the_shadow_pass_fills_shadowtex_and_shadowcolor() {
    let Some(gpu) = gpu() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    // World: a stone floor (top at y 1) and, at y 4, stone, water and glass blocks.
    let rp = ResourcePack::new();
    let mut stack = AssetStack::new();
    stack.push(AssetSource::ResourcePack(rp.0.clone())).unwrap();
    let mut grid = BlockGrid::new(Selection::new(IVec3::new(-16, -2, -8), IVec3::new(8, 8, 8)));
    let mut put = |pos: IVec3, state: BlockState| {
        let id = grid.states_mut().intern(state).unwrap();
        grid.set(pos, id);
    };
    for x in -12..=4 {
        for z in -6..=6 {
            put(IVec3::new(x, 0, z), BlockState::new("minecraft:stone"));
        }
    }
    let stone = IVec3::new(0, 4, 0);
    let water = IVec3::new(0, 4, -4);
    let glass = IVec3::new(0, 4, 4);
    put(stone, BlockState::new("minecraft:stone"));
    put(water, BlockState::new("minecraft:water").with("level", "0"));
    put(glass, BlockState::new("minecraft:glass"));
    let assets = MeshAssets::build(&stack, grid.states());
    let mesh = mesh_world(&grid, &assets);
    let atlas = Atlas::from_array(assets.textures(), 8192).unwrap();
    let pack_mesh = geometry::build(&mesh, &grid, &atlas, &BlockIdMap::default());

    // The consts live in an include the shadow program pulls in.
    let files: BTreeMap<String, Vec<u8>> = [
        ("shadow.vsh", SHADOW_VSH),
        ("shadow.fsh", SHADOW_FSH),
        ("gbuffers_terrain.vsh", TERRAIN_VSH),
        ("gbuffers_terrain.fsh", TERRAIN_FSH),
        ("lib/settings.glsl", SHADOW_CONSTS),
    ]
    .iter()
    .map(|(p, s)| (p.to_string(), s.as_bytes().to_vec()))
    .collect();
    let pack = ShaderPack::from_files("shadows".into(), files, &Environment::default());
    let mut renderer = ShaderPackRenderer::new(&gpu, &pack).unwrap();
    assert!(renderer.errors().is_empty(), "{:?}", renderer.errors());
    assert!(renderer.has_shadow_pass());
    let settings = renderer.shadow_settings().clone();
    assert_eq!((settings.resolution, settings.distance), (512, 32.0));
    assert_eq!(
        renderer.program_names()[..3],
        ["shadow", "shadow", "shadow"],
        "solid, cutout and water fall back to shadow"
    );
    renderer.upload_world(&gpu, &pack_mesh, &atlas);

    // Sun in the east (+x) at 60°: shadows fall west. The camera looks east from the west,
    // so every shadow is in front of the block casting it.
    let mut scene = Scene::default();
    scene.sun.azimuth = 90.0;
    scene.sun.altitude = 60.0;
    scene.camera.position = Vec3::new(-10.0, 10.0, 0.5);
    scene.camera.yaw = -90.0;
    scene.camera.pitch = 38.0;
    scene.camera.fov_y = 70.0;
    let light = scene.sun.direction();
    assert!(light.x > 0.4 && light.y > 0.8, "{light}");
    let inputs = FrameInputs {
        scene: &scene,
        resolution: (W, H),
        frame_counter: 0,
        frame_time_counter: 0.0,
        render_distance: 64.0,
        eye_light: Light::FALLBACK,
        eye_in_water: false,
        atlas_size: renderer.atlas_size(),
        shadow_distance: renderer.shadow_distance(),
        shadow_interval: renderer.shadow_interval(),
    };
    renderer.render(&gpu, &inputs).unwrap();
    let pixels = aktis_render::readback::read_rgba8(&gpu, renderer.output().unwrap()).unwrap();
    if let Ok(dir) = std::env::var("AKTIS_TEST_PNG_DIR") {
        let path = std::path::Path::new(&dir).join("shadow_handmade.png");
        aktis_render::export::write_png(&path, W, H, &pixels).unwrap();
        eprintln!("saved {}", path.display());
    }

    let u = frame(&inputs);
    let m4 = |n: &str| match u.get(n) {
        Some(Value::Mat4(m)) => *m,
        _ => panic!("{n}"),
    };
    let view_proj: Mat4 = m4("gbufferProjection") * m4("gbufferModelView");
    let project = |p: Vec3| -> (u32, u32) {
        let c = view_proj * Vec4::from((p - scene.camera.position, 1.0));
        let ndc = c.truncate() / c.w;
        assert!(ndc.x.abs() < 1.0 && ndc.y.abs() < 1.0, "{p} is off screen");
        let x = ((ndc.x * 0.5 + 0.5) * W as f32) as u32;
        let y = ((0.5 - ndc.y * 0.5) * H as f32) as u32;
        (x.min(W - 1), y.min(H - 1))
    };
    let px = |p: Vec3| -> [u8; 4] {
        let (x, y) = project(p);
        let i = ((y * W + x) * 4) as usize;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    };
    // Where the light through a block's centre meets the floor (y 1).
    let shadow_of = |block: IVec3| {
        let c = block.as_vec3() + Vec3::splat(0.5);
        c - light * ((c.y - 1.0) / light.y)
    };
    let near = |a: u8, b: f32| (f32::from(a) - b).abs() <= 3.0;

    // Open floor: lit in both maps; shadowcolor0 holds the floor's own blue (100).
    let open = px(Vec3::new(-7.0, 1.0, 0.5));
    assert_eq!(open[..2], [255, 255], "open floor is lit {open:?}");
    assert!(near(open[2], 100.0), "{open:?}");

    // Under the stone block: shadowed in both maps; shadowcolor0 = stone (100).
    let s = px(shadow_of(stone));
    assert_eq!(s[..2], [0, 0], "stone shadow {s:?}");
    assert!(near(s[2], 100.0), "{s:?}");

    // Under the water: only shadowtex0 has it; shadowcolor0 = water blended over the
    // floor (200 × a + floor × (1 − a), a = 180/255). Both faces are drawn, so the ray
    // through the block crosses its bottom and top faces: one layer if the top face comes
    // first (the bottom then fails the depth test), two if the bottom does.
    let a = 180.0 / 255.0;
    let one = 200.0 * a + 100.0 * (1.0 - a);
    let two = 200.0 * a + one * (1.0 - a);
    let w = px(shadow_of(water));
    assert_eq!(w[..2], [0, 255], "water shadow is in shadowtex0 only {w:?}");
    assert!(
        near(w[2], one) || near(w[2], two),
        "{w:?} vs {one} or {two}"
    );

    // Under the glass: the shadow program's cutout alpha test leaves holes, so its footprint has both lit
    // and shadowed pixels (an opaque block's footprint is all shadow).
    let centre = shadow_of(glass);
    let (mut lit, mut dark) = (0, 0);
    let (mut stone_lit, mut stone_dark) = (0, 0);
    for i in -3..=3 {
        for j in -3..=3 {
            let d = Vec3::new(i as f32, 0.0, j as f32) * 0.1;
            match px(centre + d)[0] {
                255 => lit += 1,
                0 => dark += 1,
                v => panic!("glass shadow value {v}"),
            }
            match px(shadow_of(stone) + d)[0] {
                255 => stone_lit += 1,
                _ => stone_dark += 1,
            }
        }
    }
    // The light crosses two checkerboard faces (top and bottom), so it only gets through
    // where both are transparent: a few holes.
    assert!(
        lit >= 1 && dark > lit,
        "glass shadow: {lit} lit, {dark} dark"
    );
    assert_eq!((stone_lit, stone_dark), (0, 49), "stone footprint");
}
