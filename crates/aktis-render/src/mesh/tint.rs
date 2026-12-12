//! Tints of block faces with a `tintindex`: which biome colour a block takes
//! ([`TintKind`]), and the plains colours used without biome data.
//! Biome colours and blending are in [`super::biome`] (M10).

use std::collections::BTreeMap;

/// Plains grass colour.
pub const GRASS: [u8; 3] = [0x91, 0xBD, 0x59];
/// Plains foliage colour.
pub const FOLIAGE: [u8; 3] = [0x77, 0xAB, 0x2F];
/// Plains water colour.
pub const WATER: [u8; 3] = [0x3F, 0x76, 0xE4];
/// Plains dry-foliage colour (leaf litter), from the 26.3 colormap.
pub const DRY_FOLIAGE: [u8; 3] = [0xA3, 0x75, 0x46];

/// Where a block's tint comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TintKind {
    /// The biome's grass colour (grass blocks, grass, ferns, sugar cane, …).
    #[default]
    Grass,
    /// The biome's foliage colour (most leaves, vines).
    Foliage,
    /// The biome's dry-foliage colour (leaf litter).
    DryFoliage,
    /// The biome's water colour (water, bubble columns, water cauldrons).
    Water,
    /// A colour of its own, whatever the biome (birch and spruce leaves, lily pads,
    /// redstone wire, stems).
    Fixed([u8; 3]),
}

impl TintKind {
    /// The colour in plains (or the fixed colour).
    pub fn plains(self) -> [u8; 3] {
        match self {
            Self::Grass => GRASS,
            Self::Foliage => FOLIAGE,
            Self::DryFoliage => DRY_FOLIAGE,
            Self::Water => WATER,
            Self::Fixed(c) => c,
        }
    }
}

/// Where the tint of a block's tinted faces (`tintindex` ≥ 0) comes from.
pub fn tint_kind(name: &str, props: &BTreeMap<String, String>) -> TintKind {
    let id = name.strip_prefix("minecraft:").unwrap_or(name);
    let prop = |k: &str| props.get(k).and_then(|v| v.parse::<u8>().ok()).unwrap_or(0);
    match id {
        "birch_leaves" => TintKind::Fixed([0x80, 0xA7, 0x55]),
        "spruce_leaves" => TintKind::Fixed([0x61, 0x99, 0x61]),
        "oak_leaves" | "jungle_leaves" | "acacia_leaves" | "dark_oak_leaves"
        | "mangrove_leaves" | "vine" => TintKind::Foliage,
        "leaf_litter" => TintKind::DryFoliage,
        "water" | "water_cauldron" | "bubble_column" => TintKind::Water,
        "lily_pad" => TintKind::Fixed([0x20, 0x80, 0x30]),
        "redstone_wire" => {
            // Dark red when unpowered, bright red at power 15.
            let p = f32::from(prop("power").min(15)) / 15.0;
            TintKind::Fixed([(77.0 + 178.0 * p) as u8, (p * p * 40.0) as u8, 0])
        }
        "melon_stem" | "pumpkin_stem" => {
            // Green when young, yellowish when fully grown (age 0..7).
            let a = prop("age").min(7);
            TintKind::Fixed([a * 32, 255 - a * 8, a * 4])
        }
        "attached_melon_stem" | "attached_pumpkin_stem" => TintKind::Fixed([0xE0, 0xC7, 0x1C]),
        _ if id.ends_with("_leaves") => TintKind::Foliage,
        // Grass-like blocks (grass_block, short_grass, fern, sugar_cane, …) and anything
        // else tinted.
        _ => TintKind::Grass,
    }
}

/// Plains tint for a block's tinted faces (`tintindex` ≥ 0): [`tint_kind`]'s plains colour.
pub fn tint_color(name: &str, props: &BTreeMap<String, String>) -> [u8; 3] {
    tint_kind(name, props).plains()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_tints() {
        let none = BTreeMap::new();
        assert_eq!(tint_color("minecraft:grass_block", &none), GRASS);
        assert_eq!(tint_color("minecraft:oak_leaves", &none), FOLIAGE);
        assert_eq!(tint_color("minecraft:cherry_leaves", &none), FOLIAGE);
        assert_eq!(tint_color("minecraft:water", &none), WATER);
        assert_eq!(
            tint_kind("minecraft:leaf_litter", &none),
            TintKind::DryFoliage
        );
        assert!(matches!(
            tint_kind("minecraft:birch_leaves", &none),
            TintKind::Fixed(_)
        ));
        let powered = BTreeMap::from([("power".to_owned(), "15".to_owned())]);
        assert_eq!(tint_color("minecraft:redstone_wire", &powered)[0], 255);
        assert_eq!(tint_color("minecraft:redstone_wire", &none)[0], 77);
    }
}
