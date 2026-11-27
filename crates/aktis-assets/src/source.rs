//! Asset sources (client jar, resource packs) and the priority stack that reads from them.

use std::collections::{BTreeSet, HashSet};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::{AssetError, ResourceLocation};

/// One place assets can come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetSource {
    /// The user's installed Minecraft client jar (vanilla assets). Never redistributed.
    ClientJar(PathBuf),
    /// A resource pack, either a `.zip` file or an unpacked directory.
    ResourcePack(PathBuf),
}

impl AssetSource {
    /// Path of the jar, zip or folder.
    pub fn path(&self) -> &Path {
        match self {
            Self::ClientJar(p) | Self::ResourcePack(p) => p,
        }
    }
}

/// Metadata from a resource pack's `pack.mcmeta`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PackMeta {
    /// Plain-text description. Text components are flattened; formatting is dropped.
    pub description: String,
}

/// An opened source: its file index plus a way to read files.
#[derive(Debug)]
struct OpenSource {
    source: AssetSource,
    reader: Reader,
    meta: Option<PackMeta>,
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
        };
        if matches!(open.source, AssetSource::ResourcePack(_)) {
            open.meta = open.read_pack_meta();
        }
        Ok(open)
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
            }),
            Err(e) => {
                log::warn!("{}: invalid pack.mcmeta: {e}", self.source.path().display());
                None
            }
        }
    }

    fn contains(&self, path: &str) -> bool {
        match &self.reader {
            Reader::Zip { names, .. } => names.contains(path),
            Reader::Dir(root) => dir_file(root, path).is_some_and(|p| p.is_file()),
        }
    }

    /// Reads a file; `Ok(None)` if this source doesn't have it.
    fn read(&self, path: &str) -> Result<Option<Vec<u8>>, AssetError> {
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

    /// Adds every file under `prefix` (a folder path ending in `/`) to `out`.
    fn list(&self, prefix: &str, out: &mut BTreeSet<String>) -> Result<(), AssetError> {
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
    /// packs, `pack.mcmeta` is read if present (a missing or invalid one is only logged).
    pub fn push(&mut self, source: AssetSource) -> Result<(), AssetError> {
        let open = OpenSource::open(source)?;
        log::debug!("asset source opened: {}", open.source.path().display());
        self.sources.push(open);
        Ok(())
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
    fn stack_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<AssetStack>();
    }
}
