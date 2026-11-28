//! Shader-pack census (M5 task 1 spike): how far each program of a real pack gets through
//! GLSL → SPIR-V (glslang via `shaderc`) → naga (parse, validate) → MSL and HLSL.
//!
//! Skipped unless `AKTIS_TEST_SHADERPACK` points at a pack (`.zip` or a folder holding
//! `shaders/`). Packs are never committed (their licences forbid it, CLAUDE.md rule 5 in
//! spirit), so this only runs on a developer machine:
//!
//! ```sh
//! AKTIS_TEST_SHADERPACK=path/to/BSL.zip cargo test -p aktis-sp --test pack_census -- --nocapture
//! ```
//!
//! `AKTIS_TEST_SP_DUMP=<dir>` also writes each stage's preprocessed and patched source there.
//! `pack_listing` prints what the loader (M5 task 2) makes of the pack: dimensions,
//! programs with fallbacks and enables, options and properties.
//!
//! The census never fails on shader errors: it reports them. Four modes run per stage:
//!
//! | Mode | Source | glslang target |
//! |---|---|---|
//! | `raw-vk` | Pack source as is (includes resolved by glslang) | Vulkan 1.1 |
//! | `raw-glc` | Same | OpenGL 4.5, compatibility functions |
//! | `v450` | Only the `#version` line changed to `450 core` | Vulkan 1.1 |
//! | `patched` | `v450`, preprocessed, then the throwaway spike patch below | Vulkan 1.1 |
//!
//! The spike patch is deliberately crude (identifier replacement, no parser). It exists to
//! find out what breaks *after* the obvious rewrites; task 3 replaces it with the real
//! patcher.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use aktis_sp::macros::standard_macros;
use aktis_sp::{Environment, ShaderPack};

use shaderc::{
    CompileOptions, Compiler, EnvVersion, IncludeType, ResolvedInclude, ShaderKind, SpirvVersion,
    TargetEnv,
};

/// The pack's text files (paths below `shaders/`), read with the real loader.
fn read_pack(path: &Path) -> BTreeMap<String, String> {
    let pack = ShaderPack::open(path, &Environment::default()).expect("open shader pack");
    pack.files()
        .filter_map(|f| Some((f.to_string(), pack.text(f)?.into_owned())))
        .collect()
}

fn options<'a>(files: &'a BTreeMap<String, String>, env: TargetEnv) -> CompileOptions<'a> {
    let mut o = CompileOptions::new().expect("shaderc options");
    match env {
        TargetEnv::Vulkan => {
            o.set_target_env(TargetEnv::Vulkan, EnvVersion::Vulkan1_1 as u32);
            o.set_target_spirv(SpirvVersion::V1_3);
        }
        other => o.set_target_env(other, EnvVersion::OpenGL4_5 as u32),
    }
    o.set_auto_bind_uniforms(true);
    o.set_auto_map_locations(true);
    // The macros Iris defines (aktis_sp::macros).
    for (name, value) in standard_macros(&Environment::default()) {
        o.add_macro_definition(&name, (!value.is_empty()).then_some(value.as_str()));
    }
    o.set_include_callback(move |requested, _ty: IncludeType, requesting, _depth| {
        let name = ShaderPack::resolve_include(requested, requesting);
        files
            .get(&name)
            .map(|content| ResolvedInclude {
                resolved_name: name.clone(),
                content: content.clone(),
            })
            .ok_or_else(|| format!("include not found: {name}"))
    });
    o
}

fn kind_of(file: &str) -> Option<ShaderKind> {
    match file.rsplit_once('.')?.1 {
        "vsh" => Some(ShaderKind::Vertex),
        "fsh" => Some(ShaderKind::Fragment),
        "gsh" => Some(ShaderKind::Geometry),
        "csh" => Some(ShaderKind::Compute),
        _ => None,
    }
}

