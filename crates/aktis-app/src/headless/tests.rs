use std::io::Write;

use super::*;
use crate::job::JobTarget;

struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("aktis-cli-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn set_edits_dotted_paths_with_toml_values() {
    let text = "[camera]\nyaw = 10.0\n\n[engine]\nspp = 64\n";
    let out = apply_sets(
        text,
        &[
            ("camera.yaw".into(), "90".into()),
            ("engine.kind".into(), "PathTracer".into()),
            ("sky.transparent".into(), "true".into()),
            (
                "post.light_groups.sun.color".into(),
                "[1.0, 0.5, 0.0]".into(),
            ),
            ("canvas.width".into(), "\"640\"".into()),
        ],
    )
    .unwrap();
    let doc: toml::Table = toml::from_str(&out).unwrap();
    assert_eq!(doc["camera"]["yaw"].as_integer(), Some(90));
    assert_eq!(doc["engine"]["kind"].as_str(), Some("PathTracer"));
    assert_eq!(doc["engine"]["spp"].as_integer(), Some(64), "others kept");
    assert_eq!(doc["sky"]["transparent"].as_bool(), Some(true));
    assert_eq!(
        doc["post"]["light_groups"]["sun"]["color"]
            .as_array()
            .map(Vec::len),
        Some(3)
    );
    assert_eq!(
        doc["canvas"]["width"].as_str(),
        Some("640"),
        "quoted: a string"
    );
    assert!(apply_sets(text, &[("camera.yaw.x".into(), "1".into())]).is_err());
    assert!(apply_sets(text, &[("camera..yaw".into(), "1".into())]).is_err());
    assert_eq!(apply_sets(text, &[]).unwrap(), text);
    assert_eq!(parse_value("hdri"), toml::Value::String("hdri".into()));
    assert_eq!(parse_value("2.5"), toml::Value::Float(2.5));
}

#[test]
fn formats_come_from_the_extension() {
    assert_eq!(image_format(Path::new("a.PNG")), Some(ImageFormat::Png));
    assert_eq!(image_format(Path::new("a.jpeg")), Some(ImageFormat::Jpeg));
    assert_eq!(image_format(Path::new("a.exr")), Some(ImageFormat::Exr));
    assert_eq!(image_format(Path::new("a.mp4")), None);
    assert_eq!(
        video_format(Path::new("a.mp4"), OutputFormat::Mp4H265),
        Some(OutputFormat::Mp4H265)
    );
    assert_eq!(
        video_format(Path::new("a.mp4"), OutputFormat::Png),
        Some(OutputFormat::Mp4H264)
    );
    assert_eq!(
        video_format(Path::new("a.mov"), OutputFormat::Mp4H264),
        Some(OutputFormat::MovProres)
    );
    assert_eq!(
        project_name(Path::new("/p/My Shot/project.aktis.toml")),
        "My Shot"
    );
    assert_eq!(project_name(Path::new("/p/old.aktis.toml")), "old");
}

fn video_project() -> ProjectFile {
    let mut p = ProjectFile {
        mode: ProjectMode::Video,
        ..ProjectFile::default()
    };
    p.engine.kind = EngineChoice::PathTracer;
    p.timeline.out_point = 2.0; // 60 frames at 30 fps
    p.output.format = OutputFormat::Mp4H264;
    p
}

