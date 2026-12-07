//! The bottom panel (M7 task 5a): Timeline and Render queue tabs. The Timeline tab is a dope
//! sheet: groups of properties with a stopwatch, value fields and ◀ ◆ ▶ per property on the
//! left, a time ruler and key diamonds on the right. Its second view, the graph editor (M20,
//! [`graph`]), draws the values as curves with Bézier handles. Editing rules live in
//! [`crate::animate`]; see `docs/subsystems/app.md` → "Timeline panel".

mod graph;

use crate::strings::{fill, tr};
use crate::theme;
use aktis_scene::Scene;
use aktis_scene::timeline::{FPS_CHOICES, Interp, Property, Timeline, Value};
use egui::{Align, Color32, Layout, Pos2, Rect, Sense, Stroke, UiBuilder, Vec2, pos2, vec2};
use serde::{Deserialize, Serialize};

use crate::animate::{self, CopiedKeys, KeyRef};
use crate::playback::Playback;

/// Height of a dope-sheet row.
const ROW_H: f32 = 22.0;
/// Width of the property column.
const LEFT_W: f32 = 480.0;
/// Width of a property name.
const NAME_W: f32 = 112.0;
/// Fixed groups in UI order; material targets and props follow with a group each.
fn groups() -> [&'static str; 12] {
    [
        tr().camera,
        tr().sun,
        tr().sky,
        tr().clouds,
        tr().weather,
        tr().night,
        tr().fog,
        tr().water,
        tr().block_light,
        tr().clip,
        tr().light_groups,
        tr().render,
    ]
}
/// Key colour on an enabled track.
const KEY_COLOR: Color32 = theme::WARN;
/// Playhead colour.
const PLAYHEAD_COLOR: Color32 = theme::INK;

/// Which tab is shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tab {
    /// The dope sheet.
    #[default]
    Timeline,
    /// Render jobs.
    Queue,
}

/// What the Timeline tab shows (M20).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sheet {
    /// Keys as marks on rows.
    #[default]
    DopeSheet,
    /// Values as curves.
    Graph,
}

/// Panel state kept in the session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PanelState {
    /// Expanded (else only the tab bar shows).
    pub open: bool,
    /// The tab shown.
    pub tab: Tab,
    /// Collapsed groups (by name).
    pub collapsed: Vec<String>,
    /// Visible time range `(start, length)` in seconds; `None` = the whole duration.
    pub view: Option<(f64, f64)>,
    /// Playback wraps from out to in.
    pub looping: bool,
    /// Dope sheet or graph editor (M20).
    pub sheet: Sheet,
    /// Properties picked for the graph (clicked names); none = every keyed track.
    #[serde(skip)]
    graph_props: Vec<Property>,
    /// A graph edit in progress.
    #[serde(skip)]
    graph_drag: Option<graph::GraphDrag>,
    /// Stopwatch off waiting for "Delete keys?".
    #[serde(skip)]
    pending_off: Option<Property>,
    /// Selected keys.
    #[serde(skip)]
    selected: Vec<KeyRef>,
    /// Keys being dragged.
    #[serde(skip)]
    drag: Option<KeyDrag>,
    /// Where a box selection started.
    #[serde(skip)]
    box_start: Option<Pos2>,
}

/// A key drag in progress: every frame rebuilds the timeline from `before`, so the keys
/// follow the pointer without drifting.
#[derive(Debug, Clone, PartialEq)]
struct KeyDrag {
    before: Timeline,
    keys: Vec<KeyRef>,
    /// Time of the key under the pointer when the drag started.
    grab_time: f64,
    /// Pointer x when the drag started.
    start_x: f32,
}

/// One key mark on a row: a key, or (on a group row) every child key at that time.
struct Mark {
    time: f64,
    interp: Interp,
    color: Color32,
    radius: f32,
    keys: Vec<KeyRef>,
    /// A `camera.position` key with constant speed on (its mode is ignored).
    constant_speed: bool,
}

impl Default for PanelState {
    fn default() -> Self {
        Self {
            open: true,
            tab: Tab::Timeline,
            collapsed: [
                tr().sun,
                tr().sky,
                tr().clouds,
                tr().weather,
                tr().night,
                tr().fog,
                tr().water,
                tr().block_light,
                tr().clip,
                tr().light_groups,
                tr().render,
            ]
            .map(String::from)
            .to_vec(),
            view: None,
            looping: false,
            sheet: Sheet::DopeSheet,
            graph_props: Vec::new(),
            graph_drag: None,
            pending_off: None,
            selected: Vec::new(),
            drag: None,
            box_start: None,
        }
    }
}

/// What happened in the panel this frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PanelResponse {
    /// The playhead moved (the camera goes back on the timeline).
    pub playhead_moved: bool,
    /// "Orbit…" was clicked.
    pub orbit: bool,
}

/// The path tracer's samples per pixel, for the Render › Samples row (M20): not a scene
/// field, so the app passes its value in and takes a changed base back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineSpp {
    /// The value now (the animated one while `engine.spp` is keyed).
    pub value: u32,
    /// Set when the row changed the base value (stopwatch off).
    pub new_base: Option<u32>,
}

/// Time ↔ x mapping of the key area.
#[derive(Debug, Clone, Copy)]
struct TimeAxis {
    left: f32,
    width: f32,
    start: f64,
    length: f64,
}

impl TimeAxis {
    fn x(&self, t: f64) -> f32 {
        self.left + ((t - self.start) / self.length) as f32 * self.width
    }

    fn t(&self, x: f32) -> f64 {
        self.start + f64::from((x - self.left) / self.width) * self.length
    }
}

/// The tab bar (with the collapse toggle). Shown open or collapsed.
pub fn tab_bar(ui: &mut egui::Ui, state: &mut PanelState, with_queue: bool) {
    ui.horizontal(|ui| {
        if icon(ui, Icon::Disclosure(state.open), true)
            .on_hover_text(if state.open {
                tr().collapse
            } else {
                tr().expand
            })
            .clicked()
        {
            state.open = !state.open;
        }
        let tabs: &[(Tab, &str)] = if with_queue {
            &[
                (Tab::Timeline, tr().timeline),
                (Tab::Queue, tr().render_queue),
            ]
        } else {
            &[(Tab::Timeline, tr().timeline)]
        };
        ui.spacing_mut().item_spacing.x = 16.0;
        for &(tab, name) in tabs {
            if theme::nav_tab(ui, state.tab == tab && state.open, name).clicked() {
                state.tab = tab;
                state.open = true;
            }
        }
    });
}

