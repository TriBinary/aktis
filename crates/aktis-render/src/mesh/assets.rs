//! Per-block-state model data for meshing: baked models for every weighted choice, which
//! faces the state hides on its neighbours, and its tint.

use std::collections::HashMap;
use std::sync::Arc;

use aktis_assets::{
    AlphaKind, AssetStack, BakedModel, BakedQuad, BlockStateDef, Direction, ModelBaker,
    ResourceLocation, Selected, Skins, TextureArray, WeightedModels, referenced_textures,
};
use aktis_world::{AIR, BlockGrid, BlockId, BlockStates};

use aktis_world::{BlockState, Entity};

use super::biome::BiomeTinting;
use super::block_entity::{BlockEntityAssets, PreparedBlockEntities};
use super::entity::EntityAssets;
use super::fluid::{Fluid, FluidKind, fluid_of};
use super::tint::{TintKind, tint_kind};

/// One weighted list of a block state, with every choice baked.
#[derive(Debug, Clone)]
pub(crate) struct Part {
    /// The weighted choices; `None` for Aktis's own single models (the unknown-block cube).
    models: Option<WeightedModels>,
    salt: Option<u64>,
    pub(crate) baked: Vec<Arc<BakedModel>>,
}

impl Part {
    /// The baked model used at `pos`.
    pub(crate) fn pick(&self, pos: [i32; 3]) -> &BakedModel {
        let Some(models) = self.models.as_ref().filter(|_| self.baked.len() > 1) else {
            return &self.baked[0];
        };
        let sel = Selected {
            models,
            salt: self.salt,
        };
        &self.baked[sel.pick_index(pos)]
    }
}

/// How blocks without a blockstate file are drawn (M10 task 5).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum UnknownBlocks {
    /// A full opaque cube with the missing-texture checker (magenta and black).
    #[default]
    Mark,
    /// Nothing; they hide nothing either.
    Hide,
}

/// A full cube whose faces use the missing texture (no texture resolves), with cullfaces.
fn unknown_cube() -> BakedModel {
    use aktis_assets::{Element, Face, ResolvedModel};
    let faces = Direction::ALL
        .iter()
        .map(|&d| {
            let face = Face {
                uv: None,
                texture: "#missing".into(),
                cull_face: Some(d),
                rotation: 0,
                tint_index: None,
            };
            (d, face)
        })
        .collect();
    let model = ResolvedModel {
        textures: Default::default(),
        elements: vec![Element {
            from: glam::Vec3::ZERO,
            to: glam::Vec3::splat(16.0),
            rotation: None,
            shade: Some(None),
            light_emission: 0,
            faces,
        }],
        ambient_occlusion: true,
        display: Default::default(),
        generated: false,
    };
    aktis_assets::bake("aktis:unknown", &model, 0, 0, false)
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
    /// Colour for quads with a tint index, in plains (block displays use it).
    pub(crate) tint: [u8; 3],
    /// Where the tint comes from in other biomes.
    pub(crate) tint_kind: TintKind,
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
    /// Texture layers of water and lava (`FluidKind as usize`): still, flowing (`u16::MAX` =
    /// missing).
    fluid_layers: [[u16; 2]; 2],
    unknown: Vec<String>,
    /// Block states without a blockstate file (drawn or hidden by [`UnknownBlocks`]).
    unknown_ids: Vec<BlockId>,
    unknown_mode: UnknownBlocks,
    pub(crate) entities: EntityAssets,
    /// Sign text and banner pictures of the grid's block entities (M16).
    pub(crate) block_entities: BlockEntityAssets,
    /// Biome colours and blend (M10); `None`: plains colours everywhere.
    pub(crate) biomes: Option<BiomeTinting>,
    /// Cells seen from outside the grid (M22 task 3); `None`: every face drawn. Behind a
    /// lock so a live reload can swap it in shared assets ([`Self::replace_cave_mask`]).
    pub(crate) cave_mask: std::sync::RwLock<Option<std::sync::Arc<super::caves::CaveMask>>>,
}

impl MeshAssets {
    /// Loads blockstates and models for every state in `states`, then the textures they use.
    ///
    /// Blocks without a blockstate file (unknown or modded) are listed in
    /// [`unknown_blocks`](Self::unknown_blocks) and drawn as a magenta-black cube (see
    /// [`Self::set_unknown_blocks`]). Models that fail to load are logged and skipped.
    pub fn build(stack: &AssetStack, states: &BlockStates) -> Self {
        Self::build_capped(stack, states, aktis_assets::DEFAULT_MAX_TEXTURE_SIZE)
    }

    /// Like [`Self::build`] with the texture layer size limited to `max_texture_size` (see
    /// [`TextureArray::build_capped`]).
    pub fn build_capped(stack: &AssetStack, states: &BlockStates, max_texture_size: u32) -> Self {
        Self::build_with_entities(stack, states, &[], max_texture_size)
    }

