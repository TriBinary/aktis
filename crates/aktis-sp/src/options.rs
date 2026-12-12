//! Shader-pack options: the `#define` and `const` lines a pack's settings menu edits.
//!
//! Discovery follows OptiFine/Iris's documented line rules (re-implemented, no code
//! copied):
//!
//! | Line | Option |
//! |---|---|
//! | `#define NAME` / `#define NAME // comment` | Boolean, default on |
//! | `//#define NAME` (`// #define NAME // comment`) | Boolean, default off |
//! | `#define NAME VALUE // comment [a b c]` | Value; allowed values in `[ ]` (the default is added if missing) |
//! | `const int\|float NAME = VALUE; // [a b c]` | Value, only for the known const names |
//! | `const bool NAME = true\|false; // comment` | Boolean, only for the known const names |
//!
//! A boolean `#define` only counts if some file references it with `#ifdef NAME` or
//! `#ifndef NAME` (`#if defined NAME` doesn't count, as in OptiFine). Iris checks this per
//! program after includes; Aktis checks across all scanned files. An option declared twice
//! with different types or defaults is ambiguous and dropped.
//!
//! Values other than the defaults ([`OptionValues`], M19 task 1) are applied as OptiFine and
//! Iris do: by rewriting the declaring lines ([`OptionSet::rewrite`]) before the programs are
//! preprocessed, and as macros for the properties files ([`OptionSet::defines_with`]).

use std::collections::{BTreeMap, BTreeSet};

use crate::cpp::Defines;

/// Where an option lives in the source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionKind {
    /// A `#define`.
    Define,
    /// A `const` declaration (fixed names such as `shadowMapResolution`).
    Const,
}

/// An on/off option.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoolOption {
    /// Option name.
    pub name: String,
    /// `#define` or `const`.
    pub kind: OptionKind,
    /// Value as shipped.
    pub default: bool,
    /// Trailing comment, if any.
    pub comment: Option<String>,
    /// File it was first found in (pack path below `shaders/`).
    pub file: String,
}

/// An option with a list of allowed values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValueOption {
    /// Option name.
    pub name: String,
    /// `#define` or `const`.
    pub kind: OptionKind,
    /// Value as shipped (text, e.g. `"2048"`, `"0.5"`, `"MODE_A"`).
    pub default: String,
    /// Allowed values from the `[ ]` list, plus the default if the list lacks it.
    pub allowed: Vec<String>,
    /// Comment without the value list, if any.
    pub comment: Option<String>,
    /// File it was first found in.
    pub file: String,
}

/// Option values that differ from the pack's defaults: name → value text (`"true"` /
/// `"false"` for on/off options, as in Iris's `shaderpacks/<pack>.txt`).
pub type OptionValues = BTreeMap<String, String>;

/// All options of a pack.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OptionSet {
    /// On/off options by name.
    pub booleans: BTreeMap<String, BoolOption>,
    /// Value options by name.
    pub values: BTreeMap<String, ValueOption>,
    /// Names declared with conflicting types or defaults (dropped, as in Iris).
    pub ambiguous: BTreeSet<String>,
}

/// `const` names that may be options (Iris's list).
const CONST_OPTIONS: &[&str] = &[
    "shadowMapResolution",
    "shadowDistance",
    "voxelDistance",
    "shadowDistanceRenderMul",
    "entityShadowDistanceMul",
    "shadowIntervalSize",
    "generateShadowMipmap",
    "generateShadowColorMipmap",
    "shadowHardwareFiltering",
    "shadowtex0Mipmap",
    "shadowtexMipmap",
    "shadowtex1Mipmap",
    "shadowtex0Nearest",
    "shadowtexNearest",
    "shadow0MinMagNearest",
    "shadowtex1Nearest",
    "shadow1MinMagNearest",
    "wetnessHalflife",
    "drynessHalflife",
    "eyeBrightnessHalflife",
    "centerDepthHalflife",
    "sunPathRotation",
    "ambientOcclusionLevel",
    "superSamplingLevel",
    "noiseTextureResolution",
];

