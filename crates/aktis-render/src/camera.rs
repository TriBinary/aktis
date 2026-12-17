//! Camera math shared by every engine: view and projection matrices for the rasterized
//! preview and primary rays for the path tracer, from the same [`Camera`], so both engines
//! see exactly the same image.
//!
//! Positions are relative to a world `origin` (the mesh origin) to keep `f32` precise far
//! from 0,0. Pixel coordinates have (0, 0) at the top-left corner of the image, x right,
//! y down; pixel `(i, j)` covers `[i, i + 1) × [j, j + 1)`, so its centre is `(i + 0.5, j + 0.5)`.

use aktis_scene::{Camera, MIN_FOCUS_DISTANCE, MIN_ORTHO_HEIGHT, Projection};
use glam::{IVec3, Mat4, Vec2, Vec3, Vec4Swizzles};

/// Near plane distance in blocks (the far plane is at infinity).
pub const NEAR: f32 = 0.05;

/// Far plane of the orthographic preview, in blocks from the camera's plane (an
/// orthographic projection can't put it at infinity; its near plane is the camera's plane).
pub const ORTHO_FAR: f32 = 16384.0;

/// Widest field of view a perspective camera draws, in degrees (180 would be infinitely wide).
pub const MAX_PERSPECTIVE_FOV: f32 = 179.0;

/// Field of view, in degrees, of the perspective view that shader packs draw for a
/// projection they can't draw (fisheye, panoramas, VR): the Camera tab's widest perspective
/// setting. The preview draws those through six cube faces ([`CameraRig::cube_face`]).
pub const STAND_IN_FOV: f32 = 110.0;