#[test]
fn jobs_go_where_the_project_and_out_say() {
    let t = Temp::new("plan");
    let root = t.0.join("Shot");
    let args = |out: Option<&str>| RenderArgs {
        project: root.clone(),
        out: out.map(PathBuf::from),
        ..RenderArgs::default()
    };

    // Video project, Deliver destination: the video in exports/, frames beside it.
    let p = video_project();
    let job = plan_job(&p, Some(&root), "Shot", &args(None), 8192).unwrap();
    assert_eq!(job.video, Some(root.join("exports/Shot.mp4")));
    assert_eq!(
        job.spec.target,
        JobTarget::Sequence {
            dir: root.join("exports/Shot_frames"),
            name: "Shot".into()
        }
    );
    assert_eq!(job.spec.frames, 0..60);
    let plan = job.spec.dumps.as_ref().expect("path tracer dumps");
    assert_eq!(plan.dir, root.join("dumps"));
    assert!(!plan.keep);

    // --out an image: an EXR sequence named after it; --frames a part.
    let mut a = args(Some("/o/take.exr"));
    a.frames = Some(9..12);
    let job = plan_job(&p, Some(&root), "Shot", &a, 8192).unwrap();
    assert_eq!(job.video, None);
    assert_eq!(job.spec.output.format, ImageFormat::Exr);
    assert_eq!(job.spec.frames, 9..12);
    assert_eq!(job.spec.path(9), PathBuf::from("/o/take_0010.exr"));
    // …but not with a video.
    let mut a = args(Some("/o/take.mov"));
    a.frames = Some(9..12);
    assert!(matches!(
        plan_job(&p, Some(&root), "Shot", &a, 8192),
        Err(Failure::Args(_))
    ));
    let mut a = args(Some("/o/one.png"));
    a.frames = Some(0..100);
    assert!(
        plan_job(&p, Some(&root), "Shot", &a, 8192).is_err(),
        "past the end"
    );
    // --dump needs one frame.
    let mut a = args(Some("/o/one.png"));
    a.dump = Some(PathBuf::from("/o/one.dump"));
    assert!(plan_job(&p, Some(&root), "Shot", &a, 8192).is_err());
    a.frames = Some(4..5);
    a.seed_offset = 500;
    let job = plan_job(&p, Some(&root), "Shot", &a, 8192).unwrap();
    let plan = job.spec.dumps.as_ref().unwrap();
    assert_eq!(plan.path(&job.spec.path(4)), PathBuf::from("/o/one.dump"));
    assert!(plan.keep);
    assert_eq!(job.spec.seed_offset, 500);
    assert!(
        plan_job(&p, Some(&root), "Shot", &args(Some("/o/x.gif")), 8192).is_err(),
        "unknown extension"
    );

    // Image project: a history render, numbered after what's there.
    let mut image = ProjectFile {
        mode: ProjectMode::Image,
        ..ProjectFile::default()
    };
    image.engine.kind = EngineChoice::PathTracer;
    image.engine.snapshot_every = 32;
    let job = plan_job(&image, Some(&root), "Shot", &args(None), 8192).unwrap();
    assert_eq!(job.history.as_deref(), Some("0001.png"));
    assert_eq!(
        job.spec.target,
        JobTarget::File(root.join("renders/0001.png"))
    );
    assert!(job.spec.output.exr_copy);
    assert_eq!(job.spec.output.snapshot_every, 32);
    let job = plan_job(&image, Some(&root), "Shot", &args(Some("/o/a.jpg")), 8192).unwrap();
    assert_eq!(job.history, None);
    assert_eq!(job.spec.output.format, ImageFormat::Jpeg);
    assert!(!job.spec.output.exr_copy);
    // A loose project file has no history.
    assert!(plan_job(&image, None, "Shot", &args(None), 8192).is_err());
    let mut a = args(Some("/o/a.png"));
    a.frames = Some(0..1);
    assert!(plan_job(&image, Some(&root), "Shot", &a, 8192).is_err());
}

/// A GPU adapter that isn't a software one (else the test skips).
fn has_gpu() -> bool {
    let instance = wgpu::Instance::default();
    match pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) {
        Ok(a) if a.get_info().device_type != wgpu::DeviceType::Cpu => true,
        _ => {
            eprintln!("no hardware GPU adapter; skipping");
            false
        }
    }
}

