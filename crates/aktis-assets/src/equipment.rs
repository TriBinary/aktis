//! Equipment assets (M17): how worn armour is drawn. `assets/<ns>/equipment/<id>.json`
//! (1.21.2+) lists texture layers per layer type (`humanoid`, `humanoid_leggings`, …); each
//! layer's texture is `textures/entity/equipment/<type>/<path>.png`. Older jars have no
//! equipment files: armour uses `textures/models/armor/<material>_layer_1|2.png`.

use std::collections::HashMap;

use serde_json::Value;

use crate::{AssetError, AssetStack, ResourceLocation};

/// One texture layer of an equipment asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EquipmentLayer {
    /// The texture.
    pub texture: ResourceLocation,
    /// Dyeable: tinted with the item's `dyed_color`, else this colour (`color_when_undyed`;
    /// `None` = untinted when undyed).
    pub dyeable: Option<Option<[u8; 3]>>,
}

impl EquipmentLayer {
    /// The tint for an item with `dyed_color` `dye`.
    pub fn tint(&self, dye: Option<[u8; 3]>) -> [u8; 3] {
        match self.dyeable {
            Some(undyed) => dye.or(undyed).unwrap_or([255; 3]),
            None => [255; 3],
        }
    }
}

/// An equipment asset: texture layers per layer type.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EquipmentAsset {
    layers: HashMap<String, Vec<EquipmentLayer>>,
}

/// The armour slot a piece goes on, with the layer type it is drawn with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArmorSlot {
    /// Helmet: head and hat, layer type `humanoid`.
    Head,
    /// Chestplate: body and arms, `humanoid`.
    Chest,
    /// Leggings: body and legs, `humanoid_leggings`.
    Legs,
    /// Boots: legs, `humanoid`.
    Feet,
}

impl ArmorSlot {
    /// The equipment layer type of this slot.
    pub fn layer_type(self) -> &'static str {
        match self {
            Self::Legs => "humanoid_leggings",
            _ => "humanoid",
        }
    }
}

impl EquipmentAsset {
    /// Loads asset `id` (e.g. `minecraft:iron`). For jars without equipment files, a
    /// vanilla material name falls back to the old armour textures.
    pub fn load(stack: &AssetStack, id: &ResourceLocation) -> Result<Self, AssetError> {
        let path = format!("assets/{}/equipment/{}.json", id.namespace(), id.path());
        match stack.read(&path) {
            Ok(bytes) => Self::parse(&path, &bytes),
            Err(AssetError::FileNotFound(_)) if id.namespace() == "minecraft" => {
                Ok(Self::legacy(id.path()))
            }
            Err(AssetError::FileNotFound(_)) => Err(AssetError::NotFound(id.clone())),
            Err(e) => Err(e),
        }
    }

    /// Parses an equipment file; `name` is used in errors.
    pub fn parse(name: &str, json: &[u8]) -> Result<Self, AssetError> {
        let json = json.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(json);
        let v: Value =
            serde_json::from_slice(json).map_err(|e| AssetError::Json(name.into(), e))?;
        let mut layers = HashMap::new();
        let Some(map) = v.get("layers").and_then(Value::as_object) else {
            return Ok(Self { layers });
        };
        for (kind, list) in map {
            let mut out = Vec::new();
            for layer in list.as_array().into_iter().flatten() {
                let Some(tex) = layer.get("texture").and_then(Value::as_str) else {
                    continue;
                };
                let Ok(loc) = ResourceLocation::parse(tex) else {
                    log::warn!("{name}: bad texture `{tex}`");
                    continue;
                };
                let Ok(texture) = ResourceLocation::parse(&format!(
                    "{}:entity/equipment/{kind}/{}",
                    loc.namespace(),
                    loc.path()
                )) else {
                    continue;
                };
                let dyeable = layer.get("dyeable").map(|d| {
                    d.get("color_when_undyed").and_then(Value::as_i64).map(|c| {
                        let c = c as u32;
                        [(c >> 16) as u8, (c >> 8) as u8, c as u8]
                    })
                });
                out.push(EquipmentLayer { texture, dyeable });
            }
            layers.insert(kind.clone(), out);
        }
        Ok(Self { layers })
    }

