//! Asset sources (client jar, mod jars, resource packs) and the priority stack that reads
//! from them.

use std::collections::{BTreeSet, HashSet};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::pack::{Compatibility, FormatRange, PackFormat, game_format};
use crate::{AssetError, ResourceLocation};

/// One place assets can come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetSource {
    /// The user's installed Minecraft client jar (vanilla assets). Never redistributed.
    ClientJar(PathBuf),
    /// A resource pack, either a `.zip` file or an unpacked directory.
    ResourcePack(PathBuf),
    /// A mod jar of the instance (M18 task 6): its `assets/` and `data/` are read like a
    /// pack's, but it needs no `pack.mcmeta` and never gives a [`PackWarning`].
    Mod(PathBuf),
}

impl AssetSource {
    /// Path of the jar, zip or folder.
    pub fn path(&self) -> &Path {
        match self {
            Self::ClientJar(p) | Self::ResourcePack(p) | Self::Mod(p) => p,
        }
    }
}

/// Metadata from a resource pack's `pack.mcmeta`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PackMeta {
    /// Plain-text description. Text components are flattened; formatting is dropped.
    pub description: String,
    /// Formats the pack declares support for; `None` if it states none we understand.
    pub formats: Option<FormatRange>,
    /// Every usable `overlays.entries` entry, in listed order (M18 task 8). Entries without a
    /// readable range or with a bad folder name are left out (logged).
    pub overlays: Vec<Overlay>,
}

/// A pack overlay: a sub-folder laid over the pack's own files when the game's format is in
/// its range. Later overlays win over earlier ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overlay {
    /// The folder, relative to the pack root (`[-_a-zA-Z0-9.]` characters).
    pub directory: String,
    /// The formats it applies to.
    pub formats: FormatRange,
}

impl PackMeta {
    /// Whether the pack declares support for the game's format (see
    /// [`AssetStack::game_pack_format`]). `Unknown` if either side is missing.
    pub fn compatibility(&self, game: Option<PackFormat>) -> Compatibility {
        match (self.formats, game) {
            (Some(range), Some(game)) => range.compatibility(game),
            _ => Compatibility::Unknown,
        }
    }

    /// Reads the `pack.mcmeta` of the pack (zip or folder) at `path` without building a stack.
    /// `Ok(None)` if the pack has no readable `pack.mcmeta`; an error if it can't be opened.
    pub fn read(path: &Path) -> Result<Option<Self>, AssetError> {
        Ok(OpenSource::open(AssetSource::ResourcePack(path.to_path_buf()))?.meta)
    }
}

/// Something worth telling the user about a resource pack while opening a stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackWarning {
    /// The pack's file or folder.
    pub path: PathBuf,
    /// What is wrong.
    pub kind: PackWarningKind,
}

/// The problem a [`PackWarning`] reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackWarningKind {
    /// The pack couldn't be opened (missing, not a zip…) and was left out of the stack.
    Skipped(String),
    /// The pack has no readable `pack.mcmeta`; it is used anyway.
    NoMeta,
    /// The pack declares other formats than the game's; it is used anyway.
    Incompatible {
        /// Too old or too new.
        compatibility: Compatibility,
        /// What the pack declares.
        pack: FormatRange,
        /// The game's format.
        game: PackFormat,
    },
}

impl std::fmt::Display for PackWarning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = self.path.file_name().map_or_else(
            || self.path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        match &self.kind {
            PackWarningKind::Skipped(e) => write!(f, "{name}: left out ({e})"),
            PackWarningKind::NoMeta => write!(f, "{name}: no readable pack.mcmeta"),
            PackWarningKind::Incompatible {
                compatibility,
                pack,
                game,
            } => {
                let made_for = match compatibility {
                    Compatibility::TooNew => "a newer",
                    _ => "an older",
                };
                write!(
                    f,
                    "{name}: made for {made_for} game version (pack format {pack}, game {game})"
                )
            }
        }
    }
}

/// An opened source: its file index plus a way to read files.
#[derive(Debug)]
struct OpenSource {
    source: AssetSource,
    reader: Reader,
    meta: Option<PackMeta>,
    /// Overlay folders that apply, each ending in `/`, **highest priority first**.
    overlays: Vec<String>,
}

#[derive(Debug)]
enum Reader {
    /// Zip file (jar or zipped pack). Entry names are indexed once at open time so lookups
    /// and listings don't need the lock; the lock is only taken to decompress.
    Zip {
        archive: Mutex<zip::ZipArchive<BufReader<File>>>,
        names: HashSet<String>,
    },
    /// Unpacked pack folder; files are looked up on disk.
    Dir(PathBuf),
}

