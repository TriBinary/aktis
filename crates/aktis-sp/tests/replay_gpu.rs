//! Vertex replays on the GPU (M24 task 3, ADR 0054): a handmade pack's shadow vertex stage
//! writes a custom image once per quad, the way voxelising packs (BSL, Complementary)
//! fill their voxel maps. The writes land through the replay, also for a block far outside
//! the shadow map, where the draw makes no fragments. Skips without a GPU. Every shader,
//! model and texture here is written by the test.

use std::collections::BTreeMap;
use std::path::PathBuf;

use aktis_assets::{AssetSource, AssetStack};
use aktis_render::GpuContext;
use aktis_render::mesh::{MeshAssets, mesh_world};
use aktis_scene::Scene;
use aktis_sp::atlas::Atlas;
use aktis_sp::block_ids::BlockIdMap;
use aktis_sp::runner::ShaderPackRenderer;
use aktis_sp::uniforms::FrameInputs;
use aktis_sp::{Environment, ShaderPack, geometry};
use aktis_world::{BlockGrid, BlockState, Light, Selection};
use glam::{IVec3, Vec3};

/// The output is the voxel image itself: 128 × 16 texels, one per block column (x + 32)
/// and height (y).
const W: u32 = 128;
const H: u32 = 16;

/// Writes `mc_Entity.x` at the block's texel, from the first vertex of each quad, with the
/// block's position from `gl_Vertex` + `at_midBlock` (camera-relative) + `cameraPosition`.
const SHADOW_VSH: &str = "#version 130
const float shadowDistance = 16.0;
const int shadowMapResolution = 256;
attribute vec4 mc_Entity;
attribute vec4 at_midBlock;
uniform vec3 cameraPosition;
layout(r32ui) uniform writeonly uimage2D voxels;
void main() {
    vec3 block = floor(gl_Vertex.xyz + at_midBlock.xyz / 64.0 + cameraPosition);
    if (gl_VertexID % 4 == 0) {
        imageStore(voxels, ivec2(int(block.x) + 32, int(block.y)), uvec4(uint(mc_Entity.x), 0u, 0u, 0u));
    }
    gl_Position = ftransform();
}
";
const SHADOW_FSH: &str = "#version 120
void main() { gl_FragData[0] = vec4(1.0); }
/* DRAWBUFFERS:0 */
";
const FINAL_VSH: &str = "#version 120
void main() { gl_Position = ftransform(); }
";
const FINAL_FSH: &str = "#version 130
uniform usampler2D voxelsampler;
void main() {
    uint v = texelFetch(voxelsampler, ivec2(gl_FragCoord.xy), 0).r;
    gl_FragColor = vec4(float(v) / 255.0, 0.0, 0.0, 1.0);
}
";

const NEAR: IVec3 = IVec3::new(0, 4, 0);
/// 60 blocks east: far outside the 16-block shadow map around the camera.
const FAR: IVec3 = IVec3::new(60, 4, 0);

struct ResourcePack(PathBuf);

impl ResourcePack {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("aktis-sp-replay-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let p = Self(root);
        p.write("pack.mcmeta", r#"{"pack":{"description":""}}"#);
        p.write(
            "assets/minecraft/models/block/stone.json",
            r##"{"textures": {"all": "block/stone"}, "elements": [{"from": [0,0,0], "to": [16,16,16], "faces": {
                "down": {"texture": "#all", "cullface": "down"}, "up": {"texture": "#all", "cullface": "up"},
                "north": {"texture": "#all", "cullface": "north"}, "south": {"texture": "#all", "cullface": "south"},
                "west": {"texture": "#all", "cullface": "west"}, "east": {"texture": "#all", "cullface": "east"}}}]}"##,
        );
        p.write(
            "assets/minecraft/blockstates/stone.json",
            r#"{"variants": {"": {"model": "block/stone"}}}"#,
        );
        let path = p.0.join("assets/minecraft/textures/block/stone.png");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        image::RgbaImage::from_pixel(16, 16, image::Rgba([100, 100, 100, 255]))
            .save(path)
            .unwrap();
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
    if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
        eprintln!("software adapter ({}); skipping", adapter.get_info().name);
        return None;
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("replay test"),
        required_limits: adapter.limits(),
        required_features: adapter.features() & aktis_sp::OPTIONAL_FEATURES,
        ..Default::default()
    }))
    .ok()?;
    Some(GpuContext { device, queue })
}

