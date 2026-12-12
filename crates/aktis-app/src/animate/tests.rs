use super::*;

fn keyed(timeline: &Timeline, p: Property) -> Vec<(f64, Value)> {
    timeline
        .track(p)
        .map(|t| t.keys.iter().map(|k| (k.time, k.value)).collect())
        .unwrap_or_default()
}

#[test]
fn edits_key_with_the_stopwatch_on_and_change_the_base_otherwise() {
    let mut tl = Timeline::default();
    let mut base = Scene::default();
    stopwatch_on(&mut tl, Property::SunAltitude, &base, 0.0);
    let t = 1.0 + 0.4 / 30.0; // between frames: snapped to frame 30
    let before = shown_scene(&tl, &base, t, &CameraOverride::default());
    let mut after = before.clone();
    after.sun.altitude = 12.0;
    after.fog.density = 0.05;
    assert!(route_edit(&mut tl, &mut base, &before, &after, t));
    assert_eq!(
        keyed(&tl, Property::SunAltitude),
        [(0.0, Value::Scalar(45.0)), (1.0, Value::Scalar(12.0))],
        "auto-key at the playhead's frame"
    );
    assert_eq!(
        base.sun.altitude, 45.0,
        "a keyed value leaves the base alone"
    );
    assert_eq!(base.fog.density, 0.05, "no stopwatch: the base changes");
    assert!(tl.track(Property::FogDensity).is_none());
    // Nothing changed: nothing happens.
    let same = shown_scene(&tl, &base, t, &CameraOverride::default());
    assert!(!route_edit(&mut tl, &mut base, &same, &same.clone(), t));
}

#[test]
fn an_enabled_track_without_keys_still_auto_keys() {
    let mut tl = Timeline::default();
    let mut base = Scene::default();
    tl.track_mut(Property::CameraRoll); // stopwatch on, no keys (e.g. last key removed)
    let before = base.clone();
    let mut after = before.clone();
    after.camera.roll = 10.0;
    route_edit(&mut tl, &mut base, &before, &after, 2.0);
    assert_eq!(
        keyed(&tl, Property::CameraRoll),
        [(2.0, Value::Scalar(10.0))]
    );
    assert_eq!(base.camera.roll, 0.0);
}

#[test]
fn a_disabled_track_edits_the_base() {
    let mut tl = Timeline::default();
    let mut base = Scene::default();
    set_key(&mut tl, Property::SkyTurbidity, 0.0, Value::Scalar(6.0));
    tl.track_mut(Property::SkyTurbidity).enabled = false;
    let before = base.clone();
    let mut after = before.clone();
    after.sky.turbidity = 4.0;
    assert!(!route_edit(&mut tl, &mut base, &before, &after, 0.0));
    assert_eq!(base.sky.turbidity, 4.0);
}

#[test]
fn rekeying_keeps_the_mode() {
    let mut tl = Timeline::default();
    set_key(&mut tl, Property::SunIntensity, 1.0, Value::Scalar(1.0));
    tl.track_mut(Property::SunIntensity).keys[0].interp = Interp::Ease;
    set_key(&mut tl, Property::SunIntensity, 1.01, Value::Scalar(2.0));
    let track = tl.track(Property::SunIntensity).unwrap();
    assert_eq!(track.keys.len(), 1);
    assert_eq!(
        (track.keys[0].value, track.keys[0].interp),
        (Value::Scalar(2.0), Interp::Ease)
    );
}

