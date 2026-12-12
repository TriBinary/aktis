//! Special item renderers (M17 task 6): the geometry of items whose definition names a
//! renderer coded in the game (`minecraft:special`): chests, shulker boxes, banners, heads
//! and skulls, shields, tridents, decorated pots, conduits and copper golem statues. They
//! reuse the block-entity geometry of M16 (ADR 0035) so a framed chest or head matches the
//! placed block.
//!
//! Each renderer's geometry is built as it lands in the item model's space with the
//! vanilla item definition's `transformation` (the "vanilla transform" below); the caller
//! applies `definition transform · vanilla⁻¹`, which is the identity for the game's own
//! definitions and keeps a pack's own `transformation` working.

use std::f32::consts::PI;

use aktis_assets::{
    AssetStack, BASE_PATTERN, BakedModel, DyeColor, ResourceLocation, RgbaImage, Skins,
    SpecialModel, banner_base, banner_pattern_texture, compose_banner, read_image,
    shield_pattern_texture,
};
use aktis_world::{BannerLayer, ItemBlockData};
use glam::{Affine3A, Mat4, Quat, Vec2, Vec3};

use super::block_entity::{
    HeadKind, HeadSource, POT_BASE, banner_boxes, head_faces, head_texture_size,
    player_head_sources, pot_faces, pot_side_texture,
};
use super::copper_golem::statue_item;
use super::cuboid::Cuboid;
use super::special::{self, ChestHalf, ModelPart, location, model, quad};

/// A picture a special item is textured with, made on the CPU and packed into the texture
/// array (items showing the same picture share it).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum PictureKey {
    /// A banner of this colour with these layers.
    Banner(DyeColor, Vec<BannerLayer>),
    /// A shield with this base colour (white if none) and these layers.
    Shield(Option<DyeColor>, Vec<BannerLayer>),
    /// A head's texture.
    Head(HeadSource),
}

/// What a special renderer draws for an item.
#[derive(Debug, Clone)]
pub(crate) struct SpecialGeometry {
    /// Quads in the item model's space after the vanilla transform. Quads without a
    /// texture are textured with `picture` (their uvs span it 0…1).
    pub(crate) model: BakedModel,
    /// The vanilla definition's `transformation` for this renderer.
    pub(crate) vanilla: Mat4,
    /// The picture's index in the entity images.
    pub(crate) picture: Option<usize>,
}

/// Where a picture landed among the entity images and its size in pixels.
pub(crate) type PictureSlot = (usize, u32, u32);

