//! Chunks of 1.2–1.17 saves (M18 task 7, M22 task 8), converted to the 1.18+ layout the
//! readers know.
//!
//! | Data version | Change |
//! |---|---|
//! | < 1451 (before 17w47a, 1.13) | Numeric block ids and data values: `numeric` through the id table in `ids`, then `connect` over the grid (M22 task 8) |
//! | < 2203 (before 19w36a, 1.15) | `Level.Biomes`: 256 ints, one per column |
//! | < 2529 (before 20w17a, 1.16) | Packed block states and heightmaps span longs |
//! | < 2681 (before 20w45a, 1.17) | Entities inside the chunk (`Level.Entities`) |
//! | < 2844 (before 21w43a, 1.18) | Everything under `Level`: `Sections` with `Palette` and `BlockStates`, 1024 ints of biomes, `TileEntities` |
//!
//! `modernize` turns a `Level` compound into the NBT of a 1.18+ chunk (renamed blocks,
//! unspanned data, a biome palette per section, heightmaps from y 0) so the block loader
//! and the far-terrain reader parse it as they parse new chunks. Biome ids become current
//! names through [`biome_name`]; block names through [`rename`].

mod ids;
mod numeric;

pub(crate) mod connect;

use std::collections::HashMap;

use fastnbt::{LongArray, Value};

use crate::BlockState;

/// First data version with block-state palettes (17w47a, "the flattening").
pub const FLATTENING: i32 = 1451;
/// First data version with 1024-int biome arrays (19w36a).
const BIOMES_3D: i32 = 2203;
/// First data version whose packed arrays don't span longs (20w17a).
const NO_SPANNING: i32 = 2529;
/// First data version that keeps entities in their own region files (20w45a).
pub(crate) const ENTITY_FILES: i32 = 2681;
/// First data version with today's `stone_slab` (18w43a); before it the name meant the
/// smooth stone slab.
const NEW_STONE_SLAB: i32 = 1901;

/// Why a legacy chunk can't be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LegacyError {
    /// Malformed data.
    Bad(String),
}

impl LegacyError {
    /// Logs the problem.
    pub(crate) fn log(&self, cx: i32, cz: i32) {
        match self {
            Self::Bad(msg) => log::warn!("chunk {cx},{cz}: {msg}"),
        }
    }
}

