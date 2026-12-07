//! Project folders (`<Name>.aktis/`, M9, ADR 0022): where a project's file, thumbnail and
//! (later) renders, exports, queue and autosave live. Layout: `docs/subsystems/scene.md` →
//! "Project format 2"; behaviour: `docs/subsystems/app.md` → "Project files".

use crate::strings::{fill, tr};
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};

use crate::project_file::{self, ProjectFile};

/// Extension of a project folder, without the dot.
pub const FOLDER_EXTENSION: &str = "aktis";
/// The project file inside a project folder.
pub const FILE_NAME: &str = "project.aktis.toml";
/// The thumbnail inside a project folder.
pub const THUMBNAIL: &str = "thumbnail.png";
/// Longest side of the thumbnail in pixels.
pub const THUMBNAIL_SIDE: u32 = 512;

/// Where a project picked by the user lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    /// A project folder: its root.
    Folder(PathBuf),
    /// A format-1 single file, outside any project folder.
    Legacy(PathBuf),
}

impl Location {
    /// The project file to read.
    pub fn file(&self) -> PathBuf {
        match self {
            Self::Folder(root) => root.join(FILE_NAME),
            Self::Legacy(file) => file.clone(),
        }
    }
}

/// Extensions an open dialog accepts for a project where projects are picked as files
/// ([`PICKS_FILES`]): the `.aktis` package, or the project file inside a folder the system
/// doesn't show as a package (a build run without the app bundle).
pub const PICK_EXTENSIONS: [&str; 2] = [FOLDER_EXTENSION, "toml"];

/// Whether open dialogs pick a project as a file: on macOS, where the app bundle declares
/// `.aktis` a document package (ADR 0047) and folder pickers can't choose packages.
pub const PICKS_FILES: bool = cfg!(target_os = "macos");

/// Shows `dialog` to pick a project: a file with [`PICK_EXTENSIONS`] on macOS, else a
/// folder. [`locate`] takes either answer.
pub fn pick_project(dialog: rfd::FileDialog) -> Option<PathBuf> {
    if PICKS_FILES {
        dialog
            .add_filter(tr().aktis_project, &PICK_EXTENSIONS)
            .pick_file()
    } else {
        dialog.pick_folder()
    }
}

/// Whether `dir` is a project folder (holds `project.aktis.toml`).
pub fn is_project_folder(dir: &Path) -> bool {
    dir.join(FILE_NAME).is_file()
}

/// The project folder `file` is the project file of, if it is one.
pub fn root_of(file: &Path) -> Option<&Path> {
    let name = file.file_name()?.to_str()?;
    if name.eq_ignore_ascii_case(FILE_NAME) {
        file.parent()
    } else {
        None
    }
}

/// What the user picked: a project folder, the project file inside one, or a format-1 file.
pub fn locate(path: &Path) -> anyhow::Result<Location> {
    if path.is_dir() {
        if is_project_folder(path) {
            return Ok(Location::Folder(path.to_owned()));
        }
        bail!("{} is not an Aktis project folder", path.display());
    }
    if !path.is_file() {
        bail!("{} doesn't exist", path.display());
    }
    Ok(match root_of(path) {
        Some(root) => Location::Folder(root.to_owned()),
        None => Location::Legacy(path.to_owned()),
    })
}

