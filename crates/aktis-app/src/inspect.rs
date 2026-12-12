//! Inspect a block (M21 task 5): the block under a viewport pixel, its state, biome and the
//! material override that applies to it. Behaviour: `docs/subsystems/app.md` → "Inspect a
//! block".

use aktis_assets::BlockTags;
use aktis_pt::materials::MaterialMap;
use aktis_render::camera::CameraRig;
use aktis_scene::material::MAX_MATERIALS;
use aktis_scene::{Camera, MaterialOverride, MaterialTarget};
use aktis_world::BlockGrid;
use glam::{IVec3, Vec2};

use crate::focus::MAX_PICK_DISTANCE;

/// What Inspect shows about one block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockInfo {
    /// Block position.
    pub position: IVec3,
    /// Block id, e.g. `minecraft:oak_stairs`.
    pub name: String,
    /// State properties, sorted by key.
    pub properties: Vec<(String, String)>,
    /// Biome id at the block, `None` where the save had no biomes.
    pub biome: Option<String>,
}

/// The block under `pixel` of an image of `size` pixels seen through `camera` (the
/// pinhole ray, as Pick uses); `None` over the sky.
pub fn pick_block(
    grid: &BlockGrid,
    camera: &Camera,
    size: (u32, u32),
    pixel: Vec2,
) -> Option<IVec3> {
    let rig = CameraRig::new(camera, IVec3::ZERO, size);
    let (origin, dir) = rig.ray(pixel)?;
    let solid = grid.states().pickable();
    grid.pick(origin, dir, MAX_PICK_DISTANCE, &solid)
        .map(|hit| hit.block)
}

/// What Inspect shows for the block at `position`.
pub fn info(grid: &BlockGrid, position: IVec3) -> BlockInfo {
    let state = grid.states().get(grid.get(position));
    let biomes = grid.biome_map();
    BlockInfo {
        position,
        name: state.name.clone(),
        properties: state
            .properties
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        biome: biomes
            .get(position)
            .map(|id| biomes.biomes().name(id).to_owned()),
    }
}

/// The index of the override that applies to block `name` (a block id beats a tag, a tag
/// beats a group, the later of equals wins, as in the path tracer); `None` without one.
pub fn override_for(name: &str, overrides: &[MaterialOverride], tags: &BlockTags) -> Option<usize> {
    let entry = MaterialMap::resolve_names(overrides, &[name], tags).entry(0);
    usize::from(entry).checked_sub(1)
}

/// Edit material: the override to open for block `name`, adding a block override for it
/// when none applies. Returns its index; `None` when one would be needed but the list is
/// full ([`MAX_MATERIALS`]).
pub fn edit_target(
    name: &str,
    overrides: &mut Vec<MaterialOverride>,
    tags: &BlockTags,
) -> Option<usize> {
    if let Some(i) = override_for(name, overrides, tags) {
        return Some(i);
    }
    if overrides.len() >= MAX_MATERIALS {
        return None;
    }
    overrides.push(MaterialOverride::new(MaterialTarget::Block(
        name.to_owned(),
    )));
    Some(overrides.len() - 1)
}

#[cfg(test)]
mod tests;
