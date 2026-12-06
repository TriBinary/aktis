//! Mobs, armor stands and players (M17 tasks 1–3): the game's entity models as Aktis's own
//! box tables (ADR 0035), textured from the user's jar (or a player's skin) and placed like
//! the game's living-entity renderer. Worn armour comes from the equipment assets, held and
//! head-slot items from their item models.
//!
//! Model space is the game's: pixels, y down, the front towards −Z, the feet at y 24. A part
//! is moved to its offset and turned Z · Y · X (radians); boxes are given as the game gives
//! them (corner, size, growth, texel offset). See `docs/subsystems/render-core.md` →
//! "Mobs, armor stands and players" for every table and transform.

use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, PI};

use aktis_assets::{
    ArmorSlot, DisplayContext, DyeColor, EquipmentAsset, PackedImage, ResourceLocation, RgbaImage,
    SkinOwner, Skins, armor_asset, default_skin, read_image,
};
use aktis_world::{
    ArmorStand, BlockState, Entity, EntityKind, Equipment, ItemStack, Mob, MobKind, PlayerData,
    Pose,
};
use glam::{Mat4, Vec2, Vec3};

use super::assets::EntryBuilder;
use super::cuboid::Cuboid;
use super::entity::{EntityAssets, Sink};

/// The game's living-entity lift: model y 24 (the feet) lands on the entity position.
const LIFT: f32 = 1.501;
/// The squid's lift: its renderer moves it 0.5 up and 1.2 down on top.
const SQUID_LIFT: f32 = 0.801;
/// Players are drawn at 15/16 size.
const PLAYER_SCALE: f32 = 0.9375;

/// One box of a model part.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ModelBox {
    from: Vec3,
    size: Vec3,
    grow: f32,
    tex: (f32, f32),
    mirror: bool,
}

/// A box at `from` of `size` with its texture at `tex`.
fn bx(from: [f32; 3], size: [f32; 3], tex: (f32, f32)) -> ModelBox {
    ModelBox {
        from: Vec3::from(from),
        size: Vec3::from(size),
        grow: 0.0,
        tex,
        mirror: false,
    }
}

impl ModelBox {
    fn grow(self, grow: f32) -> Self {
        Self { grow, ..self }
    }

    fn mirror(self) -> Self {
        Self {
            mirror: true,
            ..self
        }
    }

    /// The box's faces in model space: corners counter-clockwise from outside, texels.
    fn faces(&self) -> Vec<([Vec3; 4], [Vec2; 4])> {
        let mut c = Cuboid::model(self.from, self.size, self.grow, self.tex);
        if self.mirror {
            c = c.mirrored();
        }
        // `Cuboid` space is model space half-turned about X (a rotation, so the winding
        // stays): turn the corners back.
        c.faces()
            .into_iter()
            .map(|(p, t)| (p.map(|v| Vec3::new(v.x, -v.y, -v.z)), t))
            .collect()
    }
}

/// A model part: boxes and child parts, moved to `offset` and turned by `rot`.
#[derive(Debug, Clone)]
pub(crate) struct Part {
    offset: Vec3,
    rot: Vec3,
    boxes: Vec<ModelBox>,
    children: Vec<Part>,
}

/// A part at `offset` (model px) with `boxes`.
fn part(offset: [f32; 3], boxes: Vec<ModelBox>) -> Part {
    Part {
        offset: Vec3::from(offset),
        rot: Vec3::ZERO,
        boxes,
        children: Vec::new(),
    }
}

impl Part {
    fn turned(self, rot: Vec3) -> Self {
        Self { rot, ..self }
    }

    /// Part space → parent space.
    fn matrix(&self) -> Mat4 {
        Mat4::from_translation(self.offset)
            * Mat4::from_rotation_z(self.rot.z)
            * Mat4::from_rotation_y(self.rot.y)
            * Mat4::from_rotation_x(self.rot.x)
    }
}

/// Degrees to radians, per axis.
fn rad(deg: Vec3) -> Vec3 {
    deg * (PI / 180.0)
}

/// Model px → mesh space for an entity at `base` (mesh-relative) turned by `yaw`, drawn at
/// `scale`, lifted by `lift` blocks: the game's `scale(-1, -1, 1)`, lift and turn
/// `180° − yaw`, written as a half turn about X (y down → up, −Z front → +Z) and `−yaw`.
pub(crate) fn model_root(base: Vec3, yaw: f32, scale: f32, lift: f32) -> Mat4 {
    Mat4::from_translation(base)
        * Mat4::from_rotation_y(-yaw.to_radians())
        * Mat4::from_scale(Vec3::splat(scale))
        * Mat4::from_translation(Vec3::new(0.0, lift, 0.0))
        * Mat4::from_scale(Vec3::new(1.0, -1.0, -1.0) / 16.0)
}

/// A texture placed in the texture array: where, and the size the model's texels map to.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Tex {
    rect: PackedImage,
    /// Texture size in model texels (64 × 64, 64 × 32, …).
    size: Vec2,
}

impl Tex {
    fn uv(&self, t: Vec2) -> Vec2 {
        let r = &self.rect;
        Vec2::new(
            r.uv[0] + t.x / self.size.x * (r.uv[2] - r.uv[0]),
            r.uv[1] + t.y / self.size.y * (r.uv[3] - r.uv[1]),
        )
    }
}

/// How a draw looks: texture, tint, shading.
#[derive(Debug, Clone, Copy)]
struct Look {
    tex: Tex,
    tint: [u8; 3],
    shaded: bool,
}

/// Draws `parts` (and their children) under `m` (model px → mesh).
fn draw_parts(sink: &mut Sink<'_>, m: Mat4, parts: &[Part], look: Look) {
    for p in parts {
        let pm = m * p.matrix();
        let alpha = sink.assets.textures().alpha(look.tex.rect.layer);
        for b in &p.boxes {
            for (corners, texels) in b.faces() {
                sink.quad(
                    corners.map(|c| pm.transform_point3(c)),
                    texels.map(|t| look.tex.uv(t)),
                    look.tex.rect.layer,
                    alpha,
                    look.tint,
                    look.shaded,
                    0,
                );
            }
        }
        draw_parts(sink, pm, &p.children, look);
    }
}

// ---------------------------------------------------------------------------------------
// Model tables.

/// The four legs of a quadruped: `h` px long, texture at (0, 16), at `(x, z)` pairs, hips
/// at height `y`.
fn legs(h: f32, y: f32, at: [(f32, f32); 4], grow: f32) -> Vec<Part> {
    at.iter()
        .map(|&(x, z)| {
            part(
                [x, y, z],
                vec![bx([-2.0, 0.0, -2.0], [4.0, h, 4.0], (0.0, 16.0)).grow(grow)],
            )
        })
        .collect()
}

/// A cow's look (1.21.5+ variants; `legacy` for 64 × 32 textures from before them).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CowLook {
    Temperate,
    Cold,
    Warm,
    Legacy,
}

