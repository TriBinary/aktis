//! Finding Minecraft installations on disk.
//!
//! Two launcher layouts are supported:
//!
//! | Launcher | Root | Game folder | Client jar |
//! |---|---|---|---|
//! | Vanilla | `minecraft` / `.minecraft` | the root itself | `versions/<v>/<v>.jar` |
//! | Prism Launcher | `PrismLauncher` | `instances/<i>/minecraft` (or `.minecraft`) | `libraries/com/mojang/minecraft/<v>/minecraft-<v>-client.jar` |
//!
//! Each usable version (vanilla) or instance (Prism) becomes one [`GameInstance`].

use std::fs;
use std::path::{Path, PathBuf};

use crate::AssetError;

/// Which launcher layout an installation uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LauncherKind {
    /// The official Minecraft launcher.
    Vanilla,
    /// Prism Launcher (also matches the MultiMC-style instance layout).
    Prism,
}

/// One playable Minecraft setup: a game folder plus the client jar of its version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameInstance {
    /// Display name: the version id (vanilla) or the instance name (Prism).
    pub name: String,
    /// Launcher layout this instance was found in.
    pub launcher: LauncherKind,
    /// Minecraft version id, e.g. `26.3`.
    pub version: String,
    /// Folder holding `saves/` and `resourcepacks/`.
    pub game_dir: PathBuf,
    /// Expected client jar location. It may be missing until the game has been launched once;
    /// check [`GameInstance::has_client_jar`].
    pub client_jar: PathBuf,
}

/// A save folder inside a game folder's `saves/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveEntry {
    /// Folder name (the in-game name lives in `level.dat`).
    pub name: String,
    /// Path to the save folder.
    pub path: PathBuf,
}

/// A resource pack inside a game folder's `resourcepacks/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackEntry {
    /// File or folder name.
    pub name: String,
    /// Path to the `.zip` file or folder.
    pub path: PathBuf,
}

impl GameInstance {
    /// Whether the client jar exists on disk.
    pub fn has_client_jar(&self) -> bool {
        self.client_jar.is_file()
    }

    /// Lists save folders (sub-folders of `saves/` that contain `level.dat`), sorted by name.
    /// Returns an empty list if `saves/` does not exist.
    pub fn saves(&self) -> Result<Vec<SaveEntry>, AssetError> {
        let mut saves: Vec<SaveEntry> = sub_dirs(&self.game_dir.join("saves"))?
            .into_iter()
            .filter(|p| p.join("level.dat").is_file())
            .map(|path| SaveEntry {
                name: file_name(&path),
                path,
            })
            .collect();
        saves.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(saves)
    }

    /// Lists resource packs (`.zip` files and folders with `pack.mcmeta`), sorted by name.
    /// Returns an empty list if `resourcepacks/` does not exist.
    pub fn resource_packs(&self) -> Result<Vec<PackEntry>, AssetError> {
        let mut packs = Vec::new();
        for path in entries(&self.game_dir.join("resourcepacks"))? {
            let is_zip = path.is_file()
                && path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("zip"));
            let is_folder = path.is_dir() && path.join("pack.mcmeta").is_file();
            if is_zip || is_folder {
                packs.push(PackEntry {
                    name: file_name(&path),
                    path,
                });
            }
        }
        packs.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(packs)
    }
}

/// Default launcher folders for this OS that exist on disk, with their layout.
///
/// | OS | Vanilla | Prism Launcher |
/// |---|---|---|
/// | macOS | `~/Library/Application Support/minecraft` | `~/Library/Application Support/PrismLauncher` |
/// | Windows | `%APPDATA%\.minecraft` | `%APPDATA%\PrismLauncher` |
/// | Linux | `~/.minecraft` | `~/.local/share/PrismLauncher` |
pub fn default_launcher_dirs() -> Vec<(LauncherKind, PathBuf)> {
    let Some(base) = directories::BaseDirs::new() else {
        return Vec::new();
    };
    let vanilla = if cfg!(target_os = "macos") {
        base.data_dir().join("minecraft")
    } else if cfg!(windows) {
        base.data_dir().join(".minecraft")
    } else {
        base.home_dir().join(".minecraft")
    };
    let prism = base.data_dir().join("PrismLauncher");
    [
        (LauncherKind::Vanilla, vanilla),
        (LauncherKind::Prism, prism),
    ]
    .into_iter()
    .filter(|(_, dir)| dir.is_dir())
    .collect()
}