/// The open panel's content below the tab bar. `shown` is the scene at the playhead (with
/// the fly camera's override); edits go to keys or `base` through [`animate`]. With
/// `transport` the play controls and Orbit… live elsewhere (the Video workspace's transport
/// bar and Camera moves), so the header leaves them out.
#[allow(clippy::too_many_arguments)]
pub fn ui(
    ui: &mut egui::Ui,
    state: &mut PanelState,
    timeline: &mut Timeline,
    base: &mut Scene,
    playhead: &mut f64,
    shown: &Scene,
    spp: &mut EngineSpp,
    playback: &mut Playback,
    transport: bool,
) -> PanelResponse {
    let mut response = PanelResponse::default();
    match state.tab {
        // The app draws the Render queue tab (it owns the job).
        Tab::Queue => {}
        Tab::Timeline => {
            let before = *playhead;
            key_shortcuts(ui.ctx(), state, timeline, *playhead);
            response.orbit = header(ui, state, timeline, playhead, playback, transport);
            ui.separator();
            dope_sheet(ui, state, timeline, base, playhead, shown, spp);
            confirm_off(ui.ctx(), state, timeline, base, shown, spp);
            response.playhead_moved = *playhead != before;
        }
    }
    response
}

/// Play/Pause, Loop, time, frame, fps, duration, in/out, Orbit…. Returns whether Orbit…
/// was clicked.
fn header(
    ui: &mut egui::Ui,
    state: &mut PanelState,
    timeline: &mut Timeline,
    playhead: &mut f64,
    playback: &mut Playback,
    transport: bool,
) -> bool {
    ui.horizontal(|ui| {
        if !transport {
            play_controls(ui, state, timeline, playhead, playback);
            ui.separator();
        }
        let mut fps = timeline.fps;
        egui::ComboBox::from_id_salt("timeline_fps")
            .selected_text(fill(tr().fps, &[("fps", &fps)]))
            .width(70.0)
            .show_ui(ui, |ui| {
                for f in FPS_CHOICES {
                    ui.selectable_value(&mut fps, f, fill(tr().fps_n, &[("fps", &f)]));
                }
            });
        if fps != timeline.fps {
            // Keys are in seconds and stay put; the playhead moves to the nearest frame.
            timeline.fps = fps;
            *playhead = animate::snap(timeline, *playhead);
        }
        let step = 1.0 / f64::from(timeline.fps);
        ui.weak(tr().duration);
        let old_duration = timeline.duration;
        ui.add(
            egui::DragValue::new(&mut timeline.duration)
                .range(step..=3600.0)
                .speed(step)
                .suffix(" s")
                .max_decimals(3),
        );
        if timeline.duration != old_duration && timeline.out_point == old_duration {
            timeline.out_point = timeline.duration;
        }
        ui.weak(tr().in_label);
        ui.add(
            egui::DragValue::new(&mut timeline.in_point)
                .range(0.0..=timeline.out_point)
                .speed(step)
                .suffix(" s")
                .max_decimals(3),
        );
        ui.weak(tr().out);
        ui.add(
            egui::DragValue::new(&mut timeline.out_point)
                .range(timeline.in_point..=timeline.duration)
                .speed(step)
                .suffix(" s")
                .max_decimals(3),
        );
        timeline.out_point = timeline.out_point.clamp(0.0, timeline.duration);
        timeline.in_point = timeline.in_point.clamp(0.0, timeline.out_point);
        *playhead = playhead.clamp(0.0, timeline.duration);
        let orbit = !transport && {
            ui.separator();
            ui.button(tr().orbit_dots)
                .on_hover_text(tr().circle_around_a_point)
                .clicked()
        };
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            theme::segmented(
                ui,
                &mut state.sheet,
                &[
                    (Sheet::DopeSheet, tr().dope_sheet),
                    (Sheet::Graph, tr().graph),
                ],
            );
        });
        orbit
    })
    .inner
}

/// Play/Pause, Loop, time and frame.
fn play_controls(
    ui: &mut egui::Ui,
    state: &mut PanelState,
    timeline: &Timeline,
    playhead: &mut f64,
    playback: &mut Playback,
) {
    play_controls_core(ui, timeline, playhead, playback);
    ui.toggle_value(&mut state.looping, tr().loop_label)
        .on_hover_text(tr().play_backwards);
    ui.separator();
    ui.monospace(animate::format_time(*playhead, timeline.fps));
    let last = timeline.frame_at(timeline.duration);
    let mut frame = timeline.frame_at(*playhead);
    if ui
        .add(
            egui::DragValue::new(&mut frame)
                .range(0..=last)
                .prefix(tr().frame_2),
        )
        .changed()
    {
        *playhead = timeline.frame_time(frame);
    }
}

/// The Video workspace's transport bar under the viewport: to in, previous key (any
/// property), Play/Pause, next key, to the last frame before out, Loop, time and frame.
/// Returns whether the playhead moved (not counting playback itself).
pub fn transport(
    ui: &mut egui::Ui,
    state: &mut PanelState,
    timeline: &Timeline,
    playhead: &mut f64,
    playback: &mut Playback,
) -> bool {
    let before = *playhead;
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        let start = timeline.in_point;
        let end = timeline
            .frame_range()
            .last()
            .map_or(timeline.out_point, |f| timeline.frame_time(f));
        if icon(ui, Icon::ToStart, true)
            .on_hover_text(tr().to_in)
            .clicked()
        {
            *playhead = start;
        }
        let prev = animate::previous_any_key(timeline, *playhead);
        if icon(ui, Icon::Previous, prev.is_some())
            .on_hover_text(tr().previous_key)
            .clicked()
            && let Some(t) = prev
        {
            *playhead = t.clamp(0.0, timeline.duration);
        }
        play_controls_core(ui, timeline, playhead, playback);
        let next = animate::next_any_key(timeline, *playhead);
        if icon(ui, Icon::Next, next.is_some())
            .on_hover_text(tr().next_key)
            .clicked()
            && let Some(t) = next
        {
            *playhead = t.clamp(0.0, timeline.duration);
        }
        if icon(ui, Icon::ToEnd, true)
            .on_hover_text(tr().to_out)
            .clicked()
        {
            *playhead = end;
        }
        ui.separator();
        ui.toggle_value(&mut state.looping, tr().loop_label)
            .on_hover_text(tr().play_backwards);
        ui.separator();
        ui.monospace(animate::format_time(*playhead, timeline.fps));
        let last = timeline.frame_at(timeline.duration);
        let mut frame = timeline.frame_at(*playhead);
        if ui
            .add(
                egui::DragValue::new(&mut frame)
                    .range(0..=last)
                    .prefix(tr().frame_2),
            )
            .changed()
        {
            *playhead = timeline.frame_time(frame);
        }
    });
    *playhead != before
}

