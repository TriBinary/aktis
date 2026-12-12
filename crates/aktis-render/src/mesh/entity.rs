//! Meshing the data-driven entities (M4 task 12): paintings, item frames with their item,
//! block displays and item displays; since M16 task 8 also maps in frames (their picture),
//! text displays and the item components that pick an item's models and tints; since M17
//! mobs, armor stands and players (`living.rs`). Their quads
//! go into the section meshes like block quads, at arbitrary positions and orientations.
//!
//! Conventions and the transforms used are listed in `docs/subsystems/render-core.md` →
//! "Entities". Placement details that weren't checked against the game are marked there.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use aktis_assets::{
    AlphaKind, BakedItemModel, BakedModel, Direction, DisplayContext, Font, ItemComponents,
    ItemDefinition, ItemTint, PackedImage, PaintingVariant, ResourceLocation, RgbaImage, Skins,
    referenced_textures,
};
use aktis_world::{
    Billboard, BlockState, Display, Entity, EntityKind, ItemBlockData, ItemStack, PaintingRef,
    TextDisplay,
};
use glam::{IVec3, Mat3, Mat4, Vec2, Vec3};

use super::assets::{Entry, EntryBuilder};
use super::living::LivingAssets;
use super::map::map_image;
use super::special_item::{self, PictureKey};
use super::text::{draw_text_display, supersampling_of};
use super::tint::GRASS;
use super::{MeshAssets, MeshData, SectionMesh, Vertex, WorldMesh};

/// Where the framed item's centre sits, from the frame block's centre towards the wall
/// (blocks): 1/16 in front of the wall.
const FRAME_ITEM_DEPTH: f32 = 7.0 / 16.0;
/// Scale of the framed item on top of its `fixed` display transform.
const FRAME_ITEM_SCALE: f32 = 0.5;
/// Painting thickness (blocks).
const PAINTING_DEPTH: f32 = 1.0 / 16.0;
/// How far a framed map's picture sits in front of the framed item's plane (blocks).
const FRAME_MAP_LIFT: f32 = 1.0 / 128.0;
/// Blocks per font px of a text display.
const TEXT_SCALE: f32 = 0.025;
/// Largest text display tile (texels): one 128 px layer less the packing gutters.
const TEXT_TILE: u32 = 124;

/// The models of one item in one display context.
#[derive(Debug, Clone, Default)]
pub(crate) struct ItemGeometry {
    parts: Vec<ItemPart>,
}

/// One model of an item: its quads and display transforms, its layers' tints, the
/// transform of its definition's nodes, and the picture its untextured quads show
/// (special renderers' banners, shields and heads).
#[derive(Debug, Clone)]
struct ItemPart {
    model: Arc<BakedItemModel>,
    tints: Vec<[u8; 3]>,
    local: Mat4,
    picture: Option<Picture>,
}

/// A part's picture: an index into the entity images, then where it landed.
#[derive(Debug, Clone, Copy)]
enum Picture {
    Pending(usize),
    Packed(PackedImage),
}

/// Which item models to draw: the effective item id (`item_model` or the item's own),
/// its components, what its special renderer reads, and the display context.
type ItemKey = (String, ItemComponents, ItemBlockData, DisplayContext);

/// A text display's picture: tiles as `T` (an image index before packing, then where it
/// landed in the texture array).
#[derive(Debug, Clone)]
struct TextPicture<T = PackedImage> {
    /// The text block's size (font px).
    width: f32,
    height: f32,
    /// Each tile and the font-px rectangle it covers (`x0, y0, x1, y1`).
    tiles: Vec<(T, [f32; 4])>,
}

/// Everything entities need from the assets, loaded with [`MeshAssets`].
#[derive(Debug, Default)]
pub(crate) struct EntityAssets {
    /// By variant id; `None` = couldn't be loaded (logged once).
    paintings: HashMap<String, Option<PaintingVariant>>,
    /// Textures of inline (and datapack) painting variants (M17).
    inline_paintings: BTreeSet<ResourceLocation>,
    painting_back: Option<ResourceLocation>,
    /// Item frame states (`item_frame[map=…]`) and block display states.
    blocks: HashMap<BlockState, Entry>,
    /// By [`ItemKey`]; `None` = no definition (logged once).
    items: HashMap<ItemKey, Option<ItemGeometry>>,
    /// Special items' pictures and their image index (`None`: couldn't be drawn).
    pictures: HashMap<PictureKey, Option<usize>>,
    /// Generated pictures to pack into the texture array (maps, text tiles), taken by
    /// [`MeshAssets`] before [`Self::finish`].
    pub(crate) images: Vec<RgbaImage>,
    /// Map id and its image index, until [`Self::finish`].
    pending_maps: Vec<(i32, usize)>,
    /// Text pictures by entity index, with image indices for tiles, until [`Self::finish`].
    pending_texts: Vec<(usize, TextPicture<usize>)>,
    /// Framed maps' pictures by map id.
    maps: HashMap<i32, PackedImage>,
    /// Text display pictures by index in the entity list.
    texts: HashMap<usize, TextPicture>,
    /// Mobs, armor stands and players (M17).
    pub(crate) living: LivingAssets,
}

