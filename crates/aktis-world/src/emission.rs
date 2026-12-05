//! Block light levels that come from block state, not from models.
//!
//! The game gives many blocks a light level in code (glowstone, torches, lanterns, lit
//! furnaces, candles…); their models carry no `light_emission`. This is Aktis's own table of
//! those levels, written from the publicly documented light levels of Java Edition (not from
//! game code), so the path tracer can make these blocks glow, the preview can draw them
//! bright and structures can be lit (M18 task 4; moved here from `aktis-render` then). The
//! whole model glows at the level (M4 decision; LabPBR emission maps still decide texel by
//! texel in the path tracer). Lava is handled with the fluids.

use std::collections::BTreeMap;

/// Light level 0–15 that `name` (with `props`, missing properties already filled in with
/// their defaults) emits by its block state. 0 for blocks that don't glow or aren't known.
pub fn light_level(name: &str, props: &BTreeMap<String, String>) -> u8 {
    let id = name.strip_prefix("minecraft:").unwrap_or(name);
    let flag = |k: &str| props.get(k).is_some_and(|v| v == "true");
    let number = |k: &str| props.get(k).and_then(|v| v.parse::<u8>().ok());
    let lit = flag("lit");
    let when_lit = |level: u8| if lit { level } else { 0 };

    match id {
        // Always lit.
        "glowstone"
        | "sea_lantern"
        | "shroomlight"
        | "jack_o_lantern"
        | "beacon"
        | "conduit"
        | "lantern"
        | "end_gateway"
        | "end_portal"
        | "fire"
        | "lava_cauldron"
        | "ochre_froglight"
        | "verdant_froglight"
        | "pearlescent_froglight" => 15,
        "end_rod" | "torch" | "wall_torch" | "copper_torch" | "copper_wall_torch" => 14,
        "nether_portal" => 11,
        "soul_torch" | "soul_wall_torch" | "soul_lantern" | "soul_fire" | "crying_obsidian" => 10,
        "glow_lichen" | "enchanting_table" | "ender_chest" => 7,
        "sculk_catalyst" => 6,
        "amethyst_cluster" => 5,
        "large_amethyst_bud" => 4,
        "magma_block" => 3,
        "medium_amethyst_bud" | "firefly_bush" => 2,
        "small_amethyst_bud"
        | "brewing_stand"
        | "brown_mushroom"
        | "dragon_egg"
        | "end_portal_frame"
        | "sculk_sensor"
        | "calibrated_sculk_sensor" => 1,

        // Lit by a property.
        "furnace" | "blast_furnace" | "smoker" => when_lit(13),
        "redstone_lamp" | "campfire" => when_lit(15),
        "soul_campfire" => when_lit(10),
        "redstone_ore" | "deepslate_redstone_ore" => when_lit(9),
        "redstone_torch" | "redstone_wall_torch" => when_lit(7),
        "candle_cake" => when_lit(3),
        _ if id.ends_with("candle_cake") => when_lit(3),
        _ if id == "candle" || id.ends_with("_candle") => {
            // 3 per candle, 1–4 candles.
            when_lit(3 * number("candles").unwrap_or(1).clamp(1, 4))
        }
        "cave_vines" | "cave_vines_plant" => {
            if flag("berries") {
                14
            } else {
                0
            }
        }
        "sea_pickle" => {
            // Only under water: 6, 9, 12, 15 for 1–4 pickles.
            if flag("waterlogged") {
                3 + 3 * number("pickles").unwrap_or(1).clamp(1, 4)
            } else {
                0
            }
        }
        "respawn_anchor" => match number("charges").unwrap_or(0) {
            0 => 0,
            1 => 3,
            2 => 7,
            3 => 11,
            _ => 15,
        },
        "light" => number("level").unwrap_or(15).min(15),
        _ if id.ends_with("copper_lantern") => 15,
        _ if id.ends_with("copper_bulb") => {
            // Oxidation dims a lit bulb (waxed or not).
            let level = if id.contains("oxidized") {
                4
            } else if id.contains("weathered") {
                8
            } else if id.contains("exposed") {
                12
            } else {
                15
            };
            when_lit(level)
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(name: &str, props: &[(&str, &str)]) -> u8 {
        let props = props
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        light_level(&format!("minecraft:{name}"), &props)
    }

    #[test]
    fn always_lit_blocks() {
        for (name, want) in [
            ("glowstone", 15),
            ("sea_lantern", 15),
            ("shroomlight", 15),
            ("lantern", 15),
            ("verdant_froglight", 15),
            ("torch", 14),
            ("wall_torch", 14),
            ("end_rod", 14),
            ("soul_torch", 10),
            ("soul_lantern", 10),
            ("crying_obsidian", 10),
            ("nether_portal", 11),
            ("glow_lichen", 7),
            ("magma_block", 3),
            ("amethyst_cluster", 5),
            ("small_amethyst_bud", 1),
        ] {
            assert_eq!(level(name, &[]), want, "{name}");
        }
        // The namespace is optional; unknown and ordinary blocks are dark.
        assert_eq!(light_level("glowstone", &BTreeMap::new()), 15);
        assert_eq!(level("stone", &[]), 0);
        assert_eq!(level("modded_thing", &[("lit", "true")]), 0);
    }

    #[test]
    fn lit_property_switches_light() {
        for (name, want) in [
            ("furnace", 13),
            ("blast_furnace", 13),
            ("smoker", 13),
            ("redstone_lamp", 15),
            ("campfire", 15),
            ("soul_campfire", 10),
            ("redstone_torch", 7),
            ("redstone_wall_torch", 7),
            ("redstone_ore", 9),
            ("deepslate_redstone_ore", 9),
            ("candle_cake", 3),
            ("red_candle_cake", 3),
            ("copper_bulb", 15),
            ("waxed_exposed_copper_bulb", 12),
            ("weathered_copper_bulb", 8),
            ("waxed_oxidized_copper_bulb", 4),
        ] {
            assert_eq!(level(name, &[("lit", "true")]), want, "{name} lit");
            assert_eq!(level(name, &[("lit", "false")]), 0, "{name} unlit");
            assert_eq!(level(name, &[]), 0, "{name} without the property");
        }
    }

    #[test]
    fn counts_and_levels() {
        for (n, want) in [("1", 3), ("2", 6), ("3", 9), ("4", 12)] {
            assert_eq!(level("candle", &[("candles", n), ("lit", "true")]), want);
            assert_eq!(
                level("cyan_candle", &[("candles", n), ("lit", "true")]),
                want
            );
            assert_eq!(level("candle", &[("candles", n), ("lit", "false")]), 0);
        }
        for (n, want) in [("1", 6), ("2", 9), ("3", 12), ("4", 15)] {
            let wet = [("pickles", n), ("waterlogged", "true")];
            assert_eq!(level("sea_pickle", &wet), want);
            assert_eq!(
                level("sea_pickle", &[("pickles", n), ("waterlogged", "false")]),
                0
            );
        }
        for (c, want) in [("0", 0), ("1", 3), ("2", 7), ("3", 11), ("4", 15)] {
            assert_eq!(level("respawn_anchor", &[("charges", c)]), want);
        }
        assert_eq!(level("light", &[("level", "9")]), 9);
        assert_eq!(level("light", &[]), 15);
        assert_eq!(level("cave_vines", &[("berries", "true")]), 14);
        assert_eq!(level("cave_vines_plant", &[("berries", "false")]), 0);
    }
}