/// The NBT of a 1.18+ chunk holding what the legacy `level` compound holds. `data_version`
/// is the chunk's own (`DataVersion` beside `Level`); without one, 1.13 is assumed.
pub(crate) fn modernize(level: &Value, data_version: Option<i32>) -> Result<Vec<u8>, LegacyError> {
    let dv = data_version.unwrap_or(FLATTENING);
    let bad = |m: &str| LegacyError::Bad(m.to_owned());
    let Value::Compound(level) = level else {
        return Err(bad("Level is not a compound"));
    };
    let sections: &[Value] = match level.get("Sections") {
        Some(Value::List(l)) => l,
        _ => &[],
    };
    if dv < FLATTENING
        || sections
            .iter()
            .any(|s| field(s, "Blocks").is_some() && field(s, "Palette").is_none())
    {
        return numeric::convert(level, data_version);
    }
    let status = match level.get("Status") {
        Some(Value::String(s)) if is_full(s) => "minecraft:full".to_owned(),
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    };
    let has_light = sections
        .iter()
        .any(|s| field(s, "BlockLight").is_some() || field(s, "SkyLight").is_some());
    let light_on = match level.get("isLightOn") {
        Some(Value::Byte(b)) => *b != 0,
        // 1.13 saves have no isLightOn; their finished chunks carry light.
        _ => has_light,
    };
    let biomes = match level.get("Biomes") {
        Some(Value::IntArray(a)) => Some(a.iter().copied().collect::<Vec<i32>>()),
        _ => None,
    };

    let mut out_sections = Vec::with_capacity(sections.len());
    for sec in sections {
        let Some(Value::Byte(y)) = field(sec, "Y") else {
            continue;
        };
        let mut out = HashMap::new();
        out.insert("Y".to_owned(), Value::Byte(*y));
        for key in ["BlockLight", "SkyLight"] {
            if let Some(v @ Value::ByteArray(_)) = field(sec, key) {
                out.insert(key.to_owned(), v.clone());
            }
        }
        if let Some(Value::List(palette)) = field(sec, "Palette")
            && !palette.is_empty()
        {
            let states = palette
                .iter()
                .map(|e| palette_state(e).map(|s| rename(s, dv)))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| bad(&format!("section {y}: a palette entry without Name")))?;
            let mut block_states = HashMap::new();
            if states.len() > 1 {
                let Some(Value::LongArray(data)) = field(sec, "BlockStates") else {
                    return Err(bad(&format!("section {y} has no BlockStates")));
                };
                let bits = block_bits(states.len());
                let indices = unpack_any(data, bits, 4096, dv < NO_SPANNING)
                    .ok_or_else(|| bad(&format!("section {y} BlockStates malformed")))?;
                block_states.insert("data".to_owned(), long_array(pack(&indices, bits)));
            }
            block_states.insert(
                "palette".to_owned(),
                Value::List(states.into_iter().map(state_value).collect()),
            );
            out.insert("block_states".to_owned(), Value::Compound(block_states));
            if let Some(b) = biomes
                .as_deref()
                .and_then(|b| section_biomes(b, i32::from(*y), dv))
            {
                out.insert("biomes".to_owned(), b);
            }
        }
        out_sections.push(Value::Compound(out));
    }

    let mut root = HashMap::new();
    if let Some(dv) = data_version {
        root.insert("DataVersion".to_owned(), Value::Int(dv));
    }
    root.insert("Status".to_owned(), Value::String(status));
    root.insert("isLightOn".to_owned(), Value::Byte(i8::from(light_on)));
    // Heights count from y 0 in these versions.
    root.insert("yPos".to_owned(), Value::Int(0));
    for key in ["xPos", "zPos"] {
        if let Some(v @ Value::Int(_)) = level.get(key) {
            root.insert(key.to_owned(), v.clone());
        }
    }
    root.insert("sections".to_owned(), Value::List(out_sections));
    if let Some(v @ Value::List(_)) = level.get("TileEntities") {
        root.insert("block_entities".to_owned(), v.clone());
    }
    if let Some(Value::Compound(maps)) = level.get("Heightmaps") {
        let mut out = HashMap::new();
        for key in ["MOTION_BLOCKING", "OCEAN_FLOOR"] {
            if let Some(Value::LongArray(data)) = maps.get(key)
                && let Some(heights) = unpack_any(data, 9, 256, dv < NO_SPANNING)
            {
                out.insert(key.to_owned(), long_array(pack(&heights, 9)));
            }
        }
        if !out.is_empty() {
            root.insert("Heightmaps".to_owned(), Value::Compound(out));
        }
    }
    fastnbt::to_bytes(&Value::Compound(root)).map_err(|e| LegacyError::Bad(e.to_string()))
}

