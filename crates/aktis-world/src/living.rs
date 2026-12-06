//! Mobs, armor stands and players (M17): the NBT their look needs. Their geometry is
//! Aktis's own (`aktis-render`, ADR 0035); textures come from the user's jar.
//!
//! Key spellings from before and after the 1.21.5 renames both work: worn and held items
//! as the `equipment` compound or the older `ArmorItems` / `HandItems` lists (players: their
//! `Inventory` slots).

use fastnbt::Value;
use glam::Vec3;

use crate::entities::{ItemStack, as_int, floats, get, int, item_stack, string};

/// The mobs Aktis draws (M17 decision 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MobKind {
    /// `minecraft:cow`.
    Cow,
    /// `minecraft:mooshroom`.
    Mooshroom,
    /// `minecraft:pig`.
    Pig,
    /// `minecraft:sheep`.
    Sheep,
    /// `minecraft:chicken`.
    Chicken,
    /// `minecraft:squid`.
    Squid,
    /// `minecraft:glow_squid`.
    GlowSquid,
}

/// The mob kind of an entity id without its namespace.
pub(crate) fn mob_kind(short: &str) -> Option<MobKind> {
    Some(match short {
        "cow" => MobKind::Cow,
        "mooshroom" => MobKind::Mooshroom,
        "pig" => MobKind::Pig,
        "sheep" => MobKind::Sheep,
        "chicken" => MobKind::Chicken,
        "squid" => MobKind::Squid,
        "glow_squid" => MobKind::GlowSquid,
        _ => return None,
    })
}

/// A mob.
#[derive(Debug, Clone, PartialEq)]
pub struct Mob {
    /// Which mob.
    pub kind: MobKind,
    /// A baby (`Age` below 0, or `IsBaby`).
    pub baby: bool,
    /// The variant: `variant` for cows, pigs and chickens (1.21.5+, e.g. `minecraft:cold`),
    /// `Type` for mooshrooms (`red` / `brown`); `None` = the default.
    pub variant: Option<String>,
    /// A sheep's wool colour (`Color`, a dye id 0–15; 0 white).
    pub color: u8,
    /// A sheared sheep (`Sheared`).
    pub sheared: bool,
    /// Extra head angles in degrees (x down, y, z; the armor stand `Pose` convention) on top
    /// of the entity's pitch: 0 for saved mobs, a prop's head (M20 task 6).
    pub head: Vec3,
}

/// Reads a mob's look from its NBT.
pub(crate) fn mob(kind: MobKind, nbt: &Value) -> Mob {
    let variant = match kind {
        MobKind::Mooshroom => string(nbt, &["Type"]),
        _ => string(nbt, &["variant"]),
    };
    Mob {
        kind,
        baby: int(nbt, &["Age"]).is_some_and(|a| a < 0) || int(nbt, &["IsBaby"]) == Some(1),
        variant,
        color: int(nbt, &["Color"]).map_or(0, |c| c.clamp(0, 15) as u8),
        sheared: int(nbt, &["Sheared"]).unwrap_or(0) != 0,
        head: Vec3::ZERO,
    }
}

/// The angles of a body's six parts in degrees, as the game's `Pose` values: about the
/// model's X, Y and Z axes (y down, front towards −Z), applied Z · Y · X.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Pose {
    /// Head.
    pub head: Vec3,
    /// Body.
    pub body: Vec3,
    /// Left arm.
    pub left_arm: Vec3,
    /// Right arm.
    pub right_arm: Vec3,
    /// Left leg.
    pub left_leg: Vec3,
    /// Right leg.
    pub right_leg: Vec3,
}

impl Pose {
    /// Every part straight: a player standing.
    pub const STANDING: Self = Self {
        head: Vec3::ZERO,
        body: Vec3::ZERO,
        left_arm: Vec3::ZERO,
        right_arm: Vec3::ZERO,
        left_leg: Vec3::ZERO,
        right_leg: Vec3::ZERO,
    };

    /// An armor stand's default pose (the game's defaults for parts missing from `Pose`).
    pub const ARMOR_STAND: Self = Self {
        head: Vec3::ZERO,
        body: Vec3::ZERO,
        left_arm: Vec3::new(-10.0, 0.0, -10.0),
        right_arm: Vec3::new(-15.0, 0.0, 10.0),
        left_leg: Vec3::new(-1.0, 0.0, -1.0),
        right_leg: Vec3::new(1.0, 0.0, 1.0),
    };
}

