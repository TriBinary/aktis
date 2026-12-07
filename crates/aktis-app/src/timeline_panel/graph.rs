//! The graph editor (M20 task 1): the Timeline tab's second view. Each keyed track is drawn
//! as curves over the same time axis as the dope sheet (one per component of a vector, in
//! the x/y/z colours), with its keys as dots. Keys drag in time and value; selected keys
//! show their Bézier handles, which drag too (aligned, Alt breaks one side). The camera
//! position's curves are read only (its path has no handles). See
//! `docs/subsystems/app.md` → "Graph editor".

use super::{
    KeyRef, PanelState, Pos2, Property, Rect, Sense, Stroke, TimeAxis, Timeline, animate,
    shade_outside, theme,
};
use crate::animate::Side;
use crate::strings::tr;
use aktis_scene::timeline::{Interp, Track};
use egui::{Color32, pos2};

/// Radius of a key dot.
const KEY_R: f32 = 3.5;
/// Radius of a handle dot.
const HANDLE_R: f32 = 3.0;
/// How near the pointer must be to grab a key or handle, in points.
const GRAB: f32 = 7.0;
/// Pixels between curve samples.
const SAMPLE_PX: f32 = 2.0;

/// A graph edit in progress. Key and handle drags rebuild the timeline from `before` every
/// frame (as the dope sheet's drags do) and keep the value range they started with, so the
/// curves don't rescale under the pointer.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum GraphDrag {
    /// Moving the selected keys in time, and the grabbed property's keys in value.
    Keys {
        before: Timeline,
        grab: KeyRef,
        comp: usize,
        refs: Vec<KeyRef>,
        start: Pos2,
        range: (f64, f64),
    },
    /// Moving one handle of a key.
    Handle {
        before: Timeline,
        key: KeyRef,
        comp: usize,
        side: Side,
        range: (f64, f64),
    },
    /// A box selection from `start`.
    Box { start: Pos2 },
}

/// Value ↔ y mapping of the graph.
#[derive(Debug, Clone, Copy)]
struct ValueAxis {
    top: f32,
    height: f32,
    lo: f64,
    hi: f64,
}

impl ValueAxis {
    fn y(&self, v: f64) -> f32 {
        self.top + self.height - ((v - self.lo) / (self.hi - self.lo)) as f32 * self.height
    }

    fn v(&self, y: f32) -> f64 {
        self.lo + f64::from((self.top + self.height - y) / self.height) * (self.hi - self.lo)
    }
}

/// One drawn curve: a component of a track.
struct Curve<'a> {
    track: &'a Track,
    comp: usize,
    color: Color32,
    /// The camera position and disabled tracks can't be edited here.
    read_only: bool,
}

/// The curves of `props` that have keys: the picked ones when any are picked.
fn curves<'a>(timeline: &'a Timeline, props: &[Property], picked: &[Property]) -> Vec<Curve<'a>> {
    let mut out = Vec::new();
    let mut scalars = 0;
    for p in props {
        if !picked.is_empty() && !picked.contains(p) {
            continue;
        }
        let Some(track) = timeline.track(*p).filter(|t| !t.keys.is_empty()) else {
            continue;
        };
        let read_only = *p == Property::CameraPosition || !track.enabled;
        let fade = |c: Color32| {
            if track.enabled {
                c
            } else {
                c.gamma_multiply(0.4)
            }
        };
        match p.kind() {
            aktis_scene::timeline::ValueKind::Vec3 => {
                for comp in 0..3 {
                    out.push(Curve {
                        track,
                        comp,
                        color: fade(theme::CURVES[comp]),
                        read_only,
                    });
                }
            }
            aktis_scene::timeline::ValueKind::Scalar => {
                let color = theme::CURVES[3 + scalars % 3];
                scalars += 1;
                out.push(Curve {
                    track,
                    comp: 0,
                    color: fade(color),
                    read_only,
                });
            }
        }
    }
    out
}

