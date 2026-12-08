//! Meshing tests on a handmade resource pack and small grids.

use super::*;
use aktis_assets::{AssetSource, AssetStack};
use aktis_world::{BlockGrid, BlockId, BlockState, Selection};
use std::path::PathBuf;

/// A temp folder pack with a few blocks:
/// - `stone`: opaque full cube
/// - `slab`: bottom slab (`type=bottom`), opaque
/// - `glass`: full cube, cutout texture
/// - `tinted_glass`: full cube, translucent texture
/// - `grass_block`: full cube, top face tinted
/// - `torch`: one small element without cullfaces, emits light
/// - `water`, `lava`: models without elements (fluids are meshed in code)
struct Pack(PathBuf);

impl Pack {
    /// An empty pack folder holding only `pack.mcmeta`.
    fn empty(tag: &str) -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("aktis-mesh-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let pack = Self(root);
        pack.write("pack.mcmeta", r#"{"pack":{"description":""}}"#);
        pack
    }

    fn new(tag: &str) -> Self {
        let pack = Self::empty(tag);

        let cube = r##"{"elements": [{"from": [0,0,0], "to": [16,16,16], "faces": {
            "down":  {"texture": "#down",  "cullface": "down"},
            "up":    {"texture": "#up",    "cullface": "up", "tintindex": 0},
            "north": {"texture": "#side",  "cullface": "north"},
            "south": {"texture": "#side",  "cullface": "south"},
            "west":  {"texture": "#side",  "cullface": "west"},
            "east":  {"texture": "#side",  "cullface": "east"}}}]}"##;
        pack.write("assets/minecraft/models/block/cube.json", cube);
        let cube_untinted = cube.replace(r#", "tintindex": 0"#, "");
        pack.write(
            "assets/minecraft/models/block/cube_plain.json",
            &cube_untinted,
        );
        for (name, parent, tex) in [
            ("stone", "cube_plain", "block/stone"),
            ("glass", "cube_plain", "block/glass"),
            ("tinted_glass", "cube_plain", "block/tinted_glass"),
            ("grass_block", "cube", "block/grass"),
        ] {
            pack.write(
                &format!("assets/minecraft/models/block/{name}.json"),
                &format!(
                    r#"{{"parent": "block/{parent}", "textures": {{"down": "{tex}", "up": "{tex}", "side": "{tex}"}}}}"#
                ),
            );
            pack.write(
                &format!("assets/minecraft/blockstates/{name}.json"),
                &format!(r#"{{"variants": {{"": {{"model": "block/{name}"}}}}}}"#),
            );
        }
        pack.write(
            "assets/minecraft/models/block/slab.json",
            r##"{"textures": {"all": "block/stone"}, "elements": [{"from": [0,0,0], "to": [16,8,16], "faces": {
                "down":  {"texture": "#all", "cullface": "down"},
                "up":    {"texture": "#all"},
                "north": {"texture": "#all", "cullface": "north"},
                "south": {"texture": "#all", "cullface": "south"},
                "west":  {"texture": "#all", "cullface": "west"},
                "east":  {"texture": "#all", "cullface": "east"}}}]}"##,
        );
        pack.write(
            "assets/minecraft/blockstates/slab.json",
            r#"{"variants": {"type=bottom": {"model": "block/slab"}}}"#,
        );
        pack.write(
            "assets/minecraft/models/block/torch.json",
            r##"{"textures": {"t": "block/stone"}, "elements": [{"from": [7,0,7], "to": [9,10,9],
                "light_emission": 14, "shade": false,
                "faces": {"up": {"texture": "#t"}, "north": {"texture": "#t"}}}]}"##,
        );
        pack.write(
            "assets/minecraft/blockstates/torch.json",
            r#"{"variants": {"": {"model": "block/torch"}}}"#,
        );

        // Fluids: like the game, their models have no elements, only a particle texture.
        for fluid in ["water", "lava"] {
            pack.write(
                &format!("assets/minecraft/models/block/{fluid}.json"),
                &format!(r#"{{"textures": {{"particle": "block/{fluid}_still"}}}}"#),
            );
            pack.write(
                &format!("assets/minecraft/blockstates/{fluid}.json"),
                &format!(r#"{{"variants": {{"": {{"model": "block/{fluid}"}}}}}}"#),
            );
        }
        pack.png(
            "block/water_still",
            [180, 180, 180, 170],
            [180, 180, 180, 170],
        );
        pack.png("block/lava_still", [220, 90, 20, 255], [220, 90, 20, 255]);
        pack.png("block/stone", [120, 120, 120, 255], [120, 120, 120, 255]);
        pack.png("block/grass", [200, 200, 200, 255], [200, 200, 200, 255]);
        pack.png("block/glass", [255, 255, 255, 0], [200, 220, 255, 255]); // cutout
        pack.png("block/tinted_glass", [40, 30, 50, 128], [40, 30, 50, 128]); // translucent
        pack
    }

    fn write(&self, rel: &str, data: &str) {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    }

    /// 16×16 PNG: left half `a`, right half `b`.
    fn png(&self, name: &str, a: [u8; 4], b: [u8; 4]) {
        let p = self.0.join(format!("assets/minecraft/textures/{name}.png"));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        image::RgbaImage::from_fn(16, 16, |x, _| image::Rgba(if x < 8 { a } else { b }))
            .save(p)
            .unwrap();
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

/// Builds a grid over -16..31 on every axis with the given blocks, meshes it.
fn mesh(pack: &Pack, blocks: &[(IVec3, BlockState)]) -> (WorldMesh, MeshAssets, BlockGrid) {
    let sel = Selection::new(IVec3::splat(-16), IVec3::splat(31));
    mesh_in(pack, sel, blocks)
}

fn mesh_in(
    pack: &Pack,
    sel: Selection,
    blocks: &[(IVec3, BlockState)],
) -> (WorldMesh, MeshAssets, BlockGrid) {
    let mut grid = BlockGrid::new(sel);
    for (pos, state) in blocks {
        let id: BlockId = grid.states_mut().intern(state.clone()).unwrap();
        grid.set(*pos, id);
    }
    let stack = pack.stack();
    let assets = MeshAssets::build(&stack, grid.states());
    let mesh = mesh_world(&grid, &assets);
    (mesh, assets, grid)
}

fn b(name: &str) -> BlockState {
    BlockState::new(format!("minecraft:{name}"))
}

fn totals(m: &WorldMesh) -> (usize, usize, usize) {
    m.sections.iter().fold((0, 0, 0), |(o, c, t), s| {
        (
            o + s.opaque.quad_count(),
            c + s.cutout.quad_count(),
            t + s.translucent.quad_count(),
        )
    })
}

#[test]
fn single_cube_has_six_faces() {
    let pack = Pack::new("one");
    let (m, _, _) = mesh(&pack, &[(IVec3::new(1, 2, 3), b("stone"))]);
    assert_eq!(totals(&m), (6, 0, 0));
    assert_eq!(m.stats.quads, 6);
    assert_eq!(m.stats.culled, 0);
    assert_eq!(m.sections.len(), 1);
    // Positions are section-local: block (1, 2, 3) spans 1..2, 2..3, 3..4.
    let s = &m.sections[0];
    assert_eq!(s.key, IVec3::ZERO);
    assert_eq!(m.origin, IVec3::splat(-16));
    let (lo, hi) = s.opaque.vertices.iter().fold(
        (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
        |(lo, hi), v| (lo.min(v.local_position()), hi.max(v.local_position())),
    );
    assert_eq!(lo, Vec3::new(1.0, 2.0, 3.0));
    assert_eq!(hi, Vec3::new(2.0, 3.0, 4.0));
    assert_eq!(s.opaque.vertices.len(), 24);
}

#[test]
fn heap_bytes_count_exactly_the_quads_after_meshing() {
    let pack = Pack::new("bytes");
    let (m, _, _) = mesh(&pack, &[(IVec3::new(1, 2, 3), b("stone"))]);
    let used = 6 * (4 * std::mem::size_of::<Vertex>() + std::mem::size_of::<QuadOrigin>());
    // Meshing drops the lists' growth slack.
    assert_eq!(m.sections[0].heap_bytes(), used as u64);
    assert!(m.heap_bytes() >= m.sections[0].heap_bytes());
    assert_eq!(MeshData::default().heap_bytes(), 0);
}

#[test]
fn touching_cubes_hide_shared_faces() {
    let pack = Pack::new("two");
    let (m, _, _) = mesh(
        &pack,
        &[(IVec3::ZERO, b("stone")), (IVec3::new(1, 0, 0), b("stone"))],
    );
    assert_eq!(totals(&m).0, 10);
    assert_eq!(m.stats.culled, 2);
}

#[test]
fn neighbours_across_section_borders_are_culled() {
    let pack = Pack::new("border");
    let (m, _, _) = mesh(
        &pack,
        &[
            (IVec3::new(15, 0, 0), b("stone")),
            (IVec3::new(16, 0, 0), b("stone")),
        ],
    );
    assert_eq!(m.sections.len(), 2);
    assert_eq!(totals(&m).0, 10);
}

#[test]
fn slab_hides_only_through_its_full_face() {
    let pack = Pack::new("slab");
    let slab = b("slab").with("type", "bottom");
    // Stone below the slab: stone's top and slab's bottom are both hidden.
    let (m, _, _) = mesh(
        &pack,
        &[
            (IVec3::ZERO, b("stone")),
            (IVec3::new(0, 1, 0), slab.clone()),
        ],
    );
    assert_eq!(totals(&m).0, 10);
    // Stone on top of the slab: the slab's top face has no cullface and the slab doesn't
    // cover the stone's bottom fully, so nothing is hidden.
    let (m, _, _) = mesh(
        &pack,
        &[(IVec3::ZERO, slab), (IVec3::new(0, 1, 0), b("stone"))],
    );
    assert_eq!(totals(&m).0, 12);
}

#[test]
fn glass_culls_glass_but_not_stone() {
    let pack = Pack::new("glass");
    let (m, _, _) = mesh(
        &pack,
        &[
            (IVec3::ZERO, b("glass")),
            (IVec3::new(1, 0, 0), b("glass")),
            (IVec3::new(-1, 0, 0), b("stone")),
        ],
    );
    let (opaque, cutout, translucent) = totals(&m);
    // Glass pair: 12 − 2 shared; the glass face towards the stone is hidden (11 − 1 = 9).
    assert_eq!(cutout, 9);
    // Stone still draws its face towards the (see-through) glass.
    assert_eq!(opaque, 6);
    assert_eq!(translucent, 0);
}

#[test]
fn translucent_textures_go_to_the_translucent_pass() {
    let pack = Pack::new("trans");
    let (m, _, _) = mesh(&pack, &[(IVec3::ZERO, b("tinted_glass"))]);
    assert_eq!(totals(&m), (0, 0, 6));
}

#[test]
fn tint_shading_and_emission_reach_vertices() {
    let pack = Pack::new("attrs");
    let (m, assets, _) = mesh(
        &pack,
        &[
            (IVec3::ZERO, b("grass_block")),
            (IVec3::new(3, 0, 0), b("torch")),
        ],
    );
    let verts: Vec<&Vertex> = m.sections[0].opaque.vertices.iter().collect();
    let top: Vec<_> = verts
        .iter()
        .filter(|v| v.direction() == Direction::Up)
        .collect();
    assert!(top.iter().any(|v| v.tint() == GRASS));
    let side = verts
        .iter()
        .find(|v| v.direction() == Direction::West)
        .unwrap();
    assert_eq!(side.tint(), [255, 255, 255]);
    assert!(side.shaded());
    assert_eq!(side.emission(), 0);
    // The torch's faces are unshaded and glow at level 14.
    let torch = verts.iter().find(|v| v.emission() > 0).unwrap();
    assert_eq!(torch.emission(), 14);
    assert!(!torch.shaded());
    // Layers refer to the shared texture array.
    assert!(
        verts
            .iter()
            .all(|v| u32::from(v.layer) < assets.textures().layer_count())
    );
}

/// A row of grass blocks and water at x 0..16 (z 0, y 0 and y 1) in a section whose biome is
/// `minecraft:a` at x < 8 and `minecraft:b` at x ≥ 8 (no biome data elsewhere), meshed
/// with blend `radius`; returns each block's top tint (grass, water) by x.
fn two_biome_tints(radius: u8) -> Vec<([u8; 3], [u8; 3])> {
    use aktis_assets::{BiomeColors, BiomeInfo};
    let pack = Pack::new("biomes");
    let sel = Selection::new(IVec3::splat(-16), IVec3::splat(31));
    let mut grid = BlockGrid::new(sel);
    let grass = grid.states_mut().intern(b("grass_block")).unwrap();
    let water = grid.states_mut().intern(b("water")).unwrap();
    for x in 0..16 {
        grid.set(IVec3::new(x, 0, 0), grass);
        grid.set(IVec3::new(x, 2, 0), water);
    }
    let biomes = grid.biome_map_mut();
    let (a, bb) = (
        biomes.biomes_mut().intern("minecraft:a"),
        biomes.biomes_mut().intern("minecraft:b"),
    );
    let cells: [u16; 64] = std::array::from_fn(|k| if k % 4 < 2 { a } else { bb });
    biomes.insert(
        IVec3::ZERO,
        aktis_world::BiomeSection::Cells(Box::new(cells)),
    );
    let mut colors = BiomeColors::default();
    let info = |grass: [u8; 3], water: [u8; 3]| BiomeInfo {
        grass: Some(grass),
        water,
        ..BiomeInfo::PLAINS
    };
    colors.insert("minecraft:a", info([0, 100, 0], [0, 0, 250]));
    colors.insert("minecraft:b", info([200, 100, 0], [250, 0, 0]));
    let stack = pack.stack();
    let mut assets = MeshAssets::build(&stack, grid.states());
    assets.set_biomes(Some(BiomeTinting::new(
        &colors,
        grid.biome_map().biomes(),
        radius,
    )));
    let m = mesh_world(&grid, &assets);
    let tops = |data: &MeshData, y: f32| {
        let mut by_x = vec![[0u8; 3]; 16];
        for v in &data.vertices {
            let p = v.local_position();
            if v.direction() == Direction::Up && p.y > y && p.x < 16.0 && p.x.fract() == 0.0 {
                // Corner x of the quad's left edge: tint of block floor(x) (left corners).
                let x = p.x as usize;
                if x < 16 && p.z == 0.0 {
                    by_x[x] = v.tint();
                }
            }
        }
        by_x
    };
    let s = &m.sections[0];
    let g = tops(&s.opaque, 0.5);
    let w = tops(&s.translucent, 2.0);
    g.into_iter().zip(w).collect()
}

#[test]
fn biome_tints_blend_over_the_radius() {
    // Radius 2: x 5 sees a only, x 10 b only, between them a gradient in 1/5 steps.
    let t = two_biome_tints(2);
    let reds: Vec<u8> = t[5..=10].iter().map(|(g, _)| g[0]).collect();
    assert_eq!(reds, [0, 40, 80, 120, 160, 200]);
    assert!(t[0..=5].iter().all(|(g, _)| *g == [0, 100, 0]));
    assert!(t[10..16].iter().all(|(g, _)| *g == [200, 100, 0]));
    // Water blends the same way.
    assert_eq!(t[7].1, [100, 0, 150]);
    // Radius 0: hard edge between x 7 and 8.
    let hard = two_biome_tints(0);
    assert_eq!(hard[7].0, [0, 100, 0]);
    assert_eq!(hard[8].0, [200, 100, 0]);
    assert_eq!(hard[8].1, [250, 0, 0]);
}

#[test]
fn without_biomes_tints_are_plains() {
    let pack = Pack::new("nobiomes");
    let (m, assets, _) = mesh(&pack, &[(IVec3::ZERO, b("water"))]);
    assert!(assets.biomes().is_none());
    assert!(
        m.sections[0]
            .translucent
            .vertices
            .iter()
            .all(|v| v.tint() == WATER)
    );
}

#[test]
fn selection_edges_are_drawn_and_outside_blocks_ignored() {
    let pack = Pack::new("edge");
    // Selection is only x 0..0; the stone at x=1 is outside and must not hide x=0's east face.
    let sel = Selection::new(IVec3::ZERO, IVec3::new(0, 15, 15));
    let (m, _, _) = mesh_in(
        &pack,
        sel,
        &[(IVec3::ZERO, b("stone")), (IVec3::new(1, 0, 0), b("stone"))],
    );
    assert_eq!(totals(&m).0, 6);
}

#[test]
fn unknown_blocks_are_marked_or_hidden_and_reported() {
    let pack = Pack::new("unknown");
    let (m, mut assets, grid) = mesh(
        &pack,
        &[
            (IVec3::ZERO, b("mystery")),
            (IVec3::new(1, 0, 0), b("stone")),
            (IVec3::new(0, 1, 0), b("mystery").with("age", "3")),
        ],
    );
    assert_eq!(assets.unknown_blocks(), ["minecraft:mystery"]);
    assert_eq!(assets.unknown_state_count(), 2);
    // Marked (the default): opaque cubes with the missing texture that hide their
    // neighbours' faces: stone loses its west face, the lower cube its east and top faces,
    // the upper cube its bottom face.
    assert_eq!(assets.unknown_mode(), UnknownBlocks::Mark);
    assert_eq!(totals(&m).0, 5 + 4 + 5);
    assert!(
        m.sections[0]
            .opaque
            .vertices
            .iter()
            .any(|v| u32::from(v.layer) == aktis_assets::MISSING_LAYER)
    );
    // Hidden: nothing drawn, nothing hidden; stone keeps all 6 faces.
    assets.set_unknown_blocks(UnknownBlocks::Hide);
    assert_eq!(totals(&mesh_world(&grid, &assets)).0, 6);
}

#[test]
fn vertex_is_16_bytes_and_round_trips() {
    assert_eq!(std::mem::size_of::<Vertex>(), 16);
    let v = Vertex::new(
        Vec3::new(-0.75, 15.5, 17.0 + 1.0 / 16.0),
        glam::Vec2::new(0.25, 1.0),
        1234,
        [1, 2, 3],
        Direction::South,
        true,
        15,
    );
    let p = v.local_position() - Vec3::new(-0.75, 15.5, 17.0625);
    assert!(p.abs().max_element() < 1e-3);
    assert!((v.uv() - glam::Vec2::new(0.25, 1.0)).abs().max_element() < 1e-4);
    assert_eq!(
        (v.layer, v.tint(), v.direction(), v.shaded(), v.emission()),
        (1234, [1, 2, 3], Direction::South, true, 15)
    );
}

#[test]
fn quad_index_pattern() {
    assert_eq!(quad_indices(2), [0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7]);
}

fn water(level: u8) -> BlockState {
    b("water").with("level", level.to_string())
}

fn max_y(data: &MeshData) -> f32 {
    data.vertices
        .iter()
        .map(|v| v.local_position().y)
        .fold(f32::MIN, f32::max)
}

#[test]
fn water_is_a_translucent_tinted_box_below_full_height() {
    let pack = Pack::new("water");
    let (m, assets, _) = mesh(&pack, &[(IVec3::ZERO, water(0))]);
    assert_eq!(totals(&m), (0, 0, 6));
    let t = &m.sections[0].translucent;
    // A lone source: each corner averages it (weight 10) with three open cells (weight 1).
    let corner = 10.0 * (8.0 / 9.0) / 13.0;
    assert!((max_y(t) - corner).abs() < 1e-3, "{}", max_y(t));
    assert!(t.vertices.iter().all(|v| v.tint() == WATER && v.shaded()));
    let layer = assets
        .textures()
        .layer(&aktis_assets::ResourceLocation::parse("block/water_still").unwrap());
    assert!(t.vertices.iter().all(|v| u32::from(v.layer) == layer));
    assert_ne!(layer, aktis_assets::MISSING_LAYER);
}

#[test]
fn water_culls_against_water_and_stone() {
    let pack = Pack::new("water-cull");
    // Two side by side, one above the first, stone below the first.
    let (m, _, _) = mesh(
        &pack,
        &[
            (IVec3::ZERO, water(0)),
            (IVec3::X, water(3)),
            (IVec3::Y, water(0)),
            (IVec3::NEG_Y, b("stone")),
        ],
    );
    let (opaque, _, translucent) = totals(&m);
    // Stone keeps all 6 faces: water hides nothing.
    assert_eq!(opaque, 6);
    // Bottom water: 6 − east (water) − up (water) − down (stone) = 3.
    // East water: 6 − west = 5. Top water: 6 − down = 5.
    assert_eq!(translucent, 3 + 5 + 5);
    // The flowing block (level 3, height 5/9): its far (east) corners average it with three
    // open cells.
    let t = &m
        .sections
        .iter()
        .find(|s| s.key == IVec3::ZERO)
        .unwrap()
        .translucent;
    let at = |x: f32| {
        t.vertices
            .iter()
            .filter(|v| (v.local_position().x - x).abs() < 1e-3 && v.local_position().y < 1.5)
            .map(|v| v.local_position().y)
            .fold(f32::MIN, f32::max)
    };
    assert!((at(2.0) - 5.0 / 9.0 / 4.0).abs() < 1e-3, "{}", at(2.0));
    // Its near corners touch the covered source column: they rise to the top (1).
    assert!((at(1.0) - 1.0).abs() < 1e-3, "{}", at(1.0));
}

/// Top-face vertices (y > 0 within the bottom layer) of every translucent quad: (x, y, z) in
/// section-local blocks.
fn water_tops(m: &WorldMesh) -> Vec<Vec3> {
    m.sections
        .iter()
        .flat_map(|s| {
            let off = (s.key * 16).as_vec3();
            s.translucent
                .vertices
                .iter()
                .map(move |v| off + v.local_position())
        })
        .filter(|p| p.y > 0.01 && p.y <= 1.0 + 1e-3)
        .collect()
}

#[test]
fn water_surfaces_are_continuous_and_slope_down_from_sources() {
    let pack = Pack::new("water-slope");
    // A source at x = 0 flowing east: levels 1, 2, 3 (heights 7/9, 6/9, 5/9), stone around
    // nothing (open air), so the surface slopes from the source down to the end.
    let blocks = [
        (IVec3::ZERO, water(0)),
        (IVec3::X, water(1)),
        (IVec3::new(2, 0, 0), water(2)),
        (IVec3::new(3, 0, 0), water(3)),
    ];
    let (m, _, _) = mesh(&pack, &blocks);
    let tops = water_tops(&m);
    // Every point of the surface (shared corners included) has one height: no cracks.
    for a in &tops {
        for b in &tops {
            if (a.x - b.x).abs() < 1e-3 && (a.z - b.z).abs() < 1e-3 {
                assert!((a.y - b.y).abs() < 2e-3, "crack at {a} / {b}");
            }
        }
    }
    // Corner heights fall from the source towards the east end (the source's west corners
    // dip too: they border open air on three sides).
    let height_at_x = |x: f32| {
        tops.iter()
            .filter(|p| (p.x - x).abs() < 1e-3 && (p.z - 0.0).abs() < 1e-3)
            .map(|p| p.y)
            .fold(f32::MIN, f32::max)
    };
    let hs: Vec<f32> = (0..=4).map(|x| height_at_x(x as f32)).collect();
    assert!(hs[1..].windows(2).all(|w| w[0] >= w[1] - 1e-3), "{hs:?}");
    assert!(hs[0] < hs[1], "{hs:?}");
    // The corner between the source and level 1: (10·8/9 + 7/9) / (10 + 1 + 2 open).
    let want = (10.0 * 8.0 / 9.0 + 7.0 / 9.0) / 13.0;
    assert!((hs[1] - want).abs() < 2e-3, "{} vs {want}", hs[1]);
}

#[test]
fn level_water_is_flat_and_covered_water_has_no_top() {
    let pack = Pack::new("water-sea");
    // A 3×3 sea of sources; the middle column continues one block up.
    let mut blocks: Vec<(IVec3, BlockState)> = (-1..=1)
        .flat_map(|x| (-1..=1).map(move |z| (IVec3::new(x, 0, z), water(0))))
        .collect();
    blocks.push((IVec3::Y, water(0)));
    let (m, _, _) = mesh(&pack, &blocks);
    let tops = water_tops(&m);
    // Corners touching the covered middle column rise to 1; the outer corners of the sea dip
    // towards the open air around it; no top face at the middle (it is covered).
    let at = |x: f32, z: f32| {
        tops.iter()
            .filter(|p| (p.x - x).abs() < 1e-3 && (p.z - z).abs() < 1e-3)
            .map(|p| p.y)
            .collect::<Vec<_>>()
    };
    assert!(at(0.0, 0.0).iter().all(|&y| (y - 1.0).abs() < 1e-3));
    assert!(at(1.0, 1.0).iter().all(|&y| (y - 1.0).abs() < 1e-3));
    let outer = 10.0 * (8.0 / 9.0) / 13.0;
    assert!(at(-1.0, -1.0).iter().all(|&y| (y - outer).abs() < 2e-3));
    // An edge corner between two sources and two open cells: 20·8/9 / 22.
    let edge = 20.0 * (8.0 / 9.0) / 22.0;
    assert!(
        at(-1.0, 0.0).iter().all(|&y| (y - edge).abs() < 2e-3),
        "{:?}",
        at(-1.0, 0.0)
    );
    // Top faces: 9 bottom-layer blocks minus the covered middle, plus the column's own top.
    let ups = m
        .sections
        .iter()
        .flat_map(|s| s.translucent.vertices.as_chunks::<4>().0.iter())
        .filter(|q| q.iter().all(|v| v.direction() == Direction::Up))
        .count();
    assert_eq!(ups, 8 + 1);
}

#[test]
fn waterlogged_blocks_hold_water_and_merge_with_it() {
    let pack = Pack::new("waterlogged");
    let slab = b("slab").with("type", "bottom").with("waterlogged", "true");
    let (m, _, _) = mesh(&pack, &[(IVec3::ZERO, slab), (IVec3::X, water(0))]);
    let (opaque, _, translucent) = totals(&m);
    assert_eq!(opaque, 6); // the slab itself
    // Two water boxes, the shared face between them hidden.
    assert_eq!(translucent, 5 + 5);
}

#[test]
fn lava_is_opaque_and_glows() {
    let pack = Pack::new("lava");
    let (m, _, _) = mesh(&pack, &[(IVec3::ZERO, b("lava").with("level", "0"))]);
    assert_eq!(totals(&m), (6, 0, 0));
    let o = &m.sections[0].opaque;
    assert!(
        o.vertices
            .iter()
            .all(|v| v.emission() == 15 && v.tint() == [255; 3])
    );
}

#[test]
fn bare_states_use_default_properties() {
    // The pack's slab only has a `type=bottom` variant; a bare `slab` (26.x default state)
    // must still get geometry.
    let pack = Pack::new("bare");
    let (m, assets, _) = mesh(&pack, &[(IVec3::ZERO, b("slab"))]);
    assert_eq!(totals(&m), (6, 0, 0));
    assert!(assets.unknown_blocks().is_empty());
}

#[test]
fn packs_override_textures_models_and_blockstates() {
    // The handmade pack plays the client jar; two packs go on top (the second wins).
    let base = Pack::new("stack-base");
    let low = Pack::empty("stack-low");
    let high = Pack::empty("stack-high");
    // Texture: both packs replace the grass texture; the higher one wins.
    low.png("block/grass", [255, 0, 0, 255], [255, 0, 0, 255]);
    high.png("block/grass", [0, 255, 0, 255], [0, 255, 0, 255]);
    // Model: stone becomes a bottom slab.
    low.write(
        "assets/minecraft/models/block/stone.json",
        r#"{"parent": "block/slab"}"#,
    );
    // Blockstate: glass now uses the (overridden) stone model.
    high.write(
        "assets/minecraft/blockstates/glass.json",
        r#"{"variants": {"": {"model": "block/stone"}}}"#,
    );
    let (stack, warnings) = AssetStack::open(&base.0, &[low.0.clone(), high.0.clone()]).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");

    let sel = Selection::new(IVec3::splat(-16), IVec3::splat(31));
    let mut grid = BlockGrid::new(sel);
    for (pos, name) in [(IVec3::ZERO, "glass"), (IVec3::new(4, 0, 0), "grass_block")] {
        let id = grid.states_mut().intern(b(name)).unwrap();
        grid.set(pos, id);
    }
    let assets = MeshAssets::build(&stack, grid.states());
    let m = mesh_world(&grid, &assets);

    let tex = assets.textures();
    let layer = tex.layer(&aktis_assets::ResourceLocation::parse("block/grass").unwrap());
    let texel = (layer * tex.size() * tex.size() * 4) as usize;
    assert_eq!(&tex.mip_data(0)[texel..texel + 4], &[0, 255, 0, 255]);

    // Glass is now an opaque slab (top face at y = 0.5), not a cutout cube.
    let glass_top = m
        .sections
        .iter()
        .flat_map(|s| s.opaque.vertices.iter())
        .map(|v| v.local_position())
        .filter(|p| p.x < 2.0)
        .fold(f32::MIN, |top, p| top.max(p.y));
    assert_eq!(glass_top, 0.5);
    assert_eq!(totals(&m), (12, 0, 0));
}

#[test]
fn block_state_light_levels_reach_vertices() {
    let pack = Pack::new("light");
    // Plain cubes for blocks that glow by state, and a modded block whose model element
    // glows (level 9) but which isn't in the light table.
    for name in ["glowstone", "glow_rock"] {
        pack.write(
            &format!("assets/minecraft/blockstates/{name}.json"),
            &format!(r#"{{"variants": {{"": {{"model": "block/{name}"}}}}}}"#),
        );
    }
    pack.write(
        "assets/minecraft/models/block/glowstone.json",
        r#"{"parent": "block/cube_plain", "textures": {"down": "block/stone", "up": "block/stone", "side": "block/stone"}}"#,
    );
    pack.write(
        "assets/minecraft/models/block/glow_rock.json",
        r##"{"textures": {"t": "block/stone"}, "elements": [{"from": [0,0,0], "to": [16,16,16],
            "light_emission": 9, "faces": {"up": {"texture": "#t"}}}]}"##,
    );
    // A furnace whose lit model also has a dim element (3): the table's 13 wins.
    pack.write(
        "assets/minecraft/blockstates/furnace.json",
        r#"{"variants": {"lit=false": {"model": "block/stone"}, "lit=true": {"model": "block/furnace_on"}}}"#,
    );
    pack.write(
        "assets/minecraft/models/block/furnace_on.json",
        r##"{"textures": {"t": "block/stone"}, "elements": [{"from": [0,0,0], "to": [16,16,16],
            "light_emission": 3, "faces": {"up": {"texture": "#t"}}}]}"##,
    );

    let emission_at = |state: BlockState| {
        let (m, _, _) = mesh(&pack, &[(IVec3::ZERO, state)]);
        let levels: Vec<u8> = m.sections[0]
            .opaque
            .vertices
            .iter()
            .map(|v| v.emission())
            .collect();
        assert!(!levels.is_empty());
        assert!(levels.iter().all(|&l| l == levels[0]), "{levels:?}");
        levels[0]
    };
    assert_eq!(emission_at(b("glowstone")), 15, "whole model glows");
    assert_eq!(emission_at(b("furnace").with("lit", "true")), 13);
    assert_eq!(emission_at(b("furnace").with("lit", "false")), 0);
    assert_eq!(
        emission_at(b("glow_rock")),
        9,
        "model emission still counts"
    );
    assert_eq!(emission_at(b("stone")), 0);
}