/// The Play/Pause button alone.
fn play_controls_core(
    ui: &mut egui::Ui,
    timeline: &Timeline,
    playhead: &mut f64,
    playback: &mut Playback,
) {
    let playing = playback.is_playing();
    let can_play = playing || !timeline.frame_range().is_empty();
    if icon(ui, Icon::Play(playing), can_play)
        .on_hover_text(if playing { tr().pause_k } else { tr().play_k })
        .clicked()
    {
        *playhead = playback.toggle(timeline, *playhead);
    }
}

/// The rows' groups in UI order: the fixed groups, then a group per material target and per
/// prop (M17 task 4, M20 task 3). Tracks of list entries or props the scene no longer has
/// still get a row, so their keys can be deleted.
fn row_groups(timeline: &Timeline, shown: &Scene) -> Vec<(&'static str, Vec<Property>)> {
    let mut every = Property::every(shown);
    for t in &timeline.tracks {
        if !every.contains(&t.property) {
            every.push(t.property);
        }
    }
    // Groups are told apart by kind too, so a prop named "Sun" gets its own group.
    let kind = |p: Property| match p {
        Property::Material(..) => 1u8,
        Property::Prop(..) => 2,
        _ => 0,
    };
    let mut groups: Vec<(u8, &'static str, Vec<Property>)> =
        groups().iter().map(|&g| (0, g, Vec::new())).collect();
    for p in every {
        let (k, name) = (kind(p), animate::label(p).0);
        match groups.iter_mut().find(|(gk, g, _)| *gk == k && *g == name) {
            Some((_, _, v)) => v.push(p),
            None => groups.push((k, name, vec![p])),
        }
    }
    groups
        .into_iter()
        .filter(|(_, _, v)| !v.is_empty())
        .map(|(_, g, v)| (g, v))
        .collect()
}

fn dope_sheet(
    ui: &mut egui::Ui,
    state: &mut PanelState,
    timeline: &mut Timeline,
    base: &mut Scene,
    playhead: &mut f64,
    shown: &Scene,
    spp: &mut EngineSpp,
) {
    let graph = state.sheet == Sheet::Graph;
    let width = ui.available_width();
    let key_w = (width - LEFT_W).max(40.0);
    let (start, length) = state.view.unwrap_or((0.0, timeline.duration));
    let length = length.max(1.0 / f64::from(timeline.fps));

    // Ruler (outside the scroll area, so it stays on top).
    let (row, _) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::hover());
    let ruler = Rect::from_min_max(pos2(row.left() + LEFT_W, row.top()), row.max);
    let axis = TimeAxis {
        left: ruler.left(),
        width: key_w,
        start,
        length,
    };
    let ruler_response = ui.interact(ruler, ui.scope_id().with("ruler"), Sense::click_and_drag());
    if (ruler_response.is_pointer_button_down_on() || ruler_response.dragged())
        && let Some(p) = ruler_response.interact_pointer_pos()
    {
        *playhead = animate::snap(timeline, axis.t(p.x).clamp(0.0, timeline.duration));
    }
    paint_ruler(ui, ruler, &axis, timeline, *playhead);

    // Selection follows edits elsewhere (◆, stopwatch off); a drag rebuilds from its start.
    let (primary_down, alt, shift, pointer) = ui.input(|i| {
        (
            i.pointer.primary_down(),
            i.modifiers.alt,
            i.modifiers.shift,
            i.pointer.interact_pos(),
        )
    });
    if let Some(drag) = &state.drag {
        if let (true, Some(p)) = (primary_down, pointer) {
            let raw = f64::from((p.x - drag.start_x) / axis.width) * axis.length;
            let earliest = drag.keys.iter().map(|k| k.1).fold(f64::INFINITY, f64::min);
            let delta = animate::drag_delta(&drag.before, drag.grab_time, raw, earliest, alt);
            let (moved, refs) = animate::move_keys(&drag.before, &drag.keys, delta);
            *timeline = moved;
            state.selected = refs;
        } else {
            state.drag = None;
        }
    }
    state.selected.retain(|k| animate::key_exists(timeline, *k));
    let mut hits: Vec<(Pos2, Vec<KeyRef>)> = Vec::new();

    let mut edited = shown.clone();
    let look_at = animate::look_at_active(timeline);
    let mut key_area_hovered = ruler_response.hovered();
    // In the graph view the list keeps only the left column; the graph fills the rest.
    let body = ui.available_rect_before_wrap();
    let row_w = if graph { LEFT_W } else { width };
    let list_rect = Rect::from_min_size(body.min, vec2(row_w, body.height()));
    let graph_rect = Rect::from_min_max(pos2(body.left() + LEFT_W, body.top()), body.max);
    let groups = row_groups(timeline, shown);
    ui.scope_builder(UiBuilder::new().max_rect(list_rect), |ui| {
        egui::ScrollArea::vertical()
            .id_salt("dope_sheet")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (group, props) in &groups {
                    let group = *group;
                    let collapsed = state.collapsed.iter().any(|g| g == group);
                    let (row, _) = ui.allocate_exact_size(vec2(row_w, ROW_H), Sense::hover());
                    let (left, right) = split(row);
                    ui.scope_builder(
                        UiBuilder::new()
                            .max_rect(left)
                            .layout(Layout::left_to_right(Align::Center)),
                        |ui| {
                            if icon(ui, Icon::Disclosure(!collapsed), true).clicked() {
                                if collapsed {
                                    state.collapsed.retain(|g| g != group);
                                } else {
                                    state.collapsed.push(group.to_owned());
                                }
                            }
                            ui.label(theme::strong(group.to_string()));
                        },
                    );
                    if !graph {
                        key_area_hovered |= ui.rect_contains_pointer(right);
                        paint_row_background(ui, right, &axis, timeline, *playhead, true);
                        let marks = group_marks(timeline, props);
                        key_row(
                            ui,
                            state,
                            timeline,
                            &axis,
                            right,
                            ui.scope_id().with(group),
                            marks,
                            &mut hits,
                        );
                    }
                    if collapsed {
                        continue;
                    }
                    for &p in props {
                        let (row, _) = ui.allocate_exact_size(vec2(row_w, ROW_H), Sense::hover());
                        let (left, right) = split(row);
                        if graph && state.graph_props.contains(&p) {
                            ui.painter().rect_filled(left, 0.0, theme::RAISED);
                        }
                        ui.scope_builder(
                            UiBuilder::new()
                                .max_rect(left)
                                .layout(Layout::left_to_right(Align::Center)),
                            |ui| {
                                property_controls(
                                    ui,
                                    state,
                                    timeline,
                                    base,
                                    playhead,
                                    shown,
                                    &mut edited,
                                    spp,
                                    p,
                                    look_at,
                                );
                            },
                        );
                        if graph {
                            continue;
                        }
                        key_area_hovered |= ui.rect_contains_pointer(right);
                        paint_row_background(ui, right, &axis, timeline, *playhead, false);
                        let marks = property_marks(timeline, p);
                        key_row(
                            ui,
                            state,
                            timeline,
                            &axis,
                            right,
                            ui.scope_id().with(p.path()),
                            marks,
                            &mut hits,
                        );
                    }
                }
                if !graph {
                    box_select(ui, state, &hits, primary_down, shift, pointer);
                }
            });
    });
    if graph {
        ui.allocate_rect(body, Sense::hover());
        key_area_hovered |= ui.rect_contains_pointer(graph_rect);
        let shown_props: Vec<Property> = groups.iter().flat_map(|(_, v)| v.clone()).collect();
        graph::show(
            ui,
            state,
            timeline,
            &axis,
            graph_rect,
            *playhead,
            &shown_props,
        );
    }

    // Value-field edits: keys where the stopwatch is on, else the base (Look at keys itself
    // in `value_fields`, having no scene field).
    animate::route_edit(timeline, base, shown, &edited, *playhead);

    // Horizontal scroll pans, Cmd/Ctrl + scroll zooms around the pointer.
    if key_area_hovered {
        let (pan, zoom, pointer) = ui.input(|i| {
            (
                i.smooth_scroll_delta.x,
                i.zoom_delta(),
                i.pointer.hover_pos(),
            )
        });
        let mut view = (start, length);
        if zoom != 1.0 {
            let anchor = pointer.map_or(start + length / 2.0, |p| axis.t(p.x));
            let new_len = (length / f64::from(zoom)).clamp(
                4.0 / f64::from(timeline.fps),
                timeline.duration.max(1.0) * 4.0,
            );
            view = (anchor - (anchor - start) * new_len / length, new_len);
        }
        if pan != 0.0 {
            view.0 -= f64::from(pan / key_w) * view.1;
        }
        if view != (start, length) {
            state.view = Some((view.0.max(-view.1 * 0.5), view.1));
        }
    }
}