impl OpenSource {
    fn open(source: AssetSource) -> Result<Self, AssetError> {
        let path = source.path().to_path_buf();
        let reader = if path.is_dir() {
            Reader::Dir(path.clone())
        } else {
            let zip_err = |e| AssetError::Zip(path.clone(), e);
            let archive =
                zip::ZipArchive::new(BufReader::new(File::open(&path)?)).map_err(zip_err)?;
            let names = archive
                .file_names()
                .filter_map(|n| n.ok())
                .filter(|n| !n.ends_with('/'))
                .map(|n| n.into_owned())
                .collect();
            Reader::Zip {
                archive: Mutex::new(archive),
                names,
            }
        };
        let mut open = Self {
            source,
            reader,
            meta: None,
            overlays: Vec::new(),
        };
        match open.source {
            AssetSource::ResourcePack(_) => open.meta = open.read_pack_meta(),
            AssetSource::Mod(_) => open.log_nested_jars(),
            AssetSource::ClientJar(_) => {}
        }
        Ok(open)
    }

    /// Mod loaders bundle other jars inside a mod (Fabric `META-INF/jars/`, Forge
    /// `META-INF/jarjar/`), mostly libraries. They aren't opened; this only says how many.
    fn log_nested_jars(&self) {
        let Reader::Zip { names, .. } = &self.reader else {
            return;
        };
        let nested = names
            .iter()
            .filter(|n| {
                (n.starts_with("META-INF/jars/") || n.starts_with("META-INF/jarjar/"))
                    && n.ends_with(".jar")
            })
            .count();
        if nested > 0 {
            log::info!(
                "{}: {nested} bundled jars not read",
                self.source.path().display()
            );
        }
    }

    fn read_pack_meta(&self) -> Option<PackMeta> {
        let bytes = match self.read("pack.mcmeta") {
            Ok(Some(b)) => b,
            Ok(None) => {
                log::warn!("{}: no pack.mcmeta", self.source.path().display());
                return None;
            }
            Err(e) => {
                log::warn!("{}: {e}", self.source.path().display());
                return None;
            }
        };
        match serde_json::from_slice::<serde_json::Value>(strip_bom(&bytes)) {
            Ok(v) => Some(PackMeta {
                description: flatten_text(&v["pack"]["description"]),
                formats: FormatRange::from_mcmeta(&v),
                overlays: self.overlay_entries(&v),
            }),
            Err(e) => {
                log::warn!("{}: invalid pack.mcmeta: {e}", self.source.path().display());
                None
            }
        }
    }

    /// The usable entries of `overlays.entries`, in listed order.
    fn overlay_entries(&self, mcmeta: &serde_json::Value) -> Vec<Overlay> {
        let Some(entries) = mcmeta["overlays"]["entries"].as_array() else {
            return Vec::new();
        };
        let pack = self.source.path().display();
        entries
            .iter()
            .filter_map(|entry| {
                let directory = entry["directory"].as_str().unwrap_or_default();
                if !overlay_dir_ok(directory) {
                    log::warn!("{pack}: overlay {directory:?} skipped: bad folder name");
                    return None;
                }
                let Some(formats) = FormatRange::from_overlay(entry) else {
                    log::warn!("{pack}: overlay {directory:?} skipped: no format range");
                    return None;
                };
                Some(Overlay {
                    directory: directory.to_owned(),
                    formats,
                })
            })
            .collect()
    }

    /// Picks the overlays that apply to the game's format `game` (none if it's unknown).
    fn choose_overlays(&mut self, game: Option<PackFormat>) {
        let (Some(meta), Some(game)) = (&self.meta, game) else {
            return;
        };
        self.overlays = meta
            .overlays
            .iter()
            .filter(|o| o.formats.compatibility(game) == Compatibility::Compatible)
            .rev()
            .map(|o| format!("{}/", o.directory))
            .collect();
        if !self.overlays.is_empty() {
            let names: Vec<&str> = self
                .overlays
                .iter()
                .rev()
                .map(|o| o.trim_end_matches('/'))
                .collect();
            log::info!(
                "{}: overlays {}",
                self.source.path().display(),
                names.join(", ")
            );
        }
    }

    fn contains(&self, path: &str) -> bool {
        self.overlays
            .iter()
            .any(|o| self.contains_base(&format!("{o}{path}")))
            || self.contains_base(path)
    }

    /// Reads a file, from the top overlay that has it or else the pack's own files;
    /// `Ok(None)` if this source doesn't have it.
    fn read(&self, path: &str) -> Result<Option<Vec<u8>>, AssetError> {
        for o in &self.overlays {
            if let Some(bytes) = self.read_base(&format!("{o}{path}"))? {
                return Ok(Some(bytes));
            }
        }
        self.read_base(path)
    }

