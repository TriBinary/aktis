//! Aperture masks (M11 task 3): importing a user's image into the project and reading it
//! as a lens mask for the path tracer.

use std::path::{Path, PathBuf};

use aktis_pt::lens::{LensMask, MASK_SIZE};

/// Project subfolder that holds imported aperture masks.
pub const FOLDER: &str = "lens";

/// `scene.camera.aperture_mask` resolved against the project folder (an absolute path
/// stays as it is); `None` when empty, or relative without a project folder.
pub fn resolve(mask: &str, root: Option<&Path>) -> Option<PathBuf> {
    if mask.is_empty() {
        return None;
    }
    let p = Path::new(mask);
    if p.is_absolute() {
        Some(p.to_owned())
    } else {
        root.map(|r| r.join(p))
    }
}

/// Copies `picked` into `root/lens/` and returns the path to store in the scene
/// (`lens/<name>.png`). A different file already there under that name gets a number:
/// `name-2.png`, `name-3.png`…; the same bytes reuse it.
pub fn import(root: &Path, picked: &Path) -> Result<String, String> {
    let bytes =
        std::fs::read(picked).map_err(|e| format!("can't read {}: {e}", picked.display()))?;
    // Check it reads as a mask before copying.
    mask_from_bytes(&bytes)?;
    let dir = root.join(FOLDER);
    std::fs::create_dir_all(&dir).map_err(|e| format!("can't create {}: {e}", dir.display()))?;
    let stem = picked
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("mask");
    for n in 1.. {
        let name = if n == 1 {
            format!("{stem}.png")
        } else {
            format!("{stem}-{n}.png")
        };
        let target = dir.join(&name);
        match std::fs::read(&target) {
            Ok(existing) if existing == bytes => return Ok(format!("{FOLDER}/{name}")),
            Ok(_) => continue,
            Err(_) => {
                std::fs::write(&target, &bytes)
                    .map_err(|e| format!("can't write {}: {e}", target.display()))?;
                return Ok(format!("{FOLDER}/{name}"));
            }
        }
    }
    unreachable!("the loop returns")
}

/// Reads a PNG as a lens mask: greyscale (luma × alpha), padded to a square round its
/// centre and resampled to `MASK_SIZE`².
pub fn load(path: &Path) -> Result<LensMask, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("can't read {}: {e}", path.display()))?;
    mask_from_bytes(&bytes)
}

fn mask_from_bytes(bytes: &[u8]) -> Result<LensMask, String> {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .map_err(|e| format!("not a PNG image: {e}"))?
        .to_luma_alpha8();
    let (w, h) = img.dimensions();
    let side = w.max(h);
    let mut square = image::GrayImage::new(side, side);
    let (ox, oy) = ((side - w) / 2, (side - h) / 2);
    for (x, y, p) in img.enumerate_pixels() {
        let v = (u16::from(p[0]) * u16::from(p[1]) / 255) as u8;
        square.put_pixel(x + ox, y + oy, image::Luma([v]));
    }
    let size = MASK_SIZE as u32;
    let resized =
        image::imageops::resize(&square, size, size, image::imageops::FilterType::Triangle);
    LensMask::from_luma(resized.as_raw()).ok_or_else(|| "the image is black".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("aktis-lens-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A 40×20 PNG, white in its left half.
    fn png(path: &Path, white: u8) {
        let img = image::RgbaImage::from_fn(40, 20, |x, _| {
            if x < 20 {
                image::Rgba([white, white, white, 255])
            } else {
                image::Rgba([0, 0, 0, 255])
            }
        });
        img.save(path).unwrap();
    }

    #[test]
    fn imports_into_the_lens_folder_without_clobbering() {
        let d = temp("import");
        let (a, b) = (d.join("a/bokeh.png"), d.join("b/bokeh.png"));
        std::fs::create_dir_all(a.parent().unwrap()).unwrap();
        std::fs::create_dir_all(b.parent().unwrap()).unwrap();
        png(&a, 255);
        png(&b, 128);
        let root = d.join("project");
        assert_eq!(import(&root, &a).unwrap(), "lens/bokeh.png");
        assert_eq!(
            import(&root, &a).unwrap(),
            "lens/bokeh.png",
            "same file reused"
        );
        assert_eq!(import(&root, &b).unwrap(), "lens/bokeh-2.png");
        assert!(root.join("lens/bokeh-2.png").is_file());
        // Not a PNG: refused, nothing copied.
        let txt = d.join("notes.txt");
        std::fs::write(&txt, "hello").unwrap();
        assert!(import(&root, &txt).is_err());
        assert!(!root.join("lens/notes.png").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn loads_padded_to_a_square() {
        let d = temp("load");
        let p = d.join("half.png");
        png(&p, 255);
        let m = load(&p).unwrap();
        // 40×20 padded to 40×40: the open part is the left half of the middle band.
        let mid = MASK_SIZE / 2;
        assert!(m.weight(MASK_SIZE / 4, mid) > 0.9);
        assert!(m.weight(3 * MASK_SIZE / 4, mid) < 0.1);
        assert!(m.weight(MASK_SIZE / 4, 10) < 0.1, "padding is closed");
        let black = d.join("black.png");
        png(&black, 0);
        assert!(load(&black).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn resolves_against_the_project() {
        let root = Path::new("/p/proj.aktis");
        assert_eq!(resolve("", Some(root)), None);
        assert_eq!(
            resolve("lens/a.png", Some(root)),
            Some(root.join("lens/a.png"))
        );
        assert_eq!(resolve("lens/a.png", None), None);
        let abs = if cfg!(windows) {
            "C:\\m\\a.png"
        } else {
            "/m/a.png"
        };
        assert_eq!(resolve(abs, None), Some(PathBuf::from(abs)));
    }
}
