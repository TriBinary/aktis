//! A project's canvas (`[canvas]`, M9) and a Video project's output settings (`[output]`:
//! format, quality, destination; M7), plus the viewport's Preview scale. See
//! `docs/subsystems/app.md` → "Canvas" and `docs/subsystems/animation.md` → "Output".

use crate::strings::tr;
use std::path::{Path, PathBuf};

use aktis_render::export::ImageFormat;
use serde::{Deserialize, Serialize};

use crate::project_file::ProjectMode;

/// Smallest canvas side in pixels.
pub const MIN_SIDE: u32 = 16;
/// Largest Video canvas side (the GPU may allow less; see [`Canvas::fitted`]).
pub const MAX_SIDE: u32 = 16384;
/// Largest Image canvas side (M22 task 7): the path tracer renders it in tiles and streams
/// PNG and EXR files; other engines render it fitted to the GPU.
pub const MAX_IMAGE_SIDE: u32 = 65536;
/// Largest side a JPEG is written at; larger frames are PNG (M22 task 7).
pub const MAX_JPEG_SIDE: u32 = 16384;

/// Largest canvas side for `mode`.
pub fn max_side(mode: ProjectMode) -> u32 {
    match mode {
        ProjectMode::Image => MAX_IMAGE_SIDE,
        ProjectMode::Video => MAX_SIDE,
    }
}

/// Whether a frame of `size` can be a JPEG ([`MAX_JPEG_SIDE`]).
pub fn jpeg_fits(size: (u32, u32)) -> bool {
    size.0 <= MAX_JPEG_SIDE && size.1 <= MAX_JPEG_SIDE
}

/// `side` clamped to [`MIN_SIDE`]–[`MAX_SIDE`] and rounded up to even (H.264 and H.265
/// need even sides).
pub fn even_side(side: u32) -> u32 {
    (side.clamp(MIN_SIDE, MAX_SIDE).saturating_add(1) & !1).min(MAX_SIDE)
}

/// `side` clamped to [`MIN_SIDE`]–[`MAX_IMAGE_SIDE`]; any parity (Image canvases).
pub fn image_side(side: u32) -> u32 {
    side.clamp(MIN_SIDE, MAX_IMAGE_SIDE)
}

/// A canvas side clamped for `mode`: [`image_side`] or [`even_side`] (Video).
pub fn mode_side(mode: ProjectMode, side: u32) -> u32 {
    match mode {
        ProjectMode::Image => image_side(side),
        ProjectMode::Video => even_side(side),
    }
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// The fraction of the canvas the viewport's engines render at (saved with the app, not in
/// projects). Renders and jobs always use the whole canvas.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PreviewScale {
    /// 25 %.
    Quarter,
    /// 50 %.
    Half,
    /// 100 %: the canvas size.
    #[default]
    Full,
}

impl PreviewScale {
    /// Every scale, smallest first.
    pub const ALL: [Self; 3] = [Self::Quarter, Self::Half, Self::Full];

    /// "25 %", "50 %", "100 %".
    pub fn label(self) -> &'static str {
        match self {
            Self::Quarter => "25 %",
            Self::Half => "50 %",
            Self::Full => "100 %",
        }
    }

    /// The fraction.
    pub fn factor(self) -> f64 {
        match self {
            Self::Quarter => 0.25,
            Self::Half => 0.5,
            Self::Full => 1.0,
        }
    }
}

/// A project's image size in pixels (`[canvas]`). The camera's vertical field of view
/// (`camera.fov_y`) stays put when it changes, so a wider canvas shows more at the sides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Canvas {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

impl Default for Canvas {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
        }
    }
}

impl Canvas {
    /// A canvas of `width` × `height`.
    pub fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    /// The sides clamped for `mode`: 16–65 536 for Image (odd sides kept), 16–16 384 for
    /// Video, rounded up to even (H.264 and H.265 need even sides).
    pub fn clamped_for(self, mode: ProjectMode) -> Self {
        Self::new(mode_side(mode, self.width), mode_side(mode, self.height))
    }