// ---------- entities (M4 task 12) ----------

use aktis_world::{
    Billboard, BlockDisplay, Display, Entity, EntityKind, ItemDisplay, ItemFrame, ItemStack,
    Painting, PaintingRef,
};
use glam::{DVec3, Mat4};

/// The test pack plus entity assets: painting variants, item frame models, a gem item.
fn entity_pack(tag: &str) -> Pack {
    let pack = Pack::new(tag);
    pack.write(
        "data/minecraft/painting_variant/wide.json",
        r#"{"asset_id": "minecraft:wide_art", "width": 2, "height": 1}"#,
    );
    pack.png("painting/wide_art", [200, 30, 30, 255], [30, 200, 30, 255]);
    pack.png("painting/back", [90, 60, 30, 255], [90, 60, 30, 255]);
    // Frames: one back panel at the south side of the block, facing north.
    for (name, tex) in [
        ("item_frame", "block/stone"),
        ("item_frame_map", "block/stone"),
        ("glow_item_frame", "block/grass"),
        ("glow_item_frame_map", "block/grass"),
    ] {
        pack.write(
            &format!("assets/minecraft/models/block/{name}.json"),
            &format!(
                r##"{{"textures": {{"back": "{tex}"}}, "elements": [{{"from": [2,2,15], "to": [14,14,16],
                    "faces": {{"north": {{"texture": "#back"}}}}}}]}}"##
            ),
        );
    }
    for name in ["item_frame", "glow_item_frame"] {
        pack.write(
            &format!("assets/minecraft/blockstates/{name}.json"),
            &format!(
                r#"{{"variants": {{"map=false": {{"model": "block/{name}"}},
                    "map=true": {{"model": "block/{name}_map"}}}}}}"#
            ),
        );
    }
    // A 1×1 generated item: front, back and 4 sides. Like vanilla, `fixed` turns it to face
    // north (the frame's front).
    pack.write(
        "assets/minecraft/models/item/generated.json",
        r#"{"parent": "builtin/generated", "display": {"fixed": {"rotation": [0, 180, 0]}}}"#,
    );
    for item in ["gem", "filled_map"] {
        pack.write(
            &format!("assets/minecraft/models/item/{item}.json"),
            r#"{"parent": "item/generated", "textures": {"layer0": "block/stone"}}"#,
        );
        pack.write(
            &format!("assets/minecraft/items/{item}.json"),
            &format!(
                r#"{{"model": {{"type": "minecraft:model", "model": "minecraft:item/{item}",
                    "tints": [{{"type": "minecraft:constant", "value": -16711936}}]}}}}"#
            ),
        );
    }
    pack.write(
        "assets/minecraft/items/chest.json",
        r#"{"model": {"type": "minecraft:special", "base": "minecraft:item/chest",
            "model": {"type": "minecraft:chest", "texture": "minecraft:normal"}}}"#,
    );
    pack
}

fn entity(pos: DVec3, kind: EntityKind) -> Entity {
    Entity {
        id: "test".into(),
        pos,
        rotation: [0.0, 0.0],
        kind,
    }
}

fn frame(block: IVec3, facing: Direction, item: Option<&str>) -> ItemFrame {
    ItemFrame {
        glow: false,
        facing,
        block_pos: block,
        item: item.map(|id| ItemStack::new(format!("minecraft:{id}"))),
        item_rotation: 0,
        invisible: false,
    }
}

