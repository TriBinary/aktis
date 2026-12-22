# Testing

## Layout

- **Unit tests:** `#[cfg(test)] mod tests` next to the code.
- **Integration tests:** `crates/<crate>/tests/*.rs`.
- **Fixtures:** `crates/<crate>/tests/fixtures/`, **self-made only** (ADR 0002). Folder
  layouts are preferably built in temp folders by the test itself (see `install.rs` tests).

## Real-asset tests (opt-in)

Tests that need a real client jar or world read paths from environment variables and skip
when they are unset:

| Variable | Meaning |
|---|---|
| `AKTIS_TEST_LAUNCHER_DIR` | Vanilla `.minecraft`, Prism data folder or Prism instance folder (`aktis-assets/tests/install_real.rs`) |
| `AKTIS_TEST_CLIENT_JAR` | Path to a Minecraft client jar (`aktis-assets/tests/stack_real.rs`: also prints the jar's resource-pack format and loads 中 from the default font's `unihex` fallback (M21 task 12), `blockstate_real.rs`, `model_real.rs`: also builds the texture array and prints its size, memory and LabPBR map counts; it uses `AKTIS_TEST_PACKS` and `AKTIS_TEST_TEXTURE_SIZE` when set; `item_real.rs`: loads every item definition, selects its models for an item frame, bakes them and prints counts, time and the unsupported special renderers; `biome_real.rs`: the jar's biome colours, M10) |
| `AKTIS_TEST_TEXTURE_SIZE` | Texture layer cap for `model_real.rs` and `pt_real.rs` (default 128) |
| `AKTIS_TEST_WORLD` | Path to a save folder (`aktis-world/tests/world_real.rs`: loads 9×9 chunks around spawn, blocks, light (checks open sky and caves, prints light at glowing blocks) and entities (prints the entity stats and the kept entities); `aktis-render/tests/mesh_real.rs` with the jar (also meshes the selection's entities and prints their stats); `aktis-render/tests/caves_real.rs` with the jar (M22 task 3: quads with and without the cave mask, sides open and closed, by height, the mask's time and size; with a GPU, the preview from three surface cameras both ways, no pixel off by more than 1; `AKTIS_TEST_RADIUS`, default 8); `aktis-pt/tests/accel_real.rs` with the jar: quad-grid memory/build time, 160×90 CPU-traced camera rays, spot checks against brute force) |
| `AKTIS_TEST_RADIUS` | Chunk radius for `mesh_real.rs`, `preview_real.rs`, `accel_real.rs` and `real_world_reuse_timing` (default 4); prints timings and counts |
| `AKTIS_TEST_PACKS` | Resource packs (separated like `PATH`, lowest priority first) for `model_real.rs` (blockstates only a pack has are reported, not failed), `pt_real.rs` (also times the path view with PBR off and saves the map views) and for the rebuild in `aktis-app` `loader::tests::real_world_reuse_timing` (with the jar and world: full load vs. a rebuild reusing its blocks; without packs the two meshes must be equal). Run `cargo test --release -p aktis-app real_world_reuse -- --nocapture` |
| `AKTIS_TEST_PNG` | `preview_real.rs` saves its 1280×720 frame here (look at it to check rendering); with `AKTIS_TEST_FAR` it draws far terrain out to that radius, `AKTIS_TEST_CAMERA` (`x,y,z,yaw,pitch`) moves the camera |
| `AKTIS_TEST_PNG_DIR` | Folder for images: `pt_real.rs` (preview, albedo view and a diff with differing pixels in magenta, overview camera, 1280×720, plus a 256-spp `pt_real_path.png`; with LabPBR packs also `pt_real_path_nopbr.png`, `pt_real_normal_map.png`, `pt_real_specular_map.png`), `pt_bench.rs` (`pt_bench_256spp.png`) and `pt_gpu.rs` (mixed-block scene) |
| `AKTIS_TEST_FOG` | Fog density for `pt_real.rs`'s path view (base y 63, falloff 0.05): timings and `pt_real_path.png` with fog |
| `AKTIS_TEST_CAMERA` | `x,y,z,yaw,pitch` for `pt_real.rs` and `pack_real.rs` instead of the overview camera (e.g. aimed at a lit area or water) |
| `AKTIS_TEST_SUN` | `azimuth,altitude` of the sun for `pack_real.rs` (e.g. a negative altitude for night) |
| `AKTIS_TEST_FRAMES` | Warm-up frames before `pack_real.rs` reads its image (default 16) |
| `AKTIS_TEST_SHADERPACK` | A shader pack (`.zip` or folder with `shaders/`) for `aktis-sp/tests/pack_real.rs` (with the jar and world) and `aktis-sp/tests/pack_census.rs`: what the loader reads (`pack_listing`), the census of every overworld program through `ProgramCompiler` to MSL and HLSL (layout sizes, draw buffers, first error), and `gbuffers_terrain` as a GPU pipeline. Packs are never committed (licences) |
| `AKTIS_TEST_FFMPEG` | The ffmpeg for `encodes_a_short_sequence_with_each_preset` (e.g. the one `scripts/build-ffmpeg.sh` builds); unset = the app's own search. CI's `ffmpeg` job sets it to the bundled build |
| `AKTIS_TEST_SP_DUMP` | Folder where `pack_census.rs` writes each compiled stage's patched GLSL (`<program>.<vsh/fsh/csh>.glsl`) |
| `AKTIS_TEST_BIG_RENDER` | Runs `job_runner::tests::big_renders_stream_within_a_row_of_tiles` (M22 task 7, GPU): a 32 768² still at 1 spp to a PNG and its EXR copy; checks the writer held at most a row of tiles plus a tile and prints the time, that bound, the peak resident memory and the file sizes. Takes minutes and several GB in the temp folder |
| `AKTIS_BENCH` | Runs `aktis-pt/tests/pt_bench.rs`: a generated radius-8 world (no assets needed), prints quad-grid size/build time and ms per pass for the albedo view and the path view with 0, 2 and 5 bounces at 1280×720; with the jar and world also the app benchmarks `m7_frame_times` and `m8_big_world` (see aktis-app below) |
| `AKTIS_TEST_CENTER` | `x,z` block position to centre `m8_big_world`'s selection and `aktis-world/tests/lod_real.rs` on (default spawn), e.g. `-512,512` with radius 64 covers the whole `Test` save |
| `AKTIS_TEST_DETAIL` / `AKTIS_TEST_FAR` | Detail and far radius in chunks for `lod_real.rs` → `far_terrain_time_and_memory` (defaults 8 and 64; detail −1 = no detail area); `AKTIS_TEST_FAR` also sets `aktis-render/tests/lod_palette_real.rs`'s far radius (default 32) |

`pt_real.rs` also meshes the selection's entities, prints path-view ms/spp for 0, 2 and 5
bounces on the real world and, with the `denoise` feature (the default), the time
to read back and denoise a 64-spp 1280×720 image (saving `pt_real_64spp.png` and
`pt_real_64spp_denoised.png` with `AKTIS_TEST_PNG_DIR`). Run
timing tests with `--release`, e.g.
`AKTIS_BENCH=1 cargo test --release -p aktis-pt --test pt_bench -- --nocapture`.

These never run in CI.

## Denoiser (feature `denoise`, on by default)

`aktis_pt::denoise`'s unit tests (no GPU needed): `probe()` matches the build (`NotBuilt`
without the feature, a working CPU device with it; fails if the OIDN libraries can't be
loaded); a generated noisy wall with an albedo edge loses at least 3/4 of its RMSE and keeps
its stamp; mismatched image sizes are refused; the `Denoiser` worker always denoises the
newest of several queued inputs. GPU tests in `pt_gpu.rs`: the denoised 4 spp image of a
small scene is at least 2.5× closer to a 4096 spp reference than the raw one (display-space
RMSE at −2 EV, skipped without the feature; with `AKTIS_TEST_PNG_DIR` it saves the three
images), and `show_denoised` shows an image exactly through the tonemap only for its own
accumulation (refused after a pass, a reset or a resize; `show_raw` brings back the raw
image; no OIDN needed). Triangles: accel unit tests (a non-parallelogram quad becomes two triangles facing the same
way, hit heights and UVs equal the preview's triangulation solved independently, nothing hit
outside its footprint; triangle bounds and the α + β ≤ 1 test) and a GPU test: sloped water
(a source flowing two ways) looks the same in the albedo view and the preview (0.07 % of
pixels differ; with `AKTIS_TEST_PNG_DIR` it saves both). `accel_real.rs` checks
`quads + degenerate = mesh quads + skewed`.

Entities: `aktis-world` unit tests on handmade NBT (paintings in the 26.x and old forms,
item frames with and without items, block displays with decomposed and matrix transforms in
both block-state spellings, item displays) and a fixture world with an entity region file
(riders read, mobs skipped, out-of-selection and unreadable entities, a corrupt chunk, a
dimension without an entity folder).

Light: `aktis-world` unit tests (nibble order, uniform compaction, every missing-array rule
on a handmade chunk) and the fixture world, whose chunk (0,0) is saved with light (block and
sky arrays in Y=0, a light-only section Y=3 above the selection, sections with and without
blocks) and whose chunk (-1,0) has no `isLightOn` (`unlit`). `world_real.rs` checks a real
save: every chunk lit, sky 15 above the top block of 95 % of columns, sky 15 underground only
under an open column, and prints block light at glowing blocks.

Fog: `aktis_render::fog` unit tests (scene values clamped and made mesh-relative; optical
depth against numeric integration, also to infinity; sampled distances invert the optical
depth and escape exactly as often as the transmittance says; HG normalized, sampled mean
cosine = g); scene tests (TOML round trip with fog, pre-M4 `[fog]` sections load with
defaults); GPU tests: black fog in front of a glowing wall gives `L e^(−τ)`, white sunlit
fog in front of a black wall gives the single-scattering closed form (within 2–3 %; measured
0.4 % and 0.1 %), and the preview fades a wall to the fog colour by the same transmittance.
`AKTIS_TEST_FOG=<density>` adds height fog to `pt_real.rs`'s path view (timings and PNG).
Fog layers (M12 task 9): `erfc` against tables; a layer's optical depth against numeric
integration (level, steep, crossing and to infinity); thin, empty and extra layers dropped;
an empty list gives exactly today's extinction, depth and samples; sampled distances with
layers invert the summed depth; scene round trip (layers left out of the file when empty);
GPU (`pt_gpu.rs`): `black_fog_layers_absorb_as_their_optical_depth_says` (a grey sky seen straight up through
two black layers dims to within 2 % of `L e^(−τ)`; no layers: the plain sky) and `preview_fades_through_fog_layers_too` (cyan fog layers, the preview's
fade matches the CPU transmittance).

Shader-pack loading: unit tests in `aktis-sp` (`cpp` preprocessor and expressions, `macros`,
`options` line rules, `properties`, `programs` fallbacks) and `aktis-sp/tests/pack_load.rs`,
which writes a small handmade pack as a folder and as zips (at the top, one folder down,
with an unsafe `..` entry) and checks dimensions, includes, options, properties and
program enables.

Shader-pack geometry: unit tests (atlas grid placement, `block.properties` matching and
preprocessing, `PackVertex` layout, packed `mc_Entity`/`at_midBlock` values and their decode, half floats, tangents), mesh tests that every quad
records its origin (blocks, a waterlogged fluid face, painting quads on block boundaries),
and `aktis-sp/tests/pack_geometry.rs`: a handmade resource pack and grid with saved light,
checking ids, lightmap (boundary faces vs. inner planes and water), atlas UVs and
`mc_midTexCoord`, tint, `at_midBlock`, tangents, every atlas tile and mip against the array,
and an atlas upload read back from the GPU (skipped without an adapter).
`geometry_real.rs` (`AKTIS_TEST_CLIENT_JAR` + `AKTIS_TEST_WORLD`, optional
`AKTIS_TEST_SHADERPACK` and `AKTIS_TEST_RADIUS`) prints atlas size, build time, memory and
block-id coverage for a real save.

Shader-pack uniforms: unit tests of `uniforms` (sun angle on the daily arc, camera and
projection conventions, camera roll in `gbufferModelView` and `upPosition`, previous camera matrices and positions, `frameTime`, `frameTimeCounter` wrapping, sun direction in view space, terrain/full-screen matrices, lightmap
texture matrix, every custom-expression operator and function, variables vs. uniforms and
type conversion, BSL's `timeAngle`/`shadowFade` chain against hand maths, std140 block
writing). `pack_census.rs` → `uniforms_cover_the_pack` fills every enabled program's block
for a real pack and fails if a custom uniform doesn't evaluate.

