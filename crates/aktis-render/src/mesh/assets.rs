//! Per-block-state model data for meshing: baked models for every weighted choice, which
//! faces the state hides on its neighbours, and its tint.

use std::collections::HashMap;
use std::sync::Arc;

use aktis_assets::{
    AlphaKind, AssetStack, BakedModel, BakedQuad, BlockStateDef, Direction, ModelBaker,
    ResourceLocation, Selected, TextureArray, WeightedModels, referenced_textures,
};
use aktis_world::{AIR, BlockId, BlockStates};

use aktis_world::{BlockState, Entity};

use super::entity::EntityAssets;
use super::fluid::{Fluid, FluidKind, fluid_of};
use super::tint::tint_color;

/// One weighted list of a block state, with every choice baked.
#[derive(Debug, Clone)]
pub(crate) struct Part {
    models: WeightedModels,
    salt: Option<u64>,
    pub(crate) baked: Vec<Arc<BakedModel>>,
}

impl Part {
    /// The baked model used at `pos`.
    pub(crate) fn pick(&self, pos: [i32; 3]) -> &BakedModel {
        if self.baked.len() == 1 {
            return &self.baked[0];
        }
        let sel = Selected {
            models: &self.models,
            salt: self.salt,
        };
        &self.baked[sel.pick_index(pos)]
    }
}

/// Meshing data for one block state.
#[derive(Debug, Clone, Default)]
pub(crate) struct Entry {
    pub(crate) parts: Vec<Part>,
    /// Faces (indexed by `Direction as usize`) that are full and opaque, hiding the
    /// neighbour's face behind them.
    pub(crate) occludes: [bool; 6],
    /// Faces that are full squares regardless of transparency (for same-block culling, e.g.
    /// glass next to glass).
    pub(crate) full: [bool; 6],
    /// Colour for quads with a tint index.
    pub(crate) tint: [u8; 3],
    /// Water or lava in this state (fluid blocks and waterlogged blocks).
    pub(crate) fluid: Option<Fluid>,
    /// Light level 0–15 from the block state ([`super::light_level`]).
    pub(crate) light: u8,
}

/// Everything the mesher needs from the assets for one block-state table: models per state
/// and the texture array their quads refer to.
#[derive(Debug)]
pub struct MeshAssets {
    pub(crate) entries: Vec<Entry>,
    textures: TextureArray,
    /// Texture layers of water and lava (`FluidKind as usize`).
    fluid_layers: [u16; 2],
    unknown: Vec<String>,
    pub(crate) entities: EntityAssets,
}

impl MeshAssets {
    /// Loads blockstates and models for every state in `states`, then the textures they use.
    ///
    /// Blocks without a blockstate file (unknown or modded) get no geometry and are listed in
    /// [`unknown_blocks`](Self::unknown_blocks). Models that fail to load are logged and
    /// skipped.
    pub fn build(stack: &AssetStack, states: &BlockStates) -> Self {
        Self::build_capped(stack, states, aktis_assets::DEFAULT_MAX_TEXTURE_SIZE)
    }

    /// Like [`Self::build`] with the texture layer size limited to `max_texture_size` (see
    /// [`TextureArray::build_capped`]).
    pub fn build_capped(stack: &AssetStack, states: &BlockStates, max_texture_size: u32) -> Self {
        Self::build_with_entities(stack, states, &[], max_texture_size)
    }

    /// Like [`Self::build_capped`], also loading what `entities` need (painting variants,
    /// item frame and item models, block display states) for [`super::mesh_entities`].
    pub fn build_with_entities(
        stack: &AssetStack,
        states: &BlockStates,
        entities: &[Entity],
        max_texture_size: u32,
    ) -> Self {
        let mut builder = EntryBuilder {
            stack,
            baker: ModelBaker::new(stack),
            defs: HashMap::new(),
            unknown: Vec::new(),
        };
        let mut entries = Vec::with_capacity(states.len());
        for (id, state) in states.iter() {
            if id == AIR {
                // Air never has geometry; don't require a blockstate file for it.
                entries.push(Entry::default());
                continue;
            }
            entries.push(builder.entry(state));
        }
        let entity_assets = EntityAssets::load(&mut builder, entities);
        let unknown = builder.unknown;

        let mut wanted = referenced_textures(
            entries
                .iter()
                .flat_map(|e| e.parts.iter().flat_map(|p| p.baked.iter().map(|m| &**m))),
        );
        wanted.extend(entity_assets.textures());
        for kind in [FluidKind::Water, FluidKind::Lava] {
            if entries
                .iter()
                .any(|e| e.fluid.is_some_and(|f| f.kind == kind))
            {
                wanted.insert(kind.texture());
            }
        }
        let textures = TextureArray::build_capped(stack, wanted, max_texture_size);
        let fluid_layers = [FluidKind::Water, FluidKind::Lava]
            .map(|k| u16::try_from(textures.layer(&k.texture())).unwrap_or(u16::MAX));
        for entry in &mut entries {
            (entry.occludes, entry.full) = face_coverage(&entry.parts, &textures);
        }
        log::info!(
            "mesh assets: {} block states, {} texture layers, {} unknown blocks",
            entries.len(),
            textures.layer_count(),
            unknown.len()
        );
        Self {
            entries,
            textures,
            fluid_layers,
            unknown,
            entities: entity_assets,
        }
    }

    /// The texture array the meshes' `layer` values index.
    pub fn textures(&self) -> &TextureArray {
        &self.textures
    }

    /// Block names that had no blockstate file.
    pub fn unknown_blocks(&self) -> &[String] {
        &self.unknown
    }

