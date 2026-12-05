//! Structure files built by hand in the tests (no game files).

use std::io::Write;

use fastnbt::{ByteArray, IntArray, LongArray, Value};
use glam::IVec3;

use super::*;
use crate::BlockEntityKind;
use crate::block_entities::tests::{compound, s, sign_nbt};
use crate::text::plain_text;

fn ints(v: [i32; 3]) -> Value {
    Value::List(v.iter().map(|&i| Value::Int(i)).collect())
}

fn doubles(v: [f64; 3]) -> Value {
    Value::List(v.iter().map(|&d| Value::Double(d)).collect())
}

fn entry(name: &str, props: &[(&str, &str)]) -> Value {
    let mut fields = vec![("Name", s(name))];
    if !props.is_empty() {
        fields.push((
            "Properties",
            compound(props.iter().map(|&(k, v)| (k, s(v))).collect()),
        ));
    }
    compound(fields)
}

fn gzip(root: &Value) -> Vec<u8> {
    let raw = fastnbt::to_bytes(root).unwrap();
    let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    z.write_all(&raw).unwrap();
    z.finish().unwrap()
}

fn name_at(w: &StructureWorld, rel: IVec3) -> &str {
    &w.grid.state(ORIGIN + rel).name
}

/// An armor stand saved at world position `at`, with a passenger chicken 1 block above.
fn stand(at: [f64; 3]) -> Value {
    compound(vec![
        ("id", s("minecraft:armor_stand")),
        ("Pos", doubles(at)),
        (
            "Rotation",
            Value::List(vec![Value::Float(90.0), Value::Float(0.0)]),
        ),
        (
            "Passengers",
            Value::List(vec![compound(vec![
                ("id", s("minecraft:chicken")),
                ("Pos", doubles([at[0], at[1] + 1.0, at[2]])),
            ])]),
        ),
    ])
}

fn vanilla() -> Value {
    compound(vec![
        ("DataVersion", Value::Int(4440)),
        ("size", ints([3, 2, 2])),
        (
            "palette",
            Value::List(vec![
                entry("minecraft:stone", &[]),
                entry(
                    "minecraft:oak_stairs",
                    &[("facing", "east"), ("half", "bottom")],
                ),
                entry("minecraft:structure_void", &[]),
                entry("minecraft:oak_sign", &[("rotation", "0")]),
                entry("minecraft:air", &[]),
            ]),
        ),
        (
            "blocks",
            Value::List(vec![
                compound(vec![("pos", ints([0, 0, 0])), ("state", Value::Int(0))]),
                compound(vec![("pos", ints([2, 0, 1])), ("state", Value::Int(1))]),
                compound(vec![("pos", ints([1, 1, 1])), ("state", Value::Int(2))]),
                compound(vec![("pos", ints([0, 1, 0])), ("state", Value::Int(4))]),
                compound(vec![
                    ("pos", ints([1, 0, 0])),
                    ("state", Value::Int(3)),
                    // Structure files leave out x, y, z.
                    (
                        "nbt",
                        match sign_nbt(IVec3::ZERO, ["Hi", "", "", ""], "black", false) {
                            Value::Compound(mut m) => {
                                for k in ["x", "y", "z"] {
                                    m.remove(k);
                                }
                                Value::Compound(m)
                            }
                            _ => unreachable!(),
                        },
                    ),
                ]),
                // Outside the size: ignored.
                compound(vec![("pos", ints([5, 0, 0])), ("state", Value::Int(0))]),
            ]),
        ),
        (
            "entities",
            Value::List(vec![compound(vec![
                ("pos", doubles([1.5, 0.0, 1.5])),
                ("blockPos", ints([1, 0, 1])),
                ("nbt", stand([1000.5, 70.0, -2000.5])),
            ])]),
        ),
    ])
}

