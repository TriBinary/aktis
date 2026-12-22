//! Where manifests and packages come from: GitHub Releases, or a mirror with a fixed layout.
//!
//! Sources are tried in order. None of them is trusted: the manifest is signed, and each
//! package is checked against the size and SHA-256 the manifest gives.

use serde::Deserialize;

use crate::manifest::{MANIFEST_FILE, MAX_MANIFEST_BYTES, SIGNATURE_FILE};
use crate::{Channel, Error, Fetch};

/// The sources a build asks, in order (the same syntax as [`SOURCES_ENV`]).
pub const DEFAULT_SOURCES: &[&str] = &["github:TriBinary/aktis"];

/// An environment variable that replaces [`DEFAULT_SOURCES`]: comma-separated sources, for
/// testing a mirror or a fork.
pub const SOURCES_ENV: &str = "AKTIS_UPDATE_SOURCES";

/// The largest GitHub API answer read.
const MAX_API_BYTES: u64 = 4 << 20;

/// One place updates come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// A repository's GitHub Releases (`github:owner/name`).
    GitHub {
        /// `owner/name`.
        repo: String,
    },
    /// A mirror (`https://…`): `<base>/<channel>/aktis-update.json` with its `.minisig`,
    /// and the packages in `<base>/v<version>/`.
    Mirror {
        /// The base URL, without a trailing `/`.
        base: String,
    },
}

impl Source {
    /// Reads `github:owner/name` or a mirror's `https://` base URL (`http://` only for
    /// `localhost` and `127.0.0.1`, for testing).
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if let Some(repo) = text.strip_prefix("github:") {
            let ok = repo.split('/').count() == 2
                && repo.split('/').all(|p| {
                    !p.is_empty()
                        && p.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
                });
            return ok.then(|| Self::GitHub {
                repo: repo.to_owned(),
            });
        }
        let local = ["http://localhost", "http://127.0.0.1"]
            .iter()
            .any(|p| text.starts_with(p));
        (text.starts_with("https://") || local).then(|| Self::Mirror {
            base: text.trim_end_matches('/').to_owned(),
        })
    }

    /// The sources to ask: [`SOURCES_ENV`] when set, else [`DEFAULT_SOURCES`]. Entries that
    /// don't parse are logged and left out.
    pub fn list() -> Vec<Self> {
        let env = std::env::var(SOURCES_ENV).ok();
        let texts: Vec<&str> = match &env {
            Some(list) => list.split(',').filter(|s| !s.trim().is_empty()).collect(),
            None => DEFAULT_SOURCES.to_vec(),
        };
        texts
            .into_iter()
            .filter_map(|t| {
                let source = Self::parse(t);
                if source.is_none() {
                    log::warn!("update source {t:?} isn't github:owner/name or an https URL");
                }
                source
            })
            .collect()
    }

    /// A short name for logs.
    pub fn label(&self) -> String {
        match self {
            Self::GitHub { repo } => format!("github:{repo}"),
            Self::Mirror { base } => base.clone(),
        }
    }

    /// The URL of the package `file` of `version`.
    pub fn asset_url(&self, version: &str, file: &str) -> String {
        match self {
            Self::GitHub { repo } => {
                format!("https://github.com/{repo}/releases/download/v{version}/{file}")
            }
            Self::Mirror { base } => format!("{base}/v{version}/{file}"),
        }
    }

    /// The newest manifest for `channel` and its signature, unverified.
    pub(crate) fn manifest(
        &self,
        channel: Channel,
        fetch: &dyn Fetch,
    ) -> Result<(Vec<u8>, Vec<u8>), Error> {
        let dir = match (self, channel) {
            (Self::GitHub { repo }, Channel::Stable) => {
                // GitHub's "latest" is the newest release that isn't a pre-release.
                format!("https://github.com/{repo}/releases/latest/download")
            }
            (Self::GitHub { repo }, Channel::Beta) => {
                let tag = newest_tag(repo, fetch)?;
                format!("https://github.com/{repo}/releases/download/{tag}")
            }
            (Self::Mirror { base }, channel) => format!("{base}/{}", channel.name()),
        };
        let get = |file: &str| {
            let url = format!("{dir}/{file}");
            fetch
                .get(&url, MAX_MANIFEST_BYTES)
                .map_err(|message| Error::Network { url, message })
        };
        Ok((get(MANIFEST_FILE)?, get(SIGNATURE_FILE)?))
    }
}

