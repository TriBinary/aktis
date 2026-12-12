//! Project templates (M21 task 3): File › Save as template… keeps a project's settings as a
//! project folder in the settings folder's `templates/`, and the New Project dialog's
//! "Start from" lists them. Behaviour: `docs/subsystems/app.md` → "Templates".
//!
//! A template keeps the mode, canvas, frame rate and length, engine settings, the scene's
//! look (sun, sky, fog, clouds, weather, night, water, block light, materials, post), the
//! variants and the output settings; not the camera, props, clip box, views or keys. The
//! world and packs only when asked.

use std::path::{Path, PathBuf};

use aktis_scene::timeline::Timeline;
use anyhow::Context as _;

use crate::project_dir;
use crate::project_file::{PacksSection, ProjectFile, WorldSection};

/// The folder of templates inside the settings folder.
pub const FOLDER: &str = "templates";

/// Where templates are kept: `templates/` in the app's settings folder.
pub fn dir() -> Option<PathBuf> {
    crate::autosave::settings_dir().map(|d| d.join(FOLDER))
}

/// `project` as a template: what a template doesn't keep is reset (see the module docs);
/// `keep_world` keeps `[world]` and `[packs]`.
pub fn of(project: &ProjectFile, keep_world: bool) -> ProjectFile {
    let mut t = project.clone();
    t.scene.camera = aktis_scene::Camera::default();
    t.scene.props.clear();
    t.scene.clip = aktis_scene::Clip::default();
    t.views.clear();
    let duration = project.timeline.duration;
    t.timeline = Timeline {
        fps: project.timeline.fps,
        duration,
        in_point: 0.0,
        out_point: duration,
        ..Timeline::default()
    };
    if !keep_world {
        t.world = WorldSection::default();
        t.packs = PacksSection::default();
    }
    t.normalized()
}

/// The template folder for `name` in `dir` (`<name>.aktis`).
pub fn path(dir: &Path, name: &str) -> PathBuf {
    project_dir::folder_path(dir, name)
}

/// Writes `template` as `name` into `dir`, replacing a template of that name, with the sky
/// images it names copied from the project folder `from` (if any). Returns the folder.
pub fn save(
    dir: &Path,
    name: &str,
    template: &ProjectFile,
    from: Option<&Path>,
) -> anyhow::Result<PathBuf> {
    let root = path(dir, name);
    if root.is_dir() {
        std::fs::remove_dir_all(&root)
            .with_context(|| format!("can't replace {}", root.display()))?;
    }
    project_dir::save(&root, template)?;
    if let Some(from) = from {
        copy_scene_files(template, from, &root)?;
    }
    Ok(root)
}

/// The templates in `dir`, by name: `(folder, name)`.
pub fn list(dir: &Path) -> Vec<(PathBuf, String)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<(PathBuf, String)> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| project_dir::is_project_folder(p))
        .map(|p| {
            let name = project_dir::display_name(Some(&p.join(project_dir::FILE_NAME)));
            (p, name)
        })
        .collect();
    out.sort_by_key(|(_, name)| name.to_lowercase());
    out
}

/// The files inside a project folder that `project`'s scene names: the sky image and
/// skybox faces given as relative paths (imported into `sky/`).
fn scene_files(project: &ProjectFile) -> impl Iterator<Item = &str> {
    let map = &project.scene.sky.map;
    std::iter::once(map.path.as_str())
        .chain(map.faces.iter().map(String::as_str))
        .filter(|p| !p.is_empty() && Path::new(p).is_relative())
        .filter(|p| {
            !Path::new(p)
                .components()
                .any(|c| c == std::path::Component::ParentDir)
        })
}

/// Whether `project`'s scene names files inside its project folder (a relative sky image).
pub fn names_files(project: &ProjectFile) -> bool {
    scene_files(project).next().is_some()
}

/// Copies the files `project`'s scene names from the project folder `from` into `to`
/// (Save as template, and a new project made from a template or another project). Files
/// missing in `from` are skipped.
pub fn copy_scene_files(project: &ProjectFile, from: &Path, to: &Path) -> anyhow::Result<()> {
    if from == to {
        return Ok(());
    }
    for file in scene_files(project) {
        let (src, dest) = (from.join(file), to.join(file));
        if !src.is_file() || dest.exists() {
            continue;
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("can't create {}", parent.display()))?;
        }
        std::fs::copy(&src, &dest).with_context(|| format!("can't copy {}", src.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
