//! Video encoding through ffmpeg (M7 task 10, ADR 0018, ADR 0024): finding it (the one
//! shipped next to `aktis`, else the user's own), choosing an encoder it has, the argument
//! list per preset, and running it as a child process on a worker thread.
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
    /// The encoders it has, from `ffmpeg -encoders` (e.g. `libx264`, `h264_videotoolbox`).
    pub encoders: Vec<String>,
}

impl Ffmpeg {
    /// The encoder this ffmpeg uses for `format`, `None` if it has none for it.
    pub fn codec(&self, format: OutputFormat) -> Option<Codec> {
        Codec::choose(format, &self.encoders)
    }
}

/// Why `format` can't be chosen with `ffmpeg` (a short hover text), `None` if it can. With a
/// `transparent` background only formats that keep the alpha can (M12).
pub fn unavailable(
    ffmpeg: &Result<Ffmpeg, String>,
    format: OutputFormat,
    transparent: bool,
) -> Option<&'static str> {
    match ffmpeg {
        _ if transparent && !format.keeps_alpha() => Some("No transparency"),
        _ if !format.is_video() => None,
        Err(_) => Some("Needs ffmpeg"),
        Ok(f) if f.codec(format).is_none() => Some("Not in this ffmpeg"),
        Ok(_) => None,
    }
}

/// A video encoder Aktis knows how to drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    /// H.264 with x264 (GPL builds of ffmpeg, e.g. Homebrew's): CRF.
    X264,
    /// H.265 with x265 (GPL builds): CRF.
    X265,
    /// H.264 with Apple's VideoToolbox (the ffmpeg shipped on macOS): a bitrate.
    H264VideoToolbox,
    /// H.265 with Apple's VideoToolbox: a bitrate.
    HevcVideoToolbox,
    /// H.264 with Windows' Media Foundation (the ffmpeg shipped on Windows): a bitrate.
    H264MediaFoundation,
    /// H.265 with Windows' Media Foundation (needs a hardware HEVC encoder or Microsoft's HEVC
    /// extension): a bitrate.
    HevcMediaFoundation,
    /// ProRes 422 HQ with ffmpeg's own encoder (every build); ProRes 4444 with alpha for a
    /// transparent background ([`EncodeInput::alpha`], M12).
    ProresKs,
}

impl Codec {
    /// ffmpeg's name for the encoder.
    pub fn name(self) -> &'static str {
        match self {
            Self::X264 => "libx264",
            Self::X265 => "libx265",
            Self::H264VideoToolbox => "h264_videotoolbox",
            Self::HevcVideoToolbox => "hevc_videotoolbox",
            Self::H264MediaFoundation => "h264_mf",
            Self::HevcMediaFoundation => "hevc_mf",
            Self::ProresKs => "prores_ks",
        }
    }

    /// The encoders for `format`, best first: x264/x265 (CRF, the best quality per byte)
    /// when the ffmpeg has them, else the operating system's.
    pub fn candidates(format: OutputFormat) -> &'static [Self] {
        match format {
            OutputFormat::Png | OutputFormat::Png16 | OutputFormat::Jpeg | OutputFormat::Exr => &[],
            OutputFormat::Mp4H264 => &[
                Self::X264,
                Self::H264VideoToolbox,
                Self::H264MediaFoundation,
            ],
            OutputFormat::Mp4H265 => &[
                Self::X265,
                Self::HevcVideoToolbox,
                Self::HevcMediaFoundation,
            ],
            OutputFormat::MovProres => &[Self::ProresKs],
        }
    }

    /// The first of [`Codec::candidates`] that `encoders` has.
    pub fn choose(format: OutputFormat, encoders: &[String]) -> Option<Self> {
        Self::candidates(format)
            .iter()
            .copied()
            .find(|c| encoders.iter().any(|e| e == c.name()))
    }

    /// The container: MOV for ProRes, MP4 otherwise.
    pub fn is_prores(self) -> bool {
        self == Self::ProresKs
    }

    fn is_hevc(self) -> bool {
        matches!(
            self,
            Self::X265 | Self::HevcVideoToolbox | Self::HevcMediaFoundation
        )
    }
}

/// The bitrate (kbit/s) for an encoder without CRF, from the CRF the user set: about 0.1 bits
/// per pixel at CRF 23 for H.264, doubling every 6 CRF steps lower (as x264's quality
/// roughly does), and 60 % of that for H.265.
pub fn bitrate_kbps(crf: u32, size: [u32; 2], fps: u32, hevc: bool) -> u64 {
    let crf = f64::from(crf.min(51));
    let bits_per_pixel = 0.1 * 2f64.powf((23.0 - crf) / 6.0) * if hevc { 0.6 } else { 1.0 };
    let pixels_per_second = f64::from(size[0]) * f64::from(size[1]) * f64::from(fps.max(1));
    ((bits_per_pixel * pixels_per_second / 1000.0).round() as u64).max(100)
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

/// The ffmpeg shipped with Aktis: next to the `aktis` executable (`Aktis.app/Contents/MacOS`
/// on macOS, the install folder on Windows).
pub fn bundled() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join(exe_name(cfg!(windows))))
}

