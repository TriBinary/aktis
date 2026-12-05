//! Finding Minecraft installations on disk.
//!
//! | Launcher | Root | Game folder | Client jar |
//! |---|---|---|---|
//! | Vanilla | `minecraft` / `.minecraft` | the root itself | `versions/<v>/<v>.jar` |
//! | Prism Launcher, MultiMC, PolyMC | `PrismLauncher`, `PolyMC`, a portable folder | `instances/<i>/minecraft` (or `.minecraft`) | `libraries/com/mojang/minecraft/<v>/minecraft-<v>-client.jar` (old MultiMC: `versions/<v>/<v>.jar`) |
//! | CurseForge (M18) | `curseforge/minecraft` | `Instances/<i>` | `Install/versions/<v>/<v>.jar` |
//! | Modrinth App (M18) | `com.modrinth.theseus`, `ModrinthApp` | `profiles/<i>` | `meta/versions/<v>/<v>.jar` |
//!
//! Each usable version (vanilla) or instance becomes one [`GameInstance`].

mod curseforge;
mod modrinth;

use std::fs;
use std::path::{Path, PathBuf};

use crate::AssetError;

pub use curseforge::scan_curseforge;
pub use modrinth::scan_modrinth;

/// Which launcher layout an installation uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LauncherKind {
    /// The official Minecraft launcher.
    Vanilla,
    /// Prism Launcher (also an unnamed MultiMC-style data folder).
    Prism,
    /// MultiMC or one of its forks other than Prism (PolyMC), M18 task 5.
    MultiMc,
    /// The CurseForge app (M18 task 5).
    CurseForge,
    /// The Modrinth App (M18 task 5).
    Modrinth,
}

impl LauncherKind {
    /// Name for the UI.
    pub fn label(self) -> &'static str {
        match self {
            Self::Vanilla => "Minecraft",
            Self::Prism => "Prism",
            Self::MultiMc => "MultiMC",
            Self::CurseForge => "CurseForge",
            Self::Modrinth => "Modrinth",
        }
    }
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
    /// The mod jars found in its `mods/` when it was scanned ([`mod_jars`], M18 task 6).
    pub mods: Vec<PathBuf>,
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

/// The mod jars a game folder loads (M18 task 6): every `*.jar` directly in `mods/`, sorted
/// by file name (`*.jar.disabled` files are skipped). None for a vanilla launcher root (a
/// folder with `versions/`): its versions don't load mods, the `mods/` folder there belongs
/// to a mod loader's own version. A folder that can't be read gives none, with a log line.
pub fn mod_jars(game_dir: &Path) -> Vec<PathBuf> {
    if game_dir.join("versions").is_dir() {
        return Vec::new();
    }
    let found = match entries(&game_dir.join("mods")) {
        Ok(found) => found,
        Err(e) => {
            log::warn!("{}: {e}", game_dir.join("mods").display());
            return Vec::new();
        }
    };
    let mut mods: Vec<PathBuf> = found
        .into_iter()
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("jar")))
        .collect();
    mods.sort_by_key(|p| file_name(p));
    mods
}

