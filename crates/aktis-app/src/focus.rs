//! Click to focus (M11 task 2): the focus distance from the block under a pixel; and
//! Props › Place (M17 task 4): the spot on top of the block under a pixel.

use aktis_render::camera::CameraRig;
use aktis_scene::{Camera, MIN_FOCUS_DISTANCE};
use aktis_world::BlockGrid;
use glam::{IVec3, Vec2, Vec3};

/// How far a pick looks, in blocks.
pub const MAX_PICK_DISTANCE: f32 = 4096.0;

/// The focus distance (along the view direction, blocks) of the first visible block under
/// `pixel` of an image of `size` pixels seen through `camera`; `None` over the sky. The ray
/// is the pinhole ray (parallel from the camera's plane when orthographic), so the lens
/// doesn't move the picked point.
pub fn pick_focus(grid: &BlockGrid, camera: &Camera, size: (u32, u32), pixel: Vec2) -> Option<f32> {
    let rig = CameraRig::new(camera, IVec3::ZERO, size);
    let (origin, dir) = rig.ray(pixel)?;
    let solid = grid.states().pickable();
    let hit = grid.pick(origin, dir, MAX_PICK_DISTANCE, &solid)?;
    Some((hit.t * dir.dot(rig.forward)).max(MIN_FOCUS_DISTANCE))
}

/// Where a prop dropped on the block under `pixel` stands: the middle of that block's top
/// (feet position, world blocks); `None` over the sky.
pub fn pick_place(
    grid: &BlockGrid,
    camera: &Camera,
    size: (u32, u32),
    pixel: Vec2,
) -> Option<Vec3> {
    let rig = CameraRig::new(camera, IVec3::ZERO, size);
    let (origin, dir) = rig.ray(pixel)?;
    let solid = grid.states().pickable();
    let hit = grid.pick(origin, dir, MAX_PICK_DISTANCE, &solid)?;
    Some(hit.block.as_vec3() + Vec3::new(0.5, 1.0, 0.5))
}

#[cfg(test)]
mod tests {
    use super::*;
    use aktis_world::{BlockState, Selection};

    fn wall_grid() -> BlockGrid {
        // A stone wall at z = 20, x −4…4, y 60…68.
        let mut grid = BlockGrid::new(Selection::new(
            IVec3::new(-32, 40, -32),
            IVec3::new(31, 90, 31),
        ));
        let id = grid
            .states_mut()
            .intern(BlockState::new("minecraft:stone"))
            .unwrap();
        for x in -4..=4 {
            for y in 60..=68 {
                grid.set(IVec3::new(x, y, 20), id);
            }
        }
        grid
    }

    fn camera() -> Camera {
        Camera {
            position: Vec3::new(0.5, 64.5, 0.5),
            yaw: 0.0, // south, +z
            pitch: 0.0,
            ..Camera::default()
        }
    }

    #[test]
    fn centre_pixel_focuses_on_the_wall() {
        let d = pick_focus(&wall_grid(), &camera(), (200, 100), Vec2::new(100.0, 50.0)).unwrap();
        assert!((d - 19.5).abs() < 1e-3, "{d}");
    }

    #[test]
    fn off_centre_pixels_give_the_distance_along_the_view() {
        // A flat wall square to the view is one focus distance wherever it is clicked.
        let d = pick_focus(&wall_grid(), &camera(), (200, 100), Vec2::new(85.0, 42.0)).unwrap();
        assert!((d - 19.5).abs() < 1e-3, "{d}");
    }

    #[test]
    fn orthographic_picks_along_parallel_rays() {
        // The wall's edge is 4.5 blocks right of the camera; a perspective ray through the
        // same pixel would miss it.
        let ortho = Camera {
            projection: aktis_scene::Projection::Orthographic,
            ortho_height: 20.0,
            ..camera()
        };
        // 20 blocks over 100 px: 5 px a block; x = 100 − 4 × 5 is 4 blocks to the right
        // (facing +z, right is −x).
        let d = pick_focus(&wall_grid(), &ortho, (200, 100), Vec2::new(80.0, 50.0)).unwrap();
        assert!((d - 19.5).abs() < 1e-3, "{d}");
        assert_eq!(
            pick_focus(&wall_grid(), &ortho, (200, 100), Vec2::new(50.0, 50.0)),
            None,
            "10 blocks to the side is past the wall"
        );
    }

    #[test]
    fn the_sky_gives_nothing() {
        let mut up = camera();
        up.pitch = -60.0;
        assert_eq!(
            pick_focus(&wall_grid(), &up, (200, 100), Vec2::new(100.0, 50.0)),
            None
        );
    }

    #[test]
    fn place_stands_on_top_of_the_clicked_block() {
        let p = pick_place(&wall_grid(), &camera(), (200, 100), Vec2::new(100.0, 50.0)).unwrap();
        assert_eq!(p, Vec3::new(0.5, 65.0, 20.5));
        let mut up = camera();
        up.pitch = -60.0;
        assert_eq!(
            pick_place(&wall_grid(), &up, (200, 100), Vec2::new(100.0, 50.0)),
            None
        );
    }
}