#[test]
fn the_fly_camera_never_keys() {
    let mut tl = Timeline::default();
    let mut base = Scene::default();
    let mut ov = CameraOverride::default();
    // No camera tracks: flying edits the base, as before the timeline.
    let evaluated = tl.scene_at(&base, 0.0).camera;
    let mut flown = evaluated.clone();
    flown.position.x += 3.0;
    flown.yaw = 40.0;
    apply_fly(&tl, &mut base, &mut ov, &evaluated, &flown);
    assert_eq!((base.camera.position.x, base.camera.yaw), (3.0, 40.0));
    assert!(ov.is_empty());

    // Position keyed: its move goes to the override; yaw (not keyed) to the base.
    set_key(
        &mut tl,
        Property::CameraPosition,
        0.0,
        Value::Vec3(Vec3::new(0.0, 80.0, 0.0)),
    );
    let evaluated = tl.scene_at(&base, 0.0).camera;
    let mut flown = evaluated.clone();
    flown.position.z += 5.0;
    flown.yaw = 50.0;
    apply_fly(&tl, &mut base, &mut ov, &evaluated, &flown);
    assert_eq!(ov.position, Some(Vec3::new(0.0, 80.0, 5.0)));
    assert_eq!((ov.yaw, base.camera.yaw), (None, 50.0));
    assert_eq!(keyed(&tl, Property::CameraPosition).len(), 1, "no new key");
    let shown = shown_scene(&tl, &base, 0.0, &ov);
    assert_eq!(shown.camera.position, Vec3::new(0.0, 80.0, 5.0));
    // Flying back onto the timeline clears the override.
    let back = tl.scene_at(&base, 0.0).camera;
    apply_fly(&tl, &mut base, &mut ov, &back, &back.clone());
    assert!(ov.is_empty());
    assert_eq!(base.camera.yaw, 50.0);

    // Look at keyed: turning goes to the override.
    set_key(
        &mut tl,
        Property::CameraLookAt,
        0.0,
        Value::Vec3(Vec3::new(10.0, 64.0, 10.0)),
    );
    assert_eq!(camera_animated(&tl), (true, true, true));
    let evaluated = tl.scene_at(&base, 0.0).camera;
    let mut flown = evaluated.clone();
    flown.yaw += 15.0;
    apply_fly(&tl, &mut base, &mut ov, &evaluated, &flown);
    assert_eq!(ov.yaw, Some(evaluated.yaw + 15.0));
    assert_eq!(base.camera.yaw, 50.0);
}

#[test]
fn key_camera_keys_position_yaw_and_pitch() {
    let mut tl = Timeline::default();
    let mut ov = CameraOverride {
        position: Some(Vec3::ONE),
        ..CameraOverride::default()
    };
    let cam = Camera {
        position: Vec3::new(1.0, 2.0, 3.0),
        yaw: 33.0,
        pitch: -12.0,
        ..Camera::default()
    };
    key_camera(&mut tl, &mut ov, &cam, 2.0);
    assert!(ov.is_empty());
    assert_eq!(
        keyed(&tl, Property::CameraPosition),
        [(2.0, Value::Vec3(cam.position))]
    );
    assert_eq!(
        keyed(&tl, Property::CameraYaw),
        [(2.0, Value::Scalar(33.0))]
    );
    assert_eq!(
        keyed(&tl, Property::CameraPitch),
        [(2.0, Value::Scalar(-12.0))]
    );
    for p in [
        Property::CameraPosition,
        Property::CameraYaw,
        Property::CameraPitch,
    ] {
        assert!(tl.track(p).unwrap().enabled, "stopwatch turned on");
    }
    // With Look at on, only the position is keyed.
    let mut tl = Timeline::default();
    set_key(
        &mut tl,
        Property::CameraLookAt,
        0.0,
        Value::Vec3(Vec3::ZERO),
    );
    key_camera(&mut tl, &mut ov, &cam, 1.0);
    assert_eq!(keyed(&tl, Property::CameraPosition).len(), 1);
    assert!(tl.track(Property::CameraYaw).is_none() && tl.track(Property::CameraPitch).is_none());
}

#[test]
fn stopwatches() {
    let mut tl = Timeline::default();
    let mut base = Scene::default();
    let shown = base.clone();
    stopwatch_on(&mut tl, Property::FogDensity, &shown, 3.0);
    assert_eq!(
        keyed(&tl, Property::FogDensity),
        [(3.0, Value::Scalar(0.0))]
    );
    // On again with keys (a disabled track from a file): keys kept, none added.
    tl.track_mut(Property::FogDensity).enabled = false;
    stopwatch_on(&mut tl, Property::FogDensity, &shown, 5.0);
    assert_eq!(keyed(&tl, Property::FogDensity).len(), 1);
    // Look at starts 16 blocks ahead of the camera.
    stopwatch_on(&mut tl, Property::CameraLookAt, &shown, 0.0);
    let ahead = shown.camera.position + shown.camera.forward() * LOOK_AT_START_DISTANCE;
    assert_eq!(
        keyed(&tl, Property::CameraLookAt),
        [(0.0, Value::Vec3(ahead))]
    );
    // Off: the track goes, the shown value becomes the base.
    let mut shown = shown;
    shown.fog.density = 0.07;
    stopwatch_off(&mut tl, &mut base, Property::FogDensity, &shown);
    assert!(tl.track(Property::FogDensity).is_none());
    assert_eq!(base.fog.density, 0.07);
    stopwatch_off(&mut tl, &mut base, Property::CameraLookAt, &shown);
    assert!(tl.track(Property::CameraLookAt).is_none());
}