/// Cow and mooshroom: head parts first (`head` count), then body and legs.
fn cow_model(look: CowLook, head_rot: Vec3) -> (Vec<Part>, usize) {
    let mut head = vec![bx([-4.0, -4.0, -6.0], [8.0, 8.0, 6.0], (0.0, 0.0))];
    let mut head_children = Vec::new();
    let horns = [
        bx([-5.0, -5.0, -4.0], [1.0, 3.0, 1.0], (22.0, 0.0)),
        bx([4.0, -5.0, -4.0], [1.0, 3.0, 1.0], (22.0, 0.0)).mirror(),
    ];
    let muzzle = |u: f32| bx([-3.0, 1.0, -7.0], [6.0, 3.0, 1.0], (u, 33.0));
    match look {
        CowLook::Legacy => head.extend(horns),
        CowLook::Temperate => {
            head.extend(horns);
            head.push(muzzle(1.0));
        }
        CowLook::Cold => {
            head.push(muzzle(9.0));
            // Long horns, each a 2 × 6 × 2 box laid forward.
            for (x, v) in [(6.0, 32.0), (-4.0, 40.0)] {
                head_children.push(
                    part(
                        [x, -2.0, -2.0],
                        vec![bx([-2.0, -6.0, 0.0], [2.0, 6.0, 2.0], (0.0, v))],
                    )
                    .turned(Vec3::new(FRAC_PI_2, 0.0, 0.0)),
                );
            }
        }
        CowLook::Warm => {
            head.push(muzzle(1.0));
            head.extend([
                bx([4.0, -3.0, -5.0], [4.0, 2.0, 2.0], (27.0, 0.0)).mirror(),
                bx([6.0, -5.0, -5.0], [2.0, 2.0, 2.0], (39.0, 0.0)).mirror(),
                bx([-8.0, -3.0, -5.0], [4.0, 2.0, 2.0], (27.0, 0.0)),
                bx([-8.0, -5.0, -5.0], [2.0, 2.0, 2.0], (39.0, 0.0)),
            ]);
        }
    }
    let mut head = part([0.0, 4.0, -8.0], head).turned(head_rot);
    head.children = head_children;
    let mut body = vec![
        bx([-6.0, -10.0, -7.0], [12.0, 18.0, 10.0], (18.0, 4.0)),
        bx([-2.0, 2.0, -8.0], [4.0, 6.0, 1.0], (52.0, 0.0)),
    ];
    if look == CowLook::Cold {
        body.push(bx([-6.0, -10.0, -7.0], [12.0, 18.0, 10.0], (20.0, 32.0)).grow(0.5));
    }
    let mut parts = vec![
        head,
        part([0.0, 5.0, 2.0], body).turned(Vec3::X * FRAC_PI_2),
    ];
    parts.extend(legs(
        12.0,
        12.0,
        [(-4.0, 7.0), (4.0, 7.0), (-4.0, -6.0), (4.0, -6.0)],
        0.0,
    ));
    (parts, 1)
}

/// Pig; `cold` adds the cold pig's fur layer over the body.
fn pig_model(cold: bool, head_rot: Vec3) -> (Vec<Part>, usize) {
    let head = part(
        [0.0, 12.0, -6.0],
        vec![
            bx([-4.0, -4.0, -8.0], [8.0, 8.0, 8.0], (0.0, 0.0)),
            bx([-2.0, 0.0, -9.0], [4.0, 3.0, 1.0], (16.0, 16.0)),
        ],
    )
    .turned(head_rot);
    let mut body = vec![bx([-5.0, -10.0, -7.0], [10.0, 16.0, 8.0], (28.0, 8.0))];
    if cold {
        body.push(bx([-5.0, -10.0, -7.0], [10.0, 16.0, 8.0], (28.0, 32.0)).grow(0.25));
    }
    let mut parts = vec![
        head,
        part([0.0, 11.0, 2.0], body).turned(Vec3::X * FRAC_PI_2),
    ];
    parts.extend(legs(
        6.0,
        18.0,
        [(-3.0, 7.0), (3.0, 7.0), (-3.0, -5.0), (3.0, -5.0)],
        0.0,
    ));
    (parts, 1)
}

/// Chicken; `comb` adds the cold chicken's comb.
fn chicken_model(comb: bool, head_rot: Vec3) -> (Vec<Part>, usize) {
    let mut head = vec![
        bx([-2.0, -6.0, -2.0], [4.0, 6.0, 3.0], (0.0, 0.0)),
        bx([-2.0, -4.0, -4.0], [4.0, 2.0, 2.0], (14.0, 0.0)),
        bx([-1.0, -2.0, -3.0], [2.0, 2.0, 2.0], (14.0, 4.0)),
    ];
    if comb {
        head.push(bx([-3.0, -7.0, -2.0], [6.0, 3.0, 4.0], (44.0, 0.0)));
    }
    let leg = |x: f32| {
        part(
            [x, 19.0, 1.0],
            vec![bx([-1.0, 0.0, -3.0], [3.0, 5.0, 3.0], (26.0, 0.0))],
        )
    };
    let parts = vec![
        part([0.0, 15.0, -4.0], head).turned(head_rot),
        part(
            [0.0, 16.0, 0.0],
            vec![bx([-3.0, -4.0, -3.0], [6.0, 8.0, 6.0], (0.0, 9.0))],
        )
        .turned(Vec3::X * FRAC_PI_2),
        leg(-2.0),
        leg(1.0),
        part(
            [-4.0, 13.0, 0.0],
            vec![bx([0.0, 0.0, -3.0], [1.0, 4.0, 6.0], (24.0, 13.0))],
        ),
        part(
            [4.0, 13.0, 0.0],
            vec![bx([-1.0, 0.0, -3.0], [1.0, 4.0, 6.0], (24.0, 13.0))],
        ),
    ];
    (parts, 1)
}

/// Sheep: the body (`wool` false) or its wool coat (`wool` true).
fn sheep_model(wool: bool, head_rot: Vec3) -> (Vec<Part>, usize) {
    let (head, body, leg_h, g) = if wool {
        (
            bx([-3.0, -4.0, -4.0], [6.0, 6.0, 6.0], (0.0, 0.0)).grow(0.6),
            bx([-4.0, -10.0, -7.0], [8.0, 16.0, 6.0], (28.0, 8.0)).grow(1.75),
            6.0,
            0.5,
        )
    } else {
        (
            bx([-3.0, -4.0, -6.0], [6.0, 6.0, 8.0], (0.0, 0.0)),
            bx([-4.0, -10.0, -7.0], [8.0, 16.0, 6.0], (28.0, 8.0)),
            12.0,
            0.0,
        )
    };
    let mut parts = vec![
        part([0.0, 6.0, -8.0], vec![head]).turned(head_rot),
        part([0.0, 5.0, 2.0], vec![body]).turned(Vec3::X * FRAC_PI_2),
    ];
    parts.extend(legs(
        leg_h,
        12.0,
        [(-3.0, 7.0), (3.0, 7.0), (-3.0, -5.0), (3.0, -5.0)],
        g,
    ));
    (parts, 1)
}

/// Squid and glow squid: the body and eight tentacles in a ring, hanging straight.
fn squid_model() -> Vec<Part> {
    let mut parts = vec![part(
        [0.0, 8.0, 0.0],
        vec![bx([-6.0, -8.0, -6.0], [12.0, 16.0, 12.0], (0.0, 0.0))],
    )];
    for i in 0..8 {
        let a = i as f32 * PI * 2.0 / 8.0;
        parts.push(
            part(
                [a.cos() * 5.0, 15.0, a.sin() * 5.0],
                vec![bx([-1.0, 0.0, -1.0], [2.0, 18.0, 2.0], (48.0, 0.0))],
            )
            .turned(Vec3::new(0.0, -a + FRAC_PI_2, 0.0)),
        );
    }
    parts
}

