//! Opening a shader pack: its files, dimension folders, options, properties and programs.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::cpp::Defines;
use crate::macros::{Environment, feature_supported, standard_macros};
use crate::menu::OptionMenu;
use crate::options::{OptionSet, OptionValues};
use crate::programs::{ProgramSet, Stage};
use crate::properties::{ShaderProperties, parse_properties};

/// Limits against broken or hostile zips.
const MAX_FILES: usize = 20_000;
const MAX_TOTAL_BYTES: u64 = 512 * 1024 * 1024;
/// How deep `#include`s may nest while scanning for options.
const MAX_INCLUDE_DEPTH: usize = 32;

/// Errors opening a shader pack.
#[derive(Debug, thiserror::Error)]
pub enum PackError {
    /// The pack file or folder couldn't be read.
    #[error("can't read {path}: {source}")]
    Io {
        /// The path being read.
        path: PathBuf,
        /// The cause.
        source: std::io::Error,
    },
    /// The zip couldn't be read.
    #[error("can't read zip {path}: {message}")]
    Zip {
        /// The zip.
        path: PathBuf,
        /// What went wrong.
        message: String,
    },
    /// No `shaders/` folder at the top (or one folder down).
    #[error("{0} has no shaders/ folder")]
    NoShaders(PathBuf),
    /// More files or bytes than any real pack has.
    #[error("{0} is too large to be a shader pack")]
    TooLarge(PathBuf),
}

/// A shader pack loaded into memory, with its options at their defaults or at the values
/// given to [`Self::set_option_values`].
#[derive(Debug, Clone)]
pub struct ShaderPack {
    name: String,
    files: BTreeMap<String, Vec<u8>>,
    macros: Defines,
    dimensions: BTreeMap<String, String>,
    options: OptionSet,
    /// Option values other than the defaults (cleaned by [`OptionSet::clean`]).
    values: OptionValues,
    /// Source files with option lines rewritten for `values` (path → text).
    rewritten: BTreeMap<String, String>,
    properties: ShaderProperties,
    /// `iris.features.required` flags Aktis doesn't support (M24 task 2).
    missing_features: Vec<String>,
}

impl ShaderPack {
    /// Opens a pack: a `.zip` or a folder, with `shaders/` at the top or one folder down.
    pub fn open(path: &Path, env: &Environment) -> Result<Self, PackError> {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let files = if path.is_dir() {
            read_folder(path)?
        } else {
            read_zip(path)?
        };
        if files.is_empty() {
            return Err(PackError::NoShaders(path.to_path_buf()));
        }
        Ok(Self::from_files(name, files, env))
    }

    /// A pack from its files (paths below `shaders/` → contents). Used by [`Self::open`]
    /// and by tests.
    pub fn from_files(name: String, files: BTreeMap<String, Vec<u8>>, env: &Environment) -> Self {
        let macros: Defines = standard_macros(env).into_iter().collect();
        let mut pack = Self {
            name,
            files,
            macros,
            dimensions: BTreeMap::new(),
            options: OptionSet::default(),
            values: OptionValues::new(),
            rewritten: BTreeMap::new(),
            properties: ShaderProperties::default(),
            missing_features: Vec::new(),
        };
        pack.dimensions = pack.read_dimensions();
        let sources: Vec<(String, String)> = pack
            .option_files()
            .into_iter()
            .filter_map(|p| {
                let text = pack.text(&p)?.into_owned();
                Some((p, text))
            })
            .collect();
        pack.options = OptionSet::discover(sources.iter().map(|(p, t)| (p.as_str(), t.as_str())));
        pack.read_properties();
        log::info!(
            "shader pack {}: {} files, {} options ({} ambiguous), dimensions {:?}",
            pack.name,
            pack.files.len(),
            pack.options.booleans.len() + pack.options.values.len(),
            pack.options.ambiguous.len(),
            pack.dimensions
        );
        pack
    }

    /// File or folder name of the pack.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Every file path below `shaders/`, sorted.
    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    /// A file's bytes (path below `shaders/`, e.g. `"tex/noise.png"`).
    pub fn file(&self, path: &str) -> Option<&[u8]> {
        self.files.get(path).map(Vec::as_slice)
    }

