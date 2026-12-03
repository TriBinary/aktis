//! How a loaded world looks beyond its blocks (M10): the biome blend radius and what
//! unknown blocks show. Saved in `[world]` (`biome_blend`, `unknown_blocks`); changing them
//! reloads the world on screen without reading chunks again (Apply).

use serde::{Deserialize, Serialize};

/// Default biome blend radius in blocks (the game's default).
pub const DEFAULT_BIOME_BLEND: u8 = 2;

/// What blocks without a blockstate file show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UnknownBlocksChoice {
    /// A magenta-black cube.
    #[default]
    Mark,
    /// Nothing.
    Hide,
}

impl UnknownBlocksChoice {
    /// The mesher's setting.
    pub fn to_mesh(self) -> aktis_render::mesh::UnknownBlocks {
        match self {
            Self::Mark => aktis_render::mesh::UnknownBlocks::Mark,
            Self::Hide => aktis_render::mesh::UnknownBlocks::Hide,
        }
    }
}

/// The look settings a load uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorldLook {
    /// Biome blend radius in blocks, 0–7.
    pub biome_blend: u8,
    /// What unknown blocks show.
    pub unknown_blocks: UnknownBlocksChoice,
}

impl Default for WorldLook {
    fn default() -> Self {
        Self {
            biome_blend: DEFAULT_BIOME_BLEND,
            unknown_blocks: UnknownBlocksChoice::Mark,
        }
    }
}

impl WorldLook {
    /// With the blend radius clamped to 0–7.
    pub fn normalized(self) -> Self {
        Self {
            biome_blend: self
                .biome_blend
                .min(aktis_render::mesh::BiomeTinting::MAX_RADIUS),
            ..self
        }
    }
}
