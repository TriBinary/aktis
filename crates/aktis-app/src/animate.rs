//! Editing rules between the base scene, the timeline and what's shown (M7 task 5a; see
//! `docs/subsystems/animation.md` → "Timeline panel").
//!
//! The app keeps the **base scene** (saved in projects) and the timeline. What's shown is
//! `timeline.scene_at(base, playhead)` with the fly camera's [`CameraOverride`] on top. An
//! edit of the shown scene goes to a key at the playhead when the property's stopwatch is
//! on (auto-key), else to the base. The fly camera never sets keys: its moves of animated
//! camera values stay in the override until "Key camera" or a playhead move.

use crate::strings::tr;
use aktis_scene::PropField;
use aktis_scene::timeline::{
    Handle, Interp, Key, LayerField, MaterialField, Property, StopField, Timeline, Value,
};
use aktis_scene::{Camera, Scene};
use glam::Vec3;
use serde::{Deserialize, Serialize};

/// Distance of the first Look at key in front of the camera, in blocks.
pub const LOOK_AT_START_DISTANCE: f32 = 16.0;

/// The fly camera's moves of camera values the timeline animates; `None` = follows the
/// timeline.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct CameraOverride {
    /// Position, when the position track is on.
    pub position: Option<Vec3>,
    /// Yaw, when the yaw track or Look at is on.
    pub yaw: Option<f32>,
    /// Pitch, when the pitch track or Look at is on.
    pub pitch: Option<f32>,
}

impl CameraOverride {
    /// Whether the camera follows the timeline (nothing overridden).
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Puts the overridden values on `camera`.
    pub fn apply(&self, camera: &mut Camera) {
        if let Some(p) = self.position {
            camera.position = p;
        }
        if let Some(y) = self.yaw {
            camera.yaw = y;
        }
        if let Some(p) = self.pitch {
            camera.pitch = p;
        }
    }
}

/// Which camera values the timeline animates: `(position, yaw, pitch)`. A track counts once
/// its stopwatch is on (even without keys, so the next move can be keyed); Look at counts for
/// yaw and pitch once it has keys.
pub fn camera_animated(timeline: &Timeline) -> (bool, bool, bool) {
    let on = |p| timeline.track(p).is_some_and(|t| t.enabled);
    let look_at = timeline
        .track(Property::CameraLookAt)
        .is_some_and(|t| t.is_active());
    (
        on(Property::CameraPosition),
        on(Property::CameraYaw) || look_at,
        on(Property::CameraPitch) || look_at,
    )
}

/// Whether Look at sets yaw and pitch.
pub fn look_at_active(timeline: &Timeline) -> bool {
    timeline
        .track(Property::CameraLookAt)
        .is_some_and(|t| t.is_active())
}

/// The scene shown at `t`: the timeline applied to `base`, then the fly camera's override.
pub fn shown_scene(
    timeline: &Timeline,
    base: &Scene,
    t: f64,
    camera_override: &CameraOverride,
) -> Scene {
    let mut scene = timeline.scene_at(base, t);
    camera_override.apply(&mut scene.camera);
    scene
}

/// `t` moved to the nearest frame.
pub fn snap(timeline: &Timeline, t: f64) -> f64 {
    timeline.frame_time(timeline.frame_at(t))
}

/// Index of the key of `property` within half a frame of `t`.
pub fn key_here(timeline: &Timeline, property: Property, t: f64) -> Option<usize> {
    let half = 0.5 / f64::from(timeline.fps.max(1));
    timeline
        .track(property)?
        .keys
        .iter()
        .position(|k| (k.time - t).abs() < half)
}

/// Time of the last key of `property` more than half a frame before `t`.
pub fn previous_key(timeline: &Timeline, property: Property, t: f64) -> Option<f64> {
    let half = 0.5 / f64::from(timeline.fps.max(1));
    timeline
        .track(property)?
        .keys
        .iter()
        .rev()
        .map(|k| k.time)
        .find(|&time| time < t - half)
}

