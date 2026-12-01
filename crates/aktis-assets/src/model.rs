//! Block and item models (`assets/<ns>/models/<path>.json`): parent resolution, texture
//! variables, display transforms and baking elements into quads (`builtin/generated` item
//! sprites are extruded first, see `item.rs`).
//!
//! Coordinates: x = east, y = up, z = south. JSON uses 0..16 units; baked quads use block
//! units (0..1) and UVs in 0..1 of the texture.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use glam::{Mat3, Vec2, Vec3};
use serde::Deserialize;

use crate::item::{DisplayTransforms, generated_elements};
use crate::{AssetError, AssetStack, ModelRef, ResourceLocation};

/// Maximum parent chain length before giving up (guards against cycles too).
const MAX_PARENT_DEPTH: usize = 32;

/// One of the six axis directions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Direction {
    /// −Y
    Down,
    /// +Y
    Up,
    /// −Z
    North,
    /// +Z
    South,
    /// −X
    West,
    /// +X
    East,
}

impl Direction {
    /// All six, in JSON order.
    pub const ALL: [Self; 6] = [
        Self::Down,
        Self::Up,
        Self::North,
        Self::South,
        Self::West,
        Self::East,
    ];

    /// Parses a JSON face/direction name (`bottom` is accepted for `down`).
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "down" | "bottom" => Self::Down,
            "up" => Self::Up,
            "north" => Self::North,
            "south" => Self::South,
            "west" => Self::West,
            "east" => Self::East,
            _ => return None,
        })
    }

    /// Unit vector.
    pub fn normal(self) -> Vec3 {
        match self {
            Self::Down => Vec3::NEG_Y,
            Self::Up => Vec3::Y,
            Self::North => Vec3::NEG_Z,
            Self::South => Vec3::Z,
            Self::West => Vec3::NEG_X,
            Self::East => Vec3::X,
        }
    }

    /// The direction closest to `v`.
    pub fn nearest(v: Vec3) -> Self {
        Self::ALL
            .into_iter()
            .max_by(|a, b| a.normal().dot(v).total_cmp(&b.normal().dot(v)))
            .expect("six directions")
    }

    /// World directions in which the face's default `u` and `v` increase.
    fn uv_axes(self) -> (Vec3, Vec3) {
        match self {
            Self::Down => (Vec3::X, Vec3::NEG_Z),
            Self::Up => (Vec3::X, Vec3::Z),
            Self::North => (Vec3::NEG_X, Vec3::NEG_Y),
            Self::South => (Vec3::X, Vec3::NEG_Y),
            Self::West => (Vec3::Z, Vec3::NEG_Y),
            Self::East => (Vec3::NEG_Z, Vec3::NEG_Y),
        }
    }
}

/// A quad ready for meshing.
#[derive(Debug, Clone, PartialEq)]
pub struct BakedQuad {
    /// Corners in block units, counter-clockwise seen from the front (top-left, bottom-left,
    /// bottom-right, top-right of the unrotated face).
    pub positions: [Vec3; 4],
    /// Texture coordinates per corner, 0..1 within the texture.
    pub uvs: [Vec2; 4],
    /// Texture to sample; `None` if the texture variable could not be resolved.
    pub texture: Option<ResourceLocation>,
    /// The texture was declared with `force_translucent: true`.
    pub force_translucent: bool,
    /// Tint slot (grass, foliage, water, redstone…); `None` = untinted.
    pub tint_index: Option<i32>,
    /// Skip this quad if the neighbour in this direction hides it (after model rotation).
    pub cull_face: Option<Direction>,
    /// Unit normal from the final corner positions.
    pub normal: Vec3,
    /// Direction used for directional shading; `None` = unshaded (`"shade": false`).
    pub shade: Option<Direction>,
    /// Light level (0–15) the element emits regardless of world light.
    pub light_emission: u8,
}

/// All quads of a model with one blockstate rotation applied.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BakedModel {
    /// Quads in element/face order.
    pub quads: Vec<BakedQuad>,
    /// The model's `ambientocclusion` flag (default true).
    pub ambient_occlusion: bool,
}

/// A model with its parent chain flattened.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedModel {
    /// Texture variables after merging the chain (child wins), not yet dereferenced.
    pub textures: BTreeMap<String, TextureValue>,
    /// Elements of the nearest model in the chain that has any.
    pub elements: Vec<Element>,
    /// `ambientocclusion` of the nearest model that sets it (default true).
    pub ambient_occlusion: bool,
    /// `display` transforms, merged per context (child wins).
    pub display: DisplayTransforms,
    /// The chain ends in `builtin/generated` and no model in it has elements: an item sprite
    /// to extrude (`layer0`, `layer1`… texture variables).
    pub generated: bool,
}

/// A baked item model: quads in block units (0..1) and its display transforms.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BakedItemModel {
    /// Quads, unrotated; `builtin/generated` sprites are extruded.
    pub model: BakedModel,
    /// Display transforms (apply `display.get(context).matrix()`).
    pub display: DisplayTransforms,
}