    /// `(width, height)`.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// A new width (clamped for `mode`); with `lock` the height follows to keep the aspect.
    pub fn with_width(self, width: u32, lock: bool, mode: ProjectMode) -> Self {
        let width = mode_side(mode, width);
        let height = if lock && self.width > 0 {
            let h = (f64::from(self.height) * f64::from(width) / f64::from(self.width)).round();
            mode_side(mode, h as u32)
        } else {
            self.height
        };
        Self::new(width, height)
    }

    /// A new height (clamped for `mode`); with `lock` the width follows to keep the aspect.
    pub fn with_height(self, height: u32, lock: bool, mode: ProjectMode) -> Self {
        let height = mode_side(mode, height);
        let width = if lock && self.height > 0 {
            let w = (f64::from(self.width) * f64::from(height) / f64::from(self.height)).round();
            mode_side(mode, w as u32)
        } else {
            self.width
        };
        Self::new(width, height)
    }

    /// Landscape ↔ portrait.
    pub fn swapped(self) -> Self {
        Self::new(self.height, self.width)
    }

    /// The `ratio`:1 canvas a 360° projection needs (M11; 2 for a panorama or one VR eye, 1
    /// for both eyes stacked; see `Projection::canvas_ratio`): the width kept (for Video a
    /// multiple of `2 × ratio`, so both sides stay even), at least `ratio × 16` so the
    /// height is in range, the height `width / ratio`.
    pub fn with_ratio(self, ratio: u32, mode: ProjectMode) -> Self {
        let ratio = ratio.max(1);
        let mut width = mode_side(mode, self.width).max(ratio * MIN_SIDE);
        if mode == ProjectMode::Video {
            let step = 2 * ratio;
            width = width.div_ceil(step) * step;
            if width > MAX_SIDE {
                width -= step;
            }
        }
        Self::new(width, width / ratio)
    }

    /// Whether the canvas is exactly `ratio`:1.
    pub fn has_ratio(&self, ratio: u32) -> bool {
        self.width == ratio * self.height
    }

    /// "16:9", "4:5", or a decimal ("2.39:1") when the reduced ratio has a term over 32.
    pub fn aspect_label(&self) -> String {
        let g = gcd(self.width, self.height).max(1);
        let (w, h) = (self.width / g, self.height / g);
        if w <= 32 && h <= 32 {
            format!("{w}:{h}")
        } else {
            format!(
                "{:.2}:1",
                f64::from(self.width) / f64::from(self.height.max(1))
            )
        }
    }

    /// The size rendered on a device whose textures are at most `max_dimension` per side:
    /// the canvas, or when a side is larger, the largest even size with the same aspect that
    /// fits.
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

    /// The viewport's render size: [`Self::fitted`] scaled by `scale`, each side at least 1.
    pub fn preview_size(&self, scale: PreviewScale, max_dimension: u32) -> (u32, u32) {
        let (w, h) = self.fitted(max_dimension);
        let f = scale.factor();
        let side = |v: u32| ((f64::from(v) * f).round() as u32).max(1);
        (side(w), side(h))
    }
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
    /// A numbered 16-bit PNG sequence (M15).
    Png16,
    /// A numbered JPEG sequence (M15).
    Jpeg,
    /// A numbered OpenEXR sequence: linear, before tonemapping (M15).
    Exr,
}

impl OutputFormat {
    /// Every format, in menu order.
    pub const ALL: [Self; 7] = [
        Self::Png,
        Self::Png16,
        Self::Jpeg,
        Self::Exr,
        Self::Mp4H264,
        Self::Mp4H265,
        Self::MovProres,
    ];

