//! Item models: item definitions (`assets/<ns>/items/<id>.json`, 1.21.4+), display transforms
//! and `builtin/generated` sprites extruded into 3D.
//!
//! Aktis reads the item components that change an item's look ([`ItemComponents`], M16
//! task 8) but not the game's runtime state, so [`ItemDefinition::select_with`] follows
//! fixed "neutral" rules for everything else (see `docs/subsystems/assets.md` → "Item
//! models"). Special renderers (chests, banners, heads…) are coded in the game, not in
//! the assets: [`ItemSelection::specials`] names them with their fields and the renderer
//! (`aktis-render`) builds their geometry (M17 task 6).

use std::collections::BTreeMap;

use glam::{Mat3, Mat4, Quat, Vec3};
use serde_json::Value;

use crate::components::ItemComponents;
use crate::model::{Element, Face};
use crate::texture::Image;
use crate::{AssetError, AssetStack, Direction, ResourceLocation};

/// Where an item is shown; picks the model's display transform and `display_context` cases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DisplayContext {
    /// No transform (item display mode `none`).
    None,
    /// Third person, left hand.
    ThirdPersonLeftHand,
    /// Third person, right hand.
    ThirdPersonRightHand,
    /// First person, left hand.
    FirstPersonLeftHand,
    /// First person, right hand.
    FirstPersonRightHand,
    /// On the head.
    Head,
    /// Inventory slot.
    Gui,
    /// Dropped on the ground.
    Ground,
    /// In an item frame.
    Fixed,
    /// On a shelf block (26.x).
    OnShelf,
}

impl DisplayContext {
    /// Every context, in file order.
    pub const ALL: [Self; 10] = [
        Self::None,
        Self::ThirdPersonLeftHand,
        Self::ThirdPersonRightHand,
        Self::FirstPersonLeftHand,
        Self::FirstPersonRightHand,
        Self::Head,
        Self::Gui,
        Self::Ground,
        Self::Fixed,
        Self::OnShelf,
    ];

    /// The name used in model `display` blocks, `display_context` cases and item display
    /// entities' `item_display`.
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::ThirdPersonLeftHand => "thirdperson_lefthand",
            Self::ThirdPersonRightHand => "thirdperson_righthand",
            Self::FirstPersonLeftHand => "firstperson_lefthand",
            Self::FirstPersonRightHand => "firstperson_righthand",
            Self::Head => "head",
            Self::Gui => "gui",
            Self::Ground => "ground",
            Self::Fixed => "fixed",
            Self::OnShelf => "on_shelf",
        }
    }

    /// Parses a name from [`Self::name`].
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == s)
    }
}

/// One `display` entry of a model: rotation (degrees), translation (1/16 block) and scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ItemTransform {
    /// Euler angles in degrees about X, Y, Z.
    pub rotation: Vec3,
    /// Translation in 1/16 block, clamped to ±80 like the game.
    pub translation: Vec3,
    /// Scale, clamped to ±4 like the game.
    pub scale: Vec3,
}

impl Default for ItemTransform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl ItemTransform {
    /// No rotation, no translation, scale 1.
    pub const IDENTITY: Self = Self {
        rotation: Vec3::ZERO,
        translation: Vec3::ZERO,
        scale: Vec3::ONE,
    };

    /// Maps a baked model's block units (0..1) to coordinates **centred on the origin**: the
    /// model is moved so its centre is at 0, scaled, rotated (Z first, then Y, then X, i.e.
    /// `Rx · Ry · Rz`) and translated. The caller places the origin (e.g. an item frame's
    /// centre).
    pub fn matrix(&self) -> Mat4 {
        let r = self.rotation * (std::f32::consts::PI / 180.0);
        let rot =
            Mat3::from_rotation_x(r.x) * Mat3::from_rotation_y(r.y) * Mat3::from_rotation_z(r.z);
        Mat4::from_translation(self.translation / 16.0)
            * Mat4::from_mat3(rot)
            * Mat4::from_scale(self.scale)
            * Mat4::from_translation(Vec3::splat(-0.5))
    }

    fn parse(v: &Value) -> Self {
        let vec = |key: &str, default: Vec3| {
            v.get(key)
                .and_then(Value::as_array)
                .filter(|a| a.len() == 3)
                .map(|a| {
                    Vec3::from_array(std::array::from_fn(|i| {
                        a[i].as_f64().unwrap_or(f64::from(default[i])) as f32
                    }))
                })
                .unwrap_or(default)
        };
        Self {
            rotation: vec("rotation", Vec3::ZERO),
            translation: vec("translation", Vec3::ZERO)
                .clamp(Vec3::splat(-80.0), Vec3::splat(80.0)),
            scale: vec("scale", Vec3::ONE).clamp(Vec3::splat(-4.0), Vec3::splat(4.0)),
        }
    }
}

/// A model's `display` transforms after merging the parent chain (per context, child wins).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DisplayTransforms(pub BTreeMap<DisplayContext, ItemTransform>);

impl DisplayTransforms {
    /// The transform for `context`; identity if the chain doesn't set it (and for `None`).
    pub fn get(&self, context: DisplayContext) -> ItemTransform {
        if context == DisplayContext::None {
            return ItemTransform::IDENTITY;
        }
        self.0.get(&context).copied().unwrap_or_default()
    }

    /// Parses a model's `display` object; unknown contexts are ignored.
    pub(crate) fn parse(v: Option<&Value>) -> Self {
        let Some(obj) = v.and_then(Value::as_object) else {
            return Self::default();
        };
        Self(
            obj.iter()
                .filter_map(|(k, v)| Some((DisplayContext::parse(k)?, ItemTransform::parse(v))))
                .collect(),
        )
    }
}

/// Colour of one tinted layer (`tintindex` N uses the N-th tint of its model), as
/// [`ItemDefinition::select_with`] resolves it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemTint {
    /// A fixed colour.
    Fixed([u8; 3]),
    /// `grass`: the caller's grass colour (no biome colormaps yet).
    Grass,
}

/// A tint as an item definition gives it, before the item's components are known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TintSource {
    /// `constant`, and the `default` of `firework` and `team` (not read from components).
    Constant([u8; 3]),
    /// `grass`.
    Grass,
    /// `dye`: the `dyed_color` component, else `default`.
    Dye([u8; 3]),
    /// `potion`: `potion_contents`' custom colour, else `default`.
    Potion([u8; 3]),
    /// `map_color`: the `map_color` component, else `default`.
    MapColor([u8; 3]),
    /// `custom_model_data`: entry `index` of its colours, else `default`.
    CustomModelData {
        /// Index into `custom_model_data.colors`.
        index: usize,
        /// Colour without that entry.
        default: [u8; 3],
    },
}

