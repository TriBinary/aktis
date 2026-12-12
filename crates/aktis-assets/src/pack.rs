//! Resource-pack format versions: what a pack declares in `pack.mcmeta`, what the client jar
//! supports (`version.json`), and whether the two match.
//!
//! Minecraft only warns about a mismatched pack and loads it anyway; Aktis does the same.

use std::fmt;

use serde_json::Value;

/// A resource-pack format version. Since 1.21.9 formats have a minor part (`65.2`); older
/// formats are whole numbers and are treated as minor 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PackFormat {
    /// Major version (the old `pack_format` number).
    pub major: u32,
    /// Minor version (0 before 1.21.9).
    pub minor: u32,
}

impl PackFormat {
    /// Format `major.minor`.
    pub const fn new(major: u32, minor: u32) -> Self {
        Self { major, minor }
    }
}

impl fmt::Display for PackFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.minor == 0 {
            write!(f, "{}", self.major)
        } else {
            write!(f, "{}.{}", self.major, self.minor)
        }
    }
}

/// The inclusive range of formats a pack says it works with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FormatRange {
    /// Lowest supported format.
    pub min: PackFormat,
    /// Highest supported format. A bare major number as the maximum means "any minor", stored
    /// as minor `u32::MAX`.
    pub max: PackFormat,
}

impl FormatRange {
    /// Whether `game` lies inside the range, or which side it is on.
    pub fn compatibility(&self, game: PackFormat) -> Compatibility {
        if game < self.min {
            Compatibility::TooNew
        } else if game > self.max {
            Compatibility::TooOld
        } else {
            Compatibility::Compatible
        }
    }

    /// Reads the range from a parsed `pack.mcmeta`, trying (in this order) the 1.21.9+
    /// `min_format`/`max_format`, then `supported_formats`, then `pack_format`.
    pub(crate) fn from_mcmeta(root: &Value) -> Option<Self> {
        let pack = &root["pack"];
        if let (Some(min), Some(max)) = (
            format_value(&pack["min_format"], 0),
            format_value(&pack["max_format"], u32::MAX),
        ) {
            return Some(Self { min, max });
        }
        if let Some(range) = supported_formats(&pack["supported_formats"]) {
            return Some(range);
        }
        let major = u32::try_from(pack["pack_format"].as_u64()?).ok()?;
        Some(Self::majors(major, major))
    }

    /// Reads an overlay entry's range (M18 task 8): the 1.21.9+ `min_format`/`max_format`,
    /// else `formats` in the `supported_formats` syntax.
    pub(crate) fn from_overlay(entry: &Value) -> Option<Self> {
        if let (Some(min), Some(max)) = (
            format_value(&entry["min_format"], 0),
            format_value(&entry["max_format"], u32::MAX),
        ) {
            return Some(Self { min, max });
        }
        supported_formats(&entry["formats"])
    }

    fn majors(min: u32, max: u32) -> Self {
        Self {
            min: PackFormat::new(min, 0),
            max: PackFormat::new(max, u32::MAX),
        }
    }
}

impl fmt::Display for FormatRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let max = if self.max.minor == u32::MAX {
            self.max.major.to_string()
        } else {
            self.max.to_string()
        };
        if self.min.minor == 0 && self.max.minor == u32::MAX && self.min.major == self.max.major {
            write!(f, "{max}")
        } else {
            write!(f, "{}–{max}", self.min)
        }
    }
}

/// How a pack's declared formats relate to the game's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Compatibility {
    /// The game's format is in the pack's range.
    Compatible,
    /// The pack was made for older game versions.
    TooOld,
    /// The pack was made for newer game versions.
    TooNew,
    /// The pack or the game doesn't state a format.
    Unknown,
}

/// `N` → `N.default_minor`; `[N]` → `N.default_minor`; `[N, M]` → `N.M`.
fn format_value(v: &Value, default_minor: u32) -> Option<PackFormat> {
    let num = |v: &Value| v.as_u64().and_then(|n| u32::try_from(n).ok());
    match v {
        Value::Number(_) => Some(PackFormat::new(num(v)?, default_minor)),
        Value::Array(a) => match a.as_slice() {
            [major] => Some(PackFormat::new(num(major)?, default_minor)),
            [major, minor] => Some(PackFormat::new(num(major)?, num(minor)?)),
            _ => None,
        },
        _ => None,
    }
}

/// `supported_formats`: `N`, `[min, max]` or `{"min_inclusive": min, "max_inclusive": max}`
/// (major numbers only).
fn supported_formats(v: &Value) -> Option<FormatRange> {
    let num = |v: &Value| v.as_u64().and_then(|n| u32::try_from(n).ok());
    let (min, max) = match v {
        Value::Number(_) => (num(v)?, num(v)?),
        Value::Array(a) => match a.as_slice() {
            [min, max] => (num(min)?, num(max)?),
            _ => return None,
        },
        Value::Object(o) => (num(o.get("min_inclusive")?)?, num(o.get("max_inclusive")?)?),
        _ => return None,
    };
    (min <= max).then(|| FormatRange::majors(min, max))
}

