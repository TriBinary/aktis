//! A shader pack's option menu (M19 task 1): the screens, sliders and profiles of
//! `shaders.properties` and the labels of `lang/en_us.lang`, re-implemented from OptiFine's
//! documented format with Iris as the behavioural reference (no code copied).
//!
//! | Line | Meaning |
//! |---|---|
//! | `screen = A B [SUB] <empty> <profile> *` | The main screen: options, a link to `screen.SUB`, a gap, the profile picker, every option on no screen |
//! | `screen.SUB = …` | A sub-screen, same items |
//! | `sliders = A B` | Value options shown as sliders |
//! | `profile.NAME = A !B C:v D=v profile.OTHER` | A profile: `A` on, `B` off, `C` and `D` set to `v`, `OTHER`'s values first |
//!
//! Without `screen`, the main screen lists every option by name. `screen.*.columns` is
//! ignored (the app shows one column). In the lang file `option.X`, `option.X.comment`,
//! `screen.X`, `value.X.v` and `profile.X` name things; `§` colour codes are dropped.

use std::collections::{BTreeMap, BTreeSet};

use crate::options::{OptionSet, OptionValues};
use crate::properties::ShaderProperties;

/// How deep `profile.OTHER` may nest.
const MAX_PROFILE_DEPTH: usize = 16;

/// One item on a screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuItem {
    /// An option, by name.
    Option(String),
    /// A link to a sub-screen, by name (`screen.<name>`).
    Screen(String),
    /// A gap (`<empty>`).
    Empty,
    /// The profile picker (`<profile>`).
    Profile,
}

/// A named set of option values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    /// Name after `profile.`.
    pub name: String,
    /// Every value it sets, included profiles resolved (later entries win).
    pub values: OptionValues,
}

/// Labels from `lang/en_us.lang`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lang {
    entries: BTreeMap<String, String>,
}

impl Lang {
    /// Reads a lang file: `key=value` lines, `#` comments; `§` colour codes are dropped.
    pub fn parse(text: &str) -> Self {
        let mut entries = BTreeMap::new();
        for line in text.lines() {
            let line = line.trim_start_matches('\u{feff}').trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                entries.insert(k.trim().to_string(), strip_colour_codes(v.trim()));
            }
        }
        Self { entries }
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.entries
            .get(key)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
    }

    /// An option's label: `option.<name>`, else the name.
    pub fn option(&self, name: &str) -> String {
        self.get(&format!("option.{name}"))
            .unwrap_or(name)
            .to_string()
    }

    /// An option's tooltip: `option.<name>.comment`.
    pub fn option_comment(&self, name: &str) -> Option<&str> {
        self.get(&format!("option.{name}.comment"))
    }

    /// A screen's label: `screen.<name>`, else the name.
    pub fn screen(&self, name: &str) -> String {
        self.get(&format!("screen.{name}"))
            .unwrap_or(name)
            .to_string()
    }

    /// A value's label: `value.<option>.<value>`, else the value.
    pub fn value(&self, option: &str, value: &str) -> String {
        self.get(&format!("value.{option}.{value}"))
            .unwrap_or(value)
            .to_string()
    }

    /// A profile's label: `profile.<name>`, else the name.
    pub fn profile(&self, name: &str) -> String {
        self.get(&format!("profile.{name}"))
            .unwrap_or(name)
            .to_string()
    }
}

/// Drops Minecraft's `§x` formatting codes.
fn strip_colour_codes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '§' {
            chars.next();
        } else {
            out.push(c);
        }
    }
    out
}

/// A pack's option menu.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OptionMenu {
    /// Screens by name; `""` is the main screen.
    pub screens: BTreeMap<String, Vec<MenuItem>>,
    /// Value options shown as sliders.
    pub sliders: BTreeSet<String>,
    /// Profiles in file order.
    pub profiles: Vec<Profile>,
    /// Labels.
    pub lang: Lang,
}

