//! Props (M17 task 4): the scene's placed players and armor stands, meshed apart from the
//! world into one small mesh per prop, so engines can redraw them in milliseconds whenever a
//! prop moves (ADR 0037). They are drawn by the same code as the save's players and armor
//! stands (`living.rs`), with textures the meshing assets always load.

use aktis_scene::{Prop, PropKind, PropPose, SkinModel};
use aktis_world::{ArmorStand, Entity, EntityKind, PlayerData, Pose};
use glam::{IVec3, Vec3};

use super::entity::Sink;
use super::{MeshAssets, WorldMesh};

/// The props of a scene as meshes, one per drawn prop, relative to `origin`.
#[derive(Debug, Clone, Default)]
pub struct PropMeshes {
    /// The world mesh's origin.
    pub origin: IVec3,
    /// One mesh per prop (in scene order; props past [`aktis_scene::prop::MAX_PROPS`] are
    /// left out).
    pub props: Vec<WorldMesh>,
}

impl PropMeshes {
    /// Whether no prop has quads.
    pub fn is_empty(&self) -> bool {
        self.props.iter().all(|m| m.sections.is_empty())
    }

    /// Every prop's quads in one mesh.
    pub fn merged(&self) -> WorldMesh {
        let mut out = WorldMesh {
            origin: self.origin,
            sections: Vec::new(),
            stats: Default::default(),
        };
        for m in &self.props {
            for s in &m.sections {
                match out.sections.iter_mut().find(|o| o.key == s.key) {
                    Some(o) => {
                        o.opaque.append(s.opaque.clone());
                        o.cutout.append(s.cutout.clone());
                        o.translucent.append(s.translucent.clone());
                    }
                    None => out.sections.push(s.clone()),
                }
            }
            out.stats.quads += m.stats.quads;
        }
        out.sections.sort_by_key(|s| (s.key.y, s.key.z, s.key.x));
        out.stats.sections = out.sections.len();
        out
    }
}

fn pose(p: PropPose) -> Pose {
    Pose {
        head: p.head,
        body: p.body,
        left_arm: p.left_arm,
        right_arm: p.right_arm,
        left_leg: p.left_leg,
        right_leg: p.right_leg,
    }
}

/// A prop as the entity the mesher draws (id `minecraft:player` or `minecraft:armor_stand`,
/// M19 task 5). A player's skin file is looked up in the meshing
/// assets' skins under the prop's `skin` path (see `aktis_assets::Skins::insert_prop_skin`).
pub fn prop_entity(p: &Prop) -> Entity {
    let kind = match p.kind {
        PropKind::Player => EntityKind::Player(PlayerData {
            id: None,
            equipment: Default::default(),
            pose: pose(p.pose()),
            skin: (!p.skin.is_empty()).then(|| p.skin.clone()),
            slim: Some(p.model == SkinModel::Slim),
        }),
        PropKind::ArmorStand => EntityKind::ArmorStand(ArmorStand {
            pose: pose(p.pose()),
            small: p.small,
            show_arms: p.arms,
            base_plate: p.base_plate,
            invisible: false,
            marker: false,
            equipment: Default::default(),
        }),
    };
    let id = match p.kind {
        PropKind::Player => "minecraft:player",
        PropKind::ArmorStand => "minecraft:armor_stand",
    };
    Entity {
        id: id.into(),
        pos: p.position.as_dvec3(),
        rotation: [p.yaw, 0.0],
        kind,
    }
}

/// Meshes `props` (the first [`aktis_scene::prop::MAX_PROPS`]) with `assets`, relative to
/// `origin` (the world mesh's).
pub fn mesh_props(props: &[Prop], assets: &MeshAssets, origin: IVec3) -> PropMeshes {
    let meshes = props
        .iter()
        .take(aktis_scene::prop::MAX_PROPS)
        .filter(|p| p.position.is_finite() && p.yaw.is_finite())
        .map(|p| {
            let e = prop_entity(p);
            let mut mesh = WorldMesh {
                origin,
                sections: Vec::new(),
                stats: Default::default(),
            };
            let mut sink = Sink::new(assets, origin);
            sink.entity_type = super::EntityType::new(&e.id);
            let base: Vec3 = (e.pos - origin.as_dvec3()).as_vec3();
            super::living::draw(&mut sink, &assets.entities, &e, base);
            sink.merge_into(&mut mesh);
            mesh
        })
        .collect();
    PropMeshes {
        origin,
        props: meshes,
    }
}

/// What an engine needs to mesh the scene's props itself: the world's meshing assets and
/// mesh origin. Engines call [`PropSource::update`] with each frame's props and redraw
/// their prop layer when it returns new meshes.
#[derive(Debug, Clone)]
pub struct PropSource {
    assets: std::sync::Arc<MeshAssets>,
    origin: IVec3,
    shown: Option<Vec<Prop>>,
}

impl PropSource {
    /// A source for the world meshed with `assets` at `origin` ([`WorldMesh::origin`]).
    pub fn new(assets: std::sync::Arc<MeshAssets>, origin: IVec3) -> Self {
        Self {
            assets,
            origin,
            shown: None,
        }
    }

    /// The world mesh origin.
    pub fn origin(&self) -> IVec3 {
        self.origin
    }

    /// New meshes when `props` differ from the last call's (always on the first call).
    pub fn update(&mut self, props: &[Prop]) -> Option<PropMeshes> {
        if self.shown.as_deref() == Some(props) {
            return None;
        }
        self.shown = Some(props.to_vec());
        Some(mesh_props(props, &self.assets, self.origin))
    }

    /// Makes the next [`Self::update`] mesh again (after the engine dropped its layer).
    pub fn invalidate(&mut self) {
        self.shown = None;
    }
}
