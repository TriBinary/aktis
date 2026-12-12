//! The patcher's rules end to end (M5 task 3): handmade programs compile through glslang
//! and naga, and the program layout says what the engine needs. Every shader here is
//! written for this test; nothing comes from a real pack.

use std::collections::BTreeMap;

use aktis_sp::programs::Stage;
use aktis_sp::{CompileError, CompiledProgram, Environment, ProgramCompiler, ShaderPack};

/// A pack from (path below `shaders/`, text) pairs.
fn pack(files: &[(&str, &str)]) -> ShaderPack {
    let files: BTreeMap<String, Vec<u8>> = files
        .iter()
        .map(|(p, t)| (p.to_string(), t.as_bytes().to_vec()))
        .collect();
    ShaderPack::from_files("test".into(), files, &Environment::default())
}

fn compile(files: &[(&str, &str)], program: &str) -> Result<CompiledProgram, CompileError> {
    let pack = pack(files);
    let set = pack.programs("minecraft:overworld");
    let source = set
        .programs
        .get(program)
        .or_else(|| set.computes.get(program))
        .unwrap_or_else(|| panic!("no program {program}"));
    ProgramCompiler::new().unwrap().compile(&pack, source)
}

fn glsl(p: &CompiledProgram, stage: Stage) -> &str {
    &p.stage(stage).expect("stage").glsl
}

/// The location the patched source gives `name` (`layout(location = N) … name`).
fn location_of(glsl: &str, name: &str) -> Option<u32> {
    glsl.lines().find_map(|line| {
        line.split(';').find_map(|decl| {
            let decl = decl.trim();
            let words: Vec<&str> = decl.split_whitespace().collect();
            if words.last().map(|w| w.split('[').next().unwrap()) != Some(name) {
                return None;
            }
            let rest = decl.strip_prefix("layout(location = ")?;
            rest.split(')').next()?.parse().ok()
        })
    })
}

const LEGACY_VSH: &str = "\
#version 120
varying vec2 texcoord;
varying vec2 lmcoord;
varying vec4 glcolor;
attribute vec4 mc_Entity;
varying float blockId;
void main() {
    gl_Position = ftransform();
    texcoord = (gl_TextureMatrix[0] * gl_MultiTexCoord0).xy;
    lmcoord = (gl_TextureMatrix[1] * gl_MultiTexCoord1).xy;
    glcolor = gl_Color;
    blockId = mc_Entity.x;
}
";

const LEGACY_FSH: &str = "\
#version 120
uniform sampler2D texture;
uniform sampler2D lightmap;
uniform float viewWidth;
/*
const int colortex0Format = RGBA16;
const bool colortex1Clear = false;
*/
// Declared in another order than the vertex stage writes them.
varying vec4 glcolor;
varying float blockId;
varying vec2 lmcoord;
varying vec2 texcoord;
void main() {
    vec4 color = texture2D(texture, texcoord) * glcolor;
    color *= texture2D(lightmap, lmcoord);
    /* DRAWBUFFERS:04 */
    gl_FragData[0] = color;
    gl_FragData[1] = vec4(blockId, gl_FragCoord.x / viewWidth, 0.0, 1.0);
}
";

#[test]
fn legacy_gbuffers_program() {
    let p = compile(
        &[
            ("world0/gbuffers_terrain.vsh", LEGACY_VSH),
            ("world0/gbuffers_terrain.fsh", LEGACY_FSH),
        ],
        "gbuffers_terrain",
    )
    .unwrap();
    let l = &p.layout;
    // Built-in matrices first, then the pack's uniforms.
    let names: Vec<&str> = l.uniforms.iter().map(|u| u.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "gl_ModelViewProjectionMatrix",
            "gl_TextureMatrix",
            "chunkOffset",
            "viewWidth"
        ]
    );
    // std140: mat4 (64) + mat4[8] (512) + vec3 (12, 16-aligned) + float packed after it.
    assert_eq!(l.uniforms[0].offset, 0);
    assert_eq!(l.uniforms[1].offset, 64);
    assert_eq!(l.uniforms[1].size, 512);
    assert_eq!(l.uniforms[2].offset, 576);
    assert_eq!(l.uniforms[2].size, 12);
    assert_eq!(l.uniforms[3].offset, 588);
    assert!(l.uniform_block_size >= 592);
    // `texture` became `gtexture`; each texture has a texture and a sampler binding.
    let tex: Vec<(&str, u32, Option<u32>)> = l
        .textures
        .iter()
        .map(|t| (t.name.as_str(), t.texture_binding, t.sampler_binding))
        .collect();
    assert_eq!(tex, [("gtexture", 1, Some(2)), ("lightmap", 3, Some(4))]);
    // Vertex inputs at fixed locations.
    let inputs: Vec<(&str, u32)> = l
        .vertex_inputs
        .iter()
        .map(|v| (v.name.as_str(), v.location))
        .collect();
    assert_eq!(
        inputs,
        [
            ("gl_Vertex", 0),
            ("gl_Color", 1),
            ("gl_MultiTexCoord0", 2),
            ("gl_MultiTexCoord1", 3),
            ("mc_Entity", 6)
        ]
    );
    // Varyings matched by name across stages.
    let (vs, fs) = (glsl(&p, Stage::Vertex), glsl(&p, Stage::Fragment));
    for name in ["texcoord", "lmcoord", "glcolor", "blockId"] {
        let loc = location_of(vs, name).unwrap_or_else(|| panic!("{name} in vsh"));
        assert_eq!(location_of(fs, name), Some(loc), "{name}");
    }
    assert_eq!(l.varyings.len(), 4);
    // `mc_Entity` is stored packed: declared raw, decoded by a define.
    assert_eq!(location_of(vs, "aktis_raw_mc_Entity"), Some(6));
    assert!(vs.contains(
        "#define mc_Entity vec4(round(aktis_raw_mc_Entity.xy * 65535.0) - 1.0, aktis_raw_mc_Entity.zw)"
    ));
    // Outputs and directives.
    assert_eq!(l.fragment_outputs, [0, 1]);
    assert_eq!(p.draw_buffers, Some(vec![0, 4]));
    assert_eq!(p.const_value("colortex0Format"), Some("RGBA16"));
    assert_eq!(p.const_value("colortex1Clear"), Some("false"));
    // The vertex epilogue converts GL clip space.
    assert!(vs.contains("aktis_main();"));
    assert!(vs.contains("gl_Position.y = -gl_Position.y;"));
    assert!(vs.contains("gl_Position.z = (gl_Position.z + gl_Position.w) * 0.5;"));
}

