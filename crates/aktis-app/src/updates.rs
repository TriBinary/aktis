//! App updates (ADR 0057): when to check, the download in the background, and applying it
//! when the app quits. The work itself is in `aktis-update`; the UI is in `app/updates.rs`.
//! Behaviour: `docs/subsystems/updates.md`.
//!
//! - Only builds made by the release workflow (`AKTIS_RELEASE` set at build time) with an
//!   update key check, unless [`aktis_update::SOURCES_ENV`] is set (testing a mirror).
//! - The first start asks whether to check; the answer is saved. With checks on, the app
//!   asks the sources at most once a day; Edit › Updates › Check Now asks at once.
//! - A newer version is downloaded and unpacked next to the app in the background, then
//!   installed when the app quits; "Restart to update" quits and starts it again.
//! - An install that can't update itself (a development build, a folder that can't be
//!   written) only shows the version, with the download or the release page to open.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};

use aktis_update::{Channel, Install, Prepared, Source};
use serde::{Deserialize, Serialize};

/// Built by the release workflow, which sets `AKTIS_RELEASE`: only such builds install
/// updates.
pub const RELEASE_BUILD: bool = option_env!("AKTIS_RELEASE").is_some();

/// Seconds between automatic checks.
const CHECK_EVERY: u64 = 24 * 60 * 60;

/// The saved update choices.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdatePrefs {
    /// Check automatically; `None` until the first-start question is answered.
    pub check: Option<bool>,
    /// The channel chosen in Edit › Updates; `None` = the running version's.
    pub channel: Option<Channel>,
    /// When the last check started (seconds since the Unix epoch).
    pub last_check: u64,
}

/// What the updater is doing, for the UI.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Status {
    /// Nothing to show.
    #[default]
    Idle,
    /// Asking the sources.
    Checking,
    /// No newer version (shown only after Check Now).
    UpToDate,
    /// Downloading `version`.
    Downloading {
        /// The new version.
        version: String,
        /// Bytes so far.
        done: u64,
        /// The package's size.
        total: u64,
    },
    /// `version` is installed when the app quits.
    Ready {
        /// The new version.
        version: String,
    },
    /// `version` is out, but this install can't update itself.
    Available {
        /// The new version.
        version: String,
        /// The downloaded package, to open.
        file: Option<PathBuf>,
        /// The release page (may be empty).
        page: String,
    },
    /// The check or download failed (shown only after Check Now).
    Failed(String),
}

/// A message from the worker thread.
enum Msg {
    Status(Status),
    Prepared(String, Prepared),
}

/// The updater: its saved choices and what it is doing.
pub struct Updates {
    /// Saved with the app's state.
    pub prefs: UpdatePrefs,
    /// How the app was installed.
    install: Install,
    /// Whether this build checks at all.
    enabled: bool,
    status: Status,
    /// The update to apply on quit.
    prepared: Option<Prepared>,
    worker: Option<Receiver<Msg>>,
    cancel: Arc<AtomicBool>,
    /// Check Now started the running check: show "up to date" and failures.
    manual: bool,
    /// Start the app again after applying the update.
    relaunch: bool,
    /// The first-start question was answered or dismissed this session.
    asked: bool,
    /// A failure the last swap left, shown once.
    pub failed_swap: Option<String>,
}

impl Updates {
    /// The updater with `prefs`; removes what an earlier update left beside the app.
    pub fn new(prefs: UpdatePrefs) -> Self {
        let install = Install::current(RELEASE_BUILD);
        let testing = std::env::var_os(aktis_update::SOURCES_ENV).is_some();
        let has_keys = !aktis_update::keys::public_keys().is_empty();
        let enabled = (RELEASE_BUILD || testing) && has_keys;
        if (RELEASE_BUILD || testing) && !has_keys {
            log::info!("updates: this build has no update key; not checking");
        }
        let failed_swap = aktis_update::cleanup(&install);
        if let Some(e) = &failed_swap {
            log::error!("updates: the last update failed: {e}");
        }
        log::info!("updates: {install:?}, enabled {enabled}");
        Self {
            prefs,
            install,
            enabled,
            status: Status::Idle,
            prepared: None,
            worker: None,
            cancel: Arc::new(AtomicBool::new(false)),
            manual: false,
            relaunch: false,
            asked: false,
            failed_swap,
        }
    }

