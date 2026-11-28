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
fn unknown_blocks_are_invisible_and_reported() {
    let pack = Pack::new("unknown");
    let (m, assets, _) = mesh(
        &pack,
        &[
            (IVec3::ZERO, b("mystery")),
            (IVec3::new(1, 0, 0), b("stone")),
        ],
    );
    assert_eq!(assets.unknown_blocks(), ["minecraft:mystery"]);
    // The unknown block hides nothing: stone keeps all 6 faces.
    assert_eq!(totals(&m).0, 6);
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
