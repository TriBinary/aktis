//! Camera math shared by every engine: view and projection matrices for the rasterized
//! preview and primary rays for the path tracer, from the same [`Camera`], so both engines
//! see exactly the same image.
//!
//! Positions are relative to a world `origin` (the mesh origin) to keep `f32` precise far
//! from 0,0. Pixel coordinates have (0, 0) at the top-left corner of the image, x right,
//! y down; pixel `(i, j)` covers `[i, i + 1) × [j, j + 1)`, so its centre is `(i + 0.5, j + 0.5)`.

use aktis_scene::Camera;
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
}

impl CameraRig {
    /// Places `camera` relative to `origin` for an image of `size` pixels.
    pub fn new(camera: &Camera, origin: IVec3, size: (u32, u32)) -> Self {
        let size = (size.0.max(1), size.1.max(1));
        let forward = camera.forward();
        // Same basis as `look_to_mat4(eye, forward, Y)`; pitch is limited to ±89.5° by the
        // fly camera, so `forward` is never parallel to Y in practice. Fall back to the
        // ground-parallel right vector if it is.
        let right = forward
            .cross(Vec3::Y)
            .try_normalize()
            .unwrap_or_else(|| camera.right());
        Self {
            eye: camera.position - origin.as_vec3(),
            forward,
            right,
            up: right.cross(forward),
            tan_half_fov: (camera.fov_y.to_radians() * 0.5).tan(),
            aspect: size.0 as f32 / size.1 as f32,
            size,
        }
    }

    /// World → view matrix (right-handed, looking down −Z).
    pub fn view(&self) -> Mat4 {
        glam::camera::rh::view::look_to_mat4(self.eye, self.forward, Vec3::Y)
    }

    /// Projection with reverse-Z and an infinite far plane; wgpu clip space (depth 0..1,
    /// NDC Y up).
    pub fn proj(&self) -> Mat4 {
        glam::camera::rh::proj::directx::perspective_infinite_reverse(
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
        (self.forward
            + self.right * (ndc.x * self.tan_half_fov * self.aspect)
            + self.up * (ndc.y * self.tan_half_fov))
            .normalize()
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

#[cfg(test)]
mod tests {
    use super::*;

    fn rig(yaw: f32, pitch: f32, size: (u32, u32)) -> CameraRig {
        let camera = Camera {
            position: Vec3::new(1000.5, 70.0, -2000.25),
            yaw,
            pitch,
            fov_y: 70.0,
            ..Camera::default()
        };
        CameraRig::new(&camera, IVec3::new(992, -64, -2016), size)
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
        for &(yaw, pitch) in &[(0.0, 0.0), (135.0, 30.0), (271.0, -60.0), (45.0, 89.5)] {
            let r = rig(yaw, pitch, (1280, 720));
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
                        "yaw {yaw} pitch {pitch} pixel {px} t {t} → {back}"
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
    fn behind_the_camera_does_not_project() {
        let r = rig(0.0, 0.0, (64, 64));
        assert!(r.project(r.eye - r.forward * 5.0).is_none());
    }

    #[test]
    fn zero_size_is_clamped() {
        assert_eq!(rig(0.0, 0.0, (0, 0)).size, (1, 1));
    }
}
