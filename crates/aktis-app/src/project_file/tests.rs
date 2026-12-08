use super::*;
use crate::output::{Canvas, OutputFormat};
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
    scene.materials = aktis_scene::MaterialOverride::new_project_defaults();
    scene.materials.push(aktis_scene::MaterialOverride {
        emission: Some(2.0),
        ..aktis_scene::MaterialOverride::new(
            aktis_scene::MaterialTarget::parse("#minecraft:logs").unwrap(),
        )
    });
    scene.block_light.strength = 1.5;
    let mut steve = aktis_scene::Prop::new(
        aktis_scene::PropKind::Player,
        "Steve 2",
        Vec3::new(3.5, 64.0, -2.5),
    );
    steve.right_arm = Vec3::new(-90.0, 0.0, 10.0);
    steve.skin = "skins/steve.png".into();
    steve.model = aktis_scene::SkinModel::Slim;
    let mut stand = aktis_scene::Prop::new(aktis_scene::PropKind::ArmorStand, "Stand", Vec3::ZERO);
    stand.small = true;
    stand.base_plate = false;
    // M20 task 6: equipment with a leather dye, and a mob.
    steve.equipment.mainhand = "minecraft:diamond_sword".into();
    steve.equipment.feet = "minecraft:leather_boots".into();
    steve.equipment.feet_dye = Some(aktis_scene::DyeRgb([0xA0, 0x65, 0x40]));
    let mut sheep = aktis_scene::Prop::new(aktis_scene::PropKind::Sheep, "Sheep", Vec3::X);
    sheep.color = "lime".into();
    sheep.sheared = true;
    sheep.baby = true;
    scene.props = vec![steve, stand, sheep];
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
            in_handle: None,
            out_handle: None,
        });
    }
    timeline
        .track_mut(Property::Prop(
            aktis_scene::PropName::new("Steve 2"),
            aktis_scene::PropField::Head,
        ))
        .set_key(Key {
            time: 1.0,
            value: Value::Vec3(Vec3::new(-20.0, 30.0, 0.0)),
            interp: Interp::Linear,
            in_handle: None,
            out_handle: None,
        });
    timeline.track_mut(Property::SunAltitude).set_key(Key {
        time: 2.0,
        value: Value::Scalar(30.0),
        interp: Interp::Ease,
        in_handle: None,
        out_handle: None,
    });
    ProjectFile {
        header: Header::default(),
        mode: ProjectMode::Video,
        world: WorldSection {
            game_folder: Some(PathBuf::from("/games/26.3/minecraft")),
            jar: Some(PathBuf::from("/games/libraries/minecraft-26.3-client.jar")),
            save: Some(PathBuf::from("/games/26.3/minecraft/saves/Test")),
            structure: None,
            floor: true,
            center: Some([120, -48]),
            radius: 12,
            far_radius: 96,
            memory_budget_gb: 24,
            y_range: [0, 200],
            max_texture_size: 64,
            biome_blend: 5,
            unknown_blocks: crate::world_look::UnknownBlocksChoice::Hide,
            mobs: false,
            armor_stands: true,
            players: true,
            watch: true,
            chunks: None,
            mods: false,
            hide_caves: false,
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
            temporal_denoise: true,
            lighting: crate::pt_panel::Lighting {
                lights: crate::pt_panel::SavedLightMode::Block,
                light_cell: 16,
                sun: crate::pt_panel::SavedSunMode::High,
                tint_cap: 1.5,
                passes: true,
                adaptive: true,
                noise: 0.05,
            },
            snapshot_every: 64,
            dump_every: 5,
            pass_pngs: true,
            shader_pack: Some(PathBuf::from("/games/26.3/minecraft/shaderpacks/BSL.zip")),
            shader_options: [
                (
                    "BSL.zip".to_owned(),
                    [("SHADOW", "false"), ("QUALITY", "3")]
                        .iter()
                        .map(|(k, v)| (k.to_string(), v.to_string()))
                        .collect(),
                ),
                ("Other v1.2.zip".to_owned(), Default::default()),
            ]
            .into_iter()
            .collect(),
        },
        scene,
        timeline,
        canvas: Canvas::new(2560, 1440),
        output: OutputSettings {
            format: OutputFormat::Mp4H265,
            quality: 20,
            path: Some(PathBuf::from("/movies/flyover.mp4")),
            keep_frames: true,
            shutter_angle: 90,
            follow_camera: true,
        },
        views: Vec::new(),
        variants: Vec::new(),
    }
}