/// A handmade client jar (stone is a cube with a top face, no textures) and a save of one
/// chunk with a 16-block cube of stone.
fn handmade_world(t: &Temp) -> (PathBuf, PathBuf) {
    let jar = t.0.join("client.jar");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&jar).unwrap());
    let opts =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, text) in [
        (
            "assets/minecraft/blockstates/stone.json",
            r#"{"variants": {"": {"model": "block/stone"}}}"#,
        ),
        (
            "assets/minecraft/models/block/stone.json",
            r##"{"textures": {"all": "block/stone"}, "elements": [{"from": [0,0,0],
                "to": [16,16,16], "faces": {"up": {"texture": "#all"}}}]}"##,
        ),
    ] {
        zip.start_file(name, opts).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    // level.dat: gzip NBT { "": { Data: { LevelName: "Handmade" } } }.
    let mut nbt = vec![10u8, 0, 0, 10, 0, 4];
    nbt.extend_from_slice(b"Data");
    nbt.extend_from_slice(&[8, 0, 9]);
    nbt.extend_from_slice(b"LevelName");
    nbt.extend_from_slice(&[0, 8]);
    nbt.extend_from_slice(b"Handmade");
    nbt.extend_from_slice(&[0, 0]);
    let save = t.0.join("save");
    std::fs::create_dir_all(&save).unwrap();
    let mut gz = flate2::write::GzEncoder::new(
        std::fs::File::create(save.join("level.dat")).unwrap(),
        flate2::Compression::fast(),
    );
    gz.write_all(&nbt).unwrap();
    gz.finish().unwrap();
    // region/r.0.0.mca: chunk (0, 0) with one section of stone at y 64–79.
    let name = |out: &mut Vec<u8>, n: &str| {
        out.extend_from_slice(&(n.len() as u16).to_be_bytes());
        out.extend_from_slice(n.as_bytes());
    };
    let string = |out: &mut Vec<u8>, n: &str, v: &str| {
        out.push(8);
        name(out, n);
        name(out, v);
    };
    let mut chunk = vec![10u8, 0, 0];
    string(&mut chunk, "Status", "minecraft:full");
    chunk.push(3);
    name(&mut chunk, "DataVersion");
    chunk.extend_from_slice(&5023i32.to_be_bytes());
    chunk.push(9);
    name(&mut chunk, "sections");
    chunk.push(10);
    chunk.extend_from_slice(&1i32.to_be_bytes());
    chunk.push(1);
    name(&mut chunk, "Y");
    chunk.push(4);
    chunk.push(10);
    name(&mut chunk, "block_states");
    chunk.push(9);
    name(&mut chunk, "palette");
    chunk.push(10);
    chunk.extend_from_slice(&1i32.to_be_bytes());
    string(&mut chunk, "Name", "minecraft:stone");
    chunk.extend_from_slice(&[0, 0, 0, 0]); // palette entry, block_states, section, root
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    z.write_all(&chunk).unwrap();
    let z = z.finish().unwrap();
    let mut region = vec![0u8; 8192];
    region[..4].copy_from_slice(&[0, 0, 2, 1]); // sector 2, 1 sector long
    region.extend_from_slice(&(z.len() as u32 + 1).to_be_bytes());
    region.push(2); // zlib
    region.extend_from_slice(&z);
    region.resize(8192 + 4096, 0);
    std::fs::create_dir_all(save.join("region")).unwrap();
    std::fs::write(save.join("region/r.0.0.mca"), region).unwrap();
    (jar, save)
}