#[test]
fn samplers_through_functions_and_shadow_compares() {
    let fsh = "\
#version 120
uniform sampler2D colortex0;
uniform sampler2DShadow shadowtex0;
varying vec2 texcoord;
vec4 sampleTwice(sampler2D tex, vec2 uv);
float shadowAt(sampler2DShadow s, vec3 pos) {
    return shadow2D(s, pos).x;
}
vec4 sampleTwice(sampler2D tex, vec2 uv) {
    return texture2D(tex, uv) + texture2DLod(tex, uv, 0.0);
}
struct Material { float colortex0; };
// Locals, parameters and fields may reuse a sampler's name.
float hidden(float colortex0) { return colortex0 * 2.0; }
float local() {
    float colortex0 = 1.0;
    Material m;
    m.colortex0 = colortex0;
    return m.colortex0;
}
void main() {
    float s = shadowAt(shadowtex0, vec3(texcoord, 0.5));
    gl_FragColor = sampleTwice(colortex0, texcoord) * s * hidden(local());
}
";
    let vsh = "#version 120\nvarying vec2 texcoord;\nvoid main() { gl_Position = ftransform(); texcoord = gl_MultiTexCoord0.xy; }\n";
    let p = compile(
        &[("world0/composite.vsh", vsh), ("world0/composite.fsh", fsh)],
        "composite",
    )
    .unwrap();
    let fs = glsl(&p, Stage::Fragment);
    assert!(
        fs.contains("vec4 sampleTwice( texture2D tex_t, sampler tex_s, vec2 uv);"),
        "prototype"
    );
    assert!(fs.contains("sampleTwice(colortex0_t, colortex0_s, texcoord)"));
    assert!(fs.contains("texture(sampler2D(tex_t, tex_s), uv)"));
    assert!(fs.contains("aktis_shadow2D(s_t, s_s, pos)"));
    assert!(fs.contains("vec4 aktis_shadow2D(texture2D t, sampler s, vec3 c)"));
    // Every compare goes through the filtered compare, switched by a spec constant that
    // naga keeps as an override (ADR 0017).
    assert!(fs.contains("layout(constant_id = 0) const bool aktis_shadow_filter = false;"));
    assert!(fs.contains("return vec4(aktis_shadow_cmp(t, s, c));"));
    let stage = p.stage(Stage::Fragment).unwrap();
    assert!(stage.has_shadow_filter());
    assert!(!p.stage(Stage::Vertex).unwrap().has_shadow_filter());
    // Both settings translate for Metal and DX12.
    for on in [0.0, 1.0] {
        let constants: naga::back::PipelineConstants =
            [(aktis_sp::compile::SHADOW_FILTER_CONSTANT.to_string(), on)].into();
        let (module, info) = naga::back::pipeline_constants::process_overrides(
            &stage.module,
            &stage.info,
            None,
            &constants,
        )
        .unwrap();
        let ep = Some((naga::ShaderStage::Fragment, "main".to_string()));
        let msl = naga::back::msl::PipelineOptions {
            entry_point: ep.clone(),
            ..Default::default()
        };
        naga::back::msl::write_string(&module, &info, &Default::default(), &msl).unwrap();
        let mut hlsl = String::new();
        naga::back::hlsl::Writer::new(
            &mut hlsl,
            &Default::default(),
            &naga::back::hlsl::PipelineOptions { entry_point: ep },
        )
        .write(&module, &info, None)
        .unwrap();
    }
    assert!(
        fs.contains("return colortex0 * 2.0;"),
        "parameter hides the sampler"
    );
    assert!(fs.contains("m.colortex0 = colortex0;"), "local and field");
    assert_eq!(p.layout.textures[1].ty, "sampler2DShadow");
    assert_eq!(p.layout.fragment_outputs, [0]);
    assert_eq!(p.draw_buffers, None);
}

#[test]
fn core_style_shadow_texture_and_outputs() {
    let fsh = "\
#version 330 compatibility
uniform sampler2DShadow shadowtex1;
in vec2 uv;
/* RENDERTARGETS: 3,7 */
layout(location = 0) out vec4 outColor;
layout(location = 1) out vec4 outData;
void main() {
    float lit = texture(shadowtex1, vec3(uv, 0.5));
    outColor = vec4(lit);
    outData = vec4(0.0);
}
";
    let vsh = "#version 330 compatibility\nout vec2 uv;\nvoid main() { gl_Position = ftransform(); uv = gl_MultiTexCoord0.xy; }\n";
    let p = compile(
        &[
            ("world0/composite1.vsh", vsh),
            ("world0/composite1.fsh", fsh),
        ],
        "composite1",
    )
    .unwrap();
    let fs = glsl(&p, Stage::Fragment);
    assert!(fs.contains("aktis_shadow_texture(shadowtex1_t, shadowtex1_s, vec3(uv, 0.5))"));
    assert_eq!(p.layout.fragment_outputs, [0, 1]);
    assert_eq!(p.draw_buffers, Some(vec![3, 7]));
    assert_eq!(location_of(fs, "outData"), Some(1));
}

#[test]
fn bool_uniforms_and_fog_and_texcoord_varyings() {
    let vsh = "\
#version 120
void main() {
    gl_Position = ftransform();
    gl_TexCoord[0] = gl_MultiTexCoord0;
    gl_FrontColor = gl_Color;
    gl_FogFragCoord = length(gl_Position.xyz);
}
";
    let fsh = "\
#version 120
uniform bool flipped;
uniform sampler2D gcolor;
void main() {
    vec4 c = texture2D(gcolor, gl_TexCoord[0].st) * gl_Color;
    if (flipped) c = c.bgra;
    float fog = clamp((gl_FogFragCoord - gl_Fog.start) * gl_Fog.scale, 0.0, 1.0);
    gl_FragData[0] = mix(c, gl_Fog.color, fog);
}
";
    let p = compile(
        &[
            ("world0/gbuffers_basic.vsh", vsh),
            ("world0/gbuffers_basic.fsh", fsh),
        ],
        "gbuffers_basic",
    )
    .unwrap();
    let flipped = p
        .layout
        .uniforms
        .iter()
        .find(|u| u.name == "flipped")
        .unwrap();
    assert!(flipped.is_bool);
    assert_eq!(flipped.ty, "int");
    let fog: Vec<&str> = p
        .layout
        .uniforms
        .iter()
        .filter(|u| u.name.starts_with("gl_Fog."))
        .map(|u| u.name.as_str())
        .collect();
    assert_eq!(fog, ["gl_Fog.color", "gl_Fog.start", "gl_Fog.scale"]);
    let varyings: Vec<&str> = p.layout.varyings.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        varyings,
        ["aktis_TexCoord_0", "gl_FogFragCoord", "gl_FrontColor"]
    );
    let (vs, fs) = (glsl(&p, Stage::Vertex), glsl(&p, Stage::Fragment));
    for name in ["aktis_TexCoord_0", "aktis_FogFragCoord", "aktis_FrontColor"] {
        assert_eq!(location_of(vs, name), location_of(fs, name), "{name}");
        assert!(location_of(vs, name).is_some(), "{name}");
    }
}

