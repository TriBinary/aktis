//! The loaded part of a world: sections of interned block-state ids.

use std::collections::{BTreeMap, HashMap};

use glam::IVec3;

use crate::{
    BiomeId, BiomeMap, Biomes, BlockEntity, BlockState, Light, LightData, Selection, WorldError,
};

/// Index into [`BlockStates`].
pub type BlockId = u16;

/// Id of `minecraft:air` in every [`BlockStates`] table.
pub const AIR: BlockId = 0;

/// Interned block states: each distinct state gets one small id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockStates {
    states: Vec<BlockState>,
    ids: HashMap<BlockState, BlockId>,
}

impl Default for BlockStates {
    fn default() -> Self {
        let air = BlockState::new("minecraft:air");
        Self {
            states: vec![air.clone()],
            ids: HashMap::from([(air, AIR)]),
        }
    }
}

impl BlockStates {
    /// Id of `state`, adding it if new.
    pub fn intern(&mut self, state: BlockState) -> Result<BlockId, WorldError> {
        if let Some(&id) = self.ids.get(&state) {
            return Ok(id);
        }
        let id = BlockId::try_from(self.states.len()).map_err(|_| WorldError::TooManyStates {
            max: usize::from(BlockId::MAX) + 1,
        })?;
        self.states.push(state.clone());
        self.ids.insert(state, id);
        Ok(id)
    }

    /// The state with this id.
    pub fn get(&self, id: BlockId) -> &BlockState {
        &self.states[usize::from(id)]
    }

    /// Id of an already-interned state.
    pub fn id(&self, state: &BlockState) -> Option<BlockId> {
        self.ids.get(state).copied()
    }

    /// Number of distinct states (including air).
    pub fn len(&self) -> usize {
        self.states.len()
    }

    /// Always false: air is always present.
    pub fn is_empty(&self) -> bool {
        false
    }

    /// `(id, state)` pairs in id order.
    pub fn iter(&self) -> impl Iterator<Item = (BlockId, &BlockState)> {
        self.states
            .iter()
            .enumerate()
            .map(|(i, s)| (i as BlockId, s))
    }
}

/// 16×16×16 blocks. Index = `y * 256 + z * 16 + x` (local coordinates).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Section {
    /// Every block is the same.
    Uniform(BlockId),
    /// One id per block.
    Dense(Box<[BlockId; 4096]>),
}

impl Section {
    /// Block at local `(x, y, z)`, each 0..16.
    pub fn get(&self, x: usize, y: usize, z: usize) -> BlockId {
        match self {
            Self::Uniform(id) => *id,
            Self::Dense(ids) => ids[(y << 8) | (z << 4) | x],
        }
    }

    /// Turns a dense section whose blocks are all equal into a uniform one.
    pub(crate) fn compact(self) -> Self {
        match self {
            Self::Dense(ids) if ids.iter().all(|&b| b == ids[0]) => Self::Uniform(ids[0]),
            other => other,
        }
    }
}

/// The blocks inside a [`Selection`], stored per section. Everything outside the selection,
/// and every section not stored, is air.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockGrid {
    selection: Selection,
    states: BlockStates,
    sections: HashMap<IVec3, Section>,
    light: LightData,
    biomes: BiomeMap,
    /// Block entities inside the selection, by position (M16).
    block_entities: BTreeMap<IVec3Key, BlockEntity>,
}

/// A block position ordered y, z, x (so block entities list in the order sections do).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct IVec3Key(i32, i32, i32);

impl From<IVec3> for IVec3Key {
    fn from(p: IVec3) -> Self {
        Self(p.y, p.z, p.x)
    }
}

impl BlockGrid {
    /// Empty grid (all air) over `selection`.
    pub fn new(selection: Selection) -> Self {
        Self {
            selection,
            states: BlockStates::default(),
            sections: HashMap::new(),
            light: LightData::default(),
            biomes: BiomeMap::default(),
            block_entities: BTreeMap::new(),
        }
    }