fn display(transformation: Mat4) -> Display {
    Display {
        transformation,
        billboard: Billboard::Fixed,
    }
}

/// Meshes `entities` (plus `blocks`) over -16..31; returns the mesh, stats and assets.
fn mesh_entities_in(
    pack: &Pack,
    blocks: &[(IVec3, BlockState)],
    entities: &[Entity],
) -> (WorldMesh, EntityMeshStats, MeshAssets) {
    let mut grid = BlockGrid::new(Selection::new(IVec3::splat(-16), IVec3::splat(31)));
    for (pos, state) in blocks {
        let id = grid.states_mut().intern(state.clone()).unwrap();
        grid.set(*pos, id);
    }
    let stack = pack.stack();
    let assets = MeshAssets::build_with_entities(&stack, grid.states(), entities, 128);
    let mut mesh = mesh_world(&grid, &assets);
    let stats = mesh_entities(entities, &assets, &mut mesh);
    (mesh, stats, assets)
}

/// Every quad as world positions (relative to the mesh origin) with its vertices.
fn world_quads(m: &WorldMesh) -> Vec<([Vec3; 4], [Vertex; 4])> {
    let mut out = Vec::new();
    for s in &m.sections {
        let off = (s.key * 16 - m.origin).as_vec3();
        for data in [&s.opaque, &s.cutout, &s.translucent] {
            for q in data.vertices.chunks(4) {
                let v: [Vertex; 4] = q.try_into().unwrap();
                out.push((v.map(|v| v.local_position() + off), v));
            }
        }
    }
    out
}

fn normal(p: &[Vec3; 4]) -> Vec3 {
    (p[1] - p[0]).cross(p[2] - p[0]).normalize()
}

fn bounds_of<'a>(ps: impl IntoIterator<Item = &'a Vec3>) -> (Vec3, Vec3) {
    ps.into_iter().fold(
        (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
        |(lo, hi), p| (lo.min(*p), hi.max(*p)),
    )
}

fn close(a: Vec3, b: Vec3) -> bool {
    (a - b).abs().max_element() < 2e-3
}

#[test]
fn paintings_are_boxes_with_front_back_and_edges() {
    let pack = entity_pack("painting");
    // 2×1 painting facing east, its centre 1/32 off a wall at x = 5.
    let pos = DVec3::new(5.0 + 1.0 / 32.0, 3.5, 2.0);
    let painting = |variant: &str| {
        entity(
            pos,
            EntityKind::Painting(Painting {
                variant: Some(PaintingRef::Id(format!("minecraft:{variant}"))),
                facing: Direction::East,
                block_pos: IVec3::new(5, 3, 1),
            }),
        )
    };
    let (m, stats, assets) = mesh_entities_in(&pack, &[], &[painting("wide"), painting("missing")]);
    assert_eq!((stats.drawn, stats.skipped), (1, 1));
    // Front 1 + back 2 tiles + top/bottom 2 × 2 + sides 2.
    assert_eq!(stats.quads, 9);
    assert_eq!(m.stats.quads, 9);
    let quads = world_quads(&m);
    let origin = m.origin.as_vec3();
    let front_layer = assets
        .textures()
        .layer(&"minecraft:painting/wide_art".parse_loc());
    let fronts: Vec<_> = quads
        .iter()
        .filter(|(_, v)| u32::from(v[0].layer) == front_layer)
        .collect();
    assert_eq!(fronts.len(), 1);
    let (p, v) = fronts[0];
    assert!(close(normal(p), Vec3::X), "{}", normal(p));
    let (lo, hi) = bounds_of(p);
    assert!(
        close(lo + origin, Vec3::new(5.0 + 1.0 / 16.0, 3.0, 1.0)),
        "{lo}"
    );
    assert!(
        close(hi + origin, Vec3::new(5.0 + 1.0 / 16.0, 4.0, 3.0)),
        "{hi}"
    );
    // Seen from the east the texture's left edge (u = 0) is at the south (+z) end.
    for (p, v) in p.iter().zip(v) {
        let u = v.uv().x;
        assert!(
            (u - (3.0 - (p.z + origin.z)) / 2.0).abs() < 1e-3,
            "u {u} at {p}"
        );
    }
    // The whole box lies within 1/16 of the wall, back faces point west.
    let all = bounds_of(quads.iter().flat_map(|(p, _)| p.iter()));
    assert!(
        close(all.0 + origin, Vec3::new(5.0, 3.0, 1.0))
            && close(all.1 + origin, Vec3::new(5.0625, 4.0, 3.0))
    );
    assert_eq!(
        quads
            .iter()
            .filter(|(p, _)| close(normal(p), -Vec3::X))
            .count(),
        2
    );
}

trait ParseLoc {
    fn parse_loc(&self) -> aktis_assets::ResourceLocation;
}

impl ParseLoc for str {
    fn parse_loc(&self) -> aktis_assets::ResourceLocation {
        aktis_assets::ResourceLocation::parse(self).unwrap()
    }
}

#[test]
fn item_frames_hang_on_the_wall_with_their_item() {
    let pack = entity_pack("frame");
    let block = IVec3::new(2, 4, 6);
    // Facing west: attached to the block on its east side.
    let e = entity(
        block.as_dvec3() + 0.5,
        EntityKind::ItemFrame(frame(block, Direction::West, Some("gem"))),
    );
    let (m, stats, assets) = mesh_entities_in(&pack, &[], &[e]);
    assert_eq!((stats.drawn, stats.quads), (1, 1 + 6));
    let origin = m.origin.as_vec3();
    let b = block.as_vec3();
    let quads = world_quads(&m);
    let stone = assets
        .textures()
        .layer(&"minecraft:block/stone".parse_loc());
    // The frame's back panel: 1/16 in front of the east wall, facing west.
    let panel = quads
        .iter()
        .find(|(p, v)| v[0].tint() == [255; 3] && close(normal(p), -Vec3::X))
        .expect("frame panel");
    let (lo, hi) = bounds_of(&panel.0);
    assert!(
        close(
            lo + origin,
            b + Vec3::new(15.0 / 16.0, 2.0 / 16.0, 2.0 / 16.0)
        ),
        "{lo}"
    );
    assert!(
        close(
            hi + origin,
            b + Vec3::new(15.0 / 16.0, 14.0 / 16.0, 14.0 / 16.0)
        ),
        "{hi}"
    );
    // The item: half size, centred 7/16 east of the block centre, tinted green, its front
    // (`fixed` rotation) facing west like the frame.
    let item: Vec<_> = quads
        .iter()
        .filter(|(_, v)| v[0].tint() == [0, 255, 0])
        .collect();
    assert_eq!(item.len(), 6);
    assert!(item.iter().all(|(_, v)| u32::from(v[0].layer) == stone));
    let (lo, hi) = bounds_of(item.iter().flat_map(|(p, _)| p.iter()));
    let centre = (lo + hi) / 2.0 + origin;
    assert!(
        close(centre, b + Vec3::new(0.5 + 7.0 / 16.0, 0.5, 0.5)),
        "{centre}"
    );
    assert!(
        close(hi - lo, Vec3::new(1.0 / 32.0, 0.5, 0.5)),
        "{}",
        hi - lo
    );
    let biggest = item
        .iter()
        .max_by(|a, b| {
            let area = |p: &[Vec3; 4]| (p[1] - p[0]).cross(p[2] - p[0]).length();
            area(&a.0).total_cmp(&area(&b.0))
        })
        .unwrap();
    assert!(close(normal(&biggest.0).abs(), Vec3::X));
}

#[test]
fn frame_variants_rotation_and_skipped_items() {
    let pack = entity_pack("frame2");
    let block = IVec3::new(0, 0, 0);
    let mk = |f: ItemFrame| entity(block.as_dvec3() + 0.5, EntityKind::ItemFrame(f));
    let glow = ItemFrame {
        glow: true,
        ..frame(block, Direction::Up, None)
    };
    let invisible = ItemFrame {
        invisible: true,
        ..frame(block, Direction::North, Some("gem"))
    };
    let empty_invisible = ItemFrame {
        invisible: true,
        ..frame(block, Direction::North, None)
    };
    let special = frame(block, Direction::North, Some("chest"));
    let map = frame(block, Direction::North, Some("filled_map"));
    let (m, stats, assets) = mesh_entities_in(
        &pack,
        &[],
        &[
            mk(glow),
            mk(invisible),
            mk(empty_invisible),
            mk(special),
            mk(map),
        ],
    );
    // glow frame 1, invisible frame's item 6, chest: frame 1 + the special chest's three
    // boxes 18 (M17), map: frame 1 + item 6.
    assert_eq!((stats.drawn, stats.skipped, stats.quads), (4, 1, 33));
    let grass = assets
        .textures()
        .layer(&"minecraft:block/grass".parse_loc());
    let quads = world_quads(&m);
    // The glow frame faces up and lies on the floor of its block.
    let g: Vec<_> = quads
        .iter()
        .filter(|(_, v)| u32::from(v[0].layer) == grass)
        .collect();
    assert_eq!(g.len(), 1);
    assert!(close(normal(&g[0].0), Vec3::Y));
    let (lo, _) = bounds_of(&g[0].0);
    assert!((lo.y + m.origin.y as f32 - 1.0 / 16.0).abs() < 1e-3, "{lo}");
}

#[test]
fn item_rotation_turns_the_item_in_45_degree_steps() {
    let pack = entity_pack("rot");
    let block = IVec3::ZERO;
    let quads_for = |rot: u8| {
        let f = ItemFrame {
            item_rotation: rot,
            invisible: true,
            ..frame(block, Direction::North, Some("gem"))
        };
        let (m, _, _) = mesh_entities_in(
            &pack,
            &[],
            &[entity(DVec3::splat(0.5), EntityKind::ItemFrame(f))],
        );
        let q = world_quads(&m);
        bounds_of(q.iter().flat_map(|(p, _)| p.iter()))
    };
    let (lo0, hi0) = quads_for(0);
    let (lo1, hi1) = quads_for(1);
    let (lo2, hi2) = quads_for(2);
    // 45°: the square's diagonal (0.5·√2) spans x and y; 90°: back to a square.
    assert!(
        ((hi1 - lo1).x - 0.5 * 2f32.sqrt()).abs() < 0.02,
        "{}",
        hi1 - lo1
    );
    assert!(close(hi2 - lo2, hi0 - lo0));
}

#[test]
fn block_displays_follow_their_transformation() {
    let pack = entity_pack("bdisplay");
    let at = DVec3::new(3.0, 1.0, -2.0);
    // Identity: the block's corner at the entity position, like a placed block.
    let plain = entity(
        at,
        EntityKind::BlockDisplay(BlockDisplay {
            state: b("slab"),
            display: display(Mat4::IDENTITY),
        }),
    );
    let (m, stats, _) = mesh_entities_in(&pack, &[], &[plain]);
    let (placed, _, _) = mesh(
        &pack,
        &[(IVec3::new(3, 1, -2), {
            let mut s = b("slab");
            s.properties.insert("type".into(), "bottom".into());
            s
        })],
    );
    assert_eq!(stats.quads, 6);
    // The display has the slab's default state (bare name → type=bottom, filled in).
    let mut a: Vec<_> = world_quads(&m).into_iter().map(|(_, v)| v).collect();
    let mut p: Vec<_> = world_quads(&placed).into_iter().map(|(_, v)| v).collect();
    a.sort_by_key(|v| v.map(|v| (v.position, v.uv)));
    p.sort_by_key(|v| v.map(|v| (v.position, v.uv)));
    assert_eq!(a, p);

    // Flipped upside down about the block centre: a top slab (y 0.5..1).
    let flip = Mat4::from_translation(Vec3::splat(0.5))
        * Mat4::from_rotation_x(std::f32::consts::PI)
        * Mat4::from_translation(Vec3::splat(-0.5));
    let flipped = entity(
        at,
        EntityKind::BlockDisplay(BlockDisplay {
            state: b("slab"),
            display: display(flip),
        }),
    );
    let (m, _, _) = mesh_entities_in(&pack, &[], &[flipped]);
    let q = world_quads(&m);
    let (lo, hi) = bounds_of(q.iter().flat_map(|(p, _)| p.iter()));
    let o = m.origin.as_vec3();
    assert!(close(lo + o, Vec3::new(3.0, 1.5, -2.0)) && close(hi + o, Vec3::new(4.0, 2.0, -1.0)));
    // Normals still point out of the box.
    let centre = (lo + hi) / 2.0;
    for (p, _) in &q {
        let c = (p[0] + p[1] + p[2] + p[3]) / 4.0;
        assert!(normal(p).dot(c - centre) > 0.0);
    }

    // A mirroring scale keeps faces outward (the cube spans x 2..3); yaw 90 (facing west)
    // turns +Z to −X about the entity position (x 2..3, z −2..−1).
    let mirror = entity(
        at,
        EntityKind::BlockDisplay(BlockDisplay {
            state: b("stone"),
            display: display(Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0))),
        }),
    );
    let mut turned = entity(
        at,
        EntityKind::BlockDisplay(BlockDisplay {
            state: b("stone"),
            display: display(Mat4::IDENTITY),
        }),
    );
    turned.rotation = [90.0, 0.0];
    for e in [mirror, turned] {
        let (m, _, _) = mesh_entities_in(&pack, &[], &[e]);
        let q = world_quads(&m);
        let (lo, hi) = bounds_of(q.iter().flat_map(|(p, _)| p.iter()));
        let o = m.origin.as_vec3();
        assert!(close(lo + o, Vec3::new(2.0, 1.0, -2.0)), "{}", lo + o);
        assert!(close(hi + o, Vec3::new(3.0, 2.0, -1.0)), "{}", hi + o);
        let centre = (lo + hi) / 2.0;
        for (p, _) in &q {
            let c = (p[0] + p[1] + p[2] + p[3]) / 4.0;
            assert!(normal(p).dot(c - centre) > 0.0);
        }
    }
}

#[test]
fn display_light_billboards_sections_and_item_displays() {
    let pack = entity_pack("misc");
    let torch = entity(
        DVec3::new(40.0, 0.0, 0.0),
        EntityKind::BlockDisplay(BlockDisplay {
            state: b("torch"),
            display: Display {
                transformation: Mat4::IDENTITY,
                billboard: Billboard::Center,
            },
        }),
    );
    let gem = entity(
        DVec3::new(-3.5, 2.5, 0.5),
        EntityKind::ItemDisplay(ItemDisplay {
            item: Some(ItemStack::new("minecraft:gem")),
            mode: "none".into(),
            display: display(Mat4::IDENTITY),
        }),
    );
    let (m, stats, _) = mesh_entities_in(&pack, &[(IVec3::ZERO, b("stone"))], &[torch, gem]);
    assert_eq!((stats.drawn, stats.billboards), (2, 1));
    // The torch is outside the selection's sections: a new section, list still sorted.
    assert!(m.sections.iter().any(|s| s.key == IVec3::new(2, 0, 0)));
    let keys: Vec<_> = m
        .sections
        .iter()
        .map(|s| (s.key.y, s.key.z, s.key.x))
        .collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted);
    assert_eq!(m.stats.sections, m.sections.len());
    let quads = world_quads(&m);
    // Torch quads keep their light (element 14, no table entry in this pack).
    assert!(quads.iter().any(|(_, v)| v[0].emission() == 14));
    // Item display (`none`): the sprite centred on the entity, turned 180° (front north).
    let item: Vec<_> = quads
        .iter()
        .filter(|(_, v)| v[0].tint() == [0, 255, 0])
        .collect();
    assert_eq!(item.len(), 6);
    let (lo, hi) = bounds_of(item.iter().flat_map(|(p, _)| p.iter()));
    assert!(close(
        (lo + hi) / 2.0 + m.origin.as_vec3(),
        Vec3::new(-3.5, 2.5, 0.5)
    ));
    assert!(close(hi - lo, Vec3::new(1.0, 1.0, 1.0 / 16.0)));
}

#[test]
fn every_quad_records_its_origin() {
    let pack = Pack::new("origins");
    let slab = b("slab").with("type", "bottom").with("waterlogged", "true");
    let stone_pos = IVec3::new(-3, 17, 5);
    let (m, _, grid) = mesh(
        &pack,
        &[(stone_pos, b("stone")), (IVec3::new(2, 0, 2), slab.clone())],
    );
    let stone_id = grid.states().id(&b("stone")).unwrap();
    let slab_id = grid.get(IVec3::new(2, 0, 2));
    let mut kinds = Vec::new();
    for s in &m.sections {
        for data in [&s.opaque, &s.cutout, &s.translucent] {
            assert_eq!(data.origins.len(), data.quad_count());
            for (o, quad) in data.origins.iter().zip(data.vertices.chunks(4)) {
                let pos = o.block_pos(s.key);
                // Every vertex lies within (or on the border of) its block.
                for v in quad {
                    let p = s.key * 16 + IVec3::ZERO;
                    let world = p.as_vec3() + v.local_position();
                    let rel = world - pos.as_vec3();
                    assert!(
                        rel.min_element() >= -1e-3 && rel.max_element() <= 1.0 + 1e-3,
                        "{rel}"
                    );
                }
                kinds.push((pos, o.kind, o.state));
            }
        }
    }
    let count = |k: QuadKind, p: IVec3, id: BlockId| {
        kinds
            .iter()
            .filter(|(pos, kind, s)| *kind == k && *pos == p && *s == id)
            .count()
    };
    assert_eq!(count(QuadKind::Block, stone_pos, stone_id), 6);
    assert_eq!(count(QuadKind::Block, IVec3::new(2, 0, 2), slab_id), 6);
    assert_eq!(
        count(QuadKind::Fluid, IVec3::new(2, 0, 2), slab_id),
        6,
        "waterlogged water box"
    );
    assert_eq!(kinds.len(), 18);
}

