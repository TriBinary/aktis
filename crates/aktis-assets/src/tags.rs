//! Block tags (M14 task 1): `data/<ns>/tags/block/<path>.json` (`tags/blocks/` before
//! 1.21), id `<ns>:<path>`, from the client jar, the mod jars (M18 task 6) and then a
//! save's datapacks, the way biomes are read ([`crate::BiomeColors::load`]).
//!
//! A tag file lists `values`: block ids, other tags (`"#ns:path"`), or
//! `{"id": …, "required": false}`. A datapack's file adds to the tag unless it sets
//! `"replace": true`. Nested tags are resolved when asked ([`BlockTags::blocks`]); cycles
//! are ignored.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use serde_json::Value;

use crate::{AssetSource, AssetStack};

/// Every block tag's entries, as read (nested tags unresolved).
#[derive(Debug, Clone, Default)]
pub struct BlockTags {
    tags: HashMap<String, Vec<String>>,
}

impl BlockTags {
    /// Reads the block tags of `stack` (the jar's and mods' `data/`; a file in several
    /// sources adds up, lowest first), then of `datapacks` (zip files or folders, lowest
    /// priority first). Unreadable files are logged and skipped.
    pub fn load(stack: &AssetStack, datapacks: &[PathBuf]) -> Self {
        let mut out = Self::default();
        out.read(stack);
        for path in datapacks {
            let mut pack = AssetStack::new();
            match pack.push(AssetSource::ResourcePack(path.clone())) {
                Ok(()) => out.read(&pack),
                Err(e) => log::warn!("datapack {}: {e}", path.display()),
            }
        }
        log::info!("{} block tags", out.tags.len());
        out
    }

    /// Adds every block tag file of `stack`.
    fn read(&mut self, stack: &AssetStack) {
        let files = match stack.list("data/") {
            Ok(f) => f,
            Err(e) => {
                log::warn!("listing block tags: {e}");
                return;
            }
        };
        for file in files {
            let Some(id) = tag_id(&file) else { continue };
            match stack.read_each(&file) {
                Ok(files) => files.iter().for_each(|bytes| self.add(&id, bytes)),
                Err(e) => log::warn!("{file}: {e}"),
            }
        }
    }

    /// Adds one tag file's entries to `id` (replacing them with `"replace": true`).
    pub fn add(&mut self, id: &str, json: &[u8]) {
        let json = json.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(json);
        let v: Value = match serde_json::from_slice(json) {
            Ok(v) => v,
            Err(e) => {
                log::warn!("block tag {id}: {e}");
                return;
            }
        };
        let replace = v.get("replace").and_then(Value::as_bool).unwrap_or(false);
        let values = v
            .get("values")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|e| match e {
                        Value::String(s) => Some(s.clone()),
                        Value::Object(o) => o.get("id").and_then(Value::as_str).map(str::to_owned),
                        _ => None,
                    })
                    .map(|s| namespaced(&s))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let entry = self.tags.entry(id.to_owned()).or_default();
        if replace {
            entry.clear();
        }
        entry.extend(values);
    }

    /// The block ids in tag `id` (without `#`), nested tags resolved. Empty for an unknown
    /// tag.
    pub fn blocks(&self, id: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut seen = BTreeSet::new();
        self.collect(id, &mut out, &mut seen);
        out
    }

    fn collect(&self, id: &str, out: &mut BTreeSet<String>, seen: &mut BTreeSet<String>) {
        if !seen.insert(id.to_owned()) {
            return;
        }
        for v in self.tags.get(id).into_iter().flatten() {
            match v.strip_prefix('#') {
                Some(nested) => self.collect(nested, out, seen),
                None => {
                    out.insert(v.clone());
                }
            }
        }
    }

    /// Every tag id, sorted.
    pub fn ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = self.tags.keys().map(String::as_str).collect();
        ids.sort_unstable();
        ids
    }

    /// Number of tags read.
    pub fn len(&self) -> usize {
        self.tags.len()
    }

    /// Whether no tags were read.
    pub fn is_empty(&self) -> bool {
        self.tags.is_empty()
    }
}

/// `ns:path` (or `#ns:path`) with `minecraft:` added when there is no namespace.
fn namespaced(s: &str) -> String {
    let (hash, id) = match s.strip_prefix('#') {
        Some(id) => ("#", id),
        None => ("", s),
    };
    if id.contains(':') {
        format!("{hash}{id}")
    } else {
        format!("{hash}minecraft:{id}")
    }
}