/// Time of the first key of `property` more than half a frame after `t`.
pub fn next_key(timeline: &Timeline, property: Property, t: f64) -> Option<f64> {
    let half = 0.5 / f64::from(timeline.fps.max(1));
    timeline
        .track(property)?
        .keys
        .iter()
        .map(|k| k.time)
        .find(|&time| time > t + half)
}

/// Time of the last key of any property more than half a frame before `t`.
pub fn previous_any_key(timeline: &Timeline, t: f64) -> Option<f64> {
    timeline
        .tracks
        .iter()
        .filter_map(|tr| previous_key(timeline, tr.property, t))
        .max_by(f64::total_cmp)
}

/// Time of the first key of any property more than half a frame after `t`.
pub fn next_any_key(timeline: &Timeline, t: f64) -> Option<f64> {
    timeline
        .tracks
        .iter()
        .filter_map(|tr| next_key(timeline, tr.property, t))
        .min_by(f64::total_cmp)
}

/// Sets the key of `property` at `t` (snapped to a frame) to `value`, keeping the mode of a
/// key already there (new keys are `smooth`). Turns the stopwatch on.
pub fn set_key(timeline: &mut Timeline, property: Property, t: f64, value: Value) {
    let time = snap(timeline, t);
    let half = 0.5 / f64::from(timeline.fps.max(1));
    let interp = key_here(timeline, property, time)
        .and_then(|i| timeline.track(property).map(|tr| tr.keys[i].interp))
        .unwrap_or(Interp::Smooth);
    let track = timeline.track_mut(property);
    track.enabled = true;
    // Replaces a key within half a frame (also one left off-frame by an fps change).
    track.keys.retain(|k| (k.time - time).abs() >= half);
    track.set_key(Key {
        time,
        value,
        interp,
        in_handle: None,
        out_handle: None,
    });
}

/// The value of `property` to key or keep, as shown; Look at has no scene field, so its
/// value is the point [`LOOK_AT_START_DISTANCE`] blocks ahead of the camera.
pub fn shown_value(property: Property, shown: &Scene) -> Value {
    property.get(shown).unwrap_or_else(|| {
        Value::Vec3(shown.camera.position + shown.camera.forward() * LOOK_AT_START_DISTANCE)
    })
}

/// Applies an edit of the shown scene (`before` → `after`, from the panels or the value
/// fields): each changed property gets a key at `t` when its stopwatch is on, else its base
/// value changes. Returns whether the timeline changed.
pub fn route_edit(
    timeline: &mut Timeline,
    base: &mut Scene,
    before: &Scene,
    after: &Scene,
    t: f64,
) -> bool {
    let mut keyed = false;
    for p in Property::every(after) {
        let (Some(old), Some(new)) = (p.get(before), p.get(after)) else {
            continue;
        };
        if old == new {
            continue;
        }
        if timeline.track(p).is_some_and(|tr| tr.enabled) {
            set_key(timeline, p, t, new);
            keyed = true;
        } else {
            p.set(base, new);
        }
    }
    keyed
}

/// Copies the fields of `after` that no [`Property`] covers (sky model, file paths, on/off
/// switches: never keyed, so the shown scene and the base agree on them) into `base`,
/// keeping `base`'s property values. Call before [`route_edit`].
pub fn route_unkeyed(base: &mut Scene, after: &Scene) {
    let mut merged = after.clone();
    for p in Property::every(after) {
        if let Some(v) = p.get(base) {
            p.set(&mut merged, v);
        }
    }
    *base = merged;
}

/// Applies a fly-camera move (`shown` camera before the move → `flown`): values the
/// timeline animates go to the override (cleared again where they match the timeline);
/// the rest go to the base, as without a timeline. `evaluated` is the timeline's camera at
/// the playhead (without the override).
pub fn apply_fly(
    timeline: &Timeline,
    base: &mut Scene,
    camera_override: &mut CameraOverride,
    evaluated: &Camera,
    flown: &Camera,
) {
    let (pos, yaw, pitch) = camera_animated(timeline);
    if pos {
        camera_override.position = (flown.position != evaluated.position).then_some(flown.position);
    } else {
        base.camera.position = flown.position;
        camera_override.position = None;
    }
    if yaw {
        camera_override.yaw = (flown.yaw != evaluated.yaw).then_some(flown.yaw);
    } else {
        base.camera.yaw = flown.yaw;
        camera_override.yaw = None;
    }
    if pitch {
        camera_override.pitch = (flown.pitch != evaluated.pitch).then_some(flown.pitch);
    } else {
        base.camera.pitch = flown.pitch;
        camera_override.pitch = None;
    }
}

