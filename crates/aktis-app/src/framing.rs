//! Frame the loaded area (the viewport's F key and Frame button): the camera keeps its
//! direction and projection and moves so the area fills the view, which brings back a
//! view that has drifted off the map.

use aktis_scene::{Camera, Projection};
use aktis_world::BlockGrid;
use glam::Vec3;

use crate::iso;

/// A loaded area taller than this (in blocks) is framed round its surface, not whole: a
/// world's selection runs from bedrock to the build limit.
const WHOLE_HEIGHT: i32 = 64;
/// Half the height of the slab framed round a world's surface, in blocks.
const SURFACE_SLAB: f32 = 16.0;
/// Room left round the box, as a factor on the distance.
const MARGIN: f32 = 1.05;

/// The box to frame in `grid`'s loaded area, `(lo, hi)` in block corners: the whole
/// selection for a structure, or for a world its x/z extent round the surface at its
/// centre.
pub fn area(grid: &BlockGrid) -> (Vec3, Vec3) {
    let sel = grid.selection();
    let (lo, hi) = (sel.min.as_vec3(), (sel.max + 1).as_vec3());
    if sel.max.y - sel.min.y < WHOLE_HEIGHT {
        return (lo, hi);
    }
    let centre = (lo + hi) * 0.5;
    let solid = grid.states().pickable();
    let top = Vec3::new(centre.x, hi.y + 0.5, centre.z);
    let surface = grid
        .pick(top, Vec3::NEG_Y, hi.y - lo.y + 1.0, &solid)
        .map_or(centre.y, |hit| top.y - hit.t);
    (
        Vec3::new(lo.x, surface - SURFACE_SLAB, lo.z),
        Vec3::new(hi.x, surface + SURFACE_SLAB, hi.z),
    )
}

/// `camera` moved to show the box `lo..hi` on a canvas of `aspect` (width / height): the
/// same direction and projection, centred on the box; an orthographic camera stands back
/// far enough that nothing is cut away and gets a view height that fits it, the others
/// back off until the box's bounding sphere fits their field of view.
pub fn frame(camera: &Camera, lo: Vec3, hi: Vec3, aspect: f32) -> Camera {
    let mut c = camera.clone();
    let centre = (lo + hi) * 0.5;
    let radius = ((hi - lo).length() * 0.5).max(1.0);
    let forward = c.forward();
    let distance = match c.projection {
        Projection::Orthographic => {
            c.ortho_height = iso::fit_height(&c, lo, hi, aspect);
            iso::DISTANCE.max(radius + 16.0)
        }
        Projection::Perspective => {
            let half_y = (c.fov_y.clamp(10.0, 170.0) * 0.5).to_radians();
            let aspect = if aspect.is_finite() && aspect > 0.0 {
                aspect
            } else {
                1.0
            };
            let half_x = (half_y.tan() * aspect).atan();
            radius / half_y.min(half_x).sin() * MARGIN
        }
        // Wide projections see round them: half the field of view, at most a right angle.
        _ => radius / (c.fov_y * 0.5).clamp(20.0, 90.0).to_radians().sin() * MARGIN,
    };
    c.position = centre - forward * distance;
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use aktis_render::camera::CameraRig;
    use glam::{IVec3, Vec2};

    fn corners(lo: Vec3, hi: Vec3) -> impl Iterator<Item = Vec3> {
        (0..8).map(move |i| {
            Vec3::new(
                if i & 1 == 0 { lo.x } else { hi.x },
                if i & 2 == 0 { lo.y } else { hi.y },
                if i & 4 == 0 { lo.z } else { hi.z },
            )
        })
    }

    fn sees_all(camera: &Camera, lo: Vec3, hi: Vec3) {
        let size = (160, 90);
        let rig = CameraRig::new(camera, IVec3::ZERO, size);
        for p in corners(lo, hi) {
            let px = rig.project(p).expect("in front");
            assert!(
                px.cmpge(Vec2::ZERO).all() && px.cmple(Vec2::new(160.0, 90.0)).all(),
                "{:?}: {p} at {px}",
                camera.projection
            );
        }
    }

    #[test]
    fn framing_shows_the_whole_box_and_keeps_the_direction() {
        let (lo, hi) = (
            Vec3::new(-500.0, 60.0, 300.0),
            Vec3::new(-400.0, 90.0, 380.0),
        );
        let lost = Camera {
            position: Vec3::new(9000.0, 500.0, -9000.0),
            yaw: 200.0,
            pitch: 40.0,
            ..Camera::default()
        };
        for projection in [Projection::Perspective, Projection::Orthographic] {
            let cam = Camera {
                projection,
                ortho_height: 2.0,
                ..lost.clone()
            };
            let framed = frame(&cam, lo, hi, 16.0 / 9.0);
            assert_eq!((framed.yaw, framed.pitch), (cam.yaw, cam.pitch));
            sees_all(&framed, lo, hi);
        }
    }
}
