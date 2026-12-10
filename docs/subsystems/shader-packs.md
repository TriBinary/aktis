# Shader packs (`aktis-sp`)

## Purpose

Render Aktis scenes with existing OptiFine/Iris shader packs (BSL, Complementary, …) by
re-creating their pipeline outside Minecraft.

## Status

**Working** (M5 MVP, M6 compatibility; plans and results in `docs/roadmap.md`). BSL
v10.1.8 renders with shadows and Complementary Reimagined r5.10 renders. The parts:

- a pack is loaded ("Loading") and its programs compiled to naga ("Compiling");
- the world is turned into pack geometry ("Geometry") and every uniform is filled
  ("Uniforms");
- the pipeline runs in Iris's order ("Pipeline runner", "Sky", "Shadow pass") with the
  pack's custom textures ("Custom textures");
- the engine drives it from the app ("Engine").

Compute passes and images run (M19 task 2, ADR 0042; see "Compute passes and images").
Raw and resource-location custom textures load (M19 task 3; see "Custom textures").
`dh_shadow` draws far terrain into the shadow map (M19 task 4; see "Distant Horizons").
Entities, props, block entities and beacon beams draw with `gbuffers_entities`,
`gbuffers_block`, `gbuffers_beaconbeam` and their translucent and shadow programs (M19 task
5a; see "Entities and block entities").
The scene's clouds draw with `gbuffers_clouds` (M19 task 5b; see "Sky" → Clouds).
The scene's rain and snow draw with `gbuffers_weather` (M19 task 5c, ADR 0043; see "Sky" →
Weather). Not yet: hand and particle programs, shadow culling. See "Compatibility
table" and "Performance". Pack options can be changed (M19 task 1, ADR 0041; see
"Options"). `PackMesh::heap_bytes()` and
`ShaderPackRenderer::world_gpu_bytes()` count the pack geometry's memory (M8 task 1:
209 bytes per quad, the largest per-chunk cost; see far-terrain.md → "Measurements").
Pack geometry is kept only while the engine
is in use (M8 task 2a, ADR 0020): `ShaderPackRenderer::clear_world()` frees the vertex and
index buffers and keeps programs, targets and atlas; the app's build meshes the world itself
(see [app.md → Shader packs](app.md#shader-packs)). Far terrain is drawn through the pack's
Distant Horizons programs (`dh_terrain`, `dh_water`) as Iris does with Distant Horizons (M8
task 8, see "Distant Horizons"; [far-terrain.md](far-terrain.md), ADR 0019).
Water (M13): packs get the flowing-water and flowing-lava textures on sloped and side faces
through the shared mesh; Aktis's waves, water plane, clarity and murk are not passed to
packs (they draw their own water in `gbuffers_water`).
Props (M17 task 4, ADR 0037): entity quads (`mc_Entity` −1) drawn with the world's entities
(`entityId` of `minecraft:player` / `minecraft:armor_stand` since M19 task 5); see "Engine"
→ Props.
Clip box (M18 task 3, ADR 0039): the compiler injects a discard into terrain, water, `dh_*`
and shadow programs (rule 16 under "Compiling"); `aktis_ClipMin`/`aktis_ClipMax` are filled
each frame.
M24: Iris feature flags (`IRIS_FEATURE_*`, see "Iris feature flags"), `mc_chunkFade` and
`at_midBlock.w`; image writes in shadow vertex stages run through a compute replay (ADR
0054, see "Vertex replay"), so BSL's and Complementary's coloured block light work; Photon
v1.4, Sildur's Vibrant v2.02 and Complementary Unbound r5.10.1 build and render (see
"Compatibility table").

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
| Programs (`programs`) | Stage files `<name>.vsh/.fsh/.gsh/.tcs/.tes/.csh` directly in the folder, grouped by name. Kinds: single programs (`PROGRAMS`, with fallbacks), passes `setup`, `begin`, `shadowcomp`, `prepare`, `deferred`, `composite` with index 0 = bare name and 1–99, and unknown names (ignored, e.g. Colorwheel's `clrwl_*`). Usable = enabled and vertex + fragment. `.csh` files are kept apart in `computes`, by file stem (M19 task 2): `computes_for(name)` gives a pass's compute programs in run order and `pass_indices(group)` the indices with a full-screen or compute program. `resolve(name)` walks the fallback chain; `passes(group)` lists usable full-screen passes in index order |
| Enables | `program.<folder>/<name>.enabled`, else `program.<name>.enabled`: an expression over the options (on = 1, off = 0), e.g. `TAA && !RETRO_FILTER`; no key = enabled |
| Options (`options`) | OptiFine/Iris line rules (table in `options.rs`): boolean `#define` (on) / `//#define` (off), value `#define NAME v // [a b c]`, `const int/float/bool` for Iris's fixed list of const names. A boolean `#define` needs an `#ifdef`/`#ifndef` reference somewhere; conflicting declarations are dropped as ambiguous. Values other than the defaults: see "Options" |
| Properties (`properties`) | Java properties (`=`/`:` separators, `\` continuations, `#`/`!` comments) after a C-style preprocessor (`#if/#ifdef/#ifndef/#elif/#else/#endif/#define/#undef`, C expressions with `defined`). Every entry is kept in order; typed so far: `program.*.enabled`, `uniform.*` / `variable.*` (custom uniforms, expressions stored as text), `with_prefix("texture.")` etc. Custom textures and blends are read by the runner (`runner::custom`, `buffer_blends`) |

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
| `MC_OS_WINDOWS` / `MC_OS_LINUX` / `MC_OS_UNKNOWN` | By build target. Nothing on macOS (M24 task 2): `MC_OS_MAC` workarounds are for Apple's OpenGL, and Complementary turns coloured light off with it |
| `IRIS_FEATURE_<X>` | Only for flags the pack lists in `iris.features.required/optional` that Aktis supports (see "Iris feature flags") |
| `MC_GL_VENDOR_OTHER`, `MC_GL_RENDERER_OTHER` | Always (no GL driver to ask) |
| `IS_IRIS`, `IRIS_REQUIRES_SEPARATE_ENTITY_DRAWS`, `MC_NORMAL_MAP`, `MC_SPECULAR_MAP` | Defined |
| `MAX_COLOR_BUFFERS` 16, `MC_MIPMAP_LEVEL` 4, `MC_RENDER_QUALITY` 1.0, `MC_SHADOW_QUALITY` 1.0, `MC_HAND_DEPTH` 0.125 | As Iris |
| `DH_BLOCK_UNKNOWN` … `DH_BLOCK_ILLUMINATED` | 0–15 |
| `MC_RENDER_STAGE_<NAME>` | Index in Iris's order: NONE 0, SKY, SUNSET, CUSTOM_SKY, SUN, MOON, STARS 6, VOID, TERRAIN_SOLID 8, TERRAIN_CUTOUT_MIPPED, TERRAIN_CUTOUT, ENTITIES 11, BLOCK_ENTITIES, DESTROY, OUTLINE, DEBUG, HAND_SOLID 16, TERRAIN_TRANSLUCENT 17, TRIPWIRE, PARTICLES, CLOUDS 20, RAIN_SNOW, WORLD_BORDER, HAND_TRANSLUCENT 23 |
| `DISTANT_HORIZONS` | Defined while far terrain is drawn (`Environment::distant_horizons`, M8 task 8), for every program |
| Not defined | `MC_OS_MAC`, `MC_GL_ARB_*` extensions, mod macros (`DISTANT_HORIZONS_TEXTURES`, …), `IRIS_HAS_TRANSLUCENCY_SORTING`, `IRIS_TAG_SUPPORT`, `MC_TEXTURE_FORMAT_*` (until Aktis does what they promise) |

### Iris feature flags (M24 task 2, working)

As Iris 1.11.4 (re-implemented): `shaders.properties` is read once, then again with
`IRIS_FEATURE_<X>` defined for each flag of `iris.features.required` and
`iris.features.optional` (names upper-cased, split on spaces and commas) that Aktis
supports, so both the properties and every program see them (`ShaderPack::macros`).

| | |
|---|---|
| Supported (`macros::SUPPORTED_FEATURES`) | `BLOCK_EMISSION_ATTRIBUTE`, `COMPUTE_SHADERS`, `CUSTOM_IMAGES`, `ENTITY_TRANSLUCENT`, `FADE_VARIABLE`, `HIGHER_SHADOWCOLOR`, `PER_BUFFER_BLENDING` |
| Missing required flag | `ShaderPack::missing_features()`; building the renderer fails with `CompileError::MissingFeatures` ("the pack needs features Aktis doesn't support: …") |
| Missing optional flag | Left undefined (the pack takes its fallback) |
| `FADE_VARIABLE` | `mc_chunkFade` = 1 (chunks are always faded in) |
| `BLOCK_EMISSION_ATTRIBUTE` | `at_midBlock.w` = the quad's light emission 0–15 (always filled, see "Geometry") |
| Not supported | `SSBO` (`bufferObject.N`; Unbound's world-space reflections stay off), `CUSTOM_TEXTURE_NAME`, `SEPARATE_HARDWARE_SAMPLERS` and newer ones |

Packs: BSL asks for `CUSTOM_IMAGES` and `FADE_VARIABLE` (optional), Complementary for
`CUSTOM_IMAGES` (its coloured lighting needs it), Photon for `CUSTOM_IMAGES` and
`ENTITY_TRANSLUCENT`; Sildur's for none.

## Options (M19 task 1, working)

A pack's options can be changed (ADR 0041). OptiFine's documented format, with Iris as the
behavioural reference (re-implemented, no code copied).

```text
ShaderPack::set_option_values(&values)   or with_option_values(values)
  ├─ OptionSet::clean        known options, valid values, only those ≠ default
  ├─ OptionSet::rewrite      each scanned file that declares a changed option, line by line
  └─ shaders.properties      read again with the new macros (enables, textures, menu)
ShaderPack::menu() → OptionMenu   screens, sliders, profiles, labels
```

| Piece | Rule |
|---|---|
| Values (`OptionValues`) | Name → text; `"true"`/`"false"` for on/off options (also accepted: `on`/`off`, `1`/`0`). A value option takes only the values of its `[ ]` list. Unknown names and invalid values are dropped with a log line |
| Rewriting (`OptionSet::rewrite`) | Only lines the discovery rules count as declarations: an on/off `#define` gains or loses its leading `//` (indent and comment kept), a value `#define` or `const` gets the new value in place. CRLF line ends are kept. `ShaderPack::text` serves rewritten files, so compiling and `const` directives (`shadowMapResolution`, …) see the values; `ShadowSettings` takes an option's current value |
| Macros | `defines()` holds the current values, for `shaders.properties`, `block.properties` and `program.*.enabled` |
| Screens (`menu`) | `screen = …` is the main screen, `screen.<NAME> = …` the others. Items: an option name, `[NAME]` (a link; dropped if that screen doesn't exist), `<empty>`, `<profile>`, `*` (every option on no screen, by name). Names that aren't options are dropped. Without `screen` the main screen lists every option by name. `screen.*.columns` is ignored |
| Sliders | `sliders = …`: value options shown as sliders over their allowed values |
| Profiles | `profile.<NAME> = A !B C:v D=v profile.OTHER` (`A` on, `B` off, `C`/`D` set, `OTHER` first; 16 levels at most), in file order. The current profile is the first whose values all match (else "Custom"); applying one sets its values and keeps the others |
| Labels (`menu::Lang`) | `lang/en_us.lang` (any case): `option.X`, `option.X.comment` (tooltip), `screen.X`, `value.X.v`, `profile.X`; `§` colour codes dropped. Missing labels show the raw name. `ShaderPack::menu_for(code)` (M23 task 5) reads `lang/<code>.lang` too, its labels over the English ones; the app passes `zh_cn` when the UI is Chinese |
| Iris's file | `options::parse_iris_options` reads `shaderpacks/<pack>.txt` (`NAME=value`); the app seeds a project's values from it once (see [app.md → Shader packs](app.md#shader-packs)) |

Tests: unit tests of values, cleaning, rewriting (every declaration kind, CRLF, nothing
when unchanged), Iris's file, screens (links, `*`, unknown names, sliders), profiles
(includes, a loop, matching, applying) and labels; `pack_load.rs` →
`option_values_rewrite_sources_and_reread_properties` (rewritten files, enables and
properties follow, back to the defaults); `compile_rules.rs` →
`option_values_change_the_compiled_program` (an on/off and a value option decide which
uniforms the compiled program has).

Real packs (`pack_census.rs` → `option_menu_of_the_pack`, release, M5 Max, 2026-12-06):

| Pack | Screens | Items | Sliders | Profiles | Labelled | Profiles applied |
|---|---|---|---|---|---|---|
| BSL v10.1.8 | 67 | 630 | 251 | 5 (Minimum … Ultra) | 364 of 385 options | Each reads back as the current profile; enabled programs 25 (Minimum) to 29 (High = the defaults), all compile |
| Complementary r5.10 | 51 | 541 | 163 | 8 (Potato … Complementary) | 312 of 411 | Each reads back as current; 27–29 programs, all compile except `dh_terrain`/`dh_water` (no `DISTANT_HORIZONS` in the census, as before) |

Every screen of both packs is reachable from the main screen.

## Compiling (M5 task 3, working)

`ProgramCompiler::new()` once, then `compile(&pack, &program_source)` →
`CompiledProgram { stages, layout, draw_buffers, consts }` (ADR 0014):

```text
raw source ─directives::lift─▶ glslang preprocess (standard macros, includes, #line kept)
  ─patch::prepare─▶ renames + StageInfo ─build_layout (all stages)─▶ ProgramLayout
  ─patch::emit─▶ core GLSL 4.50 ─glslang─▶ SPIR-V ─naga (no coordinate flip)─▶ validate
  ─compact (drop what main never reaches)─▶ validated Module ─▶ unused textures leave the layout
```

The runner then calls `CompiledProgram::share_samplers(kind)`: textures sampled the same
way share one sampler (ADR 0014 addendum, M6 task 1).

BSL v10.1.8: all 32 `world0` programs in ~200 ms (preprocess to HLSL); each Metal pipeline
then compiles in ~0.3 s (task 7 builds them once per pack).

**Program layout** (`compile::ProgramLayout`, shared by vertex and fragment):

| Part | Rule |
|---|---|
| `uniforms` | One `std140` block at group 0, binding 0. Used legacy built-ins first (`gl_ModelViewMatrix`, `gl_ProjectionMatrix`(+`Inverse`), `gl_ModelViewProjectionMatrix`, `gl_NormalMatrix` (mat3), `gl_TextureMatrix` (mat4[8]), `gl_Fog.*`), then the pack's loose uniforms in declaration order. `name` is what the engine fills (`viewWidth`, `gl_Fog.color`), `offset` / `size` come from naga; `bool` → `int` member (`is_bool`); initialisers kept in `default` |
| `textures` | In declaration order from binding 1: a sampler takes two bindings (`texture_binding`, `sampler_binding`), an image one. `ty` is the declared type (`sampler2DShadow`, `usampler3D`, `image2D`). After compiling, textures no stage reaches are dropped (names in `unused_textures`) and a texture only read with `texelFetch`/`textureSize` has no sampler; `share_samplers` then points textures of one kind at one sampler binding |
| `vertex_inputs` | Fixed locations by meaning: 0 `gl_Vertex`/`vaPosition`, 1 `gl_Color`/`vaColor`, 2 `gl_MultiTexCoord0`/`vaUV0`, 3 `gl_MultiTexCoord1`/`gl_MultiTexCoord2`/`vaUV2` (lightmap), 4 `gl_Normal`/`vaNormal`, 5 `vaUV1`, 6 `mc_Entity`, 7 `mc_midTexCoord`, 8 `at_tangent`, 9 `at_midBlock`, 10 `at_velocity`, other attributes from 11 (all < 16). Two names for one slot is an error |
| `varyings` | Location by name: vertex outputs in declaration order, then built-in varyings (`gl_FrontColor`/`gl_Color`, `gl_TexCoord[k]`, `gl_FogFragCoord`), then fragment-only inputs; matrices and arrays take several, a struct one per member. A fragment input no vertex output feeds is in `unfed_varyings` (a private global, zero, M24 task 1) |
| `fragment_outputs` | `gl_FragData[k]` / `gl_FragColor` → location k; declared `out`s keep their `layout(location)` (one without is location 0) |
| `draw_buffers` | Last active `DRAWBUFFERS:<digits>` or `RENDERTARGETS: a,b` of the fragment stage: output location i → colour buffer `draw_buffers[i]` |
| `consts` | `const` declarations in active code and in directive comments (`colortex0Format`, `shadowMapResolution`, …), last one wins in `const_value` |

**Patcher rules** (`compile/patch.rs`; each has a test in `tests/compile_rules.rs` or the
unit tests):

| # | Rule | Why |
|---|---|---|
| 1 | Directive comments → `#pragma aktis_directive x_<hex>` before preprocessing; in place when the comment has its lines to itself, else after the line plus `#line` | The preprocessor drops comments; in-place keeps line numbers exact even in inactive branches |
| 2 | `#version` → `450 core` before preprocessing; `#version`/`#extension` dropped after it (lines kept); `#line` kept with `GL_GOOGLE_cpp_style_line_directive` | glslang has no legacy path to SPIR-V; errors name pack files |
| 3 | `varying` → `out`/`in`, `attribute` → `in` | Core profile |
| 4 | `texture2D`, `texture3D`, `textureCube`, `*Lod`, `*Grad(ARB/EXT)`, `texture2DProj(Lod)`, `texelFetch2D/3D`, `textureSize2D` → core names; a sampler called `texture` → `gtexture` | Core profile (Iris uses the same name) |
| 5 | Legacy inputs, matrices, `gl_Fog.*`, `ftransform()`, `gl_FrontColor`/`gl_Color`, `gl_TexCoord[k]`, `gl_FogFragCoord`, `gl_FragData[k]`, `gl_FragColor` → declared inputs, block members, varyings and outputs | Core profile |
| 6 | Loose uniforms → the program block; opaque ones → explicit bindings | Vulkan GLSL has no default uniform block; wgpu needs one layout per pipeline |
| 7 | Samplers split into texture + sampler, also as function parameters (definitions and prototypes) and arguments; rebuilt only inside texture functions; names hidden by a parameter, a local `float name` or a `.name` field are left alone | naga can't load combined samplers |
| 8 | `shadow2D(Lod)` and `texture(Lod)` on a shadow sampler → manual compare helpers, all through `aktis_shadow_cmp`: one texel, or GL's 2×2 filter when the `aktis_shadow_filter` specialization constant (id `SHADOW_FILTER_CONSTANT`, a naga override) is on (ADR 0017) | naga rejects depth compares on `texture2D` |
| 9 | Explicit locations for every input, varying and output (no glslang auto-mapping) | Auto-mapping ignores explicit locations and differs between stages |
| 10 | Vertex `main` → `aktis_main`, new `main` flips y and maps z to 0..w | GL conventions kept: buffers bottom-up, `gl_FragCoord` and depth as in GL (ADR 0014) |
| 11 | `gl_Vertex` → `(aktis_Vertex + vec4(chunkOffset, 0.0))` (also inside `ftransform()`); `chunkOffset` becomes a built-in block member | Pack vertices are mesh-relative; Iris's `gl_Vertex` is camera-relative and packs use it as such (ADR 0016) |
| 12 | Fragment `main` → `aktis_main`, new `main` calls it, then (with `ProgramOptions::alpha_test`) discards when output 0's alpha is below the reference | Iris's alpha test for cutout terrain (0.1) and `alphaTest.<program>` |
| 13 | `modf(x, i)`, `frexp(x, e)` → helpers `aktis_modf` (`trunc`) and `aktis_frexp` (`log2`/`exp2`, normalised to 0.5 ≤ \|m\| < 1), float and vec2–4 overloads (M6 task 2) | glslang emits `ModfStruct`/`FrexpStruct`, whose result types naga's SPIR-V reader leaves unregistered ("Special type is not registered"); Complementary's cloud coordinates use `modf` |
| 14 | Iris core uniforms (`modelViewMatrix`, `projectionMatrix`, their inverses, `normalMatrix`, `textureMatrix`, `chunkOffset`) and vertex attributes (`vaPosition`, `vaColor`, `vaUV0/1/2`, `vaNormal`) used without a global declaration get one; an attribute whose slot a legacy input already has (`vaNormal` with `gl_Normal`) becomes `#define vaNormal (aktis_Normal)` (M6 task 2) | Iris declares them for packs; Complementary's `gbuffers_line` relies on it. A local of the same name only hides the extra uniform |
| 15 | `gl_VertexID` → `gl_VertexIndex`, `gl_InstanceID` → `gl_InstanceIndex` (M6 task 2) | Vulkan GLSL names; Aktis draws without base vertex or instance, so the values agree |
| 16 | With `ProgramOptions::clip` (M18 task 3, ADR 0039; `ClipInject`): a vec3 varying `aktis_ClipPos` = the vertex position (`vaPosition.xyz` if the program declares it, else `aktis_Vertex.xyz`) + `chunkOffset` − the normal (`vaNormal` or `aktis_Normal`) / 256, written in the vertex epilogue; uniforms `aktis_ClipMin`, `aktis_ClipMax` (vec4); the fragment `main` first discards when `aktis_ClipMin.w > 0.5` and the position is outside `[min, max)`. On for `gbuffers_terrain`/`_water` and their fallbacks, `dh_terrain`, `dh_water` and the shadow programs; off for sky programs, composites and finals. If the varying's location would be 15 or more the program is compiled without it and a warning is logged With `ProgramOptions::hole` too (M19 task 4, `dh_shadow` only): uniforms `aktis_HoleMin`, `aktis_HoleMax` (vec4, the detail area's camera-relative block faces, w = 1 while far terrain is uploaded), and a second discard when `aktis_ClipPos.xz` lies inside them | The clip box, cut per fragment so depth and shadow maps leave cut blocks out. Tests: `the_clip_box_test_is_injected`, `the_detail_hole_test_is_injected` |
| 17 | Matrix and struct varyings → one varying per column or member (`aktis_v_<name>_<path>`) at consecutive locations, copied to and from a private variable of the declared type in the new `main`s (M24 task 1; struct members can't be arrays) | wgpu passes only scalars and vectors between stages; Photon passes `flat mat3`, `mat2x4` and structs |
| 18 | A fragment input no vertex output feeds → a private global (M24 task 1) | wgpu refuses such a pipeline; GL gives it no defined value. Sildur's declares inputs its vertex stage leaves out |
| 19 | Fragment outputs of 1–3 components → a four-component output (`aktis_out_<name>`), filled from the pack's variable with 0s and alpha 1 after `aktis_main`; the alpha test reads the widened output (M24 task 1) | wgpu needs at least the colour buffer's components; Photon writes `vec3` |
| 20 | A stage file without `#version` gets `#version 450 core` + `#line 1`; included files' `#version` lines are blanked (M24 task 1) | Sildur's stage files only `#include` a file that starts with `#version` |
| 21 | SPIR-V `OpSMod` → `OpSRem` before naga (M24 task 1) | glslang writes signed `%` as `OpSMod`, which naga's reader lowers through `f64`; the two agree whenever GLSL's `%` is defined (non-negative operands) |
| 22 | `ProgramOptions::replay_vertex_writes` (shadow programs, M24 task 3, ADR 0054): a vertex stage that uses `imageStore` or `imageAtomic*` is compiled twice, the draw with `imageStore` and `imageAtomic*` defined away, and a compute replay (see "Vertex replay") | wgpu has no vertex-stage storage writes |

Rejected with an error: sampler arrays, `bool` uniform arrays, interface blocks, uniform
blocks, non-constant `gl_FragData`/`gl_TexCoord` indices, geometry and tessellation stages,
a uniform or texture declared with different types in two stages, several unplaced fragment
outputs, arrays of matrix or struct varyings, an image passed to a function without a format
(glslang refuses a format on a parameter; Photon's coloured-light `shadowcomp`).

The validator allows `SHADER_FLOAT16_IN_FLOAT32` (`packHalf2x16`/`unpackHalf2x16`; wgpu grants
it on Metal, DX12 and Vulkan through `DownlevelFlags::SHADER_F16_IN_F32`).

## Geometry (M5 task 5, working)

ADR 0015. From the shared `WorldMesh` (with its quad origins), the saved light and the
pack's `block.properties`:

```text
Atlas::from_array(mesh_assets.textures(), max_texture_dimension_2d)   2D grid of equal tiles
pack.block_ids()                                                     block.properties → ids
SectionBuilder::new(&grid, &atlas, &ids).section(&s, origin)         PackSection per section
geometry::build(&world_mesh, &grid, &atlas, &ids) → PackMesh         whole world (tests)
atlas.upload(gpu) → AtlasTextures { albedo, normal?, specular? }
```

The app never builds the whole `PackMesh`: it streams the kept mesh's sections into the
runner (`begin_world` → `WorldUpload::push` → `finish_world`, see "Pipeline runner"). Since
M22 task 5 (ADR 0051) the mesh is kept, not freed as it streams, so a live reload can swap
chunks in.

| Piece | Rule |
|---|---|
| Atlas | Layer l at column `l % columns`, row `l / columns`, `columns = ⌈√layers⌉`; size `columns × tile` by `rows × tile` (`atlasSize`); mip k = each layer's mip k in the same grid; `Rgba8Unorm` colour, sampled raw (gamma-encoded, like the game's GL textures; packs linearize themselves), `Rgba8Unorm` normal/specular (only with LabPBR maps); `AtlasError::TooLarge` past the device limit. Animated textures (M20 task 2): `ShaderPackRenderer::animate_textures` rewrites a changed layer's tile at every mip level (`Atlas::write_tile`) before each frame; resource-location custom textures keep their first frame |
| `PackVertex` (44 B) | Location 0 position (mesh-relative `Float32x3`), 1 colour (tint, the blended biome colour since M10; alpha = AO = 1), 2 atlas UV (`Unorm16x2`), 3 lightmap (block × 16, sky × 16 as `Float16x2`), 4 normal (`Snorm8x4`), 6 `mc_Entity` (id, render type −1 block / 1 fluid, stored + 1 as `Unorm16x2`, so −1..65534), 7 `mc_midTexCoord` (average of the quad's atlas UVs), 8 `at_tangent` (+u in the face plane, w handedness), 9 `at_midBlock` ((block centre − vertex) × 64 truncated and clamped to ±127, w = the quad's light emission 0–15 since M24 (was −1), `Snorm8x4`; far vertices 0). Nothing at 5 (`vaUV1`) or 10 (`at_velocity`). `PackVertex::attribute(location)` gives the wgpu attribute |
| Packed inputs | `mc_Entity` and `at_midBlock` are whole numbers stored as normalised integers (M8 task 2c; 52 → 44 B). The patcher declares a pack's input as `aktis_raw_<name>` and defines the name as its decode (`compile::packed_input`): `round(raw × 65535) − 1` for `mc_Entity`'s first two components (z, w stay 0, 1), `round(raw × 127)` for `at_midBlock`. Packs see the same exact values as with float attributes, in legacy and core declarations of any float type. Iris passes both as integers too (shorts and bytes), so the ranges match |
| Block ids | `block.<id>=entry…` after preprocessing; entry `name` / `ns:name` / `…:key=value[:…]` (values may list alternatives with commas); first matching entry wins; unlisted −1; tags (`%…`) skipped. Fluid faces use the `water`/`lava` id; entities −1; block-entity quads (sign text, banners, heads, decorated pots, end portals and gateways, M16) and beacon beams keep their block's id (they draw in their own groups since M19 task 5, see "Entities and block entities"); chests, shulker boxes, bell bodies, lectern and enchanting-table books, conduit shells and torch and candle flames are ordinary block models |
| Lightmap | Flat: a face on its block's boundary takes the light of the block it faces, everything else its own block's (`BlockGrid::light`). No smooth lighting, no AO |
| Passes | `solid` and `cutout` (→ `gbuffers_terrain`), `translucent` (→ `gbuffers_water`), same quad order as the mesh; entity, block-entity and beam quads go to `PackSection::groups` instead (M19 task 5) |

Test save with BSL v10.1.8 (release, M5 Max): radius 4 → 463 k quads, 91.9 MiB of pack
vertices in 48 ms, 98 % of quads with a block id; radius 8 → 1.38 M quads, 274 MiB in
136 ms. Atlas: 180 tiles of 64 px (the painting textures set the tile size), 896×832,
built in under 1 ms.

## Uniforms (M5 task 6, working)

ADR 0016. Per frame:

```text
frame(&FrameInputs { scene, resolution, frame_counter, frame_time_counter, render_distance,
                     eye_light, eye_in_water, atlas_size, shadow_distance }) → Uniforms
CustomUniforms::parse(&pack.properties().custom_uniforms).evaluate(&mut uniforms)
uniforms.with_draw(DrawKind::Terrain { mesh_origin } | Sky | FullScreen)
write_block(&program.layout, &values) → BlockData { bytes, missing, mismatched }
```

| Group | Uniforms and values |
|---|---|
| Camera | `gbufferModelView` (rotation only, from `Camera::basis()`, so roll included) and inverse; `gbufferProjection` (GL, near 0.05, far plane 4 × `far`, with the camera's lens shift as a clip-space shear, `camera::shift_matrix`, M11; for an orthographic camera, M11 task 5, a GL orthographic projection `ortho_height` blocks tall from the camera's plane, near 0, so `w = 1`; the wide projections, which only the path tracer draws, get the preview's perspective stand-in, `camera::raster_fov_y`) and inverse; previous = the last frame's camera on consecutive animation frames, else current; `cameraPosition` (+ `Int`/`Fract`, previous), `eyeAltitude`, `relativeEyePosition` 0, `near` 0.05, `far` = render distance, `viewWidth/Height`, `aspectRatio` |
| Sun and time | `sunAngle` from the sun's altitude (`Sun::position`, so also a sun from time, M12) and side (east = morning, west = afternoon; 0 sunrise, 0.25 noon, 0.5 sunset), `shadowAngle`, `worldTime` = 24000 × `sunAngle`, `worldDay` 0, `moonPhase` = `Scene::moon_phase` (`night.phase`, or from the date with a sun from time; M12 task 10); `sunPosition`/`moonPosition`/`shadowLightPosition`/`upPosition` = view-space direction × 100 (Aktis's real sun) |
| Shadow | `shadowModelView`: 100 blocks towards the light from the camera's `shadowIntervalSize` grid cell centre (see "Shadow pass"); `shadowProjection`: ortho ±`shadowDistance`, 0.05–256; inverses |
| Clip box (M18 task 3) | `aktis_ClipMin`, `aktis_ClipMax`: the kept faces `lo .. hi + 1` relative to the camera (computed in f64), w = 1 when on; zero when off |
| Frame | `frameCounter` (warm-up frames); `frameTime` and `frameTimeSmooth` = `FrameClock::delta` (1/60 for a still); `frameTimeCounter` = `FrameClock::time`, wrapped at 3600 s as in the game (0 for a still) ([animation.md](animation.md#engines)) |
| World and player | `eyeBrightness(Smooth)` = saved light at the camera × 16, `isEyeInWater`; `rainStrength` and `wetness` = the scene's `weather.rain()` (M19 task 5c; `wetness` without the game's slow build-up); thunder, night vision, blindness, darkness, player flags 0; held items −1; `screenBrightness` 0.5; `bedrockLevel` −64, `heightLimit` 384, `cloudHeight` 192; `atlasSize`; `biome` (index in the `BIOME_*` list, −1 for others), `temperature`, `rainfall` and `biome_precipitation` (0 none, 1 rain, 2 snow below temperature 0.15) of the biome at the camera (M10, `CameraBiome`; plains 0.8 / 0.4 outside the detail area or without biomes, `ShaderPackEngine::set_biomes`); `skyColor` (plains day sky × daylight, then `uniforms::rain_sky`: moved 75 % × rain towards its own grey, luma × 0.6, as the game does); `fogColor` and `gl_Fog.color` = the game's fog colour (`uniforms::fog_color`, M6 task 7): plains fog `#C0D8FF` at the game's day-time brightness, moved towards `skyColor` by 1 − (0.25 + 0.75 × chunks / 32)^¼ (about a quarter at 4 chunks), without the sunset tint towards the sun, then `uniforms::rain_fog` (red and green × (1 − rain/2), blue × (1 − 0.4 rain)); `gl_Fog.*`, `fogStart/End`; `entityId`/`blockEntityId` −1, `renderStage` 0 (per draw later) |
| Per draw | `gl_ModelViewMatrix` (terrain/sky: the view; full screen: identity), `gl_ProjectionMatrix` (full screen: ortho 0..1), `gl_ModelViewProjectionMatrix`, `gl_NormalMatrix`, inverses, `gl_TextureMatrix` (1 and 2: lightmap (v + 8) / 256), Iris core `modelViewMatrix`, `projectionMatrix`, `normalMatrix`, `chunkOffset` (terrain: mesh origin − camera) |

**Custom uniforms** (`uniforms::custom`): `uniform.<type>.<name>` (sent to shaders) and
`variable.<type>.<name>` (helpers), evaluated in file order. Numbers, `true/false`, `pi`,
vectors with swizzles and numeric indexes (`.1` is a vector's component; on a matrix a column, so `m.0.2` is GLSL's `m[0][2]`, as Photon writes; M24 task 1); `! - + * / % < <= > >= == != && ||`; functions `sin cos tan asin acos
atan atan2 torad todeg min max clamp abs floor ceil round exp exp2 log log2 sqrt pow frac
signum fmod if between equals in smooth random vec2 vec3 vec4`; names from earlier entries,
the built-ins, `BIOME_*` (vanilla biomes in alphabetical order; unknown ones −1), `CAT_*`
(`biome_category` values in OptiFine's order, `CAT_NONE` 0 … `CAT_UNDERGROUND` 18) and
`PPT_NONE/RAIN/SNOW` 0–2 (M24 task 1). `mc_chunkFade` = 1 (M24 task 2).
`smooth` returns its target, `random()` 0.5. Entries that fail evaluate to 0 and are
reported.

**Block writing** (`uniforms::write_block`): by the name in `ProgramLayout`, at naga's
offsets; float/int/bool convert both ways; `mat3` columns padded to 16 bytes; `mat4[n]`;
unset members stay 0 and are listed in `missing`, wrong shapes in `mismatched`.

BSL v10.1.8 and Complementary r5.10: every uniform of every enabled overworld program gets a
value (`pack_census.rs` → `uniforms_cover_the_pack`); BSL's 27 custom entries evaluate
without errors (`timeAngle` at noon = 0.25 by hand and in the test).

## Pipeline runner (M5 task 7, working)

`runner::ShaderPackRenderer` (Iris as the behavioural reference, no code copied):

```text
new(gpu, &pack)                 compile the overworld programs, build their wgpu pipelines (once)
upload_world(gpu, &pack_mesh, &atlas)        or, streamed (the app):
  begin_world(gpu, origin) → WorldUpload; push(gpu, &section)…; finish_world(gpu, upload, &atlas)
render(gpu, &FrameInputs) → output(): top-down Rgba8Unorm, the final pass's colours
```

**Frame:** (each pass index runs its compute programs first, see "Compute passes and
images")
- Custom images with `clear = true` are zeroed; `setup` runs on the first frame and after
  a resize; then `begin*`.
0. Shadow pass, when the pack has shadow programs (see "Shadow pass"); then
   `shadowcomp*`.
1. Clear every buffer that clears (both sides) and the depth buffer (1).
2. `prepare*`.
3. Sky: `gbuffers_skybasic` (disc, then stars), `gbuffers_skytextured` (sun, then moon); no
   depth writes (see "Sky").
4. `gbuffers_terrain_solid` (→ `gbuffers_terrain`…), then `gbuffers_terrain_cutout` with the
   alpha test; then entities and props (`gbuffers_entities`) and block entities
   (`gbuffers_block`), see "Entities and block entities".
5. Copy depth → `depthtex0`, `depthtex1`.
6. `deferred*`.
7. `gbuffers_water`, blended; then `gbuffers_entities_translucent`,
   `gbuffers_block_translucent` and `gbuffers_beaconbeam`; then the clouds
   (`gbuffers_clouds`, see "Sky" → Clouds); then rain and snow (`gbuffers_weather`, see
   "Sky" → Weather).
8. Copy depth → `depthtex0`, `depthtex2`.
9. `composite*`.
10. `final`'s compute programs, then `final` → bottom-up final texture → flipped into the output (no final pass: colortex0
   is flipped).
11. Buffers flipped an odd number of times that don't clear copy alt → main, so history
    buffers (TAA) read their latest content next frame.

| Piece | Rule |
|---|---|
| Colour buffers | colortex0–15 (legacy names `gcolor gdepth gnormal composite gaux1–4`); only those a program samples or writes (plus colortex0) are created, at the image size, each with a main and an alt texture |
| Formats | `const int colortexNFormat` / `<legacy>Format` from any program: RGBA/RGBA8/RGB8 → `Rgba8Unorm`, RG8, R8, RGBA16F/RGB16F → `Rgba16Float`, RG16F, R16F, RGBA32F/RGB32F, RG32F, R32F, RGB10_A2 → `Rgb10a2Unorm`; RGBA16 → `Rgba16Unorm` with `TEXTURE_FORMAT_16BIT_NORM` else `Rgba16Float`; R11F_G11F_B10F → `Rg11b10Ufloat` with `RG11B10UFLOAT_RENDERABLE` else `Rgba16Float`; snorm → 16-bit float; unknown → RGBA8. 32-bit float buffers are sampled unfiltered without `FLOAT32_FILTERABLE`. Default RGBA8; colortex1 RGBA32F if a program declares `gdepth` |
| Clears | `colortexNClear` (default true) and `colortexNClearColor`; defaults: colortex0 = `fogColor` (alpha 1), colortex1 = white, others transparent black |
| Ping-pong | A full-screen pass reads each buffer's current side and writes the other; the buffers it wrote flip. gbuffers programs write the current side; when one samples a buffer it writes it gets the other side (wgpu forbids sampling an attachment). gbuffers programs see colortex0–3 as black (as in Iris) |
| Depth | One `Depth32Float` buffer; `depthtex0/1/2` are `R32Float` copies made at the points above (`shaders/depth_copy.wgsl`) |
| Pipelines | Explicit bind-group layout per program (uniforms at 0, each used texture, then one sampler per kind (below); filterability from the bound format; over the device's textures or samplers per stage the program is skipped with an error), pack vertex buffer (`PackVertex::attribute` per input; integer inputs and inputs without data are errors), colour targets per output location → draw buffer, `Cw` front faces and back-face culling for gbuffers (the patch flips y), depth `LessEqual`, no depth for full-screen passes; `final` writes the 8-bit output |
| World upload | Pages of vertex buffers of up to 32 MiB per pass (solid, cutout, translucent), sharing one quad index buffer sized for the largest. `WorldUpload` copies pushed sections into one staging list per pass and opens a page whenever a list holds a batch, never splitting a chunk column, so at most about one batch per pass waits on the CPU (M8 task 2c). Each chunk keeps its range per pass (`RangeAlloc`, M22 task 5, ADR 0051) and its entity groups. `GpuWorld::draws` is one ordered list of `(page, first quad, quads)` across pages in mesh order, joining chunks that sit next to each other, so blending matches the mesh order. The world drawn so far stays until `finish_world` |
| Chunk updates (M22 task 5) | `update_world(gpu, chunks)`: each changed chunk column with its pack sections (none when it is now empty). Frees their ranges, writes the new vertices into free ranges (a chunk that fits nowhere gets a new page), rebuilds the draw list and uploads the entity groups again. The app builds the sections with `SectionBuilder` from the kept mesh and the renderer's `atlas_layout()` (`ShaderPacks::update_world`), and refreshes the Distant Horizons far mesh, which covers the detail area. Pixel for pixel like a fresh upload (`updating_changed_chunks_renders_like_a_fresh_upload`). A moved selection (M22 task 1) goes the same way with the entering, leaving and re-meshed chunks; `ShaderPacks::update_world` then also gives the engine the new grid, biome tints and prop source |
| Grown textures (M22 task 2) | `Atlas::grown(array, old, max_side)` keeps `old`'s grid (columns, rows, tile size) when the grown array's new layers fit its spare tiles and the tile size and maps match, so the pack's vertices keep their UVs; `ShaderPackRenderer::set_atlas` uploads it with the animator. Otherwise `ShaderPacks::set_textures` frees the pack's world geometry (`release_world`) and the next sync builds it again with a new atlas |
| Blending | `blend.<program>` (`off` or four GL factors); default: `gbuffers_water`, `gbuffers_entities_translucent`, `gbuffers_block_translucent`, `gbuffers_beaconbeam`, `gbuffers_clouds` and `gbuffers_weather` = Iris's translucent blend (src alpha, one minus src alpha; alpha one, one minus src alpha), others off. `blend.<program>.<buffer>` (M6 task 6) overrides it for one output buffer (`colortexN` or a legacy name; `shadowcolorN` in shadow programs); unknown buffer names are logged |
| Alpha test | Cutout terrain, entities, block entities (and their translucent and shadow programs), clouds, weather: 0.1 unless `alphaTest.<program>` (`GREATER x`, `off`); other programs only with `alphaTest.<program>` |
| Samplers | `gtexture`/`tex`/`texture`: atlas in gbuffers, colortex0 in full-screen passes; `normals`/`specular`: LabPBR atlases or defaults; `lightmap`: a generated 16×16 daylight lightmap; `noisetex`: `texture.noise` (a custom texture) or 256² repeatable noise; custom textures (see "Custom textures") replace a sampler's source in their stage; `depthtex*`; `shadowtex0`/`watershadow` and `shadowtex1`, `shadow` (= shadowtex0, or shadowtex1 when some program declares `watershadow`), `shadowcolor`/`shadowcolor0–7`: the shadow map (see "Shadow pass"), or stand-ins (1×1 depth 1 = nothing shadowed; white) without a shadow pass, inside it, or for a shadowcolor no program writes or samples; unknown names: black (logged). Sampler kinds, one shared sampler each (`SamplerKind`): atlas (nearest + linear mips, repeat; atlas and its normal/specular maps); nearest + clamp (depth, `shadowtex0/1`, shadow stand-ins, unfilterable buffers and shadowcolors, `shadowcolorNNearest`, sun/moon, black; non-filtering); linear + clamp (filterable buffers and shadowcolors, lightmap); linear + repeat (noise); nearest + repeat (custom textures without `blur`; non-filtering). Custom textures use the kind their `.mcmeta` gives. `program_bindings()` reports textures and samplers per program |
| Uniforms | Per program and frame: `frame()` + custom uniforms + `with_draw` (terrain / shadow / full screen) + `renderStage` (8 solid, 10 cutout, 17 translucent, 11 entities, 12 block entities and beams, 20 clouds, 21 weather, also in the shadow pass; 0 passes), written with `write_block`; missing names logged once. Entity and block-entity draws get one uniform buffer per draw (`Program::group_uniforms`), since their `entityId` / `blockEntityId` differ and every buffer write lands before the frame's commands run |
| Not supported yet | The sunset fan, mipmapped buffers, buffer scaling, `sampler3D`/integer samplers other than custom images and custom textures |

Checked with a handmade pack (`tests/runner_gpu.rs`): exact pixel values through terrain →
deferred (depth mask) → water blend → two composite flips of colortex0 → final, the image
upright, the cutout alpha test, a history buffer accumulating over three frames. It found
an atlas-bleeding bug: corner UVs on a tile edge sampled the neighbouring tile, so
geometry now pulls atlas UVs 1/16 px into the tile, as the game shrinks its UVs. BSL
v10.1.8: all 12 programs of its default pipeline build in 1.85 s, and frames run without
wgpu validation errors (`pack_census.rs` → `runner_builds_the_pack`).

## Entities and block entities (M19 task 5a, working)

Entities, props and block entities draw with their own programs, as Iris draws them
(re-implemented, no code copied). The mesher tags each quad (`QuadKind::Entity` with its
`EntityType`, `BlockEntity`, `Beam`; [render-core.md](render-core.md)); `SectionBuilder`
sorts them into `PackSection::groups` by `DrawGroup` and id, and the runner uploads all
groups into one vertex buffer (`GpuGroups`) after the world.

| Group (`DrawGroup`) | Quads | Program (fallback) | Id uniform | `renderStage` | Frame step |
|---|---|---|---|---|---|
| `Entities` | Opaque and cutout entity quads: paintings, item frames, displays, mobs, armor stands, players, props | `gbuffers_entities` (→ `gbuffers_textured_lit`…) | `entityId` | 11 ENTITIES | After cutout terrain |
| `BlockEntities` | Opaque and cutout block-entity quads: sign text, banners, heads, decorated pots, end portals and gateways | `gbuffers_block` (→ `gbuffers_terrain`) | `blockEntityId` | 12 BLOCK_ENTITIES | After entities, before the depth copies |
| `EntitiesTranslucent` | Blended entity quads (text-display backgrounds, translucent blocks in displays) | `gbuffers_entities_translucent` (→ `gbuffers_entities`) | `entityId` | 11 | After `gbuffers_water` |
| `BlockEntitiesTranslucent` | Blended block-entity quads | `gbuffers_block_translucent` (→ `gbuffers_block`) | `blockEntityId` | 12 | After them |
| `Beams` | Beacon beams | `gbuffers_beaconbeam` (→ `gbuffers_textured`…) | `blockEntityId` (the beacon's) | 12 | Last before the depth copy |

| Piece | Rule |
|---|---|
| Ids | `entityId` from `entity.properties` (`entity.<id>=<type> …`, `name` or `ns:name`, first match wins, unlisted −1; `block_ids::EntityIdMap`, `ShaderPack::entity_ids`) by the entity's type id (`minecraft:pig`; props are `minecraft:player` / `minecraft:armor_stand`). `blockEntityId` from `block.properties` by the block's state. In a draw the other id is −1 |
| Draws | One draw per (group, id), each with its own uniform buffer and bind group; the world's groups, then the props' |
| Vertices | As terrain, except: entities have `mc_Entity` −1 and take their own block's light; block entities and beams keep their block's `mc_Entity` (as when they were terrain) |
| Alpha test, blend | 0.1 for the entity and block programs and their shadow programs (Iris's), off for `gbuffers_beaconbeam`; the translucent ones and `gbuffers_beaconbeam` blend like `gbuffers_water`; `alphaTest.<program>` and `blend.<program>` override |
| Shadow pass | `shadow_entities` (opaque entities and props) and `shadow_block` (opaque block entities) after cutout terrain, unless `shadowEntities` / `shadowBlockEntities` is `false` (default true, as Iris); blended groups and beams cast none |
| Clip box | The entity and block programs get the clip-box test like terrain (rule 16) |
| Without a program | A pack with no program on a group's fallback chain doesn't draw that group (the game would draw it with its own shaders) |

Chests, shulker boxes, beds, bells and the lectern and enchanting-table books are ordinary
block models in Aktis, so they stay terrain (open question). Checked by
`tests/entities_gpu.rs`: one quad per kind, each program writes its code, ids and
`renderStage`, and the image holds exactly those values; the final pass reads the shadow
map's largest ids, so the test sees which groups cast and that the two properties turn them
off. `quads_are_grouped_by_kind_and_id` checks the grouping without a GPU.

## Compute passes and images (M19 task 2, working)

Compute programs and storage images (ADR 0042). Iris (LGPL-3.0) is the behavioural
reference; re-implemented, no code copied.

| Piece | Rule |
|---|---|
| Files | `<pass>.csh`, then `<pass>_a.csh` … `_z` up to the first missing letter, before that index's full-screen program; an index may be compute only. `setupN.csh` has no letters; `final.csh` and its letters run before `final`. `program.<stem>.enabled` switches one off (a disabled letter is skipped, later ones still run) |
| Groups | `setup` (compute only; once per build and after each resize), `begin` (before the shadow pass), `shadowcomp` (after it, before the clears), `prepare`, `deferred`, `composite`, `final` |
| Dispatch | One compute pass per program. `const ivec3 workGroups` = absolute groups; else `const vec2 workGroupsRender` (default 1, 1): `ceil(ceil(size × scale) / local_size)` per axis, size = render size (`shadowcomp`: shadow map; `setup`: 1 × 1). Clamped to the device's groups per dimension (logged) |
| `colorimgN` | colortexN's side being read; compute never flips. A buffer bound as an image is created with `STORAGE_BINDING` |
| `shadowcolorimgN` | shadowcolorN's current side. The shadow targets also exist without shadow programs when `shadowcomp` or shadowcolor images need them |
| `shadowcomp` full-screen | Reads one shadowcolor side, writes the other at the shadow map's size and flips; shadowcolors get an alt texture only where a `shadowcomp` pass writes them. Flipped shadowcolors that don't clear copy alt → main after the frame |
| Custom images | `image.<name> = <sampler\|none> <format> <internalFormat> <pixelType> <clear> <relative> <w> [h] [d]` (at most 16). Relative: `w`, `h` scale the render size (2D, made again on resize); absolute: 1, 2 or 3 sizes → 1D, 2D, 3D, made once. `clear = true`: zeroed every frame (`clear_texture`, or made again without `CLEAR_TEXTURE`); else kept (zero on creation). Internal formats: `r8`…`rgba32ui`, `r11f_g11f_b10f`, `rgb10_a2(ui)` (`runner::images::image_format`); 16-bit normalised ones need `TEXTURE_FORMAT_16BIT_NORM`, else 16-bit float. The sampler name reads the image in every program (`sampler3D`, `usampler2D`, … matched to the format) |
| Access | Narrowed after compiling to what the stage does (loads, stores, atomics; images passed to functions keep the declared access). Read-write in a format the device can't read-write, or an image of a buffer the program renders into fail the program with an error. Vertex-stage writes go through the vertex replay in shadow programs (see "Vertex replay"); elsewhere they still fail |
| Formats | An image declared without a format gets `rgba32f`/`rgba32ui`/`rgba32i` in the patch; the runner then sets the bound texture's format (`set_image_format`), which must be of the same kind. A format must be a storage format here: guaranteed ones, or tested in an error scope with `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES` |
| Sample and write | A program that samples a texture it writes as an image samples a copy made just before it runs: the other side (colour buffers, shadowcolors) or a twin (custom images) |
| Device features | `aktis_sp::OPTIONAL_FEATURES` (`TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES`, `CLEAR_TEXTURE`), requested by the app and `aktis render` when the adapter has them |

Checked with a handmade pack (`tests/compute_gpu.rs`): exact pixels from `setup` filling a
custom `r32ui` image that `begin` increments read-write each frame (11, 12, 13; 11 again
after a resize), `shadowcomp` writing shadowcolor0 after the shadow clear,
`workGroupsRender = vec2(0.5)` covering exactly the lower-left quarter, and a compute
program sampling colortex2 while writing `colorimg2` (it reads the copy; without the copy
the test fails). BSL v10.1.8 with `MULTICOLORED_BLOCKLIGHT` on
(`AKTIS_TEST_SP_OPTIONS`): its `shadowcomp` (3D images without a format, `usampler3D`,
`sampler3D`, both sampled and written) builds and runs without validation errors; since M24
its `shadow` program, whose vertex stage writes `voxelimg`, runs through the vertex replay
and the coloured light shows. At default options both BSL and Complementary build the same
programs as before (their `shadowcomp` is off).

### Vertex replay (M24 task 3, ADR 0054, working)

BSL and Complementary voxelise the world in the shadow program's vertex stage
(`imageStore` once per quad, `gl_VertexID % 4 == 0`), over a volume wider than the shadow
distance, so the writes can't move to the fragment stage. wgpu has no vertex-stage storage
writes, so the vertex stage runs a second time as a compute shader:

| Piece | Rule |
|---|---|
| Which programs | Terrain shadow passes (`shadow_solid`, `shadow_cutout`, `shadow_water` and their fallbacks) whose vertex stage uses `imageStore` or `imageAtomic*` (`ProgramOptions::replay_vertex_writes`) |
| Draw | The vertex stage with `imageStore(…)` defined to nothing and `imageAtomic*(…)` to 0 |
| Replay (`patch::replay`) | The patched vertex source with `main` → `aktis_main`, its inputs and outputs private globals, `gl_Position`/`gl_PointSize`/`gl_ClipDistance`/`gl_VertexIndex`/`gl_InstanceIndex` private globals; `local_size_x = 64`, one invocation per vertex. Inputs are decoded from the pack vertex buffer bound as a read-only storage buffer of `u32` (44-byte `PackVertex`, 11 words: `REPLAY_VERTEX_WORDS`); `gl_VertexIndex` = the vertex's index. Vertices outside the clip box return early. Image atomics are no-ops here too (naga's SPIR-V reader can't read them) |
| Bindings | The draw's layout pruned to what the replay uses, plus the vertex buffer and a 16-byte range uniform (`aktis_ReplayFirst`, `aktis_ReplayCount`) with a dynamic offset |
| Running | Before each terrain shadow pass's draws: one compute pass, one dispatch per draw (`ceil(vertices / 64)` groups), its range picked by the dynamic offset (stride: the device's uniform offset alignment, at least 16) |
| Sampling | Every sample at mip level 0 (`zero_lod`): compute shaders can't pick a level by derivatives |
| Vertex pages | Created with `STORAGE` usage too; pages stay at most 32 MiB, within every storage binding limit |
| Not replayed | Entity and block-entity shadow programs and `dh_shadow` drop their vertex-stage writes (the draw part only): Complementary uses them only for dropped items and entities, and packs voxelise terrain |

Checked by `tests/replay_gpu.rs` (handmade pack: a shadow vertex stage writes `mc_Entity.x`
into an `r32ui` image for a stone inside the shadow distance and one far outside it; both
voxels hold 7 and no other texel is written; without the replay dispatch the test fails)
and by eye: Complementary Unbound and Reimagined with `COLORED_LIGHTING=256` and BSL with
`MULTICOLORED_BLOCKLIGHT` tint the light around crying obsidian purple at night.

## Distant Horizons (M8 task 8, working)

Far terrain goes through a pack's `dh_terrain` and `dh_water` programs, as Iris feeds them
from the Distant Horizons mod (Iris and DH as the behavioural reference, no code copied).
Packs without them show no far terrain (the Render panel says so); the preview and the path
tracer still do.

| Piece | Rule |
|---|---|
| Compile | `Environment { distant_horizons: true }` while the world has far terrain: `DISTANT_HORIZONS` is defined for every program, so the packs' composites, fog, reflections and TAA take their Distant Horizons paths. The app recompiles the pack when that changes (the compiled pack is reused only with the same flag) |
| Programs | Roles `dh_terrain` (pass 0, gbuffers rules, render stage 8) and `dh_water` (pass 2, blended like `gbuffers_water`, stage 17), from `dh_terrain` / `dh_water` (`dh_water` falls back to `dh_terrain`) |
| `dhMaterialId` | Used undeclared (as Iris injects it): the patcher declares `aktis_DhMaterial` at location 5 (vaUV1's, which no pack vertex fills) and defines `dhMaterialId` as `int(round(aktis_DhMaterial × 65535) − 1)`. `PackVertex::dh_attribute(5)` reads the vertex's `entity` bytes, which hold the material + 1 (so `mc_Entity.x` is the material too in these programs) |
| Materials | `geometry::dh_material`: from the block name (leaves, wood, deepslate, terracotta, sand and gravel, nether blocks, grass and moss, dirt and mud, metals, stone-like blocks; snowy blocks, snow and ice: SNOW), water and waterlogged: WATER, lava: LAVA, light ≥ 8: ILLUMINATED, else UNKNOWN; the `DH_BLOCK_*` ids are the standard macros |
| Vertices | `geometry::FarPackMesh::build(&far_mesh, &states, origin)`: the preview's far quads ([far-terrain.md](far-terrain.md#preview-far-terrain-aktis_renderlodmesh_far-task-6-working)) as pack vertices, spans and undersides included since M22 task 4 (an underside's normal points down): position relative to the mesh origin (water lowered to the source height), the column colour (sRGB, alpha 190 on water), face normal and tangent, no texture coordinates, lightmap = full sky light and the block's own light. The far mesh also covers the detail area at level 0 (`FarTerrain::with_detail_area`, columns scanned from the block grid), as Distant Horizons covers the loaded chunks: packs hide the detail terrain past `far` and the far terrain within it |
| Uniforms | `dhNearPlane` 16 (far terrain never comes nearer than the detail area, and a near plane of a chunk keeps the far depth precise), `dhFarPlane` = 1.5 × the far radius + 512 blocks, `dhRenderDistance` = the far radius in blocks, `dhProjection` (same field of view, or orthographic height, and lens shift), `dhProjectionInverse`, `dhPreviousProjection`; `gl_ProjectionMatrix` in the `dh_*` draws is `dhProjection` (`DrawKind::Distant`) |
| `far` | While far terrain is drawn: the distance from the camera to the detail area's nearest edge (at most the view distance; the projection is unchanged). Packs such as BSL hide detail terrain beyond `far` and far terrain within it, expecting the game's loaded chunks to be a circle round the player: this keeps the circle inside the detail area, so nothing is missing however far the camera is from the centre. With the camera at the centre it's the view distance as before; near an edge, detail textures show only that far round the camera |
| Depth | `dh_terrain` and `dh_water` draw into the colour buffers with their own depth buffer (`Targets::dh`), copied to `dhDepthTex1` after `dh_terrain` and to `dhDepthTex0` after `dh_water` (`dhDepthTex` = 0); a stand-in (depth 1) without far terrain. Before `dh_water` the detail area's opaque depth is written into the far depth buffer in the far projection (`dh_depth_merge.wgsl`), so far water never covers nearer detail terrain |
| Frame | … sky → `dh_terrain` → terrain solid and cutout → depth copies → deferred → depth merge, `dh_water` → `gbuffers_water` → … |
| Shadow (M19 task 4) | `dh_shadow` (no fallback, as Iris) is compiled with `DISTANT_HORIZONS` unless `dhShadow.enabled = false`, twice: role `dh_shadow` (far land, render stage 8) and `dh_shadow_water` (far water, stage 17, blended like `shadow_water` unless `blend.dh_shadow`). It runs only in a shadow pass (a pack needs a `shadow` program too). Order: detail solid and cutout → far land → copy to `shadowtex1` → detail water → far water → copy to `shadowtex0`. Same depth buffer, shadowcolors, matrices (`shadowModelView`, `shadowProjection`, so far terrain casts only within `shadowDistance`) and samplers as the shadow programs; `dhMaterialId` and the `dh*` uniforms as in `dh_terrain`; the clip box applies. The far mesh also covers the detail area, as blocky columns: `dh_shadow` discards fragments in the detail area's columns (all heights), so the detail terrain alone casts there (`ProgramOptions::hole`, rule 16) |
| API | `ShaderPackRenderer::has_dh_programs()`, `upload_far(gpu, origin, &far_pack_mesh, far_distance, (detail_min, detail_max))` (the detail area's lowest and highest blocks, for `dh_shadow`'s hole), `clear_far()` (also by `clear_world`), `far_distance()`, `far_gpu_bytes()`. `program_names()` lists the `dh_*` programs too (in frame order) |

`dh_shadow` is checked with a handmade pack (`tests/dh_shadow_gpu.rs`): a detail floor,
far stone and water pillars east of it in a 45° sun, and a tall far column inside the
detail area. The floor reads both maps and shadowcolor0: the far water shadows only
`shadowtex0`, the far stone both (with its `dhMaterialId` in shadowcolor0), the column
inside the detail area casts nothing, and `dhShadow.enabled = false` turns it all off.
Neither BSL nor Complementary has `dh_shadow`.

`Test`, detail 8, far 128, 1280×720 (release, M5 Max, 2026-12-01): BSL builds 19 programs and
Complementary 18 with no problems; 164 MiB of far pack vertices (44 B × 4 per quad, the
detail area included) uploaded in 0.5 s; frames 6.0 → 8.2 ms (BSL) and 8.7 ms
(Complementary). Both show the far coasts, islands and sea floor out to the horizon under
their own fog and water; in the app BSL with far radius 128 peaked at 2.3 GB (estimate
2.6 GB).

## Complementary bring-up (M6 task 7, working)

Complementary Reimagined r5.10 at its defaults, on Test and Test2 with the overview camera
at day (sun 200°/55°), sunset (west, 10°) and night, and a ground camera by day, sunset and
night plus a beach view. All of these are checked by eye:

- terrain, trees, beach, snow and water;
- shadows from the shadow pass, light shafts at sunset;
- its blocky clouds (custom texture, task 6) and stars at night.

No validation errors. The census builds every program of its pipeline (18 draws).
Only `dh_terrain`/`dh_water` (Distant Horizons; they build since M8 task 8 when far terrain
is drawn) and the disabled `shadowcomp` fail.

One fix was needed: `fogColor`. The first render showed a white haze in the shape of the
island and trees over the sea. Renders at radius 2, 4 and 8 showed it was the edge of the
loaded area, and Complementary's border fog fades terrain there towards its `GetSky`
horizon colour. The sky below the horizon is colortex0's clear, which is `fogColor`. That
matches the game: the sky disc ends about 2° below the horizon, and the dark lower plane
only draws when the camera is below sea level. Aktis gave `fogColor` the deep sky blue, so
the faded terrain stood out. With the game's fog colour (`uniforms::fog_color`) the edge
blends in by day. A pale pink edge stays at sunset (the game's sunset tint towards the sun
isn't modelled), and a faint one at night (Complementary's night horizon is brighter than
the game's night fog).

BSL builds its horizon from `fogColor` too, so its horizon is now paler. That is the game's
value, and BSL's images change accordingly.

## Custom textures (M6 task 6, M19 task 3, working)

`runner::custom` and `runner::raw`, with Iris as the behavioural reference (re-implemented,
no code copied). Lines in `shaders.properties`:

| Line | Applies to |
|---|---|
| `texture.gbuffers.<name>` | Gbuffers programs, the sky and the shadow programs (as Iris) |
| `texture.setup/begin/shadowcomp.<name>` | Those passes, compute and full-screen (M19 task 3) |
| `texture.prepare.<name>`, `texture.deferred.<name>` | Those passes |
| `texture.composite.<name>` | Composite passes and `final`, with their compute programs (as Iris) |
| `customTexture.<name>` | Every program, as a new sampler name |
| `texture.noise` | `noisetex` in every program |

Values:

| Value | Loads |
|---|---|
| `path.png` | A PNG below `shaders/` (a leading `/` is allowed), RGBA8, one mip |
| `path <type> <internalFormat> <w> [h] [d] <pixelFormat> <pixelType>` | A raw file (M19 task 3): `TEXTURE_1D`, `TEXTURE_2D`/`TEXTURE_RECTANGLE` (2D), `TEXTURE_3D`; pixel formats `RED RG RGB RGBA BGR BGRA` and their `_INTEGER` forms; types `(UNSIGNED_)BYTE/SHORT/INT`, `HALF_FLOAT`, `FLOAT`. Texels are converted on the CPU to the internal format's wgpu format (`images::image_format`; RGB → RGBA, missing channels 0 and alpha 1; integer data is normalised unless the pixel format is `_INTEGER` or the format is integer) and uploaded in file order. Packed internal formats and packed pixel types are logged and skipped. A file shorter than its size is skipped, a longer one cut (both logged) |
| `namespace:path` | A resource location (M19 task 3): `assets/<namespace>/<path>` from the world's asset stack (jar, mods, resource packs), PNG or raw. An animated texture's first frame (`animation` `width`/`height`, else a square as wide as the image) |
| `minecraft:textures/atlas/blocks.png` | The block atlas, with its mips and the atlas sampler (animated tiles included, M20). Other atlases are logged and skipped |

How a line is matched and loaded:

- **Matching:** a buffer name matches by buffer, so `gaux4` also replaces `colortex7`.
  Other names match exactly. The first matching line wins. A custom texture replaces the
  sampler's usual source, including a buffer the program could otherwise read. The buffer
  still exists, and other stages still read and write it.
- **Sampler types:** custom textures may be 1D, 2D or 3D and float or integer. The
  declaration must fit (`sampler1D`, `sampler3D`, `usampler2D`, …), or the program fails
  with an error. A raw texture replaces only a sampler of its own dimension, as Iris keys
  raw textures by name and type (M24 task 1): Photon's `texture.deferred.colortex6` (3D
  noise) reaches the programs declaring `sampler3D colortex6`, the others keep the buffer.
  A PNG has no type and replaces any sampler of its name.
- **Key:** the sampler name stops at its first dot, as Iris: `texture.deferred.colortex6.1`
  is `colortex6`.
- **Sampling:** `<file>.mcmeta` (from the pack, or from the asset stack for resource
  locations) sets `texture.blur` (linear) and `texture.clamp` (clamp to edge). Without them
  it is nearest and repeating, as Iris. Unfilterable formats (integer, 32-bit float without
  `FLOAT32_FILTERABLE`) are always nearest.
- **Resource locations and worlds:** `ShaderPackRenderer::with_assets(gpu, pack, stack)`
  loads them when the pack is built; the app passes the loaded world's stack (kept as
  `PackWorld::stack`). A pack kept across a world load calls `reload_resource_textures`,
  which reads the textures that loaded again. Ones that didn't load at build time (no world
  yet, a missing mod texture) keep their samplers' usual sources until the next build.
- **Missing:** missing or undecodable files are logged and skipped, and their samplers keep
  their usual sources. The engine's built-in noise is used when `texture.noise` doesn't
  load.

Tests:

- Unit tests: parsing (stages including `setup/begin/shadowcomp`, raw and resource
  values, the atlas, dropped forms), matching (stage, buffer aliases, `final` and its
  compute programs in composite, shadow in gbuffers), `.mcmeta` → sampler, animation first
  frames, raw parsing and conversion (`runner/raw.rs`).
- `textures_gpu.rs` handmade pack (M19 task 3): a raw 3D RGBA8 LUT through `sampler3D`, a
  raw 1D `R32F` ramp, a raw `R8UI` texture through `usampler2D` (one byte too many, cut),
  an animated PNG from a handmade resource pack by resource location (first frame, then
  read again from another stack), the block atlas by location; and without a stack the
  resource location keeps the usual source.
- `runner_gpu.rs` handmade pack: a checker PNG replaces `colortex3` in `final` and wins
  over what `deferred` wrote there. `customTexture.lutTex` samples it too, nearest and
  repeating at coordinates past 1. A 2-texel ramp with blur and clamp is linear between its
  texel centres and clamped outside. `blend.composite=ZERO ONE …` keeps `colortex6`, while
  `blend.composite.colortex7=off` lets `colortex7` take the written value.

Real packs:

- Complementary: `texture.deferred.colortex3` and `texture.gbuffers.gaux4` load its cloud
  shape map, so its blocky clouds render in the sky. Its per-buffer blends
  (`gbuffers_water.colortex4/8`, `gbuffers_textured.colortex4`) are honoured.
- BSL: `texture.composite.colortex7` now loads `tex/dirt.png`. Its image is byte-identical
  at defaults, because the lens dirt that reads it is off.

## Shadow pass (M6 tasks 3–4, working)

Iris as the behavioural reference, re-implemented. When the pack has a `shadow` program (or
`shadow_solid` / `shadow_cutout` / `shadow_water`), the frame starts with:

1. Clear the shadow depth (1) and every shadowcolor that clears.
2. Solid terrain with `shadow_solid`, cutout terrain with `shadow_cutout` (alpha test 0.1
   unless `alphaTest.<program>`), both falling back to `shadow`. Then opaque and cutout
   entities and props with `shadow_entities` and block entities with `shadow_block` (M19
   task 5; both → `shadow`, alpha test 0.1), unless `shadowEntities` /
   `shadowBlockEntities` is `false`. Then far land with `dh_shadow` (M19 task 4, see
   "Distant Horizons").
3. Copy depth → `shadowtex1` (no translucents).
4. Translucent terrain with `shadow_water` (→ `shadow`), blended like `gbuffers_water`
   unless `blend.<program>`. Then far water with `dh_shadow`.
5. Copy depth → `shadowtex0` (everything).

| Piece | Rule |
|---|---|
| Settings (`runner::shadow::ShadowSettings`) | `const` declarations in any compiled program (last wins), else the option's default, else Iris's: `shadowMapResolution` 1024 (square, clamped to the device), `shadowDistance` 160, `shadowIntervalSize` 2 |
| Matrices | `shadowModelView`: looks along the light (the sun, the moon at night) from 100 blocks towards it; its centre is the middle of the `shadowIntervalSize` grid cell holding the camera (`uniforms::shadow_centre`), so texels stay put while the camera moves within a cell. `shadowProjection`: ortho ±`shadowDistance`, 0.05–256. Positions are camera-relative, as for terrain; `DrawKind::Shadow` gives `gl_ModelViewMatrix` = `shadowModelView`, `gl_ProjectionMatrix` = `shadowProjection`, `chunkOffset` as for terrain. `sunPathRotation` is ignored: the light is Aktis's sun (M6 decision) |
| Targets (`ShadowTargets`) | Made once per pack at the shadow resolution: one `Depth32Float` buffer, `shadowtex0/1` as `R32Float` copies, `shadowcolor0–7` (only those a shadow program writes or another program samples) |
| shadowcolor | Shadow programs write `gl_FragData[i]` / `DRAWBUFFERS` / `RENDERTARGETS` index i → shadowcolor i. `shadowcolorNFormat` (legacy `shadowcolor` = 0; pack format names as for colour buffers, default RGBA8), `shadowcolorNClear` (default true), `shadowcolorNClearColor` (default white). No ping-pong |
| Drawing | Every pass of the loaded selection, both sides of every face (no culling, as the game draws shadows), depth `LessEqual`. Blended entity and block-entity quads and beacon beams cast no shadow (M19 task 5) |
| Shadow programs' samplers | Atlas, normal/specular atlases, lightmap, noise as in the gbuffers; colour and depth buffers are black; `shadowtex`/`shadowcolor` are the stand-ins (the map is being drawn) |
| Sampling (M6 task 4, ADR 0017) | Compares (`shadow2D`, `texture` on a `sampler2DShadow`) go through the patcher's manual compare. They use GL's 2×2 linear filter when `ShadowSettings::compare_filter` is on, which needs `shadowHardwareFiltering` (or `shadowHardwareFiltering0`) on and `shadowtex0Nearest` / `shadowtexNearest` / `shadow0MinMagNearest` off. One texel otherwise. The runner sets the filter constant on each pipeline stage that compares. One setting for both maps: a different one for `shadowtex1` is logged. Plain reads of `shadowtex0/1` are nearest (`R32Float`; `FLOAT32_FILTERABLE` isn't requested). `shadowcolorN` is linear when its format is filterable, nearest with `shadowcolorNNearest` (`shadowColorNNearest`, `shadowColorNMinMagNearest`) |
| Not honoured yet | `shadowPlayer` (players and player props follow `shadowEntities`), `shadowTerrain` / `shadowTranslucent`, `shadow.culling` and `shadowDistanceRenderMul` (nothing is culled), `shadowcomp`, shadow mipmaps (`shadowtexNMipmap`, `shadowcolorNMipmap`; the level of `shadow2DLod` is ignored), per-map compare filtering |

Checked with a handmade pack (`tests/shadow_gpu.rs`, 320×240): a stone floor and floating
stone, water and glass blocks under a 60° sun; the pack's terrain program reads
`shadowtex0`, `shadowtex1` and `shadowcolor0` at each pixel's shadow position. The open
floor is lit in both maps; under the stone block (where the light through its centre meets
the floor) it is shadowed in both, with the stone's colour in `shadowcolor0`; under the
water only `shadowtex0` shadows it and `shadowcolor0` holds the water blended over the floor
(once or twice: both faces are drawn); under the glass the cutout alpha test leaves holes.
A second test renders the same scene with `shadow2D` on a `sampler2DShadow`. Without
`shadowHardwareFiltering`, every terrain pixel is 0 or 1 and the stone shadow's edge is one
step. With it, the open floor stays 1 and the shadow's middle 0, but edges are soft: across
the edge, values climb through steps on both sides of 0.5 (0 → 52 → 197 → 255). Unit tests
cover:

- the settings (consts, option defaults, defaults, clamping, the filter and nearest flags);
- shadowcolor names and sampler sources;
- the snapped centre and the shadow draw matrices.

A rule test checks that compares carry the filter constant and still translate to MSL and
HLSL with it off and on.

BSL v10.1.8 and Complementary r5.10 on the Test save (radius 4, 1280×720, M5 Max): both
draw shadows from trees and blocks with no validation errors; BSL 19 programs, 4.4 ms per
frame (3.6 without), pack build 0.46 s; Complementary 18 programs, 4.9 ms per frame. With the compare filter (task 4) both packs filter their
compares. BSL: 4.1–4.5 ms per frame, a few hundred pixels change, all at shadow edges.
Complementary: 5.1 ms per frame. Neither has a validation error.

BSL bring-up (M6 task 5) needed no code changes. Saves Test and Test2, the overview camera
and a ground camera, with the sun at noon, at sunset (west, 3–20°) and at night (the moon),
all checked by eye:

- Trees, leaves, sand and snow steps cast shadows that point away from the light.
- Shadows get longer as the sun gets lower. Below about 10° the forest west of Test's beach
  shades almost all of the sand, and only gaps between the trees let light through.
- At night the moon casts the same shadows.
- No acne, stripes or light leaks, and no validation errors or unset uniforms.
- A dark square next to a plank wall turned out to be the wall's own shadow: by day, with
  the sun where the moon was, it is the same.

Shadow pass cost: BSL with and without its `shadow` program (a scratch copy with the files
removed). 128 frames, noon, radius 4:

| Save | With shadows | Without | Shadow pass |
|---|---|---|---|
| Test | 3.0 ms | 2.0 ms | ≈ 0.9 ms |
| Test2 | 2.7 ms | 1.9 ms | ≈ 0.7 ms |

The map is 2048². These numbers are lower than the 16-frame ones above, which include
warm-up.

## Sky (M5 task 8, working)

`sky::sky_mesh` builds the sky each frame (camera-relative triangles, `DrawKind::Sky`), and
the runner draws it after `prepare` and before terrain, as the game does:

| Draw | Program (`renderStage`) | Geometry | Colour, texture | Blend |
|---|---|---|---|---|
| Disc | `gbuffers_skybasic` (1 SKY) | Fan 16 above the camera, radius 512, 8 segments | `skyColor`, white | off |
| Stars | `gbuffers_skybasic` (6 STARS) | 1500 quads (half-size 0.15–0.25) 100 away, Aktis's own repeatable field; only when the star brightness > 0 | (b, b, b, b), the game's curve: 0 by day, 0.28 at sunrise and sunset, 0.5 at night; × (1 − rain) | additive |
| Sun | `gbuffers_skytextured` (4 SUN) | Quad, half-size 30, 100 towards the scene's sun | white with alpha 1 − rain, the sun texture | additive |
| Moon | `gbuffers_skytextured` (5 MOON) | Quad, half-size 20, opposite the sun | white with alpha 1 − rain, the scene's phase (`Scene::moon_phase`, as `moonPhase`; M19 task 6) | additive |

- Sky programs follow the gbuffers rules (write the buffer side being read; colortex0–3
  unreadable) except that `gtexture` is the sun or moon texture. They test no depth and
  write none, so depth stays 1 where only sky is seen (packs' sky test). No back-face
  culling. `blend.<program>` overrides the blend.
- Everything is scaled down together if the far plane (4 × `far`) is closer than the
  disc's rim; packs only use directions.
- Textures: `sky::CelestialTextures::load(&stack)` reads 26.x
  `textures/environment/celestial/sun.png`, else the older `environment/sun.png`, and the
  moon's eight phases through `aktis_assets::MoonPhases` (the 26.x
  `celestial/moon/<phase>.png` files or the older `moon_phases.png` grid), from the client
  jar and resource packs. `sky::moon_grid` packs the phases once into one 4 × 2 texture
  (phase 0 top left, row by row; cells the size of the largest image, smaller ones scaled
  up, nearest); each frame `sky::moon_uv(Scene::moon_phase())` gives the moon quad's
  rectangle, so a phase change uploads nothing. A new moon is drawn with its dark texture
  (additive, so it adds about nothing). Without a complete set of phases, 26.x
  `full_moon.png` stands for every phase. `ShaderPackRenderer::set_celestial` takes them; a
  missing texture means that body isn't drawn.
- Checked with a handmade pack (`tests/sky_gpu.rs`): disc pixels carry half the sky colour
  only under `renderStage` SKY, below the horizon the fog-coloured clear shows, the sun and
  the full moon add their raw texture colour where their direction projects, no depth is
  written; stars appear with renderStage STARS. The phase picks the grid cell (M19 task 6):
  a third quarter lit on half its cell lights about half the full moon's pixels and none
  of its colour, and a new moon gives the same picture as no moon. BSL v10.1.8 draws its sky gradient, clouds
  and sun (`runner_builds_the_pack` with `AKTIS_TEST_CLIENT_JAR`).
- While building this, the atlas turned out to be uploaded as `Rgba8UnormSrgb` (shaders got
  linear values, so packs that linearize, as BSL does, would have darkened textures twice).
  The atlas and the sky textures are now sampled raw (`Rgba8Unorm`), like the game's.

### Clouds (M19 task 5b, working)

`gbuffers_clouds` (→ `gbuffers_textured`…) draws the scene's `[clouds]` layer, the same
boxes the path tracer and the preview show ([scene.md](scene.md), [render-core.md →
clouds](render-core.md)). Aktis's own construction after the game's look; nothing copied.

| Piece | Rule |
|---|---|
| When | The scene's clouds are on, the world has a cloud map (`environment/clouds.png`, read with the sun and moon: `CelestialTextures::clouds`) and the pack doesn't set `clouds=off` (then the program isn't built) |
| Mode | `clouds=` in `shaders.properties`: `off`; `fast` = one flat layer at the boxes' bottom, an up and a down face per run; `fancy` or unset (or unknown) = boxes |
| Geometry (`clouds::cloud_mesh`) | Every column within `CLOUD_RANGE` (2048 blocks) of the camera whose texel is cloud is a box. Per map row the boxes merge into runs (split where the map repeats): one top and one bottom quad per run, a side at each run end, north and south sides only where the neighbouring row is clear (merged along the run); faces between boxes are left out. About 18,000 quads (3 MiB) for a 256² map with a third cloud; built in 2–4 ms |
| Vertices | Relative to the camera's block when built, drawn as terrain (`DrawKind::Terrain`, so `chunkOffset` and `gl_ModelViewMatrix` as for terrain). Colour white × the face's shade (top 1.0, bottom 0.7, east/west 0.9, north/south 0.8), alpha 0.8 (the game's); texture coordinates = the cloud texel under the face (pulled in by 1/16 texel); full sky light; `mc_Entity` −1 |
| Texture | `gtexture` is the cloud texture: white with the map as alpha (as the game's `clouds.png`), nearest, clamped |
| Rebuilt | When the camera enters another cloud column, the layer's settings (height, size, offsets: drifting clouds rebuild every frame) or the map change |
| Draw | After the translucent entities and beams, `renderStage` 20 (CLOUDS); depth test and write, back faces culled, blended like water and alpha-tested at 0.1 unless the pack says otherwise; no clip box, not in the shadow pass |

Checked by `tests/clouds_gpu.rs`: looking up from below a handmade map (one cloud texel,
one clear), the centre pixel shows a box bottom (shade 0.7, white opaque texel, stage 20),
the sky shows through clear columns, `clouds=fast` draws no sides, and `clouds=off`, clouds
off in the scene or no map draw nothing. Unit tests in `clouds.rs` check modes, merged
runs and the faces left out, shading and texels, the flat layer and the origin.

### Weather (M19 task 5c, working)

`gbuffers_weather` (→ `gbuffers_textured_lit`…) draws rain and snow while the scene's
`[weather] rain` is above 0 (ADR 0043). Aktis's own construction after the game's look;
nothing copied.

| Piece | Rule |
|---|---|
| Columns | Every block column within `WEATHER_RADIUS` (10) of the camera, a circle (317 columns). The engine finds them in the world (`weather::grid_columns`, passed with `set_weather_columns`): the ground is the top of the highest non-air block in the selection (leaves and glass count; no heightmap), the light the saved light at the ground or eye height, whichever is higher. Without a world every column is open, with the camera's light (`open_columns`) |
| Rain or snow | Snow where the column's biome is colder than 0.15 (`SNOW_BELOW`; the biome's base temperature, without the game's cooling with height); without biome data there, the camera's biome; plains (rain) without any. Biomes without precipitation (deserts) still rain: open question |
| Geometry (`weather::weather_mesh`) | One quad per column, 1 block wide, centred on it and turned to face the camera (any way up), from the ground or 10 below the eye, whichever is higher, to 10 above the eye; nothing when the ground is higher. Cut where the texture wraps, since vertex UVs can't repeat |
| Vertices | Relative to the camera's block, drawn as terrain (`DrawKind::Terrain`); white, alpha `rainStrength` × (0.5 + 0.5 × (1 − d²/100)), d = horizontal distance; the column's light; normal towards the camera; `mc_Entity` −1. Rebuilt every frame (about 2,000 quads) |
| Texture | `gtexture` is `environment/rain.png` or `snow.png` from the jar and resource packs (`CelestialTextures::rain` / `snow`; a missing one isn't drawn), u across the quad, 4 blocks per texture height, scrolling down `frameTimeCounter` × 10 (rain) or × 1 (snow) blocks a second from a random start per column |
| Draw | After the clouds, rain first then snow (two draws, same uniforms), `renderStage` 21 (RAIN_SNOW); depth test and write, back faces culled, blended like water, alpha-tested at 0.1 unless the pack says otherwise; no clip box, not in the shadow pass |
| Sky | Rain greys `skyColor` and darkens `fogColor` (see "Uniforms") and fades the stars, sun and moon by (1 − rain) (`sky_mesh`'s `rain`) |

Checked by `tests/weather_gpu.rs`: in the open, looking level, the centre pixel shows the
nearest streak with the rain texture, the rain strength as alpha and stage 21;
`rainStrength` and `wetness` reach the final pass; a cold camera biome draws snow; no rain
or no textures draw nothing. Unit tests in `weather.rs` (columns, ground, cutting at
texture wraps, alpha, light, scrolling, origin), `sky.rs` (fading) and `frame.rs` (sky and
fog colours).

## BSL bring-up (M5 task 9, working)

`tests/pack_real.rs` renders a real world with a real pack (gated, see
`docs/dev/testing.md`): the world around spawn, the vanilla mesh and entities, the atlas,
the pack's block ids, the sun and moon from the jar, then warm-up frames (default 16) at
1280×720 under a validation error scope.

| View | Result (BSL v10.1.8, Test save, radius 4) |
|---|---|
| Day overview | Trees, grass, beach, ocean with sky reflections, ruined portal, clouds, sky gradient |
| Close-up (oak log) | Textures correct, no atlas bleeding |
| Night | Stars, dark sky, lava and magma glowing, torch light on sand |

3.9 ms per frame on an M5 Max; 16 programs (sky included), no errors.

Fix found on the way: buffer formats without alpha (`RGB8`, `RGB16F`, `R11F_G11F_B10F`, …)
map to RGBA wgpu formats, so passes stored and read back an alpha GL doesn't have. Colour
targets of those formats now write RGB only (`write_mask`) and clear alpha to 1, so they
read alpha 1 as in GL (`runner::has_alpha`).

Gaps left at the end of M5 (see "Open questions"): no shadows (added in M6, "Shadow pass"), flat terrain light
(no smooth lighting or AO), the water surface's light is its own block's (the game takes
the brighter of it and the block above, so the surface is slightly darker here).

## Performance (M5 task 11)

BSL v10.1.8, 1280×720, Apple M5 Max (Metal), release build, `tests/pack_real.rs` (64
frames, overview camera, noon). Frame times include the final readback.

| Save | Radius | World load + mesh | Pack build (warm / cold shader cache) | ms per frame |
|---|---|---|---|---|
| Test | 4 | 0.06 s | 0.19 s / 1.7–1.85 s | 2.4 |
| Test | 8 | 0.12 s | 0.31 s | 3.3 |
| Test2 | 4 | 0.05 s | 0.18 s | 2.3 |
| Test2 | 8 | 0.13 s | 0.31 s | 3.4 |

"Pack build" = reading the pack, compiling all programs, building the atlas and pack
geometry and uploading them. The first build after a change compiles every Metal pipeline
(1.7–1.85 s for BSL, measured in tasks 7 and 10); macOS caches them, so later builds of the
same pack take a fifth of a second. In the app the warm-up (16 frames) takes about 50 ms.
Pack vertices were 52 bytes at the time (`geometry.rs`), about 4× the preview's; 44 bytes
since M8 task 2c.

**M6 (2026-11-30), with shadows.** Same machine and test, 128 frames, overview camera,
sun 200°/55°, two runs each; frame times agree within 0.1 ms. Pack build is warm: the first
build after a change takes 1.7–1.85 s for BSL (M5) and about 1.8 s for Complementary (M6 task 4) while Metal compiles
the pipelines.

| Pack | Save | Radius | World load + mesh | Pack build | ms per frame |
|---|---|---|---|---|---|
| BSL v10.1.8 | Test | 4 | 0.05 s | 0.20 s | 2.9 |
| BSL v10.1.8 | Test | 8 | 0.13 s | 0.32 s | 4.6–4.7 |
| BSL v10.1.8 | Test2 | 4 | 0.04 s | 0.19 s | 2.6 |
| BSL v10.1.8 | Test2 | 8 | 0.13 s | 0.32 s | 4.7 |
| Complementary r5.10 | Test | 4 | 0.05 s | 0.37 s | 3.6 |
| Complementary r5.10 | Test | 8 | 0.13 s | 0.49 s | 5.7 |
| Complementary r5.10 | Test2 | 4 | 0.04 s | 0.36 s | 3.1–3.2 |
| Complementary r5.10 | Test2 | 8 | 0.13 s | 0.48 s | 5.3–5.4 |

BSL's shadow pass (2048² map) costs about 0.7–0.9 ms of that at radius 4 (task 5). The
shadow pass draws the whole selection with no culling, which shows at radius 8 (M5 without
shadows: 3.3–3.4 ms).

## Engine (M5 task 10, working)

`ShaderPackEngine` (`engine.rs`) is the `RenderEngine` the app uses. It holds a built
`ShaderPackRenderer` (`set_renderer`, `take_renderer`) and the world's block grid and view
distance (`set_world`), and fills the per-frame inputs a pack needs beyond the scene:

| Input | Value |
|---|---|
| `frameCounter` | Every frame this renderer drew; keeps counting across view changes |
| `frameTimeCounter`, `frameTime` | From `FrameInput::clock`: time (wrapped at 3600 s) and seconds per frame; 0 and 1/60 for a still |
| Previous frame | When the clock's frame directly follows the last frame rendered (`FrameClock::follows`), `gbufferPrevious*` and `previousCameraPosition*` come from that frame's camera; otherwise (a still, a jump, the same frame again as in the warm-up, or a new renderer) previous = current |
| `eyeBrightness`, `isEyeInWater` | Saved light and block at the camera's block (full sky light, dry without a world) |
| `far` | The selection's radius + half a chunk, in blocks |
| `shadowDistance`, `shadowIntervalSize` | The renderer's (`shadow_distance()`, `shadow_interval()`) |

It is a real-time engine with a warm-up (`warm_up()`, `render-core.md`): every `render`
draws a full frame; `reset()` (the view changed) only restarts the count of frames for this
view, and a still view counts as finished after `WARM_UP_FRAMES` (16). History buffers
stay, as in the game. `output()`'s generation changes with the size or the renderer.
`find_packs(dir)` lists a `shaderpacks/` folder: `.zip` files and folders with `shaders/`
at the top or one folder down.

**Props** (M17 task 4, ADR 0037): `set_prop_source` gives the engine a `PropSource` (placed
round the kept mesh's origin, `PackWorld::prop_source`, which a moved selection keeps); each
`render` meshes the scene's props when they changed and turns them into pack vertices with
`SectionBuilder` (entity quads, `mc_Entity` −1, lit by the world's light at their block,
`entityId` from the renderer's `entity_ids()`) against the uploaded atlas's layout
(`Atlas::layout()`, kept by `finish_world` as `atlas_layout()`).
`ShaderPackRenderer::set_props(gpu, origin, sections)` uploads their entity groups as a
second `GpuGroups`, drawn after the world's in the entity draws (M19 task 5; before, a
second `GpuWorld` drawn in every terrain pass). A new renderer, world or source marks the
props stale; `finish_world` and `clear_world` drop them. Checked by
`props_are_drawn_as_entities`.

Building happens off the UI thread in the app (`docs/subsystems/app.md` → "Shader packs"):
`ShaderPackRenderer`, `ShaderPack` and the engine are `Send`, and wgpu creates pipelines and
buffers from any thread.

## Design

### Pipeline to emulate

Built in M5, the shadow stage in M6 (task 3); missing programs are listed under "Status".

| Stage group | Programs | Notes |
|---|---|---|
| Shadow | `shadow`, `shadow_solid`, `shadow_cutout`, `shadow_water` | Renders the shadow map from the light's view (M6, "Shadow pass"). |
| Geometry | `gbuffers_terrain`, `gbuffers_water`, `gbuffers_entities`, `gbuffers_skybasic`, … | Fill `colortex*` + depth. Fallback chain when a program is missing (e.g. `gbuffers_water` → `gbuffers_terrain` → `gbuffers_textured`). |
| Deferred | `deferred`, `deferred1…` | Full-screen passes after opaque geometry. |
| Composite | `composite`, `composite1…` | Full-screen post passes. |
| Final | `final` | Writes the output image. |

Also needed: `shaders.properties` (settings, blend modes, custom textures, buffer formats),
pack option menus (`#define` toggles), `colortex0–15`, `depthtex0–2`, `shadowtex0/1`,
`shadowcolor0/1`, and dozens of built-in inputs (`gbufferModelView`, `sunPosition`,
`cameraPosition`, `frameTimeCounter`, `worldTime`, …).

### Shader translation

See "Compiling" below (ADR 0004, ADR 0014).

### Compatibility strategy

- Test packs in order: BSL → Complementary → others. Keep a compatibility table here.
- Temporal effects (TAA, accumulated clouds) need several warm-up frames per still.
- Iris (LGPL-3.0) is the behavioural reference; no code copied.

## Compatibility table

| Pack | Version | Status | Notes |
|---|---|---|---|
| BSL | v10.1.8 | **Renders, with shadows** (M5 and M6 targets met) | Test and Test2 by day, sunset and night: trees, beach, snow, water with sky reflections, clouds, stars, block light. Shadows from trees, leaves and terrain, by the moon at night, no acne; 2048² shadow map, `shadowHardwareFiltering` (2×2 filter under BSL's own 9 samples). No validation errors, no unset uniforms. 19 draws (16 default-pipeline programs, `shadow` for solid, cutout and translucent terrain), at most 8 textures and 4 samplers in one program. Census: 29 of 32 programs to MSL and HLSL; the others are the Distant Horizons programs (`dhMaterialId`) and the disabled `shadowcomp`. Custom texture `texture.composite.colortex7` (lens dirt, off at defaults). Horizon from the game's `fogColor` (paler since M6 task 7). 2.6–2.9 ms per frame at radius 4 (see "Performance"). Loader: 32 programs in `world0`, 385 options, 17 custom uniforms. Missing: clouds drawn as geometry, entities beyond paintings, frames and displays |
| Complementary Reimagined | r5.10 | **Renders** (M6 target met) | Test and Test2 by day, sunset and night: terrain, trees, beach, snow, water, shadows (2×2 filtered), light shafts, its blocky clouds (custom textures `texture.deferred.colortex3` and `texture.gbuffers.gaux4` = `cloud-water.png`, linear and repeating), stars. Per-buffer blends (`blend.gbuffers_water.colortex4/8`, `blend.gbuffers_textured.colortex4`) honoured. No validation errors. 18 draws (all 15 programs of its pipeline, `shadow` three times), at most 14 textures and 4 samplers in one program, though every program declares the same 24 (unused ones dropped, M6 task 1). Census: 30 of 33 programs (`modf`/`frexp` helpers, Iris core names, `gl_VertexIndex` from M6 task 2); the others are `dh_terrain`/`dh_water` (Distant Horizons, `dhProjection`) and the disabled `shadowcomp` (voxelisation, `voxel_sampler`). Its border fog fades the edge of the loaded area into the sky by day (M6 task 7, `fogColor`); a faint edge stays at sunset and night. 3.1–3.6 ms per frame at radius 4. Loader: 437 files, overworld through `*` → `world0`, 37 programs (composite3 and shadowcomp off at defaults), 411 options, 31 custom uniforms, Colorwheel programs (`clrwl_*`) ignored; `gbuffers_terrain` 89 uniforms (1824-byte block). Missing: as BSL, plus its options that need images or compute (off at defaults) |

| Complementary Unbound | r5.10.1 | **Renders** (M24) | As Reimagined: 30 of 33 programs at defaults (the same three as Reimagined fail, as before). `COLORED_LIGHTING=256` builds and shows coloured block light (vertex replay). Its world-space reflections need storage buffers (`IRIS_FEATURE_SSBO`, `bufferObject.0` up to 810 MB), so they stay off, and with them its `customTexture.textureAtlas` line |
| Sildur's Vibrant High | v2.02 | **Renders** (M24) | All 21 programs build (stage files without `#version`, matrix varyings, inputs its vertex stage leaves out: rules 17, 18, 20). Sky, trees, water, shadows look right; 5.3 ms per frame at radius 4. No feature flags |
| Photon | v1.4 | **Renders, with faults** (M24) | 59 of 64 programs at defaults: the others are disabled ones that `#error` (`composite2`, `setup`, `shadowcomp`), `composite3` (inactive, mismatched `#endif`) and `dh_water` without `DISTANT_HORIZONS`. Needed rules 17, 19, 21, `mat.c.r` custom uniforms, `CAT_*`/`PPT_*` and 3D custom textures matched by dimension. Its clouds are checkerboard-upscaled over time (warm up 64+ frames). Fault: block sides facing away from the sun come out nearly black (ambient and sky SH reach `deferred4`; cause not found). `COLORED_LIGHTS` builds except `shadowcomp` (an image passed to a function without a format). Colorwheel (`clrwl_*`), Photonics and Voxy programs are ignored. 9.5–10.6 ms per frame at radius 4 |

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

**The spike patch** (crude identifier rewriting on preprocessed text; replaced by the real
patcher in task 3, see "Compiling").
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
| 11 | `shadow2D` → manual compare (since M6: `texelFetch`, with GL's 2×2 filter emulated, ADR 0017) | naga rejects a depth comparison on an image declared as `texture2D` (GLSL can't declare a depth texture type; "Invalid scalar") |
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

- Storage buffers (`bufferObject.N`, `IRIS_FEATURE_SSBO`) aren't supported, so Unbound's
  world-space reflections (and its `customTexture.textureAtlas`) stay off. (Default: keep,
  M24 answer 5; a milestone of its own if wanted.)
- Vertex-stage image writes of entity, block-entity and `dh_shadow` programs are dropped,
  not replayed, and vertex-stage image atomics are no-ops everywhere (naga's SPIR-V reader
  can't read image atomics). Complementary's dropped items and entities give no coloured
  light. (Default: keep until a pack voxelises terrain with them.)
- The vertex replay runs every frame over every terrain vertex in the shadow passes, though
  the volume only changes with the world. (Default: keep; skip it on frames whose world
  hasn't changed if profiling shows it.)
- Photon: block sides facing away from the sun render nearly black; the ambient and sky SH
  values reach `deferred4`, the cause is elsewhere. (Default: investigate in a later
  milestone with Iris side by side.)
- An image passed to a function without a format can't be translated (glslang refuses a
  format qualifier on a parameter), so Photon's coloured-light `shadowcomp` fails.
  (Default: keep; inline such calls if more packs do it.)
- `biome_category` is always 0 (`CAT_NONE`), so packs that pick weather or colours by
  category (Photon's sandstorms) take their default. (Default: map vanilla biomes to
  categories if a pack shows it.)
- A resource-location texture that didn't load when the pack was built (no world yet)
  waits for the next build; a kept pack only reloads the ones that loaded. (Default: keep;
  the app builds the pack with the world's stack.)
- A program that runs several times a frame would see only its last uniform values, since
  uniforms are written before the frame's commands run. Entity and block-entity draws
  avoid it with a uniform buffer per draw (M19 task 5); no other program runs twice.
- Clouds are white by day and night: the game tints them with the time of day and
  weather. (Default: add the game's cloud colour if a pack shows bright clouds at night.)
- `cloudHeight` stays 192, whatever the scene's cloud height; packs that draw their own
  clouds keep their usual height. (Default: keep.)
- With the camera inside the cloud layer, the box around it is culled from inside (the
  game draws inner faces then), and blended cloud faces aren't sorted. (Default: keep.)
- Rain falls in biomes without precipitation (deserts, badlands, savannas), where the game
  draws none, and snow ignores the game's cooling with height. (Default: keep, as decided
  for M19 task 5c; follow the biome's precipitation if deserts look wrong.)
- Weather streaks stop at the highest non-air block, so they also stop at leaves, glass
  and fences, and they don't splash or make the ground wet; there is no thunder.
  (Default: keep.)
- Chests, shulker boxes, beds, bells and the lectern and enchanting-table books are block
  entities in the game but ordinary block models in Aktis, so they draw as terrain, not
  with `gbuffers_block`. (Default: keep; move them if a pack treats them differently.)
- Blended entity and block-entity quads and beacon beams cast no shadow (Iris draws
  translucent entities into the shadow map too). (Default: keep until a pack shows it.)
- A pack with no program on an entity group's fallback chain draws no entities there,
  where the game would use its own shaders. (Default: keep; real packs have
  `gbuffers_textured`/`gbuffers_basic`.)

- Packs are written for a perspective camera: with an orthographic one (M11 task 5) the
  terrain is right, but sky, fog and effects that rebuild view rays or linear depth from
  `near`/`far` may look wrong. (Default: leave it; see whether packs cope once people use it.)
- Far terrain's materials are guessed from block names. (Default: keep until a pack's far
  terrain looks wrong.)
- `dh_shadow` draws every far vertex again each frame, with no culling against the shadow
  box. Neither target pack has `dh_shadow` (both set `dhShadow.enabled = false`), so no
  real pack has been measured. (Default: cull by section if a pack is slow.)
- A pack with `dh_shadow` but no `dh_terrain`/`dh_water` gets no far terrain: the app
  uploads it only for packs that draw it (`has_dh_programs`). (Default: keep; Iris needs
  `dh_terrain` too.)
- With far terrain, `far` shrinks to the distance to the detail area's edge; near an edge,
  packs that hide detail terrain beyond `far` (BSL) show far columns there instead of
  textured blocks. (Default: keep; it's what avoids holes. Re-centring, task 9, keeps the
  camera nearer the centre.)
- Far pack vertices are 4 × 44 B per quad (164 MiB at far radius 128), 4× the preview's.
  (Default: accept; a smaller far vertex if the budget shrinks detail radii for it.)

- Per-map shadow compare filtering (`shadowHardwareFiltering1`, `shadowtex1Nearest`):
  one setting covers both maps because compares often reach the map through a function
  parameter (ADR 0017). (Default: keep; pass the map's index where the call site names it
  if a pack needs it.)
- The shadow pass draws the whole selection and ignores `shadow.culling` and
  `shadowDistanceRenderMul`. (Default: fine at small radii; cull to the shadow box when big
  worlds (M8) or a pack needs it.)
- `shadow_water` blends like `gbuffers_water` by default (as the game's translucent render
  type would). (Default: keep; check against Iris if coloured shadows look off.)
- Options defined in the program files themselves (BSL's `#define FSH`, `#define OVERWORLD`)
  are discovered as on/off options, as Iris's line rules also do; they reach the properties
  preprocessor as defined macros. (Default: keep, matching Iris.)
- A boolean `#define` counts as an option if any scanned file `#ifdef`s it; Iris checks per
  program after includes. (Default: keep the simpler rule until a pack differs.)
- `MC_GL_VERSION` 460 makes packs pick their newest GLSL paths, some of which may use
  features Aktis can't translate. (Default: keep 460; revisit if a pack breaks on it.)
- Inter-stage varyings: the app asks for the adapter's limit (31 on Apple GPUs); Photon's
  `deferred4` needs 19 locations once its matrices and structs are split (rule 17), so an
  adapter with wgpu's default 16 fails that pipeline. (Default: pack scalar varyings when a
  pack needs it; not yet checked on Windows.)
- Sampler-name shadowing is tracked per function, not per block scope. (Default: keep.)
- Smooth lighting and ambient occlusion (vertex colour alpha with `separateAo`) aren't
  computed; terrain gets flat light and AO 1. (Default: add after BSL renders, if the
  difference shows.)
- Pack vertices are 44 bytes (M8 task 2c; 52 before). Positions take 12 of them: smaller
  positions (16-bit, relative to a region) would need one draw per region with its offset.
  (Default: keep; revisit if the shader pack's memory limits the detail radius.)
- The sun is drawn along Aktis's sun direction, while BSL computes its own sun from
  `sunAngle` and `sunPathRotation` (the game's arc); they disagree when Aktis's azimuth
  isn't on that arc. (Default after task 9: keep Aktis's direction; BSL's images look
  right with it, and the game's arc would part ways with the path tracer.)
- Water surface light: fluid top faces use their own block's light; the game uses the
  brighter of it and the block above. (Default: fix when it shows in a comparison.)
- No sunset fan (`renderStage` SUNSET) and no dark disc below the horizon (the game only
  draws it when the camera is below sea level). (Default: add if a pack needs them.)
- `fogColor` leaves out the game's sunset tint towards the sun, so Complementary's
  render-distance edge shows faintly at sunset. (Default: keep; add the tint if it shows in
  a still worth rendering.)
- Bind groups are created every frame (a few dozen); cheap so far. (Default: cache per
  flip state if profiling shows it.)
- A gbuffers program sampling a buffer it writes gets the other side, where Iris reads
  the same texture (undefined in GL). (Default: keep; watch for packs that rely on it.)
- Integer vertex input declarations (`in ivec2 mc_Entity`) can't read the float buffer.
  (Default: error in task 7 until a pack needs them.)
- A changed option compiles the whole pack again (about 0.5–2 s for BSL or Complementary).
  (Default: keep; recompile only programs that include a changed file if it feels slow.)
- Options are saved per pack file name, so two packs with the same name share their values
  (ADR 0041). (Default: keep; invalid values are dropped.)
- `screen.*.columns` is ignored: the options panel is one column. (Default: keep.)
- Fallback plan: an optional Fabric + Iris backend controlled by Aktis, if emulation stalls?