/// The armor stand's own parts (64 × 64 texture), posed; `arms` and `base` pick the
/// optional parts; `yaw` keeps the base plate square to the world, as the game does.
fn armor_stand_model(pose: &Pose, arms: bool, base: bool, yaw: f32) -> Vec<Part> {
    let mut parts = vec![
        part(
            [0.0, 1.0, 0.0],
            vec![bx([-1.0, -7.0, -1.0], [2.0, 7.0, 2.0], (0.0, 0.0))],
        )
        .turned(rad(pose.head)),
        part(
            [0.0, 0.0, 0.0],
            vec![
                bx([-6.0, 0.0, -1.5], [12.0, 3.0, 3.0], (0.0, 26.0)),
                bx([-3.0, 3.0, -1.0], [2.0, 7.0, 2.0], (16.0, 0.0)),
                bx([1.0, 3.0, -1.0], [2.0, 7.0, 2.0], (48.0, 16.0)),
                bx([-4.0, 10.0, -1.0], [8.0, 2.0, 2.0], (0.0, 48.0)),
            ],
        )
        .turned(rad(pose.body)),
        part(
            [-1.9, 12.0, 0.0],
            vec![bx([-1.0, 0.0, -1.0], [2.0, 11.0, 2.0], (8.0, 0.0))],
        )
        .turned(rad(pose.right_leg)),
        part(
            [1.9, 12.0, 0.0],
            vec![bx([-1.0, 0.0, -1.0], [2.0, 11.0, 2.0], (40.0, 16.0)).mirror()],
        )
        .turned(rad(pose.left_leg)),
    ];
    if arms {
        parts.extend(stand_arms(pose));
    }
    if base {
        parts.push(
            part(
                [0.0, 12.0, 0.0],
                vec![bx([-6.0, 11.0, -6.0], [12.0, 1.0, 12.0], (0.0, 32.0))],
            )
            .turned(Vec3::new(0.0, -yaw.to_radians(), 0.0)),
        );
    }
    parts
}

/// The armor stand's arms: right, left.
fn stand_arms(pose: &Pose) -> [Part; 2] {
    [
        part(
            [-5.0, 2.0, 0.0],
            vec![bx([-2.0, -2.0, -1.0], [2.0, 12.0, 2.0], (24.0, 0.0))],
        )
        .turned(rad(pose.right_arm)),
        part(
            [5.0, 2.0, 0.0],
            vec![bx([0.0, -2.0, -1.0], [2.0, 12.0, 2.0], (32.0, 16.0)).mirror()],
        )
        .turned(rad(pose.left_arm)),
    ]
}

/// Where a humanoid's parts hang (model px): the armor stand moves its head and legs.
#[derive(Debug, Clone, Copy)]
struct Joints {
    head: Vec3,
    leg_y: f32,
}

const PLAYER_JOINTS: Joints = Joints {
    head: Vec3::ZERO,
    leg_y: 12.0,
};
const STAND_JOINTS: Joints = Joints {
    head: Vec3::new(0.0, 1.0, 0.0),
    leg_y: 11.0,
};

/// Which parts of a humanoid model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Humanoid {
    Head,
    Body,
    RightArm,
    LeftArm,
    RightLeg,
    LeftLeg,
}

impl Humanoid {
    fn angles(self, pose: &Pose) -> Vec3 {
        rad(match self {
            Self::Head => pose.head,
            Self::Body => pose.body,
            Self::RightArm => pose.right_arm,
            Self::LeftArm => pose.left_arm,
            Self::RightLeg => pose.right_leg,
            Self::LeftLeg => pose.left_leg,
        })
    }

    /// The part's joint.
    fn offset(self, j: Joints, slim: bool) -> Vec3 {
        let arm_y = if slim { 2.5 } else { 2.0 };
        match self {
            Self::Head => j.head,
            Self::Body => Vec3::ZERO,
            Self::RightArm => Vec3::new(-5.0, arm_y, 0.0),
            Self::LeftArm => Vec3::new(5.0, arm_y, 0.0),
            Self::RightLeg => Vec3::new(-1.9, j.leg_y, 0.0),
            Self::LeftLeg => Vec3::new(1.9, j.leg_y, 0.0),
        }
    }
}

/// The armour model's boxes for `slot` at growth `g` (64 × 32 armour texture), per part.
fn armor_parts(slot: ArmorSlot) -> Vec<(Humanoid, Vec<ModelBox>)> {
    let g = if slot == ArmorSlot::Legs { 0.5 } else { 1.0 };
    let arm = |x: f32, mirror: bool| {
        let b = bx([x, -2.0, -2.0], [4.0, 12.0, 4.0], (40.0, 16.0)).grow(g);
        if mirror { b.mirror() } else { b }
    };
    let leg = |mirror: bool| {
        let b = bx([-2.0, 0.0, -2.0], [4.0, 12.0, 4.0], (0.0, 16.0)).grow(g);
        if mirror { b.mirror() } else { b }
    };
    let body = bx([-4.0, 0.0, -2.0], [8.0, 12.0, 4.0], (16.0, 16.0)).grow(g);
    match slot {
        ArmorSlot::Head => vec![(
            Humanoid::Head,
            vec![
                bx([-4.0, -8.0, -4.0], [8.0, 8.0, 8.0], (0.0, 0.0)).grow(g),
                bx([-4.0, -8.0, -4.0], [8.0, 8.0, 8.0], (32.0, 0.0)).grow(g + 0.5),
            ],
        )],
        ArmorSlot::Chest => vec![
            (Humanoid::Body, vec![body]),
            (Humanoid::RightArm, vec![arm(-3.0, false)]),
            (Humanoid::LeftArm, vec![arm(-1.0, true)]),
        ],
        ArmorSlot::Legs => vec![
            (Humanoid::Body, vec![body]),
            (Humanoid::RightLeg, vec![leg(false)]),
            (Humanoid::LeftLeg, vec![leg(true)]),
        ],
        ArmorSlot::Feet => vec![
            (Humanoid::RightLeg, vec![leg(false)]),
            (Humanoid::LeftLeg, vec![leg(true)]),
        ],
    }
}

