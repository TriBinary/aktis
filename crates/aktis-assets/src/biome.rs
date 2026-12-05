//! Biome colours (M10 task 2): grass, foliage, dry foliage and water colours per biome.
//!
//! Biomes come from `data/<ns>/worldgen/biome/<path>.json` (id `<ns>:<path>`): the client
//! jar holds the vanilla ones, and a save's datapacks (`<save>/datapacks/*`, zip or folder)
//! add or replace them. Each file gives `temperature`, `downfall` and `effects`
//! (`grass_color`, `foliage_color`, `dry_foliage_color`, `water_color`,
//! `grass_color_modifier`). Without a fixed colour, grass, foliage and dry foliage come
//! from the stack's colormaps (`assets/minecraft/textures/colormap/{grass,foliage,
//! dry_foliage}.png`), looked up the way the game does:
//!
//! ```text
//! t = clamp(temperature, 0, 1); d = clamp(downfall, 0, 1) · t
//! pixel (x, y) = ((1 − t) · 255, (1 − d) · 255)
//! ```
//!
//! Modifiers: `dark_forest` = `((c & 0xFEFEFE) + 0x28340A) >> 1`; `swamp` picks `#4C763C`
//! or `#6A7039` by a smooth noise of the block's x and z (Aktis's own noise, so the patches
//! don't match the game's). Unknown biomes read as plains.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::{AssetSource, AssetStack};

/// An sRGB colour.
pub type Rgb = [u8; 3];

/// Plains water, and the water colour of a biome file without one.
pub const DEFAULT_WATER: Rgb = [0x3F, 0x76, 0xE4];

/// Grass colour of a missing grass colormap (plains).
const FALLBACK_GRASS: Rgb = [0x91, 0xBD, 0x59];
/// Foliage colour of a missing foliage colormap (plains).
const FALLBACK_FOLIAGE: Rgb = [0x77, 0xAB, 0x2F];
/// Dry-foliage colour of a missing dry-foliage colormap (a mid brown; jars since 1.21.5
/// have the colormap).
const FALLBACK_DRY_FOLIAGE: Rgb = [0xA3, 0x89, 0x5E];

/// How a biome changes its grass colour after the colormap or fixed colour.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GrassModifier {
    /// No change.
    #[default]
    None,
    /// Darker and greener: `((c & 0xFEFEFE) + 0x28340A) >> 1`.
    DarkForest,
    /// Two swamp greens in patches by position.
    Swamp,
}

/// A biome's climate and colour overrides, as read from its file.
#[derive(Debug, Clone, PartialEq)]
pub struct BiomeInfo {
    /// `temperature`.
    pub temperature: f32,
    /// `downfall`.
    pub downfall: f32,
    /// `effects.grass_color`.
    pub grass: Option<Rgb>,
    /// `effects.foliage_color`.
    pub foliage: Option<Rgb>,
    /// `effects.dry_foliage_color`.
    pub dry_foliage: Option<Rgb>,
    /// `effects.water_color` (default [`DEFAULT_WATER`]).
    pub water: Rgb,
    /// `effects.grass_color_modifier`.
    pub modifier: GrassModifier,
    /// `has_precipitation` (default true).
    pub precipitation: bool,
}

impl BiomeInfo {
    /// Plains: the fallback for unknown biomes.
    pub const PLAINS: Self = Self {
        temperature: 0.8,
        downfall: 0.4,
        grass: None,
        foliage: None,
        dry_foliage: None,
        water: DEFAULT_WATER,
        modifier: GrassModifier::None,
        precipitation: true,
    };

    /// Parses a biome file (`name` is used in log messages). Missing climate values read
    /// as plains'; unreadable colours are ignored (logged).
    pub fn parse(name: &str, json: &[u8]) -> Option<Self> {
        let json = json.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(json);
        let v: Value = match serde_json::from_slice(json) {
            Ok(v) => v,
            Err(e) => {
                log::warn!("biome {name}: {e}");
                return None;
            }
        };
        let num = |k: &str, d: f32| v.get(k).and_then(Value::as_f64).map_or(d, |n| n as f32);
        let effects = v.get("effects");
        let color = |k: &str| {
            let c = effects?.get(k)?;
            let parsed = parse_color(c);
            if parsed.is_none() {
                log::warn!("biome {name}: bad {k} {c}");
            }
            parsed
        };
        let modifier = match effects
            .and_then(|e| e.get("grass_color_modifier"))
            .and_then(Value::as_str)
        {
            Some("dark_forest") => GrassModifier::DarkForest,
            Some("swamp") => GrassModifier::Swamp,
            _ => GrassModifier::None,
        };
        Some(Self {
            temperature: num("temperature", 0.8),
            downfall: num("downfall", 0.4),
            grass: color("grass_color"),
            foliage: color("foliage_color"),
            dry_foliage: color("dry_foliage_color"),
            water: color("water_color").unwrap_or(DEFAULT_WATER),
            modifier,
            precipitation: v
                .get("has_precipitation")
                .and_then(Value::as_bool)
                .unwrap_or(true),
        })
    }
}

