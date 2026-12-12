//! `shaders.properties` (and the other `.properties` files of a pack).
//!
//! Packs write these as Java properties files that first go through a C-style preprocessor
//! (`#if MC_VERSION >= 11800`, `#ifdef SOME_OPTION`), with the standard macros and the
//! options' values defined. Aktis keeps every entry (in order) and gives typed access to the
//! parts the engine uses; see `docs/subsystems/shader-packs.md` → "Properties" for which
//! keys are read so far.

use crate::cpp::{self, Defines};

/// One `key=value` line of a properties file, in file order. Values are trimmed; line
/// continuations (`\` at the end of a line) are joined.
pub fn parse_properties(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut logical = String::new();
    for raw in text.lines() {
        // Leading whitespace is dropped, also on continuation lines.
        let line = raw.trim_start();
        if logical.is_empty() && (line.starts_with('#') || line.starts_with('!')) {
            continue;
        }
        let trailing = line.len() - line.trim_end_matches('\\').len();
        if trailing % 2 == 1 {
            logical.push_str(&line[..line.len() - 1]);
            continue;
        }
        logical.push_str(line);
        let entry = std::mem::take(&mut logical);
        if let Some(kv) = split_entry(&entry) {
            out.push(kv);
        }
    }
    if let Some(kv) = split_entry(&logical) {
        out.push(kv);
    }
    out
}

fn split_entry(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    let sep = line
        .find(['=', ':'])
        .or_else(|| line.find(char::is_whitespace));
    Some(match sep {
        Some(i) => (
            line[..i].trim().to_string(),
            line[i + 1..].trim().to_string(),
        ),
        None => (line.to_string(), String::new()),
    })
}

/// A `uniform.<type>.<name>` or `variable.<type>.<name>` entry: a value the pack computes
/// from built-in inputs (expressions are evaluated later, M5 task 6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomUniform {
    /// `true` for `uniform.*` (visible to shaders), `false` for `variable.*` (helpers).
    pub uniform: bool,
    /// Declared type (`float`, `int`, `bool`, `vec2`, `vec3`, `vec4`).
    pub ty: String,
    /// Name.
    pub name: String,
    /// Expression text as written.
    pub expression: String,
}

/// A pack's `shaders.properties` after preprocessing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShaderProperties {
    /// Every entry in file order (a later duplicate key overrides an earlier one in
    /// [`ShaderProperties::get`]).
    pub entries: Vec<(String, String)>,
    /// `uniform.*` and `variable.*` entries in file order (order matters: later ones may
    /// use earlier ones).
    pub custom_uniforms: Vec<CustomUniform>,
}

impl ShaderProperties {
    /// Preprocesses `text` with `defines` (updated by any `#define` in it) and parses it.
    pub fn parse(text: &str, defines: &mut Defines) -> Self {
        let pre = cpp::preprocess(text, defines);
        let entries = parse_properties(&pre);
        let custom_uniforms = entries
            .iter()
            .filter_map(|(k, v)| {
                let (uniform, rest) = match k.strip_prefix("uniform.") {
                    Some(r) => (true, r),
                    None => (false, k.strip_prefix("variable.")?),
                };
                let (ty, name) = rest.split_once('.')?;
                Some(CustomUniform {
                    uniform,
                    ty: ty.to_string(),
                    name: name.to_string(),
                    expression: v.clone(),
                })
            })
            .collect();
        Self {
            entries,
            custom_uniforms,
        }
    }