/// Stopwatch, name, value fields and ◀ ◆ ▶ of one property.
#[allow(clippy::too_many_arguments)]
fn property_controls(
    ui: &mut egui::Ui,
    state: &mut PanelState,
    timeline: &mut Timeline,
    base: &mut Scene,
    playhead: &mut f64,
    shown: &Scene,
    edited: &mut Scene,
    spp: &mut EngineSpp,
    p: Property,
    look_at: bool,
) {
    ui.add_space(18.0);
    let on = timeline.track(p).is_some_and(|t| t.enabled);
    let has_keys = timeline.track(p).is_some_and(|t| !t.keys.is_empty());
    let spp_value = Value::Scalar(spp.value as f32);
    if stopwatch(ui, on)
        .on_hover_text(if on {
            tr().stop_animating
        } else {
            tr().animate
        })
        .clicked()
    {
        if !on && p == Property::EngineSpp {
            timeline.track_mut(p).enabled = true;
            if !has_keys {
                animate::set_key(timeline, p, *playhead, spp_value);
            }
        } else if !on {
            animate::stopwatch_on(timeline, p, shown, *playhead);
        } else if has_keys {
            state.pending_off = Some(p);
        } else {
            stopwatch_off(timeline, base, p, shown, spp);
        }
    }
    let (_, name) = animate::label(p);
    let graph = state.sheet == Sheet::Graph;
    ui.allocate_ui_with_layout(
        vec2(NAME_W, ROW_H),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_min_width(NAME_W);
            let label = egui::Label::new(name).truncate();
            if graph {
                // Clicking a name picks its curves for the graph (Shift adds).
                let response = ui.add(label.sense(Sense::click()));
                if response.clicked() {
                    let shift = ui.input(|i| i.modifiers.shift);
                    let picked = state.graph_props.contains(&p);
                    if shift {
                        if picked {
                            state.graph_props.retain(|q| *q != p);
                        } else {
                            state.graph_props.push(p);
                        }
                    } else if picked && state.graph_props.len() == 1 {
                        state.graph_props.clear();
                    } else {
                        state.graph_props = vec![p];
                    }
                }
                response.on_hover_text(tr().show_in_the_graph_shift_add);
            } else {
                ui.add(label);
            }
        },
    );

    let disabled = look_at && matches!(p, Property::CameraYaw | Property::CameraPitch);
    ui.add_enabled_ui(!disabled, |ui| {
        if p == Property::EngineSpp {
            spp_field(ui, timeline, *playhead, spp);
        } else {
            value_fields(ui, timeline, playhead, shown, edited, p);
        }
    })
    .response
    .on_disabled_hover_text(tr().set_by_look_at);

    // ◀ ◆ ▶ at the right edge of the column.
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.add_space(6.0);
        let next = animate::next_key(timeline, p, *playhead);
        if icon(ui, Icon::Next, next.is_some())
            .on_hover_text(tr().next_key)
            .clicked()
            && let Some(t) = next
        {
            *playhead = t.clamp(0.0, timeline.duration);
        }
        let here = animate::key_here(timeline, p, *playhead).is_some();
        if icon(ui, Icon::Key(here), on)
            .on_hover_text(if here { tr().remove_key } else { tr().add_key })
            .clicked()
        {
            if p == Property::EngineSpp {
                match animate::key_here(timeline, p, *playhead) {
                    Some(i) => {
                        timeline.track_mut(p).keys.remove(i);
                    }
                    None => animate::set_key(timeline, p, *playhead, spp_value),
                }
            } else {
                animate::toggle_key_here(timeline, p, shown, *playhead);
            }
        }
        let prev = animate::previous_key(timeline, p, *playhead);
        if icon(ui, Icon::Previous, prev.is_some())
            .on_hover_text(tr().previous_key)
            .clicked()
            && let Some(t) = prev
        {
            *playhead = t.clamp(0.0, timeline.duration);
        }
    });
}