#[test]
fn includes_options_and_inactive_directives() {
    let settings = "#define FANCY // Fancy mode\n#define LEVEL 2 // [1 2 3]\n";
    let common = "\
#include \"/lib/settings.glsl\"
#ifdef FANCY
float fancy() { return float(LEVEL); }
#else
float fancy() { return 0.0; }
#endif
";
    let fsh = "\
#version 120
#include \"/lib/common.glsl\"
#ifndef FANCY
/* DRAWBUFFERS:7 */
#endif
void main() {
    /* DRAWBUFFERS:2 */
    gl_FragData[0] = vec4(fancy());
}
";
    let vsh = "#version 120\nvoid main() { gl_Position = ftransform(); }\n";
    let p = compile(
        &[
            ("lib/settings.glsl", settings),
            ("lib/common.glsl", common),
            ("world0/final.vsh", vsh),
            ("world0/final.fsh", fsh),
        ],
        "final",
    )
    .unwrap();
    assert_eq!(
        p.draw_buffers,
        Some(vec![2]),
        "the inactive DRAWBUFFERS:7 is ignored"
    );
    assert!(
        glsl(&p, Stage::Fragment).contains("float(2)"),
        "LEVEL expanded"
    );
}

#[test]
fn errors_point_at_the_pack_file_and_line() {
    let lib = "// line 1\n#ifdef NEVER\n/* DRAWBUFFERS:1 */\n#endif\nfloat broken() { return undefinedThing; }\n";
    let fsh = "#version 120\n#include \"/lib/broken.glsl\"\nvoid main() { gl_FragColor = vec4(broken()); }\n";
    let vsh = "#version 120\nvoid main() { gl_Position = ftransform(); }\n";
    let err = compile(
        &[
            ("lib/broken.glsl", lib),
            ("world0/final.vsh", vsh),
            ("world0/final.fsh", fsh),
        ],
        "final",
    )
    .unwrap_err();
    let msg = err.to_string();
    assert!(matches!(err, CompileError::Glslang { .. }), "{msg}");
    assert!(msg.contains("lib/broken.glsl:5:"), "{msg}");
    assert!(msg.contains("undefinedThing"), "{msg}");
}

#[test]
fn layout_conflicts_and_unsupported_stages_are_errors() {
    let vsh = "#version 120\nuniform float a;\nvoid main() { gl_Position = ftransform() * a; }\n";
    let fsh = "#version 120\nuniform int a;\nvoid main() { gl_FragColor = vec4(a); }\n";
    let err = compile(
        &[("world0/final.vsh", vsh), ("world0/final.fsh", fsh)],
        "final",
    )
    .unwrap_err();
    assert!(matches!(err, CompileError::Layout { .. }), "{err}");

    let ok_vsh = "#version 120\nvoid main() { gl_Position = ftransform(); }\n";
    let ok_fsh = "#version 120\nvoid main() { gl_FragColor = vec4(1.0); }\n";
    let err = compile(
        &[
            ("world0/final.vsh", ok_vsh),
            ("world0/final.fsh", ok_fsh),
            ("world0/final.gsh", "#version 150\nvoid main() {}\n"),
        ],
        "final",
    )
    .unwrap_err();
    assert!(matches!(err, CompileError::Unsupported { .. }), "{err}");

    let vsh = "#version 330\nin vec3 vaPosition;\nvoid main() { gl_Position = gl_Vertex + vec4(vaPosition, 0.0); }\n";
    let err = compile(
        &[("world0/final.vsh", vsh), ("world0/final.fsh", ok_fsh)],
        "final",
    )
    .unwrap_err();
    assert!(err.to_string().contains("share location 0"), "{err}");
}

#[test]
fn iris_core_attributes_and_unknown_attributes() {
    let vsh = "\
#version 330 core
in vec3 vaPosition;
in vec4 vaColor;
in vec2 vaUV0;
in ivec2 vaUV2;
in vec4 at_tangent;
in vec3 my_extra;
uniform mat4 modelViewMatrix;
uniform mat4 projectionMatrix;
uniform vec3 chunkOffset;
out vec4 color;
void main() {
    gl_Position = projectionMatrix * modelViewMatrix * vec4(vaPosition + chunkOffset + my_extra, 1.0);
    color = vaColor * vec4(vaUV0, vec2(vaUV2)) + at_tangent;
}
";
    let fsh = "#version 330 core\nin vec4 color;\nlayout(location = 0) out vec4 fragColor;\nvoid main() { fragColor = color; }\n";
    let p = compile(
        &[
            ("world0/gbuffers_basic.vsh", vsh),
            ("world0/gbuffers_basic.fsh", fsh),
        ],
        "gbuffers_basic",
    )
    .unwrap();
    let inputs: Vec<(&str, u32)> = p
        .layout
        .vertex_inputs
        .iter()
        .map(|v| (v.name.as_str(), v.location))
        .collect();
    assert_eq!(
        inputs,
        [
            ("vaPosition", 0),
            ("vaColor", 1),
            ("vaUV0", 2),
            ("vaUV2", 3),
            ("at_tangent", 8),
            ("my_extra", 11)
        ]
    );
    let uniforms: Vec<&str> = p.layout.uniforms.iter().map(|u| u.name.as_str()).collect();
    // `chunkOffset` is also a built-in (it makes `gl_Vertex` camera-relative), so it
    // comes first.
    assert_eq!(
        uniforms,
        ["chunkOffset", "modelViewMatrix", "projectionMatrix"]
    );
}

