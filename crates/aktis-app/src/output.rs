//! Output settings for rendered frames (`[output]` in a project file). Stored and saved
//! since M7 task 3; used by the output resolution (task 8), render queue (task 9) and video
//! encoding (task 10). See `docs/subsystems/animation.md` → "Output".

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::project_file::ProjectMode;

/// Resolution presets offered in the Output section (anything else is "Custom").
pub const PRESETS: [(u32, u32); 4] = [(1280, 720), (1920, 1080), (2560, 1440), (3840, 2160)];
/// Smallest output side in pixels.
pub const MIN_SIDE: u32 = 16;
/// Largest output side accepted from a file (the GPU may allow less; see
/// [`OutputSettings::fitted`]).
pub const MAX_SIDE: u32 = 16384;

/// `side` clamped to [`MIN_SIDE`]–[`MAX_SIDE`] and rounded up to even (H.264 and H.265
/// need even sides).
pub fn even_side(side: u32) -> u32 {
    (side.clamp(MIN_SIDE, MAX_SIDE).saturating_add(1) & !1).min(MAX_SIDE)
}

/// `side` clamped to [`MIN_SIDE`]–[`MAX_SIDE`]; any parity (Image canvases).
pub fn image_side(side: u32) -> u32 {
    side.clamp(MIN_SIDE, MAX_SIDE)
}

/// What size the viewport's engines render at (saved with the app, not in projects).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RenderSize {
    /// The output resolution, shown scaled to fit the viewport (what Save PNG saves).
    #[default]
    Output,
    /// The viewport's own pixel size (no frame guide).
    Viewport,
}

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
    /// Every format, in menu order.
    pub const ALL: [Self; 4] = [Self::Png, Self::Mp4H264, Self::Mp4H265, Self::MovProres];

    /// Menu label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Png => "PNG sequence",
            Self::Mp4H264 => "MP4 H.264",
            Self::Mp4H265 => "MP4 H.265",
            Self::MovProres => "MOV ProRes 422 HQ",
        }
    }

    /// Whether ffmpeg encodes it (everything but the PNG sequence).
    pub fn is_video(self) -> bool {
        self != Self::Png
    }

    /// Whether it has a quality (CRF) setting.
    pub fn has_quality(self) -> bool {
        matches!(self, Self::Mp4H264 | Self::Mp4H265)
    }

    /// The video file's extension.
    pub fn extension(self) -> &'static str {
        match self {
            Self::MovProres => "mov",
            Self::Png => "png",
            _ => "mp4",
        }
    }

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
    /// Values clamped into range (hand-edited files): sides 16–16384 and even, CRF 0–51,
    /// an empty path read as none.
    pub fn clamped(mut self) -> Self {
        self.width = even_side(self.width);
        self.height = even_side(self.height);
        self.quality = self.quality.min(51);
        self.path = self.path.filter(|p| !p.as_os_str().is_empty());
        self
    }

    /// [`Self::clamped`] for a project of `mode`: an Image canvas keeps odd sides (no
    /// video codec needs them even), a Video canvas is rounded up to even.
    pub fn clamped_for(self, mode: ProjectMode) -> Self {
        match mode {
            ProjectMode::Video => self.clamped(),
            ProjectMode::Image => {
                let (width, height) = (image_side(self.width), image_side(self.height));
                Self {
                    width,
                    height,
                    ..self.clamped()
                }
            }
        }
    }

    /// `(width, height)`.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// The size rendered on a device whose textures are at most `max_dimension` per side:
    /// the output size, or when a side is larger, the largest even size with the same
    /// aspect that fits.
    pub fn fitted(&self, max_dimension: u32) -> (u32, u32) {
        let max = max_dimension.max(MIN_SIDE);
        let (w, h) = (self.width.max(1), self.height.max(1));
        if w <= max && h <= max {
            return (w, h);
        }
        let scale = f64::from(max) / f64::from(w.max(h));
        let side = |v: u32| {
            let scaled = (f64::from(v) * scale).floor() as u32 & !1;
            scaled.clamp(MIN_SIDE.min(max), max)
        };
        (side(w), side(h))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sides_are_even_and_in_range() {
        assert_eq!(even_side(1919), 1920);
        assert_eq!(even_side(1920), 1920);
        assert_eq!(even_side(3), MIN_SIDE);
        assert_eq!(even_side(99_999), MAX_SIDE);
        let s = OutputSettings {
            width: 1001,
            height: 17,
            ..OutputSettings::default()
        }
        .clamped();
        assert_eq!(s.size(), (1002, 18));
    }

    #[test]
    fn fitted_keeps_the_aspect_within_the_device_limit() {
        let s = OutputSettings {
            width: 16384,
            height: 9216,
            ..OutputSettings::default()
        };
        assert_eq!(s.fitted(16384), (16384, 9216));
        assert_eq!(s.fitted(8192), (8192, 4608));
        let portrait = OutputSettings {
            width: 4000,
            height: 10000,
            ..OutputSettings::default()
        };
        let (w, h) = portrait.fitted(8192);
        assert_eq!(h, 8192);
        assert_eq!(w, 3276, "4000 × 0.8192 = 3276.8 → even 3276");
        assert_eq!(OutputSettings::default().fitted(8192), (1920, 1080));
    }

    #[test]
    fn image_canvases_keep_odd_sides() {
        let s = OutputSettings {
            width: 1001,
            height: 3,
            ..OutputSettings::default()
        };
        assert_eq!(
            s.clone().clamped_for(ProjectMode::Image).size(),
            (1001, MIN_SIDE)
        );
        assert_eq!(s.clamped_for(ProjectMode::Video).size(), (1002, MIN_SIDE));
    }

    #[test]
    fn presets_are_even() {
        for (w, h) in PRESETS {
            assert_eq!((even_side(w), even_side(h)), (w, h));
        }
    }
}
