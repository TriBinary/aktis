//! Blockstate definitions (`assets/<ns>/blockstates/<block>.json`): which models a block
//! state uses.
//!
//! Two forms exist:
//! - **`variants`**: keys like `facing=north,half=bottom` (a subset of the block's properties;
//!   `""` matches everything). The first key that matches wins.
//! - **`multipart`**: a list of parts, each with an optional `when` condition. Every part whose
//!   condition holds contributes its model.
//!
//! Either form can list several weighted models; one is picked per block position.

use std::collections::BTreeMap;
use std::fmt;

use serde::Deserialize;
use serde::de::{MapAccess, Visitor};

use crate::{AssetError, AssetStack, ResourceLocation};

/// Block state properties, e.g. `facing → north`. Same shape as `aktis_world::BlockState`.
pub type Properties = BTreeMap<String, String>;

/// One model reference with its rotation, as written in a blockstate file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelRef {
    /// Block model location, e.g. `minecraft:block/oak_stairs`.
    pub model: ResourceLocation,
    /// Rotation around the X axis in degrees: 0, 90, 180 or 270.
    pub x: u16,
    /// Rotation around the Y axis in degrees: 0, 90, 180 or 270.
    pub y: u16,
    /// Keep textures aligned to the world grid when rotating.
    pub uvlock: bool,
    /// Relative chance when several models are listed (at least 1).
    pub weight: u32,
}

/// A non-empty list of models; one is picked by weight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeightedModels(Vec<ModelRef>);

impl WeightedModels {
    /// All choices.
    pub fn choices(&self) -> &[ModelRef] {
        &self.0
    }

    /// Picks one model using `seed` (deterministic). A single choice ignores the seed.
    pub fn pick(&self, seed: u64) -> &ModelRef {
        &self.0[self.pick_index(seed)]
    }

    /// Index into [`choices`](Self::choices) that [`pick`](Self::pick) returns.
    pub fn pick_index(&self, seed: u64) -> usize {
        if self.0.len() == 1 {
            return 0;
        }
        let total: u64 = self.0.iter().map(|m| u64::from(m.weight)).sum();
        let mut roll = seed % total;
        for (i, m) in self.0.iter().enumerate() {
            let w = u64::from(m.weight);
            if roll < w {
                return i;
            }
            roll -= w;
        }
        unreachable!("roll < total weight")
    }
}

/// One weighted list chosen for a block state, with the salt that keeps its per-position pick
/// independent from other parts. From [`BlockStateDef::select`].
#[derive(Debug, Clone, Copy)]
pub struct Selected<'a> {
    /// The weighted model list.
    pub models: &'a WeightedModels,
    /// `None` for variants; the case index for multipart. Keep it together with `models` if
    /// you store the list, so picks stay identical to [`BlockStateDef::models`].
    pub salt: Option<u64>,
}

impl<'a> Selected<'a> {
    /// Index of the choice used at block position `pos`.
    pub fn pick_index(&self, pos: [i32; 3]) -> usize {
        let seed = position_seed(pos);
        let seed = match self.salt {
            None => seed,
            // Mix the case index in so parts don't all roll the same number.
            Some(i) => mix(seed ^ i.wrapping_mul(0x9E37)),
        };
        self.models.pick_index(seed)
    }

    /// The model used at block position `pos`.
    pub fn pick(&self, pos: [i32; 3]) -> &'a ModelRef {
        &self.models.0[self.pick_index(pos)]
    }
}

/// A `when` condition of a multipart case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Condition {
    /// Every property test must hold. Values are alternatives (`side|up`); `!` before the
    /// first value negates the whole test.
    Props(Vec<PropTest>),
    /// At least one sub-condition holds.
    Or(Vec<Condition>),
    /// All sub-conditions hold.
    And(Vec<Condition>),
}

/// One `property: "a|b"` test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropTest {
    /// Property name.
    pub property: String,
    /// Accepted values.
    pub values: Vec<String>,
    /// True if the test is negated (`"!a|b"`: anything except `a` or `b`).
    pub negate: bool,
}

