use super::*;
use crate::output::OutputFormat;
use crate::project_file::EngineChoice;
use std::path::PathBuf;

/// A Video project whose every group differs from the default.
fn source() -> ProjectFile {
    let mut p = ProjectFile {
        mode: ProjectMode::Video,
        ..ProjectFile::default()
    };
    let s = &mut p.scene;
    s.camera.fov_y = 30.0;
    s.sun.altitude = 5.0;
    s.sky.seen_intensity = 0.5;
    s.water.wave_height = 0.7;
    s.fog.density = 0.04;
    s.materials.clear();
    s.post.tonemapper = aktis_scene::Tonemapper::Agx;
    s.clip.enabled = true;
    p.engine.kind = EngineChoice::PathTracer;
    p.engine.spp = 2048;
    p.engine.shader_pack = Some(PathBuf::from("/packs/other.zip"));
    p.output.format = OutputFormat::MovProres;
    p.world.radius = 30;
    p
}

fn target(mode: ProjectMode) -> ProjectFile {
    let mut t = ProjectFile {
        mode,
        ..ProjectFile::default()
    };
    t.scene.materials = aktis_scene::MaterialOverride::new_project_defaults();
    t.engine.shader_pack = Some(PathBuf::from("/packs/mine.zip"));
    t
}

#[test]
fn only_the_chosen_groups_change() {
    let src = source();
    for g in Group::ALL {
        let before = target(ProjectMode::Video);
        let mut t = before.clone();
        copy(&mut t, &src, &[g]);
        // Put the group back from `before`: nothing else may have changed.
        let mut back = t.clone();
        copy(&mut back, &before, &[g]);
        assert_eq!(back, before, "{g:?} changed more than its group");
        assert_ne!(t, before, "{g:?} changed nothing");
    }
    let mut t = target(ProjectMode::Video);
    copy(&mut t, &src, &[Group::Sky, Group::Fog]);
    assert_eq!((t.scene.sun.altitude, t.scene.fog.density), (5.0, 0.04));
    assert_eq!(t.scene.camera, aktis_scene::Camera::default());
    assert_eq!(t.scene.water, aktis_scene::Water::default());
    assert!(!t.scene.clip.enabled, "the clip box is never copied");
    assert_eq!(t.world, target(ProjectMode::Video).world, "nor the world");
}

#[test]
fn render_keeps_the_shader_pack_and_output_needs_two_videos() {
    let src = source();
    let mut t = target(ProjectMode::Video);
    copy(&mut t, &src, &[Group::Render]);
    assert_eq!(
        (t.engine.kind, t.engine.spp),
        (EngineChoice::PathTracer, 2048)
    );
    assert_eq!(t.engine.shader_pack, Some(PathBuf::from("/packs/mine.zip")));

    let mut image = target(ProjectMode::Image);
    copy(&mut image, &src, &Group::ALL);
    assert_eq!(image.output, target(ProjectMode::Image).output);
    assert!(!Group::Output.applies(ProjectMode::Image, ProjectMode::Video));
    assert!(!Group::Output.applies(ProjectMode::Video, ProjectMode::Image));
    assert!(Group::Output.applies(ProjectMode::Video, ProjectMode::Video));
    assert!(Group::Camera.applies(ProjectMode::Image, ProjectMode::Video));
    let defaults: Vec<_> = Group::ALL
        .into_iter()
        .filter(|g| !g.on_by_default())
        .collect();
    assert_eq!(defaults, [Group::Camera, Group::Output]);
}
