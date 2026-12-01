use super::*;
use aktis_scene::timeline::{Interp, Key, Property, Value};

fn key(timeline: &mut Timeline, t: f64, v: f32) {
    timeline.track_mut(Property::SunAltitude).set_key(Key {
        time: t,
        value: Value::Scalar(v),
        interp: Interp::Smooth,
    });
}

#[test]
fn a_drag_is_one_step() {
    let mut scene = Scene::default();
    let mut tl = Timeline::default();
    let mut h = History::new(&scene, &tl);
    // Ten frames of a slider pull: the mouse button is held.
    for i in 0..10 {
        scene.sun.altitude = 45.0 - i as f32;
        h.observe(&scene, &tl, false);
    }
    assert_eq!(h.undo_len(), 0, "nothing recorded while the button is held");
    h.observe(&scene, &tl, true);
    h.observe(&scene, &tl, true);
    assert_eq!(h.undo_len(), 1, "released: one step");
    assert!(h.undo(&mut scene, &mut tl));
    assert_eq!(scene.sun.altitude, 45.0, "back to before the drag");
    assert!(h.redo(&mut scene, &mut tl));
    assert_eq!(scene.sun.altitude, 36.0);
}

#[test]
fn undo_and_redo_walk_scene_and_timeline_steps() {
    let mut scene = Scene::default();
    let mut tl = Timeline::default();
    let mut h = History::new(&scene, &tl);
    key(&mut tl, 0.0, 10.0);
    h.observe(&scene, &tl, true);
    scene.fog.density = 0.05;
    h.observe(&scene, &tl, true);
    key(&mut tl, 1.0, 20.0);
    h.observe(&scene, &tl, true);
    let last = (scene.clone(), tl.clone());

    assert!(h.undo(&mut scene, &mut tl));
    assert_eq!(tl.track(Property::SunAltitude).unwrap().keys.len(), 1);
    assert!(h.undo(&mut scene, &mut tl));
    assert_eq!(scene.fog.density, Scene::default().fog.density);
    assert!(h.undo(&mut scene, &mut tl));
    assert_eq!(tl, Timeline::default());
    assert!(!h.undo(&mut scene, &mut tl), "nothing more to undo");
    assert!(!h.can_undo(&scene, &tl));

    for _ in 0..3 {
        assert!(h.redo(&mut scene, &mut tl));
    }
    assert!(!h.redo(&mut scene, &mut tl));
    assert_eq!((scene, tl), last);
}

#[test]
fn a_new_edit_clears_redo() {
    let mut scene = Scene::default();
    let mut tl = Timeline::default();
    let mut h = History::new(&scene, &tl);
    scene.sun.altitude = 10.0;
    h.observe(&scene, &tl, true);
    h.undo(&mut scene, &mut tl);
    assert!(h.can_redo(&scene, &tl));
    scene.sun.azimuth = 90.0;
    assert!(
        !h.can_redo(&scene, &tl),
        "an edit not yet recorded already hides redo"
    );
    h.observe(&scene, &tl, true);
    assert!(!h.redo(&mut scene, &mut tl));
    assert_eq!(scene.sun.altitude, 45.0);
    assert_eq!(scene.sun.azimuth, 90.0);
}

#[test]
fn an_unrecorded_edit_is_what_undo_undoes() {
    let mut scene = Scene::default();
    let mut tl = Timeline::default();
    let mut h = History::new(&scene, &tl);
    scene.sun.altitude = 10.0;
    assert!(h.can_undo(&scene, &tl));
    assert!(h.undo(&mut scene, &mut tl));
    assert_eq!(scene.sun.altitude, 45.0);
    assert!(h.redo(&mut scene, &mut tl));
    assert_eq!(scene.sun.altitude, 10.0);
}

#[test]
fn only_the_last_hundred_steps_are_kept() {
    let mut scene = Scene::default();
    let mut tl = Timeline::default();
    let mut h = History::new(&scene, &tl);
    for i in 1..=LIMIT + 20 {
        scene.sun.altitude = i as f32;
        h.observe(&scene, &tl, true);
    }
    assert_eq!(h.undo_len(), LIMIT);
    while h.undo(&mut scene, &mut tl) {}
    assert_eq!(scene.sun.altitude, 20.0, "the oldest 20 steps are gone");
}

#[test]
fn fly_camera_moves_are_never_steps() {
    let mut scene = Scene::default();
    let mut tl = Timeline::default();
    let mut h = History::new(&scene, &tl);
    scene.camera.fov_y = 33.0;
    h.observe(&scene, &tl, true);
    scene.camera.position.x += 5.0;
    scene.camera.yaw += 10.0;
    h.absorb_camera(&scene.camera);
    h.observe(&scene, &tl, true);
    assert_eq!(h.undo_len(), 1);
    assert!(h.undo(&mut scene, &mut tl));
    assert_eq!(scene.camera.fov_y, Camera::default().fov_y);
    assert_eq!(
        scene.camera.position,
        Camera::default().position,
        "undo restores the whole recorded scene"
    );
}

#[test]
fn reset_forgets_everything() {
    let mut scene = Scene::default();
    let mut tl = Timeline::default();
    let mut h = History::new(&scene, &tl);
    scene.sun.altitude = 10.0;
    h.observe(&scene, &tl, true);
    h.reset(&scene, &tl);
    assert!(!h.can_undo(&scene, &tl));
    assert!(!h.undo(&mut scene, &mut tl));
    assert_eq!(scene.sun.altitude, 10.0);
}