impl Condition {
    /// Evaluates the condition. A missing property never equals any value.
    pub fn matches(&self, props: &Properties) -> bool {
        match self {
            Self::Props(tests) => tests.iter().all(|t| {
                let hit = props
                    .get(&t.property)
                    .is_some_and(|v| t.values.iter().any(|a| a == v));
                hit != t.negate
            }),
            Self::Or(cs) => cs.iter().any(|c| c.matches(props)),
            Self::And(cs) => cs.iter().all(|c| c.matches(props)),
        }
    }
}

/// One multipart case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultipartCase {
    /// Condition; `None` always applies.
    pub when: Option<Condition>,
    /// Models to add when the condition holds.
    pub apply: WeightedModels,
}

/// A parsed blockstate file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockStateDef {
    /// `variants`: (required properties, models), in file order.
    Variants(Vec<(Properties, WeightedModels)>),
    /// `multipart`: cases in file order.
    Multipart(Vec<MultipartCase>),
}

impl BlockStateDef {
    /// Parses blockstate JSON. `name` is only used in error messages.
    pub fn parse(name: &str, json: &[u8]) -> Result<Self, AssetError> {
        let json = json.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(json);
        let raw: RawDef =
            serde_json::from_slice(json).map_err(|e| AssetError::Json(name.into(), e))?;
        let invalid = |reason: String| AssetError::InvalidAsset {
            name: name.to_owned(),
            reason,
        };
        match (raw.variants, raw.multipart) {
            (Some(variants), None) => variants
                .0
                .into_iter()
                .map(|(key, models)| Ok((parse_variant_key(&key), models.into_models()?)))
                .collect::<Result<_, String>>()
                .map(Self::Variants)
                .map_err(invalid),
            (None, Some(parts)) => parts
                .into_iter()
                .map(|p| {
                    Ok(MultipartCase {
                        when: p.when.map(RawCondition::into_condition).transpose()?,
                        apply: p.apply.into_models()?,
                    })
                })
                .collect::<Result<_, String>>()
                .map(Self::Multipart)
                .map_err(invalid),
            (Some(_), Some(_)) => Err(invalid("has both `variants` and `multipart`".into())),
            (None, None) => Err(invalid("has neither `variants` nor `multipart`".into())),
        }
    }

    /// Loads and parses `assets/<ns>/blockstates/<path>.json` for block `block` from `stack`.
    pub fn load(stack: &AssetStack, block: &ResourceLocation) -> Result<Self, AssetError> {
        let bytes = stack.read_asset(block, "blockstates", "json")?;
        Self::parse(&block.to_string(), &bytes)
    }

    /// Whether the chosen models can differ between positions (some list has >1 choice).
    /// If false, results can be cached per block state.
    pub fn is_position_dependent(&self) -> bool {
        match self {
            Self::Variants(vs) => vs.iter().any(|(_, m)| m.0.len() > 1),
            Self::Multipart(cs) => cs.iter().any(|c| c.apply.0.len() > 1),
        }
    }

    /// The models to draw for a block with `props` at block position `pos`.
    ///
    /// Variants yield at most one model (none if no key matches); multipart yields one model
    /// per matching case. Weighted choices are seeded by `pos` (see [`position_seed`]).
    pub fn models(&self, props: &Properties, pos: [i32; 3]) -> Vec<&ModelRef> {
        self.select(props).iter().map(|s| s.pick(pos)).collect()
    }

    /// The weighted lists that apply to `props`, independent of position: at most one for
    /// variants, one per matching case for multipart. `models()` is `select()` + `pick()`.
    pub fn select(&self, props: &Properties) -> Vec<Selected<'_>> {
        match self {
            Self::Variants(vs) => vs
                .iter()
                .find(|(required, _)| required.iter().all(|(k, v)| props.get(k) == Some(v)))
                .map(|(_, m)| Selected {
                    models: m,
                    salt: None,
                })
                .into_iter()
                .collect(),
            Self::Multipart(cs) => cs
                .iter()
                .enumerate()
                .filter(|(_, c)| c.when.as_ref().is_none_or(|w| w.matches(props)))
                .map(|(i, c)| Selected {
                    models: &c.apply,
                    salt: Some(i as u64),
                })
                .collect(),
        }
    }
}