#[test]
fn a_vanilla_structure_stands_on_a_floor() {
    let w = build(
        &gzip(&vanilla()),
        Some("nbt"),
        "hut",
        StructureOptions::default(),
    )
    .unwrap();
    assert_eq!(w.info.format, StructureFormat::Vanilla);
    assert_eq!(w.info.size, IVec3::new(3, 2, 2));
    assert_eq!(
        (w.info.name.as_str(), w.info.data_version),
        ("hut", Some(4440))
    );
    assert_eq!(w.info.blocks, 3);
    assert_eq!(name_at(&w, IVec3::ZERO), "minecraft:stone");
    let stairs = w.grid.state(ORIGIN + IVec3::new(2, 0, 1));
    assert_eq!(stairs.name, "minecraft:oak_stairs");
    assert_eq!(stairs.properties["facing"], "east");
    assert_eq!(
        name_at(&w, IVec3::new(1, 1, 1)),
        "minecraft:air",
        "structure_void"
    );
    assert_eq!(
        w.bounds(),
        Selection::new(ORIGIN, ORIGIN + IVec3::new(2, 1, 1))
    );

    // The floor: one layer under the footprint, FLOOR_MARGIN wider on every side.
    let sel = *w.grid.selection();
    assert_eq!(sel.min, ORIGIN - IVec3::new(FLOOR_MARGIN, 1, FLOOR_MARGIN));
    assert_eq!(
        sel.max,
        ORIGIN + IVec3::new(2 + FLOOR_MARGIN, 1, 1 + FLOOR_MARGIN)
    );
    for p in [
        sel.min,
        IVec3::new(sel.max.x, sel.min.y, sel.max.z),
        ORIGIN - IVec3::Y,
    ] {
        assert_eq!(w.grid.state(p).name, FLOOR_BLOCK, "{p}");
    }
    assert_eq!(
        w.grid.state(ORIGIN + IVec3::new(-1, 0, 0)).name,
        "minecraft:air"
    );

    // The sign is moved to its block.
    let sign = w.grid.block_entity(ORIGIN + IVec3::X).expect("sign");
    let BlockEntityKind::Sign(sign) = &sign.kind else {
        panic!("{sign:?}")
    };
    assert_eq!(plain_text(&sign.front.lines[0]), "Hi");

    // The stand and its passenger keep their offset, relative to the structure.
    let mut ids: Vec<(&str, glam::DVec3)> =
        w.entities.iter().map(|e| (e.id.as_str(), e.pos)).collect();
    ids.sort_by(|a, b| a.0.cmp(b.0));
    let at = ORIGIN.as_dvec3() + glam::DVec3::new(1.5, 0.0, 1.5);
    assert_eq!(
        ids,
        [
            ("minecraft:armor_stand", at),
            ("minecraft:chicken", at + glam::DVec3::Y)
        ]
    );

    // Without the floor the grid is the structure's box.
    let bare = build(
        &gzip(&vanilla()),
        Some("nbt"),
        "hut",
        StructureOptions { floor: false },
    )
    .unwrap();
    assert_eq!(*bare.grid.selection(), bare.bounds());
    assert!(
        bare.grid
            .states()
            .id(&BlockState::new(FLOOR_BLOCK).with("snowy", "false"))
            .is_none()
    );
}

#[test]
fn a_vanilla_structure_with_several_palettes_uses_the_first() {
    let Value::Compound(mut m) = vanilla() else {
        unreachable!()
    };
    let palette = m.remove("palette").unwrap();
    let Value::List(mut other) = palette.clone() else {
        unreachable!()
    };
    other[0] = entry("minecraft:mossy_cobblestone", &[]);
    m.insert(
        "palettes".into(),
        Value::List(vec![palette, Value::List(other)]),
    );
    let w = build(
        &gzip(&Value::Compound(m)),
        Some("nbt"),
        "x",
        StructureOptions::default(),
    )
    .unwrap();
    assert_eq!(name_at(&w, IVec3::ZERO), "minecraft:stone");
}

/// Sponge block data: unsigned varints.
fn varints(values: &[u32]) -> Value {
    let mut out = Vec::new();
    for &v in values {
        let mut v = v;
        loop {
            let b = (v & 0x7F) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b as i8);
                break;
            }
            out.push((b | 0x80) as i8);
        }
    }
    Value::ByteArray(ByteArray::new(out))
}