    /// A shader source file as text (UTF-8; invalid bytes are replaced), with its option
    /// lines rewritten for [`Self::option_values`].
    pub fn text(&self, path: &str) -> Option<Cow<'_, str>> {
        if let Some(t) = self.rewritten.get(path) {
            return Some(Cow::Borrowed(t));
        }
        self.file(path).map(String::from_utf8_lossy)
    }

    /// Sets the option values (M19 task 1): `values` is cleaned ([`OptionSet::clean`]),
    /// every source file that declares a changed option is rewritten, and
    /// `shaders.properties` is read again with the new macros, so program enables, custom
    /// textures and the option menu follow. Programs compiled afterwards see the values.
    pub fn set_option_values(&mut self, values: &OptionValues) {
        self.values = self.options.clean(values);
        self.rewritten.clear();
        if !self.values.is_empty() {
            for path in self.option_files() {
                let Some(bytes) = self.files.get(&path) else {
                    continue;
                };
                let text = String::from_utf8_lossy(bytes);
                if let Some(new) = self.options.rewrite(&text, &self.values) {
                    self.rewritten.insert(path, new);
                }
            }
        }
        self.read_properties();
        log::info!(
            "shader pack {}: {} options changed, {} files rewritten",
            self.name,
            self.values.len(),
            self.rewritten.len()
        );
    }

    /// [`Self::set_option_values`] on an owned pack.
    pub fn with_option_values(mut self, values: &OptionValues) -> Self {
        self.set_option_values(values);
        self
    }

    /// The option values in use that differ from the defaults.
    pub fn option_values(&self) -> &OptionValues {
        &self.values
    }

    /// The pack's option menu: screens, sliders, profiles and labels from
    /// `shaders.properties` and `lang/en_us.lang` (M19 task 1).
    pub fn menu(&self) -> OptionMenu {
        self.menu_for("en_us")
    }

    /// The option menu labelled in Minecraft language `code` (`zh_cn`, M23 task 5): labels
    /// from `lang/<code>.lang`, and from `lang/en_us.lang` where it has none.
    pub fn menu_for(&self, code: &str) -> OptionMenu {
        let read = |code: &str| {
            let name = format!("lang/{code}.lang");
            self.files
                .keys()
                .find(|p| p.eq_ignore_ascii_case(&name))
                .and_then(|p| self.text(p))
                .map(Cow::into_owned)
        };
        let english = read("en_us");
        let local = (!code.eq_ignore_ascii_case("en_us"))
            .then(|| read(code))
            .flatten();
        // Later lines win, so the language's labels go after the English ones.
        let lang = match (english, local) {
            (Some(en), Some(local)) => Some(format!("{en}\n{local}")),
            (en, local) => local.or(en),
        };
        OptionMenu::build(&self.properties, &self.options, lang.as_deref())
    }

    /// Reads `shaders.properties` with the current macros. The Iris feature flags it lists
    /// (M24 task 2) that Aktis supports become `IRIS_FEATURE_<NAME>` macros, and the file
    /// is read again with them, as Iris does, so lines such as
    /// `#if defined IRIS_FEATURE_CUSTOM_IMAGES` see them.
    fn read_properties(&mut self) {
        self.macros.retain(|k, _| !k.starts_with("IRIS_FEATURE_"));
        let read = |pack: &Self| {
            let mut defines = pack.defines();
            pack.properties_text("shaders.properties")
                .map(|t| ShaderProperties::parse(&t, &mut defines))
                .unwrap_or_default()
        };
        self.properties = read(self);
        let required = self.properties.feature_flags(true);
        let optional = self.properties.feature_flags(false);
        self.missing_features = required
            .iter()
            .filter(|f| !feature_supported(f))
            .cloned()
            .collect();
        let mut defined = Vec::new();
        for flag in required.iter().chain(&optional) {
            if feature_supported(flag) {
                self.macros
                    .insert(format!("IRIS_FEATURE_{flag}"), String::new());
                defined.push(flag.as_str());
            } else if !required.contains(flag) {
                log::info!(
                    "shader pack {}: optional feature {flag} isn't supported",
                    self.name
                );
            }
        }
        if !defined.is_empty() {
            log::info!("shader pack {}: features {}", self.name, defined.join(" "));
            self.properties = read(self);
        }
    }

    /// The `iris.features.required` flags Aktis doesn't support (M24 task 2); building a
    /// renderer for the pack fails while any are listed.
    pub fn missing_features(&self) -> &[String] {
        &self.missing_features
    }

    /// A properties file as text (ISO-8859-1, as Java reads them).
    pub fn properties_text(&self, path: &str) -> Option<String> {
        self.file(path)
            .map(|b| b.iter().map(|&c| char::from(c)).collect())
    }

    /// The standard macros (see [`crate::macros`]).
    pub fn macros(&self) -> &Defines {
        &self.macros
    }

    /// The standard macros plus the options at their current values: what properties files
    /// are preprocessed with and what program enable expressions see.
    pub fn defines(&self) -> Defines {
        let mut d = self.macros.clone();
        d.extend(self.options.defines_with(&self.values));
        d
    }

    /// The pack's options.
    pub fn options(&self) -> &OptionSet {
        &self.options
    }

    /// `shaders.properties` after preprocessing (empty if the pack has none).
    pub fn properties(&self) -> &ShaderProperties {
        &self.properties
    }

    /// `block.properties` (preprocessed with [`Self::defines`]): the `mc_Entity` ids. Empty
    /// if the pack has none (every block is then −1).
    pub fn block_ids(&self) -> crate::block_ids::BlockIdMap {
        self.properties_text("block.properties")
            .map(|t| crate::block_ids::BlockIdMap::parse(&t, &self.defines()))
            .unwrap_or_default()
    }

    /// `entity.properties` (preprocessed with [`Self::defines`]): the `entityId` values
    /// (M19 task 5). Empty if the pack has none (every entity is then −1).
    pub fn entity_ids(&self) -> crate::block_ids::EntityIdMap {
        self.properties_text("entity.properties")
            .map(|t| crate::block_ids::EntityIdMap::parse(&t, &self.defines()))
            .unwrap_or_default()
    }

    /// Dimension id (`"minecraft:overworld"`, `"*"` for any) → folder (`"world0"`).
    pub fn dimensions(&self) -> &BTreeMap<String, String> {
        &self.dimensions
    }

    /// The folder holding a dimension's programs: its mapped folder, else the `*` folder,
    /// else the pack root (`""`).
    pub fn dimension_folder(&self, dimension: &str) -> &str {
        self.dimensions
            .get(dimension)
            .or_else(|| self.dimensions.get("*"))
            .map_or("", String::as_str)
    }

    /// The programs used for `dimension` (`"minecraft:overworld"`), with
    /// `program.*.enabled` applied at the current option values.
    pub fn programs(&self, dimension: &str) -> ProgramSet {
        let folder = self.dimension_folder(dimension).to_string();
        let defines = self.defines();
        ProgramSet::from_files(&folder, self.files(), |name| {
            self.properties.program_enabled(&folder, name, &defines)
        })
    }

    /// Resolves `#include "requested"` written in the file `from`: absolute names start
    /// at `shaders/`, relative ones at `from`'s folder; `.` and `..` are applied.
    pub fn resolve_include(requested: &str, from: &str) -> String {
        if let Some(abs) = requested.strip_prefix('/') {
            return normalize(abs);
        }
        let dir = from.rsplit_once('/').map_or("", |(d, _)| d);
        normalize(&format!("{dir}/{requested}"))
    }

    /// The `#include`s of a file, resolved (in order, duplicates kept once).
    pub fn includes(&self, path: &str) -> Vec<String> {
        let Some(text) = self.text(path) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for line in text.lines() {
            let Some(rest) = line.trim_start().strip_prefix('#') else {
                continue;
            };
            let Some(rest) = rest.trim_start().strip_prefix("include") else {
                continue;
            };
            let rest = rest.trim();
            let Some(quoted) = rest
                .strip_prefix('"')
                .and_then(|r| r.split_once('"'))
                .map(|(q, _)| q)
            else {
                continue;
            };
            let resolved = Self::resolve_include(quoted, path);
            if !out.contains(&resolved) {
                out.push(resolved);
            }
        }
        out
    }

    /// `dimension.properties` (preprocessed with the standard macros only, as Iris does),
    /// or the `world0` / `world-1` / `world1` folders when it's missing or empty.
    fn read_dimensions(&self) -> BTreeMap<String, String> {
        let mut map = BTreeMap::new();
        if let Some(text) = self.properties_text("dimension.properties") {
            let mut defines = self.macros.clone();
            let pre = crate::cpp::preprocess(&text, &mut defines);
            for (key, value) in parse_properties(&pre) {
                let Some(folder) = key.strip_prefix("dimension.") else {
                    continue;
                };
                if !self.has_folder(folder) {
                    log::warn!("dimension.properties maps to missing folder {folder}");
                    continue;
                }
                for id in value.split_whitespace() {
                    map.insert(id.to_string(), folder.to_string());
                }
            }
        }
        if map.is_empty() {
            for (folder, id) in [
                ("world0", "minecraft:overworld"),
                ("world-1", "minecraft:the_nether"),
                ("world1", "minecraft:the_end"),
            ] {
                if self.has_folder(folder) {
                    map.insert(id.to_string(), folder.to_string());
                    if folder == "world0" {
                        map.insert("*".to_string(), folder.to_string());
                    }
                }
            }
        }
        map
    }

    fn has_folder(&self, folder: &str) -> bool {
        let prefix = format!("{folder}/");
        self.files.keys().any(|k| k.starts_with(&prefix))
    }

    /// Files scanned for options: every program stage file in the root and the dimension
    /// folders, plus everything they include.
    fn option_files(&self) -> Vec<String> {
        let folders: BTreeSet<&str> = std::iter::once("")
            .chain(self.dimensions.values().map(String::as_str))
            .collect();
        let mut queue: Vec<(String, usize)> = self
            .files
            .keys()
            .filter(|path| {
                let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
                folders.contains(dir)
                    && file
                        .rsplit_once('.')
                        .is_some_and(|(_, ext)| Stage::from_extension(ext).is_some())
            })
            .map(|p| (p.clone(), 0))
            .collect();
        let mut seen: BTreeSet<String> = queue.iter().map(|(p, _)| p.clone()).collect();
        let mut out = Vec::new();
        while let Some((path, depth)) = queue.pop() {
            if depth < MAX_INCLUDE_DEPTH {
                for inc in self.includes(&path) {
                    if self.files.contains_key(&inc) && seen.insert(inc.clone()) {
                        queue.push((inc, depth + 1));
                    }
                }
            }
            out.push(path);
        }
        out.sort();
        out
    }
}

fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

/// The shader packs in a folder (an instance's `shaderpacks/`): `.zip` files and folders with
/// `shaders/` at the top or one folder down, sorted by name (ignoring case). A missing folder
/// has none.
pub fn find_packs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let has_shaders = |p: &Path| {
        p.join("shaders").is_dir()
            || std::fs::read_dir(p)
                .is_ok_and(|mut e| e.any(|e| e.is_ok_and(|e| e.path().join("shaders").is_dir())))
    };
    let mut out: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            if p.is_dir() {
                has_shaders(p)
            } else {
                p.extension().is_some_and(|x| x.eq_ignore_ascii_case("zip"))
            }
        })
        .collect();
    out.sort_by_key(|p| {
        let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase());
        (name, p.clone())
    });
    out
}

/// Files below `<path>/shaders/` (or `<path>/<one folder>/shaders/`).
fn read_folder(path: &Path) -> Result<BTreeMap<String, Vec<u8>>, PackError> {
    let io = |p: &Path| {
        let p = p.to_path_buf();
        move |source| PackError::Io { path: p, source }
    };
    let mut root = path.join("shaders");
    if !root.is_dir() {
        let mut found = None;
        for entry in std::fs::read_dir(path).map_err(io(path))? {
            let candidate = entry.map_err(io(path))?.path().join("shaders");
            if candidate.is_dir() {
                found = Some(candidate);
                break;
            }
        }
        root = found.ok_or_else(|| PackError::NoShaders(path.to_path_buf()))?;
    }
    let mut files = BTreeMap::new();
    let mut total = 0u64;
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).map_err(io(&dir))? {
            let p = entry.map_err(io(&dir))?.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            let bytes = std::fs::read(&p).map_err(io(&p))?;
            total += bytes.len() as u64;
            if files.len() >= MAX_FILES || total > MAX_TOTAL_BYTES {
                return Err(PackError::TooLarge(path.to_path_buf()));
            }
            let rel = p.strip_prefix(&root).expect("below root");
            let key = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            files.insert(key, bytes);
        }
    }
    Ok(files)
}

