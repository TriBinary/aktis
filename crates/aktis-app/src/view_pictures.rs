//! View pictures (M21 task 2): a small picture per saved view of an Image project,
//! `views/NNNN.png` in the project folder. Behaviour: `docs/subsystems/app.md` → "Image
//! workspace".
//!
//! Pictures are taken from the viewport when a view is saved or updated and are kept in
//! memory until the project is saved, like the views themselves (an untitled project has no
//! folder yet). A name is never reused while the project is open and a file is never
//! changed after it's written, so undo can bring back a view with its old picture: Save
//! writes the pictures the views name and deletes the others, keeping a copy in memory.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::Context as _;

use crate::project_dir;
use crate::project_file::View;

/// Folder of the pictures inside a project folder.
pub const DIR: &str = "views";
/// Longest side of a picture in pixels.
pub const SIDE: u32 = 256;

/// A picture's pixels: tightly packed RGBA8.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Pixels, row by row.
    pub rgba: Vec<u8>,
}

/// The open project's view pictures.
#[derive(Debug, Default)]
pub struct ViewPictures {
    /// The project folder pictures not in memory are read from.
    source: Option<PathBuf>,
    /// Pictures taken, read or kept back from deletion, by name (`views/NNNN.png`).
    images: HashMap<String, Picture>,
    /// Names that couldn't be read (not tried again).
    missing: HashSet<String>,
}

/// The number in `views/NNNN.png`; `None` for any other name (which is never read or
/// written, so a hand-edited file can't point outside the folder).
pub fn number(name: &str) -> Option<u32> {
    let digits = name.strip_prefix("views/")?.strip_suffix(".png")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// The name of picture `n`: `views/0007.png`.
pub fn name(n: u32) -> String {
    format!("{DIR}/{n:04}.png")
}

impl ViewPictures {
    /// Starts over for a project opened from `source` (`None` = untitled).
    pub fn reset(&mut self, source: Option<PathBuf>) {
        *self = Self {
            source,
            ..Self::default()
        };
    }

    /// The project folder was renamed from `from` to `to` (Home › Rename).
    pub fn moved(&mut self, from: &Path, to: &Path) {
        if self.source.as_deref() == Some(from) {
            self.source = Some(to.to_owned());
        }
    }

    /// Keeps a picture of full-size RGBA8 pixels (shrunk to [`SIDE`]) under a new name and
    /// returns the name. `views` are the project's views, whose names are taken too.
    pub fn add(&mut self, views: &[View], width: u32, height: u32, rgba: &[u8]) -> String {
        let n = self.used_numbers(views).max().map_or(1, |n| n + 1);
        let name = name(n);
        let (width, height, rgba) = project_dir::downscale(width, height, rgba, SIDE);
        self.images.insert(
            name.clone(),
            Picture {
                width,
                height,
                rgba,
            },
        );
        name
    }

    /// Numbers taken: in memory, by `views` and by files in the source folder.
    fn used_numbers<'a>(&'a self, views: &'a [View]) -> impl Iterator<Item = u32> + 'a {
        let on_disk = self
            .source
            .as_deref()
            .map(|root| picture_files(root).unwrap_or_default())
            .unwrap_or_default();
        self.images
            .keys()
            .map(String::as_str)
            .chain(views.iter().map(|v| v.picture.as_str()))
            .filter_map(number)
            .chain(on_disk.into_iter().map(|(n, _)| n))
    }

    /// The picture called `name`, read from the source folder the first time.
    pub fn get(&mut self, name: &str) -> Option<&Picture> {
        number(name)?;
        if !self.images.contains_key(name) && !self.missing.contains(name) {
            match self.source.as_deref().map(|root| read(&root.join(name))) {
                Some(Ok(p)) => {
                    self.images.insert(name.to_owned(), p);
                }
                Some(Err(e)) => {
                    log::warn!("{e:#}");
                    self.missing.insert(name.to_owned());
                }
                None => {
                    self.missing.insert(name.to_owned());
                }
            }
        }
        self.images.get(name)
    }

    /// Saves the pictures into the project folder `root` (Save, Save As): writes or copies
    /// the ones `views` name that aren't there yet, then deletes the folder's other pictures
    /// (keeping them in memory for undo). `root` becomes the source folder.
    pub fn write(&mut self, root: &Path, views: &[View]) -> anyhow::Result<()> {
        let wanted: HashSet<&str> = views
            .iter()
            .map(|v| v.picture.as_str())
            .filter(|p| number(p).is_some())
            .collect();
        let same = self.source.as_deref() == Some(root);
        let dir = root.join(DIR);
        let mut first_error = None;
        for &name in &wanted {
            let dest = root.join(name);
            if same && dest.exists() {
                continue;
            }
            let result = match self.images.get(name) {
                Some(p) => write_png(&dir, &dest, p),
                None => match self.source.as_deref().map(|s| s.join(name)) {
                    Some(from) if from.exists() => std::fs::create_dir_all(&dir)
                        .and_then(|()| std::fs::copy(&from, &dest).map(|_| ()))
                        .with_context(|| format!("can't copy {}", from.display())),
                    // Lost before (deleted by hand, or from an autosave): nothing to write.
                    _ => Ok(()),
                },
            };
            if let Err(e) = result {
                first_error.get_or_insert(e);
            }
        }
        for (_, path) in picture_files(root).unwrap_or_default() {
            let name = format!("{DIR}/{}", path.file_name().unwrap_or_default().display());
            if wanted.contains(name.as_str()) {
                continue;
            }
            if let std::collections::hash_map::Entry::Vacant(slot) = self.images.entry(name) {
                match read(&path) {
                    Ok(p) => {
                        slot.insert(p);
                    }
                    Err(e) => log::warn!("{e:#}"),
                }
            }
            if let Err(e) = std::fs::remove_file(&path) {
                log::warn!("can't delete {}: {e}", path.display());
            }
        }
        self.source = Some(root.to_owned());
        match first_error {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

/// The pictures in `root/views/` (files named like `0007.png`) with their numbers.
fn picture_files(root: &Path) -> std::io::Result<Vec<(u32, PathBuf)>> {
    let dir = root.join(DIR);
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let file = path
            .file_name()
            .and_then(|f| f.to_str())
            .unwrap_or_default();
        if let Some(n) = number(&format!("{DIR}/{file}")) {
            out.push((n, path));
        }
    }
    Ok(out)
}

fn read(path: &Path) -> anyhow::Result<Picture> {
    let img = ::image::open(path)
        .with_context(|| format!("can't read {}", path.display()))?
        .to_rgba8();
    let (width, height) = img.dimensions();
    Ok(Picture {
        width,
        height,
        rgba: img.into_raw(),
    })
}

/// Writes `p` to `dest` in `dir` through a temporary file.
fn write_png(dir: &Path, dest: &Path, p: &Picture) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("can't create {}", dir.display()))?;
    let tmp = dest.with_extension("png.tmp");
    aktis_render::export::write_png(&tmp, p.width, p.height, &p.rgba)
        .with_context(|| format!("can't write {}", tmp.display()))?;
    std::fs::rename(&tmp, dest).with_context(|| format!("can't write {}", dest.display()))
}

#[cfg(test)]
mod tests;