#[test]
fn entity_quads_record_the_block_they_are_in() {
    let pack = entity_pack("entity-origin");
    let pos = DVec3::new(5.0 + 1.0 / 32.0, 3.5, 2.0);
    let painting = entity(
        pos,
        EntityKind::Painting(Painting {
            variant: Some(PaintingRef::Id("minecraft:wide".into())),
            facing: Direction::East,
            block_pos: IVec3::new(5, 3, 1),
        }),
    );
    let (m, stats, _) = mesh_entities_in(&pack, &[], &[painting]);
    let origins: Vec<(IVec3, QuadOrigin)> = m
        .sections
        .iter()
        .flat_map(|s| {
            [&s.opaque, &s.cutout, &s.translucent]
                .into_iter()
                .flat_map(move |d| d.origins.iter().map(move |o| (o.block_pos(s.key), *o)))
        })
        .collect();
    assert_eq!(origins.len(), stats.quads);
    assert!(origins.iter().all(|(_, o)| o.kind == QuadKind::Entity
        && o.entity_type().map(EntityType::as_str) == Some("test")));
    // The painting spans blocks z 1..3 at x 5, y 3.
    assert!(
        origins
            .iter()
            .all(|(p, _)| p.x == 5 && p.y == 3 && (1..=2).contains(&p.z)),
        "{origins:?}"
    );
}

// --- Block entities (M16) -------------------------------------------------------------

/// A pack with a one-glyph font (`A`: a 5×8 white block), element-less sign and banner
/// models (as in 26.x, where banners draw nothing), and banner textures: a grey base, the
/// `base` mask over the cloth and a `stripe_top` mask over the cloth's top 14 rows.
fn block_entity_pack(tag: &str) -> Pack {
    let pack = Pack::empty(tag);
    pack.write(
        "assets/minecraft/font/default.json",
        r#"{"providers":[{"type":"space","advances":{" ":4}},
            {"type":"bitmap","file":"minecraft:font/ascii.png","ascent":7,"chars":["AB"]}]}"#,
    );
    let save = |name: &str, w: u32, h: u32, f: &dyn Fn(u32, u32) -> [u8; 4]| {
        let p = pack.0.join(format!("assets/minecraft/textures/{name}.png"));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        image::RgbaImage::from_fn(w, h, |x, y| image::Rgba(f(x, y)))
            .save(p)
            .unwrap();
    };
    save("font/ascii", 16, 8, &|x, _| {
        if x < 5 { [255; 4] } else { [0; 4] }
    });
    let cloth = |x: u32, y: u32| x < 42 && y < 41;
    save("entity/banner/banner_base", 64, 64, &|_, _| {
        [128, 128, 128, 255]
    });
    save("entity/banner/base", 64, 64, &|x, y| {
        if cloth(x, y) { [255; 4] } else { [0; 4] }
    });
    save("entity/banner/stripe_top", 64, 64, &|x, y| {
        if cloth(x, y) && y < 14 {
            [255; 4]
        } else {
            [0; 4]
        }
    });
    for p in ["base", "stripe_top"] {
        pack.write(
            &format!("data/minecraft/banner_pattern/{p}.json"),
            &format!(r#"{{"asset_id":"minecraft:{p}","translation_key":"x"}}"#),
        );
    }
    pack.write(
        "assets/minecraft/models/block/empty.json",
        r#"{"textures":{}}"#,
    );
    for block in ["oak_sign", "oak_wall_sign", "red_banner", "red_wall_banner"] {
        pack.write(
            &format!("assets/minecraft/blockstates/{block}.json"),
            r#"{"variants": {"": {"model": "block/empty"}}}"#,
        );
    }
    pack
}

fn sign_entity(pos: IVec3, front: &str, back: &str, glowing: bool) -> aktis_world::BlockEntity {
    use aktis_world::{BlockEntityKind, Sign, SignText, TextSpan};
    let side = |text: &str, glowing: bool| SignText {
        lines: [
            if text.is_empty() {
                vec![]
            } else {
                vec![TextSpan {
                    text: text.into(),
                    style: Default::default(),
                }]
            },
            vec![],
            vec![],
            vec![],
        ],
        color: aktis_assets::DyeColor::Black,
        glowing,
    };
    aktis_world::BlockEntity {
        pos,
        id: "minecraft:sign".into(),
        kind: BlockEntityKind::Sign(Sign {
            front: side(front, glowing),
            back: side(back, false),
            waxed: false,
        }),
    }
}

fn banner_entity(
    pos: IVec3,
    layers: &[(&str, aktis_assets::DyeColor)],
) -> aktis_world::BlockEntity {
    use aktis_world::{Banner, BannerLayer, BlockEntityKind};
    aktis_world::BlockEntity {
        pos,
        id: "minecraft:banner".into(),
        kind: BlockEntityKind::Banner(Banner {
            patterns: layers
                .iter()
                .map(|(p, c)| BannerLayer {
                    pattern: (*p).into(),
                    color: *c,
                })
                .collect(),
        }),
    }
}

/// Meshes blocks with their block entities.
fn mesh_block_entities_in(
    pack: &Pack,
    blocks: &[(IVec3, BlockState)],
    entities: Vec<aktis_world::BlockEntity>,
) -> (WorldMesh, BlockEntityMeshStats, MeshAssets) {
    mesh_block_entities_with(pack, blocks, entities, &aktis_assets::Skins::new())
}

/// [`mesh_block_entities_in`] with the skins the app has.
fn mesh_block_entities_with(
    pack: &Pack,
    blocks: &[(IVec3, BlockState)],
    entities: Vec<aktis_world::BlockEntity>,
    skins: &aktis_assets::Skins,
) -> (WorldMesh, BlockEntityMeshStats, MeshAssets) {
    let mut grid = BlockGrid::new(Selection::new(IVec3::splat(-16), IVec3::splat(31)));
    for (pos, state) in blocks {
        let id = grid.states_mut().intern(state.clone()).unwrap();
        grid.set(*pos, id);
    }
    for e in entities {
        assert!(grid.insert_block_entity(e));
    }
    let stack = pack.stack();
    let assets = MeshAssets::build_for_grid(&stack, &grid, &[], skins, 128);
    let mut mesh = mesh_world(&grid, &assets);
    let stats = mesh_block_entities(&grid, &assets, &mut mesh);
    (mesh, stats, assets)
}

/// Texel of a texture-array layer at `uv` (nearest).
fn texel_at(a: &aktis_assets::TextureArray, layer: u16, uv: glam::Vec2) -> [u8; 4] {
    let s = a.size();
    let x = ((uv.x * s as f32) as u32).min(s - 1);
    let y = ((uv.y * s as f32) as u32).min(s - 1);
    let i = ((u32::from(layer) * s * s + y * s + x) * 4) as usize;
    a.mip_data(0)[i..i + 4].try_into().unwrap()
}

#[test]
fn sign_text_floats_over_the_board_and_glows() {
    let pack = block_entity_pack("sign");
    let pos = IVec3::new(2, 3, 4);
    let sign = b("oak_sign").with("rotation", "0");
    let (mesh, stats, assets) =
        mesh_block_entities_in(&pack, &[(pos, sign)], vec![sign_entity(pos, "A", "", true)]);
    assert_eq!((stats.drawn, stats.quads), (1, 1));
    // Text needs 128 px layers.
    assert_eq!(assets.textures().size(), 128);
    let quads = world_quads(&mesh);
    let (p, v) = &quads[0];
    assert!(close(normal(p), Vec3::Z));
    let base = (pos - mesh.origin).as_vec3();
    let (lo, hi) = bounds_of(p);
    // Over the front face (z 8.667/16) by the game's 0.005 block; 94 font px wide at 1/96
    // block each, centred; 44 px tall around y 13.333/16.
    assert!(close(
        lo,
        base + Vec3::new(
            0.5 - 47.0 / 96.0,
            13.333_333 / 16.0 - 22.0 / 96.0,
            8.746_667 / 16.0
        )
    ));
    assert!(close(
        hi,
        base + Vec3::new(
            0.5 + 47.0 / 96.0,
            13.333_333 / 16.0 + 22.0 / 96.0,
            8.746_667 / 16.0
        )
    ));
    assert_eq!(v[0].emission(), 15);
    assert!(!v[0].shaded());
    // The glyph is in the picture: the box's top-left texel at font px (44, 2).
    let tl = v[0].uv();
    let br = v[2].uv();
    let at = |fx: f32, fy: f32| {
        texel_at(
            assets.textures(),
            v[0].layer,
            tl + (br - tl) * glam::Vec2::new(fx / 94.0, fy / 44.0),
        )
    };
    // Glowing black text: black glyph, cream outline.
    assert_eq!(at(44.5, 2.5), [0, 0, 0, 255]);
    assert_eq!(at(43.5, 2.5), [0xF0, 0xEB, 0xCC, 255]);
    assert_eq!(at(10.5, 30.5)[3], 0);
    // The quad belongs to the sign block.
    let origin = mesh
        .sections
        .iter()
        .flat_map(|s| s.cutout.origins.iter().map(move |o| (s.key, *o)))
        .next()
        .unwrap();
    assert_eq!(
        origin.1.kind,
        QuadKind::BlockEntity,
        "a block-entity quad (M19 task 5)"
    );
    assert_eq!(origin.1.block_pos(origin.0), pos);
}

#[test]
fn sign_text_turns_with_the_sign_and_shows_on_both_sides() {
    let pack = block_entity_pack("sign-turn");
    let pos = IVec3::ZERO;
    let base = |m: &WorldMesh| (pos - m.origin).as_vec3();
    // Rotation 4: a quarter turn clockwise from above; the front faces west.
    let (mesh, stats, _) = mesh_block_entities_in(
        &pack,
        &[(pos, b("oak_sign").with("rotation", "4"))],
        vec![sign_entity(pos, "A", "B", false)],
    );
    assert_eq!(stats.quads, 2);
    let quads = world_quads(&mesh);
    let mut normals: Vec<Vec3> = quads.iter().map(|(p, _)| normal(p)).collect();
    normals.sort_by(|a, b| a.x.total_cmp(&b.x));
    assert!(close(normals[0], -Vec3::X) && close(normals[1], Vec3::X));
    let front = quads
        .iter()
        .find(|(p, _)| close(normal(p), -Vec3::X))
        .unwrap();
    // West of the post: x = 1 − 8.7467/16.
    assert!((front.0[0].x - (base(&mesh).x + 1.0 - 8.746_667 / 16.0)).abs() < 2e-3);
    assert_eq!(front.1[0].emission(), 0);
    // A wall sign facing north (hung on the south wall of its block): text faces north.
    let (mesh, _, _) = mesh_block_entities_in(
        &pack,
        &[(pos, b("oak_wall_sign").with("facing", "north"))],
        vec![sign_entity(pos, "A", "", false)],
    );
    let (p, _) = &world_quads(&mesh)[0];
    assert!(close(normal(p), -Vec3::Z));
    // Against the south wall: z = 1 − 1.7467/16, centred at y 8.333/16.
    let c = (p[0] + p[2]) / 2.0 - base(&mesh);
    assert!(
        close(c, Vec3::new(0.5, 8.333_333 / 16.0, 1.0 - 1.746_667 / 16.0)),
        "{c}"
    );
}

#[test]
fn signs_without_text_or_block_draw_nothing() {
    let pack = block_entity_pack("sign-empty");
    let (_, stats, assets) = mesh_block_entities_in(
        &pack,
        &[
            (IVec3::ZERO, b("oak_sign")),
            (IVec3::X, b("stone")), // a sign entity whose block isn't a sign
        ],
        vec![
            sign_entity(IVec3::ZERO, "", "", false),
            sign_entity(IVec3::X, "A", "", false),
        ],
    );
    assert_eq!((stats.drawn, stats.skipped, stats.quads), (0, 2, 0));
    // No pictures: the array keeps its small layers.
    assert!(assets.textures().size() < 128);
}

#[test]
fn banners_stack_their_layers_and_share_designs() {
    use aktis_assets::DyeColor;
    let pack = block_entity_pack("banner");
    let stripe = [("minecraft:stripe_top", DyeColor::Black)];
    let (mesh, stats, assets) = mesh_block_entities_in(
        &pack,
        &[
            (IVec3::ZERO, b("red_banner").with("rotation", "0")),
            (IVec3::new(4, 0, 0), b("red_banner").with("rotation", "8")),
            (
                IVec3::new(8, 2, 0),
                b("red_wall_banner").with("facing", "south"),
            ),
        ],
        vec![
            banner_entity(IVec3::ZERO, &stripe),
            banner_entity(IVec3::new(4, 0, 0), &stripe),
            banner_entity(IVec3::new(8, 2, 0), &[]),
        ],
    );
    // Standing: pole, cloth, bar; wall: cloth and bar; six faces each.
    assert_eq!(stats.drawn, 3);
    assert_eq!(stats.quads, 18 + 18 + 12);
    // Two designs (red with a stripe, plain red), 64 px each: one layer each.
    assert_eq!(assets.textures().size(), 64);
    let quads = world_quads(&mesh);
    let origin = mesh.origin.as_vec3();
    // The first banner's cloth front: the biggest +Z face near x 0.5.
    let front = quads
        .iter()
        .filter(|(p, _)| close(normal(p), Vec3::Z) && (p[0].x + origin.x) < 2.0)
        .max_by(|a, b| {
            let area = |p: &[Vec3; 4]| (p[1] - p[0]).cross(p[2] - p[0]).length();
            area(&a.0).total_cmp(&area(&b.0))
        })
        .unwrap();
    let (lo, hi) = bounds_of(&front.0);
    assert!(close(
        lo + origin,
        Vec3::new(0.5 - 10.0 / 24.0, 4.0 / 24.0, 0.5 + 2.0 / 24.0)
    ));
    assert!(close(
        hi + origin,
        Vec3::new(0.5 + 10.0 / 24.0, 44.0 / 24.0, 0.5 + 2.0 / 24.0)
    ));
    // Its texture: the black stripe over the top, red below (grey base × white masks).
    let v = &front.1;
    let (tl, br) = (v[0].uv(), v[2].uv());
    let at = |fy: f32| texel_at(assets.textures(), v[0].layer, tl.lerp(br, fy));
    let black = DyeColor::Black.texture_rgb();
    let red = DyeColor::Red.texture_rgb();
    assert_eq!(at(0.05), [black[0], black[1], black[2], 255]);
    assert_eq!(at(0.9), [red[0], red[1], red[2], 255]);
    // The second banner (turned half round) shares the first one's picture.
    let layers: std::collections::BTreeSet<u16> = quads.iter().map(|(_, v)| v[0].layer).collect();
    assert_eq!(layers.len(), 2);
    // The wall banner hangs from the bar near the top of its block down below it.
    let wall: Vec<_> = quads
        .iter()
        .filter(|(p, _)| (p[0].x + origin.x) > 7.0)
        .flat_map(|(p, _)| p.iter().map(|q| *q + origin))
        .collect();
    let (lo, hi) = bounds_of(&wall);
    assert!((lo.y - (2.0 - 0.8125)).abs() < 2e-3, "{lo}");
    assert!((hi.y - (2.0 + 0.854_167)).abs() < 2e-3, "{hi}");
    assert!(lo.z > -1e-3 && hi.z < 0.15);
}

/// A pack with head blocks and their textures: each texture is grey with its head's face
/// (the front of the 8×8×8 box at texel (8, 8)) in `face` and a transparent hat area but
/// for the hat's front, which is white.
fn head_pack(name: &str) -> Pack {
    let pack = block_entity_pack(name);
    let save = |tex: &str, w: u32, h: u32, face: [u8; 4]| {
        let p = pack.0.join(format!("assets/minecraft/textures/{tex}.png"));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let k = w / 64;
        image::RgbaImage::from_fn(w, h, |x, y| {
            let (x, y) = (x / k, y / k);
            image::Rgba(if (8..16).contains(&x) && (8..16).contains(&y) {
                face
            } else if (40..48).contains(&x) && (8..16).contains(&y) {
                [255; 4]
            } else if x >= 32 && y < 16 {
                [0; 4]
            } else {
                [90, 90, 90, 255]
            })
        })
        .save(p)
        .unwrap();
    };
    save("entity/skeleton/skeleton", 64, 32, [200, 0, 0, 255]);
    save("entity/piglin/piglin", 64, 64, [0, 200, 0, 255]);
    save("entity/enderdragon/dragon", 256, 256, [0, 0, 200, 255]);
    save("entity/player/wide/steve", 64, 64, [10, 20, 30, 255]);
    save("entity/player/slim/alex", 64, 64, [40, 50, 60, 255]);
    save("entity/head/knight", 64, 64, [70, 80, 90, 255]);
    for block in [
        "skeleton_skull",
        "skeleton_wall_skull",
        "piglin_head",
        "dragon_head",
        "player_head",
    ] {
        pack.write(
            &format!("assets/minecraft/blockstates/{block}.json"),
            r#"{"variants": {"": {"model": "block/empty"}}}"#,
        );
    }
    pack
}