#[test]
fn vertex_stage_image_writes_land_through_the_replay() {
    let Some(gpu) = gpu() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let rp = ResourcePack::new();
    let mut stack = AssetStack::new();
    stack.push(AssetSource::ResourcePack(rp.0.clone())).unwrap();
    let mut grid = BlockGrid::new(Selection::new(IVec3::new(-8, 0, -8), IVec3::new(72, 8, 8)));
    for pos in [NEAR, FAR] {
        let id = grid
            .states_mut()
            .intern(BlockState::new("minecraft:stone"))
            .unwrap();
        grid.set(pos, id);
    }
    let assets = MeshAssets::build(&stack, grid.states());
    let mesh = mesh_world(&grid, &assets);
    let atlas = Atlas::from_array(assets.textures(), 8192).unwrap();
    let ids = BlockIdMap::parse("block.7=stone\n", &Default::default());
    let pack_mesh = geometry::build(&mesh, &grid, &atlas, &ids, &Default::default());

    let files: BTreeMap<String, Vec<u8>> = [
        (
            "shaders.properties",
            "image.voxels = voxelsampler red_integer r32ui unsigned_int true false 128 16\n",
        ),
        ("block.properties", "block.7=stone\n"),
        ("shadow.vsh", SHADOW_VSH),
        ("shadow.fsh", SHADOW_FSH),
        ("final.vsh", FINAL_VSH),
        ("final.fsh", FINAL_FSH),
    ]
    .iter()
    .map(|(p, s)| (p.to_string(), s.as_bytes().to_vec()))
    .collect();
    let pack = ShaderPack::from_files("replay".into(), files, &Environment::default());
    let mut renderer = ShaderPackRenderer::new(&gpu, &pack).unwrap();
    assert!(renderer.errors().is_empty(), "{:?}", renderer.errors());
    assert!(renderer.has_shadow_pass());
    renderer.upload_world(&gpu, &pack_mesh, &atlas);

    let mut scene = Scene::default();
    scene.camera.position = Vec3::new(0.5, 6.0, 0.5);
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
    assert_eq!(renderer.shadow_distance(), 16.0);
    renderer.render(&gpu, &inputs).unwrap();
    let pixels = aktis_render::readback::read_rgba8(&gpu, renderer.output().unwrap()).unwrap();
    if let Ok(dir) = std::env::var("AKTIS_TEST_PNG_DIR") {
        let path = std::path::Path::new(&dir).join("replay_handmade.png");
        aktis_render::export::write_png(&path, W, H, &pixels).unwrap();
    }
    // Readback is top-down, the image bottom-up (GL).
    let voxel = |b: IVec3| {
        let (x, y) = ((b.x + 32) as u32, H - 1 - b.y as u32);
        pixels[((y * W + x) * 4) as usize]
    };
    let written: Vec<(u32, u32)> = (0..H)
        .flat_map(|y| (0..W).map(move |x| (x, H - 1 - y)))
        .filter(|&(x, gl_y)| pixels[(((H - 1 - gl_y) * W + x) * 4) as usize] != 0)
        .collect();
    assert_eq!(voxel(NEAR), 7, "the block in the shadow map: {written:?}");
    assert_eq!(voxel(FAR), 7, "the block outside it: {written:?}");
    assert_eq!(written.len(), 2, "nothing else: {written:?}");
}
