//! Loading a handmade shader pack from a folder and from zips (M5 task 2). The pack is
//! written by the test itself; nothing here comes from a real pack.

use std::io::Write;
use std::path::{Path, PathBuf};

use aktis_sp::options::OptionKind;
use aktis_sp::programs::Stage;
use aktis_sp::{Environment, PackError, ShaderPack};

/// The test pack: (path below `shaders/`, contents).
const FILES: &[(&str, &str)] = &[
    (
        "lib/settings.glsl",
        "#define SHADOW // Shadows\n\
         //#define BLOOM // Bloom\n\
         #define QUALITY 2 // [1 2 3]\n\
         const int shadowMapResolution = 2048; // [1024 2048]\n",
    ),
    (
        "lib/common.glsl",
        "#include \"settings.glsl\"\n#ifdef SHADOW\n#endif\n",
    ),
    (
        "program/terrain.glsl",
        "#include \"/lib/common.glsl\"\n#ifndef BLOOM\n#endif\nvoid main() {}\n",
    ),
    (
        "world0/gbuffers_terrain.vsh",
        "#version 120\n#include \"/program/terrain.glsl\"\n",
    ),
    (
        "world0/gbuffers_terrain.fsh",
        "#version 120\n#include \"/program/terrain.glsl\"\n",
    ),
    ("world0/gbuffers_textured.vsh", "#version 120\n"),
    ("world0/gbuffers_textured.fsh", "#version 120\n"),
    ("world0/composite.vsh", "#version 120\n"),
    ("world0/composite.fsh", "#version 120\n"),
    ("world0/composite1.vsh", "#version 120\n"),
    (
        "world0/composite1.fsh",
        "#version 120\n#ifdef BLOOM\n#endif\n",
    ),
    ("world0/final.vsh", "#version 120\n"),
    ("world0/final.fsh", "#version 120\n"),
    ("world-1/final.vsh", "#version 120\n"),
    ("world-1/final.fsh", "#version 120\n"),
    ("gbuffers_basic.vsh", "#version 120\n"),
    ("gbuffers_basic.fsh", "#version 120\n"),
    (
        "dimension.properties",
        "# Dimension mapping\ndimension.world0 = minecraft:overworld *\n\
         dimension.world-1 = minecraft:the_nether\ndimension.world9 = minecraft:missing\n",
    ),
    (
        "shaders.properties",
        "#Program Toggle\n\
         program.world0/composite1.enabled=BLOOM\n\
         program.world0/final.enabled=SHADOW && !BLOOM\n\
         texture.noise=tex/noise.png\n\
         #if MC_VERSION >= 260000\n\
         variable.float.a=frac(sunAngle)\n\
         uniform.float.timeAngle=a * 0.5\n\
         #else\n\
         uniform.float.timeAngle=0\n\
         #endif\n\
         #ifdef SHADOW\n\
         shadowEntities=true\n\
         #endif\n",
    ),
    ("tex/noise.png", "not really a png"),
];

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aktis-sp-pack-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_folder(root: &Path) {
    for (path, text) in FILES {
        let p = root.join("shaders").join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
}

fn write_zip(path: &Path, prefix: &str, extra: &[(&str, &str)]) {
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let opts =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.add_directory(format!("{prefix}shaders/"), opts)
        .unwrap();
    for (name, text) in FILES
        .iter()
        .map(|(p, t)| (format!("{prefix}shaders/{p}"), *t))
        .chain(extra.iter().map(|(p, t)| (p.to_string(), *t)))
    {
        zip.start_file(name, opts).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
}

fn check(pack: &ShaderPack) {
    // Files and includes.
    assert_eq!(pack.file("tex/noise.png"), Some(&b"not really a png"[..]));
    assert_eq!(
        pack.includes("program/terrain.glsl"),
        ["lib/common.glsl"],
        "absolute include"
    );
    assert_eq!(
        pack.includes("lib/common.glsl"),
        ["lib/settings.glsl"],
        "relative include"
    );

    // Dimensions: the missing world9 folder is ignored.
    assert_eq!(pack.dimension_folder("minecraft:overworld"), "world0");
    assert_eq!(pack.dimension_folder("minecraft:the_nether"), "world-1");
    assert_eq!(
        pack.dimension_folder("modded:dimension"),
        "world0",
        "* → world0"
    );
    assert!(!pack.dimensions().contains_key("minecraft:missing"));

    // Options, found through two levels of includes.
    let o = pack.options();
    assert!(o.booleans["SHADOW"].default);
    assert!(!o.booleans["BLOOM"].default);
    assert_eq!(o.values["QUALITY"].allowed, ["1", "2", "3"]);
    assert_eq!(o.values["shadowMapResolution"].kind, OptionKind::Const);
    assert_eq!(o.booleans.len() + o.values.len(), 4);

    // Properties: preprocessed with MC_VERSION 260300 and the option defaults.
    let p = pack.properties();
    assert_eq!(p.get("texture.noise"), Some("tex/noise.png"));
    assert_eq!(p.get("shadowEntities"), Some("true"));
    assert_eq!(p.custom_uniforms.len(), 2);
    assert_eq!(p.custom_uniforms[1].expression, "a * 0.5");

    // Programs of the overworld: composite1 is off (BLOOM off), final is on.
    let set = pack.programs("minecraft:overworld");
    assert_eq!(set.folder, "world0");
    assert!(set.disabled.contains("composite1"));
    let passes: Vec<_> = set
        .passes("composite")
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(passes, ["composite"]);
    assert!(set.get("final").is_some());
    assert_eq!(
        set.resolve("gbuffers_water").unwrap().name,
        "gbuffers_terrain"
    );
    assert_eq!(
        set.resolve("gbuffers_skybasic"),
        None,
        "basic is only in the root"
    );
    assert_eq!(
        set.programs["gbuffers_terrain"].stages[&Stage::Vertex],
        "world0/gbuffers_terrain.vsh"
    );

    // The nether has only `final`; the root programs aren't merged in (as in Iris).
    let nether = pack.programs("minecraft:the_nether");
    assert_eq!(nether.programs.len(), 1);
}

#[test]
fn option_values_rewrite_sources_and_reread_properties() {
    let files = FILES
        .iter()
        .map(|(p, t)| (p.to_string(), t.as_bytes().to_vec()))
        .collect();
    let mut pack = ShaderPack::from_files("test".into(), files, &Environment::default());
    let values = [
        ("BLOOM", "true"),
        ("SHADOW", "false"),
        ("QUALITY", "3"),
        ("QUALITY_TYPO", "1"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    pack.set_option_values(&values);
    assert_eq!(pack.option_values().len(), 3, "unknown names dropped");
    let text = pack.text("lib/settings.glsl").unwrap();
    assert!(text.contains("//#define SHADOW // Shadows"), "{text}");
    assert!(text.contains("\n#define BLOOM // Bloom"), "{text}");
    assert!(text.contains("#define QUALITY 3 // [1 2 3]"), "{text}");
    assert_eq!(
        pack.text("lib/common.glsl").unwrap(),
        FILES[1].1,
        "files without declarations stay as shipped"
    );
    // Enables and properties follow: composite1 needs BLOOM, final needs SHADOW && !BLOOM.
    let set = pack.programs("minecraft:overworld");
    assert!(!set.disabled.contains("composite1"));
    assert!(set.get("final").is_none());
    assert_eq!(
        pack.properties().get("shadowEntities"),
        None,
        "SHADOW is off"
    );
    assert_eq!(pack.defines().get("QUALITY").map(String::as_str), Some("3"));

    // Back to the defaults.
    pack.set_option_values(&Default::default());
    assert_eq!(pack.text("lib/settings.glsl").unwrap(), FILES[0].1);
    check(&pack);
}

#[test]
fn opens_a_folder_pack() {
    let dir = temp_dir("folder");
    write_folder(&dir);
    let pack = ShaderPack::open(&dir, &Environment::default()).unwrap();
    check(&pack);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn opens_zip_packs_at_the_top_or_one_folder_down() {
    let dir = temp_dir("zip");
    for (name, prefix) in [("top.zip", ""), ("nested.zip", "MyPack v1/")] {
        let zip = dir.join(name);
        write_zip(&zip, prefix, &[("readme.txt", "hello")]);
        let pack = ShaderPack::open(&zip, &Environment::default()).unwrap();
        assert_eq!(pack.name(), name);
        check(&pack);
        assert!(
            pack.file("readme.txt").is_none(),
            "only files below shaders/"
        );
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn unsafe_zip_paths_are_skipped() {
    let dir = temp_dir("unsafe");
    let zip = dir.join("evil.zip");
    write_zip(&zip, "", &[("shaders/../../escape.txt", "x")]);
    let archive = zip::ZipArchive::new(std::fs::File::open(&zip).unwrap()).unwrap();
    assert!(
        archive.file_names().any(|n| n.unwrap().contains("escape")),
        "the zip really holds the unsafe entry"
    );
    let pack = ShaderPack::open(&zip, &Environment::default()).unwrap();
    assert!(
        pack.files()
            .all(|f| !f.contains("..") && !f.contains("escape"))
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn older_minecraft_versions_change_the_properties() {
    let dir = temp_dir("old");
    write_folder(&dir);
    let env = Environment {
        minecraft_version: "1.20.1".into(),
        ..Environment::default()
    };
    let pack = ShaderPack::open(&dir, &env).unwrap();
    assert_eq!(pack.macros()["MC_VERSION"], "12001");
    assert_eq!(pack.properties().get("uniform.float.timeAngle"), Some("0"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn without_dimension_properties_world0_is_used() {
    let dir = temp_dir("nodim");
    write_folder(&dir);
    std::fs::remove_file(dir.join("shaders/dimension.properties")).unwrap();
    let pack = ShaderPack::open(&dir, &Environment::default()).unwrap();
    assert_eq!(pack.dimension_folder("minecraft:overworld"), "world0");
    assert_eq!(pack.dimension_folder("minecraft:the_nether"), "world-1");
    assert_eq!(pack.dimension_folder("other:place"), "world0");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_pack_without_shaders_is_an_error() {
    let dir = temp_dir("empty");
    std::fs::write(dir.join("readme.txt"), "no shaders here").unwrap();
    let err = ShaderPack::open(&dir, &Environment::default()).unwrap_err();
    assert!(matches!(err, PackError::NoShaders(_)), "{err}");
    let zip = dir.join("empty.zip");
    let mut w = zip::ZipWriter::new(std::fs::File::create(&zip).unwrap());
    w.start_file("readme.txt", zip::write::SimpleFileOptions::default())
        .unwrap();
    w.write_all(b"x").unwrap();
    w.finish().unwrap();
    let err = ShaderPack::open(&zip, &Environment::default()).unwrap_err();
    assert!(matches!(err, PackError::NoShaders(_)), "{err}");
    std::fs::remove_dir_all(&dir).unwrap();
}
