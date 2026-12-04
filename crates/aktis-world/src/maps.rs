//! Map pictures (M16 task 8): the 128×128 colours of a filled map, read from the save's
//! map file for maps shown in item frames.
//!
//! | Save | File | NBT |
//! |---|---|---|
//! | 26.x | `data/minecraft/maps/<id>.dat` | gzipped `{DataVersion, data: {colors, …}}` |
//! | older | `data/map_<id>.dat` | the same |
//!
//! `colors` holds one byte per pixel, row by row: the base colour × 4 + the shade (see
//! `aktis_render`'s map palette). Banners, markers and the map's scale aren't read.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fastnbt::Value;

use crate::entities::{Entity, EntityKind};

/// Pixels per map side.
pub const MAP_SIZE: usize = 128;

/// One map's picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapPicture {
    /// The map's id.
    pub id: i32,
    /// `MAP_SIZE × MAP_SIZE` map colour bytes, rows top to bottom (`x + 128 × z`).
    pub colors: Vec<u8>,
}

/// The files a map may be stored in, newest layout first.
fn map_paths(root: &Path, id: i32) -> [PathBuf; 2] {
    [
        root.join("data")
            .join("minecraft")
            .join("maps")
            .join(format!("{id}.dat")),
        root.join("data").join(format!("map_{id}.dat")),
    ]
}

/// Reads map `id` from the save at `root`; `None` if it has no such map or it can't be
/// read (logged).
pub fn read_map(root: &Path, id: i32) -> Option<MapPicture> {
    let path = map_paths(root, id).into_iter().find(|p| p.is_file())?;
    let read = || -> Result<MapPicture, String> {
        let mut nbt = Vec::new();
        flate2::read::GzDecoder::new(std::fs::File::open(&path).map_err(|e| e.to_string())?)
            .read_to_end(&mut nbt)
            .map_err(|e| e.to_string())?;
        let root: Value = fastnbt::from_bytes(&nbt).map_err(|e| e.to_string())?;
        let data = match &root {
            Value::Compound(m) => m.get("data").unwrap_or(&root),
            _ => return Err("not a compound".into()),
        };
        let Value::Compound(data) = data else {
            return Err("`data` is not a compound".into());
        };
        let colors = match data.get("colors") {
            Some(Value::ByteArray(b)) => b.iter().map(|&c| c as u8).collect::<Vec<u8>>(),
            _ => return Err("no `colors`".into()),
        };
        if colors.len() != MAP_SIZE * MAP_SIZE {
            return Err(format!(
                "{} colours instead of {}",
                colors.len(),
                MAP_SIZE * MAP_SIZE
            ));
        }
        Ok(MapPicture { id, colors })
    };
    read()
        .map_err(|e| log::warn!("map {id} ({}): {e}; shown as the map item", path.display()))
        .ok()
}

/// Gives every framed filled map in `entities` its picture, read once per map id. Returns
/// how many pictures were read.
pub(crate) fn attach(root: &Path, entities: &mut [Entity]) -> usize {
    let mut cache: HashMap<i32, Option<Arc<MapPicture>>> = HashMap::new();
    for e in entities {
        let EntityKind::ItemFrame(frame) = &mut e.kind else {
            continue;
        };
        let Some(item) = frame.item.as_mut().filter(|i| i.is_filled_map()) else {
            continue;
        };
        let Some(id) = item.components.map_id else {
            continue;
        };
        item.map = cache
            .entry(id)
            .or_insert_with(|| read_map(root, id).map(Arc::new))
            .clone();
    }
    let read = cache.values().flatten().count();
    if !cache.is_empty() {
        log::info!(
            "map pictures: {read} of {} framed maps' files read",
            cache.len()
        );
    }
    read
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::entities::{ItemFrame, ItemStack};
    use std::io::Write;

    /// Writes a gzipped map file with `colors` under `path`.
    pub(crate) fn write_map(path: &Path, colors: &[u8], wrapped: bool) {
        let data = Value::Compound(
            [(
                "colors".to_owned(),
                Value::ByteArray(fastnbt::ByteArray::new(
                    colors.iter().map(|&c| c as i8).collect(),
                )),
            )]
            .into(),
        );
        let root = if wrapped {
            Value::Compound(
                [
                    ("DataVersion".to_owned(), Value::Int(4000)),
                    ("data".to_owned(), data),
                ]
                .into(),
            )
        } else {
            data
        };
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut gz = flate2::write::GzEncoder::new(
            std::fs::File::create(path).unwrap(),
            flate2::Compression::fast(),
        );
        gz.write_all(&fastnbt::to_bytes(&root).unwrap()).unwrap();
        gz.finish().unwrap();
    }

    fn temp_root(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("aktis-maps-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        p
    }

    #[test]
    fn maps_are_read_from_both_layouts() {
        let root = temp_root("layouts");
        let mut colors = vec![0u8; MAP_SIZE * MAP_SIZE];
        colors[0] = 4 * 28 + 2; // red, full brightness
        write_map(&root.join("data/minecraft/maps/3.dat"), &colors, true);
        write_map(&root.join("data/map_7.dat"), &colors, false);
        assert_eq!(read_map(&root, 3).unwrap().colors[0], 114);
        assert_eq!(
            read_map(&root, 7).unwrap().colors.len(),
            MAP_SIZE * MAP_SIZE
        );
        assert!(read_map(&root, 9).is_none(), "no such map");
        write_map(&root.join("data/map_8.dat"), &[1, 2, 3], true);
        assert!(read_map(&root, 8).is_none(), "the wrong size");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn framed_maps_share_one_picture() {
        let root = temp_root("attach");
        write_map(
            &root.join("data/minecraft/maps/1.dat"),
            &[9; MAP_SIZE * MAP_SIZE],
            true,
        );
        let frame = |id: Option<i32>, item: &str| {
            let mut stack = ItemStack::new(item);
            stack.components.map_id = id;
            Entity {
                id: "minecraft:item_frame".into(),
                pos: glam::DVec3::ZERO,
                rotation: [0.0; 2],
                kind: EntityKind::ItemFrame(ItemFrame {
                    glow: false,
                    facing: aktis_assets::Direction::North,
                    block_pos: glam::IVec3::ZERO,
                    item: Some(stack),
                    item_rotation: 0,
                    invisible: false,
                }),
            }
        };
        let mut entities = vec![
            frame(Some(1), "minecraft:filled_map"),
            frame(Some(1), "minecraft:filled_map"),
            frame(Some(2), "minecraft:filled_map"),
            frame(Some(1), "minecraft:diamond"),
        ];
        assert_eq!(attach(&root, &mut entities), 1);
        let map = |e: &Entity| match &e.kind {
            EntityKind::ItemFrame(f) => f.item.as_ref().unwrap().map.clone(),
            _ => None,
        };
        let (a, b) = (map(&entities[0]).unwrap(), map(&entities[1]).unwrap());
        assert!(Arc::ptr_eq(&a, &b));
        assert!(map(&entities[2]).is_none(), "a missing file");
        assert!(map(&entities[3]).is_none(), "not a map");
        let _ = std::fs::remove_dir_all(&root);
    }
}