/// Default launcher folders for this OS that exist on disk, with their layout. `<data>` is
/// the OS's data folder (`~/Library/Application Support`, `%APPDATA%`, `~/.local/share`).
///
/// | Launcher | Folder |
/// |---|---|
/// | Vanilla | `<data>/minecraft` (macOS), `%APPDATA%\.minecraft`, `~/.minecraft` (Linux) |
/// | Prism Launcher | `<data>/PrismLauncher` |
/// | PolyMC | `<data>/PolyMC` |
/// | CurseForge | `~/Documents/curseforge/minecraft` (macOS), `%USERPROFILE%\curseforge\minecraft` (Windows) |
/// | Modrinth App | `<data>/com.modrinth.theseus`, `<data>/ModrinthApp` |
///
/// MultiMC and portable Prism folders have no fixed place: they are added by hand.
pub fn default_launcher_dirs() -> Vec<(LauncherKind, PathBuf)> {
    let Some(base) = directories::BaseDirs::new() else {
        return Vec::new();
    };
    let data = base.data_dir();
    let vanilla = if cfg!(target_os = "macos") {
        data.join("minecraft")
    } else if cfg!(windows) {
        data.join(".minecraft")
    } else {
        base.home_dir().join(".minecraft")
    };
    let mut dirs = vec![
        (LauncherKind::Vanilla, vanilla),
        (LauncherKind::Prism, data.join("PrismLauncher")),
        (LauncherKind::MultiMc, data.join("PolyMC")),
        (LauncherKind::Modrinth, data.join("com.modrinth.theseus")),
        (LauncherKind::Modrinth, data.join("ModrinthApp")),
    ];
    if cfg!(target_os = "macos") {
        if let Some(docs) =
            directories::UserDirs::new().and_then(|u| u.document_dir().map(Path::to_path_buf))
        {
            dirs.push((LauncherKind::CurseForge, docs.join("curseforge/minecraft")));
        }
    } else if cfg!(windows) {
        dirs.push((
            LauncherKind::CurseForge,
            base.home_dir().join("curseforge").join("minecraft"),
        ));
    }
    dirs.into_iter().filter(|(_, dir)| dir.is_dir()).collect()
}

/// Finds every instance in the default launcher folders (see [`default_launcher_dirs`]).
/// Folders that fail to scan are logged and skipped.
pub fn discover() -> Vec<GameInstance> {
    let mut all = Vec::new();
    for (kind, dir) in default_launcher_dirs() {
        let found = match kind {
            LauncherKind::Vanilla => scan_vanilla(&dir),
            LauncherKind::Prism | LauncherKind::MultiMc => scan_prism(&dir),
            LauncherKind::CurseForge => scan_curseforge(&dir),
            LauncherKind::Modrinth => scan_modrinth(&dir),
        };
        match found {
            Ok(found) => all.extend(found),
            Err(e) => log::warn!("skipping {}: {e}", dir.display()),
        }
    }
    all
}

/// Scans a folder the user picked: a launcher's data folder (vanilla root, a MultiMC-style
/// data folder, CurseForge's `minecraft` folder, the Modrinth App's), its instances folder,
/// or a single instance.
pub fn scan_dir(dir: &Path) -> Result<Vec<GameInstance>, AssetError> {
    let not = || AssetError::NotAnInstall(dir.to_path_buf());
    if dir.join("instance.cfg").is_file() {
        let (data_dir, kind) = mmc_data_dir(dir).ok_or_else(not)?;
        return Ok(read_prism_instance(dir, &data_dir, kind)?
            .into_iter()
            .collect());
    }
    if let Some(found) = curseforge::scan_picked(dir)? {
        return Ok(found);
    }
    if mmc_kind(dir).is_some() || dir.join("instances").is_dir() {
        return scan_prism(dir);
    }
    // A MultiMC-style instances folder: scan the data folder its first instance belongs to.
    if let Some(inst) = sub_dirs(dir)?
        .into_iter()
        .find(|d| d.join("instance.cfg").is_file())
        && let Some((data_dir, _)) = mmc_data_dir(&inst)
    {
        return scan_prism(&data_dir);
    }
    if let Some(found) = modrinth::scan_picked(dir)? {
        return Ok(found);
    }
    if dir.join("versions").is_dir() {
        return scan_vanilla(dir);
    }
    Err(not())
}

/// The launcher config files of MultiMC-style data folders, with the kind each names.
const MMC_CONFIGS: [(&str, LauncherKind); 3] = [
    ("prismlauncher.cfg", LauncherKind::Prism),
    ("polymc.cfg", LauncherKind::MultiMc),
    ("multimc.cfg", LauncherKind::MultiMc),
];