/// A player's skin parts, per part: `slim` arms; `legacy` for 64 × 32 skins (left limbs
/// mirror the right ones, only the hat layer).
fn player_parts(slim: bool, legacy: bool) -> Vec<(Humanoid, Vec<ModelBox>)> {
    let w = if slim { 3.0 } else { 4.0 };
    let rx = if slim { -2.0 } else { -3.0 };
    let head = vec![
        bx([-4.0, -8.0, -4.0], [8.0, 8.0, 8.0], (0.0, 0.0)),
        bx([-4.0, -8.0, -4.0], [8.0, 8.0, 8.0], (32.0, 0.0)).grow(0.5),
    ];
    let body = bx([-4.0, 0.0, -2.0], [8.0, 12.0, 4.0], (16.0, 16.0));
    let right_arm = bx([rx, -2.0, -2.0], [w, 12.0, 4.0], (40.0, 16.0));
    let right_leg = bx([-2.0, 0.0, -2.0], [4.0, 12.0, 4.0], (0.0, 16.0));
    if legacy {
        return vec![
            (Humanoid::Head, head),
            (Humanoid::Body, vec![body]),
            (Humanoid::RightArm, vec![right_arm]),
            (
                Humanoid::LeftArm,
                vec![bx([-1.0, -2.0, -2.0], [w, 12.0, 4.0], (40.0, 16.0)).mirror()],
            ),
            (Humanoid::RightLeg, vec![right_leg]),
            (Humanoid::LeftLeg, vec![right_leg.mirror()]),
        ];
    }
    let left_arm = |tex| bx([-1.0, -2.0, -2.0], [w, 12.0, 4.0], tex);
    let leg = |tex| bx([-2.0, 0.0, -2.0], [4.0, 12.0, 4.0], tex);
    vec![
        (Humanoid::Head, head),
        (
            Humanoid::Body,
            vec![
                body,
                bx([-4.0, 0.0, -2.0], [8.0, 12.0, 4.0], (16.0, 32.0)).grow(0.25),
            ],
        ),
        (
            Humanoid::RightArm,
            vec![
                right_arm,
                bx([rx, -2.0, -2.0], [w, 12.0, 4.0], (40.0, 32.0)).grow(0.25),
            ],
        ),
        (
            Humanoid::LeftArm,
            vec![left_arm((32.0, 48.0)), left_arm((48.0, 48.0)).grow(0.25)],
        ),
        (
            Humanoid::RightLeg,
            vec![right_leg, leg((0.0, 32.0)).grow(0.25)],
        ),
        (
            Humanoid::LeftLeg,
            vec![leg((16.0, 48.0)), leg((0.0, 48.0)).grow(0.25)],
        ),
    ]
}

/// Humanoid boxes as posed parts.
fn humanoid(
    boxes: Vec<(Humanoid, Vec<ModelBox>)>,
    pose: &Pose,
    j: Joints,
    slim: bool,
) -> Vec<Part> {
    boxes
        .into_iter()
        .map(|(h, b)| Part {
            offset: h.offset(j, slim),
            rot: h.angles(pose),
            boxes: b,
            children: Vec::new(),
        })
        .collect()
}

// ---------------------------------------------------------------------------------------
// Textures.

/// A texture request: candidate locations, the first one found wins; or a skin by hash.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum TexKey {
    Asset(Vec<String>),
    Skin(String),
}

fn asset(ids: &[&str]) -> TexKey {
    TexKey::Asset(ids.iter().map(|s| (*s).to_owned()).collect())
}

/// A variant id without its namespace (`minecraft:cold` → `cold`).
fn short(v: &str) -> &str {
    v.strip_prefix("minecraft:").unwrap_or(v)
}

/// The main texture of a mob: 26.x's place first, then the older one.
fn mob_texture(m: &Mob) -> TexKey {
    let variant = |default: &str| m.variant.as_deref().map_or(default, short).to_owned();
    let e = |s: &str| format!("minecraft:entity/{s}");
    let ids = match m.kind {
        MobKind::Cow => vec![
            e(&format!("cow/cow_{}", variant("temperate"))),
            e("cow/cow"),
        ],
        MobKind::Mooshroom => {
            let v = variant("red");
            vec![
                e(&format!("cow/mooshroom_{v}")),
                e(&format!("cow/{v}_mooshroom")),
            ]
        }
        MobKind::Pig => vec![
            e(&format!("pig/pig_{}", variant("temperate"))),
            e("pig/pig"),
        ],
        MobKind::Chicken => vec![
            e(&format!("chicken/chicken_{}", variant("temperate"))),
            e("chicken"),
        ],
        MobKind::Sheep => vec![e("sheep/sheep")],
        MobKind::Squid => vec![e("squid/squid"), e("squid")],
        MobKind::GlowSquid => vec![e("squid/glow_squid")],
    };
    TexKey::Asset(ids)
}

const SHEEP_WOOL: [&str; 2] = [
    "minecraft:entity/sheep/sheep_wool",
    "minecraft:entity/sheep/sheep_fur",
];
const SHEEP_UNDERCOAT: [&str; 1] = ["minecraft:entity/sheep/sheep_wool_undercoat"];
const ARMOR_STAND: [&str; 2] = [
    "minecraft:entity/armorstand/armorstand",
    "minecraft:entity/armorstand/wood",
];

/// A sheep's wool colour: the dye's colour × 0.75, white a light grey (the game's rule).
fn wool_rgb(color: u8) -> [u8; 3] {
    let dye = DyeColor::from_id(i64::from(color)).unwrap_or(DyeColor::White);
    if dye == DyeColor::White {
        return [0xE6; 3];
    }
    dye.texture_rgb().map(|c| (f32::from(c) * 0.75) as u8)
}

/// What one living entity needs, worked out once when the assets load.
#[derive(Debug, Clone, Default)]
struct Plan {
    /// A player's skin and whether its arms are slim.
    skin: Option<(TexKey, bool)>,
}

/// The textures, equipment and skins of the loaded mobs, armor stands and players.
#[derive(Debug, Default)]
pub(crate) struct LivingAssets {
    /// Image index in [`EntityAssets::images`] per texture (`None`: not found), until
    /// [`Self::finish`].
    loaded: HashMap<TexKey, Option<usize>>,
    textures: HashMap<TexKey, Tex>,
    /// Image sizes (width, height) by image index, until finished.
    sizes: HashMap<usize, (u32, u32)>,
    equipment: HashMap<String, Option<EquipmentAsset>>,
    plans: HashMap<PlayerKey, Plan>,
}

/// What picks a player's skin.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PlayerKey {
    id: Option<u128>,
    skin: Option<String>,
    slim: Option<bool>,
}

impl PlayerKey {
    fn of(p: &PlayerData) -> Self {
        Self {
            id: p.id,
            skin: p.skin.clone(),
            slim: p.slim,
        }
    }
}

/// Armour materials whose layers are always loaded for props (M20 task 6), as item id
/// prefixes; plus the turtle helmet.
const PROP_ARMOUR: [&str; 7] = [
    "leather",
    "chainmail",
    "iron",
    "golden",
    "diamond",
    "netherite",
    "copper",
];

/// Textures always loaded, so props (M17 task 4) can be added without new assets: the armor
/// stand and the classic and slim default skins.
const PROP_TEXTURES: [&str; 3] = [
    "minecraft:entity/player/wide/steve",
    "minecraft:entity/player/slim/alex",
    "minecraft:entity/armorstand/armorstand",
];