/// The vertical field of view, in degrees, of the perspective projection the raster engines
/// draw for `camera`: its own, below [`MAX_PERSPECTIVE_FOV`], and at most [`STAND_IN_FOV`]
/// for a wide projection (the shader packs' stand-in).
pub fn raster_fov_y(camera: &Camera) -> f32 {
    let max = if camera.projection.is_raster() {
        MAX_PERSPECTIVE_FOV
    } else {
        STAND_IN_FOV
    };
    camera.fov_y.clamp(1.0, max)
}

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
    /// `tan(fov_y / 2)` of the perspective view ([`raster_fov_y`]).
    pub tan_half_fov: f32,
    /// How directions map to the image (`Camera::projection`).
    pub projection: Projection,
    /// `Camera::fov_y` in radians, for the wide projections: kept in `(0, 2π]` (fisheye,
    /// stereographic); the panoramic slot uses [`CameraRig::tan_half_fov`] of its own,
    /// below 180°.
    pub fov: f32,
    /// Distance between the eyes in blocks for the VR projections (`Camera::eye_separation`,
    /// at least 0).
    pub eye_separation: f32,
    /// View height in blocks when the camera is orthographic (`Camera::ortho_height`, at
    /// least [`MIN_ORTHO_HEIGHT`]); `None` for a perspective camera.
    pub ortho_height: Option<f32>,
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
            tan_half_fov: (raster_fov_y(camera).to_radians() * 0.5).tan(),
            projection: camera.projection,
            fov: camera.fov_y.clamp(1.0, 360.0).to_radians(),
            eye_separation: camera.eye_separation.max(0.0),
            ortho_height: (camera.projection == Projection::Orthographic)
                .then(|| camera.ortho_height.max(MIN_ORTHO_HEIGHT)),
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

    /// Projection with reverse-Z; wgpu clip space (depth 0..1, NDC Y up). Perspective has
    /// an infinite far plane; orthographic runs from the camera's plane (depth 1) to
    /// [`ORTHO_FAR`] (depth 0).
    pub fn proj(&self) -> Mat4 {
        let base = match self.ortho_height {
            None => glam::camera::rh::proj::directx::perspective_infinite_reverse(
                2.0 * self.tan_half_fov.atan(),
                self.aspect,
                NEAR,
            ),
            Some(h) => ortho_reverse(h, self.aspect, ORTHO_FAR),
        };
        shift_matrix(self.shift, self.aspect) * base
    }

    /// `proj × view`.
    pub fn view_proj(&self) -> Mat4 {
        self.proj() * self.view()
    }

    /// Where `pixel` lies on the image window, in half image heights from its centre
    /// (x right, y up), lens shift included: a shift of one image height moves it by 2.
    fn window(&self, pixel: Vec2) -> Vec2 {
        let ndc = Vec2::new(
            2.0 * pixel.x / self.size.0 as f32 - 1.0,
            1.0 - 2.0 * pixel.y / self.size.1 as f32,
        );
        Vec2::new(ndc.x * self.aspect, ndc.y) + 2.0 * self.shift
    }

    /// Unit direction of the raster engines' ray through `pixel` (pixel coordinates, see
    /// the module docs; use `i + 0.5` for a pixel centre): perspective from
    /// [`CameraRig::eye`], or [`CameraRig::forward`] when orthographic (see
    /// [`CameraRig::ray`] for its origin). For a wide projection this is its perspective
    /// stand-in; [`CameraRig::ray`] gives the path tracer's ray.
    pub fn ray_dir(&self, pixel: Vec2) -> Vec3 {
        if self.ortho_height.is_some() {
            return self.forward;
        }
        let w = self.window(pixel) * self.tan_half_fov;
        (self.forward + self.right * w.x + self.up * w.y).normalize()
    }

    /// The pinhole primary ray through `pixel`: `(origin, unit direction)`, origin relative
    /// to the world origin. Perspective and wide rays start at the eye, VR rays half the eye
    /// separation beside it; orthographic rays
    /// start on the camera's plane, `ortho_height / 2` blocks per half image height off the
    /// eye. `None` where the image shows nothing: a fisheye's corners beyond 360°. The path
    /// tracer's `pinhole_ray` mirrors it.
    pub fn ray(&self, pixel: Vec2) -> Option<(Vec3, Vec3)> {
        if let Some(h) = self.ortho_height {
            let w = self.window(pixel) * (h * 0.5);
            return Some((self.eye + self.right * w.x + self.up * w.y, self.forward));
        }
        if self.projection.is_raster() {
            return Some((self.eye, self.ray_dir(pixel)));
        }
        let (local, offset) = self.wide_ray(pixel)?;
        let world = |v: Vec3| self.right * v.x + self.up * v.y + self.forward * v.z;
        Some((self.eye + world(offset), world(local).normalize()))
    }

    /// Ray through `pixel` of a wide or VR projection, in camera space (x right, y up,
    /// z forward): `(direction, origin offset from the eye)`; the offset is zero except
    /// for the VR projections. Lens shift doesn't apply. See [`Projection`].
    fn wide_ray(&self, pixel: Vec2) -> Option<(Vec3, Vec3)> {
        if self.projection.is_stereo() {
            return Some(self.ods_ray(pixel));
        }
        Some((self.wide_dir(pixel)?, Vec3::ZERO))
    }

    /// Omni-directional stereo (M11 task 7): an equirectangular panorama per eye whose rays
    /// start on a circle of diameter [`CameraRig::eye_separation`] round the eye, each
    /// offset sideways from its own direction (left eye to the left). The offset shrinks
    /// with `cos(latitude)`, so the eyes meet straight up and down and the poles don't
    /// swirl. Stacked: the left eye in the top half, the right eye in the bottom half.
    fn ods_ray(&self, pixel: Vec2) -> (Vec3, Vec3) {
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let (side, y, height) = match self.projection {
            Projection::OdsLeft => (-1.0, pixel.y, h),
            Projection::OdsRight => (1.0, pixel.y, h),
            _ if pixel.y < h * 0.5 => (-1.0, pixel.y, h * 0.5),
            _ => (1.0, pixel.y - h * 0.5, h * 0.5),
        };
        let longitude = (2.0 * pixel.x / w - 1.0) * std::f32::consts::PI;
        let latitude = (1.0 - 2.0 * y / height) * std::f32::consts::FRAC_PI_2;
        let (sl, cl) = latitude.sin_cos();
        let (so, co) = longitude.sin_cos();
        let dir = Vec3::new(cl * so, sl, cl * co);
        // Horizontal, at right angles to the direction: the eye's right at that longitude.
        let offset = Vec3::new(co, 0.0, -so) * (side * 0.5 * self.eye_separation * cl);
        (dir, offset)
    }

    /// Direction through `pixel` of a wide (non-VR) projection, in camera space.
    fn wide_dir(&self, pixel: Vec2) -> Option<Vec3> {
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let ndc = Vec2::new(2.0 * pixel.x / w - 1.0, 1.0 - 2.0 * pixel.y / h);
        // Longitude across the whole width (0 straight ahead, +π/2 to the right).
        let longitude = ndc.x * std::f32::consts::PI;
        match self.projection {
            Projection::Fisheye | Projection::Stereographic => {
                let p = Vec2::new(ndc.x * self.aspect, ndc.y);
                let r = p.length();
                // Angle from the view direction; the image's top edge (r = 1) is fov / 2.
                let theta = if self.projection == Projection::Fisheye {
                    r * self.fov * 0.5
                } else {
                    2.0 * (r * (self.fov * 0.25).tan()).atan()
                };
                if theta > std::f32::consts::PI {
                    return None;
                }
                let side = if r > 0.0 { p / r } else { Vec2::ZERO };
                let (sin, cos) = theta.sin_cos();
                Some(Vec3::new(side.x * sin, side.y * sin, cos))
            }
            Projection::Equirectangular => {
                let latitude = ndc.y * std::f32::consts::FRAC_PI_2;
                let (sl, cl) = latitude.sin_cos();
                let (so, co) = longitude.sin_cos();
                Some(Vec3::new(cl * so, sl, cl * co))
            }
            Projection::PanoramicSlot => {
                let (so, co) = longitude.sin_cos();
                Some(Vec3::new(so, ndc.y * self.slot_tan_half(), co))
            }
            _ => unreachable!("raster or VR"),
        }
    }

    /// Angle in radians one pixel spans near the image centre, for texture detail: the
    /// path tracer's mip level grows with `distance × this` (0 for orthographic, whose
    /// pixels are `ortho_height / image height` blocks at every distance).
    pub fn pixel_angle(&self) -> f32 {
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        match self.projection {
            Projection::Perspective => 2.0 * self.tan_half_fov / h,
            Projection::Orthographic => 0.0,
            Projection::Fisheye => self.fov / h,
            Projection::Stereographic => 4.0 * (self.fov * 0.25).tan() / h,
            Projection::Equirectangular => std::f32::consts::PI / h,
            Projection::PanoramicSlot => std::f32::consts::TAU / w,
            Projection::OdsLeft | Projection::OdsRight => std::f32::consts::PI / h,
            Projection::OdsStacked => std::f32::consts::TAU / h,
        }
    }

    /// Primary ray through `pixel` for a thin lens: `(origin, unit direction)`, origin
    /// relative to the world origin. `lens` is a point on the unit lens (x right, y up,
    /// within the shape's unit radius: [`concentric_disk`] for a circle, a lens mask's
    /// sample otherwise), scaled by [`CameraRig::aperture`]. Every ray through one pixel
    /// meets on the focus plane, so that plane stays sharp. With aperture 0, and for the
    /// wide projections (which have no lens), this is [`CameraRig::ray`]. The path tracer's
    /// `camera_ray` in `trace.wgsl` mirrors it.
    pub fn lens_ray(&self, pixel: Vec2, lens: Vec2) -> Option<(Vec3, Vec3)> {
        let (start, dir) = self.ray(pixel)?;
        if self.aperture <= 0.0 || !self.projection.is_raster() {
            return Some((start, dir));
        }
        let focus = start + dir * (self.focus_distance / dir.dot(self.forward));
        let disk = lens * self.aperture;
        let origin = start + self.right * disk.x + self.up * disk.y;
        Some((origin, (focus - origin).normalize()))
    }

    /// Pixel coordinates where `point` (relative to the origin) appears in the raster view,
    /// or `None` if it is behind the near plane (orthographic: behind the camera's plane).
    pub fn project(&self, point: Vec3) -> Option<Vec2> {
        let clip = self.view_proj() * point.extend(1.0);
        let behind = match self.ortho_height {
            None => clip.w <= NEAR * 0.5,
            Some(_) => (point - self.eye).dot(self.forward) < 0.0,
        };
        if behind {
            return None;
        }
        let ndc = clip.xy() / clip.w;
        Some(Vec2::new(
            (ndc.x + 1.0) * 0.5 * self.size.0 as f32,
            (1.0 - ndc.y) * 0.5 * self.size.1 as f32,
        ))
    }
}

