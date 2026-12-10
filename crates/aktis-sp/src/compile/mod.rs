//! Compiling a pack program: pack GLSL → glslang preprocessor → patcher → SPIR-V (glslang)
//! → naga module, with one [`ProgramLayout`] shared by the program's stages (ADR 0004,
//! ADR 0014).
//!
//! ```text
//! raw source ──lift directive comments──▶ glslang preprocess (standard macros, includes)
//!   ──prepare (renames, analysis)──▶ build_layout (all stages) ──emit──▶ glslang → SPIR-V
//!   ──naga (no coordinate flip; the patch does it)──▶ validated naga::Module
//! ```

mod directives;
mod images;
mod lex;
mod patch;

pub use images::{ImageInfo, SampledInfo, WorkGroups};

pub use patch::{
    CLIP_MAX, CLIP_MIN, ClipInject, DH_MATERIAL_INPUT, HOLE_MAX, HOLE_MIN, ProgramLayout,
    REPLAY_GROUP_SIZE, REPLAY_VERTEX_WORDS, SHADOW_FILTER_CONSTANT, TextureSlot, UniformSlot,
    VertexInput, packed_input,
};

use shaderc::{
    CompileOptions, Compiler, EnvVersion, ResolvedInclude, ShaderKind, SpirvVersion, TargetEnv,
};

use crate::pack::ShaderPack;
use crate::programs::{ProgramSource, Stage};

/// Errors compiling a program. Messages name the pack file (glslang errors carry the
/// original file and line through `#line`).
#[derive(Debug, thiserror::Error)]
pub enum CompileError {
    /// The pack requires Iris features Aktis doesn't support (`iris.features.required`,
    /// M24 task 2).
    #[error("the pack needs features Aktis doesn't support: {}", .0.join(", "))]
    MissingFeatures(Vec<String>),
    /// shaderc couldn't start.
    #[error("can't start the GLSL compiler: {0}")]
    Init(String),
    /// A stage wgpu can't run (geometry, tessellation), or a program without a usable set
    /// of stages.
    #[error("{program}: {message}")]
    Unsupported {
        /// Program name.
        program: String,
        /// What isn't supported.
        message: String,
    },
    /// The preprocessor failed (missing include, bad directive).
    #[error("{program}: preprocessing {path}: {message}")]
    Preprocess {
        /// Program name.
        program: String,
        /// Stage file.
        path: String,
        /// glslang's message.
        message: String,
    },
    /// The patcher couldn't rewrite the source.
    #[error("{program}: patching {path}: {message}")]
    Patch {
        /// Program name.
        program: String,
        /// Stage file.
        path: String,
        /// What went wrong.
        message: String,
    },
    /// The stages don't fit one layout (a uniform declared with two types, …).
    #[error("{program}: {message}")]
    Layout {
        /// Program name.
        program: String,
        /// What went wrong.
        message: String,
    },
    /// glslang rejected the patched source.
    #[error("{program}: {message}")]
    Glslang {
        /// Program name.
        program: String,
        /// Stage file.
        path: String,
        /// glslang's messages.
        message: String,
    },
    /// naga couldn't read the SPIR-V, or the module didn't validate.
    #[error("{program}: naga ({path}): {message}")]
    Naga {
        /// Program name.
        program: String,
        /// Stage file.
        path: String,
        /// naga's message.
        message: String,
    },
}

/// One compiled stage.
#[derive(Debug, Clone)]
pub struct CompiledStage {
    /// Which stage.
    pub stage: Stage,
    /// Pack file (`world0/gbuffers_terrain.fsh`).
    pub path: String,
    /// The naga module (entry point `main`), validated.
    pub module: naga::Module,
    /// Validation info for the module.
    pub info: naga::valid::ModuleInfo,
    /// The patched GLSL glslang compiled (for debugging and error reports).
    pub glsl: String,
}

impl CompiledStage {
    /// Whether the stage does shadow compares, so takes the
    /// [`SHADOW_FILTER_CONSTANT`] override (ADR 0017).
    pub fn has_shadow_filter(&self) -> bool {
        self.module
            .overrides
            .iter()
            .any(|(_, o)| o.id == Some(SHADOW_FILTER_CONSTANT))
    }
}