/// A texture variable's value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextureValue {
    /// `#other` reference or a texture location.
    pub sprite: String,
    /// 26.x `{"sprite": …, "force_translucent": true}` form.
    pub force_translucent: bool,
}

/// A model element (cuboid), in JSON 0..16 units.
#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    /// Minimum corner.
    pub from: Vec3,
    /// Maximum corner.
    pub to: Vec3,
    /// Optional rotation.
    pub rotation: Option<ElementRotation>,
    /// Shading: `None` = unshaded, `Some(None)` = by face direction, `Some(Some(d))` = as `d`.
    pub shade: Option<Option<Direction>>,
    /// Emitted light 0–15.
    pub light_emission: u8,
    /// Faces present on the element.
    pub faces: Vec<(Direction, Face)>,
}

/// An element's rotation about `origin` (0..16 units).
#[derive(Debug, Clone, PartialEq)]
pub struct ElementRotation {
    /// Pivot point.
    pub origin: Vec3,
    /// Rotation matrix (right-handed, angles as written in the file).
    pub matrix: Mat3,
    /// Scale factors applied about `origin` before rotating (from `rescale`).
    pub scale: Vec3,
}

/// One face of an element.
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    /// `[u1, v1, u2, v2]` in 0..16; `None` = derived from the element's bounds.
    pub uv: Option<[f32; 4]>,
    /// Texture variable name (`#side`; the `#` is optional).
    pub texture: String,
    /// Cull direction before blockstate rotation.
    pub cull_face: Option<Direction>,
    /// Texture rotation in degrees (0/90/180/270), clockwise.
    pub rotation: u16,
    /// Tint slot.
    pub tint_index: Option<i32>,
}

/// Loads, resolves and bakes block models with caching. One per loading job.
#[derive(Debug)]
pub struct ModelBaker<'a> {
    stack: &'a AssetStack,
    raw: HashMap<ResourceLocation, Arc<RawModel>>,
    baked: HashMap<(ResourceLocation, u16, u16, bool), Arc<BakedModel>>,
    items: HashMap<ResourceLocation, Arc<BakedItemModel>>,
}

impl<'a> ModelBaker<'a> {
    /// Creates a baker reading from `stack`.
    pub fn new(stack: &'a AssetStack) -> Self {
        Self {
            stack,
            raw: HashMap::new(),
            baked: HashMap::new(),
            items: HashMap::new(),
        }
    }

    /// Flattens the parent chain of `model`.
    pub fn resolve(&mut self, model: &ResourceLocation) -> Result<ResolvedModel, AssetError> {
        let mut chain = Vec::new();
        let mut next = Some(model.clone());
        while let Some(loc) = next {
            if chain.len() >= MAX_PARENT_DEPTH {
                return Err(AssetError::InvalidAsset {
                    name: model.to_string(),
                    reason: format!("parent chain longer than {MAX_PARENT_DEPTH} (cycle?)"),
                });
            }
            let raw = self.raw(&loc)?;
            next = raw.parent.clone();
            chain.push(raw);
        }

        let mut textures = BTreeMap::new();
        let mut elements = None;
        let mut ambient_occlusion = None;
        let mut display = BTreeMap::new();
        // Child first: the first value found wins.
        for raw in &chain {
            for (k, v) in &raw.display.0 {
                display.entry(*k).or_insert(*v);
            }
            for (k, v) in &raw.textures {
                textures.entry(k.clone()).or_insert_with(|| v.clone());
            }
            if elements.is_none() {
                elements = raw.elements.clone();
            }
            ambient_occlusion = ambient_occlusion.or(raw.ambient_occlusion);
        }
        let generated = elements.is_none() && chain.last().is_some_and(|r| r.generated);
        Ok(ResolvedModel {
            textures,
            elements: elements.unwrap_or_default(),
            ambient_occlusion: ambient_occlusion.unwrap_or(true),
            display: DisplayTransforms(display),
            generated,
        })
    }

    /// Resolves and bakes an item model (cached): plain models are baked without rotation,
    /// `builtin/generated` sprites are read (first animation frame) and extruded. Layers
    /// whose texture is unresolved or unreadable are extruded as a full square (logged).
    pub fn bake_item(
        &mut self,
        model: &ResourceLocation,
    ) -> Result<Arc<BakedItemModel>, AssetError> {
        if let Some(b) = self.items.get(model) {
            return Ok(b.clone());
        }
        let mut resolved = self.resolve(model)?;
        let name = model.to_string();
        if resolved.generated {
            let layers: Vec<_> = (0..)
                .map(|i| format!("layer{i}"))
                .take_while(|var| resolved.textures.contains_key(var))
                .map(|var| {
                    let loc = resolve_texture(&resolved.textures, &var).and_then(|(l, _)| l)?;
                    crate::texture::load_first_frame(self.stack, &loc)
                        .map(|(img, _)| img)
                        .map_err(|e| log::warn!("{name}: {var}: {e}"))
                        .ok()
                })
                .collect();
            resolved.elements = generated_elements(&layers);
        }
        let baked = Arc::new(BakedItemModel {
            model: bake(&name, &resolved, 0, 0, false),
            display: resolved.display,
        });
        self.items.insert(model.clone(), baked.clone());
        Ok(baked)
    }

