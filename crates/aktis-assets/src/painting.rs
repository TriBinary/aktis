//! Painting variants: `data/<ns>/painting_variant/<id>.json` in the client jar (a data-pack
//! registry since 1.21). Datapacks in the save folder aren't read.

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
        let size = |k: &str| {
            v.get(k)
                .and_then(Value::as_u64)
                .filter(|n| (1..=16).contains(n))
                .map(|n| n as u32)
                .ok_or_else(|| invalid(format!("`{k}` must be 1–16")))
        };
        let asset = v
            .get("asset_id")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("no `asset_id`".into()))?;
        let asset = ResourceLocation::parse(asset).map_err(|e| invalid(e.to_string()))?;
        let texture =
            ResourceLocation::parse(&format!("{}:painting/{}", asset.namespace(), asset.path()))
                .map_err(|e| invalid(e.to_string()))?;
        Ok(Self {
            width: size("width")?,
            height: size("height")?,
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
        assert_eq!(
            PaintingVariant::back_texture().to_string(),
            "minecraft:painting/back"
        );
    }
}