/// Finds every instance in the default launcher folders (see [`default_launcher_dirs`]).
/// Folders that fail to scan are logged and skipped.
pub fn discover() -> Vec<GameInstance> {
    let mut all = Vec::new();
    for (kind, dir) in default_launcher_dirs() {
        let found = match kind {
            LauncherKind::Vanilla => scan_vanilla(&dir),
            LauncherKind::Prism => scan_prism(&dir),
        };
        match found {
            Ok(found) => all.extend(found),
            Err(e) => log::warn!("skipping {}: {e}", dir.display()),
        }
    }
    all
}

/// Scans a folder the user picked. Accepts a vanilla root, a Prism data folder, or a single
/// Prism instance folder.
pub fn scan_dir(dir: &Path) -> Result<Vec<GameInstance>, AssetError> {
    if dir.join("instance.cfg").is_file() {
        // A single Prism instance: `<data>/instances/<instance>` (default InstanceDir).
        let data_dir = dir
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| AssetError::NotAnInstall(dir.to_path_buf()))?;
        return Ok(read_prism_instance(dir, data_dir)?.into_iter().collect());
    }
    if dir.join("instances").is_dir() || dir.join("prismlauncher.cfg").is_file() {
        return scan_prism(dir);
    }
    if dir.join("versions").is_dir() {
        return scan_vanilla(dir);
    }
    Err(AssetError::NotAnInstall(dir.to_path_buf()))
}

/// Lists vanilla versions that have a client jar (`versions/<v>/<v>.jar`), sorted by id.
pub fn scan_vanilla(root: &Path) -> Result<Vec<GameInstance>, AssetError> {
    let mut found: Vec<GameInstance> = sub_dirs(&root.join("versions"))?
        .into_iter()
        .filter_map(|dir| {
            let id = file_name(&dir);
            let jar = dir.join(format!("{id}.jar"));
            jar.is_file().then(|| GameInstance {
                name: id.clone(),
                launcher: LauncherKind::Vanilla,
                version: id,
                game_dir: root.to_path_buf(),
                client_jar: jar,
            })
        })
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(found)
}

