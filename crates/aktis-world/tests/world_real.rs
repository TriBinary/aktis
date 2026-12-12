//! Opt-in test against a real save. Set `AKTIS_TEST_WORLD` to a save folder. Loads a radius-4
//! chunk area (9×9 chunks) around spawn: blocks, biomes and entities. Skips otherwise.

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
    eprintln!("player {:?}", world.player().expect("read player"));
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

    // Biomes (M10 task 1): every column's top block has one; list them by frequency.
    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    let mut missing = 0;
    for x in sel.min.x..=sel.max.x {
        for z in sel.min.z..=sel.max.z {
            let Some(y) = (sel.min.y..=sel.max.y)
                .rev()
                .find(|&y| grid.get(glam::IVec3::new(x, y, z)) != AIR)
            else {
                continue;
            };
            match grid.biome(glam::IVec3::new(x, y, z)) {
                Some(b) => {
                    *counts
                        .entry(grid.biome_map().biomes().name(b).to_owned())
                        .or_default() += 1
                }
                None => missing += 1,
            }
        }
    }
    let mut by_count: Vec<_> = counts.into_iter().collect();
    by_count.sort_by_key(|a| std::cmp::Reverse(a.1));
    eprintln!(
        "surface biomes: {by_count:?}; {} biome sections, {missing} tops without",
        grid.biome_map().section_count()
    );
    assert_eq!(missing, 0, "every loaded section has biomes");
    assert!(!by_count.is_empty());

    // Saved light (M5 task 4).
    let (block_arrays, sky_arrays) = grid.light_data().array_count();
    eprintln!(
        "light: {} of {} chunks lit, {block_arrays} BlockLight / {sky_arrays} SkyLight arrays",
        grid.light_data().chunk_count(),
        stats.loaded
    );
    assert_eq!(stats.unlit, 0, "full 26.3 chunks are saved with light");
    // Above the highest block of each column the sky is open: sky light 15.
    let (mut open, mut columns) = (0, 0);
    for x in sel.min.x..=sel.max.x {
        for z in sel.min.z..=sel.max.z {
            let top = (sel.min.y..=sel.max.y)
                .rev()
                .find(|&y| grid.get(glam::IVec3::new(x, y, z)) != AIR);
            if let Some(y) = top {
                columns += 1;
                open += usize::from(grid.light(glam::IVec3::new(x, y + 1, z)).sky == 15);
            }
        }
    }
    eprintln!("sky light 15 above the top block in {open} of {columns} columns");
    assert!(open * 100 >= columns * 95, "open sky should read 15");
    // Air below y = 0 is mostly cave: sky light 0 there.
    let (mut dark, mut cave_air, mut fifteen, mut fifteen_open) = (0, 0, 0, 0);
    let mut levels = [0usize; 16];
    for x in (sel.min.x..=sel.max.x).step_by(3) {
        for z in (sel.min.z..=sel.max.z).step_by(3) {
            for y in -60..0 {
                let p = glam::IVec3::new(x, y, z);
                if grid.get(p) == AIR {
                    cave_air += 1;
                    let sky = grid.light(p).sky;
                    levels[usize::from(sky)] += 1;
                    dark += usize::from(sky == 0);
                    if sky == 15 {
                        // Full sky light needs a clear column up to the sky (water and
                        // leaves let it through, so count air-only columns as a lower bound).
                        fifteen += 1;
                        let open = (y + 1..=sel.max.y).all(|yy| {
                            let n = &grid.state(glam::IVec3::new(x, yy, z)).name;
                            grid.get(glam::IVec3::new(x, yy, z)) == AIR
                                || n.contains("water")
                                || n.contains("leaves")
                        });
                        fifteen_open += usize::from(open);
                    }
                }
            }
        }
    }
    eprintln!(
        "sky light 0 in {dark} of {cave_air} sampled cave air blocks below y = 0; levels {levels:?}; \
         {fifteen_open} of the {fifteen} with 15 see the sky through air, water or leaves"
    );
    assert!(
        fifteen_open * 10 >= fifteen * 9,
        "sky 15 underground needs an open column"
    );
    // Glowing blocks carry their own light level.
    let mut glow =
        std::collections::BTreeMap::<String, std::collections::BTreeMap<u8, usize>>::new();
    for (key, _) in grid.sections() {
        for y in 0..16 {
            for z in 0..16 {
                for x in 0..16 {
                    let p = key * 16 + glam::IVec3::new(x, y, z);
                    let name = &grid.state(p).name;
                    if [
                        "torch",
                        "lantern",
                        "glowstone",
                        "lava",
                        "sea_lantern",
                        "jack_o_lantern",
                    ]
                    .iter()
                    .any(|n| name == &format!("minecraft:{n}"))
                    {
                        *glow
                            .entry(name.clone())
                            .or_default()
                            .entry(grid.light(p).block)
                            .or_default() += 1;
                    }
                }
            }
        }
    }
    eprintln!("block light at glowing blocks (level → count): {glow:?}");

    // Block entities kept in the selection (M16).
    let mut by_kind = std::collections::BTreeMap::<&str, usize>::new();
    for e in grid.block_entities() {
        *by_kind.entry(e.id.as_str()).or_default() += 1;
    }
    eprintln!("block entities kept by id: {by_kind:?}");

    // Entities in the same area: none of the chunks may fail; print what was found.
    let (entities, estats) = world
        .load_entities(Dimension::Overworld, &sel)
        .expect("load entities");
    let mut by_id = std::collections::BTreeMap::<&str, usize>::new();
    for e in &entities {
        *by_id.entry(e.id.as_str()).or_default() += 1;
    }
    eprintln!("entities: {estats:?}, kept by type: {by_id:?}");
    for e in entities.iter().take(10) {
        eprintln!("  {e:?}");
    }
    assert_eq!(estats.failed_chunks, 0);
}