    /// Adds every file under `prefix` (a folder path ending in `/`) to `out`, overlays'
    /// files under their pack-root paths.
    fn list(&self, prefix: &str, out: &mut BTreeSet<String>) -> Result<(), AssetError> {
        for o in &self.overlays {
            let mut found = BTreeSet::new();
            self.list_base(&format!("{o}{prefix}"), &mut found)?;
            out.extend(
                found
                    .iter()
                    .filter_map(|p| p.strip_prefix(o.as_str()))
                    .map(str::to_owned),
            );
        }
        self.list_base(prefix, out)
    }

    fn contains_base(&self, path: &str) -> bool {
        match &self.reader {
            Reader::Zip { names, .. } => names.contains(path),
            Reader::Dir(root) => dir_file(root, path).is_some_and(|p| p.is_file()),
        }
    }

    /// Reads a file at `path` from the source root, overlays aside.
    fn read_base(&self, path: &str) -> Result<Option<Vec<u8>>, AssetError> {
        match &self.reader {
            Reader::Zip { archive, names } => {
                if !names.contains(path) {
                    return Ok(None);
                }
                // A poisoned lock only means another reader panicked mid-read; the archive
                // itself holds no state that a panic could corrupt.
                let mut archive = archive.lock().unwrap_or_else(|e| e.into_inner());
                let mut file = archive
                    .by_name(path)
                    .map_err(|e| AssetError::Zip(self.source.path().to_path_buf(), e))?;
                let mut buf = Vec::with_capacity(file.size() as usize);
                file.read_to_end(&mut buf)?;
                Ok(Some(buf))
            }
            Reader::Dir(root) => match dir_file(root, path) {
                Some(p) if p.is_file() => Ok(Some(std::fs::read(p)?)),
                _ => Ok(None),
            },
        }
    }

    /// Adds every file under `prefix` in the source root to `out`, overlays aside.
    fn list_base(&self, prefix: &str, out: &mut BTreeSet<String>) -> Result<(), AssetError> {
        match &self.reader {
            Reader::Zip { names, .. } => {
                out.extend(names.iter().filter(|n| n.starts_with(prefix)).cloned());
            }
            Reader::Dir(root) => {
                if let Some(dir) = dir_file(root, prefix.trim_end_matches('/')) {
                    walk(&dir, prefix, out)?;
                }
            }
        }
        Ok(())
    }
}

/// An ordered stack of opened asset sources.
///
/// Lookups go from the top (highest priority, last pushed) down to the client jar,
/// exactly like Minecraft's resource pack screen. Paths are zip-style, relative to the source
/// root and separated by `/`, e.g. `assets/minecraft/blockstates/stone.json`.
///
/// The stack is `Send + Sync`; reads from one zip source are serialised by a lock.
#[derive(Debug, Default)]
pub struct AssetStack {
    sources: Vec<OpenSource>,
}

impl AssetStack {
    /// Creates an empty stack.
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens `source` and pushes it on top of the stack (it wins over everything below it).
    ///
    /// Opening a zip reads its file index; a folder is only checked on lookup. For resource
    /// packs, `pack.mcmeta` is read if present (a missing or invalid one is only logged), and
    /// its overlays whose range includes the format of a client jar already in the stack are
    /// laid over its files, later ones on top.
    pub fn push(&mut self, source: AssetSource) -> Result<(), AssetError> {
        let mut open = OpenSource::open(source)?;
        if matches!(open.source, AssetSource::ResourcePack(_)) {
            open.choose_overlays(self.game_pack_format());
        }
        log::debug!("asset source opened: {}", open.source.path().display());
        self.sources.push(open);
        Ok(())
    }

    /// Opens the client jar and then `packs`, **lowest priority first** (the last pack wins).
    ///
    /// A jar that can't be opened is an error. A pack that can't be opened is left out, and
    /// one without a readable `pack.mcmeta` or declaring other formats than the jar's is used
    /// anyway; each of these gives a [`PackWarning`] (also logged).
    pub fn open(jar: &Path, packs: &[PathBuf]) -> Result<(Self, Vec<PackWarning>), AssetError> {
        Self::open_with_mods(jar, &[], packs)
    }