    /// Texture layer for a fluid's faces.
    pub(crate) fn fluid_layer(&self, kind: FluidKind) -> u16 {
        self.fluid_layers[kind as usize]
    }

    /// Number of block states (entries).
    pub(crate) fn state_count(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn entry(&self, id: BlockId) -> &Entry {
        &self.entries[usize::from(id)]
    }

    /// Render pass for a quad.
    pub(crate) fn pass(&self, quad: &BakedQuad) -> (u32, AlphaKind) {
        let layer = quad
            .texture
            .as_ref()
            .map_or(aktis_assets::MISSING_LAYER, |t| self.textures.layer(t));
        let alpha = if quad.force_translucent {
            AlphaKind::Translucent
        } else {
            self.textures.alpha(layer)
        };
        (layer, alpha)
    }
}

/// Which faces of a state are full squares (`full`) and also opaque (`occludes`).
/// With weighted choices a face counts only if every choice of some part covers it.
fn face_coverage(parts: &[Part], textures: &TextureArray) -> ([bool; 6], [bool; 6]) {
    let mut occludes = [false; 6];
    let mut full = [false; 6];
    for part in parts {
        let mut part_occ = [true; 6];
        let mut part_full = [true; 6];
        for model in &part.baked {
            let mut m_occ = [false; 6];
            let mut m_full = [false; 6];
            for q in &model.quads {
                let Some(d) = q.cull_face else { continue };
                if !covers_face(q, d) {
                    continue;
                }
                m_full[d as usize] = true;
                let layer = q
                    .texture
                    .as_ref()
                    .map_or(aktis_assets::MISSING_LAYER, |t| textures.layer(t));
                if !q.force_translucent && textures.alpha(layer) == AlphaKind::Opaque {
                    m_occ[d as usize] = true;
                }
            }
            for i in 0..6 {
                part_occ[i] &= m_occ[i];
                part_full[i] &= m_full[i];
            }
        }
        for i in 0..6 {
            occludes[i] |= part_occ[i];
            full[i] |= part_full[i];
        }
    }
    (occludes, full)
}

/// Whether `q` lies on the block boundary in direction `d` and covers the whole 1×1 face.
fn covers_face(q: &BakedQuad, d: Direction) -> bool {
    const EPS: f32 = 1e-4;
    let n = d.normal();
    let plane = if n.max_element() > 0.0 { 1.0 } else { 0.0 };
    let axis = n.abs();
    let on_plane = q
        .positions
        .iter()
        .all(|p| (p.dot(axis) - plane).abs() < EPS);
    if !on_plane {
        return false;
    }
    let (mut lo, mut hi) = (glam::Vec3::splat(f32::MAX), glam::Vec3::splat(f32::MIN));
    for p in q.positions {
        lo = lo.min(p);
        hi = hi.max(p);
    }
    // The two in-plane axes must span 0..1.
    let span_ok = |c: usize| axis[c] > 0.5 || (lo[c] < EPS && hi[c] > 1.0 - EPS);
    span_ok(0) && span_ok(1) && span_ok(2)
}

/// Builds [`Entry`]s for block states, sharing loaded blockstates and baked models (blocks in
/// the grid and block displays).
pub(crate) struct EntryBuilder<'a> {
    pub(crate) stack: &'a AssetStack,
    pub(crate) baker: ModelBaker<'a>,
    defs: HashMap<String, Option<BlockStateDef>>,
    /// Block names without a blockstate file.
    pub(crate) unknown: Vec<String>,
}

impl EntryBuilder<'_> {
    /// The meshing data of `state`; face coverage is filled in once textures are loaded.
    pub(crate) fn entry(&mut self, state: &BlockState) -> Entry {
        let stack = self.stack;
        let unknown = &mut self.unknown;
        let def = self.defs.entry(state.name.clone()).or_insert_with(|| {
            let loaded = ResourceLocation::parse(&state.name)
                .map_err(|e| e.to_string())
                .and_then(|loc| BlockStateDef::load(stack, &loc).map_err(|e| e.to_string()));
            match loaded {
                Ok(d) => Some(d),
                Err(e) => {
                    log::warn!("block {}: {e}; it will be invisible", state.name);
                    unknown.push(state.name.clone());
                    None
                }
            }
        });
        // Saves omit properties in the default state (26.x: a bare block name); fill
        // them in so the blockstate's variants and conditions can match.
        let props = match (def.as_ref(), ResourceLocation::parse(&state.name)) {
            (Some(def), Ok(loc)) => def.fill_defaults(&loc, &state.properties),
            _ => state.properties.clone(),
        };
        let mut entry = Entry {
            tint: tint_color(&state.name, &props),
            light: super::light_level(&state.name, &props),
            fluid: fluid_of(state),
            ..Entry::default()
        };
        if let Some(def) = def {
            let selected = def.select(&props);
            if selected.is_empty() {
                log::warn!("{state}: no blockstate variant matches; it will be invisible");
            }
            for sel in selected {
                let baked: Vec<Arc<BakedModel>> = sel
                    .models
                    .choices()
                    .iter()
                    .filter_map(|r| match self.baker.bake(r) {
                        Ok(m) => Some(m),
                        Err(e) => {
                            log::warn!("{state}: model {}: {e}", r.model);
                            None
                        }
                    })
                    .collect();
                // A failed choice would shift pick indices; drop the part instead.
                if baked.len() == sel.models.choices().len() {
                    entry.parts.push(Part {
                        models: sel.models.clone(),
                        salt: sel.salt,
                        baked,
                    });
                }
            }
        }
        entry
    }
}
