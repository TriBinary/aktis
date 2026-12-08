//! Chunks of 1.2–1.12.2 saves (M22 task 8): numeric block ids turned into the NBT of a
//! 1.18+ chunk, like [`super::modernize`] does for 1.13–1.17.
//!
//! | Old | New |
//! |---|---|
//! | `Sections[].Blocks` (4096 bytes), `Add` (4096 nibbles, ids above 255), `Data` (4096 nibbles) | `block_states` through [`super::ids::flatten`], one palette per section |
//! | `Biomes`: 256 bytes, one per column (255 = unset: plains) | Each 4×4×4 cell takes the column near its middle |
//! | `TerrainPopulated` 1 (or missing) | `Status` `minecraft:full` |
//! | `LightPopulated` | `isLightOn` |
//! | `TileEntities`: `Sign`, `Banner`, `Skull`, `FlowerPot` (before 1.11), skulls' `Owner`, banners' dye-damage colours and pattern codes | `minecraft:` ids, `SkullOwner`, today's colour numbers and pattern ids |
//!
//! States that depend on a block entity (bed colour, potted plant, skull type and
//! rotation, banner colour) and on the block above or below (door halves, tall-plant upper
//! halves, snowy grass, podzol and mycelium) are settled here, since those all lie in the
//! chunk. Sideways neighbours (fences, panes, walls, stairs, chests, redstone wire) wait
//! for [`super::connect`], which needs the whole grid. The output carries
//! [`PRE_FLATTENING_TAG`] so the loader knows to run it.

use std::collections::{BTreeMap, HashMap};

use fastnbt::Value;

use super::ids::{self, COLORS, UPPER_PLANT, WOODS};
use super::{LegacyError, block_bits, field, long_array, pack, section_biomes, state_value};
use crate::BlockState;

/// Root tag the converted chunk carries (a byte, 1) so the loader runs
/// [`super::connect`] over it.
pub(crate) const PRE_FLATTENING_TAG: &str = "AktisPreFlattening";

/// One chunk's blocks during the conversion: a chunk-wide palette and 4096 indices per
/// section.
struct Blocks {
    palette: Vec<BlockState>,
    index: HashMap<BlockState, u16>,
    sections: BTreeMap<i8, Box<[u16; 4096]>>,
}

impl Blocks {
    fn intern(&mut self, state: BlockState) -> u16 {
        if let Some(&i) = self.index.get(&state) {
            return i;
        }
        let i = self.palette.len() as u16;
        self.palette.push(state.clone());
        self.index.insert(state, i);
        i
    }

    /// The state at chunk-local `x`, `z` and world `y` (air outside the stored sections).
    fn get(&self, x: usize, y: i32, z: usize) -> Option<&BlockState> {
        let sec = self.sections.get(&i8::try_from(y.div_euclid(16)).ok()?)?;
        let i = sec[(y.rem_euclid(16) as usize) * 256 + z * 16 + x];
        Some(&self.palette[usize::from(i)])
    }

    fn set(&mut self, x: usize, y: i32, z: usize, state: BlockState) {
        let i = self.intern(state);
        let Ok(sy) = i8::try_from(y.div_euclid(16)) else {
            return;
        };
        if let Some(sec) = self.sections.get_mut(&sy) {
            sec[(y.rem_euclid(16) as usize) * 256 + z * 16 + x] = i;
        }
    }
}

/// The nibble at `i` (even index in the low four bits).
fn nibble(a: &[i8], i: usize) -> u8 {
    let b = a.get(i / 2).copied().unwrap_or(0) as u8;
    if i.is_multiple_of(2) { b & 15 } else { b >> 4 }
}