/// The tag id of a `data/<ns>/tags/block(s)/<path>.json` file.
fn tag_id(file: &str) -> Option<String> {
    let rest = file.strip_prefix("data/")?;
    let (ns, rest) = rest.split_once('/')?;
    let rest = rest
        .strip_prefix("tags/block/")
        .or_else(|| rest.strip_prefix("tags/blocks/"))?;
    let path = rest.strip_suffix(".json")?;
    (!path.is_empty()).then(|| format!("{ns}:{path}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_ids_from_paths() {
        assert_eq!(
            tag_id("data/minecraft/tags/block/leaves.json").as_deref(),
            Some("minecraft:leaves")
        );
        assert_eq!(
            tag_id("data/mod/tags/blocks/sub/x.json").as_deref(),
            Some("mod:sub/x")
        );
        assert_eq!(tag_id("data/minecraft/tags/item/leaves.json"), None);
        assert_eq!(tag_id("data/minecraft/worldgen/biome/plains.json"), None);
    }

    #[test]
    fn nested_tags_resolve_and_cycles_stop() {
        let mut t = BlockTags::default();
        t.add(
            "minecraft:a",
            br##"{"values": ["stone", "#minecraft:b", {"id": "mod:x", "required": false}]}"##,
        );
        t.add(
            "minecraft:b",
            br##"{"values": ["minecraft:dirt", "#minecraft:a"]}"##,
        );
        let a = t.blocks("minecraft:a");
        assert_eq!(
            a.into_iter().collect::<Vec<_>>(),
            ["minecraft:dirt", "minecraft:stone", "mod:x"]
        );
        assert!(t.blocks("minecraft:none").is_empty());
        assert_eq!(t.ids(), ["minecraft:a", "minecraft:b"]);
    }

    #[test]
    fn datapacks_add_or_replace() {
        let root = std::env::temp_dir().join(format!("aktis-tags-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |rel: &str, body: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        };
        write(
            "jar/data/minecraft/tags/block/leaves.json",
            r#"{"values": ["oak_leaves"]}"#,
        );
        write(
            "jar/data/minecraft/tags/block/ice.json",
            r#"{"values": ["ice"]}"#,
        );
        write(
            "packs/a/data/minecraft/tags/block/leaves.json",
            r#"{"values": ["mod:glow_leaves"]}"#,
        );
        write(
            "packs/b/data/minecraft/tags/block/ice.json",
            r#"{"replace": true, "values": ["blue_ice"]}"#,
        );
        let mut stack = AssetStack::new();
        stack
            .push(AssetSource::ResourcePack(root.join("jar")))
            .unwrap();
        let t = BlockTags::load(&stack, &[root.join("packs/a"), root.join("packs/b")]);
        assert_eq!(
            t.blocks("minecraft:leaves").into_iter().collect::<Vec<_>>(),
            ["minecraft:oak_leaves", "mod:glow_leaves"]
        );
        assert_eq!(
            t.blocks("minecraft:ice").into_iter().collect::<Vec<_>>(),
            ["minecraft:blue_ice"]
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn tag_files_add_up_across_the_jar_and_mods() {
        let dir = std::env::temp_dir().join(format!("aktis-tags-mods-{}", std::process::id()));
        let file = |rel: &str, json: &str| {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, json).unwrap();
        };
        let logs = "data/minecraft/tags/block/logs.json";
        file(&format!("jar/{logs}"), r#"{"values": ["oak_log"]}"#);
        file(&format!("a/{logs}"), r#"{"values": ["a:log"]}"#);
        file(&format!("b/{logs}"), r#"{"values": ["b:log"]}"#);
        let mut stack = AssetStack::new();
        stack
            .push(AssetSource::ResourcePack(dir.join("jar")))
            .unwrap();
        stack.push(AssetSource::Mod(dir.join("a"))).unwrap();
        stack.push(AssetSource::Mod(dir.join("b"))).unwrap();
        let tags = BlockTags::load(&stack, &[]);
        assert_eq!(
            tags.blocks("minecraft:logs")
                .into_iter()
                .collect::<Vec<_>>(),
            ["a:log", "b:log", "minecraft:oak_log"]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
