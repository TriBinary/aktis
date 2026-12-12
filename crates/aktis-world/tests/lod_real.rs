//! Opt-in tests of far terrain on a real save (M8 task 4). Need `AKTIS_TEST_WORLD`; skip
//! otherwise. Run with `--release -- --nocapture`.
//!
//! - `far_columns_match_the_block_grid`: loads the blocks within `AKTIS_TEST_RADIUS`
//!   (default 8) of `AKTIS_TEST_CENTER` (block `x,z`, default spawn) and reads the same chunks
//!   as level-0 far terrain into the grid's block-state table; every column's top and floor
//!   block must be the grid's block there, with nothing but air or non-blocking blocks above.
//! - `far_terrain_time_and_memory`: reads the far terrain around `AKTIS_TEST_CENTER` with
//!   detail radius `AKTIS_TEST_DETAIL` (default 8) and far radius `AKTIS_TEST_FAR` (default
//!   64) and prints time, counts and memory per level, and the gaps per level (M22 task 4).
//! - `map_tiles_time`: reads every region as a map tile (M18) at levels 0, 2 and 4 and prints
//!   the time per region.

use std::time::Instant;

use aktis_world::lod::{FarArea, side};
use aktis_world::{AIR, BlockGrid, Dimension, Selection, World};
use glam::IVec3;

fn env_i32(name: &str, default: i32) -> i32 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn open() -> Option<(World, IVec3)> {
    let path = std::env::var("AKTIS_TEST_WORLD").ok()?;
    let world = World::open(path).expect("open world");
    let spawn = world.info().spawn.unwrap_or(IVec3::new(0, 64, 0));
    let center = std::env::var("AKTIS_TEST_CENTER")
        .ok()
        .and_then(|c| {
            let (x, z) = c.split_once(',')?;
            Some(IVec3::new(
                x.trim().parse().ok()?,
                spawn.y,
                z.trim().parse().ok()?,
            ))
        })
        .unwrap_or(spawn);
    Some((world, center))
}

/// The highest non-air block of a grid column, if any.
fn highest(grid: &BlockGrid, x: i32, z: i32) -> Option<i32> {
    (-64..320)
        .rev()
        .find(|&y| grid.get(IVec3::new(x, y, z)) != AIR)
}

#[test]
fn far_columns_match_the_block_grid() {
    let Some((world, center)) = open() else {
        eprintln!("AKTIS_TEST_WORLD not set; skipping");
        return;
    };
    let radius = env_i32("AKTIS_TEST_RADIUS", 8);
    let sel = Selection::around(center, radius, -64, 319);
    let (mut grid, stats) = world.load(Dimension::Overworld, &sel, |_, _| {}).unwrap();
    let area = FarArea {
        center: (center.x.div_euclid(16), center.z.div_euclid(16)),
        detail_radius: -1,
        far_radius: radius.min(15), // every chunk at level 0
    };
    let t = Instant::now();
    let (states, biomes) = grid.tables_mut();
    let (far, far_stats) = world
        .load_far(Dimension::Overworld, &area, states, biomes, |_, _| {})
        .unwrap();
    eprintln!(
        "{} chunks of blocks; far: {far_stats:?}, {} columns in {:.1} ms",
        stats.loaded,
        far.column_count(),
        t.elapsed().as_secs_f64() * 1e3
    );
    assert!(far_stats.loaded > 0, "no far chunks");
    let (mut checked, mut wet, mut empty, mut above_top) = (0, 0, 0, 0);
    let mut bad = Vec::new();
    for chunk in far.chunks() {
        assert_eq!(chunk.level, 0);
        for (i, c) in far.columns(chunk).iter().enumerate() {
            let (x, z) = (
                chunk.cx * 16 + (i % 16) as i32,
                chunk.cz * 16 + (i / 16) as i32,
            );
            let top_block = highest(&grid, x, z);
            if c.is_empty() {
                empty += 1;
                if top_block.is_some() {
                    bad.push(format!("({x}, {z}): empty column over blocks"));
                }
                continue;
            }
            checked += 1;
            let at = |y: i16| grid.get(IVec3::new(x, i32::from(y), z));
            if at(c.top) != c.state {
                bad.push(format!(
                    "({x}, {}, {z}): column says {}, grid has {}",
                    c.top,
                    grid.states().get(c.state),
                    grid.states().get(at(c.top))
                ));
            }
            // Blocks above the top (flowers, grass, snow layers) don't stop motion.
            if top_block.is_some_and(|y| y > i32::from(c.top)) {
                above_top += 1;
            }
            if top_block.is_some_and(|y| y < i32::from(c.top)) {
                bad.push(format!("({x}, {z}): top {} above every block", c.top));
            }
            if c.is_wet() {
                wet += 1;
                if at(c.floor) != c.floor_state {
                    bad.push(format!(
                        "({x}, {}, {z}): floor says {}, grid has {}",
                        c.floor,
                        grid.states().get(c.floor_state),
                        grid.states().get(at(c.floor))
                    ));
                }
            } else if c.floor != c.top || c.floor_state != AIR {
                bad.push(format!("({x}, {z}): dry column with a floor"));
            }
        }
    }
    eprintln!(
        "{checked} columns checked ({wet} wet, {above_top} with non-blocking blocks above, \
         {empty} empty), {} mismatches",
        bad.len()
    );
    for b in bad.iter().take(20) {
        eprintln!("  {b}");
    }
    assert!(bad.is_empty());
}

