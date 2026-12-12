//! Sponge schematics (`.schem`), versions 1–3: WorldEdit's and most tools' format.

use std::collections::BTreeMap;

use fastnbt::Value;
use glam::{DVec3, IVec3};

use super::{Parsed, StructureError, StructureFormat, ivec3, namespaced, with_fields};
use crate::BlockState;
use crate::entities::{get, int};

/// Reads a Sponge schematic. Version 3 nests everything under `Schematic` and the blocks
/// under `Blocks`; `Offset` is ignored. Entity positions are taken as relative to the
/// lowest corner.
pub(crate) fn parse(root: &Value) -> Result<Parsed, StructureError> {
    let bad = |what: &str| StructureError::Invalid(what.to_owned());
    let root = match get(root, &["Schematic"]) {
        Some(s @ Value::Compound(_)) => s,
        _ => root,
    };
    let version = int(root, &["Version"]).ok_or_else(|| {
        StructureError::Unsupported("no Version (not a Sponge schematic)".to_owned())
    })?;
    if !(1..=3).contains(&version) {
        return Err(StructureError::Unsupported(format!(
            "Sponge schematic version {version}"
        )));
    }
    let side = |k: &str| int(root, &[k]).map(|v| (v as i32) & 0xFFFF);
    let size = Parsed::check_size(IVec3::new(
        side("Width").ok_or(bad("no Width"))?,
        side("Height").ok_or(bad("no Height"))?,
        side("Length").ok_or(bad("no Length"))?,
    ))?;
    let blocks = if version == 3 {
        get(root, &["Blocks"]).ok_or(bad("no Blocks"))?
    } else {
        root
    };
    let Some(Value::Compound(names)) = get(blocks, &["Palette"]) else {
        return Err(bad("no Palette"));
    };
    let mut palette = vec![BlockState::new("minecraft:air"); names.len()];
    for (name, index) in names {
        let index = crate::entities::as_int(index).ok_or(bad("palette index"))? as usize;
        if index >= palette.len() {
            palette.resize(index + 1, BlockState::new("minecraft:air"));
        }
        palette[index] = parse_state(name);
    }
    let data = match get(blocks, &["Data", "BlockData"]) {
        Some(Value::ByteArray(b)) => b,
        _ => return Err(bad("no block data")),
    };
    let mut out = Parsed {
        format: Some(StructureFormat::Sponge(version as u8)),
        size,
        data_version: int(root, &["DataVersion"]).map(|v| v as i32),
        palette,
        ..Default::default()
    };
    let (w, l) = (size.x as usize, size.z as usize);
    let total = w * l * size.y as usize;
    let mut bytes = data.iter().map(|&b| b as u8);
    for i in 0..total {
        let index = varint(&mut bytes).ok_or(bad("block data ends early"))?;
        if index == 0
            && out
                .palette
                .first()
                .is_some_and(|s| s.name == "minecraft:air")
        {
            continue;
        }
        let pos = IVec3::new((i % w) as i32, (i / (w * l)) as i32, ((i / w) % l) as i32);
        out.blocks.push((pos, index));
    }
    let list = |v: &Value, keys: &[&str]| match get(v, keys) {
        Some(Value::List(l)) => l.clone(),
        _ => Vec::new(),
    };
    for e in list(blocks, &["BlockEntities", "TileEntities"]) {
        let Some(pos) = get(&e, &["Pos"]).and_then(ivec3) else {
            continue;
        };
        let Some(id) = crate::entities::string(&e, &["Id", "id"]) else {
            continue;
        };
        // v3 keeps the data under `Data`; earlier versions inline it.
        let data = get(&e, &["Data"]).unwrap_or(&e);
        out.block_entities
            .push((pos, with_fields(data, vec![("id", Value::String(id))])));
    }
    for e in list(root, &["Entities"]) {
        let (Some(pos), Some(id)) = (
            get(&e, &["Pos"]).and_then(|p| crate::entities::doubles(p, 3)),
            crate::entities::string(&e, &["Id", "id"]),
        ) else {
            continue;
        };
        let data = get(&e, &["Data"]).unwrap_or(&e);
        let nbt = with_fields(data, vec![("id", Value::String(id))]);
        out.entities
            .push(super::rebase(&nbt, DVec3::new(pos[0], pos[1], pos[2])));
    }
    Ok(out)
}

/// `minecraft:oak_stairs[facing=east,half=bottom]` → a block state.
pub(crate) fn parse_state(s: &str) -> BlockState {
    let (name, props) = match s.split_once('[') {
        Some((n, rest)) => (n, rest.trim_end_matches(']')),
        None => (s, ""),
    };
    let properties: BTreeMap<String, String> = props
        .split(',')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect();
    BlockState {
        name: namespaced(name.trim()),
        properties,
    }
}

/// One unsigned LEB128 varint (as Sponge packs palette indices).
fn varint(bytes: &mut impl Iterator<Item = u8>) -> Option<u32> {
    let mut value = 0u32;
    for shift in (0..35).step_by(7) {
        let b = bytes.next()?;
        value |= u32::from(b & 0x7F) << shift;
        if b & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}
