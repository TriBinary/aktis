//! Recent projects and the Minecraft library, kept in the app's saved state (M9, ADR 0022).
//! The Home screen (task 4) shows the list; it's cached here so Home doesn't read every
//! project file. See `docs/subsystems/app.md` → "Saved state".

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::packs::PackChoice;
use crate::project_dir;
use crate::project_file::{ProjectFile, ProjectMode};
use crate::shader_pack::SavedShaderPacks;

/// Most projects kept in the list.
pub const MAX_RECENT: usize = 50;

/// One recently opened or saved project, as Home shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecentProject {
    /// The project folder, or a format-1 file.
    pub path: PathBuf,
    /// Shown name ("Castle").
    pub name: String,
    /// Image or Video.
    pub mode: ProjectMode,
    /// Canvas width × height in pixels.
    pub canvas: (u32, u32),
    /// Video: frames per second.
    pub fps: Option<u32>,
    /// Video: duration in seconds.
    pub duration: Option<f64>,
    /// The world's save folder name, if the project names one.
    pub world: Option<String>,
    /// Last opened or saved, in seconds since the Unix epoch.
    pub opened: u64,
}

impl Default for RecentProject {
    fn default() -> Self {
        Self {
            path: PathBuf::new(),
            name: String::new(),
            mode: ProjectMode::default(),
            canvas: (0, 0),
            fps: None,
            duration: None,
            world: None,
            opened: 0,
        }
    }
}

impl RecentProject {
    /// The entry for `project` read from or written to the project file `file`, at `opened`.
    pub fn new(file: &Path, project: &ProjectFile, opened: u64) -> Self {
        let path = project_dir::root_of(file).unwrap_or(file).to_owned();
        let video = project.mode == ProjectMode::Video;
        Self {
            path,
            name: project_dir::display_name(Some(file)),
            mode: project.mode,
            canvas: project.output.size(),
            fps: video.then_some(project.timeline.fps),
            duration: video.then_some(project.timeline.duration),
            world: project
                .world
                .save
                .as_deref()
                .and_then(Path::file_name)
                .map(|n| n.to_string_lossy().into_owned()),
            opened,
        }
    }
}

/// The recent-projects list, most recent first, one entry per path.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recents {
    /// Entries, most recent first.
    pub list: Vec<RecentProject>,
}

impl Recents {
    /// Puts `entry` first, replacing an older entry for the same path; keeps at most
    /// [`MAX_RECENT`].
    pub fn touch(&mut self, entry: RecentProject) {
        self.list.retain(|e| e.path != entry.path);
        self.list.insert(0, entry);
        self.list.truncate(MAX_RECENT);
    }
}

/// Seconds since the Unix epoch now (0 if the clock is before it).
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// App-wide Minecraft settings, shared by every project: install folders added by hand and,
/// per game folder, the resource and shader packs offered.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    /// Install folders added with "Add folder…".
    pub extra_dirs: Vec<PathBuf>,
    /// Resource packs per game folder.
    pub packs: BTreeMap<PathBuf, PackChoice>,
    /// Shader packs per game folder.
    pub shader_packs: SavedShaderPacks,
}

#[cfg(test)]
mod tests {
    use super::*;
    use aktis_scene::timeline::{Interp, Key, Property, Value};

    fn entry(path: &str, opened: u64) -> RecentProject {
        RecentProject {
            path: PathBuf::from(path),
            opened,
            ..RecentProject::default()
        }
    }

    #[test]
    fn touch_orders_dedups_and_caps() {
        let mut r = Recents::default();
        r.touch(entry("/a.aktis", 1));
        r.touch(entry("/b.aktis", 2));
        r.touch(entry("/a.aktis", 3));
        let paths: Vec<_> = r.list.iter().map(|e| e.path.clone()).collect();
        assert_eq!(
            paths,
            [PathBuf::from("/a.aktis"), PathBuf::from("/b.aktis")]
        );
        assert_eq!(r.list[0].opened, 3);
        for i in 0..60 {
            r.touch(entry(&format!("/p{i}.aktis"), 10 + i));
        }
        assert_eq!(r.list.len(), MAX_RECENT);
        assert_eq!(r.list[0].path, PathBuf::from("/p59.aktis"));
    }

    #[test]
    fn entries_describe_the_project() {
        let mut video = ProjectFile::default();
        video.world.save = Some(PathBuf::from("/saves/Test"));
        video.timeline.fps = 60;
        video
            .timeline
            .track_mut(Property::SunAltitude)
            .set_key(Key {
                time: 1.0,
                value: Value::Scalar(1.0),
                interp: Interp::Linear,
            });
        let e = RecentProject::new(Path::new("/p/Castle.aktis/project.aktis.toml"), &video, 7);
        assert_eq!(e.path, PathBuf::from("/p/Castle.aktis"));
        assert_eq!(e.name, "Castle");
        assert_eq!(
            (e.mode, e.canvas, e.fps),
            (ProjectMode::Video, (1920, 1080), Some(60))
        );
        assert_eq!(e.world.as_deref(), Some("Test"));

        let image = ProjectFile {
            mode: ProjectMode::Image,
            ..ProjectFile::default()
        };
        let e = RecentProject::new(Path::new("/p/old.aktis.toml"), &image, 7);
        assert_eq!(e.path, PathBuf::from("/p/old.aktis.toml"));
        assert_eq!((e.fps, e.duration, e.world), (None, None, None));
    }
}
