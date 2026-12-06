//! Entity, block-entity and beacon-beam programs on the GPU (M19 task 5). A handmade mesh
//! holds one flat quad per kind side by side: terrain, entities of three types (two listed
//! in `entity.properties`, one not), a blended entity, a block entity (opaque and blended)
//! and a beacon beam. Each program writes its own code, `entityId`, `blockEntityId` and
//! `renderStage`; the image must show exactly those values. The final pass also reports
//! the largest `entityId` and `blockEntityId` in the shadow map, so the test sees which
//! groups cast shadows and that `shadowEntities` / `shadowBlockEntities` = false turn them
//! off; that test skips without a GPU, the grouping test runs anywhere. Every shader and
//! quad here is written by the test.

use std::collections::{BTreeMap, BTreeSet};

use aktis_assets::{AssetStack, Direction};
use aktis_render::GpuContext;
use aktis_render::mesh::{
    EntityType, MeshAssets, MeshData, QuadKind, QuadOrigin, SectionMesh, Vertex, WorldMesh,
};
use aktis_scene::Scene;
use aktis_sp::atlas::Atlas;
use aktis_sp::runner::ShaderPackRenderer;
use aktis_sp::uniforms::FrameInputs;
use aktis_sp::{Environment, ShaderPack, geometry};
use aktis_world::{BlockGrid, BlockId, BlockState, Light, Selection};
use glam::{IVec3, Vec2, Vec3};

const W: u32 = 320;
const H: u32 = 240;

const VSH: &str = "#version 120\nvoid main() { gl_Position = ftransform(); }\n";

/// A gbuffers program writing (entityId + 2, blockEntityId + 2, code × 32 + renderStage)
/// into colortex1.
fn gbuffers_fsh(code: u32) -> String {
    format!(
        "#version 120
uniform int entityId;
uniform int blockEntityId;
uniform int renderStage;
void main() {{
    gl_FragData[0] = vec4(float(entityId + 2), float(blockEntityId + 2),
        float({code} * 32 + renderStage), 255.0) / 255.0;
}}
/* DRAWBUFFERS:1 */
"
    )
}

/// Every shadow program: (entityId + 2, blockEntityId + 2) into shadowcolor0 (cleared to 0).
const SHADOW_FSH: &str = "#version 120
const int shadowMapResolution = 128;
const float shadowDistance = 32.0;
const vec4 shadowcolor0ClearColor = vec4(0.0, 0.0, 0.0, 0.0);
uniform int entityId;
uniform int blockEntityId;
void main() {
    gl_FragData[0] = vec4(float(entityId + 2), float(blockEntityId + 2), 0.0, 255.0) / 255.0;
}
/* DRAWBUFFERS:0 */
";

const FINAL_VSH: &str = "#version 120\nvarying vec2 texcoord;\n\
void main() { gl_Position = ftransform(); texcoord = gl_MultiTexCoord0.xy; }\n";
/// colortex1, except a band at the bottom of the texture (texcoord.y < 0.05): the largest
/// red and green in shadowcolor0.
const FINAL_FSH: &str = "#version 130
uniform sampler2D colortex1;
uniform sampler2D shadowcolor0;
varying vec2 texcoord;
void main() {
    if (texcoord.y < 0.05) {
        vec2 m = vec2(0.0);
        for (int y = 0; y < 128; y++) {
            for (int x = 0; x < 128; x++) {
                m = max(m, texelFetch(shadowcolor0, ivec2(x, y), 0).rg);
            }
        }
        gl_FragColor = vec4(m, 0.0, 1.0);
    } else {
        gl_FragColor = vec4(texture2D(colortex1, texcoord).rgb, 1.0);
    }
}
";

fn pack(extra_properties: &str) -> ShaderPack {
    let properties = format!(
        "blend.gbuffers_entities_translucent=off\n\
         blend.gbuffers_block_translucent=off\n\
         blend.gbuffers_beaconbeam=off\n{extra_properties}"
    );
    let mut files: BTreeMap<String, String> = [
        ("shaders.properties", properties),
        (
            "entity.properties",
            "entity.100=pig\nentity.101=minecraft:armor_stand\n".into(),
        ),
        (
            "block.properties",
            "block.30=white_banner\nblock.40=beacon\n".into(),
        ),
        ("shadow.vsh", VSH.into()),
        ("shadow.fsh", SHADOW_FSH.into()),
        ("final.vsh", FINAL_VSH.into()),
        ("final.fsh", FINAL_FSH.into()),
    ]
    .into_iter()
    .map(|(p, s)| (p.to_string(), s))
    .collect();
    for (code, name) in [
        (1, "gbuffers_terrain"),
        (2, "gbuffers_entities"),
        (3, "gbuffers_entities_translucent"),
        (4, "gbuffers_block"),
        (5, "gbuffers_block_translucent"),
        (6, "gbuffers_beaconbeam"),
    ] {
        files.insert(format!("{name}.vsh"), VSH.into());
        files.insert(format!("{name}.fsh"), gbuffers_fsh(code));
    }
    let files = files
        .into_iter()
        .map(|(p, s)| (p, s.into_bytes()))
        .collect();
    ShaderPack::from_files("entities".into(), files, &Environment::default())
}

