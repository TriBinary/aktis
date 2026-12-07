use super::*;
use aktis_scene::timeline::{Interp, Key, Property, Value};

fn key(timeline: &mut Timeline, t: f64, v: f32) {
    timeline.track_mut(Property::SunAltitude).set_key(Key {
        time: t,
        value: Value::Scalar(v),
        interp: Interp::Smooth,
        in_handle: None,
        out_handle: None,
    });
}

#[test]
fn a_drag_is_one_step() {
    let mut scene = Scene::default();
    let mut tl = Timeline::default();
    let mut cv = Canvas::default();
    let mut vs: Vec<View> = Vec::new();
    let mut h = History::new(&scene, &tl, cv, &vs);
    // Ten frames of a slider pull: the mouse button is held.
    for i in 0..10 {
        scene.sun.altitude = 45.0 - i as f32;
        h.observe(&scene, &tl, cv, &vs, false);
    }
    assert_eq!(h.undo_len(), 0, "nothing recorded while the button is held");
    h.observe(&scene, &tl, cv, &vs, true);
    h.observe(&scene, &tl, cv, &vs, true);
    assert_eq!(h.undo_len(), 1, "released: one step");
    assert!(h.undo(&mut scene, &mut tl, &mut cv, &mut vs));
    assert_eq!(scene.sun.altitude, 45.0, "back to before the drag");
    assert!(h.redo(&mut scene, &mut tl, &mut cv, &mut vs));
    assert_eq!(scene.sun.altitude, 36.0);
}

#[test]
fn undo_and_redo_walk_scene_and_timeline_steps() {
    let mut scene = Scene::default();
    let mut tl = Timeline::default();
    let mut cv = Canvas::default();
    let mut vs: Vec<View> = Vec::new();
    let mut h = History::new(&scene, &tl, cv, &vs);
    key(&mut tl, 0.0, 10.0);
    h.observe(&scene, &tl, cv, &vs, true);
    scene.fog.density = 0.05;
    h.observe(&scene, &tl, cv, &vs, true);
    key(&mut tl, 1.0, 20.0);
    h.observe(&scene, &tl, cv, &vs, true);
    let last = (scene.clone(), tl.clone());

    assert!(h.undo(&mut scene, &mut tl, &mut cv, &mut vs));
    assert_eq!(tl.track(Property::SunAltitude).unwrap().keys.len(), 1);
    assert!(h.undo(&mut scene, &mut tl, &mut cv, &mut vs));
    assert_eq!(scene.fog.density, Scene::default().fog.density);
    assert!(h.undo(&mut scene, &mut tl, &mut cv, &mut vs));
    assert_eq!(tl, Timeline::default());
    assert!(
        !h.undo(&mut scene, &mut tl, &mut cv, &mut vs),
        "nothing more to undo"
    );
    assert!(!h.can_undo(&scene, &tl, cv, &vs));

    for _ in 0..3 {
        assert!(h.redo(&mut scene, &mut tl, &mut cv, &mut vs));
    }
    assert!(!h.redo(&mut scene, &mut tl, &mut cv, &mut vs));
    assert_eq!((scene, tl), last);
}

#[test]
fn a_new_edit_clears_redo() {
    let mut scene = Scene::default();
    let mut tl = Timeline::default();
    let mut cv = Canvas::default();
    let mut vs: Vec<View> = Vec::new();
    let mut h = History::new(&scene, &tl, cv, &vs);
    scene.sun.altitude = 10.0;
    h.observe(&scene, &tl, cv, &vs, true);
    h.undo(&mut scene, &mut tl, &mut cv, &mut vs);
    assert!(h.can_redo(&scene, &tl, cv, &vs));
    scene.sun.azimuth = 90.0;
    assert!(
        !h.can_redo(&scene, &tl, cv, &vs),
        "an edit not yet recorded already hides redo"
    );
    h.observe(&scene, &tl, cv, &vs, true);
    assert!(!h.redo(&mut scene, &mut tl, &mut cv, &mut vs));
    assert_eq!(scene.sun.altitude, 45.0);
    assert_eq!(scene.sun.azimuth, 90.0);
}

#[test]
fn an_unrecorded_edit_is_what_undo_undoes() {
    let mut scene = Scene::default();
    let mut tl = Timeline::default();
    let mut cv = Canvas::default();
    let mut vs: Vec<View> = Vec::new();
    let mut h = History::new(&scene, &tl, cv, &vs);
    scene.sun.altitude = 10.0;
    assert!(h.can_undo(&scene, &tl, cv, &vs));
    assert!(h.undo(&mut scene, &mut tl, &mut cv, &mut vs));
    assert_eq!(scene.sun.altitude, 45.0);
    assert!(h.redo(&mut scene, &mut tl, &mut cv, &mut vs));
    assert_eq!(scene.sun.altitude, 10.0);
}

