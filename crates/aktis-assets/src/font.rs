//! Fonts (M16): `assets/<ns>/font/<id>.json` from the stack, for drawing sign text.
//!
//! Providers are read in order and the first one that has a character wins, as in the game.
//! Supported: `bitmap` (a grid of glyphs in one PNG), `space` (advances only), `reference`
//! (another font file, followed up to 8 levels) and `unihex` (M21 task 12: the game's
//! Unicode fallback, `.hex` files in a zip). `unihex` holds tens of thousands of glyphs, so
//! only the characters asked for ([`Font::load_for`]) are read, into one extra page. `ttf`
//! and other types are skipped (logged), so characters only they cover draw as the
//! missing-glyph box. A provider's `filter` is honoured for the default options (`uniform`
//! and `jp` off).
//!
//! Units are font pixels: the vanilla font is 8 px tall with its baseline 7 px below the
//! top of a line.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;

use serde_json::Value;

use crate::texture::{RgbaImage, read_image};
use crate::{AssetError, AssetStack, ResourceLocation};

/// How deep `reference` providers are followed.
const MAX_DEPTH: u32 = 8;
/// Rows of a `unihex` glyph (texels); they draw 8 font px tall.
const HEX_ROWS: u32 = 16;
/// Glyphs per row of the page `unihex` glyphs are packed into.
const HEX_PAGE_COLUMNS: u32 = 16;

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
    /// `unihex` providers read nothing here: use [`Self::load_for`] for text outside the
    /// bitmap pages.
    pub fn load(stack: &AssetStack, id: &ResourceLocation) -> Result<Self, AssetError> {
        Self::load_for(stack, id, std::iter::empty())
    }

    /// [`Self::load`], with `unihex` providers reading the glyphs of `chars` that no earlier
    /// provider has (the characters the world's text uses), packed into one page.
    pub fn load_for(
        stack: &AssetStack,
        id: &ResourceLocation,
        chars: impl IntoIterator<Item = char>,
    ) -> Result<Self, AssetError> {
        let mut font = Self::empty();
        let wanted: HashSet<char> = chars.into_iter().collect();
        let mut hex = HexGlyphs::default();
        font.add_file(stack, id, 0, true, &wanted, &mut hex)?;
        font.add_hex_page(hex);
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
        wanted: &HashSet<char>,
        hex: &mut HexGlyphs,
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
                    self.add_file(stack, &r, depth + 1, false, wanted, hex)?;
                }
                "space" => {
                    if let Some(Value::Object(adv)) = p.get("advances") {
                        for (k, a) in adv {
                            let mut chars = k.chars();
                            if let (Some(c), None, Some(a)) =
                                (chars.next(), chars.next(), a.as_f64())
                                && !hex.has(c)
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
                    if let Err(e) = self.add_bitmap(stack, p, hex) {
                        log::warn!("font {id}: bitmap provider skipped: {e}");
                    }
                }
                "unihex" => {
                    let open: Vec<char> = wanted
                        .iter()
                        .copied()
                        .filter(|c| !self.glyphs.contains_key(c) && !hex.has(*c))
                        .collect();
                    if open.is_empty() {
                        continue;
                    }
                    if let Err(e) = read_unihex(stack, p, &open, hex) {
                        log::warn!("font {id}: unihex provider skipped: {e}");
                    }
                }
                other => log::debug!("font {id}: `{other}` provider not supported, skipped"),
            }
        }
        Ok(())
    }

    fn add_bitmap(&mut self, stack: &AssetStack, p: &Value, hex: &HexGlyphs) -> Result<(), String> {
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
                if ch_ == '\0' || self.glyphs.contains_key(&ch_) || hex.has(ch_) {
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

impl Font {
    /// Packs the `unihex` glyphs read into one page, white on transparent, and adds them.
    fn add_hex_page(&mut self, hex: HexGlyphs) {
        if hex.glyphs.is_empty() {
            return;
        }
        let cell = hex
            .glyphs
            .values()
            .map(|g| g.right + 1 - g.left)
            .max()
            .unwrap_or(1)
            .max(1);
        let drawn: Vec<(char, &HexGlyph)> = hex
            .glyphs
            .iter()
            .filter(|(_, g)| g.right >= g.left)
            .map(|(c, g)| (*c, g))
            .collect();
        let rows = (drawn.len() as u32).div_ceil(HEX_PAGE_COLUMNS).max(1);
        let mut page = RgbaImage::new(cell * HEX_PAGE_COLUMNS, rows * HEX_ROWS);
        let index = self.pages.len();
        for (i, (c, g)) in drawn.iter().enumerate() {
            let (x, y) = (
                (i as u32 % HEX_PAGE_COLUMNS) * cell,
                (i as u32 / HEX_PAGE_COLUMNS) * HEX_ROWS,
            );
            let width = g.right + 1 - g.left;
            for row in 0..HEX_ROWS {
                for col in 0..width {
                    if g.bit(g.left + col, row) {
                        page.set(i64::from(x + col), i64::from(y + row), [255; 4]);
                    }
                }
            }
            self.glyphs.insert(
                *c,
                Glyph {
                    advance: g.advance(),
                    bitmap: Some(GlyphBitmap {
                        page: index,
                        x,
                        y,
                        width,
                        height: HEX_ROWS,
                        scale: 0.5,
                        top: 0.0,
                    }),
                },
            );
        }
        for (c, g) in &hex.glyphs {
            if g.right < g.left {
                self.glyphs.insert(
                    *c,
                    Glyph {
                        advance: g.advance(),
                        bitmap: None,
                    },
                );
            }
        }
        self.pages.push(page);
    }
}

/// `unihex` glyphs read while loading, by character (added after all providers, as one page).
#[derive(Default)]
struct HexGlyphs {
    glyphs: BTreeMap<char, HexGlyph>,
}

impl HexGlyphs {
    fn has(&self, c: char) -> bool {
        self.glyphs.contains_key(&c)
    }
}

/// One `unihex` glyph: 16 rows of `width` bits (8, 12, 16 or 24), leftmost bit first, and
/// the columns it spans.
#[derive(Debug, Clone, PartialEq)]
struct HexGlyph {
    width: u32,
    rows: [u32; HEX_ROWS as usize],
    /// First column drawn.
    left: u32,
    /// Last column drawn (below `left` for an empty glyph).
    right: u32,
}

impl HexGlyph {
    fn bit(&self, x: u32, y: u32) -> bool {
        x < self.width && (self.rows[y as usize] >> (self.width - 1 - x)) & 1 == 1
    }

    /// Font px the pen moves: half a pixel per texel column spanned, plus the gap.
    fn advance(&self) -> f32 {
        let span = (self.right + 1).saturating_sub(self.left);
        span as f32 / 2.0 + 1.0
    }
}

/// Parses one `.hex` line, `<code point>:<hex digits>`: 32, 48, 64 or 96 digits for 16 rows
/// of 8, 12, 16 or 24 columns. `None` for anything else.
fn parse_hex_line(line: &str) -> Option<(char, HexGlyph)> {
    let (cp, data) = line.trim().split_once(':')?;
    let c = char::from_u32(u32::from_str_radix(cp, 16).ok()?)?;
    let width = match data.len() {
        32 => 8,
        48 => 12,
        64 => 16,
        96 => 24,
        _ => return None,
    };
    let digits = width as usize / 4;
    let mut rows = [0; HEX_ROWS as usize];
    for (i, row) in rows.iter_mut().enumerate() {
        *row = u32::from_str_radix(data.get(i * digits..(i + 1) * digits)?, 16).ok()?;
    }
    let used = |x: u32| rows.iter().any(|r| (r >> (width - 1 - x)) & 1 == 1);
    let (left, right) = match (
        (0..width).find(|&x| used(x)),
        (0..width).rfind(|&x| used(x)),
    ) {
        (Some(l), Some(r)) => (l, r),
        _ => (1, 0),
    };
    Some((
        c,
        HexGlyph {
            width,
            rows,
            left,
            right,
        },
    ))
}

/// A `size_overrides` entry: characters `from..=to` span columns `left..=right`.
struct SizeOverride {
    from: char,
    to: char,
    left: u32,
    right: u32,
}

fn size_overrides(p: &Value) -> Vec<SizeOverride> {
    let one = |c: &Value| {
        let mut chars = c.as_str()?.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) => Some(c),
            _ => None,
        }
    };
    p.get("size_overrides")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|o| {
                    Some(SizeOverride {
                        from: one(o.get("from")?)?,
                        to: one(o.get("to")?)?,
                        left: u32::try_from(o.get("left")?.as_u64()?).ok()?,
                        right: u32::try_from(o.get("right")?.as_u64()?).ok()?,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Reads a `unihex` provider: `hex_file` (`<ns>:<path>`, a zip under `assets/<ns>/`) and
/// its `.hex` files; keeps the glyphs of `open` it has (the first definition wins), with
/// `size_overrides` setting their columns.
fn read_unihex(
    stack: &AssetStack,
    p: &Value,
    open: &[char],
    hex: &mut HexGlyphs,
) -> Result<(), String> {
    let file = p
        .get("hex_file")
        .and_then(Value::as_str)
        .ok_or("no `hex_file`")?;
    let loc = ResourceLocation::parse(file).map_err(|e| e.to_string())?;
    let path = format!("assets/{}/{}", loc.namespace(), loc.path());
    let bytes = stack.read(&path).map_err(|e| e.to_string())?;
    let mut zip =
        zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| format!("{path}: {e}"))?;
    let overrides = size_overrides(p);
    let open: HashSet<char> = open.iter().copied().collect();
    let mut found = BTreeMap::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| format!("{path}: {e}"))?;
        let name = entry.name().map(|n| n.into_owned()).unwrap_or_default();
        if !name.ends_with(".hex") {
            continue;
        }
        let mut text = String::new();
        if let Err(e) = entry.read_to_string(&mut text) {
            log::warn!("{path}: {name}: {e}; skipped");
            continue;
        }
        for line in text.lines() {
            // Only the code point is parsed for the characters not asked for.
            let Some(c) = line
                .split_once(':')
                .and_then(|(cp, _)| u32::from_str_radix(cp.trim(), 16).ok())
                .and_then(char::from_u32)
            else {
                continue;
            };
            if !open.contains(&c) || found.contains_key(&c) {
                continue;
            }
            if let Some((c, mut g)) = parse_hex_line(line) {
                if let Some(o) = overrides.iter().find(|o| (o.from..=o.to).contains(&c)) {
                    g.left = o.left;
                    g.right = o.right.min(g.width - 1);
                }
                found.insert(c, g);
            }
        }
    }
    hex.glyphs.extend(found);
    Ok(())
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

    /// Writes `files` (name, text) into a zip at `path` under the pack.
    fn write_zip(root: &Path, path: &str, files: &[(&str, String)]) {
        use std::io::Write;
        let p = root.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let mut zip = zip::ZipWriter::new(std::fs::File::create(p).unwrap());
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, text) in files {
            zip.start_file(*name, options).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    /// 16 rows of `width` bits as one `.hex` line.
    fn hex_line(cp: u32, width: usize, rows: [u32; 16]) -> String {
        let digits = width / 4;
        let data: String = rows.iter().map(|r| format!("{r:0digits$X}")).collect();
        format!("{cp:04X}:{data}")
    }

    /// M21 task 12: a handmade `unihex` zip fills in the characters the bitmap pages lack,
    /// only those asked for, with `size_overrides` and the first provider still winning.
    #[test]
    fn unihex_glyphs_come_from_a_zipped_hex_file() {
        let (p, stack) = pack("unihex");
        let mut zhong = [0x0180; 16];
        zhong[8] = 0x3FFC;
        let mut e_acute = [0; 16];
        e_acute[0] = 0x80;
        e_acute[15] = 0x01;
        let mut comma = [0; 16];
        comma[0] = 0x8000;
        let text = [
            hex_line(0x41, 8, [0xFF; 16]),
            hex_line(0x4E2D, 16, zhong),
            hex_line(0xE9, 8, e_acute),
            hex_line(0x3001, 16, comma),
            hex_line(0x3000, 16, [0; 16]),
            hex_line(0x2603, 8, [0xFF; 16]),
            "zz:not a glyph".to_owned(),
        ]
        .join("\n");
        write_zip(
            &p.0,
            "assets/test/font/uni.zip",
            &[("readme.txt", "x".into()), ("glyphs.hex", text)],
        );
        write(
            &p.0,
            "assets/test/font/uni.json",
            r#"{"providers":[
                {"type":"reference","id":"test:inner"},
                {"type":"unihex","hex_file":"test:font/uni.zip",
                 "size_overrides":[{"from":"、","to":"ヿ","left":0,"right":15}]}
            ]}"#
            .as_bytes(),
        );
        let id = ResourceLocation::parse("test:uni").unwrap();
        let font = Font::load_for(&stack, &id, "A中é、\u{3000}".chars()).unwrap();

        // The bitmap page has `A`: the earlier provider wins.
        assert_eq!(font.glyph('A').unwrap().advance, 4.0);
        // 中 spans columns 2..=13: 12 texels at half a font px, plus the gap.
        let g = font.glyph('中').unwrap();
        assert_eq!(g.advance, 7.0);
        let b = g.bitmap.unwrap();
        assert_eq!((b.width, b.height, b.scale, b.top), (12, 16, 0.5, 0.0));
        assert_eq!(font.texel(&b, 5, 0), [255; 4], "column 7, the stroke");
        assert_eq!(font.texel(&b, 0, 0), [0; 4]);
        assert_eq!(font.texel(&b, 0, 8), [255; 4], "the bar, from column 2");
        assert_eq!(font.texel(&b, 11, 8), [255; 4]);
        let e = font.glyph('é').unwrap();
        assert_eq!((e.advance, e.bitmap.unwrap().width), (5.0, 8));
        // The override spans all 16 columns, empty ones included.
        let c = font.glyph('、').unwrap();
        assert_eq!((c.advance, c.bitmap.unwrap().width), (9.0, 16));
        // An empty glyph: no picture, advance 1.
        assert_eq!(
            *font.glyph('\u{3000}').unwrap(),
            Glyph {
                advance: 1.0,
                bitmap: None
            }
        );
        // Characters not asked for aren't read; `load` reads none.
        assert!(font.glyph('☃').is_none());
        assert!(Font::load(&stack, &id).unwrap().glyph('中').is_none());
        // A missing zip is skipped.
        let main = ResourceLocation::parse("test:main").unwrap();
        assert!(
            Font::load_for(&stack, &main, "中".chars())
                .unwrap()
                .glyph('中')
                .is_none()
        );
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
