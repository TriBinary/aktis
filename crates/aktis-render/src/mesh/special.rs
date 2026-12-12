//! Models per block state for the block entities whose look follows only their block state
//! (M16 tasks 5–6, decision 5): chests (normal, trapped, ender, copper; single and double),
//! shulker boxes, the bell's body, the book on a lectern and on an enchanting table, and the
//! conduit's shell. The game draws them in code; Aktis builds them once per state from its
//! own box tables (ADR 0035) and meshes them with the blocks (the frames, stands and tables
//! are block models), so they cull, light and reach the shader packs like any block. Lids
//! are closed, bells still, the enchanting-table book closed and conduits inactive
//! (decision 11).
//!
//! The flames over torches and candles (task 7) come from [`super::flame`] through the same
//! door. Beds and chiseled bookshelves need nothing here: 26.x gives them block models.

use std::collections::BTreeMap;
use std::f32::consts::{FRAC_PI_2, PI};

use aktis_assets::{BakedModel, BakedQuad, Direction, ResourceLocation};
use glam::{Affine3A, Quat, Vec2, Vec3};

use super::cuboid::{Cuboid, model_point, part_pose};

/// The texture size of chests and shulker boxes, in model texels.
pub(crate) const TEXTURE_SIZE: Vec2 = Vec2::splat(64.0);

/// How far the lower box is pulled in where two boxes share a side (block px), so their
/// coplanar faces don't fight: the chest's lid overlaps its bottom by 1 px, the shulker's
/// lid its base by 4 px.
const INSET: f32 = 0.005;

/// Aktis's own model of a block state (chests, shulker boxes, bells, books, conduits,
/// copper golem statues, and the flames of [`super::flame`]); `None` for other blocks.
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
    let facing = || props.get("facing").map_or("north", String::as_str);
    if let Some(texture) = super::copper_golem::statue_texture(id) {
        let pose = props
            .get("copper_golem_pose")
            .map_or("standing", String::as_str);
        return Some(super::copper_golem::statue_block(pose, facing(), &texture));
    }
    match id {
        "bell" => Some(bell()),
        "lectern" if props.get("has_book").is_some_and(|b| b == "true") => {
            Some(lectern_book(facing()))
        }
        "enchanting_table" => Some(enchanting_book()),
        "conduit" => Some(conduit()),
        _ => super::flame::flames(id, props),
    }
}

pub(crate) fn location(s: &str) -> ResourceLocation {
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
pub(crate) enum ChestHalf {
    Single,
    /// The half whose partner is clockwise of its facing (seen from above).
    Left,
    /// The half whose partner is anticlockwise of its facing.
    Right,
}

/// The chest model, from the game's (y up, block px, the lock on the +Z side; boxes as
/// `from`, `to`, texture corner and texel size), turned to `facing`. Double chests are
/// 15 px wide halves meeting at the partner's side, each with half the lock.
pub(crate) fn chest(half: ChestHalf, facing: &str, texture: &ResourceLocation) -> BakedModel {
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
        add_faces(&mut quads, &bx, place, texture, TEXTURE_SIZE);
    }
    BakedModel {
        quads,
        ambient_occlusion: true,
    }
}

/// The closed shulker box, from the game's model: a 16×8×16 base and a 16×12×16 lid over
/// it, the lid's top towards `facing`.
pub(crate) fn shulker_box(facing: &str, texture: &ResourceLocation) -> BakedModel {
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
            TEXTURE_SIZE,
        );
    }
    BakedModel {
        quads,
        ambient_occlusion: true,
    }
}

/// A game model part: its boxes and its pose (model px).
pub(crate) struct ModelPart {
    pub(crate) boxes: Vec<Cuboid>,
    pub(crate) pose: Affine3A,
}

impl ModelPart {
    pub(crate) fn new(offset: Vec3, rot: Vec3, boxes: Vec<Cuboid>) -> Self {
        Self {
            boxes,
            pose: part_pose(offset, rot),
        }
    }
}

/// Bakes `parts` of a game model drawn in block space by `block` (block units from model px,
/// before the game's `1/16` scale) with `texture`, `tex_size` texels big.
pub(crate) fn model(
    parts: &[ModelPart],
    block: Affine3A,
    texture: &ResourceLocation,
    tex_size: Vec2,
) -> BakedModel {
    let mut quads = Vec::new();
    for part in parts {
        let to_block = block * Affine3A::from_scale(Vec3::splat(1.0 / 16.0)) * part.pose;
        for bx in &part.boxes {
            let place = |p: Vec3| to_block.transform_point3(model_point(p));
            add_faces(&mut quads, bx, place, texture, tex_size);
        }
    }
    BakedModel {
        quads,
        ambient_occlusion: true,
    }
}