#[test]
fn only_the_last_hundred_steps_are_kept() {
    let mut scene = Scene::default();
    let mut tl = Timeline::default();
    let mut cv = Canvas::default();
    let mut vs: Vec<View> = Vec::new();
    let mut h = History::new(&scene, &tl, cv, &vs);
    for i in 1..=LIMIT + 20 {
        scene.sun.altitude = i as f32;
        h.observe(&scene, &tl, cv, &vs, true);
    }
    assert_eq!(h.undo_len(), LIMIT);
    while h.undo(&mut scene, &mut tl, &mut cv, &mut vs) {}
    assert_eq!(scene.sun.altitude, 20.0, "the oldest 20 steps are gone");
}

#[test]
fn fly_camera_moves_are_never_steps() {
    let mut scene = Scene::default();
    let mut tl = Timeline::default();
    let mut cv = Canvas::default();
    let mut vs: Vec<View> = Vec::new();
    let mut h = History::new(&scene, &tl, cv, &vs);
    scene.camera.fov_y = 33.0;
    h.observe(&scene, &tl, cv, &vs, true);
    scene.camera.position.x += 5.0;
    scene.camera.yaw += 10.0;
    h.absorb_camera(&scene.camera);
    h.observe(&scene, &tl, cv, &vs, true);
    assert_eq!(h.undo_len(), 1);
    assert!(h.undo(&mut scene, &mut tl, &mut cv, &mut vs));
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
    let mut cv = Canvas::default();
    let mut vs: Vec<View> = Vec::new();
    let mut h = History::new(&scene, &tl, cv, &vs);
    scene.sun.altitude = 10.0;
    h.observe(&scene, &tl, cv, &vs, true);
    h.reset(&scene, &tl, cv, &vs);
    assert!(!h.can_undo(&scene, &tl, cv, &vs));
    assert!(!h.undo(&mut scene, &mut tl, &mut cv, &mut vs));
    assert_eq!(scene.sun.altitude, 10.0);
}

#[test]
fn canvas_changes_are_steps_and_keep_the_fov() {
    let mut scene = Scene::default();
    let mut tl = Timeline::default();
    let mut cv = Canvas::default();
    let mut vs: Vec<View> = Vec::new();
    let mut h = History::new(&scene, &tl, cv, &vs);
    let fov = scene.camera.fov_y;
    cv = Canvas::new(1080, 1920);
    assert!(h.can_undo(&scene, &tl, cv, &vs), "an edit in progress");
    h.observe(&scene, &tl, cv, &vs, true);
    assert_eq!(h.undo_len(), 1);
    assert!(h.undo(&mut scene, &mut tl, &mut cv, &mut vs));
    assert_eq!(cv, Canvas::default());
    assert!(h.redo(&mut scene, &mut tl, &mut cv, &mut vs));
    assert_eq!(cv, Canvas::new(1080, 1920));
    assert_eq!(scene.camera.fov_y, fov, "the vertical FOV stays");
}

#[test]
fn view_edits_are_steps() {
    let mut scene = Scene::default();
    let mut tl = Timeline::default();
    let mut cv = Canvas::default();
    let mut vs: Vec<View> = Vec::new();
    let mut h = History::new(&scene, &tl, cv, &vs);
    // Save view (with its picture), then rename, then delete: three steps.
    let mut gate = View::of("View 1".to_owned(), &scene.camera);
    gate.picture = "views/0001.png".to_owned();
    vs.push(gate);
    h.observe(&scene, &tl, cv, &vs, true);
    vs[0].name = "Gate".to_owned();
    h.observe(&scene, &tl, cv, &vs, true);
    vs.clear();
    h.observe(&scene, &tl, cv, &vs, true);
    assert_eq!(h.undo_len(), 3);
    assert!(h.undo(&mut scene, &mut tl, &mut cv, &mut vs));
    assert_eq!(vs.len(), 1, "delete undone");
    assert_eq!(
        (vs[0].name.as_str(), vs[0].picture.as_str()),
        ("Gate", "views/0001.png"),
        "the view comes back with its picture"
    );
    assert!(h.undo(&mut scene, &mut tl, &mut cv, &mut vs));
    assert_eq!(vs[0].name, "View 1");
    assert!(h.undo(&mut scene, &mut tl, &mut cv, &mut vs));
    assert!(vs.is_empty());
    assert!(h.redo(&mut scene, &mut tl, &mut cv, &mut vs));
    assert_eq!(vs.len(), 1);
}
