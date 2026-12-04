//! Material overrides resolved for the path tracer (M14 task 1, ADR 0028).
//!
//! [`MaterialMap::resolve`] turns the scene's ordered `[[materials]]` list into a material
//! table (one [`GpuMaterial`] per override, entry 0 = none) and, for every block state of
//! the world, the table entry that wins for it: a block id beats a tag, a tag beats a group,
//! and among equals the later entry wins. The engine writes the winning entry of each quad's
//! block state into its per-quad info texture, so editing an override never re-meshes.

use aktis_assets::BlockTags;
use aktis_scene::material::{MAX_EMISSION, MAX_IOR, MAX_MATERIALS, MIN_IOR};
use aktis_scene::{MaterialOverride, MaterialTarget};
use aktis_world::BlockStates;

/// Value of a [`GpuMaterial`] field that is not set (the LabPBR map or vanilla look stays).
pub const UNSET: f32 = -1.0;

/// One material table entry (32 bytes, `Pod`), matches the `materials` uniform in
/// `trace.wgsl`: `a` = (emission, smoothness, metalness, ior), `b` = (refractive 0/1,
/// subsurface, unused, unused); [`UNSET`] where the override leaves a field alone.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GpuMaterial {
    /// Emission, smoothness, metalness, index of refraction.
    pub a: [f32; 4],
    /// Refractive (1 on, 0 off), subsurface, unused, unused.
    pub b: [f32; 4],
}

impl GpuMaterial {
    /// The entry that sets nothing (table entry 0).
    pub const NONE: Self = Self {
        a: [UNSET; 4],
        b: [UNSET, UNSET, 0.0, 0.0],
    };

    /// The entry for `o`, with values clamped to their ranges.
    pub fn from_override(o: &MaterialOverride) -> Self {
        let clean = |v: Option<f32>, lo: f32, hi: f32| match v {
            Some(x) if x.is_finite() => x.clamp(lo, hi),
            _ => UNSET,
        };
        Self {
            a: [
                clean(o.emission, 0.0, MAX_EMISSION),
                clean(o.smoothness, 0.0, 1.0),
                clean(o.metalness, 0.0, 1.0),
                clean(o.ior, MIN_IOR, MAX_IOR),
            ],
            b: [
                o.refractive.map_or(UNSET, |r| if r { 1.0 } else { 0.0 }),
                clean(o.subsurface, 0.0, 1.0),
                0.0,
                0.0,
            ],
        }
    }

    /// The emission override, if set.
    pub fn emission(&self) -> Option<f32> {
        (self.a[0] >= 0.0).then_some(self.a[0])
    }

    /// Whether the entry makes the block refractive.
    pub fn refractive(&self) -> bool {
        self.b[0] > 0.5
    }
}

/// The resolved overrides of one scene for one world.
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialMap {
    /// Entry 0 is [`GpuMaterial::NONE`]; entry `i + 1` belongs to the scene's override `i`.
    table: Vec<GpuMaterial>,
    /// Table entry per block state id (0 = none).
    per_state: Vec<u8>,
}

impl Default for MaterialMap {
    fn default() -> Self {
        Self {
            table: vec![GpuMaterial::NONE],
            per_state: Vec::new(),
        }
    }
}

impl MaterialMap {
    /// Resolves `overrides` for the block states of `states` (names), with `tags` for tag
    /// targets. Overrides past [`MAX_MATERIALS`] are ignored (logged).
    pub fn resolve(overrides: &[MaterialOverride], states: &BlockStates, tags: &BlockTags) -> Self {
        let names: Vec<&str> = {
            let mut v = vec![""; states.len()];
            for (id, s) in states.iter() {
                v[usize::from(id)] = &s.name;
            }
            v
        };
        Self::resolve_names(overrides, &names, tags)
    }

