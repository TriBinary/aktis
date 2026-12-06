//! Tiled rendering (M15 task 9, ADR 0033): an image too large for the GPU's texture or
//! storage-buffer limits is rendered as tiles, one after the other, each to its full sample
//! count, and pasted into the whole image on the CPU.
//!
//! [`TilePlan::new`] splits an image into equal tiles that fit a [`Limit`]
//! ([`PathTracer::tile_limit`](crate::PathTracer::tile_limit)). Each tile has a *core*, the
//! pixels it contributes, and a *render* rectangle, the core grown by a margin for the
//! denoiser ([`DENOISE_MARGIN`]) so that per-tile denoising leaves no seams. The engine
//! traces a tile with the whole image's camera and pixel seeds
//! ([`PathTracer::set_tile`](crate::PathTracer::set_tile)), so a tile's samples are the
//! samples the untiled render takes at those pixels. [`Assembly`] collects the tiles' images
//! and pass layers.

use aktis_render::export::HdrImage;

use crate::passes::ExrPass;

/// Largest tile side when an image is tiled.
pub const MAX_TILE_SIDE: u32 = 4096;
/// Pixels a tile renders beyond its core on each side when it is denoised.
pub const DENOISE_MARGIN: u32 = 64;
/// Bytes per pixel of one accumulation layer (`vec4<f32>`).
pub(crate) const ACCUM_BYTES_PER_PIXEL: u64 = 16;
/// Bytes per pixel of the denoiser features (two `vec4<f32>`).
pub(crate) const FEATURE_BYTES_PER_PIXEL: u64 = 32;
/// Bytes per pixel of the depth feature when it is recorded (`vec2<f32>`, M20 task 5).
pub(crate) const DEPTH_BYTES_PER_PIXEL: u64 = 8;

/// A rectangle of pixels in the whole image.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Rect {
    /// Left column.
    pub x: u32,
    /// Top row.
    pub y: u32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

impl Rect {
    /// The rectangle at `(x, y)` of `width` × `height`.
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// All of an image of `size`.
    pub const fn full(size: (u32, u32)) -> Self {
        Self::new(0, 0, size.0, size.1)
    }

    /// Width and height.
    pub const fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Number of pixels.
    pub const fn pixels(&self) -> u64 {
        self.width as u64 * self.height as u64
    }

    /// Whether `other` lies inside this rectangle.
    pub const fn contains(&self, other: &Rect) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.x + other.width <= self.x + self.width
            && other.y + other.height <= self.y + self.height
    }

    /// Grown by `margin` on every side, but not past an image of `image`.
    pub fn expanded(&self, margin: u32, image: (u32, u32)) -> Rect {
        let x = self.x.saturating_sub(margin);
        let y = self.y.saturating_sub(margin);
        let right = (self.x + self.width).saturating_add(margin).min(image.0);
        let bottom = (self.y + self.height).saturating_add(margin).min(image.1);
        Rect::new(x, y, right - x, bottom - y)
    }
}

/// Where an accumulation sits in its image when it is a tile (M15 task 9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Placement {
    /// The tile (the accumulation covers its render rectangle).
    pub tile: Tile,
    /// The whole image's size.
    pub image: (u32, u32),
}

/// The largest tile the GPU can render.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit {
    /// Longest side (the texture limit).
    pub side: u32,
    /// Most pixels (the storage-buffer limit for the accumulation and features).
    pub pixels: u64,
}

impl Limit {
    /// The limit of a device with `max_texture_side` and `max_buffer_bytes` (the smaller of
    /// its storage-binding and buffer sizes), for an accumulation of `layers` per pixel.
    pub fn of_device(max_texture_side: u32, max_buffer_bytes: u64, layers: u32) -> Self {
        let per_pixel =
            (ACCUM_BYTES_PER_PIXEL * u64::from(layers.max(1))).max(FEATURE_BYTES_PER_PIXEL);
        Self {
            side: max_texture_side.max(1),
            pixels: (max_buffer_bytes / per_pixel).max(1),
        }
    }

    /// Whether an image of `size` fits.
    pub fn fits(&self, size: (u32, u32)) -> bool {
        size.0 <= self.side
            && size.1 <= self.side
            && u64::from(size.0) * u64::from(size.1) <= self.pixels
    }
}

/// One tile of a [`TilePlan`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Tile {
    /// The pixels the tile contributes to the image.
    pub core: Rect,
    /// The pixels it renders: the core, grown by the denoise margin.
    pub render: Rect,
}

/// How an image is split into tiles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TilePlan {
    /// The whole image's size.
    pub image: (u32, u32),
    /// The tiles, rows from the top, each from the left.
    pub tiles: Vec<Tile>,
}