/// Replaces the top-level `#version` line with `#version 450 core`.
fn v450(src: &str) -> String {
    src.lines()
        .map(|l| {
            if l.trim_start().starts_with("#version") {
                "#version 450 core"
            } else {
                l
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

// --- throwaway spike patch -------------------------------------------------------------

/// Splits source into identifier and non-identifier runs (numbers stay whole).
fn tokens(src: &str) -> Vec<(bool, &str)> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let c = b[i];
        if c.is_ascii_alphabetic() || c == b'_' {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push((true, &src[start..i]));
        } else if c.is_ascii_digit() {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'.') {
                i += 1;
            }
            out.push((false, &src[start..i]));
        } else {
            i += 1;
            while i < b.len() && !(b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push((false, &src[start..i]));
        }
    }
    out
}

/// The resource layout of a program: shared by its stages so that wgpu derives one
/// consistent bind group layout. Stages patched one after another with the same `Layout`
/// only ever append to it, so earlier bindings stay valid.
#[derive(Default)]
struct Layout {
    /// Uniform block members as (name, declaration), in block order.
    members: Vec<(String, String)>,
    /// Opaque uniforms in binding order; a sampler takes two bindings (texture, sampler).
    opaque: Vec<String>,
}

impl Layout {
    /// First binding of the opaque uniform `name` (added if new).
    fn binding(&mut self, name: &str) -> u32 {
        let idx = match self.opaque.iter().position(|n| n == name) {
            Some(i) => i,
            None => {
                self.opaque.push(name.to_string());
                self.opaque.len() - 1
            }
        };
        1 + 2 * idx as u32
    }
}

/// What the spike patch saw and did to one stage.
#[derive(Default)]
struct PatchInfo {
    /// `gl_*` names left untouched (not in the spike's tables).
    unknown_builtins: BTreeSet<String>,
    /// Loose uniforms moved into the uniform block.
    block_members: usize,
    /// Opaque uniforms (samplers/images) given explicit bindings.
    opaque: usize,
    /// Uniform initialisers dropped (not allowed in Vulkan GLSL).
    dropped_initialisers: usize,
}

/// The crude spike patch: preprocessed legacy GLSL → Vulkan-style GLSL 4.50.
fn spike_patch(pre: &str, kind: ShaderKind, layout: &mut Layout) -> (String, PatchInfo) {
    let mut info = PatchInfo::default();
    let vertex = kind == ShaderKind::Vertex;
    let fragment = kind == ShaderKind::Fragment;

    // 1. Drop directives the preprocessor left (#version, #extension, #line, pragmas).
    let body: String = pre
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");

    // 2. Identifier rewrites.
    let toks = tokens(&body);
    let mut out = String::with_capacity(body.len() + 4096);
    let mut frag_outputs = BTreeSet::new();
    let mut idx = 0;
    while idx < toks.len() {
        let (is_ident, t) = toks[idx];
        if !is_ident {
            out.push_str(t);
            idx += 1;
            continue;
        }
        // gl_FragData[k] with a literal k → aktis_FragData_k.
        if t == "gl_FragData" && idx + 3 < toks.len() {
            let open = toks[idx + 1].1.trim();
            let k = toks[idx + 2].1;
            let close = toks[idx + 3].1;
            if open == "[" && k.chars().all(|c| c.is_ascii_digit()) && close.starts_with(']') {
                frag_outputs.insert(k.parse::<u32>().expect("digits"));
                out.push_str(&format!("aktis_FragData_{k}"));
                out.push_str(&close[1..]);
                idx += 4;
                continue;
            }
        }
        let replacement = match t {
            // `texture` is a function from GLSL 1.30 on; Iris calls the sampler `gtexture`.
            "texture" => "gtexture",
            "texture2D" | "texture3D" | "textureCube" => "texture",
            "texture2DLod" | "texture3DLod" | "texture2DLodEXT" | "textureCubeLod" => "textureLod",
            "texture2DGrad" | "texture2DGradARB" | "texture2DGradEXT" => "textureGrad",
            "texture2DProj" => "textureProj",
            "texelFetch2D" => "texelFetch",
            "shadow2D" => "aktis_shadow2D",
            "shadow2DLod" => "aktis_shadow2DLod",
            "varying" if vertex => "out",
            "varying" => "in",
            "attribute" => "in",
            "gl_FragColor" => {
                frag_outputs.insert(0);
                "aktis_FragData_0"
            }
            "gl_Vertex" => "aktis_Vertex",
            "gl_Color" if vertex => "aktis_Color",
            "gl_MultiTexCoord0" => "aktis_MultiTexCoord0",
            "gl_MultiTexCoord1" => "aktis_MultiTexCoord1",
            "gl_MultiTexCoord2" => "aktis_MultiTexCoord2",
            "gl_Normal" => "aktis_Normal",
            "gl_ModelViewMatrix" => "aktis_ModelViewMatrix",
            "gl_ModelViewMatrixInverse" => "aktis_ModelViewMatrixInverse",
            "gl_ProjectionMatrix" => "aktis_ProjectionMatrix",
            "gl_ProjectionMatrixInverse" => "aktis_ProjectionMatrixInverse",
            "gl_ModelViewProjectionMatrix" => "aktis_ModelViewProjectionMatrix",
            "gl_NormalMatrix" => "aktis_NormalMatrix",
            "gl_TextureMatrix" => "aktis_TextureMatrix",
            "ftransform" => "aktis_ftransform",
            other => {
                if other.starts_with("gl_") {
                    info.unknown_builtins.insert(other.to_string());
                }
                other
            }
        };
        out.push_str(replacement);
        idx += 1;
    }

    // 3. Loose uniforms → one block; opaque uniforms → explicit bindings.
    let mut samplers = BTreeMap::new();
    let body = hoist_uniforms(&out, &mut info, &mut samplers, layout);

    // 4. Combined samplers → texture + sampler pairs, in parameters and at every use.
    let body = split_sampler_uses(&body, &samplers);

    // 5. Prelude.
    let mut p = String::from("#version 450 core\n");
    p.push_str("layout(std140, set = 0, binding = 0) uniform AktisUniforms {\n");
    p.push_str(
        "    mat4 aktis_ModelViewMatrix; mat4 aktis_ModelViewMatrixInverse;\n    \
         mat4 aktis_ProjectionMatrix; mat4 aktis_ProjectionMatrixInverse;\n    \
         mat4 aktis_ModelViewProjectionMatrix; mat4 aktis_NormalMatrix4;\n    \
         mat4 aktis_TextureMatrix[3];\n",
    );
    for (_, m) in &layout.members {
        p.push_str("    ");
        p.push_str(m);
        p.push('\n');
    }
    p.push_str("};\n#define aktis_NormalMatrix mat3(aktis_NormalMatrix4)\n");
    if vertex {
        p.push_str(
            "layout(location = 10) in vec4 aktis_Vertex;\n\
             layout(location = 11) in vec4 aktis_Color;\n\
             layout(location = 12) in vec4 aktis_MultiTexCoord0;\n\
             layout(location = 13) in vec4 aktis_MultiTexCoord1;\n\
             layout(location = 14) in vec4 aktis_MultiTexCoord2;\n\
             layout(location = 15) in vec3 aktis_Normal;\n\
             vec4 aktis_ftransform() { return aktis_ModelViewProjectionMatrix * aktis_Vertex; }\n",
        );
    }
    if fragment {
        for k in &frag_outputs {
            p.push_str(&format!(
                "layout(location = {k}) out vec4 aktis_FragData_{k};\n"
            ));
        }
    }
    p.push_str(
        "vec4 aktis_shadow2D(texture2D s_t, sampler s_s, vec3 c) \
         { return vec4(float(c.z <= texture(sampler2D(s_t, s_s), c.xy).r)); }\n\
         vec4 aktis_shadow2DLod(texture2D s_t, sampler s_s, vec3 c, float l) \
         { return vec4(float(c.z <= textureLod(sampler2D(s_t, s_s), c.xy, l).r)); }\n",
    );
    p.push_str(&body);
    (p, info)
}

/// Moves top-level `uniform` declarations: non-opaque ones become members of the layout's
/// block, opaque ones stay with the layout's binding.
fn hoist_uniforms(
    src: &str,
    info: &mut PatchInfo,
    samplers: &mut BTreeMap<String, String>,
    layout: &mut Layout,
) -> String {
    let mut out = String::with_capacity(src.len());
    let mut seen = BTreeSet::new();
    let mut depth = 0i32;
    let mut rest = src;
    loop {
        // Find the next `uniform` keyword at brace depth 0.
        let Some(pos) = find_keyword(rest, "uniform", &mut depth, &mut out) else {
            out.push_str(rest);
            break;
        };
        let after = &rest[pos + "uniform".len()..];
        let end = after.find(';').expect("uniform declaration ends with ;");
        let decl = after[..end].trim();
        rest = &after[end + 1..];
        if decl.contains('{') {
            // A real uniform block from the pack: keep as is (rare in legacy packs).
            out.push_str("uniform ");
            out.push_str(decl);
            out.push(';');
            continue;
        }
        let mut words = decl.split_whitespace();
        let ty = words.next().unwrap_or_default();
        let declarators = decl[ty.len()..].trim();
        let opaque = ty.contains("sampler") || ty.contains("image");
        for d in declarators.split(',') {
            let mut d = d.trim().to_string();
            if let Some(eq) = d.find('=') {
                d.truncate(eq);
                d = d.trim().to_string();
                info.dropped_initialisers += 1;
            }
            let name = d.split('[').next().unwrap_or_default().trim().to_string();
            if !seen.insert(name.clone()) {
                continue;
            }
            if let Some((tex, smp)) = split_sampler(ty) {
                // naga's SPIR-V reader can't load combined image-samplers: declare the
                // texture and the sampler apart and rebuild the pair where it's used.
                info.opaque += 1;
                let binding = layout.binding(&name);
                out.push_str(&format!(
                    "layout(set = 0, binding = {binding}) uniform {tex} {name}_t;\n\
                     layout(set = 0, binding = {}) uniform {smp} {name}_s;\n",
                    binding + 1
                ));
                samplers.insert(name.clone(), ty.to_string());
            } else if opaque {
                info.opaque += 1;
                let binding = layout.binding(&name);
                out.push_str(&format!(
                    "layout(set = 0, binding = {binding}) uniform {ty} {d};"
                ));
            } else {
                info.block_members += 1;
                if !layout.members.iter().any(|(n, _)| *n == name) {
                    layout.members.push((name.clone(), format!("{ty} {d};")));
                }
            }
        }
    }
    out
}

/// GLSL functions that take a combined sampler directly (the pair is rebuilt there).
const TEXTURE_FUNCTIONS: &[&str] = &[
    "texture",
    "textureLod",
    "textureGrad",
    "textureProj",
    "textureProjLod",
    "textureOffset",
    "textureLodOffset",
    "textureGradOffset",
    "texelFetch",
    "texelFetchOffset",
    "textureSize",
    "textureGather",
    "textureGatherOffset",
    "textureQueryLod",
    "textureQueryLevels",
];

/// Rewrites every combined sampler (global, or a function parameter) into its texture and
/// sampler halves: parameters `sampler2D s` → `texture2D s_t, sampler s_s`; uses inside a
/// texture function → `sampler2D(s_t, s_s)`; uses as an argument of any other function →
/// `s_t, s_s`.
fn split_sampler_uses(src: &str, globals: &BTreeMap<String, String>) -> String {
    let toks = tokens(src);
    let mut out = String::with_capacity(src.len() + 1024);
    let mut locals: BTreeMap<String, String> = BTreeMap::new();
    let mut depth = 0i32;
    // For each open parenthesis: the identifier just before it (the called function).
    let mut calls: Vec<Option<String>> = Vec::new();
    let mut last_ident: Option<&str> = None;
    let mut i = 0;
    while i < toks.len() {
        let (is_ident, t) = toks[i];
        if !is_ident {
            for c in t.chars() {
                match c {
                    '(' => calls.push(last_ident.take().map(str::to_string)),
                    ')' => {
                        calls.pop();
                    }
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            locals.clear();
                        }
                    }
                    c if !c.is_whitespace() => last_ident = None,
                    _ => {}
                }
            }
            out.push_str(t);
            i += 1;
            continue;
        }
        // A parameter declaration: `<samplerType> <name>` inside a signature's parentheses.
        if let (Some((tex, smp)), Some(&(true, pname))) = (split_sampler(t), toks.get(i + 2)) {
            let between = toks[i + 1].1;
            if depth == 0 && !calls.is_empty() && between.trim().is_empty() {
                out.push_str(&format!("{tex} {pname}_t, {smp} {pname}_s"));
                locals.insert(pname.to_string(), t.to_string());
                i += 3;
                last_ident = None;
                continue;
            }
        }
        let ty = locals.get(t).or_else(|| globals.get(t));
        match ty {
            Some(ty) => {
                let inside = calls.last().cloned().flatten();
                if inside
                    .as_deref()
                    .is_some_and(|f| TEXTURE_FUNCTIONS.contains(&f))
                {
                    let ty = ty.strip_suffix("Shadow").unwrap_or(ty);
                    out.push_str(&format!("{ty}({t}_t, {t}_s)"));
                } else {
                    out.push_str(&format!("{t}_t, {t}_s"));
                }
                last_ident = None;
            }
            None => {
                out.push_str(t);
                last_ident = Some(t);
            }
        }
        i += 1;
    }
    out
}

