//! `block.properties`: the block ids a pack sees as `mc_Entity.x`.
//!
//! Format (OptiFine; Iris as the behavioural reference, no code copied): after the C-style
//! preprocessor, `block.<id>=<entry> <entry> …`, where an entry is `name`,
//! `namespace:name`, or either followed by property filters `:key=value[:key=value…]`
//! (`tall_grass:half=lower`). A filter matches states with that value for that key; keys
//! not named match anything; `value` may list alternatives with commas. When several
//! entries match a state, the first in the file wins. Blocks matching nothing get −1.
//! Tag entries (`%tag`) aren't supported yet (Aktis doesn't define `IRIS_TAG_SUPPORT`).

use aktis_world::BlockState;

use crate::cpp::{self, Defines};
use crate::properties::parse_properties;

/// One `block.properties` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    /// Namespaced block id (`minecraft:tall_grass`).
    name: String,
    /// (key, allowed values).
    filters: Vec<(String, Vec<String>)>,
}

impl Entry {
    fn parse(text: &str) -> Option<Entry> {
        let parts: Vec<&str> = text.split(':').collect();
        let (name, rest) = match parts.as_slice() {
            [] => return None,
            [n] => (format!("minecraft:{n}"), &parts[1..]),
            [a, b, ..] if !b.contains('=') => (format!("{a}:{b}"), &parts[2..]),
            [n, ..] => (format!("minecraft:{n}"), &parts[1..]),
        };
        let mut filters = Vec::new();
        for f in rest {
            let (k, v) = f.split_once('=')?;
            filters.push((k.to_string(), v.split(',').map(str::to_string).collect()));
        }
        Some(Entry { name, filters })
    }

    fn matches(&self, state: &BlockState) -> bool {
        self.name == state.name
            && self.filters.iter().all(|(k, values)| {
                state
                    .properties
                    .get(k)
                    .is_some_and(|v| values.iter().any(|a| a == v))
            })
    }
}

/// The block-id map of a pack.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BlockIdMap {
    entries: Vec<(i32, Entry)>,
    /// Entries skipped (tags, unreadable filters).
    pub skipped: usize,
}

impl BlockIdMap {
    /// Preprocesses `text` with `defines` and reads its `block.<id>` lines.
    pub fn parse(text: &str, defines: &Defines) -> Self {
        let mut defines = defines.clone();
        // A line continuation followed by blank lines still continues (as in Iris).
        let joined = join_continued_blank_lines(text);
        let pre = cpp::preprocess(&joined, &mut defines);
        let mut map = BlockIdMap::default();
        for (key, value) in parse_properties(&pre) {
            let Some(id) = key.strip_prefix("block.") else {
                continue;
            };
            let Ok(id) = id.trim().parse::<i32>() else {
                log::warn!("block.properties: bad key {key}");
                continue;
            };
            for part in value.split_whitespace() {
                if part.starts_with('%') {
                    map.skipped += 1;
                    continue;
                }
                match Entry::parse(part) {
                    Some(e) => map.entries.push((id, e)),
                    None => {
                        log::warn!("block.properties: can't read entry {part}");
                        map.skipped += 1;
                    }
                }
            }
        }
        map
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether there are no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The id of a block state: the first matching entry's, else −1.
    pub fn id(&self, state: &BlockState) -> i32 {
        self.entries
            .iter()
            .find(|(_, e)| e.matches(state))
            .map_or(-1, |(id, _)| *id)
    }
}

fn join_continued_blank_lines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        out.push_str(line);
        if line.trim_end().ends_with('\\') {
            while lines.peek().is_some_and(|l| l.trim().is_empty()) {
                lines.next();
            }
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "\
# ids
#if MC_VERSION >= 11300
block.10001= \\
    grass_block short_grass minecraft:fern \\

    tall_grass:half=lower sunflower:half=lower
block.10002=tall_grass sunflower lantern:hanging=false
block.10003=lantern furnace:lit=true,false:facing=north %minecraft:logs
#else
block.31=tallgrass
#endif
block.5=modded:thing:power=3
";

    fn defines() -> Defines {
        [("MC_VERSION".to_string(), "260300".to_string())].into()
    }

    #[test]
    fn ids_follow_file_order_and_filters() {
        let map = BlockIdMap::parse(FILE, &defines());
        assert_eq!(map.skipped, 1, "the tag");
        let st = |name: &str, props: &[(&str, &str)]| {
            let mut s = BlockState::new(format!("minecraft:{name}"));
            for (k, v) in props {
                s = s.with(*k, *v);
            }
            s
        };
        assert_eq!(map.id(&st("grass_block", &[("snowy", "false")])), 10001);
        assert_eq!(
            map.id(&st("fern", &[])),
            10001,
            "after a continued blank line"
        );
        assert_eq!(map.id(&st("tall_grass", &[("half", "lower")])), 10001);
        assert_eq!(map.id(&st("tall_grass", &[("half", "upper")])), 10002);
        assert_eq!(
            map.id(&st(
                "lantern",
                &[("hanging", "false"), ("waterlogged", "true")]
            )),
            10002
        );
        assert_eq!(map.id(&st("lantern", &[("hanging", "true")])), 10003);
        assert_eq!(
            map.id(&st("furnace", &[("lit", "false"), ("facing", "north")])),
            10003
        );
        assert_eq!(
            map.id(&st("furnace", &[("lit", "true"), ("facing", "east")])),
            -1
        );
        assert_eq!(map.id(&st("stone", &[])), -1);
        assert_eq!(
            map.id(&st("tallgrass", &[])),
            -1,
            "the #else branch is inactive"
        );
        let modded = BlockState::new("modded:thing").with("power", "3");
        assert_eq!(map.id(&modded), 5);
    }

    #[test]
    fn old_versions_take_the_else_branch() {
        let d: Defines = [("MC_VERSION".to_string(), "11202".to_string())].into();
        let map = BlockIdMap::parse(FILE, &d);
        assert_eq!(map.id(&BlockState::new("minecraft:tallgrass")), 31);
        assert_eq!(map.id(&BlockState::new("minecraft:grass_block")), -1);
    }
}