/// The NBT of a 1.18+ chunk holding what the pre-1.13 `level` compound holds.
pub(super) fn convert(
    level: &HashMap<String, Value>,
    data_version: Option<i32>,
) -> Result<Vec<u8>, LegacyError> {
    let bad = |m: String| LegacyError::Bad(m);
    let (cx, cz) = match (level.get("xPos"), level.get("zPos")) {
        (Some(Value::Int(x)), Some(Value::Int(z))) => (*x, *z),
        _ => return Err(bad("pre-1.13 chunk without xPos/zPos".to_owned())),
    };
    let sections: &[Value] = match level.get("Sections") {
        Some(Value::List(l)) => l,
        _ => &[],
    };
    let mut blocks = Blocks {
        palette: Vec::new(),
        index: HashMap::new(),
        sections: BTreeMap::new(),
    };
    blocks.intern(BlockState::new("minecraft:air"));
    let mut light = BTreeMap::new();
    for sec in sections {
        let Some(Value::Byte(y)) = field(sec, "Y") else {
            continue;
        };
        let mut arrays = Vec::new();
        for key in ["BlockLight", "SkyLight"] {
            if let Some(v @ Value::ByteArray(_)) = field(sec, key) {
                arrays.push((key, v.clone()));
            }
        }
        light.insert(*y, arrays);
        let Some(Value::ByteArray(ids)) = field(sec, "Blocks") else {
            continue;
        };
        if ids.len() != 4096 {
            return Err(bad(format!("section {y}: Blocks has {} bytes", ids.len())));
        }
        let data = match field(sec, "Data") {
            Some(Value::ByteArray(d)) if d.len() == 2048 => d.iter().copied().collect(),
            Some(_) => return Err(bad(format!("section {y}: Data is malformed"))),
            None => vec![0i8; 2048],
        };
        let add: Option<Vec<i8>> = match field(sec, "Add") {
            Some(Value::ByteArray(a)) if a.len() == 2048 => Some(a.iter().copied().collect()),
            _ => None,
        };
        // Each (id, data) pair is looked up once per section.
        let mut seen: HashMap<(u16, u8), u16> = HashMap::new();
        let mut out = Box::new([0u16; 4096]);
        for (i, o) in out.iter_mut().enumerate() {
            let high = add.as_deref().map_or(0, |a| u16::from(nibble(a, i)));
            let id = u16::from(ids[i] as u8) | (high << 8);
            let d = nibble(&data, i);
            *o = match seen.get(&(id, d)) {
                Some(&p) => p,
                None => {
                    let p = blocks.intern(ids::flatten(id, d));
                    seen.insert((id, d), p);
                    p
                }
            };
        }
        blocks.sections.insert(*y, out);
    }

    let block_entities = match level.get("TileEntities") {
        Some(Value::List(list)) => list
            .iter()
            .filter_map(|e| block_entity(e, cx, cz, &mut blocks))
            .collect(),
        _ => Vec::new(),
    };
    fix_vertical(&mut blocks);

    let biomes: Option<Vec<i32>> = match level.get("Biomes") {
        Some(Value::ByteArray(b)) if b.len() == 256 => Some(
            b.iter()
                .map(|&v| match v as u8 {
                    255 => 1,
                    v => i32::from(v),
                })
                .collect(),
        ),
        Some(Value::IntArray(a)) if a.len() == 256 => Some(a.iter().copied().collect()),
        _ => None,
    };

    let mut out_sections = Vec::new();
    for (y, arrays) in light {
        let mut out = HashMap::new();
        out.insert("Y".to_owned(), Value::Byte(y));
        for (key, v) in arrays {
            out.insert(key.to_owned(), v);
        }
        if let Some(indices) = blocks.sections.get(&y) {
            // The section's own palette, in order of first use.
            let mut local: HashMap<u16, u16> = HashMap::new();
            let mut palette = Vec::new();
            let packed: Vec<u16> = indices
                .iter()
                .map(|&g| {
                    *local.entry(g).or_insert_with(|| {
                        palette.push(blocks.palette[usize::from(g)].clone());
                        (palette.len() - 1) as u16
                    })
                })
                .collect();
            let mut block_states = HashMap::new();
            if palette.len() > 1 {
                block_states.insert(
                    "data".to_owned(),
                    long_array(pack(&packed, block_bits(palette.len()))),
                );
            }
            block_states.insert(
                "palette".to_owned(),
                Value::List(palette.into_iter().map(state_value).collect()),
            );
            out.insert("block_states".to_owned(), Value::Compound(block_states));
            // 2D biomes don't depend on the data version.
            if let Some(b) = biomes
                .as_deref()
                .and_then(|b| section_biomes(b, i32::from(y), super::FLATTENING))
            {
                out.insert("biomes".to_owned(), b);
            }
        }
        out_sections.push(Value::Compound(out));
    }

    let populated = !matches!(level.get("TerrainPopulated"), Some(Value::Byte(0)));
    let has_light = sections
        .iter()
        .any(|s| field(s, "BlockLight").is_some() || field(s, "SkyLight").is_some());
    let light_on = match level.get("LightPopulated") {
        Some(Value::Byte(b)) => *b != 0 && has_light,
        _ => has_light,
    };
    let mut root = HashMap::new();
    if let Some(dv) = data_version {
        root.insert("DataVersion".to_owned(), Value::Int(dv));
    }
    root.insert(
        "Status".to_owned(),
        Value::String(
            if populated {
                "minecraft:full"
            } else {
                "legacy:unpopulated"
            }
            .to_owned(),
        ),
    );
    root.insert("isLightOn".to_owned(), Value::Byte(i8::from(light_on)));
    root.insert("yPos".to_owned(), Value::Int(0));
    root.insert("xPos".to_owned(), Value::Int(cx));
    root.insert("zPos".to_owned(), Value::Int(cz));
    root.insert("sections".to_owned(), Value::List(out_sections));
    root.insert("block_entities".to_owned(), Value::List(block_entities));
    root.insert(PRE_FLATTENING_TAG.to_owned(), Value::Byte(1));
    fastnbt::to_bytes(&Value::Compound(root)).map_err(|e| LegacyError::Bad(e.to_string()))
}

