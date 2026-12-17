//! App updates for Aktis (ADR 0057): finding a newer release, downloading it and installing
//! it in place.
//!
//! Trust comes from a **signature, not from the server**: every release carries a manifest,
//! `aktis-update.json`, signed with the project's minisign key ([`keys::PUBLIC_KEYS`]). The
//! manifest names each package's file, size and SHA-256. So a package may come from any
//! [`Source`]: GitHub today, mirrors later, and a mirror can't change what is installed or
//! offer an older version.
//!
//! | Step | Function |
//! |---|---|
//! | Find a newer version | [`check`] |
//! | Download its package for this install | [`download`] |
//! | Unpack it next to the app | [`Install::prepare`] |
//! | Hand over when the app quits | [`Prepared::launch`] |
//! | Swap the folders (the new binary, `--finish-update`) | [`finish_from_args`] |
//! | Clean up on the next start | [`cleanup`] |
//!
//! The crate does no UI and keeps no settings; `aktis-app` decides when to check and asks
//! the user. See `docs/subsystems/updates.md`.

mod check;
mod download;
mod fetch;
mod install;
pub mod keys;
mod manifest;
mod source;

pub use check::{Found, check};
pub use download::download;
pub use fetch::{Fetch, Http};
pub use install::{FINISH_FLAG, Install, Prepared, STAGING_DIR, cleanup, finish, finish_from_args};
pub use manifest::{Asset, Channel, MANIFEST_FILE, Manifest, SIGNATURE_FILE};
pub use source::{DEFAULT_SOURCES, SOURCES_ENV, Source};

/// What can go wrong while updating.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The build has no public key, so nothing can be verified.
    #[error("this build has no update key")]
    NoKeys,
    /// A request failed.
    #[error("{url}: {message}")]
    Network {
        /// What was fetched.
        url: String,
        /// Why it failed.
        message: String,
    },
    /// The manifest's signature is missing, malformed or doesn't match any key.
    #[error("the update manifest's signature is not valid: {0}")]
    Signature(String),
    /// The manifest doesn't parse or breaks a rule.
    #[error("the update manifest is not valid: {0}")]
    Manifest(String),
    /// A download's size or SHA-256 differs from the manifest's.
    #[error("{file} doesn't match the manifest ({what})")]
    Mismatch {
        /// The package.
        file: String,
        /// `size` or `sha256`.
        what: &'static str,
    },
    /// No source answered.
    #[error("no update source answered: {0}")]
    NoSource(String),
    /// The download was cancelled.
    #[error("cancelled")]
    Cancelled,
    /// A file operation failed.
    #[error("{what}: {source}")]
    Io {
        /// What was being done.
        what: String,
        /// The error.
        source: std::io::Error,
    },
    /// A tool the install uses (`hdiutil`, `ditto`) failed.
    #[error("{0}")]
    Install(String),
}

impl Error {
    /// An [`Error::Io`] for `what`.
    pub(crate) fn io(what: impl Into<String>) -> impl FnOnce(std::io::Error) -> Self {
        let what = what.into();
        move |source| Self::Io { what, source }
    }
}

/// The version of the running app.
pub fn current_version() -> semver::Version {
    semver::Version::parse(env!("CARGO_PKG_VERSION")).expect("the crate version is semver")
}
