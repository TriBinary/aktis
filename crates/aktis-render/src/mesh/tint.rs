//! Fixed tint colours for M1 (no biomes yet): plains grass/foliage/water and a few blocks with
//! their own colour. Values are the commonly documented in-game colours.

use std::collections::BTreeMap;

/// Plains grass colour.
pub const GRASS: [u8; 3] = [0x91, 0xBD, 0x59];
/// Plains foliage colour.
pub const FOLIAGE: [u8; 3] = [0x77, 0xAB, 0x2F];
/// Plains water colour.
pub const WATER: [u8; 3] = [0x3F, 0x76, 0xE4];

/// Tint for a block's tinted faces (`tintindex` ≥ 0).
pub fn tint_color(name: &str, props: &BTreeMap<String, String>) -> [u8; 3] {
    let id = name.strip_prefix("minecraft:").unwrap_or(name);
    let prop = |k: &str| props.get(k).and_then(|v| v.parse::<u8>().ok()).unwrap_or(0);
    match id {
        "birch_leaves" => [0x80, 0xA7, 0x55],
        "spruce_leaves" => [0x61, 0x99, 0x61],
        "oak_leaves" | "jungle_leaves" | "acacia_leaves" | "dark_oak_leaves"
        | "mangrove_leaves" | "vine" => FOLIAGE,
        "water" | "water_cauldron" | "bubble_column" => WATER,
        "lily_pad" => [0x20, 0x80, 0x30],
        "redstone_wire" => {
            // Dark red when unpowered, bright red at power 15.
            let p = f32::from(prop("power").min(15)) / 15.0;
            [(77.0 + 178.0 * p) as u8, (p * p * 40.0) as u8, 0]
        }
        "melon_stem" | "pumpkin_stem" => {
            // Green when young, yellowish when fully grown (age 0..7).
            let a = prop("age").min(7);
            [a * 32, 255 - a * 8, a * 4]
        }
        "attached_melon_stem" | "attached_pumpkin_stem" => [0xE0, 0xC7, 0x1C],
        _ if id.ends_with("_leaves") => FOLIAGE,
        // Grass-like blocks (grass_block, short_grass, fern, sugar_cane, …) and anything
        // else tinted.
        _ => GRASS,
    }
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
        let powered = BTreeMap::from([("power".to_owned(), "15".to_owned())]);
        assert_eq!(tint_color("minecraft:redstone_wire", &powered)[0], 255);
        assert_eq!(tint_color("minecraft:redstone_wire", &none)[0], 77);
    }
}
