//! The viewport move gizmo (M20 task 6): three axis arrows and a yaw ring on the selected
//! prop. This module is the maths, in image pixels; the app paints it with egui over the
//! viewport in every engine and routes the dragged values as edits. Behaviour:
//! `docs/subsystems/app.md` → "Gizmo".

use aktis_render::camera::CameraRig;
use aktis_scene::Camera;
use glam::{IVec3, Vec2, Vec3};

/// Snap step for a position drag, in blocks.
pub const STEP: f32 = 1.0 / 16.0;
/// Snap step for a position drag with Shift held, in blocks.
pub const STEP_COARSE: f32 = 1.0;
/// Snap step for a yaw drag, in degrees.
pub const YAW_STEP: f32 = 1.0;
/// Snap step for a yaw drag with Shift held, in degrees.
pub const YAW_STEP_COARSE: f32 = 15.0;
/// Arrow length as a share of the image height.
const SIZE: f32 = 0.12;
/// Points on the yaw ring.
const RING_POINTS: usize = 48;

/// A part of the gizmo that can be dragged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    /// The arrow along world axis 0 (x), 1 (y) or 2 (z).
    Axis(usize),
    /// The horizontal ring that turns the prop.
    Yaw,
}

/// The gizmo as seen through the camera, in image pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    /// The prop's feet.
    pub origin: Vec2,
    /// Each arrow's tip, `None` where it is behind the camera.
    pub tips: [Option<Vec2>; 3],
    /// The ring, as a closed line (points behind the camera left out).
    pub ring: Vec<Vec2>,
}

/// A rig for `camera` at image `size`, or `None` for a projection the gizmo can't be drawn
/// in (only perspective and orthographic can).
pub fn rig(camera: &Camera, size: (u32, u32)) -> Option<CameraRig> {
    camera
        .projection
        .is_raster()
        .then(|| CameraRig::new(camera, IVec3::ZERO, size))
}

/// World length of an arrow at `pivot`, so the gizmo keeps one size on screen.
pub fn world_size(rig: &CameraRig, pivot: Vec3) -> f32 {
    let height = match rig.ortho_height {
        Some(h) => h,
        None => 2.0 * rig.tan_half_fov * (pivot - rig.eye).dot(rig.forward).max(0.1),
    };
    height * SIZE
}

/// The gizmo on a prop standing at `pivot`, or `None` when the pivot is behind the camera.
pub fn shape(rig: &CameraRig, pivot: Vec3) -> Option<Shape> {
    let origin = rig.project(pivot)?;
    let len = world_size(rig, pivot);
    let tips = [Vec3::X, Vec3::Y, Vec3::Z].map(|a| rig.project(pivot + a * len));
    let ring = (0..=RING_POINTS)
        .filter_map(|i| {
            let a = i as f32 / RING_POINTS as f32 * std::f32::consts::TAU;
            rig.project(pivot + Vec3::new(a.cos(), 0.0, a.sin()) * len)
        })
        .collect();
    Some(Shape { origin, tips, ring })
}

/// The handle under `pixel`, if any is within `reach` pixels: arrows before the ring.
pub fn hit(shape: &Shape, pixel: Vec2, reach: f32) -> Option<Handle> {
    let arrow = (0..3)
        .filter_map(|i| {
            let tip = shape.tips[i]?;
            Some((i, segment_distance(pixel, shape.origin, tip)))
        })
        .filter(|(_, d)| *d <= reach)
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((i, _)) = arrow {
        return Some(Handle::Axis(i));
    }
    let ring = shape
        .ring
        .windows(2)
        .map(|w| segment_distance(pixel, w[0], w[1]))
        .fold(f32::INFINITY, f32::min);
    (ring <= reach).then_some(Handle::Yaw)
}