/// The launcher a MultiMC-style data folder belongs to, from its config file.
fn mmc_kind(data_dir: &Path) -> Option<(LauncherKind, PathBuf)> {
    MMC_CONFIGS
        .iter()
        .map(|&(file, kind)| (kind, data_dir.join(file)))
        .find(|(_, cfg)| cfg.is_file())
}

/// The data folder of a single MultiMC-style instance: the nearest folder above it (up to 4
/// levels) whose launcher config's instances folder holds it; else the nearest with
/// `libraries/com/mojang/minecraft`; else the grandparent (the default `instances`).
fn mmc_data_dir(instance: &Path) -> Option<(PathBuf, LauncherKind)> {
    let parent = canonical(instance.parent()?);
    let above: Vec<&Path> = instance.ancestors().skip(1).take(4).collect();
    for dir in &above {
        if let Some((kind, _)) = mmc_kind(dir)
            && canonical(&prism_instance_dir(dir)) == parent
        {
            return Some((dir.to_path_buf(), kind));
        }
    }
    if let Some(dir) = above
        .iter()
        .find(|d| d.join("libraries/com/mojang/minecraft").is_dir())
    {
        let kind = mmc_kind(dir).map_or(LauncherKind::Prism, |(k, _)| k);
        return Some((dir.to_path_buf(), kind));
    }
    let data = instance.parent()?.parent()?;
    let kind = mmc_kind(data).map_or(LauncherKind::Prism, |(k, _)| k);
    Some((data.to_path_buf(), kind))
}

/// `path` with links and `..` resolved when it exists, else as given.
fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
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
                mods: Vec::new(),
            })
        })
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(found)
}

