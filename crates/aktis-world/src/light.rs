//! Block light and sky light as the game saved them (`BlockLight` / `SkyLight` per section).
//!
//! Rules (the documented chunk format, corrected by what the 26.3 test saves hold):
//!
//! | Case | Light |
//! |---|---|
//! | Section has the array | Its nibble: index `y·256 + z·16 + x`, even index in the low nibble |
//! | `BlockLight` missing | 0 (no light reaches the section) |
//! | `SkyLight` missing, above the highest section with one (or the chunk has none) | 15 |
//! | `SkyLight` missing, section holds any non-air block | 0 |
//! | `SkyLight` missing, all-air section below the top | The bottom layer (same x, z) of the nearest section above that has one |
//! | Chunk not loaded, or saved without light (`isLightOn` missing or 0) | [`Light::FALLBACK`]: block 0, sky 15 |
//!
//! The game leaves out uniform arrays. The format documentation says a missing sky array
//! repeats the bottom layer of the section above; in the test saves that would light whole
//! solid sections under grass with 15 (caves at y −38 read 15 with stone above them), so
//! uniform sections that hold blocks are taken as dark: a section with any opaque block
//! can't be uniformly 15.
//!
//! Every section's arrays are kept, whatever the selection's height, because a missing sky
//! array looks upwards. Few sections have arrays (about 3 of 25 per chunk in the test
//! saves), and uniform arrays shrink to one value.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use glam::IVec3;

/// Light at a block: both values 0–15.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Light {
    /// Light from glowing blocks.
    pub block: u8,
    /// Light from the sky (the maximum, regardless of time of day).
    pub sky: u8,
}

impl Light {
    /// Used where the save has no light: block 0, sky 15.
    pub const FALLBACK: Light = Light { block: 0, sky: 15 };
}

/// 4096 light values of one section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Nibbles {
    /// Every value is the same.
    Uniform(u8),
    /// Two values per byte, as saved (even index = low nibble).
    Dense(Box<[u8; 2048]>),
}

impl Nibbles {
    /// From a saved 2048-byte array; `None` for another length.
    pub fn from_bytes(bytes: &[i8]) -> Option<Self> {
        let bytes: Box<[u8; 2048]> = bytes
            .iter()
            .map(|&b| b as u8)
            .collect::<Vec<u8>>()
            .into_boxed_slice()
            .try_into()
            .ok()?;
        let first = bytes[0] & 0x0F;
        let uniform = bytes.iter().all(|&b| b & 0x0F == first && b >> 4 == first);
        Some(if uniform {
            Self::Uniform(first)
        } else {
            Self::Dense(bytes)
        })
    }

    /// Value at local `(x, y, z)`, each 0..16.
    pub fn get(&self, x: usize, y: usize, z: usize) -> u8 {
        match self {
            Self::Uniform(v) => *v,
            Self::Dense(b) => {
                let i = (y << 8) | (z << 4) | x;
                let byte = b[i >> 1];
                if i & 1 == 0 { byte & 0x0F } else { byte >> 4 }
            }
        }
    }
}

/// The saved light arrays of one section.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SectionLight {
    /// `BlockLight`, if saved.
    pub block: Option<Nibbles>,
    /// `SkyLight`, if saved.
    pub sky: Option<Nibbles>,
}

/// The saved light of one chunk.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChunkLight {
    /// Section y → arrays (only sections that have at least one).
    pub sections: BTreeMap<i32, SectionLight>,
    /// Section ys that hold any block other than air (whole chunk, not only the selection).
    pub non_air: BTreeSet<i32>,
}

/// The light of the loaded chunks that were saved with light.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LightData {
    chunks: HashMap<(i32, i32), ChunkLight>,
}

impl LightData {
    /// Approximate heap bytes: table slots, tree entries and dense arrays (tree node overhead
    /// isn't counted).
    pub fn heap_bytes(&self) -> u64 {
        let slot = std::mem::size_of::<((i32, i32), ChunkLight)>() as u64 + 1;
        let entry = std::mem::size_of::<(i32, SectionLight)>() as u64;
        let dense = |n: &Option<Nibbles>| u64::from(matches!(n, Some(Nibbles::Dense(_)))) * 2048;
        self.chunks.capacity() as u64 * slot
            + self
                .chunks
                .values()
                .map(|c| {
                    c.sections.len() as u64 * entry
                        + c.non_air.len() as u64 * 4
                        + c.sections
                            .values()
                            .map(|s| dense(&s.block) + dense(&s.sky))
                            .sum::<u64>()
                })
                .sum::<u64>()
    }

    /// Records a chunk saved with light.
    pub fn insert_chunk(&mut self, cx: i32, cz: i32, chunk: ChunkLight) {
        self.chunks.insert((cx, cz), chunk);
    }

    /// A copy holding only the chunks `keep` accepts (an area that moves, M22 task 1).
    pub(crate) fn filtered(&self, keep: impl Fn(i32, i32) -> bool) -> Self {
        Self {
            chunks: self
                .chunks
                .iter()
                .filter(|&(&(cx, cz), _)| keep(cx, cz))
                .map(|(&k, v)| (k, v.clone()))
                .collect(),
        }
    }

    /// Forgets a chunk's light (before it is read again).
    pub(crate) fn remove_chunk(&mut self, cx: i32, cz: i32) {
        self.chunks.remove(&(cx, cz));
    }

    /// Whether the chunk was loaded with light.
    pub fn has_chunk(&self, cx: i32, cz: i32) -> bool {
        self.chunks.contains_key(&(cx, cz))
    }

