use super::*;
use crate::new_project::NewProject;
use crate::output::{Canvas, OutputFormat};
use crate::project_file::{EngineChoice, ProjectMode, Variant, View};
use aktis_scene::timeline::{Interp, Key, Property, Value};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aktis-template-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A Video project with placement, keys, a world and changed settings.
fn video() -> ProjectFile {
    let mut p = ProjectFile {
        mode: ProjectMode::Video,
        canvas: Canvas::new(1280, 720),
        ..ProjectFile::default()
    };
    p.world.save = Some(PathBuf::from("/saves/Castle"));
    p.world.radius = 20;
    p.packs.enabled = vec![PathBuf::from("/packs/a.zip")];
    p.engine.kind = EngineChoice::PathTracer;
    p.engine.spp = 512;
    p.scene.camera.position = glam::Vec3::new(100.0, 90.0, -40.0);
    p.scene.sun.altitude = 12.0;
    p.scene.fog.density = 0.03;
    p.scene.props.push(aktis_scene::Prop::default());
    p.scene.clip.enabled = true;
    p.timeline.fps = 24;
    p.timeline.duration = 20.0;
    p.timeline.out_point = 20.0;
    p.timeline.track_mut(Property::SunAltitude).set_key(Key {
        time: 1.0,
        value: Value::Scalar(30.0),
        interp: Interp::Smooth,
        in_handle: None,
        out_handle: None,
    });
    p.output.format = OutputFormat::MovProres;
    p
}

#[test]
fn templates_keep_settings_not_placement() {
    let p = video();
    let t = of(&p, false);
    assert_eq!(t.mode, ProjectMode::Video);
    assert_eq!(t.canvas, p.canvas);
    assert_eq!(
        (t.engine.kind, t.engine.spp),
        (EngineChoice::PathTracer, 512)
    );
    assert_eq!(t.output.format, OutputFormat::MovProres);
    assert_eq!((t.scene.sun.altitude, t.scene.fog.density), (12.0, 0.03));
    assert_eq!(t.scene.camera, aktis_scene::Camera::default());
    assert!(t.scene.props.is_empty() && !t.scene.clip.enabled);
    assert!(
        t.timeline.tracks.iter().all(|tr| tr.keys.is_empty()),
        "no keys"
    );
    assert_eq!((t.timeline.fps, t.timeline.duration), (24, 20.0));
    assert_eq!(t.world, WorldSection::default(), "no world unless asked");
    assert!(t.packs.enabled.is_empty());
    let with_world = of(&p, true);
    assert_eq!(with_world.world.save, p.world.save);
    assert_eq!(with_world.packs, p.packs);

    // An Image project's variants stay, its views don't.
    let mut image = p.clone();
    image.mode = ProjectMode::Image;
    image.views = vec![View::default()];
    image.variants = vec![Variant::of("Dusk".to_owned(), &image.scene)];
    let t = of(&image, false);
    assert!(t.views.is_empty());
    assert_eq!(t.variants.len(), 1);
}

#[test]
fn templates_save_list_and_replace() {
    let dir = temp("dir");
    let project_root = temp("project");
    std::fs::create_dir_all(project_root.join("sky")).unwrap();
    std::fs::write(project_root.join("sky/noon.hdr"), b"hdr").unwrap();
    let mut p = of(&video(), false);
    p.scene.sky.map.path = "sky/noon.hdr".to_owned();
    p.scene.sky.map.faces[0] = "../outside.png".to_owned();

    let b = save(&dir, "b film", &p, Some(&project_root)).unwrap();
    save(&dir, "A still", &of(&ProjectFile::default(), false), None).unwrap();
    std::fs::create_dir_all(dir.join("not a template")).unwrap();
    let names: Vec<String> = list(&dir).into_iter().map(|(_, n)| n).collect();
    assert_eq!(names, ["A still", "b film"], "templates only, by name");
    assert_eq!(std::fs::read(b.join("sky/noon.hdr")).unwrap(), b"hdr");
    assert!(
        !dir.join("outside.png").exists(),
        "paths out of the folder aren't copied"
    );
    assert_eq!(
        ProjectFile::read(&b.join(project_dir::FILE_NAME)).unwrap(),
        p
    );

    // Saving under a taken name replaces the template.
    std::fs::write(b.join("old.txt"), "x").unwrap();
    let again = save(&dir, "b film", &of(&ProjectFile::default(), false), None).unwrap();
    assert_eq!(again, b);
    assert!(!b.join("old.txt").exists());
    assert_eq!(list(&dir).len(), 2);
    assert!(list(&dir.join("missing")).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&project_root);
}

#[test]
fn a_new_project_from_a_template_has_its_settings() {
    let t = of(&video(), false);
    let mut values = NewProject::new(ProjectMode::Image, temp("new"));
    values.take_template(&t);
    assert_eq!(values.mode, ProjectMode::Video);
    assert_eq!((values.width, values.height), (1280, 720));
    assert_eq!((values.fps, values.duration), (24, 20.0));
    let file = values.build(Some(&t), None);
    assert_eq!(file.mode, ProjectMode::Video);
    assert_eq!(file.canvas, t.canvas);
    assert_eq!(file.engine, t.engine);
    assert_eq!(file.output.format, OutputFormat::MovProres);
    assert_eq!(file.scene.sun, t.scene.sun);
    assert_eq!(file.scene.fog, t.scene.fog);
    assert_eq!((file.timeline.fps, file.timeline.duration), (24, 20.0));
    assert!(file.world.save.is_none());

    // The sky image comes along into the new folder.
    let from = temp("from");
    let to = temp("to");
    std::fs::create_dir_all(from.join("sky")).unwrap();
    std::fs::write(from.join("sky/a.exr"), b"exr").unwrap();
    let mut with_sky = file.clone();
    with_sky.scene.sky.map.path = "sky/a.exr".to_owned();
    copy_scene_files(&with_sky, &from, &to).unwrap();
    assert_eq!(std::fs::read(to.join("sky/a.exr")).unwrap(), b"exr");
    for d in [from, to, values.location] {
        let _ = std::fs::remove_dir_all(d);
    }
}
