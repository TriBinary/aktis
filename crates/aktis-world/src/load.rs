//! Reading chunks from region files into a [`BlockGrid`].
//!
//! Chunk format handled (1.18+ with 26.x palettes):
//! `{Status, sections: [{Y, block_states: {palette, data}}]}`. Palette entries may be a plain
//! string id, `{"": id}` (a string wrapped inside a mixed list), `{id, properties}` (26.x) or
//! `{Name, Properties}` (before 26.x). 1.2–1.17 chunks (a `Level` compound) are converted
//! to this layout first ([`crate::legacy`], M18 task 7).

use std::collections::BTreeMap;
use std::fs::File;
use std::path::Path;

use glam::IVec3;
use rayon::prelude::*;
use serde::Deserialize;

use crate::{BlockGrid, BlockId, BlockState, ChunkSet, Section, Selection, WorldError};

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

/// Reads the chunks of `selection` (only those in `only`, if given) into a grid.
pub(crate) fn load(
    region_dir: &Path,
    selection: &Selection,
    only: Option<&ChunkSet>,
    progress: impl FnMut(usize, usize),
) -> Result<(BlockGrid, LoadStats), WorldError> {
    load_batched(region_dir, selection, only, BATCH, progress)
}

/// [`load`] with at most `batch` chunks parsed before they are merged (tests use small
/// batches).
fn load_batched(
    region_dir: &Path,
    selection: &Selection,
    only: Option<&ChunkSet>,
    batch: usize,
    mut progress: impl FnMut(usize, usize),
) -> Result<(BlockGrid, LoadStats), WorldError> {
    // Group chunks by region file so each file is opened once.
    let mut by_region: BTreeMap<(i32, i32), Vec<(i32, i32)>> = BTreeMap::new();
    let chunks = selection
        .chunks()
        .filter(|&c| only.is_none_or(|set| set.contains(c)));
    for (cx, cz) in chunks {
        by_region
            .entry((cx.div_euclid(32), cz.div_euclid(32)))
            .or_default()
            .push((cx, cz));
    }
    let regions: Vec<_> = by_region.into_iter().collect();
    let total = regions.iter().map(|(_, c)| c.len()).sum();
    let mut done = 0;
    let mut grid = BlockGrid::new(*selection);
    let mut stats = LoadStats::default();
    let mut pre_flattening = Vec::new();

    // Regions are read and their chunks parsed in parallel (decompression and NBT parsing
    // are most of the time), a batch at a time to bound memory and keep progress moving.
    // Chunks are then merged into the grid in the same order as a sequential load, so
    // block-state ids come out the same.
    let mut start = 0;
    while start < regions.len() {
        let mut end = start;
        let mut chunks = 0;
        while end < regions.len() && (end == start || chunks + regions[end].1.len() <= batch) {
            chunks += regions[end].1.len();
            end += 1;
        }
        let read: Vec<Vec<ChunkRead>> = regions[start..end]
            .par_iter()
            .map(|(r, chunks)| read_region(region_dir, *r, chunks, selection))
            .collect::<Result<_, _>>()?;
        // In order: light, block-state interning and the counts (cheap, per palette entry).
        let mut builds: Vec<SectionBuild> = Vec::new();
        for chunk in read.into_iter().flatten() {
            match chunk {
                ChunkRead::Missing => stats.missing += 1,
                ChunkRead::NotFull => stats.not_full += 1,
                ChunkRead::Failed => stats.failed += 1,
                ChunkRead::Parsed(c) => {
                    let (cx, cz) = (c.cx, c.cz);
                    let old = c.pre_flattening;
                    match merge_chunk(c, &mut grid, &mut builds) {
                        Ok(()) => {
                            stats.loaded += 1;
                            if old {
                                pre_flattening.push((cx, cz));
                            }
                            if !grid.light_data().has_chunk(cx, cz) {
                                stats.unlit += 1;
                            }
                        }
                        Err(DecodeError::Fatal(e)) => return Err(e),
                        Err(DecodeError::Chunk(msg)) => {
                            log::warn!("chunk {cx},{cz}: {msg}");
                            stats.failed += 1;
                        }
                    }
                }
            }
            done += 1;
            progress(done, total);
        }
        // Per block, in parallel: unpack the indices and map them to the grid's ids.
        let sections: Vec<(IVec3, Section)> = builds.into_par_iter().map(build_section).collect();
        for (key, section) in sections {
            grid.insert_section(key, section);
        }
        start = end;
    }
    crate::legacy::connect::connect(&mut grid, &pre_flattening)?;
    let (block_arrays, sky_arrays) = grid.light_data().array_count();
    log::info!(
        "loaded {} chunks ({} missing, {} not fully generated, {} failed, {} without light), {} sections, {} block states, {} block entities, light arrays {block_arrays} block / {sky_arrays} sky",
        stats.loaded,
        stats.missing,
        stats.not_full,
        stats.failed,
        stats.unlit,
        grid.section_count(),
        grid.states().len(),
        grid.block_entity_count()
    );
    Ok((grid, stats))
}

