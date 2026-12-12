//! Saving rendered images (ADR 0008; M15 task 1): 8-bit and 16-bit sRGB PNG, JPEG, and
//! linear OpenEXR with extra layers. [`HdrImage`] is a render before tonemapping; the
//! display formats tonemap it with the scene's [`Tonemapper`].

use std::path::Path;

use aktis_scene::Tonemapper;
use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::tonemap::{linear_to_srgb, tonemap};
use crate::{GpuContext, RenderError, readback};

mod stream;

pub use stream::{PixelRect, TileStream};

/// JPEG quality (fixed, M15 answer 8).
pub const JPEG_QUALITY: u8 = 92;

/// Errors while saving an image.
#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    /// Reading the image back from the GPU failed.
    #[error("reading the image back: {0}")]
    Readback(#[from] RenderError),
    /// The pixel buffer doesn't match the size.
    #[error("{len} pixel values don't make a {width}×{height} RGBA image")]
    Size {
        /// Image width.
        width: u32,
        /// Image height.
        height: u32,
        /// Values given (bytes, `u16`s or pixels, as the function takes them).
        len: usize,
    },
    /// Encoding or writing the file failed (I/O errors included).
    #[error("writing {path}: {source}")]
    Write {
        /// Target file.
        path: String,
        /// Underlying error.
        source: image::ImageError,
    },
    /// Writing or reading an OpenEXR file failed.
    #[error("{path}: {source}")]
    Exr {
        /// The file.
        path: String,
        /// Underlying error.
        source: exr::error::Error,
    },
    /// Streaming a PNG failed (M22 task 7).
    #[error("writing {path}: {source}")]
    Png {
        /// The file.
        path: String,
        /// Underlying error.
        source: png::EncodingError,
    },
    /// Creating or writing a file failed.
    #[error("writing {path}: {source}")]
    Io {
        /// The file.
        path: String,
        /// Underlying error.
        source: std::io::Error,
    },
    /// A tile given to a [`TileStream`] isn't one of its grid's tiles, or its images don't
    /// cover it.
    #[error("{path}: the tile at {x}, {y} doesn't fit the image's tiles")]
    Tile {
        /// The file.
        path: String,
        /// The tile's left column.
        x: u32,
        /// The tile's top row.
        y: u32,
    },
    /// An OpenEXR file without the R, G and B channels of the layer asked for.
    #[error("{path} has no R, G, B channels for that layer")]
    NoBeauty {
        /// The file.
        path: String,
    },
}

/// The file formats a render can be saved in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageFormat {
    /// 8-bit sRGB PNG with alpha.
    #[default]
    Png,
    /// 16-bit sRGB PNG with alpha.
    Png16,
    /// JPEG (8-bit sRGB, no alpha), quality [`JPEG_QUALITY`].
    Jpeg,
    /// OpenEXR: linear 32-bit float before tonemapping, ZIP compressed, extra layers as
    /// prefixed channels (`noisy.R`).
    Exr,
}

impl ImageFormat {
    /// Every format, in menu order.
    pub const ALL: [Self; 4] = [Self::Png, Self::Png16, Self::Jpeg, Self::Exr];

    /// Menu label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Png16 => "PNG 16-bit",
            Self::Jpeg => "JPEG",
            Self::Exr => "EXR",
        }
    }

    /// File extension, without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png | Self::Png16 => "png",
            Self::Jpeg => "jpg",
            Self::Exr => "exr",
        }
    }

    /// Whether the format keeps more than the 8-bit display image (so a path-traced frame is
    /// saved from its radiance, not from the 8-bit output texture).
    pub fn wants_radiance(self) -> bool {
        matches!(self, Self::Png16 | Self::Exr)
    }
}

/// A linear image before tonemapping: RGBA per pixel, rows top to bottom, colour
/// premultiplied by alpha, exposure applied (what an EXR stores).
#[derive(Debug, Clone, PartialEq)]
pub struct HdrImage {
    /// Width and height in pixels.
    pub size: (u32, u32),
    /// RGBA per pixel.
    pub rgba: Vec<[f32; 4]>,
}

