//! Camera math shared by every engine: view and projection matrices for the rasterized
//! preview and primary rays for the path tracer, from the same [`Camera`], so both engines
//! see exactly the same image.
//!
//! Positions are relative to a world `origin` (the mesh origin) to keep `f32` precise far
//! from 0,0. Pixel coordinates have (0, 0) at the top-left corner of the image, x right,
//! y down; pixel `(i, j)` covers `[i, i + 1) × [j, j + 1)`, so its centre is `(i + 0.5, j + 0.5)`.

use aktis_scene::{Camera, MIN_FOCUS_DISTANCE};
use glam::{IVec3, Mat4, Vec2, Vec3, Vec4Swizzles};

/// Near plane distance in blocks (the far plane is at infinity).
pub const NEAR: f32 = 0.05;

/// A camera placed relative to a world origin, for one image size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraRig {
    /// Eye position relative to the origin.
    pub eye: Vec3,
    /// Unit view direction.
    pub forward: Vec3,
    /// Unit vector to the right of the image.
    pub right: Vec3,
    /// Unit vector to the top of the image.
    pub up: Vec3,
    /// `tan(fov_y / 2)`.
    pub tan_half_fov: f32,
    /// Width / height.
    pub aspect: f32,
    /// Image size in pixels (each side at least 1).
    pub size: (u32, u32),
    /// Lens shift in image heights (`Camera::shift_x`, `shift_y`; y up).
    pub shift: Vec2,
    /// Lens radius in blocks (thin lens, `Camera::aperture`); `0` = pinhole.
    pub aperture: f32,
    /// Distance along [`CameraRig::forward`] of the plane in focus, at least
    /// [`MIN_FOCUS_DISTANCE`].
    pub focus_distance: f32,
}

impl CameraRig {
    /// Places `camera` relative to `origin` for an image of `size` pixels.
    pub fn new(camera: &Camera, origin: IVec3, size: (u32, u32)) -> Self {
        let size = (size.0.max(1), size.1.max(1));
        // Roll is in the basis; `view()` uses the same `up`, so rays and matrices agree.
        let (forward, right, up) = camera.basis();
        Self {
            eye: camera.position - origin.as_vec3(),
            forward,
            right,
            up,
            tan_half_fov: (camera.fov_y.to_radians() * 0.5).tan(),
            aspect: size.0 as f32 / size.1 as f32,
            size,
            shift: Vec2::new(camera.shift_x, camera.shift_y),
            aperture: camera.aperture.max(0.0),
            focus_distance: camera.focus_distance.max(MIN_FOCUS_DISTANCE),
        }
    }

    /// World → view matrix (right-handed, looking down −Z, roll included).
    pub fn view(&self) -> Mat4 {
        glam::camera::rh::view::look_to_mat4(self.eye, self.forward, self.up)
    }

    /// Projection with reverse-Z and an infinite far plane; wgpu clip space (depth 0..1,
    /// NDC Y up).
    pub fn proj(&self) -> Mat4 {
        shift_matrix(self.shift, self.aspect)
            * glam::camera::rh::proj::directx::perspective_infinite_reverse(
                2.0 * self.tan_half_fov.atan(),
                self.aspect,
                NEAR,
            )
    }

    /// `proj × view`.
    pub fn view_proj(&self) -> Mat4 {
        self.proj() * self.view()
    }

    /// Unit direction of the primary ray through `pixel` (pixel coordinates, see the module
    /// docs; use `i + 0.5` for a pixel centre). The ray starts at [`CameraRig::eye`].
    pub fn ray_dir(&self, pixel: Vec2) -> Vec3 {
        let ndc = Vec2::new(
            2.0 * pixel.x / self.size.0 as f32 - 1.0,
            1.0 - 2.0 * pixel.y / self.size.1 as f32,
        );
        // A shift of one image height moves the window by 2·tan(fov/2) at unit distance.
        let x = ndc.x * self.aspect + 2.0 * self.shift.x;
        let y = ndc.y + 2.0 * self.shift.y;
        (self.forward + self.right * (x * self.tan_half_fov) + self.up * (y * self.tan_half_fov))
            .normalize()
    }

