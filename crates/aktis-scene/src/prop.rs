//! Props (M17 task 4): players and armor stands placed by hand, saved in the project as
//! `[[props]]` and animated through `props.<name>.<field>` tracks. M20 task 6 adds worn and
//! held items ([`PropEquipment`]) and seven mobs as props. See `docs/subsystems/scene.md` →
//! "Props".

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use glam::Vec3;
use serde::{Deserialize, Serialize};

/// Most props a scene draws; the rest are ignored (engines keep a small fixed table).
pub const MAX_PROPS: usize = 64;

/// Longest prop name, in characters.
pub const MAX_PROP_NAME: usize = 32;

/// What a prop is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PropKind {
    /// A player with a skin.
    #[default]
    Player,
    /// An armor stand.
    ArmorStand,
    /// A cow (M20 task 6; `variant` temperate, cold or warm).
    Cow,
    /// A mooshroom (`variant` red or brown).
    Mooshroom,
    /// A pig (`variant` temperate, cold or warm).
    Pig,
    /// A sheep (`color`, `sheared`).
    Sheep,
    /// A chicken (`variant` temperate, cold or warm).
    Chicken,
    /// A squid.
    Squid,
    /// A glow squid.
    GlowSquid,
}

impl PropKind {
    /// Every kind, in menu order.
    pub const ALL: [PropKind; 9] = [
        PropKind::Player,
        PropKind::ArmorStand,
        PropKind::Cow,
        PropKind::Mooshroom,
        PropKind::Pig,
        PropKind::Sheep,
        PropKind::Chicken,
        PropKind::Squid,
        PropKind::GlowSquid,
    ];

    /// Whether the kind is a mob (no body, arm or leg pose; no equipment).
    pub fn is_mob(self) -> bool {
        !matches!(self, PropKind::Player | PropKind::ArmorStand)
    }

    /// The variants a mob has (first = the default), or none.
    pub fn variants(self) -> &'static [&'static str] {
        match self {
            PropKind::Cow | PropKind::Pig | PropKind::Chicken => &["temperate", "cold", "warm"],
            PropKind::Mooshroom => &["red", "brown"],
            _ => &[],
        }
    }

    /// Whether the kind has a baby form (every mob).
    pub fn has_baby(self) -> bool {
        self.is_mob()
    }

    /// The fields a prop of this kind animates: every field for players and stands,
    /// position, yaw and head for mobs.
    pub fn fields(self) -> &'static [PropField] {
        if self.is_mob() {
            &PropField::ALL[..3]
        } else {
            &PropField::ALL
        }
    }
}

/// A leather dye colour, `#rrggbb` in files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DyeRgb(pub [u8; 3]);

impl DyeRgb {
    /// `#rrggbb`.
    pub fn to_hex(self) -> String {
        let [r, g, b] = self.0;
        format!("#{r:02x}{g:02x}{b:02x}")
    }

    /// Reads `#rrggbb` (the `#` optional).
    pub fn parse(s: &str) -> Option<Self> {
        let h = s.trim().strip_prefix('#').unwrap_or(s.trim());
        if h.len() != 6 || !h.is_ascii() {
            return None;
        }
        let c = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
        Some(Self([c(0)?, c(2)?, c(4)?]))
    }
}

impl Serialize for DyeRgb {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for DyeRgb {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::parse(&s)
            .ok_or_else(|| serde::de::Error::custom(format!("not a #rrggbb colour: {s}")))
    }
}

/// What a player or armor stand prop wears and holds (M20 task 6): item ids
/// (`minecraft:diamond_sword`; empty = nothing) and a dye per armour piece (leather).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PropEquipment {
    /// Head slot: a helmet, or any item or block (drawn on the head).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub head: String,
    /// Chest slot.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub chest: String,
    /// Legs slot.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub legs: String,
    /// Feet slot.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub feet: String,
    /// Right hand.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub mainhand: String,
    /// Left hand.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub offhand: String,
    /// The head piece's dye.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_dye: Option<DyeRgb>,
    /// The chest piece's dye.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chest_dye: Option<DyeRgb>,
    /// The legs piece's dye.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub legs_dye: Option<DyeRgb>,
    /// The feet piece's dye.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feet_dye: Option<DyeRgb>,
}

