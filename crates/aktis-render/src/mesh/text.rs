//! Drawing sign text into an image (M16 task 2) with the pack's font.
//!
//! Re-implemented from the game's behaviour (minecraft.wiki, Chunky's `SignEntity` read for
//! behaviour only): four lines, each centred; a glyph's top sits `7 − ascent` font px below
//! its line's top; bold draws the glyph again one font pixel to the right and advances one
//! more; italic slants by a quarter pixel per pixel (the top leans right); underline and
//! strikethrough are one-pixel rules. Text that doesn't glow takes the dark colour (the dye
//! colour × 0.4); glowing text keeps the dye colour and gets a one-pixel outline in the dark
//! colour (a cream outline for black text). Colours set in the text itself win over the dye.

use aktis_assets::{DyeColor, Font, Glyph, RgbaImage};
use aktis_world::{SignText, TextSpan};

/// Line metrics of a sign kind.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TextLayout {
    /// Font px from one line's top to the next.
    pub line_height: u32,
    /// The widest line the game lets players write (font px); longer lines are cut off at
    /// the image's edge.
    pub max_width: u32,
}

/// Standing and wall signs.
pub(crate) const SIGN_LAYOUT: TextLayout = TextLayout {
    line_height: 10,
    max_width: 90,
};

/// Hanging signs.
pub(crate) const HANGING_LAYOUT: TextLayout = TextLayout {
    line_height: 9,
    max_width: 60,
};

/// Empty font px around the text block (outline, bold and italic overhang).
pub(crate) const TEXT_MARGIN: u32 = 2;

/// Font px of the text image: width and height, margins included.
pub(crate) fn text_image_size(layout: TextLayout) -> (u32, u32) {
    (
        layout.max_width + 2 * TEXT_MARGIN,
        4 * layout.line_height + 2 * TEXT_MARGIN,
    )
}

/// Draws one sign side; `None` if it has no visible text. The image has `k` texels per font
/// px (more than 1 for fonts finer than the vanilla one, see [`supersampling`]) and the size
/// [`text_image_size`] × `k`. Row 0 is `TEXT_MARGIN` font px above the first line's top;
/// the text block is centred on the image.
pub(crate) fn draw_sign_text(
    font: &Font,
    side: &SignText,
    layout: TextLayout,
    k: u32,
) -> Option<RgbaImage> {
    if side.is_empty() {
        return None;
    }
    let (w, h) = text_image_size(layout);
    let mut img = RgbaImage::new(w * k, h * k);
    let dark = dark_color(side.color, side.glowing);
    let default = if side.glowing {
        side.color.text_rgb()
    } else {
        dark
    };
    let centre = w as f32 / 2.0;
    let passes: &[(f32, f32)] = if side.glowing {
        &[
            (-1.0, -1.0),
            (0.0, -1.0),
            (1.0, -1.0),
            (-1.0, 0.0),
            (1.0, 0.0),
            (-1.0, 1.0),
            (0.0, 1.0),
            (1.0, 1.0),
        ]
    } else {
        &[]
    };
    for (i, line) in side.lines.iter().enumerate() {
        let width = line_width(font, line);
        let x0 = (centre - width / 2.0).floor();
        let top = (TEXT_MARGIN + i as u32 * layout.line_height) as f32;
        let mut canvas = Canvas { img: &mut img, k };
        // The outline first (all of it), then the text on top.
        for &(dx, dy) in passes {
            draw_line(&mut canvas, font, line, x0 + dx, top + dy, |_| dark);
        }
        draw_line(&mut canvas, font, line, x0, top, |s| {
            s.style.color.unwrap_or(default)
        });
    }
    Some(img)
}

/// Texels per font px for `side`: enough for the finest glyph used (a pack with 16 px
/// glyphs in an 8 px font gets 2), at most 4.
pub(crate) fn supersampling(font: &Font, sides: &[&SignText]) -> u32 {
    let finest = sides
        .iter()
        .flat_map(|s| s.lines.iter().flatten())
        .flat_map(|span| span.text.chars())
        .filter_map(|c| font.glyph(c).and_then(|g| g.bitmap))
        .map(|b| b.scale)
        .fold(1.0f32, f32::min);
    ((1.0 / finest.max(0.25)).ceil() as u32).clamp(1, 4)
}

/// The sign's dark colour: the dye's text colour × 0.4; black glowing text gets a cream
/// outline (`#F0EBCC`).
pub(crate) fn dark_color(color: DyeColor, glowing: bool) -> [u8; 3] {
    if color == DyeColor::Black && glowing {
        return [0xF0, 0xEB, 0xCC];
    }
    color.text_rgb().map(|c| (f32::from(c) * 0.4) as u8)
}

