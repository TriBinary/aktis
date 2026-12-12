//! An Image project's render history (M9 task 8, ADR 0022): finished renders as
//! `renders/NNNN.png` in the project folder, listed in `renders/index.toml` with how each was
//! made. Path-traced renders also keep their radiance as `NNNN.exr`, and progress snapshots
//! as `NNNN_s0064.png` (M15). The last [`KEEP`] are kept; pinned ones never drop. See
//! `docs/subsystems/app.md` → "Image workspace".

use crate::strings::{fill, tr};
use std::path::{Path, PathBuf};

use aktis_render::export::{self, ImageFormat};
use aktis_scene::Tonemapper;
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
    /// The tonemapper the PNG was made with (M15): exports from the EXR copy use it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tonemapper: Option<Tonemapper>,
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

/// The EXR copy of `file` in the project folder `root` (`0004.png` → `0004.exr`; M15).
pub fn float_copy(root: &Path, file: &str) -> PathBuf {
    RenderHistory::path(root, file).with_extension("exr")
}

/// The render dump of `file` (M15 task 6): `dumps/0004.dump` in the project folder.
pub fn dump_path(root: &Path, file: &str) -> PathBuf {
    root.join(crate::dumps::FOLDER).join(format!(
        "{}.{}",
        file.trim_end_matches(".png"),
        aktis_pt::dump::EXTENSION
    ))
}

/// The render dumps of `file` that exist: `dumps/0004.dump`, or its tiles'
/// `dumps/0004.t01.dump`… (M15 task 9).
pub fn dump_files(root: &Path, file: &str) -> Vec<PathBuf> {
    let path = dump_path(root, file);
    let mut found = crate::dumps::tile_files(&path);
    if path.is_file() {
        found.insert(0, path);
    }
    found
}

/// The files that belong to `file`: its EXR copy and its progress snapshots
/// (`0004_s0064.png`) in `renders/`, and its dumps, those that exist.
pub fn companions(root: &Path, file: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = [float_copy(root, file)]
        .into_iter()
        .filter(|p| p.is_file())
        .chain(dump_files(root, file))
        .collect();
    let stem = file.trim_end_matches(".png");
    let prefix = format!("{stem}_s");
    if let Ok(entries) = std::fs::read_dir(root.join(FOLDER)) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_snapshot = name
                .strip_prefix(&prefix)
                .and_then(|rest| rest.strip_suffix(".png"))
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            if is_snapshot {
                found.push(entry.path());
            }
        }
    }
    found
}

/// Deletes `files` and their [`companions`] from the project folder's `renders/` (missing
/// ones are fine).
pub fn delete_files(root: &Path, files: &[String]) {
    for f in files {
        let mut paths = vec![RenderHistory::path(root, f)];
        paths.extend(companions(root, f));
        for path in paths {
            if let Err(e) = std::fs::remove_file(&path)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                log::warn!("can't delete {}: {e}", path.display());
            }
        }
    }
}

/// Whether `file` can be exported as `format`: always for PNG and JPEG; 16-bit PNG and EXR
/// need its EXR copy (M15 answer 9).
pub fn can_export(root: &Path, file: &str, format: ImageFormat) -> bool {
    !format.wants_radiance() || float_copy(root, file).is_file()
}

