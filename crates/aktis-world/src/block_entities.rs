//! Reading block entities (M16 task 1): the `block_entities` list of each chunk, with the
//! NBT the renderers need for the blocks whose look depends on more than their block state.
//!
//! Kept: signs and hanging signs (both sides' text, dye colour, glow), banners (pattern
//! layers), heads and skulls (the owner's profile), decorated pots (sherds). Other block
//! entities (chests, furnaces, beacons, …) look the same whatever their NBT says, so they are
//! counted and skipped. Spellings of 26.x and older saves are both read (`front_text` or
//! `Text1…4`, `patterns` or `Patterns`, `profile` or `SkullOwner`).

use aktis_assets::DyeColor;
use fastnbt::Value;
use glam::IVec3;

use crate::text::{TextSpan, read_component};

/// A block entity Aktis draws.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockEntity {
    /// The block it belongs to.
    pub pos: IVec3,
    /// Block entity type id, e.g. `minecraft:sign`.
    pub id: String,
    /// Type-specific data.
    pub kind: BlockEntityKind,
}

/// The data of each kept block entity type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockEntityKind {
    /// `minecraft:sign` and `minecraft:hanging_sign`.
    Sign(Sign),
    /// `minecraft:banner`.
    Banner(Banner),
    /// `minecraft:skull` (mob skulls and player heads).
    Skull(Skull),
    /// `minecraft:decorated_pot`.
    DecoratedPot(DecoratedPot),
}

/// A sign's two sides.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sign {
    /// The front (the side the sign faces).
    pub front: SignText,
    /// The back (empty on signs from before 1.20).
    pub back: SignText,
    /// Waxed (can't be edited; doesn't change the look).
    pub waxed: bool,
}

/// One side of a sign.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SignText {
    /// The four lines.
    pub lines: [Vec<TextSpan>; 4],
    /// Dye colour of the text (black by default).
    pub color: DyeColor,
    /// Glowing text (glow ink sac).
    pub glowing: bool,
}

impl SignText {
    /// Whether any line has visible text.
    pub fn is_empty(&self) -> bool {
        self.lines
            .iter()
            .all(|l| l.iter().all(|s| s.text.trim().is_empty()))
    }
}

/// A banner's pattern layers (its base colour is in the block id, e.g. `red_banner`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Banner {
    /// Layers from the bottom up.
    pub patterns: Vec<BannerLayer>,
}

/// One banner pattern layer.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BannerLayer {
    /// Pattern id, e.g. `minecraft:stripe_top` (an inline pattern gives its `asset_id`).
    pub pattern: String,
    /// The layer's colour.
    pub color: DyeColor,
}

/// A head or skull.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Skull {
    /// The player profile of a player head; `None` for mob skulls and plain heads.
    pub profile: Option<Profile>,
}

/// A player profile as stored on a head.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Profile {
    /// Player name.
    pub name: Option<String>,
    /// Player UUID (picks the default skin when there is no texture).
    pub id: Option<u128>,
    /// The `textures` property: base64 JSON naming the skin's URL. Custom heads (no real
    /// player) carry only this.
    pub textures: Option<String>,
    /// A skin texture from the resource packs (`texture`, 1.21.9+), as an asset id under
    /// `textures/`; wins over the skin.
    pub texture: Option<String>,
}

/// A decorated pot.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DecoratedPot {
    /// Item ids of the four sides (back, left, right, front); `minecraft:brick` for plain
    /// sides.
    pub sherds: [String; 4],
}

