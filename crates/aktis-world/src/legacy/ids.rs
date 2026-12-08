//! Numeric block ids and data values of 1.2–1.12.2 saves (M22 task 8) as today's block
//! states. Handmade from the documented meaning of each id's data bits; no game code or
//! data file was copied.
//!
//! A few states need more than the id and data value:
//!
//! | Needs | Blocks | Done in |
//! |---|---|---|
//! | The block entity | Bed colour, flower-pot plant, skull type and rotation, banner colour | [`super::numeric`] (same chunk) |
//! | Neighbours | Fence, wall, pane and bar connections, stair shape, door halves, tall-plant upper halves, snowy grass, chest pairs, redstone wire | [`super::connect`] (after the load) |
//!
//! Until then those blocks carry the defaults below (red bed, empty pot, skeleton skull,
//! white banner, unconnected, straight, single). Ids that 1.12 doesn't define become
//! `legacy:block_<id>`, which the app shows as an unknown block.

use crate::BlockState;

/// Dye colours in the order of 1.12's data values (wool, glass, terracotta, carpet,
/// concrete, shulker boxes, glazed terracotta).
pub(super) const COLORS: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

/// Wood types in the order of 1.12's data values (planks, saplings, slabs).
pub(super) const WOODS: [&str; 6] = ["oak", "spruce", "birch", "jungle", "acacia", "dark_oak"];

/// Marker name of a tall plant's upper half; [`super::connect`] names it after the half
/// below.
pub(super) const UPPER_PLANT: &str = "legacy:upper_plant";

fn mc(name: &str) -> BlockState {
    BlockState::new(format!("minecraft:{name}"))
}

fn bool_str(b: bool) -> &'static str {
    if b { "true" } else { "false" }
}

/// 3D facing (dispensers, pistons, hoppers, observers, end rods, shulker boxes): 0 down,
/// 1 up, 2 north, 3 south, 4 west, 5 east.
fn facing6(d: u8) -> &'static str {
    match d & 7 {
        1 => "up",
        2 => "north",
        3 => "south",
        4 => "west",
        5 => "east",
        _ => "down",
    }
}

/// Horizontal facing from two bits (beds, pumpkins, gates, repeaters, anvils, glazed
/// terracotta, …): 0 south, 1 west, 2 north, 3 east.
pub(super) fn horizontal(d: u8) -> &'static str {
    ["south", "west", "north", "east"][usize::from(d & 3)]
}

/// Facing of blocks placed against a wall (ladders, wall signs, furnaces, chests): 2 north,
/// 3 south, 4 west, 5 east; others north.
fn wall_facing(d: u8) -> &'static str {
    match d & 7 {
        3 => "south",
        4 => "west",
        5 => "east",
        _ => "north",
    }
}

/// Log, pillar and hay axis from bits 2–3: 0 y, 1 x, 2 z (3: bark on all sides, handled by
/// the caller for logs).
fn axis(d: u8) -> &'static str {
    match (d >> 2) & 3 {
        1 => "x",
        2 => "z",
        _ => "y",
    }
}

fn color(d: u8) -> &'static str {
    COLORS[usize::from(d & 15)]
}

fn wood(d: u8) -> &'static str {
    WOODS.get(usize::from(d & 7)).copied().unwrap_or("oak")
}

fn colored(d: u8, suffix: &str) -> BlockState {
    mc(&format!("{}_{suffix}", color(d)))
}

fn level(name: &str, d: u8) -> BlockState {
    mc(name).with("level", (d & 15).to_string())
}

fn age(name: &str, d: u8, max: u8) -> BlockState {
    mc(name).with("age", (d & 15).min(max).to_string())
}

fn log(kind: &str, d: u8) -> BlockState {
    if (d >> 2) & 3 == 3 {
        mc(&format!("{kind}_wood")).with("axis", "y")
    } else {
        mc(&format!("{kind}_log")).with("axis", axis(d))
    }
}