/// Builds `special`'s geometry for an item with `data`; `picture` makes (or finds) a
/// picture. `Err` names why nothing is drawn.
pub(crate) fn build(
    stack: &AssetStack,
    special: &SpecialModel,
    data: &ItemBlockData,
    skins: &Skins,
    picture: &mut dyn FnMut(&PictureKey) -> Option<PictureSlot>,
) -> Result<SpecialGeometry, String> {
    let field = |k: &str| special.fields.get(k).map(String::as_str);
    let plain = |model: BakedModel, vanilla: Mat4| SpecialGeometry {
        model,
        vanilla,
        picture: None,
    };
    let texture_in = |folder: &str, default: &str| -> Result<ResourceLocation, String> {
        let name = field("texture").unwrap_or(default);
        let loc = ResourceLocation::parse(name).map_err(|e| e.to_string())?;
        Ok(location(&format!(
            "{}:entity/{folder}/{}",
            loc.namespace(),
            loc.path()
        )))
    };
    Ok(match special.kind.as_str() {
        "chest" => plain(
            special::chest(ChestHalf::Single, "south", &texture_in("chest", "normal")?),
            Mat4::IDENTITY,
        ),
        "shulker_box" => plain(
            special::shulker_box("up", &texture_in("shulker", "shulker")?),
            Mat4::from_translation(Vec3::new(0.5, 1.4995, 0.5))
                * Mat4::from_quat(Quat::from_rotation_x(PI))
                * Mat4::from_scale(Vec3::splat(0.9995)),
        ),
        "conduit" => plain(special::conduit(), Mat4::from_translation(Vec3::splat(0.5))),
        "trident" => plain(trident(), flip()),
        "shield" => shield(data, picture)?,
        "decorated_pot" => plain(pot(stack, data), Mat4::IDENTITY),
        "copper_golem_statue" => {
            let tex = field("texture").ok_or("no `texture`")?;
            let loc = ResourceLocation::parse(tex).map_err(|e| e.to_string())?;
            let path = loc.path();
            let path = path.strip_prefix("textures/").unwrap_or(path);
            let path = path.strip_suffix(".png").unwrap_or(path);
            plain(
                statue_item(
                    field("pose").unwrap_or("standing"),
                    &location(&format!("{}:{path}", loc.namespace())),
                ),
                Mat4::from_translation(Vec3::new(0.5, 1.5, 0.5)) * flip(),
            )
        }
        "banner" => {
            let color = field("color")
                .and_then(DyeColor::from_name)
                .ok_or("no banner `color`")?;
            let key = PictureKey::Banner(color, data.banner_patterns.clone());
            let (index, _, _) = picture(&key).ok_or("no banner texture")?;
            let mut quads = Vec::new();
            for bx in banner_boxes(false) {
                picture_faces(&mut quads, &bx, |p| p, Vec2::splat(64.0));
            }
            SpecialGeometry {
                model: BakedModel {
                    quads,
                    ambient_occlusion: true,
                },
                vanilla: Mat4::from_translation(Vec3::new(0.5, 0.0, 0.5))
                    * Mat4::from_scale(Vec3::new(2.0, -2.0, -2.0) / 3.0),
                picture: Some(index),
            }
        }
        "head" | "player_head" => {
            let (kind, sources) = if special.kind == "player_head" {
                (
                    HeadKind::Player,
                    player_head_sources(data.profile.as_ref(), skins),
                )
            } else {
                let kind_name = field("kind").ok_or("no head `kind`")?;
                let kind =
                    head_kind(kind_name).ok_or_else(|| format!("head kind `{kind_name}`"))?;
                let texture = match field("texture") {
                    Some(t) => Some(t.to_owned()),
                    None => kind.texture().map(str::to_owned),
                };
                let sources = match texture {
                    Some(t) => vec![HeadSource::Asset(t)],
                    None => player_head_sources(data.profile.as_ref(), skins),
                };
                (kind, sources)
            };
            let (index, w, h) = sources
                .iter()
                .find_map(|s| picture(&PictureKey::Head(s.clone())))
                .ok_or("no head texture")?;
            let size = head_texture_size(kind, w, h);
            let quads = head_faces(kind)
                .into_iter()
                .map(|(corners, texels)| quad(corners, texels.map(|t| t / size), None))
                .collect();
            SpecialGeometry {
                model: BakedModel {
                    quads,
                    ambient_occlusion: true,
                },
                vanilla: Mat4::from_translation(Vec3::new(0.5, 0.0, 0.5))
                    * Mat4::from_quat(Quat::from_rotation_x(PI)),
                picture: Some(index),
            }
        }
        other => return Err(format!("special renderer `{other}` is not drawn")),
    })
}

/// The flip `S(1, −1, −1)` the vanilla shield, trident and statue definitions apply.
fn flip() -> Mat4 {
    Mat4::from_scale(Vec3::new(1.0, -1.0, -1.0))
}

/// A head kind by the `kind` field of a `head` renderer.
fn head_kind(name: &str) -> Option<HeadKind> {
    let block = match name {
        "skeleton" | "wither_skeleton" => format!("{name}_skull"),
        _ => format!("{name}_head"),
    };
    HeadKind::of(&block).map(|(k, _)| k)
}