    /// The value of `key` (the last entry with that key).
    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// Iris feature flags the pack lists (M24 task 2): `iris.features.required` with
    /// `required`, else `iris.features.optional`; names upper-cased, split at spaces and
    /// commas, in file order without repeats.
    pub fn feature_flags(&self, required: bool) -> Vec<String> {
        let key = if required {
            "iris.features.required"
        } else {
            "iris.features.optional"
        };
        let mut out: Vec<String> = Vec::new();
        for name in self
            .get(key)
            .unwrap_or("")
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|n| !n.is_empty())
        {
            let name = name.to_ascii_uppercase();
            if !out.contains(&name) {
                out.push(name);
            }
        }
        out
    }

    /// Entries whose key starts with `prefix`, as (key without the prefix, value), in file
    /// order: `with_prefix("alphaTest.")` → `("gbuffers_water", "GREATER 0.001")`, …
    pub fn with_prefix<'a>(&'a self, prefix: &'a str) -> impl Iterator<Item = (&'a str, &'a str)> {
        self.entries
            .iter()
            .filter_map(move |(k, v)| Some((k.strip_prefix(prefix)?, v.as_str())))
    }

    /// Whether `program` in the folder `dir` (`"world0"`, or `""` for the pack root) is
    /// enabled: `program.<dir>/<program>.enabled`, else `program.<program>.enabled`, an
    /// expression over the options (on = 1); enabled when neither key exists.
    pub fn program_enabled(&self, dir: &str, program: &str, defines: &Defines) -> bool {
        let scoped = (!dir.is_empty())
            .then(|| self.get(&format!("program.{dir}/{program}.enabled")))
            .flatten();
        let Some(expr) = scoped.or_else(|| self.get(&format!("program.{program}.enabled"))) else {
            return true;
        };
        match cpp::eval(expr, defines) {
            Ok(v) => v != 0.0,
            Err(e) => {
                log::warn!("program.{program}.enabled = {expr}: {e}; keeping it enabled");
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_java_style_properties() {
        let text = "# comment\n! also comment\nkey=value\n  spaced = a b  \ncolon: x\n\
                    cont=one \\\n    two\nbare\nwhite space\nescaped=ends with \\\\\n";
        let e = parse_properties(text);
        let pairs: Vec<(&str, &str)> = e.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(
            pairs,
            [
                ("key", "value"),
                ("spaced", "a b"),
                ("colon", "x"),
                ("cont", "one two"),
                ("bare", ""),
                ("white", "space"),
                ("escaped", "ends with \\\\"),
            ]
        );
    }

    const PROPS: &str = "\
#Program Toggle
program.world0/shadow.enabled=SHADOW
program.world-1/shadow.enabled=SHADOW && MCBL
program.composite2.enabled=MOTION_BLUR
program.world0/composite7.enabled=TAA && !RETRO
alphaTest.gbuffers_water=GREATER 0.001
texture.noise=tex/noise.png
variable.float.a=frac(sunAngle - 0.03)
uniform.float.timeAngle=a * 0.5
#if MC_VERSION >= 11800
uniform.float.isCold=smooth(1, if(in(biome, \\
    BIOME_GROVE), 1, 0), 10, 10)
#else
uniform.float.isCold=0
#endif
#ifndef SHADOW
shadowEntities=false
#endif
";

    #[test]
    fn preprocesses_and_reads_the_parts_aktis_uses() {
        let mut d: Defines = [("MC_VERSION", "260300"), ("SHADOW", ""), ("TAA", "")]
            .into_iter()
            .map(|(k, v)| (k.into(), v.into()))
            .collect();
        let p = ShaderProperties::parse(PROPS, &mut d);
        assert_eq!(p.get("texture.noise"), Some("tex/noise.png"));
        assert_eq!(p.get("shadowEntities"), None);
        let alpha: Vec<_> = p.with_prefix("alphaTest.").collect();
        assert_eq!(alpha, [("gbuffers_water", "GREATER 0.001")]);
        let names: Vec<_> = p
            .custom_uniforms
            .iter()
            .map(|u| (u.uniform, u.ty.as_str(), u.name.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                (false, "float", "a"),
                (true, "float", "timeAngle"),
                (true, "float", "isCold")
            ]
        );
        assert_eq!(
            p.custom_uniforms[2].expression,
            "smooth(1, if(in(biome, BIOME_GROVE), 1, 0), 10, 10)"
        );

        assert!(p.program_enabled("world0", "shadow", &d));
        assert!(!p.program_enabled("world-1", "shadow", &d), "MCBL is off");
        assert!(p.program_enabled("world0", "composite7", &d));
        assert!(
            !p.program_enabled("world0", "composite2", &d),
            "unscoped key"
        );
        assert!(p.program_enabled("world0", "final", &d), "no key: enabled");
        d.insert("RETRO".into(), String::new());
        assert!(!p.program_enabled("world0", "composite7", &d));
    }

    #[test]
    fn old_versions_take_the_else_branch() {
        let mut d: Defines = [("MC_VERSION".to_string(), "11605".to_string())].into();
        let p = ShaderProperties::parse(PROPS, &mut d);
        assert_eq!(p.get("uniform.float.isCold"), Some("0"));
        assert_eq!(p.get("shadowEntities"), Some("false"));
    }
}