fn is_const_option(name: &str) -> bool {
    if CONST_OPTIONS.contains(&name) {
        return true;
    }
    // shadowcolor0Mipmap, shadowColor1Nearest, shadowHardwareFiltering0, …
    for prefix in ["shadowcolor", "shadowColor"] {
        if let Some(rest) = name.strip_prefix(prefix) {
            let digits = rest.trim_start_matches(|c: char| c.is_ascii_digit());
            if digits.len() < rest.len() && matches!(digits, "Mipmap" | "Nearest" | "MinMagNearest")
            {
                return true;
            }
        }
    }
    name.strip_prefix("shadowHardwareFiltering")
        .is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()))
}

enum Found {
    Bool(BoolOption),
    Value(ValueOption),
}

impl OptionSet {
    /// Finds the options in `files` (path, text). Pass every file a program can include.
    pub fn discover<'a>(files: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let mut found: Vec<Found> = Vec::new();
        let mut referenced = BTreeSet::new();
        for (path, text) in files {
            for line in text.lines() {
                parse_line(path, line, &mut found, &mut referenced);
            }
        }
        let mut set = OptionSet::default();
        for f in found {
            match f {
                Found::Bool(b) => {
                    if b.kind == OptionKind::Define && !referenced.contains(&b.name) {
                        continue;
                    }
                    if set.ambiguous.contains(&b.name) {
                        continue;
                    }
                    if set.values.contains_key(&b.name) {
                        set.values.remove(&b.name);
                        set.ambiguous.insert(b.name);
                        continue;
                    }
                    match set.booleans.get(&b.name) {
                        Some(old) if old.default != b.default || old.kind != b.kind => {
                            set.booleans.remove(&b.name);
                            set.ambiguous.insert(b.name);
                        }
                        Some(_) => {}
                        None => {
                            set.booleans.insert(b.name.clone(), b);
                        }
                    }
                }
                Found::Value(v) => {
                    if set.ambiguous.contains(&v.name) {
                        continue;
                    }
                    if set.booleans.contains_key(&v.name) {
                        set.booleans.remove(&v.name);
                        set.ambiguous.insert(v.name);
                        continue;
                    }
                    match set.values.get_mut(&v.name) {
                        Some(old) if old.default != v.default || old.kind != v.kind => {
                            set.values.remove(&v.name);
                            set.ambiguous.insert(v.name);
                        }
                        Some(old) => {
                            for a in v.allowed {
                                if !old.allowed.contains(&a) {
                                    old.allowed.push(a);
                                }
                            }
                        }
                        None => {
                            set.values.insert(v.name.clone(), v);
                        }
                    }
                }
            }
        }
        set
    }

    /// The options at their defaults as macros, as Iris passes them to the properties
    /// preprocessor: booleans that are on → `NAME` (empty value), value options →
    /// `NAME value`.
    pub fn defines(&self) -> Defines {
        self.defines_with(&OptionValues::new())
    }

    /// Like [`Self::defines`], with `values` in place of the defaults (invalid ones ignored).
    pub fn defines_with(&self, values: &OptionValues) -> Defines {
        let mut d = Defines::new();
        for b in self.booleans.values() {
            if self.bool_value(&b.name, values).unwrap_or(b.default) {
                d.insert(b.name.clone(), String::new());
            }
        }
        for v in self.values.values() {
            d.insert(
                v.name.clone(),
                self.text_value(&v.name, values).unwrap_or_default(),
            );
        }
        d
    }

    /// Whether `name` is an option of the pack.
    pub fn contains(&self, name: &str) -> bool {
        self.booleans.contains_key(name) || self.values.contains_key(name)
    }

    /// An option's value as shipped (`"true"` / `"false"` for on/off options).
    pub fn default_value(&self, name: &str) -> Option<String> {
        if let Some(b) = self.booleans.get(name) {
            return Some(b.default.to_string());
        }
        self.values.get(name).map(|v| v.default.clone())
    }

    /// An option's value under `values`: its entry there when valid, else the default.
    pub fn value(&self, name: &str, values: &OptionValues) -> Option<String> {
        if self.booleans.contains_key(name) {
            return self.bool_value(name, values).map(|b| b.to_string());
        }
        self.text_value(name, values)
    }

    /// An on/off option's value under `values`.
    pub fn bool_value(&self, name: &str, values: &OptionValues) -> Option<bool> {
        let b = self.booleans.get(name)?;
        Some(
            values
                .get(name)
                .and_then(|v| parse_bool(v))
                .unwrap_or(b.default),
        )
    }

    fn text_value(&self, name: &str, values: &OptionValues) -> Option<String> {
        let v = self.values.get(name)?;
        Some(
            values
                .get(name)
                .filter(|x| v.allowed.contains(x))
                .unwrap_or(&v.default)
                .clone(),
        )
    }

    /// `values` reduced to what changes something: known options with a valid value that
    /// differs from the default (`"true"`/`"false"` written as such). Others are dropped,
    /// unknown names and invalid values with a log line.
    pub fn clean(&self, values: &OptionValues) -> OptionValues {
        let mut out = OptionValues::new();
        for (name, value) in values {
            if let Some(b) = self.booleans.get(name) {
                match parse_bool(value) {
                    Some(on) if on != b.default => {
                        out.insert(name.clone(), on.to_string());
                    }
                    Some(_) => {}
                    None => log::warn!("shader pack option {name}: {value:?} isn't on or off"),
                }
            } else if let Some(v) = self.values.get(name) {
                if !v.allowed.contains(value) {
                    log::warn!("shader pack option {name}: {value:?} isn't one of its values");
                } else if *value != v.default {
                    out.insert(name.clone(), value.clone());
                }
            } else {
                log::debug!("shader pack option {name} doesn't exist; dropped");
            }
        }
        out
    }

    /// `text` (a source file) with each line that declares an option rewritten to its value
    /// under `values`, as OptiFine and Iris edit a pack's sources: an on/off `#define` gains
    /// or loses its leading `//`, a value `#define` or `const` gets the new value in place.
    /// `None` when no line changes.
    pub fn rewrite(&self, text: &str, values: &OptionValues) -> Option<String> {
        if values.is_empty() {
            return None;
        }
        let mut changed = false;
        let mut out = String::with_capacity(text.len() + 64);
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                out.push('\n');
            }
            match self.rewrite_line(line, values) {
                Some(new) => {
                    changed = true;
                    out.push_str(&new);
                }
                None => out.push_str(line),
            }
        }
        changed.then_some(out)
    }

    /// One line rewritten, or `None` when it declares no option or already has its value.
    fn rewrite_line(&self, line: &str, values: &OptionValues) -> Option<String> {
        let mut found = Vec::new();
        parse_line(
            "",
            line.trim_end_matches('\r'),
            &mut found,
            &mut BTreeSet::new(),
        );
        match found.pop()? {
            Found::Bool(b) => {
                let want = self.bool_value(&b.name, values)?;
                let known = &self.booleans[&b.name];
                if known.kind != b.kind || want == b.default {
                    return None;
                }
                let indent = &line[..line.len() - line.trim_start().len()];
                match b.kind {
                    OptionKind::Define => {
                        let body = line.trim_start().trim_start_matches('/').trim_start();
                        Some(if want {
                            format!("{indent}{body}")
                        } else {
                            format!("{indent}//{body}")
                        })
                    }
                    OptionKind::Const => {
                        replace_value(line, &b.name, b.kind, if want { "true" } else { "false" })
                    }
                }
            }
            Found::Value(v) => {
                let known = self.values.get(&v.name)?;
                let want = self.text_value(&v.name, values)?;
                if known.kind != v.kind || want == v.default {
                    return None;
                }
                replace_value(line, &v.name, v.kind, &want)
            }
        }
    }
}