/// `sampler2D` → (`texture2D`, `sampler`), `sampler2DShadow` → (`texture2D`, `sampler`)…
fn split_sampler(ty: &str) -> Option<(String, &'static str)> {
    let (prefix, rest) = match ty.as_bytes().first()? {
        b'i' | b'u' => (&ty[..1], &ty[1..]),
        _ => ("", ty),
    };
    let dims = rest.strip_prefix("sampler")?;
    if dims.is_empty() {
        return None;
    }
    // Shadow samplers become plain ones: naga rejects a `texture2D` sampled with a depth
    // comparison (it wants a depth image type, which GLSL can't declare), so the spike
    // compares by hand in `aktis_shadow2D`.
    let dims = dims.strip_suffix("Shadow").unwrap_or(dims);
    Some((format!("{prefix}texture{dims}"), "sampler"))
}

/// Copies `src` into `out` up to the next whole-word `kw` at brace depth 0 and returns its
/// offset in `src`; `depth` carries the brace depth.
fn find_keyword(src: &str, kw: &str, depth: &mut i32, out: &mut String) -> Option<usize> {
    let b = src.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'{' => *depth += 1,
            b'}' => *depth -= 1,
            _ => {}
        }
        if *depth == 0
            && src[i..].starts_with(kw)
            && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_'))
            && b.get(i + kw.len())
                .is_none_or(|c| !(c.is_ascii_alphanumeric() || *c == b'_'))
        {
            out.push_str(&src[..i]);
            return Some(i);
        }
        i += 1;
    }
    None
}

