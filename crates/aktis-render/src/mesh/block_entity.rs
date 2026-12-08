//! Meshing block entities (M16): what the game draws in code for blocks whose look depends
//! on their NBT or on the blocks around them. Done: sign text (task 2; the boards are
//! ordinary block models in 26.x), banners (task 3), heads and skulls (task 4), decorated
//! pots (task 6), and beacon beams and end portals and gateways (task 7, found by block
//! state: [`super::beacon`], [`super::portal`]). Their pictures are made or read on the CPU
//! and packed into the shared texture array (ADR 0034); their geometry is Aktis's own
//! (ADR 0035).
//!
//! Placement and conventions: `docs/subsystems/render-core.md` → "Block entities".

use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, PI};

use aktis_assets::{
    AlphaKind, AssetStack, BASE_PATTERN, Direction, DyeColor, Font, PackedImage, ResourceLocation,
    RgbaImage, SkinOwner, Skins, banner_base, banner_pattern_texture, compose_banner,
    decode_textures, default_skin, read_image,
};
use aktis_world::{AIR, BannerLayer, BlockEntityKind, BlockGrid, BlockId, Profile, SignText};
use glam::{Affine3A, IVec3, Vec2, Vec3};

use super::beacon::{self, GLOW_ALPHA};
use super::cuboid::{Cuboid, FRONT, NO_BOTTOM, TOP_AND_BOTTOM, model_point, part_pose};
use super::entity::{Sink, uv_rect};
use super::portal::{self, PortalKind};
use super::text::{
    HANGING_LAYOUT, SIGN_LAYOUT, TEXT_MARGIN, TextLayout, draw_sign_text, supersampling,
    text_image_size,
};
use super::{MeshAssets, QuadKind, WorldMesh};

/// The four sign shapes; each has its own board and text size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SignKind {
    /// `*_sign`: on a post, 16 rotations.
    Standing,
    /// `*_wall_sign`: against a wall.
    Wall,
    /// `*_hanging_sign`: under a block, 16 rotations.
    Hanging,
    /// `*_wall_hanging_sign`: on a bracket from a wall.
    WallHanging,
}

impl SignKind {
    /// The kind of a sign block, from its id.
    pub(crate) fn of(name: &str) -> Option<Self> {
        let n = name.split(':').next_back().unwrap_or(name);
        if n.ends_with("_wall_hanging_sign") {
            Some(Self::WallHanging)
        } else if n.ends_with("_hanging_sign") {
            Some(Self::Hanging)
        } else if n.ends_with("_wall_sign") {
            Some(Self::Wall)
        } else if n.ends_with("_sign") {
            Some(Self::Standing)
        } else {
            None
        }
    }

    fn layout(self) -> TextLayout {
        match self {
            Self::Standing | Self::Wall => SIGN_LAYOUT,
            Self::Hanging | Self::WallHanging => HANGING_LAYOUT,
        }
    }