/// "Key camera": keys the shown camera's position, yaw and pitch at `t` (position only
/// while Look at sets the angles), turning their stopwatches on, and clears the override.
pub fn key_camera(
    timeline: &mut Timeline,
    camera_override: &mut CameraOverride,
    shown: &Camera,
    t: f64,
) {
    set_key(
        timeline,
        Property::CameraPosition,
        t,
        Value::Vec3(shown.position),
    );
    if !look_at_active(timeline) {
        set_key(timeline, Property::CameraYaw, t, Value::Scalar(shown.yaw));
        set_key(
            timeline,
            Property::CameraPitch,
            t,
            Value::Scalar(shown.pitch),
        );
    }
    *camera_override = CameraOverride::default();
}

/// Stopwatch on: enables the track and, when it has no keys, keys the shown value at `t`.
pub fn stopwatch_on(timeline: &mut Timeline, property: Property, shown: &Scene, t: f64) {
    let empty = timeline.track(property).is_none_or(|tr| tr.keys.is_empty());
    timeline.track_mut(property).enabled = true;
    if empty {
        set_key(timeline, property, t, shown_value(property, shown));
    }
}

/// Stopwatch off (after the user agreed to lose the keys): removes the track; the shown
/// value becomes the base value.
pub fn stopwatch_off(timeline: &mut Timeline, base: &mut Scene, property: Property, shown: &Scene) {
    if let Some(value) = property.get(shown) {
        property.set(base, value);
    }
    timeline.tracks.retain(|tr| tr.property != property);
}

/// ◆: removes the key at `t`, or adds one with the shown value.
pub fn toggle_key_here(timeline: &mut Timeline, property: Property, shown: &Scene, t: f64) {
    match key_here(timeline, property, t) {
        Some(i) => {
            timeline.track_mut(property).keys.remove(i);
        }
        None => set_key(timeline, property, t, shown_value(property, shown)),
    }
}

// ---- Key editing (task 5b) ----

/// A key, identified by its property and time (indices change when keys move).
pub type KeyRef = (Property, f64);

/// Whether `key` names an existing key.
pub fn key_exists(timeline: &Timeline, key: KeyRef) -> bool {
    timeline
        .track(key.0)
        .is_some_and(|t| t.keys.iter().any(|k| k.time == key.1))
}

/// The key `key` names.
fn find_key(timeline: &Timeline, key: KeyRef) -> Option<Key> {
    timeline
        .track(key.0)?
        .keys
        .iter()
        .find(|k| k.time == key.1)
        .copied()
}

/// Puts `key` on `property`, replacing a key within half a frame of it, and turns the
/// stopwatch on.
fn put_key(timeline: &mut Timeline, property: Property, key: Key) {
    let half = 0.5 / f64::from(timeline.fps.max(1));
    let track = timeline.track_mut(property);
    track.enabled = true;
    track.keys.retain(|k| (k.time - key.time).abs() >= half);
    track.set_key(key);
}

/// How far a drag moves keys: the grabbed key (at `grab_time`) lands on the frame nearest
/// `grab_time + raw` (exactly there with `free`), and no key goes before 0 (`earliest` is
/// the earliest dragged key).
pub fn drag_delta(timeline: &Timeline, grab_time: f64, raw: f64, earliest: f64, free: bool) -> f64 {
    let target = grab_time + raw;
    let target = if free { target } else { snap(timeline, target) };
    (target - grab_time).max(-earliest)
}

