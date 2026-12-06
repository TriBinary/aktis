//! Map tiles (M18 task 1): one region file's chunks as top-down [`Column`]s, for the app's
//! chunk map.
//!
//! A tile is a whole region (32 × 32 chunks) at a far-terrain level `n` (0–4,
//! [`lod::side`]): `32 · (16 >> n)` columns a side, each the highest of its `2ⁿ × 2ⁿ`
//! blocks, read from the chunks' heightmaps like far terrain ([`lod`]). Chunks that are
//! missing, not fully generated or unreadable leave [`Column::EMPTY`]. The chunks of one
//! region are read from the file one after another and parsed in parallel.

use std::fs::File;
use std::path::Path;

use rayon::prelude::*;

use crate::lod::{self, Column, FarRead, FarStats};
use crate::{Biomes, BlockStates, WorldError};

/// Chunks a region file holds per side.
pub const REGION_CHUNKS: usize = 32;

/// One region's columns at a level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapRegion {
    /// Region x, z (`r.<x>.<z>.mca`).
    pub region: (i32, i32),
    /// Far-terrain level: `16 >> level` columns per chunk side.
    pub level: u8,
    /// What happened to the region's 1024 chunks.
    pub stats: FarStats,
    columns: Vec<Column>,
}

impl MapRegion {
    /// An empty tile: every column [`Column::EMPTY`].
    pub fn empty(region: (i32, i32), level: u8) -> Self {
        let side = Self::side_at(level);
        Self {
            region,
            level,
            stats: FarStats::default(),
            columns: vec![Column::EMPTY; side * side],
        }
    }

    /// Columns per tile side at `level`: `32 · (16 >> level)`.
    pub fn side_at(level: u8) -> usize {
        REGION_CHUNKS * lod::side(level.min(lod::MAX_LEVEL))
    }

    /// Columns per side.
    pub fn side(&self) -> usize {
        Self::side_at(self.level)
    }

    /// All columns, row by row (`z · side + x`), north-west first.
    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// The column at tile position `(x, z)` (0 ≤ x, z < [`Self::side`]).
    pub fn get(&self, x: usize, z: usize) -> Column {
        self.columns[z * self.side() + x]
    }

    /// Places one chunk's `side(level)²` columns (row by row) at chunk `(lx, lz)` of the
    /// region.
    pub fn set_chunk(&mut self, lx: usize, lz: usize, cols: &[Column]) {
        let n = lod::side(self.level);
        let side = self.side();
        for (row, line) in cols.chunks_exact(n).enumerate() {
            let start = (lz * n + row) * side + lx * n;
            self.columns[start..start + n].copy_from_slice(line);
        }
    }
}

/// Region files in `region_dir` (`r.<x>.<z>.mca` with at least a header), sorted.
pub fn list_regions(region_dir: &Path) -> Result<Vec<(i32, i32)>, WorldError> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(region_dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(coords) = name.strip_prefix("r.").and_then(|n| n.strip_suffix(".mca")) else {
            continue;
        };
        let mut parts = coords.split('.');
        let (Some(x), Some(z), None) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let (Ok(x), Ok(z)) = (x.parse::<i32>(), z.parse::<i32>()) else {
            continue;
        };
        if entry.metadata().is_ok_and(|m| m.len() >= 8192) {
            out.push((x, z));
        }
    }
    out.sort_unstable();
    Ok(out)
}

