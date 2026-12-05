//! The item components that change how an item looks (M16 task 8): what
//! [`ItemDefinition::select_with`](crate::ItemDefinition::select_with) reads. The world
//! crate fills them from a save's item stacks.

use std::collections::BTreeSet;
use std::hash::{Hash, Hasher};

/// `minecraft:custom_model_data` (1.21.4+): lists read by index from item definitions.
/// Saves from before 1.21.4 store one integer, which is `floats[0]`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CustomModelData {
    /// For `range_dispatch` on `custom_model_data`.
    pub floats: Vec<f32>,
    /// For `condition` on `custom_model_data`.
    pub flags: Vec<bool>,
    /// For `select` on `custom_model_data`.
    pub strings: Vec<String>,
    /// For the `custom_model_data` tint.
    pub colors: Vec<[u8; 3]>,
}

/// The components of an item stack that Aktis draws with. Missing ones are `None` or
/// empty; [`ItemComponents::default`] is a plain item.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ItemComponents {
    /// `dyed_color` (leather armour, wolf armour…), for the `dye` tint.
    pub dyed_color: Option<[u8; 3]>,
    /// `custom_model_data`.
    pub custom_model_data: CustomModelData,
    /// `map_id` of a filled map.
    pub map_id: Option<i32>,
    /// `map_color` of a filled map, for the `map_color` tint.
    pub map_color: Option<[u8; 3]>,
    /// `item_model`: the item definition to use instead of the item's own.
    pub item_model: Option<String>,
    /// `potion_contents`' `custom_color`, for the `potion` tint.
    pub potion_color: Option<[u8; 3]>,
    /// `equippable`'s `asset_id`: the equipment asset worn armour is drawn with (M17),
    /// e.g. `minecraft:iron`.
    pub equipment_asset: Option<String>,
    /// Every component present, namespaced (`minecraft:dyed_color`), for `has_component`.
    pub present: BTreeSet<String>,
}

impl ItemComponents {
    /// Whether component `name` (namespaced or not) is present.
    pub fn has(&self, name: &str) -> bool {
        if name.contains(':') {
            self.present.contains(name)
        } else {
            self.present.contains(&format!("minecraft:{name}"))
        }
    }
}

// Components key caches; a NaN float just never matches.
impl Eq for ItemComponents {}

impl Hash for ItemComponents {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.dyed_color.hash(state);
        let c = &self.custom_model_data;
        for f in &c.floats {
            // 0.0 and -0.0 are equal, so they hash alike.
            (if *f == 0.0 { 0 } else { f.to_bits() }).hash(state);
        }
        c.flags.hash(state);
        c.strings.hash(state);
        c.colors.hash(state);
        self.map_id.hash(state);
        self.map_color.hash(state);
        self.item_model.hash(state);
        self.potion_color.hash(state);
        self.equipment_asset.hash(state);
        self.present.hash(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_takes_bare_and_namespaced_names() {
        let c = ItemComponents {
            present: BTreeSet::from(["minecraft:dyed_color".to_owned()]),
            ..Default::default()
        };
        assert!(c.has("dyed_color") && c.has("minecraft:dyed_color"));
        assert!(!c.has("map_id") && !c.has("other:dyed_color"));
    }
}