// --- stages ------------------------------------------------------------------------------

/// How far one stage got in one mode.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Reached {
    Preprocess,
    Glslang,
    NagaParse,
    NagaValidate,
    Msl,
    Hlsl,
    Done,
}

struct Outcome {
    reached: Reached,
    error: String,
}

fn first_error(message: &str) -> String {
    message
        .lines()
        .find(|l| l.contains("error:") && !l.contains("compilation error"))
        .unwrap_or(message.lines().next().unwrap_or_default())
        .trim()
        .chars()
        .take(220)
        .collect()
}

/// glslang's error without the file/line prefix, for grouping ("'varying' : ...").
fn error_key(err: &str) -> String {
    let e = err.split(" error: ").nth(1).unwrap_or(err);
    let e = e.split(" in ").next().unwrap_or(e);
    // Drop numbers so the same message from different lines groups together.
    e.chars()
        .filter(|c| !c.is_ascii_digit())
        .take(120)
        .collect()
}

/// naga's validation report reduced to its `= …` notes on one line.
fn validation_summary(report: &str) -> String {
    let head = report.lines().next().unwrap_or_default().trim();
    let notes: Vec<&str> = report
        .lines()
        .filter_map(|l| l.trim().strip_prefix("= "))
        .collect();
    format!("{head} [{}]", notes.join("; "))
        .chars()
        .take(300)
        .collect()
}

