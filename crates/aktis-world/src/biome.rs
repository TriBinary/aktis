//! Biomes of the loaded sections (M10 task 1).
//!
//! 1.18+ sections store their biomes in a 4×4×4 grid of cells (one cell per 4×4×4 blocks):
//! `biomes: {palette: ["minecraft:plains", …], data?}`, the packed indices using
//! ⌈log2(palette length)⌉ bits each (no minimum, unlike block states), not spanning longs,
//! cell index `y·16 + z·4 + x`; `data` is absent when the palette has one entry. Aktis takes
//! the cell holding each block; the game's seed-based jitter of biome edges isn't copied
//! (the tint blend smooths the 4-block steps, M10 decision 5).

use std::collections::HashMap;

use glam::IVec3;
use serde::Deserialize;

/// Index into [`Biomes`].
pub type BiomeId = u16;

/// Id of `minecraft:plains` in every [`Biomes`] table: the biome of anything without biome
/// data.
pub const PLAINS: BiomeId = 0;

/// Interned biome names (`minecraft:plains`, `mypack:glade`, …). [`PLAINS`] is always 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Biomes {
    names: Vec<String>,
    ids: HashMap<String, BiomeId>,
}

impl Default for Biomes {
    fn default() -> Self {
        let plains = "minecraft:plains".to_owned();
        Self {
            names: vec![plains.clone()],
            ids: HashMap::from([(plains, PLAINS)]),
        }
    }
}

impl Biomes {
    /// Id of `name`, adding it if new. A name without a namespace gets `minecraft:`. Past
    /// 65 536 names, new ones read as [`PLAINS`] (logged).
    pub fn intern(&mut self, name: &str) -> BiomeId {
        let name = if name.contains(':') {
            name.to_owned()
        } else {
            format!("minecraft:{name}")
        };
        if let Some(&id) = self.ids.get(&name) {
            return id;
        }
        let Ok(id) = BiomeId::try_from(self.names.len()) else {
            log::warn!("too many biomes; {name} reads as plains");
            return PLAINS;
        };
        self.names.push(name.clone());
        self.ids.insert(name, id);
        id
    }

    /// The name of `id` (`minecraft:plains` for an unknown id).
    pub fn name(&self, id: BiomeId) -> &str {
        self.names.get(usize::from(id)).unwrap_or(&self.names[0])
    }

    /// Id of an already-interned name.
    pub fn id(&self, name: &str) -> Option<BiomeId> {
        self.ids.get(name).copied()
    }

    /// Number of names (including plains).
    pub fn len(&self) -> usize {
        self.names.len()
    }

    /// Always false: plains is always present.
    pub fn is_empty(&self) -> bool {
        false
    }

    /// `(id, name)` pairs in id order.
    pub fn iter(&self) -> impl Iterator<Item = (BiomeId, &str)> {
        self.names
            .iter()
            .enumerate()
            .map(|(i, n)| (i as BiomeId, n.as_str()))
    }
}

/// One section's biomes: 4×4×4 cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BiomeSection {
    /// One biome for the whole section.
    Uniform(BiomeId),
    /// One biome per cell, index `y·16 + z·4 + x` (cell coordinates 0..4).
    Cells(Box<[BiomeId; 64]>),
}

impl BiomeSection {
    /// Biome of the block at section-local `(x, y, z)`, each 0..16.
    pub fn get(&self, x: usize, y: usize, z: usize) -> BiomeId {
        match self {
            Self::Uniform(id) => *id,
            Self::Cells(c) => c[((y >> 2) << 4) | ((z >> 2) << 2) | (x >> 2)],
        }
    }

    /// Decodes a section from its palette (already interned) and packed indices. Errors
    /// name the problem (wrong length, index outside the palette).
    pub(crate) fn decode(palette: &[BiomeId], data: Option<&[i64]>) -> Result<Self, String> {
        match (palette.len(), data) {
            (0, _) => Err("empty biome palette".into()),
            (1, _) => Ok(Self::Uniform(palette[0])),
            (n, None) => Err(format!("{n} biomes but no data")),
            (n, Some(data)) => {
                let bits = (usize::BITS - (n - 1).leading_zeros()) as usize;
                let per_long = 64 / bits;
                if data.len() != 64usize.div_ceil(per_long) {
                    return Err(format!("biome data has {} longs", data.len()));
                }
                let mask = (1u64 << bits) - 1;
                let mut cells = Box::new([PLAINS; 64]);
                for (k, cell) in cells.iter_mut().enumerate() {
                    let i = (data[k / per_long] as u64 >> ((k % per_long) * bits)) & mask;
                    *cell = *palette
                        .get(i as usize)
                        .ok_or_else(|| format!("biome index {i} out of palette"))?;
                }
                if cells.iter().all(|&c| c == cells[0]) {
                    return Ok(Self::Uniform(cells[0]));
                }
                Ok(Self::Cells(cells))
            }
        }
    }
}

/// The biomes of the loaded sections, keyed by section coordinates (block position ÷ 16),
/// with their name table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BiomeMap {
    biomes: Biomes,
    sections: HashMap<IVec3, BiomeSection>,
}

impl BiomeMap {
    /// The biome names.
    pub fn biomes(&self) -> &Biomes {
        &self.biomes
    }

    /// Mutable biome names (for interning while loading).
    pub fn biomes_mut(&mut self) -> &mut Biomes {
        &mut self.biomes
    }

    /// Biome at a block position, `None` where no section with biomes was loaded.
    pub fn get(&self, pos: IVec3) -> Option<BiomeId> {
        let key = pos.div_euclid(IVec3::splat(16));
        let l = pos.rem_euclid(IVec3::splat(16)).as_uvec3();
        self.sections
            .get(&key)
            .map(|s| s.get(l.x as usize, l.y as usize, l.z as usize))
    }