#[test]
fn key_navigation_and_toggle() {
    let mut tl = Timeline::default();
    let shown = Scene::default();
    for t in [1.0, 2.0, 4.0] {
        set_key(&mut tl, Property::SunAzimuth, t, Value::Scalar(t as f32));
    }
    let p = Property::SunAzimuth;
    assert_eq!(previous_key(&tl, p, 2.0), Some(1.0));
    assert_eq!(next_key(&tl, p, 2.0), Some(4.0));
    assert_eq!(previous_key(&tl, p, 1.0), None);
    assert_eq!(next_key(&tl, p, 4.0), None);
    assert_eq!(
        next_key(&tl, p, 2.01),
        Some(4.0),
        "within half a frame counts as here"
    );
    assert_eq!(key_here(&tl, p, 2.01), Some(1));
    toggle_key_here(&mut tl, p, &shown, 2.0);
    assert_eq!(keyed(&tl, p).len(), 2, "removed");
    toggle_key_here(&mut tl, p, &shown, 3.0);
    assert_eq!(
        keyed(&tl, p)[1],
        (3.0, Value::Scalar(shown.sun.azimuth)),
        "added"
    );
}

#[test]
fn time_format_and_snapping() {
    assert_eq!(format_time(0.0, 30), "00:00.00");
    assert_eq!(format_time(61.5, 30), "01:01.15");
    assert_eq!(format_time(2.0 - 1.0 / 24.0, 24), "00:01.23");
    let tl = Timeline::default();
    assert_eq!(snap(&tl, 1.01), 1.0);
    assert_eq!(snap(&tl, 1.02), 31.0 / 30.0);
}

// ---- Key editing ----

fn three_keys() -> Timeline {
    let mut tl = Timeline::default();
    for (t, v) in [(1.0, 10.0), (2.0, 20.0), (3.0, 30.0)] {
        set_key(&mut tl, Property::SunAltitude, t, Value::Scalar(v));
    }
    set_key(&mut tl, Property::CameraRoll, 2.0, Value::Scalar(5.0));
    tl
}

#[test]
fn drags_snap_to_frames_unless_free_and_stop_at_zero() {
    let tl = Timeline::default(); // 30 fps
    // Grabbed key at 1.0 s dragged 0.51 s: lands on frame 45 (1.5 s), not 1.51 s.
    assert!((drag_delta(&tl, 1.0, 0.51, 1.0, false) - 0.5).abs() < 1e-9);
    // A grabbed key that is off a frame snaps onto one.
    let d = drag_delta(&tl, 1.01, 0.0, 1.01, false);
    assert!((1.01 + d - 1.0).abs() < 1e-9, "{d}");
    // Alt: exactly where the pointer is.
    assert_eq!(drag_delta(&tl, 1.0, 0.51, 1.0, true), 0.51);
    // Never before 0: the earliest key stops there.
    assert_eq!(drag_delta(&tl, 2.0, -5.0, 0.5, false), -0.5);
}

#[test]
fn moving_keys_keeps_their_values_and_replaces_what_they_land_on() {
    let tl = three_keys();
    let sel = [(Property::SunAltitude, 1.0), (Property::CameraRoll, 2.0)];
    let (moved, refs) = move_keys(&tl, &sel, 1.0);
    assert_eq!(
        refs,
        [(Property::SunAltitude, 2.0), (Property::CameraRoll, 3.0)]
    );
    // Altitude: the key from 1.0 replaced the one at 2.0.
    assert_eq!(
        keyed(&moved, Property::SunAltitude),
        [(2.0, Value::Scalar(10.0)), (3.0, Value::Scalar(30.0))]
    );
    assert_eq!(
        keyed(&moved, Property::CameraRoll),
        [(3.0, Value::Scalar(5.0))]
    );
    // The original is untouched (drags rebuild from it every frame).
    assert_eq!(keyed(&tl, Property::SunAltitude).len(), 3);
    // Moving by 0 changes nothing.
    assert_eq!(move_keys(&tl, &sel, 0.0).0, tl);
}