fn leaves(kind: &str, d: u8) -> BlockState {
    mc(&format!("{kind}_leaves")).with("persistent", bool_str(d & 4 != 0))
}

fn stairs(name: &str, d: u8) -> BlockState {
    let facing = ["east", "west", "south", "north"][usize::from(d & 3)];
    mc(name)
        .with("facing", facing)
        .with("half", if d & 4 != 0 { "top" } else { "bottom" })
        .with("shape", "straight")
}

fn slab(name: &str, d: u8) -> BlockState {
    mc(name).with("type", if d & 8 != 0 { "top" } else { "bottom" })
}

fn double_slab(name: &str) -> BlockState {
    mc(name).with("type", "double")
}

/// Types of the stone slab (id 44) and its double (43).
fn stone_slab_name(d: u8) -> &'static str {
    [
        "smooth_stone_slab",
        "sandstone_slab",
        "petrified_oak_slab",
        "cobblestone_slab",
        "brick_slab",
        "stone_brick_slab",
        "nether_brick_slab",
        "quartz_slab",
    ][usize::from(d & 7)]
}

/// Doors: the lower half holds facing and open, the upper half hinge and powered;
/// [`super::connect`] copies each half's part to the other.
fn door(name: &str, d: u8) -> BlockState {
    if d & 8 == 0 {
        let facing = ["east", "south", "west", "north"][usize::from(d & 3)];
        mc(name)
            .with("half", "lower")
            .with("facing", facing)
            .with("open", bool_str(d & 4 != 0))
    } else {
        mc(name)
            .with("half", "upper")
            .with("hinge", if d & 1 != 0 { "right" } else { "left" })
            .with("powered", bool_str(d & 2 != 0))
    }
}

fn trapdoor(name: &str, d: u8) -> BlockState {
    let facing = ["north", "south", "west", "east"][usize::from(d & 3)];
    mc(name)
        .with("facing", facing)
        .with("open", bool_str(d & 4 != 0))
        .with("half", if d & 8 != 0 { "top" } else { "bottom" })
}

fn gate(name: &str, d: u8) -> BlockState {
    mc(name)
        .with("facing", horizontal(d))
        .with("open", bool_str(d & 4 != 0))
        .with("powered", bool_str(d & 8 != 0))
        .with("in_wall", "false")
}

/// Torches: 1 east, 2 west, 3 south, 4 north on a wall; 5 (and 0) standing.
fn torch(floor: &str, wall: &str, d: u8, lit: Option<bool>) -> BlockState {
    let facing = match d & 7 {
        1 => Some("east"),
        2 => Some("west"),
        3 => Some("south"),
        4 => Some("north"),
        _ => None,
    };
    let s = match facing {
        Some(f) => mc(wall).with("facing", f),
        None => mc(floor),
    };
    match lit {
        Some(l) => s.with("lit", bool_str(l)),
        None => s,
    }
}

/// Buttons: 0 ceiling, 1 east, 2 west, 3 south, 4 north, 5 floor; bit 8 powered.
fn button(name: &str, d: u8) -> BlockState {
    let (face, facing) = match d & 7 {
        0 => ("ceiling", "north"),
        1 => ("wall", "east"),
        2 => ("wall", "west"),
        3 => ("wall", "south"),
        4 => ("wall", "north"),
        _ => ("floor", "north"),
    };
    mc(name)
        .with("face", face)
        .with("facing", facing)
        .with("powered", bool_str(d & 8 != 0))
}

/// Levers: 0 ceiling (east–west), 1–4 walls (east, west, south, north), 5 floor
/// (north–south), 6 floor (east–west), 7 ceiling (north–south); bit 8 powered.
fn lever(d: u8) -> BlockState {
    let (face, facing) = match d & 7 {
        0 => ("ceiling", "west"),
        1 => ("wall", "east"),
        2 => ("wall", "west"),
        3 => ("wall", "south"),
        4 => ("wall", "north"),
        5 => ("floor", "north"),
        6 => ("floor", "west"),
        _ => ("ceiling", "north"),
    };
    mc("lever")
        .with("face", face)
        .with("facing", facing)
        .with("powered", bool_str(d & 8 != 0))
}