fn gpu() -> Option<GpuContext> {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
    if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
        eprintln!("software adapter ({}); skipping", adapter.get_info().name);
        return None;
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("entities test"),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .ok()?;
    Some(GpuContext { device, queue })
}

/// An upward quad over block (x, 0, 0) of section (0, 0, 0).
fn quad(x: i32) -> [Vertex; 4] {
    let x = x as f32;
    [(0.0, 0.0), (0.0, 1.0), (1.0, 1.0), (1.0, 0.0)].map(|(dx, dz)| {
        Vertex::new(
            Vec3::new(x + dx, 0.0, dz),
            Vec2::new(dx, dz),
            0,
            [255; 3],
            Direction::Up,
            false,
            0,
        )
    })
}

/// The world: (x, kind, state, blended) per quad, two blocks apart.
fn world(states: [BlockId; 3]) -> WorldMesh {
    let [stone, banner, beacon] = states;
    let entity = |id: &str| EntityType::new(id).raw();
    let quads: [(QuadKind, BlockId, bool); 8] = [
        (QuadKind::Block, stone, false),
        (QuadKind::Entity, entity("minecraft:pig"), false),
        (QuadKind::Entity, entity("minecraft:armor_stand"), false),
        (QuadKind::Entity, entity("minecraft:painting"), false),
        (QuadKind::Entity, entity("minecraft:pig"), true),
        (QuadKind::BlockEntity, banner, false),
        (QuadKind::BlockEntity, banner, true),
        (QuadKind::Beam, beacon, true),
    ];
    let mut section = SectionMesh {
        key: IVec3::ZERO,
        ..SectionMesh::default()
    };
    for (i, (kind, state, blended)) in quads.into_iter().enumerate() {
        let x = 2 * i as i32;
        let target: &mut MeshData = if blended {
            &mut section.translucent
        } else if kind == QuadKind::Entity && i == 2 {
            &mut section.cutout
        } else {
            &mut section.opaque
        };
        target.vertices.extend_from_slice(&quad(x));
        target.origins.push(QuadOrigin {
            local: [x as i8, 0, 0],
            kind,
            state,
        });
    }
    WorldMesh {
        origin: IVec3::ZERO,
        sections: vec![section],
        stats: Default::default(),
    }
}

struct Frame {
    /// Distinct (r, g, b) outside the shadow band.
    colors: BTreeSet<[u8; 3]>,
    /// The shadow band: largest (entityId + 2, blockEntityId + 2) in the shadow map.
    shadow: [u8; 2],
}

/// The handmade world as pack vertices, with its atlas.
fn pack_mesh(pack: &ShaderPack) -> (geometry::PackMesh, Atlas) {
    let mut grid = BlockGrid::new(Selection::around(IVec3::ZERO, 1, -64, 319));
    let mut intern = |name: &str| grid.states_mut().intern(BlockState::new(name)).unwrap();
    let states = [
        intern("minecraft:stone"),
        intern("minecraft:white_banner"),
        intern("minecraft:beacon"),
    ];
    let assets = MeshAssets::build(&AssetStack::new(), grid.states());
    let atlas = Atlas::from_array(assets.textures(), 8192).unwrap();
    let mesh = geometry::build(
        &world(states),
        &grid,
        &atlas,
        &pack.block_ids(),
        &pack.entity_ids(),
    );
    (mesh, atlas)
}