/// The bell's body (the frame is its block model), still: a 6×7×6 bell over an 8×2×8 lip,
/// hanging from the bar at y 13. The game doesn't turn it with the facing.
fn bell() -> BakedModel {
    let parts = [
        ModelPart::new(
            Vec3::new(8.0, 12.0, 8.0),
            Vec3::ZERO,
            vec![Cuboid::model(
                Vec3::new(-3.0, -6.0, -3.0),
                Vec3::new(6.0, 7.0, 6.0),
                0.0,
                (0.0, 0.0),
            )],
        ),
        ModelPart::new(
            Vec3::ZERO,
            Vec3::ZERO,
            vec![Cuboid::model(
                Vec3::new(4.0, 4.0, 4.0),
                Vec3::new(8.0, 2.0, 8.0),
                0.0,
                (0.0, 13.0),
            )],
        ),
    ];
    model(
        &parts,
        Affine3A::IDENTITY,
        &location("minecraft:entity/bell/bell_body"),
        Vec2::splat(32.0),
    )
}

/// The game's book model, opened by `open` (radians between each cover and the spine's
/// plane; 0 is closed) with its two loose pages turned by `flips` (0 lies on the right
/// pages, 1 on the left). The spine runs along y, the covers at z = ±1 when closed.
fn book_parts(open: f32, flips: (f32, f32)) -> Vec<ModelPart> {
    let bx = |from: [f32; 3], size: [f32; 3], tex: (f32, f32)| {
        Cuboid::model(Vec3::from(from), Vec3::from(size), 0.0, tex)
    };
    let y = |a: f32| Vec3::new(0.0, a, 0.0);
    let pages_x = Vec3::new(open.sin(), 0.0, 0.0);
    let mut parts = vec![
        ModelPart::new(
            Vec3::new(0.0, 0.0, -1.0),
            y(PI + open),
            vec![bx([-6.0, -5.0, -0.005], [6.0, 10.0, 0.005], (0.0, 0.0))],
        ),
        ModelPart::new(
            Vec3::new(0.0, 0.0, 1.0),
            y(-open),
            vec![bx([0.0, -5.0, -0.005], [6.0, 10.0, 0.005], (16.0, 0.0))],
        ),
        ModelPart::new(
            Vec3::ZERO,
            y(FRAC_PI_2),
            vec![bx([-1.0, -5.0, 0.0], [2.0, 10.0, 0.005], (12.0, 0.0))],
        ),
        ModelPart::new(
            pages_x,
            y(open),
            vec![bx([0.0, -4.0, -0.99], [5.0, 8.0, 1.0], (0.0, 10.0))],
        ),
        ModelPart::new(
            pages_x,
            y(-open),
            vec![bx([0.0, -4.0, -0.01], [5.0, 8.0, 1.0], (12.0, 10.0))],
        ),
    ];
    // Closed, the loose pages lie hidden between the others.
    if open > 0.0 {
        for flip in [flips.0, flips.1] {
            parts.push(ModelPart::new(
                pages_x,
                y(open - open * 2.0 * flip),
                vec![bx([0.0, -4.0, 0.0], [5.0, 8.0, 0.005], (24.0, 10.0))],
            ));
        }
    }
    parts
}

fn book_texture() -> ResourceLocation {
    location("minecraft:entity/enchantment/enchanting_table_book")
}

/// The game's book texture size.
const BOOK_TEXTURE_SIZE: Vec2 = Vec2::new(64.0, 32.0);

/// The open book on a lectern, as the game lays it: on the slanted top, the pages towards
/// `facing`.
fn lectern_book(facing: &str) -> BakedModel {
    // The game turns it by the yaw of the facing's clockwise neighbour (south 0, west 90,
    // north 180, east 270), anticlockwise seen from above.
    let yaw: f32 = match facing {
        "east" => 0.0,
        "south" => 90.0,
        "west" => 180.0,
        _ => 270.0,
    };
    let block = Affine3A::from_translation(Vec3::new(0.5, 1.0625, 0.5))
        * Affine3A::from_rotation_y(-yaw.to_radians())
        * Affine3A::from_rotation_z(67.5_f32.to_radians())
        * Affine3A::from_translation(Vec3::new(0.0, -0.125, 0.0));
    // The game's open lectern book: covers 1.5 rad open, pages at 0.1 and 0.9.
    let parts = book_parts(1.25 * 1.2, (0.1, 0.9));
    model(&parts, block, &book_texture(), BOOK_TEXTURE_SIZE)
}

/// The closed book over an enchanting table, still: at the height of the game's bob at its
/// start, at a fixed turn (spine along X), tipped 80° as the game tips it.
fn enchanting_book() -> BakedModel {
    let block = Affine3A::from_translation(Vec3::new(0.5, 0.85, 0.5))
        * Affine3A::from_rotation_z(80_f32.to_radians());
    model(
        &book_parts(0.0, (0.0, 0.0)),
        block,
        &book_texture(),
        BOOK_TEXTURE_SIZE,
    )
}

