//! The pipeline runner on the GPU (M5 task 7): a handmade shader pack draws a handmade world
//! through every stage, and pixels are checked where the blocks project. Skips without a GPU.
//! Every shader, model and texture here is written by the test.

use std::collections::BTreeMap;
use std::path::PathBuf;

use aktis_assets::{AssetSource, AssetStack};
use aktis_render::GpuContext;
use aktis_render::mesh::{MeshAssets, mesh_world};
use aktis_scene::Scene;
use aktis_sp::atlas::Atlas;
use aktis_sp::block_ids::BlockIdMap;
use aktis_sp::geometry::PackVertex;
use aktis_sp::runner::ShaderPackRenderer;
use aktis_sp::uniforms::{FrameInputs, Value, frame};
use aktis_sp::{Environment, ShaderPack, geometry};
use aktis_world::{BlockGrid, BlockState, Light, Selection};
use glam::{IVec3, Mat4, Vec3, Vec4};

const W: u32 = 96;
const H: u32 = 64;

/// The shader pack: (path below `shaders/`, source).
const PACK: &[(&str, &str)] = &[
    (
        "gbuffers_terrain.vsh",
        "#version 120\nvarying vec2 texcoord;\nvarying vec4 glcolor;\n\
         void main() { gl_Position = ftransform(); texcoord = (gl_TextureMatrix[0] * gl_MultiTexCoord0).xy; glcolor = gl_Color; }\n",
    ),
    (
        "gbuffers_terrain.fsh",
        "#version 120\nuniform sampler2D texture;\nvarying vec2 texcoord;\nvarying vec4 glcolor;\n\
         void main() {\n    /* DRAWBUFFERS:0 */\n    gl_FragData[0] = texture2D(texture, texcoord) * glcolor;\n}\n",
    ),
    (
        "gbuffers_water.vsh",
        "#version 120\nvoid main() { gl_Position = ftransform(); }\n",
    ),
    (
        "gbuffers_water.fsh",
        "#version 120\nvoid main() {\n    /* DRAWBUFFERS:0 */\n    gl_FragData[0] = vec4(0.0, 0.0, 1.0, 0.5);\n}\n",
    ),
    ("deferred.vsh", FULL_VSH),
    (
        "deferred.fsh",
        "#version 120\nuniform sampler2D depthtex0;\nvarying vec2 texcoord;\n\
         void main() {\n    /* DRAWBUFFERS:4 */\n    gl_FragData[0] = vec4(texture2D(depthtex0, texcoord).r < 1.0 ? 1.0 : 0.0, 0.0, 0.0, 1.0);\n}\n",
    ),
    ("composite.vsh", FULL_VSH),
    (
        "composite.fsh",
        "#version 120\nuniform sampler2D colortex0;\nuniform sampler2D depthtex0;\nuniform sampler2D depthtex1;\n\
         uniform sampler2D gaux1;\nvarying vec2 texcoord;\n\
         void main() {\n    /* DRAWBUFFERS:03 */\n    gl_FragData[0] = texture2D(colortex0, texcoord) * 2.0;\n\
             gl_FragData[1] = vec4(float(texture2D(depthtex0, texcoord).r < 1.0), float(texture2D(depthtex1, texcoord).r < 1.0), texture2D(gaux1, texcoord).r, 1.0);\n}\n",
    ),
    ("composite1.vsh", FULL_VSH),
    (
        "composite1.fsh",
        "#version 120\nuniform sampler2D colortex0;\nuniform sampler2D colortex3;\nuniform sampler2D colortex5;\n\
         varying vec2 texcoord;\n/*\nconst bool colortex5Clear = false;\n*/\n\
         void main() {\n    vec4 m = texture2D(colortex3, texcoord);\n    vec4 c = texture2D(colortex0, texcoord);\n\
             /* DRAWBUFFERS:05 */\n    gl_FragData[0] = m.r < 0.5 ? vec4(1.0, 0.0, 1.0, 1.0) : c * 0.5 + vec4(0.1, m.b * 0.2, 0.0, 0.0);\n\
             gl_FragData[1] = texture2D(colortex5, texcoord) + vec4(0.25, 0.0, 0.0, 0.0);\n}\n",
    ),
    ("final.vsh", FULL_VSH),
    (
        "final.fsh",
        "#version 120\nuniform sampler2D colortex0;\nuniform sampler2D colortex5;\nvarying vec2 texcoord;\n\
         void main() { gl_FragColor = texcoord.x < 0.1 ? texture2D(colortex5, texcoord) : texture2D(colortex0, texcoord); }\n",
    ),
];

const FULL_VSH: &str = "#version 120\nvarying vec2 texcoord;\nvoid main() { gl_Position = ftransform(); texcoord = gl_MultiTexCoord0.xy; }\n";

struct ResourcePack(PathBuf);

