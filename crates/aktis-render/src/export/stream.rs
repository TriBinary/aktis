//! Streamed output of tiled frames (M22 task 7, ADR 0050): a [`TileStream`] writes a file as
//! the tiles of a frame come in, so a frame far larger than memory never exists whole.
//!
//! | Format | How | Holds |
//! |---|---|---|
//! | PNG (8- or 16-bit) | rows go out a band (one row of tiles) at a time | the bands begun and not written yet |
//! | EXR | a tiled EXR whose tiles are the frame's tiles, in any order | the tile being compressed (a new one waits for it) |
//!
//! Tiles must lie on one grid: the stream's tile size from the top left, the last column and
//! row cut by the image's edge (what the path tracer's `TilePlan` makes). [`TileStream::finish`] fills tiles that never came with transparent black, so a
//! stopped render's file is complete. Dropping a stream without finishing leaves a broken
//! file, which the caller deletes.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;

use aktis_scene::Tonemapper;

use super::{ExportError, ExrLayer, display_pixel};

/// A rectangle of pixels in an image.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct PixelRect {
    /// Left column.
    pub x: u32,
    /// Top row.
    pub y: u32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

impl PixelRect {
    /// The rectangle at `(x, y)` of `width` × `height`.
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Number of pixels.
    pub const fn pixels(&self) -> u64 {
        self.width as u64 * self.height as u64
    }

    /// Whether `other` lies inside this rectangle.
    pub const fn contains(&self, other: &PixelRect) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.x + other.width <= self.x + self.width
            && other.y + other.height <= self.y + self.height
    }
}

/// A file written tile by tile (see the module docs).
#[derive(Debug)]
pub struct TileStream {
    path: PathBuf,
    image: (u32, u32),
    tile: (u32, u32),
    kind: Kind,
}

#[derive(Debug)]
enum Kind {
    Png(PngStream),
    Exr(ExrStream),
}