impl OptionMenu {
    /// Builds the menu from preprocessed `shaders.properties`, the pack's options and its
    /// lang file. Unknown option names and links to screens that don't exist are left out.
    pub fn build(properties: &ShaderProperties, options: &OptionSet, lang: Option<&str>) -> Self {
        let lang = lang.map(Lang::parse).unwrap_or_default();
        let defined: BTreeSet<&str> = properties
            .with_prefix("screen.")
            .map(|(k, _)| k)
            .filter(|k| !k.contains('.'))
            .collect();
        let mut raw: BTreeMap<String, Vec<String>> = BTreeMap::new();
        if let Some(main) = properties.get("screen") {
            raw.insert(String::new(), words(main));
        }
        for name in &defined {
            if let Some(v) = properties.get(&format!("screen.{name}")) {
                raw.insert((*name).to_string(), words(v));
            }
        }
        let all: Vec<String> = options
            .booleans
            .keys()
            .chain(options.values.keys())
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut screens = BTreeMap::new();
        if raw.is_empty() {
            screens.insert(
                String::new(),
                all.iter().cloned().map(MenuItem::Option).collect(),
            );
        } else {
            let placed: BTreeSet<&str> = raw
                .values()
                .flatten()
                .map(String::as_str)
                .filter(|w| options.contains(w))
                .collect();
            for (name, items) in &raw {
                let mut out = Vec::new();
                for w in items {
                    match w.as_str() {
                        "<empty>" => out.push(MenuItem::Empty),
                        "<profile>" => out.push(MenuItem::Profile),
                        "*" => out.extend(
                            all.iter()
                                .filter(|o| !placed.contains(o.as_str()))
                                .cloned()
                                .map(MenuItem::Option),
                        ),
                        w if w.starts_with('[') && w.ends_with(']') && w.len() > 2 => {
                            let sub = &w[1..w.len() - 1];
                            if raw.contains_key(sub) {
                                out.push(MenuItem::Screen(sub.to_string()));
                            }
                        }
                        w if options.contains(w) => out.push(MenuItem::Option(w.to_string())),
                        _ => {}
                    }
                }
                screens.insert(name.clone(), out);
            }
            screens.entry(String::new()).or_default();
        }
        let sliders = properties
            .get("sliders")
            .map(|v| {
                words(v)
                    .into_iter()
                    .filter(|w| options.values.contains_key(w))
                    .collect()
            })
            .unwrap_or_default();
        let declared: Vec<(String, String)> = properties
            .with_prefix("profile.")
            .filter(|(k, _)| !k.contains('.'))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let mut profiles: Vec<Profile> = Vec::new();
        for (name, _) in &declared {
            if profiles.iter().any(|p| &p.name == name) {
                continue;
            }
            let mut values = OptionValues::new();
            resolve_profile(name, &declared, options, &mut values, 0);
            profiles.push(Profile {
                name: name.clone(),
                values,
            });
        }
        Self {
            screens,
            sliders,
            profiles,
            lang,
        }
    }

    /// The first profile whose every value matches `values` (unset options at their
    /// defaults), or `None` ("Custom").
    pub fn current_profile(&self, options: &OptionSet, values: &OptionValues) -> Option<&str> {
        self.profiles
            .iter()
            .find(|p| {
                !p.values.is_empty()
                    && p.values
                        .iter()
                        .all(|(k, v)| options.value(k, values).as_deref() == Some(v.as_str()))
            })
            .map(|p| p.name.as_str())
    }