/// `before` with the `selected` keys moved by `delta` seconds; moved keys replace keys they
/// land on. Returns the timeline and the moved keys' new references.
pub fn move_keys(before: &Timeline, selected: &[KeyRef], delta: f64) -> (Timeline, Vec<KeyRef>) {
    let mut timeline = before.clone();
    let moving: Vec<(Property, Key)> = selected
        .iter()
        .filter_map(|&r| find_key(before, r).map(|k| (r.0, k)))
        .collect();
    for (p, key) in &moving {
        timeline.track_mut(*p).keys.retain(|k| k.time != key.time);
    }
    let mut moved = Vec::with_capacity(moving.len());
    for (p, key) in moving {
        let time = key.time + delta;
        put_key(&mut timeline, p, Key { time, ..key });
        moved.push((p, time));
    }
    (timeline, moved)
}

/// Removes the `selected` keys (tracks stay, with their stopwatches on).
pub fn delete_keys(timeline: &mut Timeline, selected: &[KeyRef]) {
    for &(p, time) in selected {
        if let Some(track) = timeline.tracks.iter_mut().find(|t| t.property == p) {
            track.keys.retain(|k| k.time != time);
        }
    }
}

/// Sets the mode of the `selected` keys. `bezier` starts from the handles the curve has
/// now, so it doesn't jump (M20); other modes drop the segment's handles.
pub fn set_interp(timeline: &mut Timeline, selected: &[KeyRef], interp: Interp) {
    for &(p, time) in selected {
        if let Some(track) = timeline.tracks.iter_mut().find(|t| t.property == p) {
            let Some(i) = track.keys.iter().position(|k| k.time == time) else {
                continue;
            };
            if track.keys[i].interp == interp {
                continue;
            }
            if interp == Interp::Bezier && track.keys[i].interp != Interp::Step {
                track.make_bezier(i);
                if track.keys[i].interp == Interp::Bezier {
                    continue;
                }
            }
            track.keys[i].interp = interp;
            track.keys[i].out_handle = None;
            if let Some(next) = track.keys.get_mut(i + 1) {
                next.in_handle = None;
            }
        }
    }
}

// ---- Graph editor (M20 task 1) ----

/// Which handle of a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// Towards the previous key.
    In,
    /// Towards the next key.
    Out,
}

/// Shortest handle, in seconds: a handle never crosses its key.
const MIN_HANDLE: f64 = 1e-4;

/// Sets component `comp` of the `side` handle of `key` to `dt` seconds and `dv` away. The
/// segment it shapes becomes `bezier` first (its curve unchanged until the handle moves).
/// `aligned` turns the opposite handle to the same slope, keeping its length. Does nothing
/// on the camera position, at an end without that side, or next to a `step` segment.
pub fn set_handle(
    timeline: &mut Timeline,
    key: KeyRef,
    comp: usize,
    side: Side,
    dt: f64,
    dv: f32,
    aligned: bool,
) {
    let Some(track) = timeline.tracks.iter_mut().find(|t| t.property == key.0) else {
        return;
    };
    let Some(i) = track.keys.iter().position(|k| k.time == key.1) else {
        return;
    };
    // The segment each side shapes.
    let segment = |side: Side| match side {
        Side::In => i.checked_sub(1),
        Side::Out => (i + 1 < track.keys.len()).then_some(i),
    };
    let usable = |track: &aktis_scene::timeline::Track, s: Option<usize>| {
        s.filter(|&s| track.keys[s].interp != Interp::Step)
    };
    let Some(own) = usable(track, segment(side)) else {
        return;
    };
    if track.property == Property::CameraPosition {
        return;
    }
    let other_side = match side {
        Side::In => Side::Out,
        Side::Out => Side::In,
    };
    let other = usable(track, segment(other_side)).filter(|_| aligned);
    track.make_bezier(own);
    if let Some(o) = other {
        track.make_bezier(o);
    }
    let (inn, out) = track.handles(i);
    let dt = match side {
        Side::In => dt.min(-MIN_HANDLE),
        Side::Out => dt.max(MIN_HANDLE),
    };
    let mut handle = match side {
        Side::In => inn,
        Side::Out => out,
    }
    .unwrap_or(Handle::new(dt, Vec3::ZERO));
    handle.dt = dt;
    handle.dv[comp.min(2)] = dv;
    let slope = dv / dt as f32;
    let k = &mut track.keys[i];
    match side {
        Side::In => k.in_handle = Some(handle),
        Side::Out => k.out_handle = Some(handle),
    }
    if other.is_some() {
        let opposite = match side {
            Side::In => out,
            Side::Out => inn,
        };
        if let Some(mut h) = opposite {
            h.dv[comp.min(2)] = slope * h.dt as f32;
            match side {
                Side::In => k.out_handle = Some(h),
                Side::Out => k.in_handle = Some(h),
            }
        }
    }
}