/// One equipment slot of a prop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EquipmentSlot {
    /// Head.
    Head,
    /// Chest.
    Chest,
    /// Legs.
    Legs,
    /// Feet.
    Feet,
    /// Right hand.
    Mainhand,
    /// Left hand.
    Offhand,
}

impl EquipmentSlot {
    /// Every slot, in UI order.
    pub const ALL: [EquipmentSlot; 6] = [
        EquipmentSlot::Head,
        EquipmentSlot::Chest,
        EquipmentSlot::Legs,
        EquipmentSlot::Feet,
        EquipmentSlot::Mainhand,
        EquipmentSlot::Offhand,
    ];

    /// Whether armour goes here (the slot has a dye).
    pub fn is_armour(self) -> bool {
        !matches!(self, EquipmentSlot::Mainhand | EquipmentSlot::Offhand)
    }
}

impl PropEquipment {
    /// Whether nothing is worn or held.
    pub fn is_empty(&self) -> bool {
        EquipmentSlot::ALL.iter().all(|s| self.item(*s).is_empty())
    }

    /// The item in `slot` (empty = none).
    pub fn item(&self, slot: EquipmentSlot) -> &str {
        match slot {
            EquipmentSlot::Head => &self.head,
            EquipmentSlot::Chest => &self.chest,
            EquipmentSlot::Legs => &self.legs,
            EquipmentSlot::Feet => &self.feet,
            EquipmentSlot::Mainhand => &self.mainhand,
            EquipmentSlot::Offhand => &self.offhand,
        }
    }

    /// The item in `slot`, to edit.
    pub fn item_mut(&mut self, slot: EquipmentSlot) -> &mut String {
        match slot {
            EquipmentSlot::Head => &mut self.head,
            EquipmentSlot::Chest => &mut self.chest,
            EquipmentSlot::Legs => &mut self.legs,
            EquipmentSlot::Feet => &mut self.feet,
            EquipmentSlot::Mainhand => &mut self.mainhand,
            EquipmentSlot::Offhand => &mut self.offhand,
        }
    }

    /// The dye of an armour slot (`None` for the hands).
    pub fn dye(&self, slot: EquipmentSlot) -> Option<DyeRgb> {
        match slot {
            EquipmentSlot::Head => self.head_dye,
            EquipmentSlot::Chest => self.chest_dye,
            EquipmentSlot::Legs => self.legs_dye,
            EquipmentSlot::Feet => self.feet_dye,
            _ => None,
        }
    }

