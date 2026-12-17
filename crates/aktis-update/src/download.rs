//! Downloading a package and checking it against the manifest.

use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use ring::digest::{Context, SHA256};

use crate::{Asset, Error, Fetch, Found, Source};

/// Downloads the package `kind` of `found` into `dir` and returns its path.
///
/// The source that gave the manifest is asked first, then the others in order. The file is
/// written as `<file>.part` and renamed only once its size and SHA-256 match the manifest.
/// A matching file already in `dir` is used as it is. `progress` gets (bytes so far, size);
/// setting `cancel` stops the download.
pub fn download(
    found: &Found,
    sources: &[Source],
    kind: &str,
    dir: &Path,
    fetch: &dyn Fetch,
    progress: &mut dyn FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<PathBuf, Error> {
    let manifest = &found.manifest;
    let asset = manifest
        .assets
        .get(kind)
        .ok_or_else(|| Error::Manifest(format!("{} has no {kind} package", manifest.version)))?;
    std::fs::create_dir_all(dir).map_err(Error::io(format!("create {}", dir.display())))?;
    let path = dir.join(&asset.file);
    if matches_file(&path, asset).unwrap_or(false) {
        log::info!("updates: {} already downloaded", asset.file);
        progress(asset.size, asset.size);
        return Ok(path);
    }
    let part = dir.join(format!("{}.part", asset.file));
    let order = std::iter::once(found.source)
        .chain((0..sources.len()).filter(|&i| i != found.source))
        .filter_map(|i| sources.get(i));
    let mut last = Error::NoSource("no sources".to_owned());
    for source in order {
        let url = source.asset_url(&manifest.version, &asset.file);
        log::info!("updates: downloading {url}");
        match fetch_checked(&url, asset, &part, fetch, progress, cancel) {
            Ok(()) => {
                std::fs::rename(&part, &path)
                    .map_err(Error::io(format!("rename {}", part.display())))?;
                return Ok(path);
            }
            Err(Error::Cancelled) => {
                let _ = std::fs::remove_file(&part);
                return Err(Error::Cancelled);
            }
            Err(e) => {
                log::warn!("updates: {e}");
                last = e;
            }
        }
    }
    let _ = std::fs::remove_file(&part);
    Err(last)
}

/// Fetches `url` into `part`, hashing as it goes, and checks size and hash.
fn fetch_checked(
    url: &str,
    asset: &Asset,
    part: &Path,
    fetch: &dyn Fetch,
    progress: &mut dyn FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<(), Error> {
    let file = File::create(part).map_err(Error::io(format!("create {}", part.display())))?;
    let mut out = Hashing {
        inner: BufWriter::new(file),
        hash: Context::new(&SHA256),
        written: 0,
        cancel,
    };
    let result = fetch.get_to(url, asset.size, &mut out, &mut |done| {
        progress(done, asset.size)
    });
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    result.map_err(|message| Error::Network {
        url: url.to_owned(),
        message,
    })?;
    out.inner
        .flush()
        .map_err(Error::io(format!("write {}", part.display())))?;
    if out.written != asset.size {
        return Err(Error::Mismatch {
            file: asset.file.clone(),
            what: "size",
        });
    }
    if hex(out.hash.finish().as_ref()) != asset.sha256.to_ascii_lowercase() {
        return Err(Error::Mismatch {
            file: asset.file.clone(),
            what: "sha256",
        });
    }
    Ok(())
}

/// Whether the file at `path` has `asset`'s size and hash.
fn matches_file(path: &Path, asset: &Asset) -> std::io::Result<bool> {
    if std::fs::metadata(path)?.len() != asset.size {
        return Ok(false);
    }
    let mut file = File::open(path)?;
    let mut hash = Context::new(&SHA256);
    let mut buf = vec![0; 256 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hex(hash.finish().as_ref()) == asset.sha256.to_ascii_lowercase())
}

/// Lowercase hex.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A writer that hashes and counts what passes through and stops when cancelled.
struct Hashing<'a, W> {
    inner: W,
    hash: Context,
    written: u64,
    cancel: &'a AtomicBool,
}

impl<W: Write> Write for Hashing<'_, W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("cancelled"));
        }
        let n = self.inner.write(buf)?;
        self.hash.update(&buf[..n]);
        self.written += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fetch::tests::Fake;
    use crate::manifest::tests::manifest;

    fn found(source: usize) -> Found {
        Found {
            manifest: manifest("0.3.0"),
            source,
        }
    }

    fn mirrors() -> Vec<Source> {
        ["https://a.example", "https://b.example"]
            .iter()
            .map(|s| Source::parse(s).unwrap())
            .collect()
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aktis-update-dl-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn downloads_checks_and_falls_back() {
        let dir = temp("fallback");
        // The manifest's source (b) serves the wrong bytes; a serves the right ones.
        let fake = Fake::default()
            .with("https://b.example/v0.3.0/aktis-macos-arm64.dmg", "evil")
            .with("https://a.example/v0.3.0/aktis-macos-arm64.dmg", "test");
        let mut seen = Vec::new();
        let path = download(
            &found(1),
            &mirrors(),
            "macos-arm64",
            &dir,
            &fake,
            &mut |done, total| seen.push((done, total)),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"test");
        assert!(!dir.join("aktis-macos-arm64.dmg.part").exists());
        assert_eq!(seen.last(), Some(&(4, 4)));
        let asked = fake.asked.lock().unwrap().clone();
        assert!(asked[0].starts_with("https://b.example"), "{asked:?}");

        // A second call uses the file already there.
        let none = Fake::default();
        download(
            &found(1),
            &mirrors(),
            "macos-arm64",
            &dir,
            &none,
            &mut |_, _| {},
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(none.asked.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn refuses_bad_bytes_and_unknown_kinds() {
        let dir = temp("bad");
        let fake = Fake::default()
            .with("https://a.example/v0.3.0/aktis-macos-arm64.dmg", "TEST")
            .with("https://b.example/v0.3.0/aktis-macos-arm64.dmg", "testtest");
        let err = download(
            &found(0),
            &mirrors(),
            "macos-arm64",
            &dir,
            &fake,
            &mut |_, _| {},
            &AtomicBool::new(false),
        )
        .unwrap_err();
        // a: wrong hash; b: too big for the manifest's size.
        assert!(matches!(err, Error::Network { .. }), "{err}");
        assert!(!dir.join("aktis-macos-arm64.dmg").exists());
        assert!(!dir.join("aktis-macos-arm64.dmg.part").exists());

        let err = download(
            &found(0),
            &mirrors(),
            "linux-x64",
            &dir,
            &fake,
            &mut |_, _| {},
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert!(matches!(err, Error::Manifest(_)), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_wrong_hash_is_a_mismatch() {
        let dir = temp("hash");
        std::fs::create_dir_all(&dir).unwrap();
        let fake = Fake::default().with("https://a.example/v0.3.0/aktis-macos-arm64.dmg", "TEST");
        let err = fetch_checked(
            "https://a.example/v0.3.0/aktis-macos-arm64.dmg",
            &manifest("0.3.0").assets["macos-arm64"],
            &dir.join("x.part"),
            &fake,
            &mut |_, _| {},
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert!(
            matches!(err, Error::Mismatch { what: "sha256", .. }),
            "{err}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancelling_stops() {
        let dir = temp("cancel");
        let fake = Fake::default().with("https://a.example/v0.3.0/aktis-macos-arm64.dmg", "test");
        let err = download(
            &found(0),
            &mirrors(),
            "macos-arm64",
            &dir,
            &fake,
            &mut |_, _| {},
            &AtomicBool::new(true),
        )
        .unwrap_err();
        assert!(matches!(err, Error::Cancelled), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