fn skull_entity(pos: IVec3, profile: Option<aktis_world::Profile>) -> aktis_world::BlockEntity {
    aktis_world::BlockEntity {
        pos,
        id: "minecraft:skull".into(),
        kind: aktis_world::BlockEntityKind::Skull(aktis_world::Skull { profile }),
    }
}

/// The face quad of the head at `x` (the quad showing `face` at its middle) and its colour.
fn head_face(
    mesh: &WorldMesh,
    assets: &MeshAssets,
    x: f32,
    face: impl Fn([u8; 4]) -> bool,
) -> Option<([Vec3; 4], [u8; 4])> {
    let origin = mesh.origin.as_vec3();
    world_quads(mesh).into_iter().find_map(|(p, v)| {
        let px = (p[0] + origin).x;
        if !(x - 1.0..x + 2.0).contains(&px) {
            return None;
        }
        let mid = v[0].uv().lerp(v[2].uv(), 0.5);
        let c = texel_at(assets.textures(), v[0].layer, mid);
        face(c).then(|| (p.map(|q| q + origin), c))
    })
}

#[test]
fn heads_face_their_rotation_and_hang_on_walls() {
    let pack = head_pack("heads");
    let red = |c: [u8; 4]| c == [200, 0, 0, 255];
    let (mesh, stats, assets) = mesh_block_entities_in(
        &pack,
        &[
            (IVec3::ZERO, b("skeleton_skull").with("rotation", "0")),
            (
                IVec3::new(4, 0, 0),
                b("skeleton_skull").with("rotation", "4"),
            ),
            (
                IVec3::new(8, 0, 0),
                b("skeleton_wall_skull").with("facing", "east"),
            ),
        ],
        vec![
            skull_entity(IVec3::ZERO, None),
            skull_entity(IVec3::new(4, 0, 0), None),
            skull_entity(IVec3::new(8, 0, 0), None),
        ],
    );
    // One 8×8×8 box each; one texture shared.
    assert_eq!((stats.drawn, stats.quads), (3, 18));
    let layers: std::collections::BTreeSet<u16> =
        world_quads(&mesh).iter().map(|(_, v)| v[0].layer).collect();
    assert_eq!(layers.len(), 1);
    // Rotation 0 looks north, 4 east (clockwise from above).
    let (p, _) = head_face(&mesh, &assets, 0.0, red).unwrap();
    assert!(close(normal(&p), Vec3::NEG_Z), "{p:?}");
    let (lo, hi) = bounds_of(&p);
    assert!(close(lo, Vec3::new(0.25, 0.0, 0.25)) && close(hi, Vec3::new(0.75, 0.5, 0.25)));
    let (p, _) = head_face(&mesh, &assets, 4.0, red).unwrap();
    assert!(close(normal(&p), Vec3::X));
    // The wall skull faces east from the block's west side, a quarter block up.
    let (p, _) = head_face(&mesh, &assets, 8.0, red).unwrap();
    assert!(close(normal(&p), Vec3::X));
    let (lo, hi) = bounds_of(&p);
    assert!(close(lo, Vec3::new(8.5, 0.25, 0.25)) && close(hi, Vec3::new(8.5, 0.75, 0.75)));
}

#[test]
fn player_heads_use_their_skin_or_a_default() {
    use base64::Engine;
    let pack = head_pack("players");
    let textures = |hash: &str| {
        base64::engine::general_purpose::STANDARD.encode(format!(
            r#"{{"textures":{{"SKIN":{{"url":"http://textures.minecraft.net/texture/{hash}"}}}}}}"#
        ))
    };
    // The app has one skin: the custom head's (a textures property and nothing else).
    let mut skin = aktis_assets::RgbaImage::new(64, 64);
    for y in 8..16 {
        for x in 8..16 {
            skin.set(x, y, [1, 2, 3, 255]);
        }
    }
    let mut skins = aktis_assets::Skins::new();
    skins.insert_image("c0ffee", skin);
    let profile = |f: &dyn Fn(&mut aktis_world::Profile)| {
        let mut p = aktis_world::Profile::default();
        f(&mut p);
        Some(p)
    };
    let heads = [
        // A custom head whose skin the app has.
        profile(&|p| p.textures = Some(textures("c0ffee"))),
        // A skin the app doesn't have: the default skin for the UUID (0 → slim Alex).
        profile(&|p| {
            p.textures = Some(textures("beef"));
            p.id = Some(0);
        }),
        // No profile: wide Steve.
        None,
        // A texture from the packs wins.
        profile(&|p| {
            p.texture = Some("minecraft:entity/head/knight".into());
            p.textures = Some(textures("c0ffee"));
        }),
    ];
    let blocks: Vec<_> = (0..4)
        .map(|i| {
            (
                IVec3::new(i * 4, 0, 0),
                b("player_head").with("rotation", "8"),
            )
        })
        .collect();
    let entities = heads
        .into_iter()
        .enumerate()
        .map(|(i, p)| skull_entity(IVec3::new(i as i32 * 4, 0, 0), p))
        .collect();
    let (mesh, stats, assets) = mesh_block_entities_with(&pack, &blocks, entities, &skins);
    // Head and hat: 12 faces each.
    assert_eq!((stats.drawn, stats.quads), (4, 48));
    let opaque_face = |c: [u8; 4]| c[3] == 255 && c != [90, 90, 90, 255] && c != [255; 4];
    let faces: Vec<_> = (0..4)
        .map(|i| head_face(&mesh, &assets, i as f32 * 4.0, opaque_face).unwrap())
        .collect();
    assert_eq!(faces[0].1, [1, 2, 3, 255]);
    assert_eq!(faces[1].1, [40, 50, 60, 255]);
    assert_eq!(faces[2].1, [10, 20, 30, 255]);
    assert_eq!(faces[3].1, [70, 80, 90, 255]);
    // Rotation 8 looks south.
    assert!(close(normal(&faces[0].0), Vec3::Z));
    // The knight hat's white front floats a quarter pixel in front of the face.
    let (hat, _) = head_face(&mesh, &assets, 12.0, |c| c == [255; 4]).unwrap();
    assert!((hat[0].z - (0.75 + 0.25 / 16.0)).abs() < 1e-3, "{hat:?}");
}

#[test]
fn piglin_and_dragon_heads_have_their_shapes() {
    let pack = head_pack("mobs");
    let (mesh, stats, assets) = mesh_block_entities_in(
        &pack,
        &[
            (IVec3::ZERO, b("piglin_head").with("rotation", "8")),
            (IVec3::new(4, 0, 0), b("dragon_head").with("rotation", "8")),
        ],
        vec![
            skull_entity(IVec3::ZERO, None),
            skull_entity(IVec3::new(4, 0, 0), None),
        ],
    );
    // Piglin: head, snout, two tusks, two ears (6 faces each). Dragon: head, both jaws
    // (6 each), nostrils and scales without bottoms (5 each).
    assert_eq!(stats.drawn, 2);
    assert_eq!(stats.quads, 36 + 38);
    let origin = mesh.origin.as_vec3();
    let points = |x0: f32, x1: f32| -> Vec<Vec3> {
        world_quads(&mesh)
            .into_iter()
            .flat_map(|(p, _)| p.map(|q| q + origin))
            .filter(|q| (x0..x1).contains(&q.x))
            .collect()
    };
    // The piglin's head is 10 px wide; its ears stick out further, below their pivots.
    let (lo, hi) = bounds_of(&points(-1.0, 2.0));
    assert!(
        lo.x < 0.5 - 5.5 / 16.0 && hi.x > 0.5 + 5.5 / 16.0,
        "{lo} {hi}"
    );
    assert!(close(Vec3::new(0.0, hi.y, 0.0), Vec3::new(0.0, 0.5, 0.0)));
    assert!(hi.z > 0.5 + 4.9 / 16.0);
    // The dragon's snout reaches south past its block; its open jaw dips below the floor.
    let (lo, hi) = bounds_of(&points(3.0, 6.0));
    assert!(hi.z > 1.5, "{hi}");
    assert!(lo.y < -0.05 && lo.y > -0.25, "{lo}");
    let piglin_face = head_face(&mesh, &assets, 0.0, |c| c == [0, 200, 0, 255]).unwrap();
    assert!(close(normal(&piglin_face.0), Vec3::Z));
    let dragon_face = head_face(&mesh, &assets, 4.0, |c| c == [0, 0, 200, 255]);
    assert!(
        dragon_face.is_none(),
        "the dragon's texture has its face elsewhere"
    );
}

#[test]
fn chests_and_shulker_boxes_mesh_with_the_blocks() {
    // Their blockstates point at models without elements, as in the jar.
    let pack = block_entity_pack("chests");
    for (tex, color) in [
        ("entity/chest/normal", [150, 100, 40, 255]),
        ("entity/chest/normal_left", [150, 100, 40, 255]),
        ("entity/chest/normal_right", [150, 100, 40, 255]),
        ("entity/shulker/shulker_red", [160, 30, 30, 255]),
    ] {
        let p = pack.0.join(format!("assets/minecraft/textures/{tex}.png"));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        image::RgbaImage::from_pixel(64, 64, image::Rgba(color))
            .save(p)
            .unwrap();
    }
    for block in ["chest", "red_shulker_box"] {
        pack.write(
            &format!("assets/minecraft/blockstates/{block}.json"),
            r#"{"variants": {"": {"model": "block/empty"}}}"#,
        );
    }
    let mut grid = BlockGrid::new(Selection::new(IVec3::splat(-16), IVec3::splat(31)));
    for (pos, state) in [
        // A bare chest (the save's default state: facing north, single).
        (IVec3::ZERO, b("chest")),
        (
            IVec3::new(4, 0, 0),
            b("chest").with("facing", "south").with("type", "right"),
        ),
        (
            IVec3::new(5, 0, 0),
            b("chest").with("facing", "south").with("type", "left"),
        ),
        (
            IVec3::new(8, 0, 0),
            b("red_shulker_box").with("facing", "up"),
        ),
    ] {
        let id = grid.states_mut().intern(state).unwrap();
        grid.set(pos, id);
    }
    let assets = MeshAssets::build(&pack.stack(), grid.states());
    let mesh = mesh_world(&grid, &assets);
    // Bottom, lid and lock per chest; base and lid for the shulker box.
    assert_eq!(mesh.stats.quads, 18 * 3 + 12);
    let origin = mesh.origin.as_vec3();
    let points: Vec<Vec3> = world_quads(&mesh)
        .into_iter()
        .flat_map(|(p, _)| p.map(|q| q + origin))
        .collect();
    // The double chest spans both blocks without a gap at its seam.
    let (lo, hi) = bounds_of(points.iter().filter(|p| (4.0..6.0).contains(&p.x)));
    assert!(
        close(lo, Vec3::new(4.0 + 1.0 / 16.0, 0.0, 1.0 / 16.0)),
        "{lo}"
    );
    assert!(
        close(hi, Vec3::new(6.0 - 1.0 / 16.0, 14.0 / 16.0, 1.0)),
        "{hi}"
    );
    // The shulker box fills its block.
    let (lo, hi) = bounds_of(points.iter().filter(|p| p.x >= 8.0));
    assert!(close(lo, Vec3::new(8.0, 0.0, 0.0)) && close(hi, Vec3::new(9.0, 1.0, 1.0)));
}

#[test]
fn decorated_pots_show_their_sherds() {
    let pack = block_entity_pack("pots");
    let red = [200, 0, 0, 255];
    let brick = [150, 80, 60, 255];
    for (tex, size, color) in [
        (
            "entity/decorated_pot/decorated_pot_base",
            32,
            [120, 60, 40, 255],
        ),
        ("entity/decorated_pot/decorated_pot_side", 16, brick),
        ("entity/decorated_pot/heart_pottery_pattern", 16, red),
    ] {
        let p = pack.0.join(format!("assets/minecraft/textures/{tex}.png"));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        image::RgbaImage::from_pixel(size, size, image::Rgba(color))
            .save(p)
            .unwrap();
    }
    pack.write(
        "assets/minecraft/blockstates/decorated_pot.json",
        r#"{"variants": {"": {"model": "block/empty"}}}"#,
    );
    let pot = |pos: IVec3, sherds: [&str; 4]| aktis_world::BlockEntity {
        pos,
        id: "minecraft:decorated_pot".into(),
        kind: aktis_world::BlockEntityKind::DecoratedPot(aktis_world::DecoratedPot {
            sherds: sherds.map(str::to_owned),
        }),
    };
    let plain = "minecraft:brick";
    let (mesh, stats, assets) = mesh_block_entities_in(
        &pack,
        &[
            (IVec3::ZERO, b("decorated_pot").with("facing", "north")),
            (
                IVec3::new(4, 0, 0),
                b("decorated_pot").with("facing", "east"),
            ),
            // A pot's block entity on another block draws nothing.
            (IVec3::new(8, 0, 0), b("stone")),
        ],
        vec![
            // The front made of a heart sherd; an unknown sherd's side is plain.
            pot(
                IVec3::ZERO,
                [
                    plain,
                    "minecraft:odd_pottery_sherd",
                    plain,
                    "minecraft:heart_pottery_sherd",
                ],
            ),
            pot(
                IVec3::new(4, 0, 0),
                [plain, plain, plain, "minecraft:heart_pottery_sherd"],
            ),
            pot(IVec3::new(8, 0, 0), [plain; 4]),
        ],
    );
    assert_eq!((stats.drawn, stats.skipped, stats.quads), (2, 1, 40));
    let origin = mesh.origin.as_vec3();
    // The red side of each pot: the front, back towards whoever placed it.
    let red_sides: Vec<(f32, Vec3)> = world_quads(&mesh)
        .into_iter()
        .filter_map(|(p, v)| {
            let mid = v[0].uv().lerp(v[2].uv(), 0.5);
            (texel_at(assets.textures(), v[0].layer, mid) == red)
                .then(|| ((p[0] + origin).x, normal(&p)))
        })
        .collect();
    assert_eq!(red_sides.len(), 2, "{red_sides:?}");
    for (x, n) in red_sides {
        let out = if x < 2.0 { Vec3::Z } else { Vec3::NEG_X };
        assert!(n.distance(out) < 1e-4, "pot at x {x}: {n}");
    }
}

/// Saves a one-colour PNG into `pack`'s textures.
fn solid_png(pack: &Pack, tex: &str, size: u32, color: [u8; 4]) {
    let p = pack.0.join(format!("assets/minecraft/textures/{tex}.png"));
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    image::RgbaImage::from_pixel(size, size, image::Rgba(color))
        .save(p)
        .unwrap();
}

#[test]
fn beacon_beams_reach_the_build_limit_and_glow() {
    let pack = block_entity_pack("beacons");
    solid_png(&pack, "entity/beacon/beacon_beam", 16, [255; 4]);
    let mut blocks = Vec::new();
    // A beacon on a pyramid layer, with red then blue glass above it.
    for dz in -1..=1 {
        for dx in -1..=1 {
            blocks.push((IVec3::new(dx, -1, dz), b("iron_block")));
        }
    }
    blocks.push((IVec3::ZERO, b("beacon")));
    blocks.push((IVec3::new(0, 3, 0), b("red_stained_glass")));
    blocks.push((IVec3::new(0, 4, 0), b("red_stained_glass_pane")));
    blocks.push((IVec3::new(0, 5, 0), b("blue_stained_glass")));
    blocks.push((IVec3::new(0, 8, 0), b("bedrock")));
    // No pyramid: no beam.
    blocks.push((IVec3::new(8, 0, 0), b("beacon")));
    // A pyramid but an opaque block above: no beam at all, as in the game.
    for dz in -1..=1 {
        for dx in -1..=1 {
            blocks.push((IVec3::new(16 + dx, -1, dz), b("gold_block")));
        }
    }
    blocks.push((IVec3::new(16, 0, 0), b("beacon")));
    blocks.push((IVec3::new(16, 6, 0), b("stone")));
    // At the selection's floor: the pyramid is outside it, so it is taken as there.
    blocks.push((IVec3::new(8, -16, 8), b("beacon")));
    let (mesh, stats, _) = mesh_block_entities_in(&pack, &blocks, vec![]);
    assert_eq!((stats.drawn, stats.skipped), (2, 2));
    // The translucent quads here are all beam quads (M19 task 5).
    assert!(
        mesh.sections
            .iter()
            .flat_map(|s| s.translucent.origins.iter())
            .all(|o| o.kind == QuadKind::Beam)
    );

    let origin = mesh.origin.as_vec3();
    let beam: Vec<([Vec3; 4], [Vertex; 4])> = world_quads(&mesh)
        .into_iter()
        .map(|(p, v)| (p.map(|c| c + origin), v))
        .filter(|(p, _)| (p[0].x - 0.5).abs() < 0.5 && (p[0].z - 0.5).abs() < 0.5)
        .filter(|(_, v)| v[0].emission() == 15)
        .collect();
    // Rings: 3 + 2 + 315 blocks of glow, and of 0.4-block inner rings 8 + 5 + 788.
    assert_eq!(beam.len(), (320 + 8 + 5 + 788) * 4);
    let top = beam
        .iter()
        .flat_map(|(p, _)| p)
        .map(|c| c.y)
        .fold(0.0, f32::max);
    assert!((top - 320.0).abs() < 1e-3, "reaches the build limit: {top}");
    let tint_at = |y: f32| {
        beam.iter()
            .find(|(p, _)| p[1].y <= y && p[0].y > y)
            .map(|(_, v)| v[0].tint())
            .unwrap()
    };
    let (red, blue) = (
        aktis_assets::DyeColor::Red.texture_rgb(),
        aktis_assets::DyeColor::Blue.texture_rgb(),
    );
    assert_eq!(tint_at(1.5), [255; 3], "white under the glass");
    assert_eq!(tint_at(3.5), red, "the first glass sets the colour");
    assert_eq!(tint_at(4.5), red, "a pane of the same colour keeps it");
    let mixed: [u8; 3] = std::array::from_fn(|i| ((red[i] as u16 + blue[i] as u16) / 2) as u8);
    assert_eq!(tint_at(5.5), mixed, "a new colour mixes with the last");
    assert_eq!(tint_at(300.5), mixed, "bedrock lets it through");
    // Unshaded and translucent: every translucent quad is a beam's (the other beam runs
    // 336 blocks from the selection's floor: 336 glow and 840 inner rings).
    assert!(beam.iter().all(|(_, v)| !v[0].shaded()));
    let translucent: usize = mesh
        .sections
        .iter()
        .map(|s| s.translucent.quad_count())
        .sum();
    assert_eq!(translucent, beam.len() + (336 + 840) * 4);
}