/// Lists Prism Launcher instances, sorted by name. Honours `InstanceDir` in
/// `prismlauncher.cfg`. Instances without a vanilla `net.minecraft` component are skipped.
pub fn scan_prism(data_dir: &Path) -> Result<Vec<GameInstance>, AssetError> {
    let instances_dir = prism_instance_dir(data_dir);
    let mut found = Vec::new();
    for dir in sub_dirs(&instances_dir)? {
        if !dir.join("instance.cfg").is_file() {
            continue;
        }
        match read_prism_instance(&dir, data_dir) {
            Ok(Some(instance)) => found.push(instance),
            Ok(None) => log::debug!("{}: no Minecraft component", dir.display()),
            Err(e) => log::warn!("skipping instance {}: {e}", dir.display()),
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(found)
}

/// Resolves the instances folder from `prismlauncher.cfg` (`InstanceDir=`), relative to the
/// data folder unless absolute. Defaults to `instances`.
fn prism_instance_dir(data_dir: &Path) -> PathBuf {
    let configured = fs::read_to_string(data_dir.join("prismlauncher.cfg"))
        .ok()
        .and_then(|cfg| ini_value(&cfg, "InstanceDir").map(str::to_owned))
        .filter(|v| !v.is_empty());
    match configured {
        Some(v) => data_dir.join(v), // `join` keeps absolute paths as they are.
        None => data_dir.join("instances"),
    }
}

/// Reads one Prism instance folder. Returns `None` if it has no `net.minecraft` component.
fn read_prism_instance(dir: &Path, data_dir: &Path) -> Result<Option<GameInstance>, AssetError> {
    let cfg = fs::read_to_string(dir.join("instance.cfg"))?;
    let name = ini_value(&cfg, "name")
        .filter(|n| !n.is_empty())
        .map_or_else(|| file_name(dir), str::to_owned);

    let pack_path = dir.join("mmc-pack.json");
    let pack: MmcPack = serde_json::from_str(&fs::read_to_string(&pack_path)?)
        .map_err(|e| AssetError::Json(pack_path.clone(), e))?;
    let Some(version) = pack
        .components
        .into_iter()
        .find(|c| c.uid == "net.minecraft")
        .and_then(|c| c.version.or(c.cached_version))
    else {
        return Ok(None);
    };

    let game_dir = [".minecraft", "minecraft"]
        .iter()
        .map(|d| dir.join(d))
        .find(|p| p.is_dir())
        .unwrap_or_else(|| dir.join(".minecraft"));
    let client_jar = data_dir
        .join("libraries/com/mojang/minecraft")
        .join(&version)
        .join(format!("minecraft-{version}-client.jar"));

    Ok(Some(GameInstance {
        name,
        launcher: LauncherKind::Prism,
        version,
        game_dir,
        client_jar,
    }))
}

/// The parts of Prism's `mmc-pack.json` we need.
#[derive(serde::Deserialize)]
struct MmcPack {
    #[serde(default)]
    components: Vec<MmcComponent>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct MmcComponent {
    uid: String,
    version: Option<String>,
    cached_version: Option<String>,
}

/// Value of `key=value` in a flat INI file (sections ignored; first match wins).
fn ini_value<'a>(ini: &'a str, key: &str) -> Option<&'a str> {
    ini.lines().find_map(|line| {
        let (k, v) = line.split_once('=')?;
        (k.trim() == key).then(|| v.trim())
    })
}

/// All entries of `dir`; empty if `dir` does not exist.
fn entries(dir: &Path) -> Result<Vec<PathBuf>, AssetError> {
    match fs::read_dir(dir) {
        Ok(rd) => Ok(rd
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .map(|e| e.path())
            .collect()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

/// Sub-folders of `dir`; empty if `dir` does not exist.
fn sub_dirs(dir: &Path) -> Result<Vec<PathBuf>, AssetError> {
    Ok(entries(dir)?.into_iter().filter(|p| p.is_dir()).collect())
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unique, self-cleaning temp folder (avoids a `tempfile` dependency).
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            use std::sync::atomic::{AtomicU32, Ordering};
            static N: AtomicU32 = AtomicU32::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let p =
                std::env::temp_dir().join(format!("aktis-test-{tag}-{}-{n}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn file(&self, rel: &str, contents: &str) -> PathBuf {
            let p = self.0.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, contents).unwrap();
            p
        }
        fn dir(&self, rel: &str) -> PathBuf {
            let p = self.0.join(rel);
            fs::create_dir_all(&p).unwrap();
            p
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const PACK_JSON: &str = r#"{"components":[
        {"uid":"org.lwjgl3","version":"3.4.3"},
        {"uid":"net.minecraft","version":"26.3"}],"formatVersion":1}"#;

    fn prism_layout(t: &TempDir) {
        t.file(
            "instances/inst-a/instance.cfg",
            "InstanceType=OneSix\nname=My World\n",
        );
        t.file("instances/inst-a/mmc-pack.json", PACK_JSON);
        t.file("instances/inst-a/minecraft/saves/Test/level.dat", "");
        t.dir("instances/inst-a/minecraft/saves/NotASave");
        t.file("instances/inst-a/minecraft/resourcepacks/pbr.zip", "");
        t.file(
            "instances/inst-a/minecraft/resourcepacks/Folder/pack.mcmeta",
            "{}",
        );
        t.dir("instances/inst-a/minecraft/resourcepacks/NoMeta");
        t.file("instances/inst-a/minecraft/resourcepacks/readme.txt", "");
        t.file(
            "libraries/com/mojang/minecraft/26.3/minecraft-26.3-client.jar",
            "",
        );
        // Not an instance (no instance.cfg) and a modpack-less instance.
        t.dir("instances/_MMC_TEMP");
        t.file("instances/no-mc/instance.cfg", "name=Empty\n");
        t.file("instances/no-mc/mmc-pack.json", r#"{"components":[]}"#);
    }

    #[test]
    fn scans_prism_data_dir() {
        let t = TempDir::new("prism");
        prism_layout(&t);
        let found = scan_prism(&t.0).unwrap();
        assert_eq!(found.len(), 1);
        let i = &found[0];
        assert_eq!(i.name, "My World");
        assert_eq!(i.launcher, LauncherKind::Prism);
        assert_eq!(i.version, "26.3");
        assert_eq!(i.game_dir, t.0.join("instances/inst-a/minecraft"));
        assert!(i.has_client_jar());

        let saves = i.saves().unwrap();
        assert_eq!(saves.len(), 1);
        assert_eq!(saves[0].name, "Test");

        let packs: Vec<_> = i
            .resource_packs()
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(packs, ["Folder", "pbr.zip"]);
    }

    #[test]
    fn prism_honours_instance_dir_setting() {
        let t = TempDir::new("prism-cfg");
        t.file("prismlauncher.cfg", "[General]\nInstanceDir=elsewhere\n");
        t.file("elsewhere/x/instance.cfg", "name=X\n");
        t.file("elsewhere/x/mmc-pack.json", PACK_JSON);
        let found = scan_prism(&t.0).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "X");
        assert!(!found[0].has_client_jar());
    }

    #[test]
    fn prism_falls_back_to_cached_version_and_folder_name() {
        let t = TempDir::new("prism-cached");
        t.file(
            "instances/folder-name/instance.cfg",
            "InstanceType=OneSix\n",
        );
        t.file(
            "instances/folder-name/mmc-pack.json",
            r#"{"components":[{"uid":"net.minecraft","cachedVersion":"26.2"}]}"#,
        );
        let found = scan_prism(&t.0).unwrap();
        assert_eq!(found[0].name, "folder-name");
        assert_eq!(found[0].version, "26.2");
    }

    #[test]
    fn scans_vanilla_root() {
        let t = TempDir::new("vanilla");
        t.file("versions/26.3/26.3.jar", "");
        t.file("versions/26.3/26.3.json", "{}");
        t.file("versions/no-jar/no-jar.json", "{}");
        t.file("saves/World/level.dat", "");
        let found = scan_vanilla(&t.0).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].version, "26.3");
        assert_eq!(found[0].game_dir, t.0);
        assert_eq!(found[0].saves().unwrap()[0].name, "World");
        assert!(found[0].resource_packs().unwrap().is_empty());
    }

    #[test]
    fn scan_dir_detects_layout() {
        let prism = TempDir::new("detect-prism");
        prism_layout(&prism);
        assert_eq!(scan_dir(&prism.0).unwrap().len(), 1);
        let one = scan_dir(&prism.0.join("instances/inst-a")).unwrap();
        assert_eq!(one[0].name, "My World");
        assert!(one[0].has_client_jar());

        let vanilla = TempDir::new("detect-vanilla");
        vanilla.file("versions/26.3/26.3.jar", "");
        assert_eq!(
            scan_dir(&vanilla.0).unwrap()[0].launcher,
            LauncherKind::Vanilla
        );

        let empty = TempDir::new("detect-empty");
        assert!(matches!(
            scan_dir(&empty.0),
            Err(AssetError::NotAnInstall(_))
        ));
    }

    #[test]
    fn bad_mmc_pack_is_skipped_not_fatal() {
        let t = TempDir::new("prism-bad");
        prism_layout(&t);
        t.file("instances/broken/instance.cfg", "name=Broken\n");
        t.file("instances/broken/mmc-pack.json", "not json");
        let found = scan_prism(&t.0).unwrap();
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn ini_value_trims_and_ignores_sections() {
        let ini = "[General]\n name = Hello \nInstanceDir=\n";
        assert_eq!(ini_value(ini, "name"), Some("Hello"));
        assert_eq!(ini_value(ini, "InstanceDir"), Some(""));
        assert_eq!(ini_value(ini, "missing"), None);
    }
}
