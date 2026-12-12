//! The CurseForge app: `curseforge/minecraft/Instances/<i>/minecraftinstance.json`, with the
//! client jars under `curseforge/minecraft/Install/versions/<v>/<v>.jar`.

use std::fs;
use std::path::Path;

use super::{GameInstance, LauncherKind, file_name, sub_dirs};
use crate::AssetError;

/// The instance manifest each CurseForge instance folder holds.
const MANIFEST: &str = "minecraftinstance.json";

/// The fields of `minecraftinstance.json` that matter here.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    name: Option<String>,
    game_version: Option<String>,
}

/// Lists the instances of CurseForge's `minecraft` folder, sorted by name. Instances whose
/// manifest has no game version are skipped; one that can't be read is skipped with a log
/// line.
pub fn scan_curseforge(root: &Path) -> Result<Vec<GameInstance>, AssetError> {
    let mut out = Vec::new();
    for dir in sub_dirs(&root.join("Instances"))? {
        if !dir.join(MANIFEST).is_file() {
            continue;
        }
        match read_instance(&dir, root) {
            Ok(Some(inst)) => out.push(inst),
            Ok(None) => log::debug!("{}: no game version, skipped", dir.display()),
            Err(e) => log::warn!("skipping CurseForge instance {}: {e}", dir.display()),
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// Scans a folder the user picked if it is CurseForge's: the `minecraft` root, its
/// `Instances` folder or one instance. `None` if it isn't.
pub(super) fn scan_picked(dir: &Path) -> Result<Option<Vec<GameInstance>>, AssetError> {
    if dir.join(MANIFEST).is_file() {
        let root = dir
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| AssetError::NotAnInstall(dir.to_path_buf()))?;
        return Ok(Some(read_instance(dir, root)?.into_iter().collect()));
    }
    if dir.join("Instances").is_dir() && dir.join("Install").is_dir() {
        return scan_curseforge(dir).map(Some);
    }
    let holds_instances = sub_dirs(dir)?.iter().any(|d| d.join(MANIFEST).is_file());
    if holds_instances && let Some(root) = dir.parent() {
        return scan_curseforge(root).map(Some);
    }
    Ok(None)
}

/// Reads one instance folder. `None` if its manifest names no game version.
fn read_instance(dir: &Path, root: &Path) -> Result<Option<GameInstance>, AssetError> {
    let path = dir.join(MANIFEST);
    let manifest: Manifest =
        serde_json::from_slice(&fs::read(&path)?).map_err(|e| AssetError::Json(path.clone(), e))?;
    let Some(version) = manifest.game_version.filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    let name = manifest
        .name
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| file_name(dir));
    let client_jar = root
        .join("Install/versions")
        .join(&version)
        .join(format!("{version}.jar"));
    Ok(Some(GameInstance {
        name,
        launcher: LauncherKind::CurseForge,
        version,
        game_dir: dir.to_path_buf(),
        client_jar,
        mods: super::mod_jars(dir),
    }))
}