    /// Resolves and bakes the model of a blockstate reference (cached).
    pub fn bake(&mut self, model_ref: &ModelRef) -> Result<Arc<BakedModel>, AssetError> {
        let key = (
            model_ref.model.clone(),
            model_ref.x,
            model_ref.y,
            model_ref.uvlock,
        );
        if let Some(b) = self.baked.get(&key) {
            return Ok(b.clone());
        }
        let resolved = self.resolve(&model_ref.model)?;
        let baked = Arc::new(bake(
            &model_ref.model.to_string(),
            &resolved,
            model_ref.x,
            model_ref.y,
            model_ref.uvlock,
        ));
        self.baked.insert(key, baked.clone());
        Ok(baked)
    }

    fn raw(&mut self, loc: &ResourceLocation) -> Result<Arc<RawModel>, AssetError> {
        if let Some(r) = self.raw.get(loc) {
            return Ok(r.clone());
        }
        let bytes = self.stack.read_asset(loc, "models", "json")?;
        let raw = Arc::new(RawModel::parse(&loc.to_string(), &bytes)?);
        self.raw.insert(loc.clone(), raw.clone());
        Ok(raw)
    }
}

/// Bakes a resolved model with a blockstate rotation (`x`, `y` in degrees, multiples of 90).
/// Unresolvable texture variables give quads with `texture: None` and a warning.
pub fn bake(name: &str, model: &ResolvedModel, x: u16, y: u16, uvlock: bool) -> BakedModel {
    // Blockstate rotations turn clockwise when looking down the positive axis: y=90 turns
    // north → east, x=90 turns north → down. X is applied first, then Y.
    let state_rot = Mat3::from_rotation_y(-f32::from(y).to_radians())
        * Mat3::from_rotation_x(-f32::from(x).to_radians());
    let center = Vec3::splat(0.5);

    let mut quads = Vec::new();
    for el in &model.elements {
        for (dir, face) in &el.faces {
            let corners = face_corners(*dir, el.from, el.to);
            let (u1, v1, u2, v2) = match face.uv {
                Some([a, b, c, d]) => (a, b, c, d),
                None => default_uv(*dir, el.from, el.to),
            };
            let rect = [
                Vec2::new(u1, v1),
                Vec2::new(u1, v2),
                Vec2::new(u2, v2),
                Vec2::new(u2, v1),
            ];
            let k = usize::from(face.rotation / 90);
            let mut uvs: [Vec2; 4] = std::array::from_fn(|i| rect[(i + k) % 4]);
            if uvlock {
                let m = uvlock_matrix(*dir, state_rot);
                for uv in &mut uvs {
                    *uv = Vec2::splat(8.0) + m * (*uv - Vec2::splat(8.0));
                }
            }

            let positions = corners.map(|p| {
                let mut p = p;
                if let Some(r) = &el.rotation {
                    p = r.origin + r.matrix * ((p - r.origin) * r.scale);
                }
                center + state_rot * (p / 16.0 - center)
            });
            let normal = (positions[1] - positions[0])
                .cross(positions[2] - positions[0])
                .normalize_or(state_rot * dir.normal());

            let rotate_dir = |d: Direction| Direction::nearest(state_rot * d.normal());
            let (texture, force_translucent) = match resolve_texture(&model.textures, &face.texture)
            {
                Some(t) => t,
                None => {
                    log::warn!("{name}: unresolved texture {}", face.texture);
                    (None, false)
                }
            };
            quads.push(BakedQuad {
                positions,
                uvs: uvs.map(|uv| uv / 16.0),
                texture,
                force_translucent,
                tint_index: face.tint_index,
                cull_face: face.cull_face.map(rotate_dir),
                normal,
                shade: el
                    .shade
                    .map(|over| over.map_or_else(|| Direction::nearest(normal), rotate_dir)),
                light_emission: el.light_emission,
            });
        }
    }
    BakedModel {
        quads,
        ambient_occlusion: model.ambient_occlusion,
    }
}

/// Resolves a face's `texture` field. It always names a variable; the leading `#` is
/// optional (vanilla's `heavy_core` omits it). Variable values are either `#other` or a
/// texture location. Returns `None` for an unresolved or cyclic reference.
fn resolve_texture(
    textures: &BTreeMap<String, TextureValue>,
    face_texture: &str,
) -> Option<(Option<ResourceLocation>, bool)> {
    let mut var = face_texture.strip_prefix('#').unwrap_or(face_texture);
    let mut force_translucent = false;
    for _ in 0..MAX_PARENT_DEPTH {
        let v = textures.get(var)?;
        force_translucent |= v.force_translucent;
        match v.sprite.strip_prefix('#') {
            Some(next) => var = next,
            None => {
                return ResourceLocation::parse(&v.sprite)
                    .ok()
                    .map(|l| (Some(l), force_translucent));
            }
        }
    }
    None
}