/// A compiled program.
#[derive(Debug, Clone)]
pub struct CompiledProgram {
    /// Program name (`gbuffers_terrain`).
    pub name: String,
    /// Vertex + fragment, or compute.
    pub stages: Vec<CompiledStage>,
    /// Resources and interface shared by the stages.
    pub layout: ProgramLayout,
    /// Fragment output location `i` writes colour buffer `draw_buffers[i]`
    /// (`DRAWBUFFERS` / `RENDERTARGETS`); `None` when the pack doesn't say.
    pub draw_buffers: Option<Vec<u32>>,
    /// `const` declarations seen in active code and directive comments, in order
    /// (`colortex0Format` → `RGBA16`, `shadowMapResolution` → `2048`, …).
    pub consts: Vec<(String, String)>,
    /// The vertex replay (M24 task 3, ADR 0054): with
    /// [`ProgramOptions::replay_vertex_writes`] and a vertex stage that writes images, a
    /// compute program running the vertex stage once per vertex with its writes; the
    /// program's own vertex stage then leaves them out.
    pub replay: Option<Box<CompiledProgram>>,
    /// For a replay: the binding of its vertex storage buffer; the range uniform block
    /// (`aktis_ReplayFirst`, `aktis_ReplayCount`) is the next binding.
    pub vertex_buffer: Option<u32>,
}

impl CompiledProgram {
    /// The stage of a kind, if compiled.
    pub fn stage(&self, stage: Stage) -> Option<&CompiledStage> {
        self.stages.iter().find(|s| s.stage == stage)
    }

    /// The last value of a `const` (`"colortex0Format"` → `"RGBA16"`).
    pub fn const_value(&self, name: &str) -> Option<&str> {
        self.consts
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// Per-compile choices that change the generated code.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ProgramOptions {
    /// Discard fragments whose first output has an alpha below this (Iris's alpha test:
    /// 0.1 for cutout terrain, or the pack's `alphaTest.<program>`).
    pub alpha_test: Option<f32>,
    /// Add the clip-box test (M18 task 3): terrain, water, entity and shadow programs.
    pub clip: bool,
    /// With `clip`, also discard inside the detail area's columns (`aktis_HoleMin` ..
    /// `aktis_HoleMax`; M19 task 4, `dh_shadow`).
    pub hole: bool,
    /// Image writes in the vertex stage run in a compute replay ([`CompiledProgram::replay`],
    /// M24 task 3): shadow programs.
    pub replay_vertex_writes: bool,
}

/// Compiles programs of a pack. Holds the glslang compiler; make one and reuse it.
pub struct ProgramCompiler {
    compiler: Compiler,
}

impl std::fmt::Debug for ProgramCompiler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ProgramCompiler")
    }
}

fn shader_kind(stage: Stage) -> ShaderKind {
    match stage {
        Stage::Vertex => ShaderKind::Vertex,
        Stage::Fragment => ShaderKind::Fragment,
        Stage::Compute => ShaderKind::Compute,
        Stage::Geometry => ShaderKind::Geometry,
        Stage::TessControl => ShaderKind::TessControl,
        Stage::TessEval => ShaderKind::TessEvaluation,
    }
}

fn naga_stage(stage: Stage) -> naga::ShaderStage {
    match stage {
        Stage::Fragment => naga::ShaderStage::Fragment,
        Stage::Compute => naga::ShaderStage::Compute,
        _ => naga::ShaderStage::Vertex,
    }
}