impl TilePlan {
    /// The plan for an image of `image`: one tile of the whole image when it fits `limit`,
    /// else equal tiles of at most [`MAX_TILE_SIDE`] whose render rectangles (cores grown by
    /// `margin`) fit `limit`. The margin shrinks to a quarter of the largest tile side, so
    /// cores keep at least half of it.
    pub fn new(image: (u32, u32), limit: Limit, margin: u32) -> Self {
        let image = (image.0.max(1), image.1.max(1));
        if limit.fits(image) {
            let full = Rect::full(image);
            return Self {
                image,
                tiles: vec![Tile {
                    core: full,
                    render: full,
                }],
            };
        }
        let square = (limit.pixels as f64).sqrt() as u64;
        let cap = limit
            .side
            .min(MAX_TILE_SIDE)
            .min(square.min(u64::from(u32::MAX)) as u32)
            .max(1);
        let margin = margin.min(cap / 4);
        let core_cap = cap.saturating_sub(2 * margin).max(1);
        let mut nx = image.0.div_ceil(core_cap);
        let mut ny = image.1.div_ceil(core_cap);
        let (tw, th) = loop {
            let tw = image.0.div_ceil(nx);
            let th = image.1.div_ceil(ny);
            let render = (
                (tw + 2 * margin).min(image.0),
                (th + 2 * margin).min(image.1),
            );
            if limit.fits(render) || (tw == 1 && th == 1) {
                break (tw, th);
            }
            if tw >= th {
                nx += 1;
            } else {
                ny += 1;
            }
        };
        let nx = image.0.div_ceil(tw);
        let ny = image.1.div_ceil(th);
        let mut tiles = Vec::with_capacity((nx * ny) as usize);
        for j in 0..ny {
            for i in 0..nx {
                let x = i * tw;
                let y = j * th;
                let core = Rect::new(x, y, tw.min(image.0 - x), th.min(image.1 - y));
                tiles.push(Tile {
                    core,
                    render: core.expanded(margin, image),
                });
            }
        }
        Self { image, tiles }
    }

    /// Whether the image is split (more than one tile).
    pub fn is_tiled(&self) -> bool {
        self.tiles.len() > 1
    }
}

/// Copies `core` (whole-image pixels) from `src`, an image of the rectangle `from`, into
/// `dst`, an image of the whole image.
fn blit(dst: &mut HdrImage, src: &HdrImage, from: Rect, core: Rect) {
    debug_assert!(from.contains(&core));
    debug_assert_eq!(src.size, from.size());
    let dw = dst.size.0 as usize;
    let sw = src.size.0 as usize;
    let len = core.width as usize;
    for row in 0..core.height as usize {
        let y = core.y as usize + row;
        let d = y * dw + core.x as usize;
        let s = (y - from.y as usize) * sw + (core.x - from.x) as usize;
        dst.rgba[d..d + len].copy_from_slice(&src.rgba[s..s + len]);
    }
}

/// A blank (transparent) image of `size`.
fn blank(size: (u32, u32)) -> HdrImage {
    HdrImage {
        size,
        rgba: vec![[0.0; 4]; size.0 as usize * size.1 as usize],
    }
}

/// The whole image of a tiled frame, put together tile by tile. Pixels of tiles not pasted
/// yet are transparent black.
#[derive(Debug, Clone)]
pub struct Assembly {
    /// The raw image (radiance × exposure, alpha the coverage).
    pub raw: HdrImage,
    /// The denoised image, once a denoised tile was pasted.
    pub denoised: Option<HdrImage>,
    /// The pass layers (empty until a tile with passes was pasted).
    pub passes: Vec<ExrPass>,
    /// Tiles pasted.
    pub pasted: usize,
}

impl Assembly {
    /// An empty image of `size`.
    pub fn new(size: (u32, u32)) -> Self {
        Self {
            raw: blank(size),
            denoised: None,
            passes: Vec::new(),
            pasted: 0,
        }
    }

    /// Pastes `tile`'s core from its images, which cover its render rectangle: the raw
    /// image, the denoised one if any, and the pass layers.
    pub fn paste(
        &mut self,
        tile: &Tile,
        raw: &HdrImage,
        denoised: Option<&HdrImage>,
        passes: &[ExrPass],
    ) {
        let size = self.raw.size;
        blit(&mut self.raw, raw, tile.render, tile.core);
        if let Some(d) = denoised {
            let dst = self.denoised.get_or_insert_with(|| blank(size));
            blit(dst, d, tile.render, tile.core);
        }
        if self.passes.is_empty() {
            self.passes = passes
                .iter()
                .map(|(name, channels, _)| (*name, *channels, blank(size)))
                .collect();
        }
        for ((_, _, dst), (_, _, src)) in self.passes.iter_mut().zip(passes) {
            blit(dst, src, tile.render, tile.core);
        }
        self.pasted += 1;
    }