/// A 2×2×3 (W×H×L) schematic: index `x + z·W + y·W·L`. 140 palette entries so high
/// indices take two bytes.
fn sponge(version: i32) -> Value {
    let (w, h, l) = (2usize, 2usize, 3usize);
    let mut palette = vec![("minecraft:air".to_owned(), 0)];
    for i in 1..140 {
        palette.push((format!("minecraft:wool_{i}"), i));
    }
    palette[1].0 = "minecraft:oak_log[axis=x]".to_owned();
    palette[139].0 = "glass".to_owned();
    let mut data = vec![0u32; w * h * l];
    data[0] = 1; // (0, 0, 0)
    data[1 + 2 * w + w * l] = 139; // (1, 1, 2)
    let palette = compound(
        palette
            .iter()
            .map(|(n, i)| (n.as_str(), Value::Int(*i)))
            .collect(),
    );
    let sign = match sign_nbt(IVec3::ZERO, ["Sponge", "", "", ""], "black", false) {
        Value::Compound(mut m) => {
            m.remove("id");
            Value::Compound(m)
        }
        _ => unreachable!(),
    };
    let block_entity = |pos: [i32; 3]| {
        let mut fields = vec![
            ("Pos", Value::IntArray(IntArray::new(pos.to_vec()))),
            ("Id", s("minecraft:sign")),
        ];
        if version == 3 {
            fields.push(("Data", sign.clone()));
            compound(fields)
        } else {
            let Value::Compound(mut m) = sign.clone() else {
                unreachable!()
            };
            for (k, v) in fields {
                m.insert(k.into(), v);
            }
            Value::Compound(m)
        }
    };
    let entity = {
        let data = stand([5.0, 5.0, 5.0]);
        let mut fields = vec![
            ("Pos", doubles([0.5, 1.0, 2.5])),
            ("Id", s("minecraft:armor_stand")),
        ];
        if version == 3 {
            fields.push(("Data", data));
            compound(fields)
        } else {
            let Value::Compound(mut m) = data else {
                unreachable!()
            };
            for (k, v) in fields {
                m.insert(k.into(), v);
            }
            Value::Compound(m)
        }
    };
    let blocks = vec![
        ("Palette", palette),
        ("PaletteMax", Value::Int(140)),
        (
            if version == 3 { "Data" } else { "BlockData" },
            varints(&data),
        ),
        (
            if version == 1 {
                "TileEntities"
            } else {
                "BlockEntities"
            },
            Value::List(vec![block_entity([1, 0, 0])]),
        ),
    ];
    let mut top = vec![
        ("Version", Value::Int(version)),
        ("DataVersion", Value::Int(3955)),
        ("Width", Value::Short(w as i16)),
        ("Height", Value::Short(h as i16)),
        ("Length", Value::Short(l as i16)),
        ("Offset", Value::IntArray(IntArray::new(vec![100, -5, 7]))),
    ];
    if version >= 2 {
        top.push(("Entities", Value::List(vec![entity])));
    }
    if version == 3 {
        top.push(("Blocks", compound(blocks)));
        compound(vec![("Schematic", compound(top))])
    } else {
        top.extend(blocks);
        compound(top)
    }
}

#[test]
fn sponge_schematics_of_every_version_read_the_same() {
    for version in 1..=3 {
        let w = build(
            &gzip(&sponge(version)),
            Some("schem"),
            "s",
            StructureOptions::default(),
        )
        .unwrap_or_else(|e| panic!("v{version}: {e}"));
        assert_eq!(w.info.format, StructureFormat::Sponge(version as u8));
        assert_eq!(w.info.size, IVec3::new(2, 2, 3), "v{version}");
        assert_eq!(w.info.blocks, 2, "v{version}");
        let log = w.grid.state(ORIGIN);
        assert_eq!(
            (log.name.as_str(), log.properties["axis"].as_str()),
            ("minecraft:oak_log", "x")
        );
        assert_eq!(
            name_at(&w, IVec3::new(1, 1, 2)),
            "minecraft:glass",
            "v{version}"
        );
        let sign = w.grid.block_entity(ORIGIN + IVec3::X).expect("sign");
        assert!(matches!(sign.kind, BlockEntityKind::Sign(_)), "v{version}");
        let stands = w
            .entities
            .iter()
            .filter(|e| e.id == "minecraft:armor_stand")
            .count();
        assert_eq!(stands, usize::from(version >= 2), "v{version}");
        if version >= 2 {
            // v2 writers overwrite only the stand's Pos: its passenger, left 3 blocks up
            // in the old world's coordinates, is put back on it.
            let stand = ORIGIN.as_dvec3() + glam::DVec3::new(0.5, 1.0, 2.5);
            let chicken = w
                .entities
                .iter()
                .find(|e| e.id == "minecraft:chicken")
                .unwrap();
            assert!(
                chicken.pos.distance(stand) <= 1.0,
                "v{version}: {}",
                chicken.pos
            );
            let s = w
                .entities
                .iter()
                .find(|e| e.id == "minecraft:armor_stand")
                .unwrap();
            assert_eq!(s.pos, stand, "v{version}");
        }
    }
    let mut future = sponge(2);
    if let Value::Compound(m) = &mut future {
        m.insert("Version".into(), Value::Int(4));
    }
    assert!(matches!(
        build(
            &gzip(&future),
            Some("schem"),
            "s",
            StructureOptions::default()
        ),
        Err(StructureError::Unsupported(_))
    ));
}