/// Without a GPU: the quads land in the terrain passes or in their (group, id).
#[test]
fn quads_are_grouped_by_kind_and_id() {
    use aktis_sp::geometry::DrawGroup::*;
    let (mesh, _) = pack_mesh(&pack(""));
    let s = &mesh.sections[0];
    assert_eq!(
        (s.solid.len(), s.cutout.len(), s.translucent.len()),
        (4, 0, 0)
    );
    let groups: Vec<_> = s.groups.iter().map(|(k, v)| (*k, v.len() / 4)).collect();
    assert_eq!(
        groups,
        [
            ((Entities, -1), 1),
            ((Entities, 100), 1),
            ((Entities, 101), 1),
            ((EntitiesTranslucent, 100), 1),
            ((BlockEntities, 30), 1),
            ((BlockEntitiesTranslucent, 30), 1),
            ((Beams, 40), 1),
        ]
    );
    // Block entities keep their block's `mc_Entity`; entities have none.
    assert_eq!(
        s.groups[&(BlockEntities, 30)][0].entity_value(),
        [30.0, -1.0]
    );
    assert_eq!(s.groups[&(Entities, 100)][0].entity_value(), [-1.0, -1.0]);
}

fn render(gpu: &GpuContext, pack: &ShaderPack) -> (Frame, Vec<String>) {
    let (mesh, atlas) = pack_mesh(pack);
    let mut renderer = ShaderPackRenderer::new(gpu, pack).unwrap();
    assert!(renderer.errors().is_empty(), "{:?}", renderer.errors());
    let names = renderer
        .program_names()
        .into_iter()
        .map(str::to_string)
        .collect();
    renderer.upload_world(gpu, &mesh, &atlas);

    let mut scene = Scene::default();
    scene.camera.position = Vec3::new(8.0, 12.0, 0.5);
    scene.camera.yaw = 0.0;
    scene.camera.pitch = 89.0; // Minecraft pitch: positive looks down
    scene.camera.fov_y = 70.0;
    let inputs = FrameInputs {
        scene: &scene,
        resolution: (W, H),
        frame_counter: 0,
        frame_time_counter: 0.0,
        frame_time: 1.0 / 60.0,
        previous_camera: None,
        render_distance: 32.0,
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
    let rgb = |x: u32, y: u32| {
        let i = ((y * W + x) * 4) as usize;
        [px[i], px[i + 1], px[i + 2]]
    };
    // The band is at one edge of the image (which one depends on the flip); it spans the
    // first or last ~5 % of rows. Rows 20..H-20 are clear of it.
    let colors = (20..H - 20)
        .flat_map(|y| (0..W).map(move |x| (x, y)))
        .map(|(x, y)| rgb(x, y))
        .collect();
    let band = [rgb(W / 2, 2), rgb(W / 2, H - 3)]
        .into_iter()
        .find(|c| c[2] == 0 && c != &[0, 0, 0])
        .unwrap_or([0, 0, 0]);
    (
        Frame {
            colors,
            shadow: [band[0], band[1]],
        },
        names,
    )
}

#[test]
fn entities_and_block_entities_draw_with_their_programs_and_ids() {
    let Some(gpu) = gpu() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let (frame, names) = render(&gpu, &pack(""));
    for name in [
        "gbuffers_entities",
        "gbuffers_entities_translucent",
        "gbuffers_block",
        "gbuffers_block_translucent",
        "gbuffers_beaconbeam",
    ] {
        assert!(names.iter().any(|n| n == name), "{name} in {names:?}");
    }
    // (entityId + 2, blockEntityId + 2, code × 32 + renderStage)
    let expected: BTreeSet<[u8; 3]> = [
        [255, 255, 255],       // nothing drawn (colortex1's clear: white, as Iris)
        [1, 1, 32 + 8],        // terrain, TERRAIN_SOLID
        [102, 1, 2 * 32 + 11], // pig, ENTITIES
        [103, 1, 2 * 32 + 11], // armor stand (cutout)
        [1, 1, 2 * 32 + 11],   // painting, not in entity.properties
        [102, 1, 3 * 32 + 11], // blended pig
        [1, 32, 4 * 32 + 12],  // banner, BLOCK_ENTITIES
        [1, 32, 5 * 32 + 12],  // blended banner
        [1, 42, 6 * 32 + 12],  // beacon beam
    ]
    .into();
    assert_eq!(frame.colors, expected);
    // Opaque entities and block entities cast (armor stand 103, banner 32); the blended
    // ones and the beam (42) don't.
    assert_eq!(frame.shadow, [103, 32]);

    let (frame, names) = render(&gpu, &pack("shadowEntities=false\n"));
    assert_eq!(frame.colors, expected, "the gbuffers are unchanged");
    assert_eq!(frame.shadow, [1, 32], "only terrain's entityId (−1) left");
    assert_eq!(names.iter().filter(|n| *n == "shadow").count(), 4);

    let (frame, _) = render(&gpu, &pack("shadowBlockEntities=false\n"));
    assert_eq!(frame.shadow, [103, 1]);
}
