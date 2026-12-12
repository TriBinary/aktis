//! Copper golem statues (M17 task 6): the copper golem's body in its four statue poses
//! (standing, sitting, running, star), for the `*copper_golem_statue` blocks
//! ([`super::special::special_model`]) and their items ([`super::special_item`]).
//!
//! The boxes are the game's published Bedrock geometry samples (`copper_golem*.geo.json`:
//! y up, feet at 0, cube origins absolute), turned into the Java model space Aktis's other
//! models use (y down, feet at 24): `y → 24 − y` for points and pivots, rotations and
//! texture corners unchanged (see `docs/subsystems/render-core.md` → "Copper golem
//! statues"). The eyes are part of the main texture; the game's eye textures glow only in
//! Bedrock's Vibrant Visuals, so they are not drawn.

use std::f32::consts::PI;

use aktis_assets::{BakedModel, ResourceLocation};
use glam::{Affine3A, Vec2, Vec3};

use super::cuboid::{Cuboid, part_pose};
use super::special::{ModelPart, location, model};

/// The golem texture's size in model texels.
const TEXTURE_SIZE: Vec2 = Vec2::splat(64.0);

/// One box of the samples: origin and size (px, y up), texture corner, inflation, and its
/// own turn (degrees about X, Y, Z) about its pivot.
struct GeoCube {
    origin: [f32; 3],
    size: [f32; 3],
    uv: (f32, f32),
    inflate: f32,
    turn: Option<([f32; 3], [f32; 3])>,
}

/// One bone of the samples: its turn about its pivot (degrees; none for most) and boxes.
struct GeoBone {
    turn: Option<([f32; 3], [f32; 3])>,
    cubes: Vec<GeoCube>,
}

const fn c(origin: [f32; 3], size: [f32; 3], uv: (f32, f32)) -> GeoCube {
    GeoCube {
        origin,
        size,
        uv,
        inflate: 0.0,
        turn: None,
    }
}

impl GeoCube {
    fn inflated(self, inflate: f32) -> Self {
        Self { inflate, ..self }
    }

    fn turned(self, pivot: [f32; 3], deg: [f32; 3]) -> Self {
        Self {
            turn: Some((pivot, deg)),
            ..self
        }
    }
}

fn bone(cubes: Vec<GeoCube>) -> GeoBone {
    GeoBone { turn: None, cubes }
}

/// The body and head of the standing (and star) pose.
fn upright_body() -> Vec<GeoBone> {
    vec![
        bone(vec![c([-4.0, 5.0, -3.0], [8.0, 6.0, 6.0], (0.0, 15.0))]),
        bone(vec![
            c([-4.0, 11.0, -5.0], [8.0, 5.0, 10.0], (0.0, 0.0)),
            c([-1.0, 10.0, -6.0], [2.0, 3.0, 2.0], (56.0, 0.0)),
            c([-1.0, 16.0, -1.0], [2.0, 4.0, 2.0], (37.0, 8.0)).inflated(-0.01),
            c([-2.0, 20.0, -2.0], [4.0, 4.0, 4.0], (37.0, 0.0)).inflated(-0.01),
        ]),
    ]
}