/// Reads region `region` of `region_dir` at `level`, interning blocks into `states` and
/// biomes into `biomes` (in chunk order, so ids don't depend on thread timing). A missing
/// region file gives an empty tile.
pub(crate) fn load_region(
    region_dir: &Path,
    region: (i32, i32),
    level: u8,
    states: &mut BlockStates,
    biomes: &mut Biomes,
) -> Result<MapRegion, WorldError> {
    let level = level.min(lod::MAX_LEVEL);
    let mut out = MapRegion::empty(region, level);
    let path = region_dir.join(format!("r.{}.{}.mca", region.0, region.1));
    let mut file = match File::open(&path) {
        Ok(f) => match fastanvil::Region::from_stream(f) {
            Ok(r) => r,
            Err(e) => {
                log::warn!("{}: {e}", path.display());
                out.stats.failed = REGION_CHUNKS * REGION_CHUNKS;
                return Ok(out);
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            out.stats.missing = REGION_CHUNKS * REGION_CHUNKS;
            return Ok(out);
        }
        Err(e) => return Err(e.into()),
    };
    let (bx, bz) = (
        region.0 * REGION_CHUNKS as i32,
        region.1 * REGION_CHUNKS as i32,
    );
    // Read every chunk's bytes (decompression is per file handle), then parse in parallel.
    let mut saved = Vec::new();
    for lz in 0..REGION_CHUNKS {
        for lx in 0..REGION_CHUNKS {
            let (cx, cz) = (bx + lx as i32, bz + lz as i32);
            match crate::region::read_chunk(&mut file, region_dir, cx, cz) {
                Ok(Some(bytes)) => saved.push((lx, lz, bytes)),
                Ok(None) => out.stats.missing += 1,
                Err(e) => {
                    log::warn!("chunk {lx},{lz} in {}: {e}", path.display());
                    out.stats.failed += 1;
                }
            }
        }
    }
    let parsed: Vec<(usize, usize, FarRead)> = saved
        .par_iter()
        .map(|(lx, lz, bytes)| {
            let (cx, cz) = (bx + *lx as i32, bz + *lz as i32);
            (*lx, *lz, lod::parse_read(cx, cz, level, bytes))
        })
        .collect();
    for (lx, lz, read) in parsed {
        match read {
            FarRead::Missing => out.stats.missing += 1,
            FarRead::NotFull => out.stats.not_full += 1,
            FarRead::Failed => out.stats.failed += 1,
            FarRead::Parsed(p) => {
                out.stats.loaded += 1;
                out.stats.from_blocks += usize::from(p.from_blocks);
                let cols: Vec<Column> = p.intern(states, biomes)?.collect();
                out.set_chunk(lx, lz, &cols);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level::tests::compound;
    use crate::load::tests::{s, write_region};
    use crate::lod::tests::handmade_chunk;
    use fastnbt::Value;

    fn dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("aktis-map-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_region_reads_into_one_tile_per_level() {
        let dir = dir("tile");
        let partial = fastnbt::to_bytes(&compound(vec![
            ("Status", s("minecraft:features")),
            ("sections", Value::List(vec![])),
        ]))
        .unwrap();
        // Region (-1, 0): chunks (-32, 0) and (-1, 31) hold the handmade chunk.
        write_region(
            &dir,
            -1,
            0,
            &[
                ((-32, 0), handmade_chunk(true)),
                ((-1, 31), handmade_chunk(false)),
                ((-2, 0), partial),
                ((-3, 0), vec![1, 2, 3]),
            ],
        );
        let (mut states, mut biomes) = (BlockStates::default(), Biomes::default());
        let tile = load_region(&dir, (-1, 0), 0, &mut states, &mut biomes).unwrap();
        assert_eq!(tile.side(), 512);
        assert_eq!(tile.columns().len(), 512 * 512);
        assert_eq!(
            (
                tile.stats.loaded,
                tile.stats.not_full,
                tile.stats.failed,
                tile.stats.missing
            ),
            (2, 1, 1, 1020)
        );
        assert_eq!(tile.stats.from_blocks, 1);
        let name = |states: &BlockStates, c: Column| states.get(c.state).name.clone();
        // Chunk (-32, 0) is the tile's north-west chunk: sand at x ≥ 8 (top 55), water at x < 8.
        assert_eq!(tile.get(9, 2).top, 55);
        assert_eq!(name(&states, tile.get(9, 2)), "minecraft:sand");
        assert_eq!(name(&states, tile.get(1, 1)), "minecraft:water");
        assert!(tile.get(1, 1).is_wet());
        assert!(
            tile.get(15, 15).is_empty(),
            "the handmade chunk's empty column"
        );
        assert_eq!(biomes.name(tile.get(1, 1).biome), "minecraft:ocean");
        // Chunk (-1, 31) is the south-east chunk, read from blocks the same.
        assert_eq!(tile.get(31 * 16 + 9, 31 * 16 + 2), tile.get(9, 2));
        // The partial chunk and the rest stay empty.
        assert!(tile.get(30 * 16 + 9, 2).is_empty());
        assert!(tile.get(200, 200).is_empty());

        // Level 4: one column per chunk, the highest of its blocks (the oak log at 85).
        let coarse = load_region(&dir, (-1, 0), 4, &mut states, &mut biomes).unwrap();
        assert_eq!(coarse.side(), 32);
        assert_eq!(coarse.get(0, 0).top, 85);
        assert_eq!(name(&states, coarse.get(0, 0)), "minecraft:oak_log");
        assert_eq!(coarse.get(31, 31), coarse.get(0, 0));
        assert!(coarse.get(1, 0).is_empty());

        // A region without a file is an empty tile; the listing finds only the one written.
        let none = load_region(&dir, (5, 5), 2, &mut states, &mut biomes).unwrap();
        assert_eq!(none.side(), 128);
        assert!(none.columns().iter().all(Column::is_empty));
        assert_eq!(none.stats.missing, 1024);
        std::fs::write(dir.join("r.9.x.mca"), [0u8; 8192]).unwrap();
        std::fs::write(dir.join("r.7.7.mca"), [0u8; 10]).unwrap();
        assert_eq!(list_regions(&dir).unwrap(), vec![(-1, 0)]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
