//! The Orbit helper (M7 task 7): camera position keys around a circle plus a Look at key on
//! its centre. Behaviour: `docs/subsystems/app.md` → "Orbit helper".
//!
//! Angles go the way yaw does: 0° is south of the centre (+z), and positive turns go
//! clockwise seen from above. The camera at angle θ sits at
//! `centre + radius · (−sin θ, 0, cos θ) + (0, height, 0)`.

use aktis_scene::Camera;
use aktis_scene::timeline::{Interp, Key, Property, Timeline, Value};
use glam::Vec3;

/// Position keys per full turn. The camera path is a Catmull-Rom curve through the keys;
/// with 16 keys (22.5° apart) it stays within 0.1 % of the circle, and within 1.2 % in the
/// first and last segment (the curve's ends have no neighbour to bend towards). With 8
/// keys the ends would cut 5 % inside, with 4 the whole path 12 %.
pub const KEYS_PER_TURN: f32 = 16.0;
/// Smallest default radius, in blocks.
pub const MIN_DEFAULT_RADIUS: f32 = 8.0;
/// Default duration, in seconds.
pub const DEFAULT_DURATION: f64 = 10.0;
/// Longest timeline the helper extends to (the header's duration limit).
pub const MAX_DURATION: f64 = 3600.0;

/// The dialog's values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Orbit {
    /// The point orbited and looked at.
    pub center: Vec3,
    /// Horizontal distance from the centre, in blocks.
    pub radius: f32,
    /// Camera height above the centre, in blocks.
    pub height: f32,
    /// Angle of the first key, in degrees.
    pub start_angle: f32,
    /// Turns; negative = counter-clockwise seen from above.
    pub turns: f32,
    /// Time of the first key, in seconds.
    pub start: f64,
    /// Seconds from the first key to the last.
    pub duration: f64,
}

impl Orbit {
    /// Defaults for a camera orbiting `center` (the selection's centre at the camera's
    /// height): the camera's own distance (at least [`MIN_DEFAULT_RADIUS`]), height and
    /// angle, so the orbit starts where the camera is; one turn of
    /// [`DEFAULT_DURATION`] from `start`.
    pub fn around(center: Vec3, camera: &Camera, start: f64) -> Self {
        let d = camera.position - center;
        let distance = d.x.hypot(d.z);
        let start_angle = if distance > 1e-3 {
            normalise((-d.x).atan2(d.z).to_degrees())
        } else {
            // On the centre: start behind the camera's view.
            normalise(camera.yaw + 180.0)
        };
        Self {
            center,
            radius: distance.max(MIN_DEFAULT_RADIUS),
            height: d.y,
            start_angle,
            turns: 1.0,
            start,
            duration: DEFAULT_DURATION,
        }
    }

    /// Whether Create can make keys from these values.
    pub fn is_valid(&self) -> bool {
        self.radius > 0.0
            && self.turns != 0.0
            && self.duration > 0.0
            && self.start >= 0.0
            && self.center.is_finite()
            && self.radius.is_finite()
            && self.height.is_finite()
            && self.turns.is_finite()
    }

    /// The camera position at `angle` degrees.
    pub fn position(&self, angle: f32) -> Vec3 {
        let a = angle.to_radians();
        self.center + Vec3::new(-a.sin() * self.radius, self.height, a.cos() * self.radius)
    }

    /// The position keys as (time, position): [`KEYS_PER_TURN`] per turn, evenly spread in
    /// angle and time, the last one at the exact end angle (fractional turns included).
    pub fn keys(&self) -> Vec<(f64, Vec3)> {
        let segments = (self.turns.abs() * KEYS_PER_TURN).ceil().max(1.0) as u32;
        (0..=segments)
            .map(|i| {
                let f = f64::from(i) / f64::from(segments);
                let angle = self.start_angle + 360.0 * self.turns * f as f32;
                (self.start + self.duration * f, self.position(angle))
            })
            .collect()
    }

    /// Writes the orbit into `timeline`: position and Look at keys from start to end (both
    /// included, half a frame of tolerance) are replaced by the orbit's keys (smooth, with
    /// Constant speed on) and one Look at key on the centre at the start; both stopwatches
    /// are turned on. The timeline grows to fit when the orbit runs past its end (and out
    /// with it when out was at the end). Does nothing for invalid values.
    pub fn apply(&self, timeline: &mut Timeline) {
        if !self.is_valid() {
            return;
        }
        let keys = self.keys();
        let end = self.start + self.duration;
        let half = 0.5 / f64::from(timeline.fps.max(1));
        for property in [Property::CameraPosition, Property::CameraLookAt] {
            let track = timeline.track_mut(property);
            track
                .keys
                .retain(|k| k.time < self.start - half || k.time > end + half);
            track.enabled = true;
        }
        let position = timeline.track_mut(Property::CameraPosition);
        position.constant_speed = true;
        for (time, p) in keys {
            position.set_key(Key {
                time,
                value: Value::Vec3(p),
                interp: Interp::Smooth,
                in_handle: None,
                out_handle: None,
            });
        }
        timeline.track_mut(Property::CameraLookAt).set_key(Key {
            time: self.start,
            value: Value::Vec3(self.center),
            interp: Interp::Smooth,
            in_handle: None,
            out_handle: None,
        });
        if end > timeline.duration {
            let fps = f64::from(timeline.fps.max(1));
            let grown = ((end * fps - 1e-6).ceil() / fps).min(MAX_DURATION);
            if timeline.out_point == timeline.duration {
                timeline.out_point = grown;
            }
            timeline.duration = grown;
        }
    }
}

/// `angle` in 0–360°.
fn normalise(angle: f32) -> f32 {
    angle.rem_euclid(360.0)
}

#[cfg(test)]
mod tests;
