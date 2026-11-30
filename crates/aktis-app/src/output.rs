//! Output settings for rendered frames (`[output]` in a project file). Stored and saved
//! since M7 task 3; used by the output resolution (task 8), render queue (task 9) and video
//! encoding (task 10). See `docs/subsystems/animation.md` → "Output".

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// What a job writes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputFormat {
    /// A numbered PNG sequence.
    Png,
    /// MP4 with H.264 through the user's ffmpeg.
    #[default]
    Mp4H264,
    /// MP4 with H.265 through the user's ffmpeg.
    Mp4H265,
    /// MOV with ProRes 422 HQ through the user's ffmpeg.
    MovProres,
}

impl OutputFormat {
    /// Default quality (CRF) for the codec; ProRes has none.
    pub fn default_quality(self) -> u32 {
        match self {
            OutputFormat::Mp4H265 => 22,
            _ => 18,
        }
    }
}

/// Resolution, format and destination of rendered frames.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputSettings {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// What to write.
    pub format: OutputFormat,
    /// CRF for H.264/H.265 (0–51); ignored for PNG and ProRes.
    pub quality: u32,
    /// Output file (video) or folder (PNG sequence); `None` = not chosen yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    /// Video only: keep the PNG frames after encoding.
    pub keep_frames: bool,
}

impl Default for OutputSettings {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            format: OutputFormat::default(),
            quality: OutputFormat::default().default_quality(),
            path: None,
            keep_frames: false,
        }
    }
}

impl OutputSettings {
    /// Values clamped into range (hand-edited files): sides 16–16384, CRF 0–51, an empty
    /// path read as none.
    pub fn clamped(mut self) -> Self {
        self.width = self.width.clamp(16, 16384);
        self.height = self.height.clamp(16, 16384);
        self.quality = self.quality.min(51);
        self.path = self.path.filter(|p| !p.as_os_str().is_empty());
        self
    }
}
