//! Meshing block entities (M16): what the game draws in code for blocks whose look depends
//! on their NBT. Done: sign text (task 2; the boards are ordinary block models in 26.x) and
//! banners (task 3). Their pictures are made on the CPU and packed into the shared texture
//! array (ADR 0034); their geometry is Aktis's own (ADR 0035).
//!
//! Placement and conventions: `docs/subsystems/render-core.md` → "Block entities".

use std::collections::HashMap;

use aktis_assets::{
    AssetStack, BASE_PATTERN, DyeColor, Font, PackedImage, RgbaImage, banner_base,
    banner_pattern_texture, compose_banner, read_image,
};
use aktis_world::{BannerLayer, BlockEntityKind, BlockGrid, SignText};
use glam::{IVec3, Vec2, Vec3};

use super::entity::{Sink, uv_rect};
use super::text::{
    HANGING_LAYOUT, SIGN_LAYOUT, TEXT_MARGIN, TextLayout, draw_sign_text, supersampling,
    text_image_size,
};
use super::{MeshAssets, WorldMesh};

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
}

/// [`BlockEntityAssets`] before the texture array exists: indices into `images`.
#[derive(Debug, Default)]
pub(crate) struct PreparedBlockEntities {
    pub(crate) images: Vec<RgbaImage>,
    signs: Vec<(IVec3, [Option<usize>; 2])>,
    banners: Vec<(IVec3, usize)>,
}

impl PreparedBlockEntities {
    /// Draws the sign texts and composes the banners of `grid`'s block entities.
    pub(crate) fn prepare(stack: &AssetStack, grid: &BlockGrid) -> Self {
        let mut out = Self::default();
        out.prepare_signs(stack, grid);
        out.prepare_banners(stack, grid);
        out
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
        let font = match Font::load(stack, &Font::default_id()) {
            Ok(f) => f,
            Err(e) => {
                log::warn!("font minecraft:default: {e}; sign text is not drawn");
                return;
            }
        };
        let sides: Vec<&SignText> = signs
            .iter()
            .flat_map(|(_, _, s)| [&s.front, &s.back])
            .collect();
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
        }
    }
}

/// What [`mesh_block_entities`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BlockEntityMeshStats {
    /// Block entities that produced geometry.
    pub drawn: usize,
    /// Kept block entities with nothing to draw yet (heads, pots, …; signs without text;
    /// a block entity whose block isn't of its kind).
    pub skipped: usize,
    /// Quads added.
    pub quads: usize,
}

/// Adds the quads of `grid`'s block entities to `mesh` (new sections are created where
/// needed). `assets` must come from [`MeshAssets::build_for_grid`] with the same grid; block
/// entities it has no pictures for are skipped.
pub fn mesh_block_entities(
    grid: &BlockGrid,
    assets: &MeshAssets,
    mesh: &mut WorldMesh,
) -> BlockEntityMeshStats {
    let mut sink = Sink::new(assets, mesh.origin);
    let mut stats = BlockEntityMeshStats::default();
    let be = &assets.block_entities;
    for e in grid.block_entities() {
        let before = sink.quads;
        let state = grid.state(e.pos);
        sink.owner = Some((e.pos, grid.get(e.pos)));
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
            BlockEntityKind::Skull(_) | BlockEntityKind::DecoratedPot(_) => {}
        }
        if sink.quads > before {
            stats.drawn += 1;
        } else {
            stats.skipped += 1;
        }
    }
    sink.owner = None;
    stats.quads = sink.quads;
    sink.merge_into(mesh);
    if grid.block_entity_count() > 0 {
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

/// A box of the banner model (block units, front facing +Z) and where it sits in the
/// 64×64 banner texture: texture corner `(u, v)` and size `w`, `h`, `d` in texels.
struct BannerBox {
    min: Vec3,
    max: Vec3,
    tex: (f32, f32),
    size: (f32, f32, f32),
}

/// The banner's boxes. Proportions from the game's model: a 20×40×1 cloth, a 2×42×2 pole
/// and a 20×2×2 bar in model pixels, drawn at 2/3 scale (1/24 block per model pixel).
fn banner_boxes(wall: bool) -> Vec<BannerBox> {
    let m = 1.0 / 24.0;
    let cloth = |y0: f32, y1: f32, z0: f32| BannerBox {
        min: Vec3::new(0.5 - 10.0 * m, y0, z0),
        max: Vec3::new(0.5 + 10.0 * m, y1, z0 + m),
        tex: (0.0, 0.0),
        size: (20.0, 40.0, 1.0),
    };
    let bar = |y0: f32, z: f32| BannerBox {
        min: Vec3::new(0.5 - 10.0 * m, y0, z - m),
        max: Vec3::new(0.5 + 10.0 * m, y0 + 2.0 * m, z + m),
        tex: (0.0, 42.0),
        size: (20.0, 2.0, 2.0),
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
            BannerBox {
                min: Vec3::new(0.5 - m, 0.0, 0.5 - m),
                max: Vec3::new(0.5 + m, 42.0 * m, 0.5 + m),
                tex: (44.0, 0.0),
                size: (2.0, 42.0, 2.0),
            },
            cloth(4.0 * m, 44.0 * m, 0.5 + m),
            bar(42.0 * m, 0.5),
        ]
    }
}