/// M15 task 11: `aktis render` of a handmade Image project: to `--out`, into the render
/// history, and the render-farm flow (two `--dump`s at different seed offsets, `--merge`).
#[test]
fn renders_a_project_without_a_window() {
    let _turn = crate::gpu_turn::take();
    if !has_gpu() {
        return;
    }
    let t = Temp::new("render");
    let (jar, save) = handmade_world(&t);
    let root = t.0.join("Shot");
    let mut p = ProjectFile {
        mode: ProjectMode::Image,
        ..ProjectFile::default()
    };
    p.world.jar = Some(jar);
    p.world.save = Some(save);
    p.world.center = Some([0, 0]);
    p.world.radius = 0;
    p.world.far_radius = 0;
    p.engine.kind = EngineChoice::PathTracer;
    p.engine.spp = 8;
    p.engine.denoise = false;
    p.canvas = crate::output::Canvas::new(64, 36);
    std::fs::create_dir_all(&root).unwrap();
    p.write(&root.join(project_dir::FILE_NAME)).unwrap();

    let out = t.0.join("out.png");
    run(RenderArgs {
        project: root.clone(),
        out: Some(out.clone()),
        sets: vec![
            ("camera.position".into(), "[8.0, 90.0, -12.0]".into()),
            ("camera.pitch".into(), "-35".into()),
        ],
        ..RenderArgs::default()
    })
    .unwrap();
    assert_eq!(::image::image_dimensions(&out).unwrap(), (64, 36));
    assert!(!root.join("renders").exists(), "--out adds no history");

    // History render: renders/0001.png, its EXR copy and an index entry; no dump left.
    run(RenderArgs {
        project: root.clone(),
        spp: Some(4),
        ..RenderArgs::default()
    })
    .unwrap();
    let history = RenderHistory::read(&root).unwrap();
    assert_eq!(history.renders.len(), 1);
    assert_eq!(history.renders[0].file, "0001.png");
    assert_eq!(history.renders[0].spp, Some(4));
    assert!(root.join("renders/0001.exr").is_file());
    assert!(!render_history::dump_path(&root, "0001.png").exists());

    // Farm: 8 spp at seed offsets 0 and 8, merged; continuing the first to 16 matches.
    let dump = |offset: u32, file: &str| {
        run(RenderArgs {
            project: root.clone(),
            out: Some(t.0.join(format!("{file}.exr"))),
            seed_offset: offset,
            dump: Some(t.0.join(format!("{file}.dump"))),
            ..RenderArgs::default()
        })
        .unwrap();
        t.0.join(format!("{file}.dump"))
    };
    let a = dump(0, "a");
    let b = dump(8, "b");
    let merged = t.0.join("merged.exr");
    run(RenderArgs {
        project: root.clone(),
        out: Some(merged.clone()),
        merge: vec![a.clone(), b.clone()],
        dump: Some(t.0.join("ab.dump")),
        ..RenderArgs::default()
    })
    .unwrap();
    let ab = aktis_pt::dump::Dump::read(&t.0.join("ab.dump"), false).unwrap();
    assert_eq!(ab.samples(), 16);
    assert_eq!(ab.ranges, aktis_pt::dump::one_range(0, 16));
    let straight = t.0.join("straight.exr");
    run(RenderArgs {
        project: root.clone(),
        out: Some(straight.clone()),
        spp: Some(16),
        ..RenderArgs::default()
    })
    .unwrap();
    let (m, s) = (
        aktis_render::export::read_exr(&merged).unwrap(),
        aktis_render::export::read_exr(&straight).unwrap(),
    );
    for (x, y) in m.rgba.iter().zip(&s.rgba) {
        for i in 0..3 {
            assert!(
                (x[i] - y[i]).abs() <= 1e-4 * y[i].abs().max(1.0),
                "{x:?} vs {y:?}"
            );
        }
    }
    // Overlapping samples are refused.
    let again = dump(4, "c");
    assert!(matches!(
        run(RenderArgs {
            project: root.clone(),
            out: Some(t.0.join("bad.png")),
            merge: vec![a, again],
            ..RenderArgs::default()
        }),
        Err(Failure::Render(_))
    ));
    // A project that can't load fails with code 1, bad arguments with 2.
    let e = run(RenderArgs {
        project: t.0.join("missing"),
        ..RenderArgs::default()
    })
    .unwrap_err();
    assert_eq!(e.code(), 2);
}