/// Rail shapes 0–9 (powered, detector and activator rails use 0–5, bit 8 powered).
fn rail_shape(d: u8) -> &'static str {
    match d {
        1 => "east_west",
        2 => "ascending_east",
        3 => "ascending_west",
        4 => "ascending_north",
        5 => "ascending_south",
        6 => "south_east",
        7 => "south_west",
        8 => "north_west",
        9 => "north_east",
        _ => "north_south",
    }
}

fn powered_rail(name: &str, d: u8) -> BlockState {
    mc(name)
        .with("shape", rail_shape(d & 7))
        .with("powered", bool_str(d & 8 != 0))
}

/// Mushroom blocks: which faces show the cap (data 0–9, 14) or the stem (10, 15).
fn mushroom_block(cap: &str, d: u8) -> BlockState {
    // up, down, north, east, south, west
    let faces: [bool; 6] = match d {
        1 => [true, false, true, false, false, true],
        2 => [true, false, true, false, false, false],
        3 => [true, false, true, true, false, false],
        4 => [true, false, false, false, false, true],
        5 => [true, false, false, false, false, false],
        6 => [true, false, false, true, false, false],
        7 => [true, false, false, false, true, true],
        8 => [true, false, false, false, true, false],
        9 => [true, false, false, true, true, false],
        10 => [false, false, true, true, true, true],
        14 | 15 => [true; 6],
        _ => [false; 6],
    };
    let name = if matches!(d, 10 | 15) {
        "mushroom_stem"
    } else {
        cap
    };
    let mut s = mc(name);
    for (key, on) in ["up", "down", "north", "east", "south", "west"]
        .into_iter()
        .zip(faces)
    {
        s = s.with(key, bool_str(on));
    }
    s
}

fn repeater(d: u8, powered: bool) -> BlockState {
    mc("repeater")
        .with("facing", horizontal(d))
        .with("delay", ((d >> 2) + 1).to_string())
        .with("locked", "false")
        .with("powered", bool_str(powered))
}

fn comparator(d: u8, powered: bool) -> BlockState {
    mc("comparator")
        .with("facing", horizontal(d))
        .with("mode", if d & 4 != 0 { "subtract" } else { "compare" })
        .with("powered", bool_str(powered || d & 8 != 0))
}

fn facing_triggered(name: &str, d: u8, key: &str) -> BlockState {
    mc(name)
        .with("facing", facing6(d))
        .with(key, bool_str(d & 8 != 0))
}