/// Every face of the banner model, with the composed texture.
fn banner(sink: &mut Sink<'_>, base: Vec3, wall: bool, deg: f32, rect: &PackedImage) {
    let alpha = sink.assets.textures().alpha(rect.layer);
    let to_uv = |u: f32, v: f32| {
        Vec2::new(
            rect.uv[0] + u / 64.0 * (rect.uv[2] - rect.uv[0]),
            rect.uv[1] + v / 64.0 * (rect.uv[3] - rect.uv[1]),
        )
    };
    for bx in banner_boxes(wall) {
        let (a, b) = (bx.min, bx.max);
        let (u, v) = bx.tex;
        let (w, h, d) = bx.size;
        let p = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
        // Corners top-left, bottom-left, bottom-right, top-right seen from outside, and the
        // texel rectangle (box unwrap: −X, front, +X, back side by side under top, bottom).
        let faces: [([Vec3; 4], [f32; 4]); 6] = [
            (
                [
                    p(a.x, b.y, b.z),
                    p(a.x, a.y, b.z),
                    p(b.x, a.y, b.z),
                    p(b.x, b.y, b.z),
                ],
                [u + d, v + d, u + d + w, v + d + h],
            ),
            (
                [
                    p(b.x, b.y, a.z),
                    p(b.x, a.y, a.z),
                    p(a.x, a.y, a.z),
                    p(a.x, b.y, a.z),
                ],
                [u + 2.0 * d + w, v + d, u + 2.0 * d + 2.0 * w, v + d + h],
            ),
            (
                [
                    p(b.x, b.y, b.z),
                    p(b.x, a.y, b.z),
                    p(b.x, a.y, a.z),
                    p(b.x, b.y, a.z),
                ],
                [u + d + w, v + d, u + 2.0 * d + w, v + d + h],
            ),
            (
                [
                    p(a.x, b.y, a.z),
                    p(a.x, a.y, a.z),
                    p(a.x, a.y, b.z),
                    p(a.x, b.y, b.z),
                ],
                [u, v + d, u + d, v + d + h],
            ),
            (
                [
                    p(a.x, b.y, a.z),
                    p(a.x, b.y, b.z),
                    p(b.x, b.y, b.z),
                    p(b.x, b.y, a.z),
                ],
                [u + d, v, u + d + w, v + d],
            ),
            (
                [
                    p(a.x, a.y, b.z),
                    p(a.x, a.y, a.z),
                    p(b.x, a.y, a.z),
                    p(b.x, a.y, b.z),
                ],
                [u + d + w, v, u + d + 2.0 * w, v + d],
            ),
        ];
        for (corners, t) in faces {
            let p = corners.map(|c| base + rotate_y(c, deg, Vec2::splat(0.5)));
            let uv = [
                to_uv(t[0], t[1]),
                to_uv(t[0], t[3]),
                to_uv(t[2], t[3]),
                to_uv(t[2], t[1]),
            ];
            sink.quad(p, uv, rect.layer, alpha, [255; 3], true, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
