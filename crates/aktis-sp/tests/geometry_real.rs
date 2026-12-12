//! Opt-in test: shader-pack geometry for a real save. Needs `AKTIS_TEST_CLIENT_JAR` and
//! `AKTIS_TEST_WORLD`; uses `AKTIS_TEST_SHADERPACK` for block ids when set and
//! `AKTIS_TEST_RADIUS` for the chunk radius (default 4). Prints atlas size, timings,
//! memory and how many quads have a block id; skips otherwise.

use std::time::Instant;

use aktis_assets::{AssetSource, AssetStack};
use aktis_render::mesh::{MeshAssets, mesh_entities, mesh_world};
use aktis_sp::atlas::Atlas;
use aktis_sp::block_ids::BlockIdMap;
use aktis_sp::geometry::{PackVertex, build};
use aktis_sp::{Environment, ShaderPack};
use aktis_world::{Dimension, Selection, World};

#[test]
fn builds_pack_geometry_for_a_real_world() {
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
    let world = World::open(&save).unwrap();
    let sel = Selection::around(world.info().spawn.unwrap_or_default(), radius, -64, 319);
    let (grid, _) = world.load(Dimension::Overworld, &sel, |_, _| {}).unwrap();
    let (entities, _) = world.load_entities(Dimension::Overworld, &sel).unwrap();
    let mut stack = AssetStack::new();
    stack.push(AssetSource::ClientJar(jar.into())).unwrap();
    let assets = MeshAssets::build_with_entities(
        &stack,
        grid.states(),
        &entities,
        aktis_assets::DEFAULT_MAX_TEXTURE_SIZE,
    );
    let mut mesh = mesh_world(&grid, &assets);
    mesh_entities(&entities, &assets, &mut mesh);

    let t = Instant::now();
    let atlas = Atlas::from_array(assets.textures(), 8192).expect("atlas fits");
    let t_atlas = t.elapsed();
    let (w, h) = atlas.size();
    eprintln!(
        "atlas: {} tiles of {} px → {w}×{h}, {} mips, built in {t_atlas:?}",
        atlas.layer_count(),
        atlas.tile_size(),
        atlas.mip_level_count()
    );

    let ids = match std::env::var("AKTIS_TEST_SHADERPACK") {
        Ok(p) => {
            let pack = ShaderPack::open(std::path::Path::new(&p), &Environment::default()).unwrap();
            let ids = pack.block_ids();
            eprintln!(
                "{}: {} block.properties entries ({} skipped)",
                pack.name(),
                ids.len(),
                ids.skipped
            );
            ids
        }
        Err(_) => BlockIdMap::default(),
    };

    let t = Instant::now();
    let pm = build(&mesh, &grid, &atlas, &ids, &Default::default());
    let t_build = t.elapsed();
    let verts = pm.vertex_count();
    assert_eq!(verts, mesh.stats.quads * 4);
    let with_id = pm
        .sections
        .iter()
        .flat_map(|s| s.solid.iter().chain(&s.cutout).chain(&s.translucent))
        .step_by(4)
        .filter(|v| v.entity_value()[0] >= 0.0)
        .count();
    let lit = pm
        .sections
        .iter()
        .flat_map(|s| s.solid.iter().chain(&s.cutout).chain(&s.translucent))
        .step_by(4)
        .filter(|v| v.lightmap != [0, 0])
        .count();
    eprintln!(
        "radius {radius}: {} quads → {verts} vertices, {:.1} MiB ({} B each), built in {t_build:?}; \
         {with_id} quads with a block id, {lit} with light > 0",
        mesh.stats.quads,
        (verts as u64 * PackVertex::SIZE) as f64 / 1048576.0,
        PackVertex::SIZE
    );
}