/// Reads `chunks` again into `grid` (live reload, M10): each chunk's old blocks, light and
/// biomes are dropped first; a chunk that is gone from its region file stays empty, and one
/// that fails to read or isn't fully generated keeps what it had. Chunks outside the grid's
/// selection are ignored. Block states and biomes are interned into the grid's tables, so
/// existing ids stay valid.
pub(crate) fn reload(
    region_dir: &Path,
    grid: &mut BlockGrid,
    chunks: &[(i32, i32)],
) -> Result<LoadStats, WorldError> {
    let selection = *grid.selection();
    let inside: std::collections::HashSet<(i32, i32)> = selection.chunks().collect();
    let mut by_region: BTreeMap<(i32, i32), Vec<(i32, i32)>> = BTreeMap::new();
    for &(cx, cz) in chunks.iter().filter(|c| inside.contains(c)) {
        by_region
            .entry((cx.div_euclid(32), cz.div_euclid(32)))
            .or_default()
            .push((cx, cz));
    }
    let mut stats = LoadStats::default();
    let mut builds = Vec::new();
    let mut pre_flattening = Vec::new();
    for (r, chunks) in by_region {
        let read = read_region(region_dir, r, &chunks, &selection)?;
        for (&(cx, cz), chunk) in chunks.iter().zip(read) {
            match chunk {
                ChunkRead::Missing => {
                    grid.clear_chunk(cx, cz);
                    stats.missing += 1;
                }
                ChunkRead::NotFull => stats.not_full += 1,
                ChunkRead::Failed => stats.failed += 1,
                ChunkRead::Parsed(c) => {
                    grid.clear_chunk(cx, cz);
                    let old = c.pre_flattening;
                    match merge_chunk(c, grid, &mut builds) {
                        Ok(()) => {
                            stats.loaded += 1;
                            if old {
                                pre_flattening.push((cx, cz));
                            }
                            if !grid.light_data().has_chunk(cx, cz) {
                                stats.unlit += 1;
                            }
                        }
                        Err(DecodeError::Fatal(e)) => return Err(e),
                        Err(DecodeError::Chunk(msg)) => {
                            log::warn!("chunk {cx},{cz}: {msg}");
                            stats.failed += 1;
                        }
                    }
                }
            }
        }
    }
    for (key, section) in builds.into_iter().map(build_section) {
        grid.insert_section(key, section);
    }
    crate::legacy::connect::connect(grid, &pre_flattening)?;
    log::info!(
        "reloaded {} chunks ({} gone, {} not fully generated, {} failed)",
        stats.loaded,
        stats.missing,
        stats.not_full,
        stats.failed
    );
    Ok(stats)
}

/// Most chunks parsed before they are merged into the grid (bounds the parsed data held at
/// once: palettes and packed indices, a few KiB per chunk).
const BATCH: usize = 4096;

/// One chunk after reading and parsing, before it joins the grid.
enum ChunkRead {
    /// No region file or no entry.
    Missing,
    /// Not fully generated.
    NotFull,
    /// Unreadable (logged).
    Failed,
    /// Parsed; merged into the grid in order.
    Parsed(ParsedChunk),
}

/// A fully generated chunk's data, independent of the grid's block-state table.
struct ParsedChunk {
    cx: i32,
    cz: i32,
    /// Saved light (chunks saved with light only).
    light: Option<crate::light::ChunkLight>,
    /// Valid sections inside the selection's height that have block states, in file order.
    sections: Vec<ParsedSection>,
    /// Biomes of the sections inside the selection's height: section y, palette, packed
    /// cells.
    biomes: Vec<(i8, Vec<String>, Option<Vec<i64>>)>,
    /// Kept block entities inside the selection (M16).
    block_entities: Vec<crate::BlockEntity>,
    /// Converted from numeric block ids (before 1.13): [`crate::legacy::connect`] runs over
    /// it once the grid is loaded (M22 task 8).
    pre_flattening: bool,
    /// The first invalid section's palette and why it's invalid: the chunk counts as failed
    /// after the sections before it (as the sequential loader did, which interned that
    /// palette before finding the problem and read no further).
    failure: Option<(Vec<BlockState>, String)>,
}