/// Parses one entry of a chunk's `block_entities`; types Aktis doesn't keep and entries
/// without an id or position are a [`Skip`] (counted by the caller).
pub(crate) fn parse(nbt: &Value) -> Result<BlockEntity, Skip> {
    let id = string(nbt, &["id"]).ok_or(Skip::Invalid)?;
    let short = id.strip_prefix("minecraft:").unwrap_or(&id).to_owned();
    let kind = match short.as_str() {
        "sign" | "hanging_sign" => BlockEntityKind::Sign(sign(nbt)),
        "banner" => BlockEntityKind::Banner(banner(nbt)),
        "skull" => BlockEntityKind::Skull(Skull {
            profile: get(nbt, &["profile", "SkullOwner"]).and_then(profile),
        }),
        "decorated_pot" => BlockEntityKind::DecoratedPot(decorated_pot(nbt)),
        _ => return Err(Skip::Other),
    };
    let pos = IVec3::new(
        int(nbt, &["x"]).ok_or(Skip::Invalid)? as i32,
        int(nbt, &["y"]).ok_or(Skip::Invalid)? as i32,
        int(nbt, &["z"]).ok_or(Skip::Invalid)? as i32,
    );
    Ok(BlockEntity {
        pos,
        id: format!("minecraft:{short}"),
        kind,
    })
}

/// Why a block entity wasn't kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Skip {
    /// A type Aktis doesn't need.
    Other,
    /// No id or position.
    Invalid,
}

fn sign(nbt: &Value) -> Sign {
    let side = |v: &Value| SignText {
        lines: lines(get(v, &["messages"])),
        color: string(v, &["color"])
            .and_then(|c| DyeColor::from_name(&c))
            .unwrap_or_default(),
        glowing: int(v, &["has_glowing_text"]).unwrap_or(0) != 0,
    };
    match get(nbt, &["front_text"]) {
        Some(front) => Sign {
            front: side(front),
            back: get(nbt, &["back_text"]).map(side).unwrap_or_default(),
            waxed: int(nbt, &["is_waxed"]).unwrap_or(0) != 0,
        },
        // Before 1.20: Text1…Text4, Color, GlowingText; front only.
        None => Sign {
            front: SignText {
                lines: std::array::from_fn(|i| {
                    get(nbt, &[["Text1", "Text2", "Text3", "Text4"][i]])
                        .map(read_component)
                        .unwrap_or_default()
                }),
                color: string(nbt, &["Color"])
                    .and_then(|c| DyeColor::from_name(&c))
                    .unwrap_or_default(),
                glowing: int(nbt, &["GlowingText"]).unwrap_or(0) != 0,
            },
            back: SignText::default(),
            waxed: false,
        },
    }
}

fn lines(messages: Option<&Value>) -> [Vec<TextSpan>; 4] {
    let mut out: [Vec<TextSpan>; 4] = Default::default();
    if let Some(Value::List(items)) = messages {
        for (line, item) in out.iter_mut().zip(items) {
            *line = read_component(item);
        }
    }
    out
}

fn banner(nbt: &Value) -> Banner {
    Banner {
        patterns: get(nbt, &["patterns", "Patterns"])
            .map(banner_layers)
            .unwrap_or_default(),
    }
}

/// A list of banner layers (`patterns` of a banner, an item's `banner_patterns`).
pub(crate) fn banner_layers(list: &Value) -> Vec<BannerLayer> {
    let mut patterns = Vec::new();
    if let Value::List(list) = list {
        for layer in list {
            let pattern = match get(layer, &["pattern", "Pattern"]) {
                Some(Value::String(s)) => s.clone(),
                // An inline pattern: its texture id stands for it.
                Some(inline @ Value::Compound(_)) => match string(inline, &["asset_id"]) {
                    Some(s) => s,
                    None => continue,
                },
                _ => continue,
            };
            let color = match get(layer, &["color", "Color"]) {
                Some(Value::String(s)) => DyeColor::from_name(s),
                Some(v) => as_int(v).and_then(DyeColor::from_id),
                None => None,
            };
            let Some(color) = color else { continue };
            patterns.push(BannerLayer { pattern, color });
        }
    }
    patterns
}

