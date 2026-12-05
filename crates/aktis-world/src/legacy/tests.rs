//! Generated 1.13–1.16 chunks (M18 task 7): the `Level` layout, spanning and unspanned
//! packing, both biome arrays, renames, light, tile entities, in-chunk entities and
//! far-terrain columns from old heightmaps.

use std::collections::HashMap;

use fastnbt::{ByteArray, IntArray, LongArray, Value};
use glam::IVec3;

use super::*;
use crate::level::tests::{compound, write_level_dat};
use crate::load::tests::{s, write_region};
use crate::{Biomes, BlockStates, Dimension, EntityKind, LoadStats, Selection, World};

/// Packs values back to back across longs, as the game did before 20w17a.
fn pack_spanning(values: &[u16], bits: usize) -> Vec<i64> {
    let mut out = vec![0u64; (values.len() * bits).div_ceil(64)];
    for (i, &v) in values.iter().enumerate() {
        let start = i * bits;
        let (word, offset) = (start / 64, start % 64);
        out[word] |= u64::from(v) << offset;
        if offset + bits > 64 {
            out[word + 1] |= u64::from(v) >> (64 - offset);
        }
    }
    out.into_iter().map(|w| w as i64).collect()
}

fn name(n: &str) -> Value {
    compound(vec![("Name", s(n))])
}

fn named(n: &str, props: &[(&str, &str)]) -> Value {
    compound(vec![
        ("Name", s(n)),
        (
            "Properties",
            Value::Compound(
                props
                    .iter()
                    .map(|(k, v)| ((*k).to_owned(), s(v)))
                    .collect::<HashMap<_, _>>(),
            ),
        ),
    ])
}

fn section(y: i8, palette: Vec<Value>, states: Option<Vec<i64>>, light: bool) -> Value {
    let mut entries = vec![("Y", Value::Byte(y)), ("Palette", Value::List(palette))];
    if let Some(d) = states {
        entries.push(("BlockStates", Value::LongArray(LongArray::new(d))));
    }
    if light {
        entries.push((
            "BlockLight",
            Value::ByteArray(ByteArray::new(vec![0x55; 2048])),
        ));
        entries.push(("SkyLight", Value::ByteArray(ByteArray::new(vec![-1; 2048]))));
    }
    compound(entries)
}

fn chunk(dv: i32, level: Vec<(&str, Value)>) -> Vec<u8> {
    fastnbt::to_bytes(&compound(vec![
        ("DataVersion", Value::Int(dv)),
        ("Level", compound(level)),
    ]))
    .unwrap()
}