    /// Stores a section's biomes.
    pub fn insert(&mut self, key: IVec3, section: BiomeSection) {
        self.sections.insert(key, section);
    }

    /// Sets one section to one biome (tests, generated worlds).
    pub fn fill(&mut self, key: IVec3, name: &str) {
        let id = self.biomes.intern(name);
        self.sections.insert(key, BiomeSection::Uniform(id));
    }

    /// A copy with the same name table holding only the chunk columns `keep` accepts (an
    /// area that moves, M22 task 1).
    pub(crate) fn filtered(&self, keep: impl Fn(i32, i32) -> bool) -> Self {
        Self {
            biomes: self.biomes.clone(),
            sections: self
                .sections
                .iter()
                .filter(|(k, _)| keep(k.x, k.z))
                .map(|(&k, v)| (k, v.clone()))
                .collect(),
        }
    }

    /// Forgets the biomes of a chunk column (before it is read again).
    pub(crate) fn remove_column(&mut self, cx: i32, cz: i32) {
        self.sections.retain(|k, _| (k.x, k.z) != (cx, cz));
    }

    /// Number of sections with biomes.
    pub fn section_count(&self) -> usize {
        self.sections.len()
    }

    /// Approximate heap bytes (table slots and cell arrays).
    pub fn heap_bytes(&self) -> u64 {
        let slot = std::mem::size_of::<(IVec3, BiomeSection)>() as u64 + 1;
        let cells = self
            .sections
            .values()
            .filter(|s| matches!(s, BiomeSection::Cells(_)))
            .count() as u64;
        self.sections.capacity() as u64 * slot + cells * 128
    }

    /// Interns a section's palette and stores its cells; bad data is logged and the section
    /// reads as its first palette entry (or plains).
    pub(crate) fn insert_raw(&mut self, key: IVec3, palette: &[String], data: Option<&[i64]>) {
        let ids: Vec<BiomeId> = palette.iter().map(|n| self.biomes.intern(n)).collect();
        let section = BiomeSection::decode(&ids, data).unwrap_or_else(|msg| {
            log::warn!("section {key}: {msg}; using its first biome");
            BiomeSection::Uniform(ids.first().copied().unwrap_or(PLAINS))
        });
        self.insert(key, section);
    }
}

/// A section's `biomes` compound as saved.
#[derive(Debug, Deserialize)]
pub(crate) struct RawBiomes {
    #[serde(default)]
    pub(crate) palette: Vec<String>,
    pub(crate) data: Option<fastnbt::LongArray>,
}

/// Packs 64 cell indices the way the game does (tests).
#[cfg(test)]
pub(crate) fn pack(indices: &[u16; 64], palette_len: usize) -> Vec<i64> {
    let bits = (usize::BITS - (palette_len - 1).leading_zeros()) as usize;
    let per_long = 64 / bits;
    let mut out = vec![0u64; 64usize.div_ceil(per_long)];
    for (i, &v) in indices.iter().enumerate() {
        out[i / per_long] |= u64::from(v) << ((i % per_long) * bits);
    }
    out.into_iter().map(|w| w as i64).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interning_keeps_plains_at_zero_and_adds_namespaces() {
        let mut b = Biomes::default();
        assert_eq!(b.intern("minecraft:plains"), PLAINS);
        let desert = b.intern("desert");
        assert_eq!(b.name(desert), "minecraft:desert");
        assert_eq!(b.intern("minecraft:desert"), desert);
        assert_eq!(b.name(999), "minecraft:plains");
        assert_eq!(b.len(), 2);
    }

    #[test]
    fn single_and_packed_palettes_decode() {
        assert_eq!(
            BiomeSection::decode(&[7], None).unwrap(),
            BiomeSection::Uniform(7)
        );
        // Three biomes (2 bits): cell x picks the biome, x = 3 repeats the first.
        let mut idx = [0u16; 64];
        for (k, i) in idx.iter_mut().enumerate() {
            *i = [0, 1, 2, 0][k % 4];
        }
        let s = BiomeSection::decode(&[4, 5, 6], Some(&pack(&idx, 3))).unwrap();
        assert_eq!(s.get(0, 0, 0), 4);
        assert_eq!(s.get(5, 15, 9), 5);
        assert_eq!(s.get(11, 3, 3), 6);
        assert_eq!(s.get(15, 0, 15), 4);
        // Two biomes use one bit per cell.
        assert_eq!(pack(&[1; 64], 2).len(), 1);
        assert!(BiomeSection::decode(&[1, 2], Some(&[0, 0])).is_err());
        assert!(BiomeSection::decode(&[1, 2, 3], Some(&pack(&[3; 64], 4))).is_err());
        // Packed but all the same → uniform.
        assert_eq!(
            BiomeSection::decode(&[1, 2], Some(&pack(&[1; 64], 2))).unwrap(),
            BiomeSection::Uniform(2)
        );
    }

    #[test]
    fn map_looks_up_by_block_position() {
        let mut m = BiomeMap::default();
        m.fill(IVec3::new(-1, 4, 0), "minecraft:swamp");
        let swamp = m.biomes().id("minecraft:swamp").unwrap();
        assert_eq!(m.get(IVec3::new(-1, 64, 3)), Some(swamp));
        assert_eq!(m.get(IVec3::new(0, 64, 3)), None);
        m.insert_raw(IVec3::ZERO, &["a".into(), "b".into()], Some(&[0, 0, 0]));
        assert_eq!(m.get(IVec3::new(0, 0, 0)), m.biomes().id("minecraft:a"));
    }
}