/// A colour as biome files write it: `"#rrggbb"` or an integer `0xRRGGBB`.
fn parse_color(v: &Value) -> Option<Rgb> {
    let n = match v {
        Value::String(s) => u32::from_str_radix(s.strip_prefix('#')?, 16).ok()?,
        Value::Number(n) => n.as_i64()? as u32,
        _ => return None,
    };
    Some(unpack(n))
}

fn unpack(n: u32) -> Rgb {
    [(n >> 16) as u8, (n >> 8) as u8, n as u8]
}

fn pack(c: Rgb) -> u32 {
    (u32::from(c[0]) << 16) | (u32::from(c[1]) << 8) | u32::from(c[2])
}

/// A colormap image (256 × 256 in vanilla), sampled by temperature and downfall.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Colormap {
    width: usize,
    height: usize,
    pixels: Vec<Rgb>,
}

impl Colormap {
    /// Decodes a PNG; `None` (logged) if it can't be read.
    pub fn decode(name: &str, png: &[u8]) -> Option<Self> {
        match image::load_from_memory(png) {
            Ok(img) => {
                let img = img.to_rgb8();
                let (width, height) = (img.width() as usize, img.height() as usize);
                (width > 0 && height > 0).then(|| Self {
                    width,
                    height,
                    pixels: img.pixels().map(|p| p.0).collect(),
                })
            }
            Err(e) => {
                log::warn!("colormap {name}: {e}");
                None
            }
        }
    }

    /// The colour for a climate, as the game looks it up (scaled to the image's size).
    pub fn sample(&self, temperature: f32, downfall: f32) -> Rgb {
        // In doubles from the floats, as the game computes it (0.8 gives column 50, not 51).
        let t = f64::from(temperature).clamp(0.0, 1.0);
        let d = f64::from(downfall).clamp(0.0, 1.0) * t;
        let i = ((1.0 - t) * 255.0) as usize;
        let j = ((1.0 - d) * 255.0) as usize;
        let x = (i * self.width / 256).min(self.width - 1);
        let y = (j * self.height / 256).min(self.height - 1);
        self.pixels[y * self.width + x]
    }
}

/// One biome's colours, ready for meshing, and its climate (shader-pack uniforms).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BiomeTints {
    /// Grass before the modifier (colormap or fixed colour).
    pub grass: Rgb,
    /// Foliage.
    pub foliage: Rgb,
    /// Dry foliage (leaf litter).
    pub dry_foliage: Rgb,
    /// Water.
    pub water: Rgb,
    /// Grass modifier.
    pub modifier: GrassModifier,
    /// `temperature`.
    pub temperature: f32,
    /// `downfall`.
    pub downfall: f32,
    /// `has_precipitation`.
    pub precipitation: bool,
}

impl BiomeTints {
    /// Grass colour at block `(x, z)` with the modifier applied.
    pub fn grass_at(&self, x: i32, z: i32) -> Rgb {
        match self.modifier {
            GrassModifier::None => self.grass,
            GrassModifier::DarkForest => unpack(((pack(self.grass) & 0xFE_FEFE) + 0x28_340A) >> 1),
            GrassModifier::Swamp => {
                if noise(f64::from(x) * 0.0225, f64::from(z) * 0.0225) < -0.1 {
                    [0x4C, 0x76, 0x3C]
                } else {
                    [0x6A, 0x70, 0x39]
                }
            }
        }
    }
}

/// Every biome's colour data plus the colormaps.
#[derive(Debug, Clone, Default)]
pub struct BiomeColors {
    biomes: HashMap<String, BiomeInfo>,
    grass: Option<Colormap>,
    foliage: Option<Colormap>,
    dry_foliage: Option<Colormap>,
}