/// `"true"`/`"false"` (also `on`/`off`, `1`/`0`, any case).
fn parse_bool(text: &str) -> Option<bool> {
    match text.trim().to_ascii_lowercase().as_str() {
        "true" | "on" | "1" => Some(true),
        "false" | "off" | "0" => Some(false),
        _ => None,
    }
}

/// `line` with the value token of its option declaration replaced: the word after
/// `#define NAME`, or after `=` in a `const` line.
fn replace_value(line: &str, name: &str, kind: OptionKind, value: &str) -> Option<String> {
    let start = match kind {
        OptionKind::Define => {
            let at = line.find("#define")? + "#define".len();
            let rest = &line[at..];
            let name_at = at + rest.find(name)? + name.len();
            name_at + (line[name_at..].len() - line[name_at..].trim_start().len())
        }
        OptionKind::Const => {
            let at = line.find('=')? + 1;
            at + (line[at..].len() - line[at..].trim_start().len())
        }
    };
    let token = line[start..]
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '+')))
        .unwrap_or(line.len() - start);
    if token == 0 {
        return None;
    }
    Some(format!(
        "{}{value}{}",
        &line[..start],
        &line[start + token..]
    ))
}

/// Option values from Iris's (and OptiFine's) `shaderpacks/<pack>.txt`: `NAME=value` lines.
pub fn parse_iris_options(text: &str) -> OptionValues {
    crate::properties::parse_properties(text)
        .into_iter()
        .map(|(k, v)| (k, v.trim().to_string()))
        .collect()
}