fn line_width(font: &Font, line: &[TextSpan]) -> f32 {
    line.iter()
        .flat_map(|s| s.text.chars().map(move |c| (c, s.style.bold)))
        .map(|(c, bold)| advance(font.glyph_or_missing(c), bold))
        .sum()
}

fn advance(g: &Glyph, bold: bool) -> f32 {
    g.advance + if bold { 1.0 } else { 0.0 }
}

/// The image being drawn on, `k` texels per font px.
struct Canvas<'a> {
    img: &'a mut RgbaImage,
    k: u32,
}

impl Canvas<'_> {
    /// Fills the font-px rectangle `[x0, x1) × [y0, y1)` with `p` (texel centres inside).
    fn fill(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, p: [u8; 4]) {
        let k = self.k as f32;
        let tx0 = (x0 * k).round() as i64;
        let tx1 = (x1 * k).round() as i64;
        let ty0 = (y0 * k).round() as i64;
        let ty1 = (y1 * k).round() as i64;
        for ty in ty0..ty1 {
            for tx in tx0..tx1 {
                self.img.blend(tx, ty, p);
            }
        }
    }
}

/// Draws one line with its pen starting at font px `x`, line top `y`.
fn draw_line(
    canvas: &mut Canvas<'_>,
    font: &Font,
    line: &[TextSpan],
    x: f32,
    y: f32,
    color: impl Fn(&TextSpan) -> [u8; 3],
) {
    let mut pen = x;
    for span in line {
        let c = color(span);
        let style = span.style;
        for ch in span.text.chars() {
            let g = font.glyph_or_missing(ch);
            draw_glyph(canvas, font, g, pen, y, c, style.italic);
            if style.bold {
                draw_glyph(canvas, font, g, pen + 1.0, y, c, style.italic);
            }
            let adv = advance(g, style.bold);
            let rgba = [c[0], c[1], c[2], 255];
            if style.underlined {
                canvas.fill(pen - 1.0, y + 8.0, pen + adv, y + 9.0, rgba);
            }
            if style.strikethrough {
                canvas.fill(pen - 1.0, y + 3.5, pen + adv, y + 4.5, rgba);
            }
            pen += adv;
        }
    }
}

