//! Isometric presets (M11 task 5): an orthographic camera looking down at 35.26° from one
//! of the four compass corners, so the three block axes appear at 120° to each other.

use aktis_scene::{Camera, Projection};
use aktis_world::BlockGrid;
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
            Corner::NorthEast => "NE",
            Corner::NorthWest => "NW",
            Corner::SouthEast => "SE",
            Corner::SouthWest => "SW",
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
