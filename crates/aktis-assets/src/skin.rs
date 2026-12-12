//! Player skins for heads (M16 task 4): the `textures` property of a profile, the game's
//! default skins and the set of downloaded skins the app hands to meshing.
//!
//! Aktis itself never downloads anything here: the app fills a [`Skins`] (from its cache,
//! and from the network only when the user turns that on) and meshing reads it.

use std::collections::HashMap;

use base64::Engine;
use serde_json::Value;

use crate::texture::RgbaImage;
use crate::{AssetError, ResourceLocation};

/// The only host skins are fetched from (as the game allows); other URLs are ignored.
pub const SKIN_HOST: &str = "textures.minecraft.net";

/// The 18 default skins, in the game's order: a UUID picks one by its hash (see
/// [`default_skin`]). Heads only show the head, which is the same for slim and wide.
pub const DEFAULT_SKINS: [&str; 18] = [
    "minecraft:entity/player/slim/alex",
    "minecraft:entity/player/slim/ari",
    "minecraft:entity/player/slim/efe",
    "minecraft:entity/player/slim/kai",
    "minecraft:entity/player/slim/makena",
    "minecraft:entity/player/slim/noor",
    "minecraft:entity/player/slim/steve",
    "minecraft:entity/player/slim/sunny",
    "minecraft:entity/player/slim/zuri",
    "minecraft:entity/player/wide/alex",
    "minecraft:entity/player/wide/ari",
    "minecraft:entity/player/wide/efe",
    "minecraft:entity/player/wide/kai",
    "minecraft:entity/player/wide/makena",
    "minecraft:entity/player/wide/noor",
    "minecraft:entity/player/wide/steve",
    "minecraft:entity/player/wide/sunny",
    "minecraft:entity/player/wide/zuri",
];

/// The skin a head without a usable texture shows: picked from [`DEFAULT_SKINS`] by the
/// UUID's hash (Java's `UUID.hashCode`, floor-modulo 18), or wide Steve without a UUID.
pub fn default_skin(id: Option<u128>) -> &'static str {
    let Some(id) = id else {
        return DEFAULT_SKINS[15];
    };
    let hilo = ((id >> 64) as u64) ^ (id as u64);
    let hash = ((hilo >> 32) as u32 ^ hilo as u32) as i32;
    DEFAULT_SKINS[hash.rem_euclid(DEFAULT_SKINS.len() as i32) as usize]
}

/// A skin named by a profile's `textures` property.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkinTexture {
    /// The skin's URL, always `https://textures.minecraft.net/texture/<hash>`.
    pub url: String,
    /// The texture's hash: the last part of the URL, letters and digits only; the cache
    /// file's name.
    pub hash: String,
    /// The slim (3 px arms) model; heads look the same either way.
    pub slim: bool,
}

/// Decodes a `textures` property (base64 JSON `{"textures": {"SKIN": {"url", "metadata":
/// {"model"}}}}`), as player heads and custom heads carry it. `None` if it isn't valid or
/// the URL isn't on [`SKIN_HOST`].
pub fn decode_textures(value: &str) -> Option<SkinTexture> {
    let engine = base64::engine::general_purpose::STANDARD;
    let bytes = engine
        .decode(value.trim())
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(value.trim()))
        .ok()?;
    let json: Value = serde_json::from_slice(&bytes).ok()?;
    let skin = json.get("textures")?.get("SKIN")?;
    let url = skin.get("url")?.as_str()?;
    let hash = skin_hash(url)?;
    let slim = skin
        .get("metadata")
        .and_then(|m| m.get("model"))
        .and_then(Value::as_str)
        == Some("slim");
    Some(SkinTexture {
        url: format!("https://{SKIN_HOST}/texture/{hash}"),
        hash: hash.to_owned(),
        slim,
    })
}

/// The hash of a skin URL on [`SKIN_HOST`] (`http` or `https`, path `/texture/<hash>`).
fn skin_hash(url: &str) -> Option<&str> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let hash = rest.strip_prefix(SKIN_HOST)?.strip_prefix("/texture/")?;
    (!hash.is_empty() && hash.len() <= 128 && hash.chars().all(|c| c.is_ascii_alphanumeric()))
        .then_some(hash)
}

/// Who a skin was looked up for, when the head's profile has no `textures` of its own.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SkinOwner {
    /// A player UUID.
    Id(u128),
    /// A player name, lowercase.
    Name(String),
}

impl SkinOwner {
    /// The owner for player name `name` (names compare without case).
    pub fn name(name: &str) -> Self {
        Self::Name(name.to_lowercase())
    }
}

/// Skins the app has: images by texture hash, and the textures looked up for profiles
/// without their own. Empty means every player head shows a default skin.
#[derive(Debug, Clone, Default)]
pub struct Skins {
    images: HashMap<String, RgbaImage>,
    owners: HashMap<SkinOwner, SkinTexture>,
    /// Keys of the props' skin files (M17 task 4), loaded whether or not an entity uses them.
    props: std::collections::BTreeSet<String>,
}

impl Skins {
    /// No skins.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds the image of the skin with texture hash `hash`.
    pub fn insert_image(&mut self, hash: &str, image: RgbaImage) {
        self.images.insert(hash.to_owned(), image);
    }

    /// Adds a prop's skin file (M17 task 4) under `key` (the app uses its project path). The
    /// meshing assets load every prop skin, so props can wear it without new assets.
    pub fn insert_prop_skin(&mut self, key: &str, image: RgbaImage) {
        self.props.insert(key.to_owned());
        self.insert_image(key, image);
    }

