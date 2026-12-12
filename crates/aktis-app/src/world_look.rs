//! How a loaded world looks beyond its blocks (M10): the biome blend radius, what unknown
//! blocks show, which save entities are drawn (M17) and whether unseen cave faces are
//! hidden (M22 task 3). Saved in `[world]` (`biome_blend`, `unknown_blocks`, `mobs`,
//! `armor_stands`, `players`, `hide_caves`); changing them reloads the world on screen
//! without reading chunks again (Apply).

use aktis_world::{Entity, EntityKind};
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
    /// Draw the save's mobs (M17).
    pub mobs: bool,
    /// Draw the save's armor stands (M17).
    pub armor_stands: bool,
    /// Draw the save's players (M17); off by default.
    pub players: bool,
    /// Hide faces only sealed caves see (M22 task 3, `aktis_render::mesh::CaveMask`); on
    /// by default.
    pub hide_caves: bool,
}

impl Default for WorldLook {
    fn default() -> Self {
        Self {
            biome_blend: DEFAULT_BIOME_BLEND,
            unknown_blocks: UnknownBlocksChoice::Mark,
            mobs: true,
            armor_stands: true,
            players: false,
            hide_caves: true,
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

    /// Whether save entity `e` is drawn; paintings, frames and displays always are.
    pub fn shows(&self, e: &Entity) -> bool {
        match e.kind {
            EntityKind::Mob(_) => self.mobs,
            EntityKind::ArmorStand(_) => self.armor_stands,
            EntityKind::Player(_) => self.players,
            _ => true,
        }
    }

    /// The entities of `all` that are drawn.
    pub fn shown(&self, all: &[Entity]) -> Vec<Entity> {
        all.iter().filter(|e| self.shows(e)).cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use aktis_world::{Mob, MobKind, PlayerData};

    use super::*;

    fn entity(kind: EntityKind) -> Entity {
        Entity {
            id: String::new(),
            pos: glam::DVec3::ZERO,
            rotation: [0.0; 2],
            kind,
        }
    }

    #[test]
    fn switches_pick_the_shown_entities() {
        let mob = entity(EntityKind::Mob(Mob {
            kind: MobKind::Cow,
            baby: false,
            variant: None,
            color: 0,
            sheared: false,
            head: glam::Vec3::ZERO,
        }));
        let player = entity(EntityKind::Player(PlayerData {
            id: None,
            ..Default::default()
        }));
        let all = [mob, player];
        let look = WorldLook::default();
        assert_eq!(look.shown(&all).len(), 1, "players are off by default");
        let look = WorldLook {
            mobs: false,
            players: true,
            ..look
        };
        let shown = look.shown(&all);
        assert!(matches!(
            shown[..],
            [Entity {
                kind: EntityKind::Player(_),
                ..
            }]
        ));
    }
}
