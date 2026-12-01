//! An Image project's render history (M9 task 8, ADR 0022): finished renders as
//! `renders/NNNN.png` in the project folder, listed in `renders/index.toml` with how each was
//! made. The last [`KEEP`] are kept; pinned ones never drop. See
//! `docs/subsystems/app.md` → "Image workspace".

use std::path::{Path, PathBuf};

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::project_file::EngineChoice;

/// Unpinned renders kept; older ones are deleted when a new one arrives.
pub const KEEP: usize = 20;
/// The folder inside a project folder.
pub const FOLDER: &str = "renders";
/// The index file inside [`FOLDER`].
pub const INDEX: &str = "index.toml";

/// One finished render.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderEntry {
    /// File name inside `renders/` ("0004.png").
    pub file: String,
    /// The engine that made it.
    pub engine: EngineChoice,
    /// Path tracer: samples per pixel it reached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spp: Option<u32>,
    /// Width and height in pixels.
    pub size: (u32, u32),
    /// Render time in seconds.
    pub seconds: f64,
    /// The view it was rendered from, if the camera was on one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
    /// When it finished, in seconds since the Unix epoch.
    pub created: u64,
    /// Kept whatever the count.
    #[serde(default)]
    pub pinned: bool,
    /// Stopped before its sample count (the image as far as it got).
    #[serde(default)]
    pub partial: bool,
}

/// The renders, oldest first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RenderHistory {
    /// Number of the next file.
    next: u32,
    /// Oldest first.
    pub renders: Vec<RenderEntry>,
}

impl RenderHistory {
    /// Reads `renders/index.toml` from the project folder `root`; empty when there is none.
    pub fn read(root: &Path) -> anyhow::Result<Self> {
        let path = root.join(FOLDER).join(INDEX);
        if !path.is_file() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("can't read {}", path.display()))?;
        let mut history: Self = toml::from_str(&text)
            .with_context(|| format!("{} is not a valid render index", path.display()))?;
        // Entries whose file is gone are dropped; numbering never reuses a file.
        let dir = root.join(FOLDER);
        history.renders.retain(|r| dir.join(&r.file).is_file());
        let highest = history
            .renders
            .iter()
            .filter_map(|r| r.file.trim_end_matches(".png").parse::<u32>().ok())
            .max()
            .unwrap_or(0);
        history.next = history.next.max(highest + 1);
        Ok(history)
    }

    /// Writes `renders/index.toml` through a temporary file (creating `renders/`).
    pub fn write(&self, root: &Path) -> anyhow::Result<()> {
        let dir = root.join(FOLDER);
        std::fs::create_dir_all(&dir).with_context(|| format!("can't create {}", dir.display()))?;
        let text = toml::to_string_pretty(self).context("can't write the render index")?;
        let tmp = dir.join(format!("{INDEX}.tmp"));
        let path = dir.join(INDEX);
        std::fs::write(&tmp, text).with_context(|| format!("can't write {}", tmp.display()))?;
        std::fs::rename(&tmp, &path).with_context(|| format!("can't write {}", path.display()))
    }

    /// The path of `file` in the project folder `root`.
    pub fn path(root: &Path, file: &str) -> PathBuf {
        root.join(FOLDER).join(file)
    }

    /// A new file name ("0001.png", "0002.png" …); never one used before.
    pub fn next_file(&mut self) -> String {
        self.next = self.next.max(1);
        let name = format!("{:04}.png", self.next);
        self.next += 1;
        name
    }

    /// Adds a finished render as the newest and returns the files that drop out (the oldest
    /// unpinned beyond [`KEEP`]), for the caller to delete.
    pub fn add(&mut self, entry: RenderEntry) -> Vec<String> {
        self.renders.push(entry);
        let mut dropped = Vec::new();
        while self.renders.iter().filter(|r| !r.pinned).count() > KEEP {
            let at = self
                .renders
                .iter()
                .position(|r| !r.pinned)
                .expect("an unpinned render");
            dropped.push(self.renders.remove(at).file);
        }
        dropped
    }

    /// Forgets `file` and returns its entry.
    pub fn remove(&mut self, file: &str) -> Option<RenderEntry> {
        let at = self.renders.iter().position(|r| r.file == file)?;
        Some(self.renders.remove(at))
    }

    /// Pins or unpins `file`.
    pub fn set_pinned(&mut self, file: &str, pinned: bool) {
        if let Some(r) = self.renders.iter_mut().find(|r| r.file == file) {
            r.pinned = pinned;
        }
    }

    /// The entry for `file`.
    pub fn get(&self, file: &str) -> Option<&RenderEntry> {
        self.renders.iter().find(|r| r.file == file)
    }
}

