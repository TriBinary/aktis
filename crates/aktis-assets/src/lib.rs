//! Minecraft asset loading for Aktis.
//!
//! Responsibilities (see `docs/subsystems/assets.md`):
//! - Find Minecraft installations (vanilla launcher, Prism Launcher) and their saves/packs.
//! - Read vanilla assets from the user's own Minecraft client jar (never bundled).
//! - Stack resource packs on top, in priority order.
//! - Resolve blockstates → block models → baked quads with texture references.
//! - Load PBR maps following the LabPBR convention (`_n` normal, `_s` specular).

pub mod install;
mod location;
mod source;

pub use install::{GameInstance, LauncherKind, PackEntry, SaveEntry};
pub use location::{ResourceLocation, ResourceLocationError};
pub use source::{AssetSource, AssetStack};

/// Errors produced while loading assets.
#[derive(Debug, thiserror::Error)]
pub enum AssetError {
    /// The requested asset does not exist in any source of the stack.
    #[error("asset not found: {0}")]
    NotFound(ResourceLocation),
    /// The folder is not a recognised Minecraft installation.
    #[error("not a Minecraft installation: {0}")]
    NotAnInstall(std::path::PathBuf),
    /// A JSON file could not be parsed.
    #[error("invalid JSON in {0}: {1}")]
    Json(std::path::PathBuf, #[source] serde_json::Error),
    /// Filesystem error.
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// The feature is part of the roadmap but not implemented yet.
    #[error("not implemented yet: {0}")]
    NotImplemented(&'static str),
}