#[test]
fn packed_attributes_decode_for_every_declared_type() {
    // mc_Entity and at_midBlock are stored as normalised integers (PackVertex); each
    // declared type gets a decode that compiles and keeps the pack's name usable.
    for (entity, mid) in [
        ("float", "vec3"),
        ("vec2", "vec4"),
        ("vec3", "vec2"),
        ("vec4", "float"),
    ] {
        let vsh = format!(
            "#version 330 core\nin vec3 vaPosition;\nin {entity} mc_Entity;\nin {mid} at_midBlock;\n\
             uniform mat4 modelViewMatrix;\nuniform mat4 projectionMatrix;\nout float v;\n\
             void main() {{\n    gl_Position = projectionMatrix * modelViewMatrix * vec4(vaPosition, 1.0);\n\
             \x20   v = float(mc_Entity{e}) + float(at_midBlock{m});\n}}\n",
            e = if entity == "float" { "" } else { ".x" },
            m = if mid == "float" { "" } else { ".x" },
        );
        let fsh = "#version 330 core\nin float v;\nlayout(location = 0) out vec4 c;\nvoid main() { c = vec4(v); }\n";
        let p = compile(
            &[
                ("world0/gbuffers_terrain.vsh", vsh.as_str()),
                ("world0/gbuffers_terrain.fsh", fsh),
            ],
            "gbuffers_terrain",
        )
        .unwrap_or_else(|e| panic!("{entity}/{mid}: {e}"));
        let vs = glsl(&p, Stage::Vertex);
        assert_eq!(location_of(vs, "aktis_raw_mc_Entity"), Some(6), "{entity}");
        assert_eq!(location_of(vs, "aktis_raw_at_midBlock"), Some(9), "{mid}");
        assert!(vs.contains("#define at_midBlock round(aktis_raw_at_midBlock * 127.0)"));
        let names: Vec<&str> = p
            .layout
            .vertex_inputs
            .iter()
            .map(|v| v.name.as_str())
            .collect();
        assert!(names.contains(&"mc_Entity") && names.contains(&"at_midBlock"));
    }
}

#[test]
fn compute_programs_with_images() {
    let csh = "\
#version 430
layout(local_size_x = 8, local_size_y = 8) in;
layout(rgba8) uniform writeonly image2D colorimg0;
uniform sampler2D colortex0;
void main() {
    ivec2 p = ivec2(gl_GlobalInvocationID.xy);
    imageStore(colorimg0, p, texelFetch(colortex0, p, 0));
}
";
    let p = compile(&[("world0/composite.csh", csh)], "composite").unwrap();
    assert_eq!(p.stages.len(), 1);
    assert_eq!(p.stages[0].stage, Stage::Compute);
    let t: Vec<(&str, u32, Option<u32>)> = p
        .layout
        .textures
        .iter()
        .map(|t| (t.name.as_str(), t.texture_binding, t.sampler_binding))
        .collect();
    // `texelFetch` needs no sampler, so colortex0's is dropped.
    assert_eq!(t, [("colorimg0", 1, None), ("colortex0", 2, None)]);
}

/// A shared uniforms header declaring 24 textures, as Complementary does in every program.
fn many_textures() -> String {
    let mut s = String::new();
    for i in 0..16 {
        s.push_str(&format!("uniform sampler2D colortex{i};\n"));
    }
    for name in [
        "depthtex0",
        "depthtex1",
        "depthtex2",
        "noisetex",
        "shadowtex0",
        "shadowtex1",
        "shadowcolor0",
        "shadowcolor1",
    ] {
        s.push_str(&format!("uniform sampler2D {name};\n"));
    }
    s
}

const PASS_VSH: &str = "\
#version 120
varying vec2 uv;
void main() {
    gl_Position = ftransform();
    uv = gl_MultiTexCoord0.xy;
}
";

#[test]
fn unused_textures_leave_the_layout() {
    let fsh = format!(
        "#version 120\n{}varying vec2 uv;\n\
         vec4 helper(sampler2D s) {{ return texture2D(s, uv); }}\n\
         vec4 never_called() {{ return texture2D(colortex9, uv); }}\n\
         void main() {{\n\
             gl_FragData[0] = helper(colortex3) + texture2D(noisetex, uv)\n\
                 + texelFetch(depthtex0, ivec2(0), 0);\n\
         }}\n",
        many_textures()
    );
    let p = compile(
        &[
            ("world0/composite.vsh", PASS_VSH),
            ("world0/composite.fsh", fsh.as_str()),
        ],
        "composite",
    )
    .unwrap();
    let used: Vec<(&str, bool)> = p
        .layout
        .textures
        .iter()
        .map(|t| (t.name.as_str(), t.sampler_binding.is_some()))
        .collect();
    // Declared order; a texture only passed to a function counts, one only used in a
    // function nobody calls doesn't; texelFetch needs no sampler.
    assert_eq!(
        used,
        [
            ("colortex3", true),
            ("depthtex0", false),
            ("noisetex", true)
        ]
    );
    assert_eq!(p.layout.unused_textures.len(), 21);
    assert!(p.layout.unused_textures.contains(&"colortex9".to_string()));
    // The modules keep only the bindings in the layout (+ the uniform block).
    let fs = p.stage(Stage::Fragment).unwrap();
    let mut bound: Vec<u32> = fs
        .module
        .global_variables
        .iter()
        .filter_map(|(_, g)| g.binding.as_ref().map(|b| b.binding))
        .collect();
    bound.sort();
    let mut expected: Vec<u32> = p
        .layout
        .textures
        .iter()
        .flat_map(|t| std::iter::once(t.texture_binding).chain(t.sampler_binding))
        .collect();
    if bound.first() == Some(&0) {
        expected.push(0);
    }
    expected.sort();
    assert_eq!(bound, expected);
}