#[test]
fn end_portals_and_gateways_show_the_starfield() {
    let pack = block_entity_pack("portals");
    solid_png(&pack, "environment/end_sky", 16, [0, 0, 0, 255]);
    solid_png(&pack, "entity/end_portal/end_portal", 16, [64, 64, 64, 255]);
    // Like the game's: models with no elements.
    pack.write("assets/minecraft/models/block/no_elements.json", "{}");
    for name in ["end_portal", "end_gateway"] {
        pack.write(
            &format!("assets/minecraft/blockstates/{name}.json"),
            r#"{"variants": {"": {"model": "block/no_elements"}}}"#,
        );
    }
    let blocks = [
        (IVec3::ZERO, b("end_portal")),
        (IVec3::new(4, 0, 0), b("end_gateway")),
        // Hides the gateway's top.
        (IVec3::new(4, 1, 0), b("stone")),
    ];
    let (mesh, stats, assets) = mesh_block_entities_in(&pack, &blocks, vec![]);
    assert_eq!((stats.drawn, stats.skipped, stats.quads), (2, 0, 2 + 5));
    let origin = mesh.origin.as_vec3();
    let quads: Vec<_> = world_quads(&mesh)
        .into_iter()
        .filter(|(_, v)| v[0].emission() == 15)
        .collect();
    assert_eq!(quads.len(), 7);
    let portal: Vec<f32> = quads
        .iter()
        .filter(|(p, _)| (p[0] + origin).x < 2.0)
        .map(|(p, _)| (p[0] + origin).y)
        .collect();
    assert_eq!(portal, [0.75, 0.375]);
    // Grey stars: every layer adds a quarter of its tint, so the picture is teal blue.
    let (_, v) = &quads[0];
    let mid = v[0].uv().lerp(v[2].uv(), 0.5);
    let texel = texel_at(assets.textures(), v[0].layer, mid);
    assert!(texel[2] > texel[0] && texel[3] == 255, "{texel:?}");
}

#[test]
fn torches_and_candles_have_glowing_flames() {
    let pack = Pack::new("flames");
    solid_png(&pack, "particle/flame", 8, [255, 200, 80, 255]);
    pack.write(
        "assets/minecraft/blockstates/candle.json",
        r#"{"variants": {"": {"model": "block/torch"}}}"#,
    );
    let (mesh, assets, _) = mesh(
        &pack,
        &[
            (IVec3::ZERO, b("torch")),
            (
                IVec3::new(2, 0, 0),
                b("candle").with("lit", "true").with("candles", "3"),
            ),
            (IVec3::new(4, 0, 0), b("candle").with("lit", "false")),
        ],
    );
    let flame_layer = assets
        .textures()
        .layer(&aktis_assets::ResourceLocation::parse("minecraft:particle/flame").unwrap());
    let flames: Vec<_> = world_quads(&mesh)
        .into_iter()
        .filter(|(_, v)| u32::from(v[0].layer) == flame_layer)
        .collect();
    assert_eq!(
        flames.len(),
        4 + 3 * 4,
        "a torch flame and three candle flames"
    );
    let origin = mesh.origin.as_vec3();
    let torch: Vec<_> = flames
        .iter()
        .filter(|(p, _)| (p[0] + origin).x < 1.0)
        .collect();
    assert_eq!(torch.len(), 4);
    assert!(
        torch
            .iter()
            .all(|(_, v)| v[0].emission() == 14 && !v[0].shaded())
    );
    let c = torch[0].0.iter().sum::<Vec3>() / 4.0 + origin;
    assert!(close(c, Vec3::new(0.5, 0.7, 0.5)), "{c}");
    // Three lit candles glow at 9.
    assert!(
        flames
            .iter()
            .filter(|(p, _)| (p[0] + origin).x > 1.5)
            .all(|(_, v)| v[0].emission() == 9)
    );
}

// ---------- maps, item components and text displays (M16 task 8) ----------

#[test]
fn framed_maps_show_their_picture() {
    use aktis_world::{MAP_SIZE, MapPicture};
    let pack = entity_pack("map");
    let block = IVec3::new(0, 0, 0);
    // Red (28) at the top-left, white (8) at the top-right, nothing elsewhere.
    let mut colors = vec![0u8; MAP_SIZE * MAP_SIZE];
    colors[0] = 28 * 4 + 2;
    colors[MAP_SIZE - 1] = 8 * 4 + 2;
    let picture = std::sync::Arc::new(MapPicture { id: 5, colors });
    let framed = |pos: IVec3, picture: Option<std::sync::Arc<MapPicture>>, rotation: u8| {
        let mut f = frame(pos, Direction::North, Some("filled_map"));
        let item = f.item.as_mut().unwrap();
        item.components.map_id = Some(5);
        item.map = picture;
        f.item_rotation = rotation;
        entity(pos.as_dvec3() + 0.5, EntityKind::ItemFrame(f))
    };
    let (m, stats, assets) = mesh_entities_in(&pack, &[], &[framed(block, Some(picture), 0)]);
    // The frame panel (map variant) and the picture; no item sprite.
    assert_eq!((stats.drawn, stats.quads), (1, 2));
    let origin = m.origin.as_vec3();
    let quads = world_quads(&m);
    let stone = assets
        .textures()
        .layer(&"minecraft:block/stone".parse_loc());
    let (p, v) = quads
        .iter()
        .find(|(_, v)| u32::from(v[0].layer) != stone)
        .expect("map picture");
    // Facing north, just in front of where framed items sit, covering the block face.
    assert!(close(normal(p), -Vec3::Z));
    let (lo, hi) = bounds_of(p);
    let z = 0.5 + 7.0 / 16.0 - 1.0 / 128.0;
    assert!(close(lo + origin, Vec3::new(0.0, 0.0, z)), "{lo}");
    assert!(close(hi + origin, Vec3::new(1.0, 1.0, z)), "{hi}");
    // Seen from the north the picture's top-left is at the east (+x) top corner.
    assert!(close(p[0] + origin, Vec3::new(1.0, 1.0, z)));
    assert!(v[0].shaded() && v[0].emission() == 0);
    let (tl, br) = (v[0].uv(), v[2].uv());
    let at = |x: f32, y: f32| {
        texel_at(
            assets.textures(),
            v[0].layer,
            tl + (br - tl) * glam::Vec2::new(x, y) / MAP_SIZE as f32,
        )
    };
    assert_eq!(at(0.5, 0.5), [0x99, 0x33, 0x33, 255], "the fixture's red");
    assert_eq!(at(127.5, 0.5), [255; 4]);
    assert_eq!(at(64.5, 64.5)[3], 0, "uncoloured pixels are see-through");
    let cutout: usize = m.sections.iter().map(|s| s.cutout.vertices.len()).sum();
    assert!(cutout >= 4, "the picture is drawn cut out");

    // Item rotation turns the picture in quarter turns about the face's centre.
    let picture = std::sync::Arc::new(MapPicture {
        id: 5,
        colors: vec![8 * 4 + 2; MAP_SIZE * MAP_SIZE],
    });
    let (m, _, _) = mesh_entities_in(&pack, &[], &[framed(block, Some(picture.clone()), 5)]);
    let quads = world_quads(&m);
    let (p, _) = quads
        .iter()
        .find(|(p, _)| (p[0].z + m.origin.z as f32 - z).abs() < 1e-3)
        .unwrap();
    // Rotation 5 % 4 = 1: the top-left corner moves a quarter of the way round.
    let first = p[0] + m.origin.as_vec3();
    assert!(
        close(first, Vec3::new(0.0, 1.0, z)) || close(first, Vec3::new(1.0, 0.0, z)),
        "{first}"
    );
    // Without a picture the map item is drawn as before.
    let (_, stats, _) = mesh_entities_in(&pack, &[], &[framed(block, None, 0)]);
    assert_eq!(stats.quads, 1 + 6);
}

#[test]
fn item_components_pick_models_and_tints() {
    let pack = entity_pack("components");
    pack.write(
        "assets/minecraft/items/badge.json",
        r#"{"model": {"type": "minecraft:condition", "property": "minecraft:custom_model_data",
            "index": 0,
            "on_true": {"type": "minecraft:model", "model": "minecraft:item/gem",
                "tints": [{"type": "minecraft:dye", "default": -1}]},
            "on_false": {"type": "minecraft:model", "model": "minecraft:item/gem",
                "tints": [{"type": "minecraft:custom_model_data", "default": -1}]}}}"#,
    );
    let framed = |x: i32, id: &str, edit: &dyn Fn(&mut aktis_assets::ItemComponents)| {
        let pos = IVec3::new(x * 2, 0, 0);
        let mut f = frame(pos, Direction::North, Some(id));
        edit(&mut f.item.as_mut().unwrap().components);
        entity(pos.as_dvec3() + 0.5, EntityKind::ItemFrame(f))
    };
    let entities = [
        framed(0, "badge", &|c| {
            c.custom_model_data.flags = vec![true];
            c.dyed_color = Some([1, 2, 3]);
        }),
        framed(1, "badge", &|c| {
            c.custom_model_data.colors = vec![[9, 8, 7]]
        }),
        // `item_model` swaps the definition.
        framed(2, "gem", &|c| {
            c.item_model = Some("minecraft:badge".into());
            c.custom_model_data.flags = vec![true];
            c.dyed_color = Some([4, 5, 6]);
        }),
        framed(3, "gem", &|_| {}),
    ];
    let (m, stats, _) = mesh_entities_in(&pack, &[], &entities);
    assert_eq!((stats.drawn, stats.quads), (4, 4 * (1 + 6)));
    let quads = world_quads(&m);
    for tint in [[1, 2, 3], [9, 8, 7], [4, 5, 6], [0, 255, 0]] {
        let n = quads.iter().filter(|(_, v)| v[0].tint() == tint).count();
        assert_eq!(n, 6, "{tint:?}");
    }
}

fn text_entity(pos: DVec3, text: &str, brightness: Option<u8>) -> Entity {
    use aktis_world::{TextAlign, TextDisplay, TextSpan};
    entity(
        pos,
        EntityKind::TextDisplay(TextDisplay {
            text: vec![TextSpan {
                text: text.into(),
                style: Default::default(),
            }],
            line_width: 400,
            background: 0x4000_0000,
            default_background: false,
            text_opacity: 255,
            shadow: false,
            see_through: false,
            alignment: TextAlign::Center,
            brightness,
            display: display(Mat4::IDENTITY),
        }),
    )
}

#[test]
fn text_displays_show_both_sides_glow_and_tile() {
    let pack = block_entity_pack("text-display");
    let short = text_entity(DVec3::new(0.5, 1.0, 0.5), "A", Some(12));
    // 40 × 6 font px: 242 texels wide, two tiles.
    let long = text_entity(DVec3::new(8.5, 1.0, 0.5), &"A".repeat(40), None);
    let (m, stats, assets) = mesh_entities_in(&pack, &[], &[short, long]);
    assert_eq!((stats.drawn, stats.quads), (2, 2 + 2 * 2));
    let origin = m.origin.as_vec3();
    let quads = world_quads(&m);
    let near: Vec<_> = quads
        .iter()
        .filter(|(p, _)| p[0].x + origin.x < 4.0)
        .collect();
    assert_eq!(near.len(), 2);
    let (p, v) = near
        .iter()
        .find(|(p, _)| close(normal(p), Vec3::Z))
        .expect("front");
    assert!(near.iter().any(|(p, _)| close(normal(p), -Vec3::Z)), "back");
    // "A" is 6 font px wide: x over [-1, 7), y over [-1, 11) with the text's bottom at the
    // entity, 0.025 block per font px and a 1 px shift right.
    let (lo, hi) = bounds_of(p);
    let base = Vec3::new(0.5, 1.0, 0.5);
    assert!(
        close(lo + origin, base + Vec3::new(-0.075, -0.025, 0.0)),
        "{lo}"
    );
    assert!(
        close(hi + origin, base + Vec3::new(0.125, 0.275, 0.0)),
        "{hi}"
    );
    assert_eq!(v[0].emission(), 12);
    assert!(!v[0].shaded());
    let (tl, br) = (v[0].uv(), v[2].uv());
    let at = |fx: f32, fy: f32| {
        texel_at(
            assets.textures(),
            v[0].layer,
            tl + (br - tl) * glam::Vec2::new((fx + 1.0) / 8.0, (fy + 1.0) / 12.0),
        )
    };
    assert_eq!(at(-0.5, -0.5), [0, 0, 0, 0x40], "background");
    assert_eq!(at(0.5, 0.5), [255; 4], "white text");
    let translucent: usize = m
        .sections
        .iter()
        .map(|s| s.translucent.vertices.len())
        .sum();
    assert_eq!(translucent, 6 * 4);
    // The long text's tiles meet edge to edge.
    let far: Vec<_> = quads
        .iter()
        .filter(|(p, _)| p[0].x + origin.x > 4.0 && close(normal(p), Vec3::Z))
        .collect();
    assert_eq!(far.len(), 2);
    let (a, b) = (bounds_of(&far[0].0), bounds_of(&far[1].0));
    let width = (a.1.x - a.0.x) + (b.1.x - b.0.x);
    assert!((width - 242.0 * 0.025).abs() < 1e-3, "{width}");
    assert_eq!(far[0].1[0].emission(), 0);
}

// ---------------------------------------------------------------------------------------
// Mobs, armor stands and players (M17).

/// A texture whose texel (x, y) is coloured (4x, 4y, 0): sampling a face tells which texel
/// it shows. `w` × `h` texels (a skin is 64 × 64).
fn coordinate_png(pack: &Pack, name: &str, w: u32, h: u32) -> image::RgbaImage {
    let img = image::RgbaImage::from_fn(w, h, |x, y| {
        image::Rgba([(x * 4) as u8, (y * 4) as u8, 0, 255])
    });
    let p = pack.0.join(format!("assets/minecraft/textures/{name}.png"));
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    img.save(p).unwrap();
    img
}

/// The texel (x, y) a quad shows at its centre, read back from the texture array (for
/// [`coordinate_png`] textures).
fn sampled_texel(assets: &MeshAssets, v: &[Vertex; 4]) -> (u32, u32) {
    let t = assets.textures();
    let uv = (v[0].uv() + v[2].uv()) / 2.0;
    let size = t.size() as usize;
    // A quarter texel in: face centres often fall on texel edges.
    let at = |c: f32| (c * size as f32 + 0.25) as usize;
    let (x, y) = (at(uv.x), at(uv.y));
    let i = ((usize::from(v[0].layer) * size + y) * size + x) * 4;
    let px = &t.mip_data(0)[i..i + 4];
    (u32::from(px[0]) / 4, u32::from(px[1]) / 4)
}

fn living_pack(tag: &str) -> Pack {
    let pack = entity_pack(tag);
    coordinate_png(&pack, "entity/armorstand/armorstand", 64, 64);
    coordinate_png(&pack, "entity/player/wide/steve", 64, 64);
    coordinate_png(&pack, "entity/cow/cow_cold", 64, 64);
    coordinate_png(&pack, "entity/sheep/sheep", 64, 32);
    coordinate_png(&pack, "entity/sheep/sheep_wool", 64, 32);
    coordinate_png(&pack, "entity/squid/glow_squid", 64, 32);
    coordinate_png(&pack, "entity/equipment/humanoid/iron", 64, 32);
    pack.write(
        "assets/minecraft/equipment/iron.json",
        r#"{"layers": {"humanoid": [{"texture": "minecraft:iron"}]}}"#,
    );
    pack
}

fn living(pos: DVec3, rotation: [f32; 2], kind: EntityKind) -> Entity {
    Entity {
        id: "test".into(),
        pos,
        rotation,
        kind,
    }
}

fn mob(kind: aktis_world::MobKind, variant: Option<&str>) -> EntityKind {
    EntityKind::Mob(aktis_world::Mob {
        kind,
        baby: false,
        variant: variant.map(str::to_owned),
        color: 0,
        sheared: false,
        head: glam::Vec3::ZERO,
    })
}

