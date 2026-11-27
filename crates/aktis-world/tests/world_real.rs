//! Opt-in test against a real save. Set `AKTIS_TEST_WORLD` to a save folder. Loads a radius-4
//! chunk area (9×9 chunks) around spawn. Skips otherwise.

use aktis_world::{AIR, Dimension, Selection, World};

#[test]
fn loads_real_world_around_spawn() {
    let Ok(path) = std::env::var("AKTIS_TEST_WORLD") else {
        eprintln!("AKTIS_TEST_WORLD not set; skipping");
        return;
    };
    let world = World::open(&path).expect("open world");
    let info = world.info();
    eprintln!(
        "{} ({:?}, data version {:?}), spawn {:?}",
        info.name, info.version_name, info.data_version, info.spawn
    );
    let spawn = info.spawn.unwrap_or_default();
    let sel = Selection::around(spawn, 4, -64, 319);

    let start = std::time::Instant::now();
    let (grid, stats) = world
        .load(Dimension::Overworld, &sel, |_, _| {})
        .expect("load");
    eprintln!(
        "{stats:?}: {} sections, {} block states in {:?}",
        grid.section_count(),
        grid.states().len(),
        start.elapsed()
    );
    assert_eq!(stats.failed, 0);
    assert!(stats.loaded > 0, "no chunks loaded around spawn");
    assert!(grid.states().len() > 10);

    // Something solid must exist below spawn in the spawn column.
    let column_has_blocks =
        (-64..spawn.y).any(|y| grid.get(glam::IVec3::new(spawn.x, y, spawn.z)) != AIR);
    assert!(column_has_blocks, "spawn column is empty");

    let example = grid
        .states()
        .iter()
        .find(|(_, s)| !s.properties.is_empty())
        .map(|(_, s)| s.to_string());
    eprintln!("example state with properties: {example:?}");
    assert!(example.is_some());
}