/// 1.15.2 (spanning, 3D biomes, in-chunk entities): y 0–2 stone, y 3 a row of old names
/// and wool, air above; heightmaps at y 3.
fn chunk_1_15() -> Vec<u8> {
    let mut palette = vec![
        name("minecraft:air"),
        name("minecraft:stone"),
        name("minecraft:grass"),
        name("minecraft:grass_path"),
        named(
            "minecraft:cobblestone_wall",
            &[("north", "true"), ("south", "false"), ("up", "true")],
        ),
    ];
    let colours = [
        "white",
        "orange",
        "magenta",
        "light_blue",
        "yellow",
        "lime",
        "pink",
        "gray",
        "light_gray",
        "cyan",
        "purple",
        "blue",
        "brown",
        "green",
        "red",
    ];
    palette.extend(colours.iter().map(|c| name(&format!("minecraft:{c}_wool"))));
    assert_eq!(palette.len(), 20, "5 bits: spanning differs from packed");
    let mut idx = vec![0u16; 4096];
    for y in 0..16 {
        for z in 0..16 {
            for x in 0..16 {
                idx[(y << 8) | (z << 4) | x] = match (y, x) {
                    (0..=2, _) => 1,
                    (3, 0) => 2,
                    (3, 1) => 3,
                    (3, 2) => 4,
                    (3, _) => 5 + ((x + z) % 15) as u16,
                    _ => 0,
                };
            }
        }
    }
    // Biome cells: the lowest two cell rows desert (2), the rest mountains (3).
    let biomes: Vec<i32> = (0..1024).map(|i| if i < 32 { 2 } else { 3 }).collect();
    let heights = pack_spanning(&[4u16; 256], 9);
    assert_eq!(heights.len(), 36);
    let sign = compound(vec![
        ("id", s("minecraft:sign")),
        ("x", Value::Int(4)),
        ("y", Value::Int(4)),
        ("z", Value::Int(4)),
        ("Text1", s(r#"{"text":"Old"}"#)),
        ("Text2", s(r#"{"text":""}"#)),
        ("Text3", s(r#"{"text":""}"#)),
        ("Text4", s(r#"{"text":""}"#)),
        ("Color", s("black")),
    ]);
    let stand = compound(vec![
        ("id", s("minecraft:armor_stand")),
        (
            "Pos",
            Value::List(vec![
                Value::Double(5.5),
                Value::Double(4.0),
                Value::Double(5.5),
            ]),
        ),
        (
            "Rotation",
            Value::List(vec![Value::Float(0.0), Value::Float(0.0)]),
        ),
    ]);
    chunk(
        2230,
        vec![
            ("xPos", Value::Int(0)),
            ("zPos", Value::Int(0)),
            ("Status", s("full")),
            ("isLightOn", Value::Byte(1)),
            (
                "Sections",
                Value::List(vec![
                    // A light-only section under the world, as the game saved.
                    compound(vec![
                        ("Y", Value::Byte(-1)),
                        ("SkyLight", Value::ByteArray(ByteArray::new(vec![0; 2048]))),
                    ]),
                    section(0, palette, Some(pack_spanning(&idx, 5)), true),
                ]),
            ),
            ("Biomes", Value::IntArray(IntArray::new(biomes))),
            (
                "Heightmaps",
                compound(vec![
                    (
                        "MOTION_BLOCKING",
                        Value::LongArray(LongArray::new(heights.clone())),
                    ),
                    ("OCEAN_FLOOR", Value::LongArray(LongArray::new(heights))),
                ]),
            ),
            ("TileEntities", Value::List(vec![sign])),
            ("Entities", Value::List(vec![stand])),
        ],
    )
}

/// 1.13.2: `postprocessed`, no `isLightOn`, 2D biomes, the old smooth stone slab.
fn chunk_1_13() -> Vec<u8> {
    let mut idx = vec![0u16; 4096];
    idx[(1 << 8) | (2 << 4) | 3] = 1;
    chunk(
        1631,
        vec![
            ("Status", s("postprocessed")),
            (
                "Sections",
                Value::List(vec![section(
                    0,
                    vec![
                        name("minecraft:air"),
                        named("minecraft:stone_slab", &[("type", "bottom")]),
                    ],
                    Some(pack_spanning(&idx, 4)),
                    true,
                )]),
            ),
            ("Biomes", Value::IntArray(IntArray::new(vec![12; 256]))),
        ],
    )
}

/// 1.16.5: unspanned packing, a filled cauldron and a chain, no biomes.
fn chunk_1_16() -> Vec<u8> {
    let palette = vec![
        name("minecraft:air"),
        named("minecraft:cauldron", &[("level", "2")]),
        named("minecraft:cauldron", &[("level", "0")]),
        named("minecraft:chain", &[("axis", "y")]),
    ];
    let mut idx = vec![0u16; 4096];
    idx[0] = 1;
    idx[1] = 2;
    idx[2] = 3;
    chunk(
        2586,
        vec![
            ("Status", s("full")),
            ("isLightOn", Value::Byte(1)),
            (
                "Sections",
                Value::List(vec![section(
                    0,
                    palette,
                    Some(crate::load::tests::pack(
                        &idx.clone().try_into().unwrap(),
                        4,
                    )),
                    false,
                )]),
            ),
        ],
    )
}

/// Before 1.13: numeric ids.
fn chunk_1_12() -> Vec<u8> {
    chunk(
        1343,
        vec![
            ("Status", s("postprocessed")),
            (
                "Sections",
                Value::List(vec![compound(vec![
                    ("Y", Value::Byte(0)),
                    ("Blocks", Value::ByteArray(ByteArray::new(vec![1; 4096]))),
                ])]),
            ),
        ],
    )
}

fn old_world(tag: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!("aktis-legacy-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    write_level_dat(
        &root,
        compound(vec![
            ("LevelName", s("Old")),
            ("DataVersion", Value::Int(2230)),
        ]),
    );
    let carved = chunk(
        2230,
        vec![("Status", s("carved")), ("Sections", Value::List(vec![]))],
    );
    write_region(
        &root.join("region"),
        0,
        0,
        &[
            ((0, 0), chunk_1_15()),
            ((1, 0), chunk_1_13()),
            ((2, 0), chunk_1_16()),
            ((3, 0), chunk_1_12()),
            ((0, 1), carved),
        ],
    );
    root
}

#[test]
fn old_chunks_load_under_todays_names() {
    let root = old_world("load");
    let world = World::open(&root).unwrap();
    let sel = Selection::new(IVec3::new(0, 0, 0), IVec3::new(63, 31, 31));
    let (grid, stats) = world.load(Dimension::Overworld, &sel, |_, _| {}).unwrap();
    assert_eq!(
        stats,
        LoadStats {
            loaded: 3,
            missing: 3,
            not_full: 1,
            failed: 1,
            unlit: 0
        }
    );
    let name = |p: IVec3| grid.state(p).name.clone();
    // 1.15: spanning data read right, renames applied.
    assert_eq!(name(IVec3::new(7, 1, 7)), "minecraft:stone");
    assert_eq!(name(IVec3::new(0, 3, 5)), "minecraft:short_grass");
    assert_eq!(name(IVec3::new(1, 3, 5)), "minecraft:dirt_path");
    let wall = grid.state(IVec3::new(2, 3, 5));
    assert_eq!(wall.name, "minecraft:cobblestone_wall");
    assert_eq!(
        (
            wall.properties["north"].as_str(),
            wall.properties["south"].as_str()
        ),
        ("low", "none")
    );
    assert_eq!(name(IVec3::new(9, 3, 4)), "minecraft:green_wool");
    assert_eq!(name(IVec3::new(9, 4, 4)), "minecraft:air");
    let biome = |p: IVec3| {
        grid.biome(p)
            .map(|b| grid.biome_map().biomes().name(b).to_owned())
    };
    assert_eq!(
        biome(IVec3::new(3, 2, 3)).as_deref(),
        Some("minecraft:desert")
    );
    assert_eq!(
        biome(IVec3::new(3, 12, 3)).as_deref(),
        Some("minecraft:windswept_hills")
    );
    assert_eq!(grid.light(IVec3::new(3, 8, 3)).block, 5);
    let sign = grid.block_entity(IVec3::new(4, 4, 4)).expect("old sign");
    assert_eq!(sign.id, "minecraft:sign");

    // 1.13: postprocessed counts as full, lit without isLightOn, 2D biomes.
    assert_eq!(name(IVec3::new(19, 1, 2)), "minecraft:smooth_stone_slab");
    assert_eq!(
        biome(IVec3::new(19, 1, 2)).as_deref(),
        Some("minecraft:snowy_plains")
    );
    assert!(grid.light_data().has_chunk(1, 0));

    // 1.16: unspanned, cauldrons and chains.
    let cauldron = grid.state(IVec3::new(32, 0, 0));
    assert_eq!(cauldron.name, "minecraft:water_cauldron");
    assert_eq!(cauldron.properties["level"], "2");
    let empty = grid.state(IVec3::new(33, 0, 0));
    assert_eq!(empty.name, "minecraft:cauldron");
    assert!(empty.properties.is_empty());
    assert_eq!(name(IVec3::new(34, 0, 0)), "minecraft:iron_chain");

    // Before 1.13: left out.
    assert_eq!(name(IVec3::new(48, 1, 0)), "minecraft:air");

    // Entities live in the chunks before 20w45a.
    let (entities, _) = world.load_entities(Dimension::Overworld, &sel).unwrap();
    assert_eq!(entities.len(), 1);
    assert!(matches!(entities[0].kind, EntityKind::ArmorStand(_)));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn old_heightmaps_give_far_columns() {
    let root = old_world("far");
    let world = World::open(&root).unwrap();
    let (mut states, mut biomes) = (BlockStates::default(), Biomes::default());
    let tile = world
        .load_map_region(Dimension::Overworld, (0, 0), 0, &mut states, &mut biomes)
        .unwrap();
    let col = tile.get(9, 4);
    assert_eq!(col.top, 3);
    assert_eq!(states.get(col.state).name, "minecraft:green_wool");
    assert_eq!(biomes.name(col.biome), "minecraft:desert");
    // The 1.13 chunk has no heightmaps: read from its blocks.
    let slab = tile.get(16 + 3, 2);
    assert_eq!(states.get(slab.state).name, "minecraft:smooth_stone_slab");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn both_packings_unpack_and_a_wrong_guess_falls_back() {
    let values: Vec<u16> = (0..4096).map(|i| (i * 7 % 20) as u16).collect();
    let spanning = pack_spanning(&values, 5);
    let packed = pack(&values, 5);
    assert_eq!(unpack_any(&spanning, 5, 4096, true).unwrap(), values);
    assert_eq!(unpack_any(&packed, 5, 4096, false).unwrap(), values);
    assert_eq!(
        unpack_any(&packed, 5, 4096, true).unwrap(),
        values,
        "length says packed"
    );
    assert!(unpack_any(&packed[1..], 5, 4096, true).is_none());
}

#[test]
fn renames_follow_the_data_version() {
    let r = |n: &str, dv: i32| rename(BlockState::new(n), dv).name;
    assert_eq!(
        r("minecraft:stone_slab", 1631),
        "minecraft:smooth_stone_slab"
    );
    assert_eq!(r("minecraft:stone_slab", 2230), "minecraft:stone_slab");
    assert_eq!(r("minecraft:wall_sign", 2230), "minecraft:oak_wall_sign");
    assert_eq!(r("minecraft:stone", 1631), "minecraft:stone");
    assert_eq!(biome_name(160), "minecraft:old_growth_spruce_taiga");
    assert_eq!(biome_name(999), "minecraft:plains");
}