/// A small cursor over one trimmed line.
struct Cursor<'a>(&'a str);

impl<'a> Cursor<'a> {
    fn literal(&mut self, lit: &str) -> bool {
        match self.0.strip_prefix(lit) {
            Some(rest) => {
                self.0 = rest;
                true
            }
            None => false,
        }
    }

    fn whitespace(&mut self) -> bool {
        let t = self.0.trim_start();
        let took = t.len() < self.0.len();
        self.0 = t;
        took
    }

    fn take_while(&mut self, f: impl Fn(char) -> bool) -> Option<&'a str> {
        let end = self.0.find(|c: char| !f(c)).unwrap_or(self.0.len());
        if end == 0 {
            return None;
        }
        let (word, rest) = self.0.split_at(end);
        self.0 = rest;
        Some(word)
    }

    fn word(&mut self) -> Option<&'a str> {
        self.take_while(|c| c.is_ascii_alphanumeric() || c == '_')
    }

    fn word_or_number(&mut self) -> Option<&'a str> {
        self.take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '+'))
    }

    /// Takes `//` (one or more slashes).
    fn comment(&mut self) -> bool {
        if !self.0.starts_with("//") {
            return false;
        }
        self.0 = self.0.trim_start_matches('/');
        true
    }

    fn end(&self) -> bool {
        self.0.is_empty()
    }
}

fn parse_line(path: &str, line: &str, found: &mut Vec<Found>, referenced: &mut BTreeSet<String>) {
    if !(line.contains("#define")
        || line.contains("const")
        || line.contains("#ifdef")
        || line.contains("#ifndef"))
    {
        return;
    }
    let mut c = Cursor(line.trim());
    if c.literal("#ifdef") || c.literal("#ifndef") {
        if c.whitespace()
            && let Some(name) = c.word()
        {
            c.whitespace();
            if c.end() {
                referenced.insert(name.to_string());
            }
        }
    } else if c.literal("const") {
        parse_const(path, c, found);
    } else if c.0.contains("#define") {
        parse_define(path, c, found);
    }
}

