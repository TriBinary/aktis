//! Animatable fields of the scene's lists (M20 task 3): fog layers and gradient stops by
//! index, material overrides by target. Each gives a [`Property`](super::Property) variant
//! whose path names the list entry: `fog.layers.<i>.<field>`, `sky.gradient.<i>.<field>`
//! and `materials.<target>.<field>`.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::{MAX_FOG_LAYERS, MAX_GRADIENT_STOPS, MaterialOverride, Scene};

use super::Value;

/// An animatable field of a fog layer (`fog.layers.<i>.<field>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LayerField {
    /// `height`: world y of the layer's middle.
    Height,
    /// `thickness`: blocks from the middle to 1/e of its density.
    Thickness,
    /// `density`: extinction per block in the middle.
    Density,
}

impl LayerField {
    /// Every field, in UI order.
    pub const ALL: [LayerField; 3] = [Self::Height, Self::Thickness, Self::Density];

    /// The name in track paths.
    pub fn key(self) -> &'static str {
        match self {
            Self::Height => "height",
            Self::Thickness => "thickness",
            Self::Density => "density",
        }
    }
}

/// An animatable field of a gradient-sky stop (`sky.gradient.<i>.<field>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum StopField {
    /// `elevation`: degrees above the horizon.
    Elevation,
    /// `color` (vec3, linear RGB).
    Color,
}

impl StopField {
    /// Every field, in UI order.
    pub const ALL: [StopField; 2] = [Self::Elevation, Self::Color];

    /// The name in track paths.
    pub fn key(self) -> &'static str {
        match self {
            Self::Elevation => "elevation",
            Self::Color => "color",
        }
    }
}

/// An animatable value of a material override (`materials.<target>.<field>`). Only fields
/// the entry sets are animated; an unset field has no value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MaterialField {
    /// `emission`.
    Emission,
    /// `smoothness`.
    Smoothness,
    /// `metalness`.
    Metalness,
    /// `ior`.
    Ior,
    /// `subsurface`.
    Subsurface,
}

impl MaterialField {
    /// Every field, in UI order.
    pub const ALL: [MaterialField; 5] = [
        Self::Emission,
        Self::Smoothness,
        Self::Metalness,
        Self::Ior,
        Self::Subsurface,
    ];

    /// The name in track paths (and in `[[materials]]`).
    pub fn key(self) -> &'static str {
        match self {
            Self::Emission => "emission",
            Self::Smoothness => "smoothness",
            Self::Metalness => "metalness",
            Self::Ior => "ior",
            Self::Subsurface => "subsurface",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.key() == key)
    }

    /// The field of `m`.
    pub fn get(self, m: &MaterialOverride) -> Option<f32> {
        match self {
            Self::Emission => m.emission,
            Self::Smoothness => m.smoothness,
            Self::Metalness => m.metalness,
            Self::Ior => m.ior,
            Self::Subsurface => m.subsurface,
        }
    }

    fn get_mut(self, m: &mut MaterialOverride) -> &mut Option<f32> {
        match self {
            Self::Emission => &mut m.emission,
            Self::Smoothness => &mut m.smoothness,
            Self::Metalness => &mut m.metalness,
            Self::Ior => &mut m.ior,
            Self::Subsurface => &mut m.subsurface,
        }
    }
}

/// A material override's target in its file form (`minecraft:stone`, `#minecraft:leaves`,
/// `group:glass`) as a small copyable handle, interned for the process like
/// [`crate::PropName`], so [`super::Property`] stays `Copy`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MaterialName(u32);

#[derive(Default)]
struct Interner {
    names: Vec<&'static str>,
    ids: HashMap<&'static str, u32>,
    paths: HashMap<(u32, MaterialField), &'static str>,
}

fn interner() -> &'static Mutex<Interner> {
    static INTERNER: OnceLock<Mutex<Interner>> = OnceLock::new();
    INTERNER.get_or_init(Mutex::default)
}