/// Files below `shaders/` in a zip (at the top, or one folder down).
fn read_zip(path: &Path) -> Result<BTreeMap<String, Vec<u8>>, PackError> {
    let zip_err = |message: String| PackError::Zip {
        path: path.to_path_buf(),
        message,
    };
    let file = std::fs::File::open(path).map_err(|source| PackError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| zip_err(e.to_string()))?;
    if zip.len() > MAX_FILES {
        return Err(PackError::TooLarge(path.to_path_buf()));
    }
    // Where `shaders/` is: "" or "SomeFolder/".
    let names: Vec<String> = zip
        .file_names()
        .filter_map(|n| n.ok().map(|n| n.into_owned()))
        .collect();
    let prefix = if names.iter().any(|n| n.starts_with("shaders/")) {
        "shaders/".to_string()
    } else {
        names
            .iter()
            .filter_map(|n| {
                let (top, rest) = n.split_once('/')?;
                rest.starts_with("shaders/")
                    .then(|| format!("{top}/shaders/"))
            })
            .min()
            .ok_or_else(|| PackError::NoShaders(path.to_path_buf()))?
    };
    let mut files = BTreeMap::new();
    let mut total = 0u64;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| zip_err(e.to_string()))?;
        if entry.is_dir() {
            continue;
        }
        let Some(name) = entry.enclosed_name() else {
            log::warn!("skipping unsafe zip path in {}", path.display());
            continue;
        };
        let name = name
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        let Some(rel) = name.strip_prefix(&prefix) else {
            continue;
        };
        total += entry.size();
        if total > MAX_TOTAL_BYTES {
            return Err(PackError::TooLarge(path.to_path_buf()));
        }
        let mut bytes = Vec::with_capacity(entry.size() as usize);
        (&mut entry)
            .take(MAX_TOTAL_BYTES)
            .read_to_end(&mut bytes)
            .map_err(|e| zip_err(e.to_string()))?;
        files.insert(rel.to_string(), bytes);
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_zips_and_pack_folders() {
        let dir = std::env::temp_dir().join(format!("aktis-find-packs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Beta/shaders")).unwrap();
        std::fs::create_dir_all(dir.join("nested/inner/shaders")).unwrap();
        std::fs::create_dir_all(dir.join("empty")).unwrap();
        std::fs::write(dir.join("alpha.ZIP"), b"").unwrap();
        std::fs::write(dir.join("notes.txt"), b"").unwrap();
        let names: Vec<String> = find_packs(&dir)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["alpha.ZIP", "Beta", "nested"]);
        assert!(find_packs(&dir.join("missing")).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn menu_labels_follow_the_language_with_english_behind() {
        let files: BTreeMap<String, Vec<u8>> = [
            ("lang/en_us.lang", "option.A=Shadows\noption.B=Water\n"),
            ("lang/zh_CN.lang", "option.A=阴影\n"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.as_bytes().to_vec()))
        .collect();
        let pack = ShaderPack::from_files("t".into(), files, &Environment::default());
        let zh = pack.menu_for("zh_cn");
        assert_eq!(zh.lang.option("A"), "阴影");
        assert_eq!(zh.lang.option("B"), "Water");
        assert_eq!(zh.lang.option("C"), "C");
        assert_eq!(pack.menu().lang.option("A"), "Shadows");
        // A language the pack has no file for: English.
        assert_eq!(pack.menu_for("de_de").lang.option("A"), "Shadows");
    }

    #[test]
    fn include_paths() {
        assert_eq!(
            ShaderPack::resolve_include("/lib/a.glsl", "world0/x.fsh"),
            "lib/a.glsl"
        );
        assert_eq!(
            ShaderPack::resolve_include("b.glsl", "lib/sub/a.glsl"),
            "lib/sub/b.glsl"
        );
        assert_eq!(
            ShaderPack::resolve_include("../c.glsl", "lib/sub/a.glsl"),
            "lib/c.glsl"
        );
        assert_eq!(ShaderPack::resolve_include("./d.glsl", "x.fsh"), "d.glsl");
        assert_eq!(
            ShaderPack::resolve_include("../../../e.glsl", "lib/a.glsl"),
            "e.glsl"
        );
    }
}