/// A player profile: a compound, or a name alone.
pub(crate) fn profile(v: &Value) -> Option<Profile> {
    match v {
        // A name only (the game fills in the rest when it can).
        Value::String(name) if !name.is_empty() => Some(Profile {
            name: Some(name.clone()),
            ..Profile::default()
        }),
        Value::Compound(_) => {
            let name = string(v, &["name", "Name"]).filter(|n| !n.is_empty());
            let id = match get(v, &["id", "Id"]) {
                Some(Value::IntArray(a)) if a.len() == 4 => Some(
                    a.iter()
                        .fold(0u128, |acc, &x| (acc << 32) | u128::from(x as u32)),
                ),
                // Before 1.16: a hyphenated string.
                Some(Value::String(s)) => u128::from_str_radix(&s.replace('-', ""), 16).ok(),
                _ => None,
            };
            let textures = texture_property(v);
            let texture = string(v, &["texture"]).filter(|t| !t.is_empty());
            (name.is_some() || id.is_some() || textures.is_some() || texture.is_some()).then_some(
                Profile {
                    name,
                    id,
                    textures,
                    texture,
                },
            )
        }
        _ => None,
    }
}

/// The `textures` property's value: `properties: [{name, value}]` (1.20.5+) or
/// `Properties: {textures: [{Value}]}` (older).
fn texture_property(v: &Value) -> Option<String> {
    match get(v, &["properties", "Properties"])? {
        Value::List(props) => props.iter().find_map(|p| {
            (string(p, &["name"]).as_deref() == Some("textures"))
                .then(|| string(p, &["value"]))
                .flatten()
        }),
        props @ Value::Compound(_) => match get(props, &["textures"])? {
            Value::List(list) => list.first().and_then(|t| string(t, &["Value", "value"])),
            _ => None,
        },
        _ => None,
    }
}

fn decorated_pot(nbt: &Value) -> DecoratedPot {
    DecoratedPot {
        sherds: get(nbt, &["sherds"])
            .map(pot_sherds)
            .unwrap_or_else(plain_sherds),
    }
}

fn plain_sherds() -> [String; 4] {
    std::array::from_fn(|_| "minecraft:brick".to_owned())
}

/// A pot's four sides from a list of item ids (back, left, right, front; missing sides
/// are bricks).
pub(crate) fn pot_sherds(list: &Value) -> [String; 4] {
    let mut sherds = plain_sherds();
    if let Value::List(list) = list {
        for (slot, item) in sherds.iter_mut().zip(list) {
            if let Value::String(s) = item {
                *slot = s.clone();
            }
        }
    }
    sherds
}

fn get<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    let Value::Compound(map) = v else { return None };
    keys.iter().find_map(|k| map.get(*k))
}

fn string(v: &Value, keys: &[&str]) -> Option<String> {
    match get(v, keys)? {
        Value::String(s) => Some(s.clone()),
        _ => None,
    }
}

fn int(v: &Value, keys: &[&str]) -> Option<i64> {
    as_int(get(v, keys)?)
}

