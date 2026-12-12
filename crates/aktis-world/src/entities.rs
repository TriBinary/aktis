//! Reading entities from the entity region files (`entities/r.X.Z.mca`, 1.17+).
//!
//! Kept: the entity types whose look is data-driven (M4): paintings, item frames, glow item
//! frames, block displays, item displays and (M16 task 8) text displays; since M17 also
//! armor stands and the common mobs (see [`crate::living`]), whose geometry is Aktis's own
//! (ADR 0035). Item stacks carry the components that change their look
//! ([`ItemComponents`]). Other types are counted and skipped.
//!
//! Each chunk's NBT is `{DataVersion, Position: [I; x, z], Entities: [...]}`; entities are
//! parsed from generic NBT values so key spellings from before and after the 1.21.5 / 26.x
//! renames both work (`block_pos` or `TileX/Y/Z`, `facing` or `Facing`, block states as
//! `{Name, Properties}` or `{id, properties}`). Riders (`Passengers`) are included.

use std::collections::BTreeMap;
use std::fs::File;
use std::path::Path;
use std::sync::Arc;

use aktis_assets::{CustomModelData, Direction, DyeColor, ItemComponents};
use fastnbt::Value;
use glam::{DVec3, IVec3, Mat4, Quat, Vec3, Vec4};

use crate::block_entities::{BannerLayer, Profile, banner_layers, pot_sherds, profile};
use crate::living::{ArmorStand, Mob, PlayerData, armor_stand, mob, mob_kind};
use crate::maps::MapPicture;
use crate::text::{TextSpan, read_component};
use crate::{BlockState, Selection, WorldError};

/// An entity Aktis can draw.
#[derive(Debug, Clone, PartialEq)]
pub struct Entity {
    /// Entity type id, e.g. `minecraft:painting`.
    pub id: String,
    /// Position (`Pos`) in world coordinates.
    pub pos: DVec3,
    /// `Rotation`: yaw and pitch in degrees (Minecraft convention, see `aktis_scene::Camera`).
    pub rotation: [f32; 2],
    /// Type-specific data.
    pub kind: EntityKind,
}

/// The data of each supported entity type.
#[derive(Debug, Clone, PartialEq)]
pub enum EntityKind {
    /// `minecraft:painting`.
    Painting(Painting),
    /// `minecraft:item_frame` and `minecraft:glow_item_frame`.
    ItemFrame(ItemFrame),
    /// `minecraft:block_display`.
    BlockDisplay(BlockDisplay),
    /// `minecraft:item_display`.
    ItemDisplay(ItemDisplay),
    /// `minecraft:text_display`.
    TextDisplay(TextDisplay),
    /// One of the mobs Aktis draws (M17).
    Mob(Mob),
    /// `minecraft:armor_stand` (M17).
    ArmorStand(ArmorStand),
    /// A player from the save's player files (M17, [`crate::World::load_players`]).
    Player(PlayerData),
}

/// A painting.
#[derive(Debug, Clone, PartialEq)]
pub struct Painting {
    /// The variant (`variant`); `None` if missing or unreadable.
    pub variant: Option<PaintingRef>,
    /// Direction the painting faces (out of the wall).
    pub facing: Direction,
    /// The block the painting hangs in (its anchor).
    pub block_pos: IVec3,
}

/// Which painting variant a painting shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaintingRef {
    /// A registry id, e.g. `minecraft:kebab`, looked up in the jar's data.
    Id(String),
    /// A variant given in full: written inline in the save, or a datapack's variant that
    /// [`crate::World::load_entities`] resolved (M17).
    Inline(aktis_assets::PaintingVariant),
}

/// An item frame.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemFrame {
    /// A glow item frame.
    pub glow: bool,
    /// Direction the frame faces (out of the block it's attached to).
    pub facing: Direction,
    /// The block the frame occupies.
    pub block_pos: IVec3,
    /// The framed item, if any.
    pub item: Option<ItemStack>,
    /// Item rotation in 45° steps, 0–7.
    pub item_rotation: u8,
    /// The frame itself is invisible (only the item shows).
    pub invisible: bool,
}

/// An item.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemStack {
    /// Item id, e.g. `minecraft:diamond_sword`.
    pub id: String,
    /// Stack size.
    pub count: i32,
    /// The components that change its look (`components`, or the older `tag`).
    pub components: ItemComponents,
    /// A filled map's picture (`map_id`'s file), read for framed maps by
    /// [`crate::World::load_entities`]; shared by every stack showing that map.
    pub map: Option<Arc<MapPicture>>,
    /// What the game's special item renderers read (banner layers, profile, sherds).
    pub block_data: ItemBlockData,
}

/// The parts of an item that its special renderer draws (M17 task 6): a banner's or
/// shield's layers and a shield's base colour, a player head's profile, a decorated pot's
/// sherds. Read from the components (`banner_patterns`, `base_color`, `profile`,
/// `pot_decorations`) or the older `tag` (`BlockEntityTag.Patterns` and `Base`,
/// `SkullOwner`, `BlockEntityTag.sherds`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct ItemBlockData {
    /// Banner pattern layers from the bottom up.
    pub banner_patterns: Vec<BannerLayer>,
    /// A shield's base colour (a banner's is in its item id).
    pub base_color: Option<DyeColor>,
    /// A player head's profile.
    pub profile: Option<Profile>,
    /// A decorated pot's sides (back, left, right, front); `None` for a plain pot.
    pub pot_sherds: Option<[String; 4]>,
}

impl ItemStack {
    /// One plain item with no components.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            count: 1,
            components: ItemComponents::default(),
            map: None,
            block_data: ItemBlockData::default(),
        }
    }

    /// Whether it is a filled map.
    pub fn is_filled_map(&self) -> bool {
        matches!(self.id.as_str(), "minecraft:filled_map" | "filled_map")
    }
}

/// A block display.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockDisplay {
    /// The displayed block state.
    pub state: BlockState,
    /// Transform and billboard.
    pub display: Display,
}

