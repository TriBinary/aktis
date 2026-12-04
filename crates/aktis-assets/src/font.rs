//! Fonts (M16): `assets/<ns>/font/<id>.json` from the stack, for drawing sign text.
//!
//! Providers are read in order and the first one that has a character wins, as in the game.
//! Supported: `bitmap` (a grid of glyphs in one PNG), `space` (advances only) and
//! `reference` (another font file, followed up to 8 levels). `unihex`, `ttf` and other
//! types are skipped (logged), so characters only they cover draw as the missing-glyph box.
//! A provider's `filter` is honoured for the default options (`uniform` and `jp` off).
//!
//! Units are font pixels: the vanilla font is 8 px tall with its baseline 7 px below the
//! top of a line.

use std::collections::HashMap;

use serde_json::Value;

use crate::texture::{RgbaImage, read_image};
use crate::{AssetError, AssetStack, ResourceLocation};

/// How deep `reference` providers are followed.
const MAX_DEPTH: u32 = 8;

/// One character's metrics and picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glyph {
    /// How far the pen moves after the glyph (font px), without bold's extra pixel.
    pub advance: f32,
    /// The picture; `None` for spaces.
    pub bitmap: Option<GlyphBitmap>,
}

/// Where a glyph's picture sits in its font page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlyphBitmap {
    page: usize,
    x: u32,
    y: u32,
    /// Width in texels (trimmed to the rightmost visible column).
    pub width: u32,
    /// Height in texels (the page's cell height).
    pub height: u32,
    /// Font pixels per texel (`height` ÷ cell height; 1 for the vanilla font).
    pub scale: f32,
    /// Font pixels from the top of the line to the glyph's top: `7 − ascent` (0 for ASCII,
    /// negative for glyphs reaching higher, like capitals with accents).
    pub top: f32,
}

/// A loaded font.
#[derive(Debug, Clone)]
pub struct Font {
    glyphs: HashMap<char, Glyph>,
    pages: Vec<RgbaImage>,
    missing: Glyph,
}

impl Font {
    /// The font every sign uses, `minecraft:default`.
    pub fn default_id() -> ResourceLocation {
        ResourceLocation::parse("minecraft:default").expect("valid location")
    }

    /// Loads font `id` (`assets/<ns>/font/<path>.json`) from the stack. Unreadable providers
    /// and pages are logged and skipped; only a missing or unparsable top file is an error.
    pub fn load(stack: &AssetStack, id: &ResourceLocation) -> Result<Self, AssetError> {
        let mut font = Self::empty();
        font.add_file(stack, id, 0, true)?;
        Ok(font)
    }

    /// A font with no characters (everything draws as the missing-glyph box).
    pub fn empty() -> Self {
        // The game's missing glyph: a 5×8 outlined box, advance 6.
        let mut page = RgbaImage::new(5, 8);
        for y in 0..8 {
            for x in 0..5 {
                if x == 0 || x == 4 || y == 0 || y == 7 {
                    page.set(x, y, [255; 4]);
                }
            }
        }
        Self {
            glyphs: HashMap::new(),
            pages: vec![page],
            missing: Glyph {
                advance: 6.0,
                bitmap: Some(GlyphBitmap {
                    page: 0,
                    x: 0,
                    y: 0,
                    width: 5,
                    height: 8,
                    scale: 1.0,
                    top: 0.0,
                }),
            },
        }
    }

    /// The glyph for `c`, or `None` if no provider has it (see [`Self::missing`]).
    pub fn glyph(&self, c: char) -> Option<&Glyph> {
        self.glyphs.get(&c)
    }

    /// The glyph for `c`, falling back to the missing-glyph box.
    pub fn glyph_or_missing(&self, c: char) -> &Glyph {
        self.glyphs.get(&c).unwrap_or(&self.missing)
    }

    /// The missing-glyph box.
    pub fn missing(&self) -> &Glyph {
        &self.missing
    }

    /// Number of characters the font has.
    pub fn len(&self) -> usize {
        self.glyphs.len()
    }

    /// Whether the font has no characters.
    pub fn is_empty(&self) -> bool {
        self.glyphs.is_empty()
    }

    /// Texel (`x`, `y`) of a glyph's picture (straight RGBA); transparent outside it.
    pub fn texel(&self, b: &GlyphBitmap, x: u32, y: u32) -> [u8; 4] {
        if x >= b.width || y >= b.height {
            return [0; 4];
        }
        self.pages[b.page].pixel(i64::from(b.x + x), i64::from(b.y + y))
    }