impl TileStream {
    /// A PNG of `image` (8-bit, or 16-bit when `sixteen`) at `path`, fed tiles of `tile`;
    /// pixels go through `tonemapper` (`None`: already display values, see
    /// [`super::HdrImage::to_srgb8`]).
    pub fn png(
        path: &Path,
        image: (u32, u32),
        tile: (u32, u32),
        sixteen: bool,
        tonemapper: Option<Tonemapper>,
    ) -> Result<Self, ExportError> {
        let (image, tile) = check_grid(path, image, tile)?;
        let file = File::create(path).map_err(io_err(path))?;
        let mut encoder = png::Encoder::new(BufWriter::new(file), image.0, image.1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(if sixteen {
            png::BitDepth::Sixteen
        } else {
            png::BitDepth::Eight
        });
        encoder.set_compression(png::Compression::Fast);
        let writer = encoder
            .write_header()
            .and_then(png::Writer::into_stream_writer)
            .map_err(png_err(path))?;
        Ok(Self {
            path: path.to_owned(),
            image,
            tile,
            kind: Kind::Png(PngStream {
                writer: Some(writer),
                sixteen,
                tonemapper,
                next: 0,
                bands: BTreeMap::new(),
            }),
        })
    }

    /// A tiled EXR of `image` at `path` with tiles of `tile` and the channels of `layers`
    /// (named as [`super::write_exr`] names them; their images are not read here): 32-bit
    /// float, ZIP compressed.
    pub fn exr(
        path: &Path,
        image: (u32, u32),
        tile: (u32, u32),
        layers: &[ExrLayer<'_>],
    ) -> Result<Self, ExportError> {
        use exr::math::RoundingMode;
        use exr::meta::BlockDescription;
        use exr::meta::attribute::LevelMode;
        use exr::meta::header::Header;
        use exr::prelude::*;

        let (image, tile) = check_grid(path, image, tile)?;
        let mut named: Vec<(String, usize, usize)> = Vec::new();
        for (l, layer) in layers.iter().enumerate() {
            for (c, name) in layer.channels.iter().take(4).enumerate() {
                let name = if layer.name.is_empty() {
                    (*name).to_owned()
                } else {
                    format!("{}.{name}", layer.name)
                };
                named.push((name, l, c));
            }
        }
        // EXR channels are sorted by name.
        named.sort_by(|a, b| a.0.cmp(&b.0));
        if named.is_empty() {
            return Err(ExportError::Size {
                width: image.0,
                height: image.1,
                len: 0,
            });
        }
        let descriptions = named
            .iter()
            .map(|(n, ..)| ChannelDescription::new(n.as_str(), SampleType::F32, false))
            .collect();
        let size = Vec2(image.0 as usize, image.1 as usize);
        let header = Header::new(Text::default(), size, descriptions)
            .with_attributes(LayerAttributes::default())
            .with_encoding(
                Compression::ZIP16,
                BlockDescription::Tiles(TileDescription {
                    tile_size: Vec2(tile.0 as usize, tile.1 as usize),
                    level_mode: LevelMode::Singular,
                    rounding_mode: RoundingMode::Down,
                }),
                LineOrder::Unspecified,
            );
        let channels = header.channels.clone();
        let file = BufWriter::new(File::create(path).map_err(io_err(path))?);
        // A rendezvous: a tile is handed over only when the thread is done with the last,
        // so at most one waits to be compressed.
        let (tx, rx) = mpsc::sync_channel::<Option<(usize, exr::block::UncompressedBlock)>>(0);
        let in_flight = Arc::new(AtomicU64::new(0));
        let flight = Arc::clone(&in_flight);
        let thread = std::thread::Builder::new()
            .name("aktis exr stream".into())
            .spawn(move || write_exr_tiles(file, header, &rx, &flight))
            .map_err(io_err(path))?;
        Ok(Self {
            path: path.to_owned(),
            image,
            tile,
            kind: Kind::Exr(ExrStream {
                tx: Some(tx),
                thread: Some(thread),
                channels,
                order: named.into_iter().map(|(_, l, c)| (l, c)).collect(),
                layers: layers.len(),
                in_flight,
            }),
        })
    }

    /// The file's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Writes the tile `core` (one of the grid's tiles) from `layers`, whose images cover
    /// `from` (which contains `core`). A PNG reads the first layer; an EXR every layer it
    /// was made with, in that order.
    pub fn tile(
        &mut self,
        core: PixelRect,
        from: PixelRect,
        layers: &[ExrLayer<'_>],
    ) -> Result<(), ExportError> {
        let (tw, th) = self.tile;
        let fits = core.x.is_multiple_of(tw)
            && core.y.is_multiple_of(th)
            && core.x < self.image.0
            && core.y < self.image.1
            && core.width == tw.min(self.image.0 - core.x)
            && core.height == th.min(self.image.1 - core.y)
            && from.contains(&core)
            && from.x + from.width <= self.image.0
            && from.y + from.height <= self.image.1;
        let wanted = match &self.kind {
            Kind::Png(_) => 1,
            Kind::Exr(e) => e.layers,
        };
        let covered = layers.len() >= wanted
            && layers[..wanted]
                .iter()
                .all(|l| l.image.size == (from.width, from.height));
        if !fits || !covered {
            return Err(ExportError::Tile {
                path: self.path.display().to_string(),
                x: core.x,
                y: core.y,
            });
        }
        match &mut self.kind {
            Kind::Png(p) => p.tile(&self.path, self.image, self.tile, core, from, layers[0]),
            Kind::Exr(e) => e.tile(&self.path, self.image, self.tile, core, from, layers),
        }
    }

    /// Bytes the stream holds now (bands not written yet, tiles being compressed).
    pub fn buffered_bytes(&self) -> u64 {
        match &self.kind {
            Kind::Png(p) => p.bands.values().map(|b| b.data.len() as u64).sum(),
            Kind::Exr(e) => e.in_flight.load(Ordering::Relaxed),
        }
    }

    /// Writes the tiles that never came as transparent black and closes the file.
    pub fn finish(mut self) -> Result<(), ExportError> {
        let path = std::mem::take(&mut self.path);
        match &mut self.kind {
            Kind::Png(p) => p.finish(&path, self.image, self.tile),
            Kind::Exr(e) => e.finish(&path),
        }
    }
}

fn io_err(path: &Path) -> impl FnOnce(std::io::Error) -> ExportError + '_ {
    move |source| ExportError::Io {
        path: path.display().to_string(),
        source,
    }
}

fn png_err(path: &Path) -> impl FnOnce(png::EncodingError) -> ExportError + '_ {
    move |source| ExportError::Png {
        path: path.display().to_string(),
        source,
    }
}

/// Width and height.
type Size = (u32, u32);

/// The image and tile size, the tile clamped to the image; an empty image is an error.
fn check_grid(
    path: &Path,
    image: (u32, u32),
    tile: (u32, u32),
) -> Result<(Size, Size), ExportError> {
    if image.0 == 0 || image.1 == 0 || tile.0 == 0 || tile.1 == 0 {
        return Err(ExportError::Tile {
            path: path.display().to_string(),
            x: 0,
            y: 0,
        });
    }
    Ok((image, (tile.0.min(image.0), tile.1.min(image.1))))
}

/// A PNG streamed a band (one row of tiles) at a time.
struct PngStream {
    writer: Option<png::StreamWriter<'static, BufWriter<File>>>,
    sixteen: bool,
    tonemapper: Option<Tonemapper>,
    /// The next band to write.
    next: u32,
    /// Bands begun and not written yet.
    bands: BTreeMap<u32, Band>,
}

impl std::fmt::Debug for PngStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PngStream")
            .field("sixteen", &self.sixteen)
            .field("next", &self.next)
            .field("bands", &self.bands.len())
            .finish_non_exhaustive()
    }
}

