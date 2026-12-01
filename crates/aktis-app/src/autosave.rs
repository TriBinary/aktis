//! Autosave and recovery (M9 task 9, ADR 0022): while a project has unsaved changes it's
//! written every [`INTERVAL`] to `.autosave.toml` in its folder (an untitled project to
//! `untitled.autosave.toml` in the app's settings folder). Opening a project whose autosave
//! is newer than its file offers to recover it. See `docs/subsystems/app.md` → "Autosave
//! and recovery".

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use crate::project_dir;
use crate::project_file::ProjectFile;

/// How long changes wait before they're autosaved.
pub const INTERVAL: Duration = Duration::from_secs(30);
/// An untitled project's autosave, in the app's settings folder.
pub const UNTITLED: &str = "untitled.autosave.toml";

/// The app's settings folder (where eframe keeps `app.ron`).
pub fn settings_dir() -> Option<PathBuf> {
    eframe::storage_dir("Aktis")
}

/// Where the project whose file is `file` autosaves: `.autosave.toml` in its folder, or for
/// an untitled project (`None`) [`UNTITLED`] in the settings folder. An older single file
/// has no autosave until it's saved as a folder.
pub fn path_for(file: Option<&Path>) -> Option<PathBuf> {
    match file {
        Some(f) => project_dir::root_of(f).map(|r| r.join(project_dir::AUTOSAVE)),
        None => settings_dir().map(|d| d.join(UNTITLED)),
    }
}

/// When to autosave: changes must have waited [`INTERVAL`] since they began or since the last
/// autosave.
#[derive(Debug, Default)]
pub struct Autosaver {
    /// Since when there are changes not yet autosaved (or the last autosave).
    since: Option<Instant>,
    /// What the last autosave wrote (the same state isn't written twice).
    written: Option<ProjectFile>,
}

impl Autosaver {
    /// Called once per frame with whether the project has unsaved changes and its state:
    /// returns the state to write when an autosave is due.
    pub fn check(
        &mut self,
        dirty: bool,
        now: Instant,
        state: impl FnOnce() -> ProjectFile,
    ) -> Option<ProjectFile> {
        if !dirty {
            *self = Self::default();
            return None;
        }
        let since = *self.since.get_or_insert(now);
        if now.duration_since(since) < INTERVAL {
            return None;
        }
        self.since = Some(now);
        let state = state();
        if self.written.as_ref() == Some(&state) {
            return None;
        }
        self.written = Some(state.clone());
        Some(state)
    }

    /// Forgets the timer and the last autosave (after Save, Open, New, Don't Save).
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Writes an autosave (creating its folder) through a temporary file.
pub fn write(path: &Path, state: &ProjectFile) -> anyhow::Result<()> {
    use anyhow::Context;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("can't create {}", dir.display()))?;
    }
    state.write(path)
}

/// Deletes an autosave; a missing one is fine.
pub fn remove(path: &Path) {
    if let Err(e) = std::fs::remove_file(path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("can't delete {}: {e}", path.display());
    }
}

/// Whether an autosave modified at `autosave` is newer than a project file modified at
/// `file` (`None`: there's no file, as for an untitled project).
pub fn newer(autosave: SystemTime, file: Option<SystemTime>) -> bool {
    file.is_none_or(|f| autosave > f)
}

/// What can be recovered for the project whose file is `file` (`None` = untitled): the
/// autosaved state and when it was written, when its autosave exists and is newer than the
/// file. An autosave that can't be read is logged and skipped.
pub fn recovery(file: Option<&Path>) -> Option<(PathBuf, ProjectFile, SystemTime)> {
    let path = path_for(file)?;
    let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let saved = modified(&path)?;
    if !newer(saved, file.and_then(modified)) {
        return None;
    }
    match ProjectFile::read(&path) {
        Ok(state) => Some((path, state, saved)),
        Err(e) => {
            log::warn!("autosave: {e:#}");
            None
        }
    }
}

/// When an autosave was written, as Home dates projects ("5 min ago", "Yesterday"): local
/// clock times would need a time-zone crate.
pub fn when(saved: SystemTime) -> String {
    let secs = |t: SystemTime| {
        t.duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    };
    crate::recent::ago(secs(saved), crate::recent::now())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project_file::ProjectMode;

    #[test]
    fn autosaves_after_the_interval_while_dirty() {
        let t0 = Instant::now();
        let mut a = Autosaver::default();
        let state = |alt: f32| {
            let mut p = ProjectFile::default();
            p.scene.sun.altitude = alt;
            p
        };
        assert!(a.check(false, t0, || state(1.0)).is_none());
        assert!(
            a.check(true, t0, || state(1.0)).is_none(),
            "changes just began"
        );
        assert!(a.check(true, t0 + INTERVAL / 2, || state(1.0)).is_none());
        let first = a.check(true, t0 + INTERVAL, || state(1.0));
        assert_eq!(first, Some(state(1.0)), "due after the interval");
        assert!(
            a.check(true, t0 + INTERVAL * 2, || state(1.0)).is_none(),
            "the same state isn't written twice"
        );
        assert_eq!(
            a.check(true, t0 + INTERVAL * 3, || state(2.0)),
            Some(state(2.0))
        );
        // Saved (clean): the timer starts over at the next change.
        assert!(a.check(false, t0 + INTERVAL * 4, || state(2.0)).is_none());
        assert!(a.check(true, t0 + INTERVAL * 4, || state(3.0)).is_none());
        a.reset();
        assert!(
            a.check(true, t0 + INTERVAL * 5, || state(3.0)).is_none(),
            "reset"
        );
    }

    #[test]
    fn recovery_needs_a_newer_autosave() {
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        assert!(newer(t, None), "untitled: any autosave");
        assert!(newer(t + Duration::from_secs(1), Some(t)));
        assert!(!newer(t, Some(t)));
        assert!(!newer(t, Some(t + Duration::from_secs(1))), "saved since");

        let dir = std::env::temp_dir().join(format!("aktis-autosave-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let root = dir.join("Castle.aktis");
        let file = project_dir::save(&root, &ProjectFile::default()).unwrap();
        assert!(recovery(Some(&file)).is_none(), "no autosave");
        let auto = path_for(Some(&file)).unwrap();
        assert_eq!(auto, root.join(".autosave.toml"));
        let state = ProjectFile {
            mode: ProjectMode::Image,
            ..ProjectFile::default()
        };
        write(&auto, &state).unwrap();
        let old = SystemTime::now() - Duration::from_secs(3600);
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let (path, back, _) = recovery(Some(&file)).expect("newer autosave");
        assert_eq!((path, back), (auto.clone(), state.normalized()));
        // Saved after the autosave: nothing to recover.
        std::fs::File::options()
            .write(true)
            .open(&auto)
            .unwrap()
            .set_modified(old - Duration::from_secs(60))
            .unwrap();
        assert!(recovery(Some(&file)).is_none());
        remove(&auto);
        remove(&auto);
        assert!(!auto.exists());
        assert!(
            path_for(Some(Path::new("/p/old.aktis.toml"))).is_none(),
            "older files"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