impl HdrImage {
    /// Linear values from an 8-bit sRGB display image (engines without radiance: the preview
    /// and shader packs). Colour is decoded to linear and premultiplied by alpha; it is
    /// already tonemapped, so values stay within 0–1.
    pub fn from_srgb8(size: (u32, u32), rgba: &[u8]) -> Self {
        let decode = |c: u8| {
            let c = f32::from(c) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        let rgba = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| {
                let a = f32::from(p[3]) / 255.0;
                [decode(p[0]) * a, decode(p[1]) * a, decode(p[2]) * a, a]
            })
            .collect();
        Self { size, rgba }
    }

    /// The displayed colour of each pixel (sRGB-encoded 0–1) and its alpha: un-premultiplied,
    /// then `tonemapper`. Without a tonemapping curve values above 1 clip.
    fn display(&self, tonemapper: Option<Tonemapper>) -> impl Iterator<Item = [f32; 4]> + '_ {
        self.rgba.iter().map(move |p| display_pixel(*p, tonemapper))
    }

    /// 8-bit sRGB RGBA through `tonemapper` (`None`: the values are already display values,
    /// as from [`Self::from_srgb8`]).
    pub fn to_srgb8(&self, tonemapper: Option<Tonemapper>) -> Vec<u8> {
        self.display(tonemapper)
            .flat_map(|p| p.map(|v| (v * 255.0).round() as u8))
            .collect()
    }

    /// 16-bit sRGB RGBA through `tonemapper` (see [`Self::to_srgb8`]).
    pub fn to_srgb16(&self, tonemapper: Option<Tonemapper>) -> Vec<u16> {
        self.display(tonemapper)
            .flat_map(|p| p.map(|v| (v * 65535.0).round() as u16))
            .collect()
    }

    fn check(&self) -> Result<(), ExportError> {
        check_len(self.size.0, self.size.1, self.rgba.len(), 1)
    }
}

/// The displayed colour of one pixel (see [`HdrImage::to_srgb8`]): sRGB-encoded 0–1 and
/// its alpha.
fn display_pixel(p: [f32; 4], tonemapper: Option<Tonemapper>) -> [f32; 4] {
    let a = p[3].clamp(0.0, 1.0);
    let c = if a > 0.0 {
        Vec3::new(p[0], p[1], p[2]) / a
    } else {
        Vec3::ZERO
    };
    let c = match tonemapper {
        Some(t) => tonemap(c, t),
        None => c,
    };
    let c = linear_to_srgb(c);
    [c.x, c.y, c.z, a]
}

/// `len` values make a `width` × `height` image with `per_pixel` values each.
fn check_len(width: u32, height: u32, len: usize, per_pixel: usize) -> Result<(), ExportError> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(per_pixel));
    if expected != Some(len) || width == 0 || height == 0 {
        return Err(ExportError::Size { width, height, len });
    }
    Ok(())
}

fn write_err(path: &Path) -> impl FnOnce(image::ImageError) -> ExportError + '_ {
    move |source| ExportError::Write {
        path: path.display().to_string(),
        source,
    }
}

/// Writes tightly packed RGBA8 pixels (rows top to bottom, sRGB-encoded) as a PNG file.
pub fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), ExportError> {
    check_len(width, height, rgba.len(), 4)?;
    image::save_buffer_with_format(
        path,
        rgba,
        width,
        height,
        image::ExtendedColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .map_err(write_err(path))
}

/// Writes RGBA16 pixels (sRGB-encoded) as a 16-bit PNG file.
pub fn write_png16(path: &Path, width: u32, height: u32, rgba: &[u16]) -> Result<(), ExportError> {
    check_len(width, height, rgba.len(), 4)?;
    let buffer = image::ImageBuffer::<image::Rgba<u16>, &[u16]>::from_raw(width, height, rgba)
        .expect("length checked");
    buffer
        .save_with_format(path, image::ImageFormat::Png)
        .map_err(write_err(path))
}

/// Writes RGBA8 pixels (sRGB-encoded) as a JPEG at [`JPEG_QUALITY`]; alpha is dropped.
pub fn write_jpeg(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), ExportError> {
    check_len(width, height, rgba.len(), 4)?;
    let rgb: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    let file =
        std::fs::File::create(path).map_err(|e| write_err(path)(image::ImageError::IoError(e)))?;
    let mut writer = std::io::BufWriter::new(file);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut writer, JPEG_QUALITY)
        .encode(&rgb, width, height, image::ExtendedColorType::Rgb8)
        .map_err(write_err(path))?;
    std::io::Write::flush(&mut writer).map_err(|e| write_err(path)(image::ImageError::IoError(e)))
}