/// A release as the GitHub API lists it (only what's read).
#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

#[derive(Deserialize)]
struct ReleaseAsset {
    name: String,
}

/// The tag of `repo`'s newest release with a manifest, pre-releases included.
fn newest_tag(repo: &str, fetch: &dyn Fetch) -> Result<String, Error> {
    let url = format!("https://api.github.com/repos/{repo}/releases?per_page=20");
    let body = fetch
        .get(&url, MAX_API_BYTES)
        .map_err(|message| Error::Network {
            url: url.clone(),
            message,
        })?;
    let releases: Vec<Release> = serde_json::from_slice(&body).map_err(|e| Error::Network {
        url: url.clone(),
        message: e.to_string(),
    })?;
    releases
        .into_iter()
        .filter(|r| !r.draft && r.assets.iter().any(|a| a.name == MANIFEST_FILE))
        .filter_map(|r| {
            let version = semver::Version::parse(r.tag_name.strip_prefix('v')?).ok()?;
            Some((version, r.tag_name))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, tag)| tag)
        .ok_or_else(|| Error::Network {
            url,
            message: "no release has an update manifest".to_owned(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fetch::tests::Fake;

    #[test]
    fn parses_sources() {
        assert_eq!(
            Source::parse("github:TriBinary/aktis"),
            Some(Source::GitHub {
                repo: "TriBinary/aktis".to_owned()
            })
        );
        assert_eq!(
            Source::parse(" https://mirror.example/aktis/ "),
            Some(Source::Mirror {
                base: "https://mirror.example/aktis".to_owned()
            })
        );
        assert!(Source::parse("http://127.0.0.1:8000").is_some());
        for bad in [
            "github:",
            "github:a",
            "github:a/b/c",
            "github:a/b?x",
            "http://mirror.example",
            "ftp://x",
        ] {
            assert_eq!(Source::parse(bad), None, "{bad}");
        }
        for text in DEFAULT_SOURCES {
            assert!(Source::parse(text).is_some(), "{text}");
        }
    }

    #[test]
    fn urls() {
        let gh = Source::parse("github:o/r").unwrap();
        assert_eq!(
            gh.asset_url("0.3.0", "a.dmg"),
            "https://github.com/o/r/releases/download/v0.3.0/a.dmg"
        );
        let mirror = Source::parse("https://m.example/aktis").unwrap();
        assert_eq!(
            mirror.asset_url("0.3.0", "a.dmg"),
            "https://m.example/aktis/v0.3.0/a.dmg"
        );
        let fake = Fake::default()
            .with("https://m.example/aktis/beta/aktis-update.json", "{}")
            .with(
                "https://m.example/aktis/beta/aktis-update.json.minisig",
                "sig",
            );
        let (json, sig) = mirror.manifest(Channel::Beta, &fake).unwrap();
        assert_eq!((json.as_slice(), sig.as_slice()), (&b"{}"[..], &b"sig"[..]));
        assert!(mirror.manifest(Channel::Stable, &fake).is_err());
    }

    #[test]
    fn beta_on_github_takes_the_newest_tag_with_a_manifest() {
        let api = r#"[
            {"tag_name": "v0.4.0-beta.1", "draft": true,
             "assets": [{"name": "aktis-update.json"}]},
            {"tag_name": "v0.3.0", "assets": [{"name": "aktis-update.json"}]},
            {"tag_name": "v0.3.1-beta.2", "prerelease": true,
             "assets": [{"name": "aktis-update.json"}]},
            {"tag_name": "v0.5.0", "assets": []},
            {"tag_name": "nightly", "assets": [{"name": "aktis-update.json"}]}
        ]"#;
        let fake =
            Fake::default().with("https://api.github.com/repos/o/r/releases?per_page=20", api);
        assert_eq!(newest_tag("o/r", &fake).unwrap(), "v0.3.1-beta.2");
        assert!(newest_tag("o/other", &fake).is_err());
    }
}