    /// Where the text sits on the unturned board (front facing south, +Z), in block pixels:
    /// the text block's centre `(x, y)`, the front and back faces' `z`, and block pixels per
    /// font pixel. Boards from the 26.x block models; text scale from the game (1/96 block
    /// per font px on signs, 0.9/64 on hanging signs).
    fn board(self) -> Board {
        match self {
            Self::Standing => Board {
                centre: Vec2::new(8.0, 13.333_333),
                front: 8.666_667,
                back: 7.333_333,
                px: 16.0 / 96.0,
            },
            Self::Wall => Board {
                centre: Vec2::new(8.0, 8.333_333),
                front: 1.666_667,
                back: 0.333_333,
                px: 16.0 / 96.0,
            },
            Self::Hanging | Self::WallHanging => Board {
                centre: Vec2::new(8.0, 5.0),
                front: 9.0,
                back: 7.0,
                px: 16.0 * 0.9 / 64.0,
            },
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Board {
    centre: Vec2,
    front: f32,
    back: f32,
    px: f32,
}

/// How far the text floats in front of its board (block px; the game's 0.005 block).
const TEXT_LIFT: f32 = 0.08;

/// Clockwise turn seen from above (degrees) of a sign or banner block: `rotation` × 22.5°
/// for the standing kinds, the facing for wall kinds (south 0, west 90, north 180, east 270),
/// like their block models.
fn turn(state: &aktis_world::BlockState, wall: bool) -> f32 {
    if wall {
        match state.properties.get("facing").map(String::as_str) {
            Some("west") => 90.0,
            Some("north") => 180.0,
            Some("east") => 270.0,
            _ => 0.0,
        }
    } else {
        state
            .properties
            .get("rotation")
            .and_then(|r| r.parse::<f32>().ok())
            .unwrap_or(0.0)
            * 22.5
    }
}

/// Turns `p` clockwise (seen from above) by `deg` about the vertical line through `centre`.
fn rotate_y(p: Vec3, deg: f32, centre: Vec2) -> Vec3 {
    let (s, c) = deg.to_radians().sin_cos();
    let (x, z) = (p.x - centre.x, p.z - centre.y);
    Vec3::new(centre.x + x * c - z * s, p.y, centre.y + x * s + z * c)
}

/// A banner block: wall or standing, and its own colour.
fn banner_kind(name: &str) -> Option<(bool, DyeColor)> {
    let n = name.split(':').next_back().unwrap_or(name);
    let wall = n.ends_with("_wall_banner");
    (wall || n.ends_with("_banner")).then_some(())?;
    Some((wall, DyeColor::prefix_of(n)?))
}

/// Pictures and their places for the grid's block entities, loaded with [`MeshAssets`].
#[derive(Debug, Default)]
pub(crate) struct BlockEntityAssets {
    /// Sign text per sign position: front, back.
    signs: HashMap<IVec3, [Option<PackedImage>; 2]>,
    /// The composed texture of each banner.
    banners: HashMap<IVec3, PackedImage>,
    /// The texture of each head and its size in the model's texels.
    heads: HashMap<IVec3, (PackedImage, Vec2)>,
    /// The textures of each decorated pot: base, then the back, left, right and front side.
    pots: HashMap<IVec3, [PackedImage; 5]>,
    /// Beacons in the grid (their beams are worked out when meshing).
    beacons: Vec<IVec3>,
    /// The beam's inner and glow textures.
    beam: Option<[PackedImage; 2]>,
    /// End portals and gateways in the grid.
    portals: Vec<(IVec3, PortalKind)>,
    /// The starfield of end portals and of end gateways (`PortalKind as usize`).
    portal_pictures: [Option<PackedImage>; 2],
}

/// [`BlockEntityAssets`] before the texture array exists: indices into `images`.
#[derive(Debug, Default)]
pub(crate) struct PreparedBlockEntities {
    pub(crate) images: Vec<RgbaImage>,
    signs: Vec<(IVec3, [Option<usize>; 2])>,
    banners: Vec<(IVec3, usize)>,
    heads: Vec<(IVec3, usize, Vec2)>,
    pots: Vec<(IVec3, [usize; 5])>,
    beacons: Vec<IVec3>,
    beam: Option<[usize; 2]>,
    portals: Vec<(IVec3, PortalKind)>,
    portal_pictures: [Option<usize>; 2],
}

/// Where a head's texture comes from (heads with the same source share one picture).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum HeadSource {
    /// A texture from the jar or the packs.
    Asset(String),
    /// A skin the app has, by texture hash.
    Skin(String),
}

/// The texture of a player head: the profile's pack texture, its own skin, the skin looked
/// up for its UUID or name, else the default skin for its UUID (wide Steve without one).
pub(crate) fn player_head_sources(profile: Option<&Profile>, skins: &Skins) -> Vec<HeadSource> {
    let mut out = Vec::new();
    if let Some(p) = profile {
        if let Some(t) = &p.texture {
            out.push(HeadSource::Asset(t.clone()));
        }
        let own = p.textures.as_deref().and_then(decode_textures);
        let by_id = p.id.and_then(|id| skins.owner(&SkinOwner::Id(id)));
        let by_name = p
            .name
            .as_deref()
            .and_then(|n| skins.owner(&SkinOwner::name(n)));
        for t in own.iter().chain(by_id).chain(by_name) {
            if skins.image(&t.hash).is_some() {
                out.push(HeadSource::Skin(t.hash.clone()));
            }
        }
    }
    out.push(HeadSource::Asset(
        default_skin(profile.and_then(|p| p.id)).to_owned(),
    ));
    out
}

impl PreparedBlockEntities {
    /// Draws the sign texts and composes the banners of `grid`'s block entities.
    pub(crate) fn prepare(stack: &AssetStack, grid: &BlockGrid, skins: &Skins) -> Self {
        let mut out = Self::default();
        out.prepare_signs(stack, grid);
        out.prepare_banners(stack, grid);
        out.prepare_heads(stack, grid, skins);
        out.prepare_pots(stack, grid);
        out.prepare_beacons(stack, grid);
        out.prepare_portals(stack, grid);
        out
    }

    fn prepare_beacons(&mut self, stack: &AssetStack, grid: &BlockGrid) {
        self.beacons = find_blocks(grid, |n| {
            n.strip_prefix("minecraft:").unwrap_or(n) == "beacon"
        })
        .into_iter()
        .map(|(p, _)| p)
        .collect();
        if self.beacons.is_empty() {
            return;
        }
        let Some(inner) = read_first(stack, &BEAM_TEXTURES) else {
            log::warn!("beacon beam texture is missing; beams are not drawn");
            return;
        };
        let mut glow = inner.clone();
        for p in glow.rgba.chunks_mut(4) {
            p[3] = GLOW_ALPHA;
        }
        self.images.push(inner);
        self.images.push(glow);
        let n = self.images.len();
        self.beam = Some([n - 2, n - 1]);
        log::info!("beacons: {}", self.beacons.len());
    }

    fn prepare_portals(&mut self, stack: &AssetStack, grid: &BlockGrid) {
        self.portals = find_blocks(grid, |n| PortalKind::of(n).is_some())
            .into_iter()
            .filter_map(|(p, _)| Some((p, PortalKind::of(&grid.state(p).name)?)))
            .collect();
        if self.portals.is_empty() {
            return;
        }
        let (Some(sky), Some(stars)) = (
            read_first(stack, &[END_SKY]),
            read_first(stack, &END_PORTAL_TEXTURES),
        ) else {
            log::warn!("end portal textures are missing; end portals and gateways are not drawn");
            return;
        };
        for kind in [PortalKind::Portal, PortalKind::Gateway] {
            if self.portals.iter().any(|(_, k)| *k == kind) {
                self.images.push(portal::compose(kind, &sky, &stars));
                self.portal_pictures[kind as usize] = Some(self.images.len() - 1);
            }
        }
        log::info!("end portals and gateways: {}", self.portals.len());
    }

    fn prepare_pots(&mut self, stack: &AssetStack, grid: &BlockGrid) {
        // Each texture's picture index (`None`: it couldn't be read).
        let mut loaded: HashMap<String, Option<usize>> = HashMap::new();
        let mut load = |images: &mut Vec<RgbaImage>, id: &str| -> Option<usize> {
            *loaded.entry(id.to_owned()).or_insert_with(|| {
                let image = ResourceLocation::parse(id)
                    .ok()
                    .and_then(|loc| read_image(stack, &loc).ok())?;
                images.push(image);
                Some(images.len() - 1)
            })
        };
        for e in grid.block_entities() {
            let BlockEntityKind::DecoratedPot(pot) = &e.kind else {
                continue;
            };
            if !is_pot(&grid.state(e.pos).name) {
                continue;
            }
            let Some(base) = load(&mut self.images, POT_BASE) else {
                log::warn!("decorated pot texture {POT_BASE} is missing; pots are not drawn");
                return;
            };
            let Some(plain) = load(&mut self.images, POT_SIDE) else {
                log::warn!("decorated pot texture {POT_SIDE} is missing; pots are not drawn");
                return;
            };
            let mut side = |images: &mut Vec<RgbaImage>, sherd: &str| {
                pot_pattern(sherd)
                    .and_then(|id| load(images, &id))
                    .unwrap_or(plain)
            };
            let mut sides = [base; 5];
            for (slot, sherd) in sides[1..].iter_mut().zip(&pot.sherds) {
                *slot = side(&mut self.images, sherd);
            }
            self.pots.push((e.pos, sides));
        }
        if !self.pots.is_empty() {
            log::info!(
                "decorated pots: {}, {} textures",
                self.pots.len(),
                loaded.values().flatten().count()
            );
        }
    }

    fn prepare_heads(&mut self, stack: &AssetStack, grid: &BlockGrid, skins: &Skins) {
        // Each source's picture index (`None`: it couldn't be read).
        let mut loaded: HashMap<HeadSource, Option<usize>> = HashMap::new();
        let mut player_heads = 0;
        for e in grid.block_entities() {
            let BlockEntityKind::Skull(skull) = &e.kind else {
                continue;
            };
            let Some((kind, _)) = HeadKind::of(&grid.state(e.pos).name) else {
                continue;
            };
            let sources = match kind.texture() {
                Some(t) => vec![HeadSource::Asset(t.to_owned())],
                None => {
                    player_heads += 1;
                    player_head_sources(skull.profile.as_ref(), skins)
                }
            };
            let found = sources.into_iter().find_map(|src| {
                *loaded.entry(src.clone()).or_insert_with(|| {
                    let image = match &src {
                        HeadSource::Skin(hash) => skins.image(hash).cloned(),
                        HeadSource::Asset(id) => ResourceLocation::parse(id).ok().and_then(|loc| {
                            read_image(stack, &loc)
                                .map_err(|e| log::warn!("head texture {id}: {e}"))
                                .ok()
                        }),
                    }?;
                    self.images.push(image);
                    Some(self.images.len() - 1)
                })
            });
            if let Some(i) = found {
                let img = &self.images[i];
                let size = head_texture_size(kind, img.width, img.height);
                self.heads.push((e.pos, i, size));
            }
        }
        if !self.heads.is_empty() {
            log::info!(
                "heads: {} ({player_heads} player heads), {} textures",
                self.heads.len(),
                loaded.values().flatten().count()
            );
        }
    }

    fn prepare_signs(&mut self, stack: &AssetStack, grid: &BlockGrid) {
        let signs: Vec<_> = grid
            .block_entities()
            .filter_map(|e| match &e.kind {
                BlockEntityKind::Sign(s) => {
                    let kind = SignKind::of(&grid.state(e.pos).name)?;
                    (!s.front.is_empty() || !s.back.is_empty()).then_some((e.pos, kind, s))
                }
                _ => None,
            })
            .collect();
        if signs.is_empty() {
            return;
        }
        let sides: Vec<&SignText> = signs
            .iter()
            .flat_map(|(_, _, s)| [&s.front, &s.back])
            .collect();
        // Only the characters used are read from the Unicode fallback (`unihex`).
        let chars = sides
            .iter()
            .flat_map(|s| s.lines.iter().flatten())
            .flat_map(|span| span.text.chars());
        let font = match Font::load_for(stack, &Font::default_id(), chars) {
            Ok(f) => f,
            Err(e) => {
                log::warn!("font minecraft:default: {e}; sign text is not drawn");
                return;
            }
        };
        let k = supersampling(&font, &sides);
        for (pos, kind, sign) in signs {
            let mut draw = |side: &SignText| {
                draw_sign_text(&font, side, kind.layout(), k).map(|img| {
                    self.images.push(img);
                    self.images.len() - 1
                })
            };
            let faces = [draw(&sign.front), draw(&sign.back)];
            self.signs.push((pos, faces));
        }
    }

    fn prepare_banners(&mut self, stack: &AssetStack, grid: &BlockGrid) {
        let banners: Vec<_> = grid
            .block_entities()
            .filter_map(|e| match &e.kind {
                BlockEntityKind::Banner(b) => {
                    let (_, color) = banner_kind(&grid.state(e.pos).name)?;
                    Some((e.pos, color, &b.patterns))
                }
                _ => None,
            })
            .collect();
        if banners.is_empty() {
            return;
        }
        let base = match banner_base(stack) {
            Ok(b) => b,
            Err(e) => {
                log::warn!("banner texture: {e}; banners are not drawn");
                return;
            }
        };
        let mut masks: HashMap<String, Option<RgbaImage>> = HashMap::new();
        let mut mask = |id: &str| -> Option<RgbaImage> {
            masks
                .entry(id.to_owned())
                .or_insert_with(|| {
                    banner_pattern_texture(stack, id)
                        .and_then(|loc| read_image(stack, &loc))
                        .map_err(|e| log::warn!("banner pattern {id}: {e}; layer left out"))
                        .ok()
                })
                .clone()
        };
        let mut designs: HashMap<(DyeColor, Vec<BannerLayer>), usize> = HashMap::new();
        for (pos, color, patterns) in banners {
            let key = (color, patterns.clone());
            let index = match designs.get(&key) {
                Some(&i) => i,
                None => {
                    let mut layers: Vec<(RgbaImage, [u8; 3])> = Vec::new();
                    if let Some(m) = mask(BASE_PATTERN) {
                        layers.push((m, color.texture_rgb()));
                    }
                    for l in patterns {
                        if let Some(m) = mask(&l.pattern) {
                            layers.push((m, l.color.texture_rgb()));
                        }
                    }
                    let refs: Vec<(&RgbaImage, [u8; 3])> =
                        layers.iter().map(|(m, c)| (m, *c)).collect();
                    self.images.push(compose_banner(&base, &refs));
                    let i = self.images.len() - 1;
                    designs.insert(key, i);
                    i
                }
            };
            self.banners.push((pos, index));
        }
        log::info!("banners: {} designs", designs.len());
    }

    /// Where each image landed (`rects[i]` for `images[i]`).
    pub(crate) fn finish(self, rects: &[PackedImage]) -> BlockEntityAssets {
        let rect = |i: usize| rects.get(i).copied();
        BlockEntityAssets {
            signs: self
                .signs
                .into_iter()
                .map(|(pos, faces)| (pos, faces.map(|f| f.and_then(rect))))
                .collect(),
            banners: self
                .banners
                .into_iter()
                .filter_map(|(pos, i)| Some((pos, rect(i)?)))
                .collect(),
            heads: self
                .heads
                .into_iter()
                .filter_map(|(pos, i, size)| Some((pos, (rect(i)?, size))))
                .collect(),
            pots: self
                .pots
                .into_iter()
                .filter_map(|(pos, i)| {
                    let r = [
                        rect(i[0])?,
                        rect(i[1])?,
                        rect(i[2])?,
                        rect(i[3])?,
                        rect(i[4])?,
                    ];
                    Some((pos, r))
                })
                .collect(),
            beacons: self.beacons,
            beam: self.beam.and_then(|[a, b]| Some([rect(a)?, rect(b)?])),
            portals: self.portals,
            portal_pictures: self.portal_pictures.map(|i| i.and_then(rect)),
        }
    }
}

/// The beam texture: 26.x's place, then the older one.
const BEAM_TEXTURES: [&str; 2] = [
    "minecraft:entity/beacon/beacon_beam",
    "minecraft:entity/beacon_beam",
];
/// The sky under the end portal's stars.
const END_SKY: &str = "minecraft:environment/end_sky";
/// The end portal's stars: 26.x's place, then the older one.
const END_PORTAL_TEXTURES: [&str; 2] = [
    "minecraft:entity/end_portal/end_portal",
    "minecraft:entity/end_portal",
];

/// The first of `ids` the packs have.
fn read_first(stack: &AssetStack, ids: &[&str]) -> Option<RgbaImage> {
    ids.iter().find_map(|id| {
        ResourceLocation::parse(id)
            .ok()
            .and_then(|loc| read_image(stack, &loc).ok())
    })
}

/// Every block of `grid` inside the selection whose state's name passes `wanted`, in the
/// order sections are listed (y, z, x). Sections without such a state are skipped whole.
fn find_blocks(grid: &BlockGrid, wanted: impl Fn(&str) -> bool) -> Vec<(IVec3, BlockId)> {
    let ids: Vec<BlockId> = grid
        .states()
        .iter()
        .filter(|(id, s)| *id != AIR && wanted(&s.name))
        .map(|(id, _)| id)
        .collect();
    if ids.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (key, section) in grid.sections() {
        if let aktis_world::Section::Uniform(id) = section
            && !ids.contains(id)
        {
            continue;
        }
        for y in 0..16 {
            for z in 0..16 {
                for x in 0..16 {
                    let id = section.get(x, y, z);
                    let pos = key * 16 + IVec3::new(x as i32, y as i32, z as i32);
                    if ids.contains(&id) && grid.selection().contains(pos) {
                        out.push((pos, id));
                    }
                }
            }
        }
    }
    out.sort_by_key(|(p, _)| (p.y, p.z, p.x));
    out
}

/// Where texture coordinate `t` (0..1 in the picture) lands in the layer.
fn rect_uv(rect: &PackedImage, t: Vec2) -> Vec2 {
    Vec2::new(
        rect.uv[0] + t.x * (rect.uv[2] - rect.uv[0]),
        rect.uv[1] + t.y * (rect.uv[3] - rect.uv[1]),
    )
}

/// What [`mesh_block_entities`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BlockEntityMeshStats {
    /// Block entities that produced geometry (beacons with a beam, end portals and gateways
    /// included).
    pub drawn: usize,
    /// Ones with nothing to draw: signs without text, a block entity whose block isn't of
    /// its kind or whose textures are missing, a beacon without a beam, a portal with every
    /// face hidden.
    pub skipped: usize,
    /// Quads added.
    pub quads: usize,
}

impl BlockEntityMeshStats {
    fn count(&mut self, drawn: bool) {
        if drawn {
            self.drawn += 1;
        } else {
            self.skipped += 1;
        }
    }
}

/// Adds the quads of `grid`'s block entities to `mesh` (new sections are created where
/// needed). `assets` must come from [`MeshAssets::build_for_grid`] with the same grid; block
/// entities it has no pictures for are skipped.
pub fn mesh_block_entities(
    grid: &BlockGrid,
    assets: &MeshAssets,
    mesh: &mut WorldMesh,
) -> BlockEntityMeshStats {
    mesh_block_entities_where(grid, assets, mesh, |_| true)
}

/// [`mesh_block_entities`] for the block entities, beacons and portals at positions `keep`
/// agrees to.
pub(crate) fn mesh_block_entities_where(
    grid: &BlockGrid,
    assets: &MeshAssets,
    mesh: &mut WorldMesh,
    keep: impl Fn(IVec3) -> bool,
) -> BlockEntityMeshStats {
    let mut sink = Sink::new(assets, mesh.origin);
    let mut stats = BlockEntityMeshStats::default();
    let be = &assets.block_entities;
    for e in grid.block_entities().filter(|e| keep(e.pos)) {
        let before = sink.quads;
        let state = grid.state(e.pos);
        sink.owner = Some((e.pos, grid.get(e.pos), QuadKind::BlockEntity));
        let base = (e.pos - mesh.origin).as_vec3();
        match &e.kind {
            BlockEntityKind::Sign(sign) => {
                if let (Some(kind), Some(faces)) = (SignKind::of(&state.name), be.signs.get(&e.pos))
                {
                    let wall = matches!(kind, SignKind::Wall | SignKind::WallHanging);
                    let deg = turn(state, wall);
                    for (back, (face, side)) in
                        faces.iter().zip([&sign.front, &sign.back]).enumerate()
                    {
                        if let Some(rect) = face {
                            sign_text(&mut sink, base, kind, deg, back == 1, side.glowing, rect);
                        }
                    }
                }
            }
            BlockEntityKind::Banner(_) => {
                if let (Some((wall, _)), Some(rect)) =
                    (banner_kind(&state.name), be.banners.get(&e.pos))
                {
                    banner(&mut sink, base, wall, turn(state, wall), rect);
                }
            }
            BlockEntityKind::Skull(_) => {
                if let (Some((kind, wall)), Some((rect, size))) =
                    (HeadKind::of(&state.name), be.heads.get(&e.pos))
                {
                    // Floor heads face north at rotation 0; the model faces +Z.
                    let deg = turn(state, wall) + if wall { 0.0 } else { 180.0 };
                    head(&mut sink, base, kind, wall, deg, rect, *size);
                }
            }
            BlockEntityKind::DecoratedPot(_) => {
                if let (true, Some(rects)) = (is_pot(&state.name), be.pots.get(&e.pos)) {
                    // A pot faces the way its placer looked, its front back towards them.
                    pot(&mut sink, base, turn(state, true) + 180.0, rects);
                }
            }
        }
        stats.count(sink.quads > before);
    }
    for &pos in be.beacons.iter().filter(|&&p| keep(p)) {
        let before = sink.quads;
        if let (Some(rects), Some(segments)) = (be.beam, beacon::beam(grid, assets, pos)) {
            let id = grid.get(pos);
            let column = (IVec3::new(pos.x, 0, pos.z) - mesh.origin).as_vec3();
            for seg in &segments {
                for (glow, rect) in [(false, rects[0]), (true, rects[1])] {
                    for (corners, uv, row) in beacon::segment_quads(seg, glow) {
                        // Each block row of the beam is its own light block.
                        sink.owner = Some((IVec3::new(pos.x, row, pos.z), id, QuadKind::Beam));
                        sink.quad(
                            corners.map(|c| column + c),
                            uv.map(|t| rect_uv(&rect, t)),
                            rect.layer,
                            AlphaKind::Translucent,
                            seg.color,
                            false,
                            15,
                        );
                    }
                }
            }
        }
        stats.count(sink.quads > before);
    }
    for &(pos, kind) in be.portals.iter().filter(|&&(p, _)| keep(p)) {
        let before = sink.quads;
        if let Some(rect) = be.portal_pictures[kind as usize] {
            sink.owner = Some((pos, grid.get(pos), QuadKind::BlockEntity));
            let base = (pos - mesh.origin).as_vec3();
            let uv = uv_rect(rect.uv[0], rect.uv[1], rect.uv[2], rect.uv[3]);
            for (dir, corners) in portal::faces(kind) {
                let hidden = Direction::ALL
                    .into_iter()
                    .find(|d| dir != IVec3::ZERO && d.normal().as_ivec3() == -dir)
                    .is_some_and(|towards| {
                        assets.entry(grid.get(pos + dir)).occludes[towards as usize]
                    });
                if !hidden {
                    let p = corners.map(|c| base + c);
                    sink.quad(p, uv, rect.layer, AlphaKind::Opaque, [255; 3], false, 15);
                }
            }
        }
        stats.count(sink.quads > before);
    }
    sink.owner = None;
    stats.quads = sink.quads;
    sink.merge_into(mesh);
    if stats.drawn + stats.skipped > 0 {
        log::info!(
            "meshed {} block entities ({} not drawn): {} quads",
            stats.drawn,
            stats.skipped,
            stats.quads
        );
    }
    stats
}

/// One side's text quad: the text image over the board's face, lifted off it.
fn sign_text(
    sink: &mut Sink<'_>,
    base: Vec3,
    kind: SignKind,
    deg: f32,
    back: bool,
    glowing: bool,
    rect: &PackedImage,
) {
    let b = kind.board();
    let layout = kind.layout();
    let (w, _) = text_image_size(layout);
    let half_w = w as f32 / 2.0 * b.px;
    let half_h = (2 * layout.line_height + TEXT_MARGIN) as f32 * b.px;
    let (x0, x1) = (b.centre.x - half_w, b.centre.x + half_w);
    let (y0, y1) = (b.centre.y - half_h, b.centre.y + half_h);
    let z = b.front + TEXT_LIFT;
    // Front face seen from the south: top-left, bottom-left, bottom-right, top-right.
    let mut corners = [
        Vec3::new(x0, y1, z),
        Vec3::new(x0, y0, z),
        Vec3::new(x1, y0, z),
        Vec3::new(x1, y1, z),
    ];
    if back {
        // The back's text is the front's turned half round the board's middle: it lands
        // `TEXT_LIFT` behind the back face, reading the right way from behind.
        let mid = Vec2::new(b.centre.x, (b.front + b.back) / 2.0);
        corners = corners.map(|p| rotate_y(p, 180.0, mid));
    }
    let p = corners.map(|c| base + rotate_y(c, deg, Vec2::splat(8.0)) / 16.0);
    let uv = uv_rect(rect.uv[0], rect.uv[1], rect.uv[2], rect.uv[3]);
    let alpha = sink.assets.textures().alpha(rect.layer);
    sink.quad(
        p,
        uv,
        rect.layer,
        alpha,
        [255; 3],
        !glowing,
        if glowing { 15 } else { 0 },
    );
}

/// The banner's boxes (block units). Proportions from the game's model: a 20×40×1 cloth, a
/// 2×42×2 pole and a 20×2×2 bar in model pixels, drawn at 2/3 scale (1/24 block per model
/// pixel), in the 64×64 banner texture.
pub(crate) fn banner_boxes(wall: bool) -> Vec<Cuboid> {
    let m = 1.0 / 24.0;
    let cloth = |y0: f32, y1: f32, z0: f32| {
        Cuboid::new(
            Vec3::new(0.5 - 10.0 * m, y0, z0),
            Vec3::new(0.5 + 10.0 * m, y1, z0 + m),
            (0.0, 0.0),
            (20.0, 40.0, 1.0),
        )
    };
    let bar = |y0: f32, z: f32| {
        Cuboid::new(
            Vec3::new(0.5 - 10.0 * m, y0, z - m),
            Vec3::new(0.5 + 10.0 * m, y0 + 2.0 * m, z + m),
            (0.0, 42.0),
            (20.0, 2.0, 2.0),
        )
    };
    if wall {
        // The game's wall placement: the model origin 0.479 below the block's bottom and
        // 1/16 from the wall; the bar spans y 0.771–0.854, the cloth hangs to y −0.8125.
        let (oy, oz) = (-1.0 / 6.0 - 0.3125, 0.5 - 0.4375);
        vec![
            cloth(oy - 8.0 * m, oy + 32.0 * m, oz + m),
            bar(oy + 30.0 * m, oz),
        ]
    } else {
        vec![
            Cuboid::new(
                Vec3::new(0.5 - m, 0.0, 0.5 - m),
                Vec3::new(0.5 + m, 42.0 * m, 0.5 + m),
                (44.0, 0.0),
                (2.0, 42.0, 2.0),
            ),
            cloth(4.0 * m, 44.0 * m, 0.5 + m),
            bar(42.0 * m, 0.5),
        ]
    }
}

/// Adds the faces of `bx`, textured from `rect` (a picture `tex_size` texels big in the
/// model's units), with `place` mapping the box's points to mesh space.
fn cuboid(
    sink: &mut Sink<'_>,
    rect: &PackedImage,
    tex_size: Vec2,
    bx: &Cuboid,
    place: impl Fn(Vec3) -> Vec3,
) {
    let alpha = sink.assets.textures().alpha(rect.layer);
    let to_uv = |t: Vec2| {
        Vec2::new(
            rect.uv[0] + t.x / tex_size.x * (rect.uv[2] - rect.uv[0]),
            rect.uv[1] + t.y / tex_size.y * (rect.uv[3] - rect.uv[1]),
        )
    };
    for (corners, texels) in bx.faces() {
        sink.quad(
            corners.map(&place),
            texels.map(to_uv),
            rect.layer,
            alpha,
            [255; 3],
            true,
            0,
        );
    }
}

/// The base texture of decorated pots (neck, lip, top and bottom).
pub(crate) const POT_BASE: &str = "minecraft:entity/decorated_pot/decorated_pot_base";
/// The texture of a plain side (made of a brick).
const POT_SIDE: &str = "minecraft:entity/decorated_pot/decorated_pot_side";

/// The texture of a pot side made of `sherd`: its pattern if the packs have it, else the
/// plain side.
pub(crate) fn pot_side_texture(stack: &AssetStack, sherd: &str) -> String {
    pot_pattern(sherd)
        .filter(|id| {
            ResourceLocation::parse(id)
                .is_ok_and(|loc| stack.contains(&loc.asset_path("textures", "png")))
        })
        .unwrap_or_else(|| POT_SIDE.to_owned())
}

fn is_pot(name: &str) -> bool {
    name.strip_prefix("minecraft:").unwrap_or(name) == "decorated_pot"
}

/// The texture of a pot side made of `sherd` (an item id): `<name>_pottery_pattern` for
/// `<name>_pottery_sherd`; `None` for bricks and other items (a plain side).
fn pot_pattern(sherd: &str) -> Option<String> {
    let (ns, path) = sherd.split_once(':').unwrap_or(("minecraft", sherd));
    let name = path.strip_suffix("_pottery_sherd")?;
    Some(format!("{ns}:entity/decorated_pot/{name}_pottery_pattern"))
}

/// One face of a decorated pot: which of its five textures (base, back, left, right,
/// front), that texture's size in texels, the corners in block units and their texels.
type PotFace = (usize, f32, [Vec3; 4], [Vec2; 4]);

/// The decorated pot, from the game's model (block px): a 14×16×14 body of four sides (each
/// textured alone: back, left, right, front), its top and bottom, and the 6×1×6 neck and
/// 8×3×8 lip over it (the base texture), turned `deg` clockwise seen from above (the front to the south at
/// 0). Still: no wobble.
pub(crate) fn pot_faces(deg: f32) -> Vec<PotFace> {
    let bx = |from: [f32; 3], size: [f32; 3], grow: f32, tex: (f32, f32)| {
        Cuboid::model(Vec3::from(from), Vec3::from(size), grow, tex)
    };
    let flat =
        bx([0.0, 0.0, 0.0], [14.0, 0.0, 14.0], 0.0, (-14.0, 13.0)).with_faces(TOP_AND_BOTTOM);
    let side = bx([0.0, 0.0, 0.0], [14.0, 16.0, 0.0], 0.0, (1.0, 0.0)).with_faces(FRONT);
    let v = Vec3::new;
    // (texture, its size, the part's pose, its boxes)
    let parts = [
        (
            0,
            32.0,
            part_pose(v(0.0, 37.0, 16.0), v(PI, 0.0, 0.0)),
            vec![
                bx([4.0, 17.0, 4.0], [8.0, 3.0, 8.0], -0.1, (0.0, 0.0)),
                bx([5.0, 20.0, 5.0], [6.0, 1.0, 6.0], 0.2, (0.0, 5.0)),
            ],
        ),
        (
            0,
            32.0,
            part_pose(v(1.0, 16.0, 1.0), Vec3::ZERO),
            vec![flat],
        ),
        (0, 32.0, part_pose(v(1.0, 0.0, 1.0), Vec3::ZERO), vec![flat]),
        (
            1,
            16.0,
            part_pose(v(15.0, 16.0, 1.0), v(0.0, 0.0, PI)),
            vec![side],
        ),
        (
            2,
            16.0,
            part_pose(v(1.0, 16.0, 1.0), v(0.0, -FRAC_PI_2, PI)),
            vec![side],
        ),
        (
            3,
            16.0,
            part_pose(v(15.0, 16.0, 15.0), v(0.0, FRAC_PI_2, PI)),
            vec![side],
        ),
        (
            4,
            16.0,
            part_pose(v(1.0, 16.0, 15.0), v(PI, 0.0, 0.0)),
            vec![side],
        ),
    ];
    let mut out = Vec::new();
    for (tex, size, pose, boxes) in parts {
        let m = Affine3A::from_scale(Vec3::splat(1.0 / 16.0)) * pose;
        for b in &boxes {
            for (corners, texels) in b.faces() {
                let corners = corners
                    .map(|c| rotate_y(m.transform_point3(model_point(c)), deg, Vec2::splat(0.5)));
                out.push((tex, size, corners, texels));
            }
        }
    }
    out
}

/// The decorated pot's faces (see [`pot_faces`]) with its textures `rects`.
fn pot(sink: &mut Sink<'_>, base: Vec3, deg: f32, rects: &[PackedImage; 5]) {
    for (tex, size, corners, texels) in pot_faces(deg) {
        let rect = &rects[tex];
        let alpha = sink.assets.textures().alpha(rect.layer);
        let to_uv = |t: Vec2| {
            Vec2::new(
                rect.uv[0] + t.x / size * (rect.uv[2] - rect.uv[0]),
                rect.uv[1] + t.y / size * (rect.uv[3] - rect.uv[1]),
            )
        };
        sink.quad(
            corners.map(|c| base + c),
            texels.map(to_uv),
            rect.layer,
            alpha,
            [255; 3],
            true,
            0,
        );
    }
}

/// Every face of the banner model, with the composed texture.
fn banner(sink: &mut Sink<'_>, base: Vec3, wall: bool, deg: f32, rect: &PackedImage) {
    for bx in banner_boxes(wall) {
        cuboid(sink, rect, Vec2::splat(64.0), &bx, |c| {
            base + rotate_y(c, deg, Vec2::splat(0.5))
        });
    }
}

/// The seven heads and skulls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum HeadKind {
    /// `skeleton_skull`.
    Skeleton,
    /// `wither_skeleton_skull`.
    WitherSkeleton,
    /// `zombie_head`.
    Zombie,
    /// `creeper_head`.
    Creeper,
    /// `dragon_head`.
    Dragon,
    /// `piglin_head`.
    Piglin,
    /// `player_head`.
    Player,
}