/// One layer of an EXR: `name` prefixes its channels (`noisy` → `noisy.R`); the empty name
/// is the beauty image, with plain `R`, `G`, `B`, `A`. `channels` names the image's first
/// components in order (`["X", "Y", "Z"]` writes rgb as `name.X` …; M15).
#[derive(Debug, Clone, Copy)]
pub struct ExrLayer<'a> {
    /// Channel prefix; empty for the beauty image.
    pub name: &'a str,
    /// The pixels (all layers have one size).
    pub image: &'a HdrImage,
    /// Channel names for the image's components, at most four.
    pub channels: &'a [&'a str],
}

impl<'a> ExrLayer<'a> {
    /// Colour with alpha.
    pub const RGBA: &'static [&'static str] = &["R", "G", "B", "A"];
    /// Colour without alpha.
    pub const RGB: &'static [&'static str] = &["R", "G", "B"];
    /// A vector (normals).
    pub const XYZ: &'static [&'static str] = &["X", "Y", "Z"];
    /// One value (depth).
    pub const Z: &'static [&'static str] = &["Z"];

    /// An RGBA layer.
    pub fn rgba(name: &'a str, image: &'a HdrImage) -> Self {
        Self {
            name,
            image,
            channels: Self::RGBA,
        }
    }
}