/// Corners of a face: top-left, bottom-left, bottom-right, top-right seen from outside.
fn face_corners(dir: Direction, f: Vec3, t: Vec3) -> [Vec3; 4] {
    let v = Vec3::new;
    match dir {
        Direction::Down => [
            v(f.x, f.y, t.z),
            v(f.x, f.y, f.z),
            v(t.x, f.y, f.z),
            v(t.x, f.y, t.z),
        ],
        Direction::Up => [
            v(f.x, t.y, f.z),
            v(f.x, t.y, t.z),
            v(t.x, t.y, t.z),
            v(t.x, t.y, f.z),
        ],
        Direction::North => [
            v(t.x, t.y, f.z),
            v(t.x, f.y, f.z),
            v(f.x, f.y, f.z),
            v(f.x, t.y, f.z),
        ],
        Direction::South => [
            v(f.x, t.y, t.z),
            v(f.x, f.y, t.z),
            v(t.x, f.y, t.z),
            v(t.x, t.y, t.z),
        ],
        Direction::West => [
            v(f.x, t.y, f.z),
            v(f.x, f.y, f.z),
            v(f.x, f.y, t.z),
            v(f.x, t.y, t.z),
        ],
        Direction::East => [
            v(t.x, t.y, t.z),
            v(t.x, f.y, t.z),
            v(t.x, f.y, f.z),
            v(t.x, t.y, f.z),
        ],
    }
}

/// UV rectangle used when a face has no `uv`: the element's footprint on that face.
fn default_uv(dir: Direction, f: Vec3, t: Vec3) -> (f32, f32, f32, f32) {
    match dir {
        Direction::Down => (f.x, 16.0 - t.z, t.x, 16.0 - f.z),
        Direction::Up => (f.x, f.z, t.x, t.z),
        Direction::North => (16.0 - t.x, 16.0 - t.y, 16.0 - f.x, 16.0 - f.y),
        Direction::South => (f.x, 16.0 - t.y, t.x, 16.0 - f.y),
        Direction::West => (f.z, 16.0 - t.y, t.z, 16.0 - f.y),
        Direction::East => (16.0 - t.z, 16.0 - t.y, 16.0 - f.z, 16.0 - f.y),
    }
}

/// 2×2 matrix that keeps a face's texture fixed to the world under `rot`: maps the face's
/// rotated UV frame onto the default UV frame of the direction it now faces.
fn uvlock_matrix(dir: Direction, rot: Mat3) -> glam::Mat2 {
    let (u, v) = dir.uv_axes();
    let (ru, rv) = (rot * u, rot * v);
    let (nu, nv) = Direction::nearest(rot * dir.normal()).uv_axes();
    let r = |x: f32| x.round(); // Exact ±1/0 for 90° rotations.
    glam::Mat2::from_cols(
        Vec2::new(r(nu.dot(ru)), r(nv.dot(ru))),
        Vec2::new(r(nu.dot(rv)), r(nv.dot(rv))),
    )
}

// ---------- raw JSON ----------

#[derive(Debug)]
struct RawModel {
    parent: Option<ResourceLocation>,
    textures: BTreeMap<String, TextureValue>,
    elements: Option<Vec<Element>>,
    ambient_occlusion: Option<bool>,
    display: DisplayTransforms,
    /// The parent is `builtin/generated`.
    generated: bool,
}