/// The six faces of the cube the preview draws a wide projection from (fisheye, panoramas,
/// VR): each face's `(forward, up)` in camera space (x right, y up, z forward), in the
/// order `cube_remap.wgsl` mirrors: ahead, behind, right, left, above, below. Camera space
/// is left-handed, so a face's right there is `up × forward`.
pub const CUBE_FACES: [(Vec3, Vec3); 6] = [
    (Vec3::Z, Vec3::Y),
    (Vec3::NEG_Z, Vec3::Y),
    (Vec3::X, Vec3::Y),
    (Vec3::NEG_X, Vec3::Y),
    (Vec3::Y, Vec3::NEG_Z),
    (Vec3::NEG_Y, Vec3::Z),
];

/// `tan` of half the field of view of a cube face `side` pixels wide: a little over 90°, so
/// neighbouring faces overlap by a pixel and the lookup never filters across an edge.
pub fn cube_tan_half(side: u32) -> f32 {
    let side = side.max(4) as f32;
    side / (side - 2.0)
}

/// The cube face that camera-space `dir` looks through ([`CUBE_FACES`]) and where on it:
/// `(face, uv)` with uv from the face's top-left corner (0..1), for faces `side` pixels
/// wide ([`cube_tan_half`]). `cube_remap.wgsl` mirrors it.
pub fn cube_lookup(dir: Vec3, side: u32) -> (usize, Vec2) {
    let a = dir.abs();
    let face = if a.z >= a.x && a.z >= a.y {
        if dir.z > 0.0 { 0 } else { 1 }
    } else if a.x >= a.y {
        if dir.x > 0.0 { 2 } else { 3 }
    } else if dir.y > 0.0 {
        4
    } else {
        5
    };
    let (f, u) = CUBE_FACES[face];
    let r = u.cross(f);
    let depth = dir.dot(f) * cube_tan_half(side);
    let st = Vec2::new(dir.dot(r), dir.dot(u)) / depth;
    (face, Vec2::new(0.5 + 0.5 * st.x, 0.5 - 0.5 * st.y))
}