    /// The raw image with `tile`'s raw image (covering its render rectangle) pasted on top,
    /// without keeping it: a stopped render's image.
    pub fn with_partial(&self, tile: &Tile, raw: &HdrImage) -> HdrImage {
        let mut out = self.raw.clone();
        blit(&mut out, raw, tile.render, tile.core);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_images_are_one_tile() {
        let limit = Limit::of_device(16384, 1 << 30, 1);
        let plan = TilePlan::new((1920, 1080), limit, DENOISE_MARGIN);
        assert!(!plan.is_tiled());
        assert_eq!(plan.tiles[0].render, Rect::full((1920, 1080)));
    }

    #[test]
    fn large_images_split_into_equal_tiles_that_fit() {
        // 128 MiB of buffer: 8 M pixels at 16 B, so 4 M at 32 B (the features).
        let limit = Limit::of_device(16384, 128 << 20, 5);
        assert_eq!(limit.pixels, (128 << 20) / 80);
        let image = (7680, 4320);
        let plan = TilePlan::new(image, limit, DENOISE_MARGIN);
        assert!(plan.is_tiled());
        let mut covered = 0u64;
        for t in &plan.tiles {
            assert!(limit.fits(t.render.size()), "{t:?}");
            assert!(t.core.width <= MAX_TILE_SIDE && t.core.height <= MAX_TILE_SIDE);
            assert!(t.render.contains(&t.core));
            assert!(Rect::full(image).contains(&t.render));
            covered += t.core.pixels();
        }
        assert_eq!(covered, 7680 * 4320, "cores cover the image once");
        // Equal tiles but the last in a row or column.
        let first = plan.tiles[0].core;
        assert!(plan.tiles.iter().all(|t| t.core.width <= first.width));
        // The texture limit alone splits too, without margins.
        let plan = TilePlan::new((100, 30), Limit::of_device(40, u64::MAX, 1), 0);
        assert_eq!(plan.tiles.len(), 3);
        assert_eq!(plan.tiles[2].core, Rect::new(68, 0, 32, 30));
        assert_eq!(plan.tiles[2].render, plan.tiles[2].core);
    }

    #[test]
    fn margins_shrink_to_fit_small_limits() {
        let plan = TilePlan::new((40, 30), Limit::of_device(24, u64::MAX, 1), DENOISE_MARGIN);
        assert_eq!(plan.tiles.len(), 12, "{plan:?}");
        for t in &plan.tiles {
            assert!(t.render.width <= 24 && t.render.height <= 24, "{t:?}");
        }
        assert_eq!(plan.tiles[0].render, Rect::new(0, 0, 16, 16), "margin 6");
    }

    #[test]
    fn margins_stop_at_the_image_edge() {
        let r = Rect::new(10, 0, 20, 20).expanded(8, (32, 24));
        assert_eq!(r, Rect::new(2, 0, 30, 24));
    }

    #[test]
    fn tiles_paste_into_the_whole_image() {
        let image = (6, 4);
        let plan = TilePlan::new(image, Limit::of_device(4, u64::MAX, 1), 1);
        assert!(plan.is_tiled());
        let mut a = Assembly::new(image);
        // Each tile's image: the pixel's own coordinates, so a wrong offset shows.
        let picture = |r: Rect| HdrImage {
            size: r.size(),
            rgba: (0..r.pixels())
                .map(|i| {
                    let x = r.x + (i % u64::from(r.width)) as u32;
                    let y = r.y + (i / u64::from(r.width)) as u32;
                    [x as f32, y as f32, 0.0, 1.0]
                })
                .collect(),
        };
        let pass = |r: Rect| vec![("depth", aktis_render::export::ExrLayer::RGB, picture(r))];
        for t in &plan.tiles {
            let raw = picture(t.render);
            a.paste(t, &raw, Some(&raw), &pass(t.render));
        }
        assert_eq!(a.pasted, plan.tiles.len());
        let whole = picture(Rect::full(image));
        assert_eq!(a.raw.rgba, whole.rgba);
        assert_eq!(a.denoised.as_ref().unwrap().rgba, whole.rgba);
        assert_eq!(a.passes[0].2.rgba, whole.rgba);
        let partial =
            Assembly::new(image).with_partial(&plan.tiles[1], &picture(plan.tiles[1].render));
        let core = plan.tiles[1].core;
        let at = (core.y * image.0 + core.x) as usize;
        assert_eq!(partial.rgba[at], whole.rgba[at]);
        assert_eq!(
            partial.rgba[0], [0.0; 4],
            "tiles not pasted stay transparent"
        );
    }
}
