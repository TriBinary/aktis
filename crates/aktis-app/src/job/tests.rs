use super::*;

fn spec(frames: Range<u32>, target: JobTarget) -> JobSpec {
    JobSpec {
        kind: JobKind::Animation,
        engine: EngineChoice::Preview,
        pt: PtJobSettings {
            spp: 4,
            bounces: 2,
            pbr: true,
            denoise: false,
            temporal_denoise: false,
            lighting: Default::default(),
        },
        scene: Scene::default(),
        timeline: Timeline::default(),
        frames,
        size: (64, 36),
        target,
        skip_existing: false,
        shutter_angle: 0,
        output: FrameOutput::default(),
        dumps: None,
        seed_offset: 0,
        follow_camera: false,
    }
}

#[test]
fn frames_are_numbered_from_one_with_at_least_four_digits() {
    let dir = Path::new("/out");
    assert_eq!(
        frame_path(dir, "flyover", 0, 299, "png"),
        PathBuf::from("/out/flyover_0001.png")
    );
    assert_eq!(
        frame_path(dir, "flyover", 299, 299, "png"),
        PathBuf::from("/out/flyover_0300.png")
    );
    // Frame index 9999 is number 10000: five digits for every frame of that job.
    assert_eq!(
        frame_path(dir, "a", 0, 9999, "png"),
        PathBuf::from("/out/a_00001.png")
    );
    assert_eq!(
        frame_path(dir, "a", 9998, 9999, "png"),
        PathBuf::from("/out/a_09999.png")
    );
    assert_eq!(
        frame_path(dir, "a", 9998, 9998, "png"),
        PathBuf::from("/out/a_9999.png")
    );
}

#[test]
fn the_ffmpeg_pattern_matches_the_frame_names() {
    let dir = Path::new("/out");
    assert_eq!(
        frame_pattern(dir, "fly", 299),
        PathBuf::from("/out/fly_%04d.png")
    );
    assert_eq!(
        frame_pattern(dir, "fly", 9999),
        PathBuf::from("/out/fly_%05d.png")
    );
}

#[test]
fn spec_paths_follow_the_target() {
    let s = spec(
        30..60,
        JobTarget::Sequence {
            dir: "/out".into(),
            name: "x".into(),
        },
    );
    assert_eq!(s.frame_count(), 30);
    assert_eq!(s.path(30), PathBuf::from("/out/x_0031.png"));
    let still = spec(45..46, JobTarget::File("/out/still.png".into()));
    assert_eq!(still.path(45), PathBuf::from("/out/still.png"));
    let c = s.clock(45);
    assert_eq!((c.frame, c.time), (Some(45), 1.5));
}

