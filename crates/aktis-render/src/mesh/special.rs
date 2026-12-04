//! Models per block state for the block entities whose look follows only their block state
//! (M16 task 5, decision 5): chests (normal, trapped, ender, copper; single and double) and
//! shulker boxes. The game draws them in code; Aktis builds them once per state from its own
//! box tables (ADR 0035) and meshes them with the blocks, so they cull, light and reach the
//! shader packs like any block. Lids are closed (decision 11).
//!
//! Beds, bells, lecterns and enchanting tables need nothing here: 26.x gives them block
//! models.

use std::collections::BTreeMap;

use aktis_assets::{BakedModel, BakedQuad, Direction, ResourceLocation};
use glam::{Quat, Vec2, Vec3};

use super::cuboid::Cuboid;

/// The texture size of chests and shulker boxes, in model texels.
const TEXTURE_SIZE: f32 = 64.0;

/// How far the lower box is pulled in where two boxes share a side (block px), so their
/// coplanar faces don't fight: the chest's lid overlaps its bottom by 1 px, the shulker's
/// lid its base by 4 px.
const INSET: f32 = 0.005;

/// The model of a chest or shulker box state; `None` for other blocks.
pub(crate) fn special_model(name: &str, props: &BTreeMap<String, String>) -> Option<BakedModel> {
    let id = name.strip_prefix("minecraft:").unwrap_or(name);
    if let Some(texture) = chest_texture(id) {
        let half = if id == "ender_chest" {
            ChestHalf::Single
        } else {
            match props.get("type").map(String::as_str) {
                Some("left") => ChestHalf::Left,
                Some("right") => ChestHalf::Right,
                _ => ChestHalf::Single,
            }
        };
        let suffix = match half {
            ChestHalf::Single => "",
            ChestHalf::Left => "_left",
            ChestHalf::Right => "_right",
        };
        let texture = location(&format!("minecraft:entity/chest/{texture}{suffix}"));
        let facing = props.get("facing").map_or("north", String::as_str);
        return Some(chest(half, facing, &texture));
    }
    if let Some(color) = shulker_color(id) {
        let file = match color {
            Some(c) => format!("minecraft:entity/shulker/shulker_{c}"),
            None => "minecraft:entity/shulker/shulker".to_owned(),
        };
        let facing = props.get("facing").map_or("up", String::as_str);
        return Some(shulker_box(facing, &location(&file)));
    }
    None
}

fn location(s: &str) -> ResourceLocation {
    ResourceLocation::parse(s).expect("valid texture location")
}

/// The texture of a chest block (`entity/chest/<name>`, before `_left` / `_right`).
fn chest_texture(id: &str) -> Option<&'static str> {
    Some(match id.strip_prefix("waxed_").unwrap_or(id) {
        "chest" => "normal",
        "trapped_chest" => "trapped",
        "ender_chest" => "ender",
        "copper_chest" => "copper",
        "exposed_copper_chest" => "copper_exposed",
        "weathered_copper_chest" => "copper_weathered",
        "oxidized_copper_chest" => "copper_oxidized",
        _ => return None,
    })
}

/// A shulker box block: `Some(None)` for the plain one, `Some(Some(colour))` for dyed ones.
fn shulker_color(id: &str) -> Option<Option<&str>> {
    if id == "shulker_box" {
        return Some(None);
    }
    let color = id.strip_suffix("_shulker_box")?;
    aktis_assets::DyeColor::from_name(color).map(|c| Some(c.name()))
}

/// Which part of a chest a block is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChestHalf {
    Single,
    /// The half whose partner is clockwise of its facing (seen from above).
    Left,
    /// The half whose partner is anticlockwise of its facing.
    Right,
}