fn draw_glyph(
    canvas: &mut Canvas<'_>,
    font: &Font,
    g: &Glyph,
    x: f32,
    y: f32,
    color: [u8; 3],
    italic: bool,
) {
    let Some(b) = g.bitmap else { return };
    for gy in 0..b.height {
        let row_top = b.top + gy as f32 * b.scale;
        // Italic: the row's centre shifts right by 1 − ¼·(its height below the line top).
        let shift = if italic {
            1.0 - 0.25 * (row_top + b.scale / 2.0)
        } else {
            0.0
        };
        for gx in 0..b.width {
            let t = font.texel(&b, gx, gy);
            if t[3] == 0 {
                continue;
            }
            let tint = |i: usize| ((u16::from(t[i]) * u16::from(color[i]) + 127) / 255) as u8;
            let px = x + shift + gx as f32 * b.scale;
            canvas.fill(
                px,
                y + row_top,
                px + b.scale,
                y + row_top + b.scale,
                [tint(0), tint(1), tint(2), t[3]],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aktis_world::TextStyle;

    fn span(text: &str, style: TextStyle) -> TextSpan {
        TextSpan {
            text: text.into(),
            style,
        }
    }

    fn side(lines: [Vec<TextSpan>; 4], color: DyeColor, glowing: bool) -> SignText {
        SignText {
            lines,
            color,
            glowing,
        }
    }

    /// Visible texels of `img` in rows `y0..y1`.
    fn ink(img: &RgbaImage, y0: u32, y1: u32) -> Vec<(u32, u32, [u8; 4])> {
        let mut out = Vec::new();
        for y in y0..y1 {
            for x in 0..img.width {
                let p = img.pixel(i64::from(x), i64::from(y));
                if p[3] > 0 {
                    out.push((x, y, p));
                }
            }
        }
        out
    }

    #[test]
    fn empty_sides_draw_nothing() {
        let font = Font::empty();
        let blank = side(Default::default(), DyeColor::Black, false);
        assert!(draw_sign_text(&font, &blank, SIGN_LAYOUT, 1).is_none());
        let spaces = side(
            [
                vec![span("   ", TextStyle::default())],
                vec![],
                vec![],
                vec![],
            ],
            DyeColor::Black,
            false,
        );
        assert!(draw_sign_text(&font, &spaces, SIGN_LAYOUT, 1).is_none());
    }

    #[test]
    fn lines_are_centred_and_stacked() {
        // The empty font draws every character as the 5×8 missing box, advance 6.
        let font = Font::empty();
        let s = side(
            [
                vec![span("x", TextStyle::default())],
                vec![],
                vec![span("xx", TextStyle::default())],
                vec![],
            ],
            DyeColor::Black,
            false,
        );
        let img = draw_sign_text(&font, &s, SIGN_LAYOUT, 1).unwrap();
        assert_eq!((img.width, img.height), (94, 44));
        // Line 0: one box, the pen at 47 − 3 = 44; rows 2..10.
        let l0 = ink(&img, 0, 12);
        let xs: Vec<u32> = l0.iter().map(|p| p.0).collect();
        assert_eq!((xs.iter().min(), xs.iter().max()), (Some(&44), Some(&48)));
        let ys: Vec<u32> = l0.iter().map(|p| p.1).collect();
        assert_eq!((ys.iter().min(), ys.iter().max()), (Some(&2), Some(&9)));
        // Black text stays black (dark colour of black).
        assert!(l0.iter().all(|p| p.2 == [0, 0, 0, 255]));
        // Line 2 starts 20 px lower, two boxes from 47 − 6 = 41.
        let l2 = ink(&img, 22, 32);
        let xs: Vec<u32> = l2.iter().map(|p| p.0).collect();
        assert_eq!((xs.iter().min(), xs.iter().max()), (Some(&41), Some(&51)));
        assert!(ink(&img, 12, 22).is_empty());
    }

    #[test]
    fn dye_glow_bold_and_own_colours() {
        let font = Font::empty();
        let plain = TextStyle::default();
        let red = TextStyle {
            color: Some([255, 0, 0]),
            ..plain
        };
        // Not glowing: the dye's dark colour; a span's own colour wins.
        let s = side(
            [vec![span("x", plain)], vec![span("x", red)], vec![], vec![]],
            DyeColor::White,
            false,
        );
        let img = draw_sign_text(&font, &s, SIGN_LAYOUT, 1).unwrap();
        assert!(ink(&img, 0, 12).iter().all(|p| p.2 == [102, 102, 102, 255]));
        assert!(ink(&img, 12, 22).iter().all(|p| p.2 == [255, 0, 0, 255]));
        // Glowing white: white text with a dark outline around it.
        let s = side(
            [vec![span("x", plain)], vec![], vec![], vec![]],
            DyeColor::White,
            true,
        );
        let img = draw_sign_text(&font, &s, SIGN_LAYOUT, 1).unwrap();
        let px = |x: i64, y: i64| img.pixel(x, y);
        assert_eq!(px(44, 2), [255, 255, 255, 255]); // the box's corner
        assert_eq!(px(43, 2), [102, 102, 102, 255]); // outline left of it
        assert_eq!(px(45, 3), [102, 102, 102, 255]); // outline inside the hollow box
        assert_eq!(px(46, 4)[3], 0); // the box's middle stays empty
        assert_eq!(dark_color(DyeColor::Black, true), [0xF0, 0xEB, 0xCC]);
        assert_eq!(dark_color(DyeColor::Black, false), [0, 0, 0]);
        // Bold: one more column and one more pixel of advance.
        let bold = TextStyle {
            bold: true,
            ..plain
        };
        let s = side(
            [vec![span("x", bold)], vec![], vec![], vec![]],
            DyeColor::Black,
            false,
        );
        let img = draw_sign_text(&font, &s, SIGN_LAYOUT, 1).unwrap();
        let xs: Vec<u32> = ink(&img, 0, 12).iter().map(|p| p.0).collect();
        // Width 7 → pen at floor(47 − 3.5) = 43; box 43..47 and again 44..48.
        assert_eq!((xs.iter().min(), xs.iter().max()), (Some(&43), Some(&48)));
    }

    #[test]
    fn rules_and_supersampling() {
        let font = Font::empty();
        let under = TextStyle {
            underlined: true,
            strikethrough: true,
            ..TextStyle::default()
        };
        let s = side(
            [vec![span("x", under)], vec![], vec![], vec![]],
            DyeColor::Black,
            false,
        );
        let img = draw_sign_text(&font, &s, SIGN_LAYOUT, 2).unwrap();
        assert_eq!((img.width, img.height), (188, 88));
        // Underline at font row 2 + 8 = 10 → texel rows 20, 21, from pen − 1 = 43 → 86.
        assert_eq!(img.pixel(86, 20)[3], 255);
        assert_eq!(img.pixel(85, 20)[3], 0);
        assert_eq!(img.pixel(86, 22)[3], 0);
        // Strikethrough at font rows 5.5–6.5 → texel rows 11, 12.
        assert_eq!(img.pixel(90, 11)[3], 255);
        assert_eq!(img.pixel(90, 13)[3], 0);
        assert_eq!(supersampling(&font, &[&s]), 1);
    }
}
