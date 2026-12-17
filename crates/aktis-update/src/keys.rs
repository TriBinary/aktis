//! The minisign public keys update manifests must be signed with.
//!
//! The release workflow signs `aktis-update.json` with the secret key in the repository
//! secret `UPDATE_SIGNING_KEY`. The matching public key goes in [`PUBLIC_KEYS`]: the second
//! line of the `.pub` file `minisign -G` writes. To change keys, ship a release that lists
//! both, then sign with the new one (`docs/dev/ci-and-release.md` → "Update signing key").
//! A build with no key never offers an update.

use minisign_verify::PublicKey;

/// The keys a manifest may be signed with (base64 lines of minisign `.pub` files).
pub const PUBLIC_KEYS: &[&str] = &[];

/// [`PUBLIC_KEYS`], decoded; a key that doesn't decode is logged and left out.
pub fn public_keys() -> Vec<PublicKey> {
    PUBLIC_KEYS
        .iter()
        .filter_map(|k| {
            PublicKey::from_base64(k)
                .map_err(|e| log::error!("update key {k}: {e}"))
                .ok()
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use minisign_verify::PublicKey;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    /// The test key's id.
    const KEY_ID: [u8; 8] = *b"aktistst";

    fn pair() -> Ed25519KeyPair {
        Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap()
    }

    /// The tests' public key (never in [`super::PUBLIC_KEYS`]).
    pub(crate) fn test_key() -> PublicKey {
        let mut bin = b"Ed".to_vec();
        bin.extend_from_slice(&KEY_ID);
        bin.extend_from_slice(pair().public_key().as_ref());
        PublicKey::from_base64(&STANDARD.encode(bin)).unwrap()
    }

    /// A `.minisig` text for `data`, signed with the test key (plain Ed25519, as
    /// `minisign -S -l` writes).
    pub(crate) fn sign(data: &[u8]) -> String {
        let pair = pair();
        let signature = pair.sign(data);
        let mut line = b"Ed".to_vec();
        line.extend_from_slice(&KEY_ID);
        line.extend_from_slice(signature.as_ref());
        let comment = "timestamp:0\tfile:aktis-update.json";
        let global = pair.sign(&[signature.as_ref(), comment.as_bytes()].concat());
        format!(
            "untrusted comment: test\n{}\ntrusted comment: {comment}\n{}\n",
            STANDARD.encode(line),
            STANDARD.encode(global.as_ref())
        )
    }

    /// minisign's own published test vector: a default (pre-hashed) signature verifies too.
    #[test]
    fn prehashed_signatures_verify() {
        let key =
            PublicKey::from_base64("RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3")
                .unwrap();
        let signature = "untrusted comment: signature from minisign secret key
RUQf6LRCGA9i559r3g7V1qNyJDApGip8MfqcadIgT9CuhV3EMhHoN1mGTkUidF/z7SrlQgXdy8ofjb7bNJJylDOocrCo8KLzZwo=
trusted comment: timestamp:1633700835\tfile:test\tprehashed
wLMDjy9FLAuxZ3q4NlEvkgtyhrr0gtTu6KC4KBJdITbbOeAi1zBIYo0v4iTgt8jJpIidRJnp94ABQkJAgAooBQ==";
        let err = crate::Manifest::verified(b"test", signature.as_bytes(), &[key]).unwrap_err();
        // The signature holds; "test" just isn't a manifest.
        assert!(matches!(err, crate::Error::Manifest(_)), "{err}");
    }

    #[test]
    fn shipped_keys_decode() {
        assert_eq!(super::public_keys().len(), super::PUBLIC_KEYS.len());
    }
}
