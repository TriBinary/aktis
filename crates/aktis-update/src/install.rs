//! Installing a downloaded package: what kind of install is running, unpacking the package
//! next to it, and swapping it in once the app has quit.
//!
//! | Install | Package | How it is applied |
//! |---|---|---|
//! | `Aktis.app` (macOS) | `.dmg` | mounted, `Aktis.app` copied to `.aktis-update/` beside the app, swapped in by the new binary |
//! | Windows installer | `setup.exe` | run silently; it closes and replaces the app (`scripts/aktis.iss`) |
//! | Portable Windows folder | `.zip` | unpacked to `.aktis-update/` beside the folder, swapped in by the new binary |
//! | Anything else | — | announced only |
//!
//! The swap: the app starts the **new** binary with `--finish-update <pid> <staged>
//! <target> [--relaunch]` and quits. That process waits for the pid to end, moves the old
//! install to `.aktis-update/previous`, moves (or copies) the new one into its place,
//! restores the old one if that fails, and starts the app again when asked. The next start
//! removes `.aktis-update/` and reports a failure it left in `error.txt`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crate::Error;

/// The folder beside the install that holds an update being applied.
pub const STAGING_DIR: &str = ".aktis-update";
/// The hidden command-line flag that runs [`finish`].
pub const FINISH_FLAG: &str = "--finish-update";
/// A failed swap's message, read by [`cleanup`].
const ERROR_FILE: &str = "error.txt";
/// The old install while the new one moves in.
const PREVIOUS: &str = "previous";
/// How long the swap waits for the old app to quit.
const WAIT_FOR_EXIT: Duration = Duration::from_secs(120);

/// How the running app was installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Install {
    /// `Aktis.app` on macOS.
    MacApp {
        /// The bundle.
        app: PathBuf,
    },
    /// The Windows installer's install (`unins000.exe` beside `aktis.exe`).
    WindowsSetup {
        /// The install folder.
        dir: PathBuf,
    },
    /// The portable Windows folder.
    WindowsPortable {
        /// The folder with `aktis.exe`.
        dir: PathBuf,
    },
    /// Anything else (development builds, other systems): updates are only announced.
    Manual,
}

impl Install {
    /// The running app's install. `release_build`: built by the release workflow; any
    /// other build is [`Install::Manual`].
    pub fn current(release_build: bool) -> Self {
        match std::env::current_exe().and_then(|p| p.canonicalize()) {
            Ok(exe) => Self::detect(&exe, release_build, std::env::consts::OS),
            Err(e) => {
                log::warn!("updates: can't find the running binary: {e}");
                Self::Manual
            }
        }
    }

    /// The install `exe` belongs to on `os` (`macos`, `windows`, …).
    pub fn detect(exe: &Path, release_build: bool, os: &str) -> Self {
        if !release_build {
            return Self::Manual;
        }
        let Some(dir) = exe.parent() else {
            return Self::Manual;
        };
        match os {
            "macos" => {
                let contents = dir.parent().filter(|_| dir.ends_with("MacOS"));
                let app = contents
                    .filter(|c| c.ends_with("Contents"))
                    .and_then(Path::parent)
                    .filter(|a| a.extension().is_some_and(|e| e == "app"));
                app.map_or(Self::Manual, |app| Self::MacApp {
                    app: app.to_owned(),
                })
            }
            "windows" if dir.join("unins000.exe").is_file() => Self::WindowsSetup {
                dir: dir.to_owned(),
            },
            "windows" => Self::WindowsPortable {
                dir: dir.to_owned(),
            },
            _ => Self::Manual,
        }
    }

