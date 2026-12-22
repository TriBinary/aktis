//! The Graphite theme (ADR 0023): colours, bundled fonts, the type scale, the egui style,
//! and the few shared widgets every screen uses (banner, section title, primary button,
//! segmented control, tabs, notes).
//!
//! Every colour in the app comes from here. Square corners, 1 px rules, no shadows, white as
//! the only accent.
//!
//! Motion is short and quiet: hover fades, sliding tab and segment highlights, fading
//! screens and dialogs, all within [`MOTION`] seconds and all off with "Reduce motion".

use egui::epaint::text::VariationCoords;
use egui::{
    Color32, CornerRadius, CursorIcon, FontData, FontFamily, FontId, FontInsert, FontPriority,
    FontTweak, Id, InsertFontFamily, Margin, Response, RichText, Role, Sense, Shadow, Stroke,
    TextStyle, Ui, Vec2, WidgetInfo,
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
/// Curves of the timeline's graph editor (M20): x, y and z of a vector in the first three,
/// then more for further scalar curves.
pub const CURVES: [Color32; 6] = [
    Color32::from_rgb(0xe0, 0x6c, 0x6c),
    Color32::from_rgb(0x7c, 0xc4, 0x6a),
    Color32::from_rgb(0x6a, 0x9c, 0xe0),
    WARN,
    Color32::from_rgb(0xc0, 0x84, 0xe0),
    Color32::from_rgb(0x5c, 0xc8, 0xc0),
];
/// The viewport gizmo's x, y and z arrows (M20): the graph editor's x, y and z colours.
pub const AXES: [Color32; 3] = [CURVES[0], CURVES[1], CURVES[2]];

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
/// Noto Sans SC, regular, cut to GB2312 and the Chinese table (M23 task 5, ADR 0053).
const CJK_FONT: &[u8] = include_bytes!("../assets/fonts/NotoSansSC-Regular-GB2312.ttf");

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
    // Chinese (M23 task 5, ADR 0053): last in every family, in every language, so Chinese
    // project and world names show too.
    ctx.add_font(FontInsert::new(
        "Noto Sans SC",
        FontData::from_static(CJK_FONT),
        [
            FontFamily::Proportional,
            FontFamily::Monospace,
            FontFamily::Name(STRONG_FAMILY.into()),
            FontFamily::Name(BANNER_FAMILY.into()),
        ]
        .into_iter()
        .map(|family| InsertFontFamily {
            family,
            priority: Lowest,
        })
        .collect(),
    ));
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
    v.code.bg_color = FIELD;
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
    v.grid.striped = false;
    v.table.striped = false;
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Rect { aspect_ratio: 0.5 };
    v.text_cursor.stroke = Stroke::new(1.0, INK);

    style.animation_time = MOTION;
}

/// How long the UI's animations take (seconds): egui's `Style::animation_time`, which
/// "Reduce motion" sets to 0.
pub const MOTION: f32 = 0.12;
/// Hover and press fades, as a fraction of [`MOTION`].
const HOVER_FRACTION: f32 = 0.67;
/// How far a dialog rises while it fades in (points).
const RISE: f32 = 4.0;

/// Turns the UI's animations off (`true`) or back on: egui's own (popups, collapsing
/// sections, scrolling) and every one in this module.
pub fn set_reduce_motion(ctx: &egui::Context, reduce: bool) {
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        style.animation_time = if reduce { 0.0 } else { MOTION };
        style.scroll_animation = if reduce {
            egui::style::ScrollAnimation::none()
        } else {
            egui::style::ScrollAnimation::default()
        };
    });
}

/// The animation length now (0 with "Reduce motion").
fn motion(ctx: &egui::Context) -> f32 {
    ctx.global_style().animation_time
}

/// 0 → 1 as `on` turns on, eased out; back as it turns off. Hover-speed.
pub fn fade(ctx: &egui::Context, id: Id, on: bool) -> f32 {
    ctx.animate_bool_with_time_and_easing(
        id,
        on,
        motion(ctx) * HOVER_FRACTION,
        egui::emath::easing::cubic_out,
    )
}