/// One row of tiles of a PNG: its rows' bytes, and which of its tiles came.
struct Band {
    data: Vec<u8>,
    came: Vec<bool>,
}

impl PngStream {
    fn bytes_per_pixel(&self) -> usize {
        if self.sixteen { 8 } else { 4 }
    }

    fn tile(
        &mut self,
        path: &Path,
        image: (u32, u32),
        tile: (u32, u32),
        core: PixelRect,
        from: PixelRect,
        layer: ExrLayer<'_>,
    ) -> Result<(), ExportError> {
        let bpp = self.bytes_per_pixel();
        let row = image.0 as usize * bpp;
        let b = core.y / tile.1;
        let rows = tile.1.min(image.1 - b * tile.1) as usize;
        let columns = image.0.div_ceil(tile.0) as usize;
        let band = self.bands.entry(b).or_insert_with(|| Band {
            data: vec![0; row * rows],
            came: vec![false; columns],
        });
        let (tonemapper, sixteen) = (self.tonemapper, self.sixteen);
        let src = &layer.image.rgba;
        for r in 0..core.height as usize {
            let s = (core.y as usize + r - from.y as usize) * from.width as usize
                + (core.x - from.x) as usize;
            let d = r * row + core.x as usize * bpp;
            let out = &mut band.data[d..d + core.width as usize * bpp];
            for (px, p) in out.chunks_exact_mut(bpp).zip(&src[s..]) {
                let v = display_pixel(*p, tonemapper);
                if sixteen {
                    for (o, v) in px.as_chunks_mut::<2>().0.iter_mut().zip(v) {
                        o.copy_from_slice(&((v * 65535.0).round() as u16).to_be_bytes());
                    }
                } else {
                    for (o, v) in px.iter_mut().zip(v) {
                        *o = (v * 255.0).round() as u8;
                    }
                }
            }
        }
        band.came[(core.x / tile.0) as usize] = true;
        // Write every band in order that is whole.
        while self
            .bands
            .get(&self.next)
            .is_some_and(|b| b.came.iter().all(|&c| c))
        {
            let band = self.bands.remove(&self.next).expect("checked");
            self.write(path, &band.data)?;
            self.next += 1;
        }
        Ok(())
    }

    fn write(&mut self, path: &Path, bytes: &[u8]) -> Result<(), ExportError> {
        let writer = self.writer.as_mut().ok_or_else(|| ExportError::Tile {
            path: path.display().to_string(),
            x: 0,
            y: 0,
        })?;
        writer.write_all(bytes).map_err(io_err(path))
    }