    /// Whether this build checks for updates.
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// The channel followed.
    pub fn channel(&self) -> Channel {
        self.prefs
            .channel
            .unwrap_or_else(|| Channel::of(&aktis_update::current_version()))
    }

    /// What to show.
    pub fn status(&self) -> &Status {
        &self.status
    }

    /// Whether the first-start question should be shown.
    pub fn should_ask(&self) -> bool {
        self.enabled && self.prefs.check.is_none() && !self.asked
    }

    /// Records the answer to the first-start question (`None`: dismissed, ask next start).
    pub fn answer(&mut self, ctx: &egui::Context, check: Option<bool>) {
        self.asked = true;
        if check.is_some() {
            self.prefs.check = check;
        }
        if check == Some(true) {
            self.start(ctx, false);
        }
    }

    /// Turns automatic checks on or off.
    pub fn set_automatic(&mut self, ctx: &egui::Context, on: bool) {
        self.prefs.check = Some(on);
        if on {
            self.tick(ctx);
        }
    }

    /// Follows Beta (`true`) or Stable.
    pub fn set_beta(&mut self, beta: bool) {
        self.prefs.channel = Some(if beta { Channel::Beta } else { Channel::Stable });
    }

    /// Takes the worker's news and starts the daily check when it is due.
    pub fn tick(&mut self, ctx: &egui::Context) {
        if let Some(rx) = self.worker.take() {
            let running = loop {
                match rx.try_recv() {
                    Ok(Msg::Status(status)) => self.status = status,
                    Ok(Msg::Prepared(version, prepared)) => {
                        self.prepared = Some(prepared);
                        self.status = Status::Ready { version };
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break true,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => break false,
                }
            };
            if running {
                self.worker = Some(rx);
            } else if !self.manual {
                // Automatic checks stay quiet about "up to date" and failures.
                if matches!(self.status, Status::UpToDate | Status::Failed(_)) {
                    self.status = Status::Idle;
                }
            }
        }
        let due = crate::recent::now().saturating_sub(self.prefs.last_check) >= CHECK_EVERY;
        if self.enabled && self.prefs.check == Some(true) && due {
            self.start(ctx, false);
        }
    }

    /// Checks now (Edit › Updates › Check Now).
    pub fn check_now(&mut self, ctx: &egui::Context) {
        self.start(ctx, true);
    }

    /// Whether an update is ready to install.
    pub fn ready(&self) -> bool {
        self.prepared.is_some()
    }

    /// Quits, installs the update and starts the app again. Unsaved changes and a running
    /// queue are asked about as for any quit.
    pub fn restart(&mut self, ctx: &egui::Context) {
        self.relaunch = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// The app is quitting: stops a download and applies a ready update.
    pub fn on_exit(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(prepared) = &self.prepared
            && let Err(e) = prepared.launch(self.relaunch)
        {
            log::error!("updates: {e}");
        }
    }

    /// Starts a check, and the download after it, unless one is running or an update is
    /// already ready.
    fn start(&mut self, ctx: &egui::Context, manual: bool) {
        if !self.enabled || self.worker.is_some() || self.prepared.is_some() {
            return;
        }
        self.manual = manual;
        self.prefs.last_check = crate::recent::now();
        self.status = Status::Checking;
        let (tx, rx) = std::sync::mpsc::channel();
        self.worker = Some(rx);
        let job = Job {
            channel: self.channel(),
            install: self.install.clone(),
            cancel: self.cancel.clone(),
            tx,
            ctx: ctx.clone(),
        };
        let spawned = std::thread::Builder::new()
            .name("updates".to_owned())
            .spawn(move || job.run());
        if let Err(e) = spawned {
            log::error!("updates: {e}");
            self.worker = None;
            self.status = Status::Idle;
        }
    }
}

/// The worker thread's inputs.
struct Job {
    channel: Channel,
    install: Install,
    cancel: Arc<AtomicBool>,
    tx: Sender<Msg>,
    ctx: egui::Context,
}

impl Job {
    fn send(&self, msg: Msg) {
        let _ = self.tx.send(msg);
        self.ctx.request_repaint();
    }

    fn run(self) {
        let sources = Source::list();
        let keys = aktis_update::keys::public_keys();
        let fetch = aktis_update::Http::new();
        let current = aktis_update::current_version();
        let found = match aktis_update::check(&sources, self.channel, &current, &keys, &fetch) {
            Ok(Some(found)) => found,
            Ok(None) => return self.send(Msg::Status(Status::UpToDate)),
            Err(e) => return self.send(Msg::Status(Status::Failed(e.to_string()))),
        };
        let version = found.manifest.version.clone();
        let available = |file| {
            Msg::Status(Status::Available {
                version: version.clone(),
                file,
                page: found.manifest.page.clone(),
            })
        };
        let (Some(kind), Some(dir)) = (self.install.kind(), download_dir()) else {
            return self.send(available(None));
        };
        clear_old_downloads(&dir, found.manifest.assets.get(kind).map(|a| &a.file));
        let mut shown = u64::MAX;
        let downloaded = aktis_update::download(
            &found,
            &sources,
            kind,
            &dir,
            &fetch,
            &mut |done, total| {
                // A message per percent at most.
                let percent = done * 100 / total.max(1);
                if percent != shown {
                    shown = percent;
                    self.send(Msg::Status(Status::Downloading {
                        version: version.clone(),
                        done,
                        total,
                    }));
                }
            },
            &self.cancel,
        );
        let package = match downloaded {
            Ok(p) => p,
            Err(aktis_update::Error::Cancelled) => return,
            Err(e) => return self.send(Msg::Status(Status::Failed(e.to_string()))),
        };
        match self.install.prepare(&package) {
            Ok(prepared) => self.send(Msg::Prepared(version.clone(), prepared)),
            Err(e) => {
                // The app's folder can't be written: the user installs it.
                log::warn!("updates: {e}");
                self.send(available(Some(package)));
            }
        }
    }
}

/// Where packages are downloaded: `Aktis/updates` in the OS cache folder.
fn download_dir() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|d| d.cache_dir().join("Aktis").join("updates"))
}