/// A value that glides to `target` over [`MOTION`], eased out. The first call returns
/// `target`.
pub fn glide(ctx: &egui::Context, id: Id, target: f32) -> f32 {
    #[derive(Clone, Copy)]
    struct Glide {
        from: f32,
        to: f32,
        start: f64,
    }
    let now = ctx.input(|i| i.time);
    let duration = motion(ctx);
    let progress = |g: &Glide| {
        if duration <= 0.0 {
            1.0
        } else {
            (((now - g.start) as f32) / duration).clamp(0.0, 1.0)
        }
    };
    let value = |g: &Glide| {
        let t = egui::emath::easing::cubic_out(progress(g));
        g.from + (g.to - g.from) * t
    };
    let g = ctx.data_mut(|d| {
        let g = d.get_temp_mut_or(
            id,
            Glide {
                from: target,
                to: target,
                start: now,
            },
        );
        if g.to != target {
            *g = Glide {
                from: value(g),
                to: target,
                start: now,
            };
        }
        *g
    });
    if progress(&g) < 1.0 {
        ctx.request_repaint();
    }
    value(&g)
}

/// Fade-in progress (0 → 1, eased out) of something drawn under `id` since it last
/// appeared: shown this frame after not being shown the frame before.
pub fn appear(ctx: &egui::Context, id: Id) -> f32 {
    let now = ctx.input(|i| i.time);
    let frame = ctx.cumulative_frame_nr();
    let start = ctx.data_mut(|d| {
        let entry = d.get_temp_mut_or(id, (now, frame));
        if entry.1 + 1 < frame {
            entry.0 = now;
        }
        entry.1 = frame;
        entry.0
    });
    ease_since(ctx, start)
}

/// Fade-in progress (0 → 1, eased out) since `key` last changed under `id`. Nothing fades
/// the first time `id` is seen.
pub fn since_change(ctx: &egui::Context, id: Id, key: u64) -> f32 {
    let now = ctx.input(|i| i.time);
    let start = ctx.data_mut(|d| {
        let entry = d.get_temp_mut_or(id, (key, f64::NEG_INFINITY));
        if entry.0 != key {
            *entry = (key, now);
        }
        entry.1
    });
    ease_since(ctx, start)
}

fn ease_since(ctx: &egui::Context, start: f64) -> f32 {
    let duration = motion(ctx);
    let age = ctx.input(|i| i.time - start) as f32;
    if duration <= 0.0 || age >= duration {
        return 1.0;
    }
    ctx.request_repaint();
    egui::emath::easing::cubic_out((age / duration).max(0.0))
}

/// Fades in whatever `ui` draws next when `key` changes (a new screen or page). Returns
/// the opacity it had, for [`Ui::set_opacity`] afterwards.
pub fn fade_in_on_change(ui: &mut Ui, id: Id, key: impl std::hash::Hash) -> f32 {
    let before = ui.opacity();
    let t = since_change(ui.ctx(), id, egui::util::hash(key));
    ui.multiply_opacity(t);
    before
}

/// A modal dialog that fades in (egui's area fade) and rises [`RISE`] points into place.
pub fn modal(ctx: &egui::Context, id: Id) -> egui::Modal {
    let rise = (1.0 - appear(ctx, id.with("appear"))) * RISE;
    egui::Modal::new(id).area(
        egui::Modal::default_area(id).anchor(egui::Align2::CENTER_CENTER, Vec2::new(0.0, rise)),
    )
}

/// Call once at the start of every frame: notes whether the keyboard (Tab, arrows) or the
/// pointer was used last, so [`focus_ring`] shows only for keyboard focus.
pub fn begin_frame(ctx: &egui::Context) {
    use egui::{Event, Key};
    let (keyboard, pointer) = ctx.input(|i| {
        let keyboard = i.events.iter().any(|e| {
            matches!(
                e,
                Event::Key {
                    key: Key::Tab
                        | Key::ArrowUp
                        | Key::ArrowDown
                        | Key::ArrowLeft
                        | Key::ArrowRight,
                    pressed: true,
                    ..
                }
            )
        });
        (keyboard, i.pointer.any_pressed())
    });
    if keyboard || pointer {
        ctx.data_mut(|d| d.insert_temp(focus_visible_id(), keyboard));
    }
}

fn focus_visible_id() -> Id {
    Id::unique("aktis_focus_visible")
}

/// Whether keyboard focus should be drawn: the keyboard moved it more recently than the
/// pointer was pressed.
pub fn focus_visible(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp(focus_visible_id()).unwrap_or(false))
}

