//! Noticing that the game saved chunks (live reload, M10), and whether it has the world open.
//!
//! [`RegionWatcher`] keeps each watched region file's modification time and size; when they
//! change it reads the file's 8 KiB header (per chunk: location and save time) and reports the
//! watched chunks whose entry changed. Polling, no file-system events: the app polls every
//! 2 s. Reference: Chunky's `MCRegionChangeWatcher` (read for behaviour only).

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::Selection;

/// Bytes of a region file's header: 1024 location entries, then 1024 save times.
const HEADER: usize = 8192;

/// One region file as last seen.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    /// Modification time and length; `None` when the file didn't exist.
    file: Option<(SystemTime, u64)>,
    /// The header; all zero when the file didn't exist or was short.
    header: Box<[u8; HEADER]>,
}

impl Seen {
    fn read(path: &Path) -> Self {
        let file = std::fs::metadata(path)
            .ok()
            .and_then(|m| Some((m.modified().ok()?, m.len())));
        let mut header = Box::new([0; HEADER]);
        if file.is_some()
            && let Ok(mut f) = std::fs::File::open(path)
        {
            // A short file (being written) reads as far as it goes; the rest stays zero.
            let mut filled = 0;
            while filled < HEADER {
                match f.read(&mut header[filled..]) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => filled += n,
                }
            }
        }
        Self { file, header }
    }

    /// The chunk's location and save-time entries.
    fn entry(&self, cx: i32, cz: i32) -> ([u8; 4], [u8; 4]) {
        let i = 4 * (cx.rem_euclid(32) as usize + 32 * cz.rem_euclid(32) as usize);
        let at = |o: usize| self.header[o..o + 4].try_into().expect("4 bytes");
        (at(i), at(4096 + i))
    }
}

/// Watches the region files of a selection's chunks and reports chunks the game saved again.
#[derive(Debug)]
pub struct RegionWatcher {
    dir: PathBuf,
    /// Watched chunks per region.
    chunks: BTreeMap<(i32, i32), Vec<(i32, i32)>>,
    seen: BTreeMap<(i32, i32), Seen>,
}

impl RegionWatcher {
    /// Starts watching the chunks of `selection` in `region_dir` (the files as they are now
    /// count as seen).
    pub fn new(region_dir: impl Into<PathBuf>, selection: &Selection) -> Self {
        let dir = region_dir.into();
        let mut chunks: BTreeMap<(i32, i32), Vec<(i32, i32)>> = BTreeMap::new();
        for (cx, cz) in selection.chunks() {
            chunks
                .entry((cx.div_euclid(32), cz.div_euclid(32)))
                .or_default()
                .push((cx, cz));
        }
        let seen = chunks
            .keys()
            .map(|&r| (r, Seen::read(&region_path(&dir, r))))
            .collect();
        Self { dir, chunks, seen }
    }

    /// The region folder watched.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The watched chunks saved since the last poll (or since [`Self::new`]), sorted. A chunk
    /// removed from its file counts as changed.
    pub fn poll(&mut self) -> Vec<(i32, i32)> {
        let mut changed = BTreeSet::new();
        for (&r, chunks) in &self.chunks {
            let path = region_path(&self.dir, r);
            let old = self.seen.get(&r).expect("seen at start");
            let file = std::fs::metadata(&path)
                .ok()
                .and_then(|m| Some((m.modified().ok()?, m.len())));
            if file == old.file {
                continue;
            }
            let new = Seen::read(&path);
            for &(cx, cz) in chunks {
                if new.entry(cx, cz) != old.entry(cx, cz) {
                    changed.insert((cx, cz));
                }
            }
            self.seen.insert(r, new);
        }
        changed.into_iter().collect()
    }
}

fn region_path(dir: &Path, (rx, rz): (i32, i32)) -> PathBuf {
    dir.join(format!("r.{rx}.{rz}.mca"))
}