#[test]
fn armor_stands_follow_their_pose_with_armour_and_items() {
    use aktis_world::{ArmorStand, Equipment, Pose};
    let pack = living_pack("stand");
    let stand = |pose: Pose, equipment: Equipment| {
        living(
            DVec3::new(0.5, 0.0, 0.5),
            [0.0, 0.0],
            EntityKind::ArmorStand(ArmorStand {
                pose,
                small: false,
                show_arms: true,
                base_plate: true,
                invisible: false,
                marker: false,
                equipment,
            }),
        )
    };
    let (mesh, stats, assets) =
        mesh_entities_in(&pack, &[], &[stand(Pose::STANDING, Equipment::default())]);
    assert_eq!((stats.drawn, stats.skipped), (1, 0));
    let quads = world_quads(&mesh);
    // 9 parts of 6 faces (neck, 4 body boxes, 2 legs, 2 arms, base plate) = 10 boxes.
    assert_eq!(quads.len(), 60);
    let (lo, hi) = bounds_of(quads.iter().flat_map(|(p, _)| p.iter()));
    let origin = mesh.origin.as_vec3();
    // Base plate 12 px square on the ground, the right arm 7 px out to the west; the neck
    // (7 px, hung 1 px down) tops out at 30 px (all lifted 0.001 by the game's 1.501).
    assert!(
        close(
            lo + origin,
            Vec3::new(0.5 - 7.0 / 16.0, 0.001, 0.5 - 6.0 / 16.0)
        ),
        "{lo}"
    );
    assert!((hi.y + origin.y - 30.0 / 16.0 - 0.001).abs() < 2e-3, "{hi}");
    // The base plate's top shows texels (12..24, 32..44).
    let top = quads
        .iter()
        .find(|(p, v)| {
            v[0].direction() == Direction::Up
                && p.iter().all(|c| (c.y + origin.y - 1.0 / 16.0).abs() < 2e-3)
        })
        .unwrap();
    assert_eq!(sampled_texel(&assets, &top.1), (18, 38));

    // The right arm raised forward (−90° about X) reaches out to the south (+Z) on the west
    // side; a helmet and a held gem add quads.
    let pose = Pose {
        right_arm: Vec3::new(-90.0, 0.0, 0.0),
        ..Pose::STANDING
    };
    let gem = Equipment {
        mainhand: Some(ItemStack::new("minecraft:gem")),
        ..Equipment::default()
    };
    let helmet = Equipment {
        head: Some(ItemStack::new("minecraft:iron_helmet")),
        ..gem.clone()
    };
    let (mesh, stats, _) = mesh_entities_in(&pack, &[], &[stand(pose, gem)]);
    assert_eq!(stats.drawn, 1);
    let quads = world_quads(&mesh);
    let origin = mesh.origin.as_vec3();
    let (_, hi) = bounds_of(quads.iter().flat_map(|(p, _)| p.iter()));
    // The arm is 12 px from the shoulder; the item sticks out further.
    assert!(hi.z + origin.z > 0.5 + 10.0 / 16.0, "{hi}");
    assert!(quads.len() > 60, "the gem adds its faces");
    // The helmet: head and hat boxes (12 faces), 1 and 1.5 px bigger than an 8 px head.
    let (mesh, _, _) = mesh_entities_in(&pack, &[], &[stand(pose, helmet)]);
    let with = world_quads(&mesh);
    assert_eq!(with.len(), quads.len() + 12);
    let extra: Vec<_> = with
        .iter()
        .filter(|q| !quads.iter().any(|o| o.0 == q.0))
        .collect();
    let (a, b) = bounds_of(extra.iter().flat_map(|(p, _)| p.iter()));
    assert!(((b.x - a.x) - 11.0 / 16.0).abs() < 2e-3, "{}", b.x - a.x);
}

#[test]
fn players_show_their_skin_layout() {
    use aktis_assets::{SkinOwner, SkinTexture, Skins};
    use aktis_world::PlayerData;
    let pack = living_pack("player");
    let player = |id: Option<u128>| {
        living(
            DVec3::new(0.5, 0.0, 0.5),
            [0.0, 0.0],
            EntityKind::Player(PlayerData {
                id,
                ..Default::default()
            }),
        )
    };
    // No skins: the default skin for no UUID (wide Steve).
    let (mesh, stats, assets) = mesh_entities_in(&pack, &[], &[player(None)]);
    assert_eq!(stats.drawn, 1);
    let quads = world_quads(&mesh);
    assert_eq!(quads.len(), 12 * 6, "6 parts, each with its outer layer");
    let origin = mesh.origin.as_vec3();
    // The head's front faces south (+Z) and shows the face (8..16, 8..16); the outer layer
    // (hat) the hat's face (40..48, 8..16).
    let fronts: Vec<(u32, u32)> = quads
        .iter()
        .filter(|(p, v)| {
            v[0].direction() == Direction::South && p.iter().all(|c| c.y + origin.y > 1.3)
        })
        .map(|(_, v)| sampled_texel(&assets, v))
        .collect();
    assert!(
        fronts.contains(&(12, 12)) && fronts.contains(&(44, 12)),
        "{fronts:?}"
    );
    // The right arm (front texels 44..48, 20..32) is on the west side (−X) when facing south.
    let right_arm = quads
        .iter()
        .find(|(_, v)| {
            v[0].direction() == Direction::South && sampled_texel(&assets, v) == (46, 26)
        })
        .unwrap();
    assert!(bounds_of(right_arm.0.iter()).1.x + origin.x < 0.5);
    // 15/16 size: the head's top at 32 px × 0.9375 (plus the hat's half pixel).
    let (_, hi) = bounds_of(quads.iter().flat_map(|(p, _)| p.iter()));
    assert!(
        (hi.y + origin.y - (32.5 * 0.9375 / 16.0 + 0.001)).abs() < 3e-3,
        "{hi}"
    );

    // A looked-up slim skin: 3 px arms, the front at texels 44..47.
    let mut skins = Skins::new();
    let mut slim = aktis_assets::RgbaImage::new(64, 64);
    for y in 0..64 {
        for x in 0..64 {
            slim.set(x, y, [(x * 4) as u8, (y * 4) as u8, 0, 255]);
        }
    }
    skins.insert_image("abc", slim);
    skins.insert_owner(
        SkinOwner::Id(7),
        SkinTexture {
            url: "https://textures.minecraft.net/texture/abc".into(),
            hash: "abc".into(),
            slim: true,
        },
    );
    let grid = BlockGrid::new(Selection::new(IVec3::splat(-16), IVec3::splat(31)));
    let stack = pack.stack();
    let entities = [player(Some(7))];
    let assets = MeshAssets::build_for_grid(&stack, &grid, &entities, &skins, 128);
    let mut mesh = mesh_world(&grid, &assets);
    mesh_entities(&entities, &assets, &mut mesh);
    let quads = world_quads(&mesh);
    let arm = quads
        .iter()
        .find(|(_, v)| {
            v[0].direction() == Direction::South
                && sampled_texel(&assets, v).1 == 26
                && (44..48).contains(&sampled_texel(&assets, v).0)
        })
        .unwrap();
    let (a, b) = bounds_of(arm.0.iter());
    assert!(
        ((b.x - a.x) - 3.0 * 0.9375 / 16.0).abs() < 2e-3,
        "slim arm {}",
        b.x - a.x
    );
    assert_eq!(sampled_texel(&assets, &arm.1), (45, 26));
}

#[test]
fn mobs_use_their_variant_textures_and_models() {
    use aktis_world::MobKind;
    let pack = living_pack("mobs");
    let at = DVec3::new(0.5, 0.0, 0.5);
    let (mesh, stats, assets) = mesh_entities_in(
        &pack,
        &[],
        &[living(
            at,
            [0.0, 0.0],
            mob(MobKind::Cow, Some("minecraft:cold")),
        )],
    );
    assert_eq!(stats.drawn, 1);
    let quads = world_quads(&mesh);
    // Head, muzzle, 2 horns, body, udder, wool, 4 legs: 11 boxes.
    assert_eq!(quads.len(), 66);
    // The muzzle's front (texels 10..16, 34..37) faces south, in front of the head.
    let muzzle = quads
        .iter()
        .find(|(_, v)| {
            v[0].direction() == Direction::South && sampled_texel(&assets, v) == (13, 35)
        })
        .unwrap();
    let origin = mesh.origin.as_vec3();
    assert!((bounds_of(muzzle.0.iter()).0.z + origin.z - (0.5 + 15.0 / 16.0)).abs() < 2e-3);
    // A missing texture (a warm cow here) draws nothing.
    let (_, stats, _) = mesh_entities_in(
        &pack,
        &[],
        &[living(
            at,
            [0.0, 0.0],
            mob(MobKind::Cow, Some("minecraft:warm")),
        )],
    );
    assert_eq!((stats.drawn, stats.skipped), (0, 1));

    // Sheep: body and wool, the wool tinted with the dye; sheared: body only (no undercoat
    // texture in this pack).
    let sheep = |color: u8, sheared: bool| {
        living(
            at,
            [90.0, 0.0],
            EntityKind::Mob(aktis_world::Mob {
                kind: MobKind::Sheep,
                baby: false,
                variant: None,
                color,
                sheared,
                head: glam::Vec3::ZERO,
            }),
        )
    };
    let (mesh, _, _) = mesh_entities_in(&pack, &[], &[sheep(14, false)]);
    let quads = world_quads(&mesh);
    assert_eq!(quads.len(), 12 * 6);
    let red = aktis_assets::DyeColor::Red
        .texture_rgb()
        .map(|c| (f32::from(c) * 0.75) as u8);
    assert_eq!(quads.iter().filter(|(_, v)| v[0].tint() == red).count(), 36);
    let (mesh, _, _) = mesh_entities_in(&pack, &[], &[sheep(14, true)]);
    assert_eq!(world_quads(&mesh).len(), 36);

    // Glow squid: unshaded, its tentacles hanging below the position.
    let (mesh, _, _) = mesh_entities_in(
        &pack,
        &[],
        &[living(
            DVec3::new(0.5, 5.0, 0.5),
            [0.0, 0.0],
            mob(MobKind::GlowSquid, None),
        )],
    );
    let quads = world_quads(&mesh);
    assert_eq!(quads.len(), 9 * 6);
    assert!(quads.iter().all(|(_, v)| !v[0].shaded()));
    let (lo, hi) = bounds_of(quads.iter().flat_map(|(p, _)| p.iter()));
    let origin = mesh.origin.as_vec3();
    assert!(
        (hi.y + origin.y - (5.0 + 0.801)).abs() < 2e-3 && lo.y + origin.y < 4.0,
        "{lo} {hi}"
    );
}

#[test]
fn baby_mobs_keep_a_full_size_head() {
    use aktis_world::MobKind;
    let pack = living_pack("baby");
    let cow = |baby: bool| {
        living(
            DVec3::new(0.5, 0.0, 0.5),
            [0.0, 0.0],
            EntityKind::Mob(aktis_world::Mob {
                kind: MobKind::Cow,
                baby,
                variant: Some("cold".into()),
                color: 0,
                sheared: false,
                head: glam::Vec3::ZERO,
            }),
        )
    };
    let height = |baby| {
        let (mesh, _, _) = mesh_entities_in(&pack, &[], &[cow(baby)]);
        let quads = world_quads(&mesh);
        let (lo, hi) = bounds_of(quads.iter().flat_map(|(p, _)| p.iter()));
        hi.y - lo.y
    };
    let (adult, baby) = (height(false), height(true));
    assert!(baby < adult && baby > adult / 2.0, "{adult} {baby}");
}

#[test]
fn inline_painting_variants_draw_like_registry_ones() {
    let pack = entity_pack("inline-painting");
    let painting = |variant: PaintingRef| {
        entity(
            DVec3::new(5.0 + 1.0 / 32.0, 3.5, 2.0),
            EntityKind::Painting(Painting {
                variant: Some(variant),
                facing: Direction::East,
                block_pos: IVec3::new(5, 3, 1),
            }),
        )
    };
    let inline = aktis_assets::PaintingVariant::from_parts("minecraft:wide_art", 2, 1).unwrap();
    let (by_id, ..) = mesh_entities_in(
        &pack,
        &[],
        &[painting(PaintingRef::Id("minecraft:wide".into()))],
    );
    let (by_value, stats, _) =
        mesh_entities_in(&pack, &[], &[painting(PaintingRef::Inline(inline))]);
    assert_eq!(stats.drawn, 1);
    let pos = |m: &WorldMesh| {
        world_quads(m)
            .into_iter()
            .map(|(p, _)| p)
            .collect::<Vec<_>>()
    };
    assert_eq!(pos(&by_id), pos(&by_value));
}

/// Props (M17 task 4): meshed apart, posed, with a skin file, at their position.
#[test]
fn props_mesh_with_their_pose_and_skin_file() {
    use aktis_assets::Skins;
    use aktis_scene::{Prop, PropKind, SkinModel};
    let pack = living_pack("props");
    let stack = pack.stack();
    let grid = BlockGrid::new(Selection::new(IVec3::splat(-16), IVec3::splat(31)));
    // A slim skin file, coordinate-coloured too but with green 255 in the arm's column so
    // it can be told from the default skin.
    let mut file = aktis_assets::RgbaImage::new(64, 64);
    for y in 0..64 {
        for x in 0..64 {
            file.set(x, y, [(x * 4) as u8, (y * 4) as u8, 255, 255]);
        }
    }
    let mut skins = Skins::new();
    skins.insert_prop_skin("skins/alex.png", file);
    // No entities at all: prop textures are loaded anyway.
    let assets = MeshAssets::build_for_grid(&stack, &grid, &[], &skins, 128);
    let origin = grid.selection().min;

    let mut player = Prop::new(PropKind::Player, "P", Vec3::new(4.5, 0.0, 4.5));
    let stand = Prop::new(PropKind::ArmorStand, "S", Vec3::new(-3.5, 0.0, 0.5));
    let meshes = mesh_props(&[player.clone(), stand.clone()], &assets, origin);
    assert_eq!(meshes.props.len(), 2);
    let quads = |m: &WorldMesh| world_quads(m);
    let p = quads(&meshes.props[0]);
    assert_eq!(p.len(), 12 * 6, "the default wide skin");
    let (lo, hi) = bounds_of(p.iter().flat_map(|(q, _)| q.iter()));
    let o = origin.as_vec3();
    assert!((lo.y + o.y).abs() < 0.12 && lo.x + o.x > 4.0 && hi.x + o.x < 5.0);
    assert!(!quads(&meshes.props[1]).is_empty(), "the stand");
    assert_eq!(
        meshes.merged().stats.quads,
        meshes.props[0].stats.quads + meshes.props[1].stats.quads
    );

    // Raising the right arm (x −90°) moves its hand forward to the south.
    let reach = |m: &PropMeshes| {
        bounds_of(quads(&m.props[0]).iter().flat_map(|(q, _)| q.iter()))
            .1
            .z
            + o.z
    };
    let before = reach(&meshes);
    player.right_arm = Vec3::new(-90.0, 0.0, 0.0);
    let raised = mesh_props(std::slice::from_ref(&player), &assets, origin);
    assert!(
        reach(&raised) > before + 0.3,
        "{} → {}",
        before,
        reach(&raised)
    );

    // The skin file with slim arms.
    player.skin = "skins/alex.png".into();
    player.model = SkinModel::Slim;
    let worn = mesh_props(&[player], &assets, origin);
    let t = assets.textures();
    let uses_file = quads(&worn.props[0]).iter().any(|(_, v)| {
        let size = t.size() as usize;
        let uv = (v[0].uv() + v[2].uv()) / 2.0;
        let (x, y) = ((uv.x * size as f32) as usize, (uv.y * size as f32) as usize);
        let i = ((usize::from(v[0].layer) * size + y) * size + x) * 4;
        t.mip_data(0)[i + 2] == 255
    });
    assert!(uses_file);
}

/// Props II (M20 task 6): mob props draw in their variant and turn their head; props wear
/// armour from their equipment.
#[test]
fn mob_props_and_prop_equipment() {
    use aktis_scene::{Prop, PropKind};
    let pack = living_pack("props-ii");
    let stack = pack.stack();
    let grid = BlockGrid::new(Selection::new(IVec3::splat(-16), IVec3::splat(31)));
    let assets = MeshAssets::build_for_grid(&stack, &grid, &[], &aktis_assets::Skins::new(), 128);
    let origin = grid.selection().min;

    // A cold cow: head, muzzle, 2 horns, body, udder, wool, 4 legs.
    let mut cow = Prop::new(PropKind::Cow, "Cow", Vec3::new(0.5, 0.0, 0.5));
    cow.variant = "cold".into();
    let meshes = mesh_props(std::slice::from_ref(&cow), &assets, origin);
    let still = world_quads(&meshes.props[0]);
    assert_eq!(still.len(), 11 * 6);
    // Turning the head 90° moves only the head's boxes.
    cow.head = Vec3::new(0.0, 90.0, 0.0);
    let turned = world_quads(&mesh_props(std::slice::from_ref(&cow), &assets, origin).props[0]);
    assert_eq!(turned.len(), still.len());
    let moved = still
        .iter()
        .zip(&turned)
        .filter(|(a, b)| a.0 != b.0)
        .count();
    assert!(moved > 0 && moved < still.len(), "{moved}");

    // An iron chestplate adds armour boxes to a stand.
    let mut stand = Prop::new(PropKind::ArmorStand, "S", Vec3::new(0.5, 0.0, 0.5));
    let bare = world_quads(&mesh_props(std::slice::from_ref(&stand), &assets, origin).props[0]);
    stand.equipment.chest = "iron_chestplate".into();
    let worn = world_quads(&mesh_props(&[stand], &assets, origin).props[0]);
    assert!(worn.len() > bare.len(), "{} → {}", bare.len(), worn.len());
}