fn parse_const(path: &str, mut c: Cursor<'_>, found: &mut Vec<Found>) {
    if !c.whitespace() {
        return;
    }
    let boolean = if c.literal("int") || c.literal("float") {
        false
    } else if c.literal("bool") {
        true
    } else {
        return;
    };
    if !c.whitespace() {
        return;
    }
    let Some(name) = c.word() else { return };
    c.whitespace();
    if !c.literal("=") {
        return;
    }
    c.whitespace();
    let Some(value) = c.word_or_number() else {
        return;
    };
    c.whitespace();
    if !c.literal(";") {
        return;
    }
    c.whitespace();
    let comment = if c.comment() {
        Some(c.0.trim().to_string())
    } else if c.end() {
        None
    } else {
        return;
    };
    if !is_const_option(name) {
        return;
    }
    if boolean {
        let default = match value {
            "true" => true,
            "false" => false,
            _ => return,
        };
        found.push(Found::Bool(BoolOption {
            name: name.into(),
            kind: OptionKind::Const,
            default,
            comment: comment.filter(|c| !c.is_empty()),
            file: path.into(),
        }));
    } else if let Some(v) = value_option(path, OptionKind::Const, name, value, comment) {
        found.push(Found::Value(v));
    }
}

fn parse_define(path: &str, mut c: Cursor<'_>, found: &mut Vec<Found>) {
    let commented_out = c.comment();
    c.whitespace();
    if !c.literal("#define") || !c.whitespace() {
        return;
    }
    let Some(name) = c.word() else { return };
    let took_space = c.whitespace();
    let boolean = |comment: Option<String>| {
        Found::Bool(BoolOption {
            name: name.into(),
            kind: OptionKind::Define,
            default: !commented_out,
            comment: comment.filter(|c| !c.is_empty()),
            file: path.into(),
        })
    };
    if c.end() {
        found.push(boolean(None));
        return;
    }
    if c.comment() {
        found.push(boolean(Some(c.0.trim().to_string())));
        return;
    }
    if !took_space || commented_out {
        // Leading `//` is only allowed on boolean options.
        return;
    }
    let Some(value) = c.word_or_number() else {
        return;
    };
    c.whitespace();
    if !c.comment() {
        return; // a value without a comment (and so without a value list) isn't an option
    }
    let comment = c.0.trim().to_string();
    if let Some(v) = value_option(path, OptionKind::Define, name, value, Some(comment)) {
        found.push(Found::Value(v));
    }
}