impl EntityAssets {
    /// Loads what `entities` refer to; players take their skins from `skins`. Also what
    /// props may need: their textures, and `prop_items` (M20 task 6).
    pub(crate) fn load(
        builder: &mut EntryBuilder<'_>,
        entities: &[Entity],
        skins: &Skins,
        prop_items: &[String],
    ) -> Self {
        let mut a = Self::default();
        a.prepare_texts(builder, entities);
        LivingAssets::load_prop_textures(&mut a, builder, skins);
        LivingAssets::load_prop_items(&mut a, builder, skins, prop_items);
        for e in entities {
            match &e.kind {
                EntityKind::Painting(p) => {
                    match &p.variant {
                        None => continue,
                        Some(PaintingRef::Id(id)) => {
                            if !a.paintings.contains_key(id) {
                                let v = load_painting(builder, id);
                                a.paintings.insert(id.clone(), v);
                            }
                        }
                        Some(PaintingRef::Inline(v)) => {
                            a.inline_paintings.insert(v.texture.clone());
                        }
                    }
                    a.painting_back = Some(PaintingVariant::back_texture());
                }
                EntityKind::ItemFrame(f) => {
                    let map = f.item.as_ref().is_some_and(|i| is_map(&i.id));
                    if !f.invisible {
                        let state = frame_state(f.glow, map);
                        a.blocks
                            .entry(state)
                            .or_insert_with_key(|s| builder.entry(s));
                    }
                    if let Some(item) = &f.item {
                        match &item.map {
                            Some(map) => {
                                if !a.pending_maps.iter().any(|(id, _)| *id == map.id) {
                                    a.images.push(map_image(map));
                                    a.pending_maps.push((map.id, a.images.len() - 1));
                                }
                            }
                            None => a.load_item(builder, skins, item, DisplayContext::Fixed),
                        }
                    }
                }
                EntityKind::BlockDisplay(b) => {
                    a.blocks
                        .entry(b.state.clone())
                        .or_insert_with_key(|s| builder.entry(s));
                }
                EntityKind::ItemDisplay(d) => {
                    if let Some(item) = &d.item {
                        a.load_item(builder, skins, item, display_context(&d.mode));
                    }
                }
                EntityKind::TextDisplay(_) => {}
                EntityKind::Mob(_) | EntityKind::ArmorStand(_) | EntityKind::Player(_) => {
                    LivingAssets::load(&mut a, builder, skins, e);
                }
            }
        }
        a
    }

    /// Loads block state `state`'s models (for entities drawing blocks).
    pub(crate) fn load_block(&mut self, builder: &mut EntryBuilder<'_>, state: &BlockState) {
        self.blocks
            .entry(state.clone())
            .or_insert_with_key(|s| builder.entry(s));
    }

    /// The loaded models of block state `state`.
    pub(crate) fn block_entry(&self, state: &BlockState) -> Option<&Entry> {
        self.blocks.get(state)
    }

    /// The loaded models of `it` in `ctx`.
    pub(crate) fn item_geometry(
        &self,
        it: &ItemStack,
        ctx: DisplayContext,
    ) -> Option<&ItemGeometry> {
        item(self, it, ctx)
    }