    fn finish(
        &mut self,
        path: &Path,
        image: (u32, u32),
        tile: (u32, u32),
    ) -> Result<(), ExportError> {
        let count = image.1.div_ceil(tile.1);
        let blank = vec![0u8; image.0 as usize * self.bytes_per_pixel()];
        for b in self.next..count {
            match self.bands.remove(&b) {
                Some(band) => self.write(path, &band.data)?,
                None => {
                    for _ in 0..tile.1.min(image.1 - b * tile.1) {
                        self.write(path, &blank)?;
                    }
                }
            }
        }
        self.next = count;
        match self.writer.take() {
            Some(w) => w.finish().map_err(png_err(path)),
            None => Ok(()),
        }
    }
}

/// A tiled EXR, compressed and written on its own thread.
#[derive(Debug)]
struct ExrStream {
    /// Tiles (index in increasing-y order, block); `None` finishes the file. Closing the
    /// channel without it abandons the file.
    tx: Option<mpsc::SyncSender<Option<(usize, exr::block::UncompressedBlock)>>>,
    thread: Option<JoinHandle<exr::error::UnitResult>>,
    channels: exr::meta::attribute::ChannelList,
    /// For each EXR channel (sorted by name): its layer and component.
    order: Vec<(usize, usize)>,
    /// Layers each tile brings.
    layers: usize,
    /// Uncompressed bytes sent and not written yet.
    in_flight: Arc<AtomicU64>,
}