/// An item display.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemDisplay {
    /// The displayed item, if any.
    pub item: Option<ItemStack>,
    /// `item_display` context: `none`, `fixed`, `ground`, `gui`, `head`, … (default `none`).
    pub mode: String,
    /// Transform and billboard.
    pub display: Display,
}

/// A text display.
#[derive(Debug, Clone, PartialEq)]
pub struct TextDisplay {
    /// `text`.
    pub text: Vec<TextSpan>,
    /// `line_width`: lines wrap at this many font px (default 200).
    pub line_width: u32,
    /// `background` as ARGB (default `0x40000000`, a quarter-opaque black).
    pub background: u32,
    /// `default_background`: the game's default background instead of `background`.
    pub default_background: bool,
    /// `text_opacity` 0–255 (default 255).
    pub text_opacity: u8,
    /// `shadow`: text with a drop shadow.
    pub shadow: bool,
    /// `see_through`: visible through blocks in the game (not used by Aktis).
    pub see_through: bool,
    /// `alignment` of the lines.
    pub alignment: TextAlign,
    /// `brightness`' block light, if the display overrides its light.
    pub brightness: Option<u8>,
    /// Transform and billboard.
    pub display: Display,
}

/// How a text display's lines line up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextAlign {
    /// Centred (the default).
    #[default]
    Center,
    /// Against the left edge.
    Left,
    /// Against the right edge.
    Right,
}

/// What display entities share.
#[derive(Debug, Clone, PartialEq)]
pub struct Display {
    /// `transformation` as one matrix (translation · left rotation · scale · right rotation,
    /// or the stored 4×4 matrix), applied in the entity's own frame after `Rotation`.
    pub transformation: Mat4,
    /// How the display turns towards the camera.
    pub billboard: Billboard,
}

/// Display entity billboard mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Billboard {
    /// Keeps its rotation (`fixed`, the default).
    #[default]
    Fixed,
    /// Turns around the vertical axis towards the camera.
    Vertical,
    /// Tilts around the horizontal axis towards the camera.
    Horizontal,
    /// Always faces the camera.
    Center,
}

/// What happened while reading entities.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EntityStats {
    /// Entity chunks read.
    pub chunks: usize,
    /// Entity chunks that failed to read or decode (logged).
    pub failed_chunks: usize,
    /// Entities kept (supported types inside the selection).
    pub kept: usize,
    /// Entities of other types (other mobs, minecarts, dropped items, …), skipped.
    pub skipped: usize,
    /// Supported entities whose data couldn't be read (logged), skipped.
    pub invalid: usize,
    /// Map pictures read for framed maps.
    pub maps: usize,
}

/// Reads the supported entities inside `selection` from the entity region files in `dir`
/// (`Entities`), or from the chunk region files of a save before 20w45a, which keep them in
/// `Level.Entities` (M18 task 7; before 1.13 through [`crate::legacy::modernize_entity`]). A missing folder or region file just means no entities.
pub(crate) fn load(
    dir: &Path,
    selection: &Selection,
) -> Result<(Vec<Entity>, EntityStats), WorldError> {
    load_in(dir, selection, selection.chunks())
}