/// An Image project with views and an odd canvas.
fn image() -> ProjectFile {
    let mut f = full();
    f.mode = ProjectMode::Image;
    f.timeline = Timeline::default();
    f.canvas = Canvas::new(2481, 3507);
    f.output = OutputSettings::default();
    f.views = vec![
        View {
            name: "Gate".to_owned(),
            position: Vec3::new(10.0, 80.0, 10.0),
            yaw: 45.0,
            pitch: -10.0,
            roll: 2.0,
            fov_y: 50.0,
            projection: aktis_scene::Projection::Orthographic,
            ortho_height: 64.0,
            eye_separation: 0.1,
            aperture: 0.2,
            focus_distance: 30.0,
            shift_x: 0.0,
            shift_y: 0.3,
            aperture_shape: aktis_scene::ApertureShape::Star,
            aperture_mask: String::new(),
            picture: "views/0001.png".to_owned(),
        },
        View {
            name: "Tower".to_owned(),
            ..View::default()
        },
    ];
    let mut dusk = Variant::of("Dusk".to_owned(), &f.scene);
    dusk.sun.altitude = 4.0;
    dusk.fog.density = 0.02;
    f.variants = vec![dusk];
    f
}

#[test]
fn every_section_round_trips() {
    let file = full();
    let text = file.to_toml().unwrap();
    assert_eq!(ProjectFile::from_toml(&text).unwrap(), file, "{text}");
    // Sections in the documented order, keys one per line.
    let order: Vec<usize> = [
        "[project]",
        "[canvas]",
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
    assert!(text.contains("format = 2"), "{text}");
    assert!(text.contains("[[props]]\nname = \"Steve 2\""), "{text}");
    assert!(text.contains("\"props.Steve 2.head\""), "{text}");
    assert!(text.contains("mode = \"video\""), "{text}");
    assert!(
        text.contains("[canvas]\nwidth = 2560\nheight = 1440"),
        "{text}"
    );
    let output = &text[text.find("[output]").unwrap()..];
    assert!(!output.contains("width"), "the size is in [canvas]: {text}");
    assert!(text.contains("kind = \"ShaderPack\""), "{text}");
    assert!(
        text.contains("[engine.shader_options.\"BSL.zip\"]\nQUALITY = \"3\"\nSHADOW = \"false\""),
        "{text}"
    );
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
fn image_projects_round_trip_and_keep_only_stills() {
    let file = image();
    let text = file.to_toml().unwrap();
    assert_eq!(ProjectFile::from_toml(&text).unwrap(), file, "{text}");
    assert!(text.contains("mode = \"image\""), "{text}");
    assert!(text.contains("width = 2481"), "odd sides stay: {text}");
    assert!(text.contains("[[views]]"), "{text}");
    assert!(
        text.contains("[[variants]]") && text.contains("[variants.sun]"),
        "{text}"
    );
    assert!(
        !text.contains("[timeline]") && !text.contains("[output]"),
        "{text}"
    );
    // What an Image project doesn't keep is dropped by `normalized`, as by a write.
    let mut busy = image();
    busy.timeline = full().timeline;
    busy.output.format = OutputFormat::MovProres;
    assert_eq!(busy.clone().normalized(), file);
    assert_eq!(
        ProjectFile::from_toml(&busy.to_toml().unwrap()).unwrap(),
        file
    );
    // And a Video project drops views and variants.
    let mut video = full();
    video.views = image().views;
    video.variants = image().variants;
    assert_eq!(video.normalized(), full());
}

#[test]
fn views_keep_the_lens_and_older_views_are_pinhole() {
    let mut camera = aktis_scene::Camera {
        aperture: 0.3,
        focus_distance: 12.0,
        ..aktis_scene::Camera::default()
    };
    camera.projection = aktis_scene::Projection::Orthographic;
    camera.ortho_height = 40.0;
    let mut view = View::of("A".to_owned(), &camera);
    view.picture = "views/0001.png".to_owned();
    assert!(
        view.matches(&camera),
        "the picture isn't part of the camera"
    );
    camera.aperture = 0.0;
    camera.projection = aktis_scene::Projection::Perspective;
    assert!(!view.matches(&camera), "the lens is part of the view");
    view.apply(&mut camera);
    assert_eq!((camera.aperture, camera.focus_distance), (0.3, 12.0));
    assert_eq!(
        (camera.projection, camera.ortho_height),
        (aktis_scene::Projection::Orthographic, 40.0)
    );

    // A view written before M11.
    let f = ProjectFile::from_toml(
        "[project]\nformat = 2\nmode = \"image\"\n[[views]]\nname = \"Old\"\nfov_y = 50.0\n",
    )
    .unwrap();
    let old = &f.views[0];
    assert_eq!(old.fov_y, 50.0);
    assert_eq!(
        (old.aperture, old.focus_distance),
        (0.0, aktis_scene::DEFAULT_FOCUS_DISTANCE)
    );
    assert_eq!(old.aperture_shape, aktis_scene::ApertureShape::Circle);
    assert!(old.aperture_mask.is_empty());
    assert_eq!(old.projection, aktis_scene::Projection::Perspective);
    assert_eq!(old.eye_separation, aktis_scene::DEFAULT_EYE_SEPARATION);
}

#[test]
fn format_one_files_migrate() {
    // With keys: a Video project, the canvas from [output].
    let mut v1 = full().to_toml().unwrap();
    v1 = v1
        .replace("format = 2\nmode = \"video\"", "format = 1")
        .replace("[canvas]\nwidth = 2560\nheight = 1440\n", "")
        .replace("[output]\n", "[output]\nwidth = 2560\nheight = 1440\n");
    assert!(
        !v1.contains("[canvas]") && !v1.contains("format = 1\nmode ="),
        "{v1}"
    );
    assert_eq!(ProjectFile::from_toml(&v1).unwrap(), full(), "{v1}");

    // Without keys: an Image project keeping the size (even then, as format 1 wrote it).
    let still = "[project]\nformat = 1\n[timeline]\nfps = 24\n[output]\nwidth = 1280\nheight = 720\nformat = \"png\"\npath = \"/out\"\n";
    let f = ProjectFile::from_toml(still).unwrap();
    assert_eq!(f.mode, ProjectMode::Image);
    assert_eq!(f.canvas.size(), (1280, 720));
    assert_eq!(f.output.path, None, "Image projects keep only the size");
    assert_eq!(f.timeline, Timeline::default());

    // No [project] at all reads as format 1.
    let f = ProjectFile::from_toml("[output]\nwidth = 640\nheight = 480\n").unwrap();
    assert_eq!((f.mode, f.canvas.size()), (ProjectMode::Image, (640, 480)));

    // Format 2: a missing or unknown mode opens as video; a missing [canvas] falls back
    // to [output]'s size.
    for head in [
        "[project]\nformat = 2\n",
        "[project]\nformat = 2\nmode = \"film\"\n",
    ] {
        let f = ProjectFile::from_toml(&format!("{head}[output]\nwidth = 800\nheight = 600\n"))
            .unwrap();
        assert_eq!(
            (f.mode, f.canvas.size()),
            (ProjectMode::Video, (800, 600)),
            "{head}"
        );
    }
    let f = ProjectFile::from_toml(
        "[project]\nformat = 2\nmode = \"image\"\n[canvas]\nwidth = 3\nheight = 99999\n",
    )
    .unwrap();
    assert_eq!(f.canvas.size(), (16, 65536), "clamped");
}

#[test]
fn job_snapshots_stay_video() {
    // A 0.1.0 queued animation without keys keeps its output settings.
    let old = "[project]\nformat = 1\n[output]\nwidth = 1280\nheight = 720\nformat = \"png\"\npath = \"/out\"\n";
    let f = ProjectFile::from_job_toml(old).unwrap();
    assert_eq!(f.mode, ProjectMode::Video);
    assert_eq!(
        (f.output.format, f.output.path),
        (OutputFormat::Png, Some(PathBuf::from("/out")))
    );
    // An Image project's snapshot keeps its timeline for the job.
    let mut busy = image();
    busy.timeline = full().timeline;
    let job = busy.clone().for_job();
    let back = ProjectFile::from_job_toml(&job.to_toml().unwrap()).unwrap();
    assert_eq!(back.timeline, busy.timeline);
    assert!(back.views.is_empty() && back.variants.is_empty());
}

#[test]
fn variants_change_only_sun_sky_and_fog() {
    let mut scene = aktis_scene::Scene::default();
    scene.sun.altitude = 60.0;
    scene.water.wave_height = 0.5;
    let noon = Variant::of("Noon".to_owned(), &scene);
    assert!(noon.matches(&scene));
    let mut night = scene.clone();
    night.sun.altitude = -20.0;
    night.fog.density = 0.05;
    night.camera.fov_y = 30.0;
    night.water.wave_height = 0.1;
    assert!(!noon.matches(&night));
    noon.apply(&mut night);
    assert!(noon.matches(&night));
    assert_eq!(night.camera.fov_y, 30.0, "the camera stays");
    assert_eq!(
        night.water.wave_height, 0.1,
        "water isn't part of a variant"
    );

    // A variant with only a name reads the default sun, sky and fog.
    let f = ProjectFile::from_toml(
        "[project]\nformat = 2\nmode = \"image\"\n[[variants]]\nname = \"Plain\"\n[variants.sun]\naltitude = 10.0\n",
    )
    .unwrap();
    assert_eq!(f.variants[0].name, "Plain");
    assert_eq!(f.variants[0].sun.altitude, 10.0);
    assert_eq!(f.variants[0].fog, aktis_scene::Fog::default());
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
biome_blend = 2                  # blocks, 0–7
unknown_blocks = "mark"          # mark | hide
watch = false                    # live reload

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
        (f.world.biome_blend, f.world.unknown_blocks, f.world.watch),
        (2, crate::world_look::UnknownBlocksChoice::Mark, false),
        "the documented defaults"
    );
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
        "[project]\nformat = 9\n[world]\nradius = 999\nfar_radius = 9999\nmemory_budget_gb = 99999\ny_range = [400, -100]\nmax_texture_size = 4\nbiome_blend = 99\n\
         [engine]\nspp = 0\nbounces = 99\nlight_cell = 1000\ntint_cap = -2.0\n[output]\nwidth = 3\nquality = 80\npath = \"\"\n",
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
    assert_eq!(f.world.biome_blend, 7);
    assert_eq!(
        (f.world.unknown_blocks, f.world.watch),
        (crate::world_look::UnknownBlocksChoice::Mark, false),
        "missing = files from before M10"
    );
    assert_eq!(
        (f.world.mobs, f.world.armor_stands, f.world.players),
        (true, true, false),
        "missing = files from before M17"
    );
    assert!(
        !f.world.hide_caves,
        "missing = files from before M22: every face drawn"
    );
    assert!(
        WorldSection::default().hide_caves,
        "new projects hide unseen cave faces"
    );
    assert_eq!(
        (f.engine.spp, f.engine.bounces),
        (SPP_RANGE.0, BOUNCE_RANGE.1)
    );
    assert_eq!(
        (f.engine.lighting.light_cell, f.engine.lighting.tint_cap),
        (*aktis_pt::LIGHT_CELL_RANGE.end(), 1.0)
    );
    assert_eq!(
        f.engine.lighting.lights,
        crate::pt_panel::SavedLightMode::One,
        "missing = files from before M14"
    );
    assert_eq!(
        (f.canvas.width, f.output.quality, f.output.path),
        (16, 51, None)
    );
    assert!(ProjectFile::from_toml("[world\n").is_err());
}

#[test]
fn chunk_sets_round_trip_as_row_runs() {
    let mut f = ProjectFile::default();
    let set = ChunkSet::from_runs([[-3, 4, 9], [-2, 4, 4], [-2, 6, 7]]);
    f.world.chunks = Some(set.clone());
    let text = f.to_toml().unwrap();
    assert!(
        text.contains("radius = 8\nchunks = [\n    [-3, 4, 9],\n    [-2, 4, 4],\n    [-2, 6, 7],\n]\nfar_radius"),
        "{text}"
    );
    let back = ProjectFile::from_toml(&text).unwrap();
    assert_eq!(back, f, "{text}");
    assert_eq!(back.world.selection().chunks, Some(set));
    // Runs in any order and shape read as the same chunks; an empty list is no set.
    let messy =
        ProjectFile::from_toml("[world]\nchunks = [[-2, 7, 6], [-3, 9, 4], [-2, 4, 4]]\n").unwrap();
    assert_eq!(messy.world.chunks, f.world.chunks);
    let empty = ProjectFile::from_toml("[world]\nchunks = []\n").unwrap();
    assert_eq!(empty.world.selection().chunks, None);
    // Without `chunks` the key is left out.
    assert!(!ProjectFile::default().to_toml().unwrap().contains("chunks"));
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
    assert_eq!(request.chunks, None);
    assert_eq!(
        (request.min_y, request.max_y, request.max_texture_size),
        (0, 200, 64)
    );

    f.world.chunks = Some(ChunkSet::square((3, 4), 0));
    let request = f.request().unwrap();
    assert_eq!(
        request.chunks.as_deref(),
        Some(&ChunkSet::square((3, 4), 0))
    );
    assert!(!request.same_blocks(&LoadRequest {
        chunks: None,
        ..request.clone()
    }));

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
fn display_names() {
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
    let json = serde_json::to_string(&file.scene).unwrap();
    assert_eq!(serde_json::from_str::<Scene>(&json).unwrap(), file.scene);
    let json = serde_json::to_string(&file.output).unwrap();
    assert_eq!(
        serde_json::from_str::<OutputSettings>(&json).unwrap(),
        file.output
    );
}

#[test]
fn a_structure_replaces_the_save() {
    let dir = std::env::temp_dir().join(format!("aktis-projectfile-st-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let jar = dir.join("client.jar");
    std::fs::write(&jar, b"not really a jar").unwrap();
    let file = dir.join("tower.schem");

    let mut f = full();
    f.world.jar = Some(jar.clone());
    f.world.structure = Some(file.clone());
    // The floor is written only when off; the save stays in the file.
    let text = f.to_toml().unwrap();
    assert!(text.contains("structure = "), "{text}");
    assert!(!text.contains("floor"), "{text}");
    f.world.floor = false;
    let text = f.to_toml().unwrap();
    assert!(text.contains("floor = false"), "{text}");
    assert_eq!(ProjectFile::from_toml(&text).unwrap(), f);
    let old = ProjectFile::from_toml(&full().to_toml().unwrap()).unwrap();
    assert_eq!((old.world.structure, old.world.floor), (None, true));

    let missing = f.request().unwrap_err();
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert!(missing[0].starts_with("Structure not found"), "{missing:?}");
    std::fs::write(&file, b"").unwrap();
    let request = f.request().unwrap();
    assert_eq!(request.world, file);
    assert_eq!(
        request.structure,
        Some(aktis_world::structure::StructureOptions { floor: false })
    );
    f.world.structure = None;
    assert_eq!(f.request().unwrap_err().len(), 1, "the save doesn't exist");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn mods_come_from_the_game_folder_unless_switched_off() {
    let dir = std::env::temp_dir().join(format!("aktis-projectfile-mods-{}", std::process::id()));
    let game = dir.join("instance");
    std::fs::create_dir_all(game.join("saves/W")).unwrap();
    std::fs::create_dir_all(game.join("mods")).unwrap();
    std::fs::write(game.join("saves/W/level.dat"), b"").unwrap();
    std::fs::write(game.join("mods/b.jar"), b"").unwrap();
    std::fs::write(game.join("mods/a.jar"), b"").unwrap();
    let jar = dir.join("client.jar");
    std::fs::write(&jar, b"").unwrap();

    let mut f = full();
    f.world.game_folder = Some(game.clone());
    f.world.jar = Some(jar);
    f.world.save = Some(game.join("saves/W"));
    f.world.mods = true;
    let text = f.to_toml().unwrap();
    assert!(!text.contains("mods ="), "written only when off: {text}");
    assert_eq!(
        f.request().unwrap().mods,
        [game.join("mods/a.jar"), game.join("mods/b.jar")]
    );
    f.world.mods = false;
    assert!(f.to_toml().unwrap().contains("mods = false"));
    assert!(f.request().unwrap().mods.is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn render_variants_makes_one_job_per_variant() {
    let base = image();
    let mut night = Variant::of("Night".to_owned(), &base.scene);
    night.sun.altitude = -30.0;
    let variants = vec![base.variants[0].clone(), night];
    let jobs = variant_jobs(&base, &variants, Some("Gate"));
    assert_eq!(jobs.len(), 2);
    assert_eq!(jobs[0].0, "Gate · Dusk");
    assert_eq!(jobs[1].0, "Gate · Night");
    for ((_, job), v) in jobs.iter().zip(&variants) {
        assert!(v.matches(&job.scene));
        let mut back = job.clone();
        back.scene.sun = base.scene.sun.clone();
        back.scene.sky = base.scene.sky.clone();
        back.scene.fog = base.scene.fog.clone();
        assert_eq!(back, base, "only sun, sky and fog differ");
    }
    assert_eq!(variant_label(None, &variants[1]), "Night");
    assert!(variant_jobs(&base, &[], None).is_empty());
}
