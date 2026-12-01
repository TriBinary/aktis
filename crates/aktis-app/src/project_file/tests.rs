use super::*;
use crate::output::OutputFormat;
use aktis_scene::timeline::{Interp, Key, Property, Value};
use glam::Vec3;

/// A file with every section away from its defaults.
fn full() -> ProjectFile {
    let mut scene = Scene::default();
    scene.camera.position = Vec3::new(12.5, 81.0, -30.25);
    scene.camera.roll = 7.5;
    scene.sun.altitude = 12.0;
    scene.sky.turbidity = 4.5;
    scene.fog.density = 0.02;
    scene.fog.color = Vec3::new(0.9, 0.8, 0.7);
    let mut timeline = Timeline {
        fps: 24,
        duration: 8.0,
        in_point: 0.5,
        out_point: 7.5,
        ..Timeline::default()
    };
    let pos = timeline.track_mut(Property::CameraPosition);
    pos.constant_speed = true;
    for (time, p) in [
        (0.0, Vec3::new(10.0, 80.0, 10.0)),
        (5.0, Vec3::new(40.0, 90.0, -20.0)),
    ] {
        pos.set_key(Key {
            time,
            value: Value::Vec3(p),
            interp: Interp::Smooth,
        });
    }
    timeline.track_mut(Property::SunAltitude).set_key(Key {
        time: 2.0,
        value: Value::Scalar(30.0),
        interp: Interp::Ease,
    });
    ProjectFile {
        header: Header::default(),
        world: WorldSection {
            game_folder: Some(PathBuf::from("/games/26.3/minecraft")),
            jar: Some(PathBuf::from("/games/libraries/minecraft-26.3-client.jar")),
            save: Some(PathBuf::from("/games/26.3/minecraft/saves/Test")),
            center: Some([120, -48]),
            radius: 12,
            far_radius: 96,
            memory_budget_gb: 24,
            y_range: [0, 200],
            max_texture_size: 64,
        },
        packs: PacksSection {
            enabled: vec![
                PathBuf::from("/packs/top.zip"),
                PathBuf::from("/packs/base"),
            ],
        },
        engine: EngineSection {
            kind: EngineChoice::ShaderPack,
            spp: 512,
            bounces: 7,
            pbr: false,
            denoise: false,
            shader_pack: Some(PathBuf::from("/games/26.3/minecraft/shaderpacks/BSL.zip")),
        },
        scene,
        timeline,
        output: OutputSettings {
            width: 2560,
            height: 1440,
            format: OutputFormat::Mp4H265,
            quality: 20,
            path: Some(PathBuf::from("/movies/flyover.mp4")),
            keep_frames: true,
        },
    }
}

#[test]
fn every_section_round_trips() {
    let file = full();
    let text = file.to_toml().unwrap();
    assert_eq!(ProjectFile::from_toml(&text).unwrap(), file, "{text}");
    // Sections in the documented order, keys one per line.
    let order: Vec<usize> = [
        "[project]",
        "[world]",
        "[packs]",
        "[engine]",
        "[camera]",
        "[sun]",
        "[sky]",
        "[fog]",
        "[timeline]",
        "[output]",
    ]
    .iter()
    .map(|s| {
        text.find(s)
            .unwrap_or_else(|| panic!("{s} missing:\n{text}"))
    })
    .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{text}");
    assert!(text.contains("interp = \"smooth\" },"), "{text}");
    assert!(text.contains("format = 1"), "{text}");
    assert!(text.contains("kind = \"ShaderPack\""), "{text}");
    assert!(text.contains("format = \"mp4_h265\""), "{text}");
    // Defaults round trip too, and leave optional paths out.
    let empty = ProjectFile::default();
    let text = empty.to_toml().unwrap();
    assert_eq!(ProjectFile::from_toml(&text).unwrap(), empty, "{text}");
    assert!(
        !text.contains("jar") && !text.contains("shader_pack"),
        "{text}"
    );
}

#[test]
fn reads_the_documented_example() {
    // The example in scene.md → "Project file", with its comments.
    let text = r#"
[project]
format = 1                       # bumped on breaking changes

[world]
game_folder = "/Users/me/PrismLauncher/instances/26.3/minecraft"
jar = "/Users/me/PrismLauncher/libraries/minecraft-26.3-client.jar"
save = "/Users/me/PrismLauncher/instances/26.3/minecraft/saves/Test"
center = [0, 0]                  # block x, z; omitted = spawn
radius = 8                       # chunks
y_range = [-64, 319]
max_texture_size = 128

[packs]
enabled = ["/path/to/pbr-pack.zip"]   # highest priority first

[engine]
kind = "PathTracer"              # Preview | PathTracer | ShaderPack
spp = 256
bounces = 5
pbr = true
denoise = true
shader_pack = ""                 # path; used with kind = "ShaderPack"

[camera]
position = [10.0, 80.0, 10.0]
yaw = 45.0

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
  { time = 0.0, value = [10.0, 80.0, 10.0], interp = "smooth" },
  { time = 5.0, value = [40.0, 90.0, -20.0], interp = "smooth" },
]