impl MaterialName {
    /// The handle of the target written `target`.
    pub fn new(target: &str) -> Self {
        let mut i = interner().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&id) = i.ids.get(target) {
            return Self(id);
        }
        let s: &'static str = Box::leak(target.to_owned().into_boxed_str());
        let id = i.names.len() as u32;
        i.names.push(s);
        i.ids.insert(s, id);
        Self(id)
    }

    /// The handle of `m`'s target.
    pub fn of(m: &MaterialOverride) -> Self {
        Self::new(&m.target.to_string())
    }

    /// The target in its file form.
    pub fn as_str(self) -> &'static str {
        let i = interner().lock().unwrap_or_else(|e| e.into_inner());
        i.names[self.0 as usize]
    }

    /// `materials.<target>.<field>`.
    pub(super) fn path(self, field: MaterialField) -> &'static str {
        let mut i = interner().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(p) = i.paths.get(&(self.0, field)) {
            return p;
        }
        let s: &'static str = Box::leak(
            format!("materials.{}.{}", i.names[self.0 as usize], field.key()).into_boxed_str(),
        );
        i.paths.insert((self.0, field), s);
        s
    }

    /// The entry the track drives: the last one with this target (the one that wins).
    pub fn entry(self, scene: &Scene) -> Option<&MaterialOverride> {
        let name = self.as_str();
        scene
            .materials
            .iter()
            .rev()
            .find(|m| m.target.to_string() == name)
    }

    fn entry_mut(self, scene: &mut Scene) -> Option<&mut MaterialOverride> {
        let name = self.as_str();
        scene
            .materials
            .iter_mut()
            .rev()
            .find(|m| m.target.to_string() == name)
    }
}

/// `fog.layers.<i>.<field>` for every possible layer.
const LAYER_PATHS: [[&str; 3]; MAX_FOG_LAYERS] = [
    [
        "fog.layers.0.height",
        "fog.layers.0.thickness",
        "fog.layers.0.density",
    ],
    [
        "fog.layers.1.height",
        "fog.layers.1.thickness",
        "fog.layers.1.density",
    ],
    [
        "fog.layers.2.height",
        "fog.layers.2.thickness",
        "fog.layers.2.density",
    ],
    [
        "fog.layers.3.height",
        "fog.layers.3.thickness",
        "fog.layers.3.density",
    ],
];

/// `sky.gradient.<i>.<field>` for every possible stop.
const STOP_PATHS: [[&str; 2]; MAX_GRADIENT_STOPS] = [
    ["sky.gradient.0.elevation", "sky.gradient.0.color"],
    ["sky.gradient.1.elevation", "sky.gradient.1.color"],
    ["sky.gradient.2.elevation", "sky.gradient.2.color"],
    ["sky.gradient.3.elevation", "sky.gradient.3.color"],
    ["sky.gradient.4.elevation", "sky.gradient.4.color"],
    ["sky.gradient.5.elevation", "sky.gradient.5.color"],
    ["sky.gradient.6.elevation", "sky.gradient.6.color"],
    ["sky.gradient.7.elevation", "sky.gradient.7.color"],
];

pub(super) fn layer_path(i: u8, f: LayerField) -> &'static str {
    LAYER_PATHS[usize::from(i).min(MAX_FOG_LAYERS - 1)][f as usize]
}

pub(super) fn stop_path(i: u8, f: StopField) -> &'static str {
    STOP_PATHS[usize::from(i).min(MAX_GRADIENT_STOPS - 1)][f as usize]
}

/// Splits `fog.layers.<i>.<field>`.
pub(super) fn parse_layer(path: &str) -> Option<(u8, LayerField)> {
    let (i, field) = path.strip_prefix("fog.layers.")?.split_once('.')?;
    let i: u8 = i
        .parse()
        .ok()
        .filter(|&i| usize::from(i) < MAX_FOG_LAYERS)?;
    let f = LayerField::ALL.into_iter().find(|f| f.key() == field)?;
    Some((i, f))
}