/// A value option from its comment's `[a b c]` list; `None` without a list.
fn value_option(
    path: &str,
    kind: OptionKind,
    name: &str,
    default: &str,
    comment: Option<String>,
) -> Option<ValueOption> {
    let comment = comment?;
    let open = comment.find('[')?;
    let close = open + comment[open..].find(']')?;
    let mut allowed: Vec<String> = comment[open + 1..close]
        .split_whitespace()
        .map(str::to_string)
        .collect();
    if !allowed.iter().any(|a| a == default) {
        allowed.push(default.to_string());
    }
    let rest = format!("{}{}", &comment[..open], &comment[close + 1..]);
    let rest = rest.trim();
    Some(ValueOption {
        name: name.into(),
        kind,
        default: default.into(),
        allowed,
        comment: (!rest.is_empty()).then(|| rest.to_string()),
        file: path.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTINGS: &str = "\
#define SHADOW // Enables shadows
//#define TAA // Temporal AA
// #define FXAA
#define UNREFERENCED
#define SHADOW_QUALITY 2 // Shadow quality [1 2 3]
#define MODE MODE_A //[MODE_A MODE_B]
#define NO_LIST 4 // just a constant
//#define COMMENTED_VALUE 3 // [1 2 3]
#define BAD_LIST 0.5 // [0.25 0.75]
const int shadowMapResolution = 2048; // Resolution [1024 2048 4096]
const float sunPathRotation = -40.0; //[-40.0 0.0 40.0]
const bool shadowHardwareFiltering = true;
const int notAnOption = 3; // [1 2 3]
const vec3 alsoNot = vec3(1.0); // [1]
    #define INDENTED // indented boolean
#define SHADOW // duplicate, same default
";

    const PROGRAM: &str = "\
#ifdef SHADOW
#endif
#ifndef TAA
#endif
#ifdef FXAA
#endif
#ifdef INDENTED
#endif
#if defined UNREFERENCED
#endif
";

    #[test]
    fn discovers_options_like_iris() {
        let set = OptionSet::discover([("lib/settings.glsl", SETTINGS), ("world0/x.fsh", PROGRAM)]);
        let b = |n: &str| set.booleans.get(n).map(|o| o.default);
        assert_eq!(b("SHADOW"), Some(true));
        assert_eq!(b("TAA"), Some(false));
        assert_eq!(b("FXAA"), Some(false));
        assert_eq!(b("INDENTED"), Some(true));
        assert_eq!(b("UNREFERENCED"), None, "only #if defined references it");
        assert_eq!(b("shadowHardwareFiltering"), Some(true));
        assert_eq!(
            set.booleans["SHADOW"].comment.as_deref(),
            Some("Enables shadows")
        );
        assert_eq!(set.booleans["SHADOW"].file, "lib/settings.glsl");

        let v = &set.values["SHADOW_QUALITY"];
        assert_eq!((v.default.as_str(), v.allowed.len()), ("2", 3));
        assert_eq!(v.comment.as_deref(), Some("Shadow quality"));
        assert_eq!(set.values["MODE"].allowed, ["MODE_A", "MODE_B"]);
        assert_eq!(set.values["BAD_LIST"].allowed, ["0.25", "0.75", "0.5"]);
        assert_eq!(set.values["shadowMapResolution"].default, "2048");
        assert_eq!(set.values["shadowMapResolution"].kind, OptionKind::Const);
        assert_eq!(set.values["sunPathRotation"].default, "-40.0");
        for absent in ["NO_LIST", "COMMENTED_VALUE", "notAnOption", "alsoNot"] {
            assert!(!set.values.contains_key(absent), "{absent}");
            assert!(!set.booleans.contains_key(absent), "{absent}");
        }
        assert!(set.ambiguous.is_empty());
    }

    #[test]
    fn conflicting_declarations_are_dropped() {
        let a = "#define SHADOW\n#define LEVEL 1 // [1 2]\n#ifdef SHADOW\n#endif\n";
        let b = "//#define SHADOW\n#define LEVEL 2 // [1 2]\n";
        let set = OptionSet::discover([("a.glsl", a), ("b.glsl", b)]);
        assert!(set.booleans.is_empty() && set.values.is_empty());
        assert_eq!(
            set.ambiguous.iter().map(String::as_str).collect::<Vec<_>>(),
            ["LEVEL", "SHADOW"]
        );
    }

    #[test]
    fn same_value_option_twice_merges_allowed_values() {
        let a = "#define LEVEL 1 // [1 2]\n";
        let b = "#define LEVEL 1 // [1 3]\n";
        let set = OptionSet::discover([("a.glsl", a), ("b.glsl", b)]);
        assert_eq!(set.values["LEVEL"].allowed, ["1", "2", "3"]);
    }

    #[test]
    fn defines_hold_the_defaults() {
        let set = OptionSet::discover([("lib/settings.glsl", SETTINGS), ("world0/x.fsh", PROGRAM)]);
        let d = set.defines();
        assert_eq!(d.get("SHADOW").map(String::as_str), Some(""));
        assert!(!d.contains_key("TAA"));
        assert_eq!(d.get("SHADOW_QUALITY").map(String::as_str), Some("2"));
        assert_eq!(
            d.get("shadowMapResolution").map(String::as_str),
            Some("2048")
        );
    }

    fn values(pairs: &[(&str, &str)]) -> OptionValues {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn values_are_checked_and_cleaned() {
        let set = OptionSet::discover([("lib/settings.glsl", SETTINGS), ("world0/x.fsh", PROGRAM)]);
        let v = values(&[
            ("SHADOW", "false"),
            ("TAA", "false"),
            ("SHADOW_QUALITY", "3"),
            ("MODE", "MODE_C"),
            ("shadowMapResolution", "2048"),
            ("NOT_AN_OPTION", "1"),
            ("FXAA", "maybe"),
        ]);
        let clean = set.clean(&v);
        assert_eq!(
            clean,
            values(&[("SHADOW", "false"), ("SHADOW_QUALITY", "3")])
        );
        assert_eq!(
            set.value("MODE", &v).as_deref(),
            Some("MODE_A"),
            "invalid → default"
        );
        assert_eq!(set.value("SHADOW", &v).as_deref(), Some("false"));
        assert_eq!(
            set.value("TAA", &values(&[("TAA", "on")])).as_deref(),
            Some("true")
        );
        let d = set.defines_with(&v);
        assert!(!d.contains_key("SHADOW"));
        assert_eq!(d.get("SHADOW_QUALITY").map(String::as_str), Some("3"));
        assert_eq!(set.default_value("SHADOW").as_deref(), Some("true"));
    }

    #[test]
    fn rewrites_declaring_lines() {
        let set = OptionSet::discover([("lib/settings.glsl", SETTINGS), ("world0/x.fsh", PROGRAM)]);
        let v = values(&[
            ("SHADOW", "false"),
            ("TAA", "true"),
            ("FXAA", "true"),
            ("INDENTED", "false"),
            ("SHADOW_QUALITY", "3"),
            ("MODE", "MODE_B"),
            ("shadowMapResolution", "4096"),
            ("sunPathRotation", "0.0"),
            ("shadowHardwareFiltering", "false"),
            ("NO_LIST", "9"),
        ]);
        let out = set.rewrite(SETTINGS, &v).expect("changed");
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], "//#define SHADOW // Enables shadows");
        assert_eq!(lines[1], "#define TAA // Temporal AA");
        assert_eq!(lines[2], "#define FXAA");
        assert_eq!(
            lines[4],
            "#define SHADOW_QUALITY 3 // Shadow quality [1 2 3]"
        );
        assert_eq!(lines[5], "#define MODE MODE_B //[MODE_A MODE_B]");
        assert_eq!(
            lines[6], "#define NO_LIST 4 // just a constant",
            "not an option"
        );
        assert_eq!(
            lines[9],
            "const int shadowMapResolution = 4096; // Resolution [1024 2048 4096]"
        );
        assert_eq!(
            lines[10],
            "const float sunPathRotation = 0.0; //[-40.0 0.0 40.0]"
        );
        assert_eq!(lines[11], "const bool shadowHardwareFiltering = false;");
        assert_eq!(lines[14], "    //#define INDENTED // indented boolean");
        assert_eq!(lines[15], "//#define SHADOW // duplicate, same default");
        assert_eq!(set.rewrite(SETTINGS, &OptionValues::new()), None);
        assert_eq!(set.rewrite(PROGRAM, &v), None, "no declarations");
        // Defaults asked for explicitly change nothing.
        assert_eq!(set.rewrite(SETTINGS, &values(&[("SHADOW", "true")])), None);
    }

    #[test]
    fn rewriting_keeps_crlf_line_ends() {
        let set = OptionSet::discover([("a.glsl", "#define A // x\r\n#ifdef A\r\n#endif\r\n")]);
        let out = set
            .rewrite("#define A // x\r\n#ifdef A\r\n", &values(&[("A", "false")]))
            .unwrap();
        assert_eq!(out, "//#define A // x\r\n#ifdef A\r\n");
    }

    #[test]
    fn reads_iris_option_files() {
        let v = parse_iris_options("# comment\nSHADOW=false\nSHADOW_QUALITY = 3\n");
        assert_eq!(v, values(&[("SHADOW", "false"), ("SHADOW_QUALITY", "3")]));
    }

    #[test]
    fn const_option_names() {
        assert!(is_const_option("shadowMapResolution"));
        assert!(is_const_option("shadowcolor0Mipmap"));
        assert!(is_const_option("shadowColor1MinMagNearest"));
        assert!(is_const_option("shadowHardwareFiltering1"));
        assert!(!is_const_option("shadowcolorMipmap"));
        assert!(!is_const_option("shadowHardwareFilteringX"));
        assert!(!is_const_option("colortex0Format"));
    }
}