    /// Menu label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Png => tr().png_sequence,
            Self::Png16 => tr().png_16_bit_sequence,
            Self::Jpeg => tr().jpeg_sequence,
            Self::Exr => tr().exr_sequence,
            Self::Mp4H264 => tr().mp4_h_264,
            Self::Mp4H265 => tr().mp4_h_265,
            Self::MovProres => tr().mov_prores_422_hq,
        }
    }

    /// Whether ffmpeg encodes it (everything but the image sequences).
    pub fn is_video(self) -> bool {
        !matches!(self, Self::Png | Self::Png16 | Self::Jpeg | Self::Exr)
    }

    /// The format of each frame file: the sequence's, or PNG for the frames ffmpeg encodes.
    pub fn frames(self) -> ImageFormat {
        match self {
            Self::Png16 => ImageFormat::Png16,
            Self::Jpeg => ImageFormat::Jpeg,
            Self::Exr => ImageFormat::Exr,
            Self::Png | Self::Mp4H264 | Self::Mp4H265 | Self::MovProres => ImageFormat::Png,
        }
    }

    /// Whether it keeps a transparent background's alpha (M12): PNG, EXR and ProRes (as
    /// 4444).
    pub fn keeps_alpha(self) -> bool {
        matches!(self, Self::Png | Self::Png16 | Self::Exr | Self::MovProres)
    }

    /// Whether it has a quality (CRF) setting.
    pub fn has_quality(self) -> bool {
        matches!(self, Self::Mp4H264 | Self::Mp4H265)
    }

    /// The video file's extension (a sequence: its frames').
    pub fn extension(self) -> &'static str {
        match self {
            Self::MovProres => "mov",
            Self::Mp4H264 | Self::Mp4H265 => "mp4",
            _ => self.frames().extension(),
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

/// Format and destination of rendered frames (the size is the [`Canvas`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputSettings {
    /// What to write.
    pub format: OutputFormat,
    /// CRF for H.264/H.265 (0–51); ignored for PNG and ProRes.
    pub quality: u32,
    /// Output file (video) or folder (PNG sequence); `None` = not chosen yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    /// Video only: keep the PNG frames after encoding.
    pub keep_frames: bool,
    /// Motion blur (M11, Video projects, path tracer): how long the shutter stays open per
    /// frame, in degrees of a frame (360 = the whole frame); 0 = off. Not animatable.
    pub shutter_angle: u32,
    /// Render jobs centre each frame's detail area on that frame's camera chunk (M22 task
    /// 2), so a long camera path stays inside loaded terrain.
    pub follow_camera: bool,
}

/// Shutter angle of a new project: half a frame, as film cameras.
pub const DEFAULT_SHUTTER_ANGLE: u32 = 180;

impl Default for OutputSettings {
    fn default() -> Self {
        Self {
            format: OutputFormat::default(),
            quality: OutputFormat::default().default_quality(),
            path: None,
            keep_frames: false,
            shutter_angle: DEFAULT_SHUTTER_ANGLE,
            follow_camera: false,
        }
    }
}

/// A named format and quality on the Deliver page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputPreset {
    /// Shown name.
    pub label: &'static str,
    /// What it writes.
    pub format: OutputFormat,
    /// CRF (ignored by ProRes and PNG).
    pub quality: u32,
    /// What it's for.
    pub hint: &'static str,
}

/// The Deliver page's presets (anything else is Custom).
pub fn output_presets() -> [OutputPreset; 6] {
    [
        OutputPreset {
            label: tr().web,
            format: OutputFormat::Mp4H264,
            quality: 18,
            hint: tr().h_264_crf_18,
        },
        OutputPreset {
            label: tr().small,
            format: OutputFormat::Mp4H264,
            quality: 28,
            hint: tr().h_264_crf_28,
        },
        OutputPreset {
            label: tr().archive,
            format: OutputFormat::Mp4H265,
            quality: 22,
            hint: tr().h_265_crf_22,
        },
        OutputPreset {
            label: tr().edit,
            format: OutputFormat::MovProres,
            quality: 18,
            hint: tr().prores_422_hq,
        },
        OutputPreset {
            label: tr().frames,
            format: OutputFormat::Png,
            quality: 18,
            hint: tr().numbered_png_files,
        },
        OutputPreset {
            label: tr().exr,
            format: OutputFormat::Exr,
            quality: 18,
            hint: tr().linear_float_files,
        },
    ]
}