/// [`load`] reading only the entity chunks `chunks` (an area that moves, M22 task 1).
pub(crate) fn load_in(
    dir: &Path,
    selection: &Selection,
    chunks: impl IntoIterator<Item = (i32, i32)>,
) -> Result<(Vec<Entity>, EntityStats), WorldError> {
    let mut by_region: BTreeMap<(i32, i32), Vec<(i32, i32)>> = BTreeMap::new();
    for (cx, cz) in chunks {
        by_region
            .entry((cx.div_euclid(32), cz.div_euclid(32)))
            .or_default()
            .push((cx, cz));
    }
    let mut entities = Vec::new();
    let mut stats = EntityStats::default();
    for ((rx, rz), chunks) in by_region {
        let path = dir.join(format!("r.{rx}.{rz}.mca"));
        let mut region = match File::open(&path) {
            Ok(f) => match fastanvil::Region::from_stream(f) {
                Ok(r) => r,
                Err(e) => {
                    log::warn!("{}: {e}", path.display());
                    stats.failed_chunks += chunks.len();
                    continue;
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        for (cx, cz) in chunks {
            let bytes = match crate::region::read_chunk(&mut region, dir, cx, cz) {
                Ok(Some(b)) => b,
                Ok(None) => continue,
                Err(e) => {
                    log::warn!("entity chunk {cx},{cz} in {}: {e}", path.display());
                    stats.failed_chunks += 1;
                    continue;
                }
            };
            let root: Value = match fastnbt::from_bytes(&bytes) {
                Ok(v) => v,
                Err(e) => {
                    log::warn!("entity chunk {cx},{cz}: bad NBT: {e}");
                    stats.failed_chunks += 1;
                    continue;
                }
            };
            stats.chunks += 1;
            let list = get(&root, &["Entities"])
                .or_else(|| get(&root, &["Level"]).and_then(|l| get(l, &["Entities"])));
            // Before 1.13 (M22 task 8): old ids, 2D item-frame facing, old painting names.
            let pre_flattening = get(&root, &["Level"]).is_some()
                && int(&root, &["DataVersion"])
                    .is_none_or(|v| v < i64::from(crate::legacy::FLATTENING));
            if let Some(Value::List(list)) = list {
                for e in list {
                    if pre_flattening {
                        let mut e = e.clone();
                        crate::legacy::modernize_entity(&mut e);
                        collect(&e, selection, &mut entities, &mut stats);
                    } else {
                        collect(e, selection, &mut entities, &mut stats);
                    }
                }
            }
        }
    }
    log::info!(
        "entities: {} kept, {} other types skipped, {} invalid, {} chunks ({} failed)",
        stats.kept,
        stats.skipped,
        stats.invalid,
        stats.chunks,
        stats.failed_chunks
    );
    Ok((entities, stats))
}

/// Adds `nbt` (and its passengers) to `out` if supported and inside `selection`.
fn collect(nbt: &Value, selection: &Selection, out: &mut Vec<Entity>, stats: &mut EntityStats) {
    if let Some(Value::List(riders)) = get(nbt, &["Passengers"]) {
        for r in riders {
            collect(r, selection, out, stats);
        }
    }
    let Some(id) = string(nbt, &["id"]) else {
        stats.invalid += 1;
        return;
    };
    if !is_supported(&id) {
        stats.skipped += 1;
        return;
    }
    match parse_entity(&id, nbt) {
        Some(e) => {
            if selection.contains(e.pos.floor().as_ivec3()) {
                stats.kept += 1;
                out.push(e);
            }
        }
        None => {
            log::warn!("entity {id}: unreadable data, skipped");
            stats.invalid += 1;
        }
    }
}

pub(crate) fn is_supported(id: &str) -> bool {
    let short = id.strip_prefix("minecraft:").unwrap_or(id);
    mob_kind(short).is_some()
        || matches!(
            short,
            "painting"
                | "item_frame"
                | "glow_item_frame"
                | "block_display"
                | "item_display"
                | "text_display"
                | "armor_stand"
        )
}

/// Parses one supported entity; `None` if required data is missing.
pub(crate) fn parse_entity(id: &str, nbt: &Value) -> Option<Entity> {
    let pos = doubles(get(nbt, &["Pos"])?, 3)?;
    let pos = DVec3::new(pos[0], pos[1], pos[2]);
    let rotation = match get(nbt, &["Rotation"]).and_then(|v| floats(v, 2)) {
        Some(r) => [r[0], r[1]],
        None => [0.0, 0.0],
    };
    let short = id.strip_prefix("minecraft:").unwrap_or(id);
    let kind = match short {
        "painting" => EntityKind::Painting(Painting {
            variant: painting_ref(nbt),
            facing: horizontal_facing(int(nbt, &["facing", "Facing"])?)?,
            block_pos: block_pos(nbt).unwrap_or_else(|| pos.floor().as_ivec3()),
        }),
        "item_frame" | "glow_item_frame" => EntityKind::ItemFrame(ItemFrame {
            glow: short == "glow_item_frame",
            facing: facing_3d(int(nbt, &["Facing", "facing"])?)?,
            block_pos: block_pos(nbt).unwrap_or_else(|| pos.floor().as_ivec3()),
            item: get(nbt, &["Item"]).and_then(item_stack),
            item_rotation: int(nbt, &["ItemRotation"]).unwrap_or(0).rem_euclid(8) as u8,
            invisible: int(nbt, &["Invisible"]).unwrap_or(0) != 0,
        }),
        "block_display" => EntityKind::BlockDisplay(BlockDisplay {
            state: block_state(get(nbt, &["block_state"])?)?,
            display: display(nbt),
        }),
        "item_display" => EntityKind::ItemDisplay(ItemDisplay {
            item: get(nbt, &["item"]).and_then(item_stack),
            mode: string(nbt, &["item_display"]).unwrap_or_else(|| "none".to_owned()),
            display: display(nbt),
        }),
        "text_display" => EntityKind::TextDisplay(TextDisplay {
            text: get(nbt, &["text"]).map(read_component).unwrap_or_default(),
            line_width: int(nbt, &["line_width"]).map_or(200, |w| w.clamp(0, 4096) as u32),
            background: int(nbt, &["background"]).map_or(0x4000_0000, |b| b as u32),
            default_background: int(nbt, &["default_background"]).unwrap_or(0) != 0,
            text_opacity: int(nbt, &["text_opacity"]).map_or(255, |o| o as u8),
            shadow: int(nbt, &["shadow"]).unwrap_or(0) != 0,
            see_through: int(nbt, &["see_through"]).unwrap_or(0) != 0,
            alignment: match string(nbt, &["alignment"]).as_deref() {
                Some("left") => TextAlign::Left,
                Some("right") => TextAlign::Right,
                _ => TextAlign::Center,
            },
            brightness: get(nbt, &["brightness"])
                .and_then(|b| int(b, &["block"]))
                .map(|b| b.clamp(0, 15) as u8),
            display: display(nbt),
        }),
        "armor_stand" => EntityKind::ArmorStand(armor_stand(nbt)),
        other => EntityKind::Mob(mob(mob_kind(other)?, nbt)),
    };
    Some(Entity {
        id: format!("minecraft:{short}"),
        pos,
        rotation,
        kind,
    })
}

/// A painting's `variant` (also `Variant`, `Motive`): an id, or an inline variant
/// (`{asset_id, width, height}`, 1.21.5+).
fn painting_ref(nbt: &Value) -> Option<PaintingRef> {
    match get(nbt, &["variant", "Variant", "Motive"])? {
        Value::String(id) => Some(PaintingRef::Id(id.clone())),
        v @ Value::Compound(_) => {
            let asset = string(v, &["asset_id"])?;
            let size = |k: &str| int(v, &[k]).unwrap_or(0);
            match aktis_assets::PaintingVariant::from_parts(&asset, size("width"), size("height")) {
                Ok(variant) => Some(PaintingRef::Inline(variant)),
                Err(e) => {
                    log::warn!("inline painting variant {asset}: {e}");
                    None
                }
            }
        }
        _ => None,
    }
}

/// The first of `keys` present in compound `v`.
pub(crate) fn get<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    let Value::Compound(map) = v else { return None };
    keys.iter().find_map(|k| map.get(*k))
}

pub(crate) fn string(v: &Value, keys: &[&str]) -> Option<String> {
    match get(v, keys)? {
        Value::String(s) => Some(s.clone()),
        _ => None,
    }
}

/// An integer of any NBT width.
pub(crate) fn int(v: &Value, keys: &[&str]) -> Option<i64> {
    as_int(get(v, keys)?)
}

pub(crate) fn as_int(v: &Value) -> Option<i64> {
    match v {
        Value::Byte(x) => Some(i64::from(*x)),
        Value::Short(x) => Some(i64::from(*x)),
        Value::Int(x) => Some(i64::from(*x)),
        Value::Long(x) => Some(*x),
        _ => None,
    }
}

pub(crate) fn as_float(v: &Value) -> Option<f64> {
    match v {
        Value::Float(x) => Some(f64::from(*x)),
        Value::Double(x) => Some(*x),
        other => as_int(other).map(|x| x as f64),
    }
}

/// A list of exactly `n` numbers.
pub(crate) fn doubles(v: &Value, n: usize) -> Option<Vec<f64>> {
    let Value::List(items) = v else { return None };
    (items.len() == n)
        .then(|| items.iter().map(as_float).collect::<Option<Vec<_>>>())
        .flatten()
}

pub(crate) fn floats(v: &Value, n: usize) -> Option<Vec<f32>> {
    doubles(v, n).map(|d| d.into_iter().map(|x| x as f32).collect())
}

/// `block_pos: [I; x, y, z]` (1.21.5+) or `TileX/TileY/TileZ`.
fn block_pos(v: &Value) -> Option<IVec3> {
    if let Some(Value::IntArray(a)) = get(v, &["block_pos"])
        && a.len() == 3
    {
        return Some(IVec3::new(a[0], a[1], a[2]));
    }
    Some(IVec3::new(
        int(v, &["TileX"])? as i32,
        int(v, &["TileY"])? as i32,
        int(v, &["TileZ"])? as i32,
    ))
}

/// Horizontal facing byte (paintings): 0 south, 1 west, 2 north, 3 east.
fn horizontal_facing(b: i64) -> Option<Direction> {
    Some(match b {
        0 => Direction::South,
        1 => Direction::West,
        2 => Direction::North,
        3 => Direction::East,
        _ => return None,
    })
}

/// 3D facing byte (item frames): 0 down, 1 up, 2 north, 3 south, 4 west, 5 east.
fn facing_3d(b: i64) -> Option<Direction> {
    Some(match b {
        0 => Direction::Down,
        1 => Direction::Up,
        2 => Direction::North,
        3 => Direction::South,
        4 => Direction::West,
        5 => Direction::East,
        _ => return None,
    })
}

/// `{id, count, components}` (1.20.5+) or `{id, Count, tag}`; `None` for air or an empty
/// compound.
pub(crate) fn item_stack(v: &Value) -> Option<ItemStack> {
    let id = string(v, &["id"])?;
    if id == "minecraft:air" || id.is_empty() {
        return None;
    }
    let count = int(v, &["count", "Count"]).unwrap_or(1) as i32;
    let (components, block_data) = match (get(v, &["components"]), get(v, &["tag"])) {
        (Some(c), _) => (components(c), block_data(c)),
        (None, Some(tag)) => (old_components(tag), old_block_data(tag)),
        (None, None) => Default::default(),
    };
    Some(ItemStack {
        id,
        count,
        components,
        map: None,
        block_data,
    })
}

/// The special renderers' data from 1.20.5+ `components`.
fn block_data(c: &Value) -> ItemBlockData {
    let get = |name: &str| get(c, &[&format!("minecraft:{name}"), name]);
    ItemBlockData {
        banner_patterns: get("banner_patterns")
            .map(banner_layers)
            .unwrap_or_default(),
        base_color: match get("base_color") {
            Some(Value::String(s)) => DyeColor::from_name(s),
            _ => None,
        },
        profile: get("profile").and_then(profile),
        pot_sherds: get("pot_decorations").map(pot_sherds),
    }
}

/// The special renderers' data from a pre-1.20.5 `tag`.
fn old_block_data(tag: &Value) -> ItemBlockData {
    let be = get(tag, &["BlockEntityTag"]);
    ItemBlockData {
        banner_patterns: be
            .and_then(|b| get(b, &["Patterns"]))
            .map(banner_layers)
            .unwrap_or_default(),
        base_color: be
            .and_then(|b| int(b, &["Base"]))
            .and_then(DyeColor::from_id),
        profile: get(tag, &["SkullOwner"]).and_then(profile),
        pot_sherds: be.and_then(|b| get(b, &["sherds"])).map(pot_sherds),
    }
}

/// An RGB colour from an (A)RGB integer.
fn rgb_int(v: &Value) -> Option<[u8; 3]> {
    let c = as_int(v)? as u32;
    Some([(c >> 16) as u8, (c >> 8) as u8, c as u8])
}

/// An RGB colour from an integer or a list of three 0..1 floats.
fn rgb(v: &Value) -> Option<[u8; 3]> {
    if let Some(c) = rgb_int(v) {
        return Some(c);
    }
    let f = doubles(v, 3)?;
    Some(std::array::from_fn(|i| {
        (f[i].clamp(0.0, 1.0) * 255.0).round() as u8
    }))
}

/// 1.20.5+ `components`: `{"minecraft:dyed_color": …, …}` (removed components, `!name`,
/// are skipped).
fn components(v: &Value) -> ItemComponents {
    let mut out = ItemComponents::default();
    let Value::Compound(map) = v else { return out };
    for (key, value) in map {
        if key.starts_with('!') {
            continue;
        }
        let name = if key.contains(':') {
            key.clone()
        } else {
            format!("minecraft:{key}")
        };
        match name.strip_prefix("minecraft:").unwrap_or("") {
            // An integer since 1.21.5, `{rgb}` before.
            "dyed_color" => {
                out.dyed_color = rgb_int(value).or_else(|| get(value, &["rgb"]).and_then(rgb_int))
            }
            "custom_model_data" => out.custom_model_data = custom_model_data(value),
            "map_id" => out.map_id = as_int(value).map(|i| i as i32),
            "map_color" => out.map_color = rgb_int(value),
            "item_model" => {
                if let Value::String(m) = value {
                    out.item_model = Some(m.clone());
                }
            }
            "potion_contents" => out.potion_color = get(value, &["custom_color"]).and_then(rgb_int),
            "equippable" => out.equipment_asset = string(value, &["asset_id"]),
            _ => {}
        }
        out.present.insert(name);
    }
    out
}

/// `custom_model_data`: `{floats, flags, strings, colors}` (1.21.4+) or one integer (before,
/// read as `floats[0]`).
fn custom_model_data(v: &Value) -> CustomModelData {
    if let Some(i) = as_int(v) {
        return CustomModelData {
            floats: vec![i as f32],
            ..Default::default()
        };
    }
    let list = |key: &str| match get(v, &[key]) {
        Some(Value::List(items)) => items.as_slice(),
        _ => &[],
    };
    CustomModelData {
        floats: list("floats")
            .iter()
            .filter_map(as_float)
            .map(|f| f as f32)
            .collect(),
        flags: list("flags")
            .iter()
            .filter_map(as_int)
            .map(|b| b != 0)
            .collect(),
        strings: list("strings")
            .iter()
            .filter_map(|s| match s {
                Value::String(s) => Some(s.clone()),
                _ => None,
            })
            .collect(),
        colors: list("colors").iter().filter_map(rgb).collect(),
    }
}

/// Before 1.20.5: the item's `tag` (`display.color`, `display.MapColor`, `CustomModelData`,
/// `map`, `CustomPotionColor`), named as the components they became.
fn old_components(tag: &Value) -> ItemComponents {
    let mut out = ItemComponents::default();
    let mut mark = |name: &str| {
        out.present.insert(format!("minecraft:{name}"));
    };
    let display = get(tag, &["display"]);
    let dyed = display.and_then(|d| get(d, &["color"])).and_then(rgb_int);
    let map_color = display
        .and_then(|d| get(d, &["MapColor"]))
        .and_then(rgb_int);
    let cmd = int(tag, &["CustomModelData"]);
    let map_id = int(tag, &["map"]);
    let potion = get(tag, &["CustomPotionColor"]).and_then(rgb_int);
    for (name, here) in [
        ("dyed_color", dyed.is_some()),
        ("map_color", map_color.is_some()),
        ("custom_model_data", cmd.is_some()),
        ("map_id", map_id.is_some()),
        ("potion_contents", potion.is_some()),
    ] {
        if here {
            mark(name);
        }
    }
    out.dyed_color = dyed;
    out.map_color = map_color;
    out.custom_model_data.floats = cmd.map(|c| vec![c as f32]).unwrap_or_default();
    out.map_id = map_id.map(|m| m as i32);
    out.potion_color = potion;
    out
}

/// `{Name, Properties}` or `{id, properties}`.
fn block_state(v: &Value) -> Option<BlockState> {
    let name = string(v, &["Name", "id"])?;
    let mut state = BlockState::new(name);
    if let Some(Value::Compound(props)) = get(v, &["Properties", "properties"]) {
        for (k, val) in props {
            if let Value::String(s) = val {
                state = state.with(k.clone(), s.clone());
            }
        }
    }
    Some(state)
}

fn display(nbt: &Value) -> Display {
    Display {
        transformation: get(nbt, &["transformation"])
            .and_then(transformation)
            .unwrap_or(Mat4::IDENTITY),
        billboard: match string(nbt, &["billboard"]).as_deref() {
            Some("vertical") => Billboard::Vertical,
            Some("horizontal") => Billboard::Horizontal,
            Some("center") => Billboard::Center,
            _ => Billboard::Fixed,
        },
    }
}

/// `transformation`: a list of 16 floats (row-major 4×4) or `{translation, left_rotation,
/// scale, right_rotation}` → translation · left · scale · right.
fn transformation(v: &Value) -> Option<Mat4> {
    if let Some(m) = floats(v, 16) {
        let rows = |r: usize| Vec4::new(m[4 * r], m[4 * r + 1], m[4 * r + 2], m[4 * r + 3]);
        return Some(Mat4::from_cols(rows(0), rows(1), rows(2), rows(3)).transpose());
    }
    let vec3 = |key: &str, default: Vec3| {
        get(v, &[key])
            .and_then(|x| floats(x, 3))
            .map_or(default, |f| Vec3::new(f[0], f[1], f[2]))
    };
    let translation = vec3("translation", Vec3::ZERO);
    let scale = vec3("scale", Vec3::ONE);
    let left = get(v, &["left_rotation"]).map_or(Some(Quat::IDENTITY), rotation)?;
    let right = get(v, &["right_rotation"]).map_or(Some(Quat::IDENTITY), rotation)?;
    Some(
        Mat4::from_translation(translation)
            * Mat4::from_quat(left)
            * Mat4::from_scale(scale)
            * Mat4::from_quat(right),
    )
}

/// A rotation as a quaternion list `[x, y, z, w]` or `{angle, axis: [x, y, z]}` (radians).
fn rotation(v: &Value) -> Option<Quat> {
    if let Some(q) = floats(v, 4) {
        return Some(Quat::from_xyzw(q[0], q[1], q[2], q[3]).normalize());
    }
    let angle = as_float(get(v, &["angle"])?)? as f32;
    let axis = floats(get(v, &["axis"])?, 3)?;
    let axis = Vec3::new(axis[0], axis[1], axis[2]).try_normalize()?;
    Some(Quat::from_axis_angle(axis, angle))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::level::tests::compound;
    use fastnbt::IntArray;

    pub(crate) fn s(v: &str) -> Value {
        Value::String(v.into())
    }

    pub(crate) fn pos(x: f64, y: f64, z: f64) -> Value {
        Value::List(vec![Value::Double(x), Value::Double(y), Value::Double(z)])
    }

    fn floats_v(f: &[f32]) -> Value {
        Value::List(f.iter().map(|&x| Value::Float(x)).collect())
    }

    #[test]
    fn paintings_in_old_and_new_forms() {
        let new = compound(vec![
            ("id", s("minecraft:painting")),
            ("Pos", pos(10.5, 65.5, -3.03)),
            ("Rotation", floats_v(&[180.0, 0.0])),
            ("facing", Value::Byte(2)),
            ("variant", s("minecraft:kebab")),
            (
                "block_pos",
                Value::IntArray(IntArray::new(vec![10, 65, -3])),
            ),
        ]);
        let e = parse_entity("minecraft:painting", &new).unwrap();
        assert_eq!(e.pos, DVec3::new(10.5, 65.5, -3.03));
        assert_eq!(e.rotation, [180.0, 0.0]);
        assert_eq!(
            e.kind,
            EntityKind::Painting(Painting {
                variant: Some(PaintingRef::Id("minecraft:kebab".into())),
                facing: Direction::North,
                block_pos: IVec3::new(10, 65, -3),
            })
        );
        let old = compound(vec![
            ("id", s("minecraft:painting")),
            ("Pos", pos(1.0, 2.0, 3.0)),
            ("Facing", Value::Byte(3)),
            ("Motive", s("minecraft:wasteland")),
            ("TileX", Value::Int(4)),
            ("TileY", Value::Int(5)),
            ("TileZ", Value::Int(6)),
        ]);
        let EntityKind::Painting(p) = parse_entity("minecraft:painting", &old).unwrap().kind else {
            panic!("not a painting");
        };
        assert_eq!(
            (p.facing, p.block_pos, p.variant),
            (
                Direction::East,
                IVec3::new(4, 5, 6),
                Some(PaintingRef::Id("minecraft:wasteland".into()))
            )
        );
        // 1.21.5+ inline variants; a bad one reads as none.
        let inline = |w: i32| {
            compound(vec![
                ("Pos", pos(0.5, 0.5, 0.5)),
                ("facing", Value::Byte(0)),
                (
                    "variant",
                    compound(vec![
                        ("asset_id", s("pack:tall")),
                        ("width", Value::Int(w)),
                        ("height", Value::Int(3)),
                    ]),
                ),
            ])
        };
        let EntityKind::Painting(p) = parse_entity("painting", &inline(2)).unwrap().kind else {
            panic!("not a painting");
        };
        let Some(PaintingRef::Inline(v)) = p.variant else {
            panic!("not inline")
        };
        assert_eq!((v.width, v.height), (2, 3));
        assert_eq!(v.texture.to_string(), "pack:painting/tall");
        let EntityKind::Painting(p) = parse_entity("painting", &inline(0)).unwrap().kind else {
            panic!("not a painting");
        };
        assert_eq!(p.variant, None);
        // Without a facing it can't be placed.
        let broken = compound(vec![("Pos", pos(0.0, 0.0, 0.0))]);
        assert!(parse_entity("minecraft:painting", &broken).is_none());
    }

    #[test]
    fn item_components_in_new_and_old_forms() {
        let stack = compound(vec![
            ("id", s("minecraft:leather_helmet")),
            ("count", Value::Int(1)),
            (
                "components",
                compound(vec![
                    ("minecraft:dyed_color", Value::Int(0x00FF_8000)),
                    (
                        "minecraft:custom_model_data",
                        compound(vec![
                            ("floats", floats_v(&[2.5])),
                            ("flags", Value::List(vec![Value::Byte(0), Value::Byte(1)])),
                            ("strings", Value::List(vec![s("ruby")])),
                            (
                                "colors",
                                Value::List(vec![Value::Int(0x0A0B0C), floats_v(&[1.0, 0.0, 0.5])]),
                            ),
                        ]),
                    ),
                    ("minecraft:item_model", s("pack:hat")),
                    (
                        "minecraft:potion_contents",
                        compound(vec![("custom_color", Value::Int(-16711936))]),
                    ),
                    ("minecraft:map_id", Value::Int(4)),
                    ("enchantment_glint_override", Value::Byte(1)),
                    ("!minecraft:lore", compound(vec![])),
                ]),
            ),
        ]);
        let item = item_stack(&stack).unwrap();
        let c = &item.components;
        assert_eq!(c.dyed_color, Some([255, 128, 0]));
        assert_eq!(c.custom_model_data.floats, [2.5]);
        assert_eq!(c.custom_model_data.flags, [false, true]);
        assert_eq!(c.custom_model_data.strings, ["ruby"]);
        assert_eq!(c.custom_model_data.colors, [[10, 11, 12], [255, 0, 128]]);
        assert_eq!(c.item_model.as_deref(), Some("pack:hat"));
        assert_eq!(c.potion_color, Some([0, 255, 0]));
        assert_eq!(c.map_id, Some(4));
        assert!(c.has("enchantment_glint_override") && !c.has("lore"));

        // 1.20.5–1.21.4: `{rgb}` dye and an integer custom model data.
        let mid = compound(vec![
            ("id", s("minecraft:leather_boots")),
            (
                "components",
                compound(vec![
                    (
                        "minecraft:dyed_color",
                        compound(vec![("rgb", Value::Int(0x123456))]),
                    ),
                    ("minecraft:custom_model_data", Value::Int(7)),
                ]),
            ),
        ]);
        let c = item_stack(&mid).unwrap().components;
        assert_eq!(
            (c.dyed_color, c.custom_model_data.floats),
            (Some([0x12, 0x34, 0x56]), vec![7.0])
        );

        // Before 1.20.5: the `tag`, named as the components it became.
        let old = compound(vec![
            ("id", s("minecraft:filled_map")),
            ("Count", Value::Byte(1)),
            (
                "tag",
                compound(vec![
                    ("map", Value::Int(12)),
                    ("CustomModelData", Value::Int(3)),
                    (
                        "display",
                        compound(vec![("MapColor", Value::Int(0x46402E))]),
                    ),
                ]),
            ),
        ]);
        let item = item_stack(&old).unwrap();
        assert!(item.is_filled_map());
        let c = &item.components;
        assert_eq!(
            (c.map_id, c.map_color),
            (Some(12), Some([0x46, 0x40, 0x2E]))
        );
        assert_eq!(c.custom_model_data.floats, [3.0]);
        assert!(c.has("map_id") && c.has("custom_model_data") && !c.has("dyed_color"));
    }

    #[test]
    fn special_item_data_in_new_and_old_forms() {
        let layer = |p: &str, c: Value| compound(vec![("pattern", s(p)), ("color", c)]);
        let shield = compound(vec![
            ("id", s("minecraft:shield")),
            (
                "components",
                compound(vec![
                    ("minecraft:base_color", s("red")),
                    (
                        "minecraft:banner_patterns",
                        Value::List(vec![layer("minecraft:cross", s("white"))]),
                    ),
                ]),
            ),
        ]);
        let d = item_stack(&shield).unwrap().block_data;
        assert_eq!(d.base_color, Some(DyeColor::Red));
        assert_eq!(d.banner_patterns[0].pattern, "minecraft:cross");
        assert_eq!(d.banner_patterns[0].color, DyeColor::White);

        let head = compound(vec![
            ("id", s("minecraft:player_head")),
            (
                "components",
                compound(vec![
                    ("minecraft:profile", s("Alex")),
                    (
                        "minecraft:pot_decorations",
                        Value::List(vec![
                            s("minecraft:brick"),
                            s("minecraft:skull_pottery_sherd"),
                        ]),
                    ),
                ]),
            ),
        ]);
        let d = item_stack(&head).unwrap().block_data;
        assert_eq!(d.profile.unwrap().name.as_deref(), Some("Alex"));
        let sherds = d.pot_sherds.unwrap();
        assert_eq!(sherds[1], "minecraft:skull_pottery_sherd");
        assert_eq!(sherds[3], "minecraft:brick");

        // Before 1.20.5: `BlockEntityTag` and `SkullOwner`.
        let old = compound(vec![
            ("id", s("minecraft:shield")),
            (
                "tag",
                compound(vec![
                    (
                        "BlockEntityTag",
                        compound(vec![
                            ("Base", Value::Int(11)),
                            (
                                "Patterns",
                                Value::List(vec![compound(vec![
                                    ("Pattern", s("cr")),
                                    ("Color", Value::Int(0)),
                                ])]),
                            ),
                        ]),
                    ),
                    ("SkullOwner", s("Steve")),
                ]),
            ),
        ]);
        let d = item_stack(&old).unwrap().block_data;
        assert_eq!(d.base_color, Some(DyeColor::Blue));
        assert_eq!(d.banner_patterns.len(), 1);
        assert_eq!(d.profile.unwrap().name.as_deref(), Some("Steve"));
        assert_eq!(
            item_stack(&compound(vec![("id", s("minecraft:stone"))]))
                .unwrap()
                .block_data,
            ItemBlockData::default()
        );
    }

    #[test]
    fn text_displays_read_their_text_and_look() {
        let nbt = compound(vec![
            ("id", s("minecraft:text_display")),
            ("Pos", pos(1.5, 70.0, 2.5)),
            ("text", s("Hello")),
            ("line_width", Value::Int(50)),
            ("background", Value::Int(-16777216)),
            ("text_opacity", Value::Byte(-128)),
            ("shadow", Value::Byte(1)),
            ("alignment", s("left")),
            (
                "brightness",
                compound(vec![("block", Value::Int(12)), ("sky", Value::Int(15))]),
            ),
        ]);
        let EntityKind::TextDisplay(t) = parse_entity("minecraft:text_display", &nbt).unwrap().kind
        else {
            panic!("not a text display");
        };
        assert_eq!(crate::plain_text(&t.text), "Hello");
        assert_eq!(
            (t.line_width, t.background, t.text_opacity),
            (50, 0xFF00_0000, 128)
        );
        assert!(t.shadow && !t.see_through && !t.default_background);
        assert_eq!((t.alignment, t.brightness), (TextAlign::Left, Some(12)));
        // Defaults.
        let bare = compound(vec![("Pos", pos(0.0, 0.0, 0.0))]);
        let EntityKind::TextDisplay(t) =
            parse_entity("minecraft:text_display", &bare).unwrap().kind
        else {
            panic!()
        };
        assert!(t.text.is_empty());
        assert_eq!(
            (t.line_width, t.background, t.text_opacity),
            (200, 0x4000_0000, 255)
        );
        assert_eq!(
            (t.alignment, t.brightness, t.shadow),
            (TextAlign::Center, None, false)
        );
    }

    #[test]
    fn item_frames_with_items() {
        let frame = compound(vec![
            ("id", s("minecraft:glow_item_frame")),
            ("Pos", pos(0.5, 70.5, 0.97)),
            ("Facing", Value::Byte(2)),
            ("ItemRotation", Value::Byte(3)),
            (
                "Item",
                compound(vec![
                    ("id", s("minecraft:diamond")),
                    ("count", Value::Int(1)),
                ]),
            ),
            ("Invisible", Value::Byte(1)),
        ]);
        let e = parse_entity("minecraft:glow_item_frame", &frame).unwrap();
        assert_eq!(
            e.kind,
            EntityKind::ItemFrame(ItemFrame {
                glow: true,
                facing: Direction::North,
                block_pos: IVec3::new(0, 70, 0),
                item: Some(ItemStack::new("minecraft:diamond")),
                item_rotation: 3,
                invisible: true,
            })
        );
        let empty = compound(vec![
            ("Pos", pos(0.5, 70.5, 0.5)),
            ("Facing", Value::Byte(1)),
            ("Item", compound(vec![])),
        ]);
        let EntityKind::ItemFrame(f) = parse_entity("minecraft:item_frame", &empty).unwrap().kind
        else {
            panic!()
        };
        assert_eq!(
            (f.glow, f.facing, f.item, f.invisible),
            (false, Direction::Up, None, false)
        );
    }

    #[test]
    fn display_entities_and_transformations() {
        let block = compound(vec![
            ("Pos", pos(3.0, 64.0, 3.0)),
            ("Rotation", floats_v(&[45.0, 0.0])),
            (
                "block_state",
                compound(vec![
                    ("Name", s("minecraft:oak_stairs")),
                    ("Properties", compound(vec![("facing", s("east"))])),
                ]),
            ),
            (
                "transformation",
                compound(vec![
                    ("translation", floats_v(&[-0.5, 0.0, -0.5])),
                    ("left_rotation", floats_v(&[0.0, 0.0, 0.0, 1.0])),
                    ("scale", floats_v(&[2.0, 1.0, 1.0])),
                    (
                        "right_rotation",
                        compound(vec![
                            ("angle", Value::Float(std::f32::consts::FRAC_PI_2)),
                            ("axis", floats_v(&[0.0, 1.0, 0.0])),
                        ]),
                    ),
                ]),
            ),
            ("billboard", s("center")),
        ]);
        let e = parse_entity("minecraft:block_display", &block).unwrap();
        let EntityKind::BlockDisplay(d) = e.kind else {
            panic!()
        };
        assert_eq!(
            d.state,
            BlockState::new("minecraft:oak_stairs").with("facing", "east")
        );
        assert_eq!(d.display.billboard, Billboard::Center);
        // T · L · S · R: x → (rotate 90° about y) → −z → scale x only → −z → translate.
        let p = d.display.transformation.transform_point3(Vec3::X);
        assert!((p - Vec3::new(-0.5, 0.0, -1.5)).length() < 1e-5, "{p}");

        // 26.x-style block state and a row-major matrix (a translation by (1, 2, 3)).
        let matrix = floats_v(&[
            1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 2.0, 0.0, 0.0, 1.0, 3.0, 0.0, 0.0, 0.0, 1.0,
        ]);
        let new = compound(vec![
            ("Pos", pos(0.0, 0.0, 0.0)),
            (
                "block_state",
                compound(vec![
                    ("id", s("minecraft:stone")),
                    ("properties", compound(vec![])),
                ]),
            ),
            ("transformation", matrix),
        ]);
        let EntityKind::BlockDisplay(d) = parse_entity("block_display", &new).unwrap().kind else {
            panic!()
        };
        assert_eq!(d.state, BlockState::new("minecraft:stone"));
        assert_eq!(
            d.display.transformation.transform_point3(Vec3::ZERO),
            Vec3::new(1.0, 2.0, 3.0)
        );

        let item = compound(vec![
            ("Pos", pos(0.0, 0.0, 0.0)),
            (
                "item",
                compound(vec![("id", s("minecraft:apple")), ("count", Value::Int(1))]),
            ),
            ("item_display", s("fixed")),
        ]);
        let EntityKind::ItemDisplay(d) =
            parse_entity("minecraft:item_display", &item).unwrap().kind
        else {
            panic!()
        };
        assert_eq!(d.item.unwrap().id, "minecraft:apple");
        assert_eq!(d.mode, "fixed");
        assert_eq!(d.display.transformation, Mat4::IDENTITY);
        assert_eq!(d.display.billboard, Billboard::Fixed);
    }

    #[test]
    fn loads_supported_entities_inside_the_selection() {
        use crate::load::tests::{make_world, write_region};
        use crate::{Dimension, World};
        let root = make_world("entities");
        let frame = compound(vec![
            ("id", s("minecraft:item_frame")),
            ("Pos", pos(2.5, 3.5, 4.03)),
            ("Facing", Value::Byte(3)),
        ]);
        let display = compound(vec![
            ("id", s("minecraft:block_display")),
            ("Pos", pos(5.0, 2.0, 5.0)),
            (
                "block_state",
                compound(vec![("Name", s("minecraft:glowstone"))]),
            ),
        ]);
        // A mob carrying the display (riders are read too), a mob alone, a painting outside
        // the selection (y 200), an item display without its required data still loads.
        let zombie = compound(vec![
            ("id", s("minecraft:zombie")),
            ("Pos", pos(5.0, 1.0, 5.0)),
            ("Passengers", Value::List(vec![display])),
        ]);
        let high = compound(vec![
            ("id", s("minecraft:painting")),
            ("Pos", pos(1.0, 200.0, 1.0)),
            ("facing", Value::Byte(0)),
        ]);
        let no_pos = compound(vec![("id", s("minecraft:painting"))]);
        let chunk = |entities: Vec<Value>| {
            fastnbt::to_bytes(&compound(vec![
                ("DataVersion", Value::Int(5023)),
                ("Position", Value::IntArray(IntArray::new(vec![0, 0]))),
                ("Entities", Value::List(entities)),
            ]))
            .unwrap()
        };
        let dir = root.join("dimensions/minecraft/overworld/entities");
        write_region(
            &dir,
            0,
            0,
            &[
                ((0, 0), chunk(vec![frame, zombie, high, no_pos])),
                ((1, 0), b"not nbt".to_vec()),
            ],
        );
        let world = World::open(&root).unwrap();
        assert_eq!(world.entity_dir(Dimension::Overworld), Some(dir.clone()));
        let sel = Selection::new(IVec3::new(-16, -64, -16), IVec3::new(31, 100, 15));
        let (entities, stats) = world.load_entities(Dimension::Overworld, &sel).unwrap();
        let ids: Vec<&str> = entities.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["minecraft:item_frame", "minecraft:block_display"]);
        assert_eq!(
            stats,
            EntityStats {
                chunks: 1,
                failed_chunks: 1,
                kept: 2,
                skipped: 1,
                invalid: 1,
                maps: 0,
            }
        );
        let EntityKind::BlockDisplay(d) = &entities[1].kind else {
            panic!()
        };
        assert_eq!(d.state, BlockState::new("minecraft:glowstone"));

        // Another dimension without an entity folder has none.
        let (none, stats) = world
            .load_entities(Dimension::Nether, &sel)
            .unwrap_or_default();
        assert!(none.is_empty() && stats == EntityStats::default());
        let _ = std::fs::remove_dir_all(&root);
    }
}