/// Deterministic per-position seed for weighted model choices.
///
/// Aktis' own hash (splitmix64 finaliser over the packed coordinates). It is stable across
/// runs and platforms but does **not** reproduce the game's choice for a given position.
pub fn position_seed(pos: [i32; 3]) -> u64 {
    let [x, y, z] = pos.map(|c| u64::from(c as u32));
    mix(x ^ (y << 21) ^ (z << 42) ^ (z >> 22))
}

/// splitmix64 finaliser.
fn mix(mut v: u64) -> u64 {
    v = v.wrapping_add(0x9E37_79B9_7F4A_7C15);
    v = (v ^ (v >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    v = (v ^ (v >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    v ^ (v >> 31)
}

/// `facing=north,half=bottom` → map. `""` and the legacy `normal` mean "no requirements".
/// Segments without `=` are ignored.
fn parse_variant_key(key: &str) -> Properties {
    key.split(',')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect()
}

// ---------- raw serde shapes ----------

#[derive(Deserialize)]
struct RawDef {
    variants: Option<OrderedMap<RawModels>>,
    multipart: Option<Vec<RawCase>>,
}

#[derive(Deserialize)]
struct RawCase {
    when: Option<RawCondition>,
    apply: RawModels,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawModels {
    One(RawModelRef),
    Many(Vec<RawModelRef>),
}

impl RawModels {
    fn into_models(self) -> Result<WeightedModels, String> {
        let raw = match self {
            Self::One(m) => vec![m],
            Self::Many(ms) => ms,
        };
        if raw.is_empty() {
            return Err("empty model list".into());
        }
        raw.into_iter()
            .map(RawModelRef::into_model)
            .collect::<Result<_, _>>()
            .map(WeightedModels)
    }
}

#[derive(Deserialize)]
struct RawModelRef {
    model: String,
    #[serde(default)]
    x: i32,
    #[serde(default)]
    y: i32,
    #[serde(default)]
    uvlock: bool,
    #[serde(default = "one")]
    weight: u32,
}

fn one() -> u32 {
    1
}

impl RawModelRef {
    fn into_model(self) -> Result<ModelRef, String> {
        let rot = |axis: &str, deg: i32| match deg {
            0 | 90 | 180 | 270 => Ok(deg as u16),
            _ => Err(format!("{axis} rotation {deg} is not 0/90/180/270")),
        };
        if self.weight == 0 {
            return Err(format!("model {} has weight 0", self.model));
        }
        Ok(ModelRef {
            model: ResourceLocation::parse(&self.model).map_err(|e| e.to_string())?,
            x: rot("x", self.x)?,
            y: rot("y", self.y)?,
            uvlock: self.uvlock,
            weight: self.weight,
        })
    }
}

/// A `when` object: either `{"OR": [...]}`, `{"AND": [...]}` or property tests.
struct RawCondition(OrderedMap<serde_json::Value>);

impl<'de> Deserialize<'de> for RawCondition {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        OrderedMap::deserialize(d).map(Self)
    }
}

impl RawCondition {
    fn into_condition(self) -> Result<Condition, String> {
        let entries = self.0.0;
        if let [(key, value)] = entries.as_slice()
            && (key == "OR" || key == "AND")
        {
            let list: Vec<RawCondition> = serde_json::from_value(value.clone())
                .map_err(|e| format!("`{key}` must be a list of conditions: {e}"))?;
            let subs = list
                .into_iter()
                .map(RawCondition::into_condition)
                .collect::<Result<_, _>>()?;
            return Ok(if key == "OR" {
                Condition::Or(subs)
            } else {
                Condition::And(subs)
            });
        }
        entries
            .into_iter()
            .map(|(property, value)| {
                let text = match value {
                    serde_json::Value::String(s) => s,
                    serde_json::Value::Bool(b) => b.to_string(),
                    serde_json::Value::Number(n) => n.to_string(),
                    other => return Err(format!("condition `{property}` has value {other}")),
                };
                let (negate, text) = match text.strip_prefix('!') {
                    Some(rest) => (true, rest.to_owned()),
                    None => (false, text),
                };
                Ok(PropTest {
                    property,
                    values: text.split('|').map(str::to_owned).collect(),
                    negate,
                })
            })
            .collect::<Result<_, _>>()
            .map(Condition::Props)
    }
}

/// A JSON object deserialised in file order (serde_json's map is sorted by key).
struct OrderedMap<T>(Vec<(String, T)>);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for OrderedMap<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for V<T> {
            type Value = OrderedMap<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = Vec::with_capacity(map.size_hint().unwrap_or(0));
                while let Some((k, v)) = map.next_entry()? {
                    out.push((k, v));
                }
                Ok(OrderedMap(out))
            }
        }
        d.deserialize_map(V(std::marker::PhantomData))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(s: &str) -> Properties {
        parse_variant_key(s)
    }

    fn names(models: &[&ModelRef]) -> Vec<String> {
        models.iter().map(|m| m.model.path().to_owned()).collect()
    }

    #[test]
    fn single_variant() {
        let def = BlockStateDef::parse(
            "stone",
            br#"{"variants":{"":{"model":"minecraft:block/stone"}}}"#,
        )
        .unwrap();
        let m = def.models(&Properties::new(), [0, 0, 0]);
        assert_eq!(names(&m), ["block/stone"]);
        assert_eq!((m[0].x, m[0].y, m[0].uvlock, m[0].weight), (0, 0, false, 1));
        assert!(!def.is_position_dependent());
    }

    #[test]
    fn variant_keys_match_subsets_in_file_order() {
        // Keys deliberately not in sorted order; the first matching one must win.
        let def = BlockStateDef::parse(
            "stairs",
            br#"{"variants":{
                "half=top,facing=north":{"model":"block/top_n","x":180,"uvlock":true},
                "facing=north":{"model":"block/any_n","y":90},
                "":{"model":"block/fallback"}
            }}"#,
        )
        .unwrap();
        let top = def.models(&props("facing=north,half=top,shape=straight"), [0; 3]);
        assert_eq!(names(&top), ["block/top_n"]);
        assert_eq!((top[0].x, top[0].uvlock), (180, true));
        let bottom = def.models(&props("facing=north,half=bottom"), [0; 3]);
        assert_eq!(names(&bottom), ["block/any_n"]);
        let east = def.models(&props("facing=east"), [0; 3]);
        assert_eq!(names(&east), ["block/fallback"]);
    }

    #[test]
    fn no_matching_variant_gives_nothing() {
        let def = BlockStateDef::parse(
            "lever",
            br#"{"variants":{"powered=true":{"model":"block/on"}}}"#,
        )
        .unwrap();
        assert!(def.models(&props("powered=false"), [0; 3]).is_empty());
        assert!(def.models(&Properties::new(), [0; 3]).is_empty());
    }

    #[test]
    fn multipart_conditions() {
        let def = BlockStateDef::parse(
            "fence",
            br#"{"multipart":[
                {"apply":{"model":"block/post"}},
                {"when":{"north":"true"},"apply":{"model":"block/side","uvlock":true}},
                {"when":{"east":"side|up","west":"none"},"apply":{"model":"block/alt"}},
                {"when":{"OR":[{"south":"true"},{"AND":[{"up":true},{"waterlogged":"false"}]}]},
                 "apply":{"model":"block/or"}},
                {"when":{"facing":"!north|south"},"apply":{"model":"block/neg"}}
            ]}"#,
        )
        .unwrap();
        let get = |p| names(&def.models(&props(p), [0; 3]));
        assert_eq!(get("north=false"), ["block/post", "block/neg"]);
        assert_eq!(get("north=true,facing=north"), ["block/post", "block/side"]);
        assert_eq!(
            get("east=up,west=none,facing=south"),
            ["block/post", "block/alt"]
        );
        assert_eq!(get("east=up,west=side,facing=south"), ["block/post"]);
        assert_eq!(
            get("south=true,facing=east"),
            ["block/post", "block/or", "block/neg"]
        );
        assert_eq!(
            get("up=true,waterlogged=false,facing=north"),
            ["block/post", "block/or"]
        );
        assert_eq!(get("up=true,waterlogged=true,facing=north"), ["block/post"]);
    }

    #[test]
    fn weighted_choice_is_deterministic_and_spread() {
        let def = BlockStateDef::parse(
            "grass",
            br#"{"variants":{"":[
                {"model":"block/a"},
                {"model":"block/b","y":90},
                {"model":"block/c","weight":2}
            ]}}"#,
        )
        .unwrap();
        assert!(def.is_position_dependent());
        let p = Properties::new();
        let mut counts = BTreeMap::new();
        for x in -50..50 {
            for z in -50..50 {
                let pick = def.models(&p, [x, 64, z])[0].model.path().to_owned();
                assert_eq!(def.models(&p, [x, 64, z])[0].model.path(), pick);
                *counts.entry(pick).or_insert(0u32) += 1;
            }
        }
        // 10 000 samples with weights 1:1:2 → expect ~2500/2500/5000.
        let c = |k: &str| counts[k];
        assert!((2200..2800).contains(&c("block/a")), "{counts:?}");
        assert!((2200..2800).contains(&c("block/b")), "{counts:?}");
        assert!((4600..5400).contains(&c("block/c")), "{counts:?}");
    }

    #[test]
    fn select_then_pick_matches_models() {
        let def = BlockStateDef::parse(
            "mix",
            br#"{"multipart":[
                {"apply":[{"model":"block/a"},{"model":"block/b"},{"model":"block/c"}]},
                {"apply":[{"model":"block/d"},{"model":"block/e","weight":3}]}
            ]}"#,
        )
        .unwrap();
        let p = Properties::new();
        let selected = def.select(&p);
        assert_eq!(selected.len(), 2);
        for x in -20..20 {
            let pos = [x, 70, x * 3];
            let via_select: Vec<_> = selected.iter().map(|s| s.pick(pos)).collect();
            assert_eq!(via_select, def.models(&p, pos));
            assert_eq!(
                selected[1].models.choices()[selected[1].pick_index(pos)],
                *def.models(&p, pos)[1]
            );
        }
    }

    #[test]
    fn position_seed_differs_per_axis() {
        let base = position_seed([1, 2, 3]);
        for other in [[2, 2, 3], [1, 3, 3], [1, 2, 4], [-1, 2, 3], [3, 2, 1]] {
            assert_ne!(base, position_seed(other), "{other:?}");
        }
    }

    #[test]
    fn rejects_bad_files() {
        let bad: &[&[u8]] = &[
            br#"{}"#,
            br#"{"variants":{},"multipart":[]}"#,
            br#"{"variants":{"":{"model":"block/a","x":45}}}"#,
            br#"{"variants":{"":{"model":"block/a","weight":0}}}"#,
            br#"{"variants":{"":[]}}"#,
            br#"{"variants":{"":{"model":"Bad Name"}}}"#,
            br#"{"multipart":[{"when":{"OR":{"a":"b"}},"apply":{"model":"block/a"}}]}"#,
            br#"{"multipart":[{"when":{"a":["b"]},"apply":{"model":"block/a"}}]}"#,
        ];
        for json in bad {
            assert!(
                matches!(
                    BlockStateDef::parse("t", json),
                    Err(AssetError::InvalidAsset { .. })
                ),
                "{}",
                String::from_utf8_lossy(json)
            );
        }
        assert!(matches!(
            BlockStateDef::parse("t", b"not json"),
            Err(AssetError::Json(..))
        ));
    }

    #[test]
    fn legacy_normal_key_matches_everything() {
        let def =
            BlockStateDef::parse("old", br#"{"variants":{"normal":{"model":"block/a"}}}"#).unwrap();
        assert_eq!(names(&def.models(&props("x=y"), [0; 3])), ["block/a"]);
    }
}