    /// Draws every text display's picture into [`Self::images`], cut into tiles.
    fn prepare_texts(&mut self, builder: &EntryBuilder<'_>, entities: &[Entity]) {
        let texts: Vec<(usize, &TextDisplay)> = entities
            .iter()
            .enumerate()
            .filter_map(|(i, e)| match &e.kind {
                EntityKind::TextDisplay(t) => Some((i, t)),
                _ => None,
            })
            .collect();
        if texts.is_empty() {
            return;
        }
        // Only the characters used are read from the Unicode fallback (`unihex`).
        let chars = texts
            .iter()
            .flat_map(|(_, t)| t.text.iter())
            .flat_map(|span| span.text.chars());
        let font = match Font::load_for(builder.stack, &Font::default_id(), chars) {
            Ok(f) => f,
            Err(e) => {
                log::warn!("font minecraft:default: {e}; text displays are not drawn");
                return;
            }
        };
        let k = supersampling_of(&font, texts.iter().flat_map(|(_, t)| t.text.iter()));
        for (i, t) in texts {
            let Some(pic) = draw_text_display(&font, t, k) else {
                continue;
            };
            let mut tiles = Vec::new();
            for ty in (0..pic.img.height).step_by(TEXT_TILE as usize) {
                for tx in (0..pic.img.width).step_by(TEXT_TILE as usize) {
                    let tw = TEXT_TILE.min(pic.img.width - tx);
                    let th = TEXT_TILE.min(pic.img.height - ty);
                    let mut tile = RgbaImage::new(tw, th);
                    for y in 0..th {
                        for x in 0..tw {
                            let p = pic.img.pixel(i64::from(tx + x), i64::from(ty + y));
                            tile.set(i64::from(x), i64::from(y), p);
                        }
                    }
                    let font_px = |t: u32| t as f32 / k as f32 - 1.0;
                    let rect = [font_px(tx), font_px(ty), font_px(tx + tw), font_px(ty + th)];
                    self.images.push(tile);
                    tiles.push((self.images.len() - 1, rect));
                }
            }
            self.pending_texts.push((
                i,
                TextPicture {
                    width: pic.width,
                    height: pic.height,
                    tiles,
                },
            ));
        }
    }

    /// Where the generated pictures landed (`rects[i]` for `images[i]`).
    pub(crate) fn finish(&mut self, rects: &[PackedImage]) {
        let rect = |i: usize| rects.get(i).copied();
        self.maps = self
            .pending_maps
            .drain(..)
            .filter_map(|(id, i)| Some((id, rect(i)?)))
            .collect();
        self.texts = self
            .pending_texts
            .drain(..)
            .filter_map(|(e, pic)| {
                let tiles = pic
                    .tiles
                    .into_iter()
                    .map(|(i, r)| Some((rect(i)?, r)))
                    .collect::<Option<Vec<_>>>()?;
                Some((
                    e,
                    TextPicture {
                        width: pic.width,
                        height: pic.height,
                        tiles,
                    },
                ))
            })
            .collect();
        for part in self.items.values_mut().flatten().flat_map(|g| &mut g.parts) {
            if let Some(Picture::Pending(i)) = part.picture {
                part.picture = rect(i).map(Picture::Packed);
            }
        }
        self.living.finish(rects);
        self.images.clear();
    }

    pub(crate) fn load_item(
        &mut self,
        builder: &mut EntryBuilder<'_>,
        skins: &Skins,
        item: &ItemStack,
        ctx: DisplayContext,
    ) {
        let key = item_key(item, ctx);
        if self.items.contains_key(&key) {
            return;
        }
        let id = key.0.as_str();
        let (components, data) = (&key.1, &key.2);
        let def = ResourceLocation::parse(id)
            .map_err(|e| e.to_string())
            .and_then(|loc| ItemDefinition::load(builder.stack, &loc).map_err(|e| e.to_string()))
            .map_err(|e| log::warn!("item {id}: {e}; it will be invisible"))
            .ok();
        let Some(def) = def else {
            self.items.insert(key, None);
            return;
        };
        let sel = def.select_with(ctx, components);
        if !sel.unsupported.is_empty() {
            log::info!(
                "item {id}: unknown model types not drawn: {:?}",
                sel.unsupported
            );
        }
        let mut parts: Vec<ItemPart> = sel
            .models
            .iter()
            .filter_map(|m| match builder.baker.bake_item(&m.model) {
                Ok(baked) => Some(ItemPart {
                    model: baked,
                    tints: m.tints.iter().map(tint_rgb).collect(),
                    local: m.transform,
                    picture: None,
                }),
                Err(e) => {
                    log::warn!("item {id}: model {}: {e}", m.model);
                    None
                }
            })
            .collect();
        for s in &sel.specials {
            let display = match &s.special.base {
                Some(base) => match builder.baker.bake_item(base) {
                    Ok(b) => b.display.clone(),
                    Err(e) => {
                        log::warn!("item {id}: base model {base}: {e}");
                        Default::default()
                    }
                },
                None => Default::default(),
            };
            let (stack, images, pictures) = (builder.stack, &mut self.images, &mut self.pictures);
            let mut picture = |k: &PictureKey| {
                let index = *pictures.entry(k.clone()).or_insert_with(|| {
                    let img = special_item::draw_picture(stack, skins, k)?;
                    images.push(img);
                    Some(images.len() - 1)
                });
                index.map(|i| (i, images[i].width, images[i].height))
            };
            match special_item::build(stack, &s.special, data, skins, &mut picture) {
                Ok(g) => parts.push(ItemPart {
                    model: Arc::new(BakedItemModel {
                        model: g.model,
                        display,
                    }),
                    tints: Vec::new(),
                    local: s.transform * g.vanilla.inverse(),
                    picture: g.picture.map(Picture::Pending),
                }),
                Err(e) => log::info!("item {id}: {e}"),
            }
        }
        self.items.insert(key, Some(ItemGeometry { parts }));
    }

