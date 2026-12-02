//! The Graphite theme (ADR 0023): colours, bundled fonts, the type scale, the egui style,
//! and the few shared widgets every screen uses (banner, section title, primary button,
//! segmented control, tabs, notes).
//!
//! Every colour in the app comes from here. Square corners, 1 px rules, no shadows, white as
//! the only accent.

use egui::epaint::text::VariationCoords;
use egui::{
    Color32, CornerRadius, FontData, FontFamily, FontId, FontInsert, FontPriority, FontTweak,
    InsertFontFamily, Margin, Response, RichText, Sense, Shadow, Stroke, TextStyle, Ui, Vec2,
};

/// Window background.
pub const BG: Color32 = Color32::from_rgb(0x0d, 0x0d, 0x0e);
/// Side panels, bars and popups.
pub const PANEL: Color32 = Color32::from_rgb(0x13, 0x13, 0x15);
/// Text fields, sliders' rails and other inputs.
pub const FIELD: Color32 = Color32::from_rgb(0x18, 0x18, 0x1b);
/// Hovered widgets.
pub const RAISED: Color32 = Color32::from_rgb(0x20, 0x20, 0x24);
/// Rules and panel edges.
pub const LINE: Color32 = Color32::from_rgb(0x27, 0x27, 0x2b);
/// Button and field outlines.
pub const LINE_STRONG: Color32 = Color32::from_rgb(0x3a, 0x3a, 0x40);
/// Text.
pub const INK: Color32 = Color32::from_rgb(0xec, 0xec, 0xe9);
/// Secondary text: labels, units, section titles.
pub const DIM: Color32 = Color32::from_rgb(0x86, 0x86, 0x8c);
/// Disabled text and quiet marks.
pub const FAINT: Color32 = Color32::from_rgb(0x55, 0x55, 0x5b);
/// Errors.
pub const ERROR: Color32 = Color32::from_rgb(0xf0, 0x5a, 0x5a);
/// Warnings, and keyframes on the timeline.
pub const WARN: Color32 = Color32::from_rgb(0xe8, 0xb0, 0x4a);

/// The banner word on the Home screen: "ray" in Greek, in capitals (which drop the accent
/// and breathing of ἀκτίς).
pub const BANNER: &str = "ΑΚΤΙΣ";

/// The banner's font family (GFS Didot, Greek and Latin only).
pub const BANNER_FAMILY: &str = "banner";
/// Inter at weight 600, for headings and strong text.
pub const STRONG_FAMILY: &str = "strong";

const INTER: &[u8] = include_bytes!("../assets/fonts/Inter-Variable.ttf");
const MONO: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono-Variable.ttf");
const BANNER_FONT: &[u8] = include_bytes!("../assets/fonts/GFSDidot-Regular-GreekLatin.ttf");

/// Installs the fonts and the dark Graphite style. The app has no light theme.
pub fn install(ctx: &egui::Context) {
    install_fonts(ctx);
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.style_mut_of(egui::Theme::Dark, apply);
}

/// A variable font at one weight.
fn weighted(bytes: &'static [u8], wght: f32) -> FontData {
    FontData::from_static(bytes).tweak(FontTweak {
        coords: VariationCoords::new([("wght", wght)]),
        ..FontTweak::default()
    })
}

fn install_fonts(ctx: &egui::Context) {
    use FontPriority::{Highest, Lowest};
    // Inter and JetBrains Mono go in front of egui's own fonts, which stay as fallbacks
    // (emoji, symbols Inter lacks).
    ctx.add_font(FontInsert::new(
        "Inter",
        weighted(INTER, 400.0),
        vec![InsertFontFamily {
            family: FontFamily::Proportional,
            priority: Highest,
        }],
    ));
    ctx.add_font(FontInsert::new(
        "JetBrains Mono",
        weighted(MONO, 400.0),
        vec![InsertFontFamily {
            family: FontFamily::Monospace,
            priority: Highest,
        }],
    ));
    ctx.add_font(FontInsert::new(
        "Inter SemiBold",
        weighted(INTER, 600.0),
        vec![InsertFontFamily {
            family: FontFamily::Name(STRONG_FAMILY.into()),
            priority: Highest,
        }],
    ));
    ctx.add_font(FontInsert::new(
        "GFS Didot",
        FontData::from_static(BANNER_FONT),
        vec![InsertFontFamily {
            family: FontFamily::Name(BANNER_FAMILY.into()),
            priority: Highest,
        }],
    ));
    // Characters the named families lack fall back to Inter.
    for family in [STRONG_FAMILY, BANNER_FAMILY] {
        ctx.add_font(FontInsert::new(
            &format!("Inter ({family})"),
            weighted(INTER, 400.0),
            vec![InsertFontFamily {
                family: FontFamily::Name(family.into()),
                priority: Lowest,
            }],
        ));
    }
}