/// A 1 pt white outline 2 pt outside `response` when it has keyboard focus. Custom-drawn
/// widgets call it; egui's own show focus with the `active` outline.
pub fn focus_ring(ui: &Ui, response: &Response) {
    if response.has_focus() && focus_visible(ui.ctx()) {
        ui.painter().rect_stroke(
            response.rect.expand(2.0),
            0.0,
            Stroke::new(1.0, INK),
            egui::StrokeKind::Inside,
        );
    }
}

/// Marks `response` as clickable: the pointing hand on hover and a focus ring.
pub fn clickable(ui: &Ui, response: Response) -> Response {
    focus_ring(ui, &response);
    response.on_hover_cursor(CursorIcon::PointingHand)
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

/// A row of joined choices; the chosen one is inverted, and the inverted block slides to a
/// new choice. Returns whether the value changed.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let mut changed = false;
    // Keyed by the labels: two controls in one panel keep their own animation state.
    let labels: Vec<&str> = options.iter().map(|(_, l)| *l).collect();
    let id = ui.make_persistent_id(("segmented", labels));
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.horizontal(|ui| {
            let ctx = ui.ctx().clone();
            let font = FontId::new(13.0, FontFamily::Proportional);
            let padding = ui.spacing().button_padding;
            let height = ui.spacing().interact_size.y;
            // Inside a right-to-left layout, `horizontal` runs right to left too.
            let rtl = ui.layout().prefer_right_to_left();
            let mut order: Vec<usize> = (0..options.len()).collect();
            if rtl {
                order.reverse();
            }
            let mut segments = vec![None; options.len()];
            for i in order {
                let (option, label) = &options[i];
                let galley = ui
                    .painter()
                    .layout_no_wrap((*label).to_owned(), font.clone(), INK);
                let size = Vec2::new(
                    galley.size().x + 2.0 * padding.x,
                    (galley.size().y + 2.0 * padding.y).max(height),
                );
                let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                let on = *value == *option;
                response.widget_info(|| WidgetInfo::selected(Role::Button, true, on, *label));
                let response = clickable(ui, response);
                if response.clicked() && !on {
                    *value = *option;
                    changed = true;
                }
                segments[i] = Some((rect, response.hovered(), galley));
            }
            let segments: Vec<_> = segments.into_iter().flatten().collect();
            let Some(row) = segments
                .iter()
                .map(|(r, _, _)| *r)
                .reduce(|a, b| a.union(b))
            else {
                return;
            };
            let painter = ui.painter();
            // The inverted block, as offsets from the row's left edge so that moving the
            // whole row (resizing a panel) doesn't animate it.
            let chosen = options.iter().position(|(o, _)| o == value);
            let block = chosen.map(|i| {
                let r = segments[i].0;
                let left = glide(&ctx, id.with("left"), r.left() - row.left());
                let right = glide(&ctx, id.with("right"), r.right() - row.left());
                egui::Rect::from_x_y_ranges(row.left() + left..=row.left() + right, row.y_range())
            });
            for (i, (rect, hovered, _)) in segments.iter().enumerate() {
                let hover = fade(&ctx, id.with(("hover", i)), *hovered && chosen != Some(i));
                painter.rect_filled(
                    *rect,
                    0.0,
                    Color32::TRANSPARENT.lerp_to_gamma(RAISED, hover),
                );
                painter.rect_stroke(
                    *rect,
                    0.0,
                    Stroke::new(1.0, LINE_STRONG),
                    egui::StrokeKind::Inside,
                );
            }
            if let Some(block) = block {
                painter.rect(
                    block,
                    0.0,
                    INK,
                    Stroke::new(1.0, INK),
                    egui::StrokeKind::Inside,
                );
            }
            for (i, (rect, hovered, galley)) in segments.into_iter().enumerate() {
                let hover = fade(&ctx, id.with(("text", i)), hovered);
                let base = DIM.lerp_to_gamma(INK, hover);
                // The text inverts as far as the block covers it.
                let covered = block.map_or(0.0, |b| {
                    (b.intersect(rect).width().max(0.0) / rect.width().max(1.0)).clamp(0.0, 1.0)
                });
                let color = base.lerp_to_gamma(BG, covered);
                let pos = rect.center() - galley.size() / 2.0;
                painter.galley_with_override_text_color(pos, galley, color);
            }
        });
    });
    changed
}