/// The chest model, from the game's (y up, block px, the lock on the +Z side; boxes as
/// `from`, `to`, texture corner and texel size), turned to `facing`. Double chests are
/// 15 px wide halves meeting at the partner's side, each with half the lock.
fn chest(half: ChestHalf, facing: &str, texture: &ResourceLocation) -> BakedModel {
    let (x0, x1, lock) = match half {
        ChestHalf::Single => (1.0, 15.0, (7.0, 9.0)),
        ChestHalf::Left => (0.0, 15.0, (0.0, 1.0)),
        ChestHalf::Right => (1.0, 16.0, (15.0, 16.0)),
    };
    let w = x1 - x0;
    // Model boxes: (from, to, texture corner, texel size). The bottom is pulled in where the
    // lid overlaps it.
    let boxes = [
        (
            Vec3::new(x0 + INSET, 0.0, 1.0 + INSET),
            Vec3::new(x1 - INSET, 10.0, 15.0 - INSET),
            (0.0, 19.0),
            (w, 10.0, 14.0),
        ),
        (
            Vec3::new(x0, 9.0, 1.0),
            Vec3::new(x1, 14.0, 15.0),
            (0.0, 0.0),
            (w, 5.0, 14.0),
        ),
        (
            Vec3::new(lock.0, 7.0, 15.0),
            Vec3::new(lock.1, 11.0, 16.0),
            (0.0, 0.0),
            (lock.1 - lock.0, 4.0, 1.0),
        ),
    ];
    // The game unwraps these like its y-down models: in cuboid space a model point is
    // (x, −y, −z), and back.
    let flip = |p: Vec3| Vec3::new(p.x, -p.y, -p.z);
    let deg = match facing {
        "west" => 90.0,
        "north" => 180.0,
        "east" => 270.0,
        _ => 0.0,
    };
    let turn = Quat::from_rotation_y(-f32::to_radians(deg));
    let centre = Vec3::new(8.0, 0.0, 8.0);
    let mut quads = Vec::new();
    for (from, to, tex, size) in boxes {
        let (a, b) = (flip(from), flip(to));
        let bx = Cuboid::new(a.min(b), a.max(b), tex, size);
        let place = |p: Vec3| (centre + turn * (flip(p) - centre)) / 16.0;
        add_faces(&mut quads, &bx, place, texture);
    }
    BakedModel {
        quads,
        ambient_occlusion: true,
    }
}

/// The closed shulker box, from the game's model: a 16×8×16 base and a 16×12×16 lid over
/// it, the lid's top towards `facing`.
fn shulker_box(facing: &str, texture: &ResourceLocation) -> BakedModel {
    use std::f32::consts::{FRAC_PI_2, PI};
    // In cuboid space around the block's centre, the lid up (+Y).
    let boxes = [
        Cuboid::new(
            Vec3::new(-8.0 + INSET, -8.0, -8.0 + INSET),
            Vec3::new(8.0 - INSET, 0.0, 8.0 - INSET),
            (0.0, 28.0),
            (16.0, 8.0, 16.0),
        ),
        Cuboid::new(
            Vec3::new(-8.0, -4.0, -8.0),
            Vec3::new(8.0, 8.0, 8.0),
            (0.0, 0.0),
            (16.0, 12.0, 16.0),
        ),
    ];
    // The game's turn of each facing (up → facing, with its roll).
    let xyz = |x: f32, y: f32, z: f32| {
        Quat::from_rotation_x(x) * Quat::from_rotation_y(y) * Quat::from_rotation_z(z)
    };
    let rot = match facing {
        "down" => Quat::from_rotation_x(PI),
        "north" => xyz(FRAC_PI_2, 0.0, PI),
        "south" => Quat::from_rotation_x(FRAC_PI_2),
        "west" => xyz(FRAC_PI_2, 0.0, FRAC_PI_2),
        "east" => xyz(FRAC_PI_2, 0.0, -FRAC_PI_2),
        _ => Quat::IDENTITY,
    };
    let mut quads = Vec::new();
    for bx in &boxes {
        add_faces(
            &mut quads,
            bx,
            |p| Vec3::splat(0.5) + rot * p / 16.0,
            texture,
        );
    }
    BakedModel {
        quads,
        ambient_occlusion: true,
    }
}