impl OutputPreset {
    /// Whether `output` uses this preset's format and (where it has one) quality.
    pub fn matches(&self, output: &OutputSettings) -> bool {
        output.format == self.format
            && (!self.format.has_quality() || output.quality == self.quality)
    }
}

/// Where an animation job writes: the chosen path adapted to `format` (a video file, or for an
/// image sequence a folder), else `<root>/exports/<name>.<ext>` (or `<root>/exports/<name>/`)
/// in the project folder `root`; `None` for an untitled project without a chosen path.
pub fn destination(
    chosen: Option<&Path>,
    root: Option<&Path>,
    name: &str,
    format: OutputFormat,
) -> Option<PathBuf> {
    let video_ext = |p: &Path| {
        p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| ["mp4", "mov"].contains(&e.to_lowercase().as_str()))
    };
    if let Some(path) = chosen {
        return Some(match (format.is_video(), video_ext(path)) {
            (true, true) => path.with_extension(format.extension()),
            (true, false) => path.join(format!("{name}.{}", format.extension())),
            (false, true) => path.with_extension(""),
            (false, false) => path.to_owned(),
        });
    }
    let exports = root?.join("exports");
    Some(if format.is_video() {
        exports.join(format!("{name}.{}", format.extension()))
    } else {
        exports.join(name)
    })
}