/// Packs indices tightly (values may span two longs), as Litematica does.
fn tight(values: &[u32], bits: usize) -> Value {
    let mut longs = vec![0u64; (values.len() * bits).div_ceil(64)];
    for (i, &v) in values.iter().enumerate() {
        let bit = i * bits;
        let (word, off) = (bit / 64, bit % 64);
        longs[word] |= u64::from(v) << off;
        if off + bits > 64 {
            longs[word + 1] |= u64::from(v) >> (64 - off);
        }
    }
    Value::LongArray(LongArray::new(
        longs.into_iter().map(|l| l as i64).collect(),
    ))
}

fn xyz_value(v: [i32; 3]) -> Value {
    compound(vec![
        ("x", Value::Int(v[0])),
        ("y", Value::Int(v[1])),
        ("z", Value::Int(v[2])),
    ])
}

fn litematic() -> Value {
    // Region A: 5×3×5 at (0, 0, 0); 5 palette entries → 3 bits, 75 blocks, so values span
    // longs. Stone at (4, 2, 4) and a sign at (1, 0, 0).
    let mut a = vec![0u32; 75];
    let idx = |x: usize, y: usize, z: usize| y * 25 + z * 5 + x;
    a[idx(4, 2, 4)] = 1;
    a[idx(0, 0, 0)] = 4;
    a[idx(1, 0, 0)] = 3;
    let region_a = compound(vec![
        ("Position", xyz_value([0, 0, 0])),
        ("Size", xyz_value([5, 3, 5])),
        (
            "BlockStatePalette",
            Value::List(vec![
                entry("minecraft:air", &[]),
                entry("minecraft:stone", &[]),
                entry("minecraft:dirt", &[]),
                entry("minecraft:oak_sign", &[]),
                entry("minecraft:glowstone", &[]),
            ]),
        ),
        ("BlockStates", tight(&a, 3)),
        (
            "TileEntities",
            Value::List(vec![sign_nbt(
                IVec3::new(1, 0, 0),
                ["Lite", "", "", ""],
                "black",
                false,
            )]),
        ),
        (
            "Entities",
            Value::List(vec![compound(vec![
                ("id", s("minecraft:armor_stand")),
                ("Pos", doubles([2.5, 0.0, 2.5])),
            ])]),
        ),
    ]);
    // Region B: size (−2, 1, −2) at (−1, 0, −1) → blocks −2..=−1 on x and z.
    let region_b = compound(vec![
        ("Position", xyz_value([-1, 0, -1])),
        ("Size", xyz_value([-2, 1, -2])),
        (
            "BlockStatePalette",
            Value::List(vec![
                entry("minecraft:air", &[]),
                entry("minecraft:gold_block", &[]),
            ]),
        ),
        ("BlockStates", tight(&[0, 0, 0, 1], 2)),
    ]);
    compound(vec![
        ("Version", Value::Int(6)),
        ("MinecraftDataVersion", Value::Int(4189)),
        ("Metadata", compound(vec![("Name", s("Lamp post"))])),
        ("Regions", compound(vec![("a", region_a), ("b", region_b)])),
    ])
}

#[test]
fn litematica_regions_land_where_they_were() {
    let w = build(
        &gzip(&litematic()),
        Some("litematic"),
        "file",
        StructureOptions::default(),
    )
    .unwrap();
    assert_eq!(w.info.format, StructureFormat::Litematica);
    assert_eq!(w.info.name, "Lamp post");
    assert_eq!(w.info.data_version, Some(4189));
    // Both regions together: x and z from −2 to 4.
    assert_eq!(w.info.size, IVec3::new(7, 3, 7));
    let at = |p: IVec3| name_at(&w, p + IVec3::new(2, 0, 2));
    assert_eq!(at(IVec3::new(4, 2, 4)), "minecraft:stone");
    assert_eq!(at(IVec3::ZERO), "minecraft:glowstone");
    assert_eq!(at(IVec3::new(-1, 0, -1)), "minecraft:gold_block");
    assert_eq!(at(IVec3::new(-2, 0, -2)), "minecraft:air");
    assert_eq!(w.info.blocks, 4);
    assert!(w.grid.block_entity(ORIGIN + IVec3::new(3, 0, 2)).is_some());
    let stand = &w.entities[0];
    assert_eq!(
        stand.pos,
        ORIGIN.as_dvec3() + glam::DVec3::new(4.5, 0.0, 4.5)
    );

    // The contents decide when the extension doesn't.
    let by_contents = build(
        &gzip(&litematic()),
        None,
        "file",
        StructureOptions::default(),
    );
    assert_eq!(
        by_contents.unwrap().info.format,
        StructureFormat::Litematica
    );
    let plain = fastnbt::to_bytes(&vanilla()).unwrap();
    assert_eq!(
        build(&plain, Some("dat"), "x", StructureOptions::default())
            .unwrap()
            .info
            .format,
        StructureFormat::Vanilla
    );
}