impl CameraRig {
    /// The square perspective rig of cube face `face` ([`CUBE_FACES`]), `side` pixels
    /// wide, round this rig's eye and turned with it: what the preview draws for a wide
    /// projection before [`cube_lookup`] maps it onto the image.
    pub fn cube_face(&self, face: usize, side: u32) -> CameraRig {
        let world = |v: Vec3| self.right * v.x + self.up * v.y + self.forward * v.z;
        let (f, u) = CUBE_FACES[face];
        let (forward, up) = (world(f), world(u));
        CameraRig {
            eye: self.eye,
            forward,
            right: forward.cross(up),
            up,
            tan_half_fov: cube_tan_half(side),
            projection: Projection::Perspective,
            fov: std::f32::consts::FRAC_PI_2,
            eye_separation: 0.0,
            ortho_height: None,
            aspect: 1.0,
            size: (side.max(1), side.max(1)),
            shift: Vec2::ZERO,
            aperture: 0.0,
            focus_distance: self.focus_distance,
        }
    }

    /// Camera-space direction (x right, y up, z forward) of a wide or VR projection's ray
    /// through `pixel`, without the VR eye offset; `None` where the image shows nothing
    /// (a fisheye's corners beyond 360°) and for perspective and orthographic.
    pub fn wide_local_dir(&self, pixel: Vec2) -> Option<Vec3> {
        if self.projection.is_raster() {
            return None;
        }
        self.wide_ray(pixel).map(|(dir, _)| dir)
    }

    /// `tan` of half the vertical field of view of the panoramic slot projection.
    pub fn slot_tan_half(&self) -> f32 {
        (self.fov.min(MAX_PERSPECTIVE_FOV.to_radians()) * 0.5).tan()
    }
}

/// Clip-space shear for a lens shift of `shift` image heights (y up) at `aspect`: put it
/// left of any perspective projection (wgpu or GL, both have `w = −z`) or orthographic one
/// (`w = 1`) to move the image window off-axis. The identity for no shift. Shared by the
/// preview, the path tracer's rays ([`CameraRig::ray_dir`]) and the shader packs'
/// `gbufferProjection`.
pub fn shift_matrix(shift: Vec2, aspect: f32) -> Mat4 {
    let mut m = Mat4::IDENTITY;
    m.w_axis.x = -2.0 * shift.x / aspect;
    m.w_axis.y = -2.0 * shift.y;
    m
}