    /// Width of `text` in font px when drawn plain (no bold).
    pub fn width(&self, text: &str) -> f32 {
        text.chars().map(|c| self.glyph_or_missing(c).advance).sum()
    }

    fn add_file(
        &mut self,
        stack: &AssetStack,
        id: &ResourceLocation,
        depth: u32,
        top: bool,
    ) -> Result<(), AssetError> {
        let path = id.asset_path("font", "json");
        let bytes = match stack.read_asset(id, "font", "json") {
            Ok(b) => b,
            Err(e) if top => return Err(e),
            Err(e) => {
                log::warn!("font {id}: {e}; skipped");
                return Ok(());
            }
        };
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
        let v: Value = match serde_json::from_slice(bytes) {
            Ok(v) => v,
            Err(e) if top => return Err(AssetError::Json(path.into(), e)),
            Err(e) => {
                log::warn!("font {id}: {e}; skipped");
                return Ok(());
            }
        };
        let providers = v
            .get("providers")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for p in &providers {
            if !filter_matches(p.get("filter")) {
                continue;
            }
            match p.get("type").and_then(Value::as_str).unwrap_or("") {
                "reference" => {
                    let Some(r) = p
                        .get("id")
                        .and_then(Value::as_str)
                        .and_then(|s| ResourceLocation::parse(s).ok())
                    else {
                        log::warn!("font {id}: reference without a valid id");
                        continue;
                    };
                    if depth >= MAX_DEPTH {
                        log::warn!("font {id}: references nested too deep at {r}");
                        continue;
                    }
                    self.add_file(stack, &r, depth + 1, false)?;
                }
                "space" => {
                    if let Some(Value::Object(adv)) = p.get("advances") {
                        for (k, a) in adv {
                            let mut chars = k.chars();
                            if let (Some(c), None, Some(a)) =
                                (chars.next(), chars.next(), a.as_f64())
                            {
                                self.glyphs.entry(c).or_insert(Glyph {
                                    advance: a as f32,
                                    bitmap: None,
                                });
                            }
                        }
                    }
                }
                "bitmap" => {
                    if let Err(e) = self.add_bitmap(stack, p) {
                        log::warn!("font {id}: bitmap provider skipped: {e}");
                    }
                }
                other => log::debug!("font {id}: `{other}` provider not supported, skipped"),
            }
        }
        Ok(())
    }

    fn add_bitmap(&mut self, stack: &AssetStack, p: &Value) -> Result<(), String> {
        let file = p.get("file").and_then(Value::as_str).ok_or("no `file`")?;
        // `file` names the PNG with its extension, under `textures/`.
        let file = file.strip_suffix(".png").unwrap_or(file);
        let loc = ResourceLocation::parse(file).map_err(|e| e.to_string())?;
        let ascent = p
            .get("ascent")
            .and_then(Value::as_f64)
            .ok_or("no `ascent`")? as f32;
        let height = p.get("height").and_then(Value::as_f64).unwrap_or(8.0) as f32;
        let rows: Vec<Vec<char>> = p
            .get("chars")
            .and_then(Value::as_array)
            .ok_or("no `chars`")?
            .iter()
            .map(|r| r.as_str().unwrap_or("").chars().collect())
            .collect();
        let cols = rows.first().map_or(0, Vec::len);
        if rows.is_empty() || cols == 0 || rows.iter().any(|r| r.len() != cols) {
            return Err("`chars` rows must be non-empty and equally long".into());
        }
        let page = read_image(stack, &loc).map_err(|e| e.to_string())?;
        let (cw, ch) = (page.width / cols as u32, page.height / rows.len() as u32);
        if cw == 0 || ch == 0 {
            return Err(format!("{loc}: image smaller than its grid"));
        }
        let scale = height / ch as f32;
        let index = self.pages.len();
        for (r, row) in rows.iter().enumerate() {
            for (c, &ch_) in row.iter().enumerate() {
                if ch_ == '\0' || self.glyphs.contains_key(&ch_) {
                    continue;
                }
                let (x, y) = (c as u32 * cw, r as u32 * ch);
                // Width: up to the rightmost column with any visible texel.
                let width = (0..cw)
                    .rev()
                    .find(|&dx| {
                        (0..ch).any(|dy| page.pixel(i64::from(x + dx), i64::from(y + dy))[3] > 0)
                    })
                    .map_or(0, |dx| dx + 1);
                self.glyphs.insert(
                    ch_,
                    Glyph {
                        advance: (0.5 + width as f32 * scale).floor() + 1.0,
                        bitmap: (width > 0).then_some(GlyphBitmap {
                            page: index,
                            x,
                            y,
                            width,
                            height: ch,
                            scale,
                            top: 7.0 - ascent,
                        }),
                    },
                );
            }
        }
        self.pages.push(page);
        Ok(())
    }
}