/// `name` made safe as a file name: path separators and characters Windows forbids become
/// `_`, surrounding spaces and dots go; empty becomes "Untitled".
pub fn safe_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').trim();
    if trimmed.is_empty() {
        tr().untitled.to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// The project folder for `name` in `parent`: `parent/<name>.aktis`. A name already ending
/// in `.aktis` (any case) isn't given a second one.
pub fn folder_path(parent: &Path, name: &str) -> PathBuf {
    let name = safe_name(name);
    let suffix = format!(".{FOLDER_EXTENSION}");
    if name.to_lowercase().ends_with(&suffix) && name.len() > suffix.len() {
        parent.join(name)
    } else {
        parent.join(format!("{name}{suffix}"))
    }
}

/// The folder a picked "Save As" path names: the dialog returns a file path, whose name
/// (without a `.toml` or `.aktis.toml` ending) becomes the folder's.
pub fn folder_for_pick(picked: &Path) -> PathBuf {
    let parent = picked.parent().unwrap_or(Path::new("."));
    let name = picked
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    folder_path(parent, &strip_toml(&name))
}

/// The project folder a format-1 file is saved as: `flyover.aktis.toml` →
/// `flyover.aktis/` beside it, or `flyover 2.aktis/` (3, 4 …) when that name is taken by
/// something other than a project folder.
pub fn folder_for_legacy(file: &Path) -> PathBuf {
    let parent = file.parent().unwrap_or(Path::new("."));
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = strip_toml(&name);
    let first = folder_path(parent, &stem);
    if !first.exists() || is_project_folder(&first) {
        return first;
    }
    (2..)
        .map(|n| folder_path(parent, &format!("{stem} {n}")))
        .find(|p| !p.exists())
        .expect("some number is free")
}

/// `name` without a `.aktis.toml` or `.toml` ending (any case).
fn strip_toml(name: &str) -> String {
    let lower = name.to_lowercase();
    for suffix in [format!(".{}", project_file::EXTENSION), ".toml".to_owned()] {
        if lower.ends_with(&suffix) && name.len() > suffix.len() {
            return name[..name.len() - suffix.len()].to_owned();
        }
    }
    name.to_owned()
}

/// The name shown for a project file: the project folder's name without `.aktis`
/// ("Castle"), a format-1 file's name ("flyover.aktis.toml"), or "Untitled".
pub fn display_name(file: Option<&Path>) -> String {
    let Some(file) = file else {
        return tr().untitled.to_owned();
    };
    if let Some(name) = root_of(file).and_then(Path::file_name) {
        let name = name.to_string_lossy();
        let suffix = format!(".{FOLDER_EXTENSION}");
        return match name.to_lowercase().strip_suffix(&suffix) {
            Some(stem) if !stem.is_empty() => name[..stem.len()].to_owned(),
            _ => name.into_owned(),
        };
    }
    project_file::display_name(Some(file))
}

/// Writes `file` into the project folder `root`, creating the folder when it's missing.
/// Refuses a folder that exists, isn't empty and isn't a project folder (so Save As never
/// writes into an unrelated folder). Returns the project file's path.
pub fn save(root: &Path, file: &ProjectFile) -> anyhow::Result<PathBuf> {
    if root.exists() {
        if !root.is_dir() {
            bail!("{} exists and is not a folder", root.display());
        }
        let empty = std::fs::read_dir(root)
            .with_context(|| format!("can't read {}", root.display()))?
            .next()
            .is_none();
        if !empty && !is_project_folder(root) {
            bail!(
                "{} already exists and is not an Aktis project folder",
                root.display()
            );
        }
    } else {
        std::fs::create_dir_all(root)
            .with_context(|| format!("can't create {}", root.display()))?;
    }
    let path = root.join(FILE_NAME);
    file.write(&path)?;
    Ok(path)
}

/// Shrinks tightly packed RGBA8 pixels so the longest side is at most `max_side`, averaging
/// each block of source pixels (a box filter). Smaller images come back unchanged.
pub fn downscale(width: u32, height: u32, rgba: &[u8], max_side: u32) -> (u32, u32, Vec<u8>) {
    let longest = width.max(height);
    if longest <= max_side || width == 0 || height == 0 {
        return (width, height, rgba.to_vec());
    }
    let scale = f64::from(max_side) / f64::from(longest);
    let tw = ((f64::from(width) * scale).round() as u32).max(1);
    let th = ((f64::from(height) * scale).round() as u32).max(1);
    let mut out = Vec::with_capacity((tw * th * 4) as usize);
    for ty in 0..th {
        let y0 = (u64::from(ty) * u64::from(height) / u64::from(th)) as u32;
        let y1 = ((u64::from(ty + 1) * u64::from(height) / u64::from(th)) as u32).max(y0 + 1);
        for tx in 0..tw {
            let x0 = (u64::from(tx) * u64::from(width) / u64::from(tw)) as u32;
            let x1 = ((u64::from(tx + 1) * u64::from(width) / u64::from(tw)) as u32).max(x0 + 1);
            let mut sum = [0u64; 4];
            for y in y0..y1 {
                let row = (y * width) as usize * 4;
                for x in x0..x1 {
                    let i = row + x as usize * 4;
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += u64::from(rgba[i + c]);
                    }
                }
            }
            let n = u64::from((y1 - y0) * (x1 - x0));
            out.extend(sum.iter().map(|s| ((s + n / 2) / n) as u8));
        }
    }
    (tw, th, out)
}

