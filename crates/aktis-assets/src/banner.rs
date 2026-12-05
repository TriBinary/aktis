//! Banner patterns (M16 task 3): the pattern registry (`data/<ns>/banner_pattern/<id>.json`
//! in the jar) and composing a banner's texture from its layers.
//!
//! Every banner shares one 64×64 texture layout (`entity/banner/banner_base`: the cloth, the
//! pole and the bar, unwrapped as boxes). Each pattern is a mask in the same layout (white
//! with alpha) that the game draws tinted with the layer's dye colour, over the cloth: first
//! the `base` pattern in the banner's own colour, then each layer from the bottom up.

use serde_json::Value;

use crate::texture::{RgbaImage, read_image};
use crate::{AssetError, AssetStack, ResourceLocation};

/// The banner texture all designs start from.
pub const BANNER_BASE: &str = "minecraft:entity/banner/banner_base";

/// The pattern that gives a banner its own colour (`minecraft:base`).
pub const BASE_PATTERN: &str = "minecraft:base";

/// The texture of pattern `id`: its `asset_id` from the registry, under
/// `textures/entity/banner/`. An id the registry doesn't know is taken as an asset id itself
/// (inline patterns store theirs); `NotFound` if neither has a texture.
pub fn banner_pattern_texture(
    stack: &AssetStack,
    id: &str,
) -> Result<ResourceLocation, AssetError> {
    pattern_texture(stack, id, "banner")
}

/// The shield texture of pattern `id` (as [`banner_pattern_texture`], under
/// `textures/entity/shield/`).
pub fn shield_pattern_texture(
    stack: &AssetStack,
    id: &str,
) -> Result<ResourceLocation, AssetError> {
    pattern_texture(stack, id, "shield")
}

fn pattern_texture(
    stack: &AssetStack,
    id: &str,
    folder: &str,
) -> Result<ResourceLocation, AssetError> {
    let loc = ResourceLocation::parse(id).map_err(|e| AssetError::InvalidAsset {
        name: id.to_owned(),
        reason: e.to_string(),
    })?;
    let path = format!(
        "data/{}/banner_pattern/{}.json",
        loc.namespace(),
        loc.path()
    );
    let asset = match stack.read(&path) {
        Ok(bytes) => {
            let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
            let v: Value = serde_json::from_slice(bytes)
                .map_err(|e| AssetError::Json(path.clone().into(), e))?;
            let asset = v.get("asset_id").and_then(Value::as_str).ok_or_else(|| {
                AssetError::InvalidAsset {
                    name: path.clone(),
                    reason: "no `asset_id`".into(),
                }
            })?;
            ResourceLocation::parse(asset).map_err(|e| AssetError::InvalidAsset {
                name: path.clone(),
                reason: e.to_string(),
            })?
        }
        Err(AssetError::FileNotFound(_)) => loc.clone(),
        Err(e) => return Err(e),
    };
    let texture = ResourceLocation::parse(&format!(
        "{}:entity/{folder}/{}",
        asset.namespace(),
        asset.path()
    ))
    .expect("valid location");
    if stack.contains(&texture.asset_path("textures", "png")) {
        Ok(texture)
    } else {
        Err(AssetError::NotFound(loc))
    }
}

/// Loads the base texture ([`BANNER_BASE`]).
pub fn banner_base(stack: &AssetStack) -> Result<RgbaImage, AssetError> {
    read_image(stack, &ResourceLocation::parse(BANNER_BASE).expect("valid"))
}

/// Draws each `(mask, colour)` layer over `base`, in order: the mask's colour times the
/// layer's colour, with the mask's alpha. Masks of another size are scaled nearest to the
/// base's size.
pub fn compose_banner(base: &RgbaImage, layers: &[(&RgbaImage, [u8; 3])]) -> RgbaImage {
    let mut out = base.clone();
    for (mask, color) in layers {
        for y in 0..base.height {
            let my = u64::from(y) * u64::from(mask.height) / u64::from(base.height.max(1));
            for x in 0..base.width {
                let mx = u64::from(x) * u64::from(mask.width) / u64::from(base.width.max(1));
                let m = mask.pixel(mx as i64, my as i64);
                if m[3] == 0 {
                    continue;
                }
                let tint = |c: usize| ((u16::from(m[c]) * u16::from(color[c]) + 127) / 255) as u8;
                out.blend(
                    i64::from(x),
                    i64::from(y),
                    [tint(0), tint(1), tint(2), m[3]],
                );
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AssetSource;

    #[test]
    fn layers_draw_in_order_with_their_colours() {
        let mut base = RgbaImage::new(4, 1);
        for x in 0..4 {
            base.set(x, 0, [200, 200, 200, 255]);
        }
        base.set(3, 0, [0; 4]); // outside the cloth
        let mut full = RgbaImage::new(4, 1);
        let mut left = RgbaImage::new(2, 1); // half resolution: scaled up
        for x in 0..4 {
            full.set(x, 0, [255; 4]);
        }
        left.set(0, 0, [255, 255, 255, 255]);
        let out = compose_banner(&base, &[(&full, [255, 0, 0]), (&left, [0, 0, 255])]);
        // Columns 0–1: the second layer on top; column 2: the first layer only.
        assert_eq!(out.pixel(0, 0), [0, 0, 255, 255]);
        assert_eq!(out.pixel(1, 0), [0, 0, 255, 255]);
        assert_eq!(out.pixel(2, 0), [255, 0, 0, 255]);
        // A mask over a transparent texel makes it visible (the game masks the cloth only
        // because its masks are transparent there).
        assert_eq!(out.pixel(3, 0), [255, 0, 0, 255]);
    }

    #[test]
    fn pattern_ids_resolve_through_the_registry() {
        let root = std::env::temp_dir().join(format!("aktis-banner-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |p: &str, data: &[u8]| {
            let p = root.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, data).unwrap();
        };
        write("pack.mcmeta", br#"{"pack":{"description":""}}"#);
        write(
            "data/minecraft/banner_pattern/stripe_top.json",
            br#"{"asset_id":"minecraft:stripe_top","translation_key":"x"}"#,
        );
        write(
            "data/minecraft/banner_pattern/odd.json",
            br#"{"asset_id":"example:wave","translation_key":"x"}"#,
        );
        write(
            "assets/minecraft/textures/entity/banner/stripe_top.png",
            b"png",
        );
        write("assets/example/textures/entity/banner/wave.png", b"png");
        let mut stack = AssetStack::new();
        stack.push(AssetSource::ResourcePack(root.clone())).unwrap();
        let tex = |id: &str| banner_pattern_texture(&stack, id).map(|l| l.to_string());
        assert_eq!(
            tex("minecraft:stripe_top").unwrap(),
            "minecraft:entity/banner/stripe_top"
        );
        assert_eq!(tex("minecraft:odd").unwrap(), "example:entity/banner/wave");
        // An inline pattern's asset id.
        assert_eq!(tex("example:wave").unwrap(), "example:entity/banner/wave");
        assert!(matches!(
            tex("minecraft:nothing"),
            Err(AssetError::NotFound(_))
        ));
        std::fs::remove_dir_all(root).unwrap();
    }
}