impl TintSource {
    /// The colour for an item with `components`.
    pub fn resolve(self, components: &ItemComponents) -> ItemTint {
        ItemTint::Fixed(match self {
            Self::Grass => return ItemTint::Grass,
            Self::Constant(c) => c,
            Self::Dye(d) => components.dyed_color.unwrap_or(d),
            Self::Potion(d) => components.potion_color.unwrap_or(d),
            Self::MapColor(d) => components.map_color.unwrap_or(d),
            Self::CustomModelData { index, default } => components
                .custom_model_data
                .colors
                .get(index)
                .copied()
                .unwrap_or(default),
        })
    }
}

/// A node of an item definition's model tree.
#[derive(Debug, Clone, PartialEq)]
pub enum ItemModel {
    /// `model`: a model file with per-layer tints (`None` = untinted, e.g. unknown kinds).
    Model {
        /// Model location.
        model: ResourceLocation,
        /// Tints by tint index.
        tints: Vec<Option<TintSource>>,
    },
    /// `composite`: all sub-models together.
    Composite(Vec<ItemModel>),
    /// `condition`: a boolean property.
    Condition {
        /// Property name without the `minecraft:` prefix.
        property: String,
        /// `index` (`custom_model_data`; default 0).
        index: usize,
        /// `component` (`has_component`).
        component: Option<String>,
        /// Model when true.
        on_true: Box<ItemModel>,
        /// Model when false.
        on_false: Box<ItemModel>,
    },
    /// `select`: cases keyed by a property's value.
    Select {
        /// Property name without the `minecraft:` prefix.
        property: String,
        /// `index` (`custom_model_data`; default 0).
        index: usize,
        /// `(when values, model)`; `when` may list several values.
        cases: Vec<(Vec<String>, ItemModel)>,
        /// Model when no case matches.
        fallback: Option<Box<ItemModel>>,
    },
    /// `range_dispatch`: entries keyed by a numeric property's threshold.
    RangeDispatch {
        /// Property name without the `minecraft:` prefix.
        property: String,
        /// `index` (`custom_model_data`; default 0).
        index: usize,
        /// `scale` the value is multiplied by (default 1).
        scale: f32,
        /// `(threshold, model)` in file order.
        entries: Vec<(f32, ItemModel)>,
        /// Model below every threshold.
        fallback: Option<Box<ItemModel>>,
    },
    /// `special`: a renderer coded in the game (chest, banner, head…).
    Special(SpecialModel),
    /// Any node with a `transformation`: the node, its geometry moved by the matrix.
    Transformed {
        /// The node's `transformation` (block units, applied before the display transform).
        transformation: Mat4,
        /// The node itself.
        model: Box<ItemModel>,
    },
    /// `bundle/selected_item`: the item selected in a bundle (none without components).
    BundleSelectedItem,
    /// `empty`: nothing.
    Empty,
    /// A type Aktis doesn't know.
    Unknown(String),
}

/// A `special` node: the game's coded renderer and the model whose display transforms it
/// uses.
#[derive(Debug, Clone, PartialEq)]
pub struct SpecialModel {
    /// The renderer's `model.type` without the `minecraft:` prefix (e.g. `chest`).
    pub kind: String,
    /// The renderer's other string fields (`texture`, `color`, `kind`, `pose`…).
    pub fields: BTreeMap<String, String>,
    /// `base`: the model giving the display transforms (`None` if missing).
    pub base: Option<ResourceLocation>,
}

/// A model to draw for an item, with the tints of its layers.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemModelRef {
    /// Model location (bake with `ModelBaker::bake_item`).
    pub model: ResourceLocation,
    /// Tints by tint index.
    pub tints: Vec<Option<ItemTint>>,
    /// The `transformation`s of the nodes above it, multiplied (identity without any).
    pub transform: Mat4,
}

/// A special renderer to draw for an item.
#[derive(Debug, Clone, PartialEq)]
pub struct SpecialRef {
    /// The renderer and its fields.
    pub special: SpecialModel,
    /// The `transformation`s of the nodes above it, multiplied (identity without any).
    pub transform: Mat4,
}

/// Result of [`ItemDefinition::select`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ItemSelection {
    /// Models to draw, each with its own transform.
    pub models: Vec<ItemModelRef>,
    /// Special renderers met on the way (the renderer draws those it knows).
    pub specials: Vec<SpecialRef>,
    /// Unknown node types met on the way (not drawn).
    pub unsupported: Vec<String>,
}

/// A parsed `items/<id>.json`.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemDefinition {
    /// The root of the model tree.
    pub model: ItemModel,
}

impl ItemDefinition {
    /// Loads `assets/<ns>/items/<path>.json` from the stack.
    pub fn load(stack: &AssetStack, item: &ResourceLocation) -> Result<Self, AssetError> {
        let bytes = stack.read_asset(item, "items", "json")?;
        Self::parse(&item.to_string(), &bytes)
    }

    /// Parses an item definition; `name` is used in errors.
    pub fn parse(name: &str, json: &[u8]) -> Result<Self, AssetError> {
        let json = json.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(json);
        let v: Value =
            serde_json::from_slice(json).map_err(|e| AssetError::Json(name.into(), e))?;
        let model = v.get("model").ok_or_else(|| AssetError::InvalidAsset {
            name: name.to_owned(),
            reason: "no `model`".into(),
        })?;
        let model = parse_model(model).map_err(|reason| AssetError::InvalidAsset {
            name: name.to_owned(),
            reason,
        })?;
        Ok(Self { model })
    }

    /// The models to draw in `context` for a plain item (no components); see
    /// [`Self::select_with`].
    pub fn select(&self, context: DisplayContext) -> ItemSelection {
        self.select_with(context, &ItemComponents::default())
    }

    /// The models to draw in `context` for an item with `components`:
    ///
    /// | Node | Picks |
    /// |---|---|
    /// | `condition` on `custom_model_data` | flag `index` (missing: false) |
    /// | `condition` on `has_component` | whether `component` is present |
    /// | other `condition` | `on_false` |
    /// | `select` on `display_context` | the case listing `context`, else the fallback |
    /// | `select` on `custom_model_data` | the case listing string `index`, else the fallback |
    /// | other `select` | the fallback (none: nothing) |
    /// | `range_dispatch` | the entry with the highest threshold ≤ the value (float `index` × `scale` for `custom_model_data`, else 0), else the fallback |
    /// | `composite` | every sub-model |
    /// | `special` | listed in `specials` |
    /// | unknown | nothing; listed in `unsupported` |
    /// | any node's `transformation` | multiplied into the transforms below it |
    /// | `bundle/selected_item`, `empty` | nothing |
    ///
    /// Tints are resolved with the components ([`TintSource::resolve`]).
    pub fn select_with(
        &self,
        context: DisplayContext,
        components: &ItemComponents,
    ) -> ItemSelection {
        let mut out = ItemSelection::default();
        collect(&self.model, context, components, Mat4::IDENTITY, &mut out);
        out
    }
}

