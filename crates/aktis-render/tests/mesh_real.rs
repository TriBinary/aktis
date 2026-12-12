//! Opt-in test: mesh the area around spawn of a real save with a real client jar.
//! Needs `AKTIS_TEST_CLIENT_JAR` and `AKTIS_TEST_WORLD`; skips otherwise.
//! `AKTIS_TEST_RADIUS` sets the chunk radius (default 4). Drawable entities (paintings,
//! item frames, displays) and block entities (sign text, banners) in the selection are meshed
//! too.

use std::time::Instant;

use aktis_assets::{AssetSource, AssetStack};
use aktis_render::mesh::{MeshAssets, mesh_block_entities, mesh_entities, mesh_world};
use aktis_world::{Dimension, Selection, World};

#[test]
fn meshes_real_world() {
    let (Ok(jar), Ok(save)) = (
        std::env::var("AKTIS_TEST_CLIENT_JAR"),
        std::env::var("AKTIS_TEST_WORLD"),
    ) else {
        eprintln!("AKTIS_TEST_CLIENT_JAR / AKTIS_TEST_WORLD not set; skipping");
        return;
    };
    let radius = std::env::var("AKTIS_TEST_RADIUS")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(4);

    let t = Instant::now();
    let world = World::open(&save).unwrap();
    let sel = Selection::around(world.info().spawn.unwrap_or_default(), radius, -64, 319);
    let (grid, stats) = world.load(Dimension::Overworld, &sel, |_, _| {}).unwrap();
    let (mut entities, entity_stats) = world.load_entities(Dimension::Overworld, &sel).unwrap();
    let players = world.load_players(Dimension::Overworld, &sel);
    eprintln!("players in the selection: {}", players.len());
    entities.extend(players);
    let t_load = t.elapsed();

    let t = Instant::now();
    let mut stack = AssetStack::new();
    stack.push(AssetSource::ClientJar(jar.into())).unwrap();
    let assets = MeshAssets::build_for_grid(
        &stack,
        &grid,
        &entities,
        &aktis_assets::Skins::new(),
        aktis_assets::DEFAULT_MAX_TEXTURE_SIZE,
    );
    let t_assets = t.elapsed();

    let t = Instant::now();
    let mut mesh = mesh_world(&grid, &assets);
    let entity_mesh = mesh_entities(&entities, &assets, &mut mesh);
    let block_entity_mesh = mesh_block_entities(&grid, &assets, &mut mesh);
    let t_mesh = t.elapsed();
    eprintln!("entities: {entity_stats:?} | meshed: {entity_mesh:?}");
    eprintln!(
        "block entities: {} | meshed: {block_entity_mesh:?}",
        grid.block_entity_count()
    );
    assert_eq!(entity_mesh.drawn + entity_mesh.skipped, entities.len());

    let (mut o, mut c, mut tr, mut verts) = (0, 0, 0, 0);
    for s in &mesh.sections {
        o += s.opaque.quad_count();
        c += s.cutout.quad_count();
        tr += s.translucent.quad_count();
        verts += s.opaque.vertices.len() + s.cutout.vertices.len() + s.translucent.vertices.len();
    }
    eprintln!(
        "radius {radius}: {} chunks, {} states | load {t_load:?}, assets {t_assets:?}, mesh {t_mesh:?}",
        stats.loaded,
        grid.states().len()
    );
    eprintln!(
        "{:?} | opaque {o}, cutout {c}, translucent {tr} quads | {:.1} MiB vertices",
        mesh.stats,
        (verts * std::mem::size_of::<aktis_render::mesh::Vertex>()) as f64 / 1048576.0
    );
    eprintln!("unknown blocks: {:?}", assets.unknown_blocks());
    // Where the quads are: below y=0 (deep caves), 0..64 (caves/ocean floor), 64+ (surface).
    let mut bands = [0usize; 3];
    for s in &mesh.sections {
        let q = s.opaque.quad_count() + s.cutout.quad_count() + s.translucent.quad_count();
        bands[match s.key.y * 16 {
            y if y < 0 => 0,
            y if y < 64 => 1,
            _ => 2,
        }] += q;
    }
    eprintln!(
        "quads by height: below 0: {}, 0..64: {}, 64+: {}",
        bands[0], bands[1], bands[2]
    );

    assert!(mesh.stats.quads > 1000);
    assert!(
        mesh.stats.culled > mesh.stats.quads,
        "culling barely worked"
    );
    assert!(
        o > 0 && c > 0,
        "expected opaque terrain and cutout plants/leaves"
    );
}