/// Distance from `p` to the segment `a`–`b`.
fn segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let t = if ab.length_squared() > 0.0 {
        ((p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    p.distance(a + ab * t)
}

/// Where the ray through `pixel` passes closest to the line through `pivot` along world
/// axis `axis`, as a distance along that axis from `pivot`. `None` when the ray runs
/// (nearly) along the axis.
pub fn axis_param(rig: &CameraRig, pivot: Vec3, axis: usize, pixel: Vec2) -> Option<f32> {
    let (o, d) = rig.ray(pixel)?;
    let a = Vec3::AXES[axis];
    // Closest points of the lines pivot + a·s and o + d·u (|a| = |d| = 1).
    let b = a.dot(d);
    let denom = 1.0 - b * b;
    if denom < 1e-4 {
        return None;
    }
    let w = pivot - o;
    Some((b * w.dot(d) - w.dot(a)) / denom)
}

/// The yaw (degrees, Minecraft's: 0 faces +z, 90 faces −x) of the point where the ray
/// through `pixel` meets the horizontal plane through `pivot`, seen from `pivot`. `None`
/// when the ray misses the plane or meets it at the pivot.
pub fn ring_yaw(rig: &CameraRig, pivot: Vec3, pixel: Vec2) -> Option<f32> {
    let (o, d) = rig.ray(pixel)?;
    if d.y.abs() < 1e-4 {
        return None;
    }
    let t = (pivot.y - o.y) / d.y;
    if t <= 0.0 {
        return None;
    }
    let p = o + d * t - pivot;
    (p.x.abs() + p.z.abs() > 1e-5).then(|| (-p.x).atan2(p.z).to_degrees())
}

/// `value` rounded to a multiple of `step`.
pub fn snap(value: f32, step: f32) -> f32 {
    (value / step).round() * step
}

/// An angle difference wrapped into −180..180 degrees.
pub fn wrap_degrees(d: f32) -> f32 {
    (d + 180.0).rem_euclid(360.0) - 180.0
}

/// A drag in progress: what was grabbed and the values when it started.
#[derive(Debug, Clone, PartialEq)]
pub struct Drag {
    /// The prop dragged.
    pub prop: String,
    /// The handle grabbed.
    pub handle: Handle,
    /// The prop's position when the drag started.
    pub position: Vec3,
    /// The prop's yaw when the drag started.
    pub yaw: f32,
    /// [`axis_param`] or [`ring_yaw`] when the drag started.
    pub start: f32,
}

impl Drag {
    /// Starts dragging `handle` of a prop at `position`/`yaw` from `pixel`; `None` when the
    /// handle can't be dragged from this view.
    pub fn start(
        rig: &CameraRig,
        prop: &str,
        handle: Handle,
        position: Vec3,
        yaw: f32,
        pixel: Vec2,
    ) -> Option<Self> {
        let start = match handle {
            Handle::Axis(i) => axis_param(rig, position, i, pixel)?,
            Handle::Yaw => ring_yaw(rig, position, pixel)?,
        };
        Some(Self {
            prop: prop.to_owned(),
            handle,
            position,
            yaw,
            start,
        })
    }

    /// The prop's `(position, yaw)` with the pointer at `pixel`, snapped (`coarse`: Shift
    /// held). The moved amount is snapped, so a prop off the grid stays off it. `None`
    /// when the pointer gives no value here.
    pub fn update(&self, rig: &CameraRig, pixel: Vec2, coarse: bool) -> Option<(Vec3, f32)> {
        match self.handle {
            Handle::Axis(i) => {
                let s = axis_param(rig, self.position, i, pixel)?;
                let step = if coarse { STEP_COARSE } else { STEP };
                let mut p = self.position;
                p[i] += snap(s - self.start, step);
                Some((p, self.yaw))
            }
            Handle::Yaw => {
                let a = ring_yaw(rig, self.position, pixel)?;
                let step = if coarse { YAW_STEP_COARSE } else { YAW_STEP };
                let turn = snap(wrap_degrees(a - self.start), step);
                Some((self.position, self.yaw + turn))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE_PX: (u32, u32) = (400, 300);

    /// A camera 10 blocks up and 10 south of the origin, looking down at it.
    fn camera() -> Camera {
        Camera {
            position: Vec3::new(0.0, 10.0, 10.0),
            yaw: 180.0, // north, −z
            pitch: 45.0,
            ..Camera::default()
        }
    }

    fn the_rig() -> CameraRig {
        rig(&camera(), SIZE_PX).unwrap()
    }

    #[test]
    fn only_raster_projections_get_a_gizmo() {
        let mut c = camera();
        c.projection = aktis_scene::Projection::Fisheye;
        assert!(rig(&c, SIZE_PX).is_none());
    }

    #[test]
    fn the_shape_sits_on_the_prop_and_its_arrows_are_hit() {
        let rig = the_rig();
        let s = shape(&rig, Vec3::ZERO).unwrap();
        assert!(s.origin.distance(Vec2::new(200.0, 150.0)) < 0.5);
        // +x points right on screen, +y up.
        let x = s.tips[0].unwrap();
        let y = s.tips[1].unwrap();
        assert!(x.x > s.origin.x + 5.0);
        assert!(y.y < s.origin.y - 5.0);
        let mid = (s.origin + x) * 0.5;
        assert_eq!(hit(&s, mid, 4.0), Some(Handle::Axis(0)));
        assert_eq!(hit(&s, Vec2::new(5.0, 5.0), 4.0), None);
        assert_eq!(hit(&s, s.ring[3], 4.0), Some(Handle::Yaw));
    }

    #[test]
    fn dragging_an_arrow_moves_along_its_axis_snapped() {
        let rig = the_rig();
        let start = rig.project(Vec3::ZERO).unwrap();
        let drag = Drag::start(&rig, "Steve", Handle::Axis(0), Vec3::ZERO, 0.0, start).unwrap();
        let to = rig.project(Vec3::new(1.53, 0.0, 0.0)).unwrap();
        let (p, yaw) = drag.update(&rig, to, false).unwrap();
        assert_eq!(p, Vec3::new(1.5, 0.0, 0.0), "1.53 snaps to 24/16");
        assert_eq!(yaw, 0.0);
        let (p, _) = drag.update(&rig, to, true).unwrap();
        assert_eq!(p, Vec3::new(2.0, 0.0, 0.0), "Shift snaps to whole blocks");
    }

    #[test]
    fn an_off_grid_prop_keeps_its_offset() {
        let rig = the_rig();
        let at = Vec3::new(0.5, 0.0, 0.5);
        let drag = Drag::start(
            &rig,
            "P",
            Handle::Axis(2),
            at,
            0.0,
            rig.project(at).unwrap(),
        )
        .unwrap();
        let to = rig.project(at + Vec3::Z * 2.1).unwrap();
        let (p, _) = drag.update(&rig, to, true).unwrap();
        assert!((p - Vec3::new(0.5, 0.0, 2.5)).length() < 1e-5, "{p}");
    }

    #[test]
    fn dragging_the_ring_turns_the_prop() {
        let rig = the_rig();
        let len = world_size(&rig, Vec3::ZERO);
        // Start on the ring at +z (yaw 0), end at −x (yaw 90).
        let from = rig.project(Vec3::Z * len).unwrap();
        let to = rig.project(-Vec3::X * len).unwrap();
        let drag = Drag::start(&rig, "P", Handle::Yaw, Vec3::ZERO, 10.0, from).unwrap();
        let (_, yaw) = drag.update(&rig, to, false).unwrap();
        assert!((yaw - 100.0).abs() < 1e-3, "{yaw}");
        let near = rig.project(Vec3::new(-0.4, 0.0, 0.9) * len).unwrap();
        let (_, yaw) = drag.update(&rig, near, true).unwrap();
        assert_eq!(yaw, 10.0 + 30.0, "Shift snaps to 15°");
    }

    #[test]
    fn helpers() {
        assert_eq!(snap(0.09, STEP), 0.0625);
        assert_eq!(wrap_degrees(350.0), -10.0);
        assert_eq!(wrap_degrees(-190.0), 170.0);
    }
}
