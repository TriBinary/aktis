//! Structure files as a world of their own (M18 task 4, ADR 0040).
//!
//! | Format | File | Read |
//! |---|---|---|
//! | Vanilla | `.nbt` (structure block, `/place template`) | `size`, `palette` (or the first of `palettes`), `blocks` with their `nbt`, `entities` |
//! | Sponge | `.schem`, versions 1–3 | `Width`/`Height`/`Length`, `Palette` + varint `BlockData` (v3: under `Blocks`), block entities, entities (v2, v3) |
//! | Litematica | `.litematic` | every region of `Regions` at its `Position` (negative sizes allowed), tightly packed `BlockStates`, `TileEntities`, `Entities` |
//!
//! All are gzip-compressed NBT (plain NBT is read too). The structure's lowest corner goes to
//! [`ORIGIN`], whatever offset the file saves; with [`StructureOptions::floor`] a layer of
//! grass blocks lies under it, [`FLOOR_MARGIN`] blocks wider on each side. Block entities
//! and entities go through the save readers, moved to their place. Light is worked out on
//! load (sky by column, block light spread from lamps): structures carry none. Block names
//! are used as saved; biomes are plains. `structure_void` is air.

pub(crate) mod light;
mod litematica;
mod sponge;
mod vanilla;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

use fastnbt::Value;
use glam::{DVec3, IVec3};

use crate::entities::{get, int};
use crate::{AIR, BlockGrid, BlockId, BlockState, Entity, Selection, WorldError};

/// Where a structure's lowest corner is placed (block x, y, z).
pub const ORIGIN: IVec3 = IVec3::new(0, 64, 0);

/// How far the floor reaches past the structure on each side, in blocks (2 chunks).
pub const FLOOR_MARGIN: i32 = 32;

/// The block the floor is made of.
pub const FLOOR_BLOCK: &str = "minecraft:grass_block";

/// Largest structure side accepted, in blocks.
const MAX_SIDE: i32 = 1 << 16;

/// The file formats read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StructureFormat {
    /// A vanilla structure (`.nbt`).
    Vanilla,
    /// A Sponge schematic (`.schem`) of this version (1–3).
    Sponge(u8),
    /// A Litematica schematic (`.litematic`).
    Litematica,
}

impl StructureFormat {
    /// Name for the UI.
    pub fn label(self) -> String {
        match self {
            Self::Vanilla => "Structure".to_owned(),
            Self::Sponge(v) => format!("Sponge v{v}"),
            Self::Litematica => "Litematica".to_owned(),
        }
    }
}

/// Whether `path` has a structure file extension (`.nbt`, `.schem`, `.litematic`).
pub fn is_structure_file(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(
            e.to_ascii_lowercase().as_str(),
            "nbt" | "schem" | "litematic"
        )
    })
}

/// How to build a structure's world.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StructureOptions {
    /// Lay a grass floor under the structure (M18 answer 11).
    pub floor: bool,
}

impl Default for StructureOptions {
    fn default() -> Self {
        Self { floor: true }
    }
}

/// What was read, besides the blocks.
#[derive(Debug, Clone, PartialEq)]
pub struct StructureInfo {
    /// Name: the file's (Litematica: its metadata name, if set).
    pub name: String,
    /// The file format.
    pub format: StructureFormat,
    /// Size in blocks (x, y, z).
    pub size: IVec3,
    /// The game data version it was saved with, if it says.
    pub data_version: Option<i32>,
    /// Non-air blocks placed.
    pub blocks: usize,
}

/// A structure built into a world: blocks (with floor and light), entities and info.
#[derive(Debug)]
pub struct StructureWorld {
    /// The blocks, at [`ORIGIN`].
    pub grid: BlockGrid,
    /// The supported entities, at their place.
    pub entities: Vec<Entity>,
    /// What the file held.
    pub info: StructureInfo,
}

impl StructureWorld {
    /// The structure's own box (without the floor).
    pub fn bounds(&self) -> Selection {
        Selection::new(ORIGIN, ORIGIN + self.info.size - 1)
    }
}