/// Bakes every face of `bx`, placed into block units by `place`.
fn add_faces(
    quads: &mut Vec<BakedQuad>,
    bx: &Cuboid,
    place: impl Fn(Vec3) -> Vec3,
    texture: &ResourceLocation,
) {
    for (corners, texels) in bx.faces() {
        let positions = corners.map(&place);
        let normal = (positions[1] - positions[0])
            .cross(positions[2] - positions[0])
            .normalize_or_zero();
        quads.push(BakedQuad {
            positions,
            uvs: texels.map(|t: Vec2| t / TEXTURE_SIZE),
            texture: Some(texture.clone()),
            force_translucent: false,
            tint_index: None,
            cull_face: None,
            normal,
            shade: Some(Direction::nearest(normal)),
            light_emission: 0,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    fn bounds(m: &BakedModel) -> (Vec3, Vec3) {
        m.quads.iter().flat_map(|q| q.positions).fold(
            (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
            |(lo, hi), p| (lo.min(p), hi.max(p)),
        )
    }

    fn texture_of(m: &BakedModel) -> String {
        m.quads[0].texture.as_ref().unwrap().to_string()
    }

    #[test]
    fn chest_kinds_pick_their_textures() {
        let m =
            |name: &str, p: &[(&str, &str)]| special_model(name, &props(p)).map(|m| texture_of(&m));
        assert_eq!(
            m("minecraft:chest", &[]).unwrap(),
            "minecraft:entity/chest/normal"
        );
        assert_eq!(
            m("minecraft:trapped_chest", &[("type", "left")]).unwrap(),
            "minecraft:entity/chest/trapped_left"
        );
        assert_eq!(
            m(
                "minecraft:waxed_weathered_copper_chest",
                &[("type", "right")]
            )
            .unwrap(),
            "minecraft:entity/chest/copper_weathered_right"
        );
        // Ender chests never join.
        assert_eq!(
            m("minecraft:ender_chest", &[("type", "left")]).unwrap(),
            "minecraft:entity/chest/ender"
        );
        assert_eq!(
            m("minecraft:shulker_box", &[]).unwrap(),
            "minecraft:entity/shulker/shulker"
        );
        assert_eq!(
            m("minecraft:light_blue_shulker_box", &[]).unwrap(),
            "minecraft:entity/shulker/shulker_light_blue"
        );
        assert_eq!(m("minecraft:chest_minecart", &[]), None);
        assert_eq!(m("minecraft:stone", &[]), None);
    }

    #[test]
    fn chests_turn_and_double_halves_meet() {
        let model = |p: &[(&str, &str)]| special_model("minecraft:chest", &props(p)).unwrap();
        // Single, default north: 14 px wide, 14 px tall, the lock sticking out north.
        let single = model(&[]);
        assert_eq!(single.quads.len(), 18);
        let (lo, hi) = bounds(&single);
        assert!(
            (lo - Vec3::new(1.0 / 16.0, 0.0, 0.0)).abs().max_element() < 1e-4,
            "{lo}"
        );
        assert!(
            (hi - Vec3::new(15.0 / 16.0, 14.0 / 16.0, 15.0 / 16.0))
                .abs()
                .max_element()
                < 1e-4
        );
        // Facing east, a left half reaches its partner to the south (clockwise of east).
        let left = model(&[("facing", "east"), ("type", "left")]);
        let (lo, hi) = bounds(&left);
        assert!(hi.z > 0.999 && lo.z > 0.06, "{lo} {hi}");
        assert!(hi.x > 0.999, "the lock sticks out east: {hi}");
        let right = model(&[("facing", "east"), ("type", "right")]);
        let (lo, _) = bounds(&right);
        assert!(lo.z < 1e-3, "the right half reaches north: {lo}");
        // Faces on the outside point out: the top up, the bottom down, the lock's front north.
        let (lo, hi) = bounds(&single);
        for q in &single.quads {
            let mid = q.positions.iter().sum::<Vec3>() / 4.0;
            for (axis, n) in [(1, Vec3::Y), (2, Vec3::Z)] {
                if (mid[axis] - hi[axis]).abs() < 1e-4 {
                    assert!(q.normal.dot(n) > 0.99, "{q:?}");
                }
                if (mid[axis] - lo[axis]).abs() < 1e-4 {
                    assert!(q.normal.dot(n) < -0.99, "{q:?}");
                }
            }
        }
    }

    #[test]
    fn shulker_boxes_fill_the_block_and_face_their_lid() {
        let model =
            |f: &str| special_model("minecraft:red_shulker_box", &props(&[("facing", f)])).unwrap();
        let up = model("up");
        assert_eq!(up.quads.len(), 12);
        let (lo, hi) = bounds(&up);
        assert!(lo.abs().max_element() < 1e-4 && (hi - Vec3::ONE).abs().max_element() < 1e-4);
        // The lid's top (texels 16..32, 0..16) faces the facing.
        let top = |m: &BakedModel| {
            m.quads
                .iter()
                .find(|q| {
                    let c = (q.uvs[0] + q.uvs[2]) / 2.0 * TEXTURE_SIZE;
                    (16.0..32.0).contains(&c.x) && c.y < 16.0
                })
                .unwrap()
                .normal
        };
        assert!((top(&up) - Vec3::Y).length() < 1e-4);
        for (f, n) in [
            ("down", Vec3::NEG_Y),
            ("north", Vec3::NEG_Z),
            ("south", Vec3::Z),
            ("west", Vec3::NEG_X),
            ("east", Vec3::X),
        ] {
            assert!((top(&model(f)) - n).length() < 1e-4, "{f}");
        }
    }
}
