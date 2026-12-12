//! Patcher unit tests (text level). End-to-end rule tests that run glslang and naga are in
//! `tests/compile_rules.rs`.

use super::*;
use std::collections::BTreeMap;

fn prep(src: &str, stage: Stage) -> (String, StageInfo) {
    prepare(src, stage).expect("prepare")
}

#[test]
fn legacy_names_are_renamed() {
    let src = "#version 450 core\n#extension GL_ARB_shader_texture_lod : enable\n\
               #line 1 \"world0/x.vsh\"\nuniform sampler2D texture;\nvarying vec2 uv;\n\
               attribute vec4 mc_Entity;\nvoid main() {\n  uv = (gl_TextureMatrix[0] * gl_MultiTexCoord0).xy;\n\
               gl_FrontColor = gl_Color;\n  gl_Position = ftransform();\n  vec4 c = texture2D(texture, uv);\n}\n";
    let (out, info) = prep(src, Stage::Vertex);
    assert!(!out.contains("#version") && !out.contains("#extension"));
    assert!(out.contains("#line 1 \"world0/x.vsh\""));
    assert!(out.contains("uniform sampler2D gtexture;"));
    assert!(out.contains("out vec2 uv;"));
    assert!(out.contains("in vec4 mc_Entity;"));
    assert!(out.contains("void aktis_main()"));
    assert!(out.contains("(aktis_TextureMatrix[0] * aktis_MultiTexCoord0)"));
    assert!(out.contains("aktis_FrontColor = aktis_Color;"));
    assert!(out.contains(
        "gl_Position = (aktis_ModelViewProjectionMatrix * (aktis_Vertex + vec4(chunkOffset, 0.0)));"
    ));
    assert!(out.contains("texture(gtexture, uv)"));
    // Same number of lines: dropped directives keep their newline.
    assert_eq!(out.matches('\n').count(), src.matches('\n').count());
    for b in [
        "gl_TextureMatrix",
        "gl_MultiTexCoord0",
        "gl_FrontColor",
        "gl_Color",
        "gl_ModelViewProjectionMatrix",
        "gl_Vertex",
    ] {
        assert!(info.builtins.contains(b), "{b}");
    }
    assert_eq!(info.outputs[0].name, "uv");
    assert_eq!(info.inputs[0].name, "mc_Entity");
    assert_eq!(
        info.textures,
        [("gtexture".to_string(), "sampler2D".to_string())]
    );
}

#[test]
fn fragment_names_are_renamed() {
    let src = "varying vec4 color;\nvoid main() {\n  gl_FragData[0] = gl_Color * gl_Fog.color;\n  \
               gl_FragData[ 2 ] = gl_TexCoord[1];\n  gl_FragColor = vec4(1.0);\n}\n";
    let (out, info) = prep(src, Stage::Fragment);
    assert!(out.contains("in vec4 color;"));
    assert!(out.contains("aktis_FragData_0 = aktis_FrontColor * aktis_Fog_color;"));
    assert!(out.contains("aktis_FragData_2 = aktis_TexCoord_1;"));
    assert!(out.contains("aktis_FragData_0 = vec4(1.0);"));
    assert_eq!(info.frag_data.iter().copied().collect::<Vec<_>>(), [0, 2]);
    assert!(info.builtins.contains("gl_FrontColor"));
    assert!(info.builtins.contains("gl_Fog.color"));
    assert!(info.builtins.contains("aktis_TexCoord_1"));
}

#[test]
fn texture_is_only_renamed_when_it_is_a_sampler() {
    let (out, _) = prep(
        "uniform sampler2D tex;\nvoid main() { vec4 c = texture(tex, vec2(0.0)); }\n",
        Stage::Fragment,
    );
    assert!(out.contains("texture(tex,"));
}

#[test]
fn dynamic_fragdata_index_is_an_error() {
    let err = prepare(
        "void main() { gl_FragData[i] = vec4(0.0); }",
        Stage::Fragment,
    )
    .unwrap_err();
    assert!(err.contains("constant index"), "{err}");
    let err = prepare("void main() { gl_FragData[0] = vec4(0.0); }", Stage::Vertex).unwrap_err();
    assert!(err.contains("outside a fragment"), "{err}");
}

#[test]
fn directives_are_decoded() {
    let mut src = String::new();
    for d in [
        "DRAWBUFFERS:013",
        "const int colortex0Format = RGBA16",
        "RENDERTARGETS:2,5",
    ] {
        let hex: String = d.bytes().map(|b| format!("{b:02x}")).collect();
        src.push_str(&format!("#pragma {} x_{hex}\n", directives::PRAGMA));
    }
    src.push_str("const float sunPathRotation = -40.0;\nvoid main() {}\n");
    let (out, info) = prep(&src, Stage::Fragment);
    assert!(!out.contains("aktis_directive"));
    assert_eq!(
        info.draw_buffers,
        Some(vec![2, 5]),
        "the last directive wins"
    );
    assert_eq!(
        info.consts,
        [
            ("colortex0Format".to_string(), "RGBA16".to_string()),
            ("sunPathRotation".to_string(), "-40.0".to_string())
        ]
    );
    let mut info = StageInfo::default();
    apply_directive("DRAWBUFFERS:0x", &mut info).unwrap();
    assert_eq!(info.draw_buffers, None, "bad DRAWBUFFERS is ignored");
}