    /// [`Self::open`] with the instance's mod jars between the client jar and the packs
    /// (M18 task 6), in the order given (later wins). A mod jar that can't be opened is left
    /// out with a log line; mods give no [`PackWarning`]s.
    pub fn open_with_mods(
        jar: &Path,
        mods: &[PathBuf],
        packs: &[PathBuf],
    ) -> Result<(Self, Vec<PackWarning>), AssetError> {
        let mut stack = Self::new();
        stack.push(AssetSource::ClientJar(jar.to_path_buf()))?;
        for path in mods {
            if let Err(e) = stack.push(AssetSource::Mod(path.clone())) {
                log::warn!("mod {} left out: {e}", path.display());
            }
        }
        let game = stack.game_pack_format();
        let mut warnings = Vec::new();
        for path in packs {
            let source = AssetSource::ResourcePack(path.clone());
            let kind = match stack.push(source.clone()) {
                Err(e) => Some(PackWarningKind::Skipped(e.to_string())),
                Ok(()) => match stack.pack_meta(&source) {
                    None => Some(PackWarningKind::NoMeta),
                    Some(meta) => match (meta.compatibility(game), meta.formats, game) {
                        (
                            c @ (Compatibility::TooOld | Compatibility::TooNew),
                            Some(pack),
                            Some(game),
                        ) => Some(PackWarningKind::Incompatible {
                            compatibility: c,
                            pack,
                            game,
                        }),
                        _ => None,
                    },
                },
            };
            if let Some(kind) = kind {
                let w = PackWarning {
                    path: path.clone(),
                    kind,
                };
                log::warn!("resource pack {w}");
                warnings.push(w);
            }
        }
        Ok((stack, warnings))
    }

    /// The resource-pack format of the client jar in the stack (from its `version.json`), or
    /// `None` if there is no jar or it doesn't say.
    pub fn game_pack_format(&self) -> Option<PackFormat> {
        let jar = self
            .sources
            .iter()
            .find(|s| matches!(s.source, AssetSource::ClientJar(_)))?;
        let bytes = jar.read("version.json").ok().flatten()?;
        let v: serde_json::Value = serde_json::from_slice(strip_bom(&bytes)).ok()?;
        game_format(&v)
    }

    /// Sources from highest to lowest priority.
    pub fn by_priority(&self) -> impl Iterator<Item = &AssetSource> {
        self.sources.iter().rev().map(|s| &s.source)
    }

    /// `pack.mcmeta` data of a resource pack in the stack, if it had a readable one.
    pub fn pack_meta(&self, source: &AssetSource) -> Option<&PackMeta> {
        self.sources
            .iter()
            .find(|s| &s.source == source)
            .and_then(|s| s.meta.as_ref())
    }

    /// Whether any source has a file at `path`.
    pub fn contains(&self, path: &str) -> bool {
        valid_path(path) && self.sources.iter().any(|s| s.contains(path))
    }

    /// Reads the file at `path` from the highest-priority source that has it.
    pub fn read(&self, path: &str) -> Result<Vec<u8>, AssetError> {
        if !valid_path(path) {
            return Err(AssetError::InvalidPath(path.to_owned()));
        }
        for source in self.sources.iter().rev() {
            if let Some(bytes) = source.read(path)? {
                return Ok(bytes);
            }
        }
        Err(AssetError::FileNotFound(path.to_owned()))
    }

    /// Reads the file at `path` from every source that has it, **lowest priority first**:
    /// for files that add up across sources, like block tags.
    pub fn read_each(&self, path: &str) -> Result<Vec<Vec<u8>>, AssetError> {
        if !valid_path(path) {
            return Err(AssetError::InvalidPath(path.to_owned()));
        }
        let mut out = Vec::new();
        for source in &self.sources {
            out.extend(source.read(path)?);
        }
        Ok(out)
    }

    /// The mod jars in the stack, lowest priority first.
    pub fn mods(&self) -> impl Iterator<Item = &Path> {
        self.sources.iter().filter_map(|s| match &s.source {
            AssetSource::Mod(p) => Some(p.as_path()),
            _ => None,
        })
    }

    /// Reads an asset by location, e.g. kind `blockstates` + extension `json`.
    /// A missing file becomes [`AssetError::NotFound`] with the location.
    pub fn read_asset(
        &self,
        location: &ResourceLocation,
        kind: &str,
        extension: &str,
    ) -> Result<Vec<u8>, AssetError> {
        match self.read(&location.asset_path(kind, extension)) {
            Err(AssetError::FileNotFound(_)) => Err(AssetError::NotFound(location.clone())),
            other => other,
        }
    }

