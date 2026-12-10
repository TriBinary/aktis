//! Shader-pack geometry end to end (M5 task 5): a handmade resource pack and grid are meshed,
//! laid out in an atlas and turned into `PackVertex` buffers with saved light and block
//! ids. Every texture and model here is written by the test.

use std::collections::BTreeMap;
use std::path::PathBuf;

use aktis_assets::{AssetSource, AssetStack};
use aktis_render::mesh::{GRASS, MeshAssets, mesh_world};
use aktis_sp::atlas::Atlas;
use aktis_sp::block_ids::BlockIdMap;
use aktis_sp::geometry::{PackVertex, build, f16_bits};
use aktis_world::{BlockGrid, BlockState, ChunkLight, Nibbles, SectionLight, Selection};
use glam::{IVec3, Vec2, Vec3};

struct Pack(PathBuf);

impl Pack {
    /// A fresh folder per call: tests run in parallel, and one test's drop would delete
    /// another's files.
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("aktis-sp-geometry-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let pack = Self(root);
        pack.write("pack.mcmeta", r#"{"pack":{"description":""}}"#);
        let cube = r##"{"elements": [{"from": [0,0,0], "to": [16,16,16], "faces": {
            "down":  {"texture": "#all", "cullface": "down"},
            "up":    {"texture": "#top", "cullface": "up", "tintindex": 0},
            "north": {"texture": "#all", "cullface": "north"},
            "south": {"texture": "#all", "cullface": "south"},
            "west":  {"texture": "#all", "cullface": "west"},
            "east":  {"texture": "#all", "cullface": "east"}}}]}"##;
        pack.write("assets/minecraft/models/block/cube.json", cube);
        for (name, top, all) in [
            ("stone", "block/stone", "block/stone"),
            ("grass_block", "block/grass_top", "block/dirt"),
        ] {
            pack.write(
                &format!("assets/minecraft/models/block/{name}.json"),
                &format!(
                    r#"{{"parent": "block/cube", "textures": {{"top": "{top}", "all": "{all}"}}}}"#
                ),
            );
            pack.write(
                &format!("assets/minecraft/blockstates/{name}.json"),
                &format!(r#"{{"variants": {{"": {{"model": "block/{name}"}}}}}}"#),
            );
        }
        // A model with an element inside the block (a plant-like plane at x = 8/16), glowing
        // at level 9 (`at_midBlock.w`, M24 task 2).
        pack.write(
            "assets/minecraft/models/block/fern.json",
            r##"{"textures": {"all": "block/fern"}, "elements": [{"from": [8,0,0], "to": [8,16,16],
                "light_emission": 9,
                "faces": {"east": {"texture": "#all"}, "west": {"texture": "#all"}}}]}"##,
        );
        pack.write(
            "assets/minecraft/blockstates/fern.json",
            r#"{"variants": {"": {"model": "block/fern"}}}"#,
        );
        pack.write(
            "assets/minecraft/models/block/water.json",
            r#"{"textures": {"particle": "block/water_still"}}"#,
        );
        pack.write(
            "assets/minecraft/blockstates/water.json",
            r#"{"variants": {"": {"model": "block/water"}}}"#,
        );
        for (name, c) in [
            ("stone", [128, 128, 128, 255]),
            ("dirt", [120, 80, 40, 255]),
            ("grass_top", [200, 200, 200, 255]),
            ("fern", [40, 160, 40, 255]),
            ("water_still", [60, 90, 200, 180]),
        ] {
            let p = pack
                .0
                .join(format!("assets/minecraft/textures/block/{name}.png"));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            image::RgbaImage::from_pixel(16, 16, image::Rgba(c))
                .save(p)
                .unwrap();
        }
        pack
    }

    fn write(&self, rel: &str, data: &str) {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    }

    fn stack(&self) -> AssetStack {
        let mut s = AssetStack::new();
        s.push(AssetSource::ResourcePack(self.0.clone())).unwrap();
        s
    }
}