/// Lists the instances of a MultiMC-style data folder (Prism Launcher, MultiMC, PolyMC),
/// sorted by name. Honours `InstanceDir` in the launcher's config. Instances without a
/// vanilla `net.minecraft` component are skipped.
pub fn scan_prism(data_dir: &Path) -> Result<Vec<GameInstance>, AssetError> {
    let instances_dir = prism_instance_dir(data_dir);
    let kind = mmc_kind(data_dir).map_or(LauncherKind::Prism, |(k, _)| k);
    let mut found = Vec::new();
    for dir in sub_dirs(&instances_dir)? {
        if !dir.join("instance.cfg").is_file() {
            continue;
        }
        match read_prism_instance(&dir, data_dir, kind) {
            Ok(Some(instance)) => found.push(instance),
            Ok(None) => log::debug!("{}: no Minecraft component", dir.display()),
            Err(e) => log::warn!("skipping instance {}: {e}", dir.display()),
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(found)
}

/// Resolves the instances folder from the launcher's config (`InstanceDir=`), relative to
/// the data folder unless absolute. Defaults to `instances`.
fn prism_instance_dir(data_dir: &Path) -> PathBuf {
    let configured = mmc_kind(data_dir)
        .and_then(|(_, cfg)| fs::read_to_string(cfg).ok())
        .and_then(|cfg| ini_value(&cfg, "InstanceDir").map(str::to_owned))
        .filter(|v| !v.is_empty());
    match configured {
        Some(v) => data_dir.join(v), // `join` keeps absolute paths as they are.
        None => data_dir.join("instances"),
    }
}

/// Reads one MultiMC-style instance folder. Returns `None` if it has no `net.minecraft`
/// component. The client jar is under the data folder's `libraries/`, or, for old MultiMC,
/// `versions/<v>/<v>.jar` when only that exists.
fn read_prism_instance(
    dir: &Path,
    data_dir: &Path,
    launcher: LauncherKind,
) -> Result<Option<GameInstance>, AssetError> {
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
    let old_jar = data_dir
        .join("versions")
        .join(&version)
        .join(format!("{version}.jar"));
    let client_jar = if !client_jar.is_file() && old_jar.is_file() {
        old_jar
    } else {
        client_jar
    };

    Ok(Some(GameInstance {
        name,
        launcher,
        version,
        mods: mod_jars(&game_dir),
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

    /// A handmade client jar holding only a `version.json` with this data version.
    fn fake_jar(t: &TempDir, rel: &str, data_version: i32) {
        use std::io::Write;
        let path = t.0.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut w = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        w.start_file("version.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        write!(w, r#"{{"id":"x","world_version":{data_version}}}"#).unwrap();
        w.finish().unwrap();
    }

    #[test]
    fn multimc_forks_name_their_launcher_and_config() {
        let t = TempDir::new("polymc");
        t.file("polymc.cfg", "InstanceDir=packs\n");
        t.file("packs/p/instance.cfg", "name=Poly\n");
        t.file("packs/p/mmc-pack.json", PACK_JSON);
        t.dir("packs/p/minecraft/saves");
        let found = scan_prism(&t.0).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].launcher, LauncherKind::MultiMc);
        assert_eq!(found[0].game_dir, t.0.join("packs/p/minecraft"));

        let m = TempDir::new("multimc");
        m.file("multimc.cfg", "");
        m.file("instances/a/instance.cfg", "name=Old\n");
        m.file("instances/a/mmc-pack.json", PACK_JSON);
        // Old MultiMC keeps the jar under versions/ instead of libraries/.
        m.file("versions/26.3/26.3.jar", "");
        let found = scan_dir(&m.0).unwrap();
        assert_eq!(found[0].launcher, LauncherKind::MultiMc);
        assert_eq!(found[0].client_jar, m.0.join("versions/26.3/26.3.jar"));
        assert!(found[0].has_client_jar());
    }

    #[test]
    fn single_instance_finds_its_data_folder_through_instance_dir() {
        let t = TempDir::new("prism-single");
        t.file("prismlauncher.cfg", "InstanceDir=deep/packs\n");
        t.file("deep/packs/x/instance.cfg", "name=X\n");
        t.file("deep/packs/x/mmc-pack.json", PACK_JSON);
        t.file(
            "libraries/com/mojang/minecraft/26.3/minecraft-26.3-client.jar",
            "",
        );
        let one = scan_dir(&t.0.join("deep/packs/x")).unwrap();
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].launcher, LauncherKind::Prism);
        assert!(one[0].has_client_jar(), "jar found in the real data folder");

        // Its instances folder is accepted too.
        assert_eq!(scan_dir(&t.0.join("deep/packs")).unwrap().len(), 1);
        assert_eq!(scan_dir(&t.0.join("deep/packs/x")).unwrap()[0].name, "X");
    }

    #[test]
    fn scans_curseforge_root_instances_folder_and_instance() {
        let t = TempDir::new("curseforge");
        t.file(
            "Instances/My Pack/minecraftinstance.json",
            r#"{"name":"My Pack","gameVersion":"1.21.4","baseModLoader":{"name":"fabric"}}"#,
        );
        t.file("Instances/My Pack/saves/W/level.dat", "");
        t.file(
            "Instances/No Jar/minecraftinstance.json",
            r#"{"gameVersion":"1.20.1"}"#,
        );
        t.file("Instances/Broken/minecraftinstance.json", "nope");
        t.file("Instances/Loose/readme.txt", "");
        t.file("Install/versions/1.21.4/1.21.4.jar", "");

        let found = scan_curseforge(&t.0).unwrap();
        assert_eq!(found.len(), 2);
        let pack = &found[0];
        assert_eq!(pack.name, "My Pack");
        assert_eq!(pack.launcher, LauncherKind::CurseForge);
        assert_eq!(pack.version, "1.21.4");
        assert_eq!(pack.game_dir, t.0.join("Instances/My Pack"));
        assert!(pack.has_client_jar());
        assert_eq!(pack.saves().unwrap()[0].name, "W");
        assert_eq!(found[1].name, "No Jar", "name falls back to the folder");
        assert!(!found[1].has_client_jar());

        assert_eq!(scan_dir(&t.0).unwrap().len(), 2);
        assert_eq!(scan_dir(&t.0.join("Instances")).unwrap().len(), 2);
        let one = scan_dir(&t.0.join("Instances/My Pack")).unwrap();
        assert_eq!(one.len(), 1);
        assert!(one[0].has_client_jar());
    }

    #[test]
    fn modrinth_version_from_profile_json_options_or_only_download() {
        let t = TempDir::new("modrinth");
        fake_jar(&t, "meta/versions/1.21.4/1.21.4.jar", 4189);
        fake_jar(&t, "meta/versions/1.20.1/1.20.1.jar", 3465);
        t.file(
            "profiles/Old/profile.json",
            r#"{"metadata":{"name":"Old","game_version":"1.20.1"}}"#,
        );
        t.file("profiles/Played/options.txt", "version:4189\nfov:0.0\n");
        t.dir("profiles/Fresh");

        let found = scan_modrinth(&t.0).unwrap();
        let names: Vec<_> = found
            .iter()
            .map(|i| (i.name.as_str(), i.version.as_str()))
            .collect();
        assert_eq!(
            names,
            [("Old", "1.20.1"), ("Played", "1.21.4")],
            "Fresh is skipped"
        );
        assert_eq!(found[1].launcher, LauncherKind::Modrinth);
        assert_eq!(found[1].game_dir, t.0.join("profiles/Played"));
        assert!(found[1].has_client_jar());

        assert_eq!(scan_dir(&t.0).unwrap().len(), 2);
        assert_eq!(scan_dir(&t.0.join("profiles")).unwrap().len(), 2);
        let one = scan_dir(&t.0.join("profiles/Played")).unwrap();
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].name, "Played");

        // With one version downloaded, a profile with nothing to go on gets that one.
        let single = TempDir::new("modrinth-single");
        fake_jar(&single, "meta/versions/1.21.4/1.21.4.jar", 4189);
        single.dir("profiles/Fresh");
        assert_eq!(scan_modrinth(&single.0).unwrap()[0].version, "1.21.4");
    }

    #[test]
    fn mod_jars_are_the_jars_in_mods_by_name() {
        let t = TempDir::new("mods");
        t.file(
            "Instances/P/minecraftinstance.json",
            r#"{"gameVersion":"1.21.4"}"#,
        );
        t.file("Instances/P/mods/b-mod.jar", "");
        t.file("Instances/P/mods/A-mod.JAR", "");
        t.file("Instances/P/mods/off.jar.disabled", "");
        t.file("Instances/P/mods/readme.txt", "");
        t.dir("Instances/P/mods/folder.jar");
        t.file("Instances/P/mods/sub/nested.jar", "");
        t.dir("Install");
        let found = scan_curseforge(&t.0).unwrap();
        let names: Vec<_> = found[0].mods.iter().map(|p| file_name(p)).collect();
        assert_eq!(names, ["A-mod.JAR", "b-mod.jar"]);

        // A vanilla root's mods/ belongs to a mod loader's version, not to these.
        let v = TempDir::new("mods-vanilla");
        v.file("versions/26.3/26.3.jar", "");
        v.file("mods/fabric-api.jar", "");
        assert!(mod_jars(&v.0).is_empty());
        assert!(scan_vanilla(&v.0).unwrap()[0].mods.is_empty());
        assert!(mod_jars(&v.0.join("nowhere")).is_empty());
    }

    #[test]
    fn ini_value_trims_and_ignores_sections() {
        let ini = "[General]\n name = Hello \nInstanceDir=\n";
        assert_eq!(ini_value(ini, "name"), Some("Hello"));
        assert_eq!(ini_value(ini, "InstanceDir"), Some(""));
        assert_eq!(ini_value(ini, "missing"), None);
    }
}