    /// [`Self::resolve`] for block names indexed by state id.
    pub fn resolve_names(overrides: &[MaterialOverride], names: &[&str], tags: &BlockTags) -> Self {
        if overrides.len() > MAX_MATERIALS {
            log::warn!(
                "{} material overrides; only the first {MAX_MATERIALS} are used",
                overrides.len()
            );
        }
        let overrides = &overrides[..overrides.len().min(MAX_MATERIALS)];
        let mut table = vec![GpuMaterial::NONE];
        table.extend(overrides.iter().map(GpuMaterial::from_override));
        let tag_sets: Vec<Option<std::collections::BTreeSet<String>>> = overrides
            .iter()
            .map(|o| match &o.target {
                MaterialTarget::Tag(t) => Some(tags.blocks(t)),
                _ => None,
            })
            .collect();
        let per_state = names
            .iter()
            .map(|name| {
                let mut best: Option<(u8, usize)> = None;
                for (i, o) in overrides.iter().enumerate() {
                    let hit = match &o.target {
                        MaterialTarget::Block(id) => id == name,
                        MaterialTarget::Tag(_) => {
                            tag_sets[i].as_ref().is_some_and(|s| s.contains(*name))
                        }
                        MaterialTarget::Group(g) => g.contains(name),
                    };
                    let rank = o.target.rank();
                    if hit && best.is_none_or(|(r, _)| rank >= r) {
                        best = Some((rank, i));
                    }
                }
                best.map_or(0, |(_, i)| (i + 1) as u8)
            })
            .collect();
        Self { table, per_state }
    }

    /// The material table (entry 0 = none).
    pub fn table(&self) -> &[GpuMaterial] {
        &self.table
    }

    /// The table entry of block state `state` (0 = none, also for unknown states).
    pub fn entry(&self, state: u16) -> u8 {
        self.per_state.get(usize::from(state)).copied().unwrap_or(0)
    }

    /// The material of block state `state`.
    pub fn material(&self, state: u16) -> &GpuMaterial {
        &self.table[usize::from(self.entry(state))]
    }

    /// Whether no block has an override.
    pub fn is_empty(&self) -> bool {
        self.per_state.iter().all(|&e| e == 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aktis_scene::MaterialGroup;

    fn o(target: &str) -> MaterialOverride {
        MaterialOverride::new(MaterialTarget::parse(target).unwrap())
    }

    #[test]
    fn block_beats_tag_beats_group_and_later_wins() {
        let mut tags = BlockTags::default();
        tags.add(
            "minecraft:shiny",
            br#"{"values": ["minecraft:glass", "minecraft:stone"]}"#,
        );
        let names = [
            "minecraft:air",
            "minecraft:glass",
            "minecraft:stone",
            "minecraft:dirt",
        ];
        let overrides = vec![
            MaterialOverride {
                emission: Some(1.0),
                ..o("#minecraft:shiny")
            },
            MaterialOverride {
                smoothness: Some(0.5),
                ..o("minecraft:stone")
            },
            MaterialOverride {
                ior: Some(1.5),
                ..o("group:glass")
            },
            MaterialOverride {
                metalness: Some(1.0),
                ..o("minecraft:stone")
            },
        ];
        let map = MaterialMap::resolve_names(&overrides, &names, &tags);
        assert_eq!(map.table().len(), 5);
        assert_eq!(map.entry(0), 0, "air has none");
        assert_eq!(map.entry(1), 1, "tag beats group");
        assert_eq!(
            map.entry(2),
            4,
            "block beats tag; the later block entry wins"
        );
        assert_eq!(map.entry(3), 0);
        assert_eq!(map.entry(99), 0, "unknown states have none");
        assert_eq!(map.material(2).a[2], 1.0);
        assert_eq!(
            map.material(2).a[1],
            UNSET,
            "the winner's unset fields stay unset"
        );
    }

    #[test]
    fn values_are_clamped_and_unset_marked() {
        let m = GpuMaterial::from_override(&MaterialOverride {
            emission: Some(100.0),
            smoothness: Some(-1.0),
            ior: Some(0.5),
            refractive: Some(true),
            subsurface: Some(f32::NAN),
            ..MaterialOverride::new(MaterialTarget::Group(MaterialGroup::Glass))
        });
        assert_eq!(m.a, [MAX_EMISSION, 0.0, UNSET, MIN_IOR]);
        assert_eq!(m.b[..2], [1.0, UNSET]);
        assert!(m.refractive());
        assert_eq!(m.emission(), Some(MAX_EMISSION));
        assert_eq!(GpuMaterial::NONE.emission(), None);
        assert!(!GpuMaterial::NONE.refractive());
    }

    #[test]
    fn table_is_capped() {
        let many = vec![o("minecraft:stone"); MAX_MATERIALS + 10];
        let map = MaterialMap::resolve_names(&many, &["minecraft:stone"], &BlockTags::default());
        assert_eq!(map.table().len(), MAX_MATERIALS + 1);
        assert_eq!(map.entry(0) as usize, MAX_MATERIALS);
    }
}