    /// The manifest's package kind for this install.
    pub fn kind(&self) -> Option<&'static str> {
        match self {
            Self::MacApp { .. } if std::env::consts::ARCH == "aarch64" => Some("macos-arm64"),
            Self::MacApp { .. } => Some("macos-x64"),
            Self::WindowsSetup { .. } => Some("windows-x64-setup"),
            Self::WindowsPortable { .. } => Some("windows-x64-portable"),
            Self::Manual => None,
        }
    }

    /// What a swap replaces: the bundle or the portable folder.
    fn target(&self) -> Option<&Path> {
        match self {
            Self::MacApp { app } => Some(app),
            Self::WindowsPortable { dir } => Some(dir),
            Self::WindowsSetup { .. } | Self::Manual => None,
        }
    }

    /// The staging folder, `.aktis-update` beside the bundle or portable folder.
    pub fn staging(&self) -> Option<PathBuf> {
        Some(self.target()?.parent()?.join(STAGING_DIR))
    }

    /// Gets the downloaded `package` ready to apply. Fails when the install's folder can't
    /// be written; then the user opens the package themselves.
    pub fn prepare(&self, package: &Path) -> Result<Prepared, Error> {
        let (target, staging) = match (self, self.target(), self.staging()) {
            (Self::WindowsSetup { .. }, ..) => {
                return Ok(Prepared::Installer {
                    setup: package.to_owned(),
                });
            }
            (_, Some(target), Some(staging)) => (target.to_owned(), staging),
            _ => {
                return Err(Error::Install(
                    "this install can't update itself".to_owned(),
                ));
            }
        };
        if staging.exists() {
            std::fs::remove_dir_all(&staging)
                .map_err(Error::io(format!("remove {}", staging.display())))?;
        }
        std::fs::create_dir_all(&staging)
            .map_err(Error::io(format!("create {}", staging.display())))?;
        let staged = match self {
            Self::MacApp { .. } => unpack_dmg(package, &staging)?,
            _ => unpack_zip(package, &staging)?,
        };
        let helper = match self {
            Self::MacApp { .. } => staged.join("Contents/MacOS/aktis"),
            _ => staged.join("aktis.exe"),
        };
        if !helper.is_file() {
            return Err(Error::Install(format!(
                "the package has no {}",
                helper.display()
            )));
        }
        log::info!("updates: staged {}", staged.display());
        Ok(Prepared::Swap {
            helper,
            staged,
            target,
        })
    }
}

/// A downloaded update, ready to apply when the app quits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prepared {
    /// Run the Windows installer silently.
    Installer {
        /// The installer.
        setup: PathBuf,
    },
    /// Swap `staged` in for `target` with the new binary `helper`.
    Swap {
        /// The new binary, which runs [`finish`].
        helper: PathBuf,
        /// The new bundle or folder.
        staged: PathBuf,
        /// The install it replaces.
        target: PathBuf,
    },
}

impl Prepared {
    /// Starts applying the update; the app must quit right after. `relaunch`: start the
    /// updated app once done.
    pub fn launch(&self, relaunch: bool) -> Result<(), Error> {
        let mut command = match self {
            Self::Installer { setup } => {
                let mut c = Command::new(setup);
                c.args([
                    "/VERYSILENT",
                    "/SUPPRESSMSGBOXES",
                    "/NORESTART",
                    "/CLOSEAPPLICATIONS",
                ]);
                // `scripts/aktis.iss` starts the app after installing when it sees this.
                if relaunch {
                    c.arg("/RELAUNCH=1");
                }
                c
            }
            Self::Swap {
                helper,
                staged,
                target,
            } => {
                let mut c = Command::new(helper);
                c.arg(FINISH_FLAG)
                    .arg(std::process::id().to_string())
                    .arg(staged)
                    .arg(target);
                if relaunch {
                    c.arg("--relaunch");
                }
                c
            }
        };
        // `aktis.exe` is a console program: no console window for the swap.
        #[cfg(windows)]
        if matches!(self, Self::Swap { .. }) {
            use std::os::windows::process::CommandExt as _;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        log::info!("updates: applying with {command:?}");
        command
            .spawn()
            .map(drop)
            .map_err(Error::io("start the update"))
    }
}

/// Mounts `dmg`, copies its `Aktis.app` into `staging` with `ditto` and unmounts it.
fn unpack_dmg(dmg: &Path, staging: &Path) -> Result<PathBuf, Error> {
    let mount = staging.join("mount");
    run(Command::new("hdiutil")
        .args(["attach", "-nobrowse", "-readonly", "-noautoopen", "-quiet"])
        .arg("-mountpoint")
        .arg(&mount)
        .arg(dmg))?;
    let staged = staging.join("Aktis.app");
    let copied = run(Command::new("ditto")
        .arg(mount.join("Aktis.app"))
        .arg(&staged));
    let detached = run(Command::new("hdiutil")
        .args(["detach", "-quiet", "-force"])
        .arg(&mount));
    copied?;
    if let Err(e) = detached {
        log::warn!("updates: {e}");
    }
    Ok(staged)
}

/// Unpacks the portable `.zip` into `staging` and returns the folder with `aktis.exe`.
fn unpack_zip(zip: &Path, staging: &Path) -> Result<PathBuf, Error> {
    let unpacked = staging.join("unpacked");
    let file = std::fs::File::open(zip).map_err(Error::io(format!("open {}", zip.display())))?;
    zip::ZipArchive::new(file)
        .and_then(|mut a| a.extract(&unpacked))
        .map_err(|e| Error::Install(format!("unpack {}: {e}", zip.display())))?;
    if unpacked.join("aktis.exe").is_file() {
        return Ok(unpacked);
    }
    // The release `.zip` holds one folder, `aktis-<version>-windows-x64/`.
    std::fs::read_dir(&unpacked)
        .map_err(Error::io(format!("read {}", unpacked.display())))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.join("aktis.exe").is_file())
        .ok_or_else(|| Error::Install(format!("{} has no aktis.exe", zip.display())))
}