/// What a mob, armor stand or player wears and holds.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Equipment {
    /// Head slot (helmet, head, pumpkin, any block or item).
    pub head: Option<ItemStack>,
    /// Chest slot.
    pub chest: Option<ItemStack>,
    /// Legs slot.
    pub legs: Option<ItemStack>,
    /// Feet slot.
    pub feet: Option<ItemStack>,
    /// Main hand.
    pub mainhand: Option<ItemStack>,
    /// Off hand.
    pub offhand: Option<ItemStack>,
    /// The main hand is the left one (`LeftHanded`).
    pub left_handed: bool,
}

impl Equipment {
    /// Whether nothing is worn or held.
    pub fn is_empty(&self) -> bool {
        [
            &self.head,
            &self.chest,
            &self.legs,
            &self.feet,
            &self.mainhand,
            &self.offhand,
        ]
        .iter()
        .all(|s| s.is_none())
    }
}

/// Worn and held items: `equipment` (1.21.5+) or `ArmorItems` (feet, legs, chest, head) and
/// `HandItems` (main, off).
pub(crate) fn equipment(nbt: &Value) -> Equipment {
    let mut out = Equipment {
        left_handed: int(nbt, &["LeftHanded"]).unwrap_or(0) != 0,
        ..Equipment::default()
    };
    if let Some(eq) = get(nbt, &["equipment"]) {
        let slot = |k: &str| get(eq, &[k]).and_then(item_stack);
        out.head = slot("head");
        out.chest = slot("chest");
        out.legs = slot("legs");
        out.feet = slot("feet");
        out.mainhand = slot("mainhand");
        out.offhand = slot("offhand");
        return out;
    }
    let list = |k: &str| match get(nbt, &[k]) {
        Some(Value::List(items)) => items.iter().map(item_stack).collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    let mut armor = list("ArmorItems").into_iter();
    out.feet = armor.next().flatten();
    out.legs = armor.next().flatten();
    out.chest = armor.next().flatten();
    out.head = armor.next().flatten();
    let mut hands = list("HandItems").into_iter();
    out.mainhand = hands.next().flatten();
    out.offhand = hands.next().flatten();
    out
}

/// An armor stand.
#[derive(Debug, Clone, PartialEq)]
pub struct ArmorStand {
    /// Part angles (`Pose`; missing parts take [`Pose::ARMOR_STAND`]'s).
    pub pose: Pose,
    /// Half size (`Small`).
    pub small: bool,
    /// Arms shown (`ShowArms`).
    pub show_arms: bool,
    /// Base plate shown (not `NoBasePlate`).
    pub base_plate: bool,
    /// The stand itself invisible (`Invisible`); worn and held items still show.
    pub invisible: bool,
    /// A marker (`Marker`): no base plate in the game either way.
    pub marker: bool,
    /// Worn and held items.
    pub equipment: Equipment,
}

/// Reads an armor stand's look.
pub(crate) fn armor_stand(nbt: &Value) -> ArmorStand {
    let flag = |k: &str| int(nbt, &[k]).unwrap_or(0) != 0;
    let mut pose = Pose::ARMOR_STAND;
    if let Some(p) = get(nbt, &["Pose"]) {
        let part = |k: &str, default: Vec3| {
            get(p, &[k])
                .and_then(|v| floats(v, 3))
                .map_or(default, |f| Vec3::new(f[0], f[1], f[2]))
        };
        pose = Pose {
            head: part("Head", pose.head),
            body: part("Body", pose.body),
            left_arm: part("LeftArm", pose.left_arm),
            right_arm: part("RightArm", pose.right_arm),
            left_leg: part("LeftLeg", pose.left_leg),
            right_leg: part("RightLeg", pose.right_leg),
        };
    }
    ArmorStand {
        pose,
        small: flag("Small"),
        show_arms: flag("ShowArms"),
        base_plate: !flag("NoBasePlate"),
        invisible: flag("Invisible"),
        marker: flag("Marker"),
        equipment: equipment(nbt),
    }
}

/// A player from the save.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlayerData {
    /// The player's UUID (`UUID`, or `UUIDMost` / `UUIDLeast`), which picks the skin.
    pub id: Option<u128>,
    /// Worn and held items (main hand: the selected hotbar slot).
    pub equipment: Equipment,
    /// Part angles: standing, the head tilted by the saved pitch (props, M17 task 4: any).
    pub pose: Pose,
    /// A skin image key in the meshing assets' `Skins` that replaces the UUID's skin (props
    /// with a skin file).
    pub skin: Option<String>,
    /// Slim arms, overriding what the skin says (props).
    pub slim: Option<bool>,
}