    /// Every file path under the folder `prefix` (e.g. `assets/minecraft/blockstates/`),
    /// merged across all sources, sorted and without duplicates.
    pub fn list(&self, prefix: &str) -> Result<BTreeSet<String>, AssetError> {
        let mut prefix = prefix.to_owned();
        if !prefix.is_empty() && !prefix.ends_with('/') {
            prefix.push('/');
        }
        if !prefix.is_empty() && !valid_path(prefix.trim_end_matches('/')) {
            return Err(AssetError::InvalidPath(prefix));
        }
        let mut out = BTreeSet::new();
        for source in &self.sources {
            source.list(&prefix, &mut out)?;
        }
        Ok(out)
    }

    /// Namespaces (`assets/<ns>/`) present in any source, sorted.
    pub fn namespaces(&self) -> Result<BTreeSet<String>, AssetError> {
        Ok(self
            .list("assets/")?
            .iter()
            .filter_map(|p| p.strip_prefix("assets/")?.split_once('/'))
            .map(|(ns, _)| ns.to_owned())
            .collect())
    }
}

/// An overlay folder name as the game accepts it: one path part of `[-_a-zA-Z0-9.]`.
fn overlay_dir_ok(dir: &str) -> bool {
    valid_path(dir)
        && !dir.contains('/')
        && dir
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Rejects empty, absolute, backslash and `.`/`..` paths so a lookup can never leave a folder
/// source.
fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// Joins a zip-style path onto a folder root, one component at a time (Windows-safe).
fn dir_file(root: &Path, path: &str) -> Option<PathBuf> {
    valid_path(path).then(|| path.split('/').fold(root.to_path_buf(), |p, c| p.join(c)))
}

/// Recursively adds files in `dir` to `out` as `prefix` + relative zip-style path.
fn walk(dir: &Path, prefix: &str, out: &mut BTreeSet<String>) -> Result<(), AssetError> {
    let entries = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    for entry in entries {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue; // Not valid UTF-8: can't be a Minecraft asset path.
        };
        let path = entry.path();
        if path.is_dir() {
            walk(&path, &format!("{prefix}{name}/"), out)?;
        } else {
            out.insert(format!("{prefix}{name}"));
        }
    }
    Ok(())
}

fn strip_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)
}

