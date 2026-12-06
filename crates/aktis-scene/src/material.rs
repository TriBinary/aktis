//! Material overrides (M14, ADR 0028): per block, block tag or built-in group, the material
//! values the path tracer uses instead of the vanilla look or the LabPBR maps.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Largest number of overrides a scene keeps (the path tracer's material table holds one
/// entry per override, plus "none").
pub const MAX_MATERIALS: usize = 255;

/// Index of refraction of window glass (the default for refractive overrides).
pub const GLASS_IOR: f32 = 1.52;

/// Largest [`MaterialOverride::emission`].
pub const MAX_EMISSION: f32 = 16.0;

/// Smallest [`MaterialOverride::ior`].
pub const MIN_IOR: f32 = 1.0;

/// Largest [`MaterialOverride::ior`].
pub const MAX_IOR: f32 = 3.0;

/// One material override (`[[materials]]`). Every field but `target` is optional: an unset
/// field keeps what the LabPBR maps or the vanilla look give (answer 2). The set number
/// fields are animatable as `materials.<target>.<field>` (M20); `refractive` isn't.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MaterialOverride {
    /// What the override applies to.
    pub target: MaterialTarget,
    /// Glow in the texture's colour, as a light level ÷ 15 (1 = as bright as a level-15
    /// block); 0–[`MAX_EMISSION`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emission: Option<f32>,
    /// Surface smoothness 0–1 (LabPBR's perceptual smoothness).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smoothness: Option<f32>,
    /// Metalness 0–1: 1 reflects like a metal whose F0 is the albedo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metalness: Option<f32>,
    /// Index of refraction ([`MIN_IOR`]–[`MAX_IOR`]): a dielectric's F0, and the bend of
    /// refractive blocks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ior: Option<f32>,
    /// Bend rays through the block's see-through texels (glass refraction, M14 task 2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refractive: Option<bool>,
    /// Share of diffuse light let through to the other side, 0–1 (subsurface scattering,
    /// M14 task 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subsurface: Option<f32>,
}

impl MaterialOverride {
    /// An override of `target` that sets nothing yet.
    pub fn new(target: MaterialTarget) -> Self {
        Self {
            target,
            emission: None,
            smoothness: None,
            metalness: None,
            ior: None,
            refractive: None,
            subsurface: None,
        }
    }

    /// The overrides new projects start with (answers 15 and 19): refractive glass and
    /// subsurface scattering in leaves and plants.
    pub fn new_project_defaults() -> Vec<MaterialOverride> {
        vec![
            MaterialOverride {
                ior: Some(GLASS_IOR),
                refractive: Some(true),
                ..Self::new(MaterialTarget::Group(MaterialGroup::Glass))
            },
            MaterialOverride {
                subsurface: Some(0.4),
                ..Self::new(MaterialTarget::Group(MaterialGroup::Leaves))
            },
            MaterialOverride {
                subsurface: Some(0.4),
                ..Self::new(MaterialTarget::Group(MaterialGroup::Plants))
            },
        ]
    }

    /// Whether the override sets anything.
    pub fn is_empty(&self) -> bool {
        self.emission.is_none()
            && self.smoothness.is_none()
            && self.metalness.is_none()
            && self.ior.is_none()
            && self.refractive.is_none()
            && self.subsurface.is_none()
    }
}

/// What an override applies to: `"minecraft:stone"`, `"#minecraft:leaves"` or
/// `"group:glass"` in files.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum MaterialTarget {
    /// One block id (every state of it), with its namespace.
    Block(String),
    /// A block tag (without the `#`), with its namespace.
    Tag(String),
    /// A built-in group.
    Group(MaterialGroup),
}

impl MaterialTarget {
    /// Parses the file form; ids without a namespace get `minecraft:`. `None` for an empty
    /// id or an unknown group.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if let Some(group) = text.strip_prefix("group:") {
            return MaterialGroup::ALL
                .into_iter()
                .find(|g| g.id() == group)
                .map(Self::Group);
        }
        let (tag, id) = match text.strip_prefix('#') {
            Some(id) => (true, id),
            None => (false, text),
        };
        if id.is_empty() || id.ends_with(':') {
            return None;
        }
        let id = if id.contains(':') {
            id.to_owned()
        } else {
            format!("minecraft:{id}")
        };
        Some(if tag { Self::Tag(id) } else { Self::Block(id) })
    }

    /// Precedence when several overrides match a block (answer 7): block 2, tag 1, group 0.
    pub fn rank(&self) -> u8 {
        match self {
            Self::Block(_) => 2,
            Self::Tag(_) => 1,
            Self::Group(_) => 0,
        }
    }
}