fn collect(
    m: &ItemModel,
    ctx: DisplayContext,
    c: &ItemComponents,
    transform: Mat4,
    out: &mut ItemSelection,
) {
    let collect = |m: &ItemModel, out: &mut ItemSelection| collect(m, ctx, c, transform, out);
    match m {
        ItemModel::Model { model, tints } => out.models.push(ItemModelRef {
            model: model.clone(),
            tints: tints.iter().map(|t| t.map(|t| t.resolve(c))).collect(),
            transform,
        }),
        ItemModel::Composite(ms) => ms.iter().for_each(|m| collect(m, out)),
        ItemModel::Transformed {
            transformation,
            model,
        } => self::collect(model, ctx, c, transform * *transformation, out),
        ItemModel::Condition {
            property,
            index,
            component,
            on_true,
            on_false,
        } => {
            let value = match property.as_str() {
                "custom_model_data" => c
                    .custom_model_data
                    .flags
                    .get(*index)
                    .copied()
                    .unwrap_or(false),
                "has_component" => component.as_deref().is_some_and(|n| c.has(n)),
                _ => false,
            };
            collect(if value { on_true } else { on_false }, out);
        }
        ItemModel::Select {
            property,
            index,
            cases,
            fallback,
        } => {
            let key = match property.as_str() {
                "display_context" => Some(ctx.name()),
                "custom_model_data" => c.custom_model_data.strings.get(*index).map(String::as_str),
                _ => None,
            };
            let case = key.and_then(|k| cases.iter().find(|(when, _)| when.iter().any(|w| w == k)));
            match (case, fallback) {
                (Some((_, m)), _) => collect(m, out),
                (None, Some(f)) => collect(f, out),
                (None, None) => {}
            }
        }
        ItemModel::RangeDispatch {
            property,
            index,
            scale,
            entries,
            fallback,
        } => {
            let value = match property.as_str() {
                "custom_model_data" => {
                    c.custom_model_data
                        .floats
                        .get(*index)
                        .copied()
                        .unwrap_or(0.0)
                        * scale
                }
                _ => 0.0,
            };
            let entry = entries
                .iter()
                .filter(|(t, _)| *t <= value)
                .max_by(|a, b| a.0.total_cmp(&b.0));
            match (entry, fallback) {
                (Some((_, m)), _) => collect(m, out),
                (None, Some(f)) => collect(f, out),
                (None, None) => {}
            }
        }
        ItemModel::Special(special) => out.specials.push(SpecialRef {
            special: special.clone(),
            transform,
        }),
        ItemModel::Unknown(t) => out.unsupported.push(t.clone()),
        ItemModel::BundleSelectedItem | ItemModel::Empty => {}
    }
}

fn strip_ns(s: &str) -> &str {
    s.strip_prefix("minecraft:").unwrap_or(s)
}

fn parse_model(v: &Value) -> Result<ItemModel, String> {
    let node = parse_node(v)?;
    Ok(match v.get("transformation") {
        Some(t) => ItemModel::Transformed {
            transformation: parse_transformation(t)
                .ok_or("`transformation` is neither a matrix nor a decomposed transform")?,
            model: Box::new(node),
        },
        None => node,
    })
}

/// A `transformation`: 16 numbers (a row-major matrix) or `{translation, left_rotation,
/// scale, right_rotation}` (`T · L · S · R`), rotations as `[x, y, z, w]` quaternions or
/// `{axis, angle}` (radians).
fn parse_transformation(v: &Value) -> Option<Mat4> {
    let nums = |v: &Value| -> Option<Vec<f32>> {
        v.as_array()?
            .iter()
            .map(|x| x.as_f64().map(|x| x as f32))
            .collect()
    };
    if let Some(m) = nums(v).filter(|m| m.len() == 16) {
        return Some(Mat4::from_cols_slice(&m).transpose());
    }
    let obj = v.as_object()?;
    let vec3 = |key: &str, default: Vec3| -> Option<Vec3> {
        match obj.get(key) {
            None => Some(default),
            Some(v) => nums(v)
                .filter(|a| a.len() == 3)
                .map(|a| Vec3::new(a[0], a[1], a[2])),
        }
    };
    let rotation = |key: &str| -> Option<Quat> {
        match obj.get(key) {
            None => Some(Quat::IDENTITY),
            Some(v @ Value::Array(_)) => nums(v)
                .filter(|a| a.len() == 4)
                .map(|a| Quat::from_xyzw(a[0], a[1], a[2], a[3]).normalize()),
            Some(v) => {
                let axis = nums(v.get("axis")?).filter(|a| a.len() == 3)?;
                let angle = v.get("angle")?.as_f64()? as f32;
                Some(Quat::from_axis_angle(
                    Vec3::new(axis[0], axis[1], axis[2]).normalize_or_zero(),
                    angle,
                ))
            }
        }
    };
    Some(
        Mat4::from_translation(vec3("translation", Vec3::ZERO)?)
            * Mat4::from_quat(rotation("left_rotation")?)
            * Mat4::from_scale(vec3("scale", Vec3::ONE)?)
            * Mat4::from_quat(rotation("right_rotation")?),
    )
}