/// `before` with component `comp` of the keys `refs` (all of `property`) moved by `delta` in
/// value; angles stay within 0–360° (they are unwrapped against their neighbours anyway).
pub fn shift_values(timeline: &mut Timeline, refs: &[KeyRef], comp: usize, delta: f32) {
    for &(p, time) in refs {
        let Some(track) = timeline.tracks.iter_mut().find(|t| t.property == p) else {
            continue;
        };
        let wraps = p.wraps();
        for k in track.keys.iter_mut().filter(|k| k.time == time) {
            match &mut k.value {
                Value::Scalar(x) => {
                    *x += delta;
                    if wraps {
                        *x = x.rem_euclid(360.0);
                    }
                }
                Value::Vec3(v) => v[comp.min(2)] += delta,
            }
        }
    }
}

/// Copied keys, with times relative to the earliest one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CopiedKeys {
    /// The keys: property, offset in seconds, value, mode.
    pub keys: Vec<CopiedKey>,
}

/// One copied key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CopiedKey {
    /// The property it was copied from (and is pasted onto).
    pub property: Property,
    /// Seconds after the earliest copied key.
    pub offset: f64,
    /// Its value.
    pub value: Value,
    /// Its mode.
    pub interp: Interp,
    /// Its Bézier handle towards the previous key (M20).
    #[serde(default, rename = "in", skip_serializing_if = "Option::is_none")]
    pub in_handle: Option<Handle>,
    /// Its Bézier handle towards the next key (M20).
    #[serde(default, rename = "out", skip_serializing_if = "Option::is_none")]
    pub out_handle: Option<Handle>,
}

/// First line of copied keys on the clipboard, so other text is never pasted as keys.
const CLIPBOARD_HEADER: &str = "# aktis keys 1";

impl CopiedKeys {
    /// The `selected` keys, offsets from the earliest; `None` when none exist.
    pub fn copy(timeline: &Timeline, selected: &[KeyRef]) -> Option<Self> {
        let keys: Vec<(Property, Key)> = selected
            .iter()
            .filter_map(|&r| find_key(timeline, r).map(|k| (r.0, k)))
            .collect();
        let earliest = keys
            .iter()
            .map(|(_, k)| k.time)
            .fold(f64::INFINITY, f64::min);
        (!keys.is_empty()).then(|| Self {
            keys: keys
                .into_iter()
                .map(|(property, k)| CopiedKey {
                    property,
                    offset: k.time - earliest,
                    value: k.value,
                    interp: k.interp,
                    in_handle: k.in_handle,
                    out_handle: k.out_handle,
                })
                .collect(),
        })
    }

    /// Clipboard text (TOML under [`CLIPBOARD_HEADER`]).
    pub fn to_text(&self) -> String {
        format!(
            "{CLIPBOARD_HEADER}\n{}",
            toml::to_string(self).unwrap_or_default()
        )
    }

    /// Keys from clipboard text; `None` for any other text.
    pub fn from_text(text: &str) -> Option<Self> {
        let body = text.strip_prefix(CLIPBOARD_HEADER)?;
        toml::from_str(body)
            .ok()
            .filter(|c: &Self| !c.keys.is_empty())
    }