/// Text tabs across the full width with a 2 px underline that slides to the chosen one.
pub fn tabs<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) {
    let width = ui.available_width();
    let each = width / options.len().max(1) as f32;
    let height = 32.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let labels: Vec<&str> = options.iter().map(|(_, l)| *l).collect();
    let id = ui.make_persistent_id(("tabs", labels));
    let ctx = ui.ctx().clone();
    let mut chosen = None;
    let mut hits = Vec::with_capacity(options.len());
    for (i, (option, label)) in options.iter().enumerate() {
        let tab = egui::Rect::from_min_size(
            egui::pos2(rect.left() + each * i as f32, rect.top()),
            Vec2::new(each, height),
        );
        let response = ui.interact(tab, id.with(i), Sense::click());
        let on = *value == *option;
        response.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, *label));
        let response = clickable(ui, response);
        if response.clicked() {
            *value = *option;
        }
        hits.push((tab, response.hovered()));
    }
    let painter = ui.painter_at(rect.expand(3.0));
    painter.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, LINE));
    for (i, ((option, label), (tab, hovered))) in options.iter().zip(hits).enumerate() {
        let on = *value == *option;
        if on {
            chosen = Some(i);
        }
        let t = fade(&ctx, id.with(("hover", i)), on || hovered);
        painter.text(
            tab.center(),
            egui::Align2::CENTER_CENTER,
            *label,
            FontId::new(13.0, FontFamily::Proportional),
            DIM.lerp_to_gamma(INK, t),
        );
    }
    if let Some(i) = chosen {
        let left = glide(&ctx, id.with("underline"), each * i as f32);
        let x = rect.left() + left;
        painter.hline(x..=x + each, rect.bottom() - 1.0, Stroke::new(2.0, INK));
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
/// underline that grows from the centre; on hover a dim underline grows the same way.
pub fn nav_tab(ui: &mut Ui, on: bool, label: &str) -> Response {
    let id = ui.make_persistent_id(("nav_tab", label));
    let ctx = ui.ctx().clone();
    let t_on = fade(&ctx, id.with("on"), on);
    let color = DIM.lerp_to_gamma(INK, t_on);
    let response =
        ui.add(egui::Label::new(RichText::new(label).color(color)).sense(Sense::click()));
    response.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, label));
    let response = clickable(ui, response);
    let t_hover = fade(&ctx, id.with("hover"), response.hovered());
    let grow = t_on.max(t_hover);
    if grow > 0.0 {
        let r = response.rect;
        let half = r.width() * grow / 2.0;
        ui.painter().hline(
            r.center().x - half..=r.center().x + half,
            r.bottom() + 3.0,
            Stroke::new(1.0, DIM.lerp_to_gamma(INK, t_on)),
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
/// Width kept for a slider's value box (points) until it has been drawn once.
const VALUE_WIDTH: f32 = 56.0;

/// A panel row: a dim label in a fixed-width column, then whatever `add` draws. The label
/// is a real label, so screen readers read it before the control.
pub fn row<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    ui.horizontal(|ui| {
        let height = ui.spacing().interact_size.y;
        ui.allocate_ui_with_layout(
            Vec2::new(LABEL_WIDTH, height),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_size(Vec2::new(LABEL_WIDTH, height));
                ui.add(egui::Label::new(RichText::new(label).color(DIM)).truncate());
            },
        );
        add(ui)
    })
}

/// A slider sized to the rest of the row, leaving room for its value box. The box's width
/// is the widest it has been drawn (a suffix or a named value can pass `VALUE_WIDTH`), so
/// the slider fits its row and its rail doesn't change length as the value text does.
pub fn slider(ui: &mut Ui, slider: egui::Slider<'_>) -> Response {
    // The slider's own id is the next auto id, so this stays put from frame to frame.
    let key = ui.next_auto_id().with("value_width");
    let spacing = ui.spacing().item_spacing.x;
    let value = ui
        .data(|d| d.get_temp::<f32>(key))
        .unwrap_or(VALUE_WIDTH + spacing);
    let width = (ui.available_width() - value).max(60.0);
    ui.spacing_mut().slider_width = width;
    let response = ui.add(slider);
    let drawn = response.rect.width() - width;
    if drawn > value {
        ui.data_mut(|d| d.insert_temp(key, drawn));
    }
    response
}