impl fmt::Display for MaterialTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Block(id) => f.write_str(id),
            Self::Tag(id) => write!(f, "#{id}"),
            Self::Group(g) => write!(f, "group:{}", g.id()),
        }
    }
}

impl Serialize for MaterialTarget {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for MaterialTarget {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown material target `{text}`")))
    }
}

/// Built-in block groups (answer 6), matched by block name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MaterialGroup {
    /// Glass blocks and panes, plain, stained and tinted.
    Glass,
    /// Every kind of leaves.
    Leaves,
    /// Flowers, grass, ferns, crops, saplings, vines and the like.
    Plants,
    /// Ores (stone, deepslate and nether), and ancient debris.
    Ores,
    /// Blocks of metal: iron, gold, copper (all stages), netherite.
    Metals,
}

impl MaterialGroup {
    /// Every group, in UI order.
    pub const ALL: [MaterialGroup; 5] = [
        MaterialGroup::Glass,
        MaterialGroup::Leaves,
        MaterialGroup::Plants,
        MaterialGroup::Ores,
        MaterialGroup::Metals,
    ];

    /// The id after `group:` in files.
    pub fn id(self) -> &'static str {
        match self {
            Self::Glass => "glass",
            Self::Leaves => "leaves",
            Self::Plants => "plants",
            Self::Ores => "ores",
            Self::Metals => "metals",
        }
    }

    /// The name shown in the UI.
    pub fn label(self) -> &'static str {
        match self {
            Self::Glass => "All glass",
            Self::Leaves => "All leaves",
            Self::Plants => "All plants",
            Self::Ores => "All ores",
            Self::Metals => "Metal blocks",
        }
    }

    /// Whether the block `name` (`namespace:path`) belongs to the group. Only `minecraft:`
    /// blocks are matched.
    pub fn contains(self, name: &str) -> bool {
        let Some(path) = name.strip_prefix("minecraft:") else {
            return false;
        };
        match self {
            Self::Glass => {
                path == "glass" || path.ends_with("_glass") || path.ends_with("glass_pane")
            }
            Self::Leaves => path.ends_with("_leaves"),
            Self::Plants => is_plant(path),
            Self::Ores => path.ends_with("_ore") || path == "ancient_debris",
            Self::Metals => {
                matches!(
                    path,
                    "iron_block"
                        | "gold_block"
                        | "netherite_block"
                        | "raw_iron_block"
                        | "raw_gold_block"
                        | "raw_copper_block"
                ) || (path.ends_with("copper") && !path.contains("raw"))
                    || path.ends_with("cut_copper")
                    || path.ends_with("copper_block")
            }
        }
    }
}

/// Plants: flowers, grass, ferns, crops, saplings, vines and the like (by name).
fn is_plant(path: &str) -> bool {
    const EXACT: &[&str] = &[
        "short_grass",
        "grass",
        "tall_grass",
        "fern",
        "large_fern",
        "dead_bush",
        "short_dry_grass",
        "tall_dry_grass",
        "bush",
        "firefly_bush",
        "dandelion",
        "poppy",
        "blue_orchid",
        "allium",
        "azure_bluet",
        "oxeye_daisy",
        "cornflower",
        "lily_of_the_valley",
        "wither_rose",
        "torchflower",
        "sunflower",
        "lilac",
        "rose_bush",
        "peony",
        "pitcher_plant",
        "pink_petals",
        "wildflowers",
        "leaf_litter",
        "spore_blossom",
        "wheat",
        "carrots",
        "potatoes",
        "beetroots",
        "torchflower_crop",
        "pitcher_crop",
        "sweet_berry_bush",
        "vine",
        "glow_lichen",
        "cave_vines",
        "cave_vines_plant",
        "weeping_vines",
        "weeping_vines_plant",
        "twisting_vines",
        "twisting_vines_plant",
        "sugar_cane",
        "lily_pad",
        "seagrass",
        "tall_seagrass",
        "kelp",
        "kelp_plant",
        "hanging_roots",
        "crimson_roots",
        "warped_roots",
        "nether_sprouts",
        "big_dripleaf",
        "big_dripleaf_stem",
        "small_dripleaf",
        "moss_carpet",
        "pale_moss_carpet",
        "pale_hanging_moss",
        "mangrove_propagule",
        "eyeblossom",
        "open_eyeblossom",
        "closed_eyeblossom",
        "cactus_flower",
    ];
    EXACT.contains(&path)
        || path.ends_with("_sapling")
        || path.ends_with("_tulip")
        || path.ends_with("_stem") && (path.starts_with("melon") || path.starts_with("pumpkin"))
}

