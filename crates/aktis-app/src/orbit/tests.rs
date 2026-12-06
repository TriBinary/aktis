use super::*;

fn orbit() -> Orbit {
    Orbit {
        center: Vec3::new(100.0, 64.0, -50.0),
        radius: 20.0,
        height: 10.0,
        start_angle: 0.0,
        turns: 1.0,
        start: 2.0,
        duration: 8.0,
    }
}

fn keys(tl: &Timeline, p: Property) -> Vec<(f64, Value)> {
    tl.track(p)
        .map(|t| t.keys.iter().map(|k| (k.time, k.value)).collect())
        .unwrap_or_default()
}

/// Horizontal distance from the centre.
fn horizontal(o: &Orbit, p: Vec3) -> f32 {
    let d = p - o.center;
    d.x.hypot(d.z)
}

#[test]
fn keys_lie_on_the_circle_at_the_height() {
    let o = orbit();
    let k = o.keys();
    assert_eq!(k.len(), 17, "16 per turn plus the closing key");
    for (_, p) in &k {
        assert!((horizontal(&o, *p) - 20.0).abs() < 1e-3);
        assert!((p.y - 74.0).abs() < 1e-4);
    }
    // Angle 0 is south (+z); the turn closes where it started.
    assert!((k[0].1 - Vec3::new(100.0, 74.0, -30.0)).length() < 1e-4);
    assert!((k[16].1 - k[0].1).length() < 1e-3);
    // Times spread evenly from start to end.
    assert_eq!(k[0].0, 2.0);
    assert_eq!(k[8].0, 6.0);
    assert_eq!(k[16].0, 10.0);
}

#[test]
fn turns_set_the_key_count_and_direction() {
    let mut o = orbit();
    // Positive: clockwise from above, so a quarter turn from south reaches west (−x).
    let k = o.keys();
    assert!((k[4].1 - Vec3::new(80.0, 74.0, -50.0)).length() < 1e-3);
    // Negative: counter-clockwise, east (+x).
    o.turns = -1.0;
    let k = o.keys();
    assert!((k[4].1 - Vec3::new(120.0, 74.0, -50.0)).length() < 1e-3);
    o.turns = 2.0;
    assert_eq!(o.keys().len(), 33);
    // A fractional turn ends on its exact angle.
    o.turns = 0.3;
    let k = o.keys();
    assert_eq!(k.len(), 6, "ceil(0.3 × 16) = 5 segments");
    assert!((k[5].1 - o.position(108.0)).length() < 1e-3);
}

#[test]
fn defaults_start_where_the_camera_is() {
    let centre = Vec3::new(0.0, 80.0, 0.0);
    let camera = Camera {
        position: Vec3::new(30.0, 80.0, -40.0),
        ..Camera::default()
    };
    let o = Orbit::around(centre, &camera, 1.5);
    assert!((o.radius - 50.0).abs() < 1e-4);
    assert_eq!(o.height, 0.0);
    assert!((o.position(o.start_angle) - camera.position).length() < 1e-3);
    assert_eq!((o.turns, o.start, o.duration), (1.0, 1.5, DEFAULT_DURATION));
    // Close to the centre: the radius has a floor.
    let near = Camera {
        position: Vec3::new(1.0, 80.0, 0.0),
        ..Camera::default()
    };
    assert_eq!(Orbit::around(centre, &near, 0.0).radius, MIN_DEFAULT_RADIUS);
}

#[test]
fn apply_writes_smooth_constant_speed_keys_and_a_look_at_key() {
    let mut tl = Timeline::default();
    let o = orbit();
    o.apply(&mut tl);
    let pos = tl.track(Property::CameraPosition).unwrap();
    assert!(pos.enabled && pos.constant_speed);
    assert_eq!(pos.keys.len(), 17);
    assert!(pos.keys.iter().all(|k| k.interp == Interp::Smooth));
    assert_eq!(
        keys(&tl, Property::CameraLookAt),
        [(2.0, Value::Vec3(o.center))]
    );
    // The camera looks at the centre all the way round.
    for t in [2.0, 4.3, 9.9] {
        let cam = tl.scene_at(&aktis_scene::Scene::default(), t).camera;
        let to_centre = (o.center - cam.position).normalize();
        assert!(cam.forward().dot(to_centre) > 0.9999, "t = {t}");
    }
}