impl LivingAssets {
    /// Loads the textures props may need: [`PROP_TEXTURES`] (the armor stand's old name
    /// too) and every prop skin in `skins`.
    pub(crate) fn load_prop_textures(
        ea: &mut EntityAssets,
        builder: &mut EntryBuilder<'_>,
        skins: &Skins,
    ) {
        let fixed = [
            asset(&[PROP_TEXTURES[0]]),
            asset(&[PROP_TEXTURES[1]]),
            asset(&ARMOR_STAND),
        ];
        let files = skins.prop_skins().map(|k| TexKey::Skin(k.to_owned()));
        for key in fixed.into_iter().chain(files) {
            ea.living.request(builder, &mut ea.images, key, skins);
        }
        // M20 task 6: every mob prop's textures in every variant, the sheep's wool and the
        // mooshrooms' mushrooms, and every vanilla armour material's layers.
        for kind in aktis_scene::PropKind::ALL {
            let Some((mob, _)) = super::props::mob_kind(kind) else {
                continue;
            };
            let variants = kind.variants();
            let variants = if variants.is_empty() {
                &[""][..]
            } else {
                variants
            };
            for v in variants {
                let m = Mob {
                    kind: mob,
                    baby: false,
                    variant: (!v.is_empty()).then(|| format!("minecraft:{v}")),
                    color: 0,
                    sheared: false,
                    head: Vec3::ZERO,
                };
                ea.living
                    .request(builder, &mut ea.images, mob_texture(&m), skins);
                // Only where the pack has the block, so a missing one isn't reported as
                // an unknown block of the world.
                let block = mushroom(&m);
                let file = format!(
                    "assets/minecraft/blockstates/{}.json",
                    block.name.trim_start_matches("minecraft:")
                );
                if mob == MobKind::Mooshroom && builder.stack.contains(&file) {
                    ea.load_block(builder, &block);
                }
            }
        }
        for k in [asset(&SHEEP_WOOL), asset(&SHEEP_UNDERCOAT)] {
            ea.living.request(builder, &mut ea.images, k, skins);
        }
        for material in PROP_ARMOUR {
            // Copper armour is new in 1.21.9: only where the jar has it.
            if material == "copper"
                && !builder
                    .stack
                    .contains("assets/minecraft/equipment/copper.json")
            {
                continue;
            }
            let piece = |p: &str| super::props::prop_item(&format!("{material}_{p}"), None);
            let eq = Equipment {
                head: piece("helmet"),
                chest: piece("chestplate"),
                legs: piece("leggings"),
                feet: piece("boots"),
                ..Equipment::default()
            };
            Self::load_equipment(ea, builder, skins, &eq);
        }
        let turtle = Equipment {
            head: super::props::prop_item("turtle_helmet", None),
            ..Equipment::default()
        };
        Self::load_equipment(ea, builder, skins, &turtle);
    }

    /// Loads the items props hold or wear on the head (`ids`), in both hands and on the head.
    pub(crate) fn load_prop_items(
        ea: &mut EntityAssets,
        builder: &mut EntryBuilder<'_>,
        skins: &Skins,
        ids: &[String],
    ) {
        for id in ids {
            let Some(item) = super::props::prop_item(id, None) else {
                continue;
            };
            for ctx in [
                DisplayContext::ThirdPersonRightHand,
                DisplayContext::ThirdPersonLeftHand,
                DisplayContext::Head,
            ] {
                ea.load_item(builder, skins, &item, ctx);
            }
        }
    }

    /// Loads what entity `e` needs. Items held and worn as items go through
    /// `ea.load_item`.
    pub(crate) fn load(
        ea: &mut EntityAssets,
        builder: &mut EntryBuilder<'_>,
        skins: &Skins,
        e: &Entity,
    ) {
        match &e.kind {
            EntityKind::Mob(m) => {
                ea.living
                    .request(builder, &mut ea.images, mob_texture(m), skins);
                if m.kind == MobKind::Sheep {
                    for k in [asset(&SHEEP_WOOL), asset(&SHEEP_UNDERCOAT)] {
                        ea.living.request(builder, &mut ea.images, k, skins);
                    }
                }
                if m.kind == MobKind::Mooshroom && !m.baby {
                    ea.load_block(builder, &mushroom(m));
                }
            }
            EntityKind::ArmorStand(a) => {
                ea.living
                    .request(builder, &mut ea.images, asset(&ARMOR_STAND), skins);
                Self::load_equipment(ea, builder, skins, &a.equipment);
            }
            EntityKind::Player(p) => {
                let (key, slim) = player_skin(p, skins);
                ea.living
                    .request(builder, &mut ea.images, key.clone(), skins);
                ea.living.plans.insert(
                    PlayerKey::of(p),
                    Plan {
                        skin: Some((key, slim)),
                    },
                );
                Self::load_equipment(ea, builder, skins, &p.equipment);
            }
            _ => {}
        }
    }

    fn load_equipment(
        ea: &mut EntityAssets,
        builder: &mut EntryBuilder<'_>,
        skins: &Skins,
        eq: &Equipment,
    ) {
        for (slot, item) in armor_slots(eq) {
            let Some(item) = item else { continue };
            match ea.living.equipment_of(builder, item) {
                Some(asset) => {
                    let layers: Vec<String> = asset
                        .layers(slot.layer_type())
                        .iter()
                        .map(|l| l.texture.to_string())
                        .collect();
                    for t in layers {
                        ea.living
                            .request(builder, &mut ea.images, TexKey::Asset(vec![t]), skins);
                    }
                }
                None if slot == ArmorSlot::Head => {
                    ea.load_item(builder, skins, item, DisplayContext::Head);
                }
                None => {}
            }
        }
        for (item, ctx) in held(eq) {
            ea.load_item(builder, skins, item, ctx);
        }
    }

    /// The equipment asset `item` is drawn with when worn; `None` if it isn't armour.
    fn equipment_of(
        &mut self,
        builder: &EntryBuilder<'_>,
        item: &ItemStack,
    ) -> Option<&EquipmentAsset> {
        let id = armor_asset(&item.id, item.components.equipment_asset.as_deref())?;
        self.equipment
            .entry(id.clone())
            .or_insert_with(|| {
                ResourceLocation::parse(&id)
                    .map_err(|e| e.to_string())
                    .and_then(|loc| {
                        EquipmentAsset::load(builder.stack, &loc).map_err(|e| e.to_string())
                    })
                    .map_err(|e| log::warn!("equipment {id}: {e}; it is not drawn"))
                    .ok()
            })
            .as_ref()
    }

    fn request(
        &mut self,
        builder: &EntryBuilder<'_>,
        images: &mut Vec<RgbaImage>,
        key: TexKey,
        skins: &Skins,
    ) {
        if self.loaded.contains_key(&key) {
            return;
        }
        let image = match &key {
            TexKey::Skin(hash) => skins.image(hash).cloned(),
            TexKey::Asset(ids) => ids.iter().find_map(|id| {
                ResourceLocation::parse(id)
                    .ok()
                    .and_then(|loc| read_image(builder.stack, &loc).ok())
            }),
        };
        if image.is_none() {
            log::warn!("entity texture {key:?} not found; it is not drawn");
        }
        let index = image.map(|img| {
            self.sizes.insert(images.len(), (img.width, img.height));
            images.push(img);
            images.len() - 1
        });
        self.loaded.insert(key, index);
    }

    /// Where the images landed (`rects[i]` for image `i` of the entity images).
    pub(crate) fn finish(&mut self, rects: &[PackedImage]) {
        for (key, index) in self.loaded.drain() {
            let Some(i) = index else { continue };
            let (Some(rect), Some(&(w, h))) = (rects.get(i), self.sizes.get(&i)) else {
                continue;
            };
            // Model texels: 64 wide, the height in proportion (hi-res packs scale).
            let size = Vec2::new(64.0, 64.0 * h as f32 / w.max(1) as f32);
            self.textures.insert(key, Tex { rect: *rect, size });
        }
        self.sizes.clear();
    }

    fn tex(&self, key: &TexKey) -> Option<Tex> {
        self.textures.get(key).copied()
    }
}

