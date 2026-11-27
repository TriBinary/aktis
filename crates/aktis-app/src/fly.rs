//! Fly camera: WASD/Space/Shift movement, right-drag look, scroll to change speed.
//!
//! The controller edits `scene.camera` directly; it only keeps the movement speed.

use aktis_scene::Camera;
use glam::Vec3;

/// Degrees of rotation per point of mouse movement.
const LOOK_DEGREES_PER_POINT: f32 = 0.2;
/// Pitch limit, short of straight up/down so `forward` never equals the up vector.
const MAX_PITCH: f32 = 89.5;
/// Speed range in blocks per second.
const SPEED_RANGE: (f32, f32) = (0.5, 500.0);
/// Speed factor per scroll step (one wheel notch ≈ 50 points).
const SPEED_STEP: f32 = 1.2;
/// Multiplier while Ctrl is held.
const SPRINT: f32 = 4.0;

/// Movement keys held this frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MoveKeys {
    /// W
    pub forward: bool,
    /// S
    pub back: bool,
    /// A
    pub left: bool,
    /// D
    pub right: bool,
    /// Space
    pub up: bool,
    /// Shift
    pub down: bool,
    /// Ctrl: move faster
    pub sprint: bool,
}

impl MoveKeys {
    /// Whether any movement key is held (the camera will move this frame).
    pub fn any(&self) -> bool {
        self.forward || self.back || self.left || self.right || self.up || self.down
    }

    /// Reads the keys from egui input.
    pub fn from_input(i: &egui::InputState) -> Self {
        use egui::Key;
        Self {
            forward: i.key_down(Key::W),
            back: i.key_down(Key::S),
            left: i.key_down(Key::A),
            right: i.key_down(Key::D),
            up: i.key_down(Key::Space),
            down: i.modifiers.shift,
            sprint: i.modifiers.ctrl,
        }
    }
}

/// Fly-camera state.
#[derive(Debug, Clone, PartialEq)]
pub struct FlyCamera {
    /// Movement speed in blocks per second.
    pub speed: f32,
}

impl Default for FlyCamera {
    fn default() -> Self {
        Self { speed: 10.0 }
    }
}

impl FlyCamera {
    /// Turns the camera by a mouse drag (`delta` in points; right/down positive).
    pub fn look(&self, camera: &mut Camera, delta: egui::Vec2) {
        // Minecraft convention: yaw grows when turning right, pitch grows looking down.
        camera.yaw = (camera.yaw + delta.x * LOOK_DEGREES_PER_POINT).rem_euclid(360.0);
        camera.pitch =
            (camera.pitch + delta.y * LOOK_DEGREES_PER_POINT).clamp(-MAX_PITCH, MAX_PITCH);
    }

    /// Moves the camera for `dt` seconds: W/S along the view direction, A/D sideways,
    /// Space/Shift straight up/down.
    pub fn step(&self, camera: &mut Camera, keys: MoveKeys, dt: f32) {
        let axis = |pos: bool, neg: bool| f32::from(u8::from(pos)) - f32::from(u8::from(neg));
        let dir = camera.forward() * axis(keys.forward, keys.back)
            + camera.right() * axis(keys.right, keys.left)
            + Vec3::Y * axis(keys.up, keys.down);
        let speed = self.speed * if keys.sprint { SPRINT } else { 1.0 };
        camera.position += dir.normalize_or_zero() * speed * dt;
    }

    /// Changes speed from scrolling (`points` > 0 = faster).
    pub fn scroll(&mut self, points: f32) {
        self.speed =
            (self.speed * SPEED_STEP.powf(points / 50.0)).clamp(SPEED_RANGE.0, SPEED_RANGE.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera() -> Camera {
        Camera {
            position: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            ..Camera::default()
        }
    }

    #[test]
    fn moves_along_view_and_sideways() {
        let fly = FlyCamera { speed: 10.0 };
        let mut cam = camera();
        let keys = MoveKeys {
            forward: true,
            ..MoveKeys::default()
        };
        fly.step(&mut cam, keys, 0.5);
        // Yaw 0 looks south (+Z).
        assert!(cam.position.abs_diff_eq(Vec3::new(0.0, 0.0, 5.0), 1e-4));

        let mut cam = camera();
        let keys = MoveKeys {
            right: true,
            sprint: true,
            ..MoveKeys::default()
        };
        fly.step(&mut cam, keys, 0.5);
        // Facing south, right is west (−X); sprint ×4.
        assert!(cam.position.abs_diff_eq(Vec3::new(-20.0, 0.0, 0.0), 1e-4));
    }

    #[test]
    fn diagonal_is_not_faster() {
        let fly = FlyCamera { speed: 10.0 };
        let mut cam = camera();
        let keys = MoveKeys {
            forward: true,
            left: true,
            up: true,
            ..MoveKeys::default()
        };
        fly.step(&mut cam, keys, 1.0);
        assert!((cam.position.length() - 10.0).abs() < 1e-4);
    }

    #[test]
    fn look_turns_right_and_down_and_clamps() {
        let fly = FlyCamera::default();
        let mut cam = camera();
        fly.look(&mut cam, egui::vec2(50.0, 25.0));
        assert!((cam.yaw - 10.0).abs() < 1e-4);
        assert!((cam.pitch - 5.0).abs() < 1e-4);
        fly.look(&mut cam, egui::vec2(-100.0, 10_000.0));
        assert!((cam.yaw - 350.0).abs() < 1e-4);
        assert_eq!(cam.pitch, MAX_PITCH);
    }

    #[test]
    fn scroll_changes_speed_within_range() {
        let mut fly = FlyCamera::default();
        fly.scroll(50.0);
        assert!((fly.speed - 12.0).abs() < 1e-4);
        fly.scroll(-100_000.0);
        assert_eq!(fly.speed, SPEED_RANGE.0);
    }
}
