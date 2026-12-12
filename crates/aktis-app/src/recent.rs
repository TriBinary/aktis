//! Recent projects and the Minecraft library, kept in the app's saved state (M9, ADR 0022).
//! The Home screen (task 4) shows the list; it's cached here so Home doesn't read every
//! project file. See `docs/subsystems/app.md` → "Saved state".

use crate::strings::{fill, tr};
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
    /// Whether the project is still on disk.
    pub fn exists(&self) -> bool {
        self.path.exists()
    }

    /// The entry for `project` read from or written to the project file `file`, at `opened`.
    pub fn new(file: &Path, project: &ProjectFile, opened: u64) -> Self {
        let path = project_dir::root_of(file).unwrap_or(file).to_owned();
        let video = project.mode == ProjectMode::Video;
        Self {
            path,
            name: project_dir::display_name(Some(file)),
            mode: project.mode,
            canvas: project.canvas.size(),
            fps: video.then_some(project.timeline.fps),
            duration: video.then_some(project.timeline.duration),
            world: project
                .world
                .structure
                .as_deref()
                .or(project.world.save.as_deref())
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

    /// Forgets `path`.
    pub fn remove(&mut self, path: &Path) {
        self.list.retain(|e| e.path != path);
    }

    /// Replaces the entry for `old` with `entry` where it stands (Locate…, Rename), dropping
    /// any other entry for `entry`'s path.
    pub fn replace(&mut self, old: &Path, entry: RecentProject) {
        let Some(at) = self.list.iter().position(|e| e.path == old) else {
            return self.touch(entry);
        };
        self.list[at] = entry;
        let path = self.list[at].path.clone();
        let mut i = 0;
        self.list.retain(|e| {
            i += 1;
            i - 1 == at || e.path != path
        });
    }

    /// The entries Home shows for `filter`, in its order.
    pub fn visible(&self, filter: &Filter) -> Vec<&RecentProject> {
        let query = filter.query.trim().to_lowercase();
        let mut out: Vec<&RecentProject> = self
            .list
            .iter()
            .filter(|e| filter.mode.is_none_or(|m| e.mode == m))
            .filter(|e| {
                query.is_empty()
                    || e.name.to_lowercase().contains(&query)
                    || e.world
                        .as_deref()
                        .is_some_and(|w| w.to_lowercase().contains(&query))
            })
            .collect();
        if filter.sort == Sort::Name {
            out.sort_by_key(|e| (e.name.to_lowercase(), e.path.clone()));
        }
        out
    }
}

/// How Home orders the recent projects (saved).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sort {
    /// Most recently opened or saved first.
    #[default]
    LastOpened,
    /// By name, ignoring case.
    Name,
}

/// What Home shows of the recent projects.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    /// Text to find in the name or world name (ignoring case); empty = all.
    pub query: String,
    /// Only this mode; `None` = both.
    pub mode: Option<ProjectMode>,
    /// Order.
    pub sort: Sort,
}

/// "just now", "5 min ago", "3 h ago", "Yesterday", "4 days ago", or the date
/// ("2026-11-20") for `then` seen at `now` (Unix seconds, UTC days).
pub fn ago(then: u64, now: u64) -> String {
    let secs = now.saturating_sub(then);
    let days = now / 86_400 - then.min(now) / 86_400;
    match secs {
        0..60 => tr().just_now.to_owned(),
        60..3600 => fill(tr().min_ago, &[("minutes", &(secs / 60))]),
        _ if days == 0 => fill(tr().h_ago, &[("hours", &(secs / 3600))]),
        _ if days == 1 => tr().yesterday.to_owned(),
        _ if days < 7 => fill(tr().days_ago, &[("days", &days)]),
        _ => {
            let (y, m, d) = civil_date(then / 86_400);
            format!("{y:04}-{m:02}-{d:02}")
        }
    }
}

