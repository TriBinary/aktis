//! The patcher: preprocessed legacy (OpenGL compatibility) GLSL → Vulkan-style GLSL 4.50
//! that glslang compiles to SPIR-V and naga reads (ADR 0014).
//!
//! Per stage, in three steps:
//!
//! 1. [`prepare`]: identifier rewrites on the token stream (legacy functions and built-ins,
//!    `gl_FragData[k]`, `ftransform()`, `varying`/`attribute`, the `texture` sampler) and
//!    the lifted directives (`DRAWBUFFERS`, `RENDERTARGETS`, comment `const`s);
//! 2. the same function analyses the global declarations ([`StageInfo`]): uniforms,
//!    textures, varyings, attributes, outputs;
//! 3. [`emit`] writes the stage against the program's shared [`ProgramLayout`] (built by
//!    [`build_layout`] from every stage's info): one `std140` uniform block, split
//!    texture/sampler bindings, explicit locations, helper functions and, for vertex
//!    stages, the epilogue that converts GL clip space to wgpu's.
//!
//! The rules and why each exists are listed in `docs/subsystems/shader-packs.md` →
//! "Patcher".

use std::collections::{BTreeMap, BTreeSet};

use super::directives;
use super::lex::{Tok, join, tokenize};
use crate::programs::Stage;

/// A loose (non-opaque) uniform, a pack-declared one or a legacy built-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UniformSlot {
    /// Name the engine fills it by: as declared by the pack (`viewWidth`), or the GL
    /// built-in (`gl_ModelViewMatrix`, `gl_Fog.color`).
    pub name: String,
    /// Member name in the patched block.
    pub member: String,
    /// GLSL type (`float`, `mat4`, `int` for `bool` uniforms, …).
    pub ty: String,
    /// Array length expression, if an array.
    pub array: Option<String>,
    /// `bool` uniform stored as `int` (non-zero = true).
    pub is_bool: bool,
    /// Initialiser the pack wrote (`uniform float x = 1.0;`), dropped from the shader.
    pub default: Option<String>,
    /// Byte offset in the block (filled after compiling, from naga).
    pub offset: u32,
    /// Byte size in the block (filled after compiling).
    pub size: u32,
}

/// A texture (with its own sampler) or a storage image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextureSlot {
    /// Name in the pack (`colortex0`, `gtexture`, `shadowtex0`, `noisetex`).
    pub name: String,
    /// Declared GLSL type (`sampler2D`, `sampler2DShadow`, `usampler3D`, `image2D`).
    pub ty: String,
    /// Binding of the texture (group 0).
    pub texture_binding: u32,
    /// Binding of its sampler: `None` for images and for textures no stage samples
    /// through a sampler (only `texelFetch`/`textureSize`). After
    /// [`CompiledProgram::share_samplers`](super::CompiledProgram::share_samplers) several
    /// textures can name the same sampler binding.
    pub sampler_binding: Option<u32>,
}

impl TextureSlot {
    /// A storage image (`image2D`, `uimage3D`, …) rather than a sampled texture.
    pub fn is_image(&self) -> bool {
        sampler_parts(&self.ty).is_none()
    }
}

/// A vertex shader input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VertexInput {
    /// Name as the pack sees it (`gl_Vertex`, `mc_Entity`, `vaPosition`).
    pub name: String,
    /// Shader location.
    pub location: u32,
    /// GLSL type.
    pub ty: String,
}

/// The resources and interface of one program, shared by its stages.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProgramLayout {
    /// Members of the uniform block (group 0, binding 0), in block order.
    pub uniforms: Vec<UniformSlot>,
    /// Size of the uniform block in bytes (filled after compiling; 0 without uniforms).
    pub uniform_block_size: u32,
    /// Textures and images some stage uses, bindings from 1 (declared ones no stage uses
    /// are dropped after compiling and listed in `unused_textures`).
    pub textures: Vec<TextureSlot>,
    /// Textures and images declared but used by no stage (dropped from `textures`).
    pub unused_textures: Vec<String>,
    /// Vertex inputs.
    pub vertex_inputs: Vec<VertexInput>,
    /// Varying name → location (vertex outputs = fragment inputs).
    pub varyings: Vec<(String, u32)>,
    /// Fragment output locations written by the fragment stage.
    pub fragment_outputs: Vec<u32>,
    /// Fragment inputs no vertex output feeds (M24 task 1): declared as private globals,
    /// which stay zero, since wgpu refuses a pipeline whose fragment reads an input the
    /// vertex stage doesn't write.
    pub unfed_varyings: BTreeSet<String>,
}

impl ProgramLayout {
    fn varying_location(&self, name: &str) -> Option<u32> {
        self.varyings
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, l)| *l)
    }

    fn texture(&self, name: &str) -> Option<&TextureSlot> {
        self.textures.iter().find(|t| t.name == name)
    }
}

/// A user varying, attribute or fragment output declared by the pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceVar {
    /// Name.
    pub name: String,
    /// GLSL type.
    pub ty: String,
    /// Array length, if a literal array.
    pub array: Option<u32>,
    /// Explicit location the pack gave (fragment outputs).
    pub location: Option<u32>,
}

/// A struct member: (type, name, array size).
pub type StructMember = (String, String, Option<u32>);

/// Struct types by name.
pub type Structs = BTreeMap<String, Vec<StructMember>>;