#[test]
fn existing_files_are_found() {
    let dir = std::env::temp_dir().join(format!("aktis-job-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let s = spec(
        0..3,
        JobTarget::Sequence {
            dir: dir.clone(),
            name: "f".into(),
        },
    );
    assert!(s.existing_files().is_empty());
    std::fs::write(dir.join("f_0002.png"), b"x").unwrap();
    std::fs::write(dir.join("other_0001.png"), b"x").unwrap();
    assert_eq!(s.existing_files(), [dir.join("f_0002.png")]);
    // Resuming skips the frame on disk; replacing renders it again.
    assert_eq!(s.frames_to_render(), [0, 1, 2]);
    let resume = JobSpec {
        skip_existing: true,
        ..s.clone()
    };
    assert_eq!(resume.frames_to_render(), [0, 2]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn eta_is_the_mean_frame_time_times_frames_left() {
    assert_eq!(eta(Duration::from_secs(10), 0, 100), None);
    assert_eq!(
        eta(Duration::from_secs(10), 5, 100),
        Some(Duration::from_secs(190))
    );
    assert_eq!(eta(Duration::from_secs(10), 100, 100), Some(Duration::ZERO));
}

#[test]
fn labels_and_durations() {
    assert_eq!(format_duration(Duration::from_secs(5)), "5 s");
    assert_eq!(format_duration(Duration::from_secs(123)), "2:03");
    assert_eq!(format_duration(Duration::from_secs(3723)), "1:02:03");
    assert_eq!(frame_log_line(37, 300, 4.12), "frame 37/300 · 4.1 s");
    assert!(JobStatus::Paused.is_active());
    assert!(!JobStatus::Done.is_active());
    assert_eq!(JobStatus::Failed("x".into()).label(), "Failed");
}

#[test]
fn snapshots_fall_on_multiples_below_the_target() {
    let due: Vec<u32> = (1..=256).filter(|&s| snapshot_due(s, 64, 256)).collect();
    assert_eq!(due, [64, 128, 192], "the 256th sample is the render itself");
    assert!(!snapshot_due(64, 0, 256), "0 is off");
    assert_eq!(
        snapshot_path(Path::new("renders/0004.png"), 64),
        Path::new("renders/0004_s0064.png")
    );
    assert_eq!(
        snapshot_path(Path::new("renders/0004.exr"), 12_800),
        Path::new("renders/0004_s12800.png")
    );
}

/// M21 task 10: pass PNGs sit next to the frame, and only the path tracer with passes
/// writes them.
#[test]
fn pass_pngs_are_named_after_the_frame() {
    assert_eq!(
        pass_png_path(Path::new("renders/0004.exr"), "sun"),
        Path::new("renders/0004_sun.png")
    );
    assert_eq!(
        pass_png_path(Path::new("out/shot_0012.png"), "emission"),
        Path::new("out/shot_0012_emission.png")
    );
    let mut s = spec(0..1, JobTarget::File("/out/shot.png".into()));
    s.output.pass_pngs = true;
    s.pt.lighting.passes = true;
    assert!(!s.writes_pass_pngs(), "the preview has no passes");
    s.engine = EngineChoice::PathTracer;
    assert!(s.writes_pass_pngs());
    s.pt.lighting.passes = false;
    assert!(!s.writes_pass_pngs(), "passes off");
    s.pt.lighting.passes = true;
    s.output.pass_pngs = false;
    assert!(!s.writes_pass_pngs());
}

#[test]
fn animated_spp_and_materials_follow_the_frame() {
    use aktis_scene::timeline::{Interp, Key, Property, Value};
    let mut s = spec(0..30, JobTarget::File("/out/shot.png".into()));
    assert_eq!(
        (s.spp_at(0), s.spp_at(29)),
        (4, 4),
        "not animated: the job's"
    );
    let spp = s.timeline.track_mut(Property::EngineSpp);
    spp.set_key(Key::new(0.0, Value::Scalar(16.0), Interp::Linear));
    spp.set_key(Key::new(0.5, Value::Scalar(64.0), Interp::Linear));
    assert_eq!(s.spp_at(0), 16);
    assert_eq!(s.spp_at(15), 64, "frame 15 is at 0.5 s");
    let mut glow =
        aktis_scene::MaterialOverride::new(aktis_scene::MaterialTarget::parse("stone").unwrap());
    glow.emission = Some(0.0);
    s.scene.materials = vec![glow];
    let p = Property::from_path("materials.stone.emission").unwrap();
    let track = s.timeline.track_mut(p);
    track.set_key(Key::new(0.0, Value::Scalar(0.0), Interp::Linear));
    track.set_key(Key::new(1.0, Value::Scalar(3.0), Interp::Linear));
    assert_eq!(s.scene_at(10).materials[0].emission, Some(1.0));
}

#[test]
fn only_denoised_path_traced_animations_blend_over_time() {
    let mut s = spec(0..10, JobTarget::File(PathBuf::from("/out/a.png")));
    s.engine = EngineChoice::PathTracer;
    s.pt.denoise = true;
    s.pt.temporal_denoise = true;
    assert_eq!(s.wants_temporal(), aktis_pt::denoise::AVAILABLE);
    let off = |f: fn(&mut JobSpec)| {
        let mut o = s.clone();
        f(&mut o);
        assert!(!o.wants_temporal());
    };
    off(|o| o.kind = JobKind::Still);
    off(|o| o.engine = EngineChoice::Preview);
    off(|o| o.pt.denoise = false);
    off(|o| o.pt.temporal_denoise = false);
}

#[test]
fn big_jpeg_jobs_write_png() {
    let mut s = spec(0..1, JobTarget::File(PathBuf::from("/out/a.jpg")));
    s.output.format = ImageFormat::Jpeg;
    s.size = (16384, 9216);
    s.jpeg_to_png();
    assert_eq!(s.output.format, ImageFormat::Jpeg, "16 384 fits");
    s.size = (16385, 100);
    s.jpeg_to_png();
    assert_eq!(s.output.format, ImageFormat::Png);
    assert_eq!(s.path(0), PathBuf::from("/out/a.png"));
}