    /// Every texture the loaded entity geometry uses.
    pub(crate) fn textures(&self) -> BTreeSet<ResourceLocation> {
        let mut set = referenced_textures(
            self.blocks
                .values()
                .flat_map(|e| e.parts.iter().flat_map(|p| p.baked.iter().map(|m| &**m)))
                .chain(
                    self.items
                        .values()
                        .flatten()
                        .flat_map(|g| g.parts.iter().map(|p| &p.model.model)),
                ),
        );
        set.extend(self.paintings.values().flatten().map(|v| v.texture.clone()));
        set.extend(self.inline_paintings.iter().cloned());
        set.extend(self.painting_back.clone());
        set
    }
}

fn load_painting(builder: &EntryBuilder<'_>, id: &str) -> Option<PaintingVariant> {
    ResourceLocation::parse(id)
        .map_err(|e| e.to_string())
        .and_then(|loc| PaintingVariant::load(builder.stack, &loc).map_err(|e| e.to_string()))
        .map_err(|e| log::warn!("painting variant {id}: {e}; such paintings will be invisible"))
        .ok()
}

/// The cache key of `item` in `ctx`: `item_model` replaces the item's own definition.
fn item_key(item: &ItemStack, ctx: DisplayContext) -> ItemKey {
    let id = item
        .components
        .item_model
        .clone()
        .unwrap_or_else(|| item.id.clone());
    (id, item.components.clone(), item.block_data.clone(), ctx)
}

fn is_map(item: &str) -> bool {
    matches!(item, "minecraft:filled_map" | "filled_map")
}

fn frame_state(glow: bool, map: bool) -> BlockState {
    BlockState {
        name: if glow {
            "minecraft:glow_item_frame"
        } else {
            "minecraft:item_frame"
        }
        .into(),
        properties: BTreeMap::from([("map".into(), map.to_string())]),
    }
}

fn display_context(mode: &str) -> DisplayContext {
    DisplayContext::parse(mode).unwrap_or(DisplayContext::None)
}

fn tint_rgb(t: &Option<ItemTint>) -> [u8; 3] {
    match t {
        Some(ItemTint::Fixed(c)) => *c,
        Some(ItemTint::Grass) => GRASS,
        None => [255; 3],
    }
}

/// What [`mesh_entities`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EntityMeshStats {
    /// Entities that produced geometry.
    pub drawn: usize,
    /// Entities with nothing to draw (unknown painting variant or block, item without
    /// models or with only special renderers, empty invisible frame).
    pub skipped: usize,
    /// Displays with a billboard mode, drawn with their fixed rotation.
    pub billboards: usize,
    /// Quads added.
    pub quads: usize,
}

/// Adds the quads of `entities` to `mesh` (new sections are created where needed; the
/// section list stays sorted). `assets` must have been built with these entities
/// ([`MeshAssets::build_with_entities`]); entities it has no data for are skipped.
pub fn mesh_entities(
    entities: &[Entity],
    assets: &MeshAssets,
    mesh: &mut WorldMesh,
) -> EntityMeshStats {
    mesh_entities_where(entities, assets, mesh, |_| true)
}