/// Whether a provider's `filter` holds for the default options (all off).
fn filter_matches(filter: Option<&Value>) -> bool {
    let Some(Value::Object(f)) = filter else {
        return true;
    };
    f.values().all(|v| v.as_bool() == Some(false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AssetSource;
    use std::path::{Path, PathBuf};

    struct Pack(PathBuf);

    impl Drop for Pack {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write(root: &Path, path: &str, data: &[u8]) {
        let p = root.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    }

    /// A pack with a 2×2-cell page (8 px cells): `A` 3 texels wide, `B` 8 wide, two empty
    /// cells; plus a space provider, a filtered provider and a reference.
    fn pack(tag: &str) -> (Pack, AssetStack) {
        let root = std::env::temp_dir().join(format!("aktis-font-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        write(&root, "pack.mcmeta", br#"{"pack":{"description":""}}"#);
        let img = image::RgbaImage::from_fn(16, 16, |x, y| {
            let on = (y < 8 && x < 3) || (y < 8 && (8..16).contains(&x) && y == 4);
            image::Rgba(if on { [255; 4] } else { [0; 4] })
        });
        let png = root.join("assets/test/textures/font/page.png");
        std::fs::create_dir_all(png.parent().unwrap()).unwrap();
        img.save(png).unwrap();
        write(
            &root,
            "assets/test/font/main.json",
            br#"{"providers":[
                {"type":"space","advances":{" ":4}},
                {"type":"reference","id":"test:inner"},
                {"type":"bitmap","file":"test:font/page.png","ascent":12,"chars":["XZ","\u0000Y"],
                 "filter":{"uniform":true}},
                {"type":"unihex","hex_file":"test:nope.zip","size_overrides":[]}
            ]}"#,
        );
        write(
            &root,
            "assets/test/font/inner.json",
            br#"{"providers":[
                {"type":"bitmap","file":"test:font/page.png","ascent":7,"chars":["AB","\u0000C"]}
            ]}"#,
        );
        let mut stack = AssetStack::new();
        stack.push(AssetSource::ResourcePack(root.clone())).unwrap();
        (Pack(root), stack)
    }

    #[test]
    fn bitmap_glyphs_measure_their_width() {
        let (_p, stack) = pack("measure");
        let font = Font::load(&stack, &ResourceLocation::parse("test:main").unwrap()).unwrap();
        let a = font.glyph('A').unwrap();
        assert_eq!(a.advance, 4.0); // 3 texels + 1
        let b = a.bitmap.unwrap();
        assert_eq!((b.width, b.height, b.scale, b.top), (3, 8, 1.0, 0.0));
        assert_eq!(font.texel(&b, 0, 0), [255; 4]);
        assert_eq!(font.texel(&b, 3, 0), [0; 4]); // outside the trimmed width
        let bb = font.glyph('B').unwrap();
        assert_eq!(bb.advance, 9.0);
        // An empty cell: no picture, advance 1.
        assert_eq!(
            *font.glyph('C').unwrap(),
            Glyph {
                advance: 1.0,
                bitmap: None
            }
        );
        assert_eq!(font.glyph(' ').unwrap().advance, 4.0);
        // The filtered provider (`uniform` on) is skipped; unihex is ignored.
        assert!(font.glyph('X').is_none());
        assert_eq!(font.glyph_or_missing('X').advance, 6.0);
        assert_eq!(font.width("A B"), 4.0 + 4.0 + 9.0);
        assert_eq!(font.len(), 4);
    }

    #[test]
    fn a_missing_font_file_is_an_error_but_a_missing_reference_is_not() {
        let (p, stack) = pack("missing");
        assert!(matches!(
            Font::load(&stack, &ResourceLocation::parse("test:none").unwrap()),
            Err(AssetError::NotFound(_))
        ));
        write(
            &p.0,
            "assets/test/font/broken_ref.json",
            br#"{"providers":[{"type":"reference","id":"test:gone"},{"type":"space","advances":{"x":2}}]}"#,
        );
        let font =
            Font::load(&stack, &ResourceLocation::parse("test:broken_ref").unwrap()).unwrap();
        assert_eq!(font.glyph('x').unwrap().advance, 2.0);
        assert!(Font::empty().is_empty());
    }
}
