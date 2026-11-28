# Shader packs (`aktis-sp`)

## Purpose

Render Aktis scenes with existing OptiFine/Iris shader packs (BSL, Complementary, …) by
re-creating their pipeline outside Minecraft.

## Status

**In progress** (M5; plan in `docs/roadmap.md`). Code: the `ShaderPackEngine` and
`ShaderPackSource` stubs, plus the spike census test `tests/pack_census.rs` (task 1, results
below). Nothing renders yet.

## Design (planned)

### Pipeline to emulate

| Stage group | Programs | Notes |
|---|---|---|
| Shadow | `shadow` | Renders the shadow map(s) from the sun's view. |
| Geometry | `gbuffers_terrain`, `gbuffers_water`, `gbuffers_entities`, `gbuffers_skybasic`, … | Fill `colortex*` + depth. Fallback chain when a program is missing (e.g. `gbuffers_water` → `gbuffers_terrain` → `gbuffers_textured`). |
| Deferred | `deferred`, `deferred1…` | Full-screen passes after opaque geometry. |
| Composite | `composite`, `composite1…` | Full-screen post passes. |
| Final | `final` | Writes the output image. |

Also needed: `shaders.properties` (settings, blend modes, custom textures, buffer formats),
pack option menus (`#define` toggles), `colortex0–15`, `depthtex0–2`, `shadowtex0/1`,
`shadowcolor0/1`, and dozens of built-in inputs (`gbufferModelView`, `sunPosition`,
`cameraPosition`, `frameTimeCounter`, `worldTime`, …).

### Shader translation (ADR 0004)

1. **Preprocess:** resolve `#include`, apply pack options as `#define`s, inject Aktis
   declarations.
2. **Patch:** rewrite legacy GLSL (`gl_FragData`, `texture2D`, `gl_ModelViewMatrix`,
   `attribute`/`varying`, built-in inputs) into core-profile GLSL with explicit bindings.
3. **Compile:** glslang (via `shaderc`) → SPIR-V.
4. **Translate:** naga SPIR-V → the backend (MSL on Metal, HLSL/DXIL or SPIR-V on Windows).

Findings from the spike (below) that the design must follow: glslang refuses legacy and
compatibility-profile GLSL for SPIR-V, so step 2 is mandatory, and it is easiest *after*
glslang's preprocessor (no `#ifdef` left to reason about); naga needs separate textures and
samplers; one resource layout is shared by all stages of a program.

### Compatibility strategy

- Test packs in order: BSL → Complementary → others. Keep a compatibility table here.
- Temporal effects (TAA, accumulated clouds) need several warm-up frames per still.
- Iris (LGPL-3.0) is the behavioural reference; no code copied.

## Compatibility table