impl HeadKind {
    /// The kind of a head block and whether it hangs on a wall.
    pub(crate) fn of(name: &str) -> Option<(Self, bool)> {
        let n = name.split(':').next_back().unwrap_or(name);
        let wall = n.contains("_wall_");
        let kind = match n.replace("_wall_", "_").as_str() {
            "skeleton_skull" => Self::Skeleton,
            "wither_skeleton_skull" => Self::WitherSkeleton,
            "zombie_head" => Self::Zombie,
            "creeper_head" => Self::Creeper,
            "dragon_head" => Self::Dragon,
            "piglin_head" => Self::Piglin,
            "player_head" => Self::Player,
            _ => return None,
        };
        Some((kind, wall))
    }

    /// The mob's texture; `None` for player heads (their skin).
    pub(crate) fn texture(self) -> Option<&'static str> {
        Some(match self {
            Self::Skeleton => "minecraft:entity/skeleton/skeleton",
            Self::WitherSkeleton => "minecraft:entity/skeleton/wither_skeleton",
            Self::Zombie => "minecraft:entity/zombie/zombie",
            Self::Creeper => "minecraft:entity/creeper/creeper",
            Self::Dragon => "minecraft:entity/enderdragon/dragon",
            Self::Piglin => "minecraft:entity/piglin/piglin",
            Self::Player => return None,
        })
    }

    /// The texture's width in the model's texels (its height follows the image's shape).
    fn texture_width(self) -> f32 {
        if self == Self::Dragon { 256.0 } else { 64.0 }
    }
}