/// Adds the faces of `bx`, placed by `place`, as picture quads (texels over `tex_size`).
fn picture_faces(
    quads: &mut Vec<aktis_assets::BakedQuad>,
    bx: &Cuboid,
    place: impl Fn(Vec3) -> Vec3,
    tex_size: Vec2,
) {
    for (corners, texels) in bx.faces() {
        quads.push(quad(
            corners.map(&place),
            texels.map(|t| t / tex_size),
            None,
        ));
    }
}

/// The game's trident model (y-down model px, the prongs up at −Y): a 1×25×1 pole, a 3×2×1
/// base under three 1×4×1 prongs, in the 32×32 trident texture; flipped by [`flip`].
fn trident() -> BakedModel {
    let b = |from: [f32; 3], size: [f32; 3], tex: (f32, f32)| {
        Cuboid::model(Vec3::from(from), Vec3::from(size), 0.0, tex)
    };
    let parts = [ModelPart {
        boxes: vec![
            b([-0.5, 2.0, -0.5], [1.0, 25.0, 1.0], (0.0, 6.0)),
            b([-1.5, 0.0, -0.5], [3.0, 2.0, 1.0], (4.0, 0.0)),
            b([-2.5, -3.0, -0.5], [1.0, 4.0, 1.0], (4.0, 3.0)),
            b([-0.5, -4.0, -0.5], [1.0, 4.0, 1.0], (0.0, 0.0)),
            b([1.5, -3.0, -0.5], [1.0, 4.0, 1.0], (4.0, 3.0)).mirrored(),
        ],
        pose: Affine3A::IDENTITY,
    }];
    model(
        &parts,
        Affine3A::from_scale(Vec3::new(1.0, -1.0, -1.0)),
        &location("minecraft:entity/trident/trident"),
        Vec2::splat(32.0),
    )
}

/// The game's shield model (y-down model px): a 12×22×1 plate and a 2×6×6 handle behind
/// it, in the 64×64 shield texture; flipped by [`flip`].
fn shield_parts() -> [ModelPart; 1] {
    let b = |from: [f32; 3], size: [f32; 3], tex: (f32, f32)| {
        Cuboid::model(Vec3::from(from), Vec3::from(size), 0.0, tex)
    };
    [ModelPart {
        boxes: vec![
            b([-6.0, -11.0, -2.0], [12.0, 22.0, 1.0], (0.0, 0.0)),
            b([-1.0, -3.0, -1.0], [2.0, 6.0, 6.0], (26.0, 0.0)),
        ],
        pose: Affine3A::IDENTITY,
    }]
}

/// A plain shield (`shield_base_nopattern`), or one with a base colour or banner layers
/// (`shield_base` under the layers, as a picture).
fn shield(
    data: &ItemBlockData,
    picture: &mut dyn FnMut(&PictureKey) -> Option<PictureSlot>,
) -> Result<SpecialGeometry, String> {
    let block = Affine3A::from_scale(Vec3::new(1.0, -1.0, -1.0));
    let patterned = data.base_color.is_some() || !data.banner_patterns.is_empty();
    let key = PictureKey::Shield(data.base_color, data.banner_patterns.clone());
    if patterned && let Some((index, _, _)) = picture(&key) {
        let mut m = model(
            &shield_parts(),
            block,
            &location("minecraft:entity/shield/shield_base"),
            Vec2::splat(64.0),
        );
        for q in &mut m.quads {
            q.texture = None;
        }
        return Ok(SpecialGeometry {
            model: m,
            vanilla: flip(),
            picture: Some(index),
        });
    }
    Ok(SpecialGeometry {
        model: model(
            &shield_parts(),
            block,
            &location("minecraft:entity/shield/shield_base_nopattern"),
            Vec2::splat(64.0),
        ),
        vanilla: flip(),
        picture: None,
    })
}

