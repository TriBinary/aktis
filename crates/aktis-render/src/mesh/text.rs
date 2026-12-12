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
use aktis_world::{SignText, TextAlign, TextDisplay, TextSpan, TextStyle};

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
            draw_line(&mut canvas, font, line, x0 + dx, top + dy, |_| opaque(dark));
        }
        draw_line(&mut canvas, font, line, x0, top, |s| {
            opaque(s.style.color.unwrap_or(default))
        });
    }
    Some(img)
}

/// Texels per font px for `side`: enough for the finest glyph used (a pack with 16 px
/// glyphs in an 8 px font gets 2), at most 4.
pub(crate) fn supersampling(font: &Font, sides: &[&SignText]) -> u32 {
    supersampling_of(font, sides.iter().flat_map(|s| s.lines.iter().flatten()))
}

/// [`supersampling`] for any spans.
pub(crate) fn supersampling_of<'a>(font: &Font, spans: impl Iterator<Item = &'a TextSpan>) -> u32 {
    let finest = spans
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

/// Font px from one text display line's top to the next.
pub(crate) const DISPLAY_LINE_HEIGHT: u32 = 10;

/// A text display's picture: the image and the size of its text block in font px.
#[derive(Debug, Clone)]
pub(crate) struct DisplayPicture {
    /// The image: font px `[-1, width + 1) × [-1, height + 1)`, `k` texels per font px
    /// (the background fills `[-1, width) × [-1, height)`; the extra column and row hold
    /// the shadow and bold overhang).
    pub(crate) img: RgbaImage,
    /// Width of the widest line (font px).
    pub(crate) width: f32,
    /// Lines × [`DISPLAY_LINE_HEIGHT`].
    pub(crate) height: f32,
}

/// Splits `spans` into lines at `\n` and so that no line is wider than `max` font px:
/// at the last space that fits (the space is dropped), else before the character that
/// doesn't fit.
pub(crate) fn wrap(font: &Font, spans: &[TextSpan], max: f32) -> Vec<Vec<TextSpan>> {
    let mut lines: Vec<Vec<(char, TextStyle)>> = Vec::new();
    let mut cur: Vec<(char, TextStyle)> = Vec::new();
    let mut width = 0.0f32;
    let mut last_space: Option<usize> = None;
    let adv = |c: char, st: TextStyle| advance(font.glyph_or_missing(c), st.bold);
    for span in spans {
        for c in span.text.chars() {
            let st = span.style;
            if c == '\n' {
                lines.push(std::mem::take(&mut cur));
                (width, last_space) = (0.0, None);
                continue;
            }
            let a = adv(c, st);
            if width + a > max && !cur.is_empty() {
                if c == ' ' {
                    // The space that overflows is the break.
                    lines.push(std::mem::take(&mut cur));
                    (width, last_space) = (0.0, None);
                    continue;
                }
                let rest = match last_space {
                    Some(i) => {
                        let rest = cur.split_off(i + 1);
                        cur.pop();
                        rest
                    }
                    None => Vec::new(),
                };
                lines.push(std::mem::replace(&mut cur, rest));
                width = cur.iter().map(|&(c, st)| adv(c, st)).sum();
                last_space = None;
            }
            if c == ' ' {
                last_space = Some(cur.len());
            }
            cur.push((c, st));
            width += a;
        }
    }
    lines.push(cur);
    lines
        .into_iter()
        .map(|line| {
            let mut out: Vec<TextSpan> = Vec::new();
            for (c, style) in line {
                match out.last_mut() {
                    Some(s) if s.style == style => s.text.push(c),
                    _ => out.push(TextSpan {
                        text: c.to_string(),
                        style,
                    }),
                }
            }
            out
        })
        .collect()
}

/// Draws a text display (wrapped at its line width, aligned, with its background, text
/// opacity and shadow); `None` if it has no text. White is the default text colour; the
/// shadow is the text colour × 0.25, one font px right and down.
pub(crate) fn draw_text_display(font: &Font, d: &TextDisplay, k: u32) -> Option<DisplayPicture> {
    if d.text.iter().all(|s| s.text.trim().is_empty()) {
        return None;
    }
    let lines = wrap(font, &d.text, d.line_width as f32);
    let widths: Vec<f32> = lines.iter().map(|l| line_width(font, l)).collect();
    let width = widths.iter().copied().fold(0.0, f32::max).ceil();
    let height = (lines.len() as u32 * DISPLAY_LINE_HEIGHT) as f32;
    let (iw, ih) = (width as u32 + 2, height as u32 + 2);
    let mut img = RgbaImage::new(iw * k, ih * k);
    let mut canvas = Canvas { img: &mut img, k };
    let bg = if d.default_background {
        0x4000_0000
    } else {
        d.background
    };
    let [a, r, g, b] = bg.to_be_bytes();
    if a > 0 {
        canvas.fill(0.0, 0.0, width + 1.0, height + 1.0, [r, g, b, a]);
    }
    let alpha = d.text_opacity;
    for (i, (line, w)) in lines.iter().zip(&widths).enumerate() {
        let x = 1.0
            + match d.alignment {
                TextAlign::Left => 0.0,
                TextAlign::Center => ((width - w) / 2.0).floor(),
                TextAlign::Right => width - w,
            };
        let y = 1.0 + (i as u32 * DISPLAY_LINE_HEIGHT) as f32;
        let color = |s: &TextSpan| s.style.color.unwrap_or([255; 3]);
        if d.shadow {
            draw_line(&mut canvas, font, line, x + 1.0, y + 1.0, |s| {
                let c = color(s).map(|c| (f32::from(c) * 0.25) as u8);
                [c[0], c[1], c[2], alpha]
            });
        }
        draw_line(&mut canvas, font, line, x, y, |s| {
            let c = color(s);
            [c[0], c[1], c[2], alpha]
        });
    }
    Some(DisplayPicture { img, width, height })
}

fn opaque(c: [u8; 3]) -> [u8; 4] {
    [c[0], c[1], c[2], 255]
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
    color: impl Fn(&TextSpan) -> [u8; 4],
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
            let rgba = c;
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
    color: [u8; 4],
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
                [tint(0), tint(1), tint(2), tint(3)],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn texts(lines: &[Vec<TextSpan>]) -> Vec<String> {
        lines.iter().map(|l| aktis_world::plain_text(l)).collect()
    }

    #[test]
    fn display_text_wraps_at_spaces_newlines_and_long_words() {
        // Every character of the empty font advances 6, a space too.
        let font = Font::empty();
        let plain = TextStyle::default();
        let bold = TextStyle {
            bold: true,
            ..plain
        };
        let lines = wrap(&font, &[span("xx xx", plain), span(" xx", bold)], 30.0);
        assert_eq!(texts(&lines), ["xx xx", "xx"]);
        assert_eq!(lines[1][0].style, bold, "styles survive the break");
        assert_eq!(
            texts(&wrap(&font, &[span("xxxxxxx", plain)], 30.0)),
            ["xxxxx", "xx"]
        );
        assert_eq!(
            texts(&wrap(&font, &[span("x\nx", plain)], 200.0)),
            ["x", "x"]
        );
        assert_eq!(
            texts(&wrap(&font, &[span("xxxxx xx", plain)], 30.0)),
            ["xxxxx", "xx"]
        );
    }

    fn text_display(text: &str) -> TextDisplay {
        TextDisplay {
            text: vec![span(text, TextStyle::default())],
            line_width: 200,
            background: 0x4000_0000,
            default_background: false,
            text_opacity: 255,
            shadow: false,
            see_through: false,
            alignment: TextAlign::Center,
            brightness: None,
            display: aktis_world::Display {
                transformation: glam::Mat4::IDENTITY,
                billboard: aktis_world::Billboard::Fixed,
            },
        }
    }

    #[test]
    fn display_text_has_background_alignment_opacity_and_shadow() {
        let font = Font::empty();
        assert!(draw_text_display(&font, &text_display(" "), 1).is_none());
        let mut d = text_display("xx\nx");
        let pic = draw_text_display(&font, &d, 1).unwrap();
        assert_eq!((pic.width, pic.height), (12.0, 20.0));
        assert_eq!((pic.img.width, pic.img.height), (14, 22));
        // Background over [-1, 12) × [-1, 20); the last column and row stay clear.
        assert_eq!(pic.img.pixel(0, 0), [0, 0, 0, 0x40]);
        assert_eq!(pic.img.pixel(13, 5)[3], 0);
        // The second line ("x", 6 wide) is centred: its box starts at font px 3.
        let row = 1 + 10 + 1; // the missing box's second row on line 2
        assert_eq!(pic.img.pixel(1 + 3, row)[3], 255);
        assert_eq!(pic.img.pixel(1 + 2, row)[3], 0x40);
        d.alignment = TextAlign::Right;
        let pic = draw_text_display(&font, &d, 1).unwrap();
        assert_eq!(pic.img.pixel(1 + 6, row)[3], 255);
        assert_eq!(pic.img.pixel(1 + 5, row)[3], 0x40);
        // Half-opaque red text with a shadow, no background.
        let mut d = text_display("x");
        d.text[0].style.color = Some([200, 0, 0]);
        (d.text_opacity, d.shadow, d.background) = (128, true, 0);
        let pic = draw_text_display(&font, &d, 1).unwrap();
        assert_eq!(pic.img.pixel(1, 1), [200, 0, 0, 128]);
        // The shadow shows past the box's right edge: (5, 1) + (1, 1).
        assert_eq!(pic.img.pixel(1 + 5, 2), [50, 0, 0, 128]);
    }
}