/// The resource-pack format of a client jar, from its `version.json`:
/// `pack_version` as `{"resource_major", "resource_minor"}` (1.21.9+), `{"resource"}` or a
/// bare number (older versions).
pub(crate) fn game_format(version_json: &Value) -> Option<PackFormat> {
    let pv = &version_json["pack_version"];
    let num = |v: &Value| v.as_u64().and_then(|n| u32::try_from(n).ok());
    if let Some(major) = num(&pv["resource_major"]) {
        return Some(PackFormat::new(
            major,
            num(&pv["resource_minor"]).unwrap_or(0),
        ));
    }
    if let Some(major) = num(&pv["resource"]) {
        return Some(PackFormat::new(major, 0));
    }
    num(pv).map(|major| PackFormat::new(major, 0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn range(v: Value) -> Option<FormatRange> {
        FormatRange::from_mcmeta(&json!({ "pack": v }))
    }

    #[test]
    fn pack_format_only() {
        let r = range(json!({"pack_format": 34})).unwrap();
        assert_eq!(r.min, PackFormat::new(34, 0));
        assert_eq!(r.max, PackFormat::new(34, u32::MAX));
        assert_eq!(r.to_string(), "34");
        assert_eq!(
            r.compatibility(PackFormat::new(34, 0)),
            Compatibility::Compatible
        );
        assert_eq!(
            r.compatibility(PackFormat::new(35, 0)),
            Compatibility::TooOld
        );
        assert_eq!(
            r.compatibility(PackFormat::new(33, 0)),
            Compatibility::TooNew
        );
    }

    #[test]
    fn supported_formats_forms() {
        for v in [
            json!({"pack_format": 15, "supported_formats": [15, 34]}),
            json!({"pack_format": 15, "supported_formats": {"min_inclusive": 15, "max_inclusive": 34}}),
        ] {
            let r = range(v).unwrap();
            assert_eq!(r.to_string(), "15–34");
            assert_eq!(
                r.compatibility(PackFormat::new(22, 0)),
                Compatibility::Compatible
            );
        }
        // A bare number, and a reversed range falls back to pack_format.
        assert_eq!(
            range(json!({"supported_formats": 20})).unwrap().to_string(),
            "20"
        );
        assert_eq!(
            range(json!({"pack_format": 9, "supported_formats": [30, 10]}))
                .unwrap()
                .to_string(),
            "9"
        );
    }

    #[test]
    fn min_max_format() {
        let r = range(json!({"min_format": [65, 2], "max_format": 97, "pack_format": 1})).unwrap();
        assert_eq!(r.min, PackFormat::new(65, 2));
        assert_eq!(r.max, PackFormat::new(97, u32::MAX));
        assert_eq!(r.to_string(), "65.2–97");
        assert_eq!(
            r.compatibility(PackFormat::new(97, 1)),
            Compatibility::Compatible
        );
        assert_eq!(
            r.compatibility(PackFormat::new(65, 1)),
            Compatibility::TooNew
        );
        let exact = range(json!({"min_format": 90, "max_format": [97, 0]})).unwrap();
        assert_eq!(
            exact.compatibility(PackFormat::new(97, 1)),
            Compatibility::TooOld
        );
        assert_eq!(exact.to_string(), "90–97");
    }

    #[test]
    fn missing_or_bad_formats() {
        assert_eq!(range(json!({})), None);
        assert_eq!(range(json!({"pack_format": "x"})), None);
        assert_eq!(range(json!({"pack_format": -1})), None);
        // Only one of min/max: fall back to pack_format.
        assert_eq!(
            range(json!({"min_format": 70, "pack_format": 70}))
                .unwrap()
                .to_string(),
            "70"
        );
    }

    #[test]
    fn game_format_forms() {
        let new =
            json!({"pack_version": {"resource_major": 97, "resource_minor": 1, "data_major": 121}});
        assert_eq!(game_format(&new), Some(PackFormat::new(97, 1)));
        assert_eq!(
            game_format(&json!({"pack_version": {"resource": 34, "data": 41}})),
            Some(PackFormat::new(34, 0))
        );
        assert_eq!(
            game_format(&json!({"pack_version": 8})),
            Some(PackFormat::new(8, 0))
        );
        assert_eq!(game_format(&json!({"id": "1.12"})), None);
        assert_eq!(PackFormat::new(97, 1).to_string(), "97.1");
    }
}