/// Errors reading a structure file.
#[derive(Debug, thiserror::Error)]
pub enum StructureError {
    /// Not a file Aktis can read, with why.
    #[error("not a structure file Aktis can read: {0}")]
    Unsupported(String),
    /// Malformed contents, with what.
    #[error("broken structure file: {0}")]
    Invalid(String),
    /// The file isn't NBT.
    #[error("invalid NBT: {0}")]
    Nbt(#[from] fastnbt::error::Error),
    /// From the grid (too many block states).
    #[error(transparent)]
    World(#[from] WorldError),
    /// Filesystem error.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Reads the structure file at `path` and builds its world.
pub fn load_structure(
    path: &Path,
    options: StructureOptions,
) -> Result<StructureWorld, StructureError> {
    let bytes = std::fs::read(path)?;
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    let world = build(&bytes, ext.as_deref(), &name, options)?;
    log::info!(
        "structure {}: {}, {}×{}×{} blocks, {} placed, {} entities, data version {:?}",
        path.display(),
        world.info.format.label(),
        world.info.size.x,
        world.info.size.y,
        world.info.size.z,
        world.info.blocks,
        world.entities.len(),
        world.info.data_version
    );
    Ok(world)
}

/// Builds a structure world from file bytes; `ext` picks the format first, then the
/// contents decide.
pub(crate) fn build(
    bytes: &[u8],
    ext: Option<&str>,
    name: &str,
    options: StructureOptions,
) -> Result<StructureWorld, StructureError> {
    let root = decode(bytes)?;
    let parsed = match ext {
        Some("litematic") => litematica::parse(&root)?,
        Some("schem") | Some("schematic") => sponge::parse(&root)?,
        Some("nbt") => vanilla::parse(&root)?,
        _ if get(&root, &["Regions"]).is_some() => litematica::parse(&root)?,
        _ if get(&root, &["blocks"]).is_some() => vanilla::parse(&root)?,
        _ => sponge::parse(&root)?,
    };
    Ok(parsed.into_world(name, options)?)
}

/// Decompresses (gzip, else as is) and decodes NBT.
fn decode(bytes: &[u8]) -> Result<Value, StructureError> {
    if bytes.starts_with(&[0x1f, 0x8b]) {
        let mut raw = Vec::new();
        flate2::read::MultiGzDecoder::new(bytes).read_to_end(&mut raw)?;
        Ok(fastnbt::from_bytes(&raw)?)
    } else {
        Ok(fastnbt::from_bytes(bytes)?)
    }
}

/// A structure as read, positions relative to its lowest corner.
#[derive(Debug, Default)]
pub(crate) struct Parsed {
    pub format: Option<StructureFormat>,
    pub size: IVec3,
    pub data_version: Option<i32>,
    /// Litematica's metadata name.
    pub name: Option<String>,
    pub palette: Vec<BlockState>,
    /// Non-air blocks: position and palette index.
    pub blocks: Vec<(IVec3, u32)>,
    /// Block entity NBT with `id`; positioned by `pos`.
    pub block_entities: Vec<(IVec3, Value)>,
    /// Entity NBT with `id` and `Pos` relative to the corner.
    pub entities: Vec<Value>,
}

impl Parsed {
    /// Checks a size from the file.
    pub fn check_size(size: IVec3) -> Result<IVec3, StructureError> {
        if size.min_element() <= 0 || size.max_element() > MAX_SIDE {
            return Err(StructureError::Invalid(format!(
                "size {} × {} × {}",
                size.x, size.y, size.z
            )));
        }
        Ok(size)
    }

    /// Interns a palette state, keeping air and `structure_void` out.
    fn into_world(
        self,
        file_name: &str,
        options: StructureOptions,
    ) -> Result<StructureWorld, WorldError> {
        let size = self.size;
        let (min, max) = (ORIGIN, ORIGIN + size - 1);
        let selection = if options.floor {
            let m = IVec3::new(FLOOR_MARGIN, 0, FLOOR_MARGIN);
            Selection::new(min - m - IVec3::Y, max + m)
        } else {
            Selection::new(min, max)
        };
        let mut grid = BlockGrid::new(selection);
        // Names of older versions under today's (M18 task 7); without a data version only
        // the names that can't mean anything else.
        let dv = self.data_version.unwrap_or(i32::MAX);
        let ids: Vec<BlockId> = self
            .palette
            .into_iter()
            .map(|s| crate::legacy::rename(s, dv))
            .map(|s| {
                if is_air(&s.name) {
                    Ok(AIR)
                } else {
                    grid.states_mut().intern(s)
                }
            })
            .collect::<Result<_, _>>()?;
        let mut placed = 0;
        for (pos, index) in self.blocks {
            let id = ids.get(index as usize).copied().unwrap_or(AIR);
            if id != AIR && grid.set(ORIGIN + pos, id) {
                placed += 1;
            }
        }
        if options.floor {
            let floor = grid
                .states_mut()
                .intern(BlockState::new(FLOOR_BLOCK).with("snowy", "false"))?;
            let s = *grid.selection();
            for z in s.min.z..=s.max.z {
                for x in s.min.x..=s.max.x {
                    grid.set(IVec3::new(x, s.min.y, z), floor);
                }
            }
        }
        let mut skipped = 0;
        for (pos, mut nbt) in self.block_entities {
            let at = ORIGIN + pos;
            set_ints(&mut nbt, &[("x", at.x), ("y", at.y), ("z", at.z)]);
            match crate::block_entities::parse(&nbt) {
                Ok(e) => {
                    grid.insert_block_entity(e);
                }
                Err(crate::block_entities::Skip::Other) => {}
                Err(crate::block_entities::Skip::Invalid) => skipped += 1,
            }
        }
        if skipped > 0 {
            log::warn!("structure: {skipped} block entities without an id, skipped");
        }
        light::light(&mut grid);
        let mut entities = Vec::new();
        for mut nbt in self.entities {
            shift_entity(&mut nbt, ORIGIN.as_dvec3());
            tidy_positions(&mut nbt);
            collect(&nbt, &mut entities);
        }
        Ok(StructureWorld {
            grid,
            entities,
            info: StructureInfo {
                name: self.name.unwrap_or_else(|| file_name.to_owned()),
                format: self.format.unwrap_or(StructureFormat::Vanilla),
                size,
                data_version: self.data_version,
                blocks: placed,
            },
        })
    }
}

/// Air, cave and void air, and the structure block's "keep what's there" marker.
fn is_air(name: &str) -> bool {
    matches!(
        name.strip_prefix("minecraft:").unwrap_or(name),
        "air" | "cave_air" | "void_air" | "structure_void"
    )
}

/// Adds the supported entities in `nbt` (and its passengers) to `out`.
fn collect(nbt: &Value, out: &mut Vec<Entity>) {
    if let Some(Value::List(riders)) = get(nbt, &["Passengers"]) {
        for r in riders {
            collect(r, out);
        }
    }
    let Some(id) = crate::entities::string(nbt, &["id"]) else {
        return;
    };
    if crate::entities::is_supported(&id) {
        match crate::entities::parse_entity(&id, nbt) {
            Some(e) => out.push(e),
            None => log::warn!("structure entity {id}: unreadable data, skipped"),
        }
    }
}

/// Entity NBT whose `Pos` was saved where it stood in its world, with its `Pos` now `rel`
/// (relative to the structure's corner): everything else that holds a position (block
/// positions, passengers) moves along by the same amount.
pub(crate) fn rebase(nbt: &Value, rel: DVec3) -> Value {
    let mut v = nbt.clone();
    match get(nbt, &["Pos"]).and_then(|p| crate::entities::doubles(p, 3)) {
        Some(orig) => shift_entity(&mut v, rel - DVec3::new(orig[0], orig[1], orig[2])),
        None => {
            if let Value::Compound(map) = &mut v {
                let pos = [rel.x, rel.y, rel.z].map(Value::Double).to_vec();
                map.insert("Pos".to_owned(), Value::List(pos));
            }
        }
    }
    v
}

/// Positions some writers leave in the coordinates of the world the structure came from,
/// while the entity's own `Pos` is made relative: a painting's or item frame's block
/// position more than 2 blocks from `Pos` becomes the block at `Pos`; a passenger more than
/// 4 blocks from its vehicle is put on it (the game places passengers from the vehicle).
fn tidy_positions(nbt: &mut Value) {
    let Some(pos) = get(nbt, &["Pos"]).and_then(|p| crate::entities::doubles(p, 3)) else {
        return;
    };
    if let Value::Compound(map) = nbt
        && let Some(Value::List(riders)) = map.get_mut("Passengers")
    {
        let vehicle = DVec3::new(pos[0], pos[1], pos[2]);
        for r in riders.iter_mut() {
            let at = get(r, &["Pos"]).and_then(|p| crate::entities::doubles(p, 3));
            let far = at.is_none_or(|p| DVec3::new(p[0], p[1], p[2]).distance(vehicle) > 4.0);
            if far && let Value::Compound(m) = r {
                m.insert(
                    "Pos".to_owned(),
                    Value::List(pos.iter().map(|&d| Value::Double(d)).collect()),
                );
            }
            tidy_positions(r);
        }
    }
    let at = DVec3::new(pos[0], pos[1], pos[2]).floor().as_ivec3();
    let saved = match get(nbt, &["block_pos"]) {
        Some(Value::IntArray(a)) if a.len() == 3 => Some(IVec3::new(a[0], a[1], a[2])),
        _ => xyz_keys(nbt, ["TileX", "TileY", "TileZ"]),
    };
    if let (Some(saved), Value::Compound(map)) = (saved, nbt)
        && (saved - at).abs().max_element() > 2
    {
        map.remove("TileX");
        map.remove("TileY");
        map.remove("TileZ");
        map.insert(
            "block_pos".to_owned(),
            Value::IntArray(fastnbt::IntArray::new(vec![at.x, at.y, at.z])),
        );
    }
}

/// Three int fields as a vector.
fn xyz_keys(v: &Value, keys: [&str; 3]) -> Option<IVec3> {
    Some(IVec3::new(
        int(v, &[keys[0]])? as i32,
        int(v, &[keys[1]])? as i32,
        int(v, &[keys[2]])? as i32,
    ))
}

/// Moves an entity (and its passengers) by `by`: `Pos`, and the block position of
/// paintings and item frames (`block_pos`, `TileX/Y/Z`).
pub(crate) fn shift_entity(nbt: &mut Value, by: DVec3) {
    let Value::Compound(map) = nbt else { return };
    if let Some(Value::List(pos)) = map.get_mut("Pos") {
        for (v, d) in pos.iter_mut().zip([by.x, by.y, by.z]) {
            if let Value::Double(x) = v {
                *x += d;
            }
        }
    }
    let by_i = by.round().as_ivec3();
    if let Some(Value::IntArray(a)) = map.get_mut("block_pos")
        && a.len() == 3
    {
        let moved = [a[0] + by_i.x, a[1] + by_i.y, a[2] + by_i.z];
        *a = fastnbt::IntArray::new(moved.to_vec());
    }
    for (k, d) in [("TileX", by_i.x), ("TileY", by_i.y), ("TileZ", by_i.z)] {
        if let Some(v) = map.get(k).and_then(crate::entities::as_int) {
            map.insert(k.to_owned(), Value::Int((v + i64::from(d)) as i32));
        }
    }
    if let Some(Value::List(riders)) = map.get_mut("Passengers") {
        for r in riders {
            shift_entity(r, by);
        }
    }
}

/// Sets int fields of a compound (others left).
fn set_ints(nbt: &mut Value, fields: &[(&str, i32)]) {
    if let Value::Compound(map) = nbt {
        for &(k, v) in fields {
            map.insert(k.to_owned(), Value::Int(v));
        }
    }
}

/// Copies compound `v` with `extra` fields set (overriding).
fn with_fields(v: &Value, extra: Vec<(&str, Value)>) -> Value {
    let mut map = match v {
        Value::Compound(m) => m.clone(),
        _ => Default::default(),
    };
    for (k, x) in extra {
        map.insert(k.to_owned(), x);
    }
    Value::Compound(map)
}

/// An int vector from a 3-int array or list.
fn ivec3(v: &Value) -> Option<IVec3> {
    let n: Vec<i32> = match v {
        Value::IntArray(a) => a.iter().copied().collect(),
        Value::List(l) => l
            .iter()
            .map(|x| crate::entities::as_int(x).map(|i| i as i32))
            .collect::<Option<_>>()?,
        _ => return None,
    };
    (n.len() == 3).then(|| IVec3::new(n[0], n[1], n[2]))
}

/// A `{x, y, z}` compound of ints.
fn xyz(v: &Value) -> Option<IVec3> {
    xyz_keys(v, ["x", "y", "z"])
}

/// A `{Name, Properties}` palette entry.
fn palette_state(v: &Value) -> Option<BlockState> {
    let name = crate::entities::string(v, &["Name"])?;
    let mut properties = BTreeMap::new();
    if let Some(Value::Compound(p)) = get(v, &["Properties"]) {
        for (k, x) in p {
            if let Value::String(s) = x {
                properties.insert(k.clone(), s.clone());
            }
        }
    }
    Some(BlockState {
        name: namespaced(&name),
        properties,
    })
}

/// `minecraft:` added to a bare name.
fn namespaced(name: &str) -> String {
    if name.contains(':') {
        name.to_owned()
    } else {
        format!("minecraft:{name}")
    }
}