[output]
width = 1920
height = 1080
format = "mp4_h264"
quality = 18
path = "/Users/me/Movies/flyover.mp4"
keep_frames = false
"#;
    let f = ProjectFile::from_toml(text).unwrap();
    assert_eq!(f.world.center, Some([0, 0]));
    assert_eq!(f.world.radius, 8);
    assert_eq!(f.world.memory_budget_gb, 0, "missing = Auto");
    assert_eq!(
        f.world.far_radius, 0,
        "missing = no far terrain (files from before M8)"
    );
    assert_eq!(f.packs.enabled, [PathBuf::from("/path/to/pbr-pack.zip")]);
    assert_eq!(f.engine.kind, EngineChoice::PathTracer);
    assert_eq!(f.engine.shader_pack, None, "empty path = none");
    assert_eq!(f.scene.camera.yaw, 45.0);
    assert_eq!(f.scene.sun, Scene::default().sun, "missing tables default");
    assert_eq!(f.timeline.tracks[0].keys.len(), 2);
    assert_eq!(
        f.output.path,
        Some(PathBuf::from("/Users/me/Movies/flyover.mp4"))
    );
}

#[test]
fn out_of_range_values_are_clamped() {
    let f = ProjectFile::from_toml(
        "[project]\nformat = 9\n[world]\nradius = 999\nfar_radius = 9999\nmemory_budget_gb = 99999\ny_range = [400, -100]\nmax_texture_size = 4\n\
         [engine]\nspp = 0\nbounces = 99\n[output]\nwidth = 3\nquality = 80\npath = \"\"\n",
    )
    .unwrap();
    assert_eq!(
        f.header.format, FORMAT,
        "written back as this build's format"
    );
    assert_eq!(
        (f.world.radius, f.world.y_range),
        (128, [WORLD_MIN_Y, WORLD_MAX_Y])
    );
    assert_eq!(f.world.max_texture_size, clamp_texture_size_cap(4));
    assert_eq!(f.world.memory_budget_gb, crate::budget::MAX_BUDGET_GB);
    assert_eq!(f.world.far_radius, 512);
    assert_eq!(
        (f.engine.spp, f.engine.bounces),
        (SPP_RANGE.0, BOUNCE_RANGE.1)
    );
    assert_eq!(
        (f.output.width, f.output.quality, f.output.path),
        (16, 51, None)
    );
    assert!(ProjectFile::from_toml("[world\n").is_err());
}

#[test]
fn request_names_what_is_missing() {
    let dir = std::env::temp_dir().join(format!("aktis-projectfile-{}", std::process::id()));
    let save = dir.join("saves/Test");
    std::fs::create_dir_all(&save).unwrap();
    let jar = dir.join("client.jar");
    std::fs::write(&jar, b"not really a jar").unwrap();

    let mut f = full();
    f.world.jar = Some(jar.clone());
    f.world.save = Some(save.clone());
    let missing = f.request().unwrap_err();
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert!(missing[0].starts_with("World not found"), "{missing:?}");

    std::fs::write(save.join("level.dat"), b"").unwrap();
    let request = f.request().unwrap();
    assert_eq!(request.jar, jar);
    assert_eq!(request.world, save);
    assert_eq!(
        request.packs,
        [
            PathBuf::from("/packs/base"),
            PathBuf::from("/packs/top.zip")
        ],
        "lowest priority first"
    );
    assert_eq!((request.center, request.radius), (Some((120, -48)), 12));
    assert_eq!(request.memory_budget_gb, 24);
    assert_eq!(request.far_radius, 96);
    assert_eq!(
        (request.min_y, request.max_y, request.max_texture_size),
        (0, 200, 64)
    );

    f.world.jar = None;
    f.world.save = Some(dir.join("gone"));
    let missing = f.request().unwrap_err();
    assert_eq!(missing.len(), 2, "{missing:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn write_then_read() {
    let dir = std::env::temp_dir().join(format!("aktis-projectfile-rw-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("shot.aktis.toml");
    let file = full();
    file.write(&path).unwrap();
    assert_eq!(ProjectFile::read(&path).unwrap(), file);
    assert!(
        !dir.join("shot.aktis.toml.tmp").exists(),
        "temporary file renamed"
    );
    assert!(ProjectFile::read(&dir.join("missing.aktis.toml")).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn extension_and_names() {
    let p = |s: &str| with_extension(PathBuf::from(s));
    assert_eq!(p("/a/flyover"), PathBuf::from("/a/flyover.aktis.toml"));
    assert_eq!(
        p("/a/flyover.aktis.toml"),
        PathBuf::from("/a/flyover.aktis.toml")
    );
    assert_eq!(
        p("/a/flyover.AKTIS.TOML"),
        PathBuf::from("/a/flyover.AKTIS.TOML")
    );
    assert_eq!(p("/a/flyover.toml"), PathBuf::from("/a/flyover.aktis.toml"));
    assert_eq!(display_name(None), "Untitled");
    assert_eq!(
        display_name(Some(Path::new("/a/flyover.aktis.toml"))),
        "flyover.aktis.toml"
    );
}

#[test]
fn session_storage_round_trips_the_timeline() {
    // app.ron goes through serde; JSON exercises the same derive paths.
    let file = full();
    let json = serde_json::to_string(&file.timeline).unwrap();
    assert_eq!(
        serde_json::from_str::<Timeline>(&json).unwrap(),
        file.timeline
    );
    let json = serde_json::to_string(&file.output).unwrap();
    assert_eq!(
        serde_json::from_str::<OutputSettings>(&json).unwrap(),
        file.output
    );
}
