//! The update manifest, `aktis-update.json`, and its minisign signature.

use std::collections::BTreeMap;

use minisign_verify::{PublicKey, Signature};
use serde::{Deserialize, Serialize};

use crate::Error;

/// The manifest's file name, next to the packages in a release.
pub const MANIFEST_FILE: &str = "aktis-update.json";
/// The signature's file name.
pub const SIGNATURE_FILE: &str = "aktis-update.json.minisig";
/// The manifest format this build reads.
const SCHEMA: u32 = 1;
/// The largest manifest read.
pub(crate) const MAX_MANIFEST_BYTES: u64 = 256 * 1024;

/// Which releases an install follows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    /// Releases only (tags without `-`).
    #[default]
    Stable,
    /// Pre-releases too: whichever version is newest.
    Beta,
}

impl Channel {
    /// The channel a running version belongs to: Beta for a pre-release, else Stable.
    pub fn of(version: &semver::Version) -> Self {
        if version.pre.is_empty() {
            Self::Stable
        } else {
            Self::Beta
        }
    }

    /// Its name in mirror paths (`stable`, `beta`).
    pub fn name(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Beta => "beta",
        }
    }
}

/// One package of a release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    /// The file name, as attached to the release (a plain name, no folders).
    pub file: String,
    /// Its size in bytes.
    pub size: u64,
    /// Its SHA-256, lowercase hex.
    pub sha256: String,
}

/// What a release offers: written by `scripts/update-manifest.sh`, signed by the release
/// workflow. The format is in `docs/subsystems/updates.md` → "Manifest".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// The format; this build reads 1.
    pub schema: u32,
    /// The release's version (`0.3.0`, `0.3.0-beta.1`).
    pub version: String,
    /// Release date, `YYYY-MM-DD`.
    #[serde(default)]
    pub date: String,
    /// The release notes (Markdown, from `CHANGELOG.md`).
    #[serde(default)]
    pub notes: String,
    /// The release's web page, for installs that can't update themselves.
    #[serde(default)]
    pub page: String,
    /// Packages by kind: `macos-arm64`, `macos-x64`, `windows-x64-setup`,
    /// `windows-x64-portable`.
    pub assets: BTreeMap<String, Asset>,
}

impl Manifest {
    /// The manifest in `json`, once `signature` (a `.minisig` file's text) matches one of
    /// `keys`.
    pub fn verified(json: &[u8], signature: &[u8], keys: &[PublicKey]) -> Result<Self, Error> {
        if keys.is_empty() {
            return Err(Error::NoKeys);
        }
        let text = std::str::from_utf8(signature).map_err(|e| Error::Signature(e.to_string()))?;
        let signature = Signature::decode(text).map_err(|e| Error::Signature(e.to_string()))?;
        // `allow_legacy`: minisign's default pre-hashed signatures and plain Ed25519 ones
        // are equally sound; the tests sign plain ones.
        let mut last = String::new();
        if !keys.iter().any(|k| match k.verify(json, &signature, true) {
            Ok(()) => true,
            Err(e) => {
                last = e.to_string();
                false
            }
        }) {
            return Err(Error::Signature(last));
        }
        Self::parse(json)
    }

    /// Parses and checks `json` (no signature check).
    fn parse(json: &[u8]) -> Result<Self, Error> {
        let manifest: Self =
            serde_json::from_slice(json).map_err(|e| Error::Manifest(e.to_string()))?;
        if manifest.schema != SCHEMA {
            return Err(Error::Manifest(format!(
                "schema {} (this build reads {SCHEMA})",
                manifest.schema
            )));
        }
        manifest.semver()?;
        for asset in manifest.assets.values() {
            if !plain_file_name(&asset.file) {
                return Err(Error::Manifest(format!("bad file name {:?}", asset.file)));
            }
            if asset.sha256.len() != 64 || !asset.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(Error::Manifest(format!("bad sha256 for {}", asset.file)));
            }
        }
        Ok(manifest)
    }

    /// The version, parsed.
    pub fn semver(&self) -> Result<semver::Version, Error> {
        semver::Version::parse(&self.version)
            .map_err(|e| Error::Manifest(format!("version {:?}: {e}", self.version)))
    }

    /// Whether `channel` may install it: Stable takes releases only.
    pub fn fits(&self, channel: Channel) -> bool {
        channel == Channel::Beta || self.semver().is_ok_and(|v| v.pre.is_empty())
    }
}

