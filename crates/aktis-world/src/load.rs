//! Reading chunks from region files into a [`BlockGrid`].
//!
//! Chunk format handled (1.18+ with 26.x palettes):
//! `{Status, sections: [{Y, block_states: {palette, data}}]}`. Palette entries may be a plain
//! string id, `{"": id}` (a string wrapped inside a mixed list), `{id, properties}` (26.x) or
//! `{Name, Properties}` (before 26.x).

use std::collections::BTreeMap;
use std::fs::File;
use std::path::Path;

use glam::IVec3;
use serde::Deserialize;

use crate::{BlockGrid, BlockId, BlockState, Section, Selection, WorldError};

/// What happened to the chunks of a selection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LoadStats {
    /// Chunks decoded into the grid.
    pub loaded: usize,
    /// Chunks that don't exist (no region file or no entry).
    pub missing: usize,
    /// Chunks skipped because they aren't fully generated.
    pub not_full: usize,
    /// Chunks that failed to read or decode (logged).
    pub failed: usize,
    /// Loaded chunks saved without light (`isLightOn` missing or 0): they use
    /// [`Light::FALLBACK`](crate::Light::FALLBACK).
    pub unlit: usize,
}

pub(crate) fn load(
    region_dir: &Path,
    selection: &Selection,
    mut progress: impl FnMut(usize, usize),
) -> Result<(BlockGrid, LoadStats), WorldError> {
    // Group chunks by region file so each file is opened once.
    let mut by_region: BTreeMap<(i32, i32), Vec<(i32, i32)>> = BTreeMap::new();
    for (cx, cz) in selection.chunks() {
        by_region
            .entry((cx.div_euclid(32), cz.div_euclid(32)))
            .or_default()
            .push((cx, cz));
    }
    let total = by_region.values().map(Vec::len).sum();
    let mut done = 0;
    let mut grid = BlockGrid::new(*selection);
    let mut stats = LoadStats::default();

    for ((rx, rz), chunks) in by_region {
        let path = region_dir.join(format!("r.{rx}.{rz}.mca"));
        let mut region = match File::open(&path) {
            Ok(f) => match fastanvil::Region::from_stream(f) {
                Ok(r) => Some(r),
                Err(e) => {
                    log::warn!("{}: {e}", path.display());
                    None
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        for (cx, cz) in chunks {
            let local = (cx.rem_euclid(32) as usize, cz.rem_euclid(32) as usize);
            let data = match region.as_mut().map(|r| r.read_chunk(local.0, local.1)) {
                None => {
                    // No region file (or unreadable header): count as missing / failed.
                    if path.is_file() {
                        stats.failed += 1;
                    } else {
                        stats.missing += 1;
                    }
                    None
                }
                Some(Ok(None)) => {
                    stats.missing += 1;
                    None
                }
                Some(Ok(Some(bytes))) => Some(bytes),
                Some(Err(e)) => {
                    log::warn!("chunk {cx},{cz} in {}: {e}", path.display());
                    stats.failed += 1;
                    None
                }
            };
            if let Some(bytes) = data {
                match decode_chunk(&bytes, cx, cz, &mut grid) {
                    Ok(true) => {
                        stats.loaded += 1;
                        if !grid.light_data().has_chunk(cx, cz) {
                            stats.unlit += 1;
                        }
                    }
                    Ok(false) => stats.not_full += 1,
                    Err(DecodeError::Fatal(e)) => return Err(e),
                    Err(DecodeError::Chunk(msg)) => {
                        log::warn!("chunk {cx},{cz}: {msg}");
                        stats.failed += 1;
                    }
                }
            }
            done += 1;
            progress(done, total);
        }
    }
    let (block_arrays, sky_arrays) = grid.light_data().array_count();
    log::info!(
        "loaded {} chunks ({} missing, {} not fully generated, {} failed, {} without light), {} sections, {} block states, light arrays {block_arrays} block / {sky_arrays} sky",
        stats.loaded,
        stats.missing,
        stats.not_full,
        stats.failed,
        stats.unlit,
        grid.section_count(),
        grid.states().len()
    );
    Ok((grid, stats))
}

enum DecodeError {
    /// Stops the whole load (e.g. block-state table full).
    Fatal(WorldError),
    /// Skips this chunk.
    Chunk(String),
}

/// Decodes one chunk into `grid`. Returns `Ok(false)` if the chunk isn't fully generated.
fn decode_chunk(bytes: &[u8], cx: i32, cz: i32, grid: &mut BlockGrid) -> Result<bool, DecodeError> {
    let chunk: RawChunk =
        fastnbt::from_bytes(bytes).map_err(|e| DecodeError::Chunk(format!("bad NBT: {e}")))?;
    if chunk.status.as_deref() != Some("minecraft:full") {
        return Ok(false);
    }
    let sel = *grid.selection();
    // Light of every section (a missing sky array looks upwards, past the selection).
    if chunk.is_light_on.unwrap_or(0) != 0 {
        let mut light = crate::light::ChunkLight::default();
        for sec in &chunk.sections {
            let has_blocks = sec.block_states.as_ref().is_some_and(|bs| {
                bs.palette.iter().any(|e| {
                    !matches!(
                        e.name(),
                        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                    )
                })
            });
            if has_blocks {
                light.non_air.insert(i32::from(sec.y));
            }
            let read = |a: &Option<fastnbt::ByteArray>, what: &str| {
                let a = a.as_ref()?;
                let n = crate::light::Nibbles::from_bytes(a);
                if n.is_none() {
                    log::warn!(
                        "chunk {cx},{cz} section {}: {what} has {} bytes",
                        sec.y,
                        a.len()
                    );
                }
                n
            };
            let s = crate::SectionLight {
                block: read(&sec.block_light, "BlockLight"),
                sky: read(&sec.sky_light, "SkyLight"),
            };
            if s.block.is_some() || s.sky.is_some() {
                light.sections.insert(i32::from(sec.y), s);
            }
        }
        grid.light_data_mut().insert_chunk(cx, cz, light);
    }
    for sec in chunk.sections {
        let key = IVec3::new(cx, i32::from(sec.y), cz);
        let (lo, hi) = (key.y * 16, key.y * 16 + 15);
        if hi < sel.min.y || lo > sel.max.y {
            continue;
        }
        let Some(bs) = sec.block_states else { continue };
        if bs.palette.is_empty() {
            continue;
        }
        let ids: Vec<BlockId> = bs
            .palette
            .into_iter()
            .map(|e| grid.states_mut().intern(e.into_state()))
            .collect::<Result<_, _>>()
            .map_err(DecodeError::Fatal)?;
        let section = if ids.len() == 1 {
            Section::Uniform(ids[0])
        } else {
            let data = bs
                .data
                .ok_or_else(|| DecodeError::Chunk(format!("section {} has no data", sec.y)))?;
            let indices = unpack(&data, ids.len())
                .ok_or_else(|| DecodeError::Chunk(format!("section {} data malformed", sec.y)))?;
            let mut out = Box::new([0; 4096]);
            for (o, &i) in out.iter_mut().zip(indices.iter()) {
                *o = *ids.get(usize::from(i)).ok_or_else(|| {
                    DecodeError::Chunk(format!("section {} index {i} out of palette", sec.y))
                })?;
            }
            Section::Dense(out).compact()
        };
        grid.insert_section(key, section);
    }
    Ok(true)
}

/// Unpacks 4096 palette indices. Bits per entry = max(4, ⌈log2(palette_len)⌉); entries don't
/// span longs (1.16+ layout). Returns `None` if `data` has the wrong length.
fn unpack(data: &[i64], palette_len: usize) -> Option<Box<[u16; 4096]>> {
    let bits = (usize::BITS - (palette_len - 1).leading_zeros()).max(4) as usize;
    let per_long = 64 / bits;
    if data.len() != 4096usize.div_ceil(per_long) {
        return None;
    }
    let mask = (1u64 << bits) - 1;
    let mut out = Box::new([0u16; 4096]);
    for (i, o) in out.iter_mut().enumerate() {
        let word = data[i / per_long] as u64;
        *o = ((word >> ((i % per_long) * bits)) & mask) as u16;
    }
    Some(out)
}

#[derive(Deserialize)]
struct RawChunk {
    #[serde(rename = "Status")]
    status: Option<String>,
    #[serde(rename = "isLightOn")]
    is_light_on: Option<i8>,
    #[serde(default)]
    sections: Vec<RawSection>,
}

#[derive(Deserialize)]
struct RawSection {
    #[serde(rename = "Y")]
    y: i8,
    block_states: Option<RawBlockStates>,
    #[serde(rename = "BlockLight")]
    block_light: Option<fastnbt::ByteArray>,
    #[serde(rename = "SkyLight")]
    sky_light: Option<fastnbt::ByteArray>,
}

#[derive(Deserialize)]
struct RawBlockStates {
    palette: Vec<PaletteEntry>,
    data: Option<fastnbt::LongArray>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum PaletteEntry {
    /// `"minecraft:stone"` (list of strings).
    Id(String),
    /// `{"": "minecraft:stone"}` (string wrapped in a mixed list).
    Wrapped {
        #[serde(rename = "")]
        id: String,
    },
    /// `{id, properties}` (26.x).
    New {
        id: String,
        #[serde(default)]
        properties: BTreeMap<String, String>,
    },
    /// `{Name, Properties}` (before 26.x).
    Old {
        #[serde(rename = "Name")]
        name: String,
        #[serde(rename = "Properties", default)]
        properties: BTreeMap<String, String>,
    },
}

impl PaletteEntry {
    fn name(&self) -> &str {
        match self {
            Self::Id(id) | Self::Wrapped { id } | Self::New { id, .. } => id,
            Self::Old { name, .. } => name,
        }
    }

    fn into_state(self) -> BlockState {
        let (name, properties) = match self {
            Self::Id(id) | Self::Wrapped { id } => (id, BTreeMap::new()),
            Self::New { id, properties } => (id, properties),
            Self::Old { name, properties } => (name, properties),
        };
        BlockState { name, properties }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::level::tests::{compound, write_level_dat};
    use crate::{AIR, Dimension, Light, World};
    use fastnbt::{LongArray, Value};

    /// Packs palette indices the way the game does (no spanning).
    pub(crate) fn pack(indices: &[u16; 4096], palette_len: usize) -> Vec<i64> {
        let bits = (usize::BITS - (palette_len - 1).leading_zeros()).max(4) as usize;
        let per_long = 64 / bits;
        let mut out = vec![0u64; 4096usize.div_ceil(per_long)];
        for (i, &v) in indices.iter().enumerate() {
            out[i / per_long] |= u64::from(v) << ((i % per_long) * bits);
        }
        out.into_iter().map(|w| w as i64).collect()
    }

    fn s(v: &str) -> Value {
        Value::String(v.into())
    }

    fn section(y: i8, palette: Value, data: Option<Vec<i64>>) -> Value {
        let mut bs = vec![("palette", palette)];
        if let Some(d) = data {
            bs.push(("data", Value::LongArray(LongArray::new(d))));
        }
        compound(vec![("Y", Value::Byte(y)), ("block_states", compound(bs))])
    }

    fn chunk(status: &str, sections: Vec<Value>) -> Vec<u8> {
        fastnbt::to_bytes(&compound(vec![
            ("Status", s(status)),
            ("DataVersion", Value::Int(5023)),
            ("sections", Value::List(sections)),
        ]))
        .unwrap()
    }

    /// A chunk saved with light (`isLightOn: 1b`).
    fn lit_chunk(status: &str, sections: Vec<Value>) -> Vec<u8> {
        fastnbt::to_bytes(&compound(vec![
            ("Status", s(status)),
            ("DataVersion", Value::Int(5023)),
            ("isLightOn", Value::Byte(1)),
            ("sections", Value::List(sections)),
        ]))
        .unwrap()
    }

    /// Adds `BlockLight` / `SkyLight` arrays to a section compound.
    fn with_light(section: Value, block: Option<Vec<i8>>, sky: Option<Vec<i8>>) -> Value {
        let Value::Compound(mut c) = section else {
            unreachable!()
        };
        if let Some(b) = block {
            c.insert(
                "BlockLight".into(),
                Value::ByteArray(fastnbt::ByteArray::new(b)),
            );
        }
        if let Some(b) = sky {
            c.insert(
                "SkyLight".into(),
                Value::ByteArray(fastnbt::ByteArray::new(b)),
            );
        }
        Value::Compound(c)
    }

    /// A saved light array from 4096 values (index `y·256 + z·16 + x`, even = low nibble).
    fn light_bytes(values: impl Fn(usize, usize, usize) -> u8) -> Vec<i8> {
        let mut out = vec![0u8; 2048];
        for y in 0..16 {
            for z in 0..16 {
                for x in 0..16 {
                    let i = (y << 8) | (z << 4) | x;
                    out[i >> 1] |= (values(x, y, z) & 15) << (4 * (i & 1));
                }
            }
        }
        out.into_iter().map(|b| b as i8).collect()
    }

    pub(crate) fn write_region(dir: &Path, rx: i32, rz: i32, chunks: &[((i32, i32), Vec<u8>)]) {
        std::fs::create_dir_all(dir).unwrap();
        let f = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(dir.join(format!("r.{rx}.{rz}.mca")))
            .unwrap();
        let mut region = fastanvil::Region::create(f).unwrap();
        for ((cx, cz), data) in chunks {
            region
                .write_chunk(cx.rem_euclid(32) as usize, cz.rem_euclid(32) as usize, data)
                .unwrap();
        }
    }

    /// A small 26.x-style world:
    /// - chunk (0,0): Y=0 mixed palette (stone, stairs, air) as a pattern; Y=1 all dirt
    ///   (plain string list); Y=-1 old `{Name, Properties}` palette, all oak logs. Saved
    ///   with light: Y=0 block light 10 at y ≥ 8 and sky light = local y; Y=3 is a
    ///   light-only section (no blocks) whose bottom layer has sky 0 at x < 4, else 15.
    /// - chunk (1,0): status `minecraft:terrain` (skipped).
    /// - chunk (-1,0): region r.-1.0, all glass at Y=0, saved without light.
    /// - chunk (2,0): corrupt NBT.
    pub(crate) fn make_world(tag: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("aktis-world-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        write_level_dat(&root, compound(vec![("LevelName", s("Fixture"))]));

        // Pattern: x == 0 → stairs, else if y < 8 → stone, else air.
        let mut idx = [0u16; 4096];
        for y in 0..16 {
            for z in 0..16 {
                for x in 0..16 {
                    idx[(y << 8) | (z << 4) | x] = if x == 0 {
                        1
                    } else if y < 8 {
                        0
                    } else {
                        2
                    };
                }
            }
        }
        let mixed = Value::List(vec![
            compound(vec![("", s("minecraft:stone"))]),
            compound(vec![
                ("id", s("minecraft:oak_stairs")),
                (
                    "properties",
                    compound(vec![("facing", s("north")), ("half", s("bottom"))]),
                ),
            ]),
            compound(vec![("", s("minecraft:air"))]),
        ]);
        let old = Value::List(vec![compound(vec![
            ("Name", s("minecraft:oak_log")),
            ("Properties", compound(vec![("axis", s("y"))])),
        ])]);
        let light_only = compound(vec![
            ("Y", Value::Byte(3)),
            (
                "SkyLight",
                Value::ByteArray(fastnbt::ByteArray::new(light_bytes(|x, y, _| {
                    if y == 0 && x < 4 { 0 } else { 15 }
                }))),
            ),
        ]);
        let c00 = lit_chunk(
            "minecraft:full",
            vec![
                section(-1, old, None),
                with_light(
                    section(0, mixed, Some(pack(&idx, 3))),
                    Some(light_bytes(|_, y, _| if y >= 8 { 10 } else { 0 })),
                    Some(light_bytes(|_, y, _| y as u8)),
                ),
                section(1, Value::List(vec![s("minecraft:dirt")]), None),
                light_only,
            ],
        );
        let c10 = chunk(
            "minecraft:terrain",
            vec![section(0, Value::List(vec![s("minecraft:stone")]), None)],
        );
        let cm10 = chunk(
            "minecraft:full",
            vec![section(0, Value::List(vec![s("minecraft:glass")]), None)],
        );
        let dir = root.join("dimensions/minecraft/overworld/region");
        write_region(
            &dir,
            0,
            0,
            &[((0, 0), c00), ((1, 0), c10), ((2, 0), b"not nbt".to_vec())],
        );
        write_region(&dir, -1, 0, &[((-1, 0), cm10)]);
        root
    }

    #[test]
    fn unpack_roundtrip_and_length_check() {
        let mut idx = [0u16; 4096];
        for (i, v) in idx.iter_mut().enumerate() {
            *v = (i % 35) as u16;
        }
        let data = pack(&idx, 35);
        assert_eq!(data.len(), 410); // 6 bits, 10 per long — matches the real 26.3 save
        assert_eq!(*unpack(&data, 35).unwrap(), idx);
        assert!(unpack(&data[..409], 35).is_none());
        // Small palettes still use 4 bits.
        assert_eq!(pack(&[1; 4096], 2).len(), 256);
    }

    #[test]
    fn loads_fixture_world() {
        let root = make_world("load");
        let world = World::open(&root).unwrap();
        assert_eq!(world.info().name, "Fixture");
        let sel = Selection::new(IVec3::new(-16, -16, 0), IVec3::new(47, 31, 31));
        let mut calls = Vec::new();
        let (grid, stats) = world
            .load(Dimension::Overworld, &sel, |d, t| calls.push((d, t)))
            .unwrap();

        // 4 × 2 chunks: (0,0) and (-1,0) loaded, (1,0) not full, (2,0) failed, row z=1 missing.
        assert_eq!(
            stats,
            LoadStats {
                loaded: 2,
                missing: 4,
                not_full: 1,
                failed: 1,
                unlit: 1
            }
        );
        assert_eq!(calls.len(), 8);
        assert_eq!(calls.last(), Some(&(8, 8)));

        let name = |p: IVec3| grid.state(p).name.clone();
        assert_eq!(name(IVec3::new(5, 3, 5)), "minecraft:stone");
        assert_eq!(grid.get(IVec3::new(5, 12, 5)), AIR);
        let stairs = grid.state(IVec3::new(0, 12, 9));
        assert_eq!(stairs.name, "minecraft:oak_stairs");
        assert_eq!(stairs.properties["facing"], "north");
        assert_eq!(name(IVec3::new(9, 20, 9)), "minecraft:dirt");
        let log = grid.state(IVec3::new(3, -5, 3));
        assert_eq!(
            (log.name.as_str(), log.properties["axis"].as_str()),
            ("minecraft:oak_log", "y")
        );
        assert_eq!(name(IVec3::new(-3, 4, 4)), "minecraft:glass");
        assert_eq!(grid.get(IVec3::new(20, 3, 5)), AIR); // not-full chunk stays air
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn selection_clips_height_and_columns() {
        let root = make_world("clip");
        let world = World::open(&root).unwrap();
        let sel = Selection::new(IVec3::new(0, 0, 0), IVec3::new(3, 4, 15));
        let (grid, stats) = world.load(Dimension::Overworld, &sel, |_, _| {}).unwrap();
        assert_eq!(stats.loaded, 1);
        assert_eq!(grid.section_count(), 1); // only Y=0, clipped
        assert_eq!(grid.state(IVec3::new(2, 4, 2)).name, "minecraft:stone");
        assert_eq!(grid.get(IVec3::new(2, 5, 2)), AIR); // above the selection
        assert_eq!(grid.get(IVec3::new(4, 3, 2)), AIR); // beside the selection
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reads_saved_light() {
        let root = make_world("light");
        let world = World::open(&root).unwrap();
        // Only y 0..15 selected: the light-only section Y=3 (y 48..63) is still read.
        let sel = Selection::new(IVec3::new(-16, 0, 0), IVec3::new(15, 15, 15));
        let (grid, stats) = world.load(Dimension::Overworld, &sel, |_, _| {}).unwrap();
        assert_eq!((stats.loaded, stats.unlit), (2, 1));
        let at = |x, y, z| grid.light(IVec3::new(x, y, z));
        // Section Y=0 has both arrays.
        assert_eq!(at(5, 3, 5), Light { block: 0, sky: 3 });
        assert_eq!(at(5, 12, 5), Light { block: 10, sky: 12 });
        // Y=2 (all air, no arrays): sky from the bottom layer of Y=3, per column.
        assert_eq!(at(2, 40, 7), Light { block: 0, sky: 0 });
        assert_eq!(at(9, 40, 7), Light { block: 0, sky: 15 });
        // Y=1 (dirt) and Y=-1 (logs) have blocks and no sky array: dark.
        assert_eq!(at(9, 20, 7), Light { block: 0, sky: 0 });
        assert_eq!(at(5, -3, 5).sky, 0);
        // Above every array, and in the chunk saved without light.
        assert_eq!(at(5, 100, 5), Light::FALLBACK);
        assert_eq!(at(-3, 4, 4), Light::FALLBACK);
        assert_eq!(grid.light_data().array_count(), (1, 2));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_dimension_is_an_error() {
        let root = make_world("dim");
        let world = World::open(&root).unwrap();
        let sel = Selection::new(IVec3::ZERO, IVec3::splat(15));
        assert!(matches!(
            world.load(Dimension::Nether, &sel, |_, _| {}),
            Err(WorldError::NoDimension("minecraft:the_nether"))
        ));
        std::fs::remove_dir_all(root).unwrap();
    }
}
