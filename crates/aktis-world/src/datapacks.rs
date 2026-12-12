//! The save's datapacks (M17 task 1): painting variants they add.
//!
//! `level.dat`'s `DataPacks.Enabled` lists the enabled packs (`file/<name>` for a folder or
//! zip in `datapacks/`); without a `DataPacks` compound every pack in the folder counts.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use aktis_assets::{AssetSource, AssetStack, PaintingVariant};
use fastnbt::Value;

use crate::entities::get;

/// The enabled datapacks of the save at `root` (folders and zips), in `Enabled` order (the
/// last wins), or every entry of `datapacks/` sorted by name when `level.dat` lists none.
pub(crate) fn enabled(root: &Path, level: Option<&Value>) -> Vec<PathBuf> {
    let dir = root.join("datapacks");
    let listed = level
        .and_then(|l| get(l, &["Data"]))
        .and_then(|d| get(d, &["DataPacks"]))
        .map(|p| match get(p, &["Enabled"]) {
            Some(Value::List(names)) => names
                .iter()
                .filter_map(|n| match n {
                    Value::String(s) => s.strip_prefix("file/").map(|f| dir.join(f)),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        });
    let packs = match listed {
        Some(list) => list,
        None => {
            let mut all: Vec<PathBuf> = std::fs::read_dir(&dir)
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.is_dir() || p.extension().is_some_and(|x| x == "zip"))
                .collect();
            all.sort();
            all
        }
    };
    packs.into_iter().filter(|p| p.exists()).collect()
}

/// Painting variants defined by `packs` (`data/<ns>/painting_variant/<path>.json`), by id.
/// A later pack's variant replaces an earlier one's; unreadable packs and variants are
/// logged and skipped.
pub(crate) fn painting_variants(packs: &[PathBuf]) -> BTreeMap<String, PaintingVariant> {
    let mut stack = AssetStack::new();
    for pack in packs {
        if let Err(e) = stack.push(AssetSource::ResourcePack(pack.clone())) {
            log::warn!("datapack {}: {e}", pack.display());
        }
    }
    let mut out = BTreeMap::new();
    let Ok(files) = stack.list("data/") else {
        return out;
    };
    for path in files {
        let Some((ns, rest)) = path
            .strip_prefix("data/")
            .and_then(|p| p.split_once("/painting_variant/"))
        else {
            continue;
        };
        let Some(name) = rest.strip_suffix(".json") else {
            continue;
        };
        if ns.contains('/') {
            continue;
        }
        let parsed = stack
            .read(&path)
            .map_err(|e| e.to_string())
            .and_then(|b| PaintingVariant::parse(&path, &b).map_err(|e| e.to_string()));
        match parsed {
            Ok(v) => {
                out.insert(format!("{ns}:{name}"), v);
            }
            Err(e) => log::warn!("datapack painting variant {path}: {e}"),
        }
    }
    if !out.is_empty() {
        log::info!("datapacks: {} painting variants", out.len());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level::tests::compound;

    #[test]
    fn enabled_packs_and_their_painting_variants() {
        let root = std::env::temp_dir().join(format!("aktis-datapacks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let variant = |pack: &str, file: &str, json: &str| {
            let p = root.join("datapacks").join(pack).join(file);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, json).unwrap();
        };
        variant(
            "art",
            "data/art/painting_variant/sunset.json",
            r#"{"asset_id": "art:sunset", "width": 3, "height": 2}"#,
        );
        variant(
            "art",
            "data/art/painting_variant/broken.json",
            r#"{"width": 3, "height": 2}"#,
        );
        variant(
            "off",
            "data/off/painting_variant/hidden.json",
            r#"{"asset_id": "off:hidden", "width": 1, "height": 1}"#,
        );
        let level = |enabled: Vec<&str>| {
            compound(vec![(
                "Data",
                compound(vec![(
                    "DataPacks",
                    compound(vec![(
                        "Enabled",
                        Value::List(
                            enabled
                                .into_iter()
                                .map(|s| Value::String(s.into()))
                                .collect(),
                        ),
                    )]),
                )]),
            )])
        };
        let on = enabled(
            &root,
            Some(&level(vec!["vanilla", "file/art", "file/gone"])),
        );
        assert_eq!(on, [root.join("datapacks/art")]);
        let v = painting_variants(&on);
        assert_eq!(v.keys().collect::<Vec<_>>(), ["art:sunset"]);
        assert_eq!(v["art:sunset"].texture.to_string(), "art:painting/sunset");
        // Listed but none from files: nothing; no list at all: every pack.
        assert!(enabled(&root, Some(&level(vec!["vanilla"]))).is_empty());
        let all = enabled(&root, None);
        assert_eq!(all.len(), 2);
        assert_eq!(painting_variants(&all).len(), 2);
        let _ = std::fs::remove_dir_all(&root);
    }
}