#[test]
fn prop_items_name_minecraft_by_default_and_carry_their_dye() {
    assert!(super::prop_item(" ", None).is_none());
    let boots = super::prop_item("leather_boots", Some([1, 2, 3])).unwrap();
    assert_eq!(boots.id, "minecraft:leather_boots");
    assert_eq!(boots.components.dyed_color, Some([1, 2, 3]));
    assert_eq!(super::prop_item("mod:thing", None).unwrap().id, "mod:thing");
}

/// A pack with special item definitions (M17 task 6): a chest, a skeleton skull and an
/// exposed copper golem statue, each with the vanilla definition's `transformation` and a
/// base model without display transforms, so a `fixed` item display shows the special
/// geometry as `P + Ry(180°) · (g − ½)`.
fn special_item_pack(tag: &str) -> Pack {
    let pack = head_pack(tag);
    for tex in [
        "entity/chest/normal",
        "entity/copper_golem/copper_golem_exposed",
    ] {
        solid_png(&pack, tex, 64, [150, 100, 40, 255]);
    }
    for block in ["chest", "exposed_copper_golem_statue"] {
        pack.write(
            &format!("assets/minecraft/blockstates/{block}.json"),
            r#"{"variants": {"": {"model": "block/empty"}}}"#,
        );
    }
    pack.write("assets/minecraft/models/item/plain.json", "{}");
    pack.write(
        "assets/minecraft/items/chest.json",
        r#"{"model": {"type": "minecraft:special", "base": "minecraft:item/plain",
            "model": {"type": "minecraft:chest", "texture": "minecraft:normal"}}}"#,
    );
    pack.write(
        "assets/minecraft/items/skeleton_skull.json",
        r#"{"model": {"type": "minecraft:special", "base": "minecraft:item/plain",
            "model": {"type": "minecraft:head", "kind": "skeleton"},
            "transformation": {"left_rotation": [1, 0, 0, 0], "translation": [0.5, 0, 0.5]}}}"#,
    );
    let statue = |pose: &str| {
        format!(
            r#"{{"type": "minecraft:special", "base": "minecraft:item/plain",
                "model": {{"type": "minecraft:copper_golem_statue", "pose": "{pose}",
                "texture": "minecraft:textures/entity/copper_golem/copper_golem_exposed.png"}}}}"#
        )
    };
    pack.write(
        "assets/minecraft/items/exposed_copper_golem_statue.json",
        &format!(
            r#"{{"model": {{"type": "minecraft:select", "property": "minecraft:block_state",
                "block_state_property": "copper_golem_pose",
                "cases": [{{"when": "star", "model": {}}}], "fallback": {},
                "transformation": {{"scale": [1, -1, -1], "translation": [0.5, 1.5, 0.5]}}}}}}"#,
            statue("star"),
            statue("standing")
        ),
    );
    pack
}

/// Every corner of `quads` mapped by `f`, rounded to 1/1000 and sorted.
fn corner_set(quads: &[[Vec3; 4]], f: impl Fn(Vec3) -> Vec3) -> Vec<[i64; 3]> {
    let mut v: Vec<[i64; 3]> = quads
        .iter()
        .flatten()
        .map(|&p| f(p).to_array().map(|c| (c * 1000.0).round() as i64))
        .collect();
    v.sort_unstable();
    v
}

#[test]
fn special_items_match_their_blocks() {
    let pack = special_item_pack("special_items");
    let shown = |id: &str, x: f64| {
        entity(
            DVec3::new(x, 0.5, 0.5),
            EntityKind::ItemDisplay(ItemDisplay {
                item: Some(ItemStack::new(format!("minecraft:{id}"))),
                mode: "fixed".into(),
                display: display(Mat4::IDENTITY),
            }),
        )
    };
    let (m, stats, assets) = mesh_entities_in(
        &pack,
        &[],
        &[
            shown("chest", 0.5),
            shown("skeleton_skull", 4.5),
            shown("exposed_copper_golem_statue", 8.5),
        ],
    );
    assert_eq!((stats.drawn, stats.skipped), (3, 0));
    let origin = m.origin.as_vec3();
    let items: Vec<[Vec3; 4]> = world_quads(&m)
        .into_iter()
        .map(|(p, _)| p.map(|q| q + origin))
        .collect();
    // An item displayed at `x` back in its model's space.
    let item_at = |x: f32| {
        let quads: Vec<[Vec3; 4]> = items
            .iter()
            .filter(|q| (q[0].x - x).abs() < 1.5)
            .copied()
            .collect();
        let back = move |p: Vec3| {
            let d = p - Vec3::new(x, 0.5, 0.5);
            Vec3::new(0.5 - d.x, 0.5 + d.y, 0.5 - d.z)
        };
        (quads, back)
    };
    let block_quads = |m: &WorldMesh| -> Vec<[Vec3; 4]> {
        let o = m.origin.as_vec3();
        world_quads(m)
            .into_iter()
            .map(|(p, _)| p.map(|q| q + o))
            .collect()
    };

    // The chest item is the chest block facing south.
    let (chest_block, _, _) = mesh(&pack, &[(IVec3::ZERO, b("chest").with("facing", "south"))]);
    let (quads, back) = item_at(0.5);
    assert_eq!(quads.len(), 18);
    assert_eq!(
        corner_set(&quads, back),
        corner_set(&block_quads(&chest_block), |p| p)
    );

    // The skull item is the skull block turned south (rotation 8), in the same texture.
    let (head_block, _, head_assets) = mesh_block_entities_in(
        &pack,
        &[(IVec3::ZERO, b("skeleton_skull").with("rotation", "8"))],
        vec![skull_entity(IVec3::ZERO, None)],
    );
    let (quads, back) = item_at(4.5);
    assert_eq!(quads.len(), 6);
    assert_eq!(
        corner_set(&quads, back),
        corner_set(&block_quads(&head_block), |p| p)
    );
    let red = |c: [u8; 4]| c == [200, 0, 0, 255];
    let (face, _) = head_face(&m, &assets, 4.0, red).expect("the skull item's face");
    assert!(
        close(normal(&face), Vec3::NEG_Z),
        "turned to the viewer by Ry(180°)"
    );
    assert!(head_face(&head_block, &head_assets, 0.0, red).is_some());

    // The statue item stands on its head as the definition leaves it (the item models'
    // display transforms turn it over): the statue block facing south, turned 180° about Z.
    let (statue_block, _, _) = mesh(
        &pack,
        &[(
            IVec3::ZERO,
            b("exposed_copper_golem_statue")
                .with("facing", "south")
                .with("copper_golem_pose", "standing"),
        )],
    );
    let (quads, back) = item_at(8.5);
    assert_eq!(quads.len(), 9 * 6);
    let upright = |p: Vec3| {
        let g = back(p);
        Vec3::new(1.0 - g.x, 1.5 - g.y, g.z)
    };
    assert_eq!(
        corner_set(&quads, upright),
        corner_set(&block_quads(&statue_block), |p| p)
    );
}

/// Stone over 0..15 × 0..9 × 0..15 with a sealed 3³ pocket (a torch inside), a shaft
/// open to the sky with a side room, and a tunnel 4 blocks into the low-x side (M22 task 3).
fn cave_blocks() -> Vec<(IVec3, BlockState)> {
    let pocket =
        |p: IVec3| p.cmpge(IVec3::new(5, 3, 5)).all() && p.cmple(IVec3::new(7, 5, 7)).all();
    let shaft = |p: IVec3| (p.x == 12 && p.z == 12 && p.y >= 1) || p == IVec3::new(11, 1, 12);
    let tunnel = |p: IVec3| p.y == 2 && p.z == 2 && p.x <= 3;
    let mut blocks = Vec::new();
    for x in 0..16 {
        for y in 0..10 {
            for z in 0..16 {
                let p = IVec3::new(x, y, z);
                if !pocket(p) && !shaft(p) && !tunnel(p) {
                    blocks.push((p, b("stone")));
                }
            }
        }
    }
    blocks.push((IVec3::new(6, 3, 6), b("torch")));
    blocks
}

fn mesh_caves(
    pack: &Pack,
    sides: CaveSides,
    seed: Option<IVec3>,
) -> (WorldMesh, WorldMesh, CaveMask) {
    let sel = Selection::new(IVec3::ZERO, IVec3::new(15, 15, 15));
    let (all, mut assets, grid) = mesh_in(pack, sel, &cave_blocks());
    let mask = CaveMask::build(&grid, &assets, sides, seed);
    assets.set_cave_mask(Some(std::sync::Arc::new(mask.clone())));
    (all, mesh_world(&grid, &assets), mask)
}

#[test]
fn sealed_caves_are_hidden_and_open_ones_kept() {
    let pack = Pack::new("caves");
    let (all, hidden, mask) = mesh_caves(&pack, CaveSides::ALL, None);
    // The pocket's 6 walls of 9 faces and the torch (2 faces, 4 flame quads) go; nothing
    // else changes.
    assert_eq!(totals(&all).0, totals(&hidden).0 + 54 + 6);
    assert_eq!(hidden.stats.hidden, 54 + 1, "54 faces and one block");
    assert_eq!(all.stats.hidden, 0);
    assert!(!mask.visible(IVec3::new(6, 4, 6)), "inside the pocket");
    assert!(mask.visible(IVec3::new(11, 1, 12)), "the shaft's side room");
    assert!(
        mask.visible(IVec3::new(3, 2, 2)),
        "the tunnel from an open side"
    );
    assert!(mask.visible(IVec3::new(8, 12, 8)), "above the ground");
    assert!(!mask.visible(IVec3::new(2, 6, 10)), "solid stone");
    assert!(mask.visible(IVec3::new(-1, 2, 2)), "outside the selection");
    // Every quad left also exists without the mask (same faces from outside).
    let quads = |m: &WorldMesh| {
        let mut v: Vec<_> = m
            .sections
            .iter()
            .flat_map(|s| s.opaque.vertices.chunks(4).map(|q| (s.key, q.to_vec())))
            .collect();
        v.sort_by_key(|(k, q)| {
            (
                k.to_array(),
                q.iter().map(|v| v.position).collect::<Vec<_>>(),
            )
        });
        v
    };
    let (a, h) = (quads(&all), quads(&hidden));
    assert!(h.iter().all(|q| a.contains(q)));
}

#[test]
fn changed_cave_views_are_found_by_chunk() {
    let pack = Pack::new("caves-diff");
    // Two chunks along x: the caves in the first, open air in the second.
    let sel = Selection::new(IVec3::ZERO, IVec3::new(31, 15, 15));
    let (_, assets, grid) = mesh_in(&pack, sel, &cave_blocks());
    let sealed = CaveMask::build(&grid, &assets, CaveSides::ALL, None);
    let seen = CaveMask::build(&grid, &assets, CaveSides::ALL, Some(IVec3::new(6, 4, 6)));
    assert!(sealed.changed_chunks(&sealed.clone()).is_empty());
    assert_eq!(sealed.changed_chunks(&seen), [IVec2::new(0, 0)]);
    assert_eq!(seen.changed_chunks(&sealed), [IVec2::new(0, 0)]);
    // Masks over other areas match by section: (0, 0) sees the same cells in both, (1, 0)
    // only one has (M22 task 1).
    let small = Selection::new(IVec3::ZERO, IVec3::new(15, 15, 15));
    let (_, small_assets, small_grid) = mesh_in(&pack, small, &cave_blocks());
    let other = CaveMask::build(&small_grid, &small_assets, CaveSides::ALL, None);
    assert_eq!(sealed.changed_chunks(&other), [IVec2::new(1, 0)]);
    assert!(other.changed_chunks(&sealed).is_empty());
    // A different height changes every chunk.
    let low = Selection::new(IVec3::ZERO, IVec3::new(15, 7, 15));
    let (_, low_assets, low_grid) = mesh_in(&pack, low, &cave_blocks());
    let low = CaveMask::build(&low_grid, &low_assets, CaveSides::ALL, None);
    assert_eq!(other.changed_chunks(&low), [IVec2::new(0, 0)]);
}

#[test]
fn the_camera_keeps_its_cave() {
    let pack = Pack::new("caves-camera");
    let (all, kept, mask) = mesh_caves(&pack, CaveSides::ALL, Some(IVec3::new(6, 4, 6)));
    assert!(mask.visible(IVec3::new(5, 3, 5)));
    assert_eq!(totals(&all), totals(&kept));
    assert_eq!(kept.stats.hidden, 0);
}

#[test]
fn a_closed_side_hides_the_caves_it_cuts() {
    let pack = Pack::new("caves-sides");
    let sides = CaveSides {
        min_x: false,
        ..CaveSides::ALL
    };
    let (all, hidden, mask) = mesh_caves(&pack, sides, None);
    // The tunnel's 4 cells lose 4 walls each plus its end wall, on top of the pocket.
    assert_eq!(totals(&all).0, totals(&hidden).0 + 54 + 6 + 17);
    assert_eq!(hidden.stats.hidden, 54 + 1 + 17);
    assert!(!mask.visible(IVec3::new(0, 2, 2)), "the tunnel's mouth");
    assert!(
        mask.visible(IVec3::new(11, 1, 12)),
        "the shaft still reaches the sky"
    );
    assert!(mask.visible(IVec3::new(-1, 2, 2)), "outside the selection");
}

#[test]
fn sections_are_grouped_by_chunk_and_found_by_column() {
    let pack = Pack::new("chunk_order");
    let blocks: Vec<(IVec3, BlockState)> = [(0, 0, 0), (20, 0, 0), (0, 20, 0), (0, 0, 20)]
        .into_iter()
        .map(|(x, y, z)| (IVec3::new(x, y, z), b("stone")))
        .collect();
    let (m, _, _) = mesh(&pack, &blocks);
    let keys: Vec<IVec3> = m.sections.iter().map(|s| s.key).collect();
    assert_eq!(
        keys,
        [
            IVec3::new(0, 0, 0),
            IVec3::new(0, 1, 0),
            IVec3::new(1, 0, 0),
            IVec3::new(0, 0, 1)
        ]
    );
    let columns: Vec<(IVec2, usize)> = m.chunks().map(|(c, s)| (c, s.len())).collect();
    assert_eq!(
        columns,
        [
            (IVec2::new(0, 0), 2),
            (IVec2::new(1, 0), 1),
            (IVec2::new(0, 1), 1)
        ]
    );
    assert_eq!(m.chunk(IVec2::new(0, 0)).len(), 2);
    assert_eq!(m.chunk(IVec2::new(1, 0))[0].key, IVec3::new(1, 0, 0));
    assert!(m.chunk(IVec2::new(1, 1)).is_empty());
    assert_eq!(
        m.selection,
        Some(Selection::new(IVec3::splat(-16), IVec3::splat(31)))
    );
}

#[test]
fn re_meshing_changed_chunks_matches_a_fresh_mesh() {
    let pack = entity_pack("re_mesh");
    let sel = Selection::new(IVec3::new(-16, 0, -16), IVec3::new(47, 15, 47));
    let mut grid = BlockGrid::new(sel);
    let stone = grid.states_mut().intern(b("stone")).unwrap();
    let glass = grid.states_mut().intern(b("glass")).unwrap();
    for x in -16..48 {
        for z in -16..48 {
            grid.set(IVec3::new(x, 0, z), stone);
        }
    }
    // A frame on each side of the border between chunks (0, 0) and (1, 0), and one far off.
    let entities = [
        entity(
            DVec3::new(15.5, 1.5, 3.5),
            EntityKind::ItemFrame(frame(IVec3::new(15, 1, 3), Direction::East, Some("gem"))),
        ),
        entity(
            DVec3::new(16.5, 1.5, 3.5),
            EntityKind::ItemFrame(frame(IVec3::new(16, 1, 3), Direction::West, None)),
        ),
        entity(
            DVec3::new(40.5, 1.5, 40.5),
            EntityKind::ItemFrame(frame(IVec3::new(40, 1, 40), Direction::North, None)),
        ),
    ];
    let stack = pack.stack();
    let assets = MeshAssets::build_with_entities(&stack, grid.states(), &entities, 128);
    let full = |grid: &BlockGrid| {
        let mut m = mesh_world(grid, &assets);
        mesh_entities(&entities, &assets, &mut m);
        mesh_block_entities(grid, &assets, &mut m);
        m
    };
    let mut kept = full(&grid);
    // The game changes chunk (0, 0): a hole and a glass pillar at its east edge.
    grid.set(IVec3::new(3, 0, 3), AIR);
    for y in 1..4 {
        grid.set(IVec3::new(15, y, 8), glass);
    }
    let changed = IVec2::new(0, 0);
    let chunks: HashSet<IVec2> = (-1..=1)
        .flat_map(|dz| (-1..=1).map(move |dx| changed + IVec2::new(dx, dz)))
        .collect();
    kept.replace_chunks(&chunks, mesh_chunks(&grid, &entities, &assets, &chunks));
    let fresh = full(&grid);
    assert_eq!(kept.sections, fresh.sections);
    assert_eq!(kept.stats.quads, fresh.stats.quads);
    assert_eq!(kept.stats.sections, fresh.stats.sections);
}