/// Stopwatch off: the track goes and its value at the playhead becomes the base; for
/// Render › Samples the app's spp takes it.
fn stopwatch_off(
    timeline: &mut Timeline,
    base: &mut Scene,
    p: Property,
    shown: &Scene,
    spp: &mut EngineSpp,
) {
    if p == Property::EngineSpp {
        spp.new_base = Some(spp.value);
        timeline.tracks.retain(|t| t.property != p);
    } else {
        animate::stopwatch_off(timeline, base, p, shown);
    }
}

/// Render › Samples: the animated value at the playhead, else the app's; an edit keys it
/// with the stopwatch on, else changes the base.
fn spp_field(ui: &mut egui::Ui, timeline: &mut Timeline, playhead: f64, spp: &mut EngineSpp) {
    let (speed, range) = animate::field_range(Property::EngineSpp);
    let mut v = f64::from(timeline.spp_at(playhead).unwrap_or(spp.value));
    let changed = ui
        .add_sized(
            vec2(80.0, ROW_H - 4.0),
            egui::DragValue::new(&mut v).speed(speed).range(range),
        )
        .changed();
    if changed {
        let n = v.round() as u32;
        if timeline
            .track(Property::EngineSpp)
            .is_some_and(|t| t.enabled)
        {
            animate::set_key(
                timeline,
                Property::EngineSpp,
                playhead,
                Value::Scalar(n as f32),
            );
        } else {
            spp.value = n;
            spp.new_base = Some(n);
        }
    }
}

/// The value at the playhead as drag fields (three for vectors).
fn value_fields(
    ui: &mut egui::Ui,
    timeline: &mut Timeline,
    playhead: &f64,
    shown: &Scene,
    edited: &mut Scene,
    p: Property,
) {
    let (speed, range) = animate::field_range(p);
    let drag = |v: &mut f64, w: f32, ui: &mut egui::Ui| {
        ui.add_sized(
            vec2(w, ROW_H - 4.0),
            egui::DragValue::new(v)
                .speed(speed)
                .range(range.clone())
                .max_decimals(3),
        )
        .changed()
    };
    if p == Property::CameraLookAt {
        let Some(Value::Vec3(target)) = timeline
            .track(p)
            .filter(|t| t.enabled)
            .and_then(|t| t.value_at(*playhead))
        else {
            ui.weak("off");
            return;
        };
        let mut v = target.to_array().map(f64::from);
        let mut changed = false;
        for c in &mut v {
            changed |= drag(c, 62.0, ui);
        }
        if changed {
            let value = Value::Vec3(glam::Vec3::new(v[0] as f32, v[1] as f32, v[2] as f32));
            animate::set_key(timeline, p, *playhead, value);
        }
        return;
    }
    match p.get(shown) {
        Some(Value::Scalar(x)) => {
            let mut v = f64::from(x);
            if drag(&mut v, 80.0, ui) {
                p.set(edited, Value::Scalar(v as f32));
            }
        }
        Some(Value::Vec3(x)) => {
            let mut v = x.to_array().map(f64::from);
            let mut changed = false;
            let colour = animate::is_colour(p);
            let w = if colour { 46.0 } else { 62.0 };
            for c in &mut v {
                changed |= drag(c, w, ui);
            }
            let mut value = glam::Vec3::new(v[0] as f32, v[1] as f32, v[2] as f32);
            if colour {
                let mut c = value.to_array();
                if ui.color_edit_button_rgb(&mut c).changed() {
                    value = glam::Vec3::from(c);
                    changed = true;
                }
            }
            if changed {
                p.set(edited, Value::Vec3(value));
            }
        }
        None => {}
    }
}

/// "Delete N keys of Group › Name?" for a stopwatch turned off.
fn confirm_off(
    ctx: &egui::Context,
    state: &mut PanelState,
    timeline: &mut Timeline,
    base: &mut Scene,
    shown: &Scene,
    spp: &mut EngineSpp,
) {
    let Some(p) = state.pending_off else { return };
    let n = timeline.track(p).map_or(0, |t| t.keys.len());
    let (group, name) = animate::label(p);
    let mut close = false;
    let modal = theme::modal(ctx, egui::Id::unique("stopwatch_off")).show(ctx, |ui| {
        ui.set_max_width(340.0);
        let text = if n == 1 {
            tr().delete_one_key_of
        } else {
            tr().delete_keys_of
        };
        ui.heading(fill(text, &[("n", &n), ("group", &group), ("name", &name)]));
        ui.weak(tr().the_value_at_the_playhead_stays);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.add(theme::primary(tr().delete_keys)).clicked() {
                stopwatch_off(timeline, base, p, shown, spp);
                close = true;
            }
            if ui.button(tr().cancel).clicked() {
                close = true;
            }
        });
    });
    if close || modal.should_close() {
        state.pending_off = None;
    }
}

/// Marks for one property's keys.
fn property_marks(timeline: &Timeline, p: Property) -> Vec<Mark> {
    let Some(track) = timeline.track(p) else {
        return Vec::new();
    };
    let color = if track.enabled {
        KEY_COLOR
    } else {
        theme::FAINT
    };
    track
        .keys
        .iter()
        .map(|k| Mark {
            time: k.time,
            interp: k.interp,
            color,
            radius: 5.5,
            keys: vec![(p, k.time)],
            constant_speed: p == Property::CameraPosition && track.constant_speed,
        })
        .collect()
}