impl ExrStream {
    fn tile(
        &mut self,
        path: &Path,
        image: (u32, u32),
        tile: (u32, u32),
        core: PixelRect,
        from: PixelRect,
        layers: &[ExrLayer<'_>],
    ) -> Result<(), ExportError> {
        use exr::block::{BlockIndex, UncompressedBlock};
        use exr::math::Vec2;
        let index = BlockIndex {
            layer: 0,
            pixel_position: Vec2(core.x as usize, core.y as usize),
            pixel_size: Vec2(core.width as usize, core.height as usize),
            level: Vec2(0, 0),
        };
        let mut samples = Vec::with_capacity(core.width as usize);
        let block = UncompressedBlock::from_lines(&self.channels, index, |line| {
            let (l, c) = self.order[line.location.channel];
            let src = &layers[l].image.rgba;
            let y = line.location.position.y() - from.y as usize;
            let x = line.location.position.x() - from.x as usize;
            let s = y * from.width as usize + x;
            samples.clear();
            samples.extend(src[s..s + line.location.sample_count].iter().map(|p| p[c]));
            line.write_samples_from_slice(&samples)
                .expect("the line is as long as the samples");
        });
        let columns = image.0.div_ceil(tile.0) as usize;
        let at = (core.y / tile.1) as usize * columns + (core.x / tile.0) as usize;
        let bytes = block.data.len() as u64;
        self.in_flight.fetch_add(bytes, Ordering::Relaxed);
        let sent = self
            .tx
            .as_ref()
            .is_some_and(|tx| tx.send(Some((at, block))).is_ok());
        if sent {
            return Ok(());
        }
        // The writer thread stopped: its error says why.
        self.in_flight.fetch_sub(bytes, Ordering::Relaxed);
        self.tx = None;
        Err(self.join(path).err().unwrap_or_else(|| ExportError::Exr {
            path: path.display().to_string(),
            source: exr::error::Error::Aborted,
        }))
    }

    fn join(&mut self, path: &Path) -> Result<(), ExportError> {
        let exr_err = |source| ExportError::Exr {
            path: path.display().to_string(),
            source,
        };
        match self.thread.take().map(JoinHandle::join) {
            Some(Ok(result)) => result.map_err(exr_err),
            Some(Err(_)) => Err(exr_err(exr::error::Error::Invalid(
                "the writer panicked".into(),
            ))),
            None => Ok(()),
        }
    }

    fn finish(&mut self, path: &Path) -> Result<(), ExportError> {
        if let Some(tx) = self.tx.take() {
            // A failed send means the thread already stopped; joining tells why.
            let _ = tx.send(None);
        }
        self.join(path)
    }
}

impl Drop for ExrStream {
    fn drop(&mut self) {
        // Closing the channel without finishing abandons the file; wait so it is closed
        // before the caller deletes it.
        self.tx = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The EXR writer thread: writes the tiles as they come, then blank tiles for the rest.
fn write_exr_tiles(
    file: BufWriter<File>,
    header: exr::meta::header::Header,
    rx: &mpsc::Receiver<Option<(usize, exr::block::UncompressedBlock)>>,
    in_flight: &AtomicU64,
) -> exr::error::UnitResult {
    use exr::block::writer::ChunksWriter;
    use exr::block::{UncompressedBlock, enumerate_ordered_header_block_indices};
    let mut headers = exr::prelude::SmallVec::new();
    headers.push(header);
    exr::block::write(file, headers, true, |meta, writer| {
        let mut written = vec![false; meta.headers[0].chunk_count];
        loop {
            match rx.recv() {
                Ok(Some((at, block))) => {
                    let bytes = block.data.len() as u64;
                    let chunk = block.compress_to_chunk(&meta.headers);
                    in_flight.fetch_sub(bytes, Ordering::Relaxed);
                    if written.get(at).copied().unwrap_or(true) {
                        return Err(exr::error::Error::Invalid("tile written twice".into()));
                    }
                    writer.write_chunk(at, chunk?)?;
                    written[at] = true;
                }
                Ok(None) => break,
                Err(_) => return Err(exr::error::Error::Aborted),
            }
        }
        let per_pixel = meta.headers[0].channels.bytes_per_pixel;
        for (at, index) in enumerate_ordered_header_block_indices(&meta.headers) {
            if written[at] {
                continue;
            }
            let block = UncompressedBlock {
                index,
                data: vec![0; index.pixel_size.area() * per_pixel],
            };
            writer.write_chunk(at, block.compress_to_chunk(&meta.headers)?)?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::{HdrImage, read_exr_channels, read_exr_layer, write_exr};

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("aktis-stream-{}-{name}", std::process::id()))
    }

    /// An image whose pixels differ, with values above 1 and partial alpha.
    fn picture(size: (u32, u32), seed: f32) -> HdrImage {
        let rgba = (0..size.0 * size.1)
            .map(|i| {
                let f = i as f32 + seed;
                let a = [1.0, 0.5, 0.0, 0.25][i as usize % 4];
                [
                    (f * 0.37).sin().abs() * 3.0 * a,
                    (f * 0.11).cos().abs() * a,
                    (f * 0.05) % 2.0 * a,
                    a,
                ]
            })
            .collect();
        HdrImage { size, rgba }
    }

    fn crop(image: &HdrImage, r: PixelRect) -> HdrImage {
        let mut rgba = Vec::with_capacity(r.pixels() as usize);
        for y in r.y..r.y + r.height {
            let s = (y * image.size.0 + r.x) as usize;
            rgba.extend_from_slice(&image.rgba[s..s + r.width as usize]);
        }
        HdrImage {
            size: (r.width, r.height),
            rgba,
        }
    }

    /// The grid's tiles (row-major) with their cores grown by 2 pixels.
    fn tiles(image: (u32, u32), tile: (u32, u32)) -> Vec<(PixelRect, PixelRect)> {
        let mut out = Vec::new();
        for y in (0..image.1).step_by(tile.1 as usize) {
            for x in (0..image.0).step_by(tile.0 as usize) {
                let core = PixelRect::new(x, y, tile.0.min(image.0 - x), tile.1.min(image.1 - y));
                let fx = x.saturating_sub(2);
                let fy = y.saturating_sub(2);
                let right = (x + core.width + 2).min(image.0);
                let bottom = (y + core.height + 2).min(image.1);
                out.push((core, PixelRect::new(fx, fy, right - fx, bottom - fy)));
            }
        }
        out
    }

    /// `image` with the pixels outside the first `done` tiles cleared.
    fn only(image: &HdrImage, grid: &[(PixelRect, PixelRect)], done: usize) -> HdrImage {
        let mut out = HdrImage {
            size: image.size,
            rgba: vec![[0.0; 4]; image.rgba.len()],
        };
        for (core, _) in &grid[..done] {
            for y in core.y..core.y + core.height {
                for x in core.x..core.x + core.width {
                    let i = (y * image.size.0 + x) as usize;
                    out.rgba[i] = image.rgba[i];
                }
            }
        }
        out
    }

    const SIZE: (u32, u32) = (37, 23);
    const TILE: (u32, u32) = (10, 8);

    #[test]
    fn streamed_pngs_match_whole_ones() {
        let image = picture(SIZE, 0.0);
        let grid = tiles(SIZE, TILE);
        let tm = Some(Tonemapper::Aces);
        for (sixteen, done) in [(false, grid.len()), (true, grid.len()), (false, 5)] {
            let path = temp(&format!("png-{sixteen}-{done}.png"));
            let mut stream = TileStream::png(&path, SIZE, TILE, sixteen, tm).unwrap();
            let band = SIZE.0 as u64 * u64::from(TILE.1) * if sixteen { 8 } else { 4 };
            for (core, from) in &grid[..done] {
                let part = crop(&image, *from);
                stream
                    .tile(*core, *from, &[ExrLayer::rgba("", &part)])
                    .unwrap();
                assert!(stream.buffered_bytes() <= band, "one band at most");
            }
            stream.finish().unwrap();
            let back = image::open(&path).unwrap();
            let _ = std::fs::remove_file(&path);
            let want = only(&image, &grid, done);
            if sixteen {
                assert_eq!(back.to_rgba16().into_raw(), want.to_srgb16(tm));
            } else {
                assert_eq!(back.to_rgba8().into_raw(), want.to_srgb8(tm));
            }
        }
    }

    #[test]
    fn streamed_exrs_match_whole_ones_in_any_order() {
        let image = picture(SIZE, 0.0);
        let normal = picture(SIZE, 7.0);
        let grid = tiles(SIZE, TILE);
        let layers = [
            ExrLayer::rgba("", &image),
            ExrLayer {
                name: "normal",
                image: &normal,
                channels: ExrLayer::XYZ,
            },
        ];
        let whole = temp("whole.exr");
        write_exr(&whole, &layers).unwrap();
        for done in [grid.len(), 4] {
            let path = temp(&format!("stream-{done}.exr"));
            let mut stream = TileStream::exr(&path, SIZE, TILE, &layers).unwrap();
            // Backwards: the file takes tiles in any order.
            let sent: Vec<_> = grid[..done].iter().rev().collect();
            for (core, from) in sent {
                let (a, b) = (crop(&image, *from), crop(&normal, *from));
                let parts = [
                    ExrLayer::rgba("", &a),
                    ExrLayer {
                        name: "normal",
                        image: &b,
                        channels: ExrLayer::XYZ,
                    },
                ];
                stream.tile(*core, *from, &parts).unwrap();
            }
            stream.finish().unwrap();
            let beauty = read_exr_layer(&path, "").unwrap();
            let n = read_exr_channels(&path, "normal", ExrLayer::XYZ).unwrap();
            let _ = std::fs::remove_file(&path);
            if done == grid.len() {
                assert_eq!(beauty, read_exr_layer(&whole, "").unwrap());
                assert_eq!(
                    n,
                    read_exr_channels(&whole, "normal", ExrLayer::XYZ).unwrap()
                );
            } else {
                let want = only(&image, &grid, done);
                let tail: Vec<_> = (done..grid.len()).collect();
                assert_eq!(&beauty.rgba[..10], &want.rgba[..10]);
                let (last, _) = grid[*tail.last().unwrap()];
                let i = (last.y * SIZE.0 + last.x) as usize;
                assert_eq!(beauty.rgba[i], [0.0; 4], "missing tiles are transparent");
                for (a, b) in beauty.rgba.iter().zip(&want.rgba) {
                    assert_eq!(a, b);
                }
            }
        }
        let _ = std::fs::remove_file(&whole);
    }

    #[test]
    fn tiles_off_the_grid_are_refused() {
        let image = picture(SIZE, 0.0);
        let path = temp("refuse.png");
        let mut stream = TileStream::png(&path, SIZE, TILE, false, None).unwrap();
        let core = PixelRect::new(5, 0, 10, 8);
        let err = stream
            .tile(core, core, &[ExrLayer::rgba("", &crop(&image, core))])
            .unwrap_err();
        assert!(matches!(err, ExportError::Tile { x: 5, .. }), "{err}");
        drop(stream);
        let _ = std::fs::remove_file(&path);
    }
}