/// Brings one entity of a pre-1.13 chunk (and its passengers) to today's spelling (M22
/// task 8): ids of before 1.11 (`Painting`, `ItemFrame`, `ArmorStand`, `MushroomCow`, `Cow`,
/// …) get `minecraft:` names, item frames' 2D `Facing` (0 south, 1 west, 2 north, 3 east)
/// becomes the 3D one, and old painting names (`Kebab`, `SkullAndRoses`) today's ids.
pub(crate) fn modernize_entity(nbt: &mut Value) {
    let Value::Compound(map) = nbt else {
        return;
    };
    if let Some(Value::String(id)) = map.get_mut("id") {
        let new = match id.as_str() {
            "Painting" => Some("painting"),
            "ItemFrame" => Some("item_frame"),
            "ArmorStand" => Some("armor_stand"),
            "MushroomCow" => Some("mooshroom"),
            "Cow" => Some("cow"),
            "Pig" => Some("pig"),
            "Sheep" => Some("sheep"),
            "Chicken" => Some("chicken"),
            "Squid" => Some("squid"),
            _ => None,
        };
        if let Some(new) = new {
            *id = format!("minecraft:{new}");
        }
    }
    let id = match map.get("id") {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    };
    if id == "minecraft:item_frame"
        && let Some(f) = map.get("Facing").and_then(crate::entities::as_int)
    {
        let facing = match f {
            0 => 3,
            1 => 4,
            2 => 2,
            _ => 5,
        };
        map.insert("Facing".to_owned(), Value::Byte(facing));
    }
    if id == "minecraft:painting"
        && let Some(Value::String(motive)) = map.get_mut("Motive")
        && !motive.contains(':')
    {
        *motive = format!("minecraft:{}", snake_case(motive));
    }
    if let Some(Value::List(riders)) = map.get_mut("Passengers") {
        riders.iter_mut().for_each(modernize_entity);
    }
}

/// `SkullAndRoses` → `skull_and_roses`, `Aztec2` → `aztec2`.
fn snake_case(s: &str) -> String {
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// Statuses of a fully generated chunk in 1.13–1.17 (`postprocessed` and `fullchunk` are
/// 1.13's).
fn is_full(status: &str) -> bool {
    matches!(
        status,
        "full" | "minecraft:full" | "fullchunk" | "postprocessed"
    )
}

fn field<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Compound(m) => m.get(key),
        _ => None,
    }
}

/// `{Name, Properties}` as a block state.
fn palette_state(entry: &Value) -> Option<BlockState> {
    let Some(Value::String(name)) = field(entry, "Name") else {
        return None;
    };
    let mut state = BlockState::new(name.clone());
    if let Some(Value::Compound(props)) = field(entry, "Properties") {
        for (k, v) in props {
            if let Value::String(v) = v {
                state.properties.insert(k.clone(), v.clone());
            }
        }
    }
    Some(state)
}

fn state_value(state: BlockState) -> Value {
    let mut out = HashMap::new();
    out.insert("Name".to_owned(), Value::String(state.name));
    if !state.properties.is_empty() {
        out.insert(
            "Properties".to_owned(),
            Value::Compound(
                state
                    .properties
                    .into_iter()
                    .map(|(k, v)| (k, Value::String(v)))
                    .collect(),
            ),
        );
    }
    Value::Compound(out)
}

fn long_array(v: Vec<i64>) -> Value {
    Value::LongArray(LongArray::new(v))
}

/// Bits per block-state index: ⌈log2(palette length)⌉, at least 4.
fn block_bits(palette_len: usize) -> usize {
    ((usize::BITS - (palette_len - 1).leading_zeros()) as usize).max(4)
}

/// Unpacks `count` values of `bits` each: spanning longs (`spanning`) or not; the other
/// layout is tried when the length doesn't fit the expected one.
fn unpack_any(data: &[i64], bits: usize, count: usize, spanning: bool) -> Option<Vec<u16>> {
    let try_one = |s: bool| {
        if s {
            unpack_spanning(data, bits, count)
        } else {
            unpack_packed(data, bits, count)
        }
    };
    try_one(spanning).or_else(|| try_one(!spanning))
}

/// Values packed back to back across longs (before 20w17a).
fn unpack_spanning(data: &[i64], bits: usize, count: usize) -> Option<Vec<u16>> {
    if data.len() != (count * bits).div_ceil(64) {
        return None;
    }
    let mask = (1u64 << bits) - 1;
    let out = (0..count)
        .map(|i| {
            let start = i * bits;
            let (word, offset) = (start / 64, start % 64);
            let mut v = (data[word] as u64) >> offset;
            if offset + bits > 64 {
                v |= (data[word + 1] as u64) << (64 - offset);
            }
            (v & mask) as u16
        })
        .collect();
    Some(out)
}