/// A group row's marks: one per time any child has a key, standing for all of them.
fn group_marks(timeline: &Timeline, props: &[Property]) -> Vec<Mark> {
    let mut keys: Vec<KeyRef> = props
        .iter()
        .filter_map(|p| timeline.track(*p))
        .flat_map(|t| t.keys.iter().map(move |k| (t.property, k.time)))
        .collect();
    keys.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut marks: Vec<Mark> = Vec::new();
    for key in keys {
        match marks.last_mut() {
            Some(m) if m.time == key.1 => m.keys.push(key),
            _ => marks.push(Mark {
                time: key.1,
                interp: Interp::Linear,
                color: theme::DIM,
                radius: 4.0,
                keys: vec![key],
                constant_speed: false,
            }),
        }
    }
    marks
}

/// A row's key area: clicking empty space clears the selection (dragging starts a box),
/// keys select on click (Shift toggles), drag (snapped to frames, Alt: free) and have a
/// right-click menu for the mode (and Constant speed on position keys).
#[allow(clippy::too_many_arguments)]
fn key_row(
    ui: &mut egui::Ui,
    state: &mut PanelState,
    timeline: &mut Timeline,
    axis: &TimeAxis,
    row: Rect,
    id: egui::Id,
    marks: Vec<Mark>,
    hits: &mut Vec<(Pos2, Vec<KeyRef>)>,
) {
    let shift = ui.input(|i| i.modifiers.shift);
    let background = ui.interact(row, id.with("bg"), Sense::click_and_drag());
    if background.clicked() && !shift {
        state.selected.clear();
    }
    if background.drag_started() {
        state.box_start = background.interact_pointer_pos();
    }
    for mark in marks {
        let x = axis.x(mark.time);
        if x < row.left() - mark.radius || x > row.right() + mark.radius {
            continue;
        }
        let centre = pos2(x, row.center().y);
        hits.push((centre, mark.keys.clone()));
        let selected = mark.keys.iter().all(|k| state.selected.contains(k));
        paint_key(
            ui,
            axis,
            row,
            mark.time,
            mark.interp,
            mark.color,
            mark.radius,
        );
        if selected {
            ui.painter_at(row.expand2(vec2(mark.radius + 2.0, 0.0)))
                .circle_stroke(
                    centre,
                    mark.radius + 2.5,
                    Stroke::new(1.5, ui.visuals().strong_text_color()),
                );
        }
        let hit = Rect::from_center_size(centre, Vec2::splat(mark.radius * 2.0 + 4.0));
        let response = ui.interact(hit, id.with(mark.time.to_bits()), Sense::click_and_drag());
        let select_only = |state: &mut PanelState| {
            state.selected = mark.keys.clone();
        };
        if response.clicked() {
            if shift {
                if selected {
                    state.selected.retain(|k| !mark.keys.contains(k));
                } else {
                    state.selected.extend(mark.keys.iter().copied());
                }
            } else {
                select_only(state);
            }
        }
        if response.drag_started() {
            if !selected {
                if shift {
                    state.selected.extend(mark.keys.iter().copied());
                } else {
                    select_only(state);
                }
            }
            if let Some(p) = response.interact_pointer_pos() {
                state.drag = Some(KeyDrag {
                    before: timeline.clone(),
                    keys: state.selected.clone(),
                    grab_time: mark.time,
                    start_x: p.x,
                });
            }
        }
        if response.secondary_clicked() && !selected {
            select_only(state);
        }
        response.context_menu(|ui| {
            key_menu(ui, state, timeline, &mark);
        });
    }
}

/// The right-click menu of a key: its mode for every selected key, and Constant speed for
/// the position track.
fn key_menu(ui: &mut egui::Ui, state: &mut PanelState, timeline: &mut Timeline, mark: &Mark) {
    ui.add_enabled_ui(!mark.constant_speed, |ui| {
        let position = mark.keys.iter().all(|k| k.0 == Property::CameraPosition);
        for (interp, name) in [
            (Interp::Step, tr().step),
            (Interp::Linear, tr().linear),
            (Interp::Smooth, tr().smooth),
            (Interp::Ease, tr().ease_in_and_out),
            (Interp::Bezier, tr().bezier),
        ] {
            // The position path has no handles.
            if interp == Interp::Bezier && position {
                continue;
            }
            let current = mark.keys.len() == 1 && mark.interp == interp;
            if ui.radio(current, name).clicked() {
                animate::set_interp(timeline, &state.selected, interp);
                ui.close();
            }
        }
    })
    .response
    .on_disabled_hover_text(tr().off_with_constant_speed);
    if mark.keys.iter().any(|k| k.0 == Property::CameraPosition) {
        ui.separator();
        let track = timeline.track_mut(Property::CameraPosition);
        if ui
            .checkbox(&mut track.constant_speed, tr().constant_speed)
            .on_hover_text(tr().even_speed_along_the_whole_path)
            .changed()
        {
            ui.close();
        }
    }
}

/// A box drag over empty key space selects the keys inside (Shift adds to the selection).
fn box_select(
    ui: &egui::Ui,
    state: &mut PanelState,
    hits: &[(Pos2, Vec<KeyRef>)],
    primary_down: bool,
    shift: bool,
    pointer: Option<Pos2>,
) {
    let Some(start) = state.box_start else { return };
    let Some(end) = pointer else {
        state.box_start = None;
        return;
    };
    let rect = Rect::from_two_pos(start, end);
    if primary_down {
        let painter = ui.painter();
        let accent = ui.visuals().selection.bg_fill;
        painter.rect_filled(rect, 0.0, accent.gamma_multiply(0.25));
        painter.rect_stroke(
            rect,
            0.0,
            Stroke::new(1.0, accent),
            egui::StrokeKind::Inside,
        );
        return;
    }
    if !shift {
        state.selected.clear();
    }
    for (centre, keys) in hits {
        if rect.contains(*centre) {
            for k in keys {
                if !state.selected.contains(k) {
                    state.selected.push(*k);
                }
            }
        }
    }
    state.box_start = None;
}