fn parse_node(v: &Value) -> Result<ItemModel, String> {
    let ty = v
        .get("type")
        .and_then(Value::as_str)
        .ok_or("model node without `type`")?;
    let sub = |key: &str| -> Result<ItemModel, String> {
        parse_model(v.get(key).ok_or(format!("`{ty}` without `{key}`"))?)
    };
    let opt = |key: &str| -> Result<Option<Box<ItemModel>>, String> {
        v.get(key).map(|m| parse_model(m).map(Box::new)).transpose()
    };
    let index = v.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
    let property = || {
        v.get("property")
            .and_then(Value::as_str)
            .map(|p| strip_ns(p).to_owned())
            .ok_or(format!("`{ty}` without `property`"))
    };
    Ok(match strip_ns(ty) {
        "model" => {
            let loc = v
                .get("model")
                .and_then(Value::as_str)
                .ok_or("`model` without a model location")?;
            ItemModel::Model {
                model: ResourceLocation::parse(loc).map_err(|e| e.to_string())?,
                tints: v
                    .get("tints")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().map(parse_tint).collect())
                    .unwrap_or_default(),
            }
        }
        "composite" => ItemModel::Composite(
            v.get("models")
                .and_then(Value::as_array)
                .ok_or("`composite` without `models`")?
                .iter()
                .map(parse_model)
                .collect::<Result<_, _>>()?,
        ),
        "condition" => ItemModel::Condition {
            property: property()?,
            index,
            component: v
                .get("component")
                .and_then(Value::as_str)
                .map(str::to_owned),
            on_true: Box::new(sub("on_true")?),
            on_false: Box::new(sub("on_false")?),
        },
        "select" => {
            let mut cases = Vec::new();
            for c in v
                .get("cases")
                .and_then(Value::as_array)
                .ok_or("`select` without `cases`")?
            {
                let when = match c.get("when") {
                    Some(Value::Array(a)) => a.iter().map(value_text).collect(),
                    Some(w) => vec![value_text(w)],
                    None => return Err("`select` case without `when`".into()),
                };
                cases.push((
                    when,
                    parse_model(c.get("model").ok_or("case without `model`")?)?,
                ));
            }
            ItemModel::Select {
                property: property()?,
                index,
                cases,
                fallback: opt("fallback")?,
            }
        }
        "range_dispatch" => {
            let mut entries = Vec::new();
            for e in v
                .get("entries")
                .and_then(Value::as_array)
                .ok_or("`range_dispatch` without `entries`")?
            {
                let t = e
                    .get("threshold")
                    .and_then(Value::as_f64)
                    .ok_or("entry without `threshold`")? as f32;
                entries.push((
                    t,
                    parse_model(e.get("model").ok_or("entry without `model`")?)?,
                ));
            }
            ItemModel::RangeDispatch {
                property: property()?,
                index,
                scale: v.get("scale").and_then(Value::as_f64).unwrap_or(1.0) as f32,
                entries,
                fallback: opt("fallback")?,
            }
        }
        "special" => {
            let model = v.get("model").ok_or("`special` without `model`")?;
            let kind = model
                .get("type")
                .and_then(Value::as_str)
                .ok_or("`special` without `model.type`")?;
            let fields = model
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(k, _)| k.as_str() != "type")
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                .collect();
            ItemModel::Special(SpecialModel {
                kind: strip_ns(kind).to_owned(),
                fields,
                base: v
                    .get("base")
                    .and_then(Value::as_str)
                    .and_then(|b| ResourceLocation::parse(b).ok()),
            })
        }
        "bundle/selected_item" => ItemModel::BundleSelectedItem,
        "empty" => ItemModel::Empty,
        _ => ItemModel::Unknown(ty.to_owned()),
    })
}

/// A `when` value as text (strings as they are, numbers and booleans printed).
fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn parse_tint(v: &Value) -> Option<TintSource> {
    let ty = v.get("type").and_then(Value::as_str).map(strip_ns)?;
    let default = || parse_color(v.get("default")?);
    match ty {
        "grass" => Some(TintSource::Grass),
        "constant" => parse_color(v.get("value")?).map(TintSource::Constant),
        "dye" => default().map(TintSource::Dye),
        "potion" => default().map(TintSource::Potion),
        "map_color" => default().map(TintSource::MapColor),
        "custom_model_data" => default().map(|default| TintSource::CustomModelData {
            index: v.get("index").and_then(Value::as_u64).unwrap_or(0) as usize,
            default,
        }),
        "firework" | "team" => default().map(TintSource::Constant),
        other => {
            log::debug!("unknown item tint type `{other}`");
            None
        }
    }
}