#[test]
fn declarations_parse() {
    let d = parse_decl(&tokenize("layout(location = 2) flat out ivec2 a, b[3]")).unwrap();
    assert_eq!(d.qualifiers, ["flat", "out"]);
    assert_eq!(location_from_layout(d.layout.as_deref()), Some(2));
    assert_eq!(d.ty, "ivec2");
    assert_eq!(d.vars[1], ("b".to_string(), Some("3".to_string()), None));
    let d = parse_decl(&tokenize("uniform float near, far = 256.0")).unwrap();
    assert_eq!(d.vars[1].2.as_deref(), Some("256.0"));
    let d = parse_decl(&tokenize("vec3[2] pair = vec3[2](vec3(0.0), vec3(1.0))")).unwrap();
    assert_eq!(d.ty, "vec3[2]");
    assert_eq!(d.vars[0].2.as_deref(), Some("vec3[2](vec3(0.0),vec3(1.0))"));
    assert!(parse_decl(&tokenize("struct S { float x; }")).is_none());
    assert!(parse_decl(&tokenize("uniform Block { float x; } b")).is_none());
    assert!(parse_decl(&tokenize("float f(float x)")).is_none());
}

#[test]
fn statements_split_globals_and_functions() {
    let toks = tokenize(
        "#line 1\nuniform float a;\nfloat f(float x) { if (x > 0.0) { return x; } return 0.0; }\nstruct S { float v; } s;\nvoid main() {}\n",
    );
    let st = statements(&toks);
    assert_eq!(st.len(), 5);
    assert!(st[2].body.is_some() && st[4].body.is_some());
    assert!(
        st[1].body.is_none() && st[3].body.is_none(),
        "struct isn't a function"
    );
    assert_eq!(
        join(&toks[st[3].start..st[3].end]),
        "struct S { float v; } s;"
    );
}

#[test]
fn varying_slots() {
    let var = |ty: &str, array| InterfaceVar {
        name: "v".into(),
        ty: ty.into(),
        array,
        location: None,
    };
    let mut structs = BTreeMap::new();
    structs.insert(
        "Fog".to_string(),
        vec![
            ("vec3".to_string(), "a".to_string(), None),
            ("mat2x4".to_string(), "m".to_string(), None),
        ],
    );
    assert_eq!(slots(&var("vec4", None), &structs), 1);
    assert_eq!(slots(&var("mat3", None), &structs), 3);
    assert_eq!(slots(&var("mat4", Some(2)), &structs), 8);
    assert_eq!(slots(&var("float", Some(3)), &structs), 3);
    assert_eq!(slots(&var("Fog", None), &structs), 3);
}

#[test]
fn matrix_and_struct_varyings_split_into_leaves() {
    let toks = tokenize("struct Fog { vec3 a; float b, c; mat2 m; }");
    let (name, members) = parse_struct(&toks).unwrap();
    assert_eq!(name, "Fog");
    assert_eq!(members.len(), 4);
    let structs = BTreeMap::from([(name, members)]);
    let leaves = varying_leaves("Fog", &structs).unwrap().unwrap();
    let paths: Vec<_> = leaves.iter().map(|(t, p)| format!("{t} {p}")).collect();
    assert_eq!(
        paths,
        [
            "vec3 .a",
            "float .b",
            "float .c",
            "vec2 .m[0]",
            "vec2 .m[1]"
        ]
    );
    assert_eq!(
        varying_leaves("mat3x4", &structs).unwrap().unwrap().len(),
        3
    );
    assert!(varying_leaves("vec4", &structs).unwrap().is_none());
    assert_eq!(leaf_name("fog", ".m[1]"), "aktis_v_fog_m_1_");
}

#[test]
fn sampler_types() {
    assert_eq!(
        sampler_parts("sampler2D"),
        Some(("texture2D".into(), "sampler2D".into()))
    );
    assert_eq!(
        sampler_parts("sampler2DShadow"),
        Some(("texture2D".into(), "sampler2D".into()))
    );
    assert_eq!(
        sampler_parts("usampler3D"),
        Some(("utexture3D".into(), "usampler3D".into()))
    );
    assert_eq!(sampler_parts("sampler"), None);
    assert_eq!(sampler_parts("image2D"), None);
    assert!(is_opaque("image2D") && is_opaque("isampler2D") && !is_opaque("vec4"));
}
