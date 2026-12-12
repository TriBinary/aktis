use super::*;

fn scalar_track(property: Property, keys: &[(f64, f32, Interp)]) -> Track {
    let mut track = Track::new(property);
    for &(time, value, interp) in keys {
        track.set_key(Key {
            time,
            value: Value::Scalar(value),
            interp,
            in_handle: None,
            out_handle: None,
        });
    }
    track
}

fn path_track(keys: &[(f64, Vec3, Interp)], constant_speed: bool) -> Track {
    let mut track = Track::new(Property::CameraPosition);
    track.constant_speed = constant_speed;
    for &(time, p, interp) in keys {
        track.set_key(Key {
            time,
            value: Value::Vec3(p),
            interp,
            in_handle: None,
            out_handle: None,
        });
    }
    track
}

fn timeline(tracks: Vec<Track>) -> Timeline {
    Timeline {
        tracks,
        ..Timeline::default()
    }
}

/// Value of `property` at `t` with one scalar track.
fn eval(property: Property, keys: &[(f64, f32, Interp)], t: f64) -> f32 {
    let tl = timeline(vec![scalar_track(property, keys)]);
    let scene = tl.scene_at(&Scene::default(), t);
    match property.get(&scene) {
        Some(Value::Scalar(x)) => x,
        other => panic!("{other:?}"),
    }
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn every_mode_hits_its_keys_and_holds_outside() {
    use Interp::*;
    for mode in [Step, Linear, Smooth, Ease] {
        let keys = [(1.0, 2.0, mode), (3.0, 10.0, mode), (4.0, -4.0, mode)];
        let at = |t| eval(Property::SunIntensity, &keys, t);
        assert!(
            near(at(1.0), 2.0) && near(at(3.0), 10.0) && near(at(4.0), -4.0),
            "{mode:?}"
        );
        assert!(
            near(at(0.0), 2.0) && near(at(-5.0), 2.0),
            "{mode:?} holds before"
        );
        assert!(near(at(9.0), -4.0), "{mode:?} holds after");
    }
}

#[test]
fn midpoints_follow_the_mode() {
    use Interp::*;
    let mid = |mode| {
        eval(
            Property::FogDensity,
            &[(0.0, 0.0, mode), (2.0, 1.0, mode)],
            1.0,
        )
    };
    assert_eq!(mid(Step), 0.0);
    assert!(near(mid(Linear), 0.5));
    assert!(near(mid(Ease), 0.5));
    // Two `smooth` keys start and end at rest: the same curve as `ease`.
    for t in [0.3, 0.7, 1.5] {
        let keys = |m| [(0.0, 0.0, m), (2.0, 1.0, m)];
        assert!(near(
            eval(Property::FogDensity, &keys(Smooth), t),
            eval(Property::FogDensity, &keys(Ease), t)
        ));
    }
    // Ease is slow near the keys: a quarter of the way in time is less than a quarter in value.
    let quarter = eval(
        Property::FogDensity,
        &[(0.0, 0.0, Ease), (2.0, 1.0, Ease)],
        0.5,
    );
    assert!(quarter < 0.25 && quarter > 0.1, "{quarter}");
}

#[test]
fn smooth_never_overshoots() {
    let s = Interp::Smooth;
    // A plateau between two ramps: stays inside [0, 10] and flat on the plateau.
    let keys = [(0.0, 0.0, s), (1.0, 10.0, s), (2.0, 10.0, s), (3.0, 0.0, s)];
    for i in 0..=300 {
        let t = f64::from(i) / 100.0;
        let v = eval(Property::SunIntensity, &keys, t);
        assert!((-1e-4..=10.0 + 1e-4).contains(&v), "t {t}: {v}");
        if (1.0..=2.0).contains(&t) {
            assert!(near(v, 10.0), "plateau at {t}: {v}");
        }
    }
    // Monotone keys with uneven steps give a monotone curve.
    let keys = [(0.0, 0.0, s), (1.0, 1.0, s), (1.5, 9.0, s), (4.0, 10.0, s)];
    let mut prev = f32::MIN;
    for i in 0..=400 {
        let v = eval(Property::SunIntensity, &keys, f64::from(i) / 100.0);
        assert!(v >= prev - 1e-5, "{v} after {prev}");
        prev = v;
    }
}

#[test]
fn smooth_has_no_kink_at_inner_keys() {
    let s = Interp::Smooth;
    let keys = [(0.0, 0.0, s), (1.0, 4.0, s), (3.0, 10.0, s)];
    let h = 1e-3;
    let at = |t| f64::from(eval(Property::SkyIntensity, &keys, t));
    let left = (at(1.0) - at(1.0 - h)) / h;
    let right = (at(1.0 + h) - at(1.0)) / h;
    assert!((left - right).abs() < 0.05, "{left} vs {right}");
    assert!(left > 2.0, "moving through the key, not stopping: {left}");
}

#[test]
fn angles_take_the_shorter_way_round() {
    let l = Interp::Linear;
    let yaw = |keys: &[(f64, f32, Interp)], t| eval(Property::CameraYaw, keys, t);
    let keys = [(0.0, 350.0, l), (1.0, 10.0, l)];
    assert!(near(yaw(&keys, 0.25), 355.0));
    assert!(near(yaw(&keys, 0.5), 0.0));
    assert!(near(yaw(&keys, 0.75), 5.0));
    // Further keys keep unwrapping: 350 → 10 → 30 → 340 is +20, +20, −50.
    let keys = [
        (0.0, 350.0, l),
        (1.0, 10.0, l),
        (2.0, 30.0, l),
        (3.0, 340.0, l),
    ];
    assert!(near(yaw(&keys, 2.5), 5.0));
    // Exactly 180° goes the positive way.
    assert!(near(yaw(&[(0.0, 0.0, l), (1.0, 180.0, l)], 0.5), 90.0));
    assert!(near(yaw(&[(0.0, 0.0, l), (1.0, -180.0, l)], 0.5), 90.0));
    // Roll is normalised to −180…180, azimuth to 0–360.
    let roll = eval(
        Property::CameraRoll,
        &[(0.0, 170.0, l), (1.0, -170.0, l)],
        0.75,
    );
    assert!(near(roll, -175.0), "{roll}");
    let az = eval(
        Property::SunAzimuth,
        &[(0.0, 10.0, l), (1.0, 330.0, l)],
        0.5,
    );
    assert!(near(az, 350.0), "{az}");
    // Pitch doesn't wrap.
    let pitch = eval(
        Property::CameraPitch,
        &[(0.0, 80.0, l), (1.0, -80.0, l)],
        0.5,
    );
    assert!(near(pitch, 0.0), "{pitch}");
}

#[test]
fn disabled_and_empty_tracks_keep_the_base() {
    let mut track = scalar_track(Property::SunAltitude, &[(0.0, 5.0, Interp::Linear)]);
    track.enabled = false;
    let base = Scene::default();
    let tl = timeline(vec![track, Track::new(Property::SunAzimuth)]);
    assert_eq!(tl.scene_at(&base, 0.0), base);
}

#[test]
fn vector_tracks_interpolate_per_component() {
    let mut track = Track::new(Property::FogColor);
    for (time, c) in [(0.0, Vec3::ZERO), (2.0, Vec3::new(1.0, 0.5, 0.0))] {
        track.set_key(Key {
            time,
            value: Value::Vec3(c),
            interp: Interp::Linear,
            in_handle: None,
            out_handle: None,
        });
    }
    let scene = timeline(vec![track]).scene_at(&Scene::default(), 1.0);
    assert!(scene.fog.color.abs_diff_eq(Vec3::new(0.5, 0.25, 0.0), 1e-5));
}

#[test]
fn set_key_sorts_replaces_and_checks_kinds() {
    let mut track = Track::new(Property::SunIntensity);
    for (t, v) in [(2.0, 1.0), (0.0, 2.0), (1.0, 3.0), (2.0, 4.0)] {
        track.set_key(Key {
            time: t,
            value: Value::Scalar(v),
            interp: Interp::Smooth,
            in_handle: None,
            out_handle: None,
        });
    }
    let got: Vec<_> = track.keys.iter().map(|k| (k.time, k.value)).collect();
    assert_eq!(
        got,
        [
            (0.0, Value::Scalar(2.0)),
            (1.0, Value::Scalar(3.0)),
            (2.0, Value::Scalar(4.0))
        ]
    );
    track.set_key(Key {
        time: 5.0,
        value: Value::Vec3(Vec3::ONE),
        interp: Interp::Smooth,
        in_handle: None,
        out_handle: None,
    });
    track.set_key(Key {
        time: 6.0,
        value: Value::Scalar(f32::NAN),
        interp: Interp::Smooth,
        in_handle: None,
        out_handle: None,
    });
    assert_eq!(track.keys.len(), 3);
}

// ---- Camera path ----

#[test]
fn path_passes_through_keys_and_holds() {
    use Interp::*;
    let a = Vec3::new(0.0, 70.0, 0.0);
    let b = Vec3::new(20.0, 75.0, 5.0);
    let c = Vec3::new(30.0, 72.0, 40.0);
    for mode in [Step, Linear, Smooth, Ease] {
        let path = PositionPath::new(&path_track(
            &[(1.0, a, mode), (4.0, b, mode), (6.0, c, mode)],
            false,
        ))
        .unwrap();
        assert!(path.sample(1.0).abs_diff_eq(a, 1e-4), "{mode:?}");
        assert!(
            path.sample(4.0).abs_diff_eq(b, 1e-3),
            "{mode:?} {}",
            path.sample(4.0)
        );
        assert!(path.sample(6.0).abs_diff_eq(c, 1e-4), "{mode:?}");
        assert_eq!(path.sample(0.0), a);
        assert_eq!(path.sample(10.0), c);
    }
    // Step holds, then jumps at the next key.
    let path = PositionPath::new(&path_track(&[(0.0, a, Step), (2.0, b, Step)], false)).unwrap();
    assert_eq!(path.sample(1.999), a);
    assert_eq!(path.sample(2.0), b);
    // Linear is a straight line at steady speed.
    let path = PositionPath::new(&path_track(
        &[(0.0, a, Linear), (2.0, b, Linear), (3.0, c, Smooth)],
        false,
    ))
    .unwrap();
    assert!(path.sample(0.5).abs_diff_eq(a.lerp(b, 0.25), 1e-4));
    assert!(path.sample(1.5).abs_diff_eq(a.lerp(b, 0.75), 1e-4));
    // A single key is a fixed position.
    let path = PositionPath::new(&path_track(&[(3.0, b, Smooth)], false)).unwrap();
    assert_eq!(path.sample(0.0), b);
    assert_eq!(path.sample(5.0), b);
}

#[test]
fn smooth_path_curves_through_the_keys() {
    let s = Interp::Smooth;
    // A right angle: the curve bends away from the straight chords.
    let keys = [
        (0.0, Vec3::new(0.0, 0.0, 0.0), s),
        (1.0, Vec3::new(10.0, 0.0, 0.0), s),
        (2.0, Vec3::new(10.0, 0.0, 10.0), s),
    ];
    let path = PositionPath::new(&path_track(&keys, false)).unwrap();
    let p = path.sample(1.5);
    assert!(p.x > 10.0 + 0.1, "bulges outward past the chord: {p}");
    // Speed is continuous through the middle key.
    let h = 1e-3;
    let before = path.sample(1.0).distance(path.sample(1.0 - h));
    let after = path.sample(1.0 + h).distance(path.sample(1.0));
    assert!((before / after - 1.0).abs() < 0.05, "{before} vs {after}");
}

#[test]
fn uneven_keys_make_no_loops() {
    let s = Interp::Smooth;
    // Two keys close together between far ones: a uniform Catmull-Rom loops here.
    let keys = [
        (0.0, Vec3::new(0.0, 0.0, 0.0), s),
        (1.0, Vec3::new(20.0, 0.0, 0.0), s),
        (2.0, Vec3::new(20.5, 0.0, 0.5), s),
        (3.0, Vec3::new(20.5, 0.0, 20.0), s),
    ];
    let path = PositionPath::new(&path_track(&keys, false)).unwrap();
    // Within every segment the camera keeps moving towards the segment's end point.
    for seg in 0..3 {
        let end = keys[seg + 1].1;
        let mut prev = f32::MAX;
        for i in 0..=200 {
            let t = seg as f64 + f64::from(i) / 200.0;
            let d = path.sample(t).distance(end);
            assert!(d <= prev + 1e-3, "segment {seg}, t {t}: {d} after {prev}");
            prev = d;
        }
    }
    // And the short middle segment stays short (no detour).
    let mut len = 0.0;
    for i in 0..200 {
        let t = 1.0 + f64::from(i) / 200.0;
        len += path.sample(t).distance(path.sample(t + 1.0 / 200.0));
    }
    assert!(len < 1.0, "middle segment length {len}");
}

#[test]
fn constant_speed_gives_equal_steps() {
    let s = Interp::Smooth;
    // Uneven key timing and spacing; constant speed ignores both.
    let keys = [
        (0.0, Vec3::new(0.0, 64.0, 0.0), s),
        (0.5, Vec3::new(40.0, 70.0, 0.0), Interp::Step),
        (4.0, Vec3::new(45.0, 70.0, 10.0), s),
        (5.0, Vec3::new(0.0, 80.0, 60.0), s),
    ];
    let path = PositionPath::new(&path_track(&keys, true)).unwrap();
    let steps: Vec<f32> = (0..100)
        .map(|i| {
            let t = f64::from(i) * 0.05;
            path.sample(t).distance(path.sample(t + 0.05))
        })
        .collect();
    let mean = steps.iter().sum::<f32>() / steps.len() as f32;
    for (i, d) in steps.iter().enumerate() {
        assert!(
            (d / mean - 1.0).abs() < 0.02,
            "step {i}: {d} vs mean {mean}"
        );
    }
    assert!((f64::from(mean) * 100.0 - path.length()).abs() / path.length() < 0.01);
    // It still starts and ends on the first and last key.
    assert_eq!(path.sample(0.0), keys[0].1);
    assert_eq!(path.sample(5.0), keys[3].1);
}

#[test]
fn smooth_path_timing_never_runs_backwards() {
    let s = Interp::Smooth;
    // Fast first segment, slow second: progress along the path only moves forward.
    let keys = [
        (0.0, Vec3::ZERO, s),
        (1.0, Vec3::new(50.0, 0.0, 0.0), s),
        (5.0, Vec3::new(52.0, 0.0, 0.0), s),
    ];
    let path = PositionPath::new(&path_track(&keys, false)).unwrap();
    let mut prev_x = f32::MIN;
    for i in 0..=500 {
        let x = path.sample(f64::from(i) / 100.0).x;
        assert!(x >= prev_x - 1e-4, "x {x} after {prev_x}");
        assert!(x <= 52.0 + 1e-3, "no overshoot past the last key: {x}");
        prev_x = x;
    }
}

// ---- Look at ----

#[test]
fn look_at_sets_yaw_and_pitch() {
    let eye = Vec3::new(0.0, 70.0, 0.0);
    let close = |(y, p): (f32, f32), (ey, ep): (f32, f32)| near(y, ey) && near(p, ep);
    assert!(close(look_angles(eye, eye + Vec3::Z).unwrap(), (0.0, 0.0)));
    assert!(close(
        look_angles(eye, eye + Vec3::X).unwrap(),
        (270.0, 0.0)
    ));
    assert!(close(look_angles(eye, eye - Vec3::X).unwrap(), (90.0, 0.0)));
    assert!(close(
        look_angles(eye, eye + Vec3::new(0.0, -1.0, 1.0)).unwrap(),
        (0.0, 45.0)
    ));
    assert!(look_angles(eye, eye + Vec3::splat(0.001)).is_none());
    // Through the timeline: the camera's forward points at the target, roll stays.
    let mut tl = timeline(vec![
        path_track(
            &[
                (0.0, Vec3::new(5.0, 80.0, -3.0), Interp::Linear),
                (2.0, Vec3::new(-10.0, 90.0, 4.0), Interp::Linear),
            ],
            false,
        ),
        scalar_track(Property::CameraYaw, &[(0.0, 123.0, Interp::Linear)]),
        scalar_track(Property::CameraRoll, &[(0.0, 15.0, Interp::Linear)]),
    ]);
    let target = Vec3::new(1.0, 64.0, 2.0);
    tl.track_mut(Property::CameraLookAt).set_key(Key {
        time: 0.0,
        value: Value::Vec3(target),
        interp: Interp::Smooth,
        in_handle: None,
        out_handle: None,
    });
    for t in [0.0, 0.7, 2.0] {
        let cam = tl.scene_at(&Scene::default(), t).camera;
        let want = (target - cam.position).normalize();
        assert!(cam.forward().abs_diff_eq(want, 1e-4), "t {t}");
        assert_eq!(cam.roll, 15.0);
    }
    // A target on the camera falls back to the yaw track.
    tl.track_mut(Property::CameraLookAt).set_key(Key {
        time: 0.0,
        value: Value::Vec3(Vec3::new(5.0, 80.0, -3.0)),
        interp: Interp::Smooth,
        in_handle: None,
        out_handle: None,
    });
    assert_eq!(tl.scene_at(&Scene::default(), 0.0).camera.yaw, 123.0);
}

// ---- Frames and files ----

#[test]
fn frame_range_excludes_the_out_point() {
    let mut tl = Timeline::default();
    assert_eq!(tl.frame_range(), 0..300);
    tl.in_point = 1.0;
    tl.out_point = 2.5;
    tl.fps = 24;
    assert_eq!(tl.frame_range(), 24..60);
    assert_eq!(tl.frame_time(36), 1.5);
    assert_eq!(tl.frame_at(1.52), 36);
}

#[test]
fn property_paths_round_trip() {
    for p in Property::ALL {
        assert_eq!(Property::from_path(p.path()), Some(p));
        // Every property but look_at and engine.spp reads and writes a scene field.
        let mut scene = Scene::default();
        let value = match p.kind() {
            ValueKind::Scalar => Value::Scalar(7.25),
            ValueKind::Vec3 => Value::Vec3(Vec3::new(1.0, 2.0, 3.0)),
        };
        p.set(&mut scene, value);
        if !p.in_scene() {
            assert_eq!(p.get(&scene), None);
        } else {
            assert_eq!(p.get(&scene), Some(value), "{}", p.path());
        }
    }
    assert_eq!(Property::from_path("camera.zoom"), None);
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct File {
    timeline: Timeline,
}

#[test]
fn toml_round_trip() {
    let mut tl = timeline(vec![
        path_track(
            &[
                (0.0, Vec3::new(10.0, 80.0, 10.0), Interp::Smooth),
                (5.0, Vec3::new(40.0, 90.0, -20.0), Interp::Ease),
            ],
            true,
        ),
        scalar_track(
            Property::SunAltitude,
            &[(0.0, 30.0, Interp::Ease), (10.0, 5.0, Interp::Linear)],
        ),
    ]);
    tl.tracks[1].enabled = false;
    tl.fps = 60;
    tl.in_point = 1.5;
    tl.out_point = 8.0;
    let file = File { timeline: tl };
    let text = toml::to_string_pretty(&file).unwrap();
    let back: File = toml::from_str(&text).unwrap();
    assert_eq!(back, file, "{text}");
    assert!(text.contains("property = \"camera.position\""), "{text}");
    assert!(text.contains("in = 1.5"), "{text}");
}

#[test]
fn compact_section_reads_back_equal() {
    let mut tl = timeline(vec![
        path_track(
            &[
                (0.0, Vec3::new(10.0, 80.0, 10.0), Interp::Smooth),
                (1.0 / 30.0, Vec3::new(0.1, -64.25, 1e-7), Interp::Step),
                (5.0, Vec3::new(40.0, 90.0, -20.0), Interp::Ease),
            ],
            true,
        ),
        scalar_track(
            Property::SunAltitude,
            &[(0.0, 30.0, Interp::Ease), (7.1, 0.3, Interp::Linear)],
        ),
        Track::new(Property::FogDensity),
    ]);
    tl.tracks[1].enabled = false;
    tl.in_point = 0.1;
    let text = tl.to_toml_section();
    let back = toml::from_str::<File>(&text).unwrap().timeline;
    assert_eq!(back, tl, "{text}");
    // One line per key, as in the documented example.
    assert!(
        text.contains("  { time = 0.0, value = [10.0, 80.0, 10.0], interp = \"smooth\" },"),
        "{text}"
    );
    assert!(text.contains("keys = []"), "{text}");
    assert_eq!(text.matches("constant_speed").count(), 1, "{text}");
}

#[test]
fn reads_the_documented_example_and_cleans_it_up() {
    // The example from scene.md → "Project file", plus things a newer or edited file may hold.
    let text = r#"
[timeline]
fps = 30
duration = 10.0
in = 0.0
out = 10.0

[[timeline.tracks]]
property = "camera.position"
enabled = true
constant_speed = true
keys = [
  { time = 5.0, value = [40.0, 90.0, -20.0], interp = "smooth" },
  { time = 0.0, value = [10, 80, 10], interp = "smooth" },
]

[[timeline.tracks]]
property = "sun.altitude"
enabled = true
keys = [
  { time = 0.0, value = 30.0, interp = "ease" },
  { time = 10.0, value = 5.0, interp = "linear" },
  { time = 10.0, value = 6 },
  { time = 4.0, value = [1.0, 2.0, 3.0] },
]

[[timeline.tracks]]
property = "camera.zoom"
keys = [{ time = 0.0, value = 2.0 }]

[[timeline.tracks]]
property = "sky.turbidity"
constant_speed = true
keys = [{ time = 1.0, value = 4.0 }]
"#;
    let tl = toml::from_str::<File>(text).unwrap().timeline;
    assert_eq!(
        (tl.fps, tl.duration, tl.in_point, tl.out_point),
        (30, 10.0, 0.0, 10.0)
    );
    assert_eq!(tl.tracks.len(), 3, "unknown property skipped");
    let pos = tl.track(Property::CameraPosition).unwrap();
    assert!(pos.constant_speed);
    assert_eq!(pos.keys[0].time, 0.0, "keys sorted");
    assert_eq!(pos.keys[0].value, Value::Vec3(Vec3::new(10.0, 80.0, 10.0)));
    let sun = tl.track(Property::SunAltitude).unwrap();
    assert_eq!(
        sun.keys.len(),
        2,
        "wrong kind skipped, duplicate time replaced"
    );
    assert_eq!(sun.keys[1].value, Value::Scalar(6.0));
    assert_eq!(
        sun.keys[1].interp,
        Interp::Smooth,
        "missing interp = smooth"
    );
    let sky = tl.track(Property::SkyTurbidity).unwrap();
    assert!(
        sky.enabled && !sky.constant_speed,
        "defaults; constant speed is position only"
    );
}

#[test]
fn bad_settings_fall_back() {
    let tl = toml::from_str::<File>("[timeline]\nfps = 29\nduration = 4.0\nin = 3.0\n")
        .unwrap()
        .timeline;
    assert_eq!(
        (tl.fps, tl.duration, tl.in_point, tl.out_point),
        (30, 4.0, 3.0, 4.0)
    );
    let tl = toml::from_str::<File>("[timeline]\nduration = -1.0\nin = 12.0\nout = 11.0\n")
        .unwrap()
        .timeline;
    assert_eq!((tl.duration, tl.in_point, tl.out_point), (10.0, 10.0, 10.0));
    let tl = toml::from_str::<File>("[timeline]\n").unwrap().timeline;
    assert_eq!(tl, Timeline::default());
}

#[test]
fn value_at_matches_evaluation() {
    let l = Interp::Linear;
    let mut tl = timeline(vec![
        scalar_track(Property::CameraYaw, &[(0.0, 350.0, l), (1.0, 10.0, l)]),
        path_track(
            &[(0.0, Vec3::ZERO, l), (2.0, Vec3::new(4.0, 0.0, 0.0), l)],
            false,
        ),
    ]);
    tl.track_mut(Property::CameraLookAt).set_key(Key {
        time: 0.0,
        value: Value::Vec3(Vec3::new(1.0, 2.0, 3.0)),
        interp: l,
        in_handle: None,
        out_handle: None,
    });
    let yaw = tl.track(Property::CameraYaw).unwrap().value_at(0.5);
    assert_eq!(yaw, Some(Value::Scalar(0.0)));
    let pos = tl.track(Property::CameraPosition).unwrap().value_at(1.0);
    assert_eq!(pos, Some(Value::Vec3(Vec3::new(2.0, 0.0, 0.0))));
    let target = tl.track(Property::CameraLookAt).unwrap().value_at(5.0);
    assert_eq!(target, Some(Value::Vec3(Vec3::new(1.0, 2.0, 3.0))));
    assert_eq!(Track::new(Property::SunAltitude).value_at(0.0), None);
}

/// The app saves the timeline in eframe's RON storage: `in`/`out` are written as plain
/// numbers and must read back as such (RON wants `Some(…)` for an `Option`).
#[test]
fn timeline_round_trips_through_ron() {
    let mut tl = timeline(vec![
        scalar_track(
            Property::SunAltitude,
            &[(0.0, 10.0, Interp::Step), (2.0, 40.0, Interp::Ease)],
        ),
        path_track(
            &[
                (0.0, Vec3::new(0.0, 64.0, 0.0), Interp::Smooth),
                (3.0, Vec3::new(8.0, 70.0, -4.0), Interp::Linear),
            ],
            true,
        ),
    ]);
    tl.in_point = 0.5;
    tl.out_point = 3.0;
    let text = ron::ser::to_string(&tl).unwrap();
    assert!(text.contains("in:0.5,out:3.0"), "{text}");
    let back: Timeline = ron::from_str(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    assert_eq!(back, tl);
    let back: Timeline = ron::from_str("(fps:24,duration:6.0)").unwrap();
    assert_eq!((back.fps, back.in_point, back.out_point), (24, 0.0, 6.0));
}

/// A project file without `in`/`out` gets the whole length as its range.
#[test]
fn toml_without_range_uses_whole_length() {
    let tl = toml::from_str::<File>("[timeline]\nfps = 60\nduration = 6.0\n")
        .unwrap()
        .timeline;
    assert_eq!((tl.fps, tl.in_point, tl.out_point), (60, 0.0, 6.0));
    let tl = toml::from_str::<File>("[timeline]\nduration = 6.0\nout = 4.0\n")
        .unwrap()
        .timeline;
    assert_eq!((tl.in_point, tl.out_point), (0.0, 4.0));
}

/// Prop tracks (M17 task 4): paths, evaluation, yaw wrapping, rename and delete.
#[test]
fn prop_tracks_animate_their_prop() {
    use crate::prop::{Prop, PropKind};
    let mut base = Scene::default();
    base.props
        .push(Prop::new(PropKind::ArmorStand, "Stand", Vec3::ZERO));
    let n = PropName::new("Stand");
    let pos = Property::Prop(n, PropField::Position);
    let yaw = Property::Prop(n, PropField::Yaw);
    let arm = Property::Prop(n, PropField::RightArm);
    assert_eq!(pos.path(), "props.Stand.position");
    assert_eq!(Property::from_path("props.Stand.yaw"), Some(yaw));
    assert_eq!(
        (pos.kind(), yaw.kind()),
        (ValueKind::Vec3, ValueKind::Scalar)
    );
    assert!(yaw.wraps() && !arm.wraps());
    assert_eq!(
        Property::every(&base).len(),
        Property::ALL.len() + Property::lists_of(&base).len() + 8
    );

    let mut tl = timeline(vec![scalar_track(
        yaw,
        &[(0.0, 350.0, Interp::Linear), (1.0, 10.0, Interp::Linear)],
    )]);
    let t = tl.track_mut(pos);
    t.set_key(Key {
        time: 0.0,
        value: Value::Vec3(Vec3::ZERO),
        interp: Interp::Linear,
        in_handle: None,
        out_handle: None,
    });
    t.set_key(Key {
        time: 1.0,
        value: Value::Vec3(Vec3::new(2.0, 0.0, 0.0)),
        interp: Interp::Linear,
        in_handle: None,
        out_handle: None,
    });
    let s = tl.scene_at(&base, 0.5);
    assert!(near(s.props[0].position.x, 1.0));
    assert!(near(s.props[0].yaw, 0.0), "the short way round");
    assert_eq!(arm.get(&s), Some(Value::Vec3(base.props[0].right_arm)));

    // A track whose prop is gone changes nothing.
    let mut other = base.clone();
    other.props[0].name = "Other".into();
    assert_eq!(tl.scene_at(&other, 0.5), other);

    let text = tl.to_toml_section();
    assert!(
        text.contains("property = \"props.Stand.position\""),
        "{text}"
    );
    let back = toml::from_str::<File>(&text).unwrap().timeline;
    assert_eq!(back, tl);

    tl.rename_prop("Stand", "Other");
    assert!(near(tl.scene_at(&other, 0.5).props[0].position.x, 1.0));
    tl.remove_prop("Other");
    assert!(tl.tracks.is_empty());
}

// ---- M20: Bézier handles, list properties, engine.spp ----

fn sample_all(track: &Track) -> Vec<f32> {
    (0..=200)
        .map(|i| track.graph_value(f64::from(i) * 0.02).unwrap().x)
        .collect()
}

#[test]
fn make_bezier_keeps_the_curve() {
    for mode in [Interp::Linear, Interp::Smooth, Interp::Ease] {
        let mut track = scalar_track(
            Property::SunAltitude,
            &[
                (0.0, 0.0, mode),
                (1.0, 10.0, mode),
                (2.5, 4.0, mode),
                (4.0, 20.0, mode),
            ],
        );
        let before = sample_all(&track);
        for i in 0..3 {
            track.make_bezier(i);
        }
        assert!(track.keys[..3].iter().all(|k| k.interp == Interp::Bezier));
        assert!(track.keys[0].out_handle.is_some() && track.keys[3].in_handle.is_some());
        for (a, b) in before.iter().zip(sample_all(&track)) {
            assert!((a - b).abs() < 1e-4, "{mode:?}: {a} vs {b}");
        }
    }
    // Step keys and the last key stay as they are.
    let mut track = scalar_track(
        Property::SunAltitude,
        &[(0.0, 0.0, Interp::Step), (1.0, 1.0, Interp::Smooth)],
    );
    track.make_bezier(0);
    track.make_bezier(1);
    assert_eq!(track.keys[0].interp, Interp::Step);
    assert_eq!(track.keys[1].interp, Interp::Smooth);
}

fn bezier_track(out: Handle, inn: Handle) -> Track {
    let mut track = scalar_track(
        Property::SunAltitude,
        &[(0.0, 0.0, Interp::Bezier), (1.0, 1.0, Interp::Smooth)],
    );
    track.keys[0].out_handle = Some(out);
    track.keys[1].in_handle = Some(inn);
    track
}

#[test]
fn bezier_handles_shape_the_segment() {
    let flat = |dt: f64| Handle::new(dt, Vec3::ZERO);
    // Flat handles a third long are `ease`.
    let track = bezier_track(flat(1.0 / 3.0), flat(-1.0 / 3.0));
    let ease = scalar_track(
        Property::SunAltitude,
        &[(0.0, 0.0, Interp::Ease), (1.0, 1.0, Interp::Smooth)],
    );
    for (a, b) in sample_all(&track).iter().zip(sample_all(&ease)) {
        assert!((a - b).abs() < 1e-5, "{a} vs {b}");
    }
    // Symmetric handles cross the middle at the middle.
    let track = bezier_track(flat(0.6), flat(-0.6));
    assert!(near(track.graph_value(0.5).unwrap().x, 0.5));
    // Longer flat handles hold the ends longer.
    assert!(track.graph_value(0.2).unwrap().x < ease.graph_value(0.2).unwrap().x);
    // Handles pointing past the keys overshoot.
    let up = Handle::new(0.3, Vec3::new(1.0, 0.0, 0.0));
    let track = bezier_track(up, Handle::new(-0.3, Vec3::new(1.0, 0.0, 0.0)));
    let peak = sample_all(&track).into_iter().fold(f32::MIN, f32::max);
    assert!(peak > 1.2, "{peak}");
    // A missing handle takes the smooth tangent: no handles at all is `smooth`.
    let mut bare = bezier_track(flat(0.3), flat(-0.3));
    bare.keys[0].out_handle = None;
    bare.keys[1].in_handle = None;
    let smooth = scalar_track(
        Property::SunAltitude,
        &[(0.0, 0.0, Interp::Smooth), (1.0, 1.0, Interp::Smooth)],
    );
    assert_eq!(sample_all(&bare), sample_all(&smooth));
}

#[test]
fn long_handles_never_run_time_backwards() {
    // Handles longer than the segment are clamped, so the value is still a function of time.
    let track = bezier_track(
        Handle::new(5.0, Vec3::new(2.0, 0.0, 0.0)),
        Handle::new(-5.0, Vec3::new(-2.0, 0.0, 0.0)),
    );
    let values = sample_all(&track);
    assert!(values.iter().all(|v| v.is_finite()));
    // Both clamp to half the segment with their slopes kept: (0.5, 0.2) and (−0.5, −0.2),
    // a curve rising steadily from 0 to 1.
    for w in values.windows(2) {
        assert!(w[1] >= w[0] - 1e-6, "{w:?}");
    }
    assert!(near(track.graph_value(0.5).unwrap().x, 0.5));
}

#[test]
fn vector_bezier_shares_time_and_moves_each_component() {
    let mut track = Track::new(Property::FogColor);
    track.set_key(Key::new(0.0, Value::Vec3(Vec3::ZERO), Interp::Smooth));
    track.set_key(Key::new(1.0, Value::Vec3(Vec3::ONE), Interp::Smooth));
    let before: Vec<Vec3> = (0..=10)
        .map(|i| track.graph_value(f64::from(i) / 10.0).unwrap())
        .collect();
    track.make_bezier(0);
    let (_, out) = track.handles(0);
    assert_eq!(track.keys[0].out_handle, out);
    for (i, b) in before.iter().enumerate() {
        let a = track.graph_value(i as f64 / 10.0).unwrap();
        assert!((a - *b).abs().max_element() < 1e-5);
    }
    // Lifting only the red handle bends only red.
    track.keys[0].out_handle = Some(Handle::new(1.0 / 3.0, Vec3::new(1.0, 0.0, 0.0)));
    let mid = track.graph_value(0.5).unwrap();
    assert!(mid.x > 0.6 && near(mid.y, 0.5) && near(mid.z, 0.5), "{mid}");
}

#[test]
fn handles_are_none_at_ends_steps_and_on_the_position() {
    let track = scalar_track(
        Property::SunAltitude,
        &[
            (0.0, 0.0, Interp::Linear),
            (1.0, 3.0, Interp::Step),
            (2.0, 6.0, Interp::Linear),
        ],
    );
    let (inn, out) = track.handles(0);
    assert_eq!(inn, None);
    assert_eq!(out, Some(Handle::new(1.0 / 3.0, Vec3::new(1.0, 0.0, 0.0))));
    assert_eq!(track.handles(1).1, None, "a step segment has no handles");
    assert_eq!(track.handles(2), (None, None));
    let path = path_track(
        &[
            (0.0, Vec3::ZERO, Interp::Bezier),
            (1.0, Vec3::ONE, Interp::Smooth),
        ],
        false,
    );
    assert_eq!(path.handles(0), (None, None));
    // The position path treats `bezier` as `smooth`.
    let smooth = path_track(
        &[
            (0.0, Vec3::ZERO, Interp::Smooth),
            (1.0, Vec3::ONE, Interp::Smooth),
        ],
        false,
    );
    assert_eq!(path.graph_value(0.3), smooth.graph_value(0.3));
}

#[test]
fn handles_round_trip_through_toml_and_ron() {
    let mut track = bezier_track(
        Handle::new(0.25, Vec3::new(1.5, 0.0, 0.0)),
        Handle::new(-0.125, Vec3::new(-0.5, 0.0, 0.0)),
    );
    track.keys[1].out_handle = Some(Handle::new(0.5, Vec3::new(0.0, 0.0, 0.0)));
    let mut colour = Track::new(Property::FogColor);
    let mut key = Key::new(0.0, Value::Vec3(Vec3::ONE), Interp::Bezier);
    key.out_handle = Some(Handle::new(0.2, Vec3::new(0.1, -0.2, 0.3)));
    colour.set_key(key);
    let tl = timeline(vec![track, colour]);
    let text = tl.to_toml_section();
    assert!(
        text.contains("interp = \"bezier\", out = [0.25, 1.5]"),
        "{text}"
    );
    assert!(text.contains("in = [-0.125, -0.5]"), "{text}");
    assert!(text.contains("out = [0.2, 0.1, -0.2, 0.3]"), "{text}");
    let back: File = toml::from_str(&text).unwrap();
    assert_eq!(back.timeline, tl);
    let pretty = toml::to_string_pretty(&File {
        timeline: tl.clone(),
    })
    .unwrap();
    assert_eq!(toml::from_str::<File>(&pretty).unwrap().timeline, tl);
    let ron_text = ron::to_string(&tl).unwrap();
    assert_eq!(ron::from_str::<Timeline>(&ron_text).unwrap(), tl);
    // A handle of the wrong length is an error, as any malformed key.
    assert!(
        toml::from_str::<File>(
            "[timeline]\n[[timeline.tracks]]\nproperty = \"sun.altitude\"\n\
             keys = [{ time = 0.0, value = 1.0, out = [1.0] }]\n"
        )
        .is_err()
    );
    // Old files without handles read as before.
    let old: File = toml::from_str(
        "[timeline]\n[[timeline.tracks]]\nproperty = \"sun.altitude\"\n\
         keys = [{ time = 0.0, value = 1.0, interp = \"ease\" }]\n",
    )
    .unwrap();
    assert_eq!(old.timeline.tracks[0].keys[0].in_handle, None);
}

#[test]
fn list_properties_name_their_entries() {
    let mut scene = Scene::default();
    scene.fog.layers = vec![crate::FogLayer::default(); 2];
    scene.sky.gradient = crate::default_gradient();
    scene.materials = vec![
        {
            let mut m = crate::MaterialOverride::new(
                crate::MaterialTarget::parse("#minecraft:leaves").unwrap(),
            );
            m.subsurface = Some(0.4);
            m
        },
        {
            let mut m =
                crate::MaterialOverride::new(crate::MaterialTarget::parse("stone").unwrap());
            m.smoothness = Some(0.2);
            m
        },
        {
            let mut m =
                crate::MaterialOverride::new(crate::MaterialTarget::parse("stone").unwrap());
            m.emission = Some(1.0);
            m
        },
    ];
    let list = Property::lists_of(&scene);
    let paths: Vec<&str> = list.iter().map(|p| p.path()).collect();
    assert!(paths.contains(&"fog.layers.1.density"), "{paths:?}");
    assert!(!paths.contains(&"fog.layers.2.density"));
    assert!(paths.contains(&"sky.gradient.0.color"));
    assert!(paths.contains(&"materials.#minecraft:leaves.subsurface"));
    // Only the winning stone entry, and only the field it sets.
    assert!(paths.contains(&"materials.minecraft:stone.emission"));
    assert!(!paths.contains(&"materials.minecraft:stone.smoothness"));
    for p in &list {
        assert_eq!(Property::from_path(p.path()), Some(*p), "{}", p.path());
    }
    // A target without a namespace names the same track.
    assert_eq!(
        Property::from_path("materials.stone.emission").map(|p| p.path()),
        Some("materials.minecraft:stone.emission")
    );
    assert_eq!(Property::from_path("fog.layers.4.height"), None);
    assert_eq!(Property::from_path("sky.gradient.8.color"), None);
    assert_eq!(Property::from_path("materials.stone.refractive"), None);

    let density = Property::FogLayer(1, LayerField::Density);
    let colour = Property::GradientStop(0, StopField::Color);
    let glow = Property::from_path("materials.minecraft:stone.emission").unwrap();
    assert_eq!(colour.kind(), ValueKind::Vec3);
    let mut tl = timeline(vec![
        scalar_track(
            density,
            &[(0.0, 0.0, Interp::Linear), (1.0, 1.0, Interp::Linear)],
        ),
        scalar_track(
            glow,
            &[(0.0, 2.0, Interp::Linear), (1.0, 4.0, Interp::Linear)],
        ),
    ]);
    tl.track_mut(colour)
        .set_key(Key::new(0.0, Value::Vec3(Vec3::X), Interp::Step));
    let at = tl.scene_at(&scene, 0.5);
    assert!(near(at.fog.layers[1].density, 0.5));
    assert_eq!(at.fog.layers[0], scene.fog.layers[0]);
    assert_eq!(at.sky.gradient[0].color, Vec3::X);
    assert_eq!(at.materials[2].emission, Some(3.0), "the last stone entry");
    assert_eq!(at.materials[1], scene.materials[1]);
    // Tracks of entries the scene lacks change nothing.
    let mut less = scene.clone();
    less.fog.layers.truncate(1);
    less.materials.clear();
    let at = tl.scene_at(&less, 0.5);
    assert_eq!((at.fog.layers.len(), at.materials.len()), (1, 0));
}

#[test]
fn new_scene_properties_read_and_write() {
    let mut scene = Scene::default();
    for (p, v) in [
        (Property::SkyMapPitch, Value::Scalar(12.0)),
        (Property::SkyMapRoll, Value::Scalar(-30.0)),
        (Property::SkyColor, Value::Vec3(Vec3::new(0.1, 0.2, 0.3))),
        (Property::NightMoon, Value::Scalar(2.0)),
        (Property::NightStars, Value::Scalar(0.5)),
    ] {
        p.set(&mut scene, v);
        assert_eq!(p.get(&scene), Some(v), "{}", p.path());
    }
    assert_eq!(scene.sky.map.roll, -30.0);
    assert!(Property::SkyMapRoll.wraps() && !Property::SkyMapPitch.wraps());
    // Roll goes the short way and normalises like the camera's.
    assert!(near(
        eval(
            Property::SkyMapRoll,
            &[(0.0, 170.0, Interp::Linear), (1.0, -170.0, Interp::Linear)],
            0.5
        )
        .abs(),
        180.0
    ));
}

#[test]
fn spp_is_rounded_and_off_the_scene() {
    let mut tl = timeline(vec![scalar_track(
        Property::EngineSpp,
        &[(0.0, 16.0, Interp::Linear), (1.0, 33.0, Interp::Linear)],
    )]);
    assert_eq!(tl.spp_at(0.0), Some(16));
    assert_eq!(tl.spp_at(0.5), Some(25)); // 24.5 rounds up
    assert_eq!(tl.spp_at(2.0), Some(33));
    let base = Scene::default();
    assert_eq!(tl.scene_at(&base, 0.5), base, "spp never touches the scene");
    tl.tracks[0].keys[0].value = Value::Scalar(-5.0);
    assert_eq!(tl.spp_at(0.0), Some(1), "at least one sample");
    tl.tracks[0].enabled = false;
    assert_eq!(tl.spp_at(0.0), None);
    assert!(!Property::EngineSpp.in_scene());
}
