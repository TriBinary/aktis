//! Light for a structure, which has none saved (M18 task 4, answer 2).
//!
//! | Light | Rule |
//! |---|---|
//! | Sky | 15 down each column to the first solid block, 0 from there down (no sideways spread) |
//! | Block | From each block with a light level ([`light_level`]), 1 less per step into non-solid neighbours (6 directions), as the game spreads it; solid blocks stay dark |
//!
//! "Solid" is a guess from the name ([`blocks_light`]): the world crate has no models. Both
//! are stored as saved light ([`ChunkLight`]) for every section of the grid's box, so the
//! engines read them like a save's.

use std::collections::{HashMap, VecDeque};

use glam::IVec3;

use crate::emission::light_level;
use crate::light::{ChunkLight, Nibbles, SectionLight};
use crate::{AIR, BlockGrid, BlockId, BlockState};

/// Works out sky and block light for the whole grid and stores it.
pub(super) fn light(grid: &mut BlockGrid) {
    let sel = *grid.selection();
    let states: Vec<BlockState> = grid.states().iter().map(|(_, s)| s.clone()).collect();
    let solid: Vec<bool> = states.iter().map(blocks_light).collect();
    let emits: Vec<u8> = states
        .iter()
        .map(|s| light_level(&s.name, &s.properties))
        .collect();
    let is_solid = |id: BlockId| id != AIR && solid[usize::from(id)];

    // Sky: the y of the highest solid block per column (none = below the box).
    let mut top: HashMap<(i32, i32), i32> = HashMap::new();
    for (key, section) in grid.sections() {
        for (i, id) in section_ids(section) {
            if is_solid(id) {
                let p = key * 16 + local(i);
                let e = top.entry((p.x, p.z)).or_insert(i32::MIN);
                *e = (*e).max(p.y);
            }
        }
    }

    // Block light: breadth-first from the emitters.
    let mut level: HashMap<IVec3, u8> = HashMap::new();
    let mut queue = VecDeque::new();
    for (key, section) in grid.sections() {
        for (i, id) in section_ids(section) {
            let e = emits[usize::from(id)];
            if e > 0 {
                let p = key * 16 + local(i);
                level.insert(p, e);
                queue.push_back(p);
            }
        }
    }
    const STEPS: [IVec3; 6] = [
        IVec3::X,
        IVec3::NEG_X,
        IVec3::Y,
        IVec3::NEG_Y,
        IVec3::Z,
        IVec3::NEG_Z,
    ];
    while let Some(p) = queue.pop_front() {
        let l = level[&p];
        if l <= 1 {
            continue;
        }
        for d in STEPS {
            let n = p + d;
            if !sel.contains(n) || is_solid(grid.get(n)) {
                continue;
            }
            if level.get(&n).is_none_or(|&old| old < l - 1) {
                level.insert(n, l - 1);
                queue.push_back(n);
            }
        }
    }

    // Stored per section of the box.
    let (lo, hi) = (
        sel.min.div_euclid(IVec3::splat(16)),
        sel.max.div_euclid(IVec3::splat(16)),
    );
    let non_air: std::collections::HashSet<IVec3> = grid.sections().map(|(k, _)| k).collect();
    for cz in lo.z..=hi.z {
        for cx in lo.x..=hi.x {
            let mut chunk = ChunkLight::default();
            for sy in lo.y..=hi.y {
                let key = IVec3::new(cx, sy, cz);
                let base = key * 16;
                let sky = nibbles(|x, y, z| {
                    let p = base + IVec3::new(x as i32, y as i32, z as i32);
                    match top.get(&(p.x, p.z)) {
                        Some(&t) if p.y <= t => 0,
                        _ => 15,
                    }
                });
                let block = nibbles(|x, y, z| {
                    let p = base + IVec3::new(x as i32, y as i32, z as i32);
                    level.get(&p).copied().unwrap_or(0)
                });
                chunk.sections.insert(
                    sy,
                    SectionLight {
                        block: Some(block),
                        sky: Some(sky),
                    },
                );
                if non_air.contains(&key) {
                    chunk.non_air.insert(sy);
                }
            }
            grid.light_data_mut().insert_chunk(cx, cz, chunk);
        }
    }
}

/// Every block of a section with its index.
fn section_ids(section: &crate::Section) -> Box<dyn Iterator<Item = (usize, BlockId)> + '_> {
    match section {
        crate::Section::Uniform(AIR) => Box::new(std::iter::empty()),
        crate::Section::Uniform(id) => Box::new((0..4096).map(move |i| (i, *id))),
        crate::Section::Dense(ids) => Box::new(ids.iter().copied().enumerate()),
    }
}

/// Local position of index `i` (`y·256 + z·16 + x`).
fn local(i: usize) -> IVec3 {
    IVec3::new((i & 15) as i32, (i >> 8) as i32, ((i >> 4) & 15) as i32)
}