    /// The dye of an armour slot, to edit (`None` for the hands).
    pub fn dye_mut(&mut self, slot: EquipmentSlot) -> Option<&mut Option<DyeRgb>> {
        match slot {
            EquipmentSlot::Head => Some(&mut self.head_dye),
            EquipmentSlot::Chest => Some(&mut self.chest_dye),
            EquipmentSlot::Legs => Some(&mut self.legs_dye),
            EquipmentSlot::Feet => Some(&mut self.feet_dye),
            _ => None,
        }
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// A player skin's arm width.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkinModel {
    /// 4 px arms (Steve).
    #[default]
    Classic,
    /// 3 px arms (Alex).
    Slim,
}

/// Part angles in degrees (x, y, z; the game's armor stand `Pose` convention).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PropPose {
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

impl PropPose {
    /// An armor stand's default pose (the game's).
    pub const ARMOR_STAND: Self = Self {
        head: Vec3::ZERO,
        body: Vec3::ZERO,
        left_arm: Vec3::new(-10.0, 0.0, -10.0),
        right_arm: Vec3::new(-15.0, 0.0, 10.0),
        left_leg: Vec3::new(-1.0, 0.0, -1.0),
        right_leg: Vec3::new(1.0, 0.0, 1.0),
    };
}

/// A placed player or armor stand.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prop {
    /// Unique name; names the prop's tracks (`props.<name>.yaw`).
    pub name: String,
    /// Player or armor stand.
    pub kind: PropKind,
    /// Feet position in world blocks.
    pub position: Vec3,
    /// Facing, degrees (Minecraft convention: 0 south, 90 west).
    pub yaw: f32,
    /// Head angles, degrees.
    pub head: Vec3,
    /// Body angles, degrees.
    pub body: Vec3,
    /// Left arm angles, degrees.
    pub left_arm: Vec3,
    /// Right arm angles, degrees.
    pub right_arm: Vec3,
    /// Left leg angles, degrees.
    pub left_leg: Vec3,
    /// Right leg angles, degrees.
    pub right_leg: Vec3,
    /// Player skin file, relative to the project folder (`skins/<file>.png`); empty = the
    /// default skin.
    pub skin: String,
    /// Player arm width.
    pub model: SkinModel,
    /// Armor stand: arms shown.
    pub arms: bool,
    /// Armor stand: base plate shown.
    pub base_plate: bool,
    /// Armor stand: half size.
    pub small: bool,
    /// Players and armor stands: worn and held items (M20 task 6).
    #[serde(skip_serializing_if = "PropEquipment::is_empty")]
    pub equipment: PropEquipment,
    /// Mobs: the variant (`PropKind::variants`; empty or unknown = the default).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub variant: String,
    /// Sheep: the wool's dye colour name (`white`, `light_blue`…; empty = white).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub color: String,
    /// Sheep: sheared.
    #[serde(skip_serializing_if = "is_false")]
    pub sheared: bool,
    /// Mobs: a baby.
    #[serde(skip_serializing_if = "is_false")]
    pub baby: bool,
}

impl Default for Prop {
    fn default() -> Self {
        Self::new(PropKind::Player, "Prop", Vec3::ZERO)
    }
}

impl Prop {
    /// A new prop of `kind` at `position` in its default pose.
    pub fn new(kind: PropKind, name: &str, position: Vec3) -> Self {
        let pose = match kind {
            PropKind::ArmorStand => PropPose::ARMOR_STAND,
            _ => PropPose::default(),
        };
        let mut p = Self {
            name: name.to_owned(),
            kind,
            position,
            yaw: 0.0,
            head: Vec3::ZERO,
            body: Vec3::ZERO,
            left_arm: Vec3::ZERO,
            right_arm: Vec3::ZERO,
            left_leg: Vec3::ZERO,
            right_leg: Vec3::ZERO,
            skin: String::new(),
            model: SkinModel::Classic,
            arms: true,
            base_plate: true,
            small: false,
            equipment: PropEquipment::default(),
            variant: String::new(),
            color: String::new(),
            sheared: false,
            baby: false,
        };
        p.set_pose(pose);
        p
    }

    /// The part angles.
    pub fn pose(&self) -> PropPose {
        PropPose {
            head: self.head,
            body: self.body,
            left_arm: self.left_arm,
            right_arm: self.right_arm,
            left_leg: self.left_leg,
            right_leg: self.right_leg,
        }
    }

    /// Sets the part angles.
    pub fn set_pose(&mut self, pose: PropPose) {
        self.head = pose.head;
        self.body = pose.body;
        self.left_arm = pose.left_arm;
        self.right_arm = pose.right_arm;
        self.left_leg = pose.left_leg;
        self.right_leg = pose.right_leg;
    }
}

/// Whether `name` can name a prop: 1–[`MAX_PROP_NAME`] characters, no `.` (it separates
/// track path parts), no `"` or control characters, not only spaces.
pub fn valid_prop_name(name: &str) -> bool {
    let n = name.chars().count();
    (1..=MAX_PROP_NAME).contains(&n)
        && !name.trim().is_empty()
        && !name.chars().any(|c| c == '.' || c == '"' || c.is_control())
}

/// `base` if unused in `props`, else `"<base> 2"`, `"<base> 3"`…
pub fn unique_prop_name(props: &[Prop], base: &str) -> String {
    let taken = |n: &str| props.iter().any(|p| p.name == n);
    if !taken(base) {
        return base.to_owned();
    }
    (2..)
        .map(|i| format!("{base} {i}"))
        .find(|n| !taken(n))
        .expect("some number is free")
}