/// Writes `layers` as one single-part OpenEXR file, 32-bit float, ZIP compression (16 rows
/// per block). Every layer must have the first one's size.
pub fn write_exr(path: &Path, layers: &[ExrLayer<'_>]) -> Result<(), ExportError> {
    use exr::prelude::*;
    let Some(first) = layers.first() else {
        return Err(ExportError::Size {
            width: 0,
            height: 0,
            len: 0,
        });
    };
    let (w, h) = first.image.size;
    let mut channels: SmallVec<[AnyChannel<FlatSamples>; 4]> = SmallVec::new();
    for layer in layers {
        layer.image.check()?;
        if layer.image.size != (w, h) {
            return Err(ExportError::Size {
                width: w,
                height: h,
                len: layer.image.rgba.len(),
            });
        }
        for (i, c) in layer.channels.iter().take(4).enumerate() {
            let name = if layer.name.is_empty() {
                (*c).to_owned()
            } else {
                format!("{}.{c}", layer.name)
            };
            let samples = layer.image.rgba.iter().map(|p| p[i]).collect();
            channels.push(AnyChannel::new(name.as_str(), FlatSamples::F32(samples)));
        }
    }
    let size = Vec2(w as usize, h as usize);
    let image = Image::from_layer(Layer::new(
        size,
        LayerAttributes::default(),
        Encoding::SMALL_LOSSLESS,
        AnyChannels::sort(channels),
    ));
    image
        .write()
        .to_file(path)
        .map_err(|source| ExportError::Exr {
            path: path.display().to_string(),
            source,
        })
}

/// Reads the beauty image (`R`, `G`, `B` and, if there, `A`; alpha 1 without) of an EXR
/// written by [`write_exr`], or any single-part RGB(A) EXR.
pub fn read_exr(path: &Path) -> Result<HdrImage, ExportError> {
    read_exr_layer(path, "")
}

/// Reads the layer `name` of an EXR written by [`write_exr`] (its `name.R`, `name.G`… channels;
/// the empty name is the beauty image). [`ExportError::NoBeauty`] when it isn't there.
pub fn read_exr_layer(path: &Path, name: &str) -> Result<HdrImage, ExportError> {
    read_channels(path, name, ExrLayer::RGB, Some("A"))
}

/// Reads the channels `channels` of layer `name` (`"normal"`, `["X", "Y", "Z"]`) into an
/// image's first components; the others are 0, alpha 1 unless listed (M15).
/// [`ExportError::NoBeauty`] when one is missing.
pub fn read_exr_channels(
    path: &Path,
    name: &str,
    channels: &[&str],
) -> Result<HdrImage, ExportError> {
    read_channels(path, name, channels, None)
}

fn read_channels(
    path: &Path,
    name: &str,
    channels: &[&str],
    optional_alpha: Option<&str>,
) -> Result<HdrImage, ExportError> {
    use exr::prelude::*;
    let exr_err = |source| ExportError::Exr {
        path: path.display().to_string(),
        source,
    };
    let image = read()
        .no_deep_data()
        .largest_resolution_level()
        .all_channels()
        .first_valid_layer()
        .all_attributes()
        .from_file(path)
        .map_err(exr_err)?;
    let layer = image.layer_data;
    let size = (layer.size.0 as u32, layer.size.1 as u32);
    let find = |channel: &str| {
        let full = if name.is_empty() {
            channel.to_owned()
        } else {
            format!("{name}.{channel}")
        };
        layer
            .channel_data
            .list
            .iter()
            .find(|c| c.name.eq(full.as_str()))
            .map(|c| c.sample_data.values_as_f32().collect::<Vec<f32>>())
    };
    let mut found = Vec::with_capacity(4);
    for c in channels.iter().take(4) {
        let Some(values) = find(c) else {
            return Err(ExportError::NoBeauty {
                path: path.display().to_string(),
            });
        };
        found.push(values);
    }
    if found.len() < 4
        && let Some(alpha) = optional_alpha.and_then(find)
    {
        found.resize(3, Vec::new());
        found.push(alpha);
    }
    let pixels = size.0 as usize * size.1 as usize;
    let rgba = (0..pixels)
        .map(|i| {
            let mut px = [0.0, 0.0, 0.0, 1.0];
            for (k, values) in found.iter().enumerate() {
                if let Some(v) = values.get(i) {
                    px[k] = *v;
                }
            }
            px
        })
        .collect();
    Ok(HdrImage { size, rgba })
}

/// Saves `image` as `format`: the display formats through `tonemapper` (`None`: already
/// display values), an EXR with `extra` layers after the beauty image.
pub fn save_hdr(
    path: &Path,
    format: ImageFormat,
    image: &HdrImage,
    tonemapper: Option<Tonemapper>,
    extra: &[ExrLayer<'_>],
) -> Result<(), ExportError> {
    image.check()?;
    let (w, h) = image.size;
    match format {
        ImageFormat::Png => write_png(path, w, h, &image.to_srgb8(tonemapper)),
        ImageFormat::Png16 => write_png16(path, w, h, &image.to_srgb16(tonemapper)),
        ImageFormat::Jpeg => write_jpeg(path, w, h, &image.to_srgb8(tonemapper)),
        ImageFormat::Exr => {
            let mut layers = vec![ExrLayer::rgba("", image)];
            layers.extend_from_slice(extra);
            write_exr(path, &layers)
        }
    }
}

/// Saves tightly packed sRGB RGBA8 pixels (an engine's display image) as `format`: a
/// 16-bit PNG widens each value (× 257), an EXR holds the decoded linear values
/// ([`HdrImage::from_srgb8`]).
pub fn save_rgba8(
    path: &Path,
    format: ImageFormat,
    size: (u32, u32),
    rgba: &[u8],
) -> Result<(), ExportError> {
    check_len(size.0, size.1, rgba.len(), 4)?;
    match format {
        ImageFormat::Png => write_png(path, size.0, size.1, rgba),
        ImageFormat::Jpeg => write_jpeg(path, size.0, size.1, rgba),
        ImageFormat::Png16 => {
            let wide: Vec<u16> = rgba.iter().map(|&v| u16::from(v) * 257).collect();
            write_png16(path, size.0, size.1, &wide)
        }
        ImageFormat::Exr => write_exr(
            path,
            &[ExrLayer::rgba("", &HdrImage::from_srgb8(size, rgba))],
        ),
    }
}

/// Reads an `Rgba8*` texture (with `COPY_SRC`, e.g. [`crate::EngineOutput::texture`]) back
/// from the GPU and saves it as a PNG. Blocks until the GPU is done.
pub fn save_png(gpu: &GpuContext, texture: &wgpu::Texture, path: &Path) -> Result<(), ExportError> {
    let rgba = readback::read_rgba8(gpu, texture)?;
    write_png(path, texture.width(), texture.height(), &rgba)?;
    log::info!(
        "saved {}×{} image to {}",
        texture.width(),
        texture.height(),
        path.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("aktis-export-{}-{name}", std::process::id()))
    }

    #[test]
    fn png_round_trips() {
        let (w, h) = (5, 3);
        let rgba: Vec<u8> = (0..w * h * 4).map(|i| (i * 7 % 256) as u8).collect();
        let path = temp("round.png");
        write_png(&path, w, h, &rgba).unwrap();
        let back = image::open(&path).unwrap().to_rgba8();
        let _ = std::fs::remove_file(&path);
        assert_eq!(back.dimensions(), (w, h));
        assert_eq!(back.into_raw(), rgba);
    }

    #[test]
    fn png16_round_trips() {
        let (w, h) = (4, 3);
        let rgba: Vec<u16> = (0..w * h * 4).map(|i| (i * 4099 % 65536) as u16).collect();
        let path = temp("round16.png");
        write_png16(&path, w, h, &rgba).unwrap();
        let back = image::open(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(back.color(), image::ColorType::Rgba16);
        assert_eq!(back.to_rgba16().into_raw(), rgba);
    }

    #[test]
    fn jpeg_is_close_and_has_no_alpha() {
        let (w, h) = (16, 16);
        let rgba: Vec<u8> = (0..w * h).flat_map(|_| [200, 120, 40, 7]).collect();
        let path = temp("flat.jpg");
        write_jpeg(&path, w, h, &rgba).unwrap();
        let back = image::open(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(back.color(), image::ColorType::Rgb8);
        let p = back.to_rgb8().get_pixel(8, 8).0;
        for (got, want) in p.iter().zip([200u8, 120, 40]) {
            assert!(got.abs_diff(want) <= 3, "{p:?}");
        }
    }

    fn ramp(size: (u32, u32), scale: f32) -> HdrImage {
        HdrImage {
            size,
            rgba: (0..size.0 * size.1)
                .map(|i| {
                    let v = i as f32 * scale;
                    [v, v * 0.5, 1e4 + v, (i % 3) as f32 / 2.0]
                })
                .collect(),
        }
    }

    #[test]
    fn exr_round_trips_exactly_with_layers() {
        let size = (7, 5);
        let beauty = ramp(size, 0.37);
        let noisy = ramp(size, 1.9);
        let path = temp("layers.exr");
        write_exr(
            &path,
            &[ExrLayer::rgba("", &beauty), ExrLayer::rgba("noisy", &noisy)],
        )
        .unwrap();
        assert_eq!(read_exr(&path).unwrap(), beauty, "beauty: f32, lossless");

        // The extra layer is there under its prefix.
        use exr::prelude::*;
        let file = read()
            .no_deep_data()
            .largest_resolution_level()
            .all_channels()
            .first_valid_layer()
            .all_attributes()
            .from_file(&path)
            .unwrap();
        let names: Vec<String> = file
            .layer_data
            .channel_data
            .list
            .iter()
            .map(|c| c.name.to_string())
            .collect();
        assert_eq!(
            names,
            [
                "A", "B", "G", "R", "noisy.A", "noisy.B", "noisy.G", "noisy.R"
            ]
        );
        assert_eq!(read_exr_layer(&path, "noisy").unwrap(), noisy);
        assert!(matches!(
            read_exr_layer(&path, "albedo"),
            Err(ExportError::NoBeauty { .. })
        ));
        let _ = std::fs::remove_file(&path);

        // Layers of another size are refused.
        let small = ramp((2, 2), 1.0);
        let err = write_exr(
            &path,
            &[ExrLayer::rgba("", &beauty), ExrLayer::rgba("x", &small)],
        )
        .unwrap_err();
        assert!(matches!(err, ExportError::Size { .. }), "{err}");
    }

    #[test]
    fn display_formats_tonemap_and_unpremultiply() {
        // Half-covered pixel of radiance 1 (premultiplied 0.5): shown as radiance 1.
        let image = HdrImage {
            size: (1, 1),
            rgba: vec![[0.5, 0.5, 0.5, 0.5]],
        };
        let want = crate::tonemap::Look::default().encode(Vec3::ONE).x;
        let p8 = image.to_srgb8(Some(Tonemapper::Aces));
        assert_eq!(p8[0], (want * 255.0).round() as u8);
        assert_eq!(p8[3], 128);
        let p16 = image.to_srgb16(Some(Tonemapper::Aces));
        assert_eq!(p16[0], (want * 65535.0).round() as u16);
        assert_eq!(p16[3], 32768);
        // 16 bits keep steps 8 bits lose.
        let dark = |v| HdrImage {
            size: (1, 1),
            rgba: vec![[v, v, v, 1.0]],
        };
        let (a, b) = (dark(0.0010), dark(0.00103));
        assert_eq!(a.to_srgb8(None)[0], b.to_srgb8(None)[0]);
        assert_ne!(a.to_srgb16(None)[0], b.to_srgb16(None)[0]);
    }

    #[test]
    fn srgb8_images_convert_to_every_format() {
        let rgba: Vec<u8> = vec![255, 128, 0, 255, 10, 20, 30, 0];
        let hdr = HdrImage::from_srgb8((2, 1), &rgba);
        assert_eq!(hdr.rgba[0][0], 1.0);
        assert!((hdr.rgba[0][1] - 0.2158605).abs() < 1e-5);
        assert_eq!(hdr.rgba[1], [0.0; 4], "premultiplied by alpha 0");
        assert_eq!(hdr.to_srgb8(None)[..4], rgba[..4], "round trip");
        for format in ImageFormat::ALL {
            let path = temp(&format!("rgba8.{}", format.extension()));
            save_rgba8(&path, format, (2, 1), &rgba).unwrap();
            if format == ImageFormat::Exr {
                assert_eq!(read_exr(&path).unwrap(), hdr);
            } else {
                assert_eq!(image::image_dimensions(&path).unwrap(), (2, 1));
            }
            if format == ImageFormat::Png16 {
                let back = image::open(&path).unwrap().to_rgba16().into_raw();
                assert_eq!(back[..4], [65535, 128 * 257, 0, 65535]);
            }
            let _ = std::fs::remove_file(&path);
        }
    }

    #[test]
    fn wrong_buffer_size_is_rejected() {
        let err = write_png(&temp("bad.png"), 4, 4, &[0; 10]).unwrap_err();
        assert!(matches!(err, ExportError::Size { len: 10, .. }), "{err}");
        assert!(matches!(
            write_png(&temp("empty.png"), 0, 4, &[]),
            Err(ExportError::Size { .. })
        ));
        let bad = HdrImage {
            size: (3, 3),
            rgba: vec![[0.0; 4]; 4],
        };
        assert!(matches!(
            save_hdr(&temp("bad.exr"), ImageFormat::Exr, &bad, None, &[]),
            Err(ExportError::Size { .. })
        ));
    }

    #[test]
    fn missing_folder_is_a_write_error() {
        let path = temp("no-such-dir").join("x.png");
        let err = write_png(&path, 1, 1, &[1, 2, 3, 4]).unwrap_err();
        assert!(matches!(err, ExportError::Write { .. }), "{err}");
        assert!(err.to_string().contains("x.png"));
        let path = temp("no-such-dir").join("x.exr");
        let one = HdrImage {
            size: (1, 1),
            rgba: vec![[1.0; 4]],
        };
        let err = save_hdr(&path, ImageFormat::Exr, &one, None, &[]).unwrap_err();
        assert!(matches!(err, ExportError::Exr { .. }), "{err}");
        assert!(err.to_string().contains("x.exr"));
    }
}