    /// Number of chunks with light.
    pub fn chunk_count(&self) -> usize {
        self.chunks.len()
    }

    /// Number of saved (block, sky) arrays.
    pub fn array_count(&self) -> (usize, usize) {
        let mut counts = (0, 0);
        for s in self.chunks.values().flat_map(|c| c.sections.values()) {
            counts.0 += usize::from(s.block.is_some());
            counts.1 += usize::from(s.sky.is_some());
        }
        counts
    }

    /// Light at a world position (see the module docs for the rules).
    pub fn get(&self, pos: IVec3) -> Light {
        let key = pos.div_euclid(IVec3::splat(16));
        let Some(chunk) = self.chunks.get(&(key.x, key.z)) else {
            return Light::FALLBACK;
        };
        let sections = &chunk.sections;
        let l = pos.rem_euclid(IVec3::splat(16)).as_uvec3();
        let (x, y, z) = (l.x as usize, l.y as usize, l.z as usize);
        let here = sections.get(&key.y);
        let block = here
            .and_then(|s| s.block.as_ref())
            .map_or(0, |n| n.get(x, y, z));
        let sky = match here.and_then(|s| s.sky.as_ref()) {
            Some(n) => n.get(x, y, z),
            None => match sections
                .range(key.y + 1..)
                .find_map(|(_, s)| s.sky.as_ref())
            {
                None => 15,
                Some(_) if chunk.non_air.contains(&key.y) => 0,
                Some(above) => above.get(x, 0, z),
            },
        };
        Light { block, sky }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A saved array from 4096 values.
    pub(crate) fn bytes(values: &dyn Fn(usize, usize, usize) -> u8) -> Vec<i8> {
        let mut out = vec![0u8; 2048];
        for y in 0..16 {
            for z in 0..16 {
                for x in 0..16 {
                    let i = (y << 8) | (z << 4) | x;
                    let v = values(x, y, z) & 0x0F;
                    out[i >> 1] |= if i & 1 == 0 { v } else { v << 4 };
                }
            }
        }
        out.into_iter().map(|b| b as i8).collect()
    }

    #[test]
    fn nibble_order_and_compaction() {
        let n = Nibbles::from_bytes(&bytes(&|x, y, z| ((x + 2 * z + 3 * y) % 16) as u8)).unwrap();
        assert!(matches!(n, Nibbles::Dense(_)));
        assert_eq!(n.get(0, 0, 0), 0);
        assert_eq!(n.get(1, 0, 0), 1, "odd index: high nibble");
        assert_eq!(n.get(0, 0, 1), 2);
        assert_eq!(n.get(0, 1, 0), 3);
        assert_eq!(n.get(15, 15, 15), (15 + 30 + 45) % 16);
        assert_eq!(
            Nibbles::from_bytes(&bytes(&|_, _, _| 15)),
            Some(Nibbles::Uniform(15))
        );
        assert_eq!(Nibbles::from_bytes(&[0; 100]), None);
    }

    #[test]
    fn missing_arrays_follow_the_rules() {
        let mut light = LightData::default();
        let mut chunk = ChunkLight::default();
        // Section 4: sky data whose bottom layer is 15 at x < 8 and 0 at x ≥ 8; a torch.
        chunk.sections.insert(
            4,
            SectionLight {
                block: Some(
                    Nibbles::from_bytes(&bytes(&|x, y, _| {
                        if y == 2 { 14 - x as u8 % 8 } else { 0 }
                    }))
                    .unwrap(),
                ),
                sky: Some(
                    Nibbles::from_bytes(&bytes(&|x, y, _| if y == 0 && x >= 8 { 0 } else { 15 }))
                        .unwrap(),
                ),
            },
        );
        // Section 1: block light only; sections 0, 1 and 3 hold blocks, 2 is all air.
        chunk.sections.insert(
            1,
            SectionLight {
                block: Some(Nibbles::Uniform(7)),
                sky: None,
            },
        );
        chunk.non_air = [0, 1, 3, 4].into();
        light.insert_chunk(0, 0, chunk);
        // A lit chunk without arrays.
        light.insert_chunk(1, 0, ChunkLight::default());

        let at = |x, y, z| light.get(IVec3::new(x, y, z));
        // Inside section 4.
        assert_eq!(at(3, 66, 0), Light { block: 11, sky: 15 });
        assert_eq!(at(9, 64, 0), Light { block: 0, sky: 0 });
        // All-air section 2: the bottom layer of section 4, per column.
        assert_eq!(at(3, 40, 5).sky, 15);
        assert_eq!(at(9, 40, 5).sky, 0);
        // Sections with blocks and no sky array are dark, whatever is above them.
        assert_eq!(at(3, 56, 5).sky, 0, "section 3 under an open column");
        assert_eq!(
            at(3, 20, 5),
            Light { block: 7, sky: 0 },
            "section 1: block only"
        );
        // Below every section with blocks (all air, no data): the wiki rule again.
        assert_eq!(at(3, -60, 5).sky, 15);
        // Above every array: sky 15, block 0.
        assert_eq!(at(9, 200, 5), Light { block: 0, sky: 15 });
        // The lit chunk without arrays, and an unknown chunk.
        assert_eq!(at(20, 0, 0), Light::FALLBACK);
        assert!(light.has_chunk(1, 0));
        assert_eq!(at(-5, 0, 0), Light::FALLBACK);
        assert_eq!(light.chunk_count(), 2);
        assert_eq!(light.array_count(), (2, 1));
    }
}