    /// `values` with the profile's values applied, cleaned (only what differs from the
    /// defaults stays). Options the profile doesn't name keep their values.
    pub fn apply_profile(
        &self,
        name: &str,
        options: &OptionSet,
        values: &OptionValues,
    ) -> OptionValues {
        let mut out = values.clone();
        if let Some(p) = self.profiles.iter().find(|p| p.name == name) {
            out.extend(p.values.clone());
        }
        options.clean(&out)
    }
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

fn resolve_profile(
    name: &str,
    declared: &[(String, String)],
    options: &OptionSet,
    out: &mut OptionValues,
    depth: usize,
) {
    if depth > MAX_PROFILE_DEPTH {
        log::warn!("shader pack profile {name}: profiles nest too deep");
        return;
    }
    let Some((_, text)) = declared.iter().rev().find(|(k, _)| k == name) else {
        return;
    };
    for w in text.split_whitespace() {
        if let Some(other) = w.strip_prefix("profile.") {
            resolve_profile(other, declared, options, out, depth + 1);
        } else if let Some(off) = w.strip_prefix('!') {
            if options.booleans.contains_key(off) {
                out.insert(off.to_string(), "false".into());
            }
        } else if let Some((k, v)) = w.split_once([':', '=']) {
            if options.contains(k) {
                out.insert(k.to_string(), v.to_string());
            }
        } else if options.booleans.contains_key(w) {
            out.insert(w.to_string(), "true".into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTINGS: &str = "\
#define SHADOWS // [on]
//#define TAA
#define QUALITY 2 // [1 2 3]
#define STRENGTH 0.5 // [0.0 0.5 1.0]
#define HIDDEN 1 // [1 2]
#ifdef SHADOWS
#endif
#ifdef TAA
#endif
";

    fn options() -> OptionSet {
        OptionSet::discover([("lib/settings.glsl", SETTINGS)])
    }

    fn props(text: &str) -> ShaderProperties {
        ShaderProperties::parse(text, &mut Default::default())
    }

    #[test]
    fn builds_screens_from_properties() {
        let p = props(
            "screen = <profile> <empty> [LIGHT] QUALITY NOPE [MISSING]\n\
             screen.LIGHT = SHADOWS STRENGTH *\n\
             screen.LIGHT.columns = 1\n\
             sliders = STRENGTH SHADOWS NOPE\n",
        );
        let m = OptionMenu::build(&p, &options(), None);
        assert_eq!(
            m.screens[""],
            [
                MenuItem::Profile,
                MenuItem::Empty,
                MenuItem::Screen("LIGHT".into()),
                MenuItem::Option("QUALITY".into()),
            ]
        );
        assert_eq!(
            m.screens["LIGHT"],
            [
                MenuItem::Option("SHADOWS".into()),
                MenuItem::Option("STRENGTH".into()),
                MenuItem::Option("HIDDEN".into()),
                MenuItem::Option("TAA".into()),
            ],
            "`*` adds the options on no screen"
        );
        assert_eq!(m.screens.len(), 2, "`.columns` isn't a screen");
        assert_eq!(
            m.sliders.iter().map(String::as_str).collect::<Vec<_>>(),
            ["STRENGTH"],
            "only value options slide"
        );
    }

    #[test]
    fn without_screens_every_option_is_listed() {
        let m = OptionMenu::build(&props(""), &options(), None);
        let names: Vec<_> = m.screens[""]
            .iter()
            .map(|i| match i {
                MenuItem::Option(n) => n.as_str(),
                _ => "?",
            })
            .collect();
        assert_eq!(names, ["HIDDEN", "QUALITY", "SHADOWS", "STRENGTH", "TAA"]);
    }

    #[test]
    fn profiles_resolve_includes_and_match() {
        let p = props(
            "profile.LOW = !SHADOWS QUALITY:1\n\
             profile.HIGH = profile.LOW SHADOWS QUALITY=3 TAA NOPE:1\n\
             profile.LOOP = profile.LOOP TAA\n",
        );
        let o = options();
        let m = OptionMenu::build(&p, &o, None);
        let names: Vec<_> = m.profiles.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["LOW", "HIGH", "LOOP"]);
        let high = &m.profiles[1].values;
        assert_eq!(high.get("SHADOWS").map(String::as_str), Some("true"));
        assert_eq!(high.get("QUALITY").map(String::as_str), Some("3"));
        assert_eq!(high.get("TAA").map(String::as_str), Some("true"));
        assert!(!high.contains_key("NOPE"));

        let low = m.apply_profile("LOW", &o, &OptionValues::new());
        assert_eq!(low.get("SHADOWS").map(String::as_str), Some("false"));
        assert_eq!(m.current_profile(&o, &low), Some("LOW"));
        assert_eq!(m.current_profile(&o, &OptionValues::new()), None);
        let high = m.apply_profile("HIGH", &o, &low);
        assert!(!high.contains_key("SHADOWS"), "back at its default");
        assert_eq!(m.current_profile(&o, &high), Some("HIGH"));
    }

    #[test]
    fn labels_come_from_the_lang_file() {
        let lang = Lang::parse(
            "# comment\n\
             option.QUALITY=§eQuality\n\
             option.QUALITY.comment=How good\n\
             screen.LIGHT=Lighting\n\
             value.QUALITY.1=Low\n\
             profile.LOW=Potato\n\
             option.EMPTY=\n",
        );
        assert_eq!(lang.option("QUALITY"), "Quality");
        assert_eq!(lang.option_comment("QUALITY"), Some("How good"));
        assert_eq!(lang.option("TAA"), "TAA");
        assert_eq!(lang.option("EMPTY"), "EMPTY");
        assert_eq!(lang.screen("LIGHT"), "Lighting");
        assert_eq!(lang.value("QUALITY", "1"), "Low");
        assert_eq!(lang.value("QUALITY", "2"), "2");
        assert_eq!(lang.profile("LOW"), "Potato");
    }
}