/// Deletes `files` from the project folder's `renders/` (missing ones are fine).
pub fn delete_files(root: &Path, files: &[String]) {
    for f in files {
        let path = RenderHistory::path(root, f);
        if let Err(e) = std::fs::remove_file(&path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("can't delete {}: {e}", path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(file: &str) -> RenderEntry {
        RenderEntry {
            file: file.to_owned(),
            engine: EngineChoice::PathTracer,
            spp: Some(256),
            size: (1920, 1080),
            seconds: 12.5,
            view: None,
            created: 1,
            pinned: false,
            partial: false,
        }
    }

    #[test]
    fn numbering_cap_and_pins() {
        let mut h = RenderHistory::default();
        assert_eq!(h.next_file(), "0001.png");
        assert_eq!(h.next_file(), "0002.png");
        let mut h = RenderHistory::default();
        let mut dropped = Vec::new();
        for _ in 0..KEEP {
            let f = h.next_file();
            dropped.extend(h.add(entry(&f)));
        }
        assert!(dropped.is_empty());
        h.set_pinned("0001.png", true);
        let f = h.next_file();
        assert!(h.add(entry(&f)).is_empty(), "the pinned one doesn't count");
        let f = h.next_file();
        assert_eq!(h.add(entry(&f)), ["0002.png"], "the oldest unpinned goes");
        assert_eq!(h.renders.len(), KEEP + 1);
        assert!(h.get("0001.png").is_some_and(|r| r.pinned));
        h.set_pinned("0001.png", false);
        let f = h.next_file();
        assert_eq!(
            h.add(entry(&f)),
            ["0001.png", "0003.png"],
            "unpinned: back in the count"
        );
        assert_eq!(h.renders.len(), KEEP);
        assert_eq!(
            h.remove("0004.png").map(|r| r.file),
            Some("0004.png".to_owned())
        );
        assert!(h.remove("0004.png").is_none());
    }

    #[test]
    fn index_round_trips_and_skips_missing_files() {
        let root = std::env::temp_dir().join(format!("aktis-renders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        assert_eq!(
            RenderHistory::read(&root).unwrap(),
            RenderHistory::default()
        );

        let mut h = RenderHistory::default();
        for _ in 0..3 {
            let f = h.next_file();
            let mut e = entry(&f);
            e.view = Some("Gate".to_owned());
            e.partial = f == "0002.png";
            h.add(e);
        }
        h.set_pinned("0003.png", true);
        h.write(&root).unwrap();
        for r in &h.renders {
            std::fs::write(RenderHistory::path(&root, &r.file), b"png").unwrap();
        }
        assert_eq!(RenderHistory::read(&root).unwrap(), h);

        // A file deleted by hand drops its entry; numbering carries on past it.
        delete_files(&root, &["0003.png".to_owned(), "9999.png".to_owned()]);
        let mut back = RenderHistory::read(&root).unwrap();
        assert_eq!(back.renders.len(), 2);
        assert_eq!(back.next_file(), "0004.png");
        assert!(!root.join(FOLDER).join("index.toml.tmp").exists());
        std::fs::write(root.join(FOLDER).join(INDEX), "renders = 5").unwrap();
        assert!(RenderHistory::read(&root).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