impl ResourcePack {
    /// A resource pack in its own temp folder. Tests run in parallel, so each needs its own
    /// `tag`: sharing one lets a test delete the files another is reading.
    fn named(tag: &str) -> Self {
        let root = std::env::temp_dir().join(format!("aktis-sp-{tag}-{}", std::process::id()));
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
        let png = |name: &str, f: &dyn Fn(u32) -> [u8; 4]| {
            let path =
                p.0.join(format!("assets/minecraft/textures/block/{name}.png"));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            image::RgbaImage::from_fn(16, 16, |x, _| image::Rgba(f(x)))
                .save(path)
                .unwrap();
        };
        png("stone", &|_| [100, 100, 100, 255]);
        // Glass: the left half fully transparent (cutout), the right half opaque green.
        png("glass", &|x| {
            if x < 8 {
                [0, 0, 0, 0]
            } else {
                [0, 200, 0, 255]
            }
        });
        png("water_still", &|_| [60, 90, 200, 180]);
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
    // Software adapters (WARP on Windows CI, llvmpipe) count as "no GPU": they are too
    // slow for these tests and WARP has crashed under them. `shaders_compile_on_any_adapter`
    // in `aktis-pt/tests/pt_gpu.rs` still compiles the shaders there.
    if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
        eprintln!("software adapter ({}); skipping", adapter.get_info().name);
        return None;
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("runner test"),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .ok()?;
    Some(GpuContext { device, queue })
}

#[test]
fn a_handmade_pack_runs_every_stage() {
    let Some(gpu) = gpu() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    // World: stone above the eye, water below it, glass to one side.
    let rp = ResourcePack::named("stages");
    let mut stack = AssetStack::new();
    stack.push(AssetSource::ResourcePack(rp.0.clone())).unwrap();
    let mut grid = BlockGrid::new(Selection::new(IVec3::new(-8, -4, -8), IVec3::new(7, 11, 7)));
    let stone = IVec3::new(0, 2, 0);
    let water = IVec3::new(0, 0, 0);
    let glass = IVec3::new(-2, 1, 0);
    for (pos, state) in [
        (stone, BlockState::new("minecraft:stone")),
        (water, BlockState::new("minecraft:water").with("level", "0")),
        (glass, BlockState::new("minecraft:glass")),
    ] {
        let id = grid.states_mut().intern(state).unwrap();
        grid.set(pos, id);
    }
    let assets = MeshAssets::build(&stack, grid.states());
    let mesh = mesh_world(&grid, &assets);
    let atlas = Atlas::from_array(assets.textures(), 8192).unwrap();
    let pack_mesh = geometry::build(
        &mesh,
        &grid,
        &atlas,
        &BlockIdMap::default(),
        &Default::default(),
    );

    let files: BTreeMap<String, Vec<u8>> = PACK
        .iter()
        .map(|(p, s)| (p.to_string(), s.as_bytes().to_vec()))
        .collect();
    let pack = ShaderPack::from_files("handmade".into(), files, &Environment::default());
    let mut renderer = ShaderPackRenderer::new(&gpu, &pack).unwrap();
    assert!(renderer.errors().is_empty(), "{:?}", renderer.errors());
    assert_eq!(
        renderer.program_names(),
        [
            "gbuffers_terrain",
            "gbuffers_terrain",
            // `gbuffers_block` and `gbuffers_block_translucent` fall back to it (M19 task 5).
            "gbuffers_terrain",
            "deferred",
            "gbuffers_water",
            "gbuffers_terrain",
            "composite",
            "composite1",
            "final"
        ]
    );
    renderer.upload_world(&gpu, &pack_mesh, &atlas);

    let mut scene = Scene::default();
    scene.camera.position = Vec3::new(0.5, 1.5, -4.0);
    scene.camera.yaw = 0.0; // looking +z
    scene.camera.pitch = 0.0;
    scene.camera.fov_y = 70.0;
    let (atlas_size, shadow_distance, shadow_interval) = (
        renderer.atlas_size(),
        renderer.shadow_distance(),
        renderer.shadow_interval(),
    );
    let inputs = |frame_counter| FrameInputs {
        scene: &scene,
        resolution: (W, H),
        frame_counter,
        frame_time_counter: 0.0,
        frame_time: 1.0 / 60.0,
        previous_camera: None,
        render_distance: 64.0,
        eye_light: Light::FALLBACK,
        eye_in_water: false,
        atlas_size,
        shadow_distance,
        shadow_interval,
        far_distance: 0.0,
        far_uniform: None,
        biome: None,
    };
    let u = frame(&inputs(0));
    let m4 = |n: &str| match u.get(n) {
        Some(Value::Mat4(m)) => *m,
        _ => panic!("{n}"),
    };
    let view_proj: Mat4 = m4("gbufferProjection") * m4("gbufferModelView");
    let fog = match u.get("fogColor") {
        Some(Value::Vec3(c)) => *c,
        _ => panic!(),
    };
    // Pixel (top-down) where a world point lands.
    let project = |p: Vec3| -> (u32, u32) {
        let c = view_proj * Vec4::from((p - scene.camera.position, 1.0));
        let ndc = c.truncate() / c.w;
        let x = ((ndc.x * 0.5 + 0.5) * W as f32) as u32;
        let y = ((0.5 - ndc.y * 0.5) * H as f32) as u32;
        (x.min(W - 1), y.min(H - 1))
    };

    let mut history = Vec::new();
    let mut pixels = Vec::new();
    for f in 0..3 {
        renderer.render(&gpu, &inputs(f)).unwrap();
        pixels = aktis_render::readback::read_rgba8(&gpu, renderer.output().unwrap()).unwrap();
        // The history strip (x < 0.1): colortex5 grows by 0.25 per frame (never cleared).
        history.push(pixels[((H / 2 * W + 2) * 4) as usize]);
    }
    if let Ok(dir) = std::env::var("AKTIS_TEST_PNG_DIR") {
        let path = std::path::Path::new(&dir).join("runner_handmade.png");
        aktis_render::export::write_png(&path, W, H, &pixels).unwrap();
        eprintln!("saved {}", path.display());
    }
    let px = |(x, y): (u32, u32)| -> [u8; 4] {
        let i = ((y * W + x) * 4) as usize;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    };
    let near = |a: u8, b: f32| (f32::from(a) - b).abs() <= 3.0;
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() / 255.0; // an RGBA8 buffer write

    // Sky (no depth after water): composite1 paints it magenta.
    assert_eq!(px((W - 2, 1))[..3], [255, 0, 255], "sky");

    // Stone (upper half: the image is upright): the atlas is sampled raw like the game's
    // textures (100 / 255), ×2 (composite),
    // ×0.5 + (0.1, 0.2 for the deferred mask) (composite1).
    let stone_px = project(Vec3::new(0.5, 2.5, 0.0));
    assert!(
        stone_px.1 < H / 2,
        "stone above the eye is in the top half: {stone_px:?}"
    );
    let lin = q(100.0 / 255.0);
    let after = q(q(lin * 2.0) * 0.5 + 0.1);
    let s = px(stone_px);
    assert!(
        near(s[0], after * 255.0),
        "stone R {s:?} vs {}",
        after * 255.0
    );
    assert!(
        near(s[1], q(q(lin * 2.0) * 0.5 + 0.2) * 255.0),
        "stone G {s:?} (deferred mask)"
    );
    assert!(near(s[2], q(q(lin * 2.0) * 0.5) * 255.0), "stone B {s:?}");

    // Every covered pixel of the stone's rectangle (front and bottom faces, edges included)
    // is stone: no texels from neighbouring atlas tiles.
    let (a, b) = (
        project(Vec3::new(0.0, 3.0, 0.0)),
        project(Vec3::new(1.0, 2.0, 0.0)),
    );
    for y in a.1.min(b.1)..=a.1.max(b.1) {
        for x in a.0.min(b.0)..=a.0.max(b.0) {
            let p = px((x, y));
            if p[..3] != [255, 0, 255] {
                assert!(
                    near(p[0], after * 255.0) && near(p[2], q(q(lin * 2.0) * 0.5) * 255.0),
                    "({x}, {y}) {p:?}"
                );
            }
        }
    }

    // Water front face (lower half): blended over the fog-coloured clear, no opaque depth
    // behind it (deferred mask 0).
    let water_px = project(Vec3::new(0.5, 0.4, 0.0));
    assert!(
        water_px.1 > H / 2,
        "water below the eye is in the bottom half: {water_px:?}"
    );
    let blend = |f: f32, w: f32| q(f * 0.5 + w * 0.5);
    let expect = |f: f32, w: f32, add: f32| q(q(blend(f, w) * 2.0) * 0.5 + add) * 255.0;
    let wpx = px(water_px);
    assert!(
        near(wpx[0], expect(fog.x, 0.0, 0.1)),
        "water R {wpx:?} fog {fog}"
    );
    assert!(near(wpx[1], expect(fog.y, 0.0, 0.0)), "water G {wpx:?}");
    assert!(near(wpx[2], expect(fog.z, 1.0, 0.0)), "water B {wpx:?}");

    // Glass: one half discarded by the alpha test (sky → magenta), the other green.
    let halves = [Vec3::new(-1.25, 1.5, 0.0), Vec3::new(-1.75, 1.5, 0.0)].map(|p| px(project(p)));
    let magenta = halves.iter().filter(|p| p[..3] == [255, 0, 255]).count();
    let green = halves.iter().filter(|p| p[1] > 150 && p[0] < 60).count();
    assert_eq!((magenta, green), (1, 1), "glass halves {halves:?}");

    // History: 0.25, 0.5, 0.75.
    assert!(
        history
            .iter()
            .zip([64.0, 128.0, 191.0])
            .all(|(&h, e)| near(h, e)),
        "{history:?}"
    );

    // M8 task 2c: the same world streamed section by section, in one-quad pages (a chunk
    // is never split, so each chunk gets a page of its own), renders the same image.
    let mut streamed = ShaderPackRenderer::new(&gpu, &pack).unwrap();
    let mut upload = ShaderPackRenderer::begin_world(&gpu, mesh.origin).with_batch_quads(1);
    let entity_ids = Default::default();
    let builder = geometry::SectionBuilder::new(&grid, &atlas, &BlockIdMap::default(), &entity_ids);
    for section in &mesh.sections {
        upload.push(&gpu, &builder.section(section, mesh.origin));
    }
    let quads = pack_mesh.vertex_count() as u64 / 4;
    // The world is one chunk: it waits on the CPU until it is complete.
    assert!(upload.uploaded_bytes() <= quads * 4 * PackVertex::SIZE);
    streamed.finish_world(&gpu, upload, &atlas);
    let mut again = Vec::new();
    for f in 0..3 {
        streamed.render(&gpu, &inputs(f)).unwrap();
        again = aktis_render::readback::read_rgba8(&gpu, streamed.output().unwrap()).unwrap();
    }
    assert!(again == pixels, "streamed upload renders differently");
}

/// M8 task 2c: `mc_Entity` and `at_midBlock` are stored packed (`PackVertex`); a pack
/// still reads the exact whole numbers, in legacy and core declarations.
#[test]
fn packed_attributes_reach_the_pack_exactly() {
    let Some(gpu) = gpu() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let rp = ResourcePack::named("packed");
    let mut stack = AssetStack::new();
    stack.push(AssetSource::ResourcePack(rp.0.clone())).unwrap();
    let mut grid = BlockGrid::new(Selection::new(IVec3::new(-8, -4, -8), IVec3::new(7, 11, 7)));
    let id = grid
        .states_mut()
        .intern(BlockState::new("minecraft:stone"))
        .unwrap();
    grid.set(IVec3::new(0, 1, 0), id);
    let assets = MeshAssets::build(&stack, grid.states());
    let mesh = mesh_world(&grid, &assets);
    let atlas = Atlas::from_array(assets.textures(), 8192).unwrap();

    for vsh in [
        // Legacy: vec4 mc_Entity (z, w default to 0, 1); at_midBlock.w = emission (stone 0).
        "#version 120\nattribute vec4 mc_Entity;\nattribute vec4 at_midBlock;\nvarying vec4 ok;\n\
         void main() { gl_Position = ftransform();\n\
           ok = vec4(float(mc_Entity == vec4(30001.0, -1.0, 0.0, 1.0)),\n\
                     float(at_midBlock.w == 0.0 && abs(at_midBlock.x) == 32.0 && abs(at_midBlock.y) == 32.0),\n\
                     float(abs(at_midBlock.z) == 32.0), 1.0); }\n",
        // Core: vec2 mc_Entity, vec3 at_midBlock.
        "#version 330 core\nin vec3 vaPosition;\nin vec2 mc_Entity;\nin vec3 at_midBlock;\n\
         uniform mat4 modelViewMatrix;\nuniform mat4 projectionMatrix;\nuniform vec3 chunkOffset;\nout vec4 ok;\n\
         void main() { gl_Position = projectionMatrix * modelViewMatrix * vec4(vaPosition + chunkOffset, 1.0);\n\
           ok = vec4(float(mc_Entity == vec2(30001.0, -1.0)),\n\
                     float(abs(at_midBlock.x) == 32.0 && abs(at_midBlock.y) == 32.0),\n\
                     float(abs(at_midBlock.z) == 32.0), 1.0); }\n",
    ] {
        let fsh = if vsh.contains("330") {
            "#version 330 core\nin vec4 ok;\nlayout(location = 0) out vec4 c;\nvoid main() { c = ok; }\n"
        } else {
            "#version 120\nvarying vec4 ok;\nvoid main() {\n    /* DRAWBUFFERS:0 */\n    gl_FragData[0] = ok;\n}\n"
        };
        let files: BTreeMap<String, Vec<u8>> = [
            ("gbuffers_terrain.vsh", vsh),
            ("gbuffers_terrain.fsh", fsh),
            ("block.properties", "block.30001=minecraft:stone\n"),
        ]
        .iter()
        .map(|(p, s)| (p.to_string(), s.as_bytes().to_vec()))
        .collect();
        let pack = ShaderPack::from_files("packed".into(), files, &Environment::default());
        let mut renderer = ShaderPackRenderer::new(&gpu, &pack).unwrap();
        assert!(renderer.errors().is_empty(), "{:?}", renderer.errors());
        let pack_mesh =
            geometry::build(&mesh, &grid, &atlas, &pack.block_ids(), &pack.entity_ids());
        renderer.upload_world(&gpu, &pack_mesh, &atlas);

        let mut scene = Scene::default();
        scene.camera.position = Vec3::new(0.5, 1.5, -3.0);
        scene.camera.yaw = 0.0;
        scene.camera.pitch = 0.0;
        scene.camera.fov_y = 70.0;
        renderer
            .render(
                &gpu,
                &FrameInputs {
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
                },
            )
            .unwrap();
        let pixels = aktis_render::readback::read_rgba8(&gpu, renderer.output().unwrap()).unwrap();
        let i = ((H / 2 * W + W / 2) * 4) as usize;
        assert_eq!(pixels[i..i + 4], [255, 255, 255, 255], "{vsh}");
    }
}

/// M6 task 1: a pass sampling 19 textures (more than Metal's 16 samplers per stage) builds,
/// because textures sampled the same way share a sampler, and reads the right textures.
#[test]
fn a_pass_with_more_textures_than_samplers_runs() {
    let Some(gpu) = gpu() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let mut decl = String::new();
    let mut sum = String::from("0.0");
    for i in 0..16 {
        decl.push_str(&format!("uniform sampler2D colortex{i};\n"));
        sum.push_str(&format!(" + texture2D(colortex{i}, texcoord).r"));
    }
    // Plus three more, each sampled differently: depth (nearest), noise (repeat), lightmap.
    let final_fsh = format!(
        "#version 120\n{decl}uniform sampler2D depthtex0;\nuniform sampler2D noisetex;\n\
         uniform sampler2D lightmap;\nvarying vec2 texcoord;\n\
         void main() {{\n\
             float n = texture2D(noisetex, texcoord).r + texture2D(lightmap, texcoord).r;\n\
             gl_FragColor = vec4({sum}, texture2D(depthtex0, texcoord).r * 0.5, n * 0.0, 1.0);\n\
         }}\n"
    );
    // composite writes colortex0–7 = 0.01 × (i + 1); colortex8–15 stay cleared (0).
    let writes: String = (0..8)
        .map(|i| format!("gl_FragData[{i}] = vec4(0.01 * {}.0);\n", i + 1))
        .collect();
    let composite_fsh = format!(
        "#version 120\nvarying vec2 texcoord;\nvoid main() {{\n{writes}}}\n/* DRAWBUFFERS:01234567 */\n"
    );
    let files: BTreeMap<String, Vec<u8>> = [
        ("composite.vsh", FULL_VSH),
        ("composite.fsh", composite_fsh.as_str()),
        ("final.vsh", FULL_VSH),
        ("final.fsh", final_fsh.as_str()),
    ]
    .iter()
    .map(|(p, s)| (p.to_string(), s.as_bytes().to_vec()))
    .collect();
    let pack = ShaderPack::from_files("many".into(), files, &Environment::default());
    let mut renderer = ShaderPackRenderer::new(&gpu, &pack).unwrap();
    assert!(renderer.errors().is_empty(), "{:?}", renderer.errors());
    assert_eq!(renderer.program_names(), ["composite", "final"]);
    let summary = renderer.program_bindings();
    let fin = summary.iter().find(|b| b.name == "final").unwrap();
    assert_eq!((fin.textures, fin.samplers), (19, 3), "{summary:?}");

    let scene = Scene::default();
    renderer
        .render(
            &gpu,
            &FrameInputs {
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
            },
        )
        .unwrap();
    let pixels = aktis_render::readback::read_rgba8(&gpu, renderer.output().unwrap()).unwrap();
    let i = ((H / 2 * W + W / 2) * 4) as usize;
    // R: 0.01 + … + 0.08 = 0.36 (each written as RGBA8, so ±1 per buffer); G: depth 1 × 0.5.
    let p = &pixels[i..i + 4];
    assert!((f32::from(p[0]) - 0.36 * 255.0).abs() <= 8.0, "{p:?}");
    assert!((f32::from(p[1]) - 127.5).abs() <= 1.0, "{p:?}");
    assert_eq!(p[2], 0, "{p:?}");
}

/// M6 task 2: the patcher's `modf` and `frexp` helpers give GLSL's results.
#[test]
fn modf_and_frexp_helpers_compute_glsl_results() {
    let Some(gpu) = gpu() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    // modf(-2.25) = -0.25, integer part -2; frexp(6.0) = 0.75 × 2^3; frexp(-0.3) =
    // -0.6 × 2^-1; modf(vec2(3.5, 0.75)).
    let final_fsh = "#version 120\nvarying vec2 texcoord;\nvoid main() {\n\
        float i; float f = modf(-2.25, i);\n\
        int e; float m = frexp(6.0, e);\n\
        int e2; float m2 = frexp(-0.3, e2);\n\
        vec2 i2; vec2 f2 = modf(vec2(3.5, 0.75), i2);\n\
        gl_FragColor = vec4(-f + (i + 2.0), m + float(e) * 0.01 - 0.03 + f2.x - 0.5,\n\
            -m2 * 0.5 + float(e2 + 1), (i2.x + f2.y) / 4.0);\n\
    }\n";
    let files: BTreeMap<String, Vec<u8>> = [("final.vsh", FULL_VSH), ("final.fsh", final_fsh)]
        .iter()
        .map(|(p, s)| (p.to_string(), s.as_bytes().to_vec()))
        .collect();
    let pack = ShaderPack::from_files("modf".into(), files, &Environment::default());
    let mut renderer = ShaderPackRenderer::new(&gpu, &pack).unwrap();
    assert!(renderer.errors().is_empty(), "{:?}", renderer.errors());
    let scene = Scene::default();
    renderer
        .render(
            &gpu,
            &FrameInputs {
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
            },
        )
        .unwrap();
    let pixels = aktis_render::readback::read_rgba8(&gpu, renderer.output().unwrap()).unwrap();
    let i = ((H / 2 * W + W / 2) * 4) as usize;
    let p = &pixels[i..i + 4];
    // R 0.25; G 0.75 + 0.03 − 0.03 + 0.5 − 0.5 = 0.75; B 0.3 + 0 = 0.3; A (3 + 0.75) / 4.
    let expect = [0.25, 0.75, 0.3, 0.9375].map(|v: f32| v * 255.0);
    for (got, want) in p.iter().zip(expect) {
        assert!((f32::from(*got) - want).abs() <= 1.0, "{p:?} vs {expect:?}");
    }
}

/// M6 task 6: custom textures (`texture.<stage>.<name>`, `customTexture.<name>`, with their
/// `.mcmeta` filtering) and per-buffer blends (`blend.<program>.<buffer>`).
#[test]
fn custom_textures_and_per_buffer_blends() {
    let Some(gpu) = gpu() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let png = |w: u32, h: u32, texels: &[[u8; 4]]| {
        let img = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba(texels[(y * w + x) as usize]));
        let mut bytes = Vec::new();
        img.write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .unwrap();
        bytes
    };
    // 2×2 checker, PNG row 0 first: red, green / blue, white.
    const CHECKER: [[u8; 4]; 4] = [
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 0, 255, 255],
        [255, 255, 255, 255],
    ];
    let checker = png(2, 2, &CHECKER);
    let ramp = png(2, 1, &[[0, 0, 0, 255], [255, 255, 255, 255]]);
    let properties = "\
texture.composite.colortex3=tex/checker.png
texture.composite.gaux1=/tex/ramp.png
customTexture.lutTex=tex/checker.png
blend.composite=ZERO ONE ZERO ONE
blend.composite.colortex7=off
";
    // deferred writes grey into colortex3: the custom texture must win over it in final.
    let deferred = "#version 120\nvarying vec2 texcoord;\n\
        void main() {\n    /* DRAWBUFFERS:3 */\n    gl_FragData[0] = vec4(0.2);\n}\n";
    // composite writes 0.25 to colortex6 (blend ZERO ONE keeps what's there: 0) and
    // colortex7 (blend off: 0.25).
    let composite = "#version 120\nvarying vec2 texcoord;\n\
        void main() {\n    /* DRAWBUFFERS:67 */\n    gl_FragData[0] = vec4(0.25);\n    gl_FragData[1] = vec4(0.25);\n}\n";
    // Top half: the checker through colortex3 (left) and lutTex (right), at coordinates
    // shifted by 1 (repeat). Bottom half: R = the ramp across [-0.5, 1.5] (linear, clamped),
    // G = colortex6, B = colortex7.
    let final_fsh = "#version 120\nuniform sampler2D colortex3;\nuniform sampler2D gaux1;\n\
        uniform sampler2D lutTex;\nuniform sampler2D colortex6;\nuniform sampler2D colortex7;\n\
        varying vec2 texcoord;\n\
        void main() {\n\
            vec2 t = texcoord;\n\
            if (t.y > 0.5) {\n\
                vec2 u = vec2(fract(t.x * 2.0), (t.y - 0.5) * 2.0) + vec2(1.0);\n\
                gl_FragColor = t.x < 0.5 ? texture2D(colortex3, u) : texture2D(lutTex, u);\n\
            } else {\n\
                gl_FragColor = vec4(texture2D(gaux1, vec2(t.x * 2.0 - 0.5, 0.5)).r,\n\
                    texture2D(colortex6, t).r, texture2D(colortex7, t).r, 1.0);\n\
            }\n\
        }\n";
    let mut files: BTreeMap<String, Vec<u8>> = [
        ("shaders.properties", properties),
        ("deferred.vsh", FULL_VSH),
        ("deferred.fsh", deferred),
        ("composite.vsh", FULL_VSH),
        ("composite.fsh", composite),
        ("final.vsh", FULL_VSH),
        ("final.fsh", final_fsh),
        (
            "tex/ramp.png.mcmeta",
            r#"{"texture": {"blur": true, "clamp": true}}"#,
        ),
    ]
    .iter()
    .map(|(p, s)| (p.to_string(), s.as_bytes().to_vec()))
    .collect();
    files.insert("tex/checker.png".into(), checker);
    files.insert("tex/ramp.png".into(), ramp);
    let pack = ShaderPack::from_files("custom".into(), files, &Environment::default());
    let mut renderer = ShaderPackRenderer::new(&gpu, &pack).unwrap();
    assert!(renderer.errors().is_empty(), "{:?}", renderer.errors());
    let scene = Scene::default();
    renderer
        .render(
            &gpu,
            &FrameInputs {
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
            },
        )
        .unwrap();
    let pixels = aktis_render::readback::read_rgba8(&gpu, renderer.output().unwrap()).unwrap();
    if let Ok(dir) = std::env::var("AKTIS_TEST_PNG_DIR") {
        let path = std::path::Path::new(&dir).join("custom_textures.png");
        aktis_render::export::write_png(&path, W, H, &pixels).unwrap();
    }
    // The pixel showing texture coordinate t (GL layout: t.y = 0 at the bottom row).
    let at = |tx: f32, ty: f32| -> [u8; 4] {
        let x = ((tx * W as f32) as u32).min(W - 1);
        let y = (((1.0 - ty) * H as f32) as u32).min(H - 1);
        let i = ((y * W + x) * 4) as usize;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    };

    // Top half: u = (fract(2x), 2(y − 0.5)), checker texel (floor(2u.x), floor(2u.y)),
    // row 0 = the PNG's first row. Both samplers, nearest (no .mcmeta), repeating.
    for (tx, ty) in [(0.1, 0.6), (0.4, 0.6), (0.1, 0.9), (0.4, 0.9)] {
        for left in [true, false] {
            let x = if left { tx } else { tx + 0.5 };
            let u = ((x * 2.0f32).fract(), (ty - 0.5) * 2.0);
            let texel = CHECKER[(u.1 * 2.0) as usize * 2 + (u.0 * 2.0) as usize];
            assert_eq!(at(x, ty), texel, "checker at ({x}, {ty}), left {left}");
        }
    }
    // Bottom half, R: the ramp is linear and clamped (blur + clamp in its .mcmeta).
    // At pixel x the coordinate is u = 2 × (x + 0.5) / W − 0.5; texel centres are at 0.25
    // and 0.75, so the ramp is clamp((u − 0.25) / 0.5).
    let r = |tx: f32| at(tx, 0.25)[0];
    assert_eq!(r(0.05), 0, "clamped to black");
    assert_eq!(r(0.95), 255, "clamped to white");
    for x in (W / 4 + 2)..(3 * W / 4 - 2) {
        let u = 2.0 * (x as f32 + 0.5) / W as f32 - 0.5;
        let want = ((u - 0.25) / 0.5).clamp(0.0, 1.0) * 255.0;
        let got = r((x as f32 + 0.5) / W as f32);
        assert!(
            (f32::from(got) - want).abs() <= 3.0,
            "ramp at x {x}: {got} vs {want}"
        );
    }
    // G: colortex6 kept the cleared 0 (ZERO ONE); B: colortex7 took 0.25 (blend off).
    let p = at(0.5, 0.25);
    assert_eq!(p[1], 0, "program blend on colortex6 {p:?}");
    assert!(
        (i32::from(p[2]) - 64).abs() <= 1,
        "per-buffer blend off on colortex7 {p:?}"
    );
}

