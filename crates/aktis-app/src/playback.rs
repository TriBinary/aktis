//! Real-time playback of the timeline and what the viewport needs from the playhead: the
//! frame clock and the camera-path overlay (M7 task 6). Behaviour:
//! `docs/subsystems/app.md` → "Playback".

use aktis_render::FrameClock;
use aktis_render::path_overlay::PathOverlay;
use aktis_scene::timeline::{Property, Timeline};

use crate::animate;

/// Longest wall-clock step taken in one frame, in seconds: after a stall (a file dialog,
/// a slow frame) playback jumps at most this far instead of skipping a whole stretch.
pub const MAX_STEP: f64 = 0.25;

/// Play/pause state. While playing the exact time runs on with the wall clock and the
/// playhead is the frame it is in, so slow frames skip frames instead of slowing down.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Playback {
    playing: bool,
    /// Exact time while playing, in seconds.
    time: f64,
}

impl Playback {
    /// Whether it is playing.
    pub fn is_playing(&self) -> bool {
        self.playing
    }

    /// Starts playing from `playhead` and returns the playhead to show: the in point when
    /// `playhead` is outside the in/out range or on its last frame. Does nothing when the
    /// range is empty.
    pub fn play(&mut self, timeline: &Timeline, playhead: f64) -> f64 {
        let range = timeline.frame_range();
        if range.is_empty() {
            return playhead;
        }
        let frame = timeline.frame_at(playhead);
        let frame = if frame < range.start || frame + 1 >= range.end {
            range.start
        } else {
            frame
        };
        self.playing = true;
        self.time = timeline.frame_time(frame);
        self.time
    }

    /// Stops; the playhead stays where it is.
    pub fn pause(&mut self) {
        self.playing = false;
    }

    /// Play when paused, pause when playing; returns the playhead to show.
    pub fn toggle(&mut self, timeline: &Timeline, playhead: f64) -> f64 {
        if self.playing {
            self.pause();
            playhead
        } else {
            self.play(timeline, playhead)
        }
    }

    /// Continues from `playhead` (the user moved it while playing).
    pub fn seek(&mut self, playhead: f64) {
        self.time = playhead;
    }

    /// Advances by `dt` wall-clock seconds (capped at [`MAX_STEP`]) and returns the new
    /// playhead, or `None` when not playing. Past the last frame before out it wraps to in
    /// with `looping`, else it stops on that last frame.
    pub fn advance(&mut self, timeline: &Timeline, dt: f64, looping: bool) -> Option<f64> {
        if !self.playing {
            return None;
        }
        let range = timeline.frame_range();
        if range.is_empty() {
            self.playing = false;
            return Some(timeline.frame_time(range.start));
        }
        let fps = f64::from(timeline.fps.max(1));
        let start = timeline.frame_time(range.start);
        self.time = (self.time + dt.clamp(0.0, MAX_STEP)).max(start);
        // The frame the time is in (a hair of tolerance so exact frame times don't drop
        // to the previous frame through rounding).
        let mut frame = (self.time * fps + 1e-6).floor() as u32;
        if frame >= range.end {
            if looping {
                let span = f64::from(range.end - range.start) / fps;
                self.time = start + (self.time - start) % span;
                frame = ((self.time * fps + 1e-6).floor() as u32).clamp(range.start, range.end - 1);
            } else {
                self.playing = false;
                frame = range.end - 1;
                self.time = timeline.frame_time(frame);
            }
        }
        Some(timeline.frame_time(frame))
    }
}

/// The clock the engines get for the scene at `playhead`: that frame of the animation.
pub fn clock(timeline: &Timeline, playhead: f64) -> FrameClock {
    FrameClock::animation(timeline.frame_at(playhead), timeline.fps)
}

/// Motion blur snapshots (M11 task 8) for `frame`: the camera at
/// [`aktis_render::SHUTTER_SAMPLES`] evenly spaced times while the shutter is open,
/// `shutter_angle / 360` of a frame centred on the frame's time; empty when the angle is 0.
/// The engine ignores them when the camera doesn't move.
pub fn shutter(
    timeline: &Timeline,
    base: &aktis_scene::Scene,
    frame: u32,
    shutter_angle: u32,
) -> Vec<aktis_scene::Camera> {
    if shutter_angle == 0 {
        return Vec::new();
    }
    let open = f64::from(shutter_angle.min(360)) / 360.0 / f64::from(timeline.fps.max(1));
    let centre = timeline.frame_time(frame);
    let n = aktis_render::SHUTTER_SAMPLES;
    (0..n)
        .map(|i| {
            let t = centre + (i as f64 / (n - 1) as f64 - 0.5) * open;
            timeline.scene_at(base, t).camera
        })
        .collect()
}

/// The camera path for the preview overlay: one point per frame from the first position
/// key to the last, a dot per key, the key at the playhead highlighted. `None` when the
/// position track isn't on or has no keys.
pub fn path_overlay(timeline: &Timeline, playhead: f64) -> Option<PathOverlay> {
    let path = timeline.position_path()?;
    let track = timeline.track(Property::CameraPosition)?;
    let first = timeline.frame_at(track.keys.first()?.time);
    let last = timeline.frame_at(track.keys.last()?.time);
    let points = if last > first {
        (first..=last)
            .map(|f| path.sample(timeline.frame_time(f)))
            .collect()
    } else {
        Vec::new()
    };
    Some(PathOverlay {
        points,
        keys: path.key_points().to_vec(),
        highlight: animate::key_here(timeline, Property::CameraPosition, playhead),
    })
}

#[cfg(test)]
mod tests;