/// Delete/Backspace removes the selected keys, Escape clears the selection, Cmd/Ctrl-C puts
/// them on the clipboard and Cmd/Ctrl-V pastes keys from it at the playhead. Not while a
/// text field has the keyboard.
fn key_shortcuts(
    ctx: &egui::Context,
    state: &mut PanelState,
    timeline: &mut Timeline,
    playhead: f64,
) {
    if ctx.egui_wants_keyboard_input() || state.drag.is_some() {
        return;
    }
    let (delete, escape, copy, paste) = ctx.input(|i| {
        let paste = i.events.iter().find_map(|e| match e {
            egui::Event::Paste(text) => Some(text.clone()),
            _ => None,
        });
        (
            i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace),
            i.key_pressed(egui::Key::Escape),
            i.events.iter().any(|e| matches!(e, egui::Event::Copy)),
            paste,
        )
    });
    if delete && !state.selected.is_empty() {
        animate::delete_keys(timeline, &state.selected);
        state.selected.clear();
    }
    if escape {
        state.selected.clear();
    }
    if copy && let Some(keys) = CopiedKeys::copy(timeline, &state.selected) {
        ctx.copy_text(keys.to_text());
    }
    if let Some(keys) = paste.as_deref().and_then(CopiedKeys::from_text) {
        state.selected = keys.paste(timeline, playhead);
    }
}

fn split(row: Rect) -> (Rect, Rect) {
    let mid = row.left() + LEFT_W;
    (
        Rect::from_min_max(row.min, pos2(mid, row.bottom())),
        Rect::from_min_max(pos2(mid, row.top()), row.max),
    )
}

/// A round stopwatch toggle: filled when on.
fn stopwatch(ui: &mut egui::Ui, on: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::click());
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, tr().stopwatch));
    let response = theme::clickable(ui, response);
    let c = rect.center();
    let color = if on {
        KEY_COLOR
    } else if response.hovered() {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let painter = ui.painter();
    painter.circle_stroke(c + vec2(0.0, 1.0), 5.5, Stroke::new(1.5, color));
    painter.line_segment(
        [c + vec2(0.0, -6.5), c + vec2(0.0, -4.5)],
        Stroke::new(2.0, color),
    );
    if on {
        painter.circle_filled(c + vec2(0.0, 1.0), 3.0, color);
    } else {
        painter.line_segment(
            [c + vec2(0.0, 1.0), c + vec2(0.0, -2.0)],
            Stroke::new(1.2, color),
        );
    }
    response
}

#[derive(Debug, Clone, Copy)]
pub enum Icon {
    /// ◀: the previous key.
    Previous,
    /// ▶: the next key.
    Next,
    /// Filled when a key is at the playhead.
    Key(bool),
    /// ▼ when open, ▶ when closed.
    Disclosure(bool),
    /// ‖ while playing, ▶ otherwise.
    Play(bool),
    /// |◀: to the in point.
    ToStart,
    /// ▶|: to the last frame before out.
    ToEnd,
}

impl Icon {
    /// What the button does, for screen readers.
    fn name(self) -> &'static str {
        match self {
            Self::Previous => tr().previous_key,
            Self::Next => tr().next_key,
            Self::Key(_) => tr().key,
            Self::Disclosure(true) => tr().collapse,
            Self::Disclosure(false) => tr().expand,
            Self::Play(true) => tr().pause,
            Self::Play(false) => tr().play,
            Self::ToStart => tr().to_start,
            Self::ToEnd => tr().to_end,
        }
    }
}

/// A small painted button (glyph-free, so it looks the same with any font).
pub fn icon(ui: &mut egui::Ui, kind: Icon, enabled: bool) -> egui::Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(16.0, 16.0), sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, kind.name()));
    let response = if enabled {
        theme::clickable(ui, response)
    } else {
        response
    };
    let color = if !enabled {
        ui.visuals().weak_text_color().gamma_multiply(0.5)
    } else if response.hovered() {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().text_color()
    };
    let c = rect.center();
    let painter = ui.painter();
    match kind {
        Icon::Previous => painter.add(egui::Shape::convex_polygon(
            vec![c + vec2(-4.0, 0.0), c + vec2(3.0, -5.0), c + vec2(3.0, 5.0)],
            color,
            Stroke::NONE,
        )),
        Icon::Next => painter.add(egui::Shape::convex_polygon(
            vec![
                c + vec2(4.0, 0.0),
                c + vec2(-3.0, 5.0),
                c + vec2(-3.0, -5.0),
            ],
            color,
            Stroke::NONE,
        )),
        Icon::Disclosure(open) => {
            let pts = if open {
                vec![
                    c + vec2(-4.5, -2.5),
                    c + vec2(4.5, -2.5),
                    c + vec2(0.0, 3.5),
                ]
            } else {
                vec![
                    c + vec2(-2.5, -4.5),
                    c + vec2(3.5, 0.0),
                    c + vec2(-2.5, 4.5),
                ]
            };
            painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE))
        }
        Icon::Play(true) => painter.add(egui::Shape::Vec(
            [-3.0, 3.0]
                .map(|dx| {
                    egui::Shape::rect_filled(
                        egui::Rect::from_center_size(c + vec2(dx, 0.0), vec2(3.0, 10.0)),
                        0.0,
                        color,
                    )
                })
                .to_vec(),
        )),
        Icon::Play(false) => painter.add(egui::Shape::convex_polygon(
            vec![
                c + vec2(5.0, 0.0),
                c + vec2(-4.0, 5.5),
                c + vec2(-4.0, -5.5),
            ],
            color,
            Stroke::NONE,
        )),
        Icon::ToStart | Icon::ToEnd => {
            let s = if matches!(kind, Icon::ToStart) {
                -1.0
            } else {
                1.0
            };
            painter.add(egui::Shape::rect_filled(
                egui::Rect::from_center_size(c + vec2(4.5 * s, 0.0), vec2(2.0, 10.0)),
                0.0,
                color,
            ));
            painter.add(egui::Shape::convex_polygon(
                vec![
                    c + vec2(3.0 * s, 0.0),
                    c + vec2(-4.0 * s, 5.0),
                    c + vec2(-4.0 * s, -5.0),
                ],
                color,
                Stroke::NONE,
            ))
        }
        Icon::Key(filled) => {
            let pts = diamond(c, 5.0);
            if filled {
                painter.add(egui::Shape::convex_polygon(pts, KEY_COLOR, Stroke::NONE))
            } else {
                painter.add(egui::Shape::closed_line(pts, Stroke::new(1.5, color)))
            }
        }
    };
    response
}