fn widget(
    fill: Color32,
    weak: Color32,
    stroke: Color32,
    fg: Color32,
) -> egui::style::WidgetVisuals {
    egui::style::WidgetVisuals {
        bg_fill: fill,
        weak_bg_fill: weak,
        bg_stroke: Stroke::new(1.0, stroke),
        corner_radius: CornerRadius::ZERO,
        fg_stroke: Stroke::new(1.0, fg),
        expansion: 0.0,
    }
}

/// The Graphite style.
fn apply(style: &mut egui::Style) {
    use egui::FontFamily::{Monospace, Proportional};
    style.text_styles = [
        (TextStyle::Small, FontId::new(11.0, Proportional)),
        (TextStyle::Body, FontId::new(13.0, Proportional)),
        (TextStyle::Button, FontId::new(13.0, Proportional)),
        (TextStyle::Monospace, FontId::new(12.0, Monospace)),
        (
            TextStyle::Heading,
            FontId::new(15.0, FontFamily::Name(STRONG_FAMILY.into())),
        ),
    ]
    .into();

    let s = &mut style.spacing;
    s.item_spacing = Vec2::new(8.0, 6.0);
    s.button_padding = Vec2::new(10.0, 3.0);
    s.interact_size = Vec2::new(40.0, 22.0);
    s.window_margin = Margin::same(16);
    s.menu_margin = Margin::same(4);
    s.indent = 14.0;
    s.slider_width = 130.0;
    s.slider_rail_height = 2.0;
    s.combo_width = 130.0;
    s.text_edit_width = 180.0;
    s.icon_width = 13.0;
    s.icon_width_inner = 7.0;
    s.icon_spacing = 6.0;

    let v = &mut style.visuals;
    v.dark_mode = true;
    v.override_text_color = None;
    v.weak_text_color = Some(DIM);
    v.widgets.noninteractive = widget(PANEL, PANEL, LINE, INK);
    v.widgets.inactive = widget(FIELD, Color32::TRANSPARENT, LINE_STRONG, INK);
    v.widgets.hovered = widget(RAISED, RAISED, DIM, INK);
    v.widgets.active = widget(LINE_STRONG, LINE_STRONG, INK, INK);
    v.widgets.open = widget(RAISED, RAISED, DIM, INK);
    v.selection.bg_fill = LINE_STRONG;
    v.selection.stroke = Stroke::new(1.0, INK);
    v.hyperlink_color = INK;
    v.faint_bg_color = Color32::from_rgb(0x11, 0x11, 0x13);
    v.extreme_bg_color = FIELD;
    v.text_edit_bg_color = Some(FIELD);
    v.code_bg_color = FIELD;
    v.warn_fg_color = WARN;
    v.error_fg_color = ERROR;
    v.window_corner_radius = CornerRadius::ZERO;
    v.window_shadow = Shadow::NONE;
    v.window_fill = PANEL;
    v.window_stroke = Stroke::new(1.0, LINE_STRONG);
    v.window_highlight_topmost = false;
    v.menu_corner_radius = CornerRadius::ZERO;
    v.panel_fill = PANEL;
    v.popup_shadow = Shadow::NONE;
    v.collapsing_header_frame = false;
    v.indent_has_left_vline = false;
    v.striped = false;
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Rect { aspect_ratio: 0.5 };
    v.text_cursor.stroke = Stroke::new(1.0, INK);
}

/// The Home banner at `size` points.
pub fn banner(size: f32) -> RichText {
    RichText::new(BANNER)
        .family(FontFamily::Name(BANNER_FAMILY.into()))
        .size(size)
        .extra_letter_spacing(size * BANNER_TRACKING)
        .color(INK)
}

/// Letter spacing of the banner, as a fraction of its size: capitals read better spaced out.
const BANNER_TRACKING: f32 = 0.12;

/// Text in the strong (SemiBold) face.
pub fn strong(text: impl Into<String>) -> RichText {
    RichText::new(text).family(FontFamily::Name(STRONG_FAMILY.into()))
}

/// Numbers and sizes: monospace, so columns of figures line up.
pub fn num(text: impl Into<String>) -> RichText {
    RichText::new(text).monospace()
}

/// A section title: small dim text with space above. Replaces headings and group frames.
pub fn section(ui: &mut Ui, title: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(title).color(DIM));
    ui.add_space(2.0);
}

/// A 1 px rule across the panel, with a little space around it.
pub fn rule(ui: &mut Ui) {
    ui.add_space(4.0);
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 1.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, LINE);
    ui.add_space(4.0);
}

/// The main action of a screen or dialog: filled white with dark text.
pub fn primary(text: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).color(BG))
        .fill(INK)
        .stroke(Stroke::new(1.0, INK))
}