impl RawModel {
    fn parse(name: &str, json: &[u8]) -> Result<Self, AssetError> {
        let json = json.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(json);
        let raw: JsonModel =
            serde_json::from_slice(json).map_err(|e| AssetError::Json(name.into(), e))?;
        let invalid = |reason: String| AssetError::InvalidAsset {
            name: name.to_owned(),
            reason,
        };
        let generated = raw
            .parent
            .as_deref()
            .is_some_and(|p| p.trim_start_matches("minecraft:") == "builtin/generated");
        let parent = match raw.parent.as_deref() {
            // `builtin/*` parents (item rendering) end the chain.
            None => None,
            Some(p) if p.trim_start_matches("minecraft:").starts_with("builtin/") => None,
            Some(p) => Some(ResourceLocation::parse(p).map_err(|e| invalid(e.to_string()))?),
        };
        let textures = raw
            .textures
            .into_iter()
            .map(|(k, v)| {
                let v = match v {
                    JsonTexture::Plain(sprite) => TextureValue {
                        sprite,
                        force_translucent: false,
                    },
                    JsonTexture::Object {
                        sprite,
                        force_translucent,
                    } => TextureValue {
                        sprite,
                        force_translucent,
                    },
                };
                (k, v)
            })
            .collect();
        let elements = raw
            .elements
            .map(|els| {
                els.into_iter()
                    .map(JsonElement::into_element)
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()
            .map_err(invalid)?;
        Ok(Self {
            parent,
            textures,
            elements,
            ambient_occlusion: raw.ambientocclusion,
            display: DisplayTransforms::parse(raw.display.as_ref()),
            generated,
        })
    }
}

#[derive(Deserialize)]
struct JsonModel {
    parent: Option<String>,
    #[serde(default)]
    textures: BTreeMap<String, JsonTexture>,
    elements: Option<Vec<JsonElement>>,
    ambientocclusion: Option<bool>,
    display: Option<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum JsonTexture {
    Plain(String),
    Object {
        sprite: String,
        #[serde(default)]
        force_translucent: bool,
    },
}

#[derive(Deserialize)]
struct JsonElement {
    from: [f32; 3],
    to: [f32; 3],
    rotation: Option<JsonRotation>,
    shade: Option<bool>,
    shade_direction_override: Option<String>,
    #[serde(default)]
    light_emission: u8,
    #[serde(default)]
    faces: BTreeMap<String, JsonFace>,
}

#[derive(Deserialize)]
struct JsonRotation {
    #[serde(default = "center")]
    origin: [f32; 3],
    axis: Option<String>,
    angle: Option<f32>,
    #[serde(default)]
    rescale: bool,
    x: Option<f32>,
    y: Option<f32>,
    z: Option<f32>,
}

fn center() -> [f32; 3] {
    [8.0; 3]
}

#[derive(Deserialize)]
struct JsonFace {
    uv: Option<[f32; 4]>,
    texture: String,
    cullface: Option<String>,
    #[serde(default)]
    rotation: i32,
    tintindex: Option<i32>,
}

impl JsonElement {
    fn into_element(self) -> Result<Element, String> {
        let rotation = self.rotation.map(JsonRotation::into_rotation).transpose()?;
        let shade = match (self.shade, self.shade_direction_override) {
            (Some(false), _) => None,
            (_, Some(d)) => Some(Some(
                Direction::parse(&d).ok_or(format!("bad shade_direction_override `{d}`"))?,
            )),
            _ => Some(None),
        };
        let mut faces = Vec::with_capacity(self.faces.len());
        for (name, f) in self.faces {
            let dir = Direction::parse(&name).ok_or(format!("unknown face `{name}`"))?;
            let rotation = match f.rotation {
                r @ (0 | 90 | 180 | 270) => r as u16,
                r => return Err(format!("face rotation {r} is not 0/90/180/270")),
            };
            let cull_face = f
                .cullface
                .map(|c| Direction::parse(&c).ok_or(format!("bad cullface `{c}`")))
                .transpose()?;
            faces.push((
                dir,
                Face {
                    uv: f.uv,
                    texture: f.texture,
                    cull_face,
                    rotation,
                    tint_index: f.tintindex,
                },
            ));
        }
        // Keep a stable JSON-like order (down, up, north, south, west, east).
        faces.sort_by_key(|(d, _)| *d);
        Ok(Element {
            from: self.from.into(),
            to: self.to.into(),
            rotation,
            shade,
            light_emission: self.light_emission.min(15),
            faces,
        })
    }
}

impl JsonRotation {
    fn into_rotation(self) -> Result<ElementRotation, String> {
        let origin = Vec3::from(self.origin);
        if let (Some(axis), Some(angle)) = (&self.axis, self.angle) {
            let rad = angle.to_radians();
            let (matrix, axis_vec) = match axis.as_str() {
                "x" => (Mat3::from_rotation_x(rad), Vec3::X),
                "y" => (Mat3::from_rotation_y(rad), Vec3::Y),
                "z" => (Mat3::from_rotation_z(rad), Vec3::Z),
                a => return Err(format!("unknown rotation axis `{a}`")),
            };
            // `rescale` stretches the two other axes so the face spans the block again.
            let cos = rad.cos().abs();
            let scale = if self.rescale && cos > 1e-3 {
                axis_vec + (Vec3::ONE - axis_vec) / cos
            } else {
                Vec3::ONE
            };
            return Ok(ElementRotation {
                origin,
                matrix,
                scale,
            });
        }
        if self.x.is_some() || self.y.is_some() || self.z.is_some() {
            // 26.x multi-axis form. Applied X, then Y, then Z (unverified against the game).
            let r = |a: Option<f32>| a.unwrap_or(0.0).to_radians();
            let matrix = Mat3::from_rotation_z(r(self.z))
                * Mat3::from_rotation_y(r(self.y))
                * Mat3::from_rotation_x(r(self.x));
            return Ok(ElementRotation {
                origin,
                matrix,
                scale: Vec3::ONE,
            });
        }
        Err("rotation needs `axis` + `angle` or `x`/`y`/`z`".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AssetSource;
    use std::path::PathBuf;

    /// A folder resource pack in a temp dir, so tests go through the real lookup path.
    struct Pack(PathBuf);

    impl Pack {
        fn new(tag: &str, models: &[(&str, &str)]) -> Self {
            use std::sync::atomic::{AtomicU32, Ordering};
            static N: AtomicU32 = AtomicU32::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let root =
                std::env::temp_dir().join(format!("aktis-model-{tag}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            for (name, json) in models {
                let p = root.join(format!("assets/minecraft/models/{name}.json"));
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, json).unwrap();
            }
            std::fs::write(root.join("pack.mcmeta"), r#"{"pack":{"description":""}}"#).unwrap();
            Self(root)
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

    const CUBE: &str = r##"{
        "textures": {"particle": "#down"},
        "elements": [{"from": [0,0,0], "to": [16,16,16], "faces": {
            "down":  {"texture": "#down",  "cullface": "down"},
            "up":    {"texture": "#up",    "cullface": "up"},
            "north": {"texture": "#north", "cullface": "north"},
            "south": {"texture": "#south", "cullface": "south"},
            "west":  {"texture": "#west",  "cullface": "west"},
            "east":  {"texture": "#east",  "cullface": "east"}
        }}]
    }"##;

    fn loc(s: &str) -> ResourceLocation {
        ResourceLocation::parse(s).unwrap()
    }

    fn model_ref(model: &str, x: u16, y: u16, uvlock: bool) -> ModelRef {
        ModelRef {
            model: loc(model),
            x,
            y,
            uvlock,
            weight: 1,
        }
    }

    fn quad(m: &BakedModel, cull: Direction) -> &BakedQuad {
        m.quads
            .iter()
            .find(|q| q.cull_face == Some(cull))
            .expect("quad")
    }

    fn approx(a: Vec3, b: Vec3) -> bool {
        (a - b).abs().max_element() < 1e-5
    }

    fn approx2(a: Vec2, b: Vec2) -> bool {
        (a - b).abs().max_element() < 1e-5
    }

    fn cube_pack(tag: &str) -> Pack {
        Pack::new(
            tag,
            &[
                ("block/cube", CUBE),
                (
                    "block/cube_all",
                    r##"{"parent": "block/cube", "textures": {
                    "down": "#all", "up": "#all", "north": "#all",
                    "south": "#all", "west": "#all", "east": "#all"}}"##,
                ),
                (
                    "block/stone",
                    r#"{"parent": "minecraft:block/cube_all", "textures": {"all": "block/stone"}}"#,
                ),
                (
                    "block/column",
                    r##"{"parent": "block/cube", "textures": {
                    "down": "#end", "up": "#end", "north": "#side",
                    "south": "#side", "west": "#side", "east": "#side",
                    "end": "block/log_top", "side": "block/log"}}"##,
                ),
            ],
        )
    }

    #[test]
    fn parent_chain_and_texture_variables() {
        let pack = cube_pack("chain");
        let stack = pack.stack();
        let mut baker = ModelBaker::new(&stack);
        let r = baker.resolve(&loc("block/stone")).unwrap();
        assert_eq!(r.elements.len(), 1);
        assert!(r.ambient_occlusion);
        let m = baker.bake(&model_ref("block/stone", 0, 0, false)).unwrap();
        assert_eq!(m.quads.len(), 6);
        assert!(
            m.quads
                .iter()
                .all(|q| q.texture == Some(loc("block/stone")))
        );
        // Cached: same Arc.
        let again = baker.bake(&model_ref("block/stone", 0, 0, false)).unwrap();
        assert!(Arc::ptr_eq(&m, &again));
    }

    #[test]
    fn full_cube_geometry_and_default_uvs() {
        let pack = cube_pack("geom");
        let stack = pack.stack();
        let m = ModelBaker::new(&stack)
            .bake(&model_ref("block/stone", 0, 0, false))
            .unwrap();
        for q in &m.quads {
            let d = q.cull_face.unwrap();
            assert!(approx(q.normal, d.normal()), "{d:?} normal {:?}", q.normal);
            assert_eq!(q.shade, Some(d));
            // Full face: UVs cover the whole texture, top-left corner is (0,0).
            assert!(approx2(q.uvs[0], Vec2::ZERO), "{d:?} {:?}", q.uvs);
            assert!(approx2(q.uvs[2], Vec2::ONE), "{d:?} {:?}", q.uvs);
            for p in q.positions {
                assert!(approx(p * d.normal().abs(), d.normal().max(Vec3::ZERO)));
            }
        }
        // North face: top-left corner seen from the north is the east-top corner.
        let n = quad(&m, Direction::North);
        assert!(approx(n.positions[0], Vec3::new(1.0, 1.0, 0.0)));
    }

    #[test]
    fn blockstate_rotation_moves_faces_and_cullfaces() {
        let pack = cube_pack("rot");
        let stack = pack.stack();
        let mut baker = ModelBaker::new(&stack);
        // y=90: the north face now looks east.
        let m = baker
            .bake(&model_ref("block/column", 0, 90, false))
            .unwrap();
        let east = quad(&m, Direction::East);
        assert!(approx(east.normal, Vec3::X));
        assert_eq!(east.texture, Some(loc("block/log")));
        // x=90 on a column (axis=z log): the end faces point north/south.
        let m = baker
            .bake(&model_ref("block/column", 90, 0, false))
            .unwrap();
        assert_eq!(
            quad(&m, Direction::North).texture,
            Some(loc("block/log_top"))
        );
        assert_eq!(
            quad(&m, Direction::South).texture,
            Some(loc("block/log_top"))
        );
        assert_eq!(quad(&m, Direction::Up).texture, Some(loc("block/log")));
        // The former north face (cull north) now faces down.
        let down = quad(&m, Direction::Down);
        assert!(approx(down.normal, Vec3::NEG_Y));
    }

    const SLAB: &str = r##"{
        "textures": {"top": "block/t", "side": "block/s"},
        "elements": [{"from": [0,0,0], "to": [16,8,8], "faces": {
            "up":    {"texture": "#top"},
            "north": {"texture": "#side", "cullface": "north"},
            "east":  {"texture": "#side", "cullface": "east", "rotation": 90}
        }}]
    }"##;

    #[test]
    fn partial_element_uvs_and_face_rotation() {
        let pack = Pack::new("partial", &[("block/half", SLAB)]);
        let stack = pack.stack();
        let m = ModelBaker::new(&stack)
            .bake(&model_ref("block/half", 0, 0, false))
            .unwrap();
        // North face of a 16×8 (wide × tall) element at the bottom: v from 8/16 to 16/16.
        let n = quad(&m, Direction::North);
        assert!(approx2(n.uvs[0], Vec2::new(0.0, 0.5)));
        assert!(approx2(n.uvs[2], Vec2::new(1.0, 1.0)));
        // Up face covers z 0..8 → v 0..0.5.
        let up = m.quads.iter().find(|q| q.cull_face.is_none()).unwrap();
        assert!(approx2(up.uvs[2], Vec2::new(1.0, 0.5)));
        // East face default rect: u 8..16, v 8..16; rotated 90° the top-left corner shows the
        // rect's bottom-left (u1, v2).
        let e = quad(&m, Direction::East);
        assert!(approx2(e.uvs[0], Vec2::new(0.5, 1.0)), "{:?}", e.uvs);
        assert!(approx2(e.uvs[1], Vec2::new(1.0, 1.0)), "{:?}", e.uvs);
    }

    #[test]
    fn uvlock_keeps_top_texture_world_aligned() {
        let pack = Pack::new("uvlock", &[("block/half", SLAB)]);
        let stack = pack.stack();
        let mut baker = ModelBaker::new(&stack);
        let plain = baker.bake(&model_ref("block/half", 0, 0, false)).unwrap();
        let up0 = plain.quads.iter().find(|q| q.cull_face.is_none()).unwrap();
        for y in [90, 180, 270] {
            let locked = baker.bake(&model_ref("block/half", 0, y, true)).unwrap();
            let up = locked.quads.iter().find(|q| q.cull_face.is_none()).unwrap();
            // World-aligned: UV is the default "up" mapping of each corner's world position.
            for (p, uv) in up.positions.iter().zip(up.uvs) {
                assert!(approx2(uv, Vec2::new(p.x, p.z)), "y={y}: {p:?} → {uv:?}");
            }
            // Without uvlock the texture turns with the geometry.
            let free = baker.bake(&model_ref("block/half", 0, y, false)).unwrap();
            let upf = free.quads.iter().find(|q| q.cull_face.is_none()).unwrap();
            assert_eq!(upf.uvs, up0.uvs);
        }
        // Side faces keep their UVs under Y rotation with uvlock.
        let locked = baker.bake(&model_ref("block/half", 0, 90, true)).unwrap();
        let side = quad(&locked, Direction::East); // former north face
        assert_eq!(side.uvs, quad(&plain, Direction::North).uvs);
    }

    #[test]
    fn element_rotation_and_rescale() {
        let cross = r##"{"textures": {"cross": "block/grass"}, "elements": [
            {"from": [0.8,0,8], "to": [15.2,16,8],
             "rotation": {"origin": [8,8,8], "axis": "y", "angle": 45, "rescale": true},
             "shade_direction_override": "up",
             "faces": {"north": {"texture": "#cross", "tintindex": 0}}},
            {"from": [7,0,7], "to": [9,10,9],
             "rotation": {"origin": [8,0,8], "axis": "z", "angle": -22.5},
             "shade": false, "light_emission": 15,
             "faces": {"up": {"texture": "#cross"}}}
        ]}"##;
        let pack = Pack::new("elrot", &[("block/cross", cross)]);
        let stack = pack.stack();
        let m = ModelBaker::new(&stack)
            .bake(&model_ref("block/cross", 0, 0, false))
            .unwrap();
        let q = &m.quads[0];
        assert_eq!(q.tint_index, Some(0));
        assert_eq!(q.shade, Some(Direction::Up));
        // 45° about Y: the normal is diagonal in XZ.
        let s = std::f32::consts::FRAC_1_SQRT_2;
        assert!(
            approx(q.normal.abs(), Vec3::new(s, 0.0, s)),
            "{:?}",
            q.normal
        );
        // Rescaled: the diagonal plane reaches the block's corners (0.8..15.2 → ~0..1).
        let xs: Vec<f32> = q.positions.iter().map(|p| p.x).collect();
        let (lo, hi) = xs
            .iter()
            .fold((f32::MAX, f32::MIN), |(a, b), &x| (a.min(x), b.max(x)));
        assert!(
            (lo - 0.05).abs() < 0.01 && (hi - 0.95).abs() < 0.01,
            "{lo} {hi}"
        );

        // −22.5° about Z leans the top towards +X (right-handed, like wall torches).
        let top = &m.quads[1];
        assert!(
            top.positions.iter().all(|p| p.x > 0.5),
            "{:?}",
            top.positions
        );
        assert_eq!(top.shade, None);
        assert_eq!(top.light_emission, 15);
    }