#[test]
fn delete_and_mode_change() {
    let mut tl = three_keys();
    set_interp(&mut tl, &[(Property::SunAltitude, 2.0)], Interp::Step);
    assert_eq!(
        tl.track(Property::SunAltitude).unwrap().keys[1].interp,
        Interp::Step
    );
    delete_keys(
        &mut tl,
        &[(Property::SunAltitude, 2.0), (Property::CameraRoll, 2.0)],
    );
    assert_eq!(keyed(&tl, Property::SunAltitude).len(), 2);
    let roll = tl.track(Property::CameraRoll).unwrap();
    assert!(
        roll.keys.is_empty() && roll.enabled,
        "track and stopwatch stay"
    );
    assert!(key_exists(&tl, (Property::SunAltitude, 3.0)));
    assert!(!key_exists(&tl, (Property::SunAltitude, 2.0)));
}

#[test]
fn paste_puts_the_earliest_key_at_the_playhead() {
    let mut tl = three_keys();
    tl.track_mut(Property::SunAltitude).keys[2].interp = Interp::Ease;
    let copied = CopiedKeys::copy(
        &tl,
        &[
            (Property::SunAltitude, 3.0),
            (Property::SunAltitude, 2.0),
            (Property::CameraRoll, 2.0),
        ],
    )
    .unwrap();
    // Through the clipboard text, as Cmd-C / Cmd-V do.
    let text = copied.to_text();
    let copied = CopiedKeys::from_text(&text).unwrap();
    // Playhead between frames: pasted from the nearest frame (5.0 s).
    let pasted = copied.paste(&mut tl, 5.01);
    assert_eq!(pasted.len(), 3);
    assert!(pasted.contains(&(Property::SunAltitude, 5.0)));
    assert!(
        pasted.contains(&(Property::SunAltitude, 6.0)),
        "offset kept"
    );
    assert!(
        pasted.contains(&(Property::CameraRoll, 5.0)),
        "same property"
    );
    let alt = tl.track(Property::SunAltitude).unwrap();
    assert_eq!(alt.keys.len(), 5);
    assert_eq!(
        (alt.keys[4].time, alt.keys[4].value),
        (6.0, Value::Scalar(30.0))
    );
    assert_eq!(alt.keys[4].interp, Interp::Ease, "mode kept");
    // Pasting onto a property without a track turns its stopwatch on.
    let mut empty = Timeline::default();
    copied.paste(&mut empty, 0.0);
    assert!(empty.track(Property::CameraRoll).unwrap().enabled);
    // Other text isn't keys; nothing selected copies nothing.
    assert!(CopiedKeys::from_text("hello").is_none());
    assert!(CopiedKeys::from_text("# aktis keys 1\nkeys = []\n").is_none());
    assert!(CopiedKeys::copy(&tl, &[(Property::FogDensity, 1.0)]).is_none());
}

#[test]
fn key_navigation_across_every_property() {
    let mut tl = Timeline::default();
    for (p, t) in [
        (Property::SunAltitude, 2.0),
        (Property::FogDensity, 5.0),
        (Property::CameraRoll, 3.5),
    ] {
        set_key(&mut tl, p, t, shown_value(p, &Scene::default()));
    }
    assert_eq!(previous_any_key(&tl, 4.0), Some(3.5));
    assert_eq!(
        next_any_key(&tl, 2.0),
        Some(3.5),
        "not the key at the playhead"
    );
    assert_eq!(previous_any_key(&tl, 2.0), None);
    assert_eq!(next_any_key(&tl, 5.0), None);
    assert_eq!(next_any_key(&tl, 0.0), Some(2.0));
}

#[test]
fn unkeyed_fields_go_to_the_base_and_keyed_ones_stay() {
    let mut base = Scene::default();
    base.sun.altitude = 30.0;
    // Shown at the playhead: the timeline moved the sun; the user switched the sky model.
    let mut after = base.clone();
    after.sun.altitude = 12.0;
    after.sky.model = aktis_scene::SkyKind::Nishita;
    route_unkeyed(&mut base, &after);
    assert_eq!(base.sky.model, aktis_scene::SkyKind::Nishita);
    assert_eq!(base.sun.altitude, 30.0, "properties are route_edit's job");
}

// ---- M20 task 1: graph editing ----

fn altitude(keys: &[(f64, f32, Interp)]) -> Timeline {
    let mut tl = Timeline::default();
    for &(t, v, interp) in keys {
        tl.track_mut(Property::SunAltitude)
            .set_key(Key::new(t, Value::Scalar(v), interp));
    }
    tl
}