/// A colour as an (A)RGB integer or an `[r, g, b]` list of 0..1 floats.
fn parse_color(v: &Value) -> Option<[u8; 3]> {
    if let Some(i) = v.as_i64() {
        let c = i as u32;
        return Some([(c >> 16) as u8, (c >> 8) as u8, c as u8]);
    }
    let a = v.as_array().filter(|a| a.len() == 3)?;
    let mut rgb = [0u8; 3];
    for (o, c) in rgb.iter_mut().zip(a) {
        *o = (c.as_f64()?.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    Some(rgb)
}

// ---------- builtin/generated ----------

/// Depth offset between the front/back faces of successive layers (JSON units), so overlay
/// layers don't sit in the same plane as the layer below.
pub(crate) const LAYER_OFFSET: f32 = 0.01;

/// Elements of an extruded `builtin/generated` sprite with `layers` (`layer0`, `layer1`…;
/// `None` = unreadable, treated as fully opaque). Each layer gets a front (south) and back
/// (north) face over the whole 16×16 square, 1/16 thick (z 7.5–8.5, layer N pushed out by
/// N × [`LAYER_OFFSET`]), tint index N. Side faces follow the outline of the union of all
/// layers' opaque pixels (alpha > 0), textured with the topmost opaque layer at each pixel
/// and merged into runs along rows and columns.
pub(crate) fn generated_elements(layers: &[Option<Image>]) -> Vec<Element> {
    let mut elements = Vec::new();
    if layers.is_empty() {
        return elements;
    }
    let face = |layer: usize, uv: [f32; 4]| Face {
        uv: Some(uv),
        texture: format!("#layer{layer}"),
        cull_face: None,
        rotation: 0,
        tint_index: Some(layer as i32),
    };
    let element = |from: Vec3, to: Vec3, faces: Vec<(Direction, Face)>| Element {
        from,
        to,
        rotation: None,
        shade: Some(None),
        light_emission: 0,
        faces,
    };
    for l in 0..layers.len() {
        let off = l as f32 * LAYER_OFFSET;
        elements.push(element(
            Vec3::new(0.0, 0.0, 7.5 - off),
            Vec3::new(16.0, 16.0, 8.5 + off),
            vec![
                // Seen from the back the sprite is mirrored, as through a window.
                (Direction::North, face(l, [16.0, 0.0, 0.0, 16.0])),
                (Direction::South, face(l, [0.0, 0.0, 16.0, 16.0])),
            ],
        ));
    }

    // Pixel grid: the largest layer; smaller layers are sampled nearest.
    let w = layers
        .iter()
        .map(|l| l.as_ref().map_or(16, |i| i.width))
        .max()
        .unwrap_or(16);
    let h = layers
        .iter()
        .map(|l| l.as_ref().map_or(16, |i| i.height))
        .max()
        .unwrap_or(16);
    if w == 0 || h == 0 {
        return elements;
    }
    // Topmost opaque layer per pixel.
    let top: Vec<Option<usize>> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .map(|(x, y)| {
            (0..layers.len()).rev().find(|&l| match &layers[l] {
                None => true,
                Some(img) if img.width == 0 || img.height == 0 => false,
                Some(img) => {
                    let (ix, iy) = (x * img.width / w, y * img.height / h);
                    img.rgba[((iy * img.width + ix) * 4 + 3) as usize] > 0
                }
            })
        })
        .collect();
    let at = |x: i64, y: i64| -> Option<usize> {
        if x < 0 || y < 0 || x >= i64::from(w) || y >= i64::from(h) {
            None
        } else {
            top[(y as u32 * w + x as u32) as usize]
        }
    };
    let (pw, ph) = (16.0 / w as f32, 16.0 / h as f32);
    // Side faces sample one texel across the thickness: its middle half, so filtering
    // can't reach the neighbouring texel.
    let mid = |i: u32, p: f32| ((i as f32 + 0.25) * p, (i as f32 + 0.75) * p);

    // Up/down edges: runs along rows.
    for (dir, dy) in [(Direction::Up, -1i64), (Direction::Down, 1)] {
        for y in 0..h {
            let mut x = 0;
            while x < w {
                let edge = |x: u32| {
                    at(x as i64, y as i64).filter(|_| at(x as i64, y as i64 + dy).is_none())
                };
                let Some(l) = edge(x) else {
                    x += 1;
                    continue;
                };
                let x0 = x;
                while x < w && edge(x) == Some(l) {
                    x += 1;
                }
                let py = if dir == Direction::Up {
                    16.0 - y as f32 * ph
                } else {
                    16.0 - (y + 1) as f32 * ph
                };
                let (v0, v1) = mid(y, ph);
                elements.push(element(
                    Vec3::new(x0 as f32 * pw, py, 7.5),
                    Vec3::new(x as f32 * pw, py, 8.5),
                    vec![(dir, face(l, [x0 as f32 * pw, v0, x as f32 * pw, v1]))],
                ));
            }
        }
    }
    // West/east edges: runs along columns.
    for (dir, dx) in [(Direction::West, -1i64), (Direction::East, 1)] {
        for x in 0..w {
            let mut y = 0;
            while y < h {
                let edge = |y: u32| {
                    at(x as i64, y as i64).filter(|_| at(x as i64 + dx, y as i64).is_none())
                };
                let Some(l) = edge(y) else {
                    y += 1;
                    continue;
                };
                let y0 = y;
                while y < h && edge(y) == Some(l) {
                    y += 1;
                }
                let px = if dir == Direction::West {
                    x as f32 * pw
                } else {
                    (x + 1) as f32 * pw
                };
                let (u0, u1) = mid(x, pw);
                elements.push(element(
                    Vec3::new(px, 16.0 - y as f32 * ph, 7.5),
                    Vec3::new(px, 16.0 - y0 as f32 * ph, 8.5),
                    vec![(dir, face(l, [u0, y0 as f32 * ph, u1, y as f32 * ph]))],
                ));
            }
        }
    }
    elements
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AssetSource, BakedQuad, ModelBaker};
    use glam::Vec4Swizzles;
    use std::path::PathBuf;

    /// A folder resource pack in a temp dir.
    struct Pack(PathBuf);

    impl Pack {
        fn new(tag: &str) -> Self {
            use std::sync::atomic::{AtomicU32, Ordering};
            static N: AtomicU32 = AtomicU32::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let root =
                std::env::temp_dir().join(format!("aktis-item-{tag}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            std::fs::write(root.join("pack.mcmeta"), r#"{"pack":{"description":""}}"#).unwrap();
            Self(root)
        }

        fn file(&self, path: &str, data: &[u8]) {
            let p = self.0.join("assets/minecraft").join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, data).unwrap();
        }

        fn model(&self, name: &str, json: &str) {
            self.file(&format!("models/{name}.json"), json.as_bytes());
        }

        /// A PNG whose pixel (x, y) is opaque white where `mask[y][x] == b'#'`, else clear.
        fn png(&self, name: &str, mask: &[&str]) {
            let (w, h) = (mask[0].len() as u32, mask.len() as u32);
            let img = image::RgbaImage::from_fn(w, h, |x, y| {
                let on = mask[y as usize].as_bytes()[x as usize] == b'#';
                image::Rgba(if on { [255; 4] } else { [0; 4] })
            });
            let p = self.0.join(format!("assets/minecraft/textures/{name}.png"));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            img.save(p).unwrap();
        }

        fn stack(&self) -> AssetStack {
            let mut s = AssetStack::new();
            s.push(AssetSource::ResourcePack(self.0.clone())).unwrap();
            s
        }
    }

    impl Drop for Pack {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn loc(s: &str) -> ResourceLocation {
        ResourceLocation::parse(s).unwrap()
    }

    fn def(json: &str) -> ItemDefinition {
        ItemDefinition::parse("test", json.as_bytes()).unwrap()
    }

    fn names(sel: &ItemSelection) -> Vec<String> {
        sel.models.iter().map(|m| m.model.to_string()).collect()
    }

    fn model(name: &str) -> String {
        format!(r#"{{"type": "minecraft:model", "model": "{name}"}}"#)
    }

    #[test]
    fn plain_model_and_tints() {
        let d = def(
            r#"{"model": {"type": "minecraft:model", "model": "minecraft:item/potion",
            "tints": [
                {"type": "minecraft:potion", "default": -13083194},
                {"type": "minecraft:constant", "value": [1.0, 0.5, 0.0]},
                {"type": "minecraft:grass", "temperature": 0.5, "downfall": 1.0},
                {"type": "minecraft:dye", "default": -6265536},
                {"type": "minecraft:mystery"}
            ]}}"#,
        );
        let sel = d.select(DisplayContext::Fixed);
        assert_eq!(names(&sel), ["minecraft:item/potion"]);
        assert!(sel.unsupported.is_empty());
        // -13083194 = 0xFF385DC6; -6265536 = 0xFFA06540.
        assert_eq!(
            sel.models[0].tints,
            [
                Some(ItemTint::Fixed([0x38, 0x5D, 0xC6])),
                Some(ItemTint::Fixed([255, 128, 0])),
                Some(ItemTint::Grass),
                Some(ItemTint::Fixed([0xA0, 0x65, 0x40])),
                None,
            ]
        );
    }

    #[test]
    fn neutral_branches() {
        let d = def(&format!(
            r#"{{"model": {{"type": "minecraft:composite", "models": [
                {{"type": "minecraft:condition", "property": "minecraft:using_item",
                  "on_true": {}, "on_false": {}}},
                {{"type": "minecraft:select", "property": "minecraft:display_context",
                  "cases": [{{"when": ["gui", "fixed"], "model": {}}},
                            {{"when": "ground", "model": {}}}],
                  "fallback": {}}},
                {{"type": "minecraft:range_dispatch", "property": "minecraft:time", "scale": 2,
                  "entries": [{{"threshold": 0.5, "model": {}}},
                              {{"threshold": 0.0, "model": {}}},
                              {{"threshold": -1.0, "model": {}}}]}},
                {{"type": "minecraft:select", "property": "minecraft:trim_material",
                  "cases": [{{"when": "minecraft:gold", "model": {}}}]}},
                {{"type": "minecraft:special", "base": "minecraft:item/chest",
                  "model": {{"type": "minecraft:chest", "texture": "minecraft:normal"}}}},
                {{"type": "minecraft:bundle/selected_item"}},
                {{"type": "minecraft:empty"}},
                {{"type": "minecraft:future_thing"}}
            ]}}}}"#,
            model("a/used"),
            model("a/idle"),
            model("b/framed"),
            model("b/ground"),
            model("b/hand"),
            model("c/half"),
            model("c/zero"),
            model("c/neg"),
            model("d/gold"),
        ));
        let sel = d.select(DisplayContext::Fixed);
        assert_eq!(
            names(&sel),
            ["minecraft:a/idle", "minecraft:b/framed", "minecraft:c/zero"]
        );
        assert_eq!(sel.unsupported, ["minecraft:future_thing"]);
        assert_eq!(sel.specials.len(), 1);
        let chest = &sel.specials[0].special;
        assert_eq!(chest.kind, "chest");
        assert_eq!(chest.fields["texture"], "minecraft:normal");
        assert_eq!(
            chest.base.as_ref().unwrap().to_string(),
            "minecraft:item/chest"
        );
        assert_eq!(
            names(&d.select(DisplayContext::Ground))[1],
            "minecraft:b/ground"
        );
        assert_eq!(
            names(&d.select(DisplayContext::Head))[1],
            "minecraft:b/hand"
        );

        // Range dispatch below every threshold → fallback; without one → nothing.
        let r = |fallback: &str| {
            def(&format!(
                r#"{{"model": {{"type": "range_dispatch", "property": "use_duration",
                    "entries": [{{"threshold": 1.0, "model": {}}}]{fallback}}}}}"#,
                model("x/one")
            ))
            .select(DisplayContext::Fixed)
        };
        assert_eq!(
            names(&r(&format!(r#", "fallback": {}"#, model("x/fb")))),
            ["minecraft:x/fb"]
        );
        assert!(r("").models.is_empty());
    }

    #[test]
    fn components_pick_branches_and_tints() {
        let d = def(&format!(
            r#"{{"model": {{"type": "minecraft:composite", "models": [
                {{"type": "condition", "property": "minecraft:custom_model_data", "index": 1,
                  "on_true": {}, "on_false": {}}},
                {{"type": "condition", "property": "has_component",
                  "component": "minecraft:dyed_color", "on_true": {}, "on_false": {}}},
                {{"type": "select", "property": "custom_model_data",
                  "cases": [{{"when": "ruby", "model": {}}}], "fallback": {}}},
                {{"type": "range_dispatch", "property": "custom_model_data", "scale": 2,
                  "entries": [{{"threshold": 1.0, "model": {}}},
                              {{"threshold": 5.0, "model": {}}}], "fallback": {}}},
                {{"type": "model", "model": "t/tinted", "tints": [
                  {{"type": "dye", "default": -6265536}},
                  {{"type": "custom_model_data", "index": 1, "default": 255}},
                  {{"type": "potion", "default": 0}},
                  {{"type": "map_color", "default": 0}}]}}
            ]}}}}"#,
            model("a/flag"),
            model("a/plain"),
            model("b/dyed"),
            model("b/undyed"),
            model("c/ruby"),
            model("c/other"),
            model("d/one"),
            model("d/five"),
            model("d/none"),
        ));
        // A plain item takes every neutral branch and the defaults.
        let plain = d.select(DisplayContext::Fixed);
        assert_eq!(
            names(&plain),
            [
                "minecraft:a/plain",
                "minecraft:b/undyed",
                "minecraft:c/other",
                "minecraft:d/none",
                "minecraft:t/tinted"
            ]
        );
        assert_eq!(
            plain.models[4].tints,
            [
                Some(ItemTint::Fixed([0xA0, 0x65, 0x40])),
                Some(ItemTint::Fixed([0, 0, 255])),
                Some(ItemTint::Fixed([0; 3])),
                Some(ItemTint::Fixed([0; 3])),
            ]
        );
        let c = ItemComponents {
            dyed_color: Some([1, 2, 3]),
            custom_model_data: crate::CustomModelData {
                floats: vec![1.5],
                flags: vec![false, true],
                strings: vec!["ruby".into()],
                colors: vec![[9, 9, 9], [4, 5, 6]],
            },
            map_color: Some([7, 7, 7]),
            potion_color: Some([8, 8, 8]),
            present: ["minecraft:dyed_color".to_owned()].into(),
            ..Default::default()
        };
        let sel = d.select_with(DisplayContext::Fixed, &c);
        // 1.5 × scale 2 = 3: the entry at 1 (5 is too high).
        assert_eq!(
            names(&sel),
            [
                "minecraft:a/flag",
                "minecraft:b/dyed",
                "minecraft:c/ruby",
                "minecraft:d/one",
                "minecraft:t/tinted"
            ]
        );
        assert_eq!(
            sel.models[4].tints,
            [[1, 2, 3], [4, 5, 6], [8, 8, 8], [7, 7, 7]].map(|c| Some(ItemTint::Fixed(c)))
        );
    }

    #[test]
    fn invalid_definitions() {
        for bad in [
            r#"{}"#,
            r#"{"model": {"model": "x"}}"#,
            r#"{"model": {"type": "minecraft:model"}}"#,
            r#"{"model": {"type": "minecraft:model", "model": "Bad Name"}}"#,
            r#"{"model": {"type": "minecraft:condition", "property": "broken",
                "on_true": {"type": "empty"}}}"#,
            r#"{"model": {"type": "minecraft:select", "property": "x",
                "cases": [{"model": {"type": "empty"}}]}}"#,
            r#"{"model": {"type": "minecraft:range_dispatch", "property": "x",
                "entries": [{"model": {"type": "empty"}}]}}"#,
            r#"{"model": {"type": "minecraft:special", "base": "x"}}"#,
            r#"{"model": {"type": "minecraft:empty", "transformation": {"scale": 2}}}"#,
        ] {
            assert!(
                matches!(
                    ItemDefinition::parse("t", bad.as_bytes()),
                    Err(AssetError::InvalidAsset { .. })
                ),
                "{bad}"
            );
        }
        assert!(matches!(
            ItemDefinition::parse("t", b"{"),
            Err(AssetError::Json(..))
        ));
    }

    #[test]
    fn transformations_apply_to_their_subtrees() {
        // The 26.x bed: the foot one block south of the head; a shield's flip on a
        // condition reaches the special node under it.
        let d = def(r#"{"model": {"type": "minecraft:composite", "models": [
            {"type": "minecraft:model", "model": "minecraft:block/red_bed_head"},
            {"type": "minecraft:model", "model": "minecraft:block/red_bed_foot",
             "transformation": {"left_rotation": [0, 0, 0, 1], "right_rotation": [0, 0, 0, 1],
                                "scale": [1, 1, 1], "translation": [0, 0, 1]}},
            {"type": "minecraft:condition", "property": "minecraft:using_item",
             "on_false": {"type": "minecraft:special", "base": "minecraft:item/shield",
                          "model": {"type": "minecraft:shield"}},
             "on_true": {"type": "minecraft:empty"},
             "transformation": {"scale": [1, -1, -1]}},
            {"type": "minecraft:model", "model": "minecraft:item/turned",
             "transformation": {"left_rotation": {"axis": [0, 1, 0], "angle": 1.5707964},
                                "translation": [0.5, 0, 0]}},
            {"type": "minecraft:model", "model": "minecraft:item/matrix",
             "transformation": [1, 0, 0, 2, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]}
        ]}}"#);
        let sel = d.select(DisplayContext::Gui);
        assert_eq!(sel.models[0].transform, Mat4::IDENTITY);
        let foot = sel.models[1].transform;
        assert!(foot.transform_point3(Vec3::ZERO).abs_diff_eq(Vec3::Z, 1e-6));
        let shield = &sel.specials[0];
        assert_eq!(shield.special.kind, "shield");
        assert!(
            shield
                .transform
                .transform_point3(Vec3::ONE)
                .abs_diff_eq(Vec3::new(1.0, -1.0, -1.0), 1e-6)
        );
        let turned = sel.models[2].transform.transform_point3(Vec3::X);
        assert!(
            turned.abs_diff_eq(Vec3::new(0.5, 0.0, -1.0), 1e-5),
            "{turned}"
        );
        let moved = sel.models[3].transform.transform_point3(Vec3::ZERO);
        assert!(moved.abs_diff_eq(Vec3::new(2.0, 0.0, 0.0), 1e-6), "{moved}");
    }

    #[test]
    fn display_transform_matrix() {
        let t = ItemTransform::parse(&serde_json::json!({
            "rotation": [0, 90, 0], "translation": [16, 0, 200], "scale": [0.5, 0.5, 9]
        }));
        assert_eq!(t.translation, Vec3::new(16.0, 0.0, 80.0));
        assert_eq!(t.scale, Vec3::new(0.5, 0.5, 4.0));
        // Identity: the block centre goes to the origin.
        let id = ItemTransform::IDENTITY.matrix();
        assert!(id.transform_point3(Vec3::splat(0.5)).length() < 1e-6);
        // Y 90°: +X turns to −Z (right-handed); scaled, then moved by 1 block east.
        let t = ItemTransform {
            rotation: Vec3::new(0.0, 90.0, 0.0),
            translation: Vec3::new(16.0, 0.0, 0.0),
            scale: Vec3::splat(0.5),
        };
        let p = t.matrix().transform_point3(Vec3::new(1.0, 0.5, 0.5));
        assert!((p - Vec3::new(1.0, 0.0, -0.25)).length() < 1e-5, "{p}");
        // Order: Rz first, then Ry, then Rx (Rx · Ry · Rz).
        let t = ItemTransform {
            rotation: Vec3::new(90.0, 90.0, 0.0),
            ..ItemTransform::IDENTITY
        };
        let m = t.matrix() * glam::Vec4::new(1.0, 0.0, 0.0, 0.0);
        // Ry: X → −Z, then Rx: −Z → +Y.
        assert!((m.xyz() - Vec3::Y).length() < 1e-5, "{m}");
        assert_eq!(
            DisplayTransforms::default().get(DisplayContext::Fixed),
            ItemTransform::IDENTITY
        );
    }

    #[test]
    fn display_inherits_per_context() {
        let pack = Pack::new("display");
        pack.model(
            "item/base",
            r#"{"parent": "builtin/generated", "display": {
                "fixed": {"rotation": [0, 180, 0]},
                "ground": {"scale": [0.5, 0.5, 0.5]},
                "nonsense": {"scale": [9, 9, 9]}}}"#,
        );
        pack.model(
            "item/child",
            r#"{"parent": "item/base", "textures": {"layer0": "item/x"},
                "display": {"ground": {"translation": [0, 2, 0]}}}"#,
        );
        let stack = pack.stack();
        let mut baker = ModelBaker::new(&stack);
        let r = baker.resolve(&loc("item/child")).unwrap();
        assert!(r.generated);
        assert_eq!(r.display.0.len(), 2);
        assert_eq!(
            r.display.get(DisplayContext::Fixed).rotation,
            Vec3::new(0.0, 180.0, 0.0)
        );
        // The child's ground replaces the parent's whole entry (scale back to 1).
        let g = r.display.get(DisplayContext::Ground);
        assert_eq!(
            (g.translation, g.scale),
            (Vec3::new(0.0, 2.0, 0.0), Vec3::ONE)
        );
        assert_eq!(r.display.get(DisplayContext::None), ItemTransform::IDENTITY);
    }

    fn quads_facing(m: &crate::BakedModel, d: Direction) -> Vec<&BakedQuad> {
        m.quads
            .iter()
            .filter(|q| Direction::nearest(q.normal) == d)
            .collect()
    }

    /// (min, max) corner of a quad.
    fn bounds(q: &BakedQuad) -> (Vec3, Vec3) {
        let min = q.positions.iter().copied().reduce(Vec3::min).unwrap();
        let max = q.positions.iter().copied().reduce(Vec3::max).unwrap();
        (min, max)
    }

    fn approx(a: Vec3, b: Vec3) -> bool {
        (a - b).abs().max_element() < 1e-5
    }

    #[test]
    fn generated_sprite_is_extruded_with_merged_edges() {
        let pack = Pack::new("extrude");
        pack.model("item/generated", r#"{"parent": "builtin/generated"}"#);
        pack.model(
            "item/ell",
            r#"{"parent": "minecraft:item/generated", "textures": {"layer0": "item/ell"}}"#,
        );
        // An L in a 4×4 sprite (each pixel 1/4 block).
        pack.png("item/ell", &["#...", "#...", "##..", "...."]);
        let stack = pack.stack();
        let mut baker = ModelBaker::new(&stack);
        let item = baker.bake_item(&loc("item/ell")).unwrap();
        let m = &item.model;
        let t = 1.0 / 16.0;

        // Front and back cover the whole square, 1/16 thick around the middle.
        let south = quads_facing(m, Direction::South);
        let north = quads_facing(m, Direction::North);
        assert_eq!((south.len(), north.len()), (1, 1));
        assert!(approx(bounds(south[0]).0, Vec3::new(0.0, 0.0, 8.5 * t)));
        assert!(approx(bounds(north[0]).1, Vec3::new(1.0, 1.0, 7.5 * t)));
        // Front: texture u=0 on the west edge; back: mirrored (u=0 on the west edge too).
        for q in [south[0], north[0]] {
            for (p, uv) in q.positions.iter().zip(q.uvs) {
                assert!((uv.x - p.x).abs() < 1e-6 && (uv.y - (1.0 - p.y)).abs() < 1e-6);
            }
            assert_eq!(q.tint_index, Some(0));
            assert_eq!(q.texture, Some(loc("item/ell")));
        }

        // Up edges: column top (x 0–¼ at y 1) and the foot's right part (x ¼–½ at y ½).
        let up = quads_facing(m, Direction::Up);
        assert_eq!(up.len(), 2);
        let mut up_b: Vec<_> = up.iter().map(|q| bounds(q)).collect();
        up_b.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
        assert!(approx(up_b[0].0, Vec3::new(0.0, 1.0, 7.5 * t)));
        assert!(approx(up_b[0].1, Vec3::new(0.25, 1.0, 8.5 * t)));
        assert!(approx(up_b[1].0, Vec3::new(0.25, 0.5, 7.5 * t)));
        // Down edge: the foot's bottom merged into one run (x 0–½ at y ¼).
        let down = quads_facing(m, Direction::Down);
        assert_eq!(down.len(), 1);
        assert!(approx(bounds(down[0]).0, Vec3::new(0.0, 0.25, 7.5 * t)));
        assert!(approx(bounds(down[0]).1, Vec3::new(0.5, 0.25, 8.5 * t)));
        // Its UVs run along x across the run and stay inside texel row 2 (v ½–¾).
        for (p, uv) in down[0].positions.iter().zip(down[0].uvs) {
            assert!((uv.x - p.x).abs() < 1e-6, "{uv} at {p}");
            assert!(uv.y > 0.5 && uv.y < 0.75, "{uv}");
        }
        // West: one run of 3 pixels (y ¼–1). East: column (y ½–1) and foot (y ¼–½).
        let west = quads_facing(m, Direction::West);
        assert_eq!(west.len(), 1);
        assert!(approx(bounds(west[0]).0, Vec3::new(0.0, 0.25, 7.5 * t)));
        assert!(approx(bounds(west[0]).1, Vec3::new(0.0, 1.0, 8.5 * t)));
        for (p, uv) in west[0].positions.iter().zip(west[0].uvs) {
            assert!((uv.y - (1.0 - p.y)).abs() < 1e-6, "{uv} at {p}");
            assert!(uv.x > 0.0 && uv.x < 0.25, "{uv}");
        }
        let east = quads_facing(m, Direction::East);
        assert_eq!(east.len(), 2);
        assert!(
            m.quads
                .iter()
                .all(|q| q.cull_face.is_none() && q.shade.is_some())
        );
        assert_eq!(m.quads.len(), 2 + 2 + 1 + 1 + 2);
    }

    #[test]
    fn overlay_layers_and_missing_textures() {
        let pack = Pack::new("layers");
        pack.model(
            "item/two",
            r#"{"parent": "builtin/generated",
                "textures": {"layer0": "item/base", "layer1": "item/over"}}"#,
        );
        pack.model(
            "item/missing",
            r#"{"parent": "builtin/generated", "textures": {"layer0": "item/nothing"}}"#,
        );
        // Base: full 2×2; overlay: top-left pixel only, at 4×4 resolution.
        pack.png("item/base", &["##", "##"]);
        pack.png("item/over", &["##..", "##..", "....", "...."]);
        let stack = pack.stack();
        let mut baker = ModelBaker::new(&stack);
        let m = &baker.bake_item(&loc("item/two")).unwrap().model;
        // Layer 1's faces sit LAYER_OFFSET further out than layer 0's.
        let south = quads_facing(m, Direction::South);
        assert_eq!(south.len(), 2);
        let z = |l: i32| {
            bounds(south.iter().find(|q| q.tint_index == Some(l)).unwrap())
                .0
                .z
        };
        assert!((z(1) - z(0) - LAYER_OFFSET / 16.0).abs() < 1e-6);
        // Edges on a 4×4 grid: the top edge's left half belongs to the overlay (top layer).
        let mut up = quads_facing(m, Direction::Up);
        up.sort_by(|a, b| bounds(a).0.x.total_cmp(&bounds(b).0.x));
        assert_eq!(up.len(), 2);
        assert_eq!((up[0].tint_index, up[1].tint_index), (Some(1), Some(0)));
        assert!((bounds(up[0]).1.x - 0.5).abs() < 1e-6);
        assert_eq!(up[0].texture, Some(loc("item/over")));

        // An unreadable layer is a full square: 2 faces + 4 edges, missing texture kept.
        let m = &baker.bake_item(&loc("item/missing")).unwrap().model;
        assert_eq!(m.quads.len(), 6);
        assert!(
            m.quads
                .iter()
                .all(|q| q.texture == Some(loc("item/nothing")))
        );
    }

    #[test]
    fn block_items_bake_their_elements_unrotated() {
        let pack = Pack::new("block");
        pack.model(
            "block/slab",
            r##"{"textures": {"all": "block/stone"}, "display": {"fixed": {"scale": [0.5, 0.5, 0.5]}},
                "elements": [{"from": [0,0,0], "to": [16,8,16],
                  "faces": {"up": {"texture": "#all"}}}]}"##,
        );
        // A child with elements below builtin/generated is not extruded.
        pack.model(
            "item/odd",
            r##"{"parent": "builtin/generated", "textures": {"layer0": "block/stone"},
                "elements": [{"from": [0,0,0], "to": [16,16,16],
                  "faces": {"up": {"texture": "#layer0"}}}]}"##,
        );
        let stack = pack.stack();
        let mut baker = ModelBaker::new(&stack);
        let slab = baker.bake_item(&loc("block/slab")).unwrap();
        assert_eq!(slab.model.quads.len(), 1);
        assert!((slab.model.quads[0].positions[0].y - 0.5).abs() < 1e-6);
        assert_eq!(
            slab.display.get(DisplayContext::Fixed).scale,
            Vec3::splat(0.5)
        );
        // Cached: the same Arc.
        assert!(std::sync::Arc::ptr_eq(
            &slab,
            &baker.bake_item(&loc("block/slab")).unwrap()
        ));
        let odd = baker.bake_item(&loc("item/odd")).unwrap();
        assert!(!baker.resolve(&loc("item/odd")).unwrap().generated);
        assert_eq!(odd.model.quads.len(), 1);
        assert!(matches!(
            baker.bake_item(&loc("item/none")),
            Err(AssetError::NotFound(_))
        ));
    }

    #[test]
    fn loads_definitions_from_the_stack() {
        let pack = Pack::new("load");
        pack.file(
            "items/stick.json",
            br#"{"model": {"type": "minecraft:model", "model": "minecraft:item/stick"}}"#,
        );
        let d = ItemDefinition::load(&pack.stack(), &loc("stick")).unwrap();
        assert_eq!(
            names(&d.select(DisplayContext::Fixed)),
            ["minecraft:item/stick"]
        );
        assert!(matches!(
            ItemDefinition::load(&pack.stack(), &loc("apple")),
            Err(AssetError::NotFound(_))
        ));
        assert_eq!(
            DisplayContext::parse("on_shelf"),
            Some(DisplayContext::OnShelf)
        );
        assert!(
            DisplayContext::ALL
                .iter()
                .all(|c| DisplayContext::parse(c.name()) == Some(*c))
        );
    }
}