/// Year, month and day of `days` since 1970-01-01 (Howard Hinnant's `civil_from_days`).
fn civil_date(days: u64) -> (i64, u32, u32) {
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// Seconds since the Unix epoch now (0 if the clock is before it).
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// App-wide Minecraft settings, shared by every project: install folders added by hand,
/// per game folder the resource and shader packs offered, and whether player-head skins are
/// downloaded.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    /// Install folders added with "Add folder…".
    pub extra_dirs: Vec<PathBuf>,
    /// Resource packs per game folder.
    pub packs: BTreeMap<PathBuf, PackChoice>,
    /// Shader packs per game folder.
    pub shader_packs: SavedShaderPacks,
    /// Download player-head skins from Mojang (M16 task 4); off by default.
    pub download_skins: bool,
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
    fn remove_and_replace_keep_the_order() {
        let mut r = Recents::default();
        for (p, t) in [("/c", 1), ("/b", 2), ("/a", 3)] {
            r.touch(entry(p, t));
        }
        r.replace(Path::new("/b"), entry("/moved", 9));
        let paths: Vec<_> = r.list.iter().map(|e| e.path.clone()).collect();
        assert_eq!(
            paths,
            [
                PathBuf::from("/a"),
                PathBuf::from("/moved"),
                PathBuf::from("/c")
            ]
        );
        // Replacing with a path already listed leaves one entry, where the old one stood.
        r.replace(Path::new("/c"), entry("/a", 10));
        let paths: Vec<_> = r.list.iter().map(|e| e.path.clone()).collect();
        assert_eq!(paths, [PathBuf::from("/moved"), PathBuf::from("/a")]);
        r.replace(Path::new("/unknown"), entry("/new", 11));
        assert_eq!(
            r.list[0].path,
            PathBuf::from("/new"),
            "unknown: added first"
        );
        r.remove(Path::new("/new"));
        assert_eq!(r.list.len(), 2);
        assert!(!entry("/surely/missing.aktis", 0).exists());
    }

    #[test]
    fn filter_searches_and_sorts() {
        let mut r = Recents::default();
        let mk = |p: &str, name: &str, mode, world: Option<&str>| RecentProject {
            path: PathBuf::from(p),
            name: name.to_owned(),
            mode,
            world: world.map(str::to_owned),
            ..RecentProject::default()
        };
        r.touch(mk("/1", "castle", ProjectMode::Image, Some("Test")));
        r.touch(mk("/2", "Bridge", ProjectMode::Video, Some("Castle world")));
        r.touch(mk("/3", "Arena", ProjectMode::Video, None));
        let names =
            |f: &Filter| -> Vec<String> { r.visible(f).iter().map(|e| e.name.clone()).collect() };
        assert_eq!(names(&Filter::default()), ["Arena", "Bridge", "castle"]);
        let by_name = Filter {
            sort: Sort::Name,
            ..Filter::default()
        };
        assert_eq!(names(&by_name), ["Arena", "Bridge", "castle"]);
        let castle = Filter {
            query: " CASTLE ".to_owned(),
            ..Filter::default()
        };
        assert_eq!(names(&castle), ["Bridge", "castle"], "name or world");
        let video = Filter {
            mode: Some(ProjectMode::Video),
            sort: Sort::Name,
            ..Filter::default()
        };
        assert_eq!(names(&video), ["Arena", "Bridge"]);
    }

    #[test]
    fn dates_read_naturally() {
        let now = 1_764_590_400; // 2025-12-01 12:00 UTC
        assert_eq!(ago(now - 5, now), "just now");
        assert_eq!(ago(now - 300, now), "5 min ago");
        assert_eq!(ago(now - 3 * 3600, now), "3 h ago");
        assert_eq!(ago(now - 13 * 3600, now), "Yesterday");
        assert_eq!(ago(now - 4 * 86_400, now), "4 days ago");
        assert_eq!(ago(now - 11 * 86_400, now), "2025-11-20");
        assert_eq!(ago(now + 100, now), "just now", "clock skew");
        assert_eq!(civil_date(0), (1970, 1, 1));
        assert_eq!(civil_date(11_016), (2000, 2, 29));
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
                in_handle: None,
                out_handle: None,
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