Shader-pack runner: unit tests (buffer names, formats with and without device features,
buffer settings from consts, blend and alpha-test properties, sampler sources, lightmap and
noise stand-ins) and `aktis-sp/tests/runner_gpu.rs` (skipped without an adapter): a
handmade pack (terrain, deferred depth mask, blended water, two composites flipping
colortex0, a never-cleared history buffer, final) draws a handmade world; it checks exact
pixel values, that the image is upright, the cutout alpha test, no texels from
neighbouring atlas tiles, and the history over three frames. `AKTIS_TEST_PNG_DIR` saves
`runner_handmade.png`. A second test (M6 task 1) has a `final` pass sample 19 textures
(more than Metal's 16 samplers per stage): it must build with 3 shared samplers and read
the right values from each kind (buffers, depth). A third checks the `modf`/`frexp`
helpers' values on the GPU (negative numbers, vectors, exponents). M8 task 2c: the first
test also streams the world in one-quad batches (`begin_world`, `WorldUpload::push`,
`finish_world`) and must render the same pixels; `packed_attributes_reach_the_pack_exactly`
renders a block whose pack compares `mc_Entity` and `at_midBlock` with exact values
(legacy `vec4` and core `vec2`/`vec3` declarations). M8 task 8:
`distant_horizons_programs_draw_far_terrain` compiles a handmade pack with and without
`DISTANT_HORIZONS`: `dh_terrain` colours far terrain by `dhMaterialId == DH_BLOCK_STONE`, a
composite keeps colour where `depthtex0` or `dhDepthTex0` has depth and adds blue under
`#ifdef DISTANT_HORIZONS`; far stone, far dirt, the detail block and the sky each get their
colour, and without the flag the far area is sky. `pack_real.rs` takes `AKTIS_TEST_FAR` (far
terrain through the pack's `dh_*` programs). `pack_census.rs` →
`runner_builds_the_pack` builds a real pack's pipeline, prints textures and samplers per
built program, and renders two empty frames under a wgpu validation error scope.

Shadow pass (M6 task 3): unit tests of `runner::shadow` (settings from consts, option
defaults and Iris's defaults, clamping, shadowcolor names), sampler sources and
`uniforms::frame` (the snapped shadow centre, shadow draw matrices: the centre projects to
the middle of the map, `shadowDistance` to its edge, nearer the light = smaller depth), and
`aktis-sp/tests/shadow_gpu.rs` (skipped without an adapter): a handmade pack and world
(stone floor; floating stone, water and glass; 60° sun) whose terrain program writes what
`shadowtex0`, `shadowtex1` and `shadowcolor0` hold at each pixel's shadow position; checks
the open floor (lit), the stone's shadow (both maps, stone colour), the water's (only
`shadowtex0`, blended water colour) and holes in the glass's (cutout alpha test).
`AKTIS_TEST_PNG_DIR` saves `shadow_handmade.png`.

Shadow sampling (M6 task 4): `runner::shadow`'s filtering unit test
(`shadowHardwareFiltering`, the per-map setting winning, `…Nearest` options). The
`compile_rules` shadow test checks:

- the compare helper and its `constant_id = 0` filter constant are emitted;
- `CompiledStage::has_shadow_filter` is true on the fragment stage only;
- MSL and HLSL are written with the constant off and on, after `process_overrides`.

`shadow_gpu.rs` renders the same scene with a `shadow2D` terrain program twice: without and
with `const bool shadowHardwareFiltering = true;`. Both: lit floor 1, stone shadow 0.
Without the filter: every terrain pixel is 0 or 1, one step across the shadow's edge. With
it: soft edges (at least 10 pixels in between), and a rising ramp across the edge with
values on both sides of 0.5. `AKTIS_TEST_PNG_DIR` saves `shadow_compare.png` and
`shadow_compare_filtered.png`. The census resolves the filter override (on) before it
writes MSL and HLSL.

Custom textures and per-buffer blends (M6 task 6): unit tests in `runner::custom`
(parsing `texture.<stage>.<name>`, `customTexture.<name>` and `texture.noise`; raw,
resource-location, `begin` and unknown-stage lines dropped; matching by stage and buffer
alias; `.mcmeta` → sampler kind) and `runner::tests::per_buffer_blends_parse`.
`runner_gpu.rs` → `custom_textures_and_per_buffer_blends` uses a handmade full-screen pack
with PNGs written by the test:

- a 2×2 checker replaces `colortex3` in `final` (over `deferred`'s grey), and
  `customTexture.lutTex` samples it too; both nearest and repeating, checked texel by texel;
- a 2-texel ramp with `blur` + `clamp` is checked pixel by pixel against the linear,
  clamped value;
- `blend.composite=ZERO ONE ZERO ONE` keeps `colortex6` at 0, and
  `blend.composite.colortex7=off` gives 0.25.

`AKTIS_TEST_PNG_DIR` saves `custom_textures.png`.

Fog colour (M6 task 7): `uniforms::frame::tests::fog_colour_follows_the_game`. At noon
with 32 chunks it is the plains fog colour; at 4 chunks it is about 23 % of the way to the
sky colour; at midnight it is dark and bluish.

Sky: unit tests of `sky` (star brightness against the game's curve, disc/star/sun/moon
layout, fitting a close far plane) and `aktis-sp/tests/sky_gpu.rs`: a handmade sky pack,
day and night; checks the disc colour under renderStage SKY, the clear below the horizon,
the additive sun and full moon at their projected directions, and that no depth is written
(`AKTIS_TEST_PNG_DIR` saves `sky_day.png`, `sky_night.png`). With `AKTIS_TEST_CLIENT_JAR`,
`pack_census.rs` → `runner_builds_the_pack` loads the sun and moon from the jar and, with
`AKTIS_TEST_PNG_DIR`, saves `runner_pack_sky.png`.

Shader compiling: unit tests of the tokenizer, directive lifting and patcher
(`compile::{lex, directives, patch}`) and `aktis-sp/tests/compile_rules.rs`: handmade
programs (legacy gbuffers, samplers through functions and prototypes, shadow compares, core
style outputs and `RENDERTARGETS`, `bool` uniforms, `gl_Fog`, `gl_TexCoord`, includes and
inactive directives, error file and line, layout conflicts, Iris core attributes, compute
with images, a 24-texture header with 3 used (unused textures and samplers leave the layout
and the modules), samplers shared by kind across stages, still translating to MSL and
HLSL; `modf`/`frexp` with out parameters; Iris core uniforms and attributes used
undeclared, aliasing legacy inputs, `gl_VertexID`, packed `mc_Entity`/`at_midBlock` decoded for every float type) compiled through glslang and naga
with their layouts checked.

Shader packs (M5): `aktis-sp/tests/pack_census.rs` never fails on shader errors; it prints
the census (run with `--nocapture`; the Textures column is used / declared); `pack_listing` in the same file prints what the loader
reads (dimensions, programs with fallbacks and enables, options, properties). The GPU test
in the same file fails if BSL's
`gbuffers_terrain` stops compiling or can't become a pipeline; it skips without a pack or an
adapter. Example:
`AKTIS_TEST_SHADERPACK=path/to/BSL_v10.1.8.zip cargo test --release -p aktis-sp --test pack_census -- --nocapture`.

Real-world shader-pack render: `aktis-sp/tests/pack_real.rs` needs `AKTIS_TEST_CLIENT_JAR`,
`AKTIS_TEST_WORLD`, `AKTIS_TEST_SHADERPACK` and a GPU (skips otherwise). It renders the
world around spawn at 1280×720 from the app's overview camera, fails on a wgpu validation
error or a one-colour image, prints timings and pack errors, and with `AKTIS_TEST_PNG_DIR`
saves `pack_real.png`; the image is checked by eye (pack-derived images are never
committed). Options: `AKTIS_TEST_CAMERA=x,y,z,yaw,pitch`, `AKTIS_TEST_SUN=azimuth,altitude`,
`AKTIS_TEST_RADIUS` (default 4), `AKTIS_TEST_FRAMES` (warm-up frames, default 16). Run with
`--release -- --nocapture`. Unit test `runner::targets::alpha_channels` covers which pack
formats have alpha.

Shader-pack engine (M5 task 10): unit tests of `engine` (warm-up counting, `Send` for the
worker build), `pack::find_packs` (zips and pack folders in a temporary folder), and
`aktis-sp/tests/engine_gpu.rs`: a handmade pack whose `final` writes `frameCounter`, built
on another thread and driven through `RenderEngine` (output size, warm-up, `frameCounter`
across a reset, generation on resize; skips without a GPU), and, on a device with wgpu's
default limits (16 sampled textures per stage), a pass sampling 19 textures is skipped
with an error instead of a wgpu panic. M7: a pack writing `frameTimeCounter`, `frameTime`,
the camera's movement since the previous frame and how far it turned (`gbufferModelView`
vs `gbufferPreviousModelView`) checks stills, frame 0, consecutive frames, a jump, the same
frame twice and the one-hour wrap. App: `viewport` scheduler tests
for the warm-up kind (live while moving, settles, ignores pause), `shader_pack` (choice
lists, saved form, image names), `cli` (`--shaderpack`).

Water: `aktis_pt::water` unit tests (Fresnel at normal incidence, grazing, Brewster, monotone
from air; total internal reflection beyond the critical angle; Snell's law and mirror
directions; absorption reaches the tint at 8 blocks) and GPU tests: a floor under two blocks
of water lit by an overhead sun, a glowing wall reflected at a grazing angle over a black
floor, and an underwater camera looking at a glowing wall all match their closed forms within
2–4 % (measured 0.1–0.7 %).

Light sampling: `aktis_pt::lights` unit tests (triangles: half the area, samples stay inside;power = area × level, only glowing quads are
lights, the alias table's implied probabilities equal the power shares, stratified picks
follow them, empty lists, the solid-angle pdf integrates to the pick probability); GPU tests
in `pt_gpu.rs`: a floor lit only by a glowing cube 5 blocks away (Lambert, GGX and a
translucent glowing cube) has the same mean with light sampling (3 bounces, 4096 spp) as
hit-only (4 bounces, 16384 spp) within 3 % and at least 3× lower RMSE at 16 spp; worlds
without glowing blocks have no lights. `pt_real.rs` prints the light count and the 5-bounce
time with light sampling off. App unit tests (`denoising.rs`): settings defaults and old saved
files, automatic denoising once per finished image (not again after a failure, again after
Continue or a new accumulation), "Denoise now" only for a finished or paused image, and the
`denoised` file name. `pt_bench.rs` times readback, OIDN and display at 1280×720 with the
feature. A plain `cargo test --workspace` includes all of this (the first build downloads
OIDN, `docs/dev/getting-started.md` → "Denoiser"); `--no-default-features` runs the suite
without OIDN. CI does both on macOS and Windows (no GPU there, so only the unit tests use
OIDN).

## GPU tests

Every GPU test's `gpu()` helper skips (passes) when there is no adapter **or only a
software one** (`DeviceType::Cpu`: WARP on Windows CI, llvmpipe): CI has no real GPU, and on
WARP the job-runner tests took minutes each and then crashed the test process (access
violation / heap corruption). The macOS runners do have a (paravirtual) GPU, so the
GPU tests run there. The one exception is `aktis-pt/tests/pt_gpu.rs` →
`shaders_compile_on_any_adapter`: it builds the path tracer's and the preview's pipelines on
any adapter, software included, under a validation error scope and renders nothing, so
Windows CI still compiles the WGSL for DX12, with DXC (ADR 0055; FXC if `dxcompiler.dll` is
missing). New GPU tests copy the skip from an
existing `gpu()` helper.

In `aktis-app`, every test that makes a device takes a turn first
(`crate::gpu_turn::take()`, a lock held while the test runs): the job-runner tests (in their
`gpu()`), `renders_a_project_without_a_window` and
`released_geometry_is_rebuilt_without_compiling_again`, so only one device builds pipelines on
the macOS runners' paravirtual GPU at a time. New GPU tests in `aktis-app` take a turn too.

The macOS runners' paravirtual GPU keeps only the low 16 bits of an indexed draw's base vertex:
draws that start past vertex 65 535 of a buffer show other geometry. Truncating it the same way
on an M-series Mac gives CI's wrong image pixel for pixel; real GPUs draw it correctly. Tests
that compare preview images must keep each pass under 65 536 vertices (16 384 quads).

Metal inlines every function call, so each call site of the path tracer's traversal is
compiled again. With 25 inlined copies of `trace_scene` the path tracer's pipeline took 13 s
on an M-series Mac, and the macOS runners' Metal compiler gave up ("Compilation failed", then
a lost device). `aktis-pt`'s `heavy_functions_are_inlined_few_times` counts, with naga, how
many copies the entry point reaches with every call inlined and fails above a budget
(`trace_scene` 8, `transmittance_to` 3, `light_sample` 1).

Don't assert how fast a GPU is: the macOS runners' takes over 20 ms for a path-traced pass
that takes 0.15 ms on an M-series Mac.
`a_frame_budget_traces_several_passes_with_the_same_result` uses a 10 s budget for that
reason; `timer.rs` unit-tests the budget arithmetic.

Tests run in parallel in one process, so a temp folder named only after the process id is
shared by every test that makes one. Helpers used by more than one test add a per-call
counter (`Pack::new` in `pt_gpu.rs`) or a per-test tag (`ResourcePack::named` in
`runner_gpu.rs`) to the name.

Current GPU tests: `aktis-render/tests/preview_gpu.rs` (renders a red cube, checks the face
and sky pixel colours; draws the camera-path overlay; `catch_out_of_memory` passes a
successful upload through, M8 task 3; M12: `draws_the_nishita_sky_behind_the_world`, three
background pixels against the CPU sky, ACES and sRGB, within 4), `aktis-pt/tests/sky_gpu.rs`
(M12: the path tracer's sky with no world, 128 passes, every pixel against the CPU sky
averaged over 4 × 4 directions in the pixel: Nishita at noon away from the sun and at sunset
towards it, within 3; Preetham still within 2; task 4: a gradient within 3 and a solid colour within 2), `sky_gpu.rs` → `hdri_sky_matches_the_cpu_map_turned_and_mirrored` (task 2, within 2), `pt_gpu.rs` → `hdri_spot_lights_from_its_direction_with_less_noise_when_importance_sampled` (task 2: a 5.7° spot 45° up turned east lights a floor; the pillar's shadow falls west (east > 5 × west); at 16 spp the importance-sampled RMS error against a 2048-spp reference is under a third of BRDF sampling's (0.10 vs 1.55); without importance sampling 4096 spp give the same total within 3 %), `pt_gpu.rs` → `transparent_background_gives_alpha_0_over_the_sky_and_keeps_it_when_denoised` (M12 task 5: alpha 0 over the sky rows and 255 over the floor, floor rows byte-identical to the opaque image, the saved PNG equal to the output, a denoised image keeps the alpha, fog gives partial alpha rising towards the horizon); `preview_gpu.rs` → the red cube test also checks a transparent background clears to (0, 0, 0, 0) with the cube unchanged, `pt_gpu.rs` → `cloud_shadow_lands_where_the_sun_predicts` (M12 task 8: one 3 × 3 × 1 box in an 8 × 8 map, 5 blocks over a floor, the sun 45° up in the east; each floor cell the CPU `CloudLayer::transmittance` says is shaded is darker by more than 20 than every lit one (≈ 97 vs 192), all west of the box; clouds off with a map set is byte-identical to no map; the underside shows from below), `preview_gpu.rs` → `draws_the_cloud_layer_over_the_flat_sky` (a cloudy column's underside at alpha 0.8 over the flat sky, within 3; the clear column and clouds off show the flat sky), `pt_gpu.rs` → `moonlight_lights_the_night_dimly_from_the_moon` (M12 task 10: the sun 30° below the western horizon; at EV 0 the image is nearly black, at EV 8 the open floor matches albedo × (moonlight · sin 30° + glow) / π within 8 and the block's moon shadow falls west; a new moon is far darker) and `the_moon_shows_its_phase_and_stars_come_out_at_night` (the drawn moon overhead: full lit across, first quarter only on the right, gone with the disc hidden; looking up at EV 10 with no moon, stars give bright pixels at Stars 1, none at 0, and none by day), `pt_gpu.rs` → `seen_brightness_leaves_lit_surfaces_unchanged`
(M12 task 6: floor rows byte-identical with the seen multipliers raised and the disc hidden;
the sky brightens, the disc goes), water (M13) in `pt_gpu.rs`:
`waves_break_up_a_reflection_and_follow_the_clock` (a wall mirrored in water: noise waves
change it, a later clock changes it again, still water is byte-identical at any time),
`clarity_and_a_custom_colour_set_the_absorption` (a glowing wall behind 4 blocks of water
seen from under water, clarity 4 and 16 and a custom colour, each within 0.1 % of
`L · colour^(d/clarity)`), `murky_water_shows_light_shafts` (sun through a hole in a roof
over murky water: the shaft ~14× brighter than beside it; murk 0 dark there),
`the_water_plane_reaches_the_horizon` (the lower rows become water up to the horizon in the
path and albedo views) and `the_water_plane_stays_out_of_the_loaded_area_when_asked`
(outside only leaves the loaded floor byte-identical), `flowing_water_faces_are_traced_as_water`
(the flow layer is water: same image as the still layer); `preview_gpu.rs` →
`water_shows_from_below_in_the_custom_colour` (the surface from below takes the custom
colour; waves change it) and
`the_preview_water_plane_reaches_the_horizon_outside_the_detail_area`; CPU tests in
`aktis_render::water` (slope against finite differences, continuity, no repeat over 1000
blocks, tiled repeats, stays put across mesh origins, mean tilt 0.5°–10°) and
`mesh::fluid` (flow direction and UVs), `aktis-pt/tests/pt_gpu.rs` also
renders both engines at 1920×1080, a small size and 1920×1080 again (sizes, the same image,
the same framing), `aktis-pt/tests/pt_gpu.rs` (path tracer's albedo view against the
preview on handmade blocks: a red cube from two angles, the cube with the camera rolled 90°
(both engines agree, and the image is the level one turned counter-clockwise), animation
frames with their own noise (the same frame identical, frame 0 equal to a still, means
unchanged), a coplanar overlay with holes, a
cutout block and translucent glass; sky before upload; path view: a grey floor and the sky
match the expected radiance exactly through the tonemap, exposure doubles radiance, a sun
shadow falls on the cell away from the sun and open floor matches sun + sky, reset replaces
the accumulation; the camera sees the sun disk and bounces don't count it twice; materials: direct sunlight
under a blue glass roof is exactly (1 − alpha)² × blue and bounces add only blue, a cutout
sheet casts a 50 % checkerboard of sunlight, an emissive block shows albedo × level 15 ×
`EMISSION_RADIANCE` and lights the floor beside it but not far away; export: the saved PNG
holds exactly the displayed pixels; denoiser features: a grey floor gives its exact albedo and
an up normal in the path view and the AOV views (shown as the albedo's sRGB value and
(128, 255, 128)), the sky gives albedo 1 and normal 0, a reset drops them and the next pass
replaces them, an iron floor's albedo is its conductor F0 (the texture colour with PBR off),
and through a blue glass roof the mean albedo matches the pass-through probabilities with the
AOV view making the same random choices as the path view; specular: a smooth albedo-metal floor mirrors the zenith sky × F0, smooth gold reflects the
sun at exactly disk radiance × conductor Fresnel × albedo (MIS counts it once); normal maps:
a 45° tilt towards the sun lights the floor like the flat floor at +0.5 EV
(both map axes), a tilt away gets no sunlight, a flat map changes nothing; emission maps: a half-emissive `_s` map glows at albedo × 0.5 × `EMISSION_RADIANCE` only on its half, a level-15 block with it glows fully everywhere; PBR off: a mapped world renders byte-identical to the same world without maps, and back on restores the PBR image; map views:
handmade `_n`/`_s` maps appear byte for byte
(with the texture's left half on the screen's left), unmapped blocks and worlds without maps
show the defaults; a large image traced in several bands has no untraced
pixels), the opt-in `preview_real.rs`, `pt_real.rs` and `pt_bench.rs`.

Floor radiance is compared as an image average, because 64 samples of a sky peaked around
the sun are noisy per pixel. Each temporary test pack gets its own folder, since tests run in
parallel and may use the same pack name. Shaders that run only on a GPU should also get a
naga validation unit test (see `aktis-pt` `shader_is_valid_wgsl`), since CI can't create
pipelines.

CI runners have no usable GPU. GPU tests must request an adapter and **return early (pass) if
none is found**, logging that they were skipped.

## Current tests

| Crate | What's covered |
|---|---|
| aktis-assets | Cloud map (`celestial`, M12 task 8): alpha ≥ 128 is cloud, repeats both ways, missing is `None`. Moon phases (`celestial`, M12 task 10): the old 4 × 2 grid is cut row by row (phase 0 top left), the eight 26.x files win only when all are there, none found is `None` (handmade PNGs in a folder pack); resource location parsing/paths; asset stack priority; `AssetStack::open` (pack order, missing/old/meta-less pack warnings, jar without `version.json`); `PackMeta::read`; pack formats (every `pack.mcmeta` and `version.json` form, ranges, compatibility, display); install discovery (vanilla + Prism layouts built in temp folders, `InstanceDir`, fallbacks, broken instances); asset stack reads over a generated jar, zip pack and folder pack (priority, listing, `pack.mcmeta`, path validation, bad zips); blockstates (variant order and subsets, default properties for bare states incl. overrides and multipart, multipart `OR`/`AND`/`|`/`!`, weighted spread and determinism, invalid files); block models via a temp folder pack (parent chains, texture variables and objects, default UVs, face/element/blockstate rotation, `rescale`, `uvlock`, shading fields, cycles and bad files); item models (every node type and the neutral branches, tints in both colour forms, invalid definitions, display transform parsing/clamping/matrix order and per-context inheritance, extruded sprites from generated PNGs: front/back UVs, merged edge runs and their UVs, overlay layer offset and top-layer edges, unreadable layers, block items and element-bearing children not extruded, caching), painting variants (sizes, texture location, invalid files); texture array via generated PNGs (layers, alpha kinds, missing/corrupt textures, nearest upscaling, animation frames, linear alpha-weighted mips, size cap: downscaled layer equals the uncapped mip, cap clamping, memory estimate; LabPBR maps aligned with their layers, defaults, other map resolutions, the albedo's animation frame, broken maps, no arrays without maps); LabPBR decoders (DirectX normals, every `_s` range, metals, emission 255) and mip filters (renormalized normals, valid metal codes, porosity/SSS ranges, emission) |
| aktis-pt | Quad grid on handmade quads (labelled by layer): empty mesh; single-cube layout (cells, list entries, grid min); every cube face from outside (t, parallelogram coordinates, UV); UV mapping; back faces only with `Faces::Both`, front-only rays pass through back faces; slab; rotated cross plane from both sides; coplanar overlay wins unless the accept callback rejects it; pass order breaks ties; ray along a shared edge; far-away rays across empty bricks; `t_min`/`t_max`; packing round trips; degenerate quads; 3 000 random rays (axis-aligned, from outside, front/both, alpha holes) match brute force; sky (moved to `aktis-render::sky` in M12; see that row); colour pipeline (ACES bounds/monotonic, sRGB round trip, exposure, emission = max(level, map)); BRDF (default texel = exact Lambert, texel → material, conductor Fresnel against the spec's F0 and at grazing, reciprocity, white-furnace energy ≤ 1, pdf matches the samples, mirror sampling, MIS weights); normal mapping (tangent frames for plain, rotated, mirrored, partial and degenerate UVs; DirectX map axes; back faces; normals facing away from the viewer; meshed faces' frames, no GPU needed); WGSL shader validates with naga; dispatch bands stay within the pixel budget; frame uniform size. Lens masks (`lens`, M11): built-in shapes have their areas and point the documented way, samples follow a mask's weights, CDF rows rise to 1, black or wrong-sized masks are refused. GPU: `lens_shift_matches_the_preview_and_moves_the_frame` (M11: albedo view and preview agree with a shift, and the image moves by a quarter of its height); `orthographic_keeps_parallel_edges_parallel` (M11 task 5: two lines of blocks running away from an orthographic camera stay 20 px apart near and far in the preview and the albedo view, which agree; in perspective the same lines converge); `wide_projections_match_the_shared_camera` (M11 task 6: six 2³ cubes round a tilted, rolled camera; for fisheye 200° and 360°, stereographic 220°, equirectangular, panoramic slot and VR left, right and stacked (eye separation 3 blocks), the albedo view is red exactly where `CameraRig::ray` hits a cube, 0 % of pixels disagree, and a 360° fisheye's corners are black; the two eyes differ, and the stacked image is the left eye over the right); `motion_blur_smears_along_the_motion_and_a_still_camera_is_unchanged` (M11 task 8: a camera sliding one block sideways while the shutter is open smears a block's edges over ~18 px (2 when sharp) while its coverage stays, rows above stay sky; eight equal snapshots give byte-identical path-view output); `bokeh_takes_the_aperture_shape` (one glowing block in a black sky, far behind the focus: the bright area of the star, circle and a half-open user mask each match the bokeh predicted from the lens geometry, IoU > 0.8 (0.93–0.96), and differ from the other shape; Mask without a mask is round); GPU: `depth_of_field_keeps_the_focus_plane_sharp_and_blurs_behind` (M11: two pillars against the sky; with aperture 0.5 focused on the near one its edge stays as sharp, the far one's edge jump drops below half; aperture 0 with another focus distance is byte-identical to the pinhole image); a block display turned 90° renders pixel for pixel like the same block placed with blockstate `y: 90` (with a control showing the unturned block differs); albedo view matches the preview | Far terrain (`far`, M8 task 7): the walk over groups, chunks and cells finds the same nearest hit as testing every column box (every span since M22 task 4) and water plane, for 1 200 random rays over a generated ring with two levels, water, empty columns, missing chunks and gaps under a third of the dry columns (half the rays upward from low down, meeting undersides); hits carry the face, colour and water (from above and below; `t_max`, the sky). GPU (`pt_gpu.rs`): `far_terrain_albedo_matches_the_preview` (a generated far ring with water, two views, ≤ 3 % of pixels may differ; 0.05 % do; `AKTIS_TEST_PNG_DIR` saves both), `far_overhangs_match_the_preview` (M22 task 4: a plateau with roofs over a floor in every other chunk, seen from inside the detail area under the roofs in three directions: the albedo view matches the preview, 0.00 % differ, and differs from the same plateau without gaps in 14–20 % of pixels) and `far_terrain_shades_the_detail_area` (a 60-block far wall round a floor shadows it from a low sun). `pt_real.rs` takes `AKTIS_TEST_FAR` (far radius for both engines and the timings).
| aktis-scene | Moon phase (`solar::moon_phase`, M12 task 10): January 2024's new moon, quarters and full moon and the phases between, the clock in the longitude's zone; `[night]` round-trips, `Scene::moon_phase` follows the sun's mode. Sun from time (`solar`, M12 task 7): Julian days of Meeus examples 7.a/7.b, the declination of example 25.a (−7.78507°, within 0.005°) and the equation of time of 28.b (13m 42.6s, within 3 s), Greenwich solstice noon (61.96° up, south), the equator's equinox sunrise in the east, noon overhead and evening in the west, Sydney's December noon in the north and midnight below, the zone following the longitude, only real dates parse; `Sun::position` drives `direction()` and round-trips, a broken date falls back. TOML round-trip; defaults for missing fields (incl. `camera.exposure`, `sun.angular_diameter`, `sky.turbidity`, `camera.roll` in old files); camera forward/right and sun direction conventions; rolled camera basis; default camera looks slightly down. Timeline: every mode hits its keys and holds outside them, midpoints per mode (two `smooth` keys = `ease`), `smooth` never overshoots and stays monotone, no kink at inner keys, angles take the shorter way (unwrapping over several keys, exact 180°, roll/azimuth normalised, pitch not wrapped), disabled/empty tracks, per-component vectors, `set_key`; camera path through keys with holds, `step` and `linear` segments, a smooth corner bulging outward with continuous speed, uneven keys make no loops (fails with uniform Catmull-Rom), constant speed gives equal steps, smooth timing never runs backwards; Look at angles and the camera's forward through the timeline, too-close fallback; frame range excludes `out`; `Track::value_at` matches evaluation; property paths; TOML round trip, the compact `[timeline]` writer reads back equal (shortest floats, empty tracks), the documented example with file clean-up, bad settings fall back, a range missing from TOML covers the whole length; RON round trip (`in`/`out` as plain numbers, as eframe stores the timeline) |
| aktis-render | Skies (`sky`, M12): clouds (task 8): placement is mesh-relative and wrapped; straight up meets a cloudy column's bottom face (top face from above, repeats, `t_max`); sideways inside the slab meets side faces, a run of boxes is entered once, a ray starting in a box enters only the next; 40 slanted rays match a brute-force walk within 0.01; nothing past the range; night (task 10): the moon takes the light below the horizon, opposite the sun at 1/400 of it, fading in from 0° to −6°, stars from −6° to −12°; the phase, Moon, Stars and sun intensity scale it, the disc setting hides it; colour skies get no glow or stars; lit fraction and fades; the drawn moon shows its phase; Preetham (clear sky blue, circumsolar brightening, horizon brighter/whiter than the sky above it, night and twilight, sun disk energy); both models: below-horizon directions take the horizon's colour, low sun dimmer and redder, overhead sun ≈ π, haze dims the sun and greys the sky, sky/sun ratio, sky intensity scales only the sky; Nishita (task 1): zenith bluer than the horizon at noon, reddened horizon at sunset with a blue twilight zenith, dark at −10° (zenith and anti-sun under 0.1 % of noon, horizon below the sun under 0.5 %), civil twilight glows, the table lookup lands on texel centres, the cache bakes once per sun; solid and gradient (task 4): the gradient lookup (linear between stops, flat beyond, a hard edge at two equal elevations), solid and gradient radiance, the cache keeps a map until its colours change, map sampling (texel centres, bilinear, wrapping at the seam, `resized`); image skies (task 2): `map_rotation` (yaw clockwise, pitch up, roll, mirror, orthogonal), angular maps (centre north, east right, rim south; a disc converts to the right places), the image sky samples its map turned and falls back to Preetham without one, the CDF (∫ pdf dω = 1 within 2 %, samples land on a bright spot and report `pdf()`, big maps on a 512-column grid, a black map has none), loading HDR, EXR and PNG (sRGB → linear) with errors naming the file; skyboxes (task 3): each face lands where it faces and its top-right marker shows up and to the viewer's right (the up and down faces continue the north face), cube corners land on face corners, unequal faces are refused; seen multipliers (task 6) scale only `seen_radiance` and the seen disk, a hidden disc still lights; half floats (rounding, clamping, subnormals); equirect mapping (north in the middle, east to the right, round trip). Entity meshing on a handmade pack (paintings: box, orientation, front UVs, unknown variants; item frames: wall placement for each facing, glow/map/invisible variants, framed item position, size, tint and 45° rotation, special-renderer items; block displays: identity equals the placed block, flips, mirroring keeps faces outward, yaw; item displays centred and turned; display light; billboards counted; new sections stay sorted); Packs stacked with `AssetStack::open` override a texture, a model and a blockstate in priority order in the mesh; PNG export (round trip, wrong buffer size, missing folder); Frame clock (still, animation times, `follows`, fps clamp); Camera rig (eye relative to origin, centre ray = forward, every primary ray projects back onto its pixel, aspect, behind-camera, zero size; thin lens (M11): every lens ray of a pixel meets on the focus plane, aperture 0 is the pinhole ray, the concentric disk mapping stays inside the unit disk and reaches its rim; lens shift: shifted rays project back onto their pixel, verticals stay vertical, the frame moves by image heights, shift 0 is unchanged; orthographic: parallel rays from the camera's plane project back onto their pixel, the image is `ortho_height` blocks tall at any distance, reverse-Z depth runs 1 → 0, points behind the plane don't project, shift and lens rays work as in perspective; wide projections: fisheye angle grows evenly and its corners beyond 360° show nothing, stereographic follows 2·atan(r·tan(fov/4)), equirectangular centre/sides/behind and both poles, panoramic slot 360° across with fov/2 at the top edge in every direction, no lens, the raster stand-in's field of view; VR stereo: at the horizon the eyes look the same way and sit the eye separation apart, sideways and either side of the eye, they meet at both poles, the gap is cos 45° of it halfway up, and the stacked image is the left eye over the right); Meshing on a handmade pack: face counts (single cube, neighbours, section borders, slabs, glass/glass and glass/stone), pass split, tint/shade/emission in vertices, block-state light levels in vertices (glowstone 15, lit/unlit furnace 13/0 over a dimmer model element, model-only emission kept), selection edges, unknown blocks; block light table (always-lit blocks, `lit` on/off/missing, candle counts, sea pickles in and out of water, respawn anchor charges, light block, cave vines); fluids (water box height and tint, culling against water/stone, waterlogged blocks, glowing opaque lava, level → height, face winding; corner heights: the averaging rule, a slope from a source down a flowing line with no cracks between neighbours, a level sea with a covered column lifting its corners to 1 and no top under it, sloped faces following their corners and still facing out); 16-byte vertex round trip; quad index pattern; tint table. GPU: preview render + readback; a coplanar alpha-tested face covers the face below; the camera-path overlay (line over the sky, hidden behind a block, key dots with the highlight colour, gone once cleared); mesh byte counts equal exactly the vertices and quad origins of a one-cube mesh (meshing leaves no growth slack) | Far-terrain colours (`lod`, M8 task 5): a handmade pack checks the topmost up face (a smaller element above a base), linear averaging (half black, half white = 0.5), alpha coverage (a mostly transparent texture), the grass tint, a model without an up face, an always-waterlogged plant and water (plains blue), snowy states (snow texture, or the constant without one), grey for missing models and textures; sRGB conversion. Opt-in `tests/lod_palette_real.rs` (`AKTIS_TEST_CLIENT_JAR` + `AKTIS_TEST_WORLD`, `AKTIS_TEST_FAR` default 32): prints the palette of a real save's far terrain by share of columns and the far mesh's quads and bytes per column (the estimate's input), also for the same columns without their gaps (M22 task 4) and checks grass, water, sand, stone and snowy colours and that under 0.1 % of columns are grey. Far-terrain mesh (`lod::mesh`, M8 task 6): a flat chunk is one top per row with walls round it, walls go down only to the lowest neighbour (between chunks, and a coarse cell next to a dip in a finer chunk), water has an opaque floor, a translucent surface and sides (surface flag on the top edge only), tiles are regions (offsets, positions at the tile's far edge), every quad wound counter-clockwise from its direction; `spans_show_undersides_lower_tops_and_the_walls_a_gap_opens` (M22 task 4: the spans of a column with a gap, an underside and a lower top per column, a solid neighbour's wall only across the gap, both spans' walls on open sides). GPU (`preview_gpu.rs` → `far_terrain_meets_the_detail_area_without_a_gap`): a flat detail area inside a higher far ring, seen from inside: sky above the projected far top, no sky below it, the far wall above the horizon and the detail ground below (`AKTIS_TEST_PNG_DIR` saves `preview_far_edge.png`). `preview_real.rs` takes `AKTIS_TEST_FAR` (far radius) and `AKTIS_TEST_CAMERA` (`x,y,z,yaw,pitch`).
| aktis-app | Sky images (`sky_map.rs`, M12 tasks 2–3): import into `sky/` keeping the (lowercased) extension, the same bytes reused, a different file numbered, wrong types and unreadable files refused, loading an imported HDR; skybox faces found by `right…back` (any case, other files ignored, a missing face refused) and preferring `px…nz`, loaded into a map 4 × the face wide; Aperture images (`lens.rs`, M11): import into `lens/` (same bytes reused, a different file numbered, non-PNG refused), loading pads to a square and refuses black images, paths resolve against the project; Click to focus (`focus.rs`, M11): the centre and an off-centre pixel on a wall square to the view give its distance along the view, an orthographic pick follows its parallel ray, the sky gives none. Shutter snapshots (`playback`, M11 task 8): 0° is none, 180° spans half a frame centred on the frame's time, evenly; 360° a whole frame. 2:1 and 1:1 canvases (`Canvas::with_ratio`). Isometric presets (`iso.rs`, M11 task 5): each corner looks down a cube diagonal, the three edges of a block's corner come out equally long and 120° apart with up straight up and the target in the middle, the target is the block on the view axis or else the focus point; Command-line parsing (flags, `=` form, `--pack` order, errors, help); fly camera (movement directions, sprint, diagonal speed, look clamping, scroll speed range); viewport pixel size; viewport scheduling (preview re-renders only on change, one-shot engines, progressive accumulation with reset, preview while moving, holding still, returning to the same view, invalidate, paused engine keeps its image / shows the preview after a camera move); path-tracer panel (saved settings round trip incl. every view and PBR off, clamping and missing fields (PBR defaults to on), PBR hover text, render clock ignores frames without new samples and restarts on reset, progress text); frame-rate readout; selection clamping and chunk count; load request only with an existing instance, client jar and `level.dat`, with the instance's packs lowest priority first and the clamped texture size; old saved settings get the default texture size; loader block reuse (same-blocks check; a rebuild with a pack equals meshing from scratch, switching back gives the first mesh, the save isn't opened; without reuse the save is read); pack list (enable on top, moves, disable, available = `resourcepacks/` + added without enabled ones, forget, saved form with missing fields, missing pack details); overview camera; export file names (file-safe, sample count, `.png` added once). Project files: every section round-trips in the documented order with one line per key, defaults leave optional paths out, the documented example (empty shader pack = none, missing tables default), clamping of hand-edited values and a newer format, the load request names a missing jar or world and orders packs lowest priority first, write then read through a temporary file, shown names, timeline and output survive the session's serde; format 2 (M9 task 2): `[canvas]` and `mode`, `[output]` without the size, Image projects round-trip with odd canvases and views and drop timeline and output (`normalized`), format-1 files migrate (keys → Video, none → Image, no `[project]` = format 1), a missing or unknown mode reads as Video, job snapshots stay Video projects; project folders: names and picked paths, save then locate (folder or its file), refusing a non-project folder, a format-1 file's folder name (`name 2.aktis` when taken), thumbnail box filter and write; recent projects (order, one per path, cap 50, entry fields, remove and replace in place, search by name or world, mode filter, sort by name, dates "just now" … "Yesterday" … ISO date); duplicate (whole folder minus autosave, "copy 2", older files) and rename (taken names refused); New Project dialog (M9 task 5): presets valid for their mode, sides clamped (even for Video), aspect lock and swap, aspect labels, mode switch keeping or resetting the size, "Untitled 3" naming and what stops Create, `build` (canvas, fps, duration and render range; canvas (M9 task 6): Video even sides, Image odd sides, fitting past the GPU limit, preview sizes per Preview scale, a canvas change as one undo step keeping `fov_y`, composition lines and safe rects; Video workspace (M9 task 7): `queue.toml` round trip (statuses, running → Interrupted, an empty queue removes the file, a broken file is an error), previous/next key across every property, output presets matching and destinations (default `exports/`, a chosen file adapting to the format, untitled without one); autosave (M9 task 9): due 30 s after the first change and after each autosave, not twice for the same state, reset when clean; recovery only when the autosave is newer than the file, folder and older-file paths; render history (M9 task 8): file numbering, keeping 20 unpinned with pinned ones extra, unpinning, remove, `renders/index.toml` round trip, entries whose file is gone dropped and numbering carrying on, a broken index is an error; Start from takes world, packs, engine and lighting but not camera or timeline; the same world keeps its centre, another replaces it); 0.1.0 saved state seeds the library and a saved `library` wins; the whole saved state (`Saved`, default and with a keyed timeline and the Shader Pack engine) reads back from RON exactly as eframe writes it; `ProjectPanel::set_choices` (normalised selection, packs outside `resourcepacks/` added once); file stems and the untitled unsaved-work rule. Timeline editing (`animate`): edits auto-key with the stopwatch on (snapped to the playhead's frame) and change the base otherwise, an enabled track without keys still auto-keys, a disabled track edits the base, re-keying keeps the mode, the fly camera never keys (no camera tracks: base; position keyed: override, yaw to the base; flying back clears it; Look at: turning goes to the override), Key camera (position/yaw/pitch, stopwatches on, position only with Look at), stopwatches on/off (Look at 16 blocks ahead, base keeps the shown value), key navigation and ◆, time format and snapping; key editing: drags snap the grabbed key to frames (free with Alt) and stop at 0, moved keys keep values and replace what they land on (the start state untouched), delete keeps the stopwatch, mode change, copy through clipboard text and paste at the playhead's frame with offsets and modes kept (stopwatch on for new tracks, other text ignored). Undo history (`history`): a drag is one step (nothing recorded while the button is held), undo/redo walk scene and timeline steps to the ends, a new edit clears redo (already before it's recorded), an unrecorded edit is what Undo undoes, only the last 100 steps are kept, fly-camera moves are never steps, reset forgets everything. Playback (`playback`): Play starts at the playhead or at in (before in, at out, on the last frame; an empty range doesn't play), advancing follows the wall clock and drops frames (stalls capped), stops on the last frame without Loop and wraps to in with it, toggle and seek, the clock is the playhead's frame, the overlay samples one point per frame between the first and last position key with the playhead's key highlighted (none without an active track). Viewport: playback keeps the path tracer behind the preview until it stops, a new frame clock or overlay renders the preview again, frame guide rectangles (landscape, portrait, same aspect). Orbit helper (`orbit`): keys on the circle at the height (16 per turn, angle 0 south, even times), turns and direction (clockwise = west after a quarter turn, counter-clockwise = east, key counts, a fractional turn ends on its angle), defaults start at the camera (radius floor), smooth constant-speed keys and a Look at key that keeps the camera on the centre, the sampled path within 1.3 % of the circle (0.1 % away from the ends), keys in the range replaced and others kept, the timeline grows (out follows only from the end), invalid values change nothing. Output (`output`): even sides in range, fitting to the GPU limit keeps the aspect, presets are even; viewport `display` fits output images and flags scaling. Render jobs (`job`): frame names (from 1, at least 4 digits, more for long jobs), paths per target, existing files found and skipped on resume, time left, labels and durations. Job runner (`job_runner`, GPU, skips without an adapter): every frame written as a numbered PNG of the output size with the preview and the path tracer (its settings restored afterwards), Pause finishes the frame and holds, Resume, Cancel keeps written frames, a write error fails the job, a resume renders only missing frames (no `.part` files left). Render queue (`queue`): a job is a snapshot (later edits don't reach it; engine, spp, frames, size), stills render their frame and Replace turns skipping off, resume skips frames on disk, the saved queue round-trips (serde) and running jobs come back Interrupted with fresh ids after them, reorder/duplicate/remove/run again/clear finished (the running job stays put), a job loads its world only when world, selection, packs or texture cap differ, Encode again only for finished video jobs (Run again clears it). ffmpeg (`ffmpeg`): the x264 argument list in full, x265 and ProRes presets (no CRF or faststart for ProRes, BT.709 tags), CRF clamped, VideoToolbox and Media Foundation arguments (bitrate instead of CRF, `hvc1` tag for H.265 only), the bitrate formula (CRF, size, frame rate, H.265 at 60 %, clamping, 100k floor), encoder choice (x264/x265 first, then VideoToolbox, then Media Foundation, ProRes always `prores_ks`), why a format is unavailable ("Needs ffmpeg" / "Not in this ffmpeg"; M12: "No transparency" for H.264/H.265 with a transparent background), ProRes 4444 with alpha arguments, `-encoders` parsing, candidates (PATH first without duplicates, then the macOS or Windows folders), version line parsing, a missing executable fails; frame pattern digits match the names. `encodes_a_short_sequence_with_each_preset` runs whenever ffmpeg can be found (`AKTIS_TEST_FFMPEG`, else the app's search; skips otherwise, e.g. in the Clippy & test jobs; CI's `ffmpeg` job runs it with the bundled build): encodes 10 frames of 64×36 starting at frame number 5 with a leftover frame after them, with each preset the ffmpeg has an encoder for, decodes each video back and counts 10 frames, and checks a failing encode reports ffmpeg's message. A failing Media Foundation H.265 encode is skipped (it needs a hardware encoder). Opt-in benchmark `m7_frame_times` (`AKTIS_BENCH=1` plus `AKTIS_TEST_CLIENT_JAR`, `AKTIS_TEST_WORLD`; optional `AKTIS_BENCH_PACKS` (shader packs, separated like `PATH`), `AKTIS_TEST_RADIUS` (8), `AKTIS_BENCH_FRAMES` (30), `AKTIS_BENCH_SPP` (256); the default `denoise` feature adds a denoised path-tracer run): frame times per engine at 1080p, the longest UI step, the shader-pack warm-up comparison and ffmpeg encode times, printed as tables (numbers in `animation.md` → "Performance"). Run with `--release -- --nocapture --test-threads 1`. Opt-in benchmark `m8_big_world` (`loader::bench`; `AKTIS_BENCH=1` plus `AKTIS_TEST_CLIENT_JAR`, `AKTIS_TEST_WORLD`; optional `AKTIS_TEST_RADIUS` (8), `AKTIS_TEST_CENTER`, `AKTIS_TEST_SHADERPACK`): runs the app's load stage by stage as for the Path Tracer engine (chunks, assets, mesh, quad grid, preview and path-tracer uploads, dropping the CPU mesh and quad grid), then switches to the shader pack (frees the other engines' data, builds the pack, which meshes again) and frees everything; prints time, bytes made and, on macOS, the process footprint split into malloc and GPU with its peak after each step, plus bytes per chunk and per quad (numbers in `far-terrain.md` → "Measurements"). Run `cargo test --release -p aktis-app m8_big_world -- --nocapture`. Opt-in `real_world_ten_frame_job` (`AKTIS_TEST_CLIENT_JAR` + `AKTIS_TEST_WORLD`): a 10-frame 320×180 job on a real world with the preview and the path tracer at 4 spp (names, sizes, frames differ along the camera move; prints the time). Theme motion (`theme`): `glide` starts at its target and eases out to a new one, a key change fades in but the first sight doesn't, `appear` restarts after a frame without it, Reduce motion makes every animation instant; a slider with a wide value ("8.0 blocks") fits its row and doesn't widen a resizable panel laid out like the Inspector. The window itself (how motion, focus rings and dialogs look) is checked by hand. Re-centring (`loader`, M8 task 9; chunk streaming since M22 task 2): `the_area_slides_once_the_camera_is_a_chunk_out` (the next chunk stays, two chunks away slides, negative coordinates); opt-in `real_world_recentring_flight` (`app/move_area.rs` since M22 task 1; `AKTIS_TEST_CLIENT_JAR` + `AKTIS_TEST_WORLD`, `AKTIS_TEST_RADIUS` 8, `AKTIS_TEST_FAR` 64): flies 640 blocks east of spawn re-centring as the app does, each re-centre loaded fresh and moved (a rebuild from the moved blocks when the textures changed), each moved area holds the camera with as many quads as the fresh one, prints both times. Opt-in `real_world_streaming_flight` (M22 task 2, same variables): streams chunks along a ~2 000-block flight east of spawn in 4-block steps, sliding as the app does (a rebuild from the moved blocks when a move can't keep the geometry), prints each slide's time, chunks read and texture layers and the process's memory (macOS `footprint`, else the resident size); the peak must stay under the memory budget's estimate for the area (preview costs). Run with `--release -- --nocapture`. Follow camera jobs (`job_runner`, GPU, M22 task 2): `a_follow_camera_job_waits_for_each_new_chunk` (a 40-frame flight across three chunks waits before the first frame of each chunk, starts no frame meanwhile, and writes every frame). Engine geometry (`loader`, M8 task 2a): `Residency` per engine (the path tracer includes the preview, shader packs neither), `residency_plan` for every engine switch (frees unused, builds missing, a failed path tracer isn't retried), a load builds only the wanted geometry (none for a shader pack, no quad grid for the preview), `MeshTask` builds the same mesh as a load and a quad grid only when asked; `released_geometry_is_rebuilt_without_compiling_again` (GPU, skips without an adapter): a handmade pack built for a handmade world, `release_world` frees its vertex buffers and keeps it Ready, the next build restores the same bytes with 0 s compiling. Memory budget (`budget`, M8 task 3): far columns by level and the per-engine far column cost (Shader Pack > Path Tracer > Preview, task 8); Auto is half of the RAM (8 GiB when unknown) and custom budgets are decimal GB clamped to 4096, the costliest engine in use sets the per-chunk cost, `fit_radius` picks the largest radius that fits (sparse rings, never above the request, radii past the counts keep the last count, radius 0 at least), the lowered-radius message; `--memory-budget` parsing (whole GB, range); far terrain in the estimate (`far_bytes` per level, the detail radius shrinks while the far terrain stays); `--far-radius` parsing (0–512); project files read, clamp and pass on `far_radius` (missing = 0); project files read, clamp and pass on `memory_budget_gb` (missing = Auto); opt-in `real_world_budget_lowers_the_radius` (`AKTIS_TEST_WORLD`, `AKTIS_TEST_RADIUS` default 64): with 4 GB and the Path Tracer the radius shrinks, one more ring wouldn't fit, and the counts match an unlimited count |
| aktis-world | `level.dat` (26.x and old spawn fields, gzip errors); selection helpers; picking (`pick`, M11): the nearest block and its entry face, barriers skipped, `max_t`, diagonal rays enter on the named face, rays from outside the selection enter it, a ray starting inside a block hits at 0, unseen names; block-state interning; grid clipping; palette unpacking; loading a generated 26.x world (all palette forms, region grouping, negative coordinates, not-full/missing/corrupt chunks, height and column clipping); `BlockGrid::heap_bytes` (a dense section adds at least 8 KiB, a uniform one almost nothing); parallel loading (M8 task 2b): `parallel_load_matches_the_sequential_loader` loads the fixture world and a generated four-region world (palette order per chunk, lit and unlit chunks, not-full, corrupt and missing chunks, a bad section after a good one) with batches of 1, 3, 7 and 4 096 chunks and compares grid, stats and progress calls with the pre-2b sequential loader (`load/sequential.rs`); `for_each_index` walks the same indices as `unpack`; far terrain (`lod`, M8 task 4): `grid_columns` scans a grid (water over stone, a plant-free
top, empty columns, whole chunks only) and `with_detail_area` adds it under an outer ring
(task 8); ring levels and far-area counts, heightmaps decoded with the bits their length implies, a handmade region (water over stone, sand, a log above, an empty column, a chunk without heightmaps, a partial and a corrupt chunk, missing ones) read into columns, the chunk without heightmaps scanned to the same columns, coarser levels keep the highest column, block-state ids the same on every run; `spans_cut_columns_under_overhangs_and_caves` (M22 task 4: a handmade chunk with a roof over grass, single-block caves opening into a ravine, a one-block slit and an enclosed pocket, with and without heightmaps: the first three caves from the top kept, the pocket dropped, the slit gone at level 1, no gaps at level 3, and the detail area's blocks give the same gaps); opt-in `tests/lod_real.rs` (`AKTIS_TEST_WORLD`): `far_columns_match_the_block_grid` (level-0 columns within `AKTIS_TEST_RADIUS`, default 8, of `AKTIS_TEST_CENTER` against the block grid: top and floor blocks, nothing missed above) and `far_terrain_time_and_memory` (`AKTIS_TEST_DETAIL` default 8, `AKTIS_TEST_FAR` default 64; prints time, counts per level, memory, and gaps per level) and `map_tiles_time` (M18: every region as a map tile at levels 0, 2 and 4; prints the time per region); `rings_count_saved_chunks_by_distance` (M8 task 3): saved chunks per Chebyshev ring from region headers, across region edges and off-centre, truncated headers count as empty; opt-in `real_world_parallel_matches_sequential` (`AKTIS_TEST_WORLD`, `AKTIS_TEST_RADIUS` default 8) compares both loaders on a real save and prints their times (run with `--release`) |

M10 (biomes and world look) added:

| Crate | Tests |
|---|---|
| aktis-world | `biome.rs`: uniform and packed 4×4×4 palettes (no minimum bits), bad data left out, the interner; the fixture world's desert and river cells; far columns take the biome at their top (ocean, beach, forest in a handmade chunk; plains when empty); `player.rs`: `Data.Player` from a generated `level.dat`, the newest `playerdata/*.dat` (old integer dimension, `.dat_old` ignored), none; `watch.rs`: a rewritten region reports only the chunk whose save time changed, once; a touched file reports nothing; removed and new chunks count; `reload_chunks` replaces one chunk's blocks and biomes and keeps ids; `session_locked` sees a held lock |
| aktis-assets | `biome.rs`: biome JSON (fixed colours, modifiers, defaults), handmade colormap PNG sampling (corners, clamping, the game's double maths), datapack biomes over the jar's (zip and folder, nested ids, tags skipped), swamp noise picks both colours |
| aktis-render | `biome_tints_blend_over_the_radius` (two-biome fixture: a 0–200 gradient over radius 2, water too, a hard edge at radius 0); `without_biomes_tints_are_plains`; `unknown_blocks_are_marked_or_hidden_and_reported`; far palette `colours_take_each_columns_biome`; GPU `grass_takes_its_biomes_colour` (`preview_gpu.rs`: the same grass block red in one biome, blue in the other) |
| aktis-sp | `lens_shift_matches_the_shared_camera` (M11: `gbufferProjection` × `gbufferModelView` projects points where `CameraRig::project` does with a shift, `dhProjection` shifts the same); `orthographic_matches_the_shared_camera` (M11 task 5: the same for an orthographic isometric camera, `w = 1`, depth −1 on the camera's plane, `dhProjection` draws the same image); `biome_uniforms_follow_the_camera_biome` (`biome`, `temperature`, `rainfall`, `biome_precipitation`, plains without a biome) |
| aktis-app | `[world]` `biome_blend`, `unknown_blocks`, `watch` round-trip, defaults for older files and clamping; `same_blocks` ignores the look (Apply reuses blocks) |

Opt-in: `aktis-assets/tests/biome_real.rs` (`AKTIS_TEST_CLIENT_JAR`) loads the jar's biomes
and checks plains, badlands and swamp colours; `world_real.rs` also prints the surface biome
histogram (every top block has a biome) and the saved player.

M14 (materials and lighting) added:

| Crate | Tests |
|---|---|
| aktis-scene | `material.rs`: targets parse (`minecraft:` added, `#tag`, `group:`) and rank; group name rules; `materials_round_trip_and_old_files_have_none` (`[[materials]]` and `[block_light]`); `block_light.strength` is a track |
| aktis-assets | `tags.rs`: tag ids from `tags/block/` and `tags/blocks/` paths, nested tags resolve and cycles stop, `{"id": …}` entries, datapacks add or `replace` |
| aktis-pt | `materials.rs`: block beats tag beats group and the later wins, unset fields stay unset, values clamp, the table caps at 255; `lights.rs`: quads group into light blocks and the global table matches their power, picks follow `block_pmf` inside and outside the grid, quads are picked by share, the records' layout, huge grids are dropped; `brdf.rs`: overrides reshape the material (blend lobe, ior → F0). GPU (`pt_gpu.rs`): `an_emission_override_makes_stone_glow_and_light_the_floor`, `refractive_glass_shifts_the_image_behind_it_as_snell_predicts`, `sunlight_through_a_leaf_lights_its_shadow_side` (black without, 0.15–0.5 × sss² albedo² E / π with), `the_light_grid_lowers_noise_and_keeps_the_light` (64 lamps, direct light: means within 2 %, floor RMSE at 16 spp under 0.6 × the global list's; 0.11 vs 0.34), `light_modes_converge_and_block_light_strength_scales_the_glow`, `sun_modes_converge_without_refraction`, `high_quality_sun_lights_the_floor_under_glass_through_refracted_paths`, `map_only_emitters_are_sampled_as_lights` |
| aktis-render | `preview.rs`: `back_to_front_draws_the_farthest_quad_first`; GPU (`preview_gpu.rs`): `translucent_faces_blend_back_to_front_from_either_side` (red and blue stained glass seen from north and south, in one section and in two: the nearer colour wins; fails without sorting) |
| aktis-app | `pt_panel.rs`: the lighting settings round-trip and clamp; `project_file`: `[engine]` `lights`, `light_cell`, `sun`, `tint_cap` round-trip, clamp and default for older files, materials and block light in a project round-trip; `new_project.rs`: new projects get the material defaults, a base project's list is kept; `materials.rs`: the search lists blocks, then tags, then groups, without targets already added |

M15 (output) added:

| Crate | Tests |
|---|---|
| aktis-scene | `post.rs`: tonemapper codes are distinct and names round-trip; `post_changes_dont_count_for_eq_except_post` (files without `[post]` keep ACES) |
| aktis-render | `tonemap.rs`: every curve is monotonic, bounded and black at 0, matches its formula at sample points, and `Look` applies exposure before the curve; `export.rs`: PNG and 16-bit PNG round-trip, JPEG is close and has no alpha, `exr_round_trips_exactly_with_layers` (beauty and `noisy` bit for bit, layer lookup), `display_formats_tonemap_and_unpremultiply`, wrong buffer sizes and missing folders are errors |
| aktis-pt | `timer.rs`: `pass_count_fills_the_budget_and_ramps_up`, `implausible_timestamps_are_refused` (zero and reversed ticks, longer than the wall time); GPU (`pt_gpu.rs`): `tonemappers_match_the_cpu_curves_and_post_changes_redraw_without_samples`, `saved_radiance_equals_the_accumulation_and_tonemaps_to_the_display`, `a_frame_budget_traces_several_passes_with_the_same_result` (with and without `TIMESTAMP_QUERY`: fewer calls, a bit-identical image, a pass time within the budget) |
| aktis-scene (passes) | `post.rs`: `light_groups_round_trip_and_default_to_identity` (weights clamp, partial tables fill in) |
| aktis-pt (passes) | `passes.rs`: `means_depth_and_mix_from_sums`; GPU (`pt_gpu.rs`): `light_groups_add_up_to_the_beauty_and_remix_without_samples` (sun, sky and a glowing block: the beauty is bit-identical with passes on, sun + sky + block equal it per pixel within 10⁻⁴, emission ≤ block, depth of the glow, the floor and the sky; a remix keeps the samples, changes `Stamp::mix` and matches the CPU mix within 1/255, also after the next pass); M21 task 10: with Show on each light pass, the redrawn image and a traced pass equal that EXR layer tonemapped within 1, the colour read back is `Passes::shown`, every pass has its own stamp; `passes.rs` checks `shown`) |
| aktis-app (passes) | `job_runner` (GPU): `exr_frames_hold_the_pass_layers` (every layer and channel name, the beauty equals the mixed groups, no depth without a world); `project_file`: `[engine] passes` round-trips; `job`: `pass_pngs_are_named_after_the_frame` (`0004_sun.png`, only the path tracer with passes); `job_runner` (GPU): `pass_pngs_are_the_exr_layers_tonemapped` (each `0001_<pass>.png` is the EXR copy's layer tonemapped, the frame is the image while the viewport shows Sun, Show comes back) |
| aktis-app | `project_dir.rs`: `a_picked_package_or_its_file_opens_the_folder` (M21 task 8, ADR 0047: the macOS picker's extensions take the `.aktis` package and its `project.aktis.toml`, both open the folder). `scripts/macos-info-plist.sh` output passes `plutil -lint` (run by `package-macos.sh`) |
| aktis-app | `layout.rs` (M21 task 7a, ADR 0048): `the_default_layouts_hold_every_pane_once`, `the_viewport_takes_most_of_the_default_area` (each pane's share of the area, a reopened pane too), `a_closed_pane_reopens_once`, `unusable_layouts_fall_back_to_the_default`, `layouts_round_trip_through_ron_per_mode` (one per mode, Reset, older and other-version state) |
| aktis-app | `app/tabs.rs` (M21 task 7b, ADR 0049): `opening_parks_the_front_project_after_it` (a new tab right after the front one), `switching_swaps_the_front_with_a_back_tab`, `closing_keeps_the_order_and_picks_a_neighbour` (the next tab, else the one before; the last project stays), `back_projects_know_their_unsaved_changes` (against the baseline; untitled ones by the untitled rule), `at_most_eight_projects`; `theme::short_names_end_in_an_ellipsis` |
| aktis-app | `strings/` (M21 task 9): `fill_replaces_named_placeholders` (repeats, `{{`, unknown and lone braces), `the_language_round_trips` (RON), `english_placeholders_are_plain_names` (no format specs, nothing empty), `every_ui_string_comes_from_the_table` (reads every app source but `cli.rs`, `headless.rs`, tests and benches, and fails on a UI-looking literal outside `strings/`, naming its file and line), `the_check_tells_ui_text_from_other_strings` (labels and `format!` text caught; logs, ids, file names, keys, comparisons, number formats and test modules not) |
| aktis-app | M23 tasks 4–6: `strings/`: `chinese_strings_keep_the_english_placeholders` (every Chinese string has its English one's `{placeholders}` and leading line break), `languages_have_names_and_codes`; `theme.rs`: `the_chinese_table_has_every_glyph` (every character of `zh_hans.rs` has a glyph in body, strong and monospace text; a character outside the font's cut has none); `menu_bar.rs`: `home_greys_what_needs_a_workspace`, `typing_keeps_undo_for_the_text_field`; `open_documents.rs`: `queued_paths_are_taken_once_in_order` |
| aktis-sp | `pack.rs` (M23 task 5): `menu_labels_follow_the_language_with_english_behind` (`lang/zh_CN.lang` labels over `en_us.lang`, English where missing, the raw name where both lack it, English for a language without a file) |
| aktis-app | `viewport.rs`: `a_post_change_keeps_the_accumulation_but_renders_the_preview`; `job`: `snapshots_fall_on_multiples_below_the_target` and output paths per format; `job_runner` (GPU): `writes_every_format_and_exr_copies` (PNG, 16-bit, JPEG, EXR, for every engine; the PNG equals its EXR copy tonemapped, with a `noisy` layer in OIDN builds), `snapshots_every_n_samples` (a 256-spp render at N = 64 writes 3); `render_history.rs`: `companions_go_with_their_render_and_exports_convert`; `project_file`: `snapshot_every` round-trips |

M15 (dumps, adaptive sampling, command line) added:

| Crate | Tests |
|---|---|
| aktis-pt | `dump.rs`: `dumps_round_trip_through_bytes` (with and without the sums), `merging_adds_sums_and_refuses_other_renders` (hash, frame, size, overlap; adjacent ranges join), `files_are_written_whole`; `adaptive.rs`: `pixels_stop_when_their_error_is_small_enough` (minimum samples, the floor, exposure), `counts_pixels_done_in_an_accumulation` (with and without passes); GPU (`pt_gpu.rs`): `dumps_resume_and_merge_into_the_straight_render` (resume bit-identical, offsets 0 + 8 merged within 10⁻⁴ of 16 straight samples), `adaptive_sampling_reaches_the_error_with_fewer_samples` (98th-percentile error below a uniform render of equal total samples; with the loosest threshold the lagging count ends the render early, M21 task 11) |
| aktis-app | `dumps.rs`: `the_hash_ignores_what_doesnt_change_samples`, `frames_dump_next_to_their_project`; `job_runner` (GPU): `frames_continue_from_their_dumps` (a kept dump, resuming gives the straight PNG, a finished frame drops its dump, a doctored dump is used, another hash is ignored); `render_history.rs`: companions include the dump; `cli.rs`: `render_subcommand_parses_its_flags`, `render_subcommand_rejects_bad_input`; `headless/tests.rs`: `set_edits_dotted_paths_with_toml_values`, `formats_come_from_the_extension`, `jobs_go_where_the_project_and_out_say`, GPU `renders_a_project_without_a_window` (a handmade jar, `level.dat` and one-section region file: `--out`, a history render, dumps at offsets 0 and 8 merged ≈ a straight 16-spp render, overlap refused, a missing project exits 2); `pt_panel.rs`: adaptive and noise round-trip and clamp, "% done" in the progress text; `project_file`: `dump_every` round-trips and clamps |

M15 (tiled rendering) added:

| Crate | Tests |
|---|---|
| aktis-pt | `tiles.rs`: `small_images_are_one_tile`, `large_images_split_into_equal_tiles_that_fit` (8K with passes at a 128 MiB buffer: every render rectangle fits, cores cover the image once), `margins_shrink_to_fit_small_limits`, `margins_stop_at_the_image_edge`, `tiles_paste_into_the_whole_image`; `dump.rs`: `tiles_round_trip_and_version_one_still_reads`, a tile dump won't merge with another tile; GPU (`pt_gpu.rs`): `tiled_renders_equal_the_untiled_render` (2×2 tiles with margins: beauty and passes bit-identical; a tile's dump loads into its tile only) |
| aktis-app | `job_runner` (GPU): `tiled_frames_equal_whole_frames_and_resume_by_tile` (a capped tile side: the tiled EXR equals the whole render; 4 tile dumps kept at 8 spp resume to the same 16-spp image and are then deleted; Stop's image holds the current tile and leaves the last transparent, streamed since M22 task 7; denoised per tile in OIDN builds, with the whole raw image as `noisy`); `dumps.rs`: `tiled_dumps_merge_per_tile_and_save_one_image`, `a_merge_runs_on_a_worker_and_saves_the_render` (M21 task 11: the PNG and EXR, spp, size, tonemapper; a missing dump comes back as an error), `tile_dumps_are_found_in_order`, `tile_path`; `render_history.rs`: tile dumps are companions |

M16 (block entities, tasks 1–3) added:

| Crate | Tests |
|---|---|
| aktis-world | `block_entities.rs`: `signs_read_both_sides`, `old_signs_read_their_json_lines`, `banners_keep_their_layers_in_order`, `skulls_read_the_profile`, `pots_default_to_bricks_and_other_types_are_skipped`; `text.rs`: `a_plain_string_is_its_text`, `nbt_compounds_carry_style_and_extras_inherit_it`, `json_strings_of_older_saves_are_parsed`, `a_list_s_first_element_styles_the_rest`, `translations_show_their_fallback_or_key`, `colours_parse_names_and_hex`; `load.rs`: `reads_block_entities_inside_the_selection` (generated chunk: parallel equals sequential, outside the selection dropped, a reload clears them) |
| aktis-assets | `dye.rs`: `names_round_trip_and_ids_follow_the_game`, `prefix_prefers_the_longest_name`, `colours_are_the_documented_values`; `font.rs`: `bitmap_glyphs_measure_their_width`, `a_missing_font_file_is_an_error_but_a_missing_reference_is_not` (handmade font JSON and PNG), `unihex_glyphs_come_from_a_zipped_hex_file` (M21 task 12: a handmade zipped `.hex`: widths, texels, `size_overrides`, an empty glyph, only the characters asked for, a bitmap provider before it wins); `banner.rs`: `layers_draw_in_order_with_their_colours`, `pattern_ids_resolve_through_the_registry`; `texture.rs`: `generated_images_share_layers_and_raise_the_size`, `generated_images_fill_more_layers_and_shrink_under_the_cap`, `rgba_image_blends_and_halves` |
| aktis-render | `mesh/text.rs`: `empty_sides_draw_nothing`, `lines_are_centred_and_stacked`, `dye_glow_bold_and_own_colours`, `rules_and_supersampling`; `mesh/block_entity.rs`: `sign_kinds_by_block_id`, `turns_follow_the_block_models`, `banner_boxes_match_the_game_s_proportions`; `mesh/tests.rs` (handmade jar with a font, sign models and banner masks): `sign_text_floats_over_the_board_and_glows`, `sign_text_turns_with_the_sign_and_shows_on_both_sides`, `signs_without_text_or_block_draw_nothing`, `banners_stack_their_layers_and_share_designs` |

M16 (heads and skulls, task 4) added:

| Crate | Tests |
|---|---|
| aktis-world | `block_entities.rs`: `skulls_read_the_profile` (custom heads with only a textures property, string UUIDs of old saves, the pack `texture` field) |
| aktis-assets | `skin.rs`: `textures_decode_and_only_trust_the_skin_host`, `default_skins_follow_the_uuid_hash`, `skin_images_are_checked` |
| aktis-render | `mesh/block_entity.rs`: `head_kinds_by_block_id`; `mesh/tests.rs` (handmade head textures and skins): `heads_face_their_rotation_and_hang_on_walls`, `player_heads_use_their_skin_or_a_default`, `piglin_and_dragon_heads_have_their_shapes` |
| aktis-app | `skins.rs` (a fake network, a temp cache folder): `skins_come_from_the_cache_and_downloads_only_when_on`, `bad_downloads_are_skipped`. No test touches the real network |

M16 (chests and shulker boxes, task 5) added:

| Crate | Tests |
|---|---|
| aktis-render | `mesh/special.rs`: `chest_kinds_pick_their_textures`, `chests_turn_and_double_halves_meet`, `shulker_boxes_fill_the_block_and_face_their_lid`; `mesh/tests.rs`: `chests_and_shulker_boxes_mesh_with_the_blocks` (bare default states, a double chest, a shulker box through `mesh_world`) |

M16 (pots, bells, books and conduits, task 6) added:

| Crate | Tests |
|---|---|
| aktis-render | `mesh/special.rs`: `bells_books_and_conduits_have_their_models` (sizes, places, textures, a lectern without a book has none, the closed book leaves out the loose pages), `lectern_books_open_towards_the_facing`; `mesh/block_entity.rs`: `pot_sides_follow_their_sherds`, `pot_matches_the_game_s_model` (sides by texture face out, neck and lip height, turning); `mesh/tests.rs`: `decorated_pots_show_their_sherds` (a heart sherd on the front faces away from `facing`, an unknown sherd gives a plain side, a pot entity on another block draws nothing) |

M16 (beacon beams, end portals and flames, task 7) added:

| Crate | Tests |
|---|---|
| aktis-render | `mesh/beacon.rs`: `glass_and_base_blocks_are_known`, `segments_are_cut_where_the_texture_repeats` (glow rings per block, inner rings per 0.4 block with a partial last ring, faces out, widths); `mesh/portal.rs`: `the_picture_adds_the_tinted_layers`, `layers_are_scaled_turned_and_shifted`, `portals_show_two_faces_and_gateways_six`; `mesh/flame.rs`: `torches_have_one_flame_with_their_sprite`, `wall_torch_flames_lean_out_from_the_wall`, `lit_candles_have_a_flame_per_candle`, `flame_quads_face_out_both_ways`; `mesh/tests.rs`: `beacon_beams_reach_the_build_limit_and_glow` (top at y 320, white then red then the red-blue mix, a pane of the same colour and bedrock change nothing, no pyramid or an opaque block above means no beam, a pyramid below the selection is assumed, unshaded, emitting at 15, translucent), `end_portals_and_gateways_show_the_starfield` (portal faces at 12/16 and 6/16, a gateway face hidden by stone, the picture's colour), `torches_and_candles_have_glowing_flames` (a torch flame at (0.5, 0.7, 0.5) at light 14, three candle flames at 9, none on an unlit candle) |

M16 (maps in frames, text displays and item components, task 8) added:

| Crate | Tests |
|---|---|
| aktis-assets | `components.rs`: `has_takes_bare_and_namespaced_names`; `item.rs`: `components_pick_branches_and_tints` (`condition` on flags and `has_component`, `select` on strings, `range_dispatch` with `scale`, the dye, custom model data, potion and map colour tints with and without their components) |
| aktis-world | `entities.rs`: `item_components_in_new_and_old_forms` (1.20.5+ `components` and the older `tag`), `text_displays_read_their_text_and_look`; `maps.rs`: `maps_are_read_from_both_layouts` (26.x and older paths, a wrapped and a bare root, a missing map, the wrong size), `framed_maps_share_one_picture` (one read per id, a missing file, a non-map item) |
| aktis-render | `mesh/map.rs`: `colours_are_shaded_and_base_zero_is_clear`; `mesh/text.rs`: `display_text_wraps_at_spaces_newlines_and_long_words`, `display_text_has_background_alignment_opacity_and_shadow`; `mesh/tests.rs`: `framed_maps_show_their_picture` (the roadmap's check: a handmade map's red top-left pixel at the viewer's top-left, white top-right, see-through elsewhere, a quarter turn, the item without a picture), `item_components_pick_models_and_tints` (custom model data flags and colours, dye, `item_model`), `text_displays_show_both_sides_glow_and_tile` (placement, front and back, brightness 12, background and text texels, translucent, two tiles 242 texels across) |

The opt-in `world_real` test prints the block entities kept by id, and `mesh_real` prints
how many were meshed. Run on the 26.3 test saves (2026-12-04): Test has 32 decorated pots
near spawn (all 32 meshed since task 6, 20 quads each) and no signs, banners or heads;
Test2 has no block entities there.

M17 round 1 (entity reading, armor stands, players, mobs) added:

| Crate | Tests |
|---|---|
| aktis-assets | `equipment.rs`: `parses_layers_and_dye` (layer types, texture paths, `color_when_undyed` and dye tints), `legacy_materials_and_armor_ids` (the `models/armor` fallback with the leather overlay, `armor_asset` for gold, turtle and `equippable`); `skin.rs`: `slim_skins_are_guessed_from_the_arm_column`; `painting.rs`: `from_parts` checks the size range |
| aktis-world | `living.rs`: `mobs_read_their_variants` (cow variant and baby, sheep colour and sheared, mooshroom `Type`, unsupported mobs skipped), `armor_stands_in_new_and_old_forms` (pose, flags, `equipment` and `ArmorItems`/`HandItems`), `players_read_uuid_and_inventory` (both UUID forms, armour slots, off hand, selected hotbar slot); `player.rs`: `reads_26_x_player_files_and_every_player` (`players/data/`, `level.dat` and files once per UUID, dimension and selection filters); `datapacks.rs`: `enabled_packs_and_their_painting_variants` (`DataPacks.Enabled`, folder and zip packs, all packs without the list); `entities.rs`: inline painting variants |
| aktis-render | `mesh/living.rs`: `cow_body_lies_along_the_cow`, `cold_cow_horns_point_forward_from_the_head`, `model_root_puts_the_feet_on_the_position_facing_yaw`, `armor_stand_default_pose_and_base_plate`, `player_skin_layout`, `armor_pieces_cover_their_parts`, `wool_colours_follow_the_dye`, `squid_tentacles_ring_the_body`, `mob_textures_try_26_x_then_older_places`; `mesh/tests.rs` with handmade textures (`living_pack`: a coordinate-coloured armor stand, wide Steve, cold cow, sheep and wool, glow squid and an `iron` equipment asset): `armor_stands_follow_their_pose_with_armour_and_items`, `players_show_their_skin_layout` (texels of head, hat, body, arms on the right faces, wide and slim through `Skins`), `mobs_use_their_variant_textures_and_models`, `baby_mobs_keep_a_full_size_head`, `inline_painting_variants_draw_like_registry_ones` |
| aktis-app | `skins.rs`: `players_are_looked_up_by_uuid_only_with_downloads`; `world_look.rs`: `switches_pick_the_shown_entities`; project files: the new `[world]` switches round-trip and default to on, on, off |

`mesh_real` now adds the save's players to its entities and prints how many it found. Run
on the 26.3 saves (radius 8, 2026-12-05): Test meshes all 49 entities (2 778 quads), Test2
its 26 mobs and 1 player (1 554 quads); none skipped.

M17 round 2 (task 4: pose editor and props, ADR 0037) added:

| Crate | Tests |
|---|---|
| aktis-scene | `prop.rs`: `names_and_paths` (valid names, interned handles, track paths, `unique_prop_name`), `stands_start_in_their_default_pose`; `timeline/tests.rs`: `prop_tracks_animate_their_prop` (paths and kinds, keys on a prop's position and yaw taking the short way round, a missing prop changes nothing, the TOML round trip, rename and remove follow the prop) |
| aktis-render | `mesh/tests.rs`: `props_mesh_with_their_pose_and_skin_file` (handmade jar: the default wide skin's 72 quads at the prop's feet, the stand drawn, `merged` counts every quad, a right arm at −90° reaches further south, a handmade skin file's texels used) |
| aktis-pt | `props.rs`: `boxes_cover_each_prop_and_the_nearest_wins` (empty props get no box, the nearer prop wins, `t_max`, misses); GPU (`pt_gpu.rs`): `props_are_traced_and_match_the_preview` (a blue-skinned player prop: blue in the albedo view's centre, ≤ 1 % of pixels differ from the preview, moving the prop leaves the sky) |
| aktis-sp | GPU (`engine_gpu.rs`): `props_are_drawn_as_entities` (a handmade pack draws the blue prop through the engine's prop source, with `gbuffers_entities` since M19 task 5; moving it away leaves the sky) |
| aktis-app | `skins.rs`: `prop_skins_import_and_download_by_name` (copied into `skins/`, numbered on a clash, reused when the same, slim guessed, bad PNGs refused; download through the profile API and texture host only, bad names and unknown players refused); `focus.rs`: `place_stands_on_top_of_the_clicked_block`; project files: two props (one with a skin, one small stand without base plate) and a prop track round-trip, `[[props]]` and the `"props.<name>.head"` track key in the text, the scene through serde |

M17 round 3 (task 6: special item renderers and copper golem statues) added:

| Crate | Tests |
|---|---|
| aktis-assets | `item.rs`: `transformations_apply_to_their_subtrees` (the bed foot one block south, a condition's flip reaching the special under it, an axis-angle rotation, a row-major matrix); `neutral_branches` now checks the special node's kind, fields and base; `invalid_definitions` refuses a malformed `transformation` |
| aktis-world | `entities.rs`: `special_item_data_in_new_and_old_forms` (`base_color`, `banner_patterns`, `profile`, `pot_decorations`; `BlockEntityTag` and `SkullOwner` before 1.20.5) |
| aktis-render | `mesh/copper_golem.rs`: `statue_blocks_by_id`, `standing_statue_stands_on_the_floor_facing_its_way`, `sitting_legs_reach_forward_on_the_floor`, `every_pose_builds`; `mesh/special_item.rs`: `chest_item_matches_the_chest_block_facing_south`, `heads_and_banners_are_pictures_placed_as_the_blocks`, `shields_and_tridents_are_centred_on_the_item_origin` (plain and patterned shields), `vanilla_transforms_undo_to_the_renderers_space` (the statue item, unknown renderers refused); `mesh/tests.rs`: `special_items_match_their_blocks` (handmade pack: a chest, a skeleton skull and an exposed copper golem statue item shown by `fixed` item displays match the chest block facing south, the skull block at rotation 8 and the statue block turned over, corner for corner; the skull's face texels) and `frame_variants_rotation_and_skipped_items` (a framed chest now draws its 18 quads) |

M18 task 1 (chunk map) added:

| Crate | Tests |
|---|---|
| aktis-world | `map.rs`: `a_region_reads_into_one_tile_per_level` (a handmade region at negative coordinates: chunks with and without heightmaps in opposite corners read to the same columns, a partial, a corrupt and missing chunks stay empty, level 4 keeps each chunk's highest column, a missing region file is an empty tile, the listing skips bad names and short files). Opt-in `tests/lod_real.rs` → `map_tiles_time` (`AKTIS_TEST_WORLD`) |
| aktis-render | `map.rs`: `tiles_paint_height_shading_water_and_gaps` (higher, level and lower than the north column, deep and shallow water over sand, transparent gaps, the Biomes layer), `biome_colours_are_stable_and_grouped` |
| aktis-app | `map_view.rs`: `zoom_picks_the_level`, `screen_and_world_agree`, `biome_labels_read_plainly`. Panning, zooming, icons and the hover line are checked by hand (smoke-test row 111) |

M18 task 2 (selecting on the map) added:

| Crate | Tests |
|---|---|
| aktis-world | `chunks.rs`: `runs_round_trip_and_merge`, `square_bounds_and_selection`. `load.rs`: `a_chunk_set_reads_only_its_chunks` (an L across a region edge plus a missing chunk on the wide fixture: progress counts only the set, its chunks match a full load, the rest stay air). `lod.rs`: `a_detail_chunk_set_is_left_out` (the set isn't read, `in_detail` counts it, `with_detail_set` on a whole read gives the same). `rings.rs`: the ring test also counts a set's saved chunks |
| aktis-app | `project_file/tests.rs`: `chunk_sets_round_trip_as_row_runs` (one run per line, messy runs read the same, an empty list is no set, no key without a set); `request_names_what_is_missing` carries the set into the request and `same_blocks`. `project.rs`: `selection_normalizes` (set count and centre, an empty set dropped). `budget.rs`: `fitted_says_when_it_lowered` (over-budget message), `far_terrain_around_a_set_leaves_its_chunks_out`. `loader.rs`: `a_set_reaches_its_box_edge`. `map_view.rs`: `chunk_lines_have_no_gaps`, `painting_adds_and_removes_but_keeps_one_chunk`, `the_area_centres_on_the_set_then_the_centre_then_spawn`. The tools themselves are checked by hand (smoke-test row 112) |

M18 task 3 (clip box) added:

| Crate | Tests |
|---|---|
| aktis-scene | `lib.rs`: `the_clip_box_keeps_whole_blocks_and_round_trips` (corners rounded and ordered, off is `None`, `keeps` on the edges, TOML round trip, a file without `[clip]` is off). The timeline tests cover `clip.min` and `clip.max` through `Property::ALL` |
| aktis-render | `tests/preview_gpu.rs`: `the_clip_box_hides_blocks_outside_it` (a box of the block keeps it, a box one block south shows the sky, off ignores the box) |
| aktis-pt | `tests/pt_gpu.rs`: `a_clipped_block_casts_no_shadow` (a block on a floor casts a shadow; with only the floor layer kept the shadow is gone and the block's top no longer shows) |
| aktis-sp | `tests/compile_rules.rs`: `the_clip_box_test_is_injected` (legacy program: the varying from `gl_Vertex`/`gl_Normal` at the same location in both stages, the discard before the pack's `main`, both uniforms in the layout; nothing without the option; a core program uses its `vaPosition`/`vaNormal`) |

M18 task 4 (structure files) added:

| Crate | Tests |
|---|---|
| aktis-world | `structure/tests.rs`, handmade files built in the test: `a_vanilla_structure_stands_on_a_floor` (blocks, `structure_void`, the floor box and its absence, a sign without x/y/z moved into place, an armor stand with a riding chicken saved far away), `a_vanilla_structure_with_several_palettes_uses_the_first`, `sponge_schematics_of_every_version_read_the_same` (v1–v3, 140-entry palette with two-byte varints, `x + z·W + y·W·L` order, block entities, v2 passengers left in old coordinates put back on their vehicle, version 4 refused), `litematica_regions_land_where_they_were` (a negative-size region, 3-bit values spanning longs, metadata name, tile entity and entity positions, format by contents and plain NBT), `light_falls_from_the_sky_and_spreads_from_lamps` (roof, glass, torch light around a stone block), `files_are_read_by_path_and_extension`, `solid_guesses`. `emission.rs`: the light-level tests (moved from aktis-render) |
| aktis-app | `loader.rs`: `a_structure_file_loads_as_the_world` (a gzip `.nbt` written with `fastnbt`: name, size, mesh, centre and selection at the origin; with the floor the reach and the grass; `same_blocks` sees the floor switch), `a_structure_estimate_counts_its_share_of_full_chunks`. `project_file/tests.rs`: `a_structure_replaces_the_save` (round trip, `floor` written only when off, "Structure not found", the request's path and options). `app/mod.rs`: `a_structure_camera_sees_the_whole_box`. Opening, dropping and the panel rows are checked by hand (smoke-test row 114) |

M18 task 5 (more launchers) added:

| Crate | Tests |
|---|---|
| aktis-assets | `install.rs`, handmade layouts in temp folders: `multimc_forks_name_their_launcher_and_config` (PolyMC with its own `InstanceDir`, MultiMC with the old `versions/` jar), `single_instance_finds_its_data_folder_through_instance_dir` (a moved instances folder, the instances folder itself), `scans_curseforge_root_instances_folder_and_instance` (name fallback, no jar, broken manifest, the three picked folders), `modrinth_version_from_profile_json_options_or_only_download` (handmade jars holding only a `version.json`; an unknown profile skipped; the only download used) |

M18 task 6 (modded assets) added:

| Crate | Tests |
|---|---|
| aktis-assets | `source.rs`: `mods_sit_between_the_jar_and_the_packs` (handmade mod zips without `pack.mcmeta`: packs win over mods, later mods over earlier ones and the jar, a broken jar left out, no warnings, `read_each` lowest first). `install.rs`: `mod_jars_are_the_jars_in_mods_by_name` (case-insensitive `.jar`, `.disabled`, folders, sub-folders and other files skipped; none for a vanilla root). `tags.rs`: `tag_files_add_up_across_the_jar_and_mods` |
| aktis-app | `loader.rs`: `a_mod_block_draws_with_the_mods_assets` (a handmade mod jar with a blockstate, cube model and generated 16 px texture for `testmod:block`: unknown without it; with it the texture is in the array, six more quads, not counted as a pack). `project_file/tests.rs`: `mods_come_from_the_game_folder_unless_switched_off` (sorted from `<game_folder>/mods`, `mods = false` written only when off). `cli.rs`: `--mod` order and needing `--jar` |

M18 task 7 (older worlds) added:

| Crate | Tests |
|---|---|
| aktis-pt | Far lights (M22 task 6): `far.rs` `glowing_tops_become_emitters_with_their_light_words` (corners, sizes, the override's emission, one call per state, light words); `lights.rs` `far_lights_follow_the_detail_blocks_and_both_grids_share_the_pick` (far blocks after detail ones by column, top-face centres, records, the pick follows `block_pmf` with both lists, the far list, the detail list and none) and `far_lights_alone_build_no_detail_grid`; `tests/pt_gpu.rs` `far_lava_lights_the_terrain_round_it` (GPU: a roof inside a ring of far lava: dark without the glow, light sampling vs hit-only within 3 % with less noise, with and without a near light, mode All the same; a wrongly split share fails it). `pt_real.rs` with `AKTIS_TEST_FAR` prints the glowing far columns, the light set's time and the light source's size |
| aktis-render | Hidden caves (`mesh/tests.rs`, M22 task 3), stone with a sealed pocket (a torch inside), a shaft with a side room and a tunnel into one side: `sealed_caves_are_hidden_and_open_ones_kept` (exactly the pocket's 54 faces and the torch go, every quad left exists without the mask), `the_camera_keeps_its_cave` (seeded at the camera nothing goes), `a_closed_side_hides_the_caves_it_cuts` (the tunnel goes too). `aktis-app` `loader::tests::far_terrain_closes_the_cave_sides_it_covers` (no far terrain: all open; a far square round the area: all closed; a chunk set past it on one side: that side open); `project_file` tests: `hide_caves` missing = false, new projects true |
| aktis-render | Chunk-by-chunk geometry (M22 task 5, ADR 0051): `mesh/tests.rs` `sections_are_grouped_by_chunk_and_found_by_column`, `re_meshing_changed_chunks_matches_a_fresh_mesh` (sections, quads and stats equal a fresh mesh after `replace_chunks`), `changed_cave_views_are_found_by_chunk` (two masks of one grid differ in the cave's chunk only; masks over other areas match by section, a different height changes every chunk, M22 task 1); `pool.rs` `first_fit_reuses_freed_ranges_and_merges_them`, `growing_frees_the_new_tail_next_to_a_free_end`; `tests/preview_gpu.rs` `updating_changed_chunks_draws_like_a_fresh_upload` (GPU: 0 bytes differ; a failure saves both images in `target/tmp`, which CI uploads, and reports how many pixels differ, by how much and where, for the updated renderer and for other ways to the same geometry: redrawn, new targets, uploaded in full, draw list rebuilt, every chunk rewritten, one update from the start). `aktis-pt`: `accel/tests.rs` `updating_chunks_traces_like_a_fresh_build` (CPU traversal equal after `QuadGrid::update`); `tests/pt_gpu.rs` `updating_changed_chunks_traces_like_a_fresh_upload` (GPU: bit-equal without glowing blocks, equal means with them). `aktis-sp`: `tests/runner_gpu.rs` `updating_changed_chunks_renders_like_a_fresh_upload` (GPU: pixel for pixel). `aktis-world`: `lod.rs` `reloading_far_chunks_matches_a_fresh_load` (a chunk cut back is dropped, a generated one added, chunks not asked for kept). `aktis-app`: `live_reload.rs` `a_saved_chunk_is_patched_like_a_fresh_mesh` (handmade 3 × 3-chunk save with Hide caves: an emptied chunk patches its ring and equals a fresh mesh), `unsafe_patches_rebuild_the_world` (a new block state and three of nine chunks rebuild whole, two of nine patch) Re-centring that keeps the overlap (M22 task 1): `aktis-world` `a_moved_grid_reads_only_entering_chunks_and_matches_a_fresh_load` (7 of 16 chunks read; blocks, light, biomes and block entities as a fresh load) and `moved_far_terrain_matches_a_fresh_load_and_reads_only_new_chunks` (a leaving detail chunk scanned from blocks, only the entering column read, coarser levels from the columns in hand, each equal to a fresh load); `aktis-assets` `keeps_layers_compares_names_and_pixels` and `an_extended_array_keeps_its_layers_and_appends` (M22 task 2: old layers keep their indices, a new texture and image are appended, an image already held keeps its rect, bigger layers or LabPBR maps refuse); `aktis-pt` `a_moved_selection_traces_like_a_fresh_build` (CPU: the box moves, kept chunks keep their slots, traces equal a fresh build) and `tests/pt_gpu.rs` `a_moved_selection_traces_like_a_fresh_upload` (GPU: 0 bytes differ from an upload of the moved mesh); `aktis-app` `a_moved_area_meshes_like_a_fresh_load` (handmade 5 × 3-chunk save with Hide caves: a one-chunk slide reads only the entering column of 2D + 1 chunks and drops the far one, the patched mesh equals a fresh load's, a new block state patches with its texture appended to the array (layers mapped by name), past `MAX_ORIGIN_DRIFT` it rebuilds). |
| aktis-render | Streamed tiled frames (M22 task 7, `export/stream.rs`), a 37 × 23 image with values above 1 and partial alpha in 10 × 8 tiles grown by 2 px: `streamed_pngs_match_whole_ones` (8- and 16-bit through a tonemapper equal the whole image's pixels; 5 tiles then finish: the rest transparent; never more than a band held), `streamed_exrs_match_whole_ones_in_any_order` (beauty and a `normal` layer, tiles sent backwards, equal `write_exr`'s file; 4 tiles then finish: the rest transparent), `tiles_off_the_grid_are_refused`. `aktis-app` `job_runner` (GPU): `streamed_tiled_frames_equal_whole_frames` (41 × 29 in 14 × 15 tiles: the 16-bit PNG, its EXR copy with pass layers and the pass PNGs equal the whole render's, a tiled JPEG too; no `.part` left; the writer held at most a band per PNG plus an EXR tile), `tiled_frames_equal_whole_frames_and_resume_by_tile` (Stop in the second tile finishes the streamed EXR with tiles 1–2 in and the last transparent; Cancel leaves no file; a JPEG frame's Stop image from memory); `output.rs` Image canvases clamp at 65 536, Video at 16 384, `jpeg_fits`. Opt-in `big_renders_stream_within_a_row_of_tiles` (`AKTIS_TEST_BIG_RENDER`) |
| aktis-world | `legacy/ids.rs`: `plain_and_coloured_blocks`, `data_bits_become_properties`, `unknown_ids_stay_visible`, `every_defined_id_has_a_name` (every id 0–252 and 255 with every data value) |
| aktis-world | `legacy/tests.rs`, a handmade save with generated chunks: `old_chunks_load_under_todays_names` (1.15.2 spanning 5-bit data, 1024-int biomes, renames incl. wall sides, block light, an old sign, an in-chunk armor stand; 1.13.2 `postprocessed` without `isLightOn`, 256-int biomes, the old stone slab; 1.16.5 unspanned, cauldrons, chains; a handmade 1.12.2 chunk (M22 task 8): numeric ids with data values and an `Add` id, fence, pane, stair, chest, wall and wire connections, door halves, a tall plant's upper half, snowy grass, bed, pot, skull and banner from their block entities, 2D biome bytes, old entity ids and item-frame facing, plus an unpopulated 1.12.2 chunk not full; a `carved` chunk not full), `old_heightmaps_give_far_columns` (spanning heightmaps, and the block scan without them, also of the 1.12.2 chunk), `both_packings_unpack_and_a_wrong_guess_falls_back`, `renames_follow_the_data_version` |

M18 task 8 (large chunks and pack overlays) added:

| Crate | Tests |
|---|---|
| aktis-world | `region/tests.rs`, a handmade region with one ordinary chunk and five one-sector stubs (zlib, gzip and uncompressed `.mcc` files, a missing file, the custom compression): `each_compression_decompresses`, `external_chunks_are_read_from_mcc_files`, `every_reader_sees_external_chunks` (block loader, map tile, far terrain, an armor stand in an external entity file) |
| aktis-assets | `source.rs`: `overlays_for_the_games_format_lie_over_the_pack` (a zip and a folder pack with an old-syntax overlay that doesn't apply, two that do, the later winning, a bad folder name and a rangeless entry; read, `read_each`, `contains`, `list`; no overlay without the jar's format) |

M19 task 1 (pack options) added:

| Crate | Tests |
|---|---|
| aktis-sp | `options.rs`: `values_are_checked_and_cleaned`, `rewrites_declaring_lines` (on/off and value `#define`s, `const int/float/bool`, indent and comments kept, a non-option `#define` untouched, nothing changed at the defaults), `rewriting_keeps_crlf_line_ends`, `reads_iris_option_files`. `menu.rs`: `builds_screens_from_properties` (links, a missing screen, `*`, unknown names, `.columns`, sliders only for value options), `without_screens_every_option_is_listed`, `profiles_resolve_includes_and_match` (`!`, `:`, `=`, `profile.X` includes, a looping profile, current profile, applying), `labels_come_from_the_lang_file`. `tests/pack_load.rs`: `option_values_rewrite_sources_and_reread_properties` (rewritten settings file, other files as shipped, enables and properties follow, back to the defaults). `tests/compile_rules.rs`: `option_values_change_the_compiled_program`. `tests/pack_census.rs` (`AKTIS_TEST_SHADERPACK`): `option_menu_of_the_pack` prints the menu (screens, sliders, profiles, labels, unreachable screens), then applies each profile, checks it reads back as the current one and compiles the enabled overworld programs |
| aktis-app | `pack_options.rs`: `set_value_keeps_only_changes`, `stale_screens_leave_the_path`. `project_file/tests.rs`: `every_section_round_trips` carries two packs' `[engine.shader_options]` tables (one empty). `shader_pack.rs`: `released_geometry_is_rebuilt_without_compiling_again` (GPU) now also changes an option: the build compiles again, `ready_for` needs the new values, the built pack holds them. The panel is checked by hand (smoke-test row 119) |

M19 task 2 (compute passes and images) added:

| Crate | Tests |
|---|---|
| aktis-sp | `programs.rs`: `groups_files_and_resolves_fallbacks` (compute files kept apart, letters up to the first gap, `setup` without letters, `final.csh`, compute-only pass indices, `compute_base`), `disabled_programs_fall_back_or_drop_out` (a disabled letter is skipped). `compile/images.rs`: `group_counts` (relative and fixed groups, odd sizes, 1 × 1), `numbers_in_constructors`. `runner/images.rs`: `image_lines_parse` (3D integer, relative, 1D, bad format, missing scale), `formats_map`. `tests/compute_gpu.rs` (GPU): `compute_passes_and_images_run_in_order`, a handmade pack: `setup` fills a custom `r32ui` image that `begin` increments read-write (11, 12, 13, then 11 after a resize), `shadowcomp` writes shadowcolor0 after the shadow clear, `workGroupsRender = vec2(0.5)` covers exactly the lower-left quarter, a compute program samples colortex2 while writing `colorimg2` and reads the copy; exact pixels and program order. `tests/pack_census.rs`: compute programs are compiled and listed per group; `AKTIS_TEST_SP_OPTIONS=NAME=value,…` sets option values first (BSL's `MULTICOLORED_BLOCKLIGHT=true` builds its `shadowcomp`) |
| aktis-app | Shader-pack builds ask for `aktis_sp::OPTIONAL_FEATURES` (checked by the GPU tests above and smoke-test row 120) |

M19 task 3 (raw and resource-location custom textures) added:

| Crate | Tests |
|---|---|
| aktis-sp | `runner/raw.rs`: `lines_parse` (1D/2D/3D/rectangle, `_INTEGER` and BGR forms, bad sizes, packed formats rejected), `texels_convert` (RGB → RGBA, BGR swap, normalised and integer data, half floats, short and long files). `runner/custom.rs`: parsing of `setup/begin/shadowcomp` stages, raw and resource values, the block atlas and other atlases; `applies` for compute programs and `final`; `animated_textures_keep_their_first_frame`. `tests/textures_gpu.rs` (GPU): `raw_and_resource_location_textures_load`, a handmade pack and resource pack: raw 3D RGBA8 LUT through `sampler3D`, raw 1D `R32F` ramp, raw `R8UI` through `usampler2D` (file one byte long, cut), an animated PNG by resource location (first frame, then read again from another stack), the block atlas by location; without a stack the location keeps the usual source; exact pixels |
| aktis-app | `loader.rs` and `shader_pack.rs` keep the world's asset stack for the pack (covered by the existing loader and shader-pack tests) |

M19 task 4 (`dh_shadow`) added:

| Crate | Tests |
|---|---|
| aktis-sp | `tests/compile_rules.rs`: `the_detail_hole_test_is_injected` (the hole discard after the clip box and before `main`, its uniforms, none without `hole`). `tests/dh_shadow_gpu.rs` (GPU): `far_terrain_casts_shadows_with_dh_shadow`, a handmade pack and world: a detail stone floor, a far stone pillar and a far water pillar east of it in a 45° sun, a tall far column inside the detail area; the floor reads `shadowtex0`, `shadowtex1` and shadowcolor0 per row: water shadows only `shadowtex0`, stone both (its `dhMaterialId` in shadowcolor0), the inner column casts nothing; with `dhShadow.enabled = false` every row is lit; exact pixels. `tests/runner_gpu.rs` and `tests/pack_real.rs` pass the detail area to `upload_far` |

M19 task 5a (entity and block-entity programs) added:

| Crate | Tests |
|---|---|
| aktis-render | `mesh/tests.rs`: entity quads carry their `EntityType` (`entity_quads_record_the_block_they_are_in`), sign text is a `BlockEntity` quad, beacon beams are `Beam` quads |
| aktis-sp | `block_ids.rs`: `entity_ids_follow_file_order` (`entity.properties`: namespaces, first match, preprocessor, bad keys). `tests/entities_gpu.rs`: `quads_are_grouped_by_kind_and_id` (no GPU: a handmade mesh's terrain, entity, block-entity and beam quads land in the terrain passes or their (group, id), with their `mc_Entity`); `entities_and_block_entities_draw_with_their_programs_and_ids` (GPU): one quad per kind, each program writes its code, `entityId`, `blockEntityId` and `renderStage`, exact pixels; the final pass reads the shadow map's largest ids, so blended groups and beams cast none and `shadowEntities` / `shadowBlockEntities` = false turn the others off. Mutation checks: a shared uniform buffer for all draws, or no shadow group draws, fail it. `engine_gpu.rs` renamed `props_are_drawn_as_entities`; `runner_gpu.rs` lists the `gbuffers_block` fallbacks |

M19 task 5b (clouds) added:

| Crate | Tests |
|---|---|
| aktis-sp | `clouds.rs`: `modes_parse`, `off_draws_nothing`, `fancy_boxes_leave_out_inner_faces` (merged runs, run ends, north and south sides only next to clear rows, across the map's repeat), `faces_carry_the_game_shading_and_texels`, `fast_is_one_layer_facing_both_ways`, `positions_are_relative_to_the_origin`, `texels_are_white_with_the_map_as_alpha`. `tests/clouds_gpu.rs` (GPU): `clouds_draw_with_gbuffers_clouds`, a handmade cloud map seen from below: box bottoms over cloud columns (shade, white opaque texel, stage 20), sky through clear ones, no sides with `clouds=fast`, nothing with `clouds=off`, clouds off or no map; a wrongly bound texture fails it (mutation check). `sky_gpu.rs` passes no cloud map |

M19 task 5c (weather) added:

| Crate | Tests |
|---|---|
| aktis-scene | `weather_round_trips_clamps_and_is_clear_in_old_files` (`[weather] rain`, `rain()` clamped, NaN 0, files without it clear, the `weather.rain` track) |
| aktis-sp | `weather.rs`: `columns_fill_the_radius`, `grid_columns_stop_at_the_highest_block` (cave air is air, snow per column), `no_streaks_without_rain`, `streaks_span_the_open_column_cut_at_texture_wraps`, `streaks_stop_at_the_ground_and_face_the_camera` (alpha, light), `rain_scrolls_down_faster_than_snow`, `positions_are_relative_to_the_origin`. `sky.rs`: `rain_fades_the_stars_sun_and_moon`. `uniforms/frame.rs`: `rain_darkens_the_sky_and_fog`. `tests/weather_gpu.rs` (GPU): `rain_and_snow_draw_with_gbuffers_weather`, a handmade pack and flat rain and snow textures, camera in the open: the nearest streak with the rain texture, rain strength as alpha and stage 21, `rainStrength` / `wetness` in the final pass, snow in a cold camera biome, nothing without rain or textures; drawing snow with the rain texture fails it (mutation check). `sky_gpu.rs` builds its `CelestialTextures` from the default |

M19 task 6 (moon phase sprite) added:

| Crate | Tests |
|---|---|
| aktis-sp | `sky.rs`: `moon_phases_pack_into_a_grid` (`moon_uv` per phase and modulo 8, a smaller phase scaled up into its cell, one image filling every cell). `tests/sky_gpu.rs`: after the full moon, `night.phase` 2 shows a handmade third quarter lit on half its cell (about half the full moon's pixels, none of its colour) and phase 4's black new moon gives the same pixels as no moon; always drawing phase 0 fails it (mutation check) |

M20 round 1 (graph editor, Bézier handles, animated settings, keyed first load) added:

| Crate | Tests |
|---|---|
| aktis-scene | `timeline/tests.rs`: `make_bezier_keeps_the_curve` (smooth, linear and ease keys turned Bézier sample the same), `bezier_handles_shape_the_segment`, `long_handles_never_run_time_backwards` (handles longer than the segment shrink together; values stay monotone in time), `vector_bezier_shares_time_and_moves_each_component`, `handles_are_none_at_ends_steps_and_on_the_position`, `handles_round_trip_through_toml_and_ron` (`in`/`out`, short and long forms), `list_properties_name_their_entries` (fog layers, gradient stops, materials: paths, parsing, `minecraft:` added, only the winning entry's set fields listed), `new_scene_properties_read_and_write` (sky colour and map angles, moon, stars, layers, stops, material values), `spp_is_rounded_and_off_the_scene` (`engine.spp` isn't a scene value; `spp_at` rounds, at least 1) |
| aktis-app | `animate/tests.rs`: `bezier_mode_keeps_the_curve_and_other_modes_drop_handles`, `dragging_a_handle_makes_bezier_and_aligns_the_other_side` (aligned slope, Alt one side, no crossing the key, nothing next to a step segment or on the position), `vector_handles_move_one_component`, `shifting_values_moves_one_component_and_wraps_angles`, `copied_keys_keep_their_handles`, `new_properties_have_labels_and_ranges`. `job/tests.rs`: `animated_spp_and_materials_follow_the_frame` (per-frame spp clamped to the Samples range, the job's spp without a track; material values per frame). `loader.rs`: `spawn_loads_centre_on_the_keyed_camera` (only without a centre or chunk set, not when reusing chunks, not for a missing or non-finite camera). The graph editor's drawing and dragging are checked by hand |

M20 round 2 (animated block textures) added:

| Crate | Tests |
|---|---|
| aktis-assets | `animation.rs`: `ticks_follow_the_clock` (20 per second, exact frame times at 30 fps, negative and NaN times), `frames_play_in_order_with_their_times` (`frametime`, timed `frames`, frames across rows, non-square frames), `still_and_broken_animations_are_none` (one frame, a repeated frame, indices outside the image dropped, times below a tick), `interpolation_blends_within_a_frame` (unblended at a frame's start, the last frame blending back, mixed texels). `texture.rs`: `animated_layers_carry_every_frame` (tick 0 equals the layer, frames at later ticks, looping, every mip at a raised layer size, the normal map following the albedo's order and the specular map its own, a one-frame animation not animating) |
| aktis-render | `textures.rs`: `the_animator_reports_only_changed_frames` (nothing at tick 0 or within a frame, one change at the next frame, nothing for the same tick, going back, an engine that wants no albedo, no animations) |

M20 round 3 (Props II) added:

| Crate | Tests |
|---|---|
| aktis-scene | `prop.rs`: `mobs_and_equipment` (mob kinds, variants and fields, `#rrggbb` dyes, slot access; in TOML a nested `[props.equipment]` table with hex dyes, empty slots and false flags left out, round trip) |
| aktis-render | `mesh/tests.rs`: `mob_props_and_prop_equipment` (handmade jar: a cold cow's 11 boxes, a 90° head turn moving only the head's quads, an iron chestplate adding boxes to a stand), `prop_items_name_minecraft_by_default_and_carry_their_dye` |
| aktis-app | `gizmo.rs`: `only_raster_projections_get_a_gizmo`, `the_shape_sits_on_the_prop_and_its_arrows_are_hit`, `dragging_an_arrow_moves_along_its_axis_snapped` (1/16 and Shift whole blocks), `an_off_grid_prop_keeps_its_offset`, `dragging_the_ring_turns_the_prop` (1°, Shift 15°), `helpers`; `loader.rs`: `prop_assets_list_held_items_but_not_armour_or_mob_gear` (and `PropAssets::covers`), `item_ids_come_from_item_definitions_or_item_models`; `project_file/tests.rs`: the project round trip now has equipment with a leather dye and a baby sheared lime sheep |

M20 round 4 (temporal denoising) added:

| Crate | Tests |
|---|---|
| aktis-pt | `temporal.rs`: `a_history_needs_raster_projections_on_both_sides`, `positions_are_near_the_eye_and_a_still_camera_maps_pixels_to_themselves`, `the_uniform_matches_the_shader_layout`, `the_guide_packs_albedo_depth_and_normal`; `engine.rs`: `shaders_are_valid_wgsl` now parses `temporal.wgsl` too. GPU (skip without an adapter): `tests/temporal_gpu.rs` `a_still_camera_blends_with_the_clamped_history` (first frame unchanged, 0.8 × history + 0.2 × current, a flat frame clamps the history away), `another_surface_or_a_reset_rejects_the_history` (albedo, normal, depth, sky, reset), `a_moving_camera_reprojects_the_history` (an orthographic pan of 2 pixels reprojects a ramp exactly; a perspective turn moves the sky's history); `tests/pt_gpu.rs` `the_depth_feature_holds_the_first_hits_distance` (off by default, 5–5.35 blocks looking down at a floor, `NO_DEPTH` at the sky, none in the AOV views) |
| aktis-app | `job/tests.rs`: `only_denoised_path_traced_animations_blend_over_time`; `denoising.rs`: Temporal defaults off; `project_file/tests.rs`: `temporal_denoise` round-trips; `job_runner/tests.rs` `temporal_denoising_lowers_frame_to_frame_flicker` (GPU and OIDN builds: a slow pan over a handmade floor with a noisy stone texture, 64 × 48, 2 spp, 8 frames; the mean frame-to-frame difference of the PNGs at least halves; the engine ends without the depth feature) |

M21 task 1 (Image variants) added:

| Crate | Tests |
|---|---|
| aktis-app | `project_file/tests.rs`: `variants_change_only_sun_sky_and_fog` (`of`, `matches`, `apply` keeps camera and water; a variant with only a name and one sun value reads defaults), `render_variants_makes_one_job_per_variant` (one job per variant in order, "Gate · Dusk" labels, only sun, sky and fog differ from the base, none without variants); the Image round trip carries a variant and a Video project and job snapshots drop them. `history/tests.rs`: `variant_edits_are_steps`. Render variants in the app is checked by hand (smoke-test row 125) |

M21 task 5 (Inspect a block) added:

| Crate | Tests |
|---|---|
| aktis-app | `inspect/tests.rs`: `the_centre_pixel_picks_the_block_ahead` (CPU pick of the block ahead, its id, sorted properties and biome; the sky picks nothing; no biome outside loaded biome sections), `the_winning_override_opens_or_one_is_added` (tag, then a later block override wins; a block override added when none applies; nothing added to a full list). The card and the button are checked by hand (smoke-test row 129) |

M21 task 6 (Diorama preset) added:

| Crate | Tests |
|---|---|
| aktis-app | `iso.rs`: `diorama_sets_view_clip_and_background_and_frames_the_box` (orthographic NE view, lens kept, clip box at the area, transparent background; all eight corners of the area project inside a 16:9 canvas and fill more than 90 % of one side). The button is checked by hand (smoke-test row 128) |

M21 task 4 (copy settings) added:

| Crate | Tests |
|---|---|
| aktis-app | `copy_settings/tests.rs`: `only_the_chosen_groups_change` (each group alone changes something, and copying it back restores the project exactly; clip box and world never copied), `render_keeps_the_shader_pack_and_output_needs_two_videos` (Render keeps the target's shader pack; Output only Video to Video; Camera and Output start unticked). The dialog is checked by hand (smoke-test row 127) |

M21 task 3 (project templates) added:

| Crate | Tests |
|---|---|
| aktis-app | `template/tests.rs`: `templates_keep_settings_not_placement` (mode, canvas, engine, output, lighting, fps and length kept; camera, props, clip, keys, views dropped; world only when asked; variants kept), `templates_save_list_and_replace` (only project folders, sorted by name ignoring case, the sky image copied and a `..` path not, a taken name replaces the template), `a_new_project_from_a_template_has_its_settings` (`take_template` sets mode, canvas, fps and length; `build` takes engine, output and lighting; sky images copied into the new folder). The dialog and the Start from list are checked by hand (smoke-test row 126) |

M21 task 2 (view pictures, undo for views) added:

| Crate | Tests |
|---|---|
| aktis-app | `view_pictures/tests.rs`: `names_are_checked` (only `views/NNNN.png`), `pictures_are_shrunk_and_never_renamed` (256 px, numbers past the views' and the memory's), `save_writes_named_pictures_and_keeps_deleted_ones_for_undo` (unnamed files deleted but kept in memory and written back after an undo; a reopened folder reads them and numbers on), `save_as_copies_pictures_into_the_new_folder` (old folder untouched, other files in `views/` kept, a folder renamed while open). `history/tests.rs`: `view_edits_are_steps` (Save view, Rename, Delete undone and redone, the picture coming back). `project_file/tests.rs`: Image round trip with a `picture`; `View::matches` ignores it. The Views list is checked by hand (smoke-test row 124) |


M24 (shader-pack compatibility III) added:

| Crate | Tests |
|---|---|
| aktis-sp | `macros.rs`: `supported_features_are_matched_without_case`; the standard macros have no `MC_OS_MAC` and no `IRIS_FEATURE_*`. `custom.rs` (uniforms): `numeric_indexes_reach_matrix_elements` (`m.c.r`, vector `.n`, `CAT_*` + `PPT_*`). `runner/custom.rs`: `raw_textures_match_the_declared_dimension` (`colortex6.1` → `colortex6`; a 3D raw texture reaches `sampler3D` only, a PNG any sampler). `patch/tests.rs`: `varying_slots` (structs), `matrix_and_struct_varyings_split_into_leaves` |
| aktis-sp | `tests/compile_rules.rs`: `iris_feature_flags_reach_properties_and_programs` (required and optional flags defined in properties and programs, unsupported ones not; a missing required flag reported), `vertex_image_writes_move_to_a_replay` (the draw's vertex stage drops `imageStore`, the replay is a compute program with the vertex buffer binding), `varyings_outputs_and_versions_of_newer_packs` (mat3 and struct varyings split, an unfed input made private, vec3/vec2 outputs widened, signed `%`, a fragment file that only includes a file with `#version`) |
| aktis-sp | `tests/replay_gpu.rs` (GPU): `vertex_stage_image_writes_land_through_the_replay` (handmade pack: stones inside and far outside the shadow distance each write their `mc_Entity.x` into an `r32ui` image from the shadow vertex stage; both voxels are 7, nothing else written; fails without the replay dispatch). `tests/pack_geometry.rs`: `at_midBlock.w` = emission (stone 0, a level-9 element 9). `tests/runner_gpu.rs`: `packed_attributes_reach_the_pack_exactly` reads `at_midBlock.w` 0 |

`pack_real.rs` now reads `AKTIS_TEST_SP_OPTIONS` (as `pack_census.rs`) and asks for
`aktis_sp::OPTIONAL_FEATURES`, so images and compute run as in the app. M24's census packs:
BSL v10.1.8, Complementary Reimagined r5.10 and Unbound r5.10.1, Photon v1.4, Sildur's
Vibrant v2.02 High (downloaded from Modrinth; never committed).

Camera views (orthographic map controls, wide projections in the preview) added:

| Crate | Tests |
|---|---|
| aktis-render | `camera.rs`: `cube_faces_cover_every_direction_where_the_lookup_says` (400 directions over the sphere: `cube_lookup`'s face and uv match where that face's rig projects the direction, within 0.01 px; every face basis is orthonormal and right-handed); `cube_view.rs`: `face_side_follows_the_output_within_limits`. GPU (`preview_gpu.rs`): `wide_projections_show_what_is_behind_the_camera` (a 360° panorama shows a block behind the camera at its left and right edges and sky ahead; a 360° fisheye has black corners and the block on the rim) |
| aktis-app | `fly.rs`: `ortho_keys_slide_along_the_ground_at_view_speed` (W stays level, along the facing at 0.6 view heights/s; screen up when looking down), `ortho_zoom_keeps_the_point_under_the_cursor` (the ray under a corner pixel starts at the same point before and after, the height stops at 4096), `orbit_keeps_the_pivot_ahead`, `ortho_pan_follows_the_mouse`; `framing.rs`: `framing_shows_the_whole_box_and_keeps_the_direction` (from far off, perspective and orthographic see every corner of the box, yaw and pitch unchanged) |
| aktis-update | `manifest.rs`: a signed manifest verifies and parses; a changed manifest, a non-signature and no keys fail; bad file names, another schema and a non-semver version are refused even when signed; `reads_the_scripts_format` (what `scripts/update-manifest.sh` writes); channels; plain file names. `keys.rs`: minisign's published pre-hashed test vector verifies; shipped keys decode. `source.rs`: source syntax (`github:`, https, local http only), GitHub and mirror URLs, Beta on GitHub takes the newest non-draft tag with a manifest. `check.rs`: newer found, same or older is no update (a release beats its pre-release), a failing or forged source falls through, all failing is an error, Stable refuses a pre-release manifest. `download.rs`: fallback from a source with wrong bytes, reuse of a matching file, wrong hash and wrong size refused with nothing left behind, unknown kind, cancel. `install.rs`: install detection (macOS bundle, Windows installer and portable, development builds), swap and restore, folder copy, a portable `.zip` prepared and cleaned up with the failure reported once, `--finish-update` only as the first argument. Tests sign with a throwaway key (`ring`, plain Ed25519); no network |
| aktis-app | `updates.rs`: `prefs_round_trip_through_ron` (`updates` in `app.ron`, empty = ask), `old_downloads_go`. `menu_bar.rs`: Edit › Updates is greyed when the build doesn't update |

## Manual smoke test (per platform)

Run before closing a milestone and on each platform touched (macOS Metal, Windows DX12). It
covers what automated tests can't: the window, input and the real GPU backend.

```sh
cargo run --release
```

| # | Check | Expected |
|---|---|---|
| 1 | Start-up log (`RUST_LOG=info`) | `GPU: <name> (<backend>)` with `max texture array layers` ≥ 2048 (Windows: `Dx12`) |
| 2 | Project panel → Minecraft | Your installs are listed; versions never launched are greyed out |
| 3 | Pick a world, radius 8, Load | Progress text, then the world appears within a few seconds; "Loaded" box shows quads and GPU memory |
| 4 | Look at the image | Same look as on macOS: textures, tinted grass/leaves, translucent water, glowing lava, sky |
| 5 | W A S D, Space, Shift, Ctrl, right-drag, scroll | Moves/turns as in `docs/subsystems/app.md`; FPS readout shows a rate while moving, "idle" when still; after a long right-drag the cursor reappears where the drag started |
| 6 | Resize the window, move it to a display with another scale | Image stays sharp and fills the viewport |
| 7 | Change radius / Y range, Load again; Cancel a big load | The new selection replaces the old; Cancel stops it |
| 8 | Quit, start again without arguments | The last world reopens with the same camera |
| 9 | `aktis --help`; `aktis --jar <jar> --world <save>` | Usage text; the world loads directly |
| 10 | Render panel → Path Tracer, keep the camera still | Image refines; overlay and progress bar count spp up to the target, then stop ("idle"); time and ms/spp shown |
| 11 | Move/turn the camera, then stop | Preview while moving; the path tracer restarts for the new view when you stop |
| 12 | View → Albedo (debug), compare with Preview | Same geometry, colours and sky; distant textures may differ slightly |
| 13 | Sun altitude/azimuth, Size, Haze, Exposure sliders | Sky colour, shadow direction and softness and brightness change; sun below −6° → black |
| 14 | Pause, move, Resume; Restart; Continue ×2 when finished; Samples/Bounces | Pause keeps the image (preview after moving); Resume continues; Restart from 0; Continue doubles the target |
| 15 | Glass, water, leaves, lava in view | Tinted see-through glass/water, light through leaf holes, lava glows |
| 16 | Save PNG… (every engine) | The file opens and matches the viewport image |
| 17 | Window at 4K / fullscreen with the path tracer (Windows especially) | No device-lost or driver reset (passes are split into bands) |
| 18 | With a LabPBR pack enabled: toggle Render → PBR materials; View → Normal map / Specular map | The image starts over without a reload: off looks vanilla (diffuse), on shows normal-mapped, shiny and glowing surfaces; the map views show the pack's maps either way. Without maps the checkbox is disabled and its hover says why |

| 19 | Build with `--features denoise` (see getting-started → "Denoiser"); path tracer, let it finish | Start-up log `denoiser: Open Image Denoise 2.5.1 (CPU)`; at the target the panel shows "Denoising…" then "Denoised in … ms", the image turns clean and the overlay says "· denoised"; Denoised / Raw switches instantly; Denoise now works when paused; Save PNG… suggests `… denoised.png` and the file matches the screen; moving the camera brings back the raw progress. A build without the feature shows no Denoise controls |

| 20 | An area with torches, lanterns, glowstone or lava at night (sun altitude below 0) or in a cave; path tracer | Glowing blocks light the blocks around them with soft shadows; the image converges without bright speckles that never go away; lit areas are clean after a few hundred spp (and after Denoise) |
| 21 | Water: look across it, down into shallows, and from under water (fly below the surface) | Sky and shore reflect at grazing angles; shallows show the floor, deep water turns blue; under water the view is clear but blue-tinted and the surface shows the sky; sloped water flows down from sources without gaps |
| 22 | Fog panel: Density up from 0, Height falloff, Base height, Colour, Anisotropy; sun low; then Density 0, Add layer, move its Height into a valley, add a second, remove one | Haze thickens towards the horizon and below the base height; light shafts behind trees with a low sun; the preview fades to the fog colour; density 0 looks exactly as before; a layer is a band of fog at its height in both the preview and the path tracer, Colour stays enabled with only layers; at most 4 layers; the settings come back after a restart |
| 23 | A world with paintings, item frames (with items, rotated, glow, invisible, a map) and block/item displays | They appear in both engines, the same shape and place as in the game: paintings flat on the wall and the right way round, items in frames turned like in the game, displays scaled/rotated like in the game. Glowing block displays light their surroundings |
| 24 | Render → Shader Pack; choose BSL from the instance's packs (or `--shaderpack`); fly around, stop, Save PNG… | The preview shows with "Preparing BSL…" for about 2 s, then BSL's image; moving stays live (no preview stand-in), the overlay shows "warming up n / 16" briefly after stopping; switching pack or Reload rebuilds; a broken pack shows its error in the Render panel; Save PNG… suggests `<world> <pack>.png` and matches the screen; the pack choice comes back after a restart (not one given with `--shaderpack`) |
| 25 | Shader Pack with BSL: fly near trees, stop; move the sun (noon, low in the west, below 0). Then choose Complementary Reimagined (r5.10) and do the same; Save PNG… | BSL: trees and blocks cast shadows away from the sun, longer as it drops, soft-edged, no stripes or acne on flat ground; at night the moon casts them. Complementary: "Preparing…" for 2 s or less (warm), then its image with shadows and its blocky clouds in the sky; light shafts at a low sun; the edge of the loaded area fades into the sky by day. Moving stays live for both; no error in the Render panel; the PNG matches the screen |

| 26 | Timeline (in a Video project, Play and Loop are in the transport bar): turn on Sun › Altitude's stopwatch, move the playhead, change the altitude (a key appears); add keys with ◆; select, drag (and with Alt), box-select, copy and paste them; right-click → Linear; Cmd/Ctrl-Z and Shift-Cmd/Ctrl-Z; File › Save, then Open the project folder | Keys appear where expected and the sun follows them while scrubbing; a drag undoes in one step; typing in a field undoes the text, not the project; the reopened project has the same keys |
| 27 | Key camera at three places (or Orbit… → Create), Preview engine; press K, try Loop and in/out; switch to Path Tracer and play; set the canvas to 1920 × 1080 in a wider viewport | The orange path and dots show in the preview with the playhead's key in blue; playback runs at real speed and loops or stops at out; the path tracer shows the preview while playing and accumulates once stopped; dark bars outside the 16:9 frame; Render size Viewport removes them; Save PNG matches the output size and has no path line |
| 28 | Render queue: Add animation… (PNG) and Add still… for one world; change the Project panel to another world or radius and Add animation… with BSL; Start; Pause and Resume; then quit mid-job, reopen, Start | Jobs run top to bottom with a progress bar and time left; the queue loads the second world and builds BSL before its job, then loads the first world back; the viewport shows the frame being rendered and can't be flown; after quitting the job shows Interrupted and Start renders only the missing frames |
| 29 | Output format MP4 H.264, Add animation… as `test.mp4`, Start; then H.265 and MOV ProRes; one with Keep frames; point Choose… at a non-ffmpeg file, then Automatic. Use a release package, with no other ffmpeg installed | The ffmpeg line shows 9.1 (the bundled one, path on hover); each job shows Encoding, then Done; the videos play with the same colours as the frames (QuickTime / Photos / Films & TV too); `test_frames/` is gone unless Keep frames; a wrong ffmpeg greys out the video formats with a hint until Automatic finds the bundled one again. Windows without a hardware HEVC encoder: H.265 fails with ffmpeg's message, H.264 and ProRes work |
| 30 | Project panel: Detail radius 8, Far radius 128, Preview engine; Load a large world and fly up and out | Coloured columns reach past the detail area with no gap or step at its edge; they get coarser with distance without visible rings; water is translucent with a floor under it; the Loaded box shows Far terrain with its radius and columns |
| 31 | Same world, Path Tracer engine, then Shader Pack with BSL and with Complementary | The path tracer shows the far terrain with sun shadows and water reflections, and the preview while moving; both packs draw it with their own lighting and fog, and the shader-pack panel says "Far terrain through the pack's Distant Horizons programs" |
| 32 | Shader Pack with a pack that has no `dh_terrain` programs (e.g. an older pack) | The world renders without far terrain and the panel says "No far terrain: this pack has no Distant Horizons programs." |
| 33 | Raise Detail radius and Far radius, switch engines; set Memory budget Custom to a small value (e.g. 4 GB) with Detail radius 64; Load | The Estimate line updates with chunks and peak GB (far terrain shown); over budget it warns with the radius Load will use; after Load the Loaded box starts with "Detail radius lowered from 64 to … to fit the 4.0 GB memory budget." |
| 34 | Load without a fixed centre (Detail 8, Far 128) and fly the camera a few hundred blocks in one direction | The detail area follows: the Loaded box's Centre says "(follows the camera)" and changes, each move takes well under a second, and the view doesn't jump; a project with a fixed centre doesn't move |
| 35 | Quit with a world loaded, keyed camera and Far radius set; reopen | The world, camera, timeline, engine and Far radius come back as they were |
| 36 | With a world shown and a key on the timeline, File › Save As… as `Shot` in a test folder; look at the folder; change something, Save | `Shot.aktis/` holds `project.aktis.toml` (`format = 2`, `mode = "video"`, `[canvas]`) and a `thumbnail.png` matching the view; the title reads `Shot — Aktis`, with `•` after the change and without it after Save |
| 37 | File › Open Project File… an M7 single-file project with keys, then Save; then one without keys | The first opens as before; Save writes `<name>.aktis/` beside the file with a note, the old file unchanged. The second opens with the "Image project" note; adding a key doesn't show `•` |
| 38 | Start this build on saved state from 0.1.0 (install folders added, resource packs enabled, a shader pack chosen); quit and start again | Added install folders, enabled resource packs and the shader-pack choice are still there both times |
| 39 | Open a project with a world shown, play the timeline, then File › Home; Continue; on Home, open another recent project with unsaved changes pending | The workspace looks and behaves as before (panels, timeline, queue, Save PNG); Continue returns with the world still loaded; opening asks "Save changes to …?" first, then shows the other project |
| 40 | Start the app (no arguments) after saving two projects; switch Grid/List, sort by Name, search a world name, filter Image/Video; quit and start again | Home opens with the last project as the Continue card (its world loading behind); cards show thumbnails, mode, canvas, world and "… ago"; the filters work; grid/list and sort come back after the restart |
| 41 | On a card: Duplicate, Rename… the copy, Reveal, Move to Trash… the copy; Rename the open project; try Move to Trash on the open project | The copy appears first as "<name> copy", is renamed in place, shows selected in Finder/Explorer, then goes to the Trash/Recycle Bin after the confirmation; the open project keeps saving under its new name; Move to Trash is greyed for it |
| 42 | Move a project folder in Finder/Explorer, then on Home: Locate… it; drop another project folder on the window | The moved project shows greyed with "Missing"; Locate… fixes it in place; dropping shows the hint, then opens the dropped project |
| 43 | Home › Minecraft: Add folder… a Prism instance folder, Rescan, expand an instance, Forget an added pack, Remove the added folder | The instance appears with its client jar; the forgotten pack is gone from the workspace's pack list too; removing the folder drops its instances |
| 44 | Home › New Image: pick Poster A4, swap, lock the aspect and change the width, name it, Choose… a location, pick an instance and world, Create; then New Video at 4K 60 fps for 5 s with "Start from" the first project | The image project opens on that world with the poster canvas (frame guide), shows first on Home with its folder in the chosen place; the video project has the first one's world and lighting, a 5 s timeline at 60 fps and a 3840 × 2160 output |
| 45 | New… with a name that exists, an empty name, and a 20 000 px side; then Create with "None: choose later" while a world is shown | Create is greyed with the reason; the size note mentions the GPU limit; the empty-world project opens with the "choose one in the Project panel" note |
| 46 | In a Video project: canvas chip → Vertical, then Lock and drag the width, Swap, a 20 000 px height; Undo and Redo; Preview scale 50 % and 25 %; Guides Rule of thirds, Golden ratio, Centre cross; Safe areas; Save PNG at 50 % | The frame guide follows each change with the same vertical view (wider shows more at the sides); the drag undoes in one step; the over-limit note shows; the image gets softer and faster at 25 %; lines and amber safe rectangles sit on the frame and aren't in the PNG, which is half the canvas size |
| 47 | An Image project: canvas chip with an odd width (2481), Home and Continue; quit and reopen | The odd width stays (no rounding), no Safe areas checkbox and no Output section; the header shows the name, an IMAGE badge and the chip; after reopening the canvas, Preview scale and guides come back |
| 48 | A Video project with a world: Animate › Inspector Light › ◆ on Altitude, move the playhead, change the altitude, ◆ again; Post › Exposure; transport \|◀ ◀ ▶ ▶ ▶\| and Loop; Camera moves › Orbit…; switch engine in the header | Keys appear in the dope sheet where expected and ◆ fills at them; the transport jumps between keys of any row and plays; Orbit opens; the engine switch shows the Render tab with its controls |
| 49 | Deliver: pick Small, then Edit, then Frames; Default destination; Add animation…, Start; then Choose… a file and Add animation… again | The destination follows the format (`exports/<name>.mp4` → `.mov` → `exports/<name>/`); the job is added without a dialog and renders into the project's `exports/`; `queue.toml` appears in the project folder |
| 50 | With jobs queued in a saved project, quit mid-render and reopen; open another project, then the first again; with an untitled project add a job, then Open | The queue comes back with the job Interrupted; each project shows its own queue; the untitled one asks "Save changes to …?" first |
| 51 | An Image project with a world: Save view twice, Rename one, move the camera, click the views; ✕ one; Save, reopen | The camera jumps to each view and the name highlights; the views come back after reopening |
| 52 | Render Image with the path tracer at 256 spp; then at 4096 spp press Stop; then Cancel one; with Preview, render once | "Rendering n / 256 spp" in the header, then the render shows and joins the strip (`renders/0001.png`, `index.toml`); Stop keeps a "(stopped)" render; Cancel adds none; the Preview render is one frame |
| 53 | Right-click a render › Compare with the shown render, drag the split; Pin one, render 21 more; Export… one; Move one to Trash; Esc | A left, B right with the line following the mouse; the pinned render stays while the oldest unpinned ones disappear (files too); the exported PNG matches; the trashed one is in the Trash; Esc shows the live view |
| 54 | Change a saved project, wait over 30 s, look in its folder; Save; look again | `.autosave.toml` appears, then goes after Save |
| 55 | Change a saved project, wait over 30 s, force-quit the app (Activity Monitor / Task Manager), start it again; Recover; then the same with Discard | "Recover unsaved changes?" names the project; Recover shows the changes with `•` in the title; Discard opens the file as saved and deletes `.autosave.toml` |
| 56 | Quit with unsaved changes: Cancel, then Don't Save, then (after a change) Save; quit an untitled project with keys; quit while the queue renders | Cancel keeps the app open; Don't Save quits and the next start shows the saved file; Save writes it, then quits; untitled Save asks where; the queue question comes first, then this one |
| 57 | Load a world with grass, leaves and water across a biome edge; Biome blend 0, then 7, Apply each | Colours change at the edge in every engine (Preview, Path Tracer, a shader pack); 0 gives a hard edge, 7 a wide fade; far terrain past the detail area takes each column's biome colour |
| 58 | A world with an unknown block (e.g. from a newer or modded version): Unknown Mark, then Hide, Apply | A magenta-black cube, then nothing; the Loaded box shows "Unknown" with the count and lists the names on hover |
| 59 | Camera tab › To player, in a save whose player is in the overworld; then in one whose player is in the Nether | The camera moves to the player's eyes, facing where they look; in the second it's greyed with "Player is in another dimension" |
| 60 | Open the save in Minecraft, then choose it in the World section; close the world in the game | "Open in Minecraft" shows within a few seconds, then goes |
| 61 | Turn on Live reload with the world loaded and open in the game; place blocks in the detail area and save (Esc or `/save-all`), in each engine; fly out to far terrain in the game, change it and save; start a video render and save again | The change appears a few seconds after each save without a reload (no load progress; M22 task 5), the camera stays; the far change shows too; nothing changes during the render, then the pending change appears |
| 62 | Path Tracer: Camera tab › Aperture 0.5, Pick, click a block in the viewport; Pick again and press Esc; Aperture 0 | The clicked block stays sharp while nearer and farther blocks blur; Esc cancels the pick; at 0 everything is sharp |
| 63 | With Aperture above 0 and a glowing block out of focus: Shape Star, then Image and Choose… a greyscale PNG | The blurred light takes a star shape, then the image's shape; the PNG is copied into the project's `lens/` folder |
| 64 | Look level at a tall build; Shift Y 0.3 and Shift X −0.2 in Preview, Path Tracer and a shader pack | The frame moves up and left without turning; verticals stay vertical; the three engines show the same framing |
| 65 | Projection › Orthographic, drag Height; click Isometric NE, NW, SE, SW; switch engines | No perspective, the view grows and shrinks with Height; each corner looks down at 35° with the build in the middle; Preview, Path Tracer and a shader pack agree (a pack's sky or fog may look odd) |
| 66 | Path Tracer: Projection › Fisheye (FOV 180), Stereographic, Panoramic; move the camera; switch to Preview | The path tracer draws each wide view; while moving and in Preview a normal perspective view stands in |
| 67 | Projection › 360°, then change the canvas; Fix; then VR both, VR left | The canvas becomes 2:1 with "Canvas set to 2:1"; changing it warns "Canvas isn't 2:1" and Fix restores it; VR both makes it 1:1, left eye on top, the eyes slightly apart |
| 68 | A Video project whose camera moves fast between keys; Path Tracer; Render tab › Shutter 180, then 0; render a few frames | At 180° the viewport and the frames blur along the motion; at 0, and on frames where the camera stands still, they're sharp |
| 69 | Set the lens, a projection, shift and Eye gap; Save view; Save, reopen; click the view | All of them come back, and so does the shutter angle |
| 70 | Light › Sky › Model Physical; drag the sun's Altitude from 60° down to −10°; Haze 2 then 8; switch to Preview | Blue sky by day, a reddened horizon at sunset and twilight fading to dark; more haze whitens it; the preview shows the same sky behind the world |
| 71 | Sun Seen 3 and Disc off; Sky Seen 0.3; key Sun Seen in a Video project | The disc goes and the sky looks darker, but the lit ground doesn't change; the key plays back |
| 72 | Model Colour, then Gradient: Add stop, drag stop elevations and colours, remove one | The sky is that colour, then the gradient strip and the sky follow each change; 2 to 8 stops |
| 73 | Model HDRI: Image › Choose… an `.hdr`, then an `.exr`; Yaw, Pitch, Roll, Mirror; key Yaw; switch to Preview | The image lights the scene with shadows from its bright spots, turns with each control and plays back keyed; it is copied into the project's `sky/` folder; the preview shows it behind the world |
| 74 | Model Skybox: Folder › Choose… a folder with `px`…`nz` (then one with `right`…`back`); replace one face | All six faces fill and meet without seams, up is up; a face of another size is refused |
| 75 | Sky › Transparent; Save PNG; Deliver: H.264 then ProRes and Frames | The viewport shows a checkerboard behind the world; the PNG's sky is transparent and blocks opaque (also denoised); H.264/H.265 are greyed with a note, ProRes saves 4444 with alpha |
| 76 | Sun › Position Time: latitude, longitude, a date, drag Time from 5 to 21; key Time in a Video project | The sun rises in the east, peaks south (north of the equator) and sets in the west at plausible hours; a day passes in playback |
| 77 | Sun altitude −30°; Night › Moon 1, Phase 0 to 7, Stars 0 and 2; exposure up | A dim, moonlit scene with shadows away from the moon; the drawn moon shows each phase (none at new); stars appear at night only and follow Stars; with Position › Time the date's phase shows, read only |
| 78 | Light › Clouds on: Height, Size, Offset X/Z; key Offset X; Preview, then Path Tracer with a low sun | Blocky clouds from the pack's `clouds.png` at that height, drifting in playback; the path tracer lights them and they shade the ground; the preview draws them behind the world |
| 79 | Fog Density 0, Add layer, move its Height into a valley; add up to 4; remove one; Save, reopen | A band of fog at each height in Preview and Path Tracer; Add layer goes at 4; everything on the Light tab (Sun, Sky, Clouds, Night, Fog) comes back after reopening |
| 80 | A world with a lake; Light › Water › Waves Noise, Height and Frequency; key Height; play; then Tiled and Still; Preview and Path Tracer | Moving waves break up reflections in both engines and move in playback; Tiled repeats every few blocks; Still is a flat mirror as before |
| 81 | Water › Clarity 2 then 32; Colour Custom, pick a colour; key Clarity; camera under water | Shallow water darkens quickly at 2 and stays clear at 32; the water takes the custom colour (also in the preview); the key plays back |
| 82 | Water › Murk 0.1 with the sun high, camera under water near a gap in a roof or under trees | Sunbeams show in the water in the path tracer; Murk 0 removes them |
| 83 | Water › Plane on, Level 62; Outside on, then off; with far terrain on | Water reaches the horizon; with Outside on it stays out of the loaded area and the far terrain, off it covers everything at that level |
| 84 | Preview: camera under a lake looking up; a river or a slope of flowing water and lava | The surface shows from below; sloped and side faces of water and lava use the flowing texture running downhill |
| 85 | Set the Water section; Save, reopen; open a project from before M13; New project | Every Water setting comes back; the old project has still water; a new project starts with Noise waves |
| 86 | Path Tracer; Materials › Add `minecraft:stone`, Emission 2; then Smoothness 0.9, Metalness 1; Remove | Stone glows and lights its surroundings, then turns into polished metal; Remove restores it; no reload |
| 87 | Materials › Add `#minecraft:leaves`, then `group:leaves` with other values; search for a block that's only in a datapack tag | The tag override wins over the group; the search lists world blocks, then tags, then groups |
| 88 | New project with glass, leaves and water in view; Sun High; Tint cap 2 | Glass bends what's behind it and stained glass tints deeper through more blocks; leaves glow through on their shadow side; with High, light patterns appear under water and glass; Tint cap brightens tinted glass |
| 89 | A world with many torches or lanterns at night; Lights One, then None, Block, All; Light cell 2 then 32; Block light Strength 0 and 2 | One converges much faster than None; Block and All look the same, slower; Strength scales all glow, 0 turns it off; the cell size changes the noise, not the brightness |
| 90 | Preview: stained glass in front of water, orbit around it; through overlapping panes of two colours | The nearer glass or water always blends on top from every side |
| 91 | Set overrides, the four Render settings and Strength; Save, reopen; open a project from before M14 | Everything comes back; the old project has pass-through glass and no overrides |
| 92 | Image project, path tracer: Render; Export as PNG, PNG 16-bit, JPEG and EXR; Post › Tonemapping › Curve through all five | Each file opens in another app; the EXR is linear with a `noisy` layer (denoised); each curve changes the look without restarting the samples |
| 93 | Render › Passes On, Render; Post › Light groups: Sun 0, then Block colour orange; key Sky strength in a Video project | The EXR has `sun`, `sky`, `block`, `emission`, `albedo`, `normal`, `depth`; the image relights at once without new samples; the key plays back |
| 94 | Render › Snapshots 64 at 256 spp; Deliver an EXR sequence | `renders/NNNN_s0064.png`… appear while it renders; the sequence writes one EXR per frame |
| 95 | Render at 1024 spp, Stop halfway; quit and reopen; right-click the render › Continue | The stopped render is kept; Continue goes on from its spp to the target in the same entry (`dumps/NNNN.dump` gone after) |
| 96 | Start a queue job, quit mid-frame (Dump every 1 min), reopen, Start; then Merge… two dumps from `aktis render --seed-offset 0` and `--seed-offset 512 --dump` | The job continues the frame from its dump; Merge… adds a render with the summed spp; dumps of another project are refused |
| 97 | Render › Adaptive On, Noise 0.02; watch the progress | "% done" rises; the render stops before the spp when every pixel is done; clean areas stop first |
| 98 | `aktis render <project> --spp 64 --out x.png`; `--set camera.yaw=90`; `--queue`; a canvas past the GPU texture limit with the path tracer (or Passes at 8K) | Images are written with exit code 0 and progress on stderr; the big canvas renders full size in tiles ("Tile 3 / 16"), the viewport filling in tile by tile |
| 99 | A world with signs and hanging signs (text on both sides, dyed, glowing) and banners: Load, Preview, then Path Tracer | Text is readable on both sides in its colours; glowing text lights its board in the path view; banners show their pattern layers |
| 100 | Mob skulls and player heads, floor and wall; Home › Minecraft › Skins › Download On, Load again | Each skull has its shape; player heads show their skin after the download, the default skin by UUID with downloads off |
| 101 | Chests (single and double), shulker boxes, decorated pots with sherds, a lectern with a book, a bell, a conduit | All are drawn with closed lids; pots show their sherds; the lectern's book lies open |
| 102 | A beacon on a pyramid under stained glass, a filled end portal, torches and lit candles; Path Tracer | A coloured beam rises to the sky and lights the ground; the portal shows a glowing starfield; flames glow |
| 103 | An item frame with a filled map, frames with a dyed leather helmet and a custom-model item from a pack, a text display with a background | The map shows its picture; the helmet takes its dye; the pack's custom model shows; the text is readable from both sides |
| 104 | The same world with a shader pack (BSL) | Block entities draw as terrain with no errors in the log |
| 105 | Inspector › Props: Add Player and Armor stand; Place each on a block; set yaw, arms and legs; rename one; Delete one; Undo | Props stand where clicked in every engine (Preview, Path Tracer, a shader pack); poses follow the fields; the rename keeps the prop; Undo brings back the deleted prop |
| 106 | A Video project: key a prop's position and right arm at two times; play; rename it | The prop walks and waves in playback and in a rendered frame; its tracks follow the rename |
| 107 | Skin › Choose… a slim skin PNG; Download a player's skin by name (Skins › Download off); Save, reopen | The skins show after a short reload, Model set from each skin; files appear in the project's `skins/`; everything comes back after reopening |
| 108 | Item frames holding a chest, a shulker box, a banner with patterns, a skull, a player head, a decorated pot with sherds, a shield with a pattern, a trident and a copper golem statue; an armor stand wearing a head and holding a shield | Each item looks like its block (or entity), upright and facing out of the frame; the stand's head and shield show; same in the Path Tracer and a shader pack |
| 109 | Copper golem statues in all four poses, unwaxed and oxidized, facing four ways | Each pose is drawn in its copper stage, standing on its block and facing its way |
| 110 | A world with cows, mooshrooms, pigs, sheep (dyed and sheared), chickens, squid, babies, armor stands with armour and items, and a player; World › Players on; toggle Mobs, Armor stands and Players | Each mob in its variant, the right way up and facing its way; stands in their pose with their gear; the player in their skin; each switch hides and shows its group |
| 111 | Viewport \| Map with a save chosen; drag, scroll in and out, Surface \| Biomes; change Centre and Radius | Regions appear nearest first and sharpen when zooming in; land, water and shading look like the world; spawn, players and the camera arrow sit where they are; the detail and far squares follow the Area settings; the bottom line shows the block and biome under the pointer |
| 112 | On the map: Radius, click somewhere; Chunks, drag to paint a shape, right-drag to cut a hole, middle-drag to pan; Load; save the project and reopen it | The click moves the detail square and sets a Custom centre; Chunks starts from the square, the painted chunks fill and the far square follows the box centre; the panel shows Chunks with the count and the estimate; only the painted chunks load in full detail with far terrain around them (also in the holes); the world doesn't re-centre when flying out; the reopened project has the same set (`[world] chunks`) |
| 113 | Inspector › Light › Clip: turn On (fills the loaded area), lower Max Y, drag Min X; switch to the path tracer and a shader pack (BSL); in a Video project key Min and Max at two times and play | Blocks above Max Y and west of Min X vanish at once in every engine, far terrain included; cut faces show into the ground; no shadows from cut blocks; in BSL terrain, water and shadows follow the box; the keyed box moves smoothly; Fit puts it back to the loaded area |
| 114 | File › Open Structure… on a `.nbt`, a `.schem` and a `.litematic` (with signs, lamps and an armor stand); turn Floor off and Load; drop a `.schem` on Home; save the project and reopen it; with Live reload on, save the structure again from another tool | Each opens framed from the south-east on a grass floor, with its block entities and entities in place; torches light interiors in BSL; the Project panel shows Structure with format and size and hides the area settings and the map switch; Floor off leaves it floating; the Home drop starts an untitled Image project; the reopened project loads the structure with its camera; the saved file reloads on its own |
| 115 | With PolyMC, CurseForge or the Modrinth App installed, open Home's library; Add folder on a MultiMC folder, a CurseForge instance and a Modrinth `profiles` folder; open a world from one of them | Their instances show with the launcher in brackets and the Minecraft version; one never launched is greyed out ("No client jar"); the world opens with that instance's packs |
| 116 | Open a world from a modded instance (Fabric or Forge, with a content mod such as a decoration mod); turn Mods off and Apply; open the chunk map | Modded blocks draw with their textures (not magenta) and modded biomes tint grass; the Loaded box shows Mods with the count and names; Mods off brings back the unknown markers; the map colours modded blocks |
| 117 | Open a 1.16 save and a 1.13 save (made with those game versions) with a 26.x instance; open the chunk map; choose a 1.12 save | Both load with their blocks, biome tints, signs and armor stands, far terrain and map; paths, tall grass and walls draw with today's models; the 1.12 save loads with its blocks (fences, stairs, doors, beds and banners connected and coloured), biomes, signs and paintings; a save from before 1.2 shows "Made before 1.2: not supported" |
| 118 | Open a world with a huge chunk (e.g. thousands of filled chests in one chunk, so the save writes a `c.<x>.<z>.mcc` file); add a resource pack that uses overlays (a recent multi-version pack) | The huge chunk loads with its blocks and shows on the map, not as failed; the log names the pack's applying overlays and the pack's textures for this version show |
| 119 | Shader Pack engine with BSL: Render tab › Options; open a sub-screen, change a slider, a dropdown and a checkbox, go back through the breadcrumb, pick a profile, Reset; save, reopen; put a `BSL_….zip.txt` with a changed option next to the pack and choose the pack in a new project | The panel opens left of the Inspector with BSL's screens, labels and tooltips; each change rebuilds once about half a second after the last edit and the image follows; the row says "n changed"; the profile reads Custom after a manual change; Reset goes back to the defaults; the reopened project has the same values; the new project starts from the `.txt` values |
| 120 | Shader Pack engine with BSL: Options › Lighting, turn on multicoloured block light (if the pack shows it); watch the log | The pack rebuilds; the log lists `shadow: the vertex stage writes image voxelimg` and no wgpu validation error; the image still renders (without coloured light and shadows) |
| 121 | Image project: Inspector › Props › Mob › Sheep; set Wool, Sheared, Baby. Add a Player; give it a diamond sword in Main hand (from the search list), a leather helmet with a Dye colour and iron boots. Switch to the Path Tracer and the Shader Pack engine | The sheep draws in its colour, sheared and small; the sword shows in the right hand after a short reload, the helmet in the dye colour, the boots in iron, in every engine |
| 122 | With the player selected in Props, drag the gizmo's arrows and ring in the viewport (once with Shift), with the position stopwatch on in a Video project; Undo; switch the camera to Fisheye | The prop follows the arrow in 1/16 steps (whole blocks with Shift) and turns with the ring (15° with Shift); a key appears at the playhead; one Undo puts the whole drag back; no gizmo with Fisheye |
| 123 | Video project, Path Tracer, Denoise on: render a slow 3 s camera pan at 16 spp twice into the queue, once with Render › Denoise › Temporal on; play both videos | The Temporal render shimmers visibly less on textured ground and sky; no smearing or trails behind block edges as the camera moves; the checkbox is gone in Image projects |
| 124 | Image project: Save view twice from different places; ⋯ › Update on the first after moving; Rename and Delete one; Undo three times; Save; reopen. Save view in an untitled project, then Save | Each view shows a small picture of the viewport; Update changes picture and camera; Undo brings back the deleted view with its picture, the old name and the old picture; after reopening the pictures are there and `views/` holds only the pictures in use; the untitled project's picture is written on Save |
| 125 | Image project, Path Tracer at 64 spp: Save variant; change sun altitude and fog, Save variant; on a saved view press Render variants; Undo the second variant's Update after changing it; save and reopen | Clicking a variant changes sun, sky and fog only and highlights it; the bar counts "1 / 2", "2 / 2"; the strip gets two renders labelled "View · Variant 1" and "View · Variant 2" with their lighting; Cancel during the first stops both; the variants come back after reopening |
| 126 | Video project at 1280 × 720, 24 fps, ProRes, with an HDR sky map and a fog change: File › Save as Template… "Film" with World off; again with the same name (note shows); Home › New video › Start from › Templates › Film; Create | The dialog switches to Video at 1280 × 720, 24 fps; the new project has the sky map, fog, engine and ProRes output, no world, the default camera and no keys; the template folder appears once in `templates/` |
| 127 | Image project open, another project with an HDR sky, ProRes Video output and 1024 spp: File › Copy Settings From…, pick it; tick only Sun and sky and Render; Copy; Undo; then copy into a Video project with Output ticked | Output is greyed for the Image project; sun, sky (with its image) and samples change, the camera and fog don't; Undo puts the sun and sky back but keeps the samples; the Video project gets the ProRes output |
| 128 | Image project with a loaded world, Path Tracer: Inspector › Camera › Diorama; render; Undo | The camera turns to an isometric view of the whole loaded area, clipped at its edges, on a transparent background (checkerboard); the render's PNG has alpha; one Undo restores camera, clip box and sky |
| 129 | Loaded world: Inspector › Materials › Inspect; click the sky, then stairs; Edit material; Undo; Inspect glass in a new project (default overrides) and Edit material | The sky changes nothing; the card shows `minecraft:…_stairs`, its position, facing/half/shape/waterlogged, the biome and Material None; Edit material adds and opens a `…_stairs` override; Undo removes it; glass shows `group:glass` and opens it without adding |
| 130 | Image project with torches at night, Path Tracer, Passes on: Render › Show › Sun, Sky, Block light, Emission, Image; Pass PNGs On; Render | Each choice redraws at once without losing samples: Sun is black at night but for the moon, Emission shows only the glowing blocks; Image matches the light-group mix; the render's PNG is the image (not the shown pass) and `renders/` gets `NNNN_sun.png`, `_sky`, `_block`, `_emission` beside it |
| 131 | 4K Image project, Path Tracer with Adaptive on: Render; then Merge… four 4K dumps (from `aktis render --dump` with different `--seed-offset`) | The viewport doesn't hitch every 16 passes and the render ends before its spp once the count says 100 %; during the merge the strip shows a spinner and "Merging", the UI keeps moving (no frame over 100 ms), Merge… is greyed, and the merged render appears and is shown when done |
| 132 | Place a sign with Chinese text (e.g. 你好) and a text display with é and ☃ in a world; open it in Aktis, both engines | The characters draw as their glyphs, not the hollow box, at the height of the Latin text; signs with only ASCII look as before |
| 133 | macOS: install `Aktis.app` from the `.dmg` into /Applications and open it once; look at a project folder in Finder; File › Open…, Home › Locate… and Copy Settings › Open…; double-click a project | Finder shows the project as one item with an Aktis document icon ("Aktis Project" in Get Info); each dialog picks the project as a file and opens it; double-clicking opens the project (since M23 task 4, row 137) |
| 134 | Image project: drag the Inspector tab onto the Project pane, split Views to the right edge, close Renders; quit and reopen; Window › Renders; Window › Reset Layout; then a Video project | Tabs stack and split where dropped and every pane still works (Render, Views, the viewport's look-around); the layout comes back after the restart; Renders reopens at the bottom; Reset gives the default; the Video project has its own layout (Timeline at the bottom, transport bar under the panes); the viewport has no close button; Window is greyed on Deliver |
| 135 | Open a saved project, change the sun; Open another project on another world, then New (Image); click the first tab, then the second; Undo in the first; ✕ on a tab without changes, then on one with changes; start a render and try a tab; Open the first project again; quit with a changed back project | Each opens in a new tab after the front one; the first tab shows `•` and its sun change comes back with it (and Undo undoes it); switching to another world reloads it, to the same world doesn't; ✕ closes at once without changes and asks "Save changes?" with them; tabs are greyed during the render; reopening an open project switches to its tab; quit asks about the back project; with 8 open a ninth is refused with a note |
| 136 | Open a 1.12.2 save and an older Anvil save (1.8 or so, made with those game versions) with a 26.x instance, around a village; look at fences, walls, stairs at corners, doors, chests, beds, banners, flower pots, tall flowers, redstone and snowy grass; open the chunk map; set Far radius | Both load without failed chunks; those blocks show connected, shaped and coloured as in the old game (no unknown-block markers apart from mod blocks); biome tints, signs, paintings and item frames show; far terrain and the map show the old chunks (M22 task 8) |
| 137 | macOS, installed `Aktis.app` (row 133): with Aktis closed, double-click a project in Finder; then, with Aktis open on another project, double-click a second one, then the first again; select two projects and Open With › Aktis | The first launch opens the double-clicked project (not the last one, no Home first); the second opens in a new tab; the first again switches to its tab; two at once open two tabs; during a render a note says a render is running (M23 task 4) |
| 138 | Edit › Language › 简体中文 on Home and in an Image and a Video workspace; open a few dialogs (New project, Save as template, Copy settings), the Inspector tabs, Render › Options of a pack with `lang/zh_cn.lang` (e.g. BSL); name a project 城堡; switch back to English | Everything switches at once without a restart, the macOS menu bar too; no hollow boxes anywhere, Chinese headings and numbers line up with Latin text; the pack's options show its Chinese labels (English where it has none); 城堡 shows on Home in both languages; the choice is kept after a restart (M23 task 5) |
| 139 | macOS: look at the menu bar on Home and in a workspace; try every File, Edit and Window item and ⌘N, ⌘O, ⌘S, ⇧⌘S, ⌘Z, ⇧⌘Z, ⌘M, ⌘H, ⌘Q; type in a text field, then ⌘Z, ⌘C, ⌘V, ⌘A there; ⌘Q with unsaved changes and while the queue runs | Aktis, File, Edit, Window in the menu bar and none in the workspace bar; on Home the project items are greyed; each item does what it did in the window; ⌘Z in a text field undoes the typing, not the project, and copy/paste/select-all work there; ⌘Q asks about unsaved changes and the running queue like the close button (M23 task 6) |
| 140 | Shader packs: load Photon v1.4, then Sildur's Vibrant v2.02 High, then Complementary Unbound r5.10.1 on a world with trees, water and a lava pool; render each by day and at night | Each builds without errors and renders the world with its sky, water and shadows; Photon's block sides away from the sun are dark (known, shader-packs.md → Open questions) (M24 task 1) |
| 141 | Shader packs, night near lava, crying obsidian or glowstone: Complementary Unbound or Reimagined with Colored Lighting 256, then BSL with Multicolored Blocklight; compare with the option off | With the option the light takes the block's colour (purple by crying obsidian, orange by lava) and no program reports an error (M24 task 3) |
| 142 | Load a world. Camera tab: Isometric NE, then fly with W/A/S/D, scroll over different spots, right-drag, middle-drag; press 5, then 1–4; turn far away and press F (also with a perspective camera); then choose Fisheye, 360°, Panoramic and VR both with the preview, the path tracer and a shader pack | Orthographic: W/A/S/D slide over the map without cutting into it, scroll zooms towards the cursor, right-drag orbits round the middle and the build stays in view, middle-drag drags the map, the compass points north; 5 shows the map from above with north up, 1–4 the corners; F brings the loaded area back in view; each key is one undo step. Wide projections: the preview shows them like the path tracer (no seams at the cube edges), also while flying with the path tracer; with a shader pack the Camera tab says it shows them as perspective |
| 143 | App updates (needs the signing key and two signed releases, ADR 0057): install the older one (`.dmg` / installer / portable `.zip`), start it, answer Check; Edit › Updates › Check Now; when Home shows Restart to update, click it | "Downloading…" then "Aktis <new>" with Restart; after Restart the new version starts (About, or the log's `starting Aktis`), settings and recents are kept, `.aktis-update/` is gone on the next start; with Check automatically off and Don't check, nothing is fetched (log) |

Record the result (platform, GPU, any failures) in the PR or the milestone's roadmap entry.