/// Today's id of a pre-1.11 block entity id (`Sign`, …); others unchanged.
fn block_entity_id(id: &str) -> String {
    let new = match id {
        "Sign" => "sign",
        "Banner" => "banner",
        "Skull" => "skull",
        "FlowerPot" => "flower_pot",
        "Bed" => "bed",
        "Chest" => "chest",
        other => return other.to_owned(),
    };
    format!("minecraft:{new}")
}

/// Renames one block entity, sets the state of its block from it (bed, pot, skull,
/// banner) and returns the entity for the 1.18+ list.
fn block_entity(nbt: &Value, cx: i32, cz: i32, blocks: &mut Blocks) -> Option<Value> {
    let Value::Compound(map) = nbt else {
        return None;
    };
    let mut map = map.clone();
    let id = match map.get("id") {
        Some(Value::String(s)) => block_entity_id(s),
        _ => return Some(Value::Compound(map)),
    };
    map.insert("id".to_owned(), Value::String(id.clone()));
    let int = |m: &HashMap<String, Value>, k: &str| m.get(k).and_then(crate::entities::as_int);
    let (Some(x), Some(y), Some(z)) = (int(&map, "x"), int(&map, "y"), int(&map, "z")) else {
        return Some(Value::Compound(map));
    };
    let (lx, lz) = (x - i64::from(cx) * 16, z - i64::from(cz) * 16);
    let local = (0..16).contains(&lx) && (0..16).contains(&lz);
    let (lx, ly, lz) = (lx as usize, y as i32, lz as usize);
    let current = local.then(|| blocks.get(lx, ly, lz).cloned()).flatten();
    let mut set = |s: BlockState| {
        if local {
            blocks.set(lx, ly, lz, s);
        }
    };
    match id.as_str() {
        "minecraft:bed" => {
            if let Some(mut s) = current.filter(|s| s.name == "minecraft:red_bed") {
                let c = int(&map, "color").unwrap_or(14).clamp(0, 15) as usize;
                s.name = format!("minecraft:{}_bed", COLORS[c]);
                set(s);
            }
        }
        "minecraft:flower_pot" => {
            if current.is_some_and(|s| s.name == "minecraft:flower_pot")
                && let Some(plant) = potted(&map)
            {
                set(BlockState::new(format!("minecraft:potted_{plant}")));
            }
        }
        "minecraft:skull" => {
            if let Some(s) = current.filter(|s| s.name.starts_with("minecraft:skeleton_")) {
                let (floor, wall) = match int(&map, "SkullType").unwrap_or(0) {
                    1 => ("wither_skeleton_skull", "wither_skeleton_wall_skull"),
                    2 => ("zombie_head", "zombie_wall_head"),
                    3 => ("player_head", "player_wall_head"),
                    4 => ("creeper_head", "creeper_wall_head"),
                    5 => ("dragon_head", "dragon_wall_head"),
                    _ => ("skeleton_skull", "skeleton_wall_skull"),
                };
                let new = if s.name.ends_with("_wall_skull") {
                    let mut n = BlockState::new(format!("minecraft:{wall}"));
                    n.properties = s.properties;
                    n
                } else {
                    let rot = int(&map, "Rot").unwrap_or(0).rem_euclid(16);
                    BlockState::new(format!("minecraft:{floor}")).with("rotation", rot.to_string())
                };
                set(new);
            }
            if let Some(owner) = map.remove("Owner") {
                map.insert("SkullOwner".to_owned(), owner);
            }
        }
        "minecraft:banner" => {
            // Dye damage numbers: 0 black … 15 white, the reverse of today's.
            let base = 15 - int(&map, "Base").unwrap_or(15).clamp(0, 15) as usize;
            if let Some(s) = current.filter(|s| s.name.starts_with("minecraft:white_")) {
                let mut n = s.clone();
                n.name = s.name.replacen("white_", &format!("{}_", COLORS[base]), 1);
                set(n);
            }
            if let Some(Value::List(layers)) = map.get("Patterns") {
                let layers = layers
                    .iter()
                    .filter_map(|l| {
                        let code = match field(l, "Pattern") {
                            Some(Value::String(s)) => s.as_str(),
                            _ => return None,
                        };
                        let color = field(l, "Color").and_then(crate::entities::as_int)?;
                        let mut out = HashMap::new();
                        out.insert(
                            "Pattern".to_owned(),
                            Value::String(format!("minecraft:{}", banner_pattern(code)?)),
                        );
                        out.insert(
                            "Color".to_owned(),
                            Value::Int(15 - color.clamp(0, 15) as i32),
                        );
                        Some(Value::Compound(out))
                    })
                    .collect();
                map.insert("Patterns".to_owned(), Value::List(layers));
            }
        }
        _ => {}
    }
    Some(Value::Compound(map))
}