/// Writes `thumbnail.png` into `root` from full-size RGBA8 pixels (shrunk to
/// [`THUMBNAIL_SIDE`]), through a temporary file.
pub fn write_thumbnail(root: &Path, width: u32, height: u32, rgba: &[u8]) -> anyhow::Result<()> {
    let (w, h, small) = downscale(width, height, rgba, THUMBNAIL_SIDE);
    let path = root.join(THUMBNAIL);
    let tmp = root.join(format!("{THUMBNAIL}.tmp"));
    aktis_render::export::write_png(&tmp, w, h, &small)
        .with_context(|| format!("can't write {}", tmp.display()))?;
    std::fs::rename(&tmp, &path).with_context(|| format!("can't write {}", path.display()))
}

/// A free path for `stem` in `parent`: `make(stem)`, else `make("<stem> 2")`, 3 …
fn free_path(parent: &Path, stem: &str, make: impl Fn(&Path, &str) -> PathBuf) -> PathBuf {
    let first = make(parent, stem);
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| make(parent, &format!("{stem} {n}")))
        .find(|p| !p.exists())
        .expect("some number is free")
}

/// `<name>.aktis.toml` in `parent` (a format-1 file's name).
fn legacy_path(parent: &Path, name: &str) -> PathBuf {
    parent.join(format!("{}.{}", safe_name(name), project_file::EXTENSION))
}

/// The name a recent-projects path is shown and renamed by: a folder's name without
/// `.aktis`, a format-1 file's without `.aktis.toml`.
pub fn stem(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if path.is_dir()
        || name
            .to_lowercase()
            .ends_with(&format!(".{FOLDER_EXTENSION}"))
    {
        let suffix = format!(".{FOLDER_EXTENSION}");
        match name.to_lowercase().strip_suffix(&suffix) {
            Some(s) if !s.is_empty() => name[..s.len()].to_owned(),
            _ => name,
        }
    } else {
        strip_toml(&name)
    }
}

/// Copies the project at `path` (a project folder or a format-1 file) beside it as
/// `"<name> copy"` (then `"<name> copy 2"` …). A folder is copied whole, except its autosave.
/// Returns the copy's path.
pub fn duplicate(path: &Path) -> anyhow::Result<PathBuf> {
    let parent = path.parent().unwrap_or(Path::new("."));
    let name = fill(tr().name_copy, &[("name", &(stem(path)))]);
    if path.is_dir() {
        let to = free_path(parent, &name, folder_path);
        copy_dir(path, &to).with_context(|| format!("can't copy to {}", to.display()))?;
        Ok(to)
    } else {
        let to = free_path(parent, &name, legacy_path);
        std::fs::copy(path, &to).with_context(|| format!("can't copy to {}", to.display()))?;
        Ok(to)
    }
}