/// An animatable field of a prop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PropField {
    /// `position` (vec3, blocks).
    Position,
    /// `yaw` (degrees, wraps).
    Yaw,
    /// `head` (vec3, degrees).
    Head,
    /// `body` (vec3, degrees).
    Body,
    /// `left_arm` (vec3, degrees).
    LeftArm,
    /// `right_arm` (vec3, degrees).
    RightArm,
    /// `left_leg` (vec3, degrees).
    LeftLeg,
    /// `right_leg` (vec3, degrees).
    RightLeg,
}

impl PropField {
    /// Every field, in UI order.
    pub const ALL: [PropField; 8] = [
        PropField::Position,
        PropField::Yaw,
        PropField::Head,
        PropField::Body,
        PropField::LeftArm,
        PropField::RightArm,
        PropField::LeftLeg,
        PropField::RightLeg,
    ];

    /// The name in track paths.
    pub fn key(self) -> &'static str {
        match self {
            PropField::Position => "position",
            PropField::Yaw => "yaw",
            PropField::Head => "head",
            PropField::Body => "body",
            PropField::LeftArm => "left_arm",
            PropField::RightArm => "right_arm",
            PropField::LeftLeg => "left_leg",
            PropField::RightLeg => "right_leg",
        }
    }

    /// The field with this path name.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.key() == key)
    }

    /// Whether the field is a single number (only `yaw`).
    pub fn is_scalar(self) -> bool {
        self == PropField::Yaw
    }

    /// The field's value: a number for `yaw`, else a vector.
    pub fn get(self, p: &Prop) -> Result<f32, Vec3> {
        match self {
            PropField::Yaw => Ok(p.yaw),
            PropField::Position => Err(p.position),
            PropField::Head => Err(p.head),
            PropField::Body => Err(p.body),
            PropField::LeftArm => Err(p.left_arm),
            PropField::RightArm => Err(p.right_arm),
            PropField::LeftLeg => Err(p.left_leg),
            PropField::RightLeg => Err(p.right_leg),
        }
    }

    /// The vector field, `None` for `yaw`.
    pub fn vec3_mut(self, p: &mut Prop) -> Option<&mut Vec3> {
        Some(match self {
            PropField::Yaw => return None,
            PropField::Position => &mut p.position,
            PropField::Head => &mut p.head,
            PropField::Body => &mut p.body,
            PropField::LeftArm => &mut p.left_arm,
            PropField::RightArm => &mut p.right_arm,
            PropField::LeftLeg => &mut p.left_leg,
            PropField::RightLeg => &mut p.right_leg,
        })
    }
}

/// A prop name as a small copyable handle (interned for the process), so
/// [`crate::timeline::Property`] stays `Copy`. Names live as long as the process; a session
/// interns only the names the user types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PropName(u32);

#[derive(Default)]
struct Interner {
    names: Vec<&'static str>,
    ids: HashMap<&'static str, u32>,
    paths: HashMap<(u32, PropField), &'static str>,
}

fn interner() -> &'static Mutex<Interner> {
    static INTERNER: OnceLock<Mutex<Interner>> = OnceLock::new();
    INTERNER.get_or_init(Mutex::default)
}

impl PropName {
    /// The handle of `name`.
    pub fn new(name: &str) -> Self {
        let mut i = interner().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&id) = i.ids.get(name) {
            return Self(id);
        }
        let s: &'static str = Box::leak(name.to_owned().into_boxed_str());
        let id = i.names.len() as u32;
        i.names.push(s);
        i.ids.insert(s, id);
        Self(id)
    }

    /// The name.
    pub fn as_str(self) -> &'static str {
        let i = interner().lock().unwrap_or_else(|e| e.into_inner());
        i.names[self.0 as usize]
    }

    /// `props.<name>.<field>`.
    pub(crate) fn path(self, field: PropField) -> &'static str {
        let mut i = interner().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(p) = i.paths.get(&(self.0, field)) {
            return p;
        }
        let s: &'static str = Box::leak(
            format!("props.{}.{}", i.names[self.0 as usize], field.key()).into_boxed_str(),
        );
        i.paths.insert((self.0, field), s);
        s
    }
}