impl BiomeColors {
    /// Reads the colormaps and biome files of `stack` (the jar's and mods' `data/`, the
    /// highest source winning), then the
    /// datapacks in `datapacks` (zip files or folders, lowest priority first; a later one
    /// replaces a biome an earlier one defines). Unreadable files are logged and skipped.
    pub fn load(stack: &AssetStack, datapacks: &[PathBuf]) -> Self {
        let map = |name: &str| {
            let path = format!("assets/minecraft/textures/colormap/{name}.png");
            match stack.read(&path) {
                Ok(png) => Colormap::decode(&path, &png),
                Err(e) => {
                    log::warn!("{e}; {name} colours use plains'");
                    None
                }
            }
        };
        let mut out = Self {
            biomes: HashMap::new(),
            grass: map("grass"),
            foliage: map("foliage"),
            dry_foliage: map("dry_foliage"),
        };
        out.read_biomes(stack);
        for path in datapacks {
            let mut pack = AssetStack::new();
            match pack.push(AssetSource::ResourcePack(path.clone())) {
                Ok(()) => out.read_biomes(&pack),
                Err(e) => log::warn!("datapack {}: {e}", path.display()),
            }
        }
        log::info!(
            "{} biomes ({} datapacks)",
            out.biomes.len(),
            datapacks.len()
        );
        out
    }

    /// Adds (or replaces) every `data/<ns>/worldgen/biome/**.json` of `stack`.
    fn read_biomes(&mut self, stack: &AssetStack) {
        let files = match stack.list("data/") {
            Ok(f) => f,
            Err(e) => {
                log::warn!("listing biomes: {e}");
                return;
            }
        };
        for file in files {
            let Some(id) = biome_id(&file) else { continue };
            match stack.read(&file) {
                Ok(bytes) => {
                    if let Some(info) = BiomeInfo::parse(&id, &bytes) {
                        self.biomes.insert(id, info);
                    }
                }
                Err(e) => log::warn!("{file}: {e}"),
            }
        }
    }

    /// The datapacks of a save folder: every zip file or folder in `<save>/datapacks/`,
    /// sorted by name (none if the folder is missing).
    pub fn datapacks(save: &Path) -> Vec<PathBuf> {
        let Ok(dir) = std::fs::read_dir(save.join("datapacks")) else {
            return Vec::new();
        };
        let mut out: Vec<PathBuf> = dir
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_dir() || p.extension().is_some_and(|x| x.eq_ignore_ascii_case("zip")))
            .collect();
        out.sort();
        out
    }

    /// A biome's data (`None` if unknown).
    pub fn info(&self, name: &str) -> Option<&BiomeInfo> {
        self.biomes.get(name)
    }

    /// Number of biomes read.
    pub fn len(&self) -> usize {
        self.biomes.len()
    }

    /// Whether no biome was read.
    pub fn is_empty(&self) -> bool {
        self.biomes.is_empty()
    }

    /// Adds or replaces a biome (tests, generated worlds).
    pub fn insert(&mut self, name: impl Into<String>, info: BiomeInfo) {
        self.biomes.insert(name.into(), info);
    }

    /// Sets the colormaps (tests).
    pub fn set_colormaps(
        &mut self,
        grass: Option<Colormap>,
        foliage: Option<Colormap>,
        dry_foliage: Option<Colormap>,
    ) {
        (self.grass, self.foliage, self.dry_foliage) = (grass, foliage, dry_foliage);
    }

    /// The colours of biome `name`; unknown biomes get plains' (logged once per call site
    /// by the caller if it cares).
    pub fn tints(&self, name: &str) -> BiomeTints {
        let info = self.biomes.get(name).unwrap_or(&BiomeInfo::PLAINS);
        let sample = |map: &Option<Colormap>, fallback: Rgb| {
            map.as_ref()
                .map_or(fallback, |m| m.sample(info.temperature, info.downfall))
        };
        BiomeTints {
            grass: info
                .grass
                .unwrap_or_else(|| sample(&self.grass, FALLBACK_GRASS)),
            foliage: info
                .foliage
                .unwrap_or_else(|| sample(&self.foliage, FALLBACK_FOLIAGE)),
            dry_foliage: info
                .dry_foliage
                .unwrap_or_else(|| sample(&self.dry_foliage, FALLBACK_DRY_FOLIAGE)),
            water: info.water,
            modifier: info.modifier,
            temperature: info.temperature,
            downfall: info.downfall,
            precipitation: info.precipitation,
        }
    }
}

