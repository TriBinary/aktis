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