/// Whether the game has the save at `root` open: it holds a lock on `session.lock` while a
/// world is open. Checked with a brief shared lock that is released at once; a missing or
/// unreadable file reads as not open. The world is only ever read, either way.
pub fn session_locked(root: &Path) -> bool {
    let path = root.join("session.lock");
    let file = match std::fs::File::open(&path) {
        Ok(f) => f,
        // Windows: the game may open it without read sharing.
        Err(e) if e.raw_os_error() == Some(32) && cfg!(windows) => return true,
        Err(_) => return false,
    };
    match file.try_lock_shared() {
        Ok(()) => false,
        Err(std::fs::TryLockError::WouldBlock) => true,
        Err(std::fs::TryLockError::Error(e)) => {
            log::debug!("{}: {e}", path.display());
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::tests::{chunk, make_world, s, section, write_region};

    fn glass_chunk() -> Vec<u8> {
        chunk(
            "minecraft:full",
            vec![section(
                0,
                fastnbt::Value::List(vec![s("minecraft:glass")]),
                None,
            )],
        )
    }

    /// Moves a file's modification time forward (some file systems keep whole seconds).
    fn bump_mtime(path: &Path) {
        let f = std::fs::File::options().write(true).open(path).unwrap();
        let t = f.metadata().unwrap().modified().unwrap();
        f.set_modified(t + std::time::Duration::from_secs(5))
            .unwrap();
    }

    #[test]
    fn a_rewritten_region_reports_the_changed_chunk() {
        let root = make_world("watch");
        let dir = root.join("dimensions/minecraft/overworld/region");
        let sel = Selection::new(glam::IVec3::new(-16, 0, 0), glam::IVec3::new(31, 15, 15));
        let mut watcher = RegionWatcher::new(&dir, &sel);
        assert!(watcher.poll().is_empty(), "nothing saved yet");

        // The game saves chunk (1,0): the region file is rewritten with a new save time.
        let r00 = region_path(&dir, (0, 0));
        let before = std::fs::read(&r00).unwrap();
        let mut after = before.clone();
        // Chunk (1,0) is entry 1.
        after[4096 + 4..4096 + 8].copy_from_slice(&1_700_000_000u32.to_be_bytes());
        std::fs::write(&r00, &after).unwrap();
        bump_mtime(&r00);
        assert_eq!(watcher.poll(), vec![(1, 0)]);
        assert!(watcher.poll().is_empty(), "reported once");

        // Touched but no chunk saved: nothing.
        bump_mtime(&r00);
        assert!(watcher.poll().is_empty());

        // A chunk removed from its file counts; so does one in a new file.
        std::fs::remove_file(region_path(&dir, (-1, 0))).unwrap();
        assert_eq!(watcher.poll(), vec![(-1, 0)]);
        write_region(&dir, -1, 0, &[((-1, 0), glass_chunk())]);
        assert_eq!(watcher.poll(), vec![(-1, 0)], "location entry is new");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reloading_a_saved_chunk_replaces_its_blocks_only() {
        let root = make_world("reload");
        let world = crate::World::open(&root).unwrap();
        let dim = crate::Dimension::Overworld;
        let sel = Selection::new(glam::IVec3::new(-16, -16, 0), glam::IVec3::new(15, 31, 15));
        let (mut grid, _) = world.load(dim, &sel, |_, _| {}).unwrap();
        let stone = grid.get(glam::IVec3::new(1, 0, 1));
        assert_eq!(grid.states().get(stone).name, "minecraft:stone");
        assert!(grid.biome(glam::IVec3::new(1, 16, 1)).is_some());
        let glass_before = grid.get(glam::IVec3::new(-8, 0, 8));

        // The game saves chunk (0,0) as one glass section.
        let dir = root.join("dimensions/minecraft/overworld/region");
        write_region(&dir, 0, 0, &[((0, 0), glass_chunk())]);
        let stats = world
            .reload_chunks(dim, &mut grid, &[(0, 0), (40, 40)])
            .unwrap();
        assert_eq!(
            stats.loaded, 1,
            "the chunk outside the selection is ignored"
        );
        let glass = grid.get(glam::IVec3::new(1, 0, 1));
        assert_eq!(grid.states().get(glass).name, "minecraft:glass");
        assert_eq!(glass, glass_before, "ids stay valid");
        assert_eq!(grid.states().get(stone).name, "minecraft:stone");
        assert_eq!(
            grid.get(glam::IVec3::new(1, -8, 1)),
            crate::AIR,
            "old section gone"
        );
        assert_eq!(
            grid.biome(glam::IVec3::new(1, 16, 1)),
            None,
            "old biomes gone"
        );
        assert_eq!(
            grid.get(glam::IVec3::new(-8, 0, 8)),
            glass_before,
            "other chunks untouched"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_game_holding_session_lock_is_noticed() {
        let root = make_world("lock");
        assert!(!session_locked(&root), "no session.lock");
        std::fs::write(root.join("session.lock"), "☃").unwrap();
        assert!(!session_locked(&root), "nobody holds it");
        let game = std::fs::File::options()
            .read(true)
            .write(true)
            .open(root.join("session.lock"))
            .unwrap();
        game.lock().unwrap();
        assert!(session_locked(&root));
        game.unlock().unwrap();
        assert!(!session_locked(&root));
        drop(game);
        std::fs::remove_dir_all(root).unwrap();
    }
}
