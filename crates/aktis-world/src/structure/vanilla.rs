//! Vanilla structure files (`.nbt`): what structure blocks and `/place template` read.

use fastnbt::Value;

use super::{Parsed, StructureError, StructureFormat, ivec3, palette_state};
use crate::entities::{get, int};

/// Reads a vanilla structure. With several `palettes` (shipwrecks and the like) the first
/// is used.
pub(crate) fn parse(root: &Value) -> Result<Parsed, StructureError> {
    let bad = |what: &str| StructureError::Invalid(what.to_owned());
    let size = Parsed::check_size(get(root, &["size"]).and_then(ivec3).ok_or(bad("no size"))?)?;
    let palette = match (get(root, &["palette"]), get(root, &["palettes"])) {
        (Some(Value::List(p)), _) => p,
        (_, Some(Value::List(ps))) => match ps.first() {
            Some(Value::List(p)) => p,
            _ => return Err(bad("empty palettes")),
        },
        _ => return Err(bad("no palette")),
    };
    let palette = palette
        .iter()
        .map(palette_state)
        .collect::<Option<Vec<_>>>()
        .ok_or(bad("palette entry without a name"))?;
    let mut out = Parsed {
        format: Some(StructureFormat::Vanilla),
        size,
        data_version: int(root, &["DataVersion"]).map(|v| v as i32),
        palette,
        ..Default::default()
    };
    let Some(Value::List(blocks)) = get(root, &["blocks"]) else {
        return Err(bad("no blocks"));
    };
    for b in blocks {
        let (Some(pos), Some(state)) = (get(b, &["pos"]).and_then(ivec3), int(b, &["state"]))
        else {
            return Err(bad("a block without pos or state"));
        };
        if pos.cmplt(glam::IVec3::ZERO).any() || pos.cmpge(size).any() {
            continue;
        }
        out.blocks.push((pos, state as u32));
        if let Some(nbt @ Value::Compound(_)) = get(b, &["nbt"]) {
            out.block_entities.push((pos, nbt.clone()));
        }
    }
    if let Some(Value::List(entities)) = get(root, &["entities"]) {
        for e in entities {
            let (Some(nbt @ Value::Compound(_)), Some(pos)) = (
                get(e, &["nbt"]),
                get(e, &["pos"]).and_then(|p| crate::entities::doubles(p, 3)),
            ) else {
                continue;
            };
            // The entity's own Pos is where it was saved; `pos` is relative.
            out.entities
                .push(super::rebase(nbt, glam::DVec3::new(pos[0], pos[1], pos[2])));
        }
    }
    Ok(out)
}