/// The inactive conduit: the 6×6×6 shell at the block's centre.
pub(crate) fn conduit() -> BakedModel {
    let parts = [ModelPart::new(
        Vec3::ZERO,
        Vec3::ZERO,
        vec![Cuboid::model(
            Vec3::splat(-3.0),
            Vec3::splat(6.0),
            0.0,
            (0.0, 0.0),
        )],
    )];
    model(
        &parts,
        Affine3A::from_translation(Vec3::splat(0.5)),
        &location("minecraft:entity/conduit/base"),
        Vec2::new(32.0, 16.0),
    )
}

/// Bakes every face of `bx`, placed into block units by `place`, its texels in a texture
/// `tex_size` texels big.
pub(crate) fn add_faces(
    quads: &mut Vec<BakedQuad>,
    bx: &Cuboid,
    place: impl Fn(Vec3) -> Vec3,
    texture: &ResourceLocation,
    tex_size: Vec2,
) {
    for (corners, texels) in bx.faces() {
        quads.push(quad(
            corners.map(&place),
            texels.map(|t: Vec2| t / tex_size),
            Some(texture.clone()),
        ));
    }
}

/// A shaded, untinted quad at `positions` (block units, counter-clockwise from outside)
/// with `uvs` in `texture` (`None`: a picture the caller places).
pub(crate) fn quad(
    positions: [Vec3; 4],
    uvs: [Vec2; 4],
    texture: Option<ResourceLocation>,
) -> BakedQuad {
    let normal = (positions[1] - positions[0])
        .cross(positions[2] - positions[0])
        .normalize_or_zero();
    BakedQuad {
        positions,
        uvs,
        texture,
        force_translucent: false,
        tint_index: None,
        cull_face: None,
        normal,
        shade: Some(Direction::nearest(normal)),
        light_emission: 0,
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

    fn close(a: Vec3, b: Vec3) -> bool {
        a.distance(b) < 1e-4
    }

    #[test]
    fn bells_books_and_conduits_have_their_models() {
        let m = |name: &str, p: &[(&str, &str)]| special_model(name, &props(p));
        // The bell: body and lip under the frame's bar (y 13).
        let bell = m("minecraft:bell", &[("attachment", "floor")]).unwrap();
        assert_eq!(texture_of(&bell), "minecraft:entity/bell/bell_body");
        assert_eq!(bell.quads.len(), 12);
        let (lo, hi) = bounds(&bell);
        assert!(close(lo, Vec3::splat(4.0) / 16.0), "{lo}");
        assert!(close(hi, Vec3::new(12.0, 13.0, 12.0) / 16.0), "{hi}");
        // The conduit's shell, 6 px across at the centre.
        let conduit = m("minecraft:conduit", &[]).unwrap();
        assert_eq!(texture_of(&conduit), "minecraft:entity/conduit/base");
        let (lo, hi) = bounds(&conduit);
        assert!(close(lo, Vec3::splat(5.0 / 16.0)) && close(hi, Vec3::splat(11.0 / 16.0)));
        // A lectern only has a book when the state says so.
        assert!(m("minecraft:lectern", &[("has_book", "false")]).is_none());
        let lectern = m("minecraft:lectern", &[("has_book", "true")]).unwrap();
        assert_eq!(
            texture_of(&lectern),
            "minecraft:entity/enchantment/enchanting_table_book"
        );
        // Covers, spine, two page blocks and two loose pages.
        assert_eq!(lectern.quads.len(), 7 * 6);
        // The closed enchanting-table book leaves out the loose pages and floats over the
        // table (12 px high) inside the block's column.
        let book = m("minecraft:enchanting_table", &[]).unwrap();
        assert_eq!(book.quads.len(), 5 * 6);
        let (lo, hi) = bounds(&book);
        assert!(lo.y > 0.75 && hi.y < 1.3, "{lo} {hi}");
        assert!(
            lo.x > 0.0 && lo.z > 0.0 && hi.x < 1.0 && hi.z < 1.0,
            "{lo} {hi}"
        );
    }

    #[test]
    fn lectern_books_open_towards_the_facing() {
        // The pages face up and lean towards the reader, who stands on the facing's side.
        for (facing, towards) in [
            ("north", Vec3::NEG_Z),
            ("south", Vec3::Z),
            ("east", Vec3::X),
            ("west", Vec3::NEG_X),
        ] {
            let m = special_model(
                "minecraft:lectern",
                &props(&[("facing", facing), ("has_book", "true")]),
            )
            .unwrap();
            // The faces looking up: mostly the open pages.
            let lean = m
                .quads
                .iter()
                .filter(|q| q.normal.y > 0.5)
                .map(|q| Vec3::new(q.normal.x, 0.0, q.normal.z))
                .sum::<Vec3>()
                .normalize();
            assert!(lean.dot(towards) > 0.9, "{facing}: {lean}");
            let (lo, hi) = bounds(&m);
            assert!(lo.y > 0.7 && hi.y < 1.5, "{facing}: {lo} {hi}");
        }
    }
}