/// 4096 values as nibbles (uniform when all equal).
fn nibbles(value: impl Fn(usize, usize, usize) -> u8) -> Nibbles {
    let mut first = None;
    let mut uniform = true;
    let mut bytes = Box::new([0u8; 2048]);
    for y in 0..16 {
        for z in 0..16 {
            for x in 0..16 {
                let v = value(x, y, z) & 0x0F;
                match first {
                    None => first = Some(v),
                    Some(f) if f != v => uniform = false,
                    _ => {}
                }
                let i = (y << 8) | (z << 4) | x;
                bytes[i >> 1] |= if i & 1 == 0 { v } else { v << 4 };
            }
        }
    }
    if uniform {
        Nibbles::Uniform(first.unwrap_or(0))
    } else {
        Nibbles::Dense(bytes)
    }
}

/// Whether a block stops light, guessed from its name: full blocks do; glass, leaves,
/// plants, fluids, slabs, stairs, fences, doors and other partial blocks let it through.
pub(crate) fn blocks_light(state: &BlockState) -> bool {
    let id = state.name.strip_prefix("minecraft:").unwrap_or(&state.name);
    const EXACT: &[&str] = &[
        "air",
        "cave_air",
        "void_air",
        "water",
        "lava",
        "bubble_column",
        "light",
        "barrier",
        "ice",
        "frosted_ice",
        "short_grass",
        "grass",
        "tall_grass",
        "fern",
        "large_fern",
        "dead_bush",
        "seagrass",
        "tall_seagrass",
        "kelp",
        "kelp_plant",
        "vine",
        "ladder",
        "lever",
        "snow",
        "cobweb",
        "scaffolding",
        "redstone_wire",
        "repeater",
        "comparator",
        "tripwire",
        "tripwire_hook",
        "chain",
        "end_rod",
        "lightning_rod",
        "bell",
        "conduit",
        "beacon",
        "hopper",
        "cactus",
        "bamboo",
        "sugar_cane",
        "sweet_berry_bush",
        "lily_pad",
        "cake",
        "dragon_egg",
        "flower_pot",
        "brewing_stand",
        "enchanting_table",
        "lectern",
        "stonecutter",
        "grindstone",
        "anvil",
        "chipped_anvil",
        "damaged_anvil",
        "campfire",
        "soul_campfire",
        "fire",
        "soul_fire",
        "nether_portal",
        "end_portal",
        "end_gateway",
        "spawner",
        "trial_spawner",
        "vault",
        "honey_block",
        "slime_block",
        "glow_lichen",
        "sculk_vein",
        "pointed_dripstone",
        "big_dripleaf",
        "big_dripleaf_stem",
        "small_dripleaf",
        "spore_blossom",
        "hanging_roots",
        "cave_vines",
        "cave_vines_plant",
        "twisting_vines",
        "twisting_vines_plant",
        "weeping_vines",
        "weeping_vines_plant",
        "azalea",
        "flowering_azalea",
        "mangrove_roots",
        "moss_carpet",
        "pale_moss_carpet",
        "farmland",
        "dirt_path",
        "chorus_plant",
        "chorus_flower",
        "turtle_egg",
        "sniffer_egg",
        "frogspawn",
        "sea_pickle",
        "decorated_pot",
        "heavy_core",
        "crafter",
        "daylight_detector",
        "composter",
        "cauldron",
        "water_cauldron",
        "lava_cauldron",
        "powder_snow_cauldron",
        "piston_head",
        "moving_piston",
        "structure_void",
        "firefly_bush",
        "bush",
        "leaf_litter",
        "wildflowers",
        "pink_petals",
        "resin_clump",
        "creaking_heart",
        "pale_hanging_moss",
        "closed_eyeblossom",
        "open_eyeblossom",
        "pumpkin_stem",
        "melon_stem",
        "attached_pumpkin_stem",
        "attached_melon_stem",
    ];
    const PARTS: &[&str] = &[
        "glass",
        "leaves",
        "slab",
        "stairs",
        "fence",
        "wall",
        "door",
        "trapdoor",
        "sign",
        "banner",
        "button",
        "pressure_plate",
        "carpet",
        "rail",
        "torch",
        "lantern",
        "candle",
        "bed",
        "chest",
        "shulker_box",
        "head",
        "skull",
        "sapling",
        "flower",
        "tulip",
        "orchid",
        "allium",
        "bluet",
        "daisy",
        "dandelion",
        "poppy",
        "cornflower",
        "lily",
        "rose",
        "lilac",
        "peony",
        "sunflower",
        "mushroom",
        "fungus",
        "roots",
        "sprouts",
        "coral",
        "amethyst_bud",
        "amethyst_cluster",
        "pane",
        "bars",
        "pickle",
        "_plant",
        "crop",
        "wheat",
        "carrots",
        "potatoes",
        "beetroots",
        "_bud",
        "cluster",
        "mangrove_propagule",
        "hanging_moss",
        "petals",
        "egg",
        "pot",
        "frame",
        "grate",
        "plate",
        "chain",
        "golem_statue",
    ];
    !(EXACT.contains(&id) || PARTS.iter().any(|p| id.contains(p)))
}