| Pack | Version | Status | Notes |
|---|---|---|---|
| BSL | v10.1.8 | Compiles (spike) | 59 of 63 `world0` stages reach MSL and HLSL with the spike patch; the 4 others need Distant Horizons, an off-by-default option, or Iris macros. `gbuffers_terrain` builds a Metal render pipeline. No image yet |
| Complementary Reimagined | r5.10 | Census only | 55 of 73 stages with the spike patch (BSL's rules only); not an M5 target |

## Spike results (M5 task 1, 2026-11-28)

`tests/pack_census.rs` (gated by `AKTIS_TEST_SHADERPACK`, see `dev/testing.md`) runs every
`world0` stage of a pack through four modes and prints how far each gets: glslang → naga
SPIR-V parse → naga validation (default capabilities) → MSL → HLSL. A second test builds
`gbuffers_terrain` into a wgpu render pipeline on the real GPU under wgpu's **default**
limits (auto layout, `ShaderSource::Naga`). Results for BSL v10.1.8 on macOS (Metal):

| Mode | Source | glslang target | Result (63 stages) |
|---|---|---|---|
| `raw-vk` | As shipped (`#version 120`) | Vulkan 1.1 | 0: "Desktop shaders for Vulkan SPIR-V require version 140 or higher" |
| `raw-glc` | As shipped | OpenGL 4.5 compatibility | 0: "OpenGL compatibility profile is not supported" (SPIR-V) |
| `v450` | Only `#version 450 core` | Vulkan 1.1 | 0: `varying` no longer supported; loose uniforms not allowed |
| `patched` | `v450` → glslang preprocess → spike patch | Vulkan 1.1 | **59** reach MSL and HLSL |

The whole pack takes ~150 ms through the patched mode (all stages, preprocess to HLSL).
Creating the `gbuffers_terrain` pipeline on Metal (where the MSL is compiled) took 287 ms.

**The spike patch** (crude identifier rewriting on preprocessed text; task 3 replaces it).
Each rule was needed, in this order of discovery:

| # | Rule | Why |
|---|---|---|
| 1 | `#version` → `450 core`; drop leftover directives | glslang has no legacy or compatibility path to SPIR-V |
| 2 | Preprocess first (glslang, includes via callback, `MC_*` macros) | Patching sees only live code; no `#ifdef` bookkeeping |
| 3 | `varying` → `in`/`out`, `attribute` → `in` | Core profile |
| 4 | `texture2D`, `texture2DLod`, `texture2DGradARB`, `texture3D`… → `texture`/`textureLod`/`textureGrad`; sampler `texture` → `gtexture` | `texture` is a function in core GLSL (Iris uses the same name) |
| 5 | `gl_FragData[k]`, `gl_FragColor` → `layout(location = k) out` | Core profile |
| 6 | `gl_Vertex`, `gl_Color`, `gl_MultiTexCoord0–2`, `gl_Normal` → vertex inputs; `gl_ModelViewMatrix`, `gl_ProjectionMatrix`, `gl_NormalMatrix`, `gl_TextureMatrix`, `ftransform()`… → block members | Core profile |
| 7 | Loose uniforms → one `std140` block (binding 0); dropped initialisers | Vulkan GLSL has no default uniform block |
| 8 | Combined samplers → `textureNx` + `sampler` pairs, also as **function parameters** and arguments; rebuilt as `sampler2D(t, s)` only inside texture functions | naga's SPIR-V reader can't load `OpTypeSampledImage` variables (`InvalidId`); glslang only allows the rebuilt pair at the point of use |
| 9 | No `auto_combined_image_sampler` | It silently joins the pairs again |
| 10 | Vertex inputs at fixed locations away from auto-mapped ones (10–15) | `auto_map_locations` doesn't avoid explicit locations (naga: "multiple bindings at location 0") |
| 11 | `shadow2D` → manual compare (`c.z <= texture(…).r`) | naga rejects a depth comparison on an image declared as `texture2D` (GLSL can't declare a depth texture type; "Invalid scalar") |
| 12 | One layout per program: both stages share the block members and the binding of each texture | wgpu's auto layout failed: "derived bind group layout type is not consistent between stages" |

**What still breaks (4 BSL stages):** `dh_terrain.vsh`, `dh_water.vsh` (`dhMaterialId`, a
Distant Horizons input), `shadowcomp.csh` (`lightColorsRGB`, only declared with the
off-by-default `MULTICOLORED_BLOCKLIGHT`), `gbuffers_skybasic.vsh` (`MC_RENDER_STAGE_STARS`,
a macro Iris defines). Complementary adds `gl_Fog`, `gl_VertexID`, `renderStage`, DH
uniforms and Colorwheel (`clrwl_*`) programs.

**Numbers that matter for the design:** BSL's `gbuffers_terrain` program uses 37 loose
uniforms and 5 samplers; the most texture-heavy stage (`gbuffers_water.fsh`) binds 8
textures and 8 samplers, within wgpu's default 16 + 16 (Metal allows only 16 samplers per
stage, so the engine should share samplers). Varying locations matched between stages only
because BSL declares them in the same order in both; the patcher must assign them by name.
Remaining `gl_*` names left untouched in BSL: `gl_Position`, `gl_FragCoord`,
`gl_GlobalInvocationID` (all valid in core GLSL).

## Open questions

- Shadow comparison: manual compare (spike, loses hardware PCF) or a depth image type fixed
  up after naga parses the SPIR-V? (Default: manual compare in M5, which has no shadow pass;
  revisit with the M6 shadow pass.)
- `MC_VERSION` for 26.x: the spike defines `12111`; what does current Iris define for the new
  version scheme? (Default: check in task 2 and copy Iris's behaviour.)
- How to expose a pack's option menu in Aktis's simple UI?
- Fallback plan: an optional Fabric + Iris backend controlled by Aktis, if emulation stalls?
