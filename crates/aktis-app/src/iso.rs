//! Isometric presets (M11 task 5): an orthographic camera looking down at 35.26° from one
//! of the four compass corners, so the three block axes appear at 120° to each other. The
//! Diorama preset (M21 task 6) adds a clip box and a transparent background.

use crate::strings::tr;
use aktis_scene::{Camera, Clip, Projection, Scene};
use aktis_world::{BlockGrid, Selection};
use glam::Vec3;

use crate::focus::MAX_PICK_DISTANCE;

/// Pitch of a true isometric view, in degrees: `atan(1 / √2)`.
pub const PITCH: f32 = 35.264_39;

/// How far back from the point it looks at a preset puts the camera, in blocks: an
/// orthographic camera cuts away what lies behind it, so this keeps a whole build in front.
pub const DISTANCE: f32 = 256.0;

/// The corner a preset looks from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Corner {
    /// From the north-east, looking south-west.
    NorthEast,
    /// From the north-west, looking south-east.
    NorthWest,
    /// From the south-east, looking north-west.
    SouthEast,
    /// From the south-west, looking north-east.
    SouthWest,
}

impl Corner {
    /// Every corner, in UI order.
    pub const ALL: [Corner; 4] = [
        Corner::NorthEast,
        Corner::NorthWest,
        Corner::SouthEast,
        Corner::SouthWest,
    ];

    /// Short button label.
    pub fn label(self) -> &'static str {
        match self {
            Corner::NorthEast => tr().ne,
            Corner::NorthWest => tr().nw,
            Corner::SouthEast => tr().se,
            Corner::SouthWest => tr().sw,
        }
    }

    /// Camera yaw (Minecraft convention: 0 looks south, 90 west).
    pub fn yaw(self) -> f32 {
        match self {
            Corner::NorthEast => 45.0,
            Corner::SouthEast => 135.0,
            Corner::SouthWest => 225.0,
            Corner::NorthWest => 315.0,
        }
    }
}

/// `camera` turned into an isometric view from `corner` that keeps `target` in the middle
/// of the image: orthographic, pitch [`PITCH`], roll 0, [`DISTANCE`] blocks back from
/// `target`. Height, lens and the rest stay.
pub fn preset(camera: &Camera, corner: Corner, target: Vec3) -> Camera {
    let mut c = camera.clone();
    c.projection = Projection::Orthographic;
    c.yaw = corner.yaw();
    c.pitch = PITCH;
    c.roll = 0.0;
    c.position = target - c.forward() * DISTANCE;
    c
}

/// Largest orthographic view height the Camera tab offers, in blocks (4 096 since M21 task
/// 6, so a diorama of a big loaded area fits).
pub const MAX_ORTHO_HEIGHT: f32 = 4096.0;

/// Room left around a diorama's box in the image, as a fraction of the view height.
const DIORAMA_MARGIN: f32 = 1.05;

/// The Diorama preset (M21 task 6): the NE isometric view of the box `area` (inclusive
/// blocks, the loaded area), centred and fitted to a canvas of `aspect` (width / height),
/// a clip box of the same blocks, and a transparent background. Lens and the rest stay.
pub fn diorama(scene: &mut Scene, area: Selection, aspect: f32) {
    let (lo, hi) = (area.min.as_vec3(), area.max.as_vec3() + Vec3::ONE);
    let centre = (lo + hi) * 0.5;
    let mut c = preset(&scene.camera, Corner::NorthEast, centre);
    // Far enough back that the whole box is in front of the camera.
    let back = DISTANCE.max((hi - lo).length() * 0.5 + 16.0);
    let forward = c.forward();
    c.position = centre - forward * back;
    c.ortho_height = fit_height(&c, lo, hi, aspect);
    scene.camera = c;
    scene.clip = Clip {
        enabled: true,
        min: area.min.as_vec3(),
        max: area.max.as_vec3(),
    };
    scene.sky.transparent = true;
}

/// The orthographic view height at which `camera`'s view (its direction, roll included)
/// shows every corner of the box `lo..hi` round its centre on a canvas of `aspect` (width /
/// height), with a little room, within the Camera tab's range.
pub fn fit_height(camera: &Camera, lo: Vec3, hi: Vec3, aspect: f32) -> f32 {
    let centre = (lo + hi) * 0.5;
    let (_, right, up) = camera.basis();
    let (mut w, mut h) = (0.0f32, 0.0f32);
    for i in 0..8 {
        let corner = Vec3::new(
            if i & 1 == 0 { lo.x } else { hi.x },
            if i & 2 == 0 { lo.y } else { hi.y },
            if i & 4 == 0 { lo.z } else { hi.z },
        ) - centre;
        w = w.max(corner.dot(right).abs() * 2.0);
        h = h.max(corner.dot(up).abs() * 2.0);
    }
    let aspect = if aspect.is_finite() && aspect > 0.0 {
        aspect
    } else {
        1.0
    };
    (h.max(w / aspect) * DIORAMA_MARGIN).clamp(aktis_scene::MIN_ORTHO_HEIGHT, MAX_ORTHO_HEIGHT)
}

/// `camera` turned into a straight-down orthographic map view (north at the top) centred
/// on `target`, [`DISTANCE`] blocks above it. Height, lens and the rest stay.
pub fn top_down(camera: &Camera, target: Vec3) -> Camera {
    let mut c = camera.clone();
    c.projection = Projection::Orthographic;
    c.yaw = 180.0;
    c.pitch = crate::fly::MAX_PITCH;
    c.roll = 0.0;
    c.position = target - c.forward() * DISTANCE;
    c
}