/// Runs `add` in a child whose overflow is clipped instead of widening `ui`. A resizable
/// panel keeps its content's width, so one row wider than the panel would otherwise widen
/// it for good, and controls that fill the row (sliders, rules) then widen it again.
pub fn no_widen<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let max = ui.available_rect_before_wrap();
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("no_widen")
            .max_rect(max)
            .layout(*ui.layout()),
    );
    child.shrink_clip_rect(max);
    let out = add(&mut child);
    let mut used = child.min_rect();
    used.max.x = used.max.x.min(max.max.x);
    ui.advance_cursor_after_rect(used);
    out
}

/// Width of the Inspector (points).
pub const INSPECTOR_WIDTH: f32 = 288.0;

/// `name` cut to `max` characters with an ellipsis (tab labels).
pub fn short_name(name: &str, max: usize) -> String {
    if name.chars().count() <= max {
        return name.to_owned();
    }
    let mut s: String = name.chars().take(max.saturating_sub(1)).collect();
    s.push('…');
    s
}

/// The docked workspace's look (M21 task 7a): tab bars on the window background, panel
/// fill under the tabs, thin rules between panes.
pub fn dock_style(style: &egui::Style) -> egui_dock::Style {
    let mut s = egui_dock::Style::from_egui(style);
    s.dock_area_padding = None;
    s.main_surface_border_stroke = egui::Stroke::NONE;
    s.tab_bar.bg_fill = BG;
    s.tab_bar.hline_color = LINE;
    s.tab_bar.corner_radius = egui::CornerRadius::ZERO;
    s.separator.width = 1.0;
    s.separator.color_idle = LINE;
    s.separator.color_hovered = LINE_STRONG;
    s.separator.color_dragged = DIM;
    s.tab.tab_body.bg_fill = PANEL;
    s.tab.tab_body.stroke = egui::Stroke::NONE;
    s.tab.tab_body.inner_margin = Margin::ZERO;
    s.tab.tab_body.corner_radius = egui::CornerRadius::ZERO;
    s.tab.active.bg_fill = PANEL;
    s.tab.active.text_color = INK;
    s.tab.focused.bg_fill = PANEL;
    s.tab.focused.text_color = INK;
    s.tab.inactive.bg_fill = BG;
    s.tab.inactive.text_color = DIM;
    s.tab.hovered.bg_fill = RAISED;
    s.tab.hovered.text_color = INK;
    for t in [
        &mut s.tab.active,
        &mut s.tab.focused,
        &mut s.tab.inactive,
        &mut s.tab.hovered,
    ] {
        t.outline_color = Color32::TRANSPARENT;
        t.corner_radius = egui::CornerRadius::ZERO;
    }
    s.buttons.close_tab_color = DIM;
    s.buttons.close_tab_active_color = INK;
    s.buttons.close_tab_bg_fill = RAISED;
    s
}