    /// Like [`Self::build_capped`], also loading what `entities` need (painting variants,
    /// item frame and item models, block display states; since M17 mob, armor stand and
    /// player textures, armour and held items) for [`super::mesh_entities`]. Players show
    /// default skins.
    pub fn build_with_entities(
        stack: &AssetStack,
        states: &BlockStates,
        entities: &[Entity],
        max_texture_size: u32,
    ) -> Self {
        Self::build_inner(stack, states, entities, None, &[], max_texture_size, None)
    }

    /// Like [`Self::build_with_entities`] for `grid`'s block states, also drawing the sign
    /// text, composing the banners and loading the head textures of its block entities (M16)
    /// for [`super::mesh_block_entities`]. Player heads and players take their skin from
    /// `skins` when it has one, else a default skin. These pictures are packed into the texture array, which
    /// then has layers of at least the pictures' size (within the cap; ADR 0034).
    pub fn build_for_grid(
        stack: &AssetStack,
        grid: &BlockGrid,
        entities: &[Entity],
        skins: &Skins,
        max_texture_size: u32,
    ) -> Self {
        Self::build_with_prop_items(stack, grid, entities, skins, &[], max_texture_size)
    }

    /// Like [`Self::build_for_grid`], also loading `prop_items` (item ids props hold or wear
    /// on the head, M20 task 6) in the hand and head display contexts, so props can draw them.
    pub fn build_with_prop_items(
        stack: &AssetStack,
        grid: &BlockGrid,
        entities: &[Entity],
        skins: &Skins,
        prop_items: &[String],
        max_texture_size: u32,
    ) -> Self {
        Self::build_inner(
            stack,
            grid.states(),
            entities,
            Some((grid, skins)),
            prop_items,
            max_texture_size,
            None,
        )
    }

    /// Like [`Self::build_with_prop_items`], growing `base` (the texture array of assets
    /// already on the GPU) instead of building a new one when it can
    /// ([`TextureArray::extended`]): a moved selection then keeps the engines' geometry,
    /// with only the grown array to upload (M22 task 2). Check with
    /// [`TextureArray::keeps_layers`].
    pub fn build_over(
        base: &TextureArray,
        stack: &AssetStack,
        grid: &BlockGrid,
        entities: &[Entity],
        skins: &Skins,
        prop_items: &[String],
        max_texture_size: u32,
    ) -> Self {
        Self::build_inner(
            stack,
            grid.states(),
            entities,
            Some((grid, skins)),
            prop_items,
            max_texture_size,
            Some(base),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build_inner(
        stack: &AssetStack,
        states: &BlockStates,
        entities: &[Entity],
        grid: Option<(&BlockGrid, &Skins)>,
        prop_items: &[String],
        max_texture_size: u32,
        base: Option<&TextureArray>,
    ) -> Self {
        let mut builder = EntryBuilder {
            stack,
            baker: ModelBaker::new(stack),
            defs: HashMap::new(),
            unknown: Vec::new(),
        };
        let mut entries = Vec::with_capacity(states.len());
        let mut unknown_ids = Vec::new();
        for (id, state) in states.iter() {
            if id == AIR {
                // Air never has geometry; don't require a blockstate file for it.
                entries.push(Entry::default());
                continue;
            }
            let before = builder.unknown.len();
            entries.push(builder.entry(state));
            if builder.unknown.len() > before || builder.is_unknown(&state.name) {
                unknown_ids.push(id);
            }
        }
        let no_skins = Skins::new();
        let skins = grid.map_or(&no_skins, |(_, s)| s);
        let mut entity_assets = EntityAssets::load(&mut builder, entities, skins, prop_items);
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
                wanted.insert(kind.flow_texture());
            }
        }
        let mut prepared = grid
            .map(|(g, skins)| PreparedBlockEntities::prepare(stack, g, skins))
            .unwrap_or_default();
        // Block entity pictures first, then the entities' (maps, text displays).
        let mut images = std::mem::take(&mut prepared.images);
        let split = images.len();
        images.append(&mut entity_assets.images);
        let grown = base.and_then(|b| b.extended(stack, wanted.clone(), &images, max_texture_size));
        let (textures, packed) = grown.unwrap_or_else(|| {
            TextureArray::build_with_images(stack, wanted, &images, max_texture_size)
        });
        let block_entities = prepared.finish(&packed[..split]);
        entity_assets.finish(&packed[split..]);
        let layer = |loc: &ResourceLocation| {
            let l = textures.layer(loc);
            if l == aktis_assets::MISSING_LAYER {
                u16::MAX
            } else {
                u16::try_from(l).unwrap_or(u16::MAX)
            }
        };
        let fluid_layers = [FluidKind::Water, FluidKind::Lava].map(|k| {
            // A missing still texture keeps the missing layer, as before M13.
            let still = u16::try_from(textures.layer(&k.texture())).unwrap_or(u16::MAX);
            [still, layer(&k.flow_texture())]
        });
        for entry in &mut entries {
            (entry.occludes, entry.full) = face_coverage(&entry.parts, &textures);
        }
        log::info!(
            "mesh assets: {} block states, {} texture layers, {} unknown blocks",
            entries.len(),
            textures.layer_count(),
            unknown.len()
        );
        let mut assets = Self {
            entries,
            textures,
            fluid_layers,
            unknown,
            unknown_ids,
            unknown_mode: UnknownBlocks::Hide,
            entities: entity_assets,
            block_entities,
            biomes: None,
            cave_mask: std::sync::RwLock::new(None),
        };
        assets.set_unknown_blocks(UnknownBlocks::default());
        assets
    }

