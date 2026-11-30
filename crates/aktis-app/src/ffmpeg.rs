//! Video encoding through the user's own ffmpeg (M7 task 10, ADR 0018): finding it, the
//! argument list per preset, and running it as a child process on a worker thread.
//! Behaviour: `docs/subsystems/app.md` → "Video encoding".

use std::ffi::OsString;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};

use crate::output::OutputFormat;

/// Lines of ffmpeg's output kept for an error message.
pub const ERROR_LINES: usize = 12;

/// A working ffmpeg.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ffmpeg {
    /// The executable.
    pub path: PathBuf,
    /// The version from `ffmpeg -version` (e.g. `9.1`).
    pub version: String,
}

/// The executable's file name on this platform.
pub fn exe_name(windows: bool) -> &'static str {
    if windows { "ffmpeg.exe" } else { "ffmpeg" }
}

/// Where to look, in order: every `PATH` entry, then the usual install folders (an app
/// started from Finder doesn't get the shell's `PATH`, so Homebrew's folder isn't on it).
/// `home` is the user's home folder, `local_app_data` Windows' `%LOCALAPPDATA%`.
pub fn candidates(
    path_env: Option<&OsString>,
    windows: bool,
    home: Option<&Path>,
    local_app_data: Option<&Path>,
) -> Vec<PathBuf> {
    let exe = exe_name(windows);
    let mut dirs: Vec<PathBuf> = path_env
        .map(|p| std::env::split_paths(p).collect())
        .unwrap_or_default();
    if windows {
        if let Some(local) = local_app_data {
            dirs.push(local.join("Microsoft").join("WinGet").join("Links"));
        }
        if let Some(home) = home {
            dirs.push(home.join("scoop").join("shims"));
        }
        dirs.push(PathBuf::from(r"C:\ffmpeg\bin"));
    } else {
        for d in [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/opt/local/bin",
            "/usr/bin",
        ] {
            dirs.push(PathBuf::from(d));
        }
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for d in dirs {
        let p = d.join(exe);
        if !d.as_os_str().is_empty() && !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// The version from `ffmpeg -version` output: the word after "ffmpeg version".
pub fn parse_version(stdout: &str) -> Option<String> {
    let rest = stdout
        .lines()
        .next()?
        .trim()
        .strip_prefix("ffmpeg version ")?;
    rest.split_whitespace().next().map(str::to_owned)
}

/// Runs `path -version`.
pub fn probe(path: &Path) -> Result<Ffmpeg, String> {
    let output = command(path)
        .arg("-version")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("can't run {}: {e}", path.display()))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    match parse_version(&stdout) {
        Some(version) if output.status.success() => Ok(Ffmpeg {
            path: path.to_path_buf(),
            version,
        }),
        _ => Err(format!("{} isn't ffmpeg", path.display())),
    }
}

/// The chosen executable, or the first working one among [`candidates`].
pub fn find(chosen: Option<&Path>) -> Result<Ffmpeg, String> {
    if let Some(path) = chosen {
        return probe(path);
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let local = std::env::var_os("LOCALAPPDATA");
    let path_env = std::env::var_os("PATH");
    candidates(
        path_env.as_ref(),
        cfg!(windows),
        home.as_deref().map(Path::new),
        local.as_deref().map(Path::new),
    )
    .into_iter()
    .filter(|p| p.is_file())
    .find_map(|p| probe(&p).ok())
    .ok_or_else(|| "ffmpeg not found".to_owned())
}

/// How to install ffmpeg, for the Output section.
pub fn install_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        "Install it with Homebrew (brew install ffmpeg) or choose the executable."
    } else if cfg!(windows) {
        "Install it with winget (winget install ffmpeg) or choose ffmpeg.exe."
    } else {
        "Install it with your package manager or choose the executable."
    }
}

/// What one encode needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodeInput {
    /// The codec preset (a video format).
    pub format: OutputFormat,
    /// CRF for H.264/H.265.
    pub quality: u32,
    /// Frames per second.
    pub fps: u32,
    /// The frames' name pattern, e.g. `/out/fly_frames/fly_%04d.png`.
    pub pattern: PathBuf,
    /// Number in the first frame's name.
    pub start_number: u64,
    /// Frames to encode.
    pub frames: u32,
    /// The video file.
    pub output: PathBuf,
}

/// BT.709 conversion and tags, so players show the PNGs' colours.
const COLOR: [&str; 8] = [
    "-vf",
    "scale=out_color_matrix=bt709:out_range=tv",
    "-colorspace",
    "bt709",
    "-color_primaries",
    "bt709",
    "-color_trc",
    "bt709",
];