impl OutputSettings {
    /// Values clamped into range (hand-edited files): CRF 0–51, an empty path read as none.
    pub fn clamped(mut self) -> Self {
        self.quality = self.quality.min(51);
        self.shutter_angle = self.shutter_angle.min(360);
        self.path = self.path.filter(|p| !p.as_os_str().is_empty());
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panoramas_are_2_to_1_and_stacked_stereo_1_to_1() {
        let c = Canvas::new(1920, 1080).with_ratio(2, ProjectMode::Image);
        assert_eq!(c.size(), (1920, 960));
        assert!(c.has_ratio(2) && !Canvas::new(1920, 1080).has_ratio(2));
        let square = Canvas::new(1001, 9).with_ratio(1, ProjectMode::Video);
        assert_eq!(square.size(), (1002, 1002));
        assert!(square.has_ratio(1));
        assert_eq!(
            Canvas::new(1001, 9)
                .with_ratio(2, ProjectMode::Image)
                .size(),
            (1001, 500)
        );
        // Video: both sides even.
        assert_eq!(
            Canvas::new(1001, 9)
                .with_ratio(2, ProjectMode::Video)
                .size(),
            (1004, 502)
        );
        assert_eq!(
            Canvas::new(16, 16).with_ratio(2, ProjectMode::Video).size(),
            (32, 16)
        );
        assert_eq!(
            Canvas::new(MAX_SIDE, 9)
                .with_ratio(2, ProjectMode::Video)
                .size(),
            (16384, 8192)
        );
    }

    #[test]
    fn sides_are_even_and_in_range() {
        assert_eq!(even_side(1919), 1920);
        assert_eq!(even_side(1920), 1920);
        assert_eq!(even_side(3), MIN_SIDE);
        assert_eq!(even_side(99_999), MAX_SIDE);
        assert_eq!(image_side(99_999), MAX_IMAGE_SIDE);
        assert_eq!(
            Canvas::new(40_001, 99_999)
                .clamped_for(ProjectMode::Image)
                .size(),
            (40_001, 65536)
        );
        assert_eq!(
            Canvas::new(40_000, 30)
                .clamped_for(ProjectMode::Video)
                .size(),
            (16384, 30)
        );
        assert!(jpeg_fits((16384, 9216)) && !jpeg_fits((16385, 100)));
        let c = Canvas::new(1001, 17).clamped_for(ProjectMode::Video);
        assert_eq!(c.size(), (1002, 18));
        let s = OutputSettings {
            quality: 80,
            path: Some(PathBuf::new()),
            ..OutputSettings::default()
        }
        .clamped();
        assert_eq!((s.quality, s.path), (51, None));
    }

    #[test]
    fn presets_and_destinations() {
        let web = OutputSettings::default();
        assert!(output_presets()[0].matches(&web), "the default is Web");
        let prores = OutputSettings {
            format: OutputFormat::MovProres,
            quality: 3,
            ..OutputSettings::default()
        };
        assert!(
            output_presets()[3].matches(&prores),
            "ProRes ignores quality"
        );
        let custom = OutputSettings {
            quality: 20,
            ..OutputSettings::default()
        };
        assert!(output_presets().iter().all(|p| !p.matches(&custom)));

        let root = Path::new("/p/Castle.aktis");
        let d = |chosen: Option<&str>, root: Option<&Path>, f| {
            destination(chosen.map(Path::new), root, "Castle", f)
        };
        assert_eq!(
            d(None, Some(root), OutputFormat::Mp4H264),
            Some(PathBuf::from("/p/Castle.aktis/exports/Castle.mp4"))
        );
        assert_eq!(
            d(None, Some(root), OutputFormat::Png),
            Some(PathBuf::from("/p/Castle.aktis/exports/Castle"))
        );
        assert_eq!(d(None, None, OutputFormat::Mp4H264), None, "untitled");
        assert_eq!(
            d(Some("/m/fly.mp4"), None, OutputFormat::MovProres),
            Some(PathBuf::from("/m/fly.mov"))
        );
        assert_eq!(
            d(Some("/m/fly.mp4"), Some(root), OutputFormat::Png),
            Some(PathBuf::from("/m/fly"))
        );
        assert_eq!(
            d(Some("/m/frames"), None, OutputFormat::Mp4H265),
            Some(PathBuf::from("/m/frames/Castle.mp4"))
        );
        assert_eq!(
            d(Some("/m/frames"), None, OutputFormat::Png),
            Some(PathBuf::from("/m/frames"))
        );
    }

    #[test]
    fn image_canvases_keep_odd_sides() {
        let c = Canvas::new(1001, 3);
        assert_eq!(c.clamped_for(ProjectMode::Image).size(), (1001, MIN_SIDE));
        assert_eq!(c.clamped_for(ProjectMode::Video).size(), (1002, MIN_SIDE));
    }

    #[test]
    fn fitted_keeps_the_aspect_within_the_device_limit() {
        let c = Canvas::new(16384, 9216);
        assert_eq!(c.fitted(16384), (16384, 9216));
        assert_eq!(c.fitted(8192), (8192, 4608));
        let portrait = Canvas::new(4000, 10000);
        let (w, h) = portrait.fitted(8192);
        assert_eq!(h, 8192);
        assert_eq!(w, 3276, "4000 × 0.8192 = 3276.8 → even 3276");
        assert_eq!(Canvas::default().fitted(8192), (1920, 1080));
    }

    #[test]
    fn preview_scale_shrinks_the_fitted_size() {
        let c = Canvas::new(3840, 2160);
        assert_eq!(c.preview_size(PreviewScale::Full, 8192), (3840, 2160));
        assert_eq!(c.preview_size(PreviewScale::Half, 8192), (1920, 1080));
        assert_eq!(c.preview_size(PreviewScale::Quarter, 8192), (960, 540));
        assert_eq!(
            c.preview_size(PreviewScale::Half, 1920),
            (960, 540),
            "after fitting"
        );
        assert_eq!(
            Canvas::new(17, 17).preview_size(PreviewScale::Quarter, 8192),
            (4, 4)
        );
    }
}
