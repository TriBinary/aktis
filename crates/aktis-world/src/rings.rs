//! Counting the chunks a save has around a centre, from region-file headers only (M8
//! task 3: the app's memory estimate sizes the detail radius with it).
//!
//! A region file starts with 1 024 four-byte locations, one per chunk (offset in 4 KiB
//! sectors, then a sector count); a zero location means the chunk was never saved. Reading
//! that 4 KiB header per region is all this needs: no chunk is decompressed, so chunks that
//! exist but aren't fully generated count too.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use std::collections::BTreeMap;

use crate::{ChunkSet, WorldError};

/// `rings[d]` = chunks saved at Chebyshev distance `d` (in chunks) from `center`, for `d` in
/// `0..=radius`. A missing region file has no chunks; an unreadable or short header counts
/// its chunks as missing (logged).
pub(crate) fn chunk_rings(
    region_dir: &Path,
    center: (i32, i32),
    radius: i32,
) -> Result<Vec<u64>, WorldError> {
    let r = radius.max(0);
    let mut rings = vec![0u64; r as usize + 1];
    let (cx, cz) = center;
    let (rx0, rx1) = ((cx - r).div_euclid(32), (cx + r).div_euclid(32));
    let (rz0, rz1) = ((cz - r).div_euclid(32), (cz + r).div_euclid(32));
    for rz in rz0..=rz1 {
        for rx in rx0..=rx1 {
            let path = region_dir.join(format!("r.{rx}.{rz}.mca"));
            let Some(header) = read_header(&path)? else {
                continue;
            };
            for (i, loc) in header.as_chunks::<4>().0.iter().enumerate() {
                if *loc == [0, 0, 0, 0] {
                    continue;
                }
                let (x, z) = (rx * 32 + (i % 32) as i32, rz * 32 + (i / 32) as i32);
                let d = (x - cx).abs().max((z - cz).abs());
                if d <= r {
                    rings[d as usize] += 1;
                }
            }
        }
    }
    Ok(rings)
}

/// How many chunks of `set` are saved (non-zero header locations).
pub(crate) fn saved_in(region_dir: &Path, set: &ChunkSet) -> Result<u64, WorldError> {
    let mut by_region: BTreeMap<(i32, i32), Vec<(i32, i32)>> = BTreeMap::new();
    for (x, z) in set.iter() {
        by_region
            .entry((x.div_euclid(32), z.div_euclid(32)))
            .or_default()
            .push((x, z));
    }
    let mut n = 0;
    for ((rx, rz), chunks) in by_region {
        let path = region_dir.join(format!("r.{rx}.{rz}.mca"));
        let Some(header) = read_header(&path)? else {
            continue;
        };
        let locs = header.as_chunks::<4>().0;
        n += chunks
            .iter()
            .filter(|(x, z)| {
                locs[(z.rem_euclid(32) * 32 + x.rem_euclid(32)) as usize] != [0, 0, 0, 0]
            })
            .count() as u64;
    }
    Ok(n)
}

/// The 4 KiB location table, `None` for a missing or unreadable file.
fn read_header(path: &Path) -> Result<Option<[u8; 4096]>, WorldError> {
    let mut f = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut header = [0u8; 4096];
    match f.read_exact(&mut header) {
        Ok(()) => Ok(Some(header)),
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
            log::warn!("{}: region header too short", path.display());
            Ok(None)
        }
        Err(e) => Err(e.into()),
    }
}

/// Chunks within each radius: `cumulative(rings)[r]` = chunks at distance ≤ `r`.
pub fn cumulative(rings: &[u64]) -> Vec<u64> {
    rings
        .iter()
        .scan(0, |sum, &n| {
            *sum += n;
            Some(*sum)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::tests::write_region;

    #[test]
    fn rings_count_saved_chunks_by_distance() {
        let dir = std::env::temp_dir().join(format!("aktis-world-rings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let data = vec![1u8, 2, 3];
        // Centre (0, 0): itself, two at distance 1 (one across the region edge at x = -1),
        // one at distance 3, one at distance 40 (outside radius 5, in r.1.0).
        write_region(
            &dir,
            0,
            0,
            &[
                ((0, 0), data.clone()),
                ((1, 1), data.clone()),
                ((3, 0), data.clone()),
            ],
        );
        write_region(&dir, -1, 0, &[((-1, 0), data.clone())]);
        write_region(&dir, 1, 0, &[((40, 0), data.clone())]);
        // A truncated region file counts as empty.
        std::fs::write(dir.join("r.-1.-1.mca"), [1u8; 100]).unwrap();

        let rings = chunk_rings(&dir, (0, 0), 5).unwrap();
        assert_eq!(rings, [1, 2, 0, 1, 0, 0]);
        assert_eq!(cumulative(&rings), [1, 3, 3, 4, 4, 4]);
        assert_eq!(chunk_rings(&dir, (0, 0), 0).unwrap(), [1]);
        // Off-centre: from (40, 0) the chunk at 40 is the centre, (3, 0) is 37 away.
        let far = chunk_rings(&dir, (40, 0), 37).unwrap();
        assert_eq!((far[0], far[37], far.iter().sum::<u64>()), (1, 1, 2));
        // A chunk set counts its saved chunks: (0, 0), (1, 1), (-1, 0) of these 6.
        let set = ChunkSet::from_runs([[0, -1, 2], [1, 1, 1], [-1, 0, 0]]);
        assert_eq!(saved_in(&dir, &set).unwrap(), 3);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