fn diamond(c: Pos2, r: f32) -> Vec<Pos2> {
    vec![
        c + vec2(0.0, -r),
        c + vec2(r, 0.0),
        c + vec2(0.0, r),
        c + vec2(-r, 0.0),
    ]
}

/// A key: its shape shows the mode (step ■, linear ◆, smooth ●, ease ⧗).
fn paint_key(
    ui: &egui::Ui,
    axis: &TimeAxis,
    row: Rect,
    t: f64,
    interp: Interp,
    color: Color32,
    r: f32,
) {
    let x = axis.x(t);
    if x < row.left() - r || x > row.right() + r {
        return;
    }
    let c = pos2(x, row.center().y);
    let painter = ui.painter_at(row.expand2(vec2(r, 0.0)));
    let outline = Stroke::new(1.0, theme::BG);
    match interp {
        Interp::Step => {
            painter.rect_filled(Rect::from_center_size(c, Vec2::splat(r * 1.6)), 0.0, color);
        }
        Interp::Linear => {
            painter.add(egui::Shape::convex_polygon(diamond(c, r), color, outline));
        }
        Interp::Smooth => {
            painter.circle(c, r * 0.85, color, outline);
        }
        Interp::Ease => {
            let w = r * 0.8;
            for sign in [-1.0, 1.0] {
                painter.add(egui::Shape::convex_polygon(
                    vec![c, c + vec2(-w, sign * r), c + vec2(w, sign * r)],
                    color,
                    outline,
                ));
            }
        }
        Interp::Bezier => {
            // A dot on a handle bar.
            painter.line_segment(
                [c + vec2(-r * 1.1, 0.0), c + vec2(r * 1.1, 0.0)],
                Stroke::new(1.5, color),
            );
            painter.circle(c, r * 0.6, color, outline);
        }
    }
}

/// Row background: in/out shading and the playhead line.
fn paint_row_background(
    ui: &egui::Ui,
    row: Rect,
    axis: &TimeAxis,
    timeline: &Timeline,
    playhead: f64,
    group: bool,
) {
    let painter = ui.painter_at(row);
    let bg = if group {
        ui.visuals().faint_bg_color
    } else {
        ui.visuals().extreme_bg_color
    };
    painter.rect_filled(row, 0.0, bg);
    shade_outside(&painter, row, axis, timeline);
    let x = axis.x(playhead);
    painter.line_segment(
        [pos2(x, row.top()), pos2(x, row.bottom())],
        Stroke::new(1.0, PLAYHEAD_COLOR),
    );
}

/// Darkens time before `in` and after `out` (and beyond the duration).
fn shade_outside(painter: &egui::Painter, row: Rect, axis: &TimeAxis, timeline: &Timeline) {
    let dark = theme::BG.gamma_multiply(0.6);
    let x_in = axis.x(timeline.in_point).clamp(row.left(), row.right());
    let x_out = axis.x(timeline.out_point).clamp(row.left(), row.right());
    painter.rect_filled(
        Rect::from_min_max(row.min, pos2(x_in, row.bottom())),
        0.0,
        dark,
    );
    painter.rect_filled(
        Rect::from_min_max(pos2(x_out, row.top()), row.max),
        0.0,
        dark,
    );
}

/// The time ruler: ticks, labels, in/out shading and the playhead handle.
fn paint_ruler(ui: &egui::Ui, ruler: Rect, axis: &TimeAxis, timeline: &Timeline, playhead: f64) {
    let painter = ui.painter_at(ruler);
    painter.rect_filled(ruler, 0.0, ui.visuals().faint_bg_color);
    shade_outside(&painter, ruler, axis, timeline);
    let text = ui.visuals().text_color();
    let weak = ui.visuals().weak_text_color();
    // Labelled steps at least 70 px apart; frame ticks when frames are 6 px apart.
    let px_per_s = f64::from(axis.width) / axis.length;
    let step = [
        0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0,
    ]
    .into_iter()
    .find(|s| s * px_per_s >= 70.0)
    .unwrap_or(1200.0);
    let frame = 1.0 / f64::from(timeline.fps);
    if frame * px_per_s >= 6.0 {
        let first = (axis.start / frame).floor().max(0.0) as u64;
        let last = ((axis.start + axis.length) / frame).ceil() as u64;
        for f in first..=last {
            let x = axis.x(f as f64 * frame);
            painter.line_segment(
                [pos2(x, ruler.bottom() - 4.0), pos2(x, ruler.bottom())],
                Stroke::new(1.0, weak),
            );
        }
    }
    let first = (axis.start / step).floor().max(0.0) as u64;
    let last = ((axis.start + axis.length) / step).ceil() as u64;
    for i in first..=last {
        let t = i as f64 * step;
        let x = axis.x(t);
        painter.line_segment(
            [pos2(x, ruler.bottom() - 9.0), pos2(x, ruler.bottom())],
            Stroke::new(1.0, text),
        );
        let label = if step < 1.0 {
            format!("{t:.1}s")
        } else if t >= 60.0 {
            format!("{}:{:02}", t as u64 / 60, t as u64 % 60)
        } else {
            format!("{}s", t as u64)
        };
        painter.text(
            pos2(x + 3.0, ruler.top() + 2.0),
            egui::Align2::LEFT_TOP,
            label,
            egui::FontId::monospace(10.0),
            weak,
        );
    }
    let x = axis.x(playhead);
    painter.line_segment(
        [pos2(x, ruler.top()), pos2(x, ruler.bottom())],
        Stroke::new(1.0, PLAYHEAD_COLOR),
    );
    painter.add(egui::Shape::convex_polygon(
        vec![
            pos2(x - 5.0, ruler.top()),
            pos2(x + 5.0, ruler.top()),
            pos2(x, ruler.top() + 6.0),
        ],
        PLAYHEAD_COLOR,
        Stroke::NONE,
    ));
}
