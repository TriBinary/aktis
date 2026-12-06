use super::*;
use aktis_scene::timeline::{Interp, Key, Value};
use glam::Vec3;

/// 30 fps, 10 s, in 1 s, out 2 s (frames 30..60).
fn timeline() -> Timeline {
    Timeline {
        in_point: 1.0,
        out_point: 2.0,
        ..Timeline::default()
    }
}

fn frame(t: f64) -> u32 {
    (t * 30.0).round() as u32
}

#[test]
fn play_starts_at_the_playhead_or_at_in() {
    let tl = timeline();
    let mut p = Playback::default();
    assert_eq!(frame(p.play(&tl, 1.5)), 45, "inside: from the playhead");
    assert!(p.is_playing());
    assert_eq!(frame(p.play(&tl, 0.2)), 30, "before in");
    assert_eq!(frame(p.play(&tl, 2.0)), 30, "at out (excluded)");
    assert_eq!(frame(p.play(&tl, 59.0 / 30.0)), 30, "on the last frame");
    let empty = Timeline {
        in_point: 3.0,
        out_point: 3.0,
        ..Timeline::default()
    };
    let mut p = Playback::default();
    assert_eq!(p.play(&empty, 0.5), 0.5);
    assert!(!p.is_playing(), "an empty range doesn't play");
}

#[test]
fn advance_follows_the_wall_clock_and_drops_frames() {
    let tl = timeline();
    let mut p = Playback::default();
    assert_eq!(p.advance(&tl, 0.1, false), None, "paused: nothing");
    p.play(&tl, 1.0);
    // Faster than the frame rate: the playhead stays on its frame.
    assert_eq!(frame(p.advance(&tl, 0.01, false).unwrap()), 30);
    assert_eq!(frame(p.advance(&tl, 0.01, false).unwrap()), 30);
    assert_eq!(frame(p.advance(&tl, 0.02, false).unwrap()), 31);
    // A slow frame (0.1 s = 3 frames) skips frames instead of slowing down.
    assert_eq!(frame(p.advance(&tl, 0.1, false).unwrap()), 34);
    // A stall is capped.
    assert_eq!(frame(p.advance(&tl, 5.0, false).unwrap()), 34 + 7);
    // Playhead values are frame times.
    let t = p.advance(&tl, 0.013, false).unwrap();
    assert_eq!(t, tl.frame_time(frame(t)));
}

#[test]
fn without_loop_it_stops_on_the_last_frame() {
    let tl = timeline();
    let mut p = Playback::default();
    p.play(&tl, 1.9);
    let t = p.advance(&tl, 0.2, false).unwrap();
    assert_eq!(frame(t), 59, "the frame at out isn't shown");
    assert!(!p.is_playing());
    assert_eq!(p.advance(&tl, 0.1, false), None);
}

#[test]
fn with_loop_it_wraps_to_in() {
    let tl = timeline();
    let mut p = Playback::default();
    p.play(&tl, 1.9);
    // 1.9 + 0.2 = 2.1 → 0.1 s past out → in + 0.1 s.
    let t = p.advance(&tl, 0.2, true).unwrap();
    assert_eq!(frame(t), 33);
    assert!(p.is_playing());
    // Exactly at out: back to in.
    let mut p = Playback::default();
    p.play(&tl, 59.0 / 30.0 - 0.5);
    p.seek(59.0 / 30.0);
    assert_eq!(frame(p.advance(&tl, 1.0 / 30.0, true).unwrap()), 30);
}

#[test]
fn toggle_and_seek() {
    let tl = timeline();
    let mut p = Playback::default();
    assert_eq!(frame(p.toggle(&tl, 1.2)), 36);
    assert!(p.is_playing());
    p.seek(1.5);
    assert_eq!(frame(p.advance(&tl, 0.0, false).unwrap()), 45);
    assert_eq!(p.toggle(&tl, 1.5), 1.5);
    assert!(!p.is_playing());
}

#[test]
fn clock_is_the_playhead_frame() {
    let tl = timeline();
    let c = clock(&tl, 1.5);
    assert_eq!(c.frame, Some(45));
    assert_eq!(c.time, 1.5);
    assert!((c.delta - 1.0 / 30.0).abs() < 1e-6);
    let c0 = clock(&tl, 0.0);
    assert_eq!((c0.frame, c0.time), (Some(0), 0.0));
}

#[test]
fn overlay_samples_the_path_between_the_keys() {
    let mut tl = Timeline::default();
    assert_eq!(path_overlay(&tl, 0.0), None, "no position track");
    let key = |t: f64, p: Vec3| Key {
        time: t,
        value: Value::Vec3(p),
        interp: Interp::Linear,
        in_handle: None,
        out_handle: None,
    };
    let track = tl.track_mut(Property::CameraPosition);
    track.set_key(key(1.0, Vec3::ZERO));
    let one = path_overlay(&tl, 0.0).unwrap();
    assert!(one.points.is_empty(), "one key: a dot, no line");
    assert_eq!(one.keys, [Vec3::ZERO]);
    assert_eq!(one.highlight, None);

    tl.track_mut(Property::CameraPosition)
        .set_key(key(2.0, Vec3::new(30.0, 0.0, 0.0)));
    let o = path_overlay(&tl, 2.0 + 0.4 / 30.0).unwrap();
    assert_eq!(
        o.points.len(),
        31,
        "one point per frame from frame 30 to 60"
    );
    assert_eq!(o.points[0], Vec3::ZERO);
    assert!((o.points[15] - Vec3::new(15.0, 0.0, 0.0)).length() < 1e-4);
    assert_eq!(o.points[30], Vec3::new(30.0, 0.0, 0.0));
    assert_eq!(o.highlight, Some(1), "the key within half a frame");

    tl.track_mut(Property::CameraPosition).enabled = false;
    assert_eq!(path_overlay(&tl, 0.0), None, "stopwatch off");
}

#[test]
fn shutter_snapshots_span_the_open_shutter_round_the_frame() {
    let mut tl = Timeline::default();
    let key = |t: f64, p: Vec3| Key {
        time: t,
        value: Value::Vec3(p),
        interp: Interp::Linear,
        in_handle: None,
        out_handle: None,
    };
    // 30 blocks a second at 30 fps: one block a frame.
    tl.track_mut(Property::CameraPosition)
        .set_key(key(1.0, Vec3::ZERO));
    tl.track_mut(Property::CameraPosition)
        .set_key(key(2.0, Vec3::new(30.0, 0.0, 0.0)));
    let base = aktis_scene::Scene::default();
    assert!(shutter(&tl, &base, 45, 0).is_empty(), "0° is off");
    // 180°: half a frame, centred on frame 45 (x = 15).
    let half = shutter(&tl, &base, 45, 180);
    assert_eq!(half.len(), aktis_render::SHUTTER_SAMPLES);
    let xs: Vec<f32> = half.iter().map(|c| c.position.x).collect();
    assert!(
        (xs[0] - 14.75).abs() < 1e-3 && (xs[7] - 15.25).abs() < 1e-3,
        "{xs:?}"
    );
    assert!(xs.windows(2).all(|w| w[1] > w[0]), "evenly forward: {xs:?}");
    let full = shutter(&tl, &base, 45, 360);
    assert!((full[7].position.x - full[0].position.x - 1.0).abs() < 1e-3);
}