    /// The old armour textures of a material (`models/armor/<m>_layer_1`, `_layer_2` for
    /// leggings; leather dyed with its overlay).
    fn legacy(material: &str) -> Self {
        let tex = |s: &str| ResourceLocation::parse(&format!("minecraft:models/armor/{s}")).ok();
        let mut layers = HashMap::new();
        for (kind, n) in [("humanoid", 1), ("humanoid_leggings", 2)] {
            let base = format!("{material}_layer_{n}");
            let mut list = Vec::new();
            if let Some(texture) = tex(&base) {
                let dyeable = (material == "leather").then_some(Some([0xA0, 0x65, 0x40]));
                list.push(EquipmentLayer { texture, dyeable });
            }
            if material == "leather"
                && let Some(texture) = tex(&format!("{base}_overlay"))
            {
                list.push(EquipmentLayer {
                    texture,
                    dyeable: None,
                });
            }
            layers.insert(kind.to_owned(), list);
        }
        Self { layers }
    }

    /// The layers of `kind` (e.g. `humanoid`), bottom first; empty if the asset has none.
    pub fn layers(&self, kind: &str) -> &[EquipmentLayer] {
        self.layers.get(kind).map_or(&[], Vec::as_slice)
    }
}

/// The equipment asset a worn item uses: its `equippable` asset (from its components), else
/// the vanilla armour material its id names (`iron_helmet` → `minecraft:iron`, `golden_…` →
/// `gold`, `turtle_helmet` → `turtle_scute`). `None` for items that aren't armour.
pub fn armor_asset(item_id: &str, equippable: Option<&str>) -> Option<String> {
    if let Some(a) = equippable {
        return Some(a.to_owned());
    }
    let short = item_id.strip_prefix("minecraft:")?;
    if short == "turtle_helmet" {
        return Some("minecraft:turtle_scute".to_owned());
    }
    let material = ["_helmet", "_chestplate", "_leggings", "_boots"]
        .iter()
        .find_map(|s| short.strip_suffix(s))?;
    let material = match material {
        "golden" => "gold",
        m @ ("leather" | "chainmail" | "iron" | "diamond" | "netherite" | "copper") => m,
        _ => return None,
    };
    Some(format!("minecraft:{material}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_layers_and_dye() {
        let a = EquipmentAsset::parse(
            "t",
            br#"{"layers": {
                "humanoid": [{"texture": "minecraft:leather", "dyeable": {"color_when_undyed": -6265536}},
                             {"texture": "minecraft:leather_overlay"}],
                "humanoid_leggings": [{"texture": "pack:cloth", "dyeable": {}}]
            }}"#,
        )
        .unwrap();
        let h = a.layers("humanoid");
        assert_eq!(h.len(), 2);
        assert_eq!(
            h[0].texture.to_string(),
            "minecraft:entity/equipment/humanoid/leather"
        );
        assert_eq!(h[0].tint(None), [0xA0, 0x65, 0x40]);
        assert_eq!(h[0].tint(Some([1, 2, 3])), [1, 2, 3]);
        assert_eq!(h[1].tint(Some([1, 2, 3])), [255; 3]);
        let l = a.layers("humanoid_leggings");
        assert_eq!(
            l[0].texture.to_string(),
            "pack:entity/equipment/humanoid_leggings/cloth"
        );
        assert_eq!(l[0].tint(None), [255; 3]);
        assert!(a.layers("wolf_body").is_empty());
    }

    #[test]
    fn legacy_materials_and_armor_ids() {
        let a = EquipmentAsset::legacy("leather");
        let h = a.layers("humanoid");
        assert_eq!(
            h[0].texture.to_string(),
            "minecraft:models/armor/leather_layer_1"
        );
        assert_eq!(
            h[1].texture.to_string(),
            "minecraft:models/armor/leather_layer_1_overlay"
        );
        assert_eq!(
            a.layers("humanoid_leggings")[0].texture.to_string(),
            "minecraft:models/armor/leather_layer_2"
        );
        assert_eq!(
            armor_asset("minecraft:golden_boots", None).as_deref(),
            Some("minecraft:gold")
        );
        assert_eq!(
            armor_asset("minecraft:turtle_helmet", None).as_deref(),
            Some("minecraft:turtle_scute")
        );
        assert_eq!(
            armor_asset("minecraft:carved_pumpkin", Some("pack:x")).as_deref(),
            Some("pack:x")
        );
        assert_eq!(armor_asset("minecraft:carved_pumpkin", None), None);
        assert_eq!(armor_asset("minecraft:wooden_helmet", None), None);
        assert_eq!(ArmorSlot::Legs.layer_type(), "humanoid_leggings");
    }
}