/// The point a preset should keep in view: the first block along `camera`'s view axis, or
/// failing that the point at its focus distance.
pub fn target(grid: Option<&BlockGrid>, camera: &Camera) -> Vec3 {
    let forward = camera.forward();
    grid.and_then(|g| {
        let solid = g.states().pickable();
        g.pick(camera.position, forward, MAX_PICK_DISTANCE, &solid)
    })
    .map_or(camera.position + forward * camera.focus_distance, |hit| {
        camera.position + forward * hit.t
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use aktis_render::camera::CameraRig;
    use glam::{IVec3, Vec2};

    #[test]
    fn presets_look_down_the_cube_diagonals() {
        let close = |a: Vec3, b: Vec3| (a - b).abs().max_element() < 1e-4;
        let s = 1.0 / 3f32.sqrt();
        // West is −x, south +z, down −y.
        for (corner, want) in [
            (Corner::NorthEast, Vec3::new(-s, -s, s)),
            (Corner::NorthWest, Vec3::new(s, -s, s)),
            (Corner::SouthEast, Vec3::new(-s, -s, -s)),
            (Corner::SouthWest, Vec3::new(s, -s, -s)),
        ] {
            let c = preset(&Camera::default(), corner, Vec3::ZERO);
            assert!(close(c.forward(), want), "{corner:?}: {}", c.forward());
        }
    }

    #[test]
    fn block_axes_are_120_degrees_apart() {
        let target = Vec3::new(100.0, 64.0, -30.0);
        let c = preset(&Camera::default(), Corner::SouthWest, target);
        let rig = CameraRig::new(&c, IVec3::ZERO, (800, 800));
        // The target sits in the middle of the image.
        let centre = rig.project(target).unwrap();
        assert!(centre.abs_diff_eq(Vec2::splat(400.0), 1e-2), "{centre}");
        // The three edges of a block's corner nearest the camera (it sits south-west, at
        // −x and +z).
        let axes =
            [Vec3::NEG_X, Vec3::Y, Vec3::Z].map(|a| rig.project(target + a).unwrap() - centre);
        for a in axes {
            assert!((a.length() - axes[0].length()).abs() < 1e-2, "same length");
        }
        for (a, b) in [(0, 1), (1, 2), (2, 0)] {
            let angle = axes[a].angle_to(axes[b]).abs().to_degrees();
            assert!((angle - 120.0).abs() < 0.05, "{a} {b}: {angle}");
        }
        // Up stays straight up in the image.
        assert!(axes[1].x.abs() < 1e-3 && axes[1].y < 0.0);
    }

    #[test]
    fn diorama_sets_view_clip_and_background_and_frames_the_box() {
        let area = Selection::new(IVec3::new(-40, -10, 100), IVec3::new(23, 90, 163));
        let (w, h) = (1600u32, 900u32);
        let mut scene = Scene::default();
        scene.camera.aperture = 0.3;
        diorama(&mut scene, area, w as f32 / h as f32);
        let c = &scene.camera;
        assert_eq!(c.projection, Projection::Orthographic);
        assert_eq!((c.yaw, c.pitch), (Corner::NorthEast.yaw(), PITCH));
        assert_eq!(c.aperture, 0.3, "the lens stays");
        assert!(scene.clip.enabled);
        assert_eq!(scene.clip.blocks(), Some((area.min, area.max)));
        assert!(scene.sky.transparent);
        // Every corner of the box is in the image, and the box nearly fills one side.
        let rig = CameraRig::new(c, IVec3::ZERO, (w, h));
        let (lo, hi) = (area.min.as_vec3(), area.max.as_vec3() + Vec3::ONE);
        let (mut min, mut max) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
        for i in 0..8 {
            let p = Vec3::new(
                if i & 1 == 0 { lo.x } else { hi.x },
                if i & 2 == 0 { lo.y } else { hi.y },
                if i & 4 == 0 { lo.z } else { hi.z },
            );
            let px = rig.project(p).expect("in front of the camera");
            min = min.min(px);
            max = max.max(px);
        }
        assert!(min.x >= 0.0 && min.y >= 0.0, "{min}");
        assert!(max.x <= w as f32 && max.y <= h as f32, "{max}");
        let fill = ((max.x - min.x) / w as f32).max((max.y - min.y) / h as f32);
        assert!(fill > 0.9, "fills the frame: {fill}");
    }

    #[test]
    fn target_is_the_block_ahead_or_the_focus_point() {
        use aktis_world::{BlockState, Selection};
        let mut grid = BlockGrid::new(Selection::new(IVec3::splat(-16), IVec3::splat(15)));
        let id = grid
            .states_mut()
            .intern(BlockState::new("minecraft:stone"))
            .unwrap();
        grid.set(IVec3::new(0, 0, 10), id);
        let camera = Camera {
            position: Vec3::new(0.5, 0.5, 0.5),
            yaw: 0.0,
            pitch: 0.0,
            focus_distance: 4.0,
            ..Camera::default()
        };
        assert!(target(Some(&grid), &camera).abs_diff_eq(Vec3::new(0.5, 0.5, 10.0), 1e-4));
        assert!(target(None, &camera).abs_diff_eq(Vec3::new(0.5, 0.5, 4.5), 1e-4));
    }
}