/// `<ns>:<path>` of a biome file path `data/<ns>/worldgen/biome/<path>.json`.
fn biome_id(file: &str) -> Option<String> {
    let rest = file.strip_prefix("data/")?;
    let (ns, rest) = rest.split_once('/')?;
    let path = rest
        .strip_prefix("worldgen/biome/")?
        .strip_suffix(".json")?;
    (!path.is_empty()).then(|| format!("{ns}:{path}"))
}

/// Smooth 2D gradient noise in about −1..1 (Aktis's own: hashed corner gradients, quintic
/// fade), for the swamp grass patches.
fn noise(x: f64, z: f64) -> f64 {
    let (x0, z0) = (x.floor(), z.floor());
    let (fx, fz) = (x - x0, z - z0);
    let (ix, iz) = (x0 as i64, z0 as i64);
    let grad = |cx: i64, cz: i64, dx: f64, dz: f64| {
        let mut h = (cx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (cz as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
        h ^= h >> 29;
        h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h ^= h >> 32;
        let a = (h & 0xFFFF) as f64 / 65536.0 * std::f64::consts::TAU;
        a.cos() * dx + a.sin() * dz
    };
    let fade = |t: f64| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let (u, v) = (fade(fx), fade(fz));
    let n00 = grad(ix, iz, fx, fz);
    let n10 = grad(ix + 1, iz, fx - 1.0, fz);
    let n01 = grad(ix, iz + 1, fx, fz - 1.0);
    let n11 = grad(ix + 1, iz + 1, fx - 1.0, fz - 1.0);
    let a = n00 + u * (n10 - n00);
    let b = n01 + u * (n11 - n01);
    // Gradient noise peaks near ±0.7; scale to about ±1.
    (a + v * (b - a)) * std::f64::consts::SQRT_2
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A handmade 256 × 256 colormap: red = x, green = y, blue 0.
    fn gradient_png() -> Vec<u8> {
        let img = image::RgbImage::from_fn(256, 256, |x, y| image::Rgb([x as u8, y as u8, 0]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn colormap_lookup_follows_temperature_and_downfall() {
        let map = Colormap::decode("t", &gradient_png()).unwrap();
        // Hot and dry: top-left corner.
        assert_eq!(map.sample(2.0, 0.0), [0, 255, 0]);
        // Plains 0.8 / 0.4: x = (1 − 0.800000012)·255 = 50.99 → 50, d = 0.32 → y = 173.
        assert_eq!(map.sample(0.8, 0.4), [50, 173, 0]);
        // Cold: t = 0 → x 255, d 0 → y 255.
        assert_eq!(map.sample(-0.5, 1.0), [255, 255, 0]);
        // A smaller map scales the lookup.
        let small = image::RgbImage::from_fn(2, 2, |x, y| image::Rgb([x as u8, y as u8, 9]));
        let mut png = std::io::Cursor::new(Vec::new());
        small.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let small = Colormap::decode("s", png.get_ref()).unwrap();
        assert_eq!(small.sample(0.8, 0.4), [0, 1, 9]);
    }

    #[test]
    fn biome_files_parse_colours_and_modifiers() {
        let swamp = BiomeInfo::parse(
            "swamp",
            br##"{"temperature": 0.8, "downfall": 0.9, "effects": {
                "dry_foliage_color": "#7b5334", "foliage_color": "#6a7039",
                "grass_color_modifier": "swamp", "water_color": "#617b64"}}"##,
        )
        .unwrap();
        assert_eq!(swamp.foliage, Some([0x6A, 0x70, 0x39]));
        assert_eq!(swamp.water, [0x61, 0x7B, 0x64]);
        assert_eq!(swamp.modifier, GrassModifier::Swamp);
        assert_eq!(swamp.grass, None);
        // Integer colours (older files), missing water.
        let old = BiomeInfo::parse("o", br#"{"effects": {"grass_color": 9470285}}"#).unwrap();
        assert_eq!(old.grass, Some([0x90, 0x81, 0x4D]));
        assert_eq!(old.water, DEFAULT_WATER);
        assert_eq!((old.temperature, old.downfall), (0.8, 0.4));
        assert!(BiomeInfo::parse("bad", b"{").is_none());
        assert_eq!(
            biome_id("data/terralith/worldgen/biome/cave/glade.json").as_deref(),
            Some("terralith:cave/glade")
        );
        assert_eq!(
            biome_id("data/minecraft/tags/worldgen/biome/is_ocean.json"),
            None
        );
    }

    #[test]
    fn tints_use_colormaps_overrides_and_modifiers() {
        let mut c = BiomeColors::default();
        let map = Colormap::decode("t", &gradient_png());
        c.set_colormaps(map.clone(), map.clone(), map);
        c.insert(
            "minecraft:badlands",
            BiomeInfo {
                temperature: 2.0,
                downfall: 0.0,
                grass: Some([0x90, 0x81, 0x4D]),
                foliage: Some([0x9E, 0x81, 0x4D]),
                ..BiomeInfo::PLAINS
            },
        );
        c.insert(
            "minecraft:dark_forest",
            BiomeInfo {
                temperature: 0.7,
                downfall: 0.8,
                modifier: GrassModifier::DarkForest,
                ..BiomeInfo::PLAINS
            },
        );
        c.insert(
            "minecraft:swamp",
            BiomeInfo {
                modifier: GrassModifier::Swamp,
                ..BiomeInfo::PLAINS
            },
        );
        let badlands = c.tints("minecraft:badlands");
        assert_eq!(badlands.grass_at(0, 0), [0x90, 0x81, 0x4D]);
        assert_eq!(badlands.foliage, [0x9E, 0x81, 0x4D]);
        assert_eq!(badlands.dry_foliage, [0, 255, 0], "from the colormap");
        // Unknown biomes are plains.
        assert_eq!(c.tints("mod:nowhere"), c.tints("minecraft:plains"));
        assert_eq!(c.tints("mod:nowhere").grass, [50, 173, 0]);
        // Dark forest: x = 0.3·255 = 76, d 0.56 → y = 0.44·255 = 112 → halved towards
        // 0x28340A: ((76 & 0xFE) + 0x28) / 2 = 58, ((112 & 0xFE) + 0x34) / 2 = 82, 5.
        assert_eq!(c.tints("minecraft:dark_forest").grass_at(3, 4), [58, 82, 5]);
        // Swamp: both greens appear over a few hundred blocks, in patches.
        let swamp = c.tints("minecraft:swamp");
        let (mut a, mut b) = (0, 0);
        for x in (0..800).step_by(8) {
            for z in (0..800).step_by(8) {
                if swamp.grass_at(x, z) == [0x4C, 0x76, 0x3C] {
                    a += 1;
                } else {
                    b += 1;
                }
            }
        }
        assert!(a > 500 && b > 2000, "{a} / {b}");
        assert_eq!(swamp.grass_at(10, 10), swamp.grass_at(11, 10), "smooth");
    }

    #[test]
    fn missing_colormaps_fall_back_to_plains() {
        let c = BiomeColors::default();
        let t = c.tints("minecraft:plains");
        assert_eq!(t.grass, FALLBACK_GRASS);
        assert_eq!(t.water, DEFAULT_WATER);
    }

    #[test]
    fn datapacks_replace_jar_biomes() {
        let root = std::env::temp_dir().join(format!("aktis-biomes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |rel: &str, body: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        };
        write(
            "jar/data/minecraft/worldgen/biome/plains.json",
            r##"{"temperature": 0.8, "downfall": 0.4, "effects": {"water_color": "#3f76e4"}}"##,
        );
        write(
            "save/datapacks/b/data/minecraft/worldgen/biome/plains.json",
            r##"{"temperature": 0.8, "downfall": 0.4, "effects": {"water_color": "#ff0000"}}"##,
        );
        write(
            "save/datapacks/a/data/mod/worldgen/biome/glade.json",
            r##"{"effects": {"grass_color": "#00ff00"}}"##,
        );
        write("save/datapacks/notes.txt", "not a pack");
        let mut stack = AssetStack::new();
        stack
            .push(AssetSource::ResourcePack(root.join("jar")))
            .unwrap();
        let packs = BiomeColors::datapacks(&root.join("save"));
        assert_eq!(packs.len(), 2);
        let c = BiomeColors::load(&stack, &packs);
        assert_eq!(c.len(), 2);
        assert_eq!(c.tints("minecraft:plains").water, [255, 0, 0]);
        assert_eq!(c.tints("mod:glade").grass, [0, 255, 0]);
        assert!(BiomeColors::datapacks(&root.join("nowhere")).is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