/// Exports `entry` from the project folder `root` to `to` as `format` (M15 task 1): PNG is a
/// copy of the render; JPEG re-encodes it; 16-bit PNG and EXR come from the EXR copy
/// (tonemapped with the render's tonemapper for the PNG).
pub fn export(
    root: &Path,
    entry: &RenderEntry,
    format: ImageFormat,
    to: &Path,
) -> anyhow::Result<()> {
    let png = RenderHistory::path(root, &entry.file);
    let fail = || fill(tr().can_t_export_to, &[("path", &to.display())]);
    match format {
        ImageFormat::Png => {
            std::fs::copy(&png, to).with_context(fail)?;
        }
        ImageFormat::Jpeg => {
            let image = image::open(&png).with_context(fail)?.to_rgba8();
            let size = image.dimensions();
            export::write_jpeg(to, size.0, size.1, &image.into_raw()).with_context(fail)?;
        }
        ImageFormat::Png16 | ImageFormat::Exr => {
            let copy = float_copy(root, &entry.file);
            let hdr = export::read_exr(&copy).with_context(fail)?;
            let tonemapper = entry.tonemapper.unwrap_or_default();
            export::save_hdr(to, format, &hdr, Some(tonemapper), &[]).with_context(fail)?;
        }
    }
    Ok(())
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
            tonemapper: None,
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
    fn companions_go_with_their_render_and_exports_convert() {
        let root = std::env::temp_dir().join(format!("aktis-renders-c-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join(FOLDER);
        std::fs::create_dir_all(&dir).unwrap();
        let rgba = [255u8, 128, 0, 255, 0, 0, 0, 255];
        export::write_png(&dir.join("0004.png"), 2, 1, &rgba).unwrap();
        for name in [
            "0004_s0064.png",
            "0004_s0128.png",
            "0004_sx.png",
            "0040_s0064.png",
        ] {
            std::fs::write(dir.join(name), b"png").unwrap();
        }
        std::fs::create_dir_all(root.join(crate::dumps::FOLDER)).unwrap();
        std::fs::write(dump_path(&root, "0004.png"), b"dump").unwrap();
        std::fs::write(dump_path(&root, "0040.png"), b"dump").unwrap();
        let tile = crate::dumps::tile_file(&dump_path(&root, "0004.png"), 1);
        std::fs::write(&tile, b"dump").unwrap();
        let mut found: Vec<String> = companions(&root, "0004.png")
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        found.sort();
        assert_eq!(
            found,
            [
                "0004.dump",
                "0004.t02.dump",
                "0004_s0064.png",
                "0004_s0128.png"
            ]
        );

        // Without an EXR copy only the 8-bit formats.
        let mut e = entry("0004.png");
        e.size = (2, 1);
        assert!(can_export(&root, "0004.png", ImageFormat::Jpeg));
        assert!(!can_export(&root, "0004.png", ImageFormat::Exr));
        let out = root.join("out.jpg");
        export(&root, &e, ImageFormat::Jpeg, &out).unwrap();
        assert_eq!(image::image_dimensions(&out).unwrap(), (2, 1));
        assert!(export(&root, &e, ImageFormat::Png16, &root.join("x.png")).is_err());

        // With one: 16-bit from the radiance through the render's tonemapper; EXR as it is.
        let hdr = export::HdrImage {
            size: (2, 1),
            rgba: vec![[4.0, 1.0, 0.25, 1.0], [0.0, 0.0, 0.0, 0.5]],
        };
        export::save_hdr(
            &float_copy(&root, "0004.png"),
            ImageFormat::Exr,
            &hdr,
            None,
            &[],
        )
        .unwrap();
        e.tonemapper = Some(Tonemapper::Reinhard);
        let out = root.join("out16.png");
        export(&root, &e, ImageFormat::Png16, &out).unwrap();
        let back = image::open(&out).unwrap().to_rgba16().into_raw();
        assert_eq!(back, hdr.to_srgb16(Some(Tonemapper::Reinhard)));
        let out = root.join("out.exr");
        export(&root, &e, ImageFormat::Exr, &out).unwrap();
        assert_eq!(export::read_exr(&out).unwrap(), hdr);

        // Deleting the render takes its companions.
        delete_files(&root, &["0004.png".to_owned()]);
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["0004_sx.png", "0040_s0064.png"]);
        assert!(!dump_path(&root, "0004.png").exists());
        assert!(!tile.exists(), "tile dumps go too");
        assert!(dump_path(&root, "0040.png").exists());
        std::fs::remove_dir_all(&root).unwrap();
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