/// A part of a head: its boxes, turned by `x_rot` and `z_rot` (degrees, right-handed,
/// X first) about `pivot`.
struct HeadPart {
    boxes: Vec<Cuboid>,
    pivot: Vec3,
    x_rot: f32,
    z_rot: f32,
}

impl HeadPart {
    fn fixed(boxes: Vec<Cuboid>) -> Self {
        Self {
            boxes,
            pivot: Vec3::ZERO,
            x_rot: 0.0,
            z_rot: 0.0,
        }
    }

    fn place(&self, p: Vec3) -> Vec3 {
        if self.x_rot == 0.0 && self.z_rot == 0.0 {
            return p;
        }
        let rot = glam::Quat::from_rotation_z(self.z_rot.to_radians())
            * glam::Quat::from_rotation_x(self.x_rot.to_radians());
        self.pivot + rot * (p - self.pivot)
    }
}

/// The parts of a head in block pixels: x centred, y up from the head's bottom, the face
/// towards +Z. Shapes from the game's skull, piglin head and dragon head models (the dragon
/// at its 3/4 scale with the jaw at its resting angle; the piglin's ears at their resting
/// angle); textures box-unwrapped like the game's.
fn head_parts(kind: HeadKind) -> Vec<HeadPart> {
    let b = |min: [f32; 3], max: [f32; 3], tex: (f32, f32), size: (f32, f32, f32)| {
        Cuboid::new(Vec3::from(min), Vec3::from(max), tex, size)
    };
    let skull = b(
        [-4.0, 0.0, -4.0],
        [4.0, 8.0, 4.0],
        (0.0, 0.0),
        (8.0, 8.0, 8.0),
    );
    // The hat layer: the same box 1/4 px bigger all round.
    let hat = b(
        [-4.25, -0.25, -4.25],
        [4.25, 8.25, 4.25],
        (32.0, 0.0),
        (8.0, 8.0, 8.0),
    );
    match kind {
        HeadKind::Skeleton | HeadKind::WitherSkeleton | HeadKind::Creeper => {
            vec![HeadPart::fixed(vec![skull])]
        }
        HeadKind::Zombie | HeadKind::Player => vec![HeadPart::fixed(vec![skull, hat])],
        HeadKind::Piglin => {
            let ear = |x0: f32, tex: (f32, f32), z_rot: f32| HeadPart {
                boxes: vec![b(
                    [x0, 1.0, -2.0],
                    [x0 + 1.0, 6.0, 2.0],
                    tex,
                    (1.0, 5.0, 4.0),
                )],
                pivot: Vec3::new(if x0 < 0.0 { -4.5 } else { 4.5 }, 6.0, 0.0),
                x_rot: 0.0,
                z_rot,
            };
            vec![
                HeadPart::fixed(vec![
                    b(
                        [-5.0, 0.0, -4.0],
                        [5.0, 8.0, 4.0],
                        (0.0, 0.0),
                        (10.0, 8.0, 8.0),
                    ),
                    // Snout and tusks.
                    b(
                        [-2.0, 0.0, 4.0],
                        [2.0, 4.0, 5.0],
                        (31.0, 1.0),
                        (4.0, 4.0, 1.0),
                    ),
                    b(
                        [-3.0, 0.0, 4.0],
                        [-2.0, 2.0, 5.0],
                        (2.0, 0.0),
                        (1.0, 2.0, 1.0),
                    ),
                    b(
                        [2.0, 0.0, 4.0],
                        [3.0, 2.0, 5.0],
                        (2.0, 4.0),
                        (1.0, 2.0, 1.0),
                    ),
                ]),
                // Ears hanging out and down, 40° from the head's sides.
                ear(-5.5, (39.0, 6.0), -40.0),
                ear(4.5, (51.0, 6.0), 40.0),
            ]
        }
        HeadKind::Dragon => vec![
            HeadPart::fixed(vec![
                b(
                    [-6.0, 0.0, -4.5],
                    [6.0, 12.0, 7.5],
                    (112.0, 30.0),
                    (16.0, 16.0, 16.0),
                ),
                // Upper jaw, nostrils and the scales on top.
                b(
                    [-4.5, 3.0, 6.0],
                    [4.5, 6.75, 18.0],
                    (176.0, 44.0),
                    (12.0, 5.0, 16.0),
                ),
                b(
                    [-3.75, 6.75, 13.5],
                    [-2.25, 8.25, 16.5],
                    (112.0, 0.0),
                    (2.0, 2.0, 4.0),
                )
                .mirrored()
                .with_faces(NO_BOTTOM),
                b(
                    [2.25, 6.75, 13.5],
                    [3.75, 8.25, 16.5],
                    (112.0, 0.0),
                    (2.0, 2.0, 4.0),
                )
                .with_faces(NO_BOTTOM),
                b(
                    [-3.75, 12.0, -1.5],
                    [-2.25, 15.0, 3.0],
                    (0.0, 0.0),
                    (2.0, 4.0, 6.0),
                )
                .mirrored()
                .with_faces(NO_BOTTOM),
                b(
                    [2.25, 12.0, -1.5],
                    [3.75, 15.0, 3.0],
                    (0.0, 0.0),
                    (2.0, 4.0, 6.0),
                )
                .with_faces(NO_BOTTOM),
            ]),
            // The lower jaw, hinged at the back of the mouth, a little open.
            HeadPart {
                boxes: vec![b(
                    [-4.5, 0.0, 6.0],
                    [4.5, 3.0, 18.0],
                    (176.0, 65.0),
                    (12.0, 4.0, 16.0),
                )],
                pivot: Vec3::new(0.0, 3.0, 6.0),
                x_rot: 0.2f32.to_degrees(),
                z_rot: 0.0,
            },
        ],
    }
}