    /// Pastes with the earliest key at the playhead's frame, onto the same properties
    /// (stopwatches turned on, keys there replaced). Returns the pasted keys.
    pub fn paste(&self, timeline: &mut Timeline, playhead: f64) -> Vec<KeyRef> {
        let start = snap(timeline, playhead);
        let mut pasted = Vec::new();
        for c in &self.keys {
            if c.value.kind() != c.property.kind() {
                continue;
            }
            let time = start + c.offset;
            put_key(
                timeline,
                c.property,
                Key {
                    time,
                    value: c.value,
                    interp: c.interp,
                    in_handle: c.in_handle,
                    out_handle: c.out_handle,
                },
            );
            pasted.push((c.property, time));
        }
        pasted
    }
}

/// Group and name shown for a property.
pub fn label(property: Property) -> (&'static str, &'static str) {
    match property {
        Property::CameraPosition => (tr().camera, tr().position),
        Property::CameraYaw => (tr().camera, tr().yaw),
        Property::CameraPitch => (tr().camera, tr().pitch),
        Property::CameraRoll => (tr().camera, tr().roll),
        Property::CameraFovY => (tr().camera, tr().fov),
        Property::CameraExposure => (tr().camera, tr().exposure),
        Property::CameraAperture => (tr().camera, tr().aperture),
        Property::CameraFocusDistance => (tr().camera, tr().focus),
        Property::CameraShiftX => (tr().camera, tr().shift_x),
        Property::CameraShiftY => (tr().camera, tr().shift_y),
        Property::CameraOrthoHeight => (tr().camera, tr().height),
        Property::CameraEyeSeparation => (tr().camera, tr().eye_gap),
        Property::CameraLookAt => (tr().camera, tr().look_at),
        Property::SunAzimuth => (tr().sun, tr().azimuth),
        Property::SunAltitude => (tr().sun, tr().altitude),
        Property::SunTime => (tr().sun, tr().time),
        Property::SunIntensity => (tr().sun, tr().intensity),
        Property::SunAngularDiameter => (tr().sun, tr().size),
        Property::SunSeenIntensity => (tr().sun, tr().seen),
        Property::SkyIntensity => (tr().sky, tr().intensity),
        Property::SkySeenIntensity => (tr().sky, tr().seen),
        Property::SkyMapYaw => (tr().sky, tr().map_yaw),
        Property::SkyMapPitch => (tr().sky, tr().map_pitch),
        Property::SkyMapRoll => (tr().sky, tr().map_roll),
        Property::SkyColor => (tr().sky, tr().colour),
        Property::SkyTurbidity => (tr().sky, tr().haze),
        Property::CloudHeight => (tr().clouds, tr().height),
        Property::CloudOffsetX => (tr().clouds, tr().offset_x),
        Property::CloudOffsetZ => (tr().clouds, tr().offset_z),
        Property::WeatherRain => (tr().weather, tr().rain),
        Property::NightMoon => (tr().night, tr().moon),
        Property::NightStars => (tr().night, tr().stars),
        Property::EngineSpp => (tr().render, tr().samples),
        Property::FogLayer(i, f) => (tr().fog, layer_labels()[usize::from(i).min(3)][f as usize]),
        Property::GradientStop(i, f) => {
            (tr().sky, stop_labels()[usize::from(i).min(7)][f as usize])
        }
        Property::Material(n, f) => (
            n.as_str(),
            match f {
                MaterialField::Emission => tr().emission,
                MaterialField::Smoothness => tr().smoothness,
                MaterialField::Metalness => tr().metalness,
                MaterialField::Ior => tr().ior,
                MaterialField::Subsurface => tr().subsurface,
            },
        ),
        Property::FogDensity => (tr().fog, tr().density),
        Property::FogHeightFalloff => (tr().fog, tr().height_falloff),
        Property::FogBaseHeight => (tr().fog, tr().base_height),
        Property::FogColor => (tr().fog, tr().colour),
        Property::FogAnisotropy => (tr().fog, tr().forward_scattering),
        Property::WaterWaveHeight => (tr().water, tr().wave_height),
        Property::WaterWaveFrequency => (tr().water, tr().frequency),
        Property::WaterColor => (tr().water, tr().colour),
        Property::WaterClarity => (tr().water, tr().clarity),
        Property::WaterMurk => (tr().water, tr().murk),
        Property::WaterPlaneHeight => (tr().water, tr().plane_level),
        Property::BlockLightStrength => (tr().block_light, tr().strength),
        Property::ClipMin => (tr().clip, tr().min),
        Property::ClipMax => (tr().clip, tr().max),
        Property::PostSunStrength => (tr().light_groups, tr().sun),
        Property::PostSunColor => (tr().light_groups, tr().sun_colour),
        Property::PostSkyStrength => (tr().light_groups, tr().sky),
        Property::PostSkyColor => (tr().light_groups, tr().sky_colour),
        Property::PostBlockStrength => (tr().light_groups, tr().block_light),
        Property::PostBlockColor => (tr().light_groups, tr().block_colour),
        Property::Prop(name, field) => (
            name.as_str(),
            match field {
                PropField::Position => tr().position,
                PropField::Yaw => tr().yaw,
                PropField::Head => tr().head,
                PropField::Body => tr().body,
                PropField::LeftArm => tr().left_arm,
                PropField::RightArm => tr().right_arm,
                PropField::LeftLeg => tr().left_leg,
                PropField::RightLeg => tr().right_leg,
            },
        ),
    }
}