/// [`mesh_entities`] for the entities `keep` agrees to (indices stay those of `entities`,
/// which the assets' pictures are keyed by).
pub(crate) fn mesh_entities_where(
    entities: &[Entity],
    assets: &MeshAssets,
    mesh: &mut WorldMesh,
    keep: impl Fn(&Entity) -> bool,
) -> EntityMeshStats {
    let mut sink = Sink::new(assets, mesh.origin);
    let mut stats = EntityMeshStats::default();
    let ea = &assets.entities;
    for (index, e) in entities.iter().enumerate() {
        if !keep(e) {
            continue;
        }
        let before = sink.quads;
        sink.entity_type = super::EntityType::new(&e.id);
        let base = (e.pos - mesh.origin.as_dvec3()).as_vec3();
        match &e.kind {
            EntityKind::Painting(p) => {
                let variant = match &p.variant {
                    Some(PaintingRef::Id(id)) => ea.paintings.get(id).and_then(|v| v.as_ref()),
                    Some(PaintingRef::Inline(v)) => Some(v),
                    None => None,
                };
                if let (Some(v), Some(back)) = (variant, &ea.painting_back) {
                    let m =
                        Mat4::from_translation(base) * Mat4::from_mat3(facing_rotation(p.facing));
                    sink.painting(m, v, back);
                }
            }
            EntityKind::ItemFrame(f) => {
                let block = Mat4::from_translation((f.block_pos - mesh.origin).as_vec3() + 0.5)
                    * Mat4::from_mat3(facing_rotation(f.facing))
                    * Mat4::from_translation(Vec3::splat(-0.5));
                let map = f.item.as_ref().is_some_and(|i| is_map(&i.id));
                if !f.invisible
                    && let Some(entry) = ea.blocks.get(&frame_state(f.glow, map))
                {
                    sink.block(block, entry, f.block_pos);
                }
                let picture = f
                    .item
                    .as_ref()
                    .and_then(|i| i.map.as_ref())
                    .and_then(|m| ea.maps.get(&m.id));
                if let Some(rect) = picture {
                    framed_map(&mut sink, block, f.item_rotation, rect);
                } else if let Some(g) = f
                    .item
                    .as_ref()
                    .and_then(|i| item(ea, i, DisplayContext::Fixed))
                {
                    let local = Mat4::from_translation(Vec3::new(0.5, 0.5, 0.5 + FRAME_ITEM_DEPTH))
                        * Mat4::from_rotation_z(
                            f32::from(f.item_rotation % 8) * 45f32.to_radians(),
                        )
                        * Mat4::from_scale(Vec3::splat(FRAME_ITEM_SCALE));
                    sink.item(block * local, g, DisplayContext::Fixed);
                }
            }
            EntityKind::BlockDisplay(b) => {
                if let Some(entry) = ea.blocks.get(&b.state) {
                    let m = display_matrix(base, e.rotation, &b.display, &mut stats);
                    sink.block(m, entry, e.pos.floor().as_ivec3());
                }
            }
            EntityKind::ItemDisplay(d) => {
                let ctx = display_context(&d.mode);
                if let Some(g) = d.item.as_ref().and_then(|i| item(ea, i, ctx)) {
                    let m = display_matrix(base, e.rotation, &d.display, &mut stats)
                        * Mat4::from_rotation_y(std::f32::consts::PI);
                    sink.item(m, g, ctx);
                }
            }
            EntityKind::TextDisplay(t) => {
                if let Some(pic) = ea.texts.get(&index) {
                    let m = display_matrix(base, e.rotation, &t.display, &mut stats);
                    text_display(&mut sink, m, pic, t.brightness.unwrap_or(0));
                }
            }
            EntityKind::Mob(_) | EntityKind::ArmorStand(_) | EntityKind::Player(_) => {
                super::living::draw(&mut sink, ea, e, base);
            }
        }
        if sink.quads > before {
            stats.drawn += 1;
        } else {
            stats.skipped += 1;
        }
    }
    stats.quads = sink.quads;
    sink.merge_into(mesh);
    if !entities.is_empty() {
        log::info!(
            "meshed {} entities ({} skipped, {} billboards drawn fixed): {} quads",
            stats.drawn,
            stats.skipped,
            stats.billboards,
            stats.quads
        );
    }
    stats
}

fn item<'a>(ea: &'a EntityAssets, it: &ItemStack, ctx: DisplayContext) -> Option<&'a ItemGeometry> {
    ea.items.get(&item_key(it, ctx))?.as_ref()
}