fn naga_stages(spv: &[u8], stage: naga::ShaderStage) -> Outcome {
    let module = match naga::front::spv::parse_u8_slice(spv, &naga::front::spv::Options::default())
    {
        Ok(m) => m,
        Err(e) => {
            return Outcome {
                reached: Reached::NagaParse,
                error: format!("{e:?}").chars().take(220).collect(),
            };
        }
    };
    let info = match naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::default(),
    )
    .validate(&module)
    {
        Ok(i) => i,
        Err(e) => {
            return Outcome {
                reached: Reached::NagaValidate,
                error: validation_summary(&e.emit_to_string("")),
            };
        }
    };
    let ep = module
        .entry_points
        .iter()
        .find(|e| e.stage == stage)
        .map(|e| (stage, e.name.clone()));
    let msl = naga::back::msl::PipelineOptions {
        entry_point: ep.clone(),
        ..Default::default()
    };
    if let Err(e) =
        naga::back::msl::write_string(&module, &info, &naga::back::msl::Options::default(), &msl)
    {
        return Outcome {
            reached: Reached::Msl,
            error: format!("{e}").chars().take(220).collect(),
        };
    }
    let mut hlsl = String::new();
    let hlsl_opts = naga::back::hlsl::Options::default();
    let hlsl_pipe = naga::back::hlsl::PipelineOptions { entry_point: ep };
    if let Err(e) =
        naga::back::hlsl::Writer::new(&mut hlsl, &hlsl_opts, &hlsl_pipe).write(&module, &info, None)
    {
        return Outcome {
            reached: Reached::Hlsl,
            error: format!("{e}").chars().take(220).collect(),
        };
    }
    Outcome {
        reached: Reached::Done,
        error: String::new(),
    }
}

fn naga_stage(kind: ShaderKind) -> naga::ShaderStage {
    match kind {
        ShaderKind::Vertex => naga::ShaderStage::Vertex,
        ShaderKind::Fragment => naga::ShaderStage::Fragment,
        ShaderKind::Compute => naga::ShaderStage::Compute,
        _ => naga::ShaderStage::Vertex,
    }
}

fn compile(
    compiler: &Compiler,
    files: &BTreeMap<String, String>,
    name: &str,
    source: &str,
    kind: ShaderKind,
    env: TargetEnv,
) -> Outcome {
    let opts = options(files, env);
    match compiler.compile_into_spirv(source, kind, name, "main", Some(&opts)) {
        Ok(art) => {
            if kind == ShaderKind::Geometry {
                // naga has no geometry stage.
                return Outcome {
                    reached: Reached::NagaParse,
                    error: "naga has no geometry stage".into(),
                };
            }
            naga_stages(art.as_binary_u8(), naga_stage(kind))
        }
        Err(e) => Outcome {
            reached: Reached::Glslang,
            error: first_error(&e.to_string()),
        },
    }
}