/// The block state of numeric `id` with data value `data` (0–15) in a 1.2–1.12.2 save.
pub(crate) fn flatten(id: u16, data: u8) -> BlockState {
    let d = data & 15;
    match id {
        0 => mc("air"),
        1 => mc([
            "stone",
            "granite",
            "polished_granite",
            "diorite",
            "polished_diorite",
            "andesite",
            "polished_andesite",
        ]
        .get(usize::from(d))
        .copied()
        .unwrap_or("stone")),
        2 => mc("grass_block").with("snowy", "false"),
        3 => match d {
            1 => mc("coarse_dirt"),
            2 => mc("podzol").with("snowy", "false"),
            _ => mc("dirt"),
        },
        4 => mc("cobblestone"),
        5 => mc(&format!("{}_planks", wood(d))),
        6 => mc(&format!("{}_sapling", wood(d & 7))).with("stage", (d >> 3).to_string()),
        7 => mc("bedrock"),
        8 | 9 => level("water", d),
        10 | 11 => level("lava", d),
        12 => mc(if d == 1 { "red_sand" } else { "sand" }),
        13 => mc("gravel"),
        14 => mc("gold_ore"),
        15 => mc("iron_ore"),
        16 => mc("coal_ore"),
        17 => log(["oak", "spruce", "birch", "jungle"][usize::from(d & 3)], d),
        18 => leaves(["oak", "spruce", "birch", "jungle"][usize::from(d & 3)], d),
        19 => mc(if d == 1 { "wet_sponge" } else { "sponge" }),
        20 => mc("glass"),
        21 => mc("lapis_ore"),
        22 => mc("lapis_block"),
        23 => facing_triggered("dispenser", d, "triggered"),
        24 => mc(match d {
            1 => "chiseled_sandstone",
            2 => "cut_sandstone",
            _ => "sandstone",
        }),
        25 => mc("note_block"),
        26 => mc("red_bed")
            .with("facing", horizontal(d))
            .with("part", if d & 8 != 0 { "head" } else { "foot" })
            .with("occupied", bool_str(d & 4 != 0)),
        27 => powered_rail("powered_rail", d),
        28 => powered_rail("detector_rail", d),
        29 => facing_triggered("sticky_piston", d, "extended"),
        30 => mc("cobweb"),
        31 => mc(match d {
            1 => "short_grass",
            2 => "fern",
            _ => "dead_bush",
        }),
        32 => mc("dead_bush"),
        33 => facing_triggered("piston", d, "extended"),
        34 => mc("piston_head")
            .with("facing", facing6(d))
            .with("type", if d & 8 != 0 { "sticky" } else { "normal" })
            .with("short", "false"),
        35 => colored(d, "wool"),
        36 => mc("moving_piston")
            .with("facing", facing6(d))
            .with("type", if d & 8 != 0 { "sticky" } else { "normal" }),
        37 => mc("dandelion"),
        38 => mc([
            "poppy",
            "blue_orchid",
            "allium",
            "azure_bluet",
            "red_tulip",
            "orange_tulip",
            "white_tulip",
            "pink_tulip",
            "oxeye_daisy",
        ]
        .get(usize::from(d))
        .copied()
        .unwrap_or("poppy")),
        39 => mc("brown_mushroom"),
        40 => mc("red_mushroom"),
        41 => mc("gold_block"),
        42 => mc("iron_block"),
        43 => match d {
            8 => mc("smooth_stone"),
            9 => mc("smooth_sandstone"),
            15 => mc("smooth_quartz"),
            _ => double_slab(stone_slab_name(d)),
        },
        44 => slab(stone_slab_name(d), d),
        45 => mc("bricks"),
        46 => mc("tnt").with("unstable", bool_str(d & 1 != 0)),
        47 => mc("bookshelf"),
        48 => mc("mossy_cobblestone"),
        49 => mc("obsidian"),
        50 => torch("torch", "wall_torch", d, None),
        51 => age("fire", d, 15),
        52 => mc("spawner"),
        53 => stairs("oak_stairs", d),
        54 => mc("chest")
            .with("facing", wall_facing(d))
            .with("type", "single"),
        55 => mc("redstone_wire").with("power", d.to_string()),
        56 => mc("diamond_ore"),
        57 => mc("diamond_block"),
        58 => mc("crafting_table"),
        59 => age("wheat", d, 7),
        60 => mc("farmland").with("moisture", (d & 7).to_string()),
        61 | 62 => mc("furnace")
            .with("facing", wall_facing(d))
            .with("lit", bool_str(id == 62)),
        63 => mc("oak_sign").with("rotation", d.to_string()),
        64 => door("oak_door", d),
        65 => mc("ladder").with("facing", wall_facing(d)),
        66 => mc("rail").with("shape", rail_shape(d)),
        67 => stairs("cobblestone_stairs", d),
        68 => mc("oak_wall_sign").with("facing", wall_facing(d)),
        69 => lever(d),
        70 => mc("stone_pressure_plate").with("powered", bool_str(d & 1 != 0)),
        71 => door("iron_door", d),
        72 => mc("oak_pressure_plate").with("powered", bool_str(d & 1 != 0)),
        73 | 74 => mc("redstone_ore").with("lit", bool_str(id == 74)),
        75 | 76 => torch("redstone_torch", "redstone_wall_torch", d, Some(id == 76)),
        77 => button("stone_button", d),
        78 => mc("snow").with("layers", ((d & 7) + 1).to_string()),
        79 => mc("ice"),
        80 => mc("snow_block"),
        81 => age("cactus", d, 15),
        82 => mc("clay"),
        83 => age("sugar_cane", d, 15),
        84 => mc("jukebox").with("has_record", bool_str(d == 1)),
        85 => mc("oak_fence"),
        86 => mc("carved_pumpkin").with("facing", horizontal(d)),
        87 => mc("netherrack"),
        88 => mc("soul_sand"),
        89 => mc("glowstone"),
        90 => mc("nether_portal").with("axis", if d == 2 { "z" } else { "x" }),
        91 => mc("jack_o_lantern").with("facing", horizontal(d)),
        92 => mc("cake").with("bites", d.min(6).to_string()),
        93 => repeater(d, false),
        94 => repeater(d, true),
        95 => colored(d, "stained_glass"),
        96 => trapdoor("oak_trapdoor", d),
        97 => mc([
            "infested_stone",
            "infested_cobblestone",
            "infested_stone_bricks",
            "infested_mossy_stone_bricks",
            "infested_cracked_stone_bricks",
            "infested_chiseled_stone_bricks",
        ]
        .get(usize::from(d))
        .copied()
        .unwrap_or("infested_stone")),
        98 => mc(match d {
            1 => "mossy_stone_bricks",
            2 => "cracked_stone_bricks",
            3 => "chiseled_stone_bricks",
            _ => "stone_bricks",
        }),
        99 => mushroom_block("brown_mushroom_block", d),
        100 => mushroom_block("red_mushroom_block", d),
        101 => mc("iron_bars"),
        102 => mc("glass_pane"),
        103 => mc("melon"),
        104 => age("pumpkin_stem", d, 7),
        105 => age("melon_stem", d, 7),
        106 => {
            // Bits: 1 south, 2 west, 4 north, 8 east; 0 hangs from the block above.
            mc("vine")
                .with("south", bool_str(d & 1 != 0))
                .with("west", bool_str(d & 2 != 0))
                .with("north", bool_str(d & 4 != 0))
                .with("east", bool_str(d & 8 != 0))
                .with("up", bool_str(d == 0))
        }
        107 => gate("oak_fence_gate", d),
        108 => stairs("brick_stairs", d),
        109 => stairs("stone_brick_stairs", d),
        110 => mc("mycelium").with("snowy", "false"),
        111 => mc("lily_pad"),
        112 => mc("nether_bricks"),
        113 => mc("nether_brick_fence"),
        114 => stairs("nether_brick_stairs", d),
        115 => age("nether_wart", d, 3),
        116 => mc("enchanting_table"),
        117 => mc("brewing_stand")
            .with("has_bottle_0", bool_str(d & 1 != 0))
            .with("has_bottle_1", bool_str(d & 2 != 0))
            .with("has_bottle_2", bool_str(d & 4 != 0)),
        118 => match d & 3 {
            0 => mc("cauldron"),
            l => mc("water_cauldron").with("level", l.to_string()),
        },
        119 => mc("end_portal"),
        120 => mc("end_portal_frame")
            .with("facing", horizontal(d))
            .with("eye", bool_str(d & 4 != 0)),
        121 => mc("end_stone"),
        122 => mc("dragon_egg"),
        123 | 124 => mc("redstone_lamp").with("lit", bool_str(id == 124)),
        125 => double_slab(&format!("{}_slab", wood(d & 7))),
        126 => slab(&format!("{}_slab", wood(d & 7)), d),
        127 => mc("cocoa")
            .with("facing", horizontal(d))
            .with("age", ((d >> 2) & 3).min(2).to_string()),
        128 => stairs("sandstone_stairs", d),
        129 => mc("emerald_ore"),
        130 => mc("ender_chest").with("facing", wall_facing(d)),
        131 => mc("tripwire_hook")
            .with("facing", horizontal(d))
            .with("attached", bool_str(d & 4 != 0))
            .with("powered", bool_str(d & 8 != 0)),
        132 => mc("tripwire")
            .with("powered", bool_str(d & 1 != 0))
            .with("attached", bool_str(d & 4 != 0))
            .with("disarmed", bool_str(d & 8 != 0)),
        133 => mc("emerald_block"),
        134 => stairs("spruce_stairs", d),
        135 => stairs("birch_stairs", d),
        136 => stairs("jungle_stairs", d),
        137 => facing_triggered("command_block", d, "conditional"),
        138 => mc("beacon"),
        139 => mc(if d == 1 {
            "mossy_cobblestone_wall"
        } else {
            "cobblestone_wall"
        }),
        140 => mc("flower_pot"),
        141 => age("carrots", d, 7),
        142 => age("potatoes", d, 7),
        143 => button("oak_button", d),
        144 => match d & 7 {
            2..=5 => mc("skeleton_wall_skull").with("facing", wall_facing(d)),
            _ => mc("skeleton_skull").with("rotation", "0"),
        },
        145 => mc(match (d >> 2) & 3 {
            1 => "chipped_anvil",
            2 => "damaged_anvil",
            _ => "anvil",
        })
        .with("facing", horizontal(d)),
        146 => mc("trapped_chest")
            .with("facing", wall_facing(d))
            .with("type", "single"),
        147 => mc("light_weighted_pressure_plate").with("power", d.to_string()),
        148 => mc("heavy_weighted_pressure_plate").with("power", d.to_string()),
        149 => comparator(d, false),
        150 => comparator(d, true),
        151 | 178 => mc("daylight_detector")
            .with("power", d.to_string())
            .with("inverted", bool_str(id == 178)),
        152 => mc("redstone_block"),
        153 => mc("nether_quartz_ore"),
        154 => mc("hopper")
            .with("facing", if d & 7 == 1 { "down" } else { facing6(d) })
            .with("enabled", bool_str(d & 8 == 0)),
        155 => match d {
            1 => mc("chiseled_quartz_block"),
            2 => mc("quartz_pillar").with("axis", "y"),
            3 => mc("quartz_pillar").with("axis", "x"),
            4 => mc("quartz_pillar").with("axis", "z"),
            _ => mc("quartz_block"),
        },
        156 => stairs("quartz_stairs", d),
        157 => powered_rail("activator_rail", d),
        158 => facing_triggered("dropper", d, "triggered"),
        159 => colored(d, "terracotta"),
        160 => colored(d, "stained_glass_pane"),
        161 => leaves(if d & 1 == 1 { "dark_oak" } else { "acacia" }, d),
        162 => log(if d & 1 == 1 { "dark_oak" } else { "acacia" }, d),
        163 => stairs("acacia_stairs", d),
        164 => stairs("dark_oak_stairs", d),
        165 => mc("slime_block"),
        166 => mc("barrier"),
        167 => trapdoor("iron_trapdoor", d),
        168 => mc(match d {
            1 => "prismarine_bricks",
            2 => "dark_prismarine",
            _ => "prismarine",
        }),
        169 => mc("sea_lantern"),
        170 => mc("hay_block").with("axis", axis(d)),
        171 => colored(d, "carpet"),
        172 => mc("terracotta"),
        173 => mc("coal_block"),
        174 => mc("packed_ice"),
        175 => {
            if d & 8 != 0 {
                BlockState::new(UPPER_PLANT).with("half", "upper")
            } else {
                mc([
                    "sunflower",
                    "lilac",
                    "tall_grass",
                    "large_fern",
                    "rose_bush",
                    "peony",
                ]
                .get(usize::from(d & 7))
                .copied()
                .unwrap_or("tall_grass"))
                .with("half", "lower")
            }
        }
        176 => mc("white_banner").with("rotation", d.to_string()),
        177 => mc("white_wall_banner").with("facing", wall_facing(d)),
        179 => mc(match d {
            1 => "chiseled_red_sandstone",
            2 => "cut_red_sandstone",
            _ => "red_sandstone",
        }),
        180 => stairs("red_sandstone_stairs", d),
        181 => {
            if d & 8 != 0 {
                mc("smooth_red_sandstone")
            } else {
                double_slab("red_sandstone_slab")
            }
        }
        182 => slab("red_sandstone_slab", d),
        183 => gate("spruce_fence_gate", d),
        184 => gate("birch_fence_gate", d),
        185 => gate("jungle_fence_gate", d),
        186 => gate("dark_oak_fence_gate", d),
        187 => gate("acacia_fence_gate", d),
        188 => mc("spruce_fence"),
        189 => mc("birch_fence"),
        190 => mc("jungle_fence"),
        191 => mc("dark_oak_fence"),
        192 => mc("acacia_fence"),
        193 => door("spruce_door", d),
        194 => door("birch_door", d),
        195 => door("jungle_door", d),
        196 => door("acacia_door", d),
        197 => door("dark_oak_door", d),
        198 => mc("end_rod").with("facing", facing6(d)),
        199 => mc("chorus_plant"),
        200 => age("chorus_flower", d, 5),
        201 => mc("purpur_block"),
        202 => mc("purpur_pillar").with("axis", axis(d)),
        203 => stairs("purpur_stairs", d),
        204 => double_slab("purpur_slab"),
        205 => slab("purpur_slab", d),
        206 => mc("end_stone_bricks"),
        207 => age("beetroots", d, 3),
        208 => mc("dirt_path"),
        209 => mc("end_gateway"),
        210 => facing_triggered("repeating_command_block", d, "conditional"),
        211 => facing_triggered("chain_command_block", d, "conditional"),
        212 => age("frosted_ice", d, 3),
        213 => mc("magma_block"),
        214 => mc("nether_wart_block"),
        215 => mc("red_nether_bricks"),
        216 => mc("bone_block").with("axis", axis(d)),
        217 => mc("structure_void"),
        218 => mc("observer")
            .with("facing", facing6(d))
            .with("powered", bool_str(d & 8 != 0)),
        219..=234 => {
            mc(&format!("{}_shulker_box", COLORS[usize::from(id - 219)])).with("facing", facing6(d))
        }
        235..=250 => mc(&format!(
            "{}_glazed_terracotta",
            COLORS[usize::from(id - 235)]
        ))
        .with("facing", horizontal(d)),
        251 => colored(d, "concrete"),
        252 => colored(d, "concrete_powder"),
        255 => mc("structure_block").with(
            "mode",
            match d & 3 {
                1 => "load",
                2 => "corner",
                3 => "data",
                _ => "save",
            },
        ),
        _ => BlockState::new(format!("legacy:block_{id}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(s: &BlockState) -> String {
        let props: Vec<String> = s
            .properties
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        if props.is_empty() {
            s.name.clone()
        } else {
            format!("{}[{}]", s.name, props.join(","))
        }
    }

    #[test]
    fn plain_and_coloured_blocks() {
        assert_eq!(state(&flatten(1, 0)), "minecraft:stone");
        assert_eq!(state(&flatten(1, 5)), "minecraft:andesite");
        assert_eq!(state(&flatten(35, 14)), "minecraft:red_wool");
        assert_eq!(state(&flatten(159, 8)), "minecraft:light_gray_terracotta");
        assert_eq!(state(&flatten(5, 5)), "minecraft:dark_oak_planks");
        assert_eq!(
            state(&flatten(243, 2)),
            "minecraft:light_gray_glazed_terracotta[facing=north]"
        );
        assert_eq!(
            state(&flatten(229, 1)),
            "minecraft:purple_shulker_box[facing=up]"
        );
        assert_eq!(state(&flatten(31, 1)), "minecraft:short_grass");
        assert_eq!(
            state(&flatten(86, 0)),
            "minecraft:carved_pumpkin[facing=south]"
        );
    }

    #[test]
    fn data_bits_become_properties() {
        assert_eq!(state(&flatten(17, 4 | 2)), "minecraft:birch_log[axis=x]");
        assert_eq!(state(&flatten(17, 12)), "minecraft:oak_wood[axis=y]");
        assert_eq!(state(&flatten(162, 9)), "minecraft:dark_oak_log[axis=z]");
        assert_eq!(
            state(&flatten(18, 5)),
            "minecraft:spruce_leaves[persistent=true]"
        );
        assert_eq!(
            state(&flatten(53, 4 | 3)),
            "minecraft:oak_stairs[facing=north,half=top,shape=straight]"
        );
        assert_eq!(
            state(&flatten(44, 8 | 3)),
            "minecraft:cobblestone_slab[type=top]"
        );
        assert_eq!(
            state(&flatten(43, 0)),
            "minecraft:smooth_stone_slab[type=double]"
        );
        assert_eq!(state(&flatten(43, 8)), "minecraft:smooth_stone");
        assert_eq!(state(&flatten(126, 2)), "minecraft:birch_slab[type=bottom]");
        assert_eq!(state(&flatten(50, 3)), "minecraft:wall_torch[facing=south]");
        assert_eq!(state(&flatten(50, 5)), "minecraft:torch");
        assert_eq!(
            state(&flatten(75, 1)),
            "minecraft:redstone_wall_torch[facing=east,lit=false]"
        );
        assert_eq!(state(&flatten(9, 0)), "minecraft:water[level=0]");
        assert_eq!(state(&flatten(78, 2)), "minecraft:snow[layers=3]");
        assert_eq!(
            state(&flatten(64, 1 | 4)),
            "minecraft:oak_door[facing=south,half=lower,open=true]"
        );
        assert_eq!(
            state(&flatten(64, 8 | 1)),
            "minecraft:oak_door[half=upper,hinge=right,powered=false]"
        );
        assert_eq!(state(&flatten(66, 7)), "minecraft:rail[shape=south_west]");
        assert_eq!(
            state(&flatten(69, 8 | 5)),
            "minecraft:lever[face=floor,facing=north,powered=true]"
        );
        assert_eq!(state(&flatten(118, 3)), "minecraft:water_cauldron[level=3]");
        assert_eq!(state(&flatten(155, 4)), "minecraft:quartz_pillar[axis=z]");
        assert_eq!(
            state(&flatten(99, 10)).split('[').next(),
            Some("minecraft:mushroom_stem")
        );
        assert_eq!(state(&flatten(175, 4)), "minecraft:rose_bush[half=lower]");
        assert_eq!(flatten(175, 8).name, UPPER_PLANT);
    }

    #[test]
    fn unknown_ids_stay_visible() {
        assert_eq!(flatten(253, 0).name, "legacy:block_253");
        assert_eq!(flatten(1000, 3).name, "legacy:block_1000");
    }

    /// Every id 1.12 defines turns into a `minecraft:` state for every data value.
    #[test]
    fn every_defined_id_has_a_name() {
        for id in (0..=252).chain([255]) {
            for d in 0..16 {
                let s = flatten(id, d);
                assert!(
                    s.name.starts_with("minecraft:") || s.name == UPPER_PLANT,
                    "{id}:{d} → {}",
                    s.name
                );
            }
        }
    }
}