/// Replaces the `#version` line (glslang can't make SPIR-V from legacy versions; the
/// patcher writes core GLSL anyway). A file without one gets one (M24 task 1: Sildur's
/// stage files only `#include` a file that starts with `#version`), with `#line 1` so
/// line numbers stay the file's.
fn core_version(src: &str) -> String {
    if !src.lines().any(|l| l.trim_start().starts_with("#version")) {
        return format!("#version 450 core\n#line 1\n{src}\n");
    }
    let mut out: String = src
        .lines()
        .map(|l| {
            if l.trim_start().starts_with("#version") {
                "#version 450 core"
            } else {
                l
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    out.push('\n');
    out
}

/// SPIR-V with every `OpSMod` made `OpSRem` (M24 task 1). glslang writes GLSL's signed `%`
/// as `OpSMod`, and naga's SPIR-V reader lowers that through 64-bit floats, which the
/// validator (and Metal) refuse. The two agree whenever both operands are non-negative, and
/// GLSL leaves `%` undefined otherwise.
fn smod_to_srem(words: &[u32]) -> Vec<u32> {
    const OP_SREM: u32 = 138;
    const OP_SMOD: u32 = 139;
    let mut out = words.to_vec();
    let mut i = 5; // after the header
    while i < out.len() {
        let count = (out[i] >> 16) as usize;
        if out[i] & 0xffff == OP_SMOD {
            out[i] = (out[i] & !0xffff) | OP_SREM;
        }
        i += count.max(1);
    }
    out
}

/// SPIR-V words as little-endian bytes (what naga's reader takes).
fn words_to_bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// An included file's `#version` lines left empty (the including file has one; lines
/// keep their numbers).
fn blank_versions(src: &str) -> String {
    if !src.contains("#version") {
        return src.to_string();
    }
    src.lines()
        .map(|l| {
            if l.trim_start().starts_with("#version") {
                ""
            } else {
                l
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl ProgramCompiler {
    /// Starts glslang.
    pub fn new() -> Result<Self, CompileError> {
        let compiler = Compiler::new().map_err(|e| CompileError::Init(e.to_string()))?;
        Ok(Self { compiler })
    }

    fn options<'a>(&self, pack: &'a ShaderPack) -> Result<CompileOptions<'a>, CompileError> {
        let mut o = CompileOptions::new().map_err(|e| CompileError::Init(e.to_string()))?;
        o.set_target_env(TargetEnv::Vulkan, EnvVersion::Vulkan1_1 as u32);
        o.set_target_spirv(SpirvVersion::V1_3);
        for (name, value) in pack.macros() {
            o.add_macro_definition(name, (!value.is_empty()).then_some(value.as_str()));
        }
        o.set_include_callback(move |requested, _ty, requesting, _depth| {
            let name = ShaderPack::resolve_include(requested, requesting);
            let text = pack
                .text(&name)
                .ok_or_else(|| format!("include not found: {name} (from {requesting})"))?;
            Ok(ResolvedInclude {
                resolved_name: name,
                content: blank_versions(&directives::lift(&text)),
            })
        });
        Ok(o)
    }

    /// Compiles a program (vertex + fragment, or compute) of `pack`.
    pub fn compile(
        &self,
        pack: &ShaderPack,
        program: &ProgramSource,
    ) -> Result<CompiledProgram, CompileError> {
        self.compile_with(pack, program, &ProgramOptions::default())
    }

    /// Like [`Self::compile`], with options (Iris's alpha test for cutout geometry).
    pub fn compile_with(
        &self,
        pack: &ShaderPack,
        program: &ProgramSource,
        options: &ProgramOptions,
    ) -> Result<CompiledProgram, CompileError> {
        let name = program.name.clone();
        let unsupported = |message: String| CompileError::Unsupported {
            program: name.clone(),
            message,
        };
        for s in [Stage::Geometry, Stage::TessControl, Stage::TessEval] {
            if program.stages.contains_key(&s) && program.is_graphics() {
                return Err(unsupported(format!(
                    "{} stages aren't supported (wgpu has none)",
                    s.extension()
                )));
            }
        }
        let stages: Vec<Stage> = if program.is_graphics() {
            vec![Stage::Vertex, Stage::Fragment]
        } else if program.is_compute() {
            vec![Stage::Compute]
        } else {
            return Err(unsupported(
                "needs a vertex and a fragment stage, or a compute stage".into(),
            ));
        };

        // Preprocess and prepare every stage.
        let mut prepared = Vec::new();
        for &stage in &stages {
            let path = program.stages[&stage].clone();
            let raw = pack
                .text(&path)
                .ok_or_else(|| unsupported(format!("{path} is missing")))?;
            let src = directives::lift(&core_version(&raw));
            let opts = self.options(pack)?;
            let pre = self
                .compiler
                .preprocess(&src, &path, "main", Some(&opts))
                .map_err(|e| CompileError::Preprocess {
                    program: name.clone(),
                    path: path.clone(),
                    message: e.to_string(),
                })?
                .as_text();
            let (text, info) =
                patch::prepare(&pre, stage).map_err(|message| CompileError::Patch {
                    program: name.clone(),
                    path: path.clone(),
                    message,
                })?;
            prepared.push((stage, path, text, info));
        }
        // The clip-box test, if asked for and its varying fits (wgpu guarantees 16
        // inter-stage locations, 15 for user varyings with the position).
        let mut clip = None;
        if options.clip && program.is_graphics() {
            let mut infos: Vec<patch::StageInfo> =
                prepared.iter().map(|(_, _, _, i)| i.clone()).collect();
            let (vs, fs) = infos.split_at_mut(1);
            let inject = patch::ClipInject::add_to(&mut vs[0], &mut fs[0], options.hole);
            let staged: Vec<(Stage, &patch::StageInfo)> =
                stages.iter().copied().zip(infos.iter()).collect();
            match patch::build_layout(&staged) {
                Ok(l) if patch::ClipInject::varying_location(&l).is_some_and(|loc| loc < 15) => {
                    for ((_, _, _, info), new) in prepared.iter_mut().zip(infos) {
                        *info = new;
                    }
                    clip = Some(inject);
                }
                _ => log::warn!(
                    "{name}: no room for the clip box's varying; it won't clip{}",
                    if options.hole {
                        " or leave out the detail area"
                    } else {
                        ""
                    }
                ),
            }
        }
        let infos: Vec<(Stage, &patch::StageInfo)> =
            prepared.iter().map(|(s, _, _, i)| (*s, i)).collect();
        let mut layout = patch::build_layout(&infos).map_err(|message| CompileError::Layout {
            program: name.clone(),
            message,
        })?;

        // Emit, compile, translate.
        let translate = |glsl: String, stage: Stage, path: &str, replayed: bool| {
            let opts = self.options(pack)?;
            let spv = self
                .compiler
                .compile_into_spirv(&glsl, shader_kind(stage), path, "main", Some(&opts))
                .map_err(|e| CompileError::Glslang {
                    program: name.clone(),
                    path: path.to_string(),
                    message: e.to_string(),
                })?;
            let naga_err = |message: String| CompileError::Naga {
                program: name.clone(),
                path: path.to_string(),
                message,
            };
            let words = smod_to_srem(spv.as_binary());
            let module = naga::front::spv::parse_u8_slice(
                words_to_bytes(&words).as_slice(),
                &naga::front::spv::Options {
                    // The patch already converts GL clip space (ADR 0014).
                    adjust_coordinate_space: false,
                    ..Default::default()
                },
            )
            .map_err(|e| naga_err(e.to_string()))?;
            if !module
                .entry_points
                .iter()
                .any(|e| e.stage == naga_stage(stage))
            {
                return Err(naga_err("no entry point".into()));
            }
            let mut module = module;
            if replayed {
                zero_lod(&mut module);
            }
            validate(&module, &glsl).map_err(naga_err)?;
            // Drop what the entry point never reaches (packs declare many textures they
            // don't use in every program), then validate the result for its info.
            naga::compact::compact(&mut module, naga::compact::KeepUnused::No);
            // Images get only the access the stage uses (M19 task 2): wgpu allows
            // read-write images in few formats.
            images::narrow_image_access(&mut module);
            let info = validate(&module, &glsl).map_err(naga_err)?;
            Ok(CompiledStage {
                stage,
                path: path.to_string(),
                module,
                info,
                glsl,
            })
        };
        let patch_err = |path: &str| {
            let (name, path) = (name.clone(), path.to_string());
            move |message| CompileError::Patch {
                program: name,
                path,
                message,
            }
        };
        let mut compiled = Vec::new();
        let mut replay_stage = None;
        for (stage, path, text, info) in &prepared {
            let emit = |strip: bool| {
                patch::emit(
                    text,
                    *stage,
                    info,
                    &layout,
                    options.alpha_test,
                    clip.as_ref(),
                    strip,
                )
                .map_err(patch_err(path))
            };
            let replayed = options.replay_vertex_writes
                && *stage == Stage::Vertex
                && lex::tokenize(text).iter().any(|t| {
                    t.is_ident("imageStore")
                        || matches!(t, lex::Tok::Ident(i) if i.starts_with("imageAtomic"))
                });
            let glsl = emit(false)?;
            if replayed {
                let binding = next_binding(&layout);
                let replay =
                    patch::replay(&glsl, binding, clip.as_ref()).map_err(patch_err(path))?;
                replay_stage = Some((translate(replay, Stage::Compute, path, true)?, binding));
                compiled.push(translate(emit(true)?, *stage, path, false)?);
            } else {
                compiled.push(translate(glsl, *stage, path, false)?);
            }
        }
        fill_offsets(&mut layout, &compiled);
        let replay = replay_stage.map(|(stage, binding)| {
            let mut layout = layout.clone();
            prune_textures(&mut layout, std::slice::from_ref(&stage));
            Box::new(CompiledProgram {
                name: name.clone(),
                stages: vec![stage],
                layout,
                draw_buffers: None,
                consts: Vec::new(),
                replay: None,
                vertex_buffer: Some(binding),
            })
        });
        prune_textures(&mut layout, &compiled);

        let fs_info = prepared
            .iter()
            .find(|(s, ..)| *s == Stage::Fragment)
            .map(|(.., i)| i);
        let draw_buffers = fs_info.and_then(|i| i.draw_buffers.clone());
        let consts = prepared
            .iter()
            .flat_map(|(.., i)| i.consts.iter().cloned())
            .collect();
        Ok(CompiledProgram {
            name,
            stages: compiled,
            layout,
            draw_buffers,
            consts,
            replay,
            vertex_buffer: None,
        })
    }
}

/// Samples with an implicit or biased level of detail take level 0 (M24 task 3): a vertex
/// stage replayed as compute samples as GL's vertex stages do, and Metal kernels can't
/// pick a level themselves.
fn zero_lod(module: &mut naga::Module) {
    let functions = module
        .functions
        .iter_mut()
        .map(|(_, f)| f)
        .chain(module.entry_points.iter_mut().map(|e| &mut e.function));
    for f in functions {
        for (_, e) in f.expressions.iter_mut() {
            if let naga::Expression::ImageSample { level, .. } = e
                && matches!(level, naga::SampleLevel::Auto | naga::SampleLevel::Bias(_))
            {
                *level = naga::SampleLevel::Zero;
            }
        }
    }
}

/// The first binding after the uniform block, every texture and every sampler of `layout`.
fn next_binding(layout: &ProgramLayout) -> u32 {
    layout
        .textures
        .iter()
        .flat_map(|t| [Some(t.texture_binding), t.sampler_binding])
        .flatten()
        .max()
        .map_or(1, |b| b + 1)
}

/// Validates a module; errors are rendered against the patched GLSL.
fn validate(module: &naga::Module, glsl: &str) -> Result<naga::valid::ModuleInfo, String> {
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        // `packHalf2x16`/`unpackHalf2x16` (M24 task 1: Photon's coloured lights, the vertex
        // replay's lightmap decoding). wgpu grants it on Metal, DX12 and Vulkan
        // (`DownlevelFlags::SHADER_F16_IN_F32`).
        naga::valid::Capabilities::default() | naga::valid::Capabilities::SHADER_FLOAT16_IN_FLOAT32,
    )
    .validate(module)
    .map_err(|e| e.emit_to_string(glsl))
}

/// Bindings (group 0) of the resources a compacted module still has.
fn bindings(module: &naga::Module) -> impl Iterator<Item = u32> + '_ {
    module
        .global_variables
        .iter()
        .filter_map(|(_, g)| g.binding.as_ref().map(|b| b.binding))
}

/// Drops textures no stage uses from the layout (listed in `unused_textures`), and the
/// sampler of a texture only read without one.
fn prune_textures(layout: &mut ProgramLayout, stages: &[CompiledStage]) {
    let used: std::collections::BTreeSet<u32> =
        stages.iter().flat_map(|s| bindings(&s.module)).collect();
    let mut unused = Vec::new();
    layout.textures.retain_mut(|t| {
        if !used.contains(&t.texture_binding) {
            unused.push(t.name.clone());
            return false;
        }
        if t.sampler_binding.is_some_and(|b| !used.contains(&b)) {
            t.sampler_binding = None;
        }
        true
    });
    layout.unused_textures = unused;
}

impl CompiledProgram {
    /// Lets textures of the same `kind` share one sampler, so a program fits the
    /// device's samplers per stage (Metal: 16). `kind` says how a texture is sampled
    /// (filter, wrap); textures of one kind end up with the lowest sampler binding of
    /// that kind, every stage's module is rewritten to use it, and unused sampler
    /// variables are removed (ADR 0014 addendum).
    pub fn share_samplers<K: Ord>(
        &mut self,
        kind: impl Fn(&TextureSlot) -> K,
    ) -> Result<(), CompileError> {
        use std::collections::BTreeMap;
        // Sampler binding → the kind's shared binding.
        let mut shared: BTreeMap<K, u32> = BTreeMap::new();
        let mut kinds = Vec::new();
        for t in &self.layout.textures {
            if let Some(b) = t.sampler_binding {
                let k = kind(t);
                let e = shared.entry(k).or_insert(b);
                *e = (*e).min(b);
                kinds.push((b, kind(t)));
            }
        }
        let remap: BTreeMap<u32, u32> = kinds.into_iter().map(|(b, k)| (b, shared[&k])).collect();
        if remap.iter().all(|(a, b)| a == b) {
            return Ok(());
        }
        for t in &mut self.layout.textures {
            if let Some(b) = &mut t.sampler_binding {
                *b = remap[b];
            }
        }
        for stage in &mut self.stages {
            let module = &mut stage.module;
            // Shared binding → the variable that keeps it; others are redirected to it.
            let mut keep: BTreeMap<u32, naga::Handle<naga::GlobalVariable>> = BTreeMap::new();
            let mut redirect = BTreeMap::new();
            for (h, g) in module.global_variables.iter_mut() {
                let Some(binding) = g.binding.as_mut() else {
                    continue;
                };
                let Some(&to) = remap.get(&binding.binding) else {
                    continue;
                };
                match keep.get(&to) {
                    Some(&k) => {
                        redirect.insert(h, k);
                    }
                    None => {
                        binding.binding = to;
                        keep.insert(to, h);
                    }
                }
            }
            if redirect.is_empty() {
                continue;
            }
            let functions = module
                .functions
                .iter_mut()
                .map(|(_, f)| f)
                .chain(module.entry_points.iter_mut().map(|e| &mut e.function));
            for f in functions {
                for (_, e) in f.expressions.iter_mut() {
                    if let naga::Expression::GlobalVariable(h) = e
                        && let Some(to) = redirect.get(h)
                    {
                        *h = *to;
                    }
                }
            }
            naga::compact::compact(module, naga::compact::KeepUnused::No);
            stage.info = validate(module, &stage.glsl).map_err(|e| CompileError::Naga {
                program: self.name.clone(),
                path: stage.path.clone(),
                message: format!("after sharing samplers: {e}"),
            })?;
        }
        Ok(())
    }
}

/// Uniform block offsets and sizes from the compiled modules (std140, as glslang laid it
/// out).
fn fill_offsets(layout: &mut ProgramLayout, stages: &[CompiledStage]) {
    for stage in stages {
        let module = &stage.module;
        let block = module.global_variables.iter().find(|(_, g)| {
            g.space == naga::AddressSpace::Uniform
                && g.binding
                    .as_ref()
                    .is_some_and(|b| b.group == 0 && b.binding == 0)
        });
        let Some((_, g)) = block else { continue };
        let naga::TypeInner::Struct { members, span } = &module.types[g.ty].inner else {
            continue;
        };
        layout.uniform_block_size = *span;
        for m in members {
            let Some(name) = &m.name else { continue };
            if let Some(slot) = layout.uniforms.iter_mut().find(|u| &u.member == name) {
                slot.offset = m.offset;
                slot.size = module.types[m.ty].inner.size(module.to_ctx());
            }
        }
        return;
    }
}