fn sample(tl: &Timeline) -> Vec<f32> {
    let track = tl.track(Property::SunAltitude).unwrap();
    (0..=40)
        .map(|i| track.graph_value(f64::from(i) * 0.05).unwrap().x)
        .collect()
}

#[test]
fn bezier_mode_keeps_the_curve_and_other_modes_drop_handles() {
    let mut tl = altitude(&[
        (0.0, 0.0, Interp::Smooth),
        (1.0, 10.0, Interp::Smooth),
        (2.0, 0.0, Interp::Smooth),
    ]);
    let before = sample(&tl);
    set_interp(&mut tl, &[(Property::SunAltitude, 0.0)], Interp::Bezier);
    let track = tl.track(Property::SunAltitude).unwrap();
    assert_eq!(track.keys[0].interp, Interp::Bezier);
    assert!(track.keys[0].out_handle.is_some() && track.keys[1].in_handle.is_some());
    for (a, b) in before.iter().zip(sample(&tl)) {
        assert!((a - b).abs() < 1e-4);
    }
    set_interp(&mut tl, &[(Property::SunAltitude, 0.0)], Interp::Linear);
    let track = tl.track(Property::SunAltitude).unwrap();
    assert_eq!(track.keys[0].out_handle, None);
    assert_eq!(track.keys[1].in_handle, None);
    // A step key becomes Bézier with the handles of a curve it never had: none to keep.
    set_interp(&mut tl, &[(Property::SunAltitude, 1.0)], Interp::Step);
    set_interp(&mut tl, &[(Property::SunAltitude, 1.0)], Interp::Bezier);
    assert_eq!(
        tl.track(Property::SunAltitude).unwrap().keys[1].interp,
        Interp::Bezier
    );
}

#[test]
fn dragging_a_handle_makes_bezier_and_aligns_the_other_side() {
    let mut tl = altitude(&[
        (0.0, 0.0, Interp::Linear),
        (1.0, 10.0, Interp::Linear),
        (2.0, 0.0, Interp::Linear),
    ]);
    let key = (Property::SunAltitude, 1.0);
    // Out handle of the middle key pointing up at slope 30 per second.
    set_handle(&mut tl, key, 0, Side::Out, 0.25, 7.5, true);
    let track = tl.track(Property::SunAltitude).unwrap();
    assert_eq!(track.keys[1].interp, Interp::Bezier);
    assert_eq!(
        track.keys[0].interp,
        Interp::Bezier,
        "the in side's segment too"
    );
    let out = track.keys[1].out_handle.unwrap();
    let inn = track.keys[1].in_handle.unwrap();
    assert_eq!((out.dt, out.dv.x), (0.25, 7.5));
    assert!((inn.dv.x / inn.dt as f32 - 30.0).abs() < 1e-4, "same slope");
    assert!((inn.dt + 1.0 / 3.0).abs() < 1e-9, "its length kept");
    // The curve now rises through the key.
    let v = |t: f64| track.graph_value(t).unwrap().x;
    assert!(v(1.05) > 10.0 && v(0.95) < 10.0);

    // Broken (Alt): only the dragged side moves.
    let before = tl.clone();
    set_handle(&mut tl, key, 0, Side::In, -0.2, 3.0, false);
    let (a, b) = (
        before.track(Property::SunAltitude).unwrap().keys[1],
        tl.track(Property::SunAltitude).unwrap().keys[1],
    );
    assert_eq!(a.out_handle, b.out_handle);
    assert_eq!(b.in_handle.unwrap().dv.x, 3.0);
    // A handle can't cross its key.
    set_handle(&mut tl, key, 0, Side::Out, -1.0, 0.0, false);
    assert!(
        tl.track(Property::SunAltitude).unwrap().keys[1]
            .out_handle
            .unwrap()
            .dt
            > 0.0
    );
    // No handle beyond the ends or on the camera position.
    let ends = tl.clone();
    set_handle(
        &mut tl,
        (Property::SunAltitude, 2.0),
        0,
        Side::Out,
        0.3,
        1.0,
        true,
    );
    assert_eq!(tl, ends);
    let mut path = Timeline::default();
    for t in [0.0, 1.0] {
        path.track_mut(Property::CameraPosition).set_key(Key::new(
            t,
            Value::Vec3(Vec3::splat(t as f32)),
            Interp::Smooth,
        ));
    }
    let same = path.clone();
    set_handle(
        &mut path,
        (Property::CameraPosition, 0.0),
        0,
        Side::Out,
        0.3,
        1.0,
        true,
    );
    assert_eq!(path, same);
}

