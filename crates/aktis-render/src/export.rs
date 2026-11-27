//! Saving rendered images: 8-bit sRGB PNG for now (16-bit PNG / EXR later, ADR 0008).

use std::path::Path;

use crate::{GpuContext, RenderError, readback};

/// Errors while saving an image.
#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    /// Reading the image back from the GPU failed.
    #[error("reading the image back: {0}")]
    Readback(#[from] RenderError),
    /// The pixel buffer doesn't match the size.
    #[error("{len} bytes of pixels don't make a {width}×{height} RGBA image")]
    Size {
        /// Image width.
        width: u32,
        /// Image height.
        height: u32,
        /// Bytes given.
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
}

/// Writes tightly packed RGBA8 pixels (rows top to bottom, sRGB-encoded) as a PNG file.
pub fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), ExportError> {
    let size_err = || ExportError::Size {
        width,
        height,
        len: rgba.len(),
    };
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(size_err)?;
    if rgba.len() != expected || width == 0 || height == 0 {
        return Err(size_err());
    }
    image::save_buffer_with_format(
        path,
        rgba,
        width,
        height,
        image::ExtendedColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .map_err(|source| ExportError::Write {
        path: path.display().to_string(),
        source,
    })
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
    fn wrong_buffer_size_is_rejected() {
        let err = write_png(&temp("bad.png"), 4, 4, &[0; 10]).unwrap_err();
        assert!(matches!(err, ExportError::Size { len: 10, .. }), "{err}");
        assert!(matches!(
            write_png(&temp("empty.png"), 0, 4, &[]),
            Err(ExportError::Size { .. })
        ));
    }

    #[test]
    fn missing_folder_is_a_write_error() {
        let path = temp("no-such-dir").join("x.png");
        let err = write_png(&path, 1, 1, &[1, 2, 3, 4]).unwrap_err();
        assert!(matches!(err, ExportError::Write { .. }), "{err}");
        assert!(err.to_string().contains("x.png"));
    }
}