/// The samples' bones for `pose` (unknown poses stand).
fn geometry(pose: &str) -> Vec<GeoBone> {
    match pose {
        "sitting" => vec![
            bone(vec![
                c([-3.0, 6.0, -2.2], [6.0, 1.0, 6.0], (3.0, 19.0)),
                c([-4.0, 0.0, -1.2], [8.0, 6.0, 6.0], (0.0, 15.0)),
                c([-4.0, 1.0, -4.2], [8.0, 6.0, 3.0], (3.0, 18.0))
                    .turned([0.0, 4.0, -2.0], [0.0, 0.0, -180.0]),
            ]),
            bone(vec![
                c([-1.0, 12.0, -1.175], [2.0, 4.0, 2.0], (37.0, 8.0)),
                c([-2.0, 16.0, -2.175], [4.0, 4.0, 4.0], (37.0, 0.0)),
                c([-4.0, 7.0, -5.2], [8.0, 5.0, 10.0], (0.0, 0.0)),
                c([-1.0, 6.0, -6.2], [2.0, 3.0, 2.0], (56.0, 0.0)),
            ]),
            GeoBone {
                turn: Some(([-4.0, 8.6, 0.525], [25.0, 0.0, 0.0])),
                cubes: vec![
                    c([-7.075, -0.516, -1.3518], [3.0, 10.0, 4.0], (36.0, 16.0))
                        .turned([-4.0, 8.51073, 0.6448], [-60.0, 0.0, 0.0]),
                ],
            },
            GeoBone {
                turn: Some(([4.0, 8.6, 0.625], [25.0, 0.0, 0.0])),
                cubes: vec![
                    c([4.075, -0.35426, -1.35548], [3.0, 10.0, 4.0], (50.0, 16.0))
                        .turned([4.0, 8.60145, 0.54417], [-60.0, 0.0, 0.0]),
                ],
            },
            bone(vec![
                c([-4.05, -1.975, -1.0], [4.0, 5.0, 4.0], (0.0, 27.0))
                    .turned([-2.05, 4.0, -1.0], [-90.0, 0.0, 0.0]),
            ]),
            bone(vec![
                c([0.05, -1.975, -1.0], [4.0, 5.0, 4.0], (16.0, 27.0))
                    .turned([2.05, 4.0, -1.0], [-90.0, 0.0, 0.0]),
            ]),
        ],
        "running" => vec![
            bone(vec![
                c([-4.0, 4.8, -3.0], [8.0, 6.0, 6.0], (0.0, 15.0))
                    .turned([0.0, 4.8, 0.5], [6.92217, 4.59656, -3.86389]),
            ]),
            bone(vec![
                c([-4.3, 10.6, -7.0], [8.0, 5.0, 10.0], (0.0, 0.0)),
                c([-1.3, 9.6, -8.0], [2.0, 3.0, 2.0], (56.0, 0.0)),
                c([-1.3, 15.6, -3.0], [2.0, 4.0, 2.0], (37.0, 8.0)).inflated(-0.01),
                c([-2.3, 19.6, -4.0], [4.0, 4.0, 4.0], (37.0, 0.0)).inflated(-0.01),
            ]),
            bone(vec![
                c([-7.4, 2.0, -3.0], [3.0, 10.0, 4.0], (36.0, 16.0))
                    .turned([-4.4, 11.0, -1.0], [57.5, 0.0, 0.0]),
            ]),
            bone(vec![
                c([3.6, 2.0, -2.0], [3.0, 10.0, 4.0], (50.0, 16.0))
                    .turned([3.6, 11.0, 0.0], [-50.0, 0.0, 0.0]),
            ]),
            bone(vec![
                c([-3.9, 0.0, -1.99], [4.0, 5.0, 4.0], (0.0, 27.0))
                    .turned([-2.0, 5.0, -0.9], [-50.0, 0.0, 0.0]),
            ]),
            bone(vec![
                c([-0.1, 0.0, -2.0], [4.0, 5.0, 4.0], (16.0, 27.0))
                    .turned([2.0, 5.0, 0.0], [45.0, 0.0, 0.0]),
            ]),
        ],
        "star" => {
            let mut bones = upright_body();
            bones.extend([
                bone(vec![
                    c([-4.5, 5.0, -2.0], [3.0, 10.0, 4.0], (36.0, 16.0))
                        .turned([-3.0, 10.0, 0.0], [0.0, 0.0, 110.0]),
                ]),
                bone(vec![
                    c([1.5, 5.0, -2.0], [3.0, 10.0, 4.0], (50.0, 16.0))
                        .turned([3.0, 10.0, 0.0], [0.0, 0.0, -110.0]),
                ]),
                bone(vec![
                    c([-4.65, 0.5, -1.99], [4.0, 5.0, 4.0], (0.0, 27.0))
                        .turned([-2.65, 3.0, 0.01], [0.0, 0.0, 15.0]),
                ]),
                bone(vec![
                    c([0.65, 0.5, -2.0], [4.0, 5.0, 4.0], (16.0, 27.0))
                        .turned([2.65, 3.0, 0.0], [0.0, 0.0, -15.0]),
                ]),
            ]);
            bones
        }
        _ => {
            let mut bones = upright_body();
            bones.extend([
                bone(vec![c([-7.0, 2.0, -2.0], [3.0, 10.0, 4.0], (36.0, 16.0))]),
                bone(vec![c([4.0, 2.0, -2.0], [3.0, 10.0, 4.0], (50.0, 16.0))]),
                bone(vec![c([-3.9, 0.0, -1.99], [4.0, 5.0, 4.0], (0.0, 27.0))]),
                bone(vec![c([-0.1, 0.0, -2.0], [4.0, 5.0, 4.0], (16.0, 27.0))]),
            ]);
            bones
        }
    }
}