/// The decorated pot with the item's sherds (bricks without), front to the south.
fn pot(stack: &AssetStack, data: &ItemBlockData) -> BakedModel {
    let plain: [String; 4] = std::array::from_fn(|_| "minecraft:brick".to_owned());
    let sherds = data.pot_sherds.as_ref().unwrap_or(&plain);
    let textures: [ResourceLocation; 5] = std::array::from_fn(|i| match i {
        0 => location(POT_BASE),
        _ => location(&pot_side_texture(stack, &sherds[i - 1])),
    });
    let quads = pot_faces(0.0)
        .into_iter()
        .map(|(tex, size, corners, texels)| {
            quad(
                corners,
                texels.map(|t| t / size),
                Some(textures[tex].clone()),
            )
        })
        .collect();
    BakedModel {
        quads,
        ambient_occlusion: true,
    }
}

/// Draws the picture `key` names; `None` if its textures can't be read (logged).
pub(crate) fn draw_picture(
    stack: &AssetStack,
    skins: &Skins,
    key: &PictureKey,
) -> Option<RgbaImage> {
    match key {
        PictureKey::Banner(color, layers) => {
            let base = banner_base(stack)
                .map_err(|e| log::warn!("banner texture: {e}; banner items are not drawn"))
                .ok()?;
            Some(layered(
                stack,
                &base,
                Some(*color),
                layers,
                banner_pattern_texture,
            ))
        }
        PictureKey::Shield(color, layers) => {
            let base = read_image(stack, &location("minecraft:entity/shield/shield_base"))
                .map_err(|e| log::warn!("shield texture: {e}; drawn without its pattern"))
                .ok()?;
            let color = color.unwrap_or(DyeColor::White);
            Some(layered(
                stack,
                &base,
                Some(color),
                layers,
                shield_pattern_texture,
            ))
        }
        PictureKey::Head(HeadSource::Skin(hash)) => skins.image(hash).cloned(),
        PictureKey::Head(HeadSource::Asset(id)) => ResourceLocation::parse(id)
            .ok()
            .and_then(|loc| read_image(stack, &loc).ok()),
    }
}