/// Names of the fog layers' rows (M20).
fn layer_labels() -> [[&'static str; 3]; 4] {
    [
        [
            tr().layer_1_height,
            tr().layer_1_thickness,
            tr().layer_1_density,
        ],
        [
            tr().layer_2_height,
            tr().layer_2_thickness,
            tr().layer_2_density,
        ],
        [
            tr().layer_3_height,
            tr().layer_3_thickness,
            tr().layer_3_density,
        ],
        [
            tr().layer_4_height,
            tr().layer_4_thickness,
            tr().layer_4_density,
        ],
    ]
}

/// Names of the gradient stops' rows (M20).
fn stop_labels() -> [[&'static str; 2]; 8] {
    [
        [tr().stop_1, tr().stop_1_colour],
        [tr().stop_2, tr().stop_2_colour],
        [tr().stop_3, tr().stop_3_colour],
        [tr().stop_4, tr().stop_4_colour],
        [tr().stop_5, tr().stop_5_colour],
        [tr().stop_6, tr().stop_6_colour],
        [tr().stop_7, tr().stop_7_colour],
        [tr().stop_8, tr().stop_8_colour],
    ]
}

/// Whether the property's value is a colour (vec3, linear RGB 0–1): its row gets a colour
/// button.
pub fn is_colour(property: Property) -> bool {
    matches!(
        property,
        Property::FogColor
            | Property::WaterColor
            | Property::PostSunColor
            | Property::PostSkyColor
            | Property::PostBlockColor
            | Property::SkyColor
            | Property::GradientStop(_, StopField::Color)
    )
}

/// Drag speed and allowed range of a property's value field.
pub fn field_range(property: Property) -> (f64, std::ops::RangeInclusive<f64>) {
    let any = f64::MIN..=f64::MAX;
    match property {
        Property::CameraPosition | Property::CameraLookAt | Property::FogBaseHeight => (0.1, any),
        Property::CameraYaw | Property::SunAzimuth => (0.5, any),
        Property::CameraRoll => (0.5, -180.0..=180.0),
        Property::CameraPitch => (0.5, -90.0..=90.0),
        Property::SunAltitude => (0.5, -90.0..=90.0),
        Property::CameraFovY => (0.5, 1.0..=360.0),
        Property::CameraExposure => (0.05, -20.0..=20.0),
        Property::CameraAperture => (0.005, 0.0..=f64::MAX),
        Property::CameraShiftX | Property::CameraShiftY => (0.005, -2.0..=2.0),
        Property::CameraEyeSeparation => (0.001, 0.0..=f64::MAX),
        Property::CameraOrthoHeight => (0.1, f64::from(aktis_scene::MIN_ORTHO_HEIGHT)..=f64::MAX),
        Property::CameraFocusDistance => {
            (0.1, f64::from(aktis_scene::MIN_FOCUS_DISTANCE)..=f64::MAX)
        }
        Property::SunAngularDiameter => (0.05, 0.0..=90.0),
        Property::SunIntensity | Property::SkyIntensity => (0.01, 0.0..=f64::MAX),
        Property::SkyTurbidity => (0.05, 1.7..=10.0),
        Property::FogDensity => (0.001, 0.0..=f64::MAX),
        Property::FogHeightFalloff => (0.005, 0.01..=f64::MAX),
        Property::FogColor => (0.005, 0.0..=1.0),
        Property::SunSeenIntensity => (0.01, 0.0..=f64::MAX),
        Property::SkySeenIntensity => (0.01, 0.0..=f64::MAX),
        Property::SkyMapYaw => (0.5, any),
        Property::SkyMapPitch => (0.5, -90.0..=90.0),
        Property::SkyMapRoll => (0.5, -180.0..=180.0),
        Property::SkyColor => (0.005, 0.0..=1.0),
        Property::NightMoon | Property::NightStars => (0.01, 0.0..=f64::MAX),
        Property::EngineSpp => (
            1.0,
            f64::from(crate::pt_panel::SPP_RANGE.0)..=f64::from(crate::pt_panel::SPP_RANGE.1),
        ),
        Property::FogLayer(_, LayerField::Height) => (0.5, any),
        Property::FogLayer(_, LayerField::Thickness) => (
            0.05,
            f64::from(aktis_scene::MIN_FOG_LAYER_THICKNESS)..=f64::MAX,
        ),
        Property::FogLayer(_, LayerField::Density) => (0.001, 0.0..=f64::MAX),
        Property::GradientStop(_, StopField::Elevation) => (0.5, -90.0..=90.0),
        Property::GradientStop(_, StopField::Color) => (0.005, 0.0..=1.0),
        Property::Material(_, MaterialField::Emission) => {
            (0.01, 0.0..=f64::from(aktis_scene::material::MAX_EMISSION))
        }
        Property::Material(_, MaterialField::Ior) => (
            0.005,
            f64::from(aktis_scene::material::MIN_IOR)..=f64::from(aktis_scene::material::MAX_IOR),
        ),
        Property::Material(..) => (0.005, 0.0..=1.0),
        Property::SunTime => (0.05, 0.0..=24.0),
        Property::CloudHeight => (0.5, any),
        Property::CloudOffsetX => (0.5, any),
        Property::CloudOffsetZ => (0.5, any),
        Property::WeatherRain => (0.01, 0.0..=1.0),
        Property::FogAnisotropy => (0.01, -0.95..=0.95),
        Property::WaterWaveHeight => (0.002, 0.0..=f64::MAX),
        Property::WaterWaveFrequency => (
            0.005,
            f64::from(aktis_scene::MIN_WAVE_FREQUENCY)..=f64::from(aktis_scene::MAX_WAVE_FREQUENCY),
        ),
        Property::WaterColor => (0.005, 0.0..=1.0),
        Property::WaterClarity => (0.1, f64::from(aktis_scene::MIN_WATER_CLARITY)..=f64::MAX),
        Property::WaterMurk => (0.001, 0.0..=f64::MAX),
        Property::WaterPlaneHeight => (0.5, any),
        Property::BlockLightStrength => (0.01, 0.0..=f64::MAX),
        Property::ClipMin | Property::ClipMax => (0.25, any),
        Property::PostSunStrength | Property::PostSkyStrength | Property::PostBlockStrength => {
            (0.01, 0.0..=f64::from(aktis_scene::MAX_GROUP_STRENGTH))
        }
        Property::PostSunColor | Property::PostSkyColor | Property::PostBlockColor => {
            (0.005, 0.0..=1.0)
        }
        Property::Prop(_, PropField::Position) => (0.05, any),
        Property::Prop(..) => (0.5, any),
    }
}

/// `mm:ss.ff` (`ff` = frame within the second).
pub fn format_time(t: f64, fps: u32) -> String {
    let fps = fps.max(1);
    let frame = (t * f64::from(fps)).round().max(0.0) as u64;
    let seconds = frame / u64::from(fps);
    format!(
        "{:02}:{:02}.{:02}",
        seconds / 60,
        seconds % 60,
        frame % u64::from(fps)
    )
}

#[cfg(test)]
mod tests;
