//! The writer thread's side of streamed tiled frames (M22 task 7, ADR 0050): a tiled
//! path-traced frame saved as PNG or EXR goes to its files tile by tile through
//! [`TileStream`]s instead of being put together in memory. Every file of the frame (the
//! frame, its EXR copy, its pass PNGs) is a stream, written under `<file>.part` and renamed
//! when the frame ends. The files open at the frame's first tile, which tells the EXR's
//! layers.

use std::path::{Path, PathBuf};

use super::PassLayers;
use aktis_pt::tiles::{Rect, Tile};
use aktis_render::export::{ExrLayer, HdrImage, ImageFormat, PixelRect, TileStream};
use aktis_scene::Tonemapper;

use crate::strings::{fill, tr};

/// The most bytes a frame's streams held after a tile (tests check the bound).
#[cfg(test)]
pub(super) static PEAK_BUFFERED: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// What a streamed frame writes.
#[derive(Debug)]
pub(super) struct StreamPlan {
    pub frame: u32,
    pub path: PathBuf,
    /// PNG, 16-bit PNG or EXR (JPEG frames aren't streamed).
    pub format: ImageFormat,
    pub image: (u32, u32),
    /// The tile grid (the plan's first tile's core).
    pub tile: (u32, u32),
    pub tonemapper: Tonemapper,
    pub exr_copy: Option<PathBuf>,
    pub pass_pngs: bool,
}

/// What a file of the frame takes from each tile.
#[derive(Debug, Clone, Copy)]
enum Feed {
    /// The image (a PNG of the frame).
    Image,
    /// The image and every layer (an EXR).
    All,
    /// One light pass (its PNG).
    Pass(&'static str),
}

/// The streamed frame on the writer thread.
#[derive(Debug)]
pub(super) struct FrameStreams {
    plan: StreamPlan,
    /// Each file: where it goes, its stream (writing `<file>.part`), what it takes.
    open: Vec<(PathBuf, TileStream, Feed)>,
    opened: bool,
}

/// One tile of a streamed frame. Its images cover `tile.render`.
#[derive(Debug)]
pub(super) struct StreamTile {
    pub frame: u32,
    pub tile: Tile,
    /// The image: denoised, or raw.
    pub image: HdrImage,
    /// The raw image when the frame is denoised (the EXR's `noisy` layer); every tile of a
    /// denoised frame brings it.
    pub noisy: Option<HdrImage>,
    pub passes: PassLayers,
}

pub(super) fn part_path(path: &Path) -> PathBuf {
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    PathBuf::from(part)
}

fn pixels(r: Rect) -> PixelRect {
    PixelRect::new(r.x, r.y, r.width, r.height)
}

impl FrameStreams {
    pub fn new(plan: StreamPlan) -> Self {
        Self {
            plan,
            open: Vec::new(),
            opened: false,
        }
    }

    pub fn frame(&self) -> u32 {
        self.plan.frame
    }

    fn fail(path: &Path, e: impl std::fmt::Display) -> String {
        fill(
            tr().can_t_write,
            &[("path", &path.display()), ("e", &e.to_string())],
        )
    }

    /// Opens the files for tiles with `layers` (the image first).
    fn open(&mut self, layers: &[ExrLayer<'_>], passes: &PassLayers) -> Result<(), String> {
        let p = &self.plan;
        let mut files = vec![(p.path.clone(), p.format)];
        files.extend(p.exr_copy.iter().map(|c| (c.clone(), ImageFormat::Exr)));
        for (path, format) in files {
            let part = part_path(&path);
            let (stream, feed) = match format {
                ImageFormat::Exr => (TileStream::exr(&part, p.image, p.tile, layers), Feed::All),
                f => (
                    TileStream::png(
                        &part,
                        p.image,
                        p.tile,
                        f == ImageFormat::Png16,
                        Some(p.tonemapper),
                    ),
                    Feed::Image,
                ),
            };
            let stream = stream.map_err(|e| Self::fail(&path, e))?;
            self.open.push((path, stream, feed));
        }
        if p.pass_pngs {
            for show in aktis_pt::passes::Show::PASSES {
                let name = show.name();
                if passes.iter().any(|(n, ..)| *n == name) {
                    let path = crate::job::pass_png_path(&p.path, name);
                    let stream = TileStream::png(
                        &part_path(&path),
                        p.image,
                        p.tile,
                        false,
                        Some(p.tonemapper),
                    )
                    .map_err(|e| Self::fail(&path, e))?;
                    self.open.push((path, stream, Feed::Pass(name)));
                }
            }
        }
        self.opened = true;
        Ok(())
    }

    /// Writes `tile` to every file (opening them at the first).
    pub fn tile(&mut self, tile: &StreamTile) -> Result<(), String> {
        let mut layers = vec![ExrLayer::rgba("", &tile.image)];
        layers.extend(tile.noisy.as_ref().map(|n| ExrLayer::rgba("noisy", n)));
        layers.extend(aktis_pt::passes::exr_refs(&tile.passes));
        if !self.opened {
            self.open(&layers, &tile.passes)?;
        }
        let (core, from) = (pixels(tile.tile.core), pixels(tile.tile.render));
        for (path, stream, feed) in &mut self.open {
            let result = match *feed {
                Feed::Image | Feed::All => stream.tile(core, from, &layers),
                Feed::Pass(name) => match tile.passes.iter().find(|(n, ..)| *n == name) {
                    Some((_, _, image)) => stream.tile(core, from, &[ExrLayer::rgba(name, image)]),
                    None => Ok(()),
                },
            };
            result.map_err(|e| Self::fail(path, e))?;
        }
        #[cfg(test)]
        PEAK_BUFFERED.fetch_max(self.buffered_bytes(), std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }

    /// Bytes the streams hold.
    #[cfg(test)]
    pub fn buffered_bytes(&self) -> u64 {
        self.open.iter().map(|(_, s, _)| s.buffered_bytes()).sum()
    }

    /// Finishes every file (tiles that never came transparent) and moves it into place.
    pub fn finish(mut self) -> Result<(), String> {
        let open = std::mem::take(&mut self.open);
        let mut result = Ok(());
        for (path, stream, _) in open {
            let part = stream.path().to_owned();
            if result.is_err() {
                drop(stream);
                remove(&part);
                continue;
            }
            result = stream
                .finish()
                .map_err(|e| Self::fail(&path, e))
                .and_then(|()| std::fs::rename(&part, &path).map_err(|e| Self::fail(&path, e)));
            if result.is_err() {
                remove(&part);
            }
        }
        result
    }
}

impl Drop for FrameStreams {
    /// A frame dropped before it finished (cancelled, failed) leaves no `.part` files.
    fn drop(&mut self) {
        for (_, stream, _) in std::mem::take(&mut self.open) {
            let part = stream.path().to_owned();
            drop(stream);
            remove(&part);
        }
    }
}

fn remove(path: &Path) {
    if let Err(e) = std::fs::remove_file(path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("can't delete {}: {e}", path.display());
    }
}