#[test]
fn vector_handles_move_one_component() {
    let mut tl = Timeline::default();
    for (t, v) in [(0.0, Vec3::ZERO), (1.0, Vec3::ONE)] {
        tl.track_mut(Property::FogColor)
            .set_key(Key::new(t, Value::Vec3(v), Interp::Smooth));
    }
    set_handle(
        &mut tl,
        (Property::FogColor, 0.0),
        1,
        Side::Out,
        0.3,
        0.6,
        true,
    );
    let out = tl.track(Property::FogColor).unwrap().keys[0]
        .out_handle
        .unwrap();
    assert_eq!(out.dt, 0.3);
    assert_eq!(out.dv.y, 0.6);
    assert_eq!(
        (out.dv.x, out.dv.z),
        (0.0, 0.0),
        "smooth end keys start at rest"
    );
}

#[test]
fn shifting_values_moves_one_component_and_wraps_angles() {
    let mut tl = altitude(&[(0.0, 10.0, Interp::Linear)]);
    tl.track_mut(Property::CameraYaw)
        .set_key(Key::new(0.0, Value::Scalar(350.0), Interp::Linear));
    tl.track_mut(Property::FogColor)
        .set_key(Key::new(0.0, Value::Vec3(Vec3::ONE), Interp::Linear));
    shift_values(
        &mut tl,
        &[
            (Property::SunAltitude, 0.0),
            (Property::CameraYaw, 0.0),
            (Property::FogColor, 0.0),
        ],
        2,
        20.0,
    );
    assert_eq!(keyed(&tl, Property::SunAltitude)[0].1, Value::Scalar(30.0));
    assert_eq!(keyed(&tl, Property::CameraYaw)[0].1, Value::Scalar(10.0));
    assert_eq!(
        keyed(&tl, Property::FogColor)[0].1,
        Value::Vec3(Vec3::new(1.0, 1.0, 21.0))
    );
}

#[test]
fn copied_keys_keep_their_handles() {
    let mut tl = altitude(&[(0.0, 0.0, Interp::Smooth), (1.0, 5.0, Interp::Smooth)]);
    set_handle(
        &mut tl,
        (Property::SunAltitude, 0.0),
        0,
        Side::Out,
        0.4,
        2.0,
        true,
    );
    let copied = CopiedKeys::copy(
        &tl,
        &[(Property::SunAltitude, 0.0), (Property::SunAltitude, 1.0)],
    )
    .unwrap();
    let back = CopiedKeys::from_text(&copied.to_text()).unwrap();
    assert_eq!(back, copied);
    let mut other = Timeline::default();
    back.paste(&mut other, 2.0);
    let keys = &other.track(Property::SunAltitude).unwrap().keys;
    assert_eq!(keys[0].interp, Interp::Bezier);
    assert_eq!(
        keys[0].out_handle,
        tl.track(Property::SunAltitude).unwrap().keys[0].out_handle
    );
}

#[test]
fn new_properties_have_labels_and_ranges() {
    let mut scene = Scene::default();
    scene.fog.layers = vec![aktis_scene::FogLayer::default(); 4];
    scene.sky.gradient = aktis_scene::default_gradient();
    let mut m =
        aktis_scene::MaterialOverride::new(aktis_scene::MaterialTarget::parse("glass").unwrap());
    m.ior = Some(1.5);
    scene.materials = vec![m];
    for p in Property::every(&scene) {
        let (group, name) = label(p);
        assert!(!group.is_empty() && !name.is_empty(), "{}", p.path());
        let (speed, range) = field_range(p);
        assert!(speed > 0.0 && range.start() < range.end(), "{}", p.path());
    }
    assert_eq!(
        label(Property::FogLayer(3, LayerField::Density)),
        ("Fog", "Layer 4 density")
    );
    assert_eq!(
        label(Property::from_path("materials.glass.ior").unwrap()),
        ("minecraft:glass", "IOR")
    );
    assert_eq!(label(Property::EngineSpp), ("Render", "Samples"));
    assert!(is_colour(Property::GradientStop(0, StopField::Color)));
}