#[test]
fn shader_pack_census() {
    let Ok(pack) = std::env::var("AKTIS_TEST_SHADERPACK") else {
        eprintln!("AKTIS_TEST_SHADERPACK not set; skipping");
        return;
    };
    let dump = std::env::var_os("AKTIS_TEST_SP_DUMP").map(PathBuf::from);
    let files = read_pack(Path::new(&pack));
    assert!(!files.is_empty(), "no files under shaders/ in {pack}");
    let compiler = Compiler::new().expect("shaderc compiler");

    let programs: Vec<(&String, ShaderKind)> = files
        .keys()
        .filter(|k| k.starts_with("world0/"))
        .filter_map(|k| kind_of(k).map(|kind| (k, kind)))
        .collect();

    let modes = ["raw-vk", "raw-glc", "v450", "patched"];
    let mut table: Vec<(String, Vec<Outcome>, PatchInfo)> = Vec::new();
    let mut patched_time = std::time::Duration::ZERO;
    for (name, kind) in &programs {
        let src = &files[*name];
        let raw_vk = compile(&compiler, &files, name, src, *kind, TargetEnv::Vulkan);
        let raw_glc = compile(&compiler, &files, name, src, *kind, TargetEnv::OpenGLCompat);

        let src = &v450(src);
        let ver = compile(&compiler, &files, name, src, *kind, TargetEnv::Vulkan);
        let opts = options(&files, TargetEnv::Vulkan);
        let start = std::time::Instant::now();
        let (patched, info) = match compiler.preprocess(src, name, "main", Some(&opts)) {
            Ok(pre) => {
                let pre = pre.as_text();
                let (patched_src, info) = spike_patch(&pre, *kind, &mut Layout::default());
                if let Some(dir) = &dump {
                    let base = dir.join(name.replace('/', "__"));
                    let base = |ext: &str| PathBuf::from(format!("{}.{ext}", base.display()));
                    std::fs::create_dir_all(dir).expect("dump dir");
                    std::fs::write(base("pre.glsl"), &pre).expect("dump");
                    std::fs::write(base("patched.glsl"), &patched_src).expect("dump");
                    let o = options(&files, TargetEnv::Vulkan);
                    if let Ok(asm) = compiler.compile_into_spirv_assembly(
                        &patched_src,
                        *kind,
                        name,
                        "main",
                        Some(&o),
                    ) {
                        std::fs::write(base("spvasm"), asm.as_text()).expect("dump");
                    }
                }
                (
                    compile(
                        &compiler,
                        &files,
                        name,
                        &patched_src,
                        *kind,
                        TargetEnv::Vulkan,
                    ),
                    info,
                )
            }
            Err(e) => (
                Outcome {
                    reached: Reached::Preprocess,
                    error: first_error(&e.to_string()),
                },
                PatchInfo::default(),
            ),
        };
        // Includes the dump writes when AKTIS_TEST_SP_DUMP is set.
        patched_time += start.elapsed();
        table.push(((*name).clone(), vec![raw_vk, raw_glc, ver, patched], info));
    }

    println!("\n# Census: {pack}\n");
    println!(
        "{} stages in world0; patched mode (preprocess, patch, glslang, naga, MSL, HLSL): {:.0} ms \
         in all\n",
        table.len(),
        patched_time.as_secs_f64() * 1000.0
    );
    println!("| Stage | {} | Patched: first error |", modes.join(" | "));
    println!("|---|---|---|---|---|---|");
    for (name, outcomes, _) in &table {
        let cells: Vec<String> = outcomes
            .iter()
            .map(|o| {
                if o.reached == Reached::Done {
                    "ok".into()
                } else {
                    format!("{:?}", o.reached)
                }
            })
            .collect();
        println!(
            "| {} | {} | {} |",
            name.trim_start_matches("world0/"),
            cells.join(" | "),
            outcomes[3].error.replace('|', "\\|")
        );
    }

    for (m, mode) in modes.iter().enumerate() {
        let mut reached: BTreeMap<String, usize> = BTreeMap::new();
        let mut errors: BTreeMap<String, usize> = BTreeMap::new();
        for (_, outcomes, _) in &table {
            *reached
                .entry(format!("{:?}", outcomes[m].reached))
                .or_default() += 1;
            if !outcomes[m].error.is_empty() {
                *errors.entry(error_key(&outcomes[m].error)).or_default() += 1;
            }
        }
        println!("\n## {mode}: stopped at {reached:?}");
        let mut errors: Vec<_> = errors.into_iter().collect();
        errors.sort_by_key(|e| std::cmp::Reverse(e.1));
        for (e, n) in errors.iter().take(15) {
            println!("- {n} × {e}");
        }
    }

    let mut unknown = BTreeSet::new();
    let (mut members, mut opaque, mut dropped) = (0, 0, 0);
    for (_, _, info) in &table {
        unknown.extend(info.unknown_builtins.iter().cloned());
        members += info.block_members;
        opaque += info.opaque;
        dropped += info.dropped_initialisers;
    }
    println!(
        "\nSpike patch: {members} block members, {opaque} opaque uniforms, {dropped} dropped \
         initialisers; gl_* left alone: {unknown:?}"
    );
}