/// The plant name of a pot's `Item` (a name or, before 1.8, a number) and `Data`.
fn potted(map: &HashMap<String, Value>) -> Option<String> {
    let data = map
        .get("Data")
        .and_then(crate::entities::as_int)
        .unwrap_or(0);
    let item = match map.get("Item")? {
        Value::String(s) => s.strip_prefix("minecraft:").unwrap_or(s).to_owned(),
        v => match crate::entities::as_int(v)? {
            6 => "sapling",
            31 => "tallgrass",
            32 => "deadbush",
            37 => "yellow_flower",
            38 => "red_flower",
            39 => "brown_mushroom",
            40 => "red_mushroom",
            81 => "cactus",
            _ => return None,
        }
        .to_owned(),
    };
    Some(match item.as_str() {
        "sapling" => format!(
            "{}_sapling",
            WOODS.get(data as usize).copied().unwrap_or("oak")
        ),
        "red_flower" => ids::flatten(38, data as u8)
            .name
            .trim_start_matches("minecraft:")
            .to_owned(),
        "yellow_flower" => "dandelion".to_owned(),
        "tallgrass" if data == 2 => "fern".to_owned(),
        "deadbush" | "tallgrass" => "dead_bush".to_owned(),
        "brown_mushroom" | "red_mushroom" | "cactus" => item,
        _ => return None,
    })
}

