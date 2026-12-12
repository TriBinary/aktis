//! The Modrinth App: `<data>/profiles/<i>/` game folders, with the client jars under
//! `<data>/meta/versions/<v>/<v>.jar`.
//!
//! Newer app versions keep each profile's Minecraft version in a database rather than next
//! to the profile, so the version is found in this order:
//!
//! 1. `profile.json` in the profile (older versions): `metadata.game_version` or
//!    `game_version`.
//! 2. The data version the game last wrote to the profile's `options.txt` (`version:NNNN`),
//!    matched to the `world_version` in each downloaded jar's `version.json`.
//! 3. The only downloaded version, when there is just one.
//!
//! Otherwise the profile is skipped with a log line.

use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

use super::{GameInstance, LauncherKind, file_name, sub_dirs};
use crate::AssetError;

/// Lists the profiles of a Modrinth App data folder, sorted by name.
pub fn scan_modrinth(data_dir: &Path) -> Result<Vec<GameInstance>, AssetError> {
    let versions = Downloaded::read(data_dir)?;
    let mut out = Vec::new();
    for dir in sub_dirs(&data_dir.join("profiles"))? {
        match profile_version(&dir, &versions) {
            Some(version) => out.push(GameInstance {
                name: file_name(&dir),
                launcher: LauncherKind::Modrinth,
                client_jar: jar_path(data_dir, &version),
                version,
                mods: super::mod_jars(&dir),
                game_dir: dir,
            }),
            None => log::info!(
                "skipping Modrinth profile {}: can't tell its Minecraft version",
                dir.display()
            ),
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// Scans a folder the user picked if it is the Modrinth App's: the data folder, its
/// `profiles` folder or one profile. `None` if it isn't.
pub(super) fn scan_picked(dir: &Path) -> Result<Option<Vec<GameInstance>>, AssetError> {
    let is_data = |d: &Path| d.join("profiles").is_dir() && d.join("meta").is_dir();
    if is_data(dir) {
        return scan_modrinth(dir).map(Some);
    }
    let Some(parent) = dir.parent() else {
        return Ok(None);
    };
    if file_name(dir) == "profiles" && is_data(parent) {
        return scan_modrinth(parent).map(Some);
    }
    if file_name(parent) == "profiles"
        && let Some(data) = parent.parent().filter(|d| is_data(d))
    {
        let found = scan_modrinth(data)?;
        let wanted = super::canonical(dir);
        return Ok(Some(
            found
                .into_iter()
                .filter(|i| super::canonical(&i.game_dir) == wanted)
                .collect(),
        ));
    }
    Ok(None)
}

/// Where the app keeps a version's client jar.
fn jar_path(data_dir: &Path, version: &str) -> PathBuf {
    data_dir
        .join("meta/versions")
        .join(version)
        .join(format!("{version}.jar"))
}

/// The versions downloaded into `meta/versions`, each with its jar's data version.
struct Downloaded(Vec<(String, Option<i32>)>);

impl Downloaded {
    fn read(data_dir: &Path) -> Result<Self, AssetError> {
        let mut out = Vec::new();
        for dir in sub_dirs(&data_dir.join("meta/versions"))? {
            let version = file_name(&dir);
            let jar = jar_path(data_dir, &version);
            if jar.is_file() {
                out.push((version, jar_data_version(&jar)));
            }
        }
        out.sort();
        Ok(Self(out))
    }
}

/// A profile's Minecraft version, as the module doc describes.
fn profile_version(dir: &Path, downloaded: &Downloaded) -> Option<String> {
    if let Some(v) = profile_json_version(dir) {
        return Some(v);
    }
    if let Some(data) = options_data_version(dir) {
        let matching: Vec<&String> = downloaded
            .0
            .iter()
            .filter(|(_, d)| *d == Some(data))
            .map(|(v, _)| v)
            .collect();
        if let [v] = matching[..] {
            return Some(v.clone());
        }
    }
    match &downloaded.0[..] {
        [(v, _)] => Some(v.clone()),
        _ => None,
    }
}

/// The version in an older app's `profile.json`.
fn profile_json_version(dir: &Path) -> Option<String> {
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("profile.json")).ok()?).ok()?;
    [&json["metadata"]["game_version"], &json["game_version"]]
        .into_iter()
        .find_map(|v| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned))
}

/// The data version the game last wrote to `options.txt` (`version:NNNN`).
fn options_data_version(dir: &Path) -> Option<i32> {
    let text = fs::read_to_string(dir.join("options.txt")).ok()?;
    text.lines()
        .find_map(|l| l.strip_prefix("version:"))
        .and_then(|v| v.trim().parse().ok())
}

/// The data version (`world_version`) in a client jar's `version.json`.
fn jar_data_version(jar: &Path) -> Option<i32> {
    let mut zip = zip::ZipArchive::new(BufReader::new(File::open(jar).ok()?)).ok()?;
    let mut text = String::new();
    zip.by_name("version.json")
        .ok()?
        .read_to_string(&mut text)
        .ok()?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    json["world_version"]
        .as_i64()
        .and_then(|v| i32::try_from(v).ok())
}