/// A sample point or pivot (px, y up, feet at 0) in Java model space (y down, feet at 24).
fn java(p: [f32; 3]) -> Vec3 {
    Vec3::new(p[0], 24.0 - p[1], p[2])
}

/// A turn of `deg` (X, Y, Z degrees, applied X first) about sample pivot `pivot`, in Java
/// model space.
fn about((pivot, deg): ([f32; 3], [f32; 3])) -> Affine3A {
    let p = java(pivot);
    Affine3A::from_translation(p)
        * part_pose(Vec3::ZERO, Vec3::from(deg) * (PI / 180.0))
        * Affine3A::from_translation(-p)
}

/// The statue's parts in `pose`, in Java model space (y down, the feet at 24 px, the face
/// towards −Z), each box placed by its own pose.
pub(crate) fn statue_parts(pose: &str) -> Vec<ModelPart> {
    let mut parts = Vec::new();
    for b in geometry(pose) {
        let bone_pose = b.turn.map_or(Affine3A::IDENTITY, about);
        for cube in b.cubes {
            let size = Vec3::from(cube.size);
            let top = cube.origin[1] + cube.size[1];
            let from = Vec3::new(cube.origin[0], 24.0 - top, cube.origin[2]);
            parts.push(ModelPart {
                boxes: vec![Cuboid::model(from, size, cube.inflate, cube.uv)],
                pose: bone_pose * cube.turn.map_or(Affine3A::IDENTITY, about),
            });
        }
    }
    parts
}

/// The golem texture of a statue block (`[waxed_][exposed_|weathered_|oxidized_]
/// copper_golem_statue`); `None` for other blocks.
pub(crate) fn statue_texture(id: &str) -> Option<ResourceLocation> {
    let stage = match id.strip_prefix("waxed_").unwrap_or(id) {
        "copper_golem_statue" => "",
        "exposed_copper_golem_statue" => "_exposed",
        "weathered_copper_golem_statue" => "_weathered",
        "oxidized_copper_golem_statue" => "_oxidized",
        _ => return None,
    };
    Some(location(&format!(
        "minecraft:entity/copper_golem/copper_golem{stage}"
    )))
}

/// The statue block in `pose`, standing on the block's floor, its face towards `facing`.
pub(crate) fn statue_block(pose: &str, facing: &str, texture: &ResourceLocation) -> BakedModel {
    // Turned about Y: the face goes from south (+Z) to the facing.
    let yaw: f32 = match facing {
        "west" => -90.0,
        "north" => 180.0,
        "east" => 90.0,
        _ => 0.0,
    };
    // Java model space to the block: y up with the feet on the floor, the face south.
    let block = Affine3A::from_translation(Vec3::new(0.5, 0.0, 0.5))
        * Affine3A::from_rotation_y(yaw.to_radians())
        * Affine3A::from_translation(Vec3::new(0.0, 1.5, 0.0))
        * Affine3A::from_rotation_x(PI);
    model(&statue_parts(pose), block, texture, TEXTURE_SIZE)
}

