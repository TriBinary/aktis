//! The single-threaded loader as it was before M8 task 2b, kept as the reference the
//! parallel loader must match exactly (tests only).

use super::*;

pub(super) fn load(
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
    // Block entities (M16; added after the parallel loader replaced this one).
    for e in read_block_entities(&chunk.block_entities, cx, cz, &sel) {
        grid.insert_block_entity(e);
    }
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
        if let Some(b) = &sec.biomes
            && !b.palette.is_empty()
        {
            let data = b.data.as_ref().map(|d| d.to_vec());
            grid.biome_map_mut()
                .insert_raw(key, &b.palette, data.as_deref());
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