/// Reverse-Z orthographic projection `height` blocks tall at `aspect` (wgpu clip space):
/// depth 1 on the camera's plane, 0 at `far` blocks in front, `w = 1`. [`shift_matrix`]
/// works on it as on a perspective projection.
pub fn ortho_reverse(height: f32, aspect: f32, far: f32) -> Mat4 {
    let half = height * 0.5;
    Mat4::from_cols(
        glam::Vec4::new(1.0 / (half * aspect), 0.0, 0.0, 0.0),
        glam::Vec4::new(0.0, 1.0 / half, 0.0, 0.0),
        glam::Vec4::new(0.0, 0.0, 1.0 / far, 0.0),
        glam::Vec4::new(0.0, 0.0, 1.0, 1.0),
    )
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
                let (o, d) = r.lens_ray(px, concentric_disk(lens)).unwrap();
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
        assert_eq!(
            r.lens_ray(px, Vec2::new(0.8, 0.1)),
            Some((r.eye, r.ray_dir(px)))
        );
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

    fn ortho(yaw: f32, pitch: f32, roll: f32, shift: Vec2, height: f32) -> CameraRig {
        let camera = Camera {
            projection: Projection::Orthographic,
            ortho_height: height,
            shift_x: shift.x,
            shift_y: shift.y,
            position: Vec3::new(1000.5, 70.0, -2000.25),
            yaw,
            pitch,
            roll,
            ..Camera::default()
        };
        CameraRig::new(&camera, IVec3::new(992, -64, -2016), (1280, 720))
    }

    #[test]
    fn orthographic_rays_are_parallel_and_land_on_their_pixel() {
        for (yaw, pitch, roll, shift) in [
            (0.0, 0.0, 0.0, Vec2::ZERO),
            (45.0, 35.26, 0.0, Vec2::ZERO),
            (225.0, 35.26, 15.0, Vec2::new(0.3, -0.2)),
        ] {
            let r = ortho(yaw, pitch, roll, shift, 40.0);
            for px in [
                Vec2::new(0.5, 0.5),
                Vec2::new(1279.5, 719.5),
                Vec2::new(321.25, 500.75),
            ] {
                let (o, d) = r.ray(px).unwrap();
                assert_eq!(d, r.forward, "parallel");
                assert!(
                    (o - r.eye).dot(r.forward).abs() < 1e-4,
                    "on the camera plane"
                );
                for t in [0.5, 37.0, 900.0] {
                    let back = r.project(o + d * t).expect("in front");
                    assert!(back.abs_diff_eq(px, 2e-2), "{yaw} {px} {t} → {back}");
                }
            }
            // Behind the camera's plane is cut away.
            assert!(r.project(r.eye - r.forward * 0.5).is_none());
        }
    }

    #[test]
    fn orthographic_size_is_the_view_height() {
        let r = ortho(0.0, 0.0, 0.0, Vec2::ZERO, 40.0);
        // Top edge to bottom edge: 40 blocks; the width follows the 16:9 canvas.
        let (top, _) = r.ray(Vec2::new(640.0, 0.0)).unwrap();
        let (bottom, _) = r.ray(Vec2::new(640.0, 720.0)).unwrap();
        assert!(((top - bottom).dot(r.up) - 40.0).abs() < 1e-3);
        let (left, _) = r.ray(Vec2::new(0.0, 360.0)).unwrap();
        let (right, _) = r.ray(Vec2::new(1280.0, 360.0)).unwrap();
        assert!(((right - left).dot(r.right) - 40.0 * 16.0 / 9.0).abs() < 1e-3);
        // Distance doesn't change the size: a block one or a hundred blocks away covers
        // the same 18 pixels.
        for d in [1.0, 100.0] {
            let p = r.eye + r.forward * d;
            let a = r.project(p).unwrap();
            let b = r.project(p + r.up).unwrap();
            assert!(((a.y - b.y) - 18.0).abs() < 1e-2, "{d}: {a} {b}");
        }
        // Depth: 1 on the camera's plane, 0 at the far plane (reverse-Z).
        let depth = |t: f32| {
            let c = r.view_proj() * (r.eye + r.forward * t).extend(1.0);
            c.z / c.w
        };
        assert!((depth(0.0) - 1.0).abs() < 1e-5 && depth(ORTHO_FAR).abs() < 1e-3);
        // Shift moves the window by image heights, as in perspective.
        let up = ortho(0.0, 0.0, 0.0, Vec2::new(0.0, 0.5), 40.0);
        let ahead = up.eye + up.forward * 10.0;
        assert!(
            up.project(ahead)
                .unwrap()
                .abs_diff_eq(Vec2::new(640.0, 720.0), 1e-2)
        );
    }

    #[test]
    fn orthographic_lens_rays_meet_on_the_focus_plane() {
        let mut r = ortho(30.0, 20.0, 0.0, Vec2::ZERO, 20.0);
        r.aperture = 0.5;
        r.focus_distance = 25.0;
        let px = Vec2::new(100.5, 600.5);
        let (o, d) = r.ray(px).unwrap();
        let sharp = o + d * 25.0;
        for lens in [Vec2::new(0.1, 0.9), Vec2::new(0.6, 0.3)] {
            let (lo, ld) = r.lens_ray(px, concentric_disk(lens)).unwrap();
            let t = (25.0 - (lo - r.eye).dot(r.forward)) / ld.dot(r.forward);
            assert!((lo + ld * t).abs_diff_eq(sharp, 1e-3));
        }
    }

    fn wide(projection: Projection, fov_y: f32, size: (u32, u32)) -> CameraRig {
        let camera = Camera {
            projection,
            fov_y,
            position: Vec3::new(5.0, 70.0, 5.0),
            yaw: 30.0,
            pitch: 20.0,
            roll: 10.0,
            ..Camera::default()
        };
        CameraRig::new(&camera, IVec3::ZERO, size)
    }

    #[test]
    fn cube_faces_cover_every_direction_where_the_lookup_says() {
        let r = wide(Projection::Fisheye, 200.0, (320, 180));
        let side = 64;
        let world = |v: Vec3| r.right * v.x + r.up * v.y + r.forward * v.z;
        // A spread of directions, every face included.
        for i in 0..400 {
            let t = i as f32 * 0.618_034;
            let z = 1.0 - 2.0 * (i as f32 + 0.5) / 400.0;
            let ring = (1.0 - z * z).sqrt();
            let dir = Vec3::new(
                ring * (t * std::f32::consts::TAU).cos(),
                z,
                ring * (t * std::f32::consts::TAU).sin(),
            );
            let (face, uv) = cube_lookup(dir, side);
            assert!(
                uv.cmpge(Vec2::ZERO).all() && uv.cmple(Vec2::ONE).all(),
                "{dir} {uv}"
            );
            let f = r.cube_face(face, side);
            assert!(f.right.dot(f.up).abs() < 1e-5 && f.right.cross(f.up).dot(f.forward) < 0.0);
            let pixel = f
                .project(r.eye + world(dir) * 10.0)
                .expect("in front of its face");
            let want = uv * side as f32;
            assert!(
                pixel.distance(want) < 0.01,
                "face {face}: {pixel} vs {want}"
            );
        }
    }

    /// Direction through `pixel`, in the rig's camera space (x right, y up, z forward).
    fn local(r: &CameraRig, pixel: Vec2) -> Option<Vec3> {
        let (o, d) = r.ray(pixel)?;
        assert_eq!(o, r.eye, "wide rays start at the eye");
        assert!((d.length() - 1.0).abs() < 1e-5);
        Some(Vec3::new(d.dot(r.right), d.dot(r.up), d.dot(r.forward)))
    }

    fn deg(a: Vec3, b: Vec3) -> f32 {
        a.angle_between(b).to_degrees()
    }

    #[test]
    fn fisheye_angle_grows_evenly_from_the_centre() {
        let r = wide(Projection::Fisheye, 180.0, (1600, 900));
        let at = |x: f32, y: f32| local(&r, Vec2::new(x, y)).unwrap();
        assert!(at(800.0, 450.0).abs_diff_eq(Vec3::Z, 1e-5), "centre");
        // Top edge: 90° up; halfway up: 45°; the same distance to the right: 45°.
        assert!(at(800.0, 0.0).abs_diff_eq(Vec3::Y, 1e-5));
        assert!((deg(at(800.0, 225.0), Vec3::Z) - 45.0).abs() < 1e-2);
        let right = at(800.0 + 225.0, 450.0);
        assert!((deg(right, Vec3::Z) - 45.0).abs() < 1e-2 && right.x > 0.0);
        // The side edge is 16/9 × 90° = 160° off: behind the camera.
        assert!((deg(at(1600.0, 450.0), Vec3::Z) - 160.0).abs() < 1e-2);
        // At 360° the top edge looks straight back, and the corners show nothing.
        let full = wide(Projection::Fisheye, 360.0, (1600, 900));
        assert!(
            local(&full, Vec2::new(800.0, 0.0))
                .unwrap()
                .abs_diff_eq(-Vec3::Z, 1e-3)
        );
        assert!(local(&full, Vec2::ZERO).is_none());
        assert!(full.lens_ray(Vec2::ZERO, Vec2::ZERO).is_none());
    }

    #[test]
    fn stereographic_follows_its_tangent_law() {
        let r = wide(Projection::Stereographic, 180.0, (900, 900));
        let at = |x: f32, y: f32| local(&r, Vec2::new(x, y)).unwrap();
        assert!(at(450.0, 450.0).abs_diff_eq(Vec3::Z, 1e-5), "centre");
        assert!(
            at(450.0, 0.0).abs_diff_eq(Vec3::Y, 1e-5),
            "top edge at fov / 2"
        );
        // Halfway: 2·atan(0.5 · tan 45°) = 53.13°, wider than a fisheye's 45°.
        assert!((deg(at(450.0, 225.0), Vec3::Z) - 53.130_1).abs() < 1e-2);
        // The left edge, level: straight left.
        assert!(at(0.0, 450.0).abs_diff_eq(-Vec3::X, 1e-5));
    }

    #[test]
    fn equirectangular_covers_the_sphere() {
        let r = wide(Projection::Equirectangular, 70.0, (2000, 1000));
        let at = |x: f32, y: f32| local(&r, Vec2::new(x, y)).unwrap();
        assert!(at(1000.0, 500.0).abs_diff_eq(Vec3::Z, 1e-5), "centre ahead");
        assert!(
            at(1500.0, 500.0).abs_diff_eq(Vec3::X, 1e-5),
            "¾ across: right"
        );
        assert!(
            at(500.0, 500.0).abs_diff_eq(-Vec3::X, 1e-5),
            "¼ across: left"
        );
        assert!(
            at(0.0, 500.0).abs_diff_eq(-Vec3::Z, 1e-5),
            "the edges: behind"
        );
        assert!(at(2000.0, 500.0).abs_diff_eq(-Vec3::Z, 1e-5));
        // Poles: the top and bottom rows look straight up and down wherever they are.
        for x in [0.0, 700.0, 1999.0] {
            assert!(at(x, 0.0).abs_diff_eq(Vec3::Y, 1e-5), "{x}");
            assert!(at(x, 1000.0).abs_diff_eq(-Vec3::Y, 1e-5), "{x}");
        }
        // Equal steps: a quarter of the height is 45°. The field of view is ignored.
        assert!((deg(at(1000.0, 250.0), Vec3::Z) - 45.0).abs() < 1e-2);
    }

    #[test]
    fn panoramic_slot_is_360_across_and_perspective_up() {
        let r = wide(Projection::PanoramicSlot, 90.0, (3600, 600));
        let at = |x: f32, y: f32| local(&r, Vec2::new(x, y)).unwrap();
        assert!(at(1800.0, 300.0).abs_diff_eq(Vec3::Z, 1e-5), "centre");
        assert!(
            at(2700.0, 300.0).abs_diff_eq(Vec3::X, 1e-5),
            "¾ across: right"
        );
        assert!(
            at(0.0, 300.0).abs_diff_eq(-Vec3::Z, 1e-5),
            "the edges: behind"
        );
        // The top edge is fov / 2 up, in every direction round.
        for x in [1800.0, 2700.0, 100.0] {
            let d = at(x, 0.0);
            assert!((d.y.asin().to_degrees() - 45.0).abs() < 1e-2, "{x}");
        }
        // Up and down is perspective: a quarter of the height is atan(0.5), not 22.5°.
        let q = at(1800.0, 150.0);
        assert!((q.y.atan2(q.z).to_degrees() - 0.5f32.atan().to_degrees()).abs() < 1e-2);
    }

    fn ods(projection: Projection, size: (u32, u32)) -> CameraRig {
        let camera = Camera {
            projection,
            eye_separation: 0.065,
            // Near the origin, so f32 keeps the 6.5 cm gap precise.
            position: Vec3::new(0.5, 0.25, -0.5),
            yaw: 30.0,
            pitch: 20.0,
            roll: 10.0,
            ..Camera::default()
        };
        CameraRig::new(&camera, IVec3::ZERO, size)
    }

    #[test]
    fn stereo_eyes_differ_by_the_separation_at_the_horizon() {
        let (l, r) = (
            ods(Projection::OdsLeft, (2000, 1000)),
            ods(Projection::OdsRight, (2000, 1000)),
        );
        for x in [0.5, 500.0, 1000.0, 1333.3, 1999.5] {
            let px = Vec2::new(x, 500.0);
            let ((lo, ld), (ro, rd)) = (l.ray(px).unwrap(), r.ray(px).unwrap());
            assert!(ld.abs_diff_eq(rd, 1e-6), "the eyes look the same way");
            let gap = ro - lo;
            assert!((gap.length() - 0.065).abs() < 1e-6, "{x}: {}", gap.length());
            assert!(gap.dot(ld).abs() < 1e-6, "{x}: sideways");
            assert!(
                (lo + ro).abs_diff_eq(l.eye * 2.0, 1e-5),
                "{x}: either side of the eye"
            );
            // The right eye is on the right of the direction it looks.
            assert!(gap.dot(ld.cross(l.up)) > 0.0, "{x}");
        }
        // Straight ahead, the left eye sits along −right.
        let (lo, _) = l.ray(Vec2::new(1000.0, 500.0)).unwrap();
        assert!((lo - l.eye).abs_diff_eq(-l.right * 0.0325, 1e-6));
    }

    #[test]
    fn stereo_eyes_meet_at_the_poles() {
        let (l, r) = (
            ods(Projection::OdsLeft, (2000, 1000)),
            ods(Projection::OdsRight, (2000, 1000)),
        );
        for (y, pole) in [(0.0, 1.0), (1000.0, -1.0)] {
            for x in [10.0, 900.0] {
                let px = Vec2::new(x, y);
                let ((lo, ld), (ro, _)) = (l.ray(px).unwrap(), r.ray(px).unwrap());
                assert!(lo.abs_diff_eq(ro, 1e-6) && lo.abs_diff_eq(l.eye, 1e-6));
                assert!(ld.abs_diff_eq(l.up * pole, 1e-5));
            }
        }
        // Halfway up, the gap is cos 45° of the separation.
        let px = Vec2::new(700.0, 250.0);
        let gap = r.ray(px).unwrap().0 - l.ray(px).unwrap().0;
        assert!((gap.length() - 0.065 * std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
    }

    #[test]
    fn stacked_stereo_puts_the_left_eye_on_top() {
        let both = ods(Projection::OdsStacked, (2000, 2000));
        let (l, r) = (
            ods(Projection::OdsLeft, (2000, 1000)),
            ods(Projection::OdsRight, (2000, 1000)),
        );
        for px in [Vec2::new(300.5, 400.5), Vec2::new(1700.0, 999.0)] {
            assert_eq!(both.ray(px), l.ray(px), "top: left eye");
            let below = both.ray(px + Vec2::new(0.0, 1000.0)).unwrap();
            let want = r.ray(px).unwrap();
            assert!(below.0.abs_diff_eq(want.0, 1e-5) && below.1.abs_diff_eq(want.1, 1e-5));
        }
    }

    #[test]
    fn wide_projections_have_no_lens_and_a_perspective_stand_in() {
        let mut r = wide(Projection::Equirectangular, 300.0, (200, 100));
        r.aperture = 1.0;
        let px = Vec2::new(30.5, 70.5);
        assert_eq!(r.lens_ray(px, Vec2::new(0.9, 0.9)), r.ray(px));
        // The raster engines draw them as perspective of at most STAND_IN_FOV.
        let stand_in = 2.0 * r.tan_half_fov.atan().to_degrees();
        assert!((stand_in - STAND_IN_FOV).abs() < 1e-3, "{stand_in}");
        let p = wide(Projection::Perspective, 300.0, (200, 100));
        let fov = 2.0 * p.tan_half_fov.atan().to_degrees();
        assert!((fov - MAX_PERSPECTIVE_FOV).abs() < 1e-3, "{fov}");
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