    #[test]
    fn texture_objects_and_missing_textures() {
        let m = r##"{"textures": {
                "line": {"sprite": "block/redstone_dust_line0", "force_translucent": true},
                "alias": "#line"},
            "elements": [{"from": [0,0,0], "to": [16,0.25,16], "faces": {
                "up": {"texture": "#alias", "tintindex": 0},
                "north": {"texture": "line"},
                "down": {"texture": "#nope"}}}]}"##;
        let pack = Pack::new("texobj", &[("block/dust", m)]);
        let stack = pack.stack();
        let b = ModelBaker::new(&stack)
            .bake(&model_ref("block/dust", 0, 0, false))
            .unwrap();
        let up = b.quads.iter().find(|q| q.normal.y > 0.5).unwrap();
        assert_eq!(up.texture, Some(loc("block/redstone_dust_line0")));
        assert!(up.force_translucent);
        let down = b.quads.iter().find(|q| q.normal.y < -0.5).unwrap();
        assert_eq!(down.texture, None);
        // Bare variable name without `#` (vanilla heavy_core style).
        let north = b.quads.iter().find(|q| q.normal.z < -0.5).unwrap();
        assert_eq!(north.texture, Some(loc("block/redstone_dust_line0")));
    }

    #[test]
    fn child_elements_replace_parent_and_ao_inherits() {
        let pack = Pack::new(
            "override",
            &[
                (
                    "block/base",
                    r#"{"ambientocclusion": false, "elements": [
                    {"from":[0,0,0],"to":[16,16,16],"faces":{"up":{"texture":"block/a"}}},
                    {"from":[0,0,0],"to":[16,16,16],"faces":{"up":{"texture":"block/a"}}}]}"#,
                ),
                (
                    "block/child",
                    r#"{"parent": "block/base", "elements": [
                    {"from":[0,0,0],"to":[16,1,16],"faces":{"up":{"texture":"block/b"}}}]}"#,
                ),
                ("block/empty", r#"{"parent": "builtin/generated"}"#),
            ],
        );
        let stack = pack.stack();
        let mut baker = ModelBaker::new(&stack);
        let r = baker.resolve(&loc("block/child")).unwrap();
        assert_eq!(r.elements.len(), 1);
        assert!(!r.ambient_occlusion);
        assert!(
            baker
                .resolve(&loc("block/empty"))
                .unwrap()
                .elements
                .is_empty()
        );
    }

    #[test]
    fn errors() {
        let pack = Pack::new(
            "errors",
            &[
                ("block/a", r#"{"parent": "block/b"}"#),
                ("block/b", r#"{"parent": "block/a"}"#),
                (
                    "block/badrot",
                    r#"{"elements": [{"from":[0,0,0],"to":[1,1,1],
                    "faces":{"up":{"texture":"block/x","rotation":45}}}]}"#,
                ),
                (
                    "block/badface",
                    r#"{"elements": [{"from":[0,0,0],"to":[1,1,1],
                    "faces":{"sideways":{"texture":"block/x"}}}]}"#,
                ),
                ("block/orphan", r#"{"parent": "block/missing"}"#),
            ],
        );
        let stack = pack.stack();
        let mut baker = ModelBaker::new(&stack);
        for (name, ok) in [
            ("block/a", false),
            ("block/badrot", false),
            ("block/badface", false),
        ] {
            let r = baker.resolve(&loc(name));
            assert_eq!(r.is_ok(), ok, "{name}: {r:?}");
            assert!(matches!(r, Err(AssetError::InvalidAsset { .. })), "{name}");
        }
        assert!(matches!(
            baker.resolve(&loc("block/orphan")),
            Err(AssetError::NotFound(_))
        ));
    }

    #[test]
    fn nearest_direction() {
        assert_eq!(
            Direction::nearest(Vec3::new(0.1, -0.9, 0.2)),
            Direction::Down
        );
        assert_eq!(
            Direction::nearest(Vec3::new(0.7, 0.0, 0.69)),
            Direction::East
        );
    }
}