#[test]
fn samplers_are_shared_by_kind() {
    let fsh = format!(
        "#version 120\n{}varying vec2 uv;\n\
         vec4 helper(sampler2D s) {{ return texture2D(s, uv); }}\n\
         void main() {{\n\
             gl_FragData[0] = texture2D(colortex0, uv) + helper(colortex5)\n\
                 + texture2D(noisetex, uv) + texture2D(depthtex1, uv);\n\
         }}\n",
        many_textures()
    );
    let vsh = format!(
        "#version 120\n{}varying vec2 uv;\n\
         void main() {{\n\
             gl_Position = ftransform() + texture2DLod(colortex7, vec2(0.5), 0.0);\n\
             uv = gl_MultiTexCoord0.xy;\n\
         }}\n",
        many_textures()
    );
    let mut p = compile(
        &[
            ("world0/composite.vsh", vsh.as_str()),
            ("world0/composite.fsh", fsh.as_str()),
        ],
        "composite",
    )
    .unwrap();
    assert_eq!(p.layout.textures.len(), 5);
    // Buffers share one kind, depth and noise their own.
    p.share_samplers(|t| match t.name.as_str() {
        n if n.starts_with("colortex") => 0,
        "depthtex1" => 1,
        _ => 2,
    })
    .unwrap();
    let sampler = |name: &str| {
        p.layout
            .textures
            .iter()
            .find(|t| t.name == name)
            .unwrap()
            .sampler_binding
            .unwrap()
    };
    assert_eq!(sampler("colortex0"), sampler("colortex5"));
    assert_eq!(sampler("colortex0"), sampler("colortex7"));
    assert_ne!(sampler("colortex0"), sampler("noisetex"));
    assert_ne!(sampler("colortex0"), sampler("depthtex1"));
    let shared: std::collections::BTreeSet<u32> = p
        .layout
        .textures
        .iter()
        .filter_map(|t| t.sampler_binding)
        .collect();
    assert_eq!(shared.len(), 3);
    // Each module declares each shared sampler at most once, and nothing outside the
    // layout.
    for stage in &p.stages {
        let samplers: Vec<u32> = stage
            .module
            .global_variables
            .iter()
            .filter(|(_, g)| {
                matches!(
                    stage.module.types[g.ty].inner,
                    naga::TypeInner::Sampler { .. }
                )
            })
            .map(|(_, g)| g.binding.as_ref().unwrap().binding)
            .collect();
        let unique: std::collections::BTreeSet<u32> = samplers.iter().copied().collect();
        assert_eq!(samplers.len(), unique.len(), "{}", stage.path);
        assert!(unique.is_subset(&shared), "{}", stage.path);
    }
    // The rewritten modules still translate for Metal and DX12.
    for stage in &p.stages {
        let ep = Some((
            match stage.stage {
                Stage::Fragment => naga::ShaderStage::Fragment,
                _ => naga::ShaderStage::Vertex,
            },
            "main".to_string(),
        ));
        let msl = naga::back::msl::PipelineOptions {
            entry_point: ep.clone(),
            ..Default::default()
        };
        naga::back::msl::write_string(
            &stage.module,
            &stage.info,
            &naga::back::msl::Options::default(),
            &msl,
        )
        .unwrap_or_else(|e| panic!("MSL {}: {e}", stage.path));
        let mut hlsl = String::new();
        naga::back::hlsl::Writer::new(
            &mut hlsl,
            &naga::back::hlsl::Options::default(),
            &naga::back::hlsl::PipelineOptions { entry_point: ep },
        )
        .write(&stage.module, &stage.info, None)
        .unwrap_or_else(|e| panic!("HLSL {}: {e}", stage.path));
    }
    // The vertex stage only samples colortex7: one sampler.
    let vs = p.stage(Stage::Vertex).unwrap();
    assert_eq!(
        vs.module
            .global_variables
            .iter()
            .filter(|(_, g)| matches!(vs.module.types[g.ty].inner, naga::TypeInner::Sampler { .. }))
            .count(),
        1
    );
}

#[test]
fn modf_and_frexp_with_out_parameters() {
    // glslang emits ModfStruct / FrexpStruct, whose result types naga's SPIR-V reader
    // doesn't register (Complementary's cloud coordinates use modf).
    let fsh = "\
#version 120
varying vec2 uv;
void main() {
    vec2 i, f = modf(uv * 4.0 + 0.5, i);
    float k;
    float g = modf(uv.x, k);
    vec3 i3;
    vec3 f3 = modf(vec3(uv, 1.5), i3);
    int e;
    float m = frexp(uv.y * 8.0, e);
    ivec2 e2;
    vec2 m2 = frexp(uv, e2);
    gl_FragData[0] = vec4(f + i, g + k + f3.x + i3.z, m * float(e) + m2.x + float(e2.y));
}
";
    let p = compile(
        &[
            ("world0/composite.vsh", PASS_VSH),
            ("world0/composite.fsh", fsh),
        ],
        "composite",
    );
    let p = p.unwrap_or_else(|e| panic!("{e}"));
    assert!(glsl(&p, Stage::Fragment).contains("aktis_modf("));
}