/// The autosave file in a project folder (`crate::autosave`); Duplicate skips it.
pub const AUTOSAVE: &str = ".autosave.toml";

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_name() == AUTOSAVE {
            continue;
        }
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Renames the project at `path` to `name` in the same folder: `<name>.aktis` for a project
/// folder, `<name>.aktis.toml` for a format-1 file. Refuses a name that's taken. Returns the
/// new path.
pub fn rename(path: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let parent = path.parent().unwrap_or(Path::new("."));
    let to = if path.is_dir() {
        folder_path(parent, name)
    } else {
        legacy_path(parent, name)
    };
    if to == path {
        return Ok(to);
    }
    // A case-only rename on a case-insensitive disk "exists" as the same file.
    let same_file = to.to_string_lossy().to_lowercase() == path.to_string_lossy().to_lowercase();
    if to.exists() && !same_file {
        bail!("{} already exists", to.display());
    }
    std::fs::rename(path, &to).with_context(|| format!("can't rename to {}", to.display()))?;
    Ok(to)
}

/// Moves `path` to the Trash (macOS) or Recycle Bin (Windows).
pub fn move_to_trash(path: &Path) -> anyhow::Result<()> {
    trash::delete(path).with_context(|| format!("can't move {} to the Trash", path.display()))
}