#[test]
fn the_path_stays_on_the_circle_between_keys() {
    let mut tl = Timeline::default();
    let o = orbit();
    o.apply(&mut tl);
    let path = tl.position_path().unwrap();
    let mut worst = 0.0f32;
    for i in 0..=400 {
        let t = 2.0 + 8.0 * f64::from(i) / 400.0;
        let r = horizontal(&o, path.sample(t));
        worst = worst.max((r / 20.0 - 1.0).abs());
    }
    assert!(worst < 0.013, "worst radius error {worst}");
    // Away from the ends the curve is practically the circle.
    let mut middle = 0.0f32;
    for i in 0..=400 {
        let t = 2.5 + 7.0 * f64::from(i) / 400.0;
        middle = middle.max((horizontal(&o, path.sample(t)) / 20.0 - 1.0).abs());
    }
    assert!(middle < 0.001, "radius error away from the ends {middle}");
}

#[test]
fn keys_in_the_range_are_replaced_and_others_kept() {
    let mut tl = Timeline::default();
    let key = |t: f64, v: Vec3| Key {
        time: t,
        value: Value::Vec3(v),
        interp: Interp::Linear,
        in_handle: None,
        out_handle: None,
    };
    for t in [1.0, 2.0, 5.0, 10.0, 10.5] {
        tl.track_mut(Property::CameraPosition)
            .set_key(key(t, Vec3::splat(t as f32)));
    }
    tl.track_mut(Property::CameraLookAt)
        .set_key(key(6.0, Vec3::ONE));
    tl.track_mut(Property::CameraLookAt)
        .set_key(key(0.5, Vec3::ZERO));
    orbit().apply(&mut tl);
    let pos = keys(&tl, Property::CameraPosition);
    assert_eq!(pos.len(), 17 + 2, "1.0 and 10.5 kept");
    assert_eq!(pos[0], (1.0, Value::Vec3(Vec3::splat(1.0))));
    assert_eq!(pos[18], (10.5, Value::Vec3(Vec3::splat(10.5))));
    let look = keys(&tl, Property::CameraLookAt);
    assert_eq!(look.len(), 2, "6.0 replaced, 0.5 kept");
    assert_eq!(look[0].0, 0.5);
}

#[test]
fn the_timeline_grows_to_fit() {
    let mut tl = Timeline::default(); // 10 s, out at the end
    let o = Orbit {
        start: 5.0,
        duration: 7.01,
        ..orbit()
    };
    o.apply(&mut tl);
    assert!(
        (tl.duration - (12.0 + 1.0 / 30.0)).abs() < 1e-9,
        "next frame"
    );
    assert_eq!(tl.out_point, tl.duration, "out followed the end");

    let mut tl = Timeline {
        out_point: 4.0,
        ..Timeline::default()
    };
    Orbit {
        start: 5.0,
        duration: 10.0,
        ..orbit()
    }
    .apply(&mut tl);
    assert_eq!(tl.duration, 15.0);
    assert_eq!(tl.out_point, 4.0, "out before the end stays");
}

#[test]
fn invalid_values_change_nothing() {
    for o in [
        Orbit {
            turns: 0.0,
            ..orbit()
        },
        Orbit {
            radius: 0.0,
            ..orbit()
        },
        Orbit {
            duration: 0.0,
            ..orbit()
        },
    ] {
        assert!(!o.is_valid());
        let mut tl = Timeline::default();
        o.apply(&mut tl);
        assert_eq!(tl, Timeline::default());
    }
}