/// A UUID as four ints (most significant first) or a most / least long pair.
pub(crate) fn uuid(nbt: &Value) -> Option<u128> {
    if let Some(Value::IntArray(a)) = get(nbt, &["UUID"])
        && a.len() == 4
    {
        return Some(
            a.iter()
                .fold(0u128, |acc, &x| (acc << 32) | u128::from(x as u32)),
        );
    }
    let most = int(nbt, &["UUIDMost"])? as u64;
    let least = int(nbt, &["UUIDLeast"])? as u64;
    Some((u128::from(most) << 64) | u128::from(least))
}

/// Reads a player's look: `equipment` (1.21.5+; its armour and off hand), then the
/// `Inventory` (slots 100–103 feet to head and −106 off hand in older saves; the main hand
/// is slot `SelectedItemSlot`).
pub(crate) fn player(nbt: &Value) -> PlayerData {
    let mut eq = equipment(nbt);
    eq.left_handed = false;
    let selected = int(nbt, &["SelectedItemSlot"]).unwrap_or(0);
    if let Some(Value::List(items)) = get(nbt, &["Inventory"]) {
        for item in items {
            let Some(slot) = get(item, &["Slot"]).and_then(as_int) else {
                continue;
            };
            let target = match slot {
                100 => &mut eq.feet,
                101 => &mut eq.legs,
                102 => &mut eq.chest,
                103 => &mut eq.head,
                -106 => &mut eq.offhand,
                s if s == selected => &mut eq.mainhand,
                _ => continue,
            };
            if target.is_none() {
                *target = item_stack(item);
            }
        }
    }
    let pitch = get(nbt, &["Rotation"])
        .and_then(|v| floats(v, 2))
        .map_or(0.0, |r| r[1]);
    PlayerData {
        id: uuid(nbt),
        equipment: eq,
        pose: Pose {
            head: Vec3::new(pitch, 0.0, 0.0),
            ..Pose::STANDING
        },
        skin: None,
        slim: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entities::tests::{pos, s};
    use crate::entities::{EntityKind, parse_entity};
    use crate::level::tests::compound;
    use fastnbt::IntArray;

    fn item(id: &str) -> Value {
        compound(vec![("id", s(id)), ("count", Value::Int(1))])
    }

    fn floats3(v: [f32; 3]) -> Value {
        Value::List(v.iter().map(|&x| Value::Float(x)).collect())
    }

    #[test]
    fn mobs_read_their_variants() {
        let cow = compound(vec![
            ("Pos", pos(1.0, 64.0, 2.0)),
            ("Rotation", floats3([90.0, 10.0, 0.0])),
            ("variant", s("minecraft:cold")),
            ("Age", Value::Int(-24000)),
        ]);
        let e = parse_entity("minecraft:cow", &cow).unwrap();
        assert_eq!(e.id, "minecraft:cow");
        let EntityKind::Mob(m) = e.kind else { panic!() };
        assert_eq!(m.kind, MobKind::Cow);
        assert!(m.baby);
        assert_eq!(m.variant.as_deref(), Some("minecraft:cold"));

        let sheep = compound(vec![
            ("Pos", pos(0.0, 0.0, 0.0)),
            ("Color", Value::Byte(14)),
            ("Sheared", Value::Byte(1)),
        ]);
        let EntityKind::Mob(m) = parse_entity("sheep", &sheep).unwrap().kind else {
            panic!()
        };
        assert_eq!(
            (m.kind, m.color, m.sheared, m.baby),
            (MobKind::Sheep, 14, true, false)
        );

        let moo = compound(vec![("Pos", pos(0.0, 0.0, 0.0)), ("Type", s("brown"))]);
        let EntityKind::Mob(m) = parse_entity("mooshroom", &moo).unwrap().kind else {
            panic!()
        };
        assert_eq!(m.variant.as_deref(), Some("brown"));
        for id in ["pig", "chicken", "squid", "glow_squid"] {
            let e = parse_entity(id, &compound(vec![("Pos", pos(0.0, 0.0, 0.0))])).unwrap();
            assert!(matches!(e.kind, EntityKind::Mob(_)), "{id}");
        }
        assert!(parse_entity("zombie", &compound(vec![("Pos", pos(0.0, 0.0, 0.0))])).is_none());
    }

    #[test]
    fn armor_stands_in_new_and_old_forms() {
        let new = compound(vec![
            ("Pos", pos(0.5, 64.0, 0.5)),
            ("ShowArms", Value::Byte(1)),
            ("NoBasePlate", Value::Byte(1)),
            (
                "Pose",
                compound(vec![
                    ("Head", floats3([10.0, 20.0, 0.0])),
                    ("RightArm", floats3([-90.0, 0.0, 0.0])),
                ]),
            ),
            (
                "equipment",
                compound(vec![
                    ("head", item("minecraft:iron_helmet")),
                    ("mainhand", item("minecraft:diamond_sword")),
                ]),
            ),
        ]);
        let EntityKind::ArmorStand(a) = parse_entity("armor_stand", &new).unwrap().kind else {
            panic!()
        };
        assert!(a.show_arms && !a.base_plate && !a.small && !a.invisible);
        assert_eq!(a.pose.head, Vec3::new(10.0, 20.0, 0.0));
        assert_eq!(a.pose.right_arm, Vec3::new(-90.0, 0.0, 0.0));
        // Missing parts keep the game's defaults.
        assert_eq!(a.pose.left_arm, Pose::ARMOR_STAND.left_arm);
        assert_eq!(a.equipment.head.unwrap().id, "minecraft:iron_helmet");
        assert_eq!(a.equipment.mainhand.unwrap().id, "minecraft:diamond_sword");

        let empty = compound(vec![]);
        let old = compound(vec![
            ("Pos", pos(0.5, 64.0, 0.5)),
            ("Small", Value::Byte(1)),
            (
                "ArmorItems",
                Value::List(vec![
                    item("minecraft:leather_boots"),
                    empty.clone(),
                    item("minecraft:golden_chestplate"),
                    empty.clone(),
                ]),
            ),
            (
                "HandItems",
                Value::List(vec![empty, item("minecraft:shield")]),
            ),
        ]);
        let EntityKind::ArmorStand(a) = parse_entity("armor_stand", &old).unwrap().kind else {
            panic!()
        };
        assert!(a.small && a.base_plate);
        assert_eq!(a.pose, Pose::ARMOR_STAND);
        let eq = &a.equipment;
        assert_eq!(eq.feet.as_ref().unwrap().id, "minecraft:leather_boots");
        assert_eq!(eq.chest.as_ref().unwrap().id, "minecraft:golden_chestplate");
        assert!(eq.legs.is_none() && eq.head.is_none() && eq.mainhand.is_none());
        assert_eq!(eq.offhand.as_ref().unwrap().id, "minecraft:shield");
    }

    #[test]
    fn players_read_uuid_and_inventory() {
        let slot = |id: &str, n: i8| {
            compound(vec![
                ("id", s(id)),
                ("count", Value::Int(1)),
                ("Slot", Value::Byte(n)),
            ])
        };
        let p = compound(vec![
            ("UUID", Value::IntArray(IntArray::new(vec![1, 2, 3, -1]))),
            ("SelectedItemSlot", Value::Int(2)),
            (
                "Inventory",
                Value::List(vec![
                    slot("minecraft:dirt", 0),
                    slot("minecraft:bow", 2),
                    slot("minecraft:diamond_helmet", 103),
                    slot("minecraft:torch", -106),
                ]),
            ),
        ]);
        let d = player(&p);
        assert_eq!(
            d.id,
            Some((1u128 << 96) | (2u128 << 64) | (3u128 << 32) | 0xFFFF_FFFF)
        );
        assert_eq!(d.equipment.mainhand.unwrap().id, "minecraft:bow");
        assert_eq!(d.equipment.head.unwrap().id, "minecraft:diamond_helmet");
        assert_eq!(d.equipment.offhand.unwrap().id, "minecraft:torch");
        let old = compound(vec![
            ("UUIDMost", Value::Long(5)),
            ("UUIDLeast", Value::Long(-1)),
        ]);
        assert_eq!(uuid(&old), Some((5u128 << 64) | u128::from(u64::MAX)));
        assert_eq!(uuid(&compound(vec![])), None);
    }
}