/// The skin of a player: the one the app looked up for its UUID, else the default skin for
/// the UUID; and whether the arms are slim.
fn player_skin(p: &PlayerData, skins: &Skins) -> (TexKey, bool) {
    if let Some(key) = &p.skin
        && skins.image(key).is_some()
    {
        return (TexKey::Skin(key.clone()), p.slim.unwrap_or(false));
    }
    if p.skin.is_some() || p.slim.is_some() {
        // A prop without a usable skin file: the default skin of its arm width.
        let id = PROP_TEXTURES[usize::from(p.slim == Some(true))];
        return (asset(&[id]), p.slim == Some(true));
    }
    if let Some(t) = p.id.and_then(|id| skins.owner(&SkinOwner::Id(id)))
        && skins.image(&t.hash).is_some()
    {
        return (TexKey::Skin(t.hash.clone()), t.slim);
    }
    let id = default_skin(p.id);
    (asset(&[id]), id.contains("/slim/"))
}

/// The worn items with their slot.
fn armor_slots(eq: &Equipment) -> [(ArmorSlot, Option<&ItemStack>); 4] {
    [
        (ArmorSlot::Feet, eq.feet.as_ref()),
        (ArmorSlot::Legs, eq.legs.as_ref()),
        (ArmorSlot::Chest, eq.chest.as_ref()),
        (ArmorSlot::Head, eq.head.as_ref()),
    ]
}

/// The held items with their display context: the main hand is the right one unless left
/// handed.
fn held(eq: &Equipment) -> Vec<(&ItemStack, DisplayContext)> {
    let (main, off) = if eq.left_handed {
        (
            DisplayContext::ThirdPersonLeftHand,
            DisplayContext::ThirdPersonRightHand,
        )
    } else {
        (
            DisplayContext::ThirdPersonRightHand,
            DisplayContext::ThirdPersonLeftHand,
        )
    };
    let mut out = Vec::new();
    if let Some(i) = &eq.mainhand {
        out.push((i, main));
    }
    if let Some(i) = &eq.offhand {
        out.push((i, off));
    }
    out
}

/// The mushroom block a mooshroom carries.
fn mushroom(m: &Mob) -> BlockState {
    match m.variant.as_deref().map(short) {
        Some("brown") => BlockState::new("minecraft:brown_mushroom"),
        _ => BlockState::new("minecraft:red_mushroom"),
    }
}

// ---------------------------------------------------------------------------------------
// Drawing.

/// Baby offsets of the old (pre-26.x) baby models: the head's move (y, z px) at full size;
/// the rest is drawn at half size in the bottom half.
fn baby_head_offset(kind: MobKind) -> Option<Vec3> {
    Some(match kind {
        MobKind::Cow | MobKind::Mooshroom => Vec3::new(0.0, 10.0, 4.0),
        MobKind::Pig => Vec3::new(0.0, 4.0, 4.0),
        MobKind::Sheep => Vec3::new(0.0, 8.0, 4.0),
        MobKind::Chicken => Vec3::new(0.0, 5.0, 2.0),
        MobKind::Squid | MobKind::GlowSquid => return None,
    })
}

/// Draws a mob, armor stand or player; `false` if it has nothing to draw.
pub(crate) fn draw(sink: &mut Sink<'_>, ea: &EntityAssets, e: &Entity, base: Vec3) -> bool {
    let before = sink.quads;
    match &e.kind {
        EntityKind::Mob(m) => draw_mob(sink, ea, m, e, base),
        EntityKind::ArmorStand(a) => draw_stand(sink, ea, a, e, base),
        EntityKind::Player(p) => {
            if let Some(plan) = ea.living.plans.get(&PlayerKey::of(p)) {
                draw_player(sink, ea, p, plan, e, base);
            } else if p.slim.is_some() {
                // A prop: its skin file if loaded, else the default skin of its arm width.
                let slim = p.slim == Some(true);
                let file = p
                    .skin
                    .as_ref()
                    .map(|k| TexKey::Skin(k.clone()))
                    .filter(|k| ea.living.tex(k).is_some());
                let key = file.unwrap_or_else(|| asset(&[PROP_TEXTURES[usize::from(slim)]]));
                let plan = Plan {
                    skin: Some((key, slim)),
                };
                draw_player(sink, ea, p, &plan, e, base);
            }
        }
        _ => {}
    }
    sink.quads > before
}

fn draw_mob(sink: &mut Sink<'_>, ea: &EntityAssets, m: &Mob, e: &Entity, base: Vec3) {
    let la = &ea.living;
    let Some(tex) = la.tex(&mob_texture(m)) else {
        return;
    };
    let [yaw, pitch] = e.rotation;
    // The head: the entity's pitch plus the mob's own head angles (a prop's).
    let pitch = rad(m.head) + Vec3::X * pitch.to_radians();
    let modern = tex.size.y >= 64.0;
    let variant = m.variant.as_deref().map(short);
    let look = |tex: Tex, tint: [u8; 3]| Look {
        tex,
        tint,
        shaded: m.kind != MobKind::GlowSquid,
    };
    let mut draws: Vec<((Vec<Part>, usize), Look)> = Vec::new();
    match m.kind {
        MobKind::Cow | MobKind::Mooshroom => {
            let cow = match (modern, m.kind, variant) {
                (false, _, _) => CowLook::Legacy,
                (true, MobKind::Cow, Some("cold")) => CowLook::Cold,
                (true, MobKind::Cow, Some("warm")) => CowLook::Warm,
                _ => CowLook::Temperate,
            };
            draws.push((cow_model(cow, pitch), look(tex, [255; 3])));
        }
        MobKind::Pig => draws.push((
            pig_model(modern && variant == Some("cold"), pitch),
            look(tex, [255; 3]),
        )),
        MobKind::Chicken => draws.push((
            chicken_model(variant == Some("cold"), pitch),
            look(tex, [255; 3]),
        )),
        MobKind::Sheep => {
            draws.push((sheep_model(false, pitch), look(tex, [255; 3])));
            let tint = wool_rgb(m.color);
            if !m.sheared {
                if let Some(t) = la.tex(&asset(&SHEEP_WOOL)) {
                    draws.push((sheep_model(true, pitch), look(t, tint)));
                }
            } else if let Some(t) = la.tex(&asset(&SHEEP_UNDERCOAT)) {
                let (mut parts, h) = sheep_model(false, pitch);
                for p in &mut parts {
                    for b in &mut p.boxes {
                        b.grow = 0.05;
                    }
                }
                draws.push(((parts, h), look(t, tint)));
            }
        }
        MobKind::Squid | MobKind::GlowSquid => {
            let scale = if m.baby { 0.5 } else { 1.0 };
            let root = model_root(base, yaw, scale, SQUID_LIFT);
            draw_parts(sink, root, &squid_model(), look(tex, [255; 3]));
            return;
        }
    }
    let root = model_root(base, yaw, 1.0, LIFT);
    let baby = m.baby.then(|| baby_head_offset(m.kind)).flatten();
    let (head_m, body_m) = match baby {
        Some(off) => (
            root * Mat4::from_translation(off),
            root * Mat4::from_scale(Vec3::splat(0.5)) * Mat4::from_translation(Vec3::Y * 24.0),
        ),
        None => (root, root),
    };
    for ((parts, heads), look) in &draws {
        draw_parts(sink, head_m, &parts[..*heads], *look);
        draw_parts(sink, body_m, &parts[*heads..], *look);
    }
    if m.kind == MobKind::Mooshroom
        && !m.baby
        && let Some(entry) = ea.block_entry(&mushroom(m))
    {
        let (parts, _) = cow_model(CowLook::Temperate, pitch);
        let blocks = Mat4::from_scale(Vec3::splat(16.0));
        let flip = Mat4::from_scale(Vec3::new(-1.0, -1.0, 1.0))
            * Mat4::from_translation(Vec3::splat(-0.5));
        let deg = |d: f32| Mat4::from_rotation_y(d.to_radians());
        let t = |x: f32, y: f32, z: f32| Mat4::from_translation(Vec3::new(x, y, z));
        let on_body = [
            t(0.2, -0.35, 0.5) * deg(-48.0) * flip,
            t(0.2, -0.35, 0.5) * deg(42.0) * t(0.1, 0.0, -0.6) * deg(-48.0) * flip,
        ];
        let pos = e.pos.floor().as_ivec3();
        for m in on_body {
            sink.block(root * blocks * m, entry, pos);
        }
        let head = root * parts[0].matrix() * blocks;
        sink.block(head * t(0.0, -0.7, -0.2) * deg(-78.0) * flip, entry, pos);
    }
}