/// Preprocess → spike patch → glslang → naga module (validated), or the first error.
fn patched_module(
    compiler: &Compiler,
    files: &BTreeMap<String, String>,
    name: &str,
    layout: &mut Layout,
) -> Result<naga::Module, String> {
    let kind = kind_of(name).ok_or("not a shader stage")?;
    let src = v450(files.get(name).ok_or("no such file")?);
    let opts = options(files, TargetEnv::Vulkan);
    let pre = compiler
        .preprocess(&src, name, "main", Some(&opts))
        .map_err(|e| first_error(&e.to_string()))?;
    let (patched, _) = spike_patch(&pre.as_text(), kind, layout);
    let spv = compiler
        .compile_into_spirv(&patched, kind, name, "main", Some(&opts))
        .map_err(|e| first_error(&e.to_string()))?;
    let module =
        naga::front::spv::parse_u8_slice(spv.as_binary_u8(), &naga::front::spv::Options::default())
            .map_err(|e| format!("{e:?}"))?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::default(),
    )
    .validate(&module)
    .map_err(|e| validation_summary(&e.emit_to_string("")))?;
    Ok(module)
}

/// Vertex format for a vertex-stage input of this naga type (32-bit float/int vectors).
fn vertex_format(module: &naga::Module, ty: naga::Handle<naga::Type>) -> wgpu::VertexFormat {
    use naga::{ScalarKind as K, TypeInner, VectorSize as V};
    let (kind, size) = match module.types[ty].inner {
        TypeInner::Scalar(s) => (s.kind, 1),
        TypeInner::Vector { size, scalar } => (
            scalar.kind,
            match size {
                V::Bi => 2,
                V::Tri => 3,
                V::Quad => 4,
            },
        ),
        ref other => panic!("unexpected vertex input type {other:?}"),
    };
    use wgpu::VertexFormat as F;
    match (kind, size) {
        (K::Float, 1) => F::Float32,
        (K::Float, 2) => F::Float32x2,
        (K::Float, 3) => F::Float32x3,
        (K::Float, 4) => F::Float32x4,
        (K::Sint, 1) => F::Sint32,
        (K::Sint, 2) => F::Sint32x2,
        (K::Sint, 4) => F::Sint32x4,
        (K::Uint, 1) => F::Uint32,
        other => panic!("unexpected vertex input {other:?}"),
    }
}

/// End to end on the real GPU: BSL's `gbuffers_terrain` (spike patch) becomes a wgpu render
/// pipeline with an automatic layout, under wgpu's *default* limits, so the backend (MSL on
/// Metal) compiles it. Skipped without a pack or without an adapter.
#[test]
fn terrain_pipeline_on_gpu() {
    let Ok(pack) = std::env::var("AKTIS_TEST_SHADERPACK") else {
        eprintln!("AKTIS_TEST_SHADERPACK not set; skipping");
        return;
    };
    let files = read_pack(Path::new(&pack));
    let compiler = Compiler::new().expect("shaderc compiler");
    // One layout for the program: patch the vertex stage, then the fragment stage (which
    // appends), then the vertex stage again so its block has every member.
    let mut layout = Layout::default();
    let (vsh, fsh) = ("world0/gbuffers_terrain.vsh", "world0/gbuffers_terrain.fsh");
    patched_module(&compiler, &files, vsh, &mut layout).expect("vsh");
    let fs = patched_module(&compiler, &files, fsh, &mut layout).expect("fsh");
    let vs = patched_module(&compiler, &files, vsh, &mut layout).expect("vsh");
    eprintln!(
        "program layout: {} block members, {} opaque uniforms",
        layout.members.len(),
        layout.opaque.len()
    );

    let instance = wgpu::Instance::default();
    let Ok(adapter) =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
    else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    eprintln!("adapter: {:?}", adapter.get_info().backend);
    let (device, _queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("aktis census device"),
        required_limits: wgpu::Limits::default(),
        ..Default::default()
    }))
    .expect("device");

    // Vertex inputs: one interleaved buffer with every input the vertex stage declares.
    let ep = &vs.entry_points[0];
    let mut attributes = Vec::new();
    let mut offset = 0;
    for arg in &ep.function.arguments {
        if let Some(naga::Binding::Location { location, .. }) = arg.binding {
            let format = vertex_format(&vs, arg.ty);
            attributes.push(wgpu::VertexAttribute {
                format,
                offset,
                shader_location: location,
            });
            offset += format.size();
        }
    }
    // Colour targets: one Rgba16Float per fragment output location.
    let fep = &fs.entry_points[0];
    let mut locations = Vec::new();
    if let Some(result) = &fep.function.result {
        match (&result.binding, &fs.types[result.ty].inner) {
            (Some(naga::Binding::Location { location, .. }), _) => locations.push(*location),
            (None, naga::TypeInner::Struct { members, .. }) => {
                for m in members {
                    if let Some(naga::Binding::Location { location, .. }) = m.binding {
                        locations.push(location);
                    }
                }
            }
            _ => {}
        }
    }
    let max = locations
        .iter()
        .copied()
        .max()
        .map_or(0, |m| m as usize + 1);
    let mut targets = vec![None; max];
    for l in &locations {
        targets[*l as usize] = Some(wgpu::ColorTargetState::from(
            wgpu::TextureFormat::Rgba16Float,
        ));
    }
    eprintln!(
        "vertex inputs: {}, fragment outputs: {locations:?}",
        attributes.len()
    );

    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let vs_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("gbuffers_terrain.vsh"),
        source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(vs)),
    });
    let fs_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("gbuffers_terrain.fsh"),
        source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(fs)),
    });
    let start = std::time::Instant::now();
    let _pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("gbuffers_terrain"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &vs_module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: offset,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &attributes,
            })],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &fs_module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            targets: &targets,
        }),
        multiview_mask: None,
        cache: None,
    });
    let error = pollster::block_on(scope.pop());
    eprintln!(
        "pipeline created in {:.1} ms",
        start.elapsed().as_secs_f64() * 1000.0
    );
    assert!(error.is_none(), "pipeline error: {error:?}");
}