/// Today's name of a banner pattern code of 1.8–1.20.4 saves (`bs` → `stripe_bottom`).
fn banner_pattern(code: &str) -> Option<&'static str> {
    Some(match code {
        "b" => "base",
        "bl" => "square_bottom_left",
        "br" => "square_bottom_right",
        "tl" => "square_top_left",
        "tr" => "square_top_right",
        "bs" => "stripe_bottom",
        "ts" => "stripe_top",
        "ls" => "stripe_left",
        "rs" => "stripe_right",
        "cs" => "stripe_center",
        "ms" => "stripe_middle",
        "drs" => "stripe_downright",
        "dls" => "stripe_downleft",
        "ss" => "small_stripes",
        "cr" => "cross",
        "sc" => "straight_cross",
        "bt" => "triangle_bottom",
        "tt" => "triangle_top",
        "bts" => "triangles_bottom",
        "tts" => "triangles_top",
        "ld" => "diagonal_left",
        "rd" => "diagonal_right",
        "lud" => "diagonal_up_left",
        "rud" => "diagonal_up_right",
        "mc" => "circle",
        "mr" => "rhombus",
        "vh" => "half_vertical",
        "hh" => "half_horizontal",
        "vhr" => "half_vertical_right",
        "hhb" => "half_horizontal_bottom",
        "bo" => "border",
        "cbo" => "curly_border",
        "gra" => "gradient",
        "gru" => "gradient_up",
        "bri" => "bricks",
        "glb" => "globe",
        "cre" => "creeper",
        "sku" => "skull",
        "flo" => "flower",
        "moj" => "mojang",
        "pig" => "piglin",
        _ => return None,
    })
}

/// Settles what depends on the block above or below: door halves share facing, open,
/// hinge and powered; a tall plant's upper half takes the lower half's name; grass, podzol
/// and mycelium are snowy under snow.
fn fix_vertical(blocks: &mut Blocks) {
    let ys: Vec<i8> = blocks.sections.keys().copied().collect();
    let mut changes = Vec::new();
    for sy in ys {
        for i in 0..4096 {
            let (x, y, z) = (i % 16, i32::from(sy) * 16 + (i / 256) as i32, (i / 16) % 16);
            let Some(s) = blocks.get(x, y, z) else {
                continue;
            };
            let name = s.name.as_str();
            let half = s.properties.get("half").map(String::as_str);
            if name.ends_with("_door") {
                let other_y = if half == Some("upper") { y - 1 } else { y + 1 };
                if let Some(o) = blocks.get(x, other_y, z).filter(|o| o.name == s.name) {
                    let mut n = s.clone();
                    for key in ["facing", "open", "hinge", "powered"] {
                        if !n.properties.contains_key(key)
                            && let Some(v) = o.properties.get(key)
                        {
                            n.properties.insert(key.to_owned(), v.clone());
                        }
                    }
                    changes.push((x, y, z, n));
                }
            } else if name == UPPER_PLANT {
                let below = blocks
                    .get(x, y - 1, z)
                    .filter(|b| b.properties.get("half").map(String::as_str) == Some("lower"))
                    .map(|b| b.name.clone())
                    .unwrap_or_else(|| "minecraft:tall_grass".to_owned());
                changes.push((x, y, z, BlockState::new(below).with("half", "upper")));
            } else if matches!(
                name,
                "minecraft:grass_block" | "minecraft:podzol" | "minecraft:mycelium"
            ) && blocks.get(x, y + 1, z).is_some_and(|a| {
                matches!(a.name.as_str(), "minecraft:snow" | "minecraft:snow_block")
            }) {
                changes.push((x, y, z, s.clone().with("snowy", "true")));
            }
        }
    }
    for (x, y, z, s) in changes {
        blocks.set(x, y, z, s);
    }
}