struct ParsedSection {
    y: i8,
    palette: Vec<BlockState>,
    /// Packed indices (checked: right length, every index inside the palette); `None` for a
    /// one-entry palette.
    data: Option<Vec<i64>>,
}

/// A section to build once its palette has grid ids.
struct SectionBuild {
    key: IVec3,
    ids: Vec<BlockId>,
    data: Option<Vec<i64>>,
}

/// Reads one region's chunks: the file sequentially (one handle), then the chunks' NBT in
/// parallel. Only an I/O error other than a missing file stops the load.
fn read_region(
    region_dir: &Path,
    (rx, rz): (i32, i32),
    chunks: &[(i32, i32)],
    selection: &Selection,
) -> Result<Vec<ChunkRead>, WorldError> {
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
    let raw: Vec<(i32, i32, Result<Vec<u8>, ChunkRead>)> = chunks
        .iter()
        .map(|&(cx, cz)| {
            let data = match region
                .as_mut()
                .map(|r| crate::region::read_chunk(r, region_dir, cx, cz))
            {
                // No region file (or unreadable header): count as missing / failed.
                None if path.is_file() => Err(ChunkRead::Failed),
                None | Some(Ok(None)) => Err(ChunkRead::Missing),
                Some(Ok(Some(bytes))) => Ok(bytes),
                Some(Err(e)) => {
                    log::warn!("chunk {cx},{cz} in {}: {e}", path.display());
                    Err(ChunkRead::Failed)
                }
            };
            (cx, cz, data)
        })
        .collect();
    Ok(raw
        .into_par_iter()
        .map(|(cx, cz, data)| match data {
            Err(read) => read,
            Ok(bytes) => match parse_chunk(&bytes, cx, cz, selection) {
                Ok(Some(c)) => ChunkRead::Parsed(c),
                Ok(None) => ChunkRead::NotFull,
                Err(msg) => {
                    // An empty message was logged already (legacy chunks).
                    if !msg.is_empty() {
                        log::warn!("chunk {cx},{cz}: {msg}");
                    }
                    ChunkRead::Failed
                }
            },
        })
        .collect())
}

enum DecodeError {
    /// Stops the whole load (e.g. block-state table full).
    Fatal(WorldError),
    /// Skips this chunk.
    Chunk(String),
}

/// Parses one chunk's NBT. Returns `Ok(None)` if the chunk isn't fully generated. A
/// legacy chunk's problem is logged here and comes back as an empty message.
fn parse_chunk(
    bytes: &[u8],
    cx: i32,
    cz: i32,
    sel: &Selection,
) -> Result<Option<ParsedChunk>, String> {
    let chunk: RawChunk = fastnbt::from_bytes(bytes).map_err(|e| format!("bad NBT: {e}"))?;
    if let Some(level) = &chunk.level {
        return match crate::legacy::modernize(level, chunk.data_version) {
            Ok(modern) => parse_chunk(&modern, cx, cz, sel),
            Err(e) => {
                e.log(cx, cz);
                Err(String::new())
            }
        };
    }
    if chunk.status.as_deref() != Some("minecraft:full") {
        return Ok(None);
    }
    // Light of every section (a missing sky array looks upwards, past the selection).
    let light = (chunk.is_light_on.unwrap_or(0) != 0).then(|| {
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
        light
    });
    let block_entities = read_block_entities(&chunk.block_entities, cx, cz, sel);
    let mut sections = Vec::new();
    let mut biomes = Vec::new();
    let mut failure = None;
    for sec in chunk.sections {
        let (lo, hi) = (i32::from(sec.y) * 16, i32::from(sec.y) * 16 + 15);
        if hi < sel.min.y || lo > sel.max.y {
            continue;
        }
        if let Some(b) = sec.biomes
            && !b.palette.is_empty()
        {
            biomes.push((sec.y, b.palette, b.data.map(|d| d.into_inner())));
        }
        let Some(bs) = sec.block_states else { continue };
        if bs.palette.is_empty() {
            continue;
        }
        let palette: Vec<BlockState> = bs
            .palette
            .into_iter()
            .map(PaletteEntry::into_state)
            .collect();
        let data = if palette.len() == 1 {
            None
        } else {
            match check_indices(bs.data.map(|d| d.into_inner()), palette.len(), sec.y) {
                Ok(d) => Some(d),
                Err(msg) => {
                    failure = Some((palette, msg));
                    break;
                }
            }
        };
        sections.push(ParsedSection {
            y: sec.y,
            palette,
            data,
        });
    }
    Ok(Some(ParsedChunk {
        cx,
        cz,
        light,
        sections,
        biomes,
        block_entities,
        pre_flattening: chunk.pre_flattening.unwrap_or(0) != 0,
        failure,
    }))
}