/// What one stage declares and uses.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StageInfo {
    /// Pack uniforms (non-opaque) in declaration order.
    pub uniforms: Vec<UniformSlot>,
    /// Pack textures and images in declaration order.
    pub textures: Vec<(String, String)>,
    /// Vertex: attributes; fragment: inputs (varyings).
    pub inputs: Vec<InterfaceVar>,
    /// Vertex: outputs (varyings); fragment: user outputs.
    pub outputs: Vec<InterfaceVar>,
    /// Legacy built-ins used (`gl_*` names from [`BUILTINS`], plus `gl_TexCoord[k]` as
    /// `aktis_TexCoord_k` and `gl_Fog.x`).
    pub builtins: BTreeSet<String>,
    /// `gl_FragData[k]` / `gl_FragColor` indices written.
    pub frag_data: BTreeSet<u32>,
    /// Shadow helpers needed (`aktis_shadow2D`, …).
    pub helpers: BTreeSet<&'static str>,
    /// Draw buffers from the last active `DRAWBUFFERS` / `RENDERTARGETS`.
    pub draw_buffers: Option<Vec<u32>>,
    /// `const` declarations (code and directive comments), in order: (name, value text).
    pub consts: Vec<(String, String)>,
    /// Every name declared at global scope (any qualifier).
    pub globals: BTreeSet<String>,
    /// Iris core attributes the stage uses without declaring them (declared by the
    /// prelude, as Iris does).
    pub implicit_inputs: Vec<String>,
    /// Struct types declared at global scope: name → members (type, name, array size), so
    /// struct varyings can be split into one varying per member (M24 task 1).
    pub structs: Structs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Builtin {
    /// Vertex input at a fixed location.
    Input(u32, &'static str),
    /// Uniform block member.
    Uniform(&'static str),
    /// Varying (vertex output / fragment input).
    Varying(&'static str),
}

/// Legacy built-ins: (GL name, patched name, kind). `gl_Color` in a fragment stage is the
/// `gl_FrontColor` varying (handled in [`prepare`]).
const BUILTINS: &[(&str, &str, Builtin)] = &[
    ("gl_Vertex", "aktis_Vertex", Builtin::Input(0, "vec4")),
    ("gl_Color", "aktis_Color", Builtin::Input(1, "vec4")),
    (
        "gl_MultiTexCoord0",
        "aktis_MultiTexCoord0",
        Builtin::Input(2, "vec4"),
    ),
    (
        "gl_MultiTexCoord1",
        "aktis_MultiTexCoord1",
        Builtin::Input(3, "vec4"),
    ),
    // Iris gives the lightmap to both; one input serves both names.
    (
        "gl_MultiTexCoord2",
        "aktis_MultiTexCoord1",
        Builtin::Input(3, "vec4"),
    ),
    ("gl_Normal", "aktis_Normal", Builtin::Input(4, "vec3")),
    (
        "gl_ModelViewMatrix",
        "aktis_ModelViewMatrix",
        Builtin::Uniform("mat4"),
    ),
    (
        "gl_ModelViewMatrixInverse",
        "aktis_ModelViewMatrixInverse",
        Builtin::Uniform("mat4"),
    ),
    (
        "gl_ProjectionMatrix",
        "aktis_ProjectionMatrix",
        Builtin::Uniform("mat4"),
    ),
    (
        "gl_ProjectionMatrixInverse",
        "aktis_ProjectionMatrixInverse",
        Builtin::Uniform("mat4"),
    ),
    (
        "gl_ModelViewProjectionMatrix",
        "aktis_ModelViewProjectionMatrix",
        Builtin::Uniform("mat4"),
    ),
    (
        "gl_NormalMatrix",
        "aktis_NormalMatrix",
        Builtin::Uniform("mat3"),
    ),
    (
        "gl_TextureMatrix",
        "aktis_TextureMatrix",
        Builtin::Uniform("mat4[8]"),
    ),
    // Pack vertices are relative to the mesh origin; `gl_Vertex` adds this to make them
    // camera-relative as in Iris (it's also Iris's own core-profile uniform).
    ("chunkOffset", "chunkOffset", Builtin::Uniform("vec3")),
    (
        "gl_FrontColor",
        "aktis_FrontColor",
        Builtin::Varying("vec4"),
    ),
    (
        "gl_FogFragCoord",
        "aktis_FogFragCoord",
        Builtin::Varying("float"),
    ),
    // The clip box (M18 task 3, [`ClipInject`]): its camera-relative kept space (min.w = 1
    // when on) and the surface's camera-relative position moved into its block.
    (CLIP_MIN, CLIP_MIN, Builtin::Uniform("vec4")),
    (CLIP_MAX, CLIP_MAX, Builtin::Uniform("vec4")),
    (CLIP_POS, CLIP_POS, Builtin::Varying("vec3")),
    // The detail-area hole of `dh_shadow` (M19 task 4, [`ClipInject::hole`]).
    (HOLE_MIN, HOLE_MIN, Builtin::Uniform("vec4")),
    (HOLE_MAX, HOLE_MAX, Builtin::Uniform("vec4")),
];

/// Uniform: the clip box's kept space, camera-relative lowest block faces (xyz), w = 1
/// when the box is on (M18 task 3). The engine fills it every frame.
pub const CLIP_MIN: &str = "aktis_ClipMin";
/// Uniform: the clip box's kept space, camera-relative highest block faces (xyz).
pub const CLIP_MAX: &str = "aktis_ClipMax";
/// Uniform: the detail area's camera-relative lowest block faces (xz; w = 1 when the hole
/// is on), whose columns `dh_shadow` leaves out (M19 task 4). The engine fills it every frame.
pub const HOLE_MIN: &str = "aktis_HoleMin";
/// Uniform: the detail area's camera-relative highest block faces (xz).
pub const HOLE_MAX: &str = "aktis_HoleMax";
/// Varying: the vertex's camera-relative position moved 1/256 block against its normal.
const CLIP_POS: &str = "aktis_ClipPos";

/// The clip-box test added to a program (M18 task 3, ADR 0039): the vertex stage writes
/// `aktis_ClipPos` from the raw position and normal inputs, the fragment stage discards outside
/// [`CLIP_MIN`]..[`CLIP_MAX`] before running the pack's `main`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipInject {
    /// The vertex position relative to the mesh origin, as a `vec3` expression.
    pub position: String,
    /// The vertex normal, as a `vec3` expression.
    pub normal: String,
    /// Also discard inside the columns [`HOLE_MIN`]..[`HOLE_MAX`] (M19 task 4: far terrain
    /// in the shadow pass leaves the detail area to the detail terrain).
    pub hole: bool,
}

impl ClipInject {
    /// Marks what the test needs as used in `vertex` and `fragment` (so the layout gives
    /// them inputs, uniforms and a varying) and says which inputs it reads: the pack's own
    /// `vaPosition` / `vaNormal` when it declares them, else the legacy inputs.
    pub fn add_to(vertex: &mut StageInfo, fragment: &mut StageInfo, hole: bool) -> Self {
        let declared = |n: &str| vertex.inputs.iter().any(|i| i.name == n);
        let position = if declared("vaPosition") {
            "vaPosition.xyz".to_string()
        } else {
            vertex.builtins.insert("gl_Vertex".into());
            "aktis_Vertex.xyz".to_string()
        };
        let normal = if declared("vaNormal") {
            "vaNormal".to_string()
        } else {
            vertex.builtins.insert("gl_Normal".into());
            "aktis_Normal".to_string()
        };
        for name in ["chunkOffset", CLIP_POS] {
            vertex.builtins.insert(name.into());
        }
        for name in [CLIP_MIN, CLIP_MAX, CLIP_POS] {
            fragment.builtins.insert(name.into());
        }
        if hole {
            for name in [HOLE_MIN, HOLE_MAX] {
                fragment.builtins.insert(name.into());
            }
        }
        Self {
            position,
            normal,
            hole,
        }
    }

    /// The location its varying got in `layout`, if any.
    pub fn varying_location(layout: &ProgramLayout) -> Option<u32> {
        layout.varying_location(CLIP_POS)
    }
}

/// `gl_Fog` members: (member, type).
const FOG_MEMBERS: &[(&str, &str)] = &[
    ("color", "vec4"),
    ("density", "float"),
    ("start", "float"),
    ("end", "float"),
    ("scale", "float"),
];

/// Vertex attributes with a fixed location (the engine feeds them by meaning):
/// Iris core names share the slot of the legacy input with the same meaning.
const KNOWN_ATTRIBUTES: &[(&str, u32)] = &[
    ("vaPosition", 0),
    ("vaColor", 1),
    ("vaUV0", 2),
    ("vaUV2", 3),
    ("vaNormal", 4),
    ("vaUV1", 5),
    ("mc_Entity", 6),
    ("mc_midTexCoord", 7),
    ("at_tangent", 8),
    ("at_midBlock", 9),
    ("at_velocity", 10),
    // Distant Horizons' `dhMaterialId` (M8 task 8): the far vertices' material + 1, as
    // `Unorm16` at vaUV1's location (no pack vertex fills it otherwise).
    (DH_MATERIAL_INPUT, 5),
];

/// The input that carries `dhMaterialId` (declared when a vertex stage uses the name).
pub const DH_MATERIAL_INPUT: &str = "aktis_DhMaterial";

/// The value of a vertex input that the pack vertex buffer stores packed
/// ([`crate::geometry::PackVertex`]), as an expression over `aktis_raw_<name>` of GLSL
/// type `ty`; `None` for inputs read as they are. `mc_Entity` is a `Unorm16x2` holding
/// value + 1, `at_midBlock` a `Snorm8x4` of whole numbers: both decode to exact integers.
pub fn packed_input(name: &str, ty: &str) -> Option<String> {
    let raw = format!("aktis_raw_{name}");
    match (name, ty) {
        ("mc_Entity", "float" | "vec2") => Some(format!("(round({raw} * 65535.0) - 1.0)")),
        ("mc_Entity", "vec3") => Some(format!("vec3(round({raw}.xy * 65535.0) - 1.0, {raw}.z)")),
        ("mc_Entity", "vec4") => Some(format!("vec4(round({raw}.xy * 65535.0) - 1.0, {raw}.zw)")),
        ("at_midBlock", "float" | "vec2" | "vec3" | "vec4") => {
            Some(format!("round({raw} * 127.0)"))
        }
        _ => None,
    }
}

/// Iris's core-profile uniforms, declared by the patcher when a stage uses one without
/// declaring it (Iris declares them for packs; Complementary's `gbuffers_line` relies on
/// it): (name, type).
const IRIS_CORE_UNIFORMS: &[(&str, &str)] = &[
    ("modelViewMatrix", "mat4"),
    ("modelViewMatrixInverse", "mat4"),
    ("projectionMatrix", "mat4"),
    ("projectionMatrixInverse", "mat4"),
    ("normalMatrix", "mat3"),
    ("textureMatrix", "mat4"),
    ("chunkOffset", "vec3"),
    // Iris's chunk fade-in (`IRIS_FEATURE_FADE_VARIABLE`, M24 task 2); always 1 in Aktis.
    ("mc_chunkFade", "float"),
];

/// Iris's core-profile vertex attributes, declared the same way: (name, type).
const IRIS_CORE_ATTRIBUTES: &[(&str, &str)] = &[
    ("vaPosition", "vec3"),
    ("vaColor", "vec4"),
    ("vaUV0", "vec2"),
    ("vaUV1", "ivec2"),
    ("vaUV2", "ivec2"),
    ("vaNormal", "vec3"),
];

/// First location for attributes Aktis doesn't know (wgpu allows locations 0–15).
const FIRST_FREE_ATTRIBUTE: u32 = 11;

/// Legacy texture functions → core names.
const TEXTURE_RENAMES: &[(&str, &str)] = &[
    ("texture1D", "texture"),
    ("texture2D", "texture"),
    ("texture3D", "texture"),
    ("textureCube", "texture"),
    ("texture1DLod", "textureLod"),
    ("texture2DLod", "textureLod"),
    ("texture3DLod", "textureLod"),
    ("textureCubeLod", "textureLod"),
    ("texture2DLodEXT", "textureLod"),
    ("texture2DGrad", "textureGrad"),
    ("texture2DGradARB", "textureGrad"),
    ("texture2DGradEXT", "textureGrad"),
    ("texture3DGrad", "textureGrad"),
    ("texture3DGradARB", "textureGrad"),
    ("texture2DProj", "textureProj"),
    ("texture2DProjLod", "textureProjLod"),
    ("texelFetch2D", "texelFetch"),
    ("texelFetch3D", "texelFetch"),
    ("textureSize2D", "textureSize"),
    ("shadow2D", "aktis_shadow2D"),
    ("shadow2DLod", "aktis_shadow2DLod"),
];

/// Built-in functions replaced by helpers (naga's SPIR-V reader can't type the struct
/// results glslang emits for `modf` and `frexp` with an `out` parameter).
const FUNCTION_RENAMES: &[(&str, &str)] = &[("modf", "aktis_modf"), ("frexp", "aktis_frexp")];

/// GL built-in variables with another name in Vulkan GLSL (Aktis draws without a base
/// vertex or instance, so the values agree).
const VULKAN_RENAMES: &[(&str, &str)] = &[
    ("gl_VertexID", "gl_VertexIndex"),
    ("gl_InstanceID", "gl_InstanceIndex"),
];

/// GLSL functions that take a combined sampler (the pair is rebuilt as their argument).
const TEXTURE_FUNCTIONS: &[&str] = &[
    "texture",
    "textureLod",
    "textureGrad",
    "textureProj",
    "textureProjLod",
    "textureProjGrad",
    "textureOffset",
    "textureLodOffset",
    "textureGradOffset",
    "textureProjOffset",
    "texelFetch",
    "texelFetchOffset",
    "textureSize",
    "textureGather",
    "textureGatherOffset",
    "textureQueryLod",
    "textureQueryLevels",
];

/// The helper every shadow compare calls ([`HELPERS`]).
const SHADOW_COMPARE: &str = "aktis_shadow_cmp";

/// The specialization constant (`constant_id`) that turns on the 2×2 filter in shadow
/// compares: 1 when the pack sets `shadowHardwareFiltering` (ADR 0017). It is a naga
/// override with this id; the runner sets it when it makes the pipeline.
pub const SHADOW_FILTER_CONSTANT: u16 = 0;

/// Helper functions, added to a stage that calls them: (name, source). Shadow comparisons
/// are done by hand (naga rejects depth compares on `texture2D`; ADR 0014 and 0017;
/// `aktis_shadow2D` keeps the legacy `vec4` result); `modf` and `frexp` are rebuilt from
/// simpler functions (see [`FUNCTION_RENAMES`]).
const HELPERS: &[(&str, &str)] = &[
    (
        "aktis_modf",
        "float aktis_modf(float x, out float i) { i = trunc(x); return x - i; } \
         vec2 aktis_modf(vec2 x, out vec2 i) { i = trunc(x); return x - i; } \
         vec3 aktis_modf(vec3 x, out vec3 i) { i = trunc(x); return x - i; } \
         vec4 aktis_modf(vec4 x, out vec4 i) { i = trunc(x); return x - i; }",
    ),
    (
        "aktis_frexp",
        "float aktis_frexp(float x, out int e) { \
             if (x == 0.0 || isinf(x) || isnan(x)) { e = 0; return x; } \
             e = int(floor(log2(abs(x)))) + 1; float m = x * exp2(float(-e)); \
             if (abs(m) >= 1.0) { m *= 0.5; e += 1; } else if (abs(m) < 0.5) { m *= 2.0; e -= 1; } \
             return m; } \
         vec2 aktis_frexp(vec2 x, out ivec2 e) { int a, b; vec2 m = vec2(aktis_frexp(x.x, a), aktis_frexp(x.y, b)); e = ivec2(a, b); return m; } \
         vec3 aktis_frexp(vec3 x, out ivec3 e) { int a, b, c; vec3 m = vec3(aktis_frexp(x.x, a), aktis_frexp(x.y, b), aktis_frexp(x.z, c)); e = ivec3(a, b, c); return m; } \
         vec4 aktis_frexp(vec4 x, out ivec4 e) { int a, b, c, d; vec4 m = vec4(aktis_frexp(x.x, a), aktis_frexp(x.y, b), aktis_frexp(x.z, c), aktis_frexp(x.w, d)); e = ivec4(a, b, c, d); return m; }",
    ),
    // Every shadow compare goes through `aktis_shadow_cmp` (ADR 0017): one texel, or GL's
    // 2×2 linear filter of four compares when the pack turns hardware filtering on (the
    // `aktis_shadow_filter` specialization constant, set when the pipeline is made).
    (
        "aktis_shadow_cmp",
        "layout(constant_id = 0) const bool aktis_shadow_filter = false; \
         float aktis_shadow_cmp(texture2D t, sampler s, vec3 c) { \
             ivec2 size = textureSize(sampler2D(t, s), 0); ivec2 hi = size - 1; \
             if (aktis_shadow_filter) { \
                 vec2 p = c.xy * vec2(size) - 0.5; vec2 f = fract(p); ivec2 i = ivec2(floor(p)); \
                 float a = float(c.z <= texelFetch(sampler2D(t, s), clamp(i, ivec2(0), hi), 0).r); \
                 float b = float(c.z <= texelFetch(sampler2D(t, s), clamp(i + ivec2(1, 0), ivec2(0), hi), 0).r); \
                 float d = float(c.z <= texelFetch(sampler2D(t, s), clamp(i + ivec2(0, 1), ivec2(0), hi), 0).r); \
                 float e = float(c.z <= texelFetch(sampler2D(t, s), clamp(i + ivec2(1, 1), ivec2(0), hi), 0).r); \
                 return mix(mix(a, b, f.x), mix(d, e, f.x), f.y); } \
             ivec2 i = clamp(ivec2(floor(c.xy * vec2(size))), ivec2(0), hi); \
             return float(c.z <= texelFetch(sampler2D(t, s), i, 0).r); }",
    ),
    (
        "aktis_shadow2D",
        "vec4 aktis_shadow2D(texture2D t, sampler s, vec3 c) { return vec4(aktis_shadow_cmp(t, s, c)); }",
    ),
    (
        "aktis_shadow2DLod",
        "vec4 aktis_shadow2DLod(texture2D t, sampler s, vec3 c, float l) { return vec4(aktis_shadow_cmp(t, s, c)); }",
    ),
    (
        "aktis_shadow_texture",
        "float aktis_shadow_texture(texture2D t, sampler s, vec3 c) { return aktis_shadow_cmp(t, s, c); }",
    ),
    (
        "aktis_shadow_textureLod",
        "float aktis_shadow_textureLod(texture2D t, sampler s, vec3 c, float l) { return aktis_shadow_cmp(t, s, c); }",
    ),
];

/// Storage qualifiers and other words that can come before a declaration's type.
const QUALIFIERS: &[&str] = &[
    "uniform",
    "in",
    "out",
    "inout",
    "varying",
    "attribute",
    "const",
    "flat",
    "smooth",
    "noperspective",
    "centroid",
    "invariant",
    "highp",
    "mediump",
    "lowp",
    "precise",
    "sample",
    "patch",
    "coherent",
    "volatile",
    "restrict",
    "readonly",
    "writeonly",
    "buffer",
    "shared",
];

/// (texture type, constructor type) for a combined sampler type, `None` for other types.
/// Shadow samplers become plain ones (manual compare).
fn sampler_parts(ty: &str) -> Option<(String, String)> {
    let (prefix, rest) = match ty.as_bytes().first()? {
        b'i' | b'u' => (&ty[..1], &ty[1..]),
        _ => ("", ty),
    };
    let dims = rest.strip_prefix("sampler")?;
    if dims.is_empty() {
        return None;
    }
    let dims = dims.strip_suffix("Shadow").unwrap_or(dims);
    Some((
        format!("{prefix}texture{dims}"),
        format!("{prefix}sampler{dims}"),
    ))
}

/// GLSL image format qualifiers.
const IMAGE_FORMATS: &[&str] = &[
    "rgba32f",
    "rgba16f",
    "rg32f",
    "rg16f",
    "r11f_g11f_b10f",
    "r32f",
    "r16f",
    "rgba16",
    "rgb10_a2",
    "rgba8",
    "rg16",
    "rg8",
    "r16",
    "r8",
    "rgba16_snorm",
    "rgba8_snorm",
    "rg16_snorm",
    "rg8_snorm",
    "r16_snorm",
    "r8_snorm",
    "rgba32i",
    "rgba16i",
    "rgba8i",
    "rg32i",
    "rg16i",
    "rg8i",
    "r32i",
    "r16i",
    "r8i",
    "rgba32ui",
    "rgba16ui",
    "rgb10_a2ui",
    "rgba8ui",
    "rg32ui",
    "rg16ui",
    "rg8ui",
    "r32ui",
    "r16ui",
    "r8ui",
];

/// Whether a `layout(…)` list names an image format.
fn has_image_format(layout: &str) -> bool {
    layout
        .split(',')
        .any(|q| IMAGE_FORMATS.contains(&q.trim().to_ascii_lowercase().as_str()))
}

/// A format for an image declared without one: `rgba32f`, `rgba32ui` or `rgba32i`.
fn default_image_format(ty: &str) -> &'static str {
    match ty.as_bytes().first() {
        Some(b'u') => "rgba32ui",
        Some(b'i') if !ty.starts_with("image") => "rgba32i",
        _ => "rgba32f",
    }
}

fn is_shadow(ty: &str) -> bool {
    ty.ends_with("Shadow")
}

fn is_opaque(ty: &str) -> bool {
    sampler_parts(ty).is_some() || ty.contains("image") || ty == "atomic_uint"
}

/// Index of the next non-space token at or after `i`.
fn next_solid(toks: &[Tok<'_>], mut i: usize) -> Option<usize> {
    while i < toks.len() {
        if !toks[i].is_space() {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Step 1 and 2: renames and analysis. Returns the renamed source and what it declares.
pub fn prepare(pre: &str, stage: Stage) -> Result<(String, StageInfo), String> {
    let vertex = stage == Stage::Vertex;
    let fragment = stage == Stage::Fragment;
    let toks = tokenize(pre);
    let mut info = StageInfo::default();

    // Does the pack call a sampler `texture` (legacy GLSL)? Then it becomes `gtexture`.
    let rename_texture = toks.iter().enumerate().any(|(i, t)| {
        t.is_ident("texture")
            && toks[..i]
                .iter()
                .rev()
                .find(|t| !t.is_space())
                .is_some_and(|p| matches!(p, Tok::Ident(s) if sampler_parts(s).is_some()))
    });

    let mut out = String::with_capacity(pre.len() + 1024);
    let mut i = 0;
    while i < toks.len() {
        let t = toks[i];
        match t {
            Tok::Directive(d) => {
                if let Some(text) = directives::decode(d) {
                    apply_directive(&text, &mut info)?;
                } else if d.contains("#line") || d.contains("#pragma") {
                    out.push_str(d);
                }
                // #version / #extension are dropped (the prelude writes its own).
                i += 1;
                continue;
            }
            Tok::Ident(name) => {
                // gl_FragData[k], gl_TexCoord[k]
                if name == "gl_FragData" || name == "gl_TexCoord" {
                    let (k, next) = literal_index(&toks, i + 1)
                        .ok_or_else(|| format!("{name} needs a constant index"))?;
                    if name == "gl_FragData" {
                        if !fragment {
                            return Err("gl_FragData outside a fragment stage".into());
                        }
                        info.frag_data.insert(k);
                        out.push_str(&format!("aktis_FragData_{k}"));
                    } else {
                        info.builtins.insert(format!("aktis_TexCoord_{k}"));
                        out.push_str(&format!("aktis_TexCoord_{k}"));
                    }
                    i = next;
                    continue;
                }
                // gl_Fog.member
                if name == "gl_Fog" {
                    let dot = next_solid(&toks, i + 1);
                    let member = dot.and_then(|d| {
                        toks[d]
                            .is_punct(".")
                            .then(|| next_solid(&toks, d + 1))
                            .flatten()
                    });
                    let Some(m) = member else {
                        return Err("gl_Fog without a member".into());
                    };
                    let Tok::Ident(field) = toks[m] else {
                        return Err("gl_Fog without a member".into());
                    };
                    if !FOG_MEMBERS.iter().any(|(f, _)| *f == field) {
                        return Err(format!("unknown gl_Fog member {field}"));
                    }
                    info.builtins.insert(format!("gl_Fog.{field}"));
                    out.push_str(&format!("aktis_Fog_{field}"));
                    i = m + 1;
                    continue;
                }
                // ftransform()
                if name == "ftransform" {
                    let open = next_solid(&toks, i + 1).filter(|&o| toks[o].is_punct("("));
                    let close = open
                        .and_then(|o| next_solid(&toks, o + 1))
                        .filter(|&c| toks[c].is_punct(")"));
                    if let Some(c) = close {
                        info.builtins.insert("gl_ModelViewProjectionMatrix".into());
                        info.builtins.insert("gl_Vertex".into());
                        info.builtins.insert("chunkOffset".into());
                        out.push_str(
                            "(aktis_ModelViewProjectionMatrix * (aktis_Vertex + vec4(chunkOffset, 0.0)))",
                        );
                        i = c + 1;
                        continue;
                    }
                }
                let renamed = match name {
                    "texture" if rename_texture => "gtexture",
                    "varying" if vertex => "out",
                    "varying" => "in",
                    "attribute" => "in",
                    "main" if vertex || fragment => "aktis_main",
                    "gl_Vertex" => {
                        info.builtins.insert("gl_Vertex".into());
                        info.builtins.insert("chunkOffset".into());
                        "(aktis_Vertex + vec4(chunkOffset, 0.0))"
                    }
                    "gl_FragColor" => {
                        info.frag_data.insert(0);
                        "aktis_FragData_0"
                    }
                    "gl_Color" if !vertex => {
                        info.builtins.insert("gl_FrontColor".into());
                        "aktis_FrontColor"
                    }
                    _ => {
                        if let Some((_, to)) = TEXTURE_RENAMES
                            .iter()
                            .chain(FUNCTION_RENAMES)
                            .chain(VULKAN_RENAMES)
                            .find(|(f, _)| *f == name)
                        {
                            to
                        } else if let Some((gl, to, _)) =
                            BUILTINS.iter().find(|(gl, _, _)| *gl == name)
                        {
                            info.builtins.insert((*gl).to_string());
                            to
                        } else {
                            name
                        }
                    }
                };
                out.push_str(renamed);
            }
            other => out.push_str(other.text()),
        }
        i += 1;
    }

    analyse(&out, stage, &mut info)?;
    declare_iris_core_names(&out, stage, &mut info);
    Ok((out, info))
}

/// Iris core uniforms and attributes used but not declared get a declaration.
fn declare_iris_core_names(src: &str, stage: Stage, info: &mut StageInfo) {
    let toks = tokenize(src);
    let mut used = BTreeSet::new();
    let mut prev: Option<Tok<'_>> = None;
    for t in toks {
        if let Tok::Ident(name) = t
            && !matches!(prev, Some(Tok::Punct(".")))
        {
            used.insert(name);
        }
        if !t.is_space() {
            prev = Some(t);
        }
    }
    let wanted = |name: &str| used.contains(name) && !info.globals.contains(name);
    for (name, ty) in IRIS_CORE_UNIFORMS {
        if wanted(name) {
            info.uniforms.push(UniformSlot {
                name: (*name).into(),
                member: (*name).into(),
                ty: (*ty).into(),
                array: None,
                is_bool: false,
                default: None,
                offset: 0,
                size: 0,
            });
        }
    }
    if stage == Stage::Vertex {
        // Iris declares `dhMaterialId` for Distant Horizons programs; Aktis decodes it from
        // its own input (a define in the prelude, see `emit`).
        if wanted("dhMaterialId") && !info.inputs.iter().any(|v| v.name == DH_MATERIAL_INPUT) {
            info.inputs.push(InterfaceVar {
                name: DH_MATERIAL_INPUT.into(),
                ty: "float".into(),
                array: None,
                location: None,
            });
            info.implicit_inputs.push(DH_MATERIAL_INPUT.into());
        }
        for (name, ty) in IRIS_CORE_ATTRIBUTES {
            if wanted(name) {
                info.inputs.push(InterfaceVar {
                    name: (*name).into(),
                    ty: (*ty).into(),
                    array: None,
                    location: None,
                });
                info.implicit_inputs.push((*name).into());
            }
        }
    }
}

/// `[ k ]` with a literal k after `i`: (k, index after `]`).
fn literal_index(toks: &[Tok<'_>], i: usize) -> Option<(u32, usize)> {
    let open = next_solid(toks, i).filter(|&o| toks[o].is_punct("["))?;
    let num = next_solid(toks, open + 1)?;
    let Tok::Number(n) = toks[num] else {
        return None;
    };
    let k = n.trim_end_matches(['u', 'U']).parse().ok()?;
    let close = next_solid(toks, num + 1).filter(|&c| toks[c].is_punct("]"))?;
    Some((k, close + 1))
}

fn apply_directive(text: &str, info: &mut StageInfo) -> Result<(), String> {
    if let Some(v) = text.strip_prefix("DRAWBUFFERS:") {
        let mut buffers = Vec::new();
        for c in v.chars() {
            match c.to_digit(10) {
                Some(d) => buffers.push(d),
                None => {
                    log::warn!(
                        "DRAWBUFFERS:{v}: '{c}' is not a buffer index; ignoring the directive"
                    );
                    return Ok(());
                }
            }
        }
        info.draw_buffers = Some(buffers);
    } else if let Some(v) = text.strip_prefix("RENDERTARGETS:") {
        let buffers: Result<Vec<u32>, _> = v
            .split(',')
            .filter(|s| !s.is_empty())
            .map(str::parse)
            .collect();
        match buffers {
            Ok(b) => info.draw_buffers = Some(b),
            Err(_) => log::warn!("RENDERTARGETS:{v} isn't a list of numbers; ignoring it"),
        }
    } else if let Some(decl) = text.strip_prefix("const ")
        && let Some((lhs, value)) = decl.split_once('=')
        && let Some(name) = lhs.split_whitespace().nth(1)
    {
        info.consts
            .push((name.to_string(), value.trim().to_string()));
    }
    Ok(())
}

/// A global statement: token range and, for functions, where the body starts.
struct Statement {
    start: usize,
    end: usize,
    /// Index of the `{` of a function body.
    body: Option<usize>,
}

/// Splits the global scope into statements (directives, declarations, functions).
fn statements(toks: &[Tok<'_>]) -> Vec<Statement> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        if toks[i].is_space() {
            i += 1;
            continue;
        }
        if matches!(toks[i], Tok::Directive(_)) {
            out.push(Statement {
                start: i,
                end: i + 1,
                body: None,
            });
            i += 1;
            continue;
        }
        let start = i;
        let mut parens = 0i32;
        let mut braces = 0i32;
        let mut body = None;
        let mut last_solid: Option<&str> = None;
        while i < toks.len() {
            let t = toks[i];
            match t.text() {
                "(" => parens += 1,
                ")" => parens -= 1,
                "{" => {
                    if braces == 0 && parens == 0 && last_solid == Some(")") && body.is_none() {
                        body = Some(i);
                    }
                    braces += 1;
                }
                "}" => {
                    braces -= 1;
                    if braces == 0 && body.is_some() {
                        i += 1;
                        break;
                    }
                }
                ";" if parens == 0 && braces == 0 => {
                    i += 1;
                    break;
                }
                _ => {}
            }
            if !t.is_space() {
                last_solid = Some(t.text());
            }
            i += 1;
        }
        out.push(Statement {
            start,
            end: i,
            body,
        });
    }
    out
}

/// A parsed global declaration.
#[derive(Debug)]
struct Decl {
    /// Qualifier words (`uniform`, `flat`, …), without `layout(...)`.
    qualifiers: Vec<String>,
    /// Text inside `layout( … )`, if any.
    layout: Option<String>,
    /// Type name (with `[N]` if written after the type).
    ty: String,
    /// Declarators: (name, array text, initialiser text).
    vars: Vec<(String, Option<String>, Option<String>)>,
}

impl Decl {
    fn has(&self, q: &str) -> bool {
        self.qualifiers.iter().any(|x| x == q)
    }
}

/// Parses a global declaration statement (tokens without the final `;`). `None` for
/// anything else (struct definitions, blocks, precision statements, layout-only lines).
fn parse_decl(toks: &[Tok<'_>]) -> Option<Decl> {
    let solid: Vec<Tok<'_>> = toks.iter().copied().filter(|t| !t.is_space()).collect();
    let mut i = 0;
    let mut qualifiers = Vec::new();
    let mut layout = None;
    while i < solid.len() {
        match solid[i] {
            Tok::Ident("layout") => {
                if !solid.get(i + 1)?.is_punct("(") {
                    return None;
                }
                let mut depth = 0;
                let mut j = i + 1;
                let mut text = String::new();
                loop {
                    let t = solid.get(j)?;
                    if t.is_punct("(") {
                        depth += 1;
                        if depth > 1 {
                            text.push('(');
                        }
                    } else if t.is_punct(")") {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                        text.push(')');
                    } else {
                        if !text.is_empty()
                            && matches!(t, Tok::Ident(_) | Tok::Number(_))
                            && !text.ends_with(['(', '='])
                        {
                            text.push(' ');
                        }
                        text.push_str(t.text());
                    }
                    j += 1;
                }
                layout = Some(text);
                i = j + 1;
            }
            Tok::Ident(q) if QUALIFIERS.contains(&q) => {
                qualifiers.push(q.to_string());
                i += 1;
            }
            _ => break,
        }
    }
    let Tok::Ident(ty) = *solid.get(i)? else {
        return None;
    };
    if matches!(ty, "struct" | "precision") {
        return None;
    }
    i += 1;
    let mut ty = ty.to_string();
    // `vec3[4] name` style arrays.
    if solid.get(i).is_some_and(|t| t.is_punct("[")) {
        let close = (i..solid.len()).find(|&j| solid[j].is_punct("]"))?;
        ty.push_str(&solid[i..=close].iter().map(Tok::text).collect::<String>());
        i = close + 1;
    }
    if solid.get(i).is_some_and(|t| t.is_punct("{")) {
        return None; // interface block
    }
    let mut vars = Vec::new();
    let rest = &solid[i..];
    if rest.is_empty() {
        return None;
    }
    let mut depth = 0;
    let mut parts: Vec<Vec<Tok<'_>>> = vec![Vec::new()];
    for t in rest {
        match t.text() {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth -= 1,
            "," if depth == 0 => {
                parts.push(Vec::new());
                continue;
            }
            _ => {}
        }
        parts.last_mut()?.push(*t);
    }
    for part in parts {
        let Tok::Ident(name) = *part.first()? else {
            return None;
        };
        let mut j = 1;
        let mut array = None;
        if part.get(j).is_some_and(|t| t.is_punct("[")) {
            let close = (j..part.len()).find(|&k| part[k].is_punct("]"))?;
            array = Some(part[j + 1..close].iter().map(Tok::text).collect::<String>());
            j = close + 1;
        }
        let init = if part.get(j).is_some_and(|t| t.is_punct("=")) {
            Some(join_solid(&part[j + 1..]))
        } else if j < part.len() {
            return None;
        } else {
            None
        };
        vars.push((name.to_string(), array, init));
    }
    Some(Decl {
        qualifiers,
        layout,
        ty,
        vars,
    })
}

/// Joins non-space tokens, with a space only between two words or numbers
/// (`- 40.0` → `-40.0`, `vec4 ( 0.0 , 1.0 )` → `vec4(0.0,1.0)`, `a b` stays apart).
fn join_solid(toks: &[Tok<'_>]) -> String {
    let mut out = String::new();
    let mut prev_word = false;
    for t in toks {
        let word = matches!(t, Tok::Ident(_) | Tok::Number(_));
        if word && prev_word {
            out.push(' ');
        }
        out.push_str(t.text());
        prev_word = word;
    }
    out
}

fn location_from_layout(layout: Option<&str>) -> Option<u32> {
    let l = layout?;
    let pos = l.find("location")?;
    let rest = l[pos + "location".len()..].trim_start().strip_prefix('=')?;
    rest.trim_start()
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

/// Step 2: the global declarations of a renamed stage.
fn analyse(src: &str, stage: Stage, info: &mut StageInfo) -> Result<(), String> {
    let toks = tokenize(src);
    for st in statements(&toks) {
        if st.body.is_some() || matches!(toks[st.start], Tok::Directive(_)) {
            continue;
        }
        let body = &toks[st.start..st.end.saturating_sub(1).max(st.start)];
        if let Some((name, members)) = parse_struct(body) {
            info.structs.insert(name, members);
            continue;
        }
        let Some(decl) = parse_decl(body) else {
            continue;
        };
        info.globals
            .extend(decl.vars.iter().map(|(name, _, _)| name.clone()));
        if decl.has("uniform") {
            for (name, array, init) in &decl.vars {
                if is_opaque(&decl.ty) {
                    if array.is_some() {
                        return Err(format!("arrays of samplers aren't supported ({name})"));
                    }
                    info.textures.push((name.clone(), decl.ty.clone()));
                } else {
                    let is_bool = decl.ty == "bool";
                    if is_bool && array.is_some() {
                        return Err(format!("bool uniform arrays aren't supported ({name})"));
                    }
                    info.uniforms.push(UniformSlot {
                        name: name.clone(),
                        member: if is_bool {
                            format!("aktis_bool_{name}")
                        } else {
                            name.clone()
                        },
                        ty: if is_bool {
                            "int".into()
                        } else {
                            decl.ty.clone()
                        },
                        array: array.clone(),
                        is_bool,
                        default: init.clone(),
                        offset: 0,
                        size: 0,
                    });
                }
            }
        } else if decl.has("const") {
            for (name, _, init) in &decl.vars {
                if let Some(v) = init {
                    info.consts.push((name.clone(), v.clone()));
                }
            }
        } else if decl.has("in") || decl.has("out") {
            let output = decl.has("out");
            for (name, array, _) in &decl.vars {
                let array =
                    match array {
                        Some(a) => Some(a.trim().parse::<u32>().map_err(|_| {
                            format!("varying {name}[{a}] needs a literal array size")
                        })?),
                        None => None,
                    };
                let var = InterfaceVar {
                    name: name.clone(),
                    ty: decl.ty.clone(),
                    array,
                    location: location_from_layout(decl.layout.as_deref()),
                };
                if output {
                    info.outputs.push(var);
                } else if stage != Stage::Compute {
                    info.inputs.push(var);
                }
            }
        }
    }
    Ok(())
}

/// `struct Name { members };` (tokens without the final `;`): the name and its members
/// (type, name, array size). `None` for anything else, and for a struct that also declares
/// variables.
fn parse_struct(toks: &[Tok<'_>]) -> Option<(String, Vec<StructMember>)> {
    let solid: Vec<usize> = (0..toks.len()).filter(|&i| !toks[i].is_space()).collect();
    if !toks[*solid.first()?].is_ident("struct") {
        return None;
    }
    let Tok::Ident(name) = toks[*solid.get(1)?] else {
        return None;
    };
    let open = *solid.get(2)?;
    let close = *solid.last()?;
    if !toks[open].is_punct("{") || !toks[close].is_punct("}") {
        return None;
    }
    let mut members = Vec::new();
    for member in toks[open + 1..close].split(|t| t.is_punct(";")) {
        if member.iter().all(Tok::is_space) {
            continue;
        }
        let decl = parse_decl(member)?;
        for (m, array, _) in decl.vars {
            let array = match array {
                Some(a) => Some(a.trim().parse().ok()?),
                None => None,
            };
            members.push((decl.ty.clone(), m, array));
        }
    }
    Some((name.to_string(), members))
}

/// Columns and column type of a matrix type (`mat3` → 3, `vec3`; `mat2x4` → 2, `vec4`).
fn matrix_columns(ty: &str) -> Option<(u32, String)> {
    let (prefix, rest) = match ty.strip_prefix("dmat") {
        Some(r) => ("dvec", r),
        None => ("vec", ty.strip_prefix("mat")?),
    };
    let mut dims = rest.split('x').map(|d| d.parse::<u32>().ok());
    let cols = dims.next()??;
    let rows = dims.next().flatten().unwrap_or(cols);
    (2..=4)
        .contains(&cols)
        .then(|| (cols, format!("{prefix}{rows}")))
}

/// Locations one value of type `ty` takes as a varying: matrices one per column, structs
/// the sum of their members, anything else one.
fn type_slots(ty: &str, structs: &Structs) -> u32 {
    if let Some((cols, _)) = matrix_columns(ty) {
        return cols;
    }
    match structs.get(ty) {
        Some(members) => members
            .iter()
            .map(|(t, _, a)| type_slots(t, structs) * a.unwrap_or(1))
            .sum(),
        None => 1,
    }
}

/// Locations a varying takes (matrices one per column, structs one per member, arrays per
/// element).
fn slots(var: &InterfaceVar, structs: &Structs) -> u32 {
    type_slots(&var.ty, structs) * var.array.unwrap_or(1)
}

/// A matrix or struct varying split into the scalar and vector varyings wgpu allows
/// (M24 task 1): (leaf type, path from the variable: `[1]`, `.member`, `.m[0]`), in
/// location order. `None` when the type needs no split; an error for arrays of them.
fn varying_leaves(ty: &str, structs: &Structs) -> Result<Option<Vec<(String, String)>>, String> {
    if let Some((cols, column)) = matrix_columns(ty) {
        return Ok(Some(
            (0..cols)
                .map(|j| (column.clone(), format!("[{j}]")))
                .collect(),
        ));
    }
    let Some(members) = structs.get(ty) else {
        return Ok(None);
    };
    let mut out = Vec::new();
    for (mty, m, array) in members {
        if array.is_some() {
            return Err(format!("struct {ty} varying member {m} is an array"));
        }
        match varying_leaves(mty, structs)? {
            Some(leaves) => out.extend(
                leaves
                    .into_iter()
                    .map(|(t, path)| (t, format!(".{m}{path}"))),
            ),
            None => out.push((mty.clone(), format!(".{m}"))),
        }
    }
    Ok(Some(out))
}

/// The name of a split varying's leaf: `aktis_v_<name>` + the path with `.`, `[`, `]` made
/// `_`.
fn leaf_name(name: &str, path: &str) -> String {
    let tail: String = path
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("aktis_v_{name}{tail}")
}

/// Builds the program's shared layout from its stages (vertex first).
pub fn build_layout(stages: &[(Stage, &StageInfo)]) -> Result<ProgramLayout, String> {
    let mut layout = ProgramLayout::default();
    let structs: Structs = stages.iter().flat_map(|(_, s)| s.structs.clone()).collect();
    let slots = |v: &InterfaceVar| slots(v, &structs);
    let add_uniform = |layout: &mut ProgramLayout, u: UniformSlot| -> Result<(), String> {
        match layout.uniforms.iter().find(|x| x.name == u.name) {
            Some(x) if x.ty != u.ty || x.array != u.array => Err(format!(
                "uniform {} declared as {} and as {}",
                u.name, x.ty, u.ty
            )),
            Some(_) => Ok(()),
            None => {
                layout.uniforms.push(u);
                Ok(())
            }
        }
    };
    // Built-in uniforms first (table order), then the pack's.
    for (gl, member, kind) in BUILTINS {
        if let Builtin::Uniform(ty) = kind
            && stages.iter().any(|(_, s)| s.builtins.contains(*gl))
        {
            let (ty, array) = match ty.split_once('[') {
                Some((t, n)) => (t.to_string(), Some(n.trim_end_matches(']').to_string())),
                None => (ty.to_string(), None),
            };
            add_uniform(
                &mut layout,
                UniformSlot {
                    name: (*gl).into(),
                    member: (*member).into(),
                    ty,
                    array,
                    is_bool: false,
                    default: None,
                    offset: 0,
                    size: 0,
                },
            )?;
        }
    }
    for (field, ty) in FOG_MEMBERS {
        let name = format!("gl_Fog.{field}");
        if stages.iter().any(|(_, s)| s.builtins.contains(&name)) {
            add_uniform(
                &mut layout,
                UniformSlot {
                    name,
                    member: format!("aktis_Fog_{field}"),
                    ty: (*ty).into(),
                    array: None,
                    is_bool: false,
                    default: None,
                    offset: 0,
                    size: 0,
                },
            )?;
        }
    }
    for (_, s) in stages {
        for u in &s.uniforms {
            add_uniform(&mut layout, u.clone())?;
        }
    }

    // Textures: two bindings each (texture, sampler), images one; from binding 1.
    let mut binding = 1;
    for (_, s) in stages {
        for (name, ty) in &s.textures {
            if let Some(t) = layout.texture(name) {
                if t.ty != *ty {
                    return Err(format!("texture {name} declared as {} and as {ty}", t.ty));
                }
                continue;
            }
            let sampled = sampler_parts(ty).is_some();
            layout.textures.push(TextureSlot {
                name: name.clone(),
                ty: ty.clone(),
                texture_binding: binding,
                sampler_binding: sampled.then_some(binding + 1),
            });
            binding += if sampled { 2 } else { 1 };
        }
    }

    // Vertex inputs.
    if let Some((_, vs)) = stages.iter().find(|(st, _)| *st == Stage::Vertex) {
        let mut used = BTreeMap::new();
        for (gl, _, kind) in BUILTINS {
            if let Builtin::Input(loc, ty) = kind
                && vs.builtins.contains(*gl)
            {
                used.insert(*loc, (gl.to_string(), ty.to_string()));
            }
        }
        let mut next_free = FIRST_FREE_ATTRIBUTE;
        for a in &vs.inputs {
            let loc = match KNOWN_ATTRIBUTES.iter().find(|(n, _)| *n == a.name) {
                Some((_, l)) => *l,
                None => {
                    let l = next_free;
                    next_free += slots(a);
                    l
                }
            };
            if loc + slots(a) > 16 {
                return Err(format!(
                    "vertex input {} doesn't fit in 16 locations",
                    a.name
                ));
            }
            if let Some((other, _)) = used.get(&loc)
                && *other != a.name
            {
                // An undeclared core attribute in a legacy input's slot reads that input
                // (`emit` aliases it).
                if vs.implicit_inputs.contains(&a.name) && other.starts_with("gl_") {
                    continue;
                }
                return Err(format!(
                    "vertex inputs {} and {} share location {loc}",
                    a.name, other
                ));
            }
            used.insert(loc, (a.name.clone(), a.ty.clone()));
        }
        // gl_MultiTexCoord1/2 share one input: report the first name used.
        for (loc, (name, ty)) in used {
            layout.vertex_inputs.push(VertexInput {
                name,
                location: loc,
                ty,
            });
        }
    }

    // Varyings: vertex outputs in order, then built-in varyings, then fragment-only inputs.
    let mut next = 0;
    let mut add_varying = |layout: &mut ProgramLayout, name: &str, slots: u32| {
        if layout.varying_location(name).is_none() {
            layout.varyings.push((name.to_string(), next));
            next += slots;
        }
    };
    let vs = stages
        .iter()
        .find(|(st, _)| *st == Stage::Vertex)
        .map(|(_, s)| *s);
    let fs = stages
        .iter()
        .find(|(st, _)| *st == Stage::Fragment)
        .map(|(_, s)| *s);
    if let Some(vs) = vs {
        for o in &vs.outputs {
            add_varying(&mut layout, &o.name, slots(o));
        }
    }
    let builtin_varyings: BTreeSet<String> = stages
        .iter()
        .flat_map(|(_, s)| s.builtins.iter())
        .filter(|b| {
            b.starts_with("aktis_TexCoord_")
                || BUILTINS
                    .iter()
                    .any(|(gl, _, k)| gl == b && matches!(k, Builtin::Varying(_)))
        })
        .cloned()
        .collect();
    for b in &builtin_varyings {
        add_varying(&mut layout, b, 1);
    }
    if let Some(fs) = fs {
        for i in &fs.inputs {
            add_varying(&mut layout, &i.name, slots(i));
            if vs.is_some_and(|vs| !vs.outputs.iter().any(|o| o.name == i.name)) {
                layout.unfed_varyings.insert(i.name.clone());
            }
        }
        // Fragment outputs.
        let mut outs: BTreeSet<u32> = fs.frag_data.clone();
        let unplaced = fs.outputs.iter().filter(|o| o.location.is_none()).count();
        if unplaced > 1 {
            return Err("several fragment outputs without layout(location = …)".into());
        }
        for o in &fs.outputs {
            let l = o.location.unwrap_or(0);
            for k in 0..o.array.unwrap_or(1) {
                outs.insert(l + k);
            }
        }
        layout.fragment_outputs = outs.into_iter().collect();
    }
    Ok(layout)
}

/// Step 3: writes a stage against the program layout.
pub fn emit(
    src: &str,
    stage: Stage,
    info: &StageInfo,
    layout: &ProgramLayout,
    alpha_test: Option<f32>,
    clip: Option<&ClipInject>,
    strip_image_stores: bool,
) -> Result<String, String> {
    let vertex = stage == Stage::Vertex;
    let fragment = stage == Stage::Fragment;
    let toks = tokenize(src);
    let mut body = String::with_capacity(src.len() + 2048);
    let mut helpers: BTreeSet<&'static str> = BTreeSet::new();
    // Split matrix and struct varyings (M24 task 1): (leaf varying, path in the variable).
    let mut leaf_copies: Vec<(String, String)> = Vec::new();
    // Fragment outputs narrower than four components, widened (M24 task 1): (output name,
    // pack name, array size, widening expression for `{}`).
    let mut widened: Vec<(String, String, Option<String>, String)> = Vec::new();
    let mut cursor = 0;
    for st in statements(&toks) {
        // Whitespace between statements.
        body.push_str(&join(&toks[cursor..st.start]));
        cursor = st.end;
        let stoks = &toks[st.start..st.end];
        if let Tok::Directive(d) = toks[st.start] {
            body.push_str(d);
            continue;
        }
        if let Some(b) = st.body {
            rewrite_function(&toks, st.start, b, st.end, layout, &mut body, &mut helpers)?;
            continue;
        }
        let decl = parse_decl(&stoks[..stoks.len().saturating_sub(1)]);
        let Some(decl) = decl else {
            if let Some(semi) = prototype_end(stoks) {
                // `type name(params);`: split sampler parameters like a definition's.
                let semi = st.start + semi;
                rewrite_function(
                    &toks,
                    st.start,
                    semi,
                    st.end,
                    layout,
                    &mut body,
                    &mut helpers,
                )?;
            } else {
                rewrite_tokens(stoks, &BTreeMap::new(), layout, &mut body, &mut helpers)?;
            }
            continue;
        };
        let newlines = "\n".repeat(join(stoks).matches('\n').count());
        if decl.has("uniform") {
            if is_opaque(&decl.ty) {
                for (name, _, _) in &decl.vars {
                    let slot = layout
                        .texture(name)
                        .ok_or_else(|| format!("texture {name} missing from the layout"))?;
                    match sampler_parts(&decl.ty) {
                        Some((tex, _)) => body.push_str(&format!(
                            "layout(set = 0, binding = {}) uniform {tex} {name}_t; layout(set = 0, binding = {}) uniform sampler {name}_s;",
                            slot.texture_binding,
                            slot.sampler_binding.unwrap_or_default()
                        )),
                        None => {
                            let mut extra = decl.layout.as_deref().map(|l| format!("{l}, ")).unwrap_or_default();
                            // GLSL allows `writeonly` images without a format; SPIR-V for
                            // wgpu needs one. The runner sets the bound texture's format
                            // later (M19 task 2), so any format of the right kind does.
                            if decl.ty.contains("image")
                                && !decl.layout.as_deref().is_some_and(has_image_format)
                            {
                                extra.push_str(default_image_format(&decl.ty));
                                extra.push_str(", ");
                            }
                            let quals: Vec<&str> = decl
                                .qualifiers
                                .iter()
                                .map(String::as_str)
                                .filter(|q| *q != "uniform")
                                .collect();
                            body.push_str(&format!(
                                "layout({extra}set = 0, binding = {}) {} uniform {} {name};",
                                slot.texture_binding,
                                quals.join(" "),
                                decl.ty
                            ));
                        }
                    }
                }
            }
            // Loose uniforms live in the block (prelude).
            body.push_str(&newlines);
            continue;
        }
        let interface = (decl.has("in") || decl.has("out")) && stage != Stage::Compute;
        if interface {
            let output = decl.has("out");
            let quals: Vec<&str> = decl
                .qualifiers
                .iter()
                .map(String::as_str)
                .filter(|q| !matches!(*q, "in" | "out"))
                .collect();
            let dir = if output { "out" } else { "in" };
            let varying = !(vertex && !output) && !(fragment && output);
            let leaves = if varying {
                varying_leaves(&decl.ty, &info.structs)?
            } else {
                None
            };
            for (name, array, init) in &decl.vars {
                if init.is_some() {
                    return Err(format!("{dir} variable {name} has an initialiser"));
                }
                if fragment && !output && layout.unfed_varyings.contains(name) {
                    let array = array.as_ref().map(|a| format!("[{a}]")).unwrap_or_default();
                    body.push_str(&format!("{} {name}{array};", decl.ty));
                    continue;
                }
                if let Some(leaves) = &leaves {
                    // wgpu passes only scalars and vectors between stages: one varying per
                    // column or member, at consecutive locations, copied to and from a
                    // private variable of the declared type.
                    if array.is_some() {
                        return Err(format!(
                            "{dir} variable {name}: arrays of {} aren't supported",
                            decl.ty
                        ));
                    }
                    let location = layout
                        .varying_location(name)
                        .ok_or_else(|| format!("{dir} variable {name} has no location"))?;
                    for (k, (ty, path)) in leaves.iter().enumerate() {
                        let leaf = leaf_name(name, path);
                        body.push_str(&format!(
                            "layout(location = {}) {} {dir} {ty} {leaf};",
                            location + k as u32,
                            quals.join(" "),
                        ));
                        leaf_copies.push((leaf, format!("{name}{path}")));
                    }
                    body.push_str(&format!("{} {name};", decl.ty));
                    continue;
                }
                let location = if vertex && !output {
                    layout
                        .vertex_inputs
                        .iter()
                        .find(|v| v.name == *name)
                        .map(|v| v.location)
                } else if fragment && output {
                    let var = info.outputs.iter().find(|o| o.name == *name);
                    Some(var.and_then(|v| v.location).unwrap_or(0))
                } else {
                    layout.varying_location(name)
                };
                let location =
                    location.ok_or_else(|| format!("{dir} variable {name} has no location"))?;
                if fragment
                    && output
                    && let Some((wide, widen)) = widen_output(&decl.ty)
                {
                    // wgpu needs a fragment output with at least the colour buffer's
                    // components; GL lets a pack write fewer.
                    let out_name = format!("aktis_out_{name}");
                    let suffix = array.as_ref().map(|a| format!("[{a}]")).unwrap_or_default();
                    body.push_str(&format!(
                        "layout(location = {location}) {} out {wide} {out_name}{suffix}; {} {name}{suffix};",
                        quals.join(" "),
                        decl.ty
                    ));
                    widened.push((out_name, name.clone(), array.clone(), widen));
                    continue;
                }
                let array = array.as_ref().map(|a| format!("[{a}]")).unwrap_or_default();
                // Packed inputs are declared raw; the prelude defines the name as the decode.
                let name = if vertex && !output && packed_input(name, &decl.ty).is_some() {
                    format!("aktis_raw_{name}")
                } else {
                    name.clone()
                };
                body.push_str(&format!(
                    "layout(location = {location}) {} {dir} {} {name}{array};",
                    quals.join(" "),
                    decl.ty
                ));
            }
            body.push_str(&newlines);
            continue;
        }
        rewrite_tokens(stoks, &BTreeMap::new(), layout, &mut body, &mut helpers)?;
    }
    body.push_str(&join(&toks[cursor..]));

    // Prelude.
    let mut p = String::from(
        "#version 450 core\n#extension GL_GOOGLE_cpp_style_line_directive : require\n",
    );
    if strip_image_stores {
        // The vertex stage's image writes run in its replay instead (M24 task 3, ADR 0054).
        p.push_str("#define imageStore(aktis_image, aktis_coord, aktis_data)\n");
        p.push_str(IMAGE_ATOMIC_STUBS);
    }
    if !layout.uniforms.is_empty() {
        p.push_str("layout(std140, set = 0, binding = 0) uniform AktisUniforms {\n");
        for u in &layout.uniforms {
            let array = u
                .array
                .as_ref()
                .map(|a| format!("[{a}]"))
                .unwrap_or_default();
            p.push_str(&format!("    {} {}{array};\n", u.ty, u.member));
        }
        p.push_str("};\n");
        for u in layout.uniforms.iter().filter(|u| u.is_bool) {
            p.push_str(&format!("bool {} = {} != 0;\n", u.name, u.member));
        }
    }
    if vertex {
        for v in &layout.vertex_inputs {
            if let Some((_, member, _)) = BUILTINS.iter().find(|(gl, _, _)| *gl == v.name) {
                p.push_str(&format!(
                    "layout(location = {}) in {} {member};\n",
                    v.location, v.ty
                ));
            } else if info.implicit_inputs.contains(&v.name) {
                p.push_str(&format!(
                    "layout(location = {}) in {} {};\n",
                    v.location, v.ty, v.name
                ));
                if v.name == DH_MATERIAL_INPUT {
                    p.push_str(&format!(
                        "#define dhMaterialId int(round({DH_MATERIAL_INPUT} * 65535.0) - 1.0)\n"
                    ));
                }
            } else if let Some(value) = packed_input(&v.name, &v.ty) {
                p.push_str(&format!("#define {} {value}\n", v.name));
            }
        }
        // Undeclared core attributes sharing a legacy input's slot alias that input.
        for name in &info.implicit_inputs {
            if layout.vertex_inputs.iter().any(|v| &v.name == name) {
                continue;
            }
            let alias = KNOWN_ATTRIBUTES
                .iter()
                .find(|(n, _)| n == name)
                .and_then(|(_, loc)| layout.vertex_inputs.iter().find(|v| v.location == *loc))
                .and_then(|v| BUILTINS.iter().find(|(gl, _, _)| *gl == v.name))
                .zip(IRIS_CORE_ATTRIBUTES.iter().find(|(n, _)| n == name));
            if let Some(((_, member, Builtin::Input(_, from)), (_, to))) = alias {
                let value = match (*from, *to) {
                    (f, t) if f == t => (*member).to_string(),
                    ("vec4", "vec3") => format!("{member}.xyz"),
                    ("vec4", "vec2") => format!("{member}.xy"),
                    ("vec4", "ivec2") => format!("ivec2({member}.xy)"),
                    (_, t) => format!("{t}({member})"),
                };
                p.push_str(&format!("#define {name} ({value})\n"));
            }
        }
    }
    // Built-in varyings this stage uses.
    for (name, loc) in &layout.varyings {
        let used = info.builtins.contains(name);
        if !used {
            continue;
        }
        let (member, ty) = if let Some(k) = name.strip_prefix("aktis_TexCoord_") {
            (format!("aktis_TexCoord_{k}"), "vec4")
        } else if let Some((_, m, Builtin::Varying(ty))) =
            BUILTINS.iter().find(|(gl, _, _)| gl == name)
        {
            ((*m).to_string(), *ty)
        } else {
            continue;
        };
        let dir = if vertex { "out" } else { "in" };
        p.push_str(&format!("layout(location = {loc}) {dir} {ty} {member};\n"));
    }
    if fragment {
        for k in &info.frag_data {
            p.push_str(&format!(
                "layout(location = {k}) out vec4 aktis_FragData_{k};\n"
            ));
        }
    }
    for (name, src) in HELPERS {
        if helpers.contains(name) {
            p.push_str(src);
            p.push('\n');
        }
    }
    let mut out = p;
    out.push_str(&body);
    if vertex {
        // GL clip space → wgpu's, keeping GL's image layout (ADR 0014): flip y (images are
        // stored bottom-up as in GL, so gl_FragCoord and texture coordinates match GL) and
        // map z from −w..w to 0..w (depth values match GL's default depth range).
        let clip_pos = clip
            .map(|c| {
                format!(
                    "    {CLIP_POS} = {} + chunkOffset - {} * (1.0 / 256.0);\n",
                    c.position, c.normal
                )
            })
            .unwrap_or_default();
        let leaves: String = leaf_copies
            .iter()
            .map(|(leaf, path)| format!("    {leaf} = {path};\n"))
            .collect();
        out.push_str(&format!(
            "\nvoid main() {{\n    aktis_main();\n{leaves}    gl_Position.y = -gl_Position.y;\n    \
             gl_Position.z = (gl_Position.z + gl_Position.w) * 0.5;\n{clip_pos}}}\n",
        ));
    }
    if fragment {
        // Iris's alpha test (cutout terrain, `alphaTest.<program>`): discard when the first
        // output's alpha is below the reference.
        let first = if info.frag_data.contains(&0) {
            Some("aktis_FragData_0".to_string())
        } else {
            info.outputs
                .iter()
                .find(|o| o.location.unwrap_or(0) == 0)
                .map(|o| match widened.iter().find(|w| w.1 == o.name) {
                    Some(w) if o.array.is_some() => format!("{}[0]", w.0),
                    Some(w) => w.0.clone(),
                    None => o.name.clone(),
                })
        };
        let mut widen_copies = String::new();
        for (out_name, name, array, widen) in &widened {
            match array {
                Some(n) => widen_copies.push_str(&format!(
                    "    for (int aktis_k = 0; aktis_k < {n}; aktis_k++) {out_name}[aktis_k] = {};\n",
                    widen.replace("{}", &format!("{name}[aktis_k]"))
                )),
                None => widen_copies.push_str(&format!(
                    "    {out_name} = {};\n",
                    widen.replace("{}", name)
                )),
            }
        }
        let test = match (alpha_test, first) {
            (Some(reference), Some(output)) => {
                format!("    if ({output}.a < {reference:?}) discard;\n")
            }
            _ => String::new(),
        };
        let mut clip_test = if clip.is_some() {
            format!(
                "    if ({CLIP_MIN}.w > 0.5 && (any(lessThan({CLIP_POS}, {CLIP_MIN}.xyz)) || \
                 any(greaterThanEqual({CLIP_POS}, {CLIP_MAX}.xyz)))) discard;\n"
            )
        } else {
            String::new()
        };
        if clip.is_some_and(|c| c.hole) {
            clip_test.push_str(&format!(
                "    if ({HOLE_MIN}.w > 0.5 && all(greaterThanEqual({CLIP_POS}.xz, {HOLE_MIN}.xz)) \
                 && all(lessThan({CLIP_POS}.xz, {HOLE_MAX}.xz))) discard;\n"
            ));
        }
        let leaves: String = leaf_copies
            .iter()
            .map(|(leaf, path)| format!("    {path} = {leaf};\n"))
            .collect();
        out.push_str(&format!(
            "\nvoid main() {{\n{leaves}{clip_test}    aktis_main();\n{widen_copies}{test}}}\n"
        ));
    }
    Ok(out)
}

/// A fragment output type narrower than four components: the four-component type and the
/// widening of `{}` (missing colour components 0, alpha 1). `None` for four-component and
/// non-numeric types.
fn widen_output(ty: &str) -> Option<(String, String)> {
    let (prefix, one, zero) = match ty.chars().next()? {
        'i' => ("ivec", "1", "0"),
        'u' => ("uvec", "1u", "0u"),
        _ => ("vec", "1.0", "0.0"),
    };
    let size = match ty {
        "float" | "int" | "uint" => 1,
        t => match t.strip_prefix(prefix)?.parse::<usize>().ok()? {
            n @ 2..=3 => n,
            _ => return None,
        },
    };
    let fill = match size {
        1 => format!("{zero}, {zero}, {one}"),
        2 => format!("{zero}, {one}"),
        _ => one.to_string(),
    };
    Some((format!("{prefix}4"), format!("{prefix}4({{}}, {fill})")))
}

/// Vertex-stage image atomics made no-ops returning 0, in the draw and in its replay (M24
/// task 1): naga's SPIR-V reader can't read image atomics. Complementary uses them only for
/// dropped items and entities, whose shadow writes Aktis drops anyway.
const IMAGE_ATOMIC_STUBS: &str = "\
#define imageAtomicAdd(aktis_image, aktis_coord, aktis_data) 0
#define imageAtomicMin(aktis_image, aktis_coord, aktis_data) 0
#define imageAtomicMax(aktis_image, aktis_coord, aktis_data) 0
#define imageAtomicAnd(aktis_image, aktis_coord, aktis_data) 0
#define imageAtomicOr(aktis_image, aktis_coord, aktis_data) 0
#define imageAtomicXor(aktis_image, aktis_coord, aktis_data) 0
#define imageAtomicExchange(aktis_image, aktis_coord, aktis_data) 0
#define imageAtomicCompSwap(aktis_image, aktis_coord, aktis_compare, aktis_data) 0
";

/// Vertex built-ins the replay keeps as private globals: (vertex name, replay name, type).
const REPLAY_BUILTINS: &[(&str, &str, &str)] = &[
    ("gl_Position", "aktis_Position", "vec4"),
    ("gl_PointSize", "aktis_PointSize", "float"),
    ("gl_ClipDistance", "aktis_ClipDistance", "float[8]"),
    ("gl_VertexIndex", "aktis_VertexIndex", "int"),
    ("gl_InstanceIndex", "aktis_InstanceIndex", "int"),
];

/// Bytes, and so 32-bit words, of one pack vertex in the replay's storage buffer
/// ([`crate::geometry::PackVertex`]: 44 bytes).
pub const REPLAY_VERTEX_WORDS: u32 = 11;

/// Work-group size of a vertex replay (one invocation per vertex).
pub const REPLAY_GROUP_SIZE: u32 = 64;

/// The value at vertex attribute `location` of the pack vertex starting at word `o`, as a
/// `vec4` filled the way vertex fetch fills it (missing components 0, w = 1); see
/// [`crate::geometry::PackVertex::ATTRIBUTES`].
fn replay_fetch(location: u32) -> Option<&'static str> {
    Some(match location {
        0 => {
            "vec4(uintBitsToFloat(aktis_vertex_words[aktis_o]), \
             uintBitsToFloat(aktis_vertex_words[aktis_o + 1u]), \
             uintBitsToFloat(aktis_vertex_words[aktis_o + 2u]), 1.0)"
        }
        1 => "unpackUnorm4x8(aktis_vertex_words[aktis_o + 3u])",
        2 => "vec4(unpackUnorm2x16(aktis_vertex_words[aktis_o + 4u]), 0.0, 1.0)",
        3 => "vec4(unpackHalf2x16(aktis_vertex_words[aktis_o + 5u]), 0.0, 1.0)",
        4 => "unpackSnorm4x8(aktis_vertex_words[aktis_o + 6u])",
        6 => "vec4(unpackUnorm2x16(aktis_vertex_words[aktis_o + 7u]), 0.0, 1.0)",
        7 => "vec4(unpackUnorm2x16(aktis_vertex_words[aktis_o + 8u]), 0.0, 1.0)",
        8 => "unpackSnorm4x8(aktis_vertex_words[aktis_o + 9u])",
        9 => "unpackSnorm4x8(aktis_vertex_words[aktis_o + 10u])",
        _ => return None,
    })
}

/// A `vec4` expression narrowed to a vertex input's declared type.
fn replay_narrow(value: &str, ty: &str) -> Option<String> {
    Some(match ty {
        "vec4" => value.to_string(),
        "vec3" => format!("({value}).xyz"),
        "vec2" => format!("({value}).xy"),
        "float" => format!("({value}).x"),
        "ivec2" | "ivec3" | "ivec4" | "uvec2" | "uvec3" | "uvec4" => {
            let n = &ty[4..];
            let swizzle = &"xyzw"[..n.parse::<usize>().ok()?];
            format!("{ty}(({value}).{swizzle})")
        }
        "int" | "uint" => format!("{ty}(({value}).x)"),
        _ => return None,
    })
}

/// The vertex replay (M24 task 3, ADR 0054): the patched vertex GLSL `glsl` (from [`emit`],
/// writes kept) turned into a compute shader that runs the pack's vertex `main` once per
/// pack vertex, so its image writes happen where wgpu allows them.
///
/// - Vertex inputs and outputs become private globals; inputs are read from the storage
///   buffer `aktis_vertex_words` at `vertex_binding` (11 words per vertex), outputs are
///   dropped. `gl_Position`, `gl_VertexIndex` and the other vertex built-ins become globals
///   (`gl_VertexIndex` = the vertex's index in its buffer, as in the draw).
/// - The uniform block at `vertex_binding + 1` holds `aktis_ReplayFirst` and
///   `aktis_ReplayCount`: the draw's vertices in the buffer.
/// - With `clip`, vertices outside the clip box are skipped, as the draw's fragments are.
pub fn replay(
    glsl: &str,
    vertex_binding: u32,
    clip: Option<&ClipInject>,
) -> Result<String, String> {
    let toks = tokenize(glsl);
    let renamed = |toks: &[Tok<'_>]| -> String {
        toks.iter()
            .map(|t| match t {
                Tok::Ident(name) => REPLAY_BUILTINS
                    .iter()
                    .find(|(from, _, _)| from == name)
                    .map_or(*name, |(_, to, _)| to),
                t => t.text(),
            })
            .collect()
    };
    let mut header = String::new();
    let mut body = String::new();
    let mut inputs: Vec<(u32, String, String)> = Vec::new();
    let mut cursor = 0;
    let mut in_header = true;
    for st in statements(&toks) {
        let gap = join(&toks[cursor..st.start]);
        cursor = st.end;
        let stoks = &toks[st.start..st.end];
        if let Tok::Directive(d) = toks[st.start] {
            let target = if in_header && (d.starts_with("#version") || d.starts_with("#extension"))
            {
                &mut header
            } else {
                in_header = false;
                &mut body
            };
            target.push_str(&gap);
            target.push_str(d);
            continue;
        }
        in_header = false;
        body.push_str(&gap);
        if let Some(b) = st.body {
            // The vertex epilogue (`main`) gives way to the compute entry point.
            let name = toks[st.start..b]
                .iter()
                .filter(|t| matches!(t, Tok::Ident(_)))
                .nth(1);
            if name.is_some_and(|t| t.is_ident("main")) {
                continue;
            }
            body.push_str(&renamed(stoks));
            continue;
        }
        let decl = parse_decl(&stoks[..stoks.len().saturating_sub(1)]);
        let interface = decl
            .as_ref()
            .filter(|d| (d.has("in") || d.has("out")) && d.layout.is_some());
        let Some(decl) = interface else {
            body.push_str(&renamed(stoks));
            continue;
        };
        let newlines = "\n".repeat(join(stoks).matches('\n').count());
        for (name, array, _) in &decl.vars {
            let array = array.as_ref().map(|a| format!("[{a}]")).unwrap_or_default();
            body.push_str(&format!("{} {name}{array};", decl.ty));
            if decl.has("in") {
                if !array.is_empty() {
                    return Err(format!("vertex input {name} is an array"));
                }
                let location = decl
                    .layout
                    .as_deref()
                    .and_then(|l| l.split('=').nth(1))
                    .and_then(|v| v.trim().parse().ok())
                    .ok_or_else(|| format!("vertex input {name} has no location"))?;
                inputs.push((location, decl.ty.clone(), name.clone()));
            }
        }
        body.push_str(&newlines);
    }
    body.push_str(&join(&toks[cursor..]));

    let mut out = header;
    out.push('\n');
    out.push_str(IMAGE_ATOMIC_STUBS);
    for (_, to, ty) in REPLAY_BUILTINS {
        match ty.split_once('[') {
            Some((base, n)) => out.push_str(&format!("{base} {to}[{n};\n")),
            None => out.push_str(&format!("{ty} {to};\n")),
        }
    }
    out.push_str(&format!(
        "layout(std430, set = 0, binding = {vertex_binding}) readonly buffer AktisReplayVertices \
         {{ uint aktis_vertex_words[]; }};\n\
         layout(std140, set = 0, binding = {}) uniform AktisReplayRange \
         {{ uint aktis_ReplayFirst; uint aktis_ReplayCount; }};\n",
        vertex_binding + 1
    ));
    out.push_str(&body);
    let mut main = format!(
        "\nlayout(local_size_x = {REPLAY_GROUP_SIZE}) in;\nvoid main() {{\n    \
         if (gl_GlobalInvocationID.x >= aktis_ReplayCount) return;\n    \
         uint aktis_i = aktis_ReplayFirst + gl_GlobalInvocationID.x;\n    \
         uint aktis_o = aktis_i * {REPLAY_VERTEX_WORDS}u;\n    \
         aktis_VertexIndex = int(aktis_i);\n    aktis_InstanceIndex = 0;\n    \
         aktis_Position = vec4(0.0, 0.0, 0.0, 1.0);\n"
    );
    for (location, ty, name) in &inputs {
        let value = replay_fetch(*location)
            .and_then(|v| replay_narrow(v, ty))
            .ok_or_else(|| {
                format!("vertex input {name} ({ty}, location {location}) has no data")
            })?;
        main.push_str(&format!("    {name} = {value};\n"));
    }
    if let Some(c) = clip {
        main.push_str(&format!(
            "    vec3 aktis_clip = {} + chunkOffset - {} * (1.0 / 256.0);\n    \
             if ({CLIP_MIN}.w > 0.5 && (any(lessThan(aktis_clip, {CLIP_MIN}.xyz)) || \
             any(greaterThanEqual(aktis_clip, {CLIP_MAX}.xyz)))) return;\n",
            c.position, c.normal
        ));
    }
    main.push_str("    aktis_main();\n}\n");
    out.push_str(&main);
    Ok(out)
}

/// Whether `name` is a built-in non-opaque GLSL type (`float`, `vec3`, `imat`…), i.e. a
/// declaration starts with it.
fn is_value_type(name: &str) -> bool {
    if matches!(name, "float" | "double" | "int" | "uint" | "bool" | "const") {
        return true;
    }
    ["vec", "dvec", "ivec", "uvec", "bvec", "mat", "dmat"]
        .iter()
        .any(|p| {
            name.strip_prefix(p)
                .is_some_and(|r| r.starts_with(['2', '3', '4']))
        })
}

/// For a function prototype (`type name(params);`), the index of its `;` in `toks`.
fn prototype_end(toks: &[Tok<'_>]) -> Option<usize> {
    let solid: Vec<usize> = (0..toks.len()).filter(|&i| !toks[i].is_space()).collect();
    let (&first, &second, &third) = (solid.first()?, solid.get(1)?, solid.get(2)?);
    let shape = matches!(toks[first], Tok::Ident(_))
        && matches!(toks[second], Tok::Ident(_))
        && toks[third].is_punct("(");
    let last = *solid.last()?;
    (shape && toks[last].is_punct(";")).then_some(last)
}

/// Rewrites a function definition (or prototype, with `body` at its `;`): sampler
/// parameters split, body rewritten.
fn rewrite_function(
    toks: &[Tok<'_>],
    start: usize,
    body: usize,
    end: usize,
    layout: &ProgramLayout,
    out: &mut String,
    helpers: &mut BTreeSet<&'static str>,
) -> Result<(), String> {
    // Header: up to the parameter list's `(`.
    let open = (start..body)
        .find(|&i| toks[i].is_punct("("))
        .ok_or("function without parameters")?;
    let close = (open..body)
        .rev()
        .find(|&i| toks[i].is_punct(")"))
        .ok_or("function without `)`")?;
    out.push_str(&join(&toks[start..=open]));
    let mut locals = BTreeMap::new();
    let params = &toks[open + 1..close];
    let mut parts: Vec<&[Tok<'_>]> = Vec::new();
    let mut depth = 0;
    let mut s = 0;
    for (i, t) in params.iter().enumerate() {
        match t.text() {
            "(" | "[" => depth += 1,
            ")" | "]" => depth -= 1,
            "," if depth == 0 => {
                parts.push(&params[s..i]);
                s = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&params[s..]);
    let mut first = true;
    for part in parts {
        if !first {
            out.push(',');
        }
        first = false;
        let solid: Vec<&str> = part
            .iter()
            .filter(|t| !t.is_space())
            .map(Tok::text)
            .collect();
        let sampler = solid
            .iter()
            .position(|w| sampler_parts(w).is_some())
            .filter(|&p| p + 1 < solid.len());
        match sampler {
            Some(p) => {
                let ty = solid[p];
                let name = solid[p + 1];
                let (tex, _) = sampler_parts(ty).expect("checked");
                out.push_str(&format!(" {tex} {name}_t, sampler {name}_s"));
                locals.insert(name.to_string(), ty.to_string());
            }
            None => {
                // A non-sampler parameter with a sampler's name hides the global sampler.
                if let Some(Tok::Ident(name)) =
                    part.iter().rev().find(|t| matches!(t, Tok::Ident(_)))
                {
                    locals.insert((*name).to_string(), String::new());
                }
                out.push_str(&join(part));
            }
        }
    }
    out.push_str(&join(&toks[close..body]));
    rewrite_tokens(&toks[body..end], &locals, layout, out, helpers)
}

/// Rewrites sampler uses (and shadow lookups) in a token range: inside a texture function
/// the pair is rebuilt (`sampler2D(t_t, t_s)`), as an argument of any other function it
/// becomes two arguments (`t_t, t_s`).
fn rewrite_tokens(
    toks: &[Tok<'_>],
    locals: &BTreeMap<String, String>,
    layout: &ProgramLayout,
    out: &mut String,
    helpers: &mut BTreeSet<&'static str>,
) -> Result<(), String> {
    // Names a local declaration has taken from a global sampler (until the range ends:
    // block scopes aren't tracked).
    let mut hidden: BTreeSet<String> = BTreeSet::new();
    let mut calls: Vec<Option<String>> = Vec::new();
    let mut last_ident: Option<String> = None;
    let mut prev_solid: Option<Tok<'_>> = None;
    let sampler_type = |name: &str, hidden: &BTreeSet<String>| -> Option<String> {
        if hidden.contains(name) {
            return None;
        }
        if let Some(t) = locals.get(name) {
            // An empty type marks a non-sampler parameter hiding a global.
            return (!t.is_empty()).then(|| t.clone());
        }
        layout
            .texture(name)
            .filter(|t| t.sampler_binding.is_some())
            .map(|t| t.ty.clone())
    };
    let mut i = 0;
    while i < toks.len() {
        let t = toks[i];
        if let Tok::Ident(name) = t
            && sampler_type(name, &hidden).is_some()
        {
            match prev_solid {
                // `x.name` is a field, not the sampler.
                Some(Tok::Punct(".")) => {
                    out.push_str(name);
                    prev_solid = Some(t);
                    last_ident = Some(name.to_string());
                    i += 1;
                    continue;
                }
                // `float name …` declares a local with the sampler's name.
                Some(Tok::Ident(ty)) if is_value_type(ty) => {
                    hidden.insert(name.to_string());
                }
                _ => {}
            }
        }
        if !t.is_space() {
            prev_solid = Some(t);
        }
        match t {
            Tok::Punct("(") => {
                calls.push(last_ident.take());
                out.push('(');
            }
            Tok::Punct(")") => {
                calls.pop();
                out.push(')');
                last_ident = None;
            }
            Tok::Ident(name) => {
                if let Some(ty) = sampler_type(name, &hidden) {
                    let inside = calls.last().cloned().flatten();
                    match inside.as_deref() {
                        Some(f) if TEXTURE_FUNCTIONS.contains(&f) => {
                            let ctor = sampler_parts(&ty).expect("sampler").1;
                            out.push_str(&format!("{ctor}({name}_t, {name}_s)"));
                        }
                        Some(_) => out.push_str(&format!("{name}_t, {name}_s")),
                        None => {
                            return Err(format!("sampler {name} used outside a function call"));
                        }
                    }
                    last_ident = None;
                } else {
                    // texture(shadowSampler, …) → manual compare.
                    let mut emitted = name.to_string();
                    if matches!(name, "texture" | "textureLod")
                        && let Some(o) = next_solid(toks, i + 1).filter(|&o| toks[o].is_punct("("))
                        && let Some(a) = next_solid(toks, o + 1)
                        && let Tok::Ident(arg) = toks[a]
                        && sampler_type(arg, &hidden).is_some_and(|t| is_shadow(&t))
                    {
                        emitted = format!("aktis_shadow_{name}");
                    }
                    if let Some((h, _)) = HELPERS.iter().find(|(h, _)| *h == emitted) {
                        helpers.insert(h);
                        if h.starts_with("aktis_shadow") {
                            helpers.insert(SHADOW_COMPARE);
                        }
                    }
                    out.push_str(&emitted);
                    last_ident = Some(emitted);
                }
            }
            other => {
                out.push_str(other.text());
                if !other.is_space() {
                    last_ident = None;
                }
            }
        }
        i += 1;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