/// Flattens a JSON text component (string, object with `text`/`extra`, or array) to plain text.
fn flatten_text(v: &serde_json::Value) -> String {
    use serde_json::Value;
    match v {
        Value::String(s) => s.clone(),
        Value::Array(items) => items.iter().map(flatten_text).collect(),
        Value::Object(o) => {
            let mut s = o.get("text").map(flatten_text).unwrap_or_default();
            if let Some(extra) = o.get("extra") {
                s.push_str(&flatten_text(extra));
            }
            s
        }
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Unique, self-cleaning temp folder.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            use std::sync::atomic::{AtomicU32, Ordering};
            static N: AtomicU32 = AtomicU32::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let p =
                std::env::temp_dir().join(format!("aktis-src-{tag}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }

        fn file(&self, rel: &str, contents: &[u8]) {
            let p = self.0.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, contents).unwrap();
        }

        /// Writes a zip at `rel` with the given (name, contents) entries.
        fn zip(&self, rel: &str, entries: &[(&str, &[u8])]) -> PathBuf {
            let path = self.0.join(rel);
            let mut w = zip::ZipWriter::new(File::create(&path).unwrap());
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            for (name, data) in entries {
                if let Some(dir) = name.strip_suffix('/') {
                    w.add_directory(dir, opts).unwrap();
                } else {
                    w.start_file(*name, opts).unwrap();
                    w.write_all(data).unwrap();
                }
            }
            w.finish().unwrap();
            path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const STONE: &str = "assets/minecraft/blockstates/stone.json";
    const DIRT: &str = "assets/minecraft/blockstates/dirt.json";

    /// Jar (stone + dirt) < zip pack (stone override) < folder pack (new namespace).
    fn stack(t: &TempDir) -> (AssetStack, PathBuf, PathBuf, PathBuf) {
        let jar = t.zip(
            "client.jar",
            &[
                ("assets/", b""),
                ("assets/minecraft/", b""),
                (STONE, b"jar-stone"),
                (DIRT, b"jar-dirt"),
            ],
        );
        let zip_pack = t.zip(
            "pack.zip",
            &[
                ("pack.mcmeta", br#"{"pack":{"description":"Zip pack"}}"#),
                (STONE, b"zip-stone"),
            ],
        );
        t.file(
            "folder/pack.mcmeta",
            "\u{FEFF}{\"pack\":{\"description\":[{\"text\":\"Folder \"},{\"text\":\"pack\",\"bold\":true}]}}"
                .as_bytes(),
        );
        t.file(
            "folder/assets/extra/blockstates/thing.json",
            b"folder-thing",
        );
        t.file("folder/assets/minecraft/blockstates/sub/deep.json", b"deep");
        let folder = t.0.join("folder");

        let mut s = AssetStack::new();
        s.push(AssetSource::ClientJar(jar.clone())).unwrap();
        s.push(AssetSource::ResourcePack(zip_pack.clone())).unwrap();
        s.push(AssetSource::ResourcePack(folder.clone())).unwrap();
        (s, jar, zip_pack, folder)
    }

    #[test]
    fn top_of_stack_wins() {
        let t = TempDir::new("top");
        let (s, ..) = stack(&t);
        assert_eq!(s.read(STONE).unwrap(), b"zip-stone");
        assert_eq!(s.read(DIRT).unwrap(), b"jar-dirt");
        assert_eq!(
            s.read("assets/extra/blockstates/thing.json").unwrap(),
            b"folder-thing"
        );
        let first = s.by_priority().next().unwrap();
        assert_eq!(first, &AssetSource::ResourcePack(t.0.join("folder")));
    }

    #[test]
    fn missing_and_invalid_paths() {
        let t = TempDir::new("missing");
        let (s, ..) = stack(&t);
        assert!(matches!(
            s.read("assets/minecraft/nope.json"),
            Err(AssetError::FileNotFound(_))
        ));
        let loc = ResourceLocation::parse("minecraft:nope").unwrap();
        assert!(matches!(
            s.read_asset(&loc, "blockstates", "json"),
            Err(AssetError::NotFound(_))
        ));
        for bad in [
            "",
            "/etc/passwd",
            "../folder/pack.mcmeta",
            "assets//x",
            "a\\b",
        ] {
            assert!(
                matches!(s.read(bad), Err(AssetError::InvalidPath(_))),
                "{bad}"
            );
            assert!(!s.contains(bad));
        }
    }

    #[test]
    fn read_asset_by_location() {
        let t = TempDir::new("loc");
        let (s, ..) = stack(&t);
        let loc = ResourceLocation::parse("stone").unwrap();
        assert_eq!(
            s.read_asset(&loc, "blockstates", "json").unwrap(),
            b"zip-stone"
        );
    }

    #[test]
    fn list_merges_sources_and_skips_dirs() {
        let t = TempDir::new("list");
        let (s, ..) = stack(&t);
        let all: Vec<_> = s
            .list("assets/minecraft/blockstates")
            .unwrap()
            .into_iter()
            .collect();
        assert_eq!(
            all,
            [
                DIRT,
                "assets/minecraft/blockstates/stone.json",
                "assets/minecraft/blockstates/sub/deep.json",
            ]
        );
        let ns: Vec<_> = s.namespaces().unwrap().into_iter().collect();
        assert_eq!(ns, ["extra", "minecraft"]);
        assert!(s.contains(STONE));
        assert!(!s.contains("assets/minecraft/"));
    }

    #[test]
    fn pack_meta_is_read_for_packs_only() {
        let t = TempDir::new("meta");
        let (s, jar, zip_pack, folder) = stack(&t);
        assert_eq!(s.pack_meta(&AssetSource::ClientJar(jar)), None);
        assert_eq!(
            s.pack_meta(&AssetSource::ResourcePack(zip_pack))
                .unwrap()
                .description,
            "Zip pack"
        );
        assert_eq!(
            s.pack_meta(&AssetSource::ResourcePack(folder))
                .unwrap()
                .description,
            "Folder pack"
        );
    }

    #[test]
    fn bad_zip_is_an_error() {
        let t = TempDir::new("badzip");
        t.file("broken.zip", b"definitely not a zip");
        let mut s = AssetStack::new();
        let err = s
            .push(AssetSource::ResourcePack(t.0.join("broken.zip")))
            .unwrap_err();
        assert!(matches!(err, AssetError::Zip(..)));
        assert!(matches!(
            s.push(AssetSource::ClientJar(t.0.join("missing.jar"))),
            Err(AssetError::Io(_))
        ));
    }

    #[test]
    fn open_stacks_packs_and_warns() {
        let t = TempDir::new("open");
        let version = br#"{"id":"26.3","pack_version":{"resource_major":97,"resource_minor":1}}"#;
        let jar = t.zip(
            "client.jar",
            &[
                ("version.json", version),
                (STONE, b"jar-stone"),
                (DIRT, b"jar-dirt"),
            ],
        );
        let low = t.zip(
            "low.zip",
            &[
                (
                    "pack.mcmeta",
                    br#"{"pack":{"description":"Low","min_format":[97,0],"max_format":97}}"#,
                ),
                (STONE, b"low-stone"),
                (DIRT, b"low-dirt"),
            ],
        );
        t.file(
            "old/pack.mcmeta",
            br#"{"pack":{"description":"Old","pack_format":34}}"#,
        );
        t.file("old/assets/minecraft/blockstates/stone.json", b"old-stone");
        t.file("bare/assets/minecraft/blockstates/x.json", b"x");
        let packs = [
            low.clone(),
            t.0.join("missing.zip"),
            t.0.join("old"),
            t.0.join("bare"),
        ];
        let (s, warnings) = AssetStack::open(&jar, &packs).unwrap();

        assert_eq!(s.game_pack_format(), Some(PackFormat::new(97, 1)));
        // Later packs win; the missing one is left out.
        assert_eq!(s.read(STONE).unwrap(), b"old-stone");
        assert_eq!(s.read(DIRT).unwrap(), b"low-dirt");
        assert_eq!(s.by_priority().count(), 4);
        let low_meta = s.pack_meta(&AssetSource::ResourcePack(low)).unwrap();
        assert_eq!(
            low_meta.compatibility(s.game_pack_format()),
            Compatibility::Compatible
        );

        let kinds: Vec<_> = warnings.iter().map(|w| (&w.path, &w.kind)).collect();
        assert_eq!(kinds.len(), 3, "{warnings:?}");
        assert_eq!(kinds[0].0, &packs[1]);
        assert!(matches!(kinds[0].1, PackWarningKind::Skipped(_)));
        assert_eq!(kinds[1].0, &packs[2]);
        assert!(matches!(
            kinds[1].1,
            PackWarningKind::Incompatible {
                compatibility: Compatibility::TooOld,
                ..
            }
        ));
        assert_eq!(
            warnings[1].to_string(),
            "old: made for an older game version (pack format 34, game 97.1)"
        );
        assert_eq!(kinds[2], (&packs[3], &PackWarningKind::NoMeta));
    }

    #[test]
    fn mods_sit_between_the_jar_and_the_packs() {
        let t = TempDir::new("mods");
        let jar = t.zip(
            "client.jar",
            &[
                (STONE, b"jar-stone"),
                (DIRT, b"jar-dirt"),
                ("data/x.json", b"jar"),
            ],
        );
        // Mods carry no pack.mcmeta; one bundles a library jar.
        let a = t.zip(
            "a.jar",
            &[
                (STONE, b"a-stone"),
                (DIRT, b"a-dirt"),
                ("data/x.json", b"a"),
                ("META-INF/jars/lib.jar", b""),
            ],
        );
        let b = t.zip("b.jar", &[(DIRT, b"b-dirt"), ("data/x.json", b"b")]);
        let pack = t.zip(
            "pack.zip",
            &[
                ("pack.mcmeta", br#"{"pack":{"description":"P"}}"#),
                (STONE, b"pack-stone"),
            ],
        );
        let mods = [a.clone(), t.0.join("broken.jar"), b.clone()];
        let (s, warnings) = AssetStack::open_with_mods(&jar, &mods, &[pack]).unwrap();

        assert!(
            warnings.is_empty(),
            "mods give no pack warnings: {warnings:?}"
        );
        assert_eq!(s.read(STONE).unwrap(), b"pack-stone", "packs win over mods");
        assert_eq!(
            s.read(DIRT).unwrap(),
            b"b-dirt",
            "later mods win, over the jar"
        );
        assert_eq!(s.mods().collect::<Vec<_>>(), [a.as_path(), b.as_path()]);
        assert_eq!(s.by_priority().count(), 4, "the broken jar is left out");
        assert_eq!(s.pack_meta(&AssetSource::Mod(a)), None);
        assert_eq!(
            s.read_each("data/x.json").unwrap(),
            [b"jar".to_vec(), b"a".to_vec(), b"b".to_vec()],
            "lowest first"
        );
        assert!(s.read_each("data/none.json").unwrap().is_empty());
        assert!(s.read_each("../x").is_err());
    }

    #[test]
    fn read_meta_without_a_stack() {
        let t = TempDir::new("readmeta");
        let pack = t.zip(
            "p.zip",
            &[(
                "pack.mcmeta",
                br#"{"pack":{"description":"Hi","pack_format":34}}"#,
            )],
        );
        let meta = PackMeta::read(&pack).unwrap().unwrap();
        assert_eq!(meta.description, "Hi");
        assert_eq!(meta.formats.unwrap().to_string(), "34");
        t.file("bare/assets/x.txt", b"x");
        assert_eq!(PackMeta::read(&t.0.join("bare")).unwrap(), None);
        assert!(PackMeta::read(&t.0.join("missing.zip")).is_err());
    }

    #[test]
    fn open_needs_the_jar() {
        let t = TempDir::new("openjar");
        assert!(AssetStack::open(&t.0.join("missing.jar"), &[]).is_err());
        // A jar without version.json: formats are unknown, packs open without warnings.
        let jar = t.zip("client.jar", &[(STONE, b"jar-stone")]);
        let pack = t.zip(
            "p.zip",
            &[("pack.mcmeta", br#"{"pack":{"pack_format":1}}"#)],
        );
        let (s, warnings) = AssetStack::open(&jar, &[pack]).unwrap();
        assert_eq!(s.game_pack_format(), None);
        assert!(warnings.is_empty());
    }

    /// `pack.mcmeta` with five overlay entries: `ov_old` (old `formats` syntax, 34–80, not
    /// for 97.1), `ov_a` (1.21.9+ syntax, 97), `ov_b` (`min_inclusive` 95–99), a bad folder
    /// name and one without a range.
    const OVERLAY_META: &[u8] = br#"{"pack":{"description":"Ov","min_format":90,"max_format":97},
        "overlays":{"entries":[
            {"directory":"ov_old","formats":[34,80]},
            {"directory":"ov_a","min_format":[97,0],"max_format":97},
            {"directory":"ov_b","formats":{"min_inclusive":95,"max_inclusive":99}},
            {"directory":"../up","formats":97},
            {"directory":"ov_none"}]}}"#;

    const OVERLAY_FILES: &[(&str, &[u8])] = &[
        ("pack.mcmeta", OVERLAY_META),
        (STONE, b"base-stone"),
        ("ov_a/assets/minecraft/blockstates/stone.json", b"a-stone"),
        ("ov_a/assets/minecraft/blockstates/dirt.json", b"a-dirt"),
        ("ov_a/assets/minecraft/blockstates/new.json", b"a-new"),
        ("ov_b/assets/minecraft/blockstates/stone.json", b"b-stone"),
        ("ov_old/assets/minecraft/blockstates/dirt.json", b"old-dirt"),
        ("ov_old/assets/minecraft/blockstates/old.json", b"old-old"),
    ];

    #[test]
    fn overlays_for_the_games_format_lie_over_the_pack() {
        let t = TempDir::new("overlay");
        let version = br#"{"id":"26.3","pack_version":{"resource_major":97,"resource_minor":1}}"#;
        let jar = t.zip(
            "client.jar",
            &[
                ("version.json", version),
                (STONE, b"jar-stone"),
                (DIRT, b"jar-dirt"),
            ],
        );
        let zipped = t.zip("ov.zip", OVERLAY_FILES);
        for (name, data) in OVERLAY_FILES {
            t.file(&format!("ov/{name}"), data);
        }
        for pack in [zipped, t.0.join("ov")] {
            let (s, warnings) = AssetStack::open(&jar, std::slice::from_ref(&pack)).unwrap();
            assert!(warnings.is_empty(), "{warnings:?}");
            let meta = s
                .pack_meta(&AssetSource::ResourcePack(pack.clone()))
                .unwrap();
            let dirs: Vec<&str> = meta.overlays.iter().map(|o| o.directory.as_str()).collect();
            assert_eq!(dirs, ["ov_old", "ov_a", "ov_b"]);
            assert_eq!(meta.overlays[0].formats.to_string(), "34–80");

            // ov_b is listed after ov_a and wins; ov_a still covers dirt; ov_old is off.
            assert_eq!(s.read(STONE).unwrap(), b"b-stone");
            assert_eq!(s.read(DIRT).unwrap(), b"a-dirt");
            assert_eq!(
                s.read_each(STONE).unwrap(),
                [b"jar-stone".to_vec(), b"b-stone".to_vec()]
            );
            let new = "assets/minecraft/blockstates/new.json";
            let old = "assets/minecraft/blockstates/old.json";
            assert!(s.contains(new) && !s.contains(old));
            let listed = s.list("assets/minecraft/blockstates").unwrap();
            let want: BTreeSet<String> = [STONE, DIRT, new].map(str::to_owned).into();
            assert_eq!(listed, want);
        }

        // Without the game's format no overlay applies.
        let bare = t.zip("bare.jar", &[(STONE, b"jar-stone")]);
        let (s, _) = AssetStack::open(&bare, &[t.0.join("ov")]).unwrap();
        assert_eq!(s.read(STONE).unwrap(), b"base-stone");
        assert!(!s.contains("assets/minecraft/blockstates/new.json"));
    }

    #[test]
    fn stack_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<AssetStack>();
    }
}