/// The frame of a side panel: panel fill and a 12 point margin.
pub fn side_frame() -> egui::Frame {
    bar_frame(Margin::symmetric(12, 8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_names_end_in_an_ellipsis() {
        assert_eq!(short_name("Castle", 18), "Castle");
        assert_eq!(short_name("A very long project name", 10), "A very lo…");
        assert_eq!(short_name("Жёлтый замок", 6), "Жёлты…");
    }

    /// Runs one frame at `time` seconds and returns what `f` returns.
    fn frame<R>(ctx: &egui::Context, time: f64, mut f: impl FnMut(&egui::Context) -> R) -> R {
        let mut out = None;
        let input = egui::RawInput {
            time: Some(time),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| out = Some(f(ui.ctx())));
        output.textures_delta.clear();
        out.expect("the frame ran")
    }

    /// Every character of the Chinese table (M23 task 5) has a glyph in the bundled fonts,
    /// in body, strong and monospace text, so none shows as a hollow box.
    #[test]
    fn the_chinese_table_has_every_glyph() {
        let ctx = egui::Context::default();
        install(&ctx);
        frame(&ctx, 0.0, |_| ());
        let table = include_str!("strings/zh_hans.rs");
        let chars: std::collections::BTreeSet<char> = table
            .chars()
            .filter(|c| !c.is_ascii() && !c.is_whitespace())
            .collect();
        assert!(chars.len() > 500, "the table has Chinese text");
        let fonts = [
            FontId::new(13.0, FontFamily::Proportional),
            FontId::new(15.0, FontFamily::Name(STRONG_FAMILY.into())),
            FontId::new(12.0, FontFamily::Monospace),
        ];
        // The check can fail: a character outside the cut has no glyph.
        assert!(!ctx.fonts_mut(|f| f.has_glyph(&fonts[0], '\u{20000}')));
        let missing: Vec<char> = ctx.fonts_mut(|f| {
            chars
                .iter()
                .copied()
                .filter(|&c| fonts.iter().any(|id| !f.has_glyph(id, c)))
                .collect()
        });
        assert!(missing.is_empty(), "no glyph for {missing:?}");
    }

    #[test]
    fn glide_starts_at_its_target_then_eases_to_a_new_one() {
        let ctx = egui::Context::default();
        let id = Id::unique("glide");
        assert_eq!(frame(&ctx, 0.0, |c| glide(c, id, 10.0)), 10.0);
        assert_eq!(frame(&ctx, 1.0, |c| glide(c, id, 20.0)), 10.0);
        let mid = frame(&ctx, 1.0 + f64::from(MOTION) / 2.0, |c| glide(c, id, 20.0));
        assert!(
            mid > 15.0 && mid < 20.0,
            "eased out: past halfway at half time ({mid})"
        );
        assert_eq!(frame(&ctx, 2.0, |c| glide(c, id, 20.0)), 20.0);
    }

    #[test]
    fn a_change_fades_in_but_the_first_sight_does_not() {
        let ctx = egui::Context::default();
        let id = Id::unique("change");
        assert_eq!(frame(&ctx, 0.0, |c| since_change(c, id, 1)), 1.0);
        assert_eq!(frame(&ctx, 1.0, |c| since_change(c, id, 2)), 0.0);
        assert_eq!(frame(&ctx, 2.0, |c| since_change(c, id, 2)), 1.0);
    }

    #[test]
    fn reduce_motion_skips_animations() {
        let ctx = egui::Context::default();
        install(&ctx);
        set_reduce_motion(&ctx, true);
        let id = Id::unique("reduced");
        frame(&ctx, 0.0, |c| since_change(c, id, 1));
        assert_eq!(frame(&ctx, 1.0, |c| since_change(c, id, 2)), 1.0);
        frame(&ctx, 1.0, |c| glide(c, id.with("g"), 0.0));
        assert_eq!(frame(&ctx, 1.0, |c| glide(c, id.with("g"), 5.0)), 5.0);
    }

    #[test]
    fn appear_restarts_after_a_frame_without_it() {
        let ctx = egui::Context::default();
        let id = Id::unique("appear");
        assert_eq!(frame(&ctx, 0.0, |c| appear(c, id)), 0.0);
        assert_eq!(frame(&ctx, 1.0, |c| appear(c, id)), 1.0);
        frame(&ctx, 2.0, |_| ());
        assert_eq!(frame(&ctx, 3.0, |c| appear(c, id)), 0.0);
    }

    /// A slider whose value box is wider than `VALUE_WIDTH` ("8.0 blocks") fits its row and
    /// doesn't widen a resizable side panel. The panel keeps its content's width and the
    /// slider filled the panel again, so it used to grow every frame.
    #[test]
    fn a_wide_slider_value_does_not_grow_its_panel() {
        let ctx = egui::Context::default();
        install(&ctx);
        let mut value = 8.0_f32;
        let mut width = 0.0;
        let mut overflow = 0.0;
        let mut row_right = 0.0;
        for i in 0..30 {
            let input = egui::RawInput {
                time: Some(f64::from(i) / 60.0),
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 800.0),
                )),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let panel = egui::Panel::right("panel")
                    .default_size(INSPECTOR_WIDTH)
                    .frame(bar_frame(Margin::ZERO))
                    .show(ui, |ui| {
                        // As the Inspector lays out a row.
                        no_widen(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    egui::Frame::new()
                                        .inner_margin(Margin::symmetric(12, 4))
                                        .show(ui, |ui| {
                                            let row = row(ui, "Clarity", |ui| {
                                                slider(
                                                    ui,
                                                    egui::Slider::new(&mut value, 0.5..=64.0)
                                                        .suffix(" blocks"),
                                                )
                                            });
                                            row_right = row.response.rect.right();
                                        });
                                });
                        });
                    })
                    .response
                    .rect;
                width = panel.width();
                // Past the frame's 12 point margin.
                overflow = row_right - (panel.right() - 12.0);
            });
            output.textures_delta.clear();
        }
        assert!(
            width <= INSPECTOR_WIDTH + 1.0,
            "the panel grew to {width} (from {INSPECTOR_WIDTH})"
        );
        assert!(overflow <= 0.5, "the row overflows by {overflow}");
    }
}
