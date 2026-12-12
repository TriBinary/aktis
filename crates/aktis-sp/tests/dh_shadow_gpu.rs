//! `dh_shadow` on the GPU (M19 task 4): a handmade pack draws far terrain into the shadow
//! map, and the detail floor reads it back. East of the detail area a far stone pillar and a
//! far water pillar stand in the low sun; a tall far column inside the detail area must be
//! left out (the detail terrain casts there). Pixels are checked exactly. Skips without a
//! GPU. Every shader, model and texture here is written by the test.

use std::collections::BTreeMap;
use std::path::PathBuf;

use aktis_assets::{AssetSource, AssetStack};
use aktis_render::GpuContext;
use aktis_render::lod::{LodPalette, mesh_far};
use aktis_render::mesh::{MeshAssets, mesh_world};
use aktis_scene::Scene;
use aktis_sp::atlas::Atlas;
use aktis_sp::block_ids::BlockIdMap;
use aktis_sp::geometry::FarPackMesh;
use aktis_sp::runner::ShaderPackRenderer;
use aktis_sp::uniforms::FrameInputs;
use aktis_sp::{Environment, ShaderPack, geometry};
use aktis_world::lod::{Column, FarArea, FarTerrain, side};
use aktis_world::{BlockGrid, BlockState, Light, Selection};
use glam::{IVec3, Vec3};

const W: u32 = 320;
const H: u32 = 240;

const SHADOW_VSH: &str = "#version 120
void main() { gl_Position = ftransform(); }
";
/// Detail terrain in the shadow pass: shadowcolor0 red 0.
const SHADOW_FSH: &str = "#version 120
const int shadowMapResolution = 1024;
const float shadowDistance = 128.0;
void main() { gl_FragData[0] = vec4(0.0, 0.0, 0.0, 1.0); }
/* DRAWBUFFERS:0 */
";
/// Far terrain in the shadow pass: shadowcolor0 red 1 on far stone (`dhMaterialId`).
const DH_SHADOW_VSH: &str = "#version 120
varying float stone;
void main() {
    gl_Position = ftransform();
    stone = dhMaterialId == DH_BLOCK_STONE ? 1.0 : 0.0;
}
";
const DH_SHADOW_FSH: &str = "#version 120
varying float stone;
void main() { gl_FragData[0] = vec4(stone, 0.0, 0.0, 1.0); }
/* DRAWBUFFERS:0 */
";
/// The floor writes R = lit by shadowtex0, G = lit by shadowtex1, B = its row (64, 128,
/// 192 for z in −15..−1, 1..15, 17..31; 0 near an edge) + 32 when shadowcolor0 says stone.
const TERRAIN_VSH: &str = "#version 120
uniform mat4 shadowModelView;
uniform mat4 shadowProjection;
uniform vec3 cameraPosition;
varying vec4 shadowPos;
varying vec3 worldPos;
void main() {
    gl_Position = ftransform();
    shadowPos = shadowProjection * shadowModelView * vec4(gl_Vertex.xyz, 1.0);
    worldPos = gl_Vertex.xyz + cameraPosition;
}
";
const TERRAIN_FSH: &str = "#version 120
const vec4 colortex0ClearColor = vec4(0.0, 0.0, 0.0, 1.0);
uniform sampler2D shadowtex0;
uniform sampler2D shadowtex1;
uniform sampler2D shadowcolor0;
varying vec4 shadowPos;
varying vec3 worldPos;
void main() {
    vec3 c = shadowPos.xyz / shadowPos.w * 0.5 + 0.5;
    float z = c.z - 0.002;
    float lit0 = float(z <= texture2D(shadowtex0, c.xy).r);
    float lit1 = float(z <= texture2D(shadowtex1, c.xy).r);
    float row = 0.0;
    if (worldPos.x > -15.0 && worldPos.x < 31.0) {
        if (worldPos.z > -15.0 && worldPos.z < -1.0) row = 1.0;
        else if (worldPos.z > 1.0 && worldPos.z < 15.0) row = 2.0;
        else if (worldPos.z > 17.0 && worldPos.z < 31.0) row = 3.0;
    }
    float stone = texture2D(shadowcolor0, c.xy).r > 0.5 ? 32.0 : 0.0;
    gl_FragData[0] = vec4(lit0, lit1, row > 0.0 ? (row * 64.0 + stone) / 255.0 : 0.0, 1.0);
}
/* DRAWBUFFERS:0 */
";

struct ResourcePack(PathBuf);

impl ResourcePack {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("aktis-sp-dh-shadow-{}", std::process::id()));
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
        label: Some("dh_shadow test"),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .ok()?;
    Some(GpuContext { device, queue })
}