/// Values packed without spanning longs (20w17a on).
fn unpack_packed(data: &[i64], bits: usize, count: usize) -> Option<Vec<u16>> {
    let per_long = 64 / bits;
    if data.len() != count.div_ceil(per_long) {
        return None;
    }
    let mask = (1u64 << bits) - 1;
    Some(
        (0..count)
            .map(|i| ((data[i / per_long] as u64 >> ((i % per_long) * bits)) & mask) as u16)
            .collect(),
    )
}

/// Packs values without spanning longs.
fn pack(values: &[u16], bits: usize) -> Vec<i64> {
    let per_long = 64 / bits;
    let mut out = vec![0u64; values.len().div_ceil(per_long)];
    for (i, &v) in values.iter().enumerate() {
        out[i / per_long] |= u64::from(v) << ((i % per_long) * bits);
    }
    out.into_iter().map(|w| w as i64).collect()
}

/// A section's `biomes` compound from the chunk's biome ints: 1024+ ints (4×4×4 cells,
/// `y·16 + z·4 + x` from y 0) or 256 (one per column; each cell takes the column near its
/// middle). `None` if the section has no biome data.
fn section_biomes(ints: &[i32], sy: i32, dv: i32) -> Option<Value> {
    let cells: Vec<i32> = if ints.len() >= 1024 && (dv >= BIOMES_3D || ints.len() != 256) {
        let start = usize::try_from(sy).ok()? * 64;
        ints.get(start..start + 64)?.to_vec()
    } else if ints.len() == 256 {
        (0..64)
            .map(|k| {
                let (x, z) = (k % 4, (k / 4) % 4);
                ints[(z * 4 + 2) * 16 + x * 4 + 2]
            })
            .collect()
    } else {
        return None;
    };
    let mut palette: Vec<&'static str> = Vec::new();
    let indices: Vec<u16> = cells
        .iter()
        .map(|&id| {
            let name = biome_name(id);
            let i = palette.iter().position(|n| *n == name).unwrap_or_else(|| {
                palette.push(name);
                palette.len() - 1
            });
            i as u16
        })
        .collect();
    let mut out = HashMap::new();
    if palette.len() > 1 {
        let bits = (usize::BITS - (palette.len() - 1).leading_zeros()) as usize;
        out.insert("data".to_owned(), long_array(pack(&indices, bits)));
    }
    out.insert(
        "palette".to_owned(),
        Value::List(
            palette
                .into_iter()
                .map(|n| Value::String(n.to_owned()))
                .collect(),
        ),
    );
    Some(Value::Compound(out))
}