/// Glowing blocks (M14 task 5, `[block_light]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BlockLight {
    /// Multiplier on every block's glow: light levels, LabPBR emission maps and emission
    /// overrides (path tracer only). At least 0.
    pub strength: f32,
}

impl Default for BlockLight {
    fn default() -> Self {
        Self { strength: 1.0 }
    }
}

impl BlockLight {
    /// [`BlockLight::strength`] made finite and at least 0.
    pub fn strength(&self) -> f32 {
        if self.strength.is_finite() {
            self.strength.max(0.0)
        } else {
            1.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_parse_and_print() {
        let cases = [
            (
                "minecraft:stone",
                MaterialTarget::Block("minecraft:stone".into()),
            ),
            ("stone", MaterialTarget::Block("minecraft:stone".into())),
            (
                "#minecraft:leaves",
                MaterialTarget::Tag("minecraft:leaves".into()),
            ),
            ("#leaves", MaterialTarget::Tag("minecraft:leaves".into())),
            ("group:glass", MaterialTarget::Group(MaterialGroup::Glass)),
        ];
        for (text, target) in cases {
            assert_eq!(MaterialTarget::parse(text), Some(target.clone()), "{text}");
            assert_eq!(MaterialTarget::parse(&target.to_string()), Some(target));
        }
        for bad in ["", "#", "group:nope", "minecraft:"] {
            assert_eq!(MaterialTarget::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn groups_match_names() {
        let g = |group: MaterialGroup, name: &str| group.contains(name);
        assert!(g(MaterialGroup::Glass, "minecraft:glass"));
        assert!(g(MaterialGroup::Glass, "minecraft:red_stained_glass_pane"));
        assert!(g(MaterialGroup::Glass, "minecraft:tinted_glass"));
        assert!(g(MaterialGroup::Glass, "minecraft:glass_pane"));
        assert!(!g(MaterialGroup::Glass, "minecraft:spyglass_stand"));
        assert!(g(MaterialGroup::Leaves, "minecraft:oak_leaves"));
        assert!(g(MaterialGroup::Plants, "minecraft:poppy"));
        assert!(g(MaterialGroup::Plants, "minecraft:oak_sapling"));
        assert!(g(MaterialGroup::Plants, "minecraft:red_tulip"));
        assert!(!g(MaterialGroup::Plants, "minecraft:stone"));
        assert!(g(MaterialGroup::Ores, "minecraft:deepslate_diamond_ore"));
        assert!(g(MaterialGroup::Metals, "minecraft:iron_block"));
        assert!(g(
            MaterialGroup::Metals,
            "minecraft:waxed_oxidized_cut_copper"
        ));
        assert!(g(MaterialGroup::Metals, "minecraft:copper_block"));
        assert!(!g(MaterialGroup::Metals, "minecraft:copper_ore"));
        assert!(!g(MaterialGroup::Leaves, "mymod:oak_leaves"));
    }

    #[test]
    fn ranks_order_block_tag_group() {
        assert!(
            MaterialTarget::Block("a:b".into()).rank() > MaterialTarget::Tag("a:b".into()).rank()
        );
        assert!(
            MaterialTarget::Tag("a:b".into()).rank()
                > MaterialTarget::Group(MaterialGroup::Ores).rank()
        );
    }
}
