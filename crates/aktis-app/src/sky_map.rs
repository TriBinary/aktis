//! Image skies (M12 tasks 2 and 3): importing a user's HDRI or skybox faces into the
//! project and loading `sky.map` for the engines.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use aktis_render::sky::EnvMap;
use aktis_scene::{MapProjection, SKYBOX_FACES};

/// The other set of skybox face names "Choose folder…" accepts, in `SKYBOX_FACES` order.
pub const FACE_WORDS: [&str; 6] = ["right", "left", "top", "bottom", "front", "back"];

/// Project subfolder that holds imported sky images.
pub const FOLDER: &str = "sky";

/// File types the image sky accepts (lowercase extensions).
pub const EXTENSIONS: [&str; 3] = ["hdr", "exr", "png"];

/// `sky.map.path` resolved against the project folder (see [`crate::lens::resolve`]).
pub fn resolve(path: &str, root: Option<&Path>) -> Option<PathBuf> {
    crate::lens::resolve(path, root)
}

/// Copies `picked` into `root/sky/` and returns the path to store in the scene
/// (`sky/<name>.<ext>`). A different file already there under that name gets a number:
/// `name-2.hdr`…; the same bytes reuse it. Refuses files whose header doesn't read as an
/// image of an accepted type.
pub fn import(root: &Path, picked: &Path) -> Result<String, String> {
    let ext = picked
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .filter(|e| EXTENSIONS.contains(&e.as_str()))
        .ok_or_else(|| format!("{} isn't an HDR, EXR or PNG image", picked.display()))?;
    image::ImageReader::open(picked)
        .and_then(|r| r.with_guessed_format())
        .map_err(|e| format!("can't read {}: {e}", picked.display()))?
        .into_dimensions()
        .map_err(|e| format!("{} isn't a readable image: {e}", picked.display()))?;
    let bytes =
        std::fs::read(picked).map_err(|e| format!("can't read {}: {e}", picked.display()))?;
    let dir = root.join(FOLDER);
    std::fs::create_dir_all(&dir).map_err(|e| format!("can't create {}: {e}", dir.display()))?;
    let stem = picked
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("sky");
    for n in 1.. {
        let name = if n == 1 {
            format!("{stem}.{ext}")
        } else {
            format!("{stem}-{n}.{ext}")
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

/// The six skybox faces in `folder`, in `SKYBOX_FACES` order: files named `px nx py ny pz
/// nz` or `right left top bottom front back` (any case) with an accepted extension; one
/// set must be complete.
pub fn find_faces(folder: &Path) -> Result<[PathBuf; 6], String> {
    let entries = std::fs::read_dir(folder)
        .map_err(|e| format!("can't read {}: {e}", folder.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
        })
        .collect::<Vec<_>>();
    let find = |name: &str| {
        let mut found: Vec<&PathBuf> = entries
            .iter()
            .filter(|p| {
                p.file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case(name))
            })
            .collect();
        found.sort();
        found.first().map(|p| (*p).clone())
    };
    let short = SKYBOX_FACES.map(|(_, n)| find(n));
    if short.iter().all(Option::is_some) {
        return Ok(short.map(Option::unwrap));
    }
    let words = FACE_WORDS.map(find);
    if words.iter().all(Option::is_some) {
        return Ok(words.map(Option::unwrap));
    }
    Err(format!(
        "{} has no complete set of px/nx/py/ny/pz/nz or right/left/top/bottom/front/back images",
        folder.display()
    ))
}

/// Loads six skybox face images (`aktis_render::sky::env::load_skybox`).
pub fn load_skybox(paths: &[PathBuf]) -> Result<Arc<EnvMap>, String> {
    let paths: [&Path; 6] = paths
        .iter()
        .map(PathBuf::as_path)
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| "a skybox needs six faces".to_owned())?;
    aktis_render::sky::env::load_skybox(paths)
        .map(Arc::new)
        .map_err(|e| e.to_string())
}

/// Loads the image at `path` as a sky map (`aktis_render::sky::env::load_map`).
pub fn load(path: &Path, projection: MapProjection) -> Result<Arc<EnvMap>, String> {
    aktis_render::sky::env::load_map(path, projection)
        .map(Arc::new)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("aktis-sky-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A tiny Radiance HDR filled with `value`.
    fn hdr(path: &Path, value: f32) {
        let pixels = vec![image::Rgb([value, value * 0.5, 0.25]); 8 * 4];
        image::codecs::hdr::HdrEncoder::new(std::fs::File::create(path).unwrap())
            .encode(&pixels, 8, 4)
            .unwrap();
    }

    #[test]
    fn imports_into_the_sky_folder_and_loads() {
        let d = temp("import");
        let (a, b) = (d.join("a/Studio.HDR"), d.join("b/Studio.hdr"));
        std::fs::create_dir_all(a.parent().unwrap()).unwrap();
        std::fs::create_dir_all(b.parent().unwrap()).unwrap();
        hdr(&a, 4.0);
        hdr(&b, 2.0);
        let root = d.join("project");
        assert_eq!(import(&root, &a).unwrap(), "sky/Studio.hdr");
        assert_eq!(
            import(&root, &a).unwrap(),
            "sky/Studio.hdr",
            "same file reused"
        );
        assert_eq!(import(&root, &b).unwrap(), "sky/Studio-2.hdr");
        let path = resolve("sky/Studio.hdr", Some(&root)).unwrap();
        let map = load(&path, MapProjection::Equirectangular).unwrap();
        assert_eq!(map.size, (8, 4));
        assert!((map.texels[0].x - 4.0).abs() < 0.05, "{}", map.texels[0]);
        // Wrong type or not an image: refused, nothing copied.
        let txt = d.join("notes.txt");
        std::fs::write(&txt, "hello").unwrap();
        assert!(import(&root, &txt).is_err());
        let fake = d.join("fake.exr");
        std::fs::write(&fake, "not an exr").unwrap();
        assert!(import(&root, &fake).is_err());
        assert!(!root.join("sky/fake.exr").exists());
        assert!(load(&root.join("sky/missing.hdr"), MapProjection::Angular).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn finds_skybox_faces_by_either_set_of_names() {
        let d = temp("faces");
        let png = |name: &str| {
            image::RgbImage::from_pixel(4, 4, image::Rgb([10, 20, 30]))
                .save(d.join(name))
                .unwrap();
        };
        for n in [
            "Right.PNG",
            "left.png",
            "top.png",
            "bottom.png",
            "front.png",
        ] {
            png(n);
        }
        std::fs::write(d.join("back.txt"), "not an image").unwrap();
        assert!(find_faces(&d).is_err(), "back is missing");
        png("back.png");
        let faces = find_faces(&d).unwrap();
        assert_eq!(faces[0].file_name().unwrap(), "Right.PNG");
        assert_eq!(faces[5].file_name().unwrap(), "back.png");
        // px…nz wins when both sets are there.
        for (_, n) in SKYBOX_FACES {
            png(&format!("{n}.png"));
        }
        let faces = find_faces(&d).unwrap();
        assert_eq!(faces[2].file_name().unwrap(), "py.png");
        let map = load_skybox(&faces).unwrap();
        assert_eq!(map.size, (16, 8));
        assert!(load_skybox(&faces[..5]).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