fn as_int(v: &Value) -> Option<i64> {
    match v {
        Value::Byte(x) => Some(i64::from(*x)),
        Value::Short(x) => Some(i64::from(*x)),
        Value::Int(x) => Some(i64::from(*x)),
        Value::Long(x) => Some(*x),
        _ => None,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::text::plain_text;
    use std::collections::HashMap;

    pub(crate) fn compound(entries: Vec<(&str, Value)>) -> Value {
        Value::Compound(
            entries
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v))
                .collect::<HashMap<_, _>>(),
        )
    }

    pub(crate) fn s(text: &str) -> Value {
        Value::String(text.to_owned())
    }

    /// A 26.x sign at `pos` with front lines `front` (the back says "back").
    pub(crate) fn sign_nbt(pos: IVec3, front: [&str; 4], color: &str, glowing: bool) -> Value {
        let side = |lines: [&str; 4], color: &str, glow: bool| {
            compound(vec![
                (
                    "messages",
                    Value::List(lines.iter().map(|l| s(l)).collect()),
                ),
                ("color", s(color)),
                ("has_glowing_text", Value::Byte(i8::from(glow))),
            ])
        };
        compound(vec![
            ("id", s("minecraft:sign")),
            ("x", Value::Int(pos.x)),
            ("y", Value::Int(pos.y)),
            ("z", Value::Int(pos.z)),
            ("front_text", side(front, color, glowing)),
            ("back_text", side(["back", "", "", ""], "black", false)),
            ("is_waxed", Value::Byte(1)),
        ])
    }

    /// A 26.x banner at `pos` with `(pattern, colour)` layers.
    pub(crate) fn banner_nbt(pos: IVec3, layers: &[(&str, &str)]) -> Value {
        compound(vec![
            ("id", s("minecraft:banner")),
            ("x", Value::Int(pos.x)),
            ("y", Value::Int(pos.y)),
            ("z", Value::Int(pos.z)),
            (
                "patterns",
                Value::List(
                    layers
                        .iter()
                        .map(|(p, c)| compound(vec![("pattern", s(p)), ("color", s(c))]))
                        .collect(),
                ),
            ),
        ])
    }

    #[test]
    fn signs_read_both_sides() {
        let nbt = sign_nbt(
            IVec3::new(1, 64, -3),
            ["Hello", "", "World", ""],
            "red",
            true,
        );
        let e = parse(&nbt).unwrap();
        assert_eq!(e.pos, IVec3::new(1, 64, -3));
        assert_eq!(e.id, "minecraft:sign");
        let BlockEntityKind::Sign(sign) = e.kind else {
            panic!("not a sign")
        };
        assert_eq!(plain_text(&sign.front.lines[0]), "Hello");
        assert!(sign.front.lines[1].is_empty());
        assert_eq!(plain_text(&sign.front.lines[2]), "World");
        assert_eq!(sign.front.color, DyeColor::Red);
        assert!(sign.front.glowing);
        assert_eq!(plain_text(&sign.back.lines[0]), "back");
        assert!(!sign.back.glowing);
        assert!(sign.waxed);
        assert!(!sign.front.is_empty());
        assert!(SignText::default().is_empty());
    }

    #[test]
    fn old_signs_read_their_json_lines() {
        let nbt = compound(vec![
            ("id", s("minecraft:sign")),
            ("x", Value::Int(0)),
            ("y", Value::Int(0)),
            ("z", Value::Int(0)),
            ("Text1", s(r#"{"text":"Old"}"#)),
            ("Text2", s(r#""""#)),
            ("Color", s("blue")),
            ("GlowingText", Value::Byte(1)),
        ]);
        let BlockEntityKind::Sign(sign) = parse(&nbt).unwrap().kind else {
            panic!("not a sign")
        };
        assert_eq!(plain_text(&sign.front.lines[0]), "Old");
        assert!(sign.front.lines[1].is_empty());
        assert_eq!(sign.front.color, DyeColor::Blue);
        assert!(sign.front.glowing);
        assert!(sign.back.is_empty());
    }

    #[test]
    fn banners_keep_their_layers_in_order() {
        let nbt = banner_nbt(
            IVec3::ZERO,
            &[
                ("minecraft:stripe_top", "red"),
                ("minecraft:border", "black"),
            ],
        );
        let BlockEntityKind::Banner(b) = parse(&nbt).unwrap().kind else {
            panic!("not a banner")
        };
        assert_eq!(
            b.patterns,
            [
                BannerLayer {
                    pattern: "minecraft:stripe_top".into(),
                    color: DyeColor::Red
                },
                BannerLayer {
                    pattern: "minecraft:border".into(),
                    color: DyeColor::Black
                },
            ]
        );
        // Older ids and numeric colours; an inline pattern gives its asset id; a layer
        // without a colour is dropped.
        let nbt = compound(vec![
            ("id", s("minecraft:banner")),
            ("x", Value::Int(0)),
            ("y", Value::Int(0)),
            ("z", Value::Int(0)),
            (
                "Patterns",
                Value::List(vec![
                    compound(vec![("Pattern", s("cre")), ("Color", Value::Int(14))]),
                    compound(vec![
                        ("pattern", compound(vec![("asset_id", s("example:wave"))])),
                        ("color", s("lime")),
                    ]),
                    compound(vec![("pattern", s("minecraft:cross"))]),
                ]),
            ),
        ]);
        let BlockEntityKind::Banner(b) = parse(&nbt).unwrap().kind else {
            panic!("not a banner")
        };
        assert_eq!(b.patterns.len(), 2);
        assert_eq!(b.patterns[0].color, DyeColor::Red);
        assert_eq!(b.patterns[1].pattern, "example:wave");
    }

    #[test]
    fn skulls_read_the_profile() {
        let nbt = compound(vec![
            ("id", s("minecraft:skull")),
            ("x", Value::Int(0)),
            ("y", Value::Int(0)),
            ("z", Value::Int(0)),
            (
                "profile",
                compound(vec![
                    ("name", s("Alex")),
                    (
                        "id",
                        Value::IntArray(fastnbt::IntArray::new(vec![0, 1, 2, -1])),
                    ),
                    (
                        "properties",
                        Value::List(vec![compound(vec![
                            ("name", s("textures")),
                            ("value", s("e30=")),
                        ])]),
                    ),
                ]),
            ),
        ]);
        let BlockEntityKind::Skull(skull) = parse(&nbt).unwrap().kind else {
            panic!("not a skull")
        };
        let p = skull.profile.unwrap();
        assert_eq!(p.name.as_deref(), Some("Alex"));
        assert_eq!(p.id, Some((1u128 << 64) | (2u128 << 32) | 0xFFFF_FFFF));
        assert_eq!(p.textures.as_deref(), Some("e30="));
        // A mob skull has no profile; a bare name is a profile.
        let plain = compound(vec![
            ("id", s("minecraft:skull")),
            ("x", Value::Int(0)),
            ("y", Value::Int(0)),
            ("z", Value::Int(0)),
        ]);
        let BlockEntityKind::Skull(skull) = parse(&plain).unwrap().kind else {
            panic!()
        };
        assert_eq!(skull.profile, None);
        // A custom head: only the textures property; an old string id; a pack texture.
        let custom = compound(vec![(
            "properties",
            Value::List(vec![compound(vec![
                ("name", s("textures")),
                ("value", s("e30=")),
            ])]),
        )]);
        let p = profile(&custom).unwrap();
        assert_eq!(
            (p.name, p.id, p.textures.as_deref()),
            (None, None, Some("e30="))
        );
        let old = compound(vec![("Id", s("00000000-0000-0001-0000-000200000003"))]);
        assert_eq!(
            profile(&old).unwrap().id,
            Some((1u128 << 64) | (2u128 << 32) | 3)
        );
        let packed = compound(vec![("texture", s("example:entity/head/knight"))]);
        assert_eq!(
            profile(&packed).unwrap().texture.as_deref(),
            Some("example:entity/head/knight")
        );
        assert_eq!(
            profile(&s("Steve")).and_then(|p| p.name).as_deref(),
            Some("Steve")
        );
    }

    #[test]
    fn pots_default_to_bricks_and_other_types_are_skipped() {
        let nbt = compound(vec![
            ("id", s("minecraft:decorated_pot")),
            ("x", Value::Int(0)),
            ("y", Value::Int(0)),
            ("z", Value::Int(0)),
            (
                "sherds",
                Value::List(vec![s("minecraft:heart_pottery_sherd")]),
            ),
        ]);
        let BlockEntityKind::DecoratedPot(pot) = parse(&nbt).unwrap().kind else {
            panic!()
        };
        assert_eq!(pot.sherds[0], "minecraft:heart_pottery_sherd");
        assert_eq!(pot.sherds[3], "minecraft:brick");
        let chest = compound(vec![
            ("id", s("minecraft:chest")),
            ("x", Value::Int(0)),
            ("y", Value::Int(0)),
            ("z", Value::Int(0)),
        ]);
        assert_eq!(parse(&chest), Err(Skip::Other));
        let no_pos = compound(vec![("id", s("minecraft:sign"))]);
        assert_eq!(parse(&no_pos), Err(Skip::Invalid));
    }
}
