//! Props (M17 task 4): players and armor stands placed by hand, saved in the project as
//! `[[props]]` and animated through `props.<name>.<field>` tracks. See
//! `docs/subsystems/scene.md` → "Props".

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
            PropKind::Player => PropPose::default(),
            PropKind::ArmorStand => PropPose::ARMOR_STAND,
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
}