/// The encoder names in `ffmpeg -encoders` output: the second word of each line after the
/// `------` line that ends the legend.
pub fn parse_encoders(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .skip_while(|l| !l.trim_start().starts_with("------"))
        .skip(1)
        .filter_map(|l| l.split_whitespace().nth(1).map(str::to_owned))
        .collect()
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

/// Runs `path -version` and `path -encoders`.
pub fn probe(path: &Path) -> Result<Ffmpeg, String> {
    let output = command(path)
        .arg("-version")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("can't run {}: {e}", path.display()))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    match parse_version(&stdout) {
        Some(version) if output.status.success() => {
            let encoders = command(path)
                .args(["-hide_banner", "-encoders"])
                .stdin(Stdio::null())
                .output()
                .map(|o| parse_encoders(&String::from_utf8_lossy(&o.stdout)))
                .unwrap_or_default();
            Ok(Ffmpeg {
                path: path.to_path_buf(),
                version,
                encoders,
            })
        }
        _ => Err(format!("{} isn't ffmpeg", path.display())),
    }
}

/// The chosen executable, else the [`bundled`] one, else the first working one among
/// [`candidates`].
pub fn find(chosen: Option<&Path>) -> Result<Ffmpeg, String> {
    if let Some(path) = chosen {
        return probe(path);
    }
    if let Some(found) = bundled()
        .filter(|p| p.is_file())
        .and_then(|p| probe(&p).ok())
    {
        return Ok(found);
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

/// How to get an ffmpeg when none was found (a development build without the bundled one,
/// or a deleted file), for the Output section.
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
    /// The encoder ([`Ffmpeg::codec`] for the job's format).
    pub codec: Codec,
    /// CRF for H.264/H.265 (turned into a bitrate for encoders without CRF).
    pub quality: u32,
    /// Frames per second.
    pub fps: u32,
    /// The frames' size in pixels (for the bitrate).
    pub size: [u32; 2],
    /// The frames' name pattern, e.g. `/out/fly_frames/fly_%04d.png`.
    pub pattern: PathBuf,
    /// Number in the first frame's name.
    pub start_number: u64,
    /// Frames to encode.
    pub frames: u32,
    /// The video file.
    pub output: PathBuf,
    /// Keep the frames' alpha (a transparent background, M12): ProRes becomes 4444 with
    /// alpha; other codecs drop it.
    pub alpha: bool,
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
    let rate = format!(
        "{}k",
        bitrate_kbps(input.quality, input.size, input.fps, input.codec.is_hevc())
    );
    let c = input.codec.name();
    match input.codec {
        Codec::X264 => push(&[
            "-c:v", c, "-crf", &crf, "-preset", "slow", "-pix_fmt", "yuv420p",
        ]),
        Codec::X265 => push(&[
            "-c:v", c, "-crf", &crf, "-preset", "medium", "-pix_fmt", "yuv420p",
        ]),
        // allow_sw: the software encoder where the GPU has none (older Intel Macs, HEVC).
        Codec::H264VideoToolbox => push(&[
            "-c:v",
            c,
            "-b:v",
            &rate,
            "-allow_sw",
            "1",
            "-profile:v",
            "high",
            "-pix_fmt",
            "yuv420p",
        ]),
        Codec::HevcVideoToolbox => push(&[
            "-c:v",
            c,
            "-b:v",
            &rate,
            "-allow_sw",
            "1",
            "-profile:v",
            "main",
            "-pix_fmt",
            "yuv420p",
        ]),
        Codec::H264MediaFoundation | Codec::HevcMediaFoundation => {
            push(&["-c:v", c, "-b:v", &rate, "-pix_fmt", "nv12"]);
        }
        Codec::ProresKs if input.alpha => push(&[
            "-c:v",
            c,
            "-profile:v",
            "4",
            "-pix_fmt",
            "yuva444p10le",
            "-alpha_bits",
            "16",
        ]),
        Codec::ProresKs => push(&["-c:v", c, "-profile:v", "3", "-pix_fmt", "yuv422p10le"]),
    }
    if input.codec.is_hevc() {
        // QuickTime and Apple devices play H.265 in MP4 only with this tag.
        push(&["-tag:v", "hvc1"]);
    }
    push(&COLOR);
    if !input.codec.is_prores() {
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