/// The current name of a numeric biome id of 1.13–1.17. Biomes removed in 1.18 get the
/// biome the game turned them into; ids that aren't vanilla's (mods, datapacks) get
/// plains.
pub fn biome_name(id: i32) -> &'static str {
    match id {
        0 => "minecraft:ocean",
        1 => "minecraft:plains",
        2 | 17 | 130 => "minecraft:desert",
        3 | 20 => "minecraft:windswept_hills",
        4 | 18 => "minecraft:forest",
        5 | 19 | 133 => "minecraft:taiga",
        6 | 134 => "minecraft:swamp",
        7 => "minecraft:river",
        8 => "minecraft:nether_wastes",
        9 => "minecraft:the_end",
        10 => "minecraft:frozen_ocean",
        11 => "minecraft:frozen_river",
        12 | 13 => "minecraft:snowy_plains",
        14 | 15 => "minecraft:mushroom_fields",
        16 => "minecraft:beach",
        21 | 22 | 149 => "minecraft:jungle",
        23 | 151 => "minecraft:sparse_jungle",
        24 => "minecraft:deep_ocean",
        25 => "minecraft:stony_shore",
        26 => "minecraft:snowy_beach",
        27 | 28 => "minecraft:birch_forest",
        29 | 157 => "minecraft:dark_forest",
        30 | 31 | 158 => "minecraft:snowy_taiga",
        32 | 33 => "minecraft:old_growth_pine_taiga",
        34 => "minecraft:windswept_forest",
        35 => "minecraft:savanna",
        36 => "minecraft:savanna_plateau",
        37 | 39 | 167 => "minecraft:badlands",
        38 | 166 => "minecraft:wooded_badlands",
        40 => "minecraft:small_end_islands",
        41 => "minecraft:end_midlands",
        42 => "minecraft:end_highlands",
        43 => "minecraft:end_barrens",
        44 | 47 => "minecraft:warm_ocean",
        45 => "minecraft:lukewarm_ocean",
        46 => "minecraft:cold_ocean",
        48 => "minecraft:deep_lukewarm_ocean",
        49 => "minecraft:deep_cold_ocean",
        50 => "minecraft:deep_frozen_ocean",
        127 => "minecraft:the_void",
        129 => "minecraft:sunflower_plains",
        131 | 162 => "minecraft:windswept_gravelly_hills",
        132 => "minecraft:flower_forest",
        140 => "minecraft:ice_spikes",
        155 | 156 => "minecraft:old_growth_birch_forest",
        160 | 161 => "minecraft:old_growth_spruce_taiga",
        163 | 164 => "minecraft:windswept_savanna",
        165 => "minecraft:eroded_badlands",
        168 | 169 => "minecraft:bamboo_jungle",
        170 => "minecraft:soul_sand_valley",
        171 => "minecraft:crimson_forest",
        172 => "minecraft:warped_forest",
        173 => "minecraft:basalt_deltas",
        174 => "minecraft:dripstone_caves",
        175 => "minecraft:lush_caves",
        _ => "minecraft:plains",
    }
}

/// A block state saved by data version `dv`, under today's name and properties. Names
/// that no longer exist are renamed whatever `dv` says (they can't mean anything else);
/// `stone_slab` only before 18w43a, when it meant the smooth stone slab.
///
/// | Old | Now |
/// |---|---|
/// | `grass` | `short_grass` |
/// | `grass_path` | `dirt_path` |
/// | `sign`, `wall_sign` | `oak_sign`, `oak_wall_sign` |
/// | `chain` | `iron_chain` |
/// | `stone_slab` (before 18w43a) | `smooth_stone_slab` |
/// | `cauldron` with `level` 1–3 | `water_cauldron` (`level = 0`: `cauldron` without it) |
/// | `*_wall` sides `true` / `false` | `low` / `none` |
pub fn rename(mut state: BlockState, dv: i32) -> BlockState {
    let new = match state.name.as_str() {
        "minecraft:grass" => Some("minecraft:short_grass"),
        "minecraft:grass_path" => Some("minecraft:dirt_path"),
        "minecraft:sign" => Some("minecraft:oak_sign"),
        "minecraft:wall_sign" => Some("minecraft:oak_wall_sign"),
        "minecraft:chain" => Some("minecraft:iron_chain"),
        "minecraft:stone_slab" if dv < NEW_STONE_SLAB => Some("minecraft:smooth_stone_slab"),
        "minecraft:cauldron" => match state.properties.get("level").map(String::as_str) {
            Some("0") => {
                state.properties.remove("level");
                None
            }
            Some(_) => Some("minecraft:water_cauldron"),
            None => None,
        },
        _ => None,
    };
    if let Some(new) = new {
        state.name = new.to_owned();
    }
    if state.name.ends_with("_wall") {
        for side in ["north", "east", "south", "west"] {
            if let Some(v) = state.properties.get_mut(side) {
                match v.as_str() {
                    "true" => *v = "low".to_owned(),
                    "false" => *v = "none".to_owned(),
                    _ => {}
                }
            }
        }
    }
    state
}

#[cfg(test)]
mod tests;