    /// The selection this grid covers.
    pub fn selection(&self) -> &Selection {
        &self.selection
    }

    /// The block-state table.
    pub fn states(&self) -> &BlockStates {
        &self.states
    }

    /// Mutable block-state table (for interning while loading).
    pub fn states_mut(&mut self) -> &mut BlockStates {
        &mut self.states
    }

    /// The block-state and biome tables together (far terrain interns into both,
    /// [`World::load_far`](crate::World::load_far)).
    pub fn tables_mut(&mut self) -> (&mut BlockStates, &mut Biomes) {
        (&mut self.states, self.biomes.biomes_mut())
    }

    /// Block id at a world position; [`AIR`] outside the selection or in empty sections.
    pub fn get(&self, pos: IVec3) -> BlockId {
        if !self.selection.contains(pos) {
            return AIR;
        }
        let key = pos.div_euclid(IVec3::splat(16));
        let local = pos.rem_euclid(IVec3::splat(16)).as_uvec3();
        self.sections.get(&key).map_or(AIR, |s| {
            s.get(local.x as usize, local.y as usize, local.z as usize)
        })
    }

    /// Saved block and sky light at a world position, also outside the selection within
    /// the loaded chunks (faces on the selection's edge look at their neighbour); see
    /// [`LightData::get`].
    pub fn light(&self, pos: IVec3) -> Light {
        self.light.get(pos)
    }

    /// The saved light of the loaded chunks.
    pub fn light_data(&self) -> &LightData {
        &self.light
    }

    /// Mutable light (for loading and tests).
    pub fn light_data_mut(&mut self) -> &mut LightData {
        &mut self.light
    }

    /// Biome at a world position (M10), also outside the selection within the loaded
    /// chunks; `None` where no section with biomes was loaded.
    pub fn biome(&self, pos: IVec3) -> Option<BiomeId> {
        self.biomes.get(pos)
    }

    /// The biomes of the loaded sections and their names.
    pub fn biome_map(&self) -> &BiomeMap {
        &self.biomes
    }

    /// Mutable biomes (for loading and tests).
    pub fn biome_map_mut(&mut self) -> &mut BiomeMap {
        &mut self.biomes
    }

    /// Block state at a world position.
    pub fn state(&self, pos: IVec3) -> &BlockState {
        self.states.get(self.get(pos))
    }

    /// Section at section coordinates (block position ÷ 16), if stored.
    pub fn section(&self, key: IVec3) -> Option<&Section> {
        self.sections.get(&key)
    }

    /// All stored sections (section coordinates → blocks), in no particular order.
    pub fn sections(&self) -> impl Iterator<Item = (IVec3, &Section)> {
        self.sections.iter().map(|(k, s)| (*k, s))
    }

    /// Stores a section. Blocks outside the selection are cleared to air; all-air sections
    /// are dropped.
    pub fn insert_section(&mut self, key: IVec3, section: Section) {
        let base = key * 16;
        let inside = |x: i32, y: i32, z: i32| self.selection.contains(base + IVec3::new(x, y, z));
        let fully_inside = inside(0, 0, 0) && inside(15, 15, 15);
        let section = if fully_inside {
            section
        } else {
            let mut ids = Box::new([AIR; 4096]);
            for y in 0..16 {
                for z in 0..16 {
                    for x in 0..16 {
                        if inside(x as i32, y as i32, z as i32) {
                            ids[(y << 8) | (z << 4) | x] = section.get(x, y, z);
                        }
                    }
                }
            }
            Section::Dense(ids).compact()
        };
        if section == Section::Uniform(AIR) {
            self.sections.remove(&key);
        } else {
            self.sections.insert(key, section);
        }
    }

    /// The block entities inside the selection (M16), ordered by y, then z, then x.
    pub fn block_entities(&self) -> impl Iterator<Item = &BlockEntity> {
        self.block_entities.values()
    }