    /// The keys of the prop skins.
    pub fn prop_skins(&self) -> impl Iterator<Item = &str> {
        self.props.iter().map(String::as_str)
    }

    /// Records the skin looked up for `owner`.
    pub fn insert_owner(&mut self, owner: SkinOwner, texture: SkinTexture) {
        self.owners.insert(owner, texture);
    }

    /// The image of the skin with texture hash `hash`.
    pub fn image(&self, hash: &str) -> Option<&RgbaImage> {
        self.images.get(hash)
    }

    /// The skin looked up for `owner`.
    pub fn owner(&self, owner: &SkinOwner) -> Option<&SkinTexture> {
        self.owners.get(owner)
    }

    /// How many skin images there are.
    pub fn len(&self) -> usize {
        self.images.len()
    }

    /// Whether there are no skin images.
    pub fn is_empty(&self) -> bool {
        self.images.is_empty()
    }
}

/// Decodes a skin PNG (as downloaded or cached). Skins are 64×64, or 64×32 in the old
/// layout; other sizes are kept (high-resolution skins) as long as they are 2:1 or square.
pub fn decode_skin(png: &[u8]) -> Result<RgbaImage, AssetError> {
    let loc = ResourceLocation::parse("aktis:skin").expect("valid");
    let decoded = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .map_err(|e| AssetError::Image(loc.to_string(), e))?
        .into_rgba8();
    let (width, height) = decoded.dimensions();
    if width < 64 || !(height == width || height * 2 == width) {
        return Err(AssetError::InvalidAsset {
            name: "skin".into(),
            reason: format!("{width}×{height} is not a skin"),
        });
    }
    Ok(RgbaImage {
        width,
        height,
        rgba: decoded.into_raw(),
    })
}

/// Whether a skin is laid out for the slim (3 px) arms: the column right of a slim right
/// arm's back (texels x 54–55, y 20–31, scaled to the skin's width) is see-through. Only
/// 64×64-style skins can be slim; a guess for skin files without a profile (M17).
pub fn skin_is_slim(img: &RgbaImage) -> bool {
    if img.height != img.width || img.width < 64 {
        return false;
    }
    let k = i64::from(img.width / 64);
    (54 * k..56 * k).all(|x| (20 * k..32 * k).all(|y| img.pixel(x, y)[3] == 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(json: &str) -> String {
        base64::engine::general_purpose::STANDARD.encode(json)
    }

    #[test]
    fn textures_decode_and_only_trust_the_skin_host() {
        let v = encode(
            r#"{"timestamp":1,"textures":{"SKIN":{"url":"http://textures.minecraft.net/texture/ab12","metadata":{"model":"slim"}}}}"#,
        );
        let t = decode_textures(&v).unwrap();
        assert_eq!(t.url, "https://textures.minecraft.net/texture/ab12");
        assert_eq!(t.hash, "ab12");
        assert!(t.slim);
        // A custom head: only the skin URL.
        let custom =
            encode(r#"{"textures":{"SKIN":{"url":"https://textures.minecraft.net/texture/ff"}}}"#);
        assert!(!decode_textures(&custom).unwrap().slim);
        for bad in [
            encode(r#"{"textures":{"SKIN":{"url":"https://example.com/texture/ab"}}}"#),
            encode(
                r#"{"textures":{"SKIN":{"url":"https://textures.minecraft.net/texture/../x"}}}"#,
            ),
            encode(r#"{"textures":{}}"#),
            "not base64!".to_owned(),
        ] {
            assert_eq!(decode_textures(&bad), None, "{bad}");
        }
    }

    #[test]
    fn default_skins_follow_the_uuid_hash() {
        assert_eq!(default_skin(None), "minecraft:entity/player/wide/steve");
        // hilo = 0 → hash 0 → the first skin.
        assert_eq!(default_skin(Some(0)), DEFAULT_SKINS[0]);
        // most = 0, least = 5: hilo 5, hash 5.
        assert_eq!(default_skin(Some(5)), DEFAULT_SKINS[5]);
        // A negative hash wraps (floor modulo): hash −1 → 17.
        assert_eq!(default_skin(Some(0xFFFF_FFFF)), DEFAULT_SKINS[17]);
        // Both halves of the UUID count.
        assert_eq!(default_skin(Some(3u128 << 64)), DEFAULT_SKINS[3]);
    }

    #[test]
    fn slim_skins_are_guessed_from_the_arm_column() {
        let mut wide = RgbaImage::new(64, 64);
        for y in 0..64 {
            for x in 0..64 {
                wide.set(x, y, [10, 20, 30, 255]);
            }
        }
        assert!(!skin_is_slim(&wide));
        let mut slim = wide.clone();
        for y in 20..32 {
            for x in 54..56 {
                slim.set(x, y, [0; 4]);
            }
        }
        assert!(skin_is_slim(&slim));
        assert!(!skin_is_slim(&RgbaImage::new(64, 32)));
    }

    #[test]
    fn skin_images_are_checked() {
        let png = |w: u32, h: u32| {
            let mut out = Vec::new();
            image::RgbaImage::new(w, h)
                .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
                .unwrap();
            out
        };
        assert_eq!(decode_skin(&png(64, 64)).unwrap().height, 64);
        assert_eq!(decode_skin(&png(64, 32)).unwrap().height, 32);
        assert!(decode_skin(&png(64, 48)).is_err());
        assert!(decode_skin(b"nope").is_err());
    }
}