/// The value range that fits the visible curves, their keys and the selected keys' handles,
/// with a margin.
fn fit(curves: &[Curve<'_>], axis: &TimeAxis, selected: &[KeyRef]) -> (f64, f64) {
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut add = |v: f64| {
        if v.is_finite() {
            lo = lo.min(v);
            hi = hi.max(v);
        }
    };
    let steps = ((axis.width / SAMPLE_PX) as usize).clamp(8, 2048);
    for c in curves {
        for s in 0..=steps {
            let t = axis.start + axis.length * s as f64 / steps as f64;
            if let Some(v) = c.track.graph_value(t) {
                add(f64::from(v[c.comp]));
            }
        }
        for (i, (k, v)) in c.track.keys.iter().zip(c.track.graph_keys()).enumerate() {
            add(f64::from(v[c.comp]));
            if !c.read_only && selected.contains(&(c.track.property, k.time)) {
                let (inn, out) = c.track.handles(i);
                for h in [inn, out].into_iter().flatten() {
                    add(f64::from(v[c.comp] + h.dv[c.comp]));
                }
            }
        }
    }
    if !lo.is_finite() {
        return (-1.0, 1.0);
    }
    let span = (hi - lo).max(1e-3);
    let mid = (hi + lo) / 2.0;
    let half = span / 2.0 * 1.15;
    (mid - half, mid + half)
}

/// A key or handle under the pointer.
#[derive(Debug, Clone, Copy)]
enum Hit {
    Key {
        key: KeyRef,
        comp: usize,
        read_only: bool,
    },
    Handle {
        key: KeyRef,
        comp: usize,
        side: Side,
    },
}

/// Screen points of every key and of the selected keys' handles.
struct Points {
    keys: Vec<(Pos2, KeyRef, usize, bool)>,
    handles: Vec<(Pos2, Pos2, KeyRef, usize, Side)>,
}

fn points(curves: &[Curve<'_>], axis: &TimeAxis, va: &ValueAxis, selected: &[KeyRef]) -> Points {
    let mut keys = Vec::new();
    let mut handles = Vec::new();
    for c in curves {
        let values = c.track.graph_keys();
        for (i, (k, v)) in c.track.keys.iter().zip(values).enumerate() {
            let key: KeyRef = (c.track.property, k.time);
            let value = f64::from(v[c.comp]);
            let at = pos2(axis.x(k.time), va.y(value));
            keys.push((at, key, c.comp, c.read_only));
            if c.read_only || !selected.contains(&key) {
                continue;
            }
            let (inn, out) = c.track.handles(i);
            for (h, side) in [(inn, Side::In), (out, Side::Out)] {
                if let Some(h) = h {
                    let p = pos2(axis.x(k.time + h.dt), va.y(value + f64::from(h.dv[c.comp])));
                    handles.push((at, p, key, c.comp, side));
                }
            }
        }
    }
    Points { keys, handles }
}

/// The nearest handle within reach, else the nearest key.
fn hit(points: &Points, at: Pos2) -> Option<Hit> {
    let near = |p: Pos2| p.distance(at) <= GRAB;
    let handle = points
        .handles
        .iter()
        .filter(|h| near(h.1))
        .min_by(|a, b| a.1.distance(at).total_cmp(&b.1.distance(at)));
    if let Some(&(_, _, key, comp, side)) = handle {
        return Some(Hit::Handle { key, comp, side });
    }
    points
        .keys
        .iter()
        .filter(|k| near(k.0))
        .min_by(|a, b| a.0.distance(at).total_cmp(&b.0.distance(at)))
        .map(|&(_, key, comp, read_only)| Hit::Key {
            key,
            comp,
            read_only,
        })
}

/// Draws the graph in `rect` and handles its editing. `props` are the rows in UI order.
pub(super) fn show(
    ui: &mut egui::Ui,
    state: &mut PanelState,
    timeline: &mut Timeline,
    axis: &TimeAxis,
    rect: Rect,
    playhead: f64,
    props: &[Property],
) {
    let id = ui.scope_id().with("graph");
    let response = ui.interact(rect, id, Sense::click_and_drag());
    let (down, alt, shift, pointer) = ui.input(|i| {
        (
            i.pointer.primary_down(),
            i.modifiers.alt,
            i.modifiers.shift,
            i.pointer.interact_pos(),
        )
    });

    // Drags in progress rebuild from their start.
    let frozen = match &state.graph_drag {
        Some(GraphDrag::Keys { range, .. } | GraphDrag::Handle { range, .. }) => Some(*range),
        _ => None,
    };
    let range = frozen.unwrap_or_else(|| {
        fit(
            &curves(timeline, props, &state.graph_props),
            axis,
            &state.selected,
        )
    });
    let va = ValueAxis {
        top: rect.top() + 6.0,
        height: (rect.height() - 12.0).max(10.0),
        lo: range.0,
        hi: range.1,
    };
    if let (true, Some(p)) = (down, pointer) {
        drag_update(state, timeline, axis, &va, p, alt);
    } else if let Some(GraphDrag::Box { start }) = state.graph_drag.take()
        && let Some(end) = pointer
    {
        let area = Rect::from_two_pos(start, end);
        let curves = curves(timeline, props, &state.graph_props);
        let pts = points(&curves, axis, &va, &state.selected);
        if !shift {
            state.selected.clear();
        }
        for (at, key, _, _) in pts.keys {
            if area.contains(at) && !state.selected.contains(&key) {
                state.selected.push(key);
            }
        }
    } else if !down {
        state.graph_drag = None;
    }
    state.selected.retain(|k| animate::key_exists(timeline, *k));

    // Starting an edit: a handle, a key, or empty space (box).
    let shown = curves(timeline, props, &state.graph_props);
    let pts = points(&shown, axis, &va, &state.selected);
    drop(shown);
    let press = ui.input(|i| i.pointer.press_origin());
    if response.drag_started()
        && let Some(at) = press
    {
        match hit(&pts, at) {
            Some(Hit::Handle { key, comp, side }) => {
                state.graph_drag = Some(GraphDrag::Handle {
                    before: timeline.clone(),
                    key,
                    comp,
                    side,
                    range,
                });
            }
            Some(Hit::Key {
                key,
                comp,
                read_only,
            }) => {
                if !state.selected.contains(&key) {
                    if !shift {
                        state.selected.clear();
                    }
                    state.selected.push(key);
                }
                if !read_only {
                    state.graph_drag = Some(GraphDrag::Keys {
                        before: timeline.clone(),
                        grab: key,
                        comp,
                        refs: state.selected.clone(),
                        start: at,
                        range,
                    });
                }
            }
            None => state.graph_drag = Some(GraphDrag::Box { start: at }),
        }
    } else if (response.clicked() || response.secondary_clicked())
        && let Some(at) = response.interact_pointer_pos()
    {
        match hit(&pts, at) {
            Some(Hit::Key { key, .. }) => {
                let selected = state.selected.contains(&key);
                if shift && response.clicked() {
                    if selected {
                        state.selected.retain(|k| *k != key);
                    } else {
                        state.selected.push(key);
                    }
                } else if !selected || response.clicked() {
                    state.selected = vec![key];
                }
            }
            Some(Hit::Handle { .. }) => {}
            None => {
                if !shift {
                    state.selected.clear();
                }
            }
        }
    }
    response.context_menu(|ui| mode_menu(ui, state, timeline));

    let shown = curves(timeline, props, &state.graph_props);
    let pts = points(&shown, axis, &va, &state.selected);
    paint(ui, state, timeline, axis, &va, rect, playhead, &shown, &pts);
    if let (Some(GraphDrag::Box { start }), Some(end), true) = (&state.graph_drag, pointer, down) {
        let area = Rect::from_two_pos(*start, end);
        let accent = ui.visuals().selection.bg_fill;
        let painter = ui.painter_at(rect);
        painter.rect_filled(area, 0.0, accent.gamma_multiply(0.25));
        painter.rect_stroke(
            area,
            0.0,
            Stroke::new(1.0, accent),
            egui::StrokeKind::Inside,
        );
    }
}

/// Applies the drag in progress for the pointer at `p`.
fn drag_update(
    state: &mut PanelState,
    timeline: &mut Timeline,
    axis: &TimeAxis,
    va: &ValueAxis,
    p: Pos2,
    alt: bool,
) {
    match &state.graph_drag {
        Some(GraphDrag::Keys {
            before,
            grab,
            comp,
            refs,
            start,
            ..
        }) => {
            let raw = f64::from((p.x - start.x) / axis.width) * axis.length;
            let earliest = refs.iter().map(|k| k.1).fold(f64::INFINITY, f64::min);
            let dt = animate::drag_delta(before, grab.1, raw, earliest, alt);
            let dv = (va.v(p.y) - va.v(start.y)) as f32;
            let mut shifted = before.clone();
            let same: Vec<KeyRef> = refs.iter().copied().filter(|k| k.0 == grab.0).collect();
            animate::shift_values(&mut shifted, &same, *comp, dv);
            let (moved, new_refs) = animate::move_keys(&shifted, refs, dt);
            *timeline = moved;
            state.selected = new_refs;
        }
        Some(GraphDrag::Handle {
            before,
            key,
            comp,
            side,
            ..
        }) => {
            let Some(track) = before.track(key.0) else {
                return;
            };
            let Some(i) = track.keys.iter().position(|k| k.time == key.1) else {
                return;
            };
            let value = f64::from(track.graph_keys()[i][*comp]);
            let dt = axis.t(p.x) - key.1;
            let dv = (va.v(p.y) - value) as f32;
            let mut edited = before.clone();
            animate::set_handle(&mut edited, *key, *comp, *side, dt, dv, !alt);
            *timeline = edited;
        }
        Some(GraphDrag::Box { .. }) | None => {}
    }
}

/// Right-click: the mode of the selected keys.
fn mode_menu(ui: &mut egui::Ui, state: &PanelState, timeline: &mut Timeline) {
    if state.selected.is_empty() {
        ui.close();
        return;
    }
    let position = state
        .selected
        .iter()
        .all(|k| k.0 == Property::CameraPosition);
    for (interp, name) in [
        (Interp::Step, tr().step),
        (Interp::Linear, tr().linear),
        (Interp::Smooth, tr().smooth),
        (Interp::Ease, tr().ease_in_and_out),
        (Interp::Bezier, tr().bezier),
    ] {
        if interp == Interp::Bezier && position {
            continue;
        }
        if ui.button(name).clicked() {
            animate::set_interp(timeline, &state.selected, interp);
            ui.close();
        }
    }
}

/// Grid, in/out shading, playhead, curves, keys and handles.
#[allow(clippy::too_many_arguments)]
fn paint(
    ui: &egui::Ui,
    state: &PanelState,
    timeline: &Timeline,
    axis: &TimeAxis,
    va: &ValueAxis,
    rect: Rect,
    playhead: f64,
    curves: &[Curve<'_>],
    pts: &Points,
) {
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
    shade_outside(&painter, rect, axis, timeline);
    // Value grid: about one line per 40 points, on round numbers.
    let span = va.hi - va.lo;
    let raw = span * 40.0 / f64::from(va.height.max(1.0));
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|m| m * mag)
        .find(|s| *s >= raw)
        .unwrap_or(10.0 * mag);
    let weak = ui.visuals().weak_text_color();
    let first = (va.lo / step).ceil() as i64;
    let last = (va.hi / step).floor() as i64;
    for i in first..=last.min(first + 200) {
        let v = i as f64 * step;
        let y = va.y(v);
        painter.line_segment(
            [pos2(rect.left(), y), pos2(rect.right(), y)],
            Stroke::new(1.0, theme::LINE),
        );
        let label = if step >= 1.0 {
            format!("{v:.0}")
        } else {
            let digits = (-step.log10()).ceil().clamp(1.0, 6.0) as usize;
            format!("{v:.digits$}")
        };
        painter.text(
            pos2(rect.left() + 3.0, y - 1.0),
            egui::Align2::LEFT_BOTTOM,
            label,
            egui::FontId::monospace(10.0),
            weak,
        );
    }
    let x = axis.x(playhead);
    painter.line_segment(
        [pos2(x, rect.top()), pos2(x, rect.bottom())],
        Stroke::new(1.0, super::PLAYHEAD_COLOR),
    );
    if curves.is_empty() {
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            tr().no_keys,
            egui::FontId::proportional(13.0),
            weak,
        );
        return;
    }
    // Curves, sampled every couple of points across the view.
    let steps = ((axis.width / SAMPLE_PX) as usize).clamp(8, 4096);
    for c in curves {
        let line: Vec<Pos2> = (0..=steps)
            .filter_map(|s| {
                let t = axis.start + axis.length * s as f64 / steps as f64;
                let v = c.track.graph_value(t)?;
                Some(pos2(axis.x(t), va.y(f64::from(v[c.comp]))))
            })
            .collect();
        painter.add(egui::Shape::line(line, Stroke::new(1.5, c.color)));
    }
    // Handles of selected keys, then keys on top.
    for &(key_at, at, _, comp, _) in &pts.handles {
        let color = theme::CURVES[comp.min(2)];
        painter.line_segment([key_at, at], Stroke::new(1.0, theme::DIM));
        painter.circle(at, HANDLE_R, theme::BG, Stroke::new(1.5, color));
    }
    for &(at, key, comp, read_only) in &pts.keys {
        let curve = curves
            .iter()
            .find(|c| c.track.property == key.0 && c.comp == comp);
        let color = curve.map_or(theme::DIM, |c| c.color);
        let selected = state.selected.contains(&key);
        let fill = if read_only { theme::BG } else { color };
        painter.circle(at, KEY_R, fill, Stroke::new(1.0, color));
        if selected {
            painter.circle_stroke(
                at,
                KEY_R + 2.5,
                Stroke::new(1.5, ui.visuals().strong_text_color()),
            );
        }
    }
}
