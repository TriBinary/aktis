//! Minecraft asset loading for Aktis.
//!
//! Responsibilities (see `docs/subsystems/assets.md`):
//! - Find Minecraft installations (vanilla launcher, Prism Launcher) and their saves/packs.
//! - Read vanilla assets from the user's own Minecraft client jar (never bundled).
//! - Stack resource packs on top, in priority order.
//! - Resolve blockstates → block models → baked quads with texture references.
//! - Resolve item definitions → item models (extruded sprites) with display transforms.
//! - Read painting variants from the jar's data registry.
//! - Biome colours: colormaps and the biome files of the jar and a save's datapacks.
//! - Load PBR maps following the LabPBR convention (`_n` normal, `_s` specular).
//! - Read the moon's phase textures and the cloud map for the sky.
//! - Read block tags from the jar and a save's datapacks (material overrides).
//! - Fonts, dye colours and banner patterns for block entities (sign text, banners).

mod animation;
mod banner;
mod biome;
mod blockstate;
mod celestial;
mod components;
mod dye;
mod equipment;
mod font;
pub mod install;
mod item;
mod location;
mod model;
mod pack;
mod painting;
mod pbr;
mod skin;
mod source;
mod tags;
mod texture;

pub use animation::{FrameState, TICKS_PER_SECOND, TextureAnimations, TextureMap, tick_at};
pub use banner::{
    BANNER_BASE, BASE_PATTERN, banner_base, banner_pattern_texture, compose_banner,
    shield_pattern_texture,
};
pub use biome::{BiomeColors, BiomeInfo, BiomeTints, Colormap, DEFAULT_WATER, GrassModifier, Rgb};
pub use blockstate::{
    BlockStateDef, Condition, ModelRef, MultipartCase, PropTest, Properties, Selected,
    WeightedModels, position_seed,
};
pub use celestial::{CLOUDS_TEXTURE, CloudMap, MOON_PHASE_FILES, MoonPhases};
pub use components::{CustomModelData, ItemComponents};
pub use dye::DyeColor;
pub use equipment::{ArmorSlot, EquipmentAsset, EquipmentLayer, armor_asset};
pub use font::{Font, Glyph, GlyphBitmap};
pub use install::{GameInstance, LauncherKind, PackEntry, SaveEntry};
pub use item::{
    DisplayContext, DisplayTransforms, ItemDefinition, ItemModel, ItemModelRef, ItemSelection,
    ItemTint, ItemTransform, SpecialModel, SpecialRef, TintSource,
};
pub use location::{ResourceLocation, ResourceLocationError};
pub use model::{
    BakedItemModel, BakedModel, BakedQuad, Direction, Element, ElementRotation, Face, ModelBaker,
    ResolvedModel, TextureValue, bake,
};
pub use pack::{Compatibility, FormatRange, PackFormat};
pub use painting::PaintingVariant;
pub use pbr::{
    DEFAULT_NORMAL, DEFAULT_SPECULAR, LabPbrNormal, LabPbrSpecular, Metal, Reflectance,
    decode_normal, decode_specular,
};
pub use skin::{
    DEFAULT_SKINS, SKIN_HOST, SkinOwner, SkinTexture, Skins, decode_skin, decode_textures,
    default_skin, skin_is_slim,
};
pub use source::{AssetSource, AssetStack, Overlay, PackMeta, PackWarning, PackWarningKind};
pub use tags::BlockTags;
pub use texture::{
    AlphaKind, DEFAULT_MAX_TEXTURE_SIZE, MAX_TEXTURE_SIZE_CAP, MIN_TEXTURE_SIZE_CAP, MISSING_LAYER,
    PackedImage, RgbaImage, TextureArray, clamp_texture_size_cap, read_image, referenced_textures,
    texture_array_bytes,
};

/// Errors produced while loading assets.
#[derive(Debug, thiserror::Error)]
pub enum AssetError {
    /// The requested asset does not exist in any source of the stack.
    #[error("asset not found: {0}")]
    NotFound(ResourceLocation),
    /// No source in the stack has a file at this path.
    #[error("file not found in any asset source: {0}")]
    FileNotFound(String),
    /// The path is empty, absolute, or contains `\\`, `.` or `..` components.
    #[error("invalid asset path: {0:?}")]
    InvalidPath(String),
    /// A zip file (client jar or zipped pack) could not be read.
    #[error("cannot read zip {0}: {1}")]
    Zip(std::path::PathBuf, #[source] zip::result::ZipError),
    /// The folder is not a recognised Minecraft installation.
    #[error("not a Minecraft installation: {0}")]
    NotAnInstall(std::path::PathBuf),
    /// An asset parsed as JSON but breaks the format's rules.
    #[error("invalid asset {name}: {reason}")]
    InvalidAsset {
        /// Asset name or path.
        name: String,
        /// What is wrong.
        reason: String,
    },
    /// An image could not be decoded.
    #[error("cannot decode image {0}: {1}")]
    Image(String, #[source] image::ImageError),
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