/// A framed map's picture: one block square over the frame face, a hair in front of where
/// framed items sit, turned in quarter turns. `block` is the frame's block transform (the
/// model faces north, so the viewer's right is −X).
fn framed_map(sink: &mut Sink<'_>, block: Mat4, rotation: u8, rect: &PackedImage) {
    let z = 0.5 + FRAME_ITEM_DEPTH - FRAME_MAP_LIFT;
    let turn = Mat4::from_translation(Vec3::new(0.5, 0.5, 0.0))
        * Mat4::from_rotation_z(f32::from(rotation % 4) * 90f32.to_radians())
        * Mat4::from_translation(Vec3::new(-0.5, -0.5, 0.0));
    let m = block * turn;
    // Top-left, bottom-left, bottom-right, top-right seen from the front (−Z).
    let p = [
        Vec3::new(1.0, 1.0, z),
        Vec3::new(1.0, 0.0, z),
        Vec3::new(0.0, 0.0, z),
        Vec3::new(0.0, 1.0, z),
    ]
    .map(|v| m.transform_point3(v));
    let alpha = sink.assets.textures().alpha(rect.layer);
    let uv = uv_rect(rect.uv[0], rect.uv[1], rect.uv[2], rect.uv[3]);
    sink.quad(p, uv, rect.layer, alpha, [255; 3], true, 0);
}

/// A text display's tiles at `m`: font px (`x`, `y`) sit at
/// `0.025 × (x + 1 − width/2, height − y)`, the front facing +Z; the back shows the same
/// picture mirrored. Unshaded, glowing at `light`.
fn text_display(sink: &mut Sink<'_>, m: Mat4, pic: &TextPicture, light: u8) {
    let at = |x: f32, y: f32| {
        m.transform_point3(Vec3::new(
            TEXT_SCALE * (x + 1.0 - pic.width / 2.0),
            TEXT_SCALE * (pic.height - y),
            0.0,
        ))
    };
    for (rect, [x0, y0, x1, y1]) in &pic.tiles {
        let alpha = sink.assets.textures().alpha(rect.layer);
        let p = [at(*x0, *y0), at(*x0, *y1), at(*x1, *y1), at(*x1, *y0)];
        let uv = uv_rect(rect.uv[0], rect.uv[1], rect.uv[2], rect.uv[3]);
        sink.quad(p, uv, rect.layer, alpha, [255; 3], false, light);
        sink.quad(
            [p[0], p[3], p[2], p[1]],
            [uv[0], uv[3], uv[2], uv[1]],
            rect.layer,
            alpha,
            [255; 3],
            false,
            light,
        );
    }
}

/// Blockstate-style rotation that turns the north-facing model to `facing` (clockwise looking
/// down the positive axis: east = y 90, south = y 180, west = y 270; up = x 270, down = x 90).
fn facing_rotation(facing: Direction) -> Mat3 {
    let (x, y): (f32, f32) = match facing {
        Direction::North => (0.0, 0.0),
        Direction::East => (0.0, 90.0),
        Direction::South => (0.0, 180.0),
        Direction::West => (0.0, 270.0),
        Direction::Up => (270.0, 0.0),
        Direction::Down => (90.0, 0.0),
    };
    Mat3::from_rotation_y(-y.to_radians()) * Mat3::from_rotation_x(-x.to_radians())
}

/// Entity position · entity rotation (yaw about −Y, then pitch about X) · `transformation`.
fn display_matrix(
    base: Vec3,
    [yaw, pitch]: [f32; 2],
    display: &Display,
    stats: &mut EntityMeshStats,
) -> Mat4 {
    if display.billboard != Billboard::Fixed {
        stats.billboards += 1;
    }
    Mat4::from_translation(base)
        * Mat4::from_rotation_y(-yaw.to_radians())
        * Mat4::from_rotation_x(pitch.to_radians())
        * display.transformation
}

/// Collects entity quads per section.
pub(crate) struct Sink<'a> {
    pub(crate) assets: &'a MeshAssets,
    origin: IVec3,
    out: HashMap<IVec3, SectionMesh>,
    pub(crate) quads: usize,
    /// The block the next quads belong to (block entities, M16): their origin names it with
    /// its state and kind ([`super::QuadKind::BlockEntity`] or [`super::QuadKind::Beam`]).
    /// `None`: entity quads, attributed to the block holding their centre.
    pub(crate) owner: Option<(IVec3, aktis_world::BlockId, super::QuadKind)>,
    /// The entity type of the next entity quads (M19 task 5).
    pub(crate) entity_type: super::EntityType,
}

impl<'a> Sink<'a> {
    pub(crate) fn new(assets: &'a MeshAssets, origin: IVec3) -> Self {
        Self {
            assets,
            origin,
            out: HashMap::new(),
            quads: 0,
            owner: None,
            entity_type: super::EntityType::new(""),
        }
    }

