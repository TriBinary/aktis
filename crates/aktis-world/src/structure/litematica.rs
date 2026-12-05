//! Litematica schematics (`.litematic`).

use fastnbt::Value;
use glam::IVec3;

use super::{Parsed, StructureError, StructureFormat, palette_state, xyz};
use crate::entities::{get, int};

/// A region as read: its lowest corner (in schematic space) and contents.
struct Region {
    min: IVec3,
    size: IVec3,
    palette: Vec<crate::BlockState>,
    blocks: Vec<(IVec3, u32)>,
    block_entities: Vec<(IVec3, Value)>,
    entities: Vec<Value>,
}

/// Reads a Litematica schematic: every region at its `Position`, the whole moved so the
/// lowest corner of all regions is the structure's corner. Tile entity and entity positions
/// are relative to their region's lowest corner.
pub(crate) fn parse(root: &Value) -> Result<Parsed, StructureError> {
    let bad = |what: &str| StructureError::Invalid(what.to_owned());
    let Some(Value::Compound(regions)) = get(root, &["Regions"]) else {
        return Err(bad("no Regions"));
    };
    let mut read = Vec::new();
    for (name, r) in regions {
        read.push(region(r).map_err(|e| bad(&format!("region {name}: {e}")))?);
    }
    let (Some(min), Some(max)) = (
        read.iter().map(|r| r.min).reduce(IVec3::min),
        read.iter().map(|r| r.min + r.size).reduce(IVec3::max),
    ) else {
        return Err(bad("no regions"));
    };
    let mut out = Parsed {
        format: Some(StructureFormat::Litematica),
        size: Parsed::check_size(max - min)?,
        data_version: int(root, &["MinecraftDataVersion"]).map(|v| v as i32),
        name: get(root, &["Metadata"])
            .and_then(|m| crate::entities::string(m, &["Name"]))
            .filter(|n| !n.trim().is_empty()),
        ..Default::default()
    };
    for r in read {
        let at = r.min - min;
        let base = out.palette.len() as u32;
        out.palette.extend(r.palette);
        out.blocks
            .extend(r.blocks.into_iter().map(|(p, i)| (at + p, base + i)));
        out.block_entities
            .extend(r.block_entities.into_iter().map(|(p, v)| (at + p, v)));
        for mut e in r.entities {
            super::shift_entity(&mut e, at.as_dvec3());
            out.entities.push(e);
        }
    }
    Ok(out)
}

fn region(r: &Value) -> Result<Region, &'static str> {
    let position = get(r, &["Position"]).and_then(xyz).ok_or("no Position")?;
    let raw = get(r, &["Size"]).and_then(xyz).ok_or("no Size")?;
    if raw.cmpeq(IVec3::ZERO).any() {
        return Err("empty size");
    }
    // A negative size grows from the position towards lower coordinates.
    let min = position + IVec3::select(raw.cmplt(IVec3::ZERO), raw + IVec3::ONE, IVec3::ZERO);
    let size = raw.abs();
    let Some(Value::List(names)) = get(r, &["BlockStatePalette"]) else {
        return Err("no BlockStatePalette");
    };
    let palette = names
        .iter()
        .map(palette_state)
        .collect::<Option<Vec<_>>>()
        .ok_or("palette entry without a name")?;
    let longs: Vec<u64> = match get(r, &["BlockStates"]) {
        Some(Value::LongArray(a)) => a.iter().map(|&v| v as u64).collect(),
        _ => return Err("no BlockStates"),
    };
    let bits = (u32::BITS - (palette.len().max(2) as u32 - 1).leading_zeros()).max(2) as usize;
    let (w, l) = (size.x as usize, size.z as usize);
    let total = w * l * size.y as usize;
    if longs.len() * 64 < total * bits {
        return Err("BlockStates too short");
    }
    let mask = (1u64 << bits) - 1;
    let air = palette.first().is_some_and(|s| s.name == "minecraft:air");
    let mut blocks = Vec::new();
    for i in 0..total {
        let bit = i * bits;
        let (word, off) = (bit / 64, bit % 64);
        let mut v = longs[word] >> off;
        if off + bits > 64 {
            v |= longs[word + 1] << (64 - off);
        }
        let index = (v & mask) as u32;
        if index == 0 && air {
            continue;
        }
        let pos = IVec3::new((i % w) as i32, (i / (w * l)) as i32, ((i / w) % l) as i32);
        blocks.push((pos, index));
    }
    let list = |k: &str| match get(r, &[k]) {
        Some(Value::List(l)) => l.clone(),
        _ => Vec::new(),
    };
    let block_entities = list("TileEntities")
        .into_iter()
        .filter_map(|e| Some((xyz(&e)?, e)))
        .collect();
    // Entity positions are already relative to the region.
    let entities = list("Entities")
        .into_iter()
        .filter(|e| get(e, &["Pos"]).is_some())
        .collect();
    Ok(Region {
        min,
        size,
        palette,
        blocks,
        block_entities,
        entities,
    })
}