/// Runs `command` and fails unless it succeeds.
fn run(command: &mut Command) -> Result<(), Error> {
    let output = command
        .output()
        .map_err(Error::io(format!("run {command:?}")))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(Error::Install(format!(
            "{command:?}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )))
    }
}

/// Runs [`finish`] when `args` (the whole command line, program first) start with
/// [`FINISH_FLAG`]; returns the exit code, or `None` for any other command line.
pub fn finish_from_args(args: &[String]) -> Option<i32> {
    if args.get(1).map(String::as_str) != Some(FINISH_FLAG) {
        return None;
    }
    let (Some(pid), Some(staged), Some(target)) = (
        args.get(2).and_then(|p| p.parse().ok()),
        args.get(3),
        args.get(4),
    ) else {
        log::error!("usage: aktis {FINISH_FLAG} <pid> <staged> <target> [--relaunch]");
        return Some(2);
    };
    let relaunch = args.get(5).is_some_and(|a| a == "--relaunch");
    match finish(pid, Path::new(staged), Path::new(target), relaunch) {
        Ok(()) => Some(0),
        Err(e) => {
            log::error!("updates: {e}");
            Some(1)
        }
    }
}

/// Waits for process `pid` to end, swaps `staged` in for `target` and, with `relaunch`,
/// starts the app again. A failure leaves the old install in place and its message in
/// `.aktis-update/error.txt` for [`cleanup`].
pub fn finish(pid: u32, staged: &Path, target: &Path, relaunch: bool) -> Result<(), Error> {
    let staging = target
        .parent()
        .map(|p| p.join(STAGING_DIR))
        .ok_or_else(|| Error::Install(format!("{} has no parent", target.display())))?;
    wait_for_exit(pid);
    let result = swap(staged, target, &staging);
    if let Err(e) = &result {
        let _ = std::fs::write(staging.join(ERROR_FILE), e.to_string());
    }
    if relaunch {
        let mut command = if cfg!(target_os = "macos") {
            let mut c = Command::new("open");
            c.arg(target);
            c
        } else {
            let mut c = Command::new(target.join("aktis.exe"));
            c.current_dir(target);
            c
        };
        if let Err(e) = command.spawn() {
            log::error!("updates: can't start {}: {e}", target.display());
        }
    }
    let _ = std::fs::remove_dir_all(staging.join(PREVIOUS));
    result
}

/// Waits until process `pid` has ended, at most [`WAIT_FOR_EXIT`].
fn wait_for_exit(pid: u32) {
    use sysinfo::{Pid, ProcessesToUpdate, System};
    let pid = Pid::from_u32(pid);
    let mut system = match System::new() {
        Ok(s) => s,
        Err(e) => {
            log::warn!("updates: can't watch process {pid} ({e}); waiting 5 s");
            std::thread::sleep(Duration::from_secs(5));
            return;
        }
    };
    let start = Instant::now();
    while start.elapsed() < WAIT_FOR_EXIT {
        system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
        if system.process(pid).is_none() {
            return;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    log::warn!("updates: process {pid} is still running; swapping anyway");
}

/// Moves `target` to `<staging>/previous` and `staged` into its place (a copy when moving
/// fails, as it does while `staged` holds the running binary on Windows). Puts `target`
/// back on failure.
fn swap(staged: &Path, target: &Path, staging: &Path) -> Result<(), Error> {
    let previous = staging.join(PREVIOUS);
    let _ = std::fs::remove_dir_all(&previous);
    // Windows may hold the old files for a moment after the app quits (virus scanners).
    let mut tries = 0;
    loop {
        match std::fs::rename(target, &previous) {
            Ok(()) => break,
            Err(e) if tries < 20 => {
                log::info!("updates: waiting to move {}: {e}", target.display());
                tries += 1;
                std::thread::sleep(Duration::from_millis(500));
            }
            Err(e) => return Err(Error::io(format!("move {}", target.display()))(e)),
        }
    }
    let moved = std::fs::rename(staged, target).or_else(|_| copy_dir(staged, target));
    match moved {
        Ok(()) => {
            log::info!("updates: installed {}", target.display());
            Ok(())
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(target);
            std::fs::rename(&previous, target)
                .map_err(Error::io(format!("restore {}", target.display())))?;
            Err(Error::io(format!("install {}", target.display()))(e))
        }
    }
}

/// Copies the folder `from` to `to` (which must not exist), symlinks as symlinks.
fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let (src, dst) = (entry.path(), to.join(entry.file_name()));
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_dir(&src, &dst)?;
        } else if kind.is_symlink() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(std::fs::read_link(&src)?, &dst)?;
            #[cfg(not(unix))]
            std::fs::copy(&src, &dst).map(drop)?;
        } else {
            std::fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

/// Removes what an earlier update left beside `install` and returns the message of a swap
/// that failed, if one did. Call it once at start.
pub fn cleanup(install: &Install) -> Option<String> {
    let staging = install.staging()?;
    if !staging.exists() {
        return None;
    }
    let error = std::fs::read_to_string(staging.join(ERROR_FILE)).ok();
    if let Err(e) = std::fs::remove_dir_all(&staging) {
        // The swap's helper may still be finishing; the next start tries again.
        log::info!("updates: can't remove {} yet: {e}", staging.display());
    }
    error
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aktis-update-install-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn detects_installs() {
        let dir = temp("detect");
        let exe = Path::new("/Applications/Aktis.app/Contents/MacOS/aktis");
        assert_eq!(
            Install::detect(exe, true, "macos"),
            Install::MacApp {
                app: PathBuf::from("/Applications/Aktis.app")
            }
        );
        assert_eq!(Install::detect(exe, false, "macos"), Install::Manual);
        assert_eq!(
            Install::detect(Path::new("/repo/target/release/aktis"), true, "macos"),
            Install::Manual
        );
        assert_eq!(Install::detect(exe, true, "linux"), Install::Manual);

        let exe = dir.join("Aktis/aktis.exe");
        write(&exe, "");
        assert_eq!(
            Install::detect(&exe, true, "windows"),
            Install::WindowsPortable {
                dir: dir.join("Aktis")
            }
        );
        write(&dir.join("Aktis/unins000.exe"), "");
        let setup = Install::detect(&exe, true, "windows");
        assert_eq!(setup.kind(), Some("windows-x64-setup"));
        assert_eq!(setup.staging(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn swaps_and_restores() {
        let dir = temp("swap");
        let (target, staging) = (dir.join("Aktis"), dir.join(STAGING_DIR));
        write(&target.join("aktis.exe"), "old");
        write(&staging.join("new/aktis.exe"), "new");
        write(&staging.join("new/sub/lib.dll"), "lib");
        swap(&staging.join("new"), &target, &staging).unwrap();
        assert_eq!(
            std::fs::read_to_string(target.join("aktis.exe")).unwrap(),
            "new"
        );
        assert!(target.join("sub/lib.dll").is_file());
        assert!(staging.join("previous/aktis.exe").is_file());

        // A staged folder that isn't there: the install is put back.
        let err = swap(&staging.join("missing"), &target, &staging).unwrap_err();
        assert!(matches!(err, Error::Io { .. }), "{err}");
        assert_eq!(
            std::fs::read_to_string(target.join("aktis.exe")).unwrap(),
            "new"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn copies_folders() {
        let dir = temp("copy");
        write(&dir.join("a/x.txt"), "x");
        write(&dir.join("a/b/y.txt"), "y");
        copy_dir(&dir.join("a"), &dir.join("c")).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("c/b/y.txt")).unwrap(), "y");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prepares_a_portable_zip_and_cleans_up() {
        use std::io::Write as _;
        let dir = temp("portable");
        let zip_path = dir.join("aktis.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("aktis-0.3.0-windows-x64/aktis.exe", options)
            .unwrap();
        zip.write_all(b"new").unwrap();
        zip.finish().unwrap();

        let install = Install::WindowsPortable {
            dir: dir.join("Aktis"),
        };
        std::fs::create_dir_all(dir.join("Aktis")).unwrap();
        let Prepared::Swap {
            helper,
            staged,
            target,
        } = install.prepare(&zip_path).unwrap()
        else {
            panic!("a swap");
        };
        assert_eq!(std::fs::read_to_string(&helper).unwrap(), "new");
        assert!(staged.starts_with(dir.join(STAGING_DIR)));
        assert_eq!(target, dir.join("Aktis"));

        // A failure left by the swap is reported once, and the folder goes.
        write(&dir.join(STAGING_DIR).join(ERROR_FILE), "it broke");
        assert_eq!(cleanup(&install).as_deref(), Some("it broke"));
        assert!(!dir.join(STAGING_DIR).exists());
        assert_eq!(cleanup(&install), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_flag_is_read_only_when_first() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(finish_from_args(&args(&["aktis"])), None);
        assert_eq!(
            finish_from_args(&args(&["aktis", "render", FINISH_FLAG])),
            None
        );
        assert_eq!(
            finish_from_args(&args(&["aktis", FINISH_FLAG, "x"])),
            Some(2)
        );
    }
}