/// Splits `sky.gradient.<i>.<field>`.
pub(super) fn parse_stop(path: &str) -> Option<(u8, StopField)> {
    let (i, field) = path.strip_prefix("sky.gradient.")?.split_once('.')?;
    let i: u8 = i
        .parse()
        .ok()
        .filter(|&i| usize::from(i) < MAX_GRADIENT_STOPS)?;
    let f = StopField::ALL.into_iter().find(|f| f.key() == field)?;
    Some((i, f))
}

/// Splits `materials.<target>.<field>` (the target may itself hold dots).
pub(super) fn parse_material(path: &str) -> Option<(MaterialName, MaterialField)> {
    let (target, field) = path.strip_prefix("materials.")?.rsplit_once('.')?;
    let field = MaterialField::from_key(field)?;
    let target = crate::MaterialTarget::parse(target)?;
    Some((MaterialName::new(&target.to_string()), field))
}

pub(super) fn get_layer(scene: &Scene, i: u8, f: LayerField) -> Option<Value> {
    let l = scene.fog.layers.get(usize::from(i))?;
    Some(Value::Scalar(match f {
        LayerField::Height => l.height,
        LayerField::Thickness => l.thickness,
        LayerField::Density => l.density,
    }))
}

pub(super) fn set_layer(scene: &mut Scene, i: u8, f: LayerField, value: Value) {
    let (Some(l), Value::Scalar(x)) = (scene.fog.layers.get_mut(usize::from(i)), value) else {
        return;
    };
    match f {
        LayerField::Height => l.height = x,
        LayerField::Thickness => l.thickness = x,
        LayerField::Density => l.density = x,
    }
}

pub(super) fn get_stop(scene: &Scene, i: u8, f: StopField) -> Option<Value> {
    let s = scene.sky.gradient.get(usize::from(i))?;
    Some(match f {
        StopField::Elevation => Value::Scalar(s.elevation),
        StopField::Color => Value::Vec3(s.color),
    })
}

pub(super) fn set_stop(scene: &mut Scene, i: u8, f: StopField, value: Value) {
    let Some(s) = scene.sky.gradient.get_mut(usize::from(i)) else {
        return;
    };
    match (f, value) {
        (StopField::Elevation, Value::Scalar(x)) => s.elevation = x,
        (StopField::Color, Value::Vec3(v)) => s.color = v,
        _ => {}
    }
}

pub(super) fn get_material(scene: &Scene, n: MaterialName, f: MaterialField) -> Option<Value> {
    f.get(n.entry(scene)?).map(Value::Scalar)
}

pub(super) fn set_material(scene: &mut Scene, n: MaterialName, f: MaterialField, value: Value) {
    if let (Some(m), Value::Scalar(x)) = (n.entry_mut(scene), value) {
        *f.get_mut(m) = Some(x);
    }
}

/// The list properties `scene` has: its fog layers' fields, its gradient stops' fields
/// (whatever the sky model) and the set fields of its material overrides (each target
/// once).
pub(super) fn properties_of(scene: &Scene) -> Vec<super::Property> {
    use super::Property;
    let mut out = Vec::new();
    for i in 0..scene.fog.layers.len().min(MAX_FOG_LAYERS) {
        out.extend(LayerField::ALL.map(|f| Property::FogLayer(i as u8, f)));
    }
    for i in 0..scene.sky.gradient.len().min(MAX_GRADIENT_STOPS) {
        out.extend(StopField::ALL.map(|f| Property::GradientStop(i as u8, f)));
    }
    let names: Vec<MaterialName> = scene.materials.iter().map(MaterialName::of).collect();
    for (k, (m, &n)) in scene.materials.iter().zip(&names).enumerate() {
        // Only the winning (last) entry of a target is animated.
        if names[k + 1..].contains(&n) {
            continue;
        }
        out.extend(
            MaterialField::ALL
                .into_iter()
                .filter(|f| f.get(m).is_some())
                .map(|f| Property::Material(n, f)),
        );
    }
    out
}