/// M8 task 8: a handmade pack with Distant Horizons programs. `dh_terrain` paints far terrain
/// green, with red where `dhMaterialId` is `DH_BLOCK_STONE`; a composite keeps the colour
/// where `depthtex0` (detail) or `dhDepthTex0` (far terrain) has depth, paints the rest black,
/// and adds blue when `DISTANT_HORIZONS` is defined. Compiled with far terrain, far stone
/// shows yellow + blue (white); without, the far area is sky (black, no blue).
#[test]
fn distant_horizons_programs_draw_far_terrain() {
    use aktis_render::lod::{LodPalette, mesh_far};
    use aktis_sp::geometry::FarPackMesh;
    use aktis_world::lod::{Column, FarArea, FarTerrain, side};

    let Some(gpu) = gpu() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    const DH_PACK: &[(&str, &str)] = &[
        (
            "gbuffers_terrain.vsh",
            "#version 120\nvoid main() { gl_Position = ftransform(); }\n",
        ),
        (
            "gbuffers_terrain.fsh",
            "#version 120\nvoid main() {\n    /* DRAWBUFFERS:0 */\n    gl_FragData[0] = vec4(1.0, 0.0, 0.0, 1.0);\n}\n",
        ),
        (
            "dh_terrain.vsh",
            "#version 120\nuniform mat4 dhProjection;\nvarying vec4 c;\n\
             void main() {\n    gl_Position = dhProjection * gl_ModelViewMatrix * gl_Vertex;\n\
                 c = vec4(dhMaterialId == DH_BLOCK_STONE ? 1.0 : 0.0, 1.0, 0.0, 1.0);\n}\n",
        ),
        (
            "dh_terrain.fsh",
            "#version 120\nvarying vec4 c;\nvoid main() {\n    /* DRAWBUFFERS:0 */\n    gl_FragData[0] = c;\n}\n",
        ),
        ("composite.vsh", FULL_VSH),
        (
            "composite.fsh",
            "#version 120\nuniform sampler2D colortex0;\nuniform sampler2D depthtex0;\n\
             #ifdef DISTANT_HORIZONS\nuniform sampler2D dhDepthTex0;\nuniform float dhFarPlane;\n#endif\n\
             varying vec2 texcoord;\n\
             void main() {\n    vec4 c = texture2D(colortex0, texcoord);\n    bool hit = texture2D(depthtex0, texcoord).r < 1.0;\n\
                 float blue = 0.0;\n\
             #ifdef DISTANT_HORIZONS\n    hit = hit || texture2D(dhDepthTex0, texcoord).r < 1.0;\n    blue = dhFarPlane > 100.0 ? 1.0 : 0.0;\n#endif\n\
                 /* DRAWBUFFERS:0 */\n    gl_FragData[0] = vec4(hit ? c.rg : vec2(0.0), blue, 1.0);\n}\n",
        ),
    ];
    let rp = ResourcePack::named("dh");
    let mut stack = AssetStack::new();
    stack.push(AssetSource::ResourcePack(rp.0.clone())).unwrap();
    // Detail: one stone block low and to the left; far: chunks around the centre chunk,
    // columns up to y 75 (stone; dirt east of the centre, not stone).
    let mut grid = BlockGrid::new(Selection::around(IVec3::new(8, 64, 8), 1, -64, 319));
    let stone = grid
        .states_mut()
        .intern(BlockState::new("minecraft:stone"))
        .unwrap();
    let dirt = grid
        .states_mut()
        .intern(BlockState::new("minecraft:dirt"))
        .unwrap();
    grid.set(IVec3::new(6, 66, 12), stone);
    let area = FarArea {
        center: (0, 0),
        detail_radius: 1,
        far_radius: 4,
    };
    let column = |state| Column {
        top: 75,
        state,
        floor: 75,
        floor_state: aktis_world::AIR,
        biome: aktis_world::PLAINS,
    };
    let mut chunks = Vec::new();
    for cz in -4..=4 {
        for cx in -4..=4 {
            if let Some(level) = area.level(cx, cz) {
                let state = if cx > 1 { dirt } else { stone };
                chunks.push((
                    cx,
                    cz,
                    level,
                    vec![column(state); side(level) * side(level)],
                ));
            }
        }
    }
    let far = FarTerrain::from_chunks(area, chunks);
    let assets = MeshAssets::build(&stack, grid.states());
    let mesh = mesh_world(&grid, &assets);
    let atlas = Atlas::from_array(assets.textures(), 8192).unwrap();
    let palette = LodPalette::from_colors(
        vec![[0.5; 3]; grid.states().len()],
        vec![false; grid.states().len()],
    );
    let far_mesh = FarPackMesh::build(&mesh_far(&far, &palette), grid.states(), mesh.origin);
    assert!(!far_mesh.solid.is_empty());

    let files: BTreeMap<String, Vec<u8>> = DH_PACK
        .iter()
        .map(|(p, s)| (p.to_string(), s.as_bytes().to_vec()))
        .collect();
    let mut scene = Scene::default();
    scene.camera.position = Vec3::new(8.5, 70.0, 8.5);
    scene.camera.yaw = 0.0; // looking +z
    scene.camera.pitch = 0.0;
    scene.camera.fov_y = 70.0;
    let render = |distant_horizons: bool| {
        let env = Environment {
            distant_horizons,
            ..Environment::default()
        };
        let pack = ShaderPack::from_files("dh".into(), files.clone(), &env);
        let mut renderer = ShaderPackRenderer::new(&gpu, &pack).unwrap();
        assert!(renderer.errors().is_empty(), "{:?}", renderer.errors());
        assert_eq!(renderer.has_dh_programs(), distant_horizons);
        renderer.upload_world(
            &gpu,
            &geometry::build(
                &mesh,
                &grid,
                &atlas,
                &BlockIdMap::default(),
                &Default::default(),
            ),
            &atlas,
        );
        if renderer.has_dh_programs() {
            let sel = grid.selection();
            renderer.upload_far(&gpu, mesh.origin, &far_mesh, 64.0, (sel.min, sel.max));
            assert!(renderer.far_gpu_bytes() > 0);
        }
        renderer
            .render(
                &gpu,
                &FrameInputs {
                    scene: &scene,
                    resolution: (W, H),
                    frame_counter: 0,
                    frame_time_counter: 0.0,
                    frame_time: 1.0 / 60.0,
                    previous_camera: None,
                    render_distance: 24.0,
                    eye_light: Light::FALLBACK,
                    eye_in_water: false,
                    atlas_size: renderer.atlas_size(),
                    shadow_distance: renderer.shadow_distance(),
                    shadow_interval: renderer.shadow_interval(),
                    far_distance: renderer.far_distance(),
                    far_uniform: None,
                    biome: None,
                },
            )
            .unwrap();
        aktis_render::readback::read_rgba8(&gpu, renderer.output().unwrap()).unwrap()
    };
    let px = |rgba: &[u8], x: u32, y: u32| -> [u8; 3] {
        let i = ((y * W + x) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2]]
    };
    let with = render(true);
    if let Ok(dir) = std::env::var("AKTIS_TEST_PNG_DIR") {
        let path = std::path::Path::new(&dir).join("runner_dh.png");
        aktis_render::export::write_png(&path, W, H, &with).unwrap();
        eprintln!("saved {}", path.display());
    }
    // Straight ahead (+z): the far stone wall 24 blocks away (top 6 blocks above the eye)
    // → red + green + blue.
    assert_eq!(
        px(&with, W / 2, H / 2),
        [255, 255, 255],
        "far stone, DH defined"
    );
    // Top row: sky above the far terrain (14° up, the field of view reaches 35°).
    assert_eq!(px(&with, W / 2, 0), [0, 0, 255], "sky");
    // Far dirt (east, at the left edge looking +z) is green + blue, the detail stone block
    // red + blue.
    let count =
        |rgba: &[u8], c: [u8; 3]| (0..W * H).filter(|&i| px(rgba, i % W, i / W) == c).count();
    assert!(count(&with, [0, 255, 255]) > 0, "far dirt isn't stone");
    assert!(count(&with, [255, 0, 255]) > 0, "the detail block");
    let without = render(false);
    assert_eq!(
        px(&without, W / 2, H / 2),
        [0, 0, 0],
        "no far terrain without DH"
    );
    assert!(
        count(&without, [255, 0, 0]) > 0,
        "the detail block, no blue"
    );
}