/// Shows `path` selected in Finder or Explorer (Linux: opens its folder).
pub fn reveal(path: &Path) -> anyhow::Result<()> {
    let mut cmd = if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        c.arg("-R").arg(path);
        c
    } else if cfg!(windows) {
        let mut c = std::process::Command::new("explorer");
        let mut arg = std::ffi::OsString::from("/select,");
        arg.push(path);
        c.arg(arg);
        c
    } else {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(path.parent().unwrap_or(path));
        c
    };
    cmd.spawn()
        .map(drop)
        .with_context(|| format!("can't show {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project_file::ProjectMode;

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("aktis-projectdir-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn names_and_paths() {
        let p = Path::new("/p");
        assert_eq!(folder_path(p, "Castle"), PathBuf::from("/p/Castle.aktis"));
        assert_eq!(
            folder_path(p, "Castle.AKTIS"),
            PathBuf::from("/p/Castle.AKTIS")
        );
        assert_eq!(folder_path(p, " a/b:c. "), PathBuf::from("/p/a_b_c.aktis"));
        assert_eq!(folder_path(p, "  "), PathBuf::from("/p/Untitled.aktis"));
        assert_eq!(
            folder_for_pick(Path::new("/p/Shot.aktis.toml")),
            PathBuf::from("/p/Shot.aktis")
        );
        assert_eq!(
            folder_for_pick(Path::new("/p/Shot.toml")),
            PathBuf::from("/p/Shot.aktis")
        );
        assert_eq!(
            folder_for_pick(Path::new("/p/Shot")),
            PathBuf::from("/p/Shot.aktis")
        );
        assert_eq!(display_name(None), "Untitled");
        assert_eq!(
            display_name(Some(Path::new("/p/Castle.aktis/project.aktis.toml"))),
            "Castle"
        );
        assert_eq!(
            display_name(Some(Path::new("/p/flyover.aktis.toml"))),
            "flyover.aktis.toml"
        );
        assert_eq!(
            root_of(Path::new("/p/C.aktis/project.aktis.toml")),
            Some(Path::new("/p/C.aktis"))
        );
        assert_eq!(root_of(Path::new("/p/flyover.aktis.toml")), None);
    }

    /// M21 task 8 (ADR 0047): the file picker used on macOS accepts a `.aktis` package and
    /// the project file inside a plain folder, and both open the same project.
    #[test]
    fn a_picked_package_or_its_file_opens_the_folder() {
        let ext = |p: &Path| p.extension().unwrap().to_str().unwrap().to_owned();
        let dir = temp("pick");
        let root = dir.join("Tower.aktis");
        let file = save(&root, &ProjectFile::default()).unwrap();
        for picked in [&root, &file] {
            assert!(PICK_EXTENSIONS.contains(&ext(picked).as_str()));
            assert_eq!(locate(picked).unwrap(), Location::Folder(root.clone()));
        }
        assert_eq!(PICKS_FILES, cfg!(target_os = "macos"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn save_locate_and_legacy_folders() {
        let dir = temp("save");
        let root = dir.join("Castle.aktis");
        let file = ProjectFile {
            mode: ProjectMode::Image,
            ..ProjectFile::default()
        };
        let path = save(&root, &file).unwrap();
        assert_eq!(path, root.join(FILE_NAME));
        assert_eq!(ProjectFile::read(&path).unwrap(), file.clone().normalized());
        assert_eq!(locate(&root).unwrap(), Location::Folder(root.clone()));
        assert_eq!(locate(&path).unwrap(), Location::Folder(root.clone()));
        // Saving again into an existing project folder is fine.
        save(&root, &file).unwrap();

        // A non-empty folder that isn't a project is refused, by Save and by Open.
        let other = dir.join("Other.aktis");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("notes.txt"), "mine").unwrap();
        assert!(save(&other, &file).is_err());
        assert!(locate(&other).is_err());
        assert!(locate(&dir.join("missing")).is_err());

        // A format-1 file opens as legacy and is saved as a folder beside it.
        let legacy = dir.join("flyover.aktis.toml");
        std::fs::write(&legacy, "[project]\nformat = 1\n").unwrap();
        assert_eq!(locate(&legacy).unwrap(), Location::Legacy(legacy.clone()));
        assert_eq!(folder_for_legacy(&legacy), dir.join("flyover.aktis"));
        let other_legacy = dir.join("Other.aktis.toml");
        assert_eq!(
            folder_for_legacy(&other_legacy),
            dir.join("Other 2.aktis"),
            "taken by a non-project folder"
        );
        assert_eq!(
            folder_for_legacy(&dir.join("Castle.aktis.toml")),
            root,
            "an existing project folder is reused"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn duplicate_and_rename() {
        let dir = temp("dup");
        let root = dir.join("Castle.aktis");
        save(&root, &ProjectFile::default()).unwrap();
        std::fs::write(root.join(AUTOSAVE), "x").unwrap();
        std::fs::create_dir_all(root.join("renders")).unwrap();
        std::fs::write(root.join("renders/0001.png"), "png").unwrap();
        assert_eq!(stem(&root), "Castle");

        let copy = duplicate(&root).unwrap();
        assert_eq!(copy, dir.join("Castle copy.aktis"));
        assert!(is_project_folder(&copy));
        assert!(copy.join("renders/0001.png").is_file(), "copied whole");
        assert!(!copy.join(AUTOSAVE).exists(), "not the autosave");
        assert_eq!(duplicate(&root).unwrap(), dir.join("Castle copy 2.aktis"));

        let legacy = dir.join("flyover.aktis.toml");
        std::fs::write(&legacy, "[project]\nformat = 1\n").unwrap();
        assert_eq!(stem(&legacy), "flyover");
        assert_eq!(
            duplicate(&legacy).unwrap(),
            dir.join("flyover copy.aktis.toml")
        );

        let renamed = rename(&copy, "Keep").unwrap();
        assert_eq!(renamed, dir.join("Keep.aktis"));
        assert!(is_project_folder(&renamed) && !copy.exists());
        assert!(rename(&renamed, "Castle").is_err(), "taken");
        assert_eq!(rename(&renamed, "Keep").unwrap(), renamed, "same name");
        assert_eq!(
            rename(&legacy, "old shot").unwrap(),
            dir.join("old shot.aktis.toml")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn thumbnails_are_box_filtered() {
        // 4×2 → longest side 2: each output pixel averages a 2×2 block.
        let mut rgba = Vec::new();
        for y in 0..2u8 {
            for x in 0..4u8 {
                rgba.extend([x * 10, y * 100, 0, 255]);
            }
        }
        let (w, h, small) = downscale(4, 2, &rgba, 2);
        assert_eq!((w, h), (2, 1));
        assert_eq!(small, [5, 50, 0, 255, 25, 50, 0, 255]);
        let (w, h, same) = downscale(4, 2, &rgba, 512);
        assert_eq!((w, h, same), (4, 2, rgba.clone()));

        let dir = temp("thumb");
        write_thumbnail(&dir, 4, 2, &rgba).unwrap();
        assert!(dir.join(THUMBNAIL).is_file());
        assert!(!dir.join(format!("{THUMBNAIL}.tmp")).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