#[test]
fn light_falls_from_the_sky_and_spreads_from_lamps() {
    // A 5×4×5 box: a stone roof at y 3 over x, z 0..=2, a torch under it at (1, 0, 1), a
    // glass block at (4, 3, 4).
    let mut blocks = Vec::new();
    for x in 0..3 {
        for z in 0..3 {
            blocks.push(compound(vec![
                ("pos", ints([x, 3, z])),
                ("state", Value::Int(0)),
            ]));
        }
    }
    blocks.push(compound(vec![
        ("pos", ints([1, 0, 1])),
        ("state", Value::Int(1)),
    ]));
    blocks.push(compound(vec![
        ("pos", ints([4, 3, 4])),
        ("state", Value::Int(2)),
    ]));
    blocks.push(compound(vec![
        ("pos", ints([3, 0, 1])),
        ("state", Value::Int(0)),
    ]));
    let root = compound(vec![
        ("size", ints([5, 4, 5])),
        (
            "palette",
            Value::List(vec![
                entry("minecraft:stone", &[]),
                entry("minecraft:torch", &[]),
                entry("minecraft:glass", &[]),
            ]),
        ),
        ("blocks", Value::List(blocks)),
    ]);
    let w = build(&gzip(&root), Some("nbt"), "x", StructureOptions::default()).unwrap();
    let light = |x, y, z| w.grid.light(ORIGIN + IVec3::new(x, y, z));
    // Sky: dark under the roof, open beside it and under glass, dark under the floor.
    assert_eq!(light(1, 1, 1).sky, 0);
    assert_eq!(light(4, 0, 0).sky, 15);
    assert_eq!(light(4, 0, 4).sky, 15, "glass lets the sky through");
    assert_eq!(light(1, 3, 1).sky, 0, "the roof block itself");
    assert_eq!(light(1, 4, 1).sky, 15, "above the box");
    assert_eq!(
        w.grid.light(ORIGIN - IVec3::new(0, 2, 0)).sky,
        0,
        "under the floor"
    );
    // Block light: 14 at the torch, 1 less per step, not into stone, around it.
    assert_eq!(light(1, 0, 1).block, 14);
    assert_eq!(light(2, 0, 1).block, 13);
    assert_eq!(light(1, 2, 1).block, 12);
    assert_eq!(light(1, 3, 1).block, 0, "stone stays dark");
    assert_eq!(light(3, 0, 1).block, 0, "stone stays dark");
    // Around the stone block (5 steps), not through it (2).
    assert_eq!(light(4, 0, 1).block, 9);
    assert_eq!(
        w.grid.light(ORIGIN + IVec3::new(1, -1, 1)).block,
        0,
        "the floor"
    );
}

#[test]
fn files_are_read_by_path_and_extension() {
    let dir = std::env::temp_dir().join(format!("aktis-structure-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("tower.SCHEM");
    std::fs::write(&path, gzip(&sponge(2))).unwrap();
    assert!(is_structure_file(&path));
    assert!(!is_structure_file(&dir.join("level.dat")));
    let w = load_structure(&path, StructureOptions::default()).unwrap();
    assert_eq!(
        (w.info.name.as_str(), w.info.format),
        ("tower", StructureFormat::Sponge(2))
    );
    std::fs::write(&path, b"not nbt at all").unwrap();
    assert!(load_structure(&path, StructureOptions::default()).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn solid_guesses() {
    for (name, solid) in [
        ("stone", true),
        ("crimson_stem", true),
        ("bookshelf", true),
        ("oak_log", true),
        ("glass", false),
        ("oak_leaves", false),
        ("oak_slab", false),
        ("torch", false),
        ("water", false),
        ("poppy", false),
        ("pumpkin_stem", false),
    ] {
        let state = BlockState::new(format!("minecraft:{name}"));
        assert_eq!(light::blocks_light(&state), solid, "{name}");
    }
}