    /// The block entity at a position, if any.
    pub fn block_entity(&self, pos: IVec3) -> Option<&BlockEntity> {
        self.block_entities.get(&pos.into())
    }

    /// Number of block entities.
    pub fn block_entity_count(&self) -> usize {
        self.block_entities.len()
    }

    /// Stores a block entity (replacing one at the same position). Positions outside the
    /// selection are ignored (returns false).
    pub fn insert_block_entity(&mut self, entity: BlockEntity) -> bool {
        if !self.selection.contains(entity.pos) {
            return false;
        }
        self.block_entities.insert(entity.pos.into(), entity);
        true
    }

    /// Forgets a chunk column's blocks, light, biomes and block entities (before it is read
    /// again).
    /// This grid moved to `selection` (M22 task 1): the chunks of both selections keep
    /// their blocks, light, biomes and block entities, the rest is left out, and the
    /// block-state and biome tables are kept whole, so every id stays valid. Chunks only
    /// `selection` covers are empty until read ([`crate::World::move_area`]).
    pub fn moved(&self, selection: Selection) -> Self {
        let old = self.selection;
        let both = move |cx: i32, cz: i32| {
            let inside = |s: &Selection| {
                cx * 16 + 15 >= s.min.x
                    && cx * 16 <= s.max.x
                    && cz * 16 + 15 >= s.min.z
                    && cz * 16 <= s.max.z
            };
            inside(&old) && inside(&selection)
        };
        Self {
            selection,
            states: self.states.clone(),
            sections: self
                .sections
                .iter()
                .filter(|(k, _)| both(k.x, k.z))
                .map(|(&k, v)| (k, v.clone()))
                .collect(),
            light: self.light.filtered(both),
            biomes: self.biomes.filtered(both),
            block_entities: self
                .block_entities
                .iter()
                .filter(|(_, e)| selection.contains(e.pos) && old.contains(e.pos))
                .map(|(&k, v)| (k, v.clone()))
                .collect(),
        }
    }

    pub(crate) fn clear_chunk(&mut self, cx: i32, cz: i32) {
        self.block_entities
            .retain(|_, e| (e.pos.x.div_euclid(16), e.pos.z.div_euclid(16)) != (cx, cz));
        self.sections.retain(|k, _| (k.x, k.z) != (cx, cz));
        self.light.remove_chunk(cx, cz);
        self.biomes.remove_column(cx, cz);
    }

    /// Sets one block. Positions outside the selection are ignored (returns false).
    pub fn set(&mut self, pos: IVec3, id: BlockId) -> bool {
        if !self.selection.contains(pos) {
            return false;
        }
        let key = pos.div_euclid(IVec3::splat(16));
        let l = pos.rem_euclid(IVec3::splat(16)).as_uvec3();
        let index = ((l.y << 8) | (l.z << 4) | l.x) as usize;
        let section = self.sections.entry(key).or_insert(Section::Uniform(AIR));
        if let Section::Uniform(u) = *section {
            if u == id {
                return true;
            }
            *section = Section::Dense(Box::new([u; 4096]));
        }
        if let Section::Dense(ids) = section {
            ids[index] = id;
        }
        true
    }

    /// Number of stored (non-air) sections.
    pub fn section_count(&self) -> usize {
        self.sections.len()
    }