impl Drop for Pack {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn st(name: &str) -> BlockState {
    BlockState::new(format!("minecraft:{name}"))
}

/// A saved light array from 4096 values (index `y·256 + z·16 + x`, even = low nibble).
fn light_bytes(f: impl Fn(usize, usize, usize) -> u8) -> Vec<i8> {
    let mut out = vec![0u8; 2048];
    for y in 0..16 {
        for z in 0..16 {
            for x in 0..16 {
                let i = (y << 8) | (z << 4) | x;
                out[i >> 1] |= (f(x, y, z) & 15) << (4 * (i & 1));
            }
        }
    }
    out.into_iter().map(|b| b as i8).collect()
}

/// Stone at (1,1,1), grass at (4,1,1), a fern at (7,1,1), still water at (10,1,1), in a
/// selection starting at (−2,0,−2). Saved light in section (0,0,0): sky = local y, block = x.
fn scene() -> (Pack, BlockGrid, MeshAssets) {
    let pack = Pack::new();
    let mut grid = BlockGrid::new(Selection::new(
        IVec3::new(-2, 0, -2),
        IVec3::new(13, 15, 13),
    ));
    for (pos, state) in [
        (IVec3::new(1, 1, 1), st("stone")),
        (IVec3::new(4, 1, 1), st("grass_block")),
        (IVec3::new(7, 1, 1), st("fern")),
        (IVec3::new(10, 1, 1), st("water").with("level", "0")),
    ] {
        let id = grid.states_mut().intern(state).unwrap();
        grid.set(pos, id);
    }
    let mut sections = BTreeMap::new();
    sections.insert(
        0,
        SectionLight {
            block: Nibbles::from_bytes(&light_bytes(|x, _, _| x as u8)),
            sky: Nibbles::from_bytes(&light_bytes(|_, y, _| y as u8)),
        },
    );
    grid.light_data_mut().insert_chunk(
        0,
        0,
        ChunkLight {
            sections,
            non_air: [0].into(),
        },
    );
    let assets = MeshAssets::build(&pack.stack(), grid.states());
    (pack, grid, assets)
}

const IDS: &str = "block.10001=grass_block\nblock.10002=water\nblock.10003=stone\n";

fn half(v: f32) -> u16 {
    f16_bits(v)
}

#[test]
fn pack_vertices_carry_ids_light_and_atlas_coordinates() {
    let (_pack, grid, assets) = scene();
    let mesh = mesh_world(&grid, &assets);
    let atlas = Atlas::from_array(assets.textures(), 8192).unwrap();
    let ids = BlockIdMap::parse(IDS, &Default::default());
    let pm = build(&mesh, &grid, &atlas, &ids, &Default::default());
    assert_eq!(pm.origin, IVec3::new(-2, 0, -2));
    // Same vertex counts as the mesh, pass by pass.
    for (p, m) in pm.sections.iter().zip(&mesh.sections) {
        assert_eq!(p.solid.len(), m.opaque.vertices.len());
        assert_eq!(p.cutout.len(), m.cutout.vertices.len());
        assert_eq!(p.translucent.len(), m.translucent.vertices.len());
    }
    let all: Vec<&PackVertex> = pm
        .sections
        .iter()
        .flat_map(|s| s.solid.iter().chain(&s.cutout).chain(&s.translucent))
        .collect();
    // 6 stone + 6 grass + 2 fern + 6 water faces.
    assert_eq!(all.len(), 4 * 20);
    let world = |v: &PackVertex| Vec3::from(v.position) + pm.origin.as_vec3();
    let quads: Vec<[&PackVertex; 4]> = all.chunks(4).map(|q| [q[0], q[1], q[2], q[3]]).collect();
    let find = |block: IVec3, normal: Vec3| -> [&PackVertex; 4] {
        *quads
            .iter()
            .find(|q| {
                let n = Vec3::new(
                    q[0].normal[0] as f32,
                    q[0].normal[1] as f32,
                    q[0].normal[2] as f32,
                ) / 127.0;
                let c = q.iter().map(|v| world(v)).sum::<Vec3>() / 4.0;
                (n - normal).length() < 0.05 && (c - normal * 0.25).floor().as_ivec3() == block
            })
            .unwrap_or_else(|| panic!("no quad at {block} facing {normal}"))
    };

    // Stone top: lightmap from the block above (x = 1 → block 1, y = 2 → sky 2).
    let top = find(IVec3::new(1, 1, 1), Vec3::Y);
    for v in top {
        assert_eq!(v.lightmap, [half(16.0), half(32.0)]);
        assert_eq!(v.entity_value(), [10003.0, -1.0]);
        assert_eq!(v.color[3], 255, "alpha = ambient occlusion (none yet)");
        let w = world(v);
        assert!((w.y - 2.0).abs() < 1e-4 && (1.0..=2.0).contains(&w.x));
        // (block centre − vertex) × 64: y = (1.5 − 2) × 64 = −32; x, z = ±32.
        assert_eq!(v.mid_block_value()[1], -32.0);
        assert!([32.0, -32.0].contains(&v.mid_block_value()[0]));
        assert_eq!(
            v.mid_block_value()[3],
            0.0,
            "w = emission: stone emits none"
        );
    }
    // Stone west face: light of the block at x = 0 (block light 0, sky 1).
    let west = find(IVec3::new(1, 1, 1), -Vec3::X);
    assert_eq!(west[0].lightmap, [half(0.0), half(16.0)]);
    assert_eq!(west[0].color, [255, 255, 255, 255], "untinted face");

    // Atlas coordinates inside the stone tile; mc_midTexCoord at its centre.
    let stone = aktis_assets::ResourceLocation::parse("minecraft:block/stone").unwrap();
    let layer = assets.textures().layer(&stone);
    let (ox, oy) = atlas.tile_origin(layer);
    let (aw, ah) = atlas.size();
    let tile = atlas.tile_size() as f32;
    let centre = Vec2::new(
        (ox as f32 + tile / 2.0) / aw as f32,
        (oy as f32 + tile / 2.0) / ah as f32,
    );
    for v in top {
        let uv = Vec2::new(v.uv[0] as f32, v.uv[1] as f32) / 65535.0;
        // Strictly inside the tile (pulled in so nearest sampling can't reach the
        // neighbour), but within 1/16 px of its edge.
        let px = Vec2::new(uv.x * aw as f32 - ox as f32, uv.y * ah as f32 - oy as f32);
        for c in [px.x, px.y] {
            assert!(c > 0.03 && c < tile - 0.03, "{px} not inside the tile");
            assert!(c < 0.07 || c > tile - 0.07, "{px} moved more than 1/16 px");
        }
        let mid = Vec2::new(v.mid_uv[0] as f32, v.mid_uv[1] as f32) / 65535.0;
        assert!((mid - centre).length() < 1e-4, "{mid} vs {centre}");
        // Tangent: unit, in the face's plane.
        let t = Vec3::new(
            v.tangent[0] as f32,
            v.tangent[1] as f32,
            v.tangent[2] as f32,
        ) / 127.0;
        assert!((t.length() - 1.0).abs() < 0.02 && t.y.abs() < 0.02);
        assert!(v.tangent[3] == 127 || v.tangent[3] == -127);
    }

    // Grass top: tinted, id 10001.
    let grass = find(IVec3::new(4, 1, 1), Vec3::Y);
    assert_eq!(&grass[0].color[..3], &GRASS);
    assert_eq!(grass[0].entity_value(), [10001.0, -1.0]);

    // The fern's planes are inside its block: its own light (x = 7, y = 1).
    let fern = find(IVec3::new(7, 1, 1), Vec3::X);
    assert_eq!(fern[0].lightmap, [half(7.0 * 16.0), half(16.0)]);
    for v in fern {
        assert_eq!(
            v.mid_block_value()[3],
            9.0,
            "w = the element's light emission"
        );
    }
    assert_eq!(
        fern[0].entity_value(),
        [-1.0, -1.0],
        "not in block.properties"
    );

    // Water: fluid render type 1, id 10002; its top is below full height, so own light.
    let water_top = find(IVec3::new(10, 1, 1), Vec3::Y);
    assert_eq!(water_top[0].entity_value(), [10002.0, 1.0]);
    assert_eq!(water_top[0].lightmap, [half(10.0 * 16.0), half(16.0)]);
}

#[test]
fn atlas_matches_the_texture_array() {
    let (_pack, _grid, assets) = scene();
    let array = assets.textures();
    let atlas = Atlas::from_array(array, 8192).unwrap();
    let (w, h) = atlas.size();
    let tile = atlas.tile_size();
    assert_eq!(tile, array.size());
    assert_eq!(w % tile, 0);
    assert_eq!(h % tile, 0);
    assert!(atlas.layer_count() == array.layer_count());
    assert_eq!(atlas.mip_level_count(), array.mip_level_count());
    // Every tile at every mip equals its layer.
    for level in 0..atlas.mip_level_count() {
        let ts = (tile >> level) as usize;
        let aw = (w >> level) as usize;
        let src = array.mip_data(level);
        let dst = atlas.mip_data(level);
        assert_eq!(dst.len(), aw * (h >> level) as usize * 4);
        for layer in 0..array.layer_count() {
            let (ox, oy) = atlas.tile_origin(layer);
            let (ox, oy) = ((ox >> level) as usize, (oy >> level) as usize);
            for row in 0..ts {
                let s = (layer as usize * ts * ts + row * ts) * 4;
                let d = ((oy + row) * aw + ox) * 4;
                assert_eq!(
                    &dst[d..d + ts * 4],
                    &src[s..s + ts * 4],
                    "layer {layer} mip {level} row {row}"
                );
            }
        }
    }
    // A too-small limit is an error.
    assert!(Atlas::from_array(array, tile).is_err() || array.layer_count() == 1);
}

#[test]
fn atlas_uploads_to_the_gpu() {
    let (_pack, _grid, assets) = scene();
    let atlas = Atlas::from_array(assets.textures(), 8192).unwrap();
    let instance = wgpu::Instance::default();
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let Ok((device, queue)) = pollster::block_on(adapter.request_device(&Default::default()))
    else {
        eprintln!("no device; skipping");
        return;
    };
    let gpu = aktis_render::GpuContext { device, queue };
    let textures = atlas.upload(&gpu);
    assert!(
        textures.normal.is_none() && textures.specular.is_none(),
        "no LabPBR maps"
    );
    assert_eq!(textures.albedo.mip_level_count(), atlas.mip_level_count());
    let pixels = aktis_render::readback::read_rgba8(&gpu, &textures.albedo).unwrap();
    assert_eq!(pixels, atlas.mip_data(0));
}
