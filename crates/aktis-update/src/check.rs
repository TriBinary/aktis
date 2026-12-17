//! Asking the sources whether a newer version is out.

use minisign_verify::PublicKey;

use crate::{Channel, Error, Fetch, Manifest, Source};

/// A newer version: its verified manifest and the source that gave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The manifest, signature checked.
    pub manifest: Manifest,
    /// The index in the source list of the source that answered.
    pub source: usize,
}

/// The newest version on `channel` if it is newer than `current`.
///
/// Sources are asked in order; the first one with a validly signed manifest that fits the
/// channel answers. One that fails is logged and the next is asked. Only when every source
/// fails is the result an error (the last one's).
pub fn check(
    sources: &[Source],
    channel: Channel,
    current: &semver::Version,
    keys: &[PublicKey],
    fetch: &dyn Fetch,
) -> Result<Option<Found>, Error> {
    if keys.is_empty() {
        return Err(Error::NoKeys);
    }
    let mut last = Error::NoSource("no sources".to_owned());
    for (i, source) in sources.iter().enumerate() {
        let answer = source
            .manifest(channel, fetch)
            .and_then(|(json, signature)| {
                let manifest = Manifest::verified(&json, &signature, keys)?;
                if manifest.fits(channel) {
                    Ok(manifest)
                } else {
                    Err(Error::Manifest(format!(
                        "{} is a pre-release on the {} channel",
                        manifest.version,
                        channel.name()
                    )))
                }
            });
        match answer {
            Ok(manifest) => {
                let version = manifest.semver()?;
                log::info!(
                    "updates: {} offers {version} (running {current})",
                    source.label()
                );
                // An older manifest (a stale mirror, or a replayed one) is never offered.
                return Ok((version > *current).then_some(Found {
                    manifest,
                    source: i,
                }));
            }
            Err(e) => {
                log::warn!("updates: {}: {e}", source.label());
                last = e;
            }
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fetch::tests::Fake;
    use crate::keys::tests::{sign, test_key};
    use crate::manifest::tests::manifest;

    fn v(s: &str) -> semver::Version {
        semver::Version::parse(s).unwrap()
    }

    /// A fake mirror at `base` serving `version` on `channel`.
    fn serving(fake: Fake, base: &str, channel: &str, version: &str) -> Fake {
        let json = serde_json::to_vec(&manifest(version)).unwrap();
        let sig = sign(&json);
        fake.with(&format!("{base}/{channel}/aktis-update.json"), json)
            .with(&format!("{base}/{channel}/aktis-update.json.minisig"), sig)
    }

    fn mirrors() -> Vec<Source> {
        ["https://a.example", "https://b.example"]
            .iter()
            .map(|s| Source::parse(s).unwrap())
            .collect()
    }

    #[test]
    fn finds_a_newer_version() {
        let fake = serving(Fake::default(), "https://a.example", "stable", "0.3.0");
        let found = check(
            &mirrors(),
            Channel::Stable,
            &v("0.2.0"),
            &[test_key()],
            &fake,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            (found.manifest.version.as_str(), found.source),
            ("0.3.0", 0)
        );
    }

    #[test]
    fn same_or_older_is_no_update() {
        let fake = serving(Fake::default(), "https://a.example", "stable", "0.3.0");
        for current in ["0.3.0", "0.4.0"] {
            let found = check(
                &mirrors(),
                Channel::Stable,
                &v(current),
                &[test_key()],
                &fake,
            )
            .unwrap();
            assert_eq!(found, None, "{current}");
        }
        // A release is newer than its own pre-releases.
        let found = check(
            &mirrors(),
            Channel::Stable,
            &v("0.3.0-beta.2"),
            &[test_key()],
            &fake,
        )
        .unwrap();
        assert!(found.is_some());
    }

    #[test]
    fn a_failing_or_forged_source_falls_through_to_the_next() {
        let fake = serving(Fake::default(), "https://b.example", "beta", "0.3.0-beta.1")
            // `a` serves a manifest signed for different contents.
            .with(
                "https://a.example/beta/aktis-update.json",
                "{\"schema\": 1}",
            )
            .with(
                "https://a.example/beta/aktis-update.json.minisig",
                sign(b"something else"),
            );
        let found = check(&mirrors(), Channel::Beta, &v("0.2.0"), &[test_key()], &fake)
            .unwrap()
            .unwrap();
        assert_eq!(found.source, 1);
        assert_eq!(found.manifest.version, "0.3.0-beta.1");
    }

    #[test]
    fn errors_when_nothing_answers() {
        let err = check(
            &mirrors(),
            Channel::Stable,
            &v("0.2.0"),
            &[test_key()],
            &Fake::default(),
        )
        .unwrap_err();
        assert!(matches!(err, Error::Network { .. }), "{err}");
        assert!(matches!(
            check(
                &mirrors(),
                Channel::Stable,
                &v("0.2.0"),
                &[],
                &Fake::default()
            ),
            Err(Error::NoKeys)
        ));
    }

    #[test]
    fn stable_refuses_a_pre_release_manifest() {
        let fake = serving(
            Fake::default(),
            "https://a.example",
            "stable",
            "0.3.0-beta.1",
        );
        assert!(
            check(
                &mirrors(),
                Channel::Stable,
                &v("0.2.0"),
                &[test_key()],
                &fake
            )
            .is_err()
        );
    }
}