/// A row of joined choices; the chosen one is inverted. Returns whether the value changed.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let mut changed = false;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.horizontal(|ui| {
            // Inside a right-to-left layout, `horizontal` runs right to left too.
            let rtl = ui.layout().prefer_right_to_left();
            let ordered: Vec<&(T, &str)> = if rtl {
                options.iter().rev().collect()
            } else {
                options.iter().collect()
            };
            for (option, label) in ordered {
                let on = *value == *option;
                let text = if on {
                    RichText::new(*label).color(BG)
                } else {
                    RichText::new(*label).color(DIM)
                };
                let button = egui::Button::new(text)
                    .fill(if on { INK } else { Color32::TRANSPARENT })
                    .stroke(Stroke::new(1.0, if on { INK } else { LINE_STRONG }));
                if ui.add(button).clicked() && !on {
                    *value = *option;
                    changed = true;
                }
            }
        });
    });
    changed
}

/// Text tabs across the full width with a 2 px underline on the chosen one.
pub fn tabs<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) {
    let width = ui.available_width();
    let each = width / options.len().max(1) as f32;
    let height = 32.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, LINE));
    for (i, (option, label)) in options.iter().enumerate() {
        let tab = egui::Rect::from_min_size(
            egui::pos2(rect.left() + each * i as f32, rect.top()),
            Vec2::new(each, height),
        );
        let response = ui.interact(tab, ui.scope_id().with(("tab", i)), Sense::click());
        let on = *value == *option;
        if response.clicked() {
            *value = *option;
        }
        let color = if on || response.hovered() { INK } else { DIM };
        painter.text(
            tab.center(),
            egui::Align2::CENTER_CENTER,
            *label,
            FontId::new(13.0, FontFamily::Proportional),
            color,
        );
        if on {
            painter.hline(tab.x_range(), tab.bottom() - 1.0, Stroke::new(2.0, INK));
        }
    }
}

/// An error line.
pub fn error(ui: &mut Ui, text: impl Into<RichText>) -> Response {
    ui.colored_label(ERROR, text)
}

/// A warning line.
pub fn warn(ui: &mut Ui, text: impl Into<RichText>) -> Response {
    ui.colored_label(WARN, text)
}

/// A frame for bars and panels: panel fill, the given margins, no stroke.
pub fn bar_frame(margin: Margin) -> egui::Frame {
    egui::Frame::new().fill(PANEL).inner_margin(margin)
}

/// A text link used as a tab (Home's Projects / Minecraft): ink when chosen, with a 1 px
/// underline; dim otherwise.
pub fn nav_tab(ui: &mut Ui, on: bool, label: &str) -> Response {
    let color = if on { INK } else { DIM };
    let response =
        ui.add(egui::Label::new(RichText::new(label).color(color)).sense(Sense::click()));
    if on {
        let r = response.rect;
        ui.painter()
            .hline(r.x_range(), r.bottom() + 3.0, Stroke::new(1.0, INK));
    } else if response.hovered() {
        ui.painter().hline(
            response.rect.x_range(),
            response.rect.bottom() + 3.0,
            Stroke::new(1.0, DIM),
        );
    }
    response
}

/// Fills `rect` with an outlined empty box: where a thumbnail or image will go.
pub fn placeholder(ui: &Ui, rect: egui::Rect) {
    ui.painter().rect(
        rect,
        0.0,
        FIELD,
        Stroke::new(1.0, LINE),
        egui::StrokeKind::Inside,
    );
}

/// Width of the label column in panel rows (points).
pub const LABEL_WIDTH: f32 = 88.0;
/// Width kept for a slider's value box (points).
const VALUE_WIDTH: f32 = 56.0;

/// A panel row: a dim label in a fixed-width column, then whatever `add` draws.
pub fn row<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    ui.horizontal(|ui| {
        let height = ui.spacing().interact_size.y;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(LABEL_WIDTH, height), Sense::hover());
        ui.painter().text(
            rect.left_center(),
            egui::Align2::LEFT_CENTER,
            label,
            FontId::new(13.0, FontFamily::Proportional),
            DIM,
        );
        add(ui)
    })
}

/// A slider sized to the rest of the row, leaving room for its value box.
pub fn slider(ui: &mut Ui, slider: egui::Slider<'_>) -> Response {
    let width = (ui.available_width() - VALUE_WIDTH - ui.spacing().item_spacing.x).max(60.0);
    ui.spacing_mut().slider_width = width;
    ui.add(slider)
}

/// Width of the workspace's left panel (points).
pub const SIDE_WIDTH: f32 = 264.0;
/// Width of the Inspector (points).
pub const INSPECTOR_WIDTH: f32 = 288.0;

/// The frame of a side panel: panel fill and a 12 point margin.
pub fn side_frame() -> egui::Frame {
    bar_frame(Margin::symmetric(12, 8))
}