    /// Approximate heap bytes of the blocks, saved light and biomes: table slots and boxed
    /// arrays.
    /// The block-state table and allocator overhead aren't counted (benchmarks, budgets).
    pub fn heap_bytes(&self) -> u64 {
        let slot = std::mem::size_of::<(IVec3, Section)>() as u64 + 1;
        let dense = self
            .sections
            .values()
            .filter(|s| matches!(s, Section::Dense(_)))
            .count() as u64;
        self.sections.capacity() as u64 * slot
            + dense * std::mem::size_of::<[BlockId; 4096]>() as u64
            + self.light.heap_bytes()
            + self.biomes.heap_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interning_reuses_ids_and_keeps_air_at_zero() {
        let mut s = BlockStates::default();
        assert_eq!(s.id(&BlockState::new("minecraft:air")), Some(AIR));
        let stone = s.intern(BlockState::new("minecraft:stone")).unwrap();
        let stairs = s
            .intern(BlockState::new("minecraft:oak_stairs").with("facing", "north"))
            .unwrap();
        assert_eq!(s.intern(BlockState::new("minecraft:stone")).unwrap(), stone);
        assert_ne!(stone, stairs);
        assert_eq!(s.get(stairs).properties["facing"], "north");
        assert_eq!(s.len(), 3);
    }

    #[test]
    fn grid_clips_to_selection_and_drops_air() {
        let sel = Selection::new(IVec3::new(0, 0, 0), IVec3::new(7, 31, 15));
        let mut grid = BlockGrid::new(sel);
        let stone = grid
            .states_mut()
            .intern(BlockState::new("minecraft:stone"))
            .unwrap();
        // Section (0,0,0) is half inside (x 0..8); section (0,1,0) fully stone, half inside.
        grid.insert_section(IVec3::ZERO, Section::Uniform(stone));
        grid.insert_section(IVec3::new(0, 1, 0), Section::Uniform(stone));
        // Section (1,0,0) is entirely outside → dropped.
        grid.insert_section(IVec3::new(1, 0, 0), Section::Uniform(stone));
        // An all-air section is not stored.
        grid.insert_section(IVec3::new(0, 2, 0), Section::Uniform(AIR));

        assert_eq!(grid.section_count(), 2);
        assert_eq!(grid.get(IVec3::new(7, 5, 5)), stone);
        assert_eq!(grid.get(IVec3::new(8, 5, 5)), AIR);
        assert_eq!(grid.get(IVec3::new(3, 20, 15)), stone);
        assert_eq!(grid.get(IVec3::new(-1, 5, 5)), AIR);
        assert_eq!(grid.state(IVec3::new(0, 0, 0)).name, "minecraft:stone");
    }

    #[test]
    fn set_creates_and_densifies_sections() {
        let sel = Selection::new(IVec3::splat(-16), IVec3::splat(15));
        let mut grid = BlockGrid::new(sel);
        let stone = grid
            .states_mut()
            .intern(BlockState::new("minecraft:stone"))
            .unwrap();
        assert!(grid.set(IVec3::new(-1, 2, 3), stone));
        assert!(!grid.set(IVec3::new(16, 0, 0), stone));
        assert_eq!(grid.get(IVec3::new(-1, 2, 3)), stone);
        assert_eq!(grid.get(IVec3::new(-2, 2, 3)), AIR);
        assert_eq!(grid.section_count(), 1);
    }

    #[test]
    fn heap_bytes_count_dense_sections() {
        let sel = Selection::new(IVec3::splat(0), IVec3::splat(31));
        let mut grid = BlockGrid::new(sel);
        let empty = grid.heap_bytes();
        grid.insert_section(IVec3::ZERO, Section::Uniform(1));
        let uniform = grid.heap_bytes();
        assert!(uniform < empty + 1024, "{empty} → {uniform}");
        assert!(grid.set(IVec3::new(16, 0, 0), 2));
        let dense = grid.heap_bytes();
        assert!(dense >= uniform + 8192, "{uniform} → {dense}");
    }

    #[test]
    fn compact_turns_uniform_dense_into_uniform() {
        let dense = Section::Dense(Box::new([5; 4096]));
        assert_eq!(dense.compact(), Section::Uniform(5));
        let mut ids = Box::new([5; 4096]);
        ids[17] = 6;
        let mixed = Section::Dense(ids).compact();
        assert_eq!(mixed.get(1, 0, 1), 6);
        assert_eq!(mixed.get(0, 0, 0), 5);
    }
}
