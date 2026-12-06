//! Oversized chunks (M18 task 8): handmade region stubs with the `0x80` bit and `.mcc` files
//! in each compression, read by the block loader, far terrain, the map and entities.

use std::io::{Seek, SeekFrom};

use fastnbt::Value;
use glam::IVec3;

use super::*;
use crate::level::tests::{compound, write_level_dat};
use crate::load::tests::{chunk, s, section, write_region};
use crate::{Biomes, BlockStates, Dimension, Selection, World};

const SECTOR: u64 = 4096;

/// Adds a one-sector stub for chunk `(cx, cz)` to the region file at `path`: length 1, then
/// the compression byte `scheme` (with `0x80` set for an external chunk).
fn add_stub(path: &Path, cx: i32, cz: i32, scheme: u8) {
    let mut f = File::options().read(true).write(true).open(path).unwrap();
    let end = f.seek(SeekFrom::End(0)).unwrap();
    let sector = end.div_ceil(SECTOR);
    let mut stub = vec![0u8; SECTOR as usize];
    stub[..5].copy_from_slice(&[0, 0, 0, 1, scheme]);
    f.seek(SeekFrom::Start(sector * SECTOR)).unwrap();
    f.write_all(&stub).unwrap();
    let header = 4 * (cx.rem_euclid(32) + cz.rem_euclid(32) * 32) as u64;
    f.seek(SeekFrom::Start(header)).unwrap();
    let at = sector as u32;
    f.write_all(&[(at >> 16) as u8, (at >> 8) as u8, at as u8, 1])
        .unwrap();
}

fn zlib(data: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    e.write_all(data).unwrap();
    e.finish().unwrap()
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    e.write_all(data).unwrap();
    e.finish().unwrap()
}

/// A full chunk whose bottom section is all `block`.
fn solid(block: &str) -> Vec<u8> {
    let palette = Value::List(vec![compound(vec![("Name", s(block))])]);
    chunk("minecraft:full", vec![section(0, palette, None)])
}

/// A world whose region r.0.0 holds:
/// - (0,0): stone, in the region as usual;
/// - (1,0): gold, external zlib; (2,0): diamond, external gzip; (3,0): emerald, external
///   uncompressed;
/// - (4,0): external with no `.mcc` file; (5,0): external with the custom compression (127).
///
/// Entities: (1,0) has one armor stand in an external zlib entity file.
fn big_world(tag: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!("aktis-mcc-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    write_level_dat(
        &root,
        compound(vec![
            ("LevelName", s("Big")),
            ("DataVersion", Value::Int(5023)),
        ]),
    );
    let dir = root.join("region");
    write_region(&dir, 0, 0, &[((0, 0), solid("minecraft:stone"))]);
    let mca = dir.join("r.0.0.mca");
    for (cx, scheme) in [(1, 0x82), (2, 0x81), (3, 0x83), (4, 0x82), (5, 0xFF)] {
        add_stub(&mca, cx, 0, scheme);
    }
    std::fs::write(dir.join("c.1.0.mcc"), zlib(&solid("minecraft:gold_block"))).unwrap();
    std::fs::write(
        dir.join("c.2.0.mcc"),
        gzip(&solid("minecraft:diamond_block")),
    )
    .unwrap();
    std::fs::write(dir.join("c.3.0.mcc"), solid("minecraft:emerald_block")).unwrap();
    std::fs::write(dir.join("c.5.0.mcc"), b"custom").unwrap();

    let stand = compound(vec![
        ("id", s("minecraft:armor_stand")),
        (
            "Pos",
            Value::List(vec![
                Value::Double(20.5),
                Value::Double(1.0),
                Value::Double(4.5),
            ]),
        ),
        (
            "Rotation",
            Value::List(vec![Value::Float(0.0), Value::Float(0.0)]),
        ),
    ]);
    let entities = fastnbt::to_bytes(&compound(vec![
        ("DataVersion", Value::Int(5023)),
        ("Entities", Value::List(vec![stand])),
    ]))
    .unwrap();
    let edir = root.join("entities");
    write_region(&edir, 0, 0, &[]);
    add_stub(&edir.join("r.0.0.mca"), 1, 0, 0x82);
    std::fs::write(edir.join("c.1.0.mcc"), zlib(&entities)).unwrap();
    root
}

#[test]
fn each_compression_decompresses() {
    let data = b"chunk bytes".to_vec();
    assert_eq!(decompress(&gzip(&data), 1).unwrap(), data);
    assert_eq!(decompress(&zlib(&data), 2).unwrap(), data);
    assert_eq!(decompress(&data, 3).unwrap(), data);
    assert!(decompress(&data, 127).unwrap_err().contains("127"));
}

#[test]
fn external_chunks_are_read_from_mcc_files() {
    let root = big_world("read");
    let dir = root.join("region");
    let mut region =
        fastanvil::Region::from_stream(File::open(dir.join("r.0.0.mca")).unwrap()).unwrap();
    let mut nbt = |cx| {
        let bytes = read_chunk(&mut region, &dir, cx, 0).unwrap().unwrap();
        fastnbt::from_bytes::<Value>(&bytes).unwrap()
    };
    let want = |block| fastnbt::from_bytes::<Value>(&solid(block)).unwrap();
    assert_eq!(nbt(0), want("minecraft:stone"));
    assert_eq!(nbt(1), want("minecraft:gold_block"));
    assert_eq!(nbt(3), want("minecraft:emerald_block"));
    assert!(
        read_chunk(&mut region, &dir, 4, 0)
            .unwrap_err()
            .contains("c.4.0.mcc")
    );
    assert!(
        read_chunk(&mut region, &dir, 5, 0)
            .unwrap_err()
            .contains("unknown compression 127")
    );
    assert_eq!(read_chunk(&mut region, &dir, 6, 0).unwrap(), None);
}

#[test]
fn every_reader_sees_external_chunks() {
    let root = big_world("readers");
    let world = World::open(&root).unwrap();

    let sel = Selection::new(IVec3::new(0, 0, 0), IVec3::new(95, 15, 15));
    let (grid, stats) = world.load(Dimension::Overworld, &sel, |_, _| {}).unwrap();
    assert_eq!((stats.loaded, stats.failed), (4, 2));
    let name = |x: i32| grid.state(IVec3::new(x, 3, 3)).name.clone();
    assert_eq!(name(3), "minecraft:stone");
    assert_eq!(name(19), "minecraft:gold_block");
    assert_eq!(name(35), "minecraft:diamond_block");
    assert_eq!(name(51), "minecraft:emerald_block");

    let (mut states, mut biomes) = (BlockStates::default(), Biomes::default());
    let map = world
        .load_map_region(Dimension::Overworld, (0, 0), 0, &mut states, &mut biomes)
        .unwrap();
    assert_eq!((map.stats.loaded, map.stats.failed), (4, 2));
    assert_eq!(map.stats.missing, 1024 - 6);

    // Far terrain: centre (2,0), no detail area, radius 3 covers chunks 0..=5 of row 0.
    let area = crate::lod::FarArea {
        center: (2, 0),
        detail_radius: -1,
        far_radius: 3,
    };
    let (_, far) = world
        .load_far(
            Dimension::Overworld,
            &area,
            &mut states,
            &mut biomes,
            |_, _| {},
        )
        .unwrap();
    assert_eq!((far.loaded, far.failed), (4, 2));

    let (entities, estats) = world.load_entities(Dimension::Overworld, &sel).unwrap();
    assert_eq!((entities.len(), estats.failed_chunks), (1, 0));
}