    /// Primary ray through `pixel` for a thin lens: `(origin, unit direction)`, origin
    /// relative to the world origin. `lens` is a point on the unit lens (x right, y up,
    /// within the shape's unit radius: [`concentric_disk`] for a circle, a lens mask's
    /// sample otherwise), scaled by [`CameraRig::aperture`]. Every ray through one pixel
    /// meets on the focus plane, so that plane stays sharp. With aperture 0 this is
    /// `(eye, ray_dir(pixel))`. The path tracer's `camera_ray` in `trace.wgsl` mirrors it.
    pub fn lens_ray(&self, pixel: Vec2, lens: Vec2) -> (Vec3, Vec3) {
        let dir = self.ray_dir(pixel);
        if self.aperture <= 0.0 {
            return (self.eye, dir);
        }
        let focus = self.eye + dir * (self.focus_distance / dir.dot(self.forward));
        let disk = lens * self.aperture;
        let origin = self.eye + self.right * disk.x + self.up * disk.y;
        (origin, (focus - origin).normalize())
    }

    /// Pixel coordinates where `point` (relative to the origin) appears, or `None` if it is
    /// behind the near plane.
    pub fn project(&self, point: Vec3) -> Option<Vec2> {
        let clip = self.view_proj() * point.extend(1.0);
        if clip.w <= NEAR * 0.5 {
            return None;
        }
        let ndc = clip.xy() / clip.w;
        Some(Vec2::new(
            (ndc.x + 1.0) * 0.5 * self.size.0 as f32,
            (1.0 - ndc.y) * 0.5 * self.size.1 as f32,
        ))
    }
}

/// Clip-space shear for a lens shift of `shift` image heights (y up) at `aspect`: put it
/// left of any perspective projection (wgpu or GL, both have `w = −z`) to move the image
/// window off-axis. The identity for no shift. Shared by the preview, the path tracer's
/// rays ([`CameraRig::ray_dir`]) and the shader packs' `gbufferProjection`.
pub fn shift_matrix(shift: Vec2, aspect: f32) -> Mat4 {
    let mut m = Mat4::IDENTITY;
    m.w_axis.x = -2.0 * shift.x / aspect;
    m.w_axis.y = -2.0 * shift.y;
    m
}