/// A head's texture size in model texels for a `w` × `h` image: the kind's width, the
/// height in proportion.
pub(crate) fn head_texture_size(kind: HeadKind, w: u32, h: u32) -> Vec2 {
    let tw = kind.texture_width();
    Vec2::new(tw, tw * h as f32 / w.max(1) as f32)
}

/// A floor head's faces in block units, the face towards +Z (south), with their texels:
/// how head items are drawn.
pub(crate) fn head_faces(kind: HeadKind) -> Vec<([Vec3; 4], [Vec2; 4])> {
    let mut out = Vec::new();
    for part in head_parts(kind) {
        for bx in &part.boxes {
            for (corners, texels) in bx.faces() {
                let corners = corners.map(|c| part.place(c) / 16.0 + Vec3::new(0.5, 0.0, 0.5));
                out.push((corners, texels));
            }
        }
    }
    out
}

/// The head model at its block: on the floor turned by `rotation` (0 faces north), on a
/// wall against the block behind it, a quarter block up.
fn head(
    sink: &mut Sink<'_>,
    base: Vec3,
    kind: HeadKind,
    wall: bool,
    deg: f32,
    rect: &PackedImage,
    tex_size: Vec2,
) {
    let lift = if wall {
        Vec3::new(0.0, 4.0, -4.0)
    } else {
        Vec3::ZERO
    };
    for part in head_parts(kind) {
        for bx in &part.boxes {
            cuboid(sink, rect, tex_size, bx, |c| {
                let q = (part.place(c) + lift) / 16.0 + Vec3::new(0.5, 0.0, 0.5);
                base + rotate_y(q, deg, Vec2::splat(0.5))
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pot_sides_follow_their_sherds() {
        assert_eq!(
            pot_pattern("minecraft:heart_pottery_sherd").as_deref(),
            Some("minecraft:entity/decorated_pot/heart_pottery_pattern")
        );
        assert_eq!(
            pot_pattern("mod:odd_pottery_sherd").as_deref(),
            Some("mod:entity/decorated_pot/odd_pottery_pattern")
        );
        assert_eq!(pot_pattern("minecraft:brick"), None);
        assert_eq!(pot_pattern(""), None);
    }

    #[test]
    fn pot_matches_the_game_s_model() {
        // Turned 0: the front to the south (+Z), the left side to the west.
        let faces = pot_faces(0.0);
        // Neck and lip boxes, top and bottom (both faces) and four one-faced sides.
        assert_eq!(faces.len(), 12 + 4 + 4);
        let normal = |c: &[Vec3; 4]| (c[1] - c[0]).cross(c[2] - c[0]).normalize();
        for (tex, out) in [
            (1, Vec3::NEG_Z),
            (2, Vec3::NEG_X),
            (3, Vec3::X),
            (4, Vec3::Z),
        ] {
            let side: Vec<_> = faces.iter().filter(|f| f.0 == tex).collect();
            assert_eq!(side.len(), 1);
            let n = normal(&side[0].2);
            assert!(n.distance(out) < 1e-4, "side {tex}: {n}");
            // The body's side is 14 px wide and 16 high, 1 px in from the block's edge.
            let c = side[0].2;
            let centre = (c[0] + c[2]) / 2.0;
            assert!(
                centre.distance(Vec3::splat(0.5) + out * 7.0 / 16.0) < 1e-4,
                "{centre}"
            );
        }
        // Up to the lip's top: the 8×3×8 lip (shrunk 0.1 px) over the narrow neck.
        let top = faces
            .iter()
            .flat_map(|f| f.2)
            .map(|p| p.y)
            .fold(f32::MIN, f32::max);
        assert!((top - 19.9 / 16.0).abs() < 1e-4, "{top}");
        // Turning moves the front clockwise: 90° puts it to the west.
        let turned = pot_faces(90.0);
        let front = turned.iter().find(|f| f.0 == 4).unwrap();
        assert!(normal(&front.2).distance(Vec3::NEG_X) < 1e-4);
    }

    #[test]
    fn head_kinds_by_block_id() {
        assert_eq!(
            HeadKind::of("minecraft:skeleton_wall_skull"),
            Some((HeadKind::Skeleton, true))
        );
        assert_eq!(
            HeadKind::of("minecraft:wither_skeleton_skull"),
            Some((HeadKind::WitherSkeleton, false))
        );
        assert_eq!(
            HeadKind::of("minecraft:player_wall_head"),
            Some((HeadKind::Player, true))
        );
        assert_eq!(HeadKind::of("minecraft:piston_head"), None);
        assert_eq!(HeadKind::Dragon.texture_width(), 256.0);
    }

    #[test]
    fn sign_kinds_by_block_id() {
        assert_eq!(SignKind::of("minecraft:oak_sign"), Some(SignKind::Standing));
        assert_eq!(
            SignKind::of("minecraft:oak_wall_sign"),
            Some(SignKind::Wall)
        );
        assert_eq!(
            SignKind::of("minecraft:pale_oak_hanging_sign"),
            Some(SignKind::Hanging)
        );
        assert_eq!(
            SignKind::of("minecraft:pale_oak_wall_hanging_sign"),
            Some(SignKind::WallHanging)
        );
        assert_eq!(SignKind::of("minecraft:stone"), None);
        assert_eq!(
            banner_kind("minecraft:light_gray_wall_banner"),
            Some((true, DyeColor::LightGray))
        );
        assert_eq!(
            banner_kind("minecraft:red_banner"),
            Some((false, DyeColor::Red))
        );
        assert_eq!(banner_kind("minecraft:banner"), None);
        assert_eq!(banner_kind("minecraft:oak_sign"), None);
    }

    #[test]
    fn turns_follow_the_block_models() {
        let s = |k: &str, v: &str| aktis_world::BlockState::new("x").with(k, v);
        assert_eq!(turn(&s("rotation", "4"), false), 90.0);
        assert_eq!(turn(&s("facing", "west"), true), 90.0);
        assert_eq!(turn(&s("facing", "south"), true), 0.0);
        // A quarter turn clockwise from above takes south to west.
        let p = rotate_y(Vec3::new(8.0, 0.0, 16.0), 90.0, Vec2::splat(8.0));
        assert!((p - Vec3::new(0.0, 0.0, 8.0)).length() < 1e-5);
    }

    #[test]
    fn banner_boxes_match_the_game_s_proportions() {
        let standing = banner_boxes(false);
        let (pole, cloth, bar) = (&standing[0], &standing[1], &standing[2]);
        assert!((pole.max.y - 1.75).abs() < 1e-5);
        assert!((bar.min.y - 1.75).abs() < 1e-5 && (bar.max.y - 1.833_333).abs() < 1e-5);
        assert!((cloth.min.y - 1.0 / 6.0).abs() < 1e-5);
        assert!((cloth.max.y - bar.max.y).abs() < 1e-5);
        assert!((cloth.max.x - cloth.min.x - 20.0 / 24.0).abs() < 1e-5);
        // The cloth hangs in front of the pole.
        assert!((cloth.min.z - pole.max.z).abs() < 1e-5);
        let wall = banner_boxes(true);
        assert_eq!(wall.len(), 2);
        assert!((wall[0].min.y + 0.8125).abs() < 1e-5);
        assert!(wall[1].min.z > 0.0 && wall[1].min.z < 0.05);
    }
}