/// The block entities of a chunk that Aktis keeps and whose position is inside `sel`. Other
/// types are skipped quietly; entries without an id or position are logged.
pub(crate) fn read_block_entities(
    list: &[fastnbt::Value],
    cx: i32,
    cz: i32,
    sel: &Selection,
) -> Vec<crate::BlockEntity> {
    let mut out = Vec::new();
    for nbt in list {
        match crate::block_entities::parse(nbt) {
            Ok(e) if sel.contains(e.pos) => out.push(e),
            Ok(_) | Err(crate::block_entities::Skip::Other) => {}
            Err(crate::block_entities::Skip::Invalid) => {
                log::warn!("chunk {cx},{cz}: a block entity without id or position, skipped");
            }
        }
    }
    out
}

/// Checks a section's packed indices against its palette (the sequential loader's messages).
fn check_indices(data: Option<Vec<i64>>, palette_len: usize, y: i8) -> Result<Vec<i64>, String> {
    let data = data.ok_or_else(|| format!("section {y} has no data"))?;
    let mut bad = None;
    let ok = for_each_index(&data, palette_len, |_, i| {
        if bad.is_none() && usize::from(i) >= palette_len {
            bad = Some(i);
        }
    });
    if !ok {
        return Err(format!("section {y} data malformed"));
    }
    if let Some(i) = bad {
        return Err(format!("section {y} index {i} out of palette"));
    }
    Ok(data)
}

/// Puts a parsed chunk's light into `grid` and interns its palettes in file order; its
/// sections join `builds` (built in parallel afterwards). An invalid section's palette is
/// interned, then the chunk fails.
fn merge_chunk(
    chunk: ParsedChunk,
    grid: &mut BlockGrid,
    builds: &mut Vec<SectionBuild>,
) -> Result<(), DecodeError> {
    let (cx, cz) = (chunk.cx, chunk.cz);
    if let Some(light) = chunk.light {
        grid.light_data_mut().insert_chunk(cx, cz, light);
    }
    for e in chunk.block_entities {
        grid.insert_block_entity(e);
    }
    for (y, palette, data) in &chunk.biomes {
        grid.biome_map_mut().insert_raw(
            IVec3::new(cx, i32::from(*y), cz),
            palette,
            data.as_deref(),
        );
    }
    let mut intern = |palette: Vec<BlockState>| -> Result<Vec<BlockId>, DecodeError> {
        palette
            .into_iter()
            .map(|state| grid.states_mut().intern(state))
            .collect::<Result<_, _>>()
            .map_err(DecodeError::Fatal)
    };
    for sec in chunk.sections {
        builds.push(SectionBuild {
            key: IVec3::new(cx, i32::from(sec.y), cz),
            ids: intern(sec.palette)?,
            data: sec.data,
        });
    }
    if let Some((palette, msg)) = chunk.failure {
        intern(palette)?;
        return Err(DecodeError::Chunk(msg));
    }
    Ok(())
}

/// Turns checked packed indices into a section of grid ids.
fn build_section(b: SectionBuild) -> (IVec3, Section) {
    let section = match b.data {
        None => Section::Uniform(b.ids[0]),
        Some(data) => {
            let mut out = Box::new([0; 4096]);
            let ok = for_each_index(&data, b.ids.len(), |k, i| out[k] = b.ids[usize::from(i)]);
            debug_assert!(ok, "checked while parsing");
            Section::Dense(out).compact()
        }
    };
    (b.key, section)
}

/// Calls `f(position, index)` for the 4096 packed palette indices (layout as [`unpack`])
/// without allocating. Returns false (calling nothing) if `data` has the wrong length.
pub(crate) fn for_each_index(
    data: &[i64],
    palette_len: usize,
    mut f: impl FnMut(usize, u16),
) -> bool {
    let bits = (usize::BITS - (palette_len - 1).leading_zeros()).max(4) as usize;
    let per_long = 64 / bits;
    if data.len() != 4096usize.div_ceil(per_long) {
        return false;
    }
    let mask = (1u64 << bits) - 1;
    for k in 0..4096 {
        let word = data[k / per_long] as u64;
        f(k, ((word >> ((k % per_long) * bits)) & mask) as u16);
    }
    true
}