fn draw_stand(sink: &mut Sink<'_>, ea: &EntityAssets, a: &ArmorStand, e: &Entity, base: Vec3) {
    let yaw = e.rotation[0];
    let scale = if a.small { 0.5 } else { 1.0 };
    let root = model_root(base, yaw, scale, LIFT);
    if !a.invisible
        && let Some(tex) = ea.living.tex(&asset(&ARMOR_STAND))
    {
        let parts = armor_stand_model(&a.pose, a.show_arms, a.base_plate && !a.marker, yaw);
        draw_parts(
            sink,
            root,
            &parts,
            Look {
                tex,
                tint: [255; 3],
                shaded: true,
            },
        );
    }
    let arms = stand_arms(&a.pose);
    draw_gear(
        sink,
        ea,
        root,
        &a.equipment,
        &a.pose,
        STAND_JOINTS,
        false,
        &arms,
    );
}

fn draw_player(
    sink: &mut Sink<'_>,
    ea: &EntityAssets,
    p: &PlayerData,
    plan: &Plan,
    e: &Entity,
    base: Vec3,
) {
    let yaw = e.rotation[0];
    let root = model_root(base, yaw, PLAYER_SCALE, LIFT);
    let pose = p.pose;
    let slim = plan.skin.as_ref().is_some_and(|(_, s)| *s);
    if let Some(tex) = plan.skin.as_ref().and_then(|(k, _)| ea.living.tex(k)) {
        let legacy = tex.size.y < 64.0;
        let parts = humanoid(
            player_parts(slim && !legacy, legacy),
            &pose,
            PLAYER_JOINTS,
            slim && !legacy,
        );
        draw_parts(
            sink,
            root,
            &parts,
            Look {
                tex,
                tint: [255; 3],
                shaded: true,
            },
        );
    }
    let arm = |h: Humanoid| Part {
        offset: h.offset(PLAYER_JOINTS, slim),
        rot: h.angles(&pose),
        boxes: Vec::new(),
        children: Vec::new(),
    };
    let arms = [arm(Humanoid::RightArm), arm(Humanoid::LeftArm)];
    draw_gear(
        sink,
        ea,
        root,
        &p.equipment,
        &pose,
        PLAYER_JOINTS,
        false,
        &arms,
    );
}