/// `base` under the base colour layer and `layers`, their masks found by `texture`.
fn layered(
    stack: &AssetStack,
    base: &RgbaImage,
    color: Option<DyeColor>,
    layers: &[BannerLayer],
    texture: fn(&AssetStack, &str) -> Result<ResourceLocation, aktis_assets::AssetError>,
) -> RgbaImage {
    let mask = |id: &str| {
        texture(stack, id)
            .and_then(|loc| read_image(stack, &loc))
            .map_err(|e| log::warn!("pattern {id}: {e}; layer left out"))
            .ok()
    };
    let mut masks: Vec<(RgbaImage, [u8; 3])> = Vec::new();
    if let Some(c) = color
        && let Some(m) = mask(BASE_PATTERN)
    {
        masks.push((m, c.texture_rgb()));
    }
    for l in layers {
        if let Some(m) = mask(&l.pattern) {
            masks.push((m, l.color.texture_rgb()));
        }
    }
    let refs: Vec<(&RgbaImage, [u8; 3])> = masks.iter().map(|(m, c)| (m, *c)).collect();
    compose_banner(base, &refs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn special(kind: &str, fields: &[(&str, &str)]) -> SpecialModel {
        SpecialModel {
            kind: kind.into(),
            fields: fields
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect::<BTreeMap<_, _>>(),
            base: None,
        }
    }

    fn bounds(m: &BakedModel, t: Mat4) -> (Vec3, Vec3) {
        m.quads.iter().flat_map(|q| q.positions).fold(
            (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
            |(lo, hi), p| {
                let p = t.transform_point3(p);
                (lo.min(p), hi.max(p))
            },
        )
    }

    fn build_plain(s: &SpecialModel) -> SpecialGeometry {
        let stack = AssetStack::new();
        build(
            &stack,
            s,
            &ItemBlockData::default(),
            &Skins::default(),
            &mut |_| Some((7, 64, 64)),
        )
        .unwrap()
    }

    #[test]
    fn chest_item_matches_the_chest_block_facing_south() {
        let g = build_plain(&special("chest", &[("texture", "minecraft:christmas")]));
        let block = special::chest(
            ChestHalf::Single,
            "south",
            &location("minecraft:entity/chest/christmas"),
        );
        assert_eq!(g.model, block);
        assert_eq!(g.vanilla, Mat4::IDENTITY);
    }

    #[test]
    fn heads_and_banners_are_pictures_placed_as_the_blocks() {
        let head = build_plain(&special("head", &[("kind", "wither_skeleton")]));
        assert_eq!(head.picture, Some(7));
        let (lo, hi) = bounds(&head.model, Mat4::IDENTITY);
        // An 8 px cube on the floor, centred.
        assert!(lo.abs_diff_eq(Vec3::new(0.25, 0.0, 0.25), 1e-5), "{lo}");
        assert!(hi.abs_diff_eq(Vec3::new(0.75, 0.5, 0.75), 1e-5), "{hi}");
        assert!(head.model.quads.iter().all(|q| q.texture.is_none()));
        let banner = build_plain(&special("banner", &[("color", "red")]));
        let (_, hi) = bounds(&banner.model, Mat4::IDENTITY);
        assert!((hi.y - 44.0 / 24.0).abs() < 1e-4, "{hi}");
        assert!(build_plain_err(&special("banner", &[])).contains("color"));
    }

    fn build_plain_err(s: &SpecialModel) -> String {
        let stack = AssetStack::new();
        build(
            &stack,
            s,
            &ItemBlockData::default(),
            &Skins::default(),
            &mut |_| None,
        )
        .unwrap_err()
    }

    #[test]
    fn shields_and_tridents_are_centred_on_the_item_origin() {
        // Their renderers draw about the origin; the item's display transforms (which move
        // the model by −½ first) are made for that.
        let shield = build_plain(&special("shield", &[]));
        let (lo, hi) = bounds(&shield.model, Mat4::IDENTITY);
        assert!(
            lo.abs_diff_eq(Vec3::new(-6.0, -11.0, -5.0) / 16.0, 1e-5),
            "{lo}"
        );
        assert!(
            hi.abs_diff_eq(Vec3::new(6.0, 11.0, 2.0) / 16.0, 1e-5),
            "{hi}"
        );
        assert_eq!(
            shield.picture, None,
            "plain shields use the no-pattern texture"
        );
        let patterned = ItemBlockData {
            base_color: Some(DyeColor::Red),
            ..ItemBlockData::default()
        };
        let stack = AssetStack::new();
        let g = build(
            &stack,
            &special("shield", &[]),
            &patterned,
            &Skins::default(),
            &mut |_| Some((3, 64, 64)),
        )
        .unwrap();
        assert_eq!(g.picture, Some(3));
        let trident = build_plain(&special("trident", &[]));
        let (lo, hi) = bounds(&trident.model, Mat4::IDENTITY);
        assert!((lo.y + 27.0 / 16.0).abs() < 1e-5 && (hi.y - 4.0 / 16.0).abs() < 1e-5);
    }

    #[test]
    fn vanilla_transforms_undo_to_the_renderers_space() {
        // The statue: upside down in the item's space, the renderer's own output (y up,
        // feet at 0) under the vanilla transform's inverse.
        let g = build_plain(&special(
            "copper_golem_statue",
            &[
                ("pose", "star"),
                (
                    "texture",
                    "minecraft:textures/entity/copper_golem/copper_golem_weathered.png",
                ),
            ],
        ));
        assert!(g.model.quads.iter().all(|q| {
            q.texture.as_ref().map(ToString::to_string).as_deref()
                == Some("minecraft:entity/copper_golem/copper_golem_weathered")
        }));
        let (lo, hi) = bounds(&g.model, g.vanilla.inverse());
        assert!(lo.y.abs() < 0.05 && (hi.y - 1.5).abs() < 0.01, "{lo} {hi}");
        assert!(build_plain_err(&special("bed", &[])).contains("bed"));
    }
}
