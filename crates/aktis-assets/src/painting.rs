//! Painting variants: `data/<ns>/painting_variant/<id>.json` in the client jar (a data-pack
//! registry since 1.21). The save's own datapacks and inline variants are read by
//! `aktis-world` with [`PaintingVariant::parse`] and [`PaintingVariant::from_parts`] (M17).

use serde_json::Value;

use crate::{AssetError, AssetStack, ResourceLocation};

/// One painting variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaintingVariant {
    /// Width in blocks (1–16).
    pub width: u32,
    /// Height in blocks (1–16).
    pub height: u32,
    /// Texture of the front: `asset_id` under `textures/painting/`.
    pub texture: ResourceLocation,
}

impl PaintingVariant {
    /// The back and edges of every painting (`minecraft:painting/back`).
    pub fn back_texture() -> ResourceLocation {
        ResourceLocation::parse("minecraft:painting/back").expect("valid location")
    }

    /// Loads variant `id` from the stack (any source with a `data/` folder, usually the jar).
    pub fn load(stack: &AssetStack, id: &ResourceLocation) -> Result<Self, AssetError> {
        let path = format!(
            "data/{}/painting_variant/{}.json",
            id.namespace(),
            id.path()
        );
        let bytes = stack.read(&path).map_err(|e| match e {
            AssetError::FileNotFound(_) => AssetError::NotFound(id.clone()),
            e => e,
        })?;
        Self::parse(&path, &bytes)
    }

    /// Parses a variant file; `name` is used in errors.
    pub fn parse(name: &str, json: &[u8]) -> Result<Self, AssetError> {
        let json = json.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(json);
        let v: Value =
            serde_json::from_slice(json).map_err(|e| AssetError::Json(name.into(), e))?;
        let invalid = |reason: String| AssetError::InvalidAsset {
            name: name.to_owned(),
            reason,
        };
        let size = |k: &str| v.get(k).and_then(Value::as_i64).unwrap_or(0);
        let asset = v
            .get("asset_id")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("no `asset_id`".into()))?;
        Self::from_parts(asset, size("width"), size("height")).map_err(invalid)
    }

    /// A variant from its parts, as an inline variant in a save gives them: `asset_id`
    /// (texture under `textures/painting/`) and the size in blocks (1–16 each).
    pub fn from_parts(asset_id: &str, width: i64, height: i64) -> Result<Self, String> {
        let size = |n: i64, k: &str| {
            u32::try_from(n)
                .ok()
                .filter(|n| (1..=16).contains(n))
                .ok_or_else(|| format!("`{k}` must be 1–16"))
        };
        let asset = ResourceLocation::parse(asset_id).map_err(|e| e.to_string())?;
        let texture =
            ResourceLocation::parse(&format!("{}:painting/{}", asset.namespace(), asset.path()))
                .map_err(|e| e.to_string())?;
        Ok(Self {
            width: size(width, "width")?,
            height: size(height, "height")?,
            texture,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_variants() {
        let v = PaintingVariant::parse(
            "t",
            br#"{"asset_id": "minecraft:changing", "width": 4, "height": 2,
                 "title": {"translate": "x"}, "author": {"translate": "y"}}"#,
        )
        .unwrap();
        assert_eq!((v.width, v.height), (4, 2));
        assert_eq!(v.texture.to_string(), "minecraft:painting/changing");
        let m =
            PaintingVariant::parse("t", br#"{"asset_id": "pack:art", "width": 1, "height": 3}"#)
                .unwrap();
        assert_eq!(m.texture.to_string(), "pack:painting/art");
        for bad in [
            r#"{"width": 1, "height": 1}"#,
            r#"{"asset_id": "a", "width": 0, "height": 1}"#,
            r#"{"asset_id": "a", "width": 1, "height": 17}"#,
            r#"{"asset_id": "Bad Id", "width": 1, "height": 1}"#,
        ] {
            assert!(
                matches!(
                    PaintingVariant::parse("t", bad.as_bytes()),
                    Err(AssetError::InvalidAsset { .. })
                ),
                "{bad}"
            );
        }
        let inline = PaintingVariant::from_parts("pack:wide", 3, 1).unwrap();
        assert_eq!(
            (inline.width, inline.texture.to_string()),
            (3, "pack:painting/wide".to_owned())
        );
        assert!(PaintingVariant::from_parts("pack:wide", 3, 0).is_err());
        assert_eq!(
            PaintingVariant::back_texture().to_string(),
            "minecraft:painting/back"
        );
    }
}
