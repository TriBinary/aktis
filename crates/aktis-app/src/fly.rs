//! Fly camera: WASD/Space/Shift movement, right-drag look, scroll to change speed.
//! An orthographic camera gets map controls instead: WASD slides across the ground,
//! scroll zooms towards the cursor, right-drag orbits round the point in the middle of the
//! view and middle-drag pans.
//!
//! The controller edits `scene.camera` directly; it only keeps the movement speed.

use aktis_scene::Camera;
use glam::{Vec2, Vec3};

/// Degrees of rotation per point of mouse movement.
const LOOK_DEGREES_PER_POINT: f32 = 0.2;
/// Pitch limit, short of straight up/down so `forward` never equals the up vector (at
/// exactly 90° rounding can flip the image's axes).
pub const MAX_PITCH: f32 = 89.5;
/// Speed range in blocks per second.
const SPEED_RANGE: (f32, f32) = (0.5, 500.0);
/// Speed factor per scroll step (one wheel notch ≈ 50 points).
const SPEED_STEP: f32 = 1.2;
/// Multiplier while Ctrl is held.
const SPRINT: f32 = 4.0;
/// Orthographic movement speed, in view heights per second.
const ORTHO_SPEED: f32 = 0.6;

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

    /// Orthographic movement speed in blocks per second (Ctrl not held): it follows the
    /// view height, so the map slides at the same pace on screen at every zoom.
    pub fn ortho_speed(camera: &Camera) -> f32 {
        camera.ortho_height.max(aktis_scene::MIN_ORTHO_HEIGHT) * ORTHO_SPEED
    }

    /// Orthographic camera: moves for `dt` seconds, W/S along the ground in the direction
    /// the camera faces (screen up when looking down), A/D sideways, Space/Shift
    /// straight up/down. The view height is untouched.
    pub fn step_ortho(camera: &mut Camera, keys: MoveKeys, dt: f32) {
        let axis = |pos: bool, neg: bool| f32::from(u8::from(pos)) - f32::from(u8::from(neg));
        let right = camera.right();
        let ahead = Vec3::Y.cross(right);
        let dir = ahead * axis(keys.forward, keys.back)
            + right * axis(keys.right, keys.left)
            + Vec3::Y * axis(keys.up, keys.down);
        let speed = Self::ortho_speed(camera) * if keys.sprint { SPRINT } else { 1.0 };
        camera.position += dir.normalize_or_zero() * speed * dt;
    }

    /// Orthographic zoom from scrolling (`points` > 0 = closer), keeping the point under the
    /// cursor still: `window` is the cursor on the image in half image heights from its
    /// centre (x right, y up, lens shift included), as `CameraRig` measures it.
    pub fn zoom_ortho(camera: &mut Camera, points: f32, window: Vec2) {
        let old = camera.ortho_height.max(aktis_scene::MIN_ORTHO_HEIGHT);
        let new = (old * SPEED_STEP.powf(-points / 50.0))
            .clamp(aktis_scene::MIN_ORTHO_HEIGHT, crate::iso::MAX_ORTHO_HEIGHT);
        let (_, right, up) = camera.basis();
        camera.position += (right * window.x + up * window.y) * ((old - new) * 0.5);
        camera.ortho_height = new;
    }

    /// Orbits the camera round `pivot` by a mouse drag (`delta` in points, as
    /// [`FlyCamera::look`]): it turns as it would in place and keeps its distance, so
    /// `pivot` stays in the same spot of the image.
    pub fn orbit(&self, camera: &mut Camera, pivot: Vec3, delta: egui::Vec2) {
        let distance = (pivot - camera.position).dot(camera.forward());
        self.look(camera, delta);
        camera.position = pivot - camera.forward() * distance;
    }

    /// Orthographic pan by a mouse drag of `delta` points over an image `height` points
    /// tall: the ground follows the mouse.
    pub fn pan_ortho(camera: &mut Camera, delta: egui::Vec2, height: f32) {
        let per_point = camera.ortho_height.max(aktis_scene::MIN_ORTHO_HEIGHT) / height.max(1.0);
        let (_, right, up) = camera.basis();
        camera.position += (up * delta.y - right * delta.x) * per_point;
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

    fn ortho() -> Camera {
        Camera {
            projection: aktis_scene::Projection::Orthographic,
            ortho_height: 40.0,
            yaw: 45.0,
            pitch: 35.0,
            ..camera()
        }
    }

    #[test]
    fn ortho_keys_slide_along_the_ground_at_view_speed() {
        let mut cam = ortho();
        let keys = MoveKeys {
            forward: true,
            ..MoveKeys::default()
        };
        FlyCamera::step_ortho(&mut cam, keys, 1.0);
        assert_eq!(cam.position.y, 0.0, "W stays level");
        let flat = Vec3::new(cam.forward().x, 0.0, cam.forward().z).normalize();
        assert!(cam.position.normalize().abs_diff_eq(flat, 1e-4));
        assert!((cam.position.length() - 40.0 * ORTHO_SPEED).abs() < 1e-3);
        // Looking down: W is screen up.
        let mut top = Camera {
            pitch: MAX_PITCH,
            ..ortho()
        };
        let up = (top.basis().2 * Vec3::new(1.0, 0.0, 1.0)).normalize();
        FlyCamera::step_ortho(&mut top, keys, 1.0);
        assert!(
            top.position.normalize().abs_diff_eq(up, 1e-4),
            "{} vs {up}",
            top.position
        );
    }

    #[test]
    fn ortho_zoom_keeps_the_point_under_the_cursor() {
        use aktis_render::camera::CameraRig;
        let mut cam = ortho();
        let size = (200, 100);
        let pixel = glam::Vec2::new(150.0, 20.0);
        let rig = CameraRig::new(&cam, glam::IVec3::ZERO, size);
        let (before, _) = rig.ray(pixel).unwrap();
        // The cursor in half image heights from the centre.
        let window = Vec2::new((pixel.x / 100.0 - 1.0) * 2.0, 1.0 - pixel.y / 50.0);
        FlyCamera::zoom_ortho(&mut cam, 100.0, window);
        assert!(cam.ortho_height < 40.0);
        let rig = CameraRig::new(&cam, glam::IVec3::ZERO, size);
        let (after, _) = rig.ray(pixel).unwrap();
        assert!(before.abs_diff_eq(after, 1e-3), "{before} vs {after}");
        FlyCamera::zoom_ortho(&mut cam, -1e6, Vec2::ZERO);
        assert_eq!(cam.ortho_height, crate::iso::MAX_ORTHO_HEIGHT);
    }

    #[test]
    fn orbit_keeps_the_pivot_ahead() {
        let mut cam = ortho();
        cam.position = Vec3::new(10.0, 80.0, -5.0);
        let pivot = cam.position + cam.forward() * 50.0;
        FlyCamera::default().orbit(&mut cam, pivot, egui::vec2(120.0, -40.0));
        assert!((cam.yaw - 69.0).abs() < 1e-3);
        assert!((cam.position + cam.forward() * 50.0).abs_diff_eq(pivot, 1e-3));
    }

    #[test]
    fn ortho_pan_follows_the_mouse() {
        let mut cam = ortho();
        // Drag right by a quarter of the image height: the camera goes left 10 blocks.
        FlyCamera::pan_ortho(&mut cam, egui::vec2(25.0, 0.0), 100.0);
        assert!(cam.position.abs_diff_eq(-cam.basis().1 * 10.0, 1e-4));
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