/// A live reload (M22 task 5): rewriting only the changed chunks' ranges renders exactly
/// what a fresh upload of the new world renders, also when a chunk outgrows its page.
#[test]
fn updating_changed_chunks_renders_like_a_fresh_upload() {
    use aktis_render::mesh::mesh_chunks;
    use std::collections::HashSet;
    let Some(gpu) = gpu() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let rp = ResourcePack::named("update");
    let mut stack = AssetStack::new();
    stack.push(AssetSource::ResourcePack(rp.0.clone())).unwrap();
    let mut grid = BlockGrid::new(Selection::new(
        IVec3::new(-32, -4, -32),
        IVec3::new(31, 11, 31),
    ));
    let [stone, water, glass] = [
        BlockState::new("minecraft:stone"),
        BlockState::new("minecraft:water").with("level", "0"),
        BlockState::new("minecraft:glass"),
    ]
    .map(|s| grid.states_mut().intern(s).unwrap());
    for x in -32..32 {
        for z in -32..32 {
            grid.set(IVec3::new(x, -1, z), stone);
            if (x * 5 + z) % 9 == 0 {
                grid.set(IVec3::new(x, 0, z), if x > 0 { glass } else { water });
            }
        }
    }
    let assets = MeshAssets::build(&stack, grid.states());
    let atlas = Atlas::from_array(assets.textures(), 8192).unwrap();
    let ids = BlockIdMap::default();
    let entity_ids = Default::default();
    let files: BTreeMap<String, Vec<u8>> = PACK
        .iter()
        .map(|(p, s)| (p.to_string(), s.as_bytes().to_vec()))
        .collect();
    let pack = ShaderPack::from_files("handmade".into(), files, &Environment::default());
    let upload = |renderer: &mut ShaderPackRenderer,
                  grid: &BlockGrid,
                  mesh: &aktis_render::mesh::WorldMesh| {
        let builder = geometry::SectionBuilder::new(grid, &atlas, &ids, &entity_ids);
        let mut u = ShaderPackRenderer::begin_world(&gpu, mesh.origin);
        for s in &mesh.sections {
            u.push(&gpu, &builder.section(s, mesh.origin));
        }
        renderer.finish_world(&gpu, u, &atlas);
    };
    let mut kept = mesh_world(&grid, &assets);
    let mut patched = ShaderPackRenderer::new(&gpu, &pack).unwrap();
    upload(&mut patched, &grid, &kept);

    // A glass and water wall in chunk (0, 0), more quads than the pages' room.
    for x in 0..16 {
        for y in 0..10 {
            grid.set(IVec3::new(x, y, 6), if y % 2 == 0 { glass } else { water });
        }
    }
    grid.set(IVec3::new(-20, -1, -20), water);
    let chunks: HashSet<glam::IVec2> = [glam::IVec2::ZERO, glam::IVec2::new(-2, -2)]
        .iter()
        .flat_map(|&c| {
            (-1..=1).flat_map(move |dz| (-1..=1).map(move |dx| c + glam::IVec2::new(dx, dz)))
        })
        .collect();
    kept.replace_chunks(&chunks, mesh_chunks(&grid, &[], &assets, &chunks));
    let builder = geometry::SectionBuilder::new(&grid, &atlas, &ids, &entity_ids);
    let changed = chunks
        .iter()
        .map(|&c| {
            let sections = kept
                .chunk(c)
                .iter()
                .map(|s| builder.section(s, kept.origin))
                .collect();
            (c, sections)
        })
        .collect();
    patched.update_world(&gpu, changed);
    let mut fresh = ShaderPackRenderer::new(&gpu, &pack).unwrap();
    upload(&mut fresh, &grid, &mesh_world(&grid, &assets));

    let mut scene = Scene::default();
    scene.camera.position = Vec3::new(8.0, 6.0, -10.0);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 25.0;
    scene.camera.fov_y = 80.0;
    let render = |r: &mut ShaderPackRenderer| {
        let mut pixels = Vec::new();
        for f in 0..3 {
            let inputs = FrameInputs {
                scene: &scene,
                resolution: (W, H),
                frame_counter: f,
                frame_time_counter: 0.0,
                frame_time: 1.0 / 60.0,
                previous_camera: None,
                render_distance: 64.0,
                eye_light: Light::FALLBACK,
                eye_in_water: false,
                atlas_size: r.atlas_size(),
                shadow_distance: r.shadow_distance(),
                shadow_interval: r.shadow_interval(),
                far_distance: 0.0,
                far_uniform: None,
                biome: None,
            };
            r.render(&gpu, &inputs).unwrap();
            pixels = aktis_render::readback::read_rgba8(&gpu, r.output().unwrap()).unwrap();
        }
        pixels
    };
    let (a, b) = (render(&mut patched), render(&mut fresh));
    let off = a.iter().zip(&b).filter(|(x, y)| x != y).count();
    assert_eq!(off, 0, "{off} bytes differ");
    assert!(
        patched.world_gpu_bytes() > fresh.world_gpu_bytes(),
        "a page was added"
    );
}