/// What the loader makes of the pack (M5 task 2): dimensions, the overworld's programs
/// (enabled, fallbacks), options and the properties Aktis reads.
#[test]
fn pack_listing() {
    let Ok(path) = std::env::var("AKTIS_TEST_SHADERPACK") else {
        eprintln!("AKTIS_TEST_SHADERPACK not set; skipping");
        return;
    };
    let start = std::time::Instant::now();
    let pack = ShaderPack::open(Path::new(&path), &Environment::default()).expect("open pack");
    let elapsed = start.elapsed();
    println!(
        "\n# {}: {} files, opened in {:.1} ms",
        pack.name(),
        pack.files().count(),
        elapsed.as_secs_f64() * 1000.0
    );
    println!("dimensions: {:?}", pack.dimensions());

    let set = pack.programs("minecraft:overworld");
    println!(
        "\n## Programs in {}/ ({} found)",
        set.folder,
        set.programs.len()
    );
    println!("disabled at default options: {:?}", set.disabled);
    for (name, _) in aktis_sp::programs::PROGRAMS {
        let shown = match set.resolve(name) {
            Some(p) if p.name == *name => "itself".to_string(),
            Some(p) => format!("→ {}", p.name),
            None => "not drawn".to_string(),
        };
        println!("- {name}: {shown}");
    }
    for group in aktis_sp::programs::PASS_GROUPS {
        let passes: Vec<_> = set.passes(group).iter().map(|p| p.name.as_str()).collect();
        if !passes.is_empty() {
            println!("- {group} passes: {passes:?}");
        }
    }
    let other: Vec<_> = set
        .programs
        .values()
        .filter(|p| p.kind == aktis_sp::programs::ProgramKind::Other)
        .map(|p| p.name.as_str())
        .collect();
    println!("- unknown programs (ignored): {other:?}");

    let o = pack.options();
    println!(
        "\n## Options: {} on/off, {} values, {} ambiguous {:?}",
        o.booleans.len(),
        o.values.len(),
        o.ambiguous.len(),
        o.ambiguous
    );
    let on: Vec<_> = o
        .booleans
        .values()
        .filter(|b| b.default)
        .map(|b| b.name.as_str())
        .collect();
    println!("on by default: {on:?}");
    for name in ["shadowMapResolution", "shadowDistance", "sunPathRotation"] {
        if let Some(v) = o.values.get(name) {
            println!("{name} = {} (of {:?})", v.default, v.allowed);
        }
    }

    let p = pack.properties();
    println!(
        "\n## Properties: {} entries, {} custom uniforms/variables",
        p.entries.len(),
        p.custom_uniforms.len()
    );
    for prefix in ["texture.", "alphaTest.", "blend."] {
        let items: Vec<_> = p.with_prefix(prefix).collect();
        println!("{prefix}* = {items:?}");
    }
    let uniforms: Vec<_> = p
        .custom_uniforms
        .iter()
        .filter(|u| u.uniform)
        .map(|u| u.name.as_str())
        .collect();
    println!("custom uniforms: {uniforms:?}");

    assert!(
        set.resolve("gbuffers_terrain").is_some(),
        "terrain has a program"
    );
    assert!(set.get("final").is_some() || set.passes("composite").is_empty());
}