/// Removes earlier downloads from `dir`, keeping `keep`.
fn clear_old_downloads(dir: &std::path::Path, keep: Option<&String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name();
        if keep.is_none_or(|k| name.to_string_lossy() != k.as_str()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Opens `target` (a file or a web page) with the system's default app.
pub fn open(target: &std::ffi::OsStr) {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    if let Err(e) = std::process::Command::new(program).arg(target).spawn() {
        log::error!("can't open {}: {e}", target.to_string_lossy());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefs_round_trip_through_ron() {
        let prefs = UpdatePrefs {
            check: Some(true),
            channel: Some(Channel::Beta),
            last_check: 42,
        };
        let text = ron::ser::to_string(&prefs).unwrap();
        assert_eq!(ron::from_str::<UpdatePrefs>(&text).unwrap(), prefs);
        assert_eq!(
            ron::from_str::<UpdatePrefs>("()").unwrap(),
            UpdatePrefs::default()
        );
    }

    #[test]
    fn old_downloads_go() {
        let dir = std::env::temp_dir().join("aktis-app-update-downloads");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["a.dmg", "b.dmg", "b.dmg.part"] {
            std::fs::write(dir.join(f), "").unwrap();
        }
        clear_old_downloads(&dir, Some(&"b.dmg".to_owned()));
        assert!(dir.join("b.dmg").exists());
        assert!(!dir.join("a.dmg").exists() && !dir.join("b.dmg.part").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