/// Worn armour, head-slot items and held items. `arms` are the right and left arm parts
/// items are held in.
#[allow(clippy::too_many_arguments)]
fn draw_gear(
    sink: &mut Sink<'_>,
    ea: &EntityAssets,
    root: Mat4,
    eq: &Equipment,
    pose: &Pose,
    j: Joints,
    slim: bool,
    arms: &[Part; 2],
) {
    for (slot, item) in armor_slots(eq) {
        let Some(item) = item else { continue };
        let asset = armor_asset(&item.id, item.components.equipment_asset.as_deref())
            .and_then(|id| ea.living.equipment.get(&id))
            .and_then(Option::as_ref);
        match asset {
            Some(asset) => {
                let parts = humanoid(armor_parts(slot), pose, j, false);
                for layer in asset.layers(slot.layer_type()) {
                    let key = TexKey::Asset(vec![layer.texture.to_string()]);
                    if let Some(tex) = ea.living.tex(&key) {
                        let tint = layer.tint(item.components.dyed_color);
                        draw_parts(
                            sink,
                            root,
                            &parts,
                            Look {
                                tex,
                                tint,
                                shaded: true,
                            },
                        );
                    }
                }
            }
            None if slot == ArmorSlot::Head => {
                if let Some(g) = ea.item_geometry(item, DisplayContext::Head) {
                    let head = Part {
                        offset: Humanoid::Head.offset(j, slim),
                        rot: Humanoid::Head.angles(pose),
                        boxes: Vec::new(),
                        children: Vec::new(),
                    };
                    let m = root
                        * head.matrix()
                        * Mat4::from_translation(Vec3::new(0.0, -4.0, 0.0))
                        * Mat4::from_rotation_y(PI)
                        * Mat4::from_scale(Vec3::new(10.0, -10.0, -10.0));
                    sink.item(m, g, DisplayContext::Head);
                }
            }
            None => {}
        }
    }
    for (item, ctx) in held(eq) {
        let Some(g) = ea.item_geometry(item, ctx) else {
            continue;
        };
        let (arm, side) = match ctx {
            DisplayContext::ThirdPersonLeftHand => (&arms[1], -1.0),
            _ => (&arms[0], 1.0),
        };
        let m = root
            * arm.matrix()
            * Mat4::from_rotation_x(-FRAC_PI_2)
            * Mat4::from_rotation_y(PI)
            * Mat4::from_translation(Vec3::new(side, 2.0, -10.0))
            * Mat4::from_scale(Vec3::splat(16.0));
        sink.item(m, g, ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every box of `parts` in model space (after the part transforms): (min, max).
    fn bounds(parts: &[Part]) -> Vec<(Vec3, Vec3)> {
        fn walk(m: Mat4, parts: &[Part], out: &mut Vec<(Vec3, Vec3)>) {
            for p in parts {
                let pm = m * p.matrix();
                for b in &p.boxes {
                    let mut lo = Vec3::splat(f32::MAX);
                    let mut hi = Vec3::splat(f32::MIN);
                    for (c, _) in b.faces() {
                        for v in c {
                            let w = pm.transform_point3(v);
                            lo = lo.min(w);
                            hi = hi.max(w);
                        }
                    }
                    out.push((lo, hi));
                }
                walk(pm, &p.children, out);
            }
        }
        let mut out = Vec::new();
        walk(Mat4::IDENTITY, parts, &mut out);
        out
    }

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).abs().max_element() < 1e-4
    }

    #[test]
    fn cow_body_lies_along_the_cow() {
        let (parts, heads) = cow_model(CowLook::Temperate, Vec3::ZERO);
        assert_eq!(heads, 1);
        let b = bounds(&parts);
        // Head 8 × 8 × 6 in front (z −14..−8), body 12 × 10 × 18 from y 2 to 12, z −8..10.
        assert!(
            close(b[0].0, Vec3::new(-4.0, 0.0, -14.0)) && close(b[0].1, Vec3::new(4.0, 8.0, -8.0))
        );
        let body = b
            .iter()
            .find(|(lo, hi)| (hi.x - lo.x - 12.0).abs() < 1e-4)
            .unwrap();
        assert!(
            close(body.0, Vec3::new(-6.0, 2.0, -8.0)) && close(body.1, Vec3::new(6.0, 12.0, 10.0))
        );
        // Legs stand on the ground (y 24).
        assert!(
            b.iter()
                .filter(|(_, hi)| (hi.y - 24.0).abs() < 1e-4)
                .count()
                == 4
        );
    }

    #[test]
    fn cold_cow_horns_point_forward_from_the_head() {
        let (parts, _) = cow_model(CowLook::Cold, Vec3::ZERO);
        let horns: Vec<_> = bounds(&parts[..1])
            .into_iter()
            .filter(|(lo, hi)| (hi.z - lo.z - 6.0).abs() < 1e-4 && (hi.x - lo.x - 2.0).abs() < 1e-4)
            .collect();
        assert_eq!(horns.len(), 2);
        // Head-local x 4..6 and −6..−4, y −4..−2, z −8..−2, moved with the head (0, 4, −8).
        let xs: Vec<f32> = horns.iter().map(|(lo, _)| lo.x).collect();
        assert!(xs.contains(&4.0) && xs.contains(&-6.0), "{xs:?}");
        assert!(horns.iter().all(|(lo, hi)| close(
            Vec3::new(0.0, lo.y, lo.z),
            Vec3::new(0.0, 0.0, -16.0)
        ) && (hi.y - 2.0).abs() < 1e-4));
    }

    #[test]
    fn model_root_puts_the_feet_on_the_position_facing_yaw() {
        // Model y 24 (the feet) at the base; the front (−Z) faces south (+Z) at yaw 0 and
        // west (−X) at yaw 90.
        let base = Vec3::new(1.0, 2.0, 3.0);
        let r = model_root(base, 0.0, 1.0, LIFT);
        let feet = r.transform_point3(Vec3::new(0.0, 24.0, 0.0));
        assert!((feet - base - Vec3::Y * (LIFT - 1.5)).length() < 1e-4);
        let front = r.transform_vector3(Vec3::NEG_Z);
        assert!(close(front.normalize(), Vec3::Z));
        let west = model_root(base, 90.0, 1.0, LIFT).transform_vector3(Vec3::NEG_Z);
        assert!(close(west.normalize(), Vec3::NEG_X));
        // A player's right arm (model −X) is on the west side when facing south.
        let right = r.transform_vector3(Vec3::NEG_X);
        assert!(close(right.normalize(), Vec3::NEG_X));
    }

    #[test]
    fn armor_stand_default_pose_and_base_plate() {
        let parts = armor_stand_model(&Pose::ARMOR_STAND, true, true, 30.0);
        assert_eq!(parts.len(), 7);
        // The base plate (last) counter-turns the yaw.
        assert!((parts[6].rot.y + 30f32.to_radians()).abs() < 1e-6);
        // Right arm −15° about X, 10° about Z.
        let right = &parts[4];
        assert_eq!(right.offset, Vec3::new(-5.0, 2.0, 0.0));
        assert!(close(right.rot, rad(Vec3::new(-15.0, 0.0, 10.0))));
        let without = armor_stand_model(&Pose::ARMOR_STAND, false, false, 0.0);
        assert_eq!(without.len(), 4);
    }

    #[test]
    fn player_skin_layout() {
        // Wide: arms 4 px; slim: 3 px; both with the second layer.
        let wide = player_parts(false, false);
        let slim = player_parts(true, false);
        let arm_w = |p: &[(Humanoid, Vec<ModelBox>)]| {
            p.iter().find(|(h, _)| *h == Humanoid::RightArm).unwrap().1[0]
                .size
                .x
        };
        assert_eq!((arm_w(&wide), arm_w(&slim)), (4.0, 3.0));
        assert_eq!(wide.iter().map(|(_, b)| b.len()).sum::<usize>(), 12);
        // The left arm and leg have their own texels in 64 × 64 skins.
        let left = &wide
            .iter()
            .find(|(h, _)| *h == Humanoid::LeftArm)
            .unwrap()
            .1;
        assert_eq!((left[0].tex, left[1].tex), ((32.0, 48.0), (48.0, 48.0)));
        // Legacy 64 × 32 skins mirror the right limbs, hat only.
        let legacy = player_parts(false, true);
        assert_eq!(legacy.iter().map(|(_, b)| b.len()).sum::<usize>(), 7);
        let ll = &legacy
            .iter()
            .find(|(h, _)| *h == Humanoid::LeftLeg)
            .unwrap()
            .1[0];
        assert!(ll.mirror && ll.tex == (0.0, 16.0));
    }

    #[test]
    fn armor_pieces_cover_their_parts() {
        let parts = |s| {
            armor_parts(s)
                .into_iter()
                .map(|(h, _)| h)
                .collect::<Vec<_>>()
        };
        assert_eq!(parts(ArmorSlot::Head), [Humanoid::Head]);
        assert_eq!(
            parts(ArmorSlot::Chest),
            [Humanoid::Body, Humanoid::RightArm, Humanoid::LeftArm]
        );
        assert_eq!(
            parts(ArmorSlot::Legs),
            [Humanoid::Body, Humanoid::RightLeg, Humanoid::LeftLeg]
        );
        assert_eq!(armor_parts(ArmorSlot::Legs)[0].1[0].grow, 0.5);
        assert_eq!(armor_parts(ArmorSlot::Feet)[0].1[0].grow, 1.0);
    }

    #[test]
    fn wool_colours_follow_the_dye() {
        assert_eq!(wool_rgb(0), [0xE6; 3]);
        let red = DyeColor::from_id(14).unwrap().texture_rgb();
        assert_eq!(wool_rgb(14), red.map(|c| (f32::from(c) * 0.75) as u8));
    }

    #[test]
    fn squid_tentacles_ring_the_body() {
        let parts = squid_model();
        assert_eq!(parts.len(), 9);
        for p in &parts[1..] {
            let r = Vec2::new(p.offset.x, p.offset.z).length();
            assert!((r - 5.0).abs() < 1e-4 && p.offset.y == 15.0);
        }
    }

    #[test]
    fn mob_textures_try_26_x_then_older_places() {
        let m = |kind, variant: Option<&str>| Mob {
            kind,
            baby: false,
            variant: variant.map(str::to_owned),
            color: 0,
            sheared: false,
            head: glam::Vec3::ZERO,
        };
        assert_eq!(
            mob_texture(&m(MobKind::Cow, Some("minecraft:cold"))),
            asset(&["minecraft:entity/cow/cow_cold", "minecraft:entity/cow/cow"])
        );
        assert_eq!(
            mob_texture(&m(MobKind::Mooshroom, Some("brown"))),
            asset(&[
                "minecraft:entity/cow/mooshroom_brown",
                "minecraft:entity/cow/brown_mooshroom"
            ])
        );
        assert_eq!(
            mob_texture(&m(MobKind::Chicken, None)),
            asset(&[
                "minecraft:entity/chicken/chicken_temperate",
                "minecraft:entity/chicken"
            ])
        );
    }
}