#[test]
fn far_terrain_time_and_memory() {
    let Some((world, center)) = open() else {
        eprintln!("AKTIS_TEST_WORLD not set; skipping");
        return;
    };
    let area = FarArea {
        center: (center.x.div_euclid(16), center.z.div_euclid(16)),
        detail_radius: env_i32("AKTIS_TEST_DETAIL", 8),
        far_radius: env_i32("AKTIS_TEST_FAR", 64),
    };
    let mut states = aktis_world::BlockStates::default();
    let t = Instant::now();
    let (far, stats) = world
        .load_far(
            Dimension::Overworld,
            &area,
            &mut states,
            &mut aktis_world::Biomes::default(),
            |_, _| {},
        )
        .unwrap();
    let secs = t.elapsed().as_secs_f64();
    let mut per_level = [0usize; 5];
    let mut gaps_per_level = [0usize; 5];
    let mut gappy_per_level = [0usize; 5];
    for c in far.chunks() {
        per_level[usize::from(c.level)] += side(c.level) * side(c.level);
        let gaps = far.gaps(c);
        gaps_per_level[usize::from(c.level)] += gaps.len();
        let mut cols: Vec<u16> = gaps.iter().map(|g| g.column).collect();
        cols.dedup();
        gappy_per_level[usize::from(c.level)] += cols.len();
    }
    eprintln!(
        "gaps (M22 task 4): {} in all, {gaps_per_level:?} per level, columns with gaps \
         {gappy_per_level:?}",
        far.gap_count()
    );
    eprintln!(
        "{area:?}: {} chunks in the area; {stats:?}\n{} columns {per_level:?} per level, \
         {} block states, {:.2} MiB, {secs:.2} s ({:.0} µs per read chunk)",
        area.chunk_count(),
        far.column_count(),
        states.len(),
        far.heap_bytes() as f64 / 1048576.0,
        secs * 1e6 / (stats.loaded + stats.not_full + stats.failed).max(1) as f64
    );
    assert_eq!(stats.failed, 0);
}

/// Map tiles (M18 task 1): reads every region of the save at each level and prints the time
/// per tile and the chunks read.
#[test]
fn map_tiles_time() {
    let Some((world, _)) = open() else {
        eprintln!("AKTIS_TEST_WORLD not set; skipping");
        return;
    };
    let regions = world.map_regions(Dimension::Overworld).expect("regions");
    assert!(!regions.is_empty(), "the save has region files");
    for level in [0u8, 2, 4] {
        let (mut states, mut biomes) = Default::default();
        let t = Instant::now();
        let mut chunks = 0;
        for &r in &regions {
            let tile = world
                .load_map_region(Dimension::Overworld, r, level, &mut states, &mut biomes)
                .expect("tile");
            assert_eq!(tile.columns().len(), tile.side() * tile.side());
            chunks += tile.stats.loaded;
        }
        let ms = t.elapsed().as_secs_f64() * 1e3;
        eprintln!(
            "level {level}: {} regions, {chunks} chunks in {ms:.0} ms ({:.1} ms per region)",
            regions.len(),
            ms / regions.len() as f64
        );
    }
}
