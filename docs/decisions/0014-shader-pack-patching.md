# 0014: Pack GLSL is patched by tokens after glslang's preprocessor, into GL-convention core GLSL

- **Status:** Accepted (M5 task 3)
- **Date:** 2026-11-28

## Context

ADR 0004 chose GLSL → SPIR-V (glslang via `shaderc`) → naga, with a patch step that turns
pack GLSL into core GLSL with explicit bindings. The M5 spike (`shader-packs.md` → "Spike
results") showed what that step must handle. glslang refuses legacy (`#version 120`) and
compatibility-profile GLSL for SPIR-V. Vulkan GLSL has no loose uniforms. naga's SPIR-V
reader can't load combined image-samplers, and it rejects depth comparisons on an image
declared as `texture2D`, which is the only depth image GLSL can declare. wgpu needs one
bind-group layout per pipeline, so a program's stages must agree on bindings and on varying
locations. Packs are written for OpenGL: clip-space z from −w to w, a lower-left
`gl_FragCoord` origin, and textures stored bottom-up. Packs also keep directives in comments
(`DRAWBUFFERS`, buffer formats), which the preprocessor drops.

## Decision

1. **Preprocess first, then patch by tokens.** Every source file first goes through a
   pre-pass that lifts directive comments into `#pragma aktis_directive x_<hex>` lines. A
   comment on lines of its own is replaced in place, so line numbers don't change. Then
   glslang's preprocessor runs with the standard macros and the includes, and keeps `#line`
   with file names. The patcher works on the result: a tokenizer, a global-statement
   splitter and a small declaration parser. It has no full GLSL parser: glslang does the
   real parsing afterwards and reports errors at the pack's file and line.
2. **One layout per program**, built from all its stages before any stage is written:
   - one `std140` block (group 0, binding 0) with every loose uniform the stages declare,
     built-in matrices first; `bool` uniforms are stored as `int` with a global
     `bool x = member != 0`;
   - each texture gets a texture binding and its own sampler binding (images get one);
   - vertex inputs at fixed locations by meaning (`gl_Vertex`/`vaPosition` 0, colour 1,
     uv 2, lightmap 3, normal 4, `mc_Entity` 6, `mc_midTexCoord` 7, `at_tangent` 8, …;
     unknown ones from 11);
   - varyings get locations by name (vertex outputs first, in declaration order).

   Uniform offsets are read back from the naga module, so the engine fills the block by
   name.
3. **Samplers are split** into `textureNx name_t` + `sampler name_s`. That also applies to
   function parameters and arguments. The pair is rebuilt (`sampler2D(t, s)`) only as the
   argument of a texture function.
4. **Shadow compares are done by hand** (`c.z <= texture(…).r`, with `vec4` and `float`
   variants for `shadow2D` and `texture(sampler2DShadow, …)`). This loses hardware 2×2
   filtering. M5 has no shadow pass, so the results don't matter yet; M6 revisits it.
5. **GL conventions are kept.** The pack's vertex `main` is renamed. A new `main` calls it,
   then sets `gl_Position.y = -gl_Position.y` and `z = (z + w) / 2`. naga's own coordinate
   flip is off. As a result:
   - every colour and depth buffer is stored bottom-up, exactly as in GL;
   - `gl_FragCoord`, texture coordinates and depth values mean what the pack expects;
   - triangle winding flips, so the engine culls with clockwise front faces;
   - the final image is flipped once, on display and export.

## Consequences

- BSL v10.1.8: 29 of 32 `world0` programs compile to MSL and HLSL, including every program
  its default pipeline uses. The other three are the Distant Horizons programs and the
  disabled `shadowcomp`. `gbuffers_terrain` builds a Metal pipeline under wgpu's default
  limits. Complementary r5.10: 28 of 33.
- Errors point at pack files (`program/dh_terrain.glsl:332`), because `#line` survives and
  directive lifting never shifts lines in place.
- The patcher only understands global declarations and call nesting. Anything it can't
  handle it rejects with a message rather than guessing: sampler arrays, `bool` uniform
  arrays, interface blocks, a non-constant `gl_FragData[i]`, geometry and tessellation
  stages.
- Shadowing of sampler names is tracked per function, not per block.
- One sampler per texture can exceed Metal's 16 samplers per stage on heavy packs. BSL's
  worst stage uses 8. Shared samplers come when a pack needs them (they did: see the
  addendum).
- Task 7 must use clockwise front faces and flip the final image.

## Alternatives considered

- **A GLSL syntax tree** (Iris uses one, glsl-transformer). It would be more exact, but it
  is a big dependency or a lot of work. Rust crates such as `glsl-lang` would have to parse
  legacy and compatibility GLSL and keep `#line`. Preprocessing first removed most of the
  need.
- **Patching before preprocessing.** Every rule would have to reason about `#ifdef`
  branches, and uniforms declared in different branches would collide.
- **glslang's OpenGL or compatibility target, or "relaxed" Vulkan rules.** The SPIR-V target
  rejects the compatibility profile, and `shaderc` 0.10 doesn't expose glslang's relaxed
  mode.
- **Fixing depth image types after naga parses the module**, instead of manual compares.
  Possible later, but naga's module would need rewriting by hand.
- **naga's `adjust_coordinate_space` flip only.** It flips y but leaves z in −w..w, and the
  y flip is clearer when the patch does it.
- **A fixed uniform block for all programs.** One buffer could serve every program, but the
  layout would have to list every built-in in advance. Per-program blocks with reflected
  offsets let the engine fill by name.

## Addendum (2026-11-30, M6 task 1): unused textures dropped, samplers shared

Complementary r5.10 declares the same 24 textures in every program (one shared header), so
"one sampler per texture" asked for 24 samplers per stage and Metal allows 16. Two changes,
both after naga has parsed the stages:

1. **Unused resources are dropped.** Each stage's module is compacted
   (`naga::compact::compact`, `KeepUnused::No`): what the entry point never reaches goes,
   including functions nobody calls. A texture no stage still binds leaves
   `ProgramLayout::textures` (it's listed in `unused_textures`; Iris's `gdepth` format rule
   still sees it), and a texture only read without a sampler (`texelFetch`, `textureSize`)
   loses its sampler binding.
2. **Samplers are shared by kind.** `CompiledProgram::share_samplers(kind)` takes how each
   texture is sampled (the runner's kinds: atlas, nearest + clamp, linear + clamp, linear +
   repeat). Textures of one kind get the lowest sampler binding of that kind; in each
   module the kind's first sampler variable keeps it, expressions using the others are
   pointed at it, and the module is compacted and validated again.

The patcher is unchanged: it still emits one sampler per texture, since the sampler state
depends on things only the runner knows (buffer formats, device features). Results: BSL's
image is byte-identical (day and night), its worst program binds 8 textures with 4
samplers; every Complementary program fits (at most 14 textures, 4 samplers).

Rejected: deciding sampler kinds in the patcher (would need the runner's format and
feature decisions at compile time) and giving several sampler variables the same binding
(backends would declare the same slot twice).