/// ffmpeg's arguments for `input` (no shell involved: one argument per entry).
pub fn encode_args(input: &EncodeInput) -> Vec<OsString> {
    let mut a: Vec<OsString> = Vec::new();
    let mut push = |items: &[&str]| a.extend(items.iter().map(OsString::from));
    push(&[
        "-hide_banner",
        "-nostdin",
        "-nostats",
        "-loglevel",
        "warning",
        "-y",
    ]);
    push(&["-framerate", &input.fps.to_string()]);
    push(&["-start_number", &input.start_number.to_string()]);
    push(&["-i"]);
    a.push(input.pattern.clone().into_os_string());
    let mut push = |items: &[&str]| a.extend(items.iter().map(OsString::from));
    push(&["-frames:v", &input.frames.to_string()]);
    let crf = input.quality.min(51).to_string();
    match input.format {
        OutputFormat::Mp4H264 | OutputFormat::Png => push(&[
            "-c:v", "libx264", "-crf", &crf, "-preset", "slow", "-pix_fmt", "yuv420p",
        ]),
        OutputFormat::Mp4H265 => push(&[
            "-c:v", "libx265", "-crf", &crf, "-preset", "medium", "-pix_fmt", "yuv420p", "-tag:v",
            "hvc1",
        ]),
        OutputFormat::MovProres => push(&[
            "-c:v",
            "prores_ks",
            "-profile:v",
            "3",
            "-pix_fmt",
            "yuv422p10le",
        ]),
    }
    push(&COLOR);
    if input.format != OutputFormat::MovProres {
        push(&["-movflags", "+faststart"]);
    }
    a.push(input.output.clone().into_os_string());
    a
}

fn command(path: &Path) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console window pops up for the child.
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

/// A running encode: ffmpeg as a child process, its output read on a worker thread.
pub struct Encoder {
    child: Arc<Mutex<Child>>,
    done: Receiver<Result<(), String>>,
}

impl std::fmt::Debug for Encoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Encoder").finish_non_exhaustive()
    }
}

impl Encoder {
    /// Starts `ffmpeg` with [`encode_args`] for `input`.
    pub fn spawn(ffmpeg: &Path, input: &EncodeInput) -> Result<Self, String> {
        let args = encode_args(input);
        log::info!(
            "ffmpeg: {} {}",
            ffmpeg.display(),
            args.iter()
                .map(|a| a.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" ")
        );
        let mut child = command(ffmpeg)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("can't run {}: {e}", ffmpeg.display()))?;
        let stderr = child.stderr.take().expect("piped");
        let child = Arc::new(Mutex::new(child));
        let waiter = Arc::clone(&child);
        let (tx, done) = mpsc::channel();
        std::thread::Builder::new()
            .name("aktis ffmpeg".into())
            .spawn(move || {
                let mut last: Vec<String> = Vec::new();
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    let line = line.trim_end().to_owned();
                    if line.is_empty() {
                        continue;
                    }
                    log::warn!("ffmpeg: {line}");
                    last.push(line);
                    if last.len() > ERROR_LINES {
                        last.remove(0);
                    }
                }
                // Output closed: the process has ended (or been killed).
                let status = waiter
                    .lock()
                    .map_err(|_| ())
                    .and_then(|mut c| c.wait().map_err(|_| ()));
                let result = match status {
                    Ok(s) if s.success() => Ok(()),
                    Ok(s) => Err(format!(
                        "ffmpeg failed ({s}){}",
                        if last.is_empty() {
                            String::new()
                        } else {
                            format!(": {}", last.join("\n"))
                        }
                    )),
                    Err(()) => Err("ffmpeg stopped unexpectedly".to_owned()),
                };
                let _ = tx.send(result);
            })
            .map_err(|e| format!("can't start the ffmpeg thread: {e}"))?;
        Ok(Self { child, done })
    }

    /// The result once ffmpeg has exited (doesn't block).
    pub fn try_result(&self) -> Option<Result<(), String>> {
        self.done.try_recv().ok()
    }

    /// Waits for the result (tests).
    #[cfg(test)]
    pub fn wait(self) -> Result<(), String> {
        self.done
            .recv()
            .unwrap_or_else(|_| Err("ffmpeg thread ended".into()))
    }

    /// Stops ffmpeg (Cancel, quitting).
    pub fn kill(&self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
        }
    }
}

#[cfg(test)]
mod tests;