#[test]
fn iris_core_names_used_without_a_declaration() {
    // Like Complementary's gbuffers_line: core uniforms and attributes used undeclared.
    let vsh = "\
#version 150
out vec4 color;
uniform mat4 gbufferModelView;
void main() {
    vec4 a = projectionMatrix * modelViewMatrix * vec4(vaPosition, 1.0);
    vec4 b = projectionMatrix * modelViewMatrix * vec4(vaPosition + vaNormal, 1.0);
    color = vaColor;
    gl_Position = mix(a, b, 0.5);
}
";
    let fsh = "\
#version 150
in vec4 color;
struct S { mat3 normalMatrix; };
void main() {
    S s;
    s.normalMatrix = mat3(1.0);
    float normalMatrix = 2.0; // a local of the same name hides the uniform
    gl_FragData[0] = color * normalMatrix * s.normalMatrix[0].x;
}
";
    let p = compile(
        &[
            ("world0/gbuffers_line.vsh", vsh),
            ("world0/gbuffers_line.fsh", fsh),
        ],
        "gbuffers_line",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let uniforms: Vec<&str> = p.layout.uniforms.iter().map(|u| u.name.as_str()).collect();
    assert!(uniforms.contains(&"projectionMatrix"), "{uniforms:?}");
    assert!(uniforms.contains(&"modelViewMatrix"), "{uniforms:?}");
    assert!(uniforms.contains(&"gbufferModelView"), "{uniforms:?}");
    // `s.normalMatrix` (a field) isn't a use, but the local's name is: the uniform gets
    // declared too and the local hides it, which is harmless.
    assert!(uniforms.contains(&"normalMatrix"), "{uniforms:?}");
    let inputs: Vec<(&str, u32)> = p
        .layout
        .vertex_inputs
        .iter()
        .map(|v| (v.name.as_str(), v.location))
        .collect();
    assert_eq!(inputs, [("vaPosition", 0), ("vaColor", 1), ("vaNormal", 4)]);
    assert_eq!(
        location_of(glsl(&p, Stage::Vertex), "vaPosition"),
        Some(0),
        "{}",
        glsl(&p, Stage::Vertex)
    );
}

#[test]
fn undeclared_core_attributes_alias_legacy_inputs() {
    // gbuffers_line in Complementary uses gl_Normal (lighting include) and vaNormal.
    let vsh = "\
#version 150
out vec3 n;
out vec2 uv;
void main() {
    n = gl_Normal + vaNormal;
    uv = gl_MultiTexCoord0.xy + vaUV0;
    gl_Position = ftransform() + vec4(vaPosition, 0.0);
    if (gl_VertexID % 2 == 0) gl_Position.x += float(gl_InstanceID);
}
";
    let fsh =
        "#version 150\nin vec3 n;\nin vec2 uv;\nvoid main() { gl_FragData[0] = vec4(n, uv.x); }\n";
    let p = compile(
        &[
            ("world0/gbuffers_line.vsh", vsh),
            ("world0/gbuffers_line.fsh", fsh),
        ],
        "gbuffers_line",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let inputs: Vec<(&str, u32)> = p
        .layout
        .vertex_inputs
        .iter()
        .map(|v| (v.name.as_str(), v.location))
        .collect();
    // One input per slot, under the legacy names.
    assert_eq!(
        inputs,
        [("gl_Vertex", 0), ("gl_MultiTexCoord0", 2), ("gl_Normal", 4)]
    );
    let vs = glsl(&p, Stage::Vertex);
    assert!(vs.contains("#define vaNormal (aktis_Normal)"), "{vs}");
    assert!(
        vs.contains("#define vaUV0 (aktis_MultiTexCoord0.xy)"),
        "{vs}"
    );
    assert!(vs.contains("#define vaPosition (aktis_Vertex.xyz)"), "{vs}");
    // Vulkan names for the vertex and instance index.
    assert!(vs.contains("gl_VertexIndex % 2"), "{vs}");
    assert!(vs.contains("gl_InstanceIndex"), "{vs}");
}

fn compile_clipped(files: &[(&str, &str)], program: &str) -> CompiledProgram {
    let pack = pack(files);
    let set = pack.programs("minecraft:overworld");
    let source = set.programs.get(program).expect("program");
    let options = aktis_sp::ProgramOptions {
        clip: true,
        ..Default::default()
    };
    ProgramCompiler::new()
        .unwrap()
        .compile_with(&pack, source, &options)
        .unwrap()
}

/// M19 task 4: `dh_shadow`'s hole test discards inside the detail area's columns, after
/// the clip box and before the pack's main; only with `hole`.
#[test]
fn the_detail_hole_test_is_injected() {
    let files = [
        ("world0/gbuffers_terrain.vsh", LEGACY_VSH),
        ("world0/gbuffers_terrain.fsh", LEGACY_FSH),
    ];
    let pack = pack(&files);
    let set = pack.programs("minecraft:overworld");
    let source = set.programs.get("gbuffers_terrain").expect("program");
    let options = aktis_sp::ProgramOptions {
        clip: true,
        hole: true,
        ..Default::default()
    };
    let p = ProgramCompiler::new()
        .unwrap()
        .compile_with(&pack, source, &options)
        .unwrap();
    let fs = glsl(&p, Stage::Fragment);
    let hole = fs
        .find("all(lessThan(aktis_ClipPos.xz, aktis_HoleMax.xz))) discard;\n    aktis_main();")
        .expect("hole test before main");
    assert!(fs[..hole].contains("any(greaterThanEqual(aktis_ClipPos, aktis_ClipMax.xyz))"));
    let names: Vec<&str> = p.layout.uniforms.iter().map(|u| u.name.as_str()).collect();
    assert!(
        names.contains(&"aktis_HoleMin") && names.contains(&"aktis_HoleMax"),
        "{names:?}"
    );
    // The clip box alone has no hole.
    let clipped = compile_clipped(&files, "gbuffers_terrain");
    assert!(!glsl(&clipped, Stage::Fragment).contains("aktis_HoleMin"));
}

#[test]
fn the_clip_box_test_is_injected() {
    // A legacy program: the test reads the legacy position and normal inputs.
    let files = [
        ("world0/gbuffers_terrain.vsh", LEGACY_VSH),
        ("world0/gbuffers_terrain.fsh", LEGACY_FSH),
    ];
    let p = compile_clipped(&files, "gbuffers_terrain");
    let (vs, fs) = (glsl(&p, Stage::Vertex), glsl(&p, Stage::Fragment));
    assert!(
        vs.contains(
            "aktis_ClipPos = aktis_Vertex.xyz + chunkOffset - aktis_Normal * (1.0 / 256.0);"
        ),
        "{vs}"
    );
    let at = location_of(vs, "aktis_ClipPos").expect("vertex output");
    assert_eq!(location_of(fs, "aktis_ClipPos"), Some(at), "{fs}");
    // The fragment test comes before the pack's main.
    let test = fs
        .find("discard;\n    aktis_main();")
        .expect("test before main");
    assert!(fs[..test].contains("any(greaterThanEqual(aktis_ClipPos, aktis_ClipMax.xyz))"));
    let names: Vec<&str> = p.layout.uniforms.iter().map(|u| u.name.as_str()).collect();
    assert!(
        names.contains(&"aktis_ClipMin") && names.contains(&"aktis_ClipMax"),
        "{names:?}"
    );
    let inputs: Vec<(&str, u32)> = p
        .layout
        .vertex_inputs
        .iter()
        .map(|v| (v.name.as_str(), v.location))
        .collect();
    assert!(inputs.contains(&("gl_Vertex", 0)) && inputs.contains(&("gl_Normal", 4)));

    // Without the option nothing is added.
    let plain = compile(&files, "gbuffers_terrain").unwrap();
    assert!(!glsl(&plain, Stage::Vertex).contains("aktis_ClipPos"));
    assert!(
        !plain
            .layout
            .uniforms
            .iter()
            .any(|u| u.name == "aktis_ClipMin")
    );

    // A core-style program that declares its own position and normal: the test reads them.
    let vsh = "\
#version 330 core
in vec3 vaPosition;
in vec3 vaNormal;
uniform mat4 modelViewMatrix;
uniform mat4 projectionMatrix;
uniform vec3 chunkOffset;
out vec3 n;
void main() {
    gl_Position = projectionMatrix * modelViewMatrix * vec4(vaPosition + chunkOffset, 1.0);
    n = vaNormal;
}
";
    let fsh = "#version 330 core\nin vec3 n;\nlayout(location = 0) out vec4 c;\nvoid main() { c = vec4(n, 1.0); }\n";
    let p = compile_clipped(
        &[
            ("world0/gbuffers_water.vsh", vsh),
            ("world0/gbuffers_water.fsh", fsh),
        ],
        "gbuffers_water",
    );
    let vs = glsl(&p, Stage::Vertex);
    assert!(
        vs.contains("aktis_ClipPos = vaPosition.xyz + chunkOffset - vaNormal * (1.0 / 256.0);"),
        "{vs}"
    );
}

/// M19 task 1: option values reach the compiled program through the rewritten sources.
#[test]
fn option_values_change_the_compiled_program() {
    let files: &[(&str, &str)] = &[
        (
            "lib/settings.glsl",
            "//#define TINT // Tint\n#define LEVEL 1 // [1 2]\n",
        ),
        (
            "gbuffers_basic.vsh",
            "#version 120\nvoid main() { gl_Position = ftransform(); }\n",
        ),
        (
            "gbuffers_basic.fsh",
            "#version 120\n#include \"/lib/settings.glsl\"\n\
             #ifdef TINT\nuniform float tintAmount;\n#endif\n\
             #if LEVEL == 2\nuniform float levelTwo;\n#endif\n\
             void main() {\n\
             vec4 c = vec4(1.0);\n\
             #ifdef TINT\n c.r *= tintAmount;\n #endif\n\
             #if LEVEL == 2\n c.g *= levelTwo;\n #endif\n\
             gl_FragData[0] = c;\n}\n",
        ),
    ];
    let uniforms = |values: &[(&str, &str)]| -> Vec<String> {
        let values = values
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let pack = pack(files).with_option_values(&values);
        let set = pack.programs("minecraft:overworld");
        let p = ProgramCompiler::new()
            .unwrap()
            .compile(&pack, &set.programs["gbuffers_basic"])
            .unwrap();
        p.layout
            .uniforms
            .iter()
            .map(|u| u.name.clone())
            .filter(|n| n == "tintAmount" || n == "levelTwo")
            .collect()
    };
    assert!(uniforms(&[]).is_empty(), "defaults: TINT off, LEVEL 1");
    assert_eq!(uniforms(&[("TINT", "true")]), ["tintAmount"]);
    assert_eq!(
        uniforms(&[("TINT", "true"), ("LEVEL", "2")]),
        ["tintAmount", "levelTwo"]
    );
}

/// Iris feature flags (M24 task 2): listed and supported flags become `IRIS_FEATURE_*`
/// macros for `shaders.properties` (read again with them) and for programs; unsupported
/// optional flags stay undefined; unsupported required flags are reported.
#[test]
fn iris_feature_flags_reach_properties_and_programs() {
    let files: &[(&str, &str)] = &[
        (
            "shaders.properties",
            "iris.features.required = CUSTOM_IMAGES\n\
             iris.features.optional = compute_shaders, SSBO FADE_VARIABLE\n\
             #ifdef IRIS_FEATURE_COMPUTE_SHADERS\nsawCompute = yes\n#endif\n\
             #ifdef IRIS_FEATURE_SSBO\nsawSsbo = yes\n#endif\n",
        ),
        (
            "gbuffers_basic.vsh",
            "#version 120\nvarying float fade;\n\
             void main() { gl_Position = ftransform(); fade = mc_chunkFade; }\n",
        ),
        (
            "gbuffers_basic.fsh",
            "#version 120\nvarying float fade;\n\
             #ifdef IRIS_FEATURE_CUSTOM_IMAGES\nuniform float withImages;\n#endif\n\
             #ifdef IRIS_FEATURE_SSBO\nuniform float withSsbo;\n#endif\n\
             void main() {\n vec4 c = vec4(fade);\n\
             #ifdef IRIS_FEATURE_CUSTOM_IMAGES\n c.r *= withImages;\n#endif\n\
             #ifdef IRIS_FEATURE_SSBO\n c.g *= withSsbo;\n#endif\n\
             gl_FragData[0] = c;\n}\n",
        ),
    ];
    let pack = pack(files);
    assert!(pack.missing_features().is_empty());
    for flag in ["CUSTOM_IMAGES", "COMPUTE_SHADERS", "FADE_VARIABLE"] {
        assert!(
            pack.macros().contains_key(&format!("IRIS_FEATURE_{flag}")),
            "{flag} defined"
        );
    }
    assert!(!pack.macros().contains_key("IRIS_FEATURE_SSBO"));
    assert!(
        !pack
            .macros()
            .contains_key("IRIS_FEATURE_ENTITY_TRANSLUCENT"),
        "not listed"
    );
    assert_eq!(
        pack.properties().get("sawCompute"),
        Some("yes"),
        "read again"
    );
    assert_eq!(pack.properties().get("sawSsbo"), None);

    let set = pack.programs("minecraft:overworld");
    let p = ProgramCompiler::new()
        .unwrap()
        .compile(&pack, &set.programs["gbuffers_basic"])
        .unwrap();
    let names: Vec<&str> = p.layout.uniforms.iter().map(|u| u.name.as_str()).collect();
    assert!(names.contains(&"withImages"), "{names:?}");
    assert!(!names.contains(&"withSsbo"), "{names:?}");
    assert!(
        names.contains(&"mc_chunkFade"),
        "declared for the pack: {names:?}"
    );

    let missing = self::pack(&[(
        "shaders.properties",
        "iris.features.required = CUSTOM_IMAGES SSBO TESSELLATION_SHADERS\n",
    )]);
    assert_eq!(missing.missing_features(), ["SSBO", "TESSELLATION_SHADERS"]);
    assert!(missing.macros().contains_key("IRIS_FEATURE_CUSTOM_IMAGES"));
    let e = CompileError::MissingFeatures(missing.missing_features().to_vec());
    assert_eq!(
        e.to_string(),
        "the pack needs features Aktis doesn't support: SSBO, TESSELLATION_SHADERS"
    );
}

/// A shadow vertex stage that voxelises the way Complementary and BSL do: once per quad, an
/// image write at the block's voxel.
const VOXEL_VSH: &str = "\
#version 120
attribute vec4 mc_Entity;
attribute vec4 at_midBlock;
uniform sampler2D tex;
layout(r32ui) uniform uimage3D voxel_img;
varying vec2 texcoord;
void UpdateVoxel(int mat) {
    vec3 pos = gl_Vertex.xyz + at_midBlock.xyz / 64.0;
    if (texture2D(tex, vec2(0.5)).a > 0.5) {
        imageStore(voxel_img, ivec3(pos) + 8, uvec4(uint(mat), 0u, 0u, 0u));
    }
}
void main() {
    texcoord = gl_MultiTexCoord0.xy;
    if (gl_VertexID % 4 == 0) UpdateVoxel(int(mc_Entity.x));
    gl_Position = ftransform();
}
";

const VOXEL_FSH: &str = "\
#version 120
uniform sampler2D tex;
varying vec2 texcoord;
void main() { gl_FragData[0] = texture2D(tex, texcoord); }
";

/// M24 task 3: with `replay_vertex_writes`, a vertex stage's image writes move to a compute
/// replay that reads the vertex buffer; the draw's vertex stage no longer writes.
#[test]
fn vertex_image_writes_move_to_a_replay() {
    let files = [("shadow.vsh", VOXEL_VSH), ("shadow.fsh", VOXEL_FSH)];
    let pack = pack(&files);
    let set = pack.programs("minecraft:overworld");
    let source = set.programs.get("shadow").expect("program");
    let compiler = ProgramCompiler::new().unwrap();
    let options = aktis_sp::ProgramOptions {
        clip: true,
        replay_vertex_writes: true,
        ..Default::default()
    };
    let p = compiler.compile_with(&pack, source, &options).unwrap();
    let replay = p.replay.as_ref().expect("a replay");
    let cs = replay.stage(Stage::Compute).expect("compute stage");
    let binding = replay.vertex_buffer.expect("vertex buffer binding");
    assert!(
        p.layout
            .textures
            .iter()
            .all(|t| t.texture_binding < binding && t.sampler_binding.is_none_or(|s| s < binding)),
        "the vertex buffer binding is free"
    );
    assert!(
        cs.glsl.contains("readonly buffer AktisReplayVertices"),
        "{}",
        cs.glsl
    );
    assert!(cs.glsl.contains("aktis_VertexIndex % 4"), "{}", cs.glsl);
    assert!(
        cs.glsl.contains("aktis_ClipMin.w > 0.5"),
        "clip box kept: {}",
        cs.glsl
    );
    assert!(cs.glsl.contains("imageStore(voxel_img"), "{}", cs.glsl);
    // The replay binds what the vertex stage reads: the image and `tex`, not the fragment's.
    let names: Vec<&str> = replay
        .layout
        .textures
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert!(
        names.contains(&"voxel_img") && names.contains(&"tex"),
        "{names:?}"
    );
    // The draw no longer writes from its vertex stage.
    let vs = p.stage(Stage::Vertex).unwrap();
    assert!(vs.glsl.contains("#define imageStore("), "{}", vs.glsl);
    let img = p.layout.textures.iter().find(|t| t.name == "voxel_img");
    assert!(
        img.is_none(),
        "no stage of the draw uses the image any more"
    );

    // Without the option, or for a vertex stage without writes, there is no replay.
    let plain = compiler.compile(&pack, source).unwrap();
    assert!(plain.replay.is_none());
    let quiet = [("shadow.vsh", LEGACY_VSH), ("shadow.fsh", VOXEL_FSH)];
    let pack = self::pack(&quiet);
    let set = pack.programs("minecraft:overworld");
    let p = compiler
        .compile_with(&pack, &set.programs["shadow"], &options)
        .unwrap();
    assert!(p.replay.is_none());
}

/// M24 task 1 (Photon, Sildur's): matrix and struct varyings split into vector varyings, a
/// fragment input no vertex output feeds becomes a private global, narrow fragment outputs
/// widen to four components, signed `%` compiles, and a stage file may lack `#version`.
#[test]
fn varyings_outputs_and_versions_of_newer_packs() {
    let vsh = "\
#version 330 compatibility
struct Fog { vec3 a; float b; mat2 m; };
flat out mat3 tbn;
flat out Fog fog;
out vec2 uv;
void main() {
    gl_Position = ftransform();
    tbn = mat3(1.0);
    fog = Fog(vec3(1.0), 2.0, mat2(3.0));
    uv = vec2(ivec2(gl_Vertex.xy) % 4);
}
";
    let fsh = "\
struct Fog { vec3 a; float b; mat2 m; };
flat in mat3 tbn;
flat in Fog fog;
in vec2 uv;
in vec3 never_written;
layout(location = 0) out vec3 color;
layout(location = 1) out vec2 extra;
void main() {
    color = tbn[1] + fog.a * fog.m[1].y + never_written + vec3(uv, fog.b);
    extra = uv;
}
";
    let files = [
        ("composite.vsh", vsh),
        ("composite.fsh", "#include \"/composite_body.glsl\"\n"),
        (
            "composite_body.glsl",
            &format!("#version 330 compatibility\n{fsh}"),
        ),
    ];
    let p = compile(&files, "composite").expect("compiles");
    let v = glsl(&p, Stage::Vertex);
    let f = glsl(&p, Stage::Fragment);
    // mat3 → three vec3 varyings, the struct → one per member (the mat2 → two).
    assert_eq!(location_of(v, "aktis_v_tbn_0_"), Some(0));
    assert_eq!(location_of(v, "aktis_v_tbn_2_"), Some(2));
    assert_eq!(location_of(v, "aktis_v_fog_a"), Some(3));
    assert_eq!(location_of(v, "aktis_v_fog_m_1_"), Some(6));
    assert_eq!(location_of(v, "uv"), Some(7));
    assert_eq!(location_of(f, "aktis_v_fog_m_1_"), Some(6));
    assert!(v.contains("aktis_v_fog_m_1_ = fog.m[1];"), "{v}");
    assert!(f.contains("fog.m[1] = aktis_v_fog_m_1_;"), "{f}");
    // No vertex output feeds it: a private global, not an input.
    assert_eq!(location_of(f, "never_written"), None);
    assert!(f.contains("vec3 never_written;"), "{f}");
    // vec3 and vec2 outputs written through vec4 ones.
    assert!(f.contains("out vec4 aktis_out_color;"), "{f}");
    assert!(f.contains("aktis_out_color = vec4(color, 1.0);"), "{f}");
    assert!(
        f.contains("aktis_out_extra = vec4(extra, 0.0, 1.0);"),
        "{f}"
    );
}