    /// One quad; `p` relative to the mesh origin, counter-clockwise seen from the front.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn quad(
        &mut self,
        p: [Vec3; 4],
        uv: [Vec2; 4],
        layer: u32,
        alpha: AlphaKind,
        tint: [u8; 3],
        shaded: bool,
        emission: u8,
    ) {
        let n = (p[1] - p[0]).cross(p[2] - p[0]);
        if n.length_squared() < 1e-12 || !p.iter().all(|v| v.is_finite()) {
            return;
        }
        let direction = Direction::nearest(n);
        let centre = (p[0] + p[1] + p[2] + p[3]) / 4.0;
        let key = (centre + self.origin.as_vec3())
            .floor()
            .as_ivec3()
            .div_euclid(IVec3::splat(16));
        let section = self.out.entry(key).or_insert_with(|| SectionMesh {
            key,
            ..SectionMesh::default()
        });
        let offset = (key * 16 - self.origin).as_vec3();
        let target: &mut MeshData = match alpha {
            AlphaKind::Opaque => &mut section.opaque,
            AlphaKind::Cutout => &mut section.cutout,
            AlphaKind::Translucent => &mut section.translucent,
        };
        let layer = u16::try_from(layer).unwrap_or(u16::MAX);
        let origin = match self.owner {
            Some((block, state, kind)) => super::origin(block - key * 16, kind, state),
            None => {
                // A hair back against the normal, so a face on a block boundary counts
                // towards the block it closes off (the top of a painting belongs to its own
                // block).
                let inside = centre - n.normalize() * 1e-3;
                let block = (inside + self.origin.as_vec3()).floor().as_ivec3();
                super::origin(
                    block - key * 16,
                    super::QuadKind::Entity,
                    self.entity_type.raw(),
                )
            }
        };
        target.push_quad(
            std::array::from_fn(|i| {
                Vertex::new(
                    p[i] - offset,
                    uv[i],
                    layer,
                    tint,
                    direction,
                    shaded,
                    emission,
                )
            }),
            origin,
        );
        self.quads += 1;
    }

    /// Every quad of `model` transformed by `m`.
    fn model(
        &mut self,
        model: &BakedModel,
        m: Mat4,
        tint: impl Fn(Option<i32>) -> [u8; 3],
        light: u8,
    ) {
        let flip = m.determinant() < 0.0;
        for q in &model.quads {
            let mut p = q.positions.map(|v| m.transform_point3(v));
            let mut uv = q.uvs;
            if flip {
                // A mirroring transform reverses the winding; restore counter-clockwise.
                p.swap(1, 3);
                uv.swap(1, 3);
            }
            let (layer, alpha) = self.assets.pass(q);
            self.quad(
                p,
                uv,
                layer,
                alpha,
                tint(q.tint_index),
                q.shade.is_some(),
                q.light_emission.max(light),
            );
        }
    }

    /// A block state's models (as at `pos` for weighted choices), with its tint and light.
    pub(crate) fn block(&mut self, m: Mat4, entry: &Entry, pos: IVec3) {
        for part in &entry.parts {
            let tint = entry.tint;
            self.model(
                part.pick(pos.to_array()),
                m,
                |i| if i.is_some() { tint } else { [255; 3] },
                entry.light,
            );
        }
    }

    /// An item's models with the display transform of `ctx`, then `m`.
    pub(crate) fn item(&mut self, m: Mat4, g: &ItemGeometry, ctx: DisplayContext) {
        for part in &g.parts {
            let mm = m * part.model.display.get(ctx).matrix() * part.local;
            match part.picture {
                None => self.model(
                    &part.model.model,
                    mm,
                    |i| {
                        i.and_then(|i| usize::try_from(i).ok())
                            .and_then(|i| part.tints.get(i).copied())
                            .unwrap_or([255; 3])
                    },
                    0,
                ),
                Some(Picture::Packed(rect)) => self.picture_model(&part.model.model, mm, &rect),
                Some(Picture::Pending(_)) => {}
            }
        }
    }

    /// `model`'s quads placed by `m`, their uvs (0…1) spanning the packed picture `rect`.
    fn picture_model(&mut self, model: &BakedModel, m: Mat4, rect: &PackedImage) {
        let flip = m.determinant() < 0.0;
        let alpha = self.assets.textures().alpha(rect.layer);
        for q in &model.quads {
            let mut p = q.positions.map(|v| m.transform_point3(v));
            let mut uv = q.uvs.map(|t| {
                Vec2::new(
                    rect.uv[0] + t.x * (rect.uv[2] - rect.uv[0]),
                    rect.uv[1] + t.y * (rect.uv[3] - rect.uv[1]),
                )
            });
            if flip {
                p.swap(1, 3);
                uv.swap(1, 3);
            }
            self.quad(p, uv, rect.layer, alpha, [255; 3], q.shade.is_some(), 0);
        }
    }

    /// A painting box centred at the origin of `m`, facing north (−Z) before `m`: the front
    /// shows the variant's texture, the back and edges `back` (one tile per block).
    fn painting(&mut self, m: Mat4, v: &PaintingVariant, back: &ResourceLocation) {
        let textures = self.assets.textures();
        let front = textures.layer(&v.texture);
        let back_layer = textures.layer(back);
        let (fa, ba) = (textures.alpha(front), textures.alpha(back_layer));
        let (w, h) = (v.width as f32, v.height as f32);
        let (hw, hh, d) = (w / 2.0, h / 2.0, PAINTING_DEPTH / 2.0);
        let full = uv_rect(0.0, 0.0, 1.0, 1.0);
        let mut rects: Vec<(Vec3, Vec3, Vec3, [Vec2; 4], u32, AlphaKind)> = Vec::new();
        // Front: seen from the north the viewer's right is −X.
        rects.push((
            Vec3::new(0.0, 0.0, -d),
            Vec3::new(-hw, 0.0, 0.0),
            Vec3::new(0.0, hh, 0.0),
            full,
            front,
            fa,
        ));
        for i in 0..v.width {
            let x = -hw + i as f32 + 0.5;
            for j in 0..v.height {
                let y = -hh + j as f32 + 0.5;
                rects.push((
                    Vec3::new(x, y, d),
                    Vec3::new(0.5, 0.0, 0.0),
                    Vec3::new(0.0, 0.5, 0.0),
                    full,
                    back_layer,
                    ba,
                ));
            }
            // Top and bottom edges: a one-texel strip of the back texture per block.
            let strip = uv_rect(0.0, 0.0, 1.0, PAINTING_DEPTH);
            rects.push((
                Vec3::new(x, hh, 0.0),
                Vec3::new(0.5, 0.0, 0.0),
                Vec3::new(0.0, 0.0, -d),
                strip,
                back_layer,
                ba,
            ));
            rects.push((
                Vec3::new(x, -hh, 0.0),
                Vec3::new(0.5, 0.0, 0.0),
                Vec3::new(0.0, 0.0, d),
                strip,
                back_layer,
                ba,
            ));
        }
        let strip = uv_rect(0.0, 0.0, PAINTING_DEPTH, 1.0);
        for j in 0..v.height {
            let y = -hh + j as f32 + 0.5;
            rects.push((
                Vec3::new(-hw, y, 0.0),
                Vec3::new(0.0, 0.0, d),
                Vec3::new(0.0, 0.5, 0.0),
                strip,
                back_layer,
                ba,
            ));
            rects.push((
                Vec3::new(hw, y, 0.0),
                Vec3::new(0.0, 0.0, -d),
                Vec3::new(0.0, 0.5, 0.0),
                strip,
                back_layer,
                ba,
            ));
        }
        for (c, right, up, uv, layer, alpha) in rects {
            let corners = [
                c - right + up,
                c - right - up,
                c + right - up,
                c + right + up,
            ];
            self.quad(
                corners.map(|p| m.transform_point3(p)),
                uv,
                layer,
                alpha,
                [255; 3],
                true,
                0,
            );
        }
    }

    /// Adds the collected quads to `mesh`, keeping its sections sorted.
    pub(crate) fn merge_into(self, mesh: &mut WorldMesh) {
        let mut index: HashMap<IVec3, usize> = mesh
            .sections
            .iter()
            .enumerate()
            .map(|(i, s)| (s.key, i))
            .collect();
        for (key, add) in self.out {
            let i = *index.entry(key).or_insert_with(|| {
                mesh.sections.push(SectionMesh {
                    key,
                    ..SectionMesh::default()
                });
                mesh.stats.sections += 1;
                mesh.sections.len() - 1
            });
            let s = &mut mesh.sections[i];
            s.opaque.append(add.opaque);
            s.cutout.append(add.cutout);
            s.translucent.append(add.translucent);
        }
        mesh.sections.sort_by_key(|s| super::section_order(s.key));
        mesh.stats.quads += self.quads;
    }
}

/// UV corners top-left, bottom-left, bottom-right, top-right of a rectangle.
pub(crate) fn uv_rect(u0: f32, v0: f32, u1: f32, v1: f32) -> [Vec2; 4] {
    [
        Vec2::new(u0, v0),
        Vec2::new(u0, v1),
        Vec2::new(u1, v1),
        Vec2::new(u1, v0),
    ]
}