/// Maps a uniform sample in `[0, 1)²` onto the unit disk, keeping areas (Shirley and
/// Chiu's concentric mapping). The path tracer's WGSL mirror has the same name.
pub fn concentric_disk(u: Vec2) -> Vec2 {
    let o = u * 2.0 - Vec2::ONE;
    if o == Vec2::ZERO {
        return Vec2::ZERO;
    }
    let quarter = std::f32::consts::FRAC_PI_4;
    let (r, theta) = if o.x.abs() > o.y.abs() {
        (o.x, quarter * (o.y / o.x))
    } else {
        (o.y, 2.0 * quarter - quarter * (o.x / o.y))
    };
    Vec2::new(theta.cos(), theta.sin()) * r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rig(yaw: f32, pitch: f32, size: (u32, u32)) -> CameraRig {
        rolled(yaw, pitch, 0.0, size)
    }

    fn rolled(yaw: f32, pitch: f32, roll: f32, size: (u32, u32)) -> CameraRig {
        shifted(yaw, pitch, roll, Vec2::ZERO, size)
    }

    fn shifted(yaw: f32, pitch: f32, roll: f32, shift: Vec2, size: (u32, u32)) -> CameraRig {
        let camera = Camera {
            shift_x: shift.x,
            shift_y: shift.y,
            position: Vec3::new(1000.5, 70.0, -2000.25),
            yaw,
            pitch,
            roll,
            fov_y: 70.0,
            ..Camera::default()
        };
        CameraRig::new(&camera, IVec3::new(992, -64, -2016), size)
    }

    #[test]
    fn lens_rays_meet_on_the_focus_plane() {
        let camera = Camera {
            position: Vec3::new(10.0, 70.0, 5.0),
            yaw: 30.0,
            pitch: 15.0,
            roll: 10.0,
            aperture: 0.5,
            focus_distance: 20.0,
            ..Camera::default()
        };
        let r = CameraRig::new(&camera, IVec3::ZERO, (640, 360));
        for px in [Vec2::new(320.0, 180.0), Vec2::new(3.5, 350.25)] {
            let pinhole = r.eye + r.ray_dir(px) * (20.0 / r.ray_dir(px).dot(r.forward));
            for lens in [
                Vec2::new(0.1, 0.9),
                Vec2::new(0.99, 0.5),
                Vec2::new(0.3, 0.2),
            ] {
                let (o, d) = r.lens_ray(px, concentric_disk(lens));
                let off = o - r.eye;
                assert!(off.length() <= 0.5 + 1e-5, "inside the lens");
                assert!(off.dot(r.forward).abs() < 1e-5, "on the lens plane");
                // Where this ray crosses the focus plane.
                let t = (20.0 - off.dot(r.forward)) / d.dot(r.forward);
                assert!((o + d * t).abs_diff_eq(pinhole, 1e-3), "{px} {lens}");
            }
        }
    }

    #[test]
    fn aperture_zero_is_the_pinhole_ray() {
        let r = rig(45.0, 10.0, (100, 50));
        assert_eq!(r.aperture, 0.0);
        let px = Vec2::new(12.5, 40.5);
        assert_eq!(r.lens_ray(px, Vec2::new(0.8, 0.1)), (r.eye, r.ray_dir(px)));
    }

    #[test]
    fn concentric_disk_stays_inside_and_reaches_the_rim() {
        assert_eq!(concentric_disk(Vec2::splat(0.5)), Vec2::ZERO);
        for i in 0..=16 {
            for j in 0..=16 {
                let u = Vec2::new(i as f32, j as f32) / 16.0;
                assert!(concentric_disk(u).length() <= 1.0 + 1e-5, "{u}");
            }
        }
        assert!((concentric_disk(Vec2::new(1.0, 0.5)).length() - 1.0).abs() < 1e-6);
        assert!((concentric_disk(Vec2::new(0.0, 0.0)).length() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn shifted_rays_land_on_their_pixel_and_keep_verticals() {
        for shift in [
            Vec2::new(0.0, 0.5),
            Vec2::new(-0.3, 0.2),
            Vec2::new(1.0, -0.75),
        ] {
            let r = shifted(30.0, 0.0, 0.0, shift, (1280, 720));
            for px in [
                Vec2::new(0.5, 0.5),
                Vec2::new(1279.5, 719.5),
                Vec2::new(321.25, 500.75),
            ] {
                for t in [1.0, 37.0, 900.0] {
                    let p = r.eye + r.ray_dir(px) * t;
                    let back = r.project(p).expect("in front");
                    assert!(
                        back.abs_diff_eq(px, 5e-2),
                        "shift {shift} {px} {t} → {back}"
                    );
                }
            }
            // A level camera keeps a vertical line vertical in the image.
            let base = r.eye + r.forward * 20.0 + r.right * 3.0;
            let (a, b) = (
                r.project(base).unwrap(),
                r.project(base + Vec3::Y * 15.0).unwrap(),
            );
            assert!((a.x - b.x).abs() < 1e-2, "shift {shift}: {a} vs {b}");
        }
    }

    #[test]
    fn shift_moves_the_frame_by_image_heights() {
        let still = rig(0.0, 0.0, (1280, 720));
        let up = shifted(0.0, 0.0, 0.0, Vec2::new(0.0, 0.5), (1280, 720));
        let ahead = still.eye + still.forward * 10.0;
        // Up by half an image height: the point straight ahead drops to the bottom edge.
        assert!(
            up.project(ahead)
                .unwrap()
                .abs_diff_eq(Vec2::new(640.0, 720.0), 1e-2)
        );
        let right = shifted(0.0, 0.0, 0.0, Vec2::new(0.25, 0.0), (1280, 720));
        // Right by a quarter of the height (180 px): it moves 180 px left.
        assert!(
            right
                .project(ahead)
                .unwrap()
                .abs_diff_eq(Vec2::new(460.0, 360.0), 1e-2)
        );
        assert_eq!(shift_matrix(Vec2::ZERO, 1.7), Mat4::IDENTITY);
        assert_eq!(
            still.proj(),
            rig(0.0, 0.0, (1280, 720)).proj(),
            "shift 0 is unchanged"
        );
    }

    #[test]
    fn eye_is_relative_to_origin() {
        let r = rig(0.0, 0.0, (4, 4));
        assert_eq!(r.eye, Vec3::new(8.5, 134.0, 15.75));
    }

    #[test]
    fn centre_ray_is_forward() {
        let r = rig(30.0, 20.0, (1280, 720));
        assert!(
            r.ray_dir(Vec2::new(640.0, 360.0))
                .abs_diff_eq(r.forward, 1e-6)
        );
    }

    #[test]
    fn rays_land_on_their_pixel_when_projected() {
        // The path tracer's primary rays and the preview's matrices must agree.
        for &(yaw, pitch, roll) in &[
            (0.0, 0.0, 0.0),
            (135.0, 30.0, 0.0),
            (271.0, -60.0, 0.0),
            (45.0, 89.5, 0.0),
            (0.0, 0.0, 90.0),
            (135.0, 30.0, -25.0),
            (300.0, -10.0, 180.0),
        ] {
            let r = rolled(yaw, pitch, roll, (1280, 720));
            for &px in &[
                Vec2::new(0.5, 0.5),
                Vec2::new(1279.5, 0.5),
                Vec2::new(0.5, 719.5),
                Vec2::new(1279.5, 719.5),
                Vec2::new(321.25, 500.75),
            ] {
                for t in [1.0, 37.0, 900.0] {
                    let p = r.eye + r.ray_dir(px) * t;
                    let back = r.project(p).expect("in front of the camera");
                    assert!(
                        back.abs_diff_eq(px, 5e-2),
                        "yaw {yaw} pitch {pitch} roll {roll} pixel {px} t {t} → {back}"
                    );
                }
            }
        }
    }

    #[test]
    fn top_left_is_up_and_left() {
        let r = rig(0.0, 0.0, (100, 50));
        let d = r.ray_dir(Vec2::ZERO);
        assert!(d.dot(r.up) > 0.0 && d.dot(r.right) < 0.0);
        // Horizontal half-angle follows the aspect ratio.
        let edge = r.ray_dir(Vec2::new(100.0, 25.0));
        let tan = edge.dot(r.right) / edge.dot(r.forward);
        assert!((tan - r.tan_half_fov * 2.0).abs() < 1e-5);
    }

    #[test]
    fn roll_90_turns_the_image_counter_clockwise() {
        // Facing south: world west (−X) is on the right at roll 0. Rolled 90° clockwise, the
        // camera's top points west, so a point to the west shows above the centre and the
        // view matrix maps world up to view −X.
        let level = rig(0.0, 0.0, (64, 64));
        let r = rolled(0.0, 0.0, 90.0, (64, 64));
        let west = r.eye + Vec3::new(-1.5, 0.0, 4.0);
        let a = level.project(west).unwrap();
        let b = r.project(west).unwrap();
        assert!(a.x > 32.0 && (a.y - 32.0).abs() < 1e-3, "level {a}");
        assert!(b.y < 32.0 && (b.x - 32.0).abs() < 1e-3, "rolled {b}");
        // Pixel (x, y) at roll 0 lands on (y, 64 − x) at roll 90 (square image).
        assert!(b.abs_diff_eq(Vec2::new(a.y, 64.0 - a.x), 1e-3), "{a} → {b}");
        let up = r.view() * Vec3::Y.extend(0.0);
        assert!(up.xyz().abs_diff_eq(Vec3::NEG_X, 1e-5), "{up}");
    }

    #[test]
    fn behind_the_camera_does_not_project() {
        let r = rig(0.0, 0.0, (64, 64));
        assert!(r.project(r.eye - r.forward * 5.0).is_none());
    }

    #[test]
    fn zero_size_is_clamped() {
        assert_eq!(rig(0.0, 0.0, (0, 0)).size, (1, 1));
    }
}