/// The statue item's geometry in `pose`, as the game's renderer and the item definition's
/// `transformation` (`T(0.5, 1.5, 0.5) · S(1, −1, −1)`) leave it: upside down, the face
/// towards +Z (the item model's display transforms turn it upright).
pub(crate) fn statue_item(pose: &str, texture: &ResourceLocation) -> BakedModel {
    let block =
        Affine3A::from_translation(Vec3::new(0.5, 0.0, 0.5)) * Affine3A::from_rotation_y(PI);
    model(&statue_parts(pose), block, texture, TEXTURE_SIZE)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The statue poses, as the block's `copper_golem_pose` names them.
    const POSES: [&str; 4] = ["standing", "sitting", "running", "star"];

    fn bounds(m: &BakedModel) -> (Vec3, Vec3) {
        m.quads.iter().flat_map(|q| q.positions).fold(
            (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
            |(lo, hi), p| (lo.min(p), hi.max(p)),
        )
    }

    #[test]
    fn statue_blocks_by_id() {
        let t = |id: &str| statue_texture(id).map(|l| l.to_string());
        assert_eq!(
            t("copper_golem_statue").as_deref(),
            Some("minecraft:entity/copper_golem/copper_golem")
        );
        assert_eq!(
            t("waxed_oxidized_copper_golem_statue").as_deref(),
            Some("minecraft:entity/copper_golem/copper_golem_oxidized")
        );
        assert_eq!(
            t("exposed_copper_golem_statue").as_deref(),
            Some("minecraft:entity/copper_golem/copper_golem_exposed")
        );
        assert_eq!(t("copper_golem"), None);
    }

    #[test]
    fn standing_statue_stands_on_the_floor_facing_its_way() {
        let tex = statue_texture("copper_golem_statue").unwrap();
        let m = statue_block("standing", "south", &tex);
        // 6 faces per box: body, 4 head boxes, 2 arms, 2 legs.
        assert_eq!(m.quads.len(), 9 * 6);
        let (lo, hi) = bounds(&m);
        assert!(lo.y.abs() < 1e-4, "{lo}");
        assert!((hi.y - 1.5).abs() < 1e-3, "{hi}");
        // The nose (2×3×2 at the head's front) pokes out towards the facing.
        assert!((hi.z - (0.5 + 6.0 / 16.0)).abs() < 1e-4, "{hi}");
        let (lo_n, _) = bounds(&statue_block("standing", "north", &tex));
        assert!((lo_n.z - (0.5 - 6.0 / 16.0)).abs() < 1e-4, "{lo_n}");
    }

    #[test]
    fn sitting_legs_reach_forward_on_the_floor() {
        let parts = statue_parts("sitting");
        // The last two parts are the legs: after their −90° turn they lie flat, reaching
        // towards the face (−Z in model space) at floor level (y 20…24 px).
        for leg in &parts[parts.len() - 2..] {
            let bx = &leg.boxes[0];
            let corners = [bx.min, bx.max].map(|p| {
                leg.pose
                    .transform_point3(super::super::cuboid::model_point(p))
            });
            let (lo, hi) = (corners[0].min(corners[1]), corners[0].max(corners[1]));
            assert!(
                (hi.y - 24.0).abs() < 0.1 && (lo.y - 20.0).abs() < 0.1,
                "{lo} {hi}"
            );
            assert!(lo.z < -5.0, "{lo}");
        }
    }

    #[test]
    fn every_pose_builds() {
        let tex = statue_texture("copper_golem_statue").unwrap();
        for pose in POSES {
            let m = statue_item(pose, &tex);
            let (lo, hi) = bounds(&m);
            assert!(
                !m.quads.is_empty() && lo.y > -0.2 && hi.y < 1.7,
                "{pose}: {lo} {hi}"
            );
        }
    }
}