/// `name` is one path component: no separators, no `..`, nothing hidden.
pub(crate) fn plain_file_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+'))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::keys::tests::{sign, test_key};

    pub(crate) const SHA: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

    pub(crate) fn manifest(version: &str) -> Manifest {
        let asset = |file: &str| Asset {
            file: file.to_owned(),
            size: 4,
            sha256: SHA.to_owned(),
        };
        Manifest {
            schema: 1,
            version: version.to_owned(),
            date: "2026-12-20".to_owned(),
            notes: "- New things".to_owned(),
            page: String::new(),
            assets: [
                ("macos-arm64".to_owned(), asset("aktis-macos-arm64.dmg")),
                (
                    "windows-x64-setup".to_owned(),
                    asset("aktis-windows-x64-setup.exe"),
                ),
            ]
            .into(),
        }
    }

    #[test]
    fn a_signed_manifest_verifies_and_parses() {
        let json = serde_json::to_vec(&manifest("0.3.0")).unwrap();
        let m = Manifest::verified(&json, sign(&json).as_bytes(), &[test_key()]).unwrap();
        assert_eq!(m.version, "0.3.0");
        assert_eq!(m.assets["macos-arm64"].size, 4);
    }

    #[test]
    fn a_changed_manifest_fails() {
        let json = serde_json::to_vec(&manifest("0.3.0")).unwrap();
        let signature = sign(&json);
        let forged = serde_json::to_vec(&manifest("9.0.0")).unwrap();
        let err = Manifest::verified(&forged, signature.as_bytes(), &[test_key()]).unwrap_err();
        assert!(matches!(err, Error::Signature(_)), "{err}");
        assert!(matches!(
            Manifest::verified(&json, b"not a signature", &[test_key()]),
            Err(Error::Signature(_))
        ));
        assert!(matches!(
            Manifest::verified(&json, signature.as_bytes(), &[]),
            Err(Error::NoKeys)
        ));
    }

    #[test]
    fn bad_contents_are_refused_even_when_signed() {
        let mut m = manifest("0.3.0");
        m.assets.get_mut("macos-arm64").unwrap().file = "../evil.dmg".to_owned();
        let json = serde_json::to_vec(&m).unwrap();
        let err = Manifest::verified(&json, sign(&json).as_bytes(), &[test_key()]).unwrap_err();
        assert!(matches!(err, Error::Manifest(_)), "{err}");

        let mut m = manifest("0.3.0");
        m.schema = 2;
        let json = serde_json::to_vec(&m).unwrap();
        assert!(Manifest::verified(&json, sign(&json).as_bytes(), &[test_key()]).is_err());

        let json = serde_json::to_vec(&manifest("three")).unwrap();
        assert!(Manifest::verified(&json, sign(&json).as_bytes(), &[test_key()]).is_err());
    }

    /// The format `scripts/update-manifest.sh` writes (documented in
    /// `docs/subsystems/updates.md` → "Manifest").
    #[test]
    fn reads_the_scripts_format() {
        let json = r#"{
          "schema": 1,
          "version": "0.3.0",
          "date": "2026-12-20",
          "notes": "- New\n",
          "page": "https://github.com/TriBinary/aktis/releases/tag/v0.3.0",
          "assets": {
            "macos-arm64": {
              "file": "aktis-0.3.0-macos-arm64.dmg",
              "size": 4,
              "sha256": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"
            }
          }
        }"#;
        let m = Manifest::parse(json.as_bytes()).unwrap();
        assert_eq!(m.assets["macos-arm64"].file, "aktis-0.3.0-macos-arm64.dmg");
        assert_eq!(m.notes, "- New\n");
    }

    #[test]
    fn channels() {
        assert!(manifest("0.3.0").fits(Channel::Stable));
        assert!(!manifest("0.3.0-beta.1").fits(Channel::Stable));
        assert!(manifest("0.3.0-beta.1").fits(Channel::Beta));
        let v = |s| semver::Version::parse(s).unwrap();
        assert_eq!(Channel::of(&v("0.2.0")), Channel::Stable);
        assert_eq!(Channel::of(&v("0.3.0-beta.1")), Channel::Beta);
    }

    #[test]
    fn file_names() {
        assert!(plain_file_name("aktis-0.3.0-macos-arm64.dmg"));
        for bad in ["", ".hidden", "a/b", "a\\b", "..", "a b"] {
            assert!(!plain_file_name(bad), "{bad}");
        }
    }
}