/// Unpacks 4096 palette indices. Bits per entry = max(4, ⌈log2(palette_len)⌉); entries don't
/// span longs (1.16+ layout). Returns `None` if `data` has the wrong length. Used by the
/// sequential reference loader and tests; loading uses [`for_each_index`].
#[cfg(test)]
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
    #[serde(rename = "DataVersion")]
    data_version: Option<i32>,
    /// 1.13–1.17: everything is in here (converted by [`crate::legacy::modernize`]).
    #[serde(rename = "Level")]
    level: Option<fastnbt::Value>,
    #[serde(rename = "Status")]
    status: Option<String>,
    #[serde(rename = "isLightOn")]
    is_light_on: Option<i8>,
    /// Set on chunks converted from numeric ids (`legacy::numeric::PRE_FLATTENING_TAG`).
    #[serde(rename = "AktisPreFlattening")]
    pre_flattening: Option<i8>,
    #[serde(default)]
    sections: Vec<RawSection>,
    #[serde(default)]
    block_entities: Vec<fastnbt::Value>,
}

#[derive(Deserialize)]
struct RawSection {
    #[serde(rename = "Y")]
    y: i8,
    block_states: Option<RawBlockStates>,
    pub(crate) biomes: Option<crate::biome::RawBiomes>,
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
pub(crate) enum PaletteEntry {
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
    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Id(id) | Self::Wrapped { id } | Self::New { id, .. } => id,
            Self::Old { name, .. } => name,
        }
    }

    /// The block state, leaving the entry as it is.
    pub(crate) fn to_state(&self) -> BlockState {
        match self {
            Self::Id(id) | Self::Wrapped { id } => BlockState::new(id.clone()),
            Self::New { id, properties } => BlockState {
                name: id.clone(),
                properties: properties.clone(),
            },
            Self::Old { name, properties } => BlockState {
                name: name.clone(),
                properties: properties.clone(),
            },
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
mod sequential;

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

    pub(crate) fn s(v: &str) -> Value {
        Value::String(v.into())
    }

    pub(crate) fn section(y: i8, palette: Value, data: Option<Vec<i64>>) -> Value {
        let mut bs = vec![("palette", palette)];
        if let Some(d) = data {
            bs.push(("data", Value::LongArray(LongArray::new(d))));
        }
        compound(vec![("Y", Value::Byte(y)), ("block_states", compound(bs))])
    }

    pub(crate) fn chunk(status: &str, sections: Vec<Value>) -> Vec<u8> {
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

    /// Adds a `biomes` compound to a section compound.
    fn with_biomes(section: Value, palette: Vec<Value>, data: Option<Vec<i64>>) -> Value {
        let Value::Compound(mut c) = section else {
            unreachable!()
        };
        let mut b = vec![("palette", Value::List(palette))];
        if let Some(d) = data {
            b.push(("data", Value::LongArray(LongArray::new(d))));
        }
        c.insert("biomes".into(), compound(b));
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
    ///   (plain string list) with biomes desert at y 16–23, river above; Y=-1 old `{Name, Properties}` palette, all oak logs. Saved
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
                with_biomes(
                    section(1, Value::List(vec![s("minecraft:dirt")]), None),
                    vec![s("minecraft:desert"), s("minecraft:river")],
                    // Cells with cell y < 2 (blocks 16–23) desert, the rest river.
                    Some(crate::biome::pack(
                        &std::array::from_fn(|k| u16::from(k >= 32)),
                        2,
                    )),
                ),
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

    /// A generated world over four regions: chunks −3..=2 on both axes, each with its own
    /// palette order (so block-state ids depend on the merge order), some saved with light,
    /// some not fully generated, one corrupt, one missing, one with a bad section after a good
    /// one.
    fn make_wide_world(tag: &str) -> std::path::PathBuf {
        let root =
            std::env::temp_dir().join(format!("aktis-world-wide-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("dimensions/minecraft/overworld/region");
        let names = [
            "minecraft:stone",
            "minecraft:dirt",
            "minecraft:glass",
            "minecraft:air",
            "minecraft:oak_planks",
        ];
        let extra = [
            "minecraft:granite",
            "minecraft:diorite",
            "minecraft:andesite",
            "minecraft:tuff",
            "minecraft:calcite",
            "minecraft:basalt",
            "minecraft:sand",
        ];
        type Chunks = Vec<((i32, i32), Vec<u8>)>;
        let mut regions: BTreeMap<(i32, i32), Chunks> = BTreeMap::new();
        for cx in -3i32..=2 {
            for cz in -3i32..=2 {
                let n = (cx * 7 + cz * 3).rem_euclid(5) as usize;
                let palette: Vec<Value> = (0..5).map(|i| s(names[(i + n) % 5])).collect();
                let mut idx = [0u16; 4096];
                for (i, v) in idx.iter_mut().enumerate() {
                    *v = ((i / 7 + n) % 5) as u16;
                }
                let mut sections = vec![
                    section(0, Value::List(palette), Some(pack(&idx, 5))),
                    section(
                        1,
                        Value::List(vec![s(extra[(cx + 3 + cz + 3) as usize % 7])]),
                        None,
                    ),
                ];
                if (cx, cz) == (0, -2) {
                    // A good section, then one without data: the chunk fails after the first.
                    sections.push(section(
                        2,
                        Value::List(vec![s("minecraft:stone"), s("minecraft:snow_block")]),
                        None,
                    ));
                }
                let status = if (cx + cz).rem_euclid(9) == 4 {
                    "minecraft:noise"
                } else {
                    "minecraft:full"
                };
                let bytes = match (cx, cz) {
                    (2, 2) => continue,
                    (1, 1) => b"corrupt".to_vec(),
                    _ if (cx + 2 * cz).rem_euclid(3) == 0 => lit_chunk(
                        status,
                        sections
                            .into_iter()
                            .map(|sec| with_light(sec, Some(light_bytes(|x, _, _| x as u8)), None))
                            .collect(),
                    ),
                    _ => chunk(status, sections),
                };
                regions
                    .entry((cx.div_euclid(32), cz.div_euclid(32)))
                    .or_default()
                    .push(((cx, cz), bytes));
            }
        }
        for ((rx, rz), chunks) in &regions {
            write_region(&dir, *rx, *rz, chunks);
        }
        root
    }

    #[test]
    fn parallel_load_matches_the_sequential_loader() {
        let fixture = make_world("par");
        let wide = make_wide_world("par");
        let cases = [
            (
                fixture.join("dimensions/minecraft/overworld/region"),
                Selection::new(IVec3::new(-16, -16, 0), IVec3::new(47, 31, 31)),
            ),
            (
                wide.join("dimensions/minecraft/overworld/region"),
                Selection::new(IVec3::new(-48, -16, -48), IVec3::new(47, 40, 47)),
            ),
            (
                wide.join("dimensions/minecraft/overworld/region"),
                Selection::new(IVec3::new(-40, 4, -40), IVec3::new(20, 20, 30)),
            ),
        ];
        for (dir, sel) in &cases {
            let mut seq_calls = Vec::new();
            let (seq_grid, seq_stats) =
                sequential::load(dir, sel, |d, t| seq_calls.push((d, t))).unwrap();
            for batch in [1, 3, 7, BATCH] {
                let mut calls = Vec::new();
                let (grid, stats) =
                    load_batched(dir, sel, None, batch, |d, t| calls.push((d, t))).unwrap();
                assert_eq!(stats, seq_stats, "batch {batch}");
                assert!(grid == seq_grid, "batch {batch}: grids differ");
                assert_eq!(calls, seq_calls, "batch {batch}: progress");
            }
        }
        let (_, wide_stats) = load(&cases[1].0, &cases[1].1, None, |_, _| {}).unwrap();
        // 36 chunks: 1 missing (2,2), 1 corrupt (1,1) + 1 with a bad section (0,-2) failed,
        // 2 not full ((-3,-2) and (-2,-3)).
        assert_eq!(
            (
                wide_stats.loaded,
                wide_stats.missing,
                wide_stats.failed,
                wide_stats.not_full
            ),
            (31, 1, 2, 2)
        );
        let _ = std::fs::remove_dir_all(fixture);
        let _ = std::fs::remove_dir_all(wide);
    }

    /// The same blocks, light, biomes and block entities, by name, over `a`'s selection.
    pub(crate) fn same_world(a: &BlockGrid, b: &BlockGrid) -> bool {
        let sel = *a.selection();
        if sel != *b.selection() {
            return false;
        }
        let biome = |g: &BlockGrid, p| {
            g.biome(p)
                .map(|id| g.biome_map().biomes().name(id).to_owned())
        };
        for x in sel.min.x..=sel.max.x {
            for z in sel.min.z..=sel.max.z {
                for y in sel.min.y..=sel.max.y {
                    let p = IVec3::new(x, y, z);
                    if a.states().get(a.get(p)) != b.states().get(b.get(p))
                        || a.light(p) != b.light(p)
                        || biome(a, p) != biome(b, p)
                        || a.block_entity(p) != b.block_entity(p)
                    {
                        return false;
                    }
                }
            }
        }
        true
    }

    #[test]
    fn a_moved_grid_reads_only_entering_chunks_and_matches_a_fresh_load() {
        let wide = make_wide_world("move");
        let dir = wide.join("dimensions/minecraft/overworld/region");
        let a = Selection::new(IVec3::new(-48, -16, -48), IVec3::new(15, 40, 15));
        let b = Selection::new(IVec3::new(-32, -16, -32), IVec3::new(31, 40, 31));
        let (old, _) = load(&dir, &a, None, |_, _| {}).unwrap();
        let mut moved = old.moved(b);
        let kept: Vec<_> = b.chunks().filter(|c| a.chunks().any(|o| o == *c)).collect();
        assert_eq!(kept.len(), 9);
        let entering: Vec<_> = b.chunks().filter(|c| !kept.contains(c)).collect();
        let stats = reload(&dir, &mut moved, &entering).unwrap();
        assert_eq!(
            stats.loaded + stats.missing + stats.failed + stats.not_full,
            7,
            "only the 7 entering chunks are read"
        );
        let (fresh, _) = load(&dir, &b, None, |_, _| {}).unwrap();
        assert!(same_world(&fresh, &moved));
        // Ids of the old grid stay valid in the moved one.
        assert!(moved.states().len() >= old.states().len());
        for (id, state) in old.states().iter() {
            assert_eq!(moved.states().get(id), state);
        }
        let _ = std::fs::remove_dir_all(wide);
    }

    #[test]
    fn a_chunk_set_reads_only_its_chunks() {
        let wide = make_wide_world("set");
        let dir = wide.join("dimensions/minecraft/overworld/region");
        let sel = Selection::new(IVec3::new(-48, -16, -48), IVec3::new(47, 40, 47));
        let (full, _) = load(&dir, &sel, None, |_, _| {}).unwrap();
        // An L across the region edge at x = 0, plus the missing chunk (2, 2).
        let set = ChunkSet::from_runs([[-1, -2, 1], [0, -2, -2], [2, 2, 2]]);
        let mut calls = Vec::new();
        let (grid, stats) = load(&dir, &sel, Some(&set), |d, t| calls.push((d, t))).unwrap();
        assert_eq!(
            calls.last(),
            Some(&(6, 6)),
            "only the set's chunks are read"
        );
        assert_eq!((stats.loaded, stats.missing), (5, 1));
        for (cx, cz) in sel.chunks() {
            let pos = IVec3::new(cx * 16 + 3, 2, cz * 16 + 5);
            if set.contains((cx, cz)) {
                assert_eq!(
                    grid.states().get(grid.get(pos)),
                    full.states().get(full.get(pos)),
                    "chunk {cx},{cz}"
                );
            } else {
                assert_eq!(
                    grid.get(pos),
                    crate::AIR,
                    "chunk {cx},{cz} is outside the set"
                );
            }
        }
        let _ = std::fs::remove_dir_all(wide);
    }

    /// Opt-in: the parallel and the sequential loader on a real save (`AKTIS_TEST_WORLD`,
    /// radius `AKTIS_TEST_RADIUS`, default 8) give the same grid; prints both times. Run with
    /// `--release` for meaningful times.
    #[test]
    fn real_world_parallel_matches_sequential() {
        let Ok(path) = std::env::var("AKTIS_TEST_WORLD") else {
            eprintln!("AKTIS_TEST_WORLD not set; skipping");
            return;
        };
        let radius = std::env::var("AKTIS_TEST_RADIUS")
            .ok()
            .and_then(|r| r.parse().ok())
            .unwrap_or(8);
        let world = World::open(Path::new(&path)).unwrap();
        let dir = world.region_dir(Dimension::Overworld).unwrap();
        let sel = Selection::around(world.info().spawn.unwrap_or_default(), radius, -64, 319);
        let t = std::time::Instant::now();
        let (seq_grid, seq_stats) = sequential::load(&dir, &sel, |_, _| {}).unwrap();
        let seq = t.elapsed();
        let t = std::time::Instant::now();
        let (grid, stats) = load(&dir, &sel, None, |_, _| {}).unwrap();
        let par = t.elapsed();
        eprintln!(
            "radius {radius}: {} chunks, sequential {seq:?}, parallel {par:?} ({} threads)",
            stats.loaded,
            rayon::current_num_threads()
        );
        assert_eq!(stats, seq_stats);
        assert!(grid == seq_grid, "grids differ");
    }

    #[test]
    fn for_each_index_matches_unpack() {
        let mut idx = [0u16; 4096];
        for (i, v) in idx.iter_mut().enumerate() {
            *v = (i % 37) as u16;
        }
        let data = pack(&idx, 37);
        let unpacked = unpack(&data, 37).unwrap();
        let mut seen = vec![0u16; 4096];
        assert!(for_each_index(&data, 37, |k, i| seen[k] = i));
        assert_eq!(&seen[..], &unpacked[..]);
        assert!(!for_each_index(&data[1..], 37, |_, _| panic!("called")));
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
        let biome = |p: IVec3| grid.biome(p).map(|b| grid.biome_map().biomes().name(b));
        assert_eq!(biome(IVec3::new(9, 20, 9)), Some("minecraft:desert"));
        assert_eq!(biome(IVec3::new(9, 24, 9)), Some("minecraft:river"));
        // Sections without biome data, and chunks not loaded, have none.
        assert_eq!(biome(IVec3::new(9, 5, 9)), None);
        assert_eq!(biome(IVec3::new(20, 20, 9)), None);
        let log = grid.state(IVec3::new(3, -5, 3));
        assert_eq!(
            (log.name.as_str(), log.properties["axis"].as_str()),
            ("minecraft:oak_log", "y")
        );
        assert_eq!(name(IVec3::new(-3, 4, 4)), "minecraft:glass");
        assert_eq!(grid.get(IVec3::new(20, 3, 5)), AIR); // not-full chunk stays air
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A full chunk at (0, 0) with one stone section at Y=0 and `block_entities`.
    fn chunk_with_block_entities(entities: Vec<Value>) -> Vec<u8> {
        fastnbt::to_bytes(&compound(vec![
            ("Status", s("minecraft:full")),
            ("DataVersion", Value::Int(5023)),
            (
                "sections",
                Value::List(vec![section(
                    0,
                    Value::List(vec![s("minecraft:stone")]),
                    None,
                )]),
            ),
            ("block_entities", Value::List(entities)),
        ]))
        .unwrap()
    }

    #[test]
    fn reads_block_entities_inside_the_selection() {
        use crate::block_entities::tests::{banner_nbt, sign_nbt};
        use crate::{BlockEntityKind, plain_text};
        let root = std::env::temp_dir().join(format!("aktis-world-be-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        write_level_dat(&root, compound(vec![("LevelName", s("Signs"))]));
        let chest = compound(vec![
            ("id", s("minecraft:chest")),
            ("x", Value::Int(1)),
            ("y", Value::Int(2)),
            ("z", Value::Int(3)),
        ]);
        let entities = vec![
            sign_nbt(IVec3::new(4, 5, 6), ["Hi", "", "", ""], "black", false),
            banner_nbt(IVec3::new(2, 40, 2), &[("minecraft:cross", "red")]),
            banner_nbt(IVec3::new(7, 1, 7), &[("minecraft:cross", "red")]),
            chest,
        ];
        let region = root.join("region");
        write_region(
            &region,
            0,
            0,
            &[((0, 0), chunk_with_block_entities(entities))],
        );
        let world = World::open(&root).unwrap();
        // The banner at y 40 is above the selection.
        let sel = Selection::new(IVec3::new(0, 0, 0), IVec3::new(15, 15, 15));
        let (grid, _) = world.load(Dimension::Overworld, &sel, |_, _| {}).unwrap();
        let (reference, _) = sequential::load(&region, &sel, |_, _| {}).unwrap();
        assert_eq!(grid, reference);
        let kept: Vec<_> = grid
            .block_entities()
            .map(|e| (e.pos, e.id.as_str()))
            .collect();
        assert_eq!(
            kept,
            [
                (IVec3::new(7, 1, 7), "minecraft:banner"),
                (IVec3::new(4, 5, 6), "minecraft:sign"),
            ]
        );
        let Some(BlockEntityKind::Sign(sign)) =
            grid.block_entity(IVec3::new(4, 5, 6)).map(|e| &e.kind)
        else {
            panic!("no sign")
        };
        assert_eq!(plain_text(&sign.front.lines[0]), "Hi");

        // Live reload: the chunk saved again without block entities loses them.
        let mut grid = grid;
        write_region(
            &region,
            0,
            0,
            &[((0, 0), chunk_with_block_entities(vec![]))],
        );
        world
            .reload_chunks(Dimension::Overworld, &mut grid, &[(0, 0)])
            .unwrap();
        assert_eq!(grid.block_entity_count(), 0);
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
