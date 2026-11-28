# Shader packs (`aktis-sp`)

## Purpose

Render Aktis scenes with existing OptiFine/Iris shader packs (BSL, Complementary, …) by
re-creating their pipeline outside Minecraft.

## Status

**In progress** (M5; plan in `docs/roadmap.md`). Working: loading a pack (task 2, "Loading"
below): files, dimension folders, options, `shaders.properties`, programs with fallbacks and
enables, the standard macros. Also the spike census test `tests/pack_census.rs` (task 1,
"Spike results"). The engine is still the `ShaderPackEngine` / `ShaderPackSource` stub;
nothing compiles in the library or renders yet.

## Loading (M5 task 2, working)

```text
ShaderPack::open(path, &Environment)   .zip or folder → files below shaders/ (in memory)
  ├─ dimensions()        dimension.properties (standard macros only) or world0/-1/1
  ├─ options()           OptionSet::discover over program files + their #includes
  ├─ properties()        shaders.properties, preprocessed with macros + option defaults
  └─ programs(dim)       ProgramSet: programs of the dimension's folder, enables, fallbacks
```

| Piece | Rule |
|---|---|
| Files | `shaders/` at the top of the zip/folder or one folder down (`MyPack/shaders/`); everything below it is kept in memory (BSL: 292 files, opened in 4.5 ms). Unsafe zip paths (`..`) are skipped; more than 20 000 files or 512 MiB is `PackError::TooLarge`; no `shaders/` is `PackError::NoShaders`. Shader text is read as UTF-8 (lossy), properties files as ISO-8859-1 |
| Includes | `#include "/abs"` from `shaders/`, `"rel"` from the including file's folder, `.`/`..` applied (`ShaderPack::resolve_include`, `includes`) |
| Dimensions | `dimension.<folder> = <ids…>`, `*` = any; folders that don't exist are ignored. Without the file: `world0` → overworld and `*`, `world-1` → nether, `world1` → end. `dimension_folder(id)`: the id's folder, else `*`'s, else the root `""`. A dimension folder replaces the root programs completely (no merging, as in Iris) |
| Programs (`programs`) | Stage files `<name>.vsh/.fsh/.gsh/.tcs/.tes/.csh` directly in the folder, grouped by name. Kinds: single programs (`PROGRAMS`, with fallbacks), passes `setup`, `begin`, `shadowcomp`, `prepare`, `deferred`, `composite` with index 0 = bare name and 1–99, and unknown names (ignored, e.g. Colorwheel's `clrwl_*`). Usable = enabled and vertex + fragment (or compute). `resolve(name)` walks the fallback chain; `passes(group)` lists usable passes in index order |
| Enables | `program.<folder>/<name>.enabled`, else `program.<name>.enabled`: an expression over the options (on = 1, off = 0), e.g. `TAA && !RETRO_FILTER`; no key = enabled |
| Options (`options`) | OptiFine/Iris line rules (table in `options.rs`): boolean `#define` (on) / `//#define` (off), value `#define NAME v // [a b c]`, `const int/float/bool` for Iris's fixed list of const names. A boolean `#define` needs an `#ifdef`/`#ifndef` reference somewhere; conflicting declarations are dropped as ambiguous. Defaults only for now |
| Properties (`properties`) | Java properties (`=`/`:` separators, `\` continuations, `#`/`!` comments) after a C-style preprocessor (`#if/#ifdef/#ifndef/#elif/#else/#endif/#define/#undef`, C expressions with `defined`). Every entry is kept in order; typed so far: `program.*.enabled`, `uniform.*` / `variable.*` (custom uniforms, expressions stored as text), `with_prefix("texture.")` etc. |

### Programs and fallbacks

| Program | Falls back to |
|---|---|
| `shadow_solid`, `shadow_cutout`, `shadow_water`, `shadow_entities`, `shadow_block` | `shadow` |
| `shadow_lightning` | `shadow_entities` |
| `gbuffers_line`, `gbuffers_textured`, `gbuffers_skybasic` | `gbuffers_basic` |
| `gbuffers_textured_lit`, `gbuffers_skytextured`, `gbuffers_clouds`, `gbuffers_beaconbeam`, `gbuffers_armor_glint`, `gbuffers_spidereyes` | `gbuffers_textured` |
| `gbuffers_terrain`, `gbuffers_item`, `gbuffers_entities`, `gbuffers_particles`, `gbuffers_hand`, `gbuffers_weather` | `gbuffers_textured_lit` |
| `gbuffers_terrain_solid`, `gbuffers_terrain_cutout`, `gbuffers_damagedblock`, `gbuffers_block`, `gbuffers_water` | `gbuffers_terrain` |
| `gbuffers_block_translucent` | `gbuffers_block` |
| `gbuffers_entities_translucent`, `gbuffers_lightning`, `gbuffers_entities_glowing` | `gbuffers_entities` |
| `gbuffers_particles_translucent` | `gbuffers_particles` |
| `gbuffers_hand_water` | `gbuffers_hand` |
| `dh_water`, `dh_generic` | `dh_terrain` |
| `shadow`, `gbuffers_basic`, `dh_terrain`, `dh_shadow`, `final` | — |

### Standard macros (`macros`)

What Iris 1.11.4 defines, re-implemented (Iris is the behavioural reference, no code copied):

| Macro | Value in Aktis |
|---|---|
| `MC_VERSION` | From `Environment::minecraft_version`: `major` + minor and patch padded to 2 digits: 26.3 → `260300`, 1.21.4 → `12104` |
| `IRIS_VERSION` | `11104` (1.11.4, same format) |
| `MC_GL_VERSION`, `MC_GLSL_VERSION` | `460` (Aktis isn't OpenGL; Iris reports the driver's) |
| `MC_OS_MAC` / `MC_OS_WINDOWS` / `MC_OS_LINUX` | By build target |
| `MC_GL_VENDOR_OTHER`, `MC_GL_RENDERER_OTHER` | Always (no GL driver to ask) |
| `IS_IRIS`, `IRIS_REQUIRES_SEPARATE_ENTITY_DRAWS`, `MC_NORMAL_MAP`, `MC_SPECULAR_MAP` | Defined |
| `MAX_COLOR_BUFFERS` 16, `MC_MIPMAP_LEVEL` 4, `MC_RENDER_QUALITY` 1.0, `MC_SHADOW_QUALITY` 1.0, `MC_HAND_DEPTH` 0.125 | As Iris |
| `DH_BLOCK_UNKNOWN` … `DH_BLOCK_ILLUMINATED` | 0–15 |
| `MC_RENDER_STAGE_<NAME>` | Index in Iris's order: NONE 0, SKY, SUNSET, CUSTOM_SKY, SUN, MOON, STARS 6, VOID, TERRAIN_SOLID 8, TERRAIN_CUTOUT_MIPPED, TERRAIN_CUTOUT, ENTITIES 11, BLOCK_ENTITIES, DESTROY, OUTLINE, DEBUG, HAND_SOLID 16, TERRAIN_TRANSLUCENT 17, TRIPWIRE, PARTICLES, CLOUDS 20, RAIN_SNOW, WORLD_BORDER, HAND_TRANSLUCENT 23 |
| Not defined | `MC_GL_ARB_*` extensions, mod macros (`DISTANT_HORIZONS`, …), `IRIS_HAS_TRANSLUCENCY_SORTING`, `IRIS_TAG_SUPPORT`, `MC_TEXTURE_FORMAT_*` (until Aktis does what they promise) |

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
| BSL | v10.1.8 | Loads; compiles (spike) | Loader: 32 programs in `world0`, 385 options, 17 custom uniforms; composite2/3 and shadowcomp off at defaults. With the standard macros 60 of 63 `world0` stages reach MSL and HLSL (spike patch); the 3 others are Distant Horizons programs and the disabled `shadowcomp`. `gbuffers_terrain` builds a Metal render pipeline. No image yet |
| Complementary Reimagined | r5.10 | Loads; census only | Loader: overworld through `*` → `world0`, 411 options, 31 custom uniforms, Colorwheel programs ignored. 55 of 73 stages with the spike patch (BSL's rules only); not an M5 target |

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
- Options defined in the program files themselves (BSL's `#define FSH`, `#define OVERWORLD`)
  are discovered as on/off options, as Iris's line rules also do; they reach the properties
  preprocessor as defined macros. (Default: keep, matching Iris.)
- A boolean `#define` counts as an option if any scanned file `#ifdef`s it; Iris checks per
  program after includes. (Default: keep the simpler rule until a pack differs.)
- `MC_GL_VERSION` 460 makes packs pick their newest GLSL paths, some of which may use
  features Aktis can't translate. (Default: keep 460; revisit if a pack breaks on it.)
- Buffer formats (`const int colortex0Format = …`, often inside a comment) and
  `DRAWBUFFERS`/`RENDERTARGETS` comments depend on the preprocessed program source, and
  glslang's preprocessor drops comments. (Default: task 3 turns them into `#pragma` lines
  before preprocessing so they survive.)
- How to expose a pack's option menu in Aktis's simple UI?
- Fallback plan: an optional Fabric + Iris backend controlled by Aktis, if emulation stalls?