    /// Draws block states without a blockstate file as a magenta-black cube
    /// ([`UnknownBlocks::Mark`], the default after building) or leaves them out.
    pub fn set_unknown_blocks(&mut self, mode: UnknownBlocks) {
        self.unknown_mode = mode;
        let cube = (mode == UnknownBlocks::Mark).then(|| Arc::new(unknown_cube()));
        for &id in &self.unknown_ids {
            let entry = &mut self.entries[usize::from(id)];
            entry.parts = cube
                .iter()
                .map(|c| Part {
                    models: None,
                    salt: None,
                    baked: vec![c.clone()],
                })
                .collect();
            (entry.occludes, entry.full) = face_coverage(&entry.parts, &self.textures);
        }
    }

    /// How unknown blocks are drawn.
    pub fn unknown_mode(&self) -> UnknownBlocks {
        self.unknown_mode
    }

    /// Number of block states in the grid without a blockstate file.
    pub fn unknown_state_count(&self) -> usize {
        self.unknown_ids.len()
    }

    /// Sets the biome colours meshing uses (M10); `None` (the default) tints with plains
    /// colours. The biome ids are the grid's ([`aktis_world::BlockGrid::biome_map`]).
    pub fn set_biomes(&mut self, biomes: Option<BiomeTinting>) {
        self.biomes = biomes;
    }

    /// The biome colours set with [`Self::set_biomes`].
    pub fn biomes(&self) -> Option<&BiomeTinting> {
        self.biomes.as_ref()
    }

    /// Hides unseen cave faces (M22 task 3): with a mask built for the grid being meshed
    /// ([`super::CaveMask::build`], after [`Self::set_unknown_blocks`]), the mesher skips
    /// blocks and faces it marks unseen. `None` (the default) draws everything.
    pub fn set_cave_mask(&mut self, mask: Option<std::sync::Arc<super::CaveMask>>) {
        self.replace_cave_mask(mask);
    }

    /// [`Self::set_cave_mask`] on shared assets (a live reload's new mask, M22 task 5).
    pub fn replace_cave_mask(&self, mask: Option<std::sync::Arc<super::CaveMask>>) {
        *self.cave_mask.write().unwrap_or_else(|e| e.into_inner()) = mask;
    }

    /// The mask set with [`Self::set_cave_mask`].
    pub fn cave_mask(&self) -> Option<std::sync::Arc<super::CaveMask>> {
        self.cave_mask
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The texture array the meshes' `layer` values index.
    pub fn textures(&self) -> &TextureArray {
        &self.textures
    }

    /// Block names that had no blockstate file.
    pub fn unknown_blocks(&self) -> &[String] {
        &self.unknown
    }

    /// Texture layers for a fluid's faces: still, flowing (`u16::MAX` when the pack has no
    /// flowing texture).
    pub(crate) fn fluid_layers(&self, kind: FluidKind) -> [u16; 2] {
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
    /// Whether `name` was found to have no blockstate file.
    fn is_unknown(&self, name: &str) -> bool {
        matches!(self.defs.get(name), Some(None))
    }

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
                    log::warn!("block {}: {e}; it is unknown", state.name);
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
        let kind = tint_kind(&state.name, &props);
        let mut entry = Entry {
            tint: kind.plains(),
            tint_kind: kind,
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
                        models: Some(sel.models.clone()),
                        salt: sel.salt,
                        baked,
                    });
                }
            }
        }
        // Chests, shulker boxes, bells, books, conduits and flames: Aktis's own model for
        // the state (M16 tasks 5–7).
        if let Some(model) = super::special::special_model(&state.name, &props) {
            entry.parts.push(Part {
                models: None,
                salt: None,
                baked: vec![Arc::new(model)],
            });
        }
        entry
    }
}