/// Splits `props.<name>.<field>`.
pub(crate) fn parse_path(path: &str) -> Option<(PropName, PropField)> {
    let rest = path.strip_prefix("props.")?;
    let (name, field) = rest.rsplit_once('.')?;
    let field = PropField::from_key(field)?;
    valid_prop_name(name).then(|| (PropName::new(name), field))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_paths() {
        assert!(valid_prop_name("Steve 2"));
        assert!(!valid_prop_name("a.b") && !valid_prop_name(" ") && !valid_prop_name(""));
        let a = PropName::new("Alex");
        assert_eq!(a, PropName::new("Alex"));
        assert_ne!(a, PropName::new("Steve"));
        assert_eq!(a.as_str(), "Alex");
        assert_eq!(a.path(PropField::LeftArm), "props.Alex.left_arm");
        assert_eq!(
            parse_path("props.Alex.left_arm"),
            Some((a, PropField::LeftArm))
        );
        assert_eq!(parse_path("props.Alex.tail"), None);
        let props = vec![Prop::new(PropKind::Player, "Player", Vec3::ZERO)];
        assert_eq!(unique_prop_name(&props, "Player"), "Player 2");
        assert_eq!(unique_prop_name(&props, "Stand"), "Stand");
    }

    #[test]
    fn stands_start_in_their_default_pose() {
        let s = Prop::new(PropKind::ArmorStand, "Stand", Vec3::ONE);
        assert_eq!(s.pose(), PropPose::ARMOR_STAND);
        assert_eq!(Prop::default().pose(), PropPose::default());
        let mut p = s.clone();
        *PropField::RightArm.vec3_mut(&mut p).unwrap() = Vec3::X;
        assert_eq!(PropField::RightArm.get(&p), Err(Vec3::X));
        assert_eq!(PropField::Yaw.get(&p), Ok(0.0));
    }

    #[test]
    fn mobs_and_equipment() {
        assert!(PropKind::Cow.is_mob() && !PropKind::ArmorStand.is_mob());
        assert_eq!(
            PropKind::Sheep.fields(),
            &[PropField::Position, PropField::Yaw, PropField::Head]
        );
        assert_eq!(PropKind::Player.fields().len(), 8);
        assert_eq!(PropKind::Mooshroom.variants()[0], "red");
        assert_eq!(DyeRgb::parse("#A06540"), Some(DyeRgb([0xA0, 0x65, 0x40])));
        assert_eq!(
            DyeRgb::parse("a06540").map(DyeRgb::to_hex).as_deref(),
            Some("#a06540")
        );
        assert_eq!(DyeRgb::parse("#12345"), None);
        let mut e = PropEquipment::default();
        assert!(e.is_empty());
        *e.item_mut(EquipmentSlot::Chest) = "minecraft:leather_chestplate".into();
        *e.dye_mut(EquipmentSlot::Chest).unwrap() = Some(DyeRgb([1, 2, 3]));
        assert!(e.dye_mut(EquipmentSlot::Mainhand).is_none());
        assert!(!e.is_empty());
        assert_eq!(e.dye(EquipmentSlot::Chest), Some(DyeRgb([1, 2, 3])));

        // In the file: a nested `equipment` table, dyes as hex; defaults left out.
        #[derive(Serialize, Deserialize, PartialEq, Debug)]
        struct File {
            props: Vec<Prop>,
        }
        let mut steve = Prop::new(PropKind::Player, "Steve", Vec3::ZERO);
        steve.equipment = e;
        let mut cow = Prop::new(PropKind::Cow, "Cow", Vec3::ZERO);
        cow.variant = "warm".into();
        cow.baby = true;
        let file = File {
            props: vec![steve, cow],
        };
        let text = toml::to_string(&file).unwrap();
        assert!(text.contains("[props.equipment]"), "{text}");
        assert!(text.contains("chest_dye = \"#010203\""), "{text}");
        assert!(!text.contains("mainhand"), "{text}");
        assert!(!text.contains("sheared"), "{text}");
        assert_eq!(toml::from_str::<File>(&text).unwrap(), file);
    }
}