#[test]
fn far_terrain_casts_shadows_with_dh_shadow() {
    let Some(gpu) = gpu() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    // Detail: a stone floor at y 64 over chunks −1..1 (x and z −16..31).
    let mut grid = BlockGrid::new(Selection::around(IVec3::new(8, 64, 8), 1, -64, 319));
    let stone = grid
        .states_mut()
        .intern(BlockState::new("minecraft:stone"))
        .unwrap();
    let water = grid
        .states_mut()
        .intern(BlockState::new("minecraft:water"))
        .unwrap();
    for z in -16..32 {
        for x in -16..32 {
            grid.set(IVec3::new(x, 64, z), stone);
        }
    }
    // Far terrain over every chunk out to 4 (the detail area too, as the app uploads it):
    // low ground (y 40, under the floor), a stone pillar to y 120 east of row 3 (chunk 2, 1),
    // a water pillar east of row 1 (chunk 2, −1) and a stone pillar inside the detail area
    // (chunk 0, 0) that would shadow row 2 if it were drawn.
    let area = FarArea {
        center: (0, 0),
        detail_radius: -1,
        far_radius: 4,
    };
    let column = |top, state| Column {
        top,
        state,
        floor: if state == water { 40 } else { top },
        floor_state: if state == water {
            stone
        } else {
            aktis_world::AIR
        },
        biome: aktis_world::PLAINS,
    };
    let mut chunks = Vec::new();
    for cz in -4..=4 {
        for cx in -4..=4 {
            let level = area.level(cx, cz).unwrap();
            let col = match (cx, cz) {
                (2, 1) | (0, 0) => column(120, stone),
                (2, -1) => column(120, water),
                _ => column(40, stone),
            };
            chunks.push((cx, cz, level, vec![col; side(level) * side(level)]));
        }
    }
    let far = FarTerrain::from_chunks(area, chunks);
    let rp = ResourcePack::new();
    let mut stack = AssetStack::new();
    stack.push(AssetSource::ResourcePack(rp.0.clone())).unwrap();
    let assets = MeshAssets::build(&stack, grid.states());
    let mesh = mesh_world(&grid, &assets);
    let atlas = Atlas::from_array(assets.textures(), 8192).unwrap();
    let water_flags = (0..grid.states().len())
        .map(|i| i == usize::from(water))
        .collect();
    let palette = LodPalette::from_colors(vec![[0.5; 3]; grid.states().len()], water_flags);
    let far_mesh = FarPackMesh::build(&mesh_far(&far, &palette), grid.states(), mesh.origin);
    assert!(!far_mesh.solid.is_empty() && !far_mesh.water.is_empty());

    // Low sun in the east (45°): the pillars' shadows cross the whole floor westwards.
    let mut scene = Scene::default();
    scene.sun.azimuth = 90.0;
    scene.sun.altitude = 45.0;
    scene.camera.position = Vec3::new(8.0, 110.0, 8.0);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 89.0; // Minecraft pitch: positive looks down
    scene.camera.fov_y = 70.0;

    let render = |properties: &str| {
        let files: BTreeMap<String, Vec<u8>> = [
            ("shaders.properties", properties),
            ("shadow.vsh", SHADOW_VSH),
            ("shadow.fsh", SHADOW_FSH),
            ("dh_shadow.vsh", DH_SHADOW_VSH),
            ("dh_shadow.fsh", DH_SHADOW_FSH),
            ("gbuffers_terrain.vsh", TERRAIN_VSH),
            ("gbuffers_terrain.fsh", TERRAIN_FSH),
        ]
        .iter()
        .map(|(p, s)| (p.to_string(), s.as_bytes().to_vec()))
        .collect();
        let env = Environment {
            distant_horizons: true,
            ..Environment::default()
        };
        let pack = ShaderPack::from_files("dh_shadow".into(), files, &env);
        let mut renderer = ShaderPackRenderer::new(&gpu, &pack).unwrap();
        assert!(renderer.errors().is_empty(), "{:?}", renderer.errors());
        let names: Vec<String> = renderer
            .program_names()
            .iter()
            .map(|s| s.to_string())
            .collect();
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
        let sel = grid.selection();
        renderer.upload_far(&gpu, mesh.origin, &far_mesh, 64.0, (sel.min, sel.max));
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
        let rgba = aktis_render::readback::read_rgba8(&gpu, renderer.output().unwrap()).unwrap();
        (names, rgba)
    };
    // Per row: the distinct (lit0, lit1, stone) values its pixels show.
    let rows = |rgba: &[u8]| -> [Vec<[u8; 3]>; 3] {
        let mut out: [Vec<[u8; 3]>; 3] = Default::default();
        for px in rgba.as_chunks::<4>().0 {
            let (row, stone) = (px[2] / 64, px[2] % 64 == 32);
            if (1..=3).contains(&row) {
                let v = [px[0], px[1], u8::from(stone)];
                let list = &mut out[usize::from(row - 1)];
                if !list.contains(&v) {
                    list.push(v);
                }
            }
        }
        out
    };

    let (names, on) = render("");
    if let Ok(dir) = std::env::var("AKTIS_TEST_PNG_DIR") {
        let path = std::path::Path::new(&dir).join("dh_shadow.png");
        aktis_render::export::write_png(&path, W, H, &on).unwrap();
        eprintln!("saved {}", path.display());
    }
    assert_eq!(
        names.iter().filter(|n| *n == "dh_shadow").count(),
        2,
        "land and water: {names:?}"
    );
    let r = rows(&on);
    assert_eq!(
        r[0],
        [[0, 255, 0]],
        "row 1: far water shadows in shadowtex0 only"
    );
    assert_eq!(
        r[1],
        [[255, 255, 0]],
        "row 2: the far column inside the detail area is left out"
    );
    assert_eq!(
        r[2],
        [[0, 0, 1]],
        "row 3: the far stone pillar shadows both maps, its material in shadowcolor0"
    );

    // `dhShadow.enabled = false`: no far terrain in the shadow map.
    let (names, off) = render("#ifdef DISTANT_HORIZONS\ndhShadow.enabled = false\n#endif\n");
    assert!(!names.iter().any(|n| n == "dh_shadow"), "{names:?}");
    let r = rows(&off);
    for (i, row) in r.iter().enumerate() {
        assert_eq!(row, &[[255, 255, 0]], "row {} with dh_shadow off", i + 1);
    }
}
