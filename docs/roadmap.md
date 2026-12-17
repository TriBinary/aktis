# Roadmap

Status: `Planned` · `In progress` · `Done`. Update this file whenever a milestone task starts or
finishes.

| # | Milestone | Scope | Status |
|---|---|---|---|
| M0 | Scaffold | Workspace, crate skeletons, docs system, CI and release workflows | Done |
| M1 | Viewer | Load vanilla jar + small world; rasterized fly-through preview in the app | Done |
| M2 | Path tracer | Progressive compute-shader path tracing; sun and sky; PNG export | Done |
| M3 | PBR & packs | Resource-pack stacking UI; LabPBR normal/specular maps in the path tracer | Done |
| M4 | Polish | Denoising (OIDN), water, fog, emissive blocks, block light, entities | Done |
| M5 | Shader packs MVP | Parse pack, GLSL → SPIR-V → native, gbuffers/composite/final; BSL renders | Done |
| M6 | Shader-pack compatibility | Shadow pass, custom textures, more built-in inputs; Complementary renders | Done |
| M7 | Animation | Keyframe timeline, camera paths, playback, PNG sequences, video via the user's ffmpeg, render queue | Done |
| M8 | Big worlds | Memory budget, one geometry copy per engine, far terrain (LOD) in every engine, re-centring the detail area | Done |
| M9 | Projects & workspaces | Home screen of recent projects, Image and Video projects with their own workspaces, canvas size, project folders | Done |
| M10 | Biomes & world look | Biome colours with blending, unknown blocks, camera to player, open-world warning and live reload | Done |
| M11 | Camera & lens | Depth of field, aperture shapes, lens shift, orthographic/fisheye/360°/VR projections, motion blur | Done |
| M12 | Sky & atmosphere | Nishita sky, HDRI skymaps, gradient skies, transparent background, clouds, layered fog, moon and stars | Done |
| M13 | Water | Waves, water plane, clarity and colour, murky water, preview water | Done |
| M14 | Materials & lighting | Per-block material overrides, glass refraction, subsurface scattering, light grid, sampling modes | Done |
| M15 | Output & render workflow | Float/16-bit/JPEG export, tonemappers, render passes, light groups, render dumps, adaptive sampling, headless CLI | Done |
| M16 | Block entities | Signs with text, banners, heads, chests, beds, lecterns, pots, beacon beams and more | Done |
| M17 | Entities & players | Armor stands, players with skins, pose editor, placeable props, common mobs | Done |
| M18 | Selection & imports | 2D chunk map, free-shape selections, clip box, structure files, more launchers and older worlds | Done |
| M19 | Shader-pack compatibility II | Pack options UI, compute passes, more custom textures, `dh_shadow`, cloud/weather/entity programs, moon phase sprite | Done |
| M20 | Animation II | Graph editor, animated block textures, animating engine settings, props II | Done |
| M21 | Projects II | Image variants, view pictures, templates, copy settings, dockable panels, several open projects | Done |
| M22 | Big worlds II | Overlap-keeping re-centring, chunk streaming, cave culling, far overhangs, pre-1.13 saves | Done |
| M23 | Platforms & signing | Windows smoke tests M3–M24, signed and notarized builds, Finder opening projects, Chinese UI, native macOS menu bar | In progress |
| M24 | Shader-pack compatibility III | Photon, Sildur's Vibrant and Complementary Unbound, Iris feature flags, image writes from vertex stages | Done |
| M25 | Shader-pack compatibility IV | Photon's side lighting and coloured lights, storage buffers, vertex-stage atomics and entity voxels | Planned |

## Releases

| Version | Date | Contents | State |
|---|---|---|---|
| 0.1.0 | 2026-12-01 | M1–M8 (first release) | Beta: smoke-tested on macOS; Windows built and tested in CI, smoke test open |
| 0.1.1 | 2026-12-02 | M9 (projects & workspaces), emoji fonts fix | Beta: smoke-tested on macOS; Windows built and tested in CI, smoke test open |
| 0.2.0 | 2026-12-10 | M10–M22, M24; Chinese UI, macOS menu bar and Finder opening (M23 in part) | Beta: smoke-tested on macOS; Windows built and tested in CI, smoke test open |
| 0.2.1 | 2026-12-17 | App updates (M23 in part), preview samples and Render button, map controls for orthographic views, wide projections in preview | Beta: smoke-tested on macOS; Windows built and tested in CI, smoke test open |

What's planned next is under "Planned milestones (M23, M25)" at the end of this file.

## M0: Scaffold (done)

- [x] Cargo workspace with seven crates and workspace-level dependency versions
- [x] Engine trait (`aktis-render::RenderEngine`) with stub engines
- [x] Scene data with TOML round-trip
- [x] egui app shell opening a window
- [x] Documentation system and `CLAUDE.md`
- [x] CI (fmt, clippy, test, docs check) on macOS and Windows; tag-based release workflow

## M1: Viewer (done)

Goal: point Aktis at a Minecraft install (vanilla launcher or Prism Launcher) and a small
world, and fly around a rasterized preview of it in the app window. Target version:
**Minecraft 26.3** (1.18+ chunk format); older versions come later.

- [x] 1. **Install discovery** (assets): vanilla and Prism Launcher folders, chosen folder;
      list versions/instances with a client jar, their saves and resource packs.
- [x] 2. **Asset file reading** (assets): files from the client jar and packs (zip or folder);
      top-of-stack lookup.
- [x] 3. **Blockstates** (assets): `variants` + `multipart`; model choice from properties;
      position-seeded weighted variants.
- [x] 4. **Block models** (assets): parents, texture variables, elements → baked quads
      (rotations, `uvlock`, face rotation, `tintindex`, `cullface`).
- [x] 5. **Textures** (assets): load referenced textures (first `.mcmeta` frame), CPU texture
      array with mips and a texture → layer map.
- [x] 6. **World reading** (world): list saves, read region files, decode section palettes
      into a block grid for a selection with interned block states.
- [x] 7. **CPU meshing** (render): per-section vertex/index data, culling against full opaque
      neighbours, opaque/cutout/translucent split.
- [x] 8. **GPU preview renderer** (render): `preview` module, WGSL pipeline, texture array,
      depth, camera uniform, offscreen target; `RenderEngine` gains resize/output texture
      (ADR 0006).
- [x] 9. **Viewport + fly camera** (app): offscreen texture in the central panel;
      WASD/Space/Shift, right-drag look, scroll speed; FPS readout.
- [x] 10. **Project panel + loading** (app): pick install/version and world, centre + chunk
      radius selection, background loading with progress, persisted choices.
- [x] 11. **Polish + close M1**: simple water/lava, docs pass, Windows (DX12) smoke test.
      Also fixed: invisible default-state blocks, hidden grass overlays, viewport colours and
      the cursor during mouse look. The maintainer checked the app on macOS (Metal) and closed
      M1. The smoke test (including Windows) was marked done by the maintainer on 2026-11-28.

Out of scope for M1: biome-correct tints (fixed plains tint instead), block entities,
shadows, AO, translucency sorting, map-based selection.

## M2: Path tracer (done)

Goal: render a sunlit, path-traced image of the loaded world, refining live in the viewport,
and save it as PNG. Geometry is checked against the M1 preview.

Decisions (maintainer, 2026-11-27): trace the mesher's quads in a cell grid (ADR 0007, task 2);
grid build lives in `aktis-pt`; the viewport shows the preview while the camera moves and the
path tracer resumes when it stops (less GPU load); sun with shadow rays + sky as a light,
emissive blocks glow only when hit (block light is M4); Preetham sky; diffuse materials, cutout
alpha test, tinted pass-through for translucent blocks (no refraction); linear f32
storage-buffer accumulation → exposure + ACES fit → 8-bit sRGB (ADR 0008, task 4); export at
viewport size; stop at the target spp (default 256) with Continue; new scene fields
`camera.exposure`, `sun.angular_diameter`, `sky.turbidity`; no headless command-line render;
the unused `aktis-world → aktis-assets` dependency is kept for later use.

- [x] 0. **M1 cleanup** (docs): fix stale CHANGELOG/crates.md entries and the accumulation
      format mismatch between the path-tracer and render-core docs.
- [x] 1. **Progressive-engine plumbing** (render, app): `RenderEngine::reset()` and
      `progress()`; shared camera module (view/projection from `Scene`) used by both
      engines; the viewport keeps rendering while an engine wants samples, shows the preview
      while the camera moves, resets on scene/size/world change. *Verify:* unit tests for the
      redraw/reset/preview-while-moving logic; camera matches the preview's matrices;
      `preview_gpu` unchanged.
- [x] 2. **Acceleration structure** (pt, CPU): `WorldMesh` quads → brick/cell grid + quad
      buffer; CPU reference traversal (hit quad, distance, UV); ADR 0007. *Verify:* unit tests
      on handmade fixtures (cube, slab, rotated element, coplanar overlay tie-break, rays
      along grid edges and from outside the selection); opt-in real-world memory stats.
- [x] 3. **GPU upload + primary rays** (pt, app): WGSL compute traversal, "Albedo" debug view
      (texture × tint, alpha test, preview face shading); Path Tracer selectable in the app.
      *Verify:* GPU test renders the red cube in both engines and compares pixels; opt-in
      `pt_real.rs` saves PT and preview PNGs and reports the differing-pixel share; A/B in the
      app.
- [x] 4. **Integrator** (pt): sun shadow rays, cosine-weighted diffuse bounces, Russian
      roulette, f32 accumulation, exposure + tonemap display pass (constant sky for now);
      ADR 0008. *Verify:* GPU tests: white plane under a uniform sky converges to the expected
      value; a cube's shadow lands where the sun predicts; accumulation resets on camera move.
- [x] 5. **Sky** (pt, scene): Preetham sky, sun disk with angular size, sun colour by
      altitude; scene fields. *Verify:* CPU tests of the sky function (zenith/horizon, sun
      below horizon → dark); TOML round trip, old files still load.
- [x] 6. **Materials** (pt): cutout alpha on every ray, tinted pass-through for translucent
      blocks, emissive blocks glow when hit. *Verify:* GPU tests: sunlight through glass is
      tinted; cutout holes let light through.
- [x] 7. **PNG export** (render, app): `export::write_png`, tonemapped readback, "Save PNG…",
      stop at target spp. *Verify:* PNG round-trip unit test; by hand.
- [x] 8. **Path-tracer settings UI** (app): target spp, bounces, exposure, debug view;
      spp/time progress; pause, continue, restart. *Verify:* unit tests for settings; by hand.
- [x] 9. **Performance + close M2**: ms/spp at radius 8, 1280×720; bounded work per dispatch
      (Windows TDR); path-tracer checks in the smoke test; docs pass. *Verify:* numbers in
      `path-tracer.md`; smoke test on macOS (and Windows if possible).

Task 9 results: generated radius-8 world (1.22 M quads), M5 Max, 1280×720: 7.4 ms/spp with 5
bounces, 1.5 ms per albedo pass, 82 MiB quad grid (details in `subsystems/path-tracer.md`).
The maintainer closed M2 on 2026-11-27 without the manual smoke test. Both leftovers were
done in M3 (2026-11-28): real-world `pt_real.rs` timings (`subsystems/path-tracer.md`) and
smoke-test rows 10–17 on macOS (passed). The M2 smoke test (including Windows) was marked
done by the maintainer on 2026-11-28.

Out of scope for M2: LabPBR maps (M3), denoising, refraction, block light and fog (M4),
headless rendering, fixed export resolution, 16-bit PNG/EXR.

## M3: PBR & packs (done)

Goal: stack resource packs in the UI; LabPBR packs change how materials react to light in the
path tracer. Tested by hand with one free LabPBR pack the maintainer names (never added to the
repository).

Decisions (maintainer, 2026-11-27, all defaults): packs come from the instance's
`resourcepacks/` plus "Add pack…" (any zip or folder); the stack is saved per instance; Apply
rebuilds assets and meshes from the loaded block grid without re-reading chunks; one texture
array per map with a layer-size cap (default 128 px, 16–512, warning above 256); textures
without `_s`/`_n` stay plain diffuse (F0 0, flat normal); LabPBR 1.3 scope = normal,
smoothness, F0/metals, emission (porosity, SSS, height/POM and the `_n` AO channel are left
out); conductors use full complex Fresnel with the spec's n/k values, dielectrics Schlick;
translucent blocks keep the M2 pass-through (specular only on the surface branch); the preview
uses pack textures but ignores PBR maps; emission = max(vertex level / 15, map) ×
`EMISSION_RADIANCE`; animated PBR maps use the first frame; normal maps follow the LabPBR spec
with no setting; a PBR on/off toggle in the path-tracer panel (no reload); pack format
mismatches only warn.

- [x] 0. **M2 leftovers** (docs): real-world `pt_real` timings in `path-tracer.md`.
      *Done* (task 11) with the Prism 26.3 instance's jar and test save: radius 8, 1.38 M
      quads, 1.70 / 6.75 / 6.97 ms/spp at 0 / 2 / 5 bounces, 1280×720, M5 Max.
- [x] 1. **Pack stack in loading** (assets, app): `AssetStack::open(jar, packs)` stacks packs
      on the jar (a pack that can't be opened is left out with a warning); pack formats from
      `pack.mcmeta` are compared with the jar's `version.json` (warning only); the loader takes
      a pack list; `--pack` on the command line; the "Loaded" box shows packs and warnings.
      *Verify:* unit tests: format parsing (all `pack.mcmeta` and `version.json` forms),
      generated zip/folder packs override a texture, model and blockstate in order, warnings
      for missing/old/meta-less packs; real 26.3 jar reports format 97.1.
- [x] 2. **Resource Packs UI** (app): Enabled/Available lists, enable/disable, move up/down,
      "Add pack…" (zip or folder), Rescan, Apply (a full reload for now, keeping the camera);
      saved per instance; `PackMeta::read`. *Verify:* unit tests for the pack list (order,
      moves, available merge, added packs, saved form, missing packs) and the load request's
      pack order; the app starts and reopens its world; the panel itself still needs a look
      by hand (computer use can't drive an unbundled binary).
- [x] 3. **Fast re-apply** (app): Apply rebuilds assets, meshes and the quad grid from the
      block grid kept with the world on screen (`loader::Reuse`); the log prints per-stage
      times. *Verify:* unit tests: rebuilding reused blocks with a pack equals meshing them
      from scratch, switching back gives the first mesh, the save isn't opened; opt-in
      `real_world_reuse_timing`: on the 26.3 test world a full load takes 0.15 s at radius 8
      (1.38 M quads) and 0.51 s at radius 16 (4.35 M), a rebuild 0.11 s and 0.38 s (warm disk
      cache), with identical meshes.
- [x] 4. **High-res textures** (assets, render, app): layer-size cap (`build_capped`, default
      128 px, 16–512) in the Resource Packs section, part of the load request (Apply rebuilds);
      larger textures halved with the mip filter; memory estimate and Loaded-box texture stats;
      ADR 0009. *Verify:* tests: a 512 px texture under a 128 px cap → 128 px layer equal to
      its uncapped mip 2 (colour, alpha, averaged stripes), small textures still nearest,
      alpha kind from the original; cap clamping and the memory formula; default/clamped
      setting in the load request and old saved settings.
- [x] 5. **LabPBR map loading** (assets): `_n` and `_s` arrays aligned with the albedo layers
      (built only when a pack has maps), linear, defaults for missing maps, renormalized
      normal mips and code-preserving specular mips, the albedo's animation frame; decoders
      (`decode_normal`, `decode_specular`, `Metal`) checked against the v1.3 spec. *Verify:*
      generated PNG tests: decoding (DirectX normals, every `_s` range, metals 230–237 and
      238–255, emission 255), defaults, map resolution ≠ albedo, animation frames, normal and
      specular mips, broken maps; real 26.3 jar unchanged (no PBR arrays, 26 MiB).
- [x] 6. **GPU material plumbing** (render, pt, app): `textures::upload_pbr`, the two arrays
      bound in the path tracer (1×1 defaults without maps); debug views "Normal map" and
      "Specular map" showing the stored texels. *Verify:* naga validation; GPU test (Metal):
      handmade maps appear byte for byte, unmapped blocks and map-less worlds show the
      defaults; saved view round trip.
- [x] 7. **Normal mapping** (pt): per-quad tangent frame from UV edges (`aktis_pt::shading`,
      mirrored in WGSL); shading normal from `_n` for the sun term and bounces; geometric
      normal for offsets, light from below and bounces into the surface; normals facing away
      from the viewer pulled back. *Verify:* CPU tests (plain, rotated, mirrored, partial and
      degenerate UVs; DirectX axes; back faces; facing-away fix); meshed top/north/east faces
      have frames along their texture axes; GPU test (Metal): a 45° tilt towards the sun
      equals the flat floor at +0.5 EV for both map axes, a tilt away gets no sunlight, a flat
      map changes nothing. Benchmark without maps unchanged (7.6 ms/spp, 5 bounces).
- [x] 8. **Specular BRDF** (pt): `aktis_pt::brdf` (mirrored in WGSL): GGX + height-correlated
      Smith + Fresnel (Schlick for dielectrics and albedo metals, exact conductor Fresnel for
      the spec's metals 230–237, 238–255 = albedo as F0), Fresnel-weighted Lambert diffuse,
      VNDF lobe sampling, power-heuristic MIS for the sun; no-maps path unchanged; ADR 0010.
      *Verify:* CPU tests: default texel = exact Lambert, texel mapping, conductor Fresnel
      (F0 = spec, white at grazing), reciprocity, white-furnace energy ≤ 1 for 29 materials
      (Monte Carlo in place of a GPU furnace), pdf matches the samples, mirror direction, MIS
      weights; GPU (Metal): a smooth albedo-metal floor mirrors the zenith sky × F0 (±1),
      smooth gold shows the sun at disk radiance × conductor F(45°) × albedo ([205, 186, 119]
      vs [206, 187, 120]; double counting would be ~30 levels higher). No-maps benchmark
      unchanged (7.65 ms/spp, 5 bounces).
- [x] 9. **Emission maps** (pt): `_s` alpha → emission, combined with the vertex light level.
      *Verify:* GPU test: glow only where the map says. *Done:* emission = max(level / 15,
      map) × `EMISSION_RADIANCE` in the PBR path (`aktis_pt::color::emission` mirrors it);
      CPU test of the rule; GPU (Metal): a half-emissive map (alpha 127) glows at exactly
      albedo × 0.5 × 4 on its half ([232, 232, 232]) and stays black on the other; a level-15
      block with that map glows at full level on both halves.
- [x] 10. **PBR controls** (app): PBR on/off (no reload), debug views. *Verify:* settings tests;
      by hand. *Done:* `PathTracerSettings::pbr` and a "PBR materials" checkbox (disabled
      without maps, saved; the map debug views came in task 6). Settings tests (round trip,
      old files default to on, hover text); GPU (Metal): with PBR off a mapped world's image
      is byte-identical to the same world without maps, switching back restores the PBR
      image, no re-upload. By hand: smoke-test row 18, run with the real pack in task 11.
- [x] 11. **Real pack + close M3**: test with the maintainer's pack; memory and ms/spp numbers;
      new smoke-test rows; docs pass. *Verify:* numbers in docs; smoke test on macOS.
      *Done:* pack Roundista 128x R32 (LabPBR, 128 px; formats 15–999, no warning).
      `model_real`: 10 172 of 10 173 models bake; the one failure is a stray pack-only
      blockstate (`sculk_sensor_bottom`, not a game block), now reported instead of failing.
      Maps for 762 of 1 265 textures; 316.5 MiB at 128 px. `pt_real` (radius 8, 1280×720,
      M5 Max): 7.39 ms/spp at 5 bounces with PBR, 7.19 with PBR off, 6.97 vanilla; numbers in
      `path-tracer.md` → Performance. Images: emission on the ruined portal's netherrack,
      highlights on obsidian, relief on sand; the specular view shows SSS leaves, rough sand,
      water without maps. Smoke test on macOS (rows 10–18 of `testing.md`, with the pack
      enabled): passed (maintainer, 2026-11-28, Apple M5 Max, Metal). Row 18 has not been
      run on Windows yet.

M3 closed on 2026-11-28. Open for later: a Windows (DX12/Vulkan) run of smoke-test row 18
(PBR); rough metals are slightly dark (single scattering only); porosity, SSS, height/POM and the
`_n` AO channel are unused (see `subsystems/path-tracer.md` → Materials and Open questions).

## M4: Polish (done)

Goal: clean (denoised) path-traced images with real water, fog, glowing blocks that light
their surroundings, and entities. Tested with the 26.3 Prism saves Test (lit areas, lava,
water, 2 paintings) and Test2, and the Roundista pack; neither save has item frames or
displays (those are checked with handmade fixtures and added entities only).

Decisions (maintainer, 2026-11-28, all defaults): OIDN behind a Cargo feature `denoise` on
`aktis-pt` (the `oidn` crate, linked dynamically, off for a plain `cargo build`; developers
set `OIDN_DIR`); the release workflow bundles a pinned official OIDN build (CPU device, plus
Metal on macOS) next to `aktis`; without the feature the Denoise UI is hidden; ADR 0011.
Denoise automatically when the target spp is reached, on "Denoise now", and always before
export; never per frame; CPU device only in M4. Block-light blocks glow over their whole
model (LabPBR emission still overrides per texel); emissive quads are sampled from one
global power-weighted list with MIS (ADR 0012). Glass keeps the M2 pass-through; only water
refracts; flat water surface (no waves); water and fog are media (ADR 0013). Fog: exponential
height fog (`density`, `height_falloff`, `base_height`, `color`, `anisotropy` 0.6), old files
load with fog off. Entities: data-driven ones only (paintings, item frames, block and item
displays); mobs, armor stands, players and block entities wait for a later milestone and
their own ADR (their geometry is in game code, rule 5).

- [x] 0. **M3 leftovers** (docs, chore): stale "maps don't change the path view" sentence in
      `path-tracer.md`; the `oidn` comment in `Cargo.toml` points at an empty doc; the
      unused `[fog] density` field isn't marked as such; Cargo's unused
      `workspace.package.homepage` warning. *Verify:* docs read correctly; no unused-field
      warning from Cargo. *Done:* the field was removed (it duplicated `repository`). Cargo
      still warns about the unused `oidn` and `shaderc` workspace dependencies (planned for
      task 2 and M5) and the kept `aktis-world → aktis-assets` dependency.
- [x] 1. **Denoise buffers** (pt): first-hit albedo and normal accumulated in two f32 buffers
      (OIDN conventions for glass and mirrors); "Albedo AOV" / "Normal AOV" debug views.
      *Verify:* GPU tests: a flat plane gives exactly its albedo and normal; buffers reset
      with the image; naga validation. *Done:* one feature buffer (two `vec4<f32>` per pixel,
      binding 12) so the shader stays at 6 storage buffers of the 8 every device allows;
      `PathTracer::read_features` reads the means back (`readback::read_buffer`). GPU tests
      (Metal): grey floor exact albedo and normal, sky albedo 1 / normal 0, reset, iron =
      conductor F0, blue glass roof matches the pass-through probabilities (0.876 vs 0.877),
      AOV views identical to the path view's features. Benchmark (5 bounces, overview):
      7.87 ms/spp (7.65 in M3).
- [x] 2. **OIDN packaging** (build, ci, deps): feature `denoise`, `OIDN_DIR`, CI and release
      bundling; ADR 0011; getting-started, CI/release and dependency docs. *Verify:* CI builds
      on macOS and Windows with and without the feature; release dry run bundles the library.
      *Done:* `oidn` 2.5 behind `denoise` (aktis-pt, forwarded by aktis-app);
      `scripts/fetch-oidn.sh` (OIDN 2.5.1, SHA-256 checked) and `scripts/bundle-oidn.sh`;
      macOS rpaths in build scripts; `aktis_pt::denoise::{AVAILABLE, probe}`, logged at
      start-up; CI job `denoise`; release builds with the feature, bundles the runtime and
      has a manual dry run. Checked here (macOS): clippy and 229 tests with and without the
      feature; release builds for arm64 and x86_64 (cross) bundled into folders (61 MB, 53 MB
      packed) start and log the denoiser from the bundle (x86_64 under Rosetta). Not checked
      here: Windows and the GitHub workflows themselves (first CI run and a dry run on the
      fork).
- [x] 3. **Denoiser** (pt): read back colour/albedo/normal, OIDN (HDR, clean aux) on a worker
      thread, upload, tonemap. *Verify:* test on a generated noisy image (skipped without
      OIDN): error against a 4096 spp reference drops clearly; denoise time at 1280×720.
      *Done:* `denoise_input` / `denoise` / `Denoiser` worker / `show_denoised` /
      `show_raw`, stamps against stale results, display pass `display.wgsl`. Changed from
      the plan: the aux images go in as accumulated, `cleanAux` off and no prefiltering
      (the `oidn` crate can't prefilter and its `clean_aux` is misnamed; maintainer,
      2026-11-28). Metal: 4 spp RMSE 0.0223 → 0.0071 against 4096 spp (≈ raw 40 spp);
      1280×720: readback 6.5 ms, OIDN 146 ms (CPU), display 3–4 ms.
- [x] 4. **Denoise UI** (app): on/off, auto on finish, "Denoise now", raw/denoised switch,
      Save PNG uses the denoised image. *Verify:* settings tests; by hand. *Done:*
      `denoising` module (settings saved as `denoise`, worker, status line); "Denoise now"
      only when finished or paused; Save PNG denoises first when "Denoised" is selected;
      smoke-test row 19. Unit tests for settings, the auto rule and file names. Run here
      (macOS, release build with the feature, the 26.3 test world): auto denoise fired at
      256 spp, 1130×1600 in 345 ms. The panel itself still needs a look by hand (row 19).
- [x] 5. **Block light table** (render): emission for blocks lit by block state (glowstone,
      torches, lanterns, sea lanterns, lit furnaces/lamps, candles…), our own table from
      public light levels. *Verify:* unit tests (state → level, `lit=false` → 0, candle
      count); mesh tests. *Done:* `mesh::light_level` (~60 blocks; table in
      `render-core.md`), stored per state in `MeshAssets`, quads emit
      `max(element light_emission, level)`. Unit tests for every rule; mesh test with
      glowstone, a lit/unlit furnace over a dimmer model element, and model-only emission.
      Left out as unsure: vaults, trial spawners, creaking hearts. Not yet looked at in a
      real world (smoke test in task 13).
- [x] 6. **Emissive light sampling** (pt): emissive-quad list, power-weighted pick, shadow
      rays, MIS with BRDF hits; ADR 0012. *Verify:* CPU tests of sampler and pdf; GPU test: a
      glowstone lighting a floor matches the hit-only result within noise, with less noise.
      *Done:* `aktis_pt::lights` (alias table), binding 13, NEE + power-heuristic MIS for
      Lambert and GGX, full weight at the last vertex, translucent emitters × alpha. GPU
      (Metal), floor 5 blocks from the light: means within 1–3 % of hit-only, RMSE at 16
      spp 12× (Lambert), 9× (GGX), 3× (translucent) lower; analytic check at the centre
      within 0.6 %. Real saves: 10 753 / 7 421 lights, +32–34 % ms/spp at 5 bounces.
- [x] 7. **Water surface shape** (render): corner heights from neighbour levels, falling
      water, no faces between touching water. *Verify:* mesh tests on handmade layouts.
      *Done:* corner heights for water and lava (`fluid::corner_height`), sloped tops and
      trapezoid sides, still texture (maintainer, 2026-11-28); falling columns and culling
      between touching fluid were already there. Non-parallelogram quads become two
      triangles in the path tracer, split like the preview (`TRIANGLE_BIT`, CPU + WGSL,
      light sampling; ADR 0007 addendum). Mesh and accel tests; GPU: sloped water albedo
      view vs preview 0.07 % of pixels differ. Test save: 12 382 split quads, timings and
      preview match unchanged.
- [x] 8. **Water material** (pt): smooth dielectric (IOR 1.33), Fresnel reflection and
      refraction, Beer–Lambert absorption, medium tracking; shadow rays pass the surface
      unbent (Fresnel × absorption); ADR 0013. *Verify:* CPU tests (Fresnel, absorption); GPU
      tests: absorbed colour through flat water, grazing reflection. *Done:* `aktis_pt::water`
      (CPU mirror), water quads by texture layer, σ from the tint (8 blocks), camera medium
      by an upward ray, double-counting rules after refraction/reflection. GPU (Metal): floor
      under 2 blocks, grazing reflection and an underwater camera match closed forms within
      0.1–0.7 %. Test save: shallows clear, deep water blue; 11.30 ms/spp at 5 bounces
      (+15 %).
- [x] 9. **Fog** (scene, pt, render, app): exponential height fog, HG phase, sun shadow rays
      in the medium (light shafts); simple preview fog; Fog panel. *Verify:* TOML round trip,
      old files load; CPU tests of optical depth and sampling against numeric integration;
      GPU test: transmittance through a known slab. *Done:* scene fields (defaults: off,
      falloff 0.1, base y 63, white, g 0.6); shared `aktis_render::fog`; free-flight
      sampling, phase-function light samples and bounces, fog in shadow rays; preview fade;
      Fog panel. GPU (Metal): black slab within 0.4 %, sunlit single scattering within
      0.1 %, preview fade within 0.01. Test save with density 0.03: 34.5 ms/spp at 5
      bounces (3× without fog). ADR 0013 addendum.
- [x] 10. **Entity reading** (world): `entities/r.x.z.mca` for the selection (id, position,
      rotation, per-type fields). *Verify:* tests with handmade NBT/region fixtures.
      *Done:* `World::load_entities` / `entity_dir`, `Entity` + `EntityKind` (painting, item
      frame, block display, item display), both NBT spellings, riders, `EntityStats`; uses
      `aktis_assets::Direction` (the kept `aktis-world → aktis-assets` dependency is now
      used). Unit and fixture-world tests; real Test save: 2 paintings read correctly.
- [x] 11. **Item models** (assets): `items/*.json` definitions and `item/generated`
      (extruded sprites). *Verify:* tests on handmade item models and PNGs. *Done:*
      `ItemDefinition` (all node types, neutral branches: `condition` → false,
      `display_context` cases, value 0 for ranges, special renderers listed and skipped;
      maintainer, 2026-11-28), `ItemTint` (sources' defaults, grass), `DisplayTransforms`
      / `ItemTransform::matrix`, `ModelBaker::bake_item` with extruded sprites (1/16 thick,
      merged side runs, layers offset). Unit tests on handmade JSON and PNGs; 26.3 jar: all
      1 658 items bake (37 212 quads, 33 ms), 62 special renderers draw nothing.
- [x] 12. **Data-driven entities** (render): paintings (variants from the jar's data
      registry), item frames and glow item frames with their item, block and item displays
      (transforms), meshed into `WorldMesh`. *Verify:* mesh tests; GPU test: a rotated block
      display matches the same block placed by hand. *Done:* `mesh_entities` /
      `MeshAssets::build_with_entities` / `EntityMeshStats`, `aktis_assets::PaintingVariant`;
      the loader reads entities with the blocks (kept for Apply). Glow frames not emissive,
      billboards drawn fixed, maps as the map item, block displays emit like blocks
      (maintainer, 2026-11-28). 6 mesh tests; GPU (Metal): a block display turned 90°
      matches the placed `y: 90` block pixel for pixel. Test save: 2 paintings, 42 quads;
      checked by eye with added frames and displays.
- [x] 13. **Close M4**: real-world numbers (ms/spp with lights, fog, water; denoise time;
      memory), new smoke-test rows, docs pass. *Verify:* numbers in docs; smoke test on macOS
      (Windows if possible). *Done:* `pt_real.rs` meshes entities, takes
      `AKTIS_TEST_CAMERA` and times denoising (feature `denoise`). Numbers (radius 8,
      1280×720, M5 Max): Test 11.3 ms/spp at 5 bounces (13 093 lights, 95.0 MiB), Test2 13.8
      (8 637, 91.8 MiB), with Roundista 11.8 (137.2 MiB), fog 0.03 34.5; denoise 64 spp:
      readback 6–10 ms + OIDN ≈ 170 ms; table in `path-tracer.md` → Performance. Smoke-test
      rows 20–23 (glowing blocks, water, fog, entities). Docs pass: README status and
      features (said M0), crate statuses, stale "not drawn yet" notes. Entity placement
      against the game stays an open question (no save with frames or displays; maintainer,
      2026-11-28). Smoke test on macOS (rows 1–23 of `testing.md`, denoise build): passed
      (maintainer, 2026-11-28, Metal). Not run on Windows.

M4 closed on 2026-11-28. Open for later: a Windows (DX12/Vulkan) smoke test of rows 18–23
(and row 19's denoiser bundle); entity placement details against the game (framed item
depth and rotation, item display turn, display rotation order) once a save has item frames
and displays; map pictures, item components, special item renderers, billboards facing the
camera; caustics, a light grid for many lights, cheaper fog (see the Open questions of
`subsystems/path-tracer.md`, `render-core.md` and `assets.md`).

## M5: Shader packs MVP (done)

Goal: BSL renders a recognizable image of the scene through the shader-pack engine. Tested
with the current BSL release (version recorded in the compatibility table of
`subsystems/shader-packs.md`), placed by the maintainer in the 26.3 Prism instance's
`shaderpacks/`; BSL's licence forbids redistribution, so it is never committed and CI only
sees handmade test packs.

Decisions (maintainer, 2026-11-28, all defaults): the spike compiles `gbuffers_terrain`
(vertex + fragment) end to end and also records how far every `world0` program gets; the
census stays as a test gated by `AKTIS_TEST_SHADERPACK`. Patcher approach (tokens vs. a GLSL
syntax tree) decided after the spike (ADR 0014; leaning tokens). The engine builds its own
2D atlas and vertex buffers from `WorldMesh`, plus a block-state index per quad (ADR 0015).
Lightmap from the save's `SkyLight`/`BlockLight` (missing: sky 15, block 0). No shadow pass
(M6): a "nothing shadowed" shadow map is bound. Programs: terrain and water (entities drawn
as terrain), skybasic and skytextured; clouds, weather, hand, particles skipped.
`sunPosition` from Aktis's sun direction, `worldTime`/`sunAngle` from its elevation, no
rain, moon phase 0 (possibly ADR 0016). Pack defaults only, no options UI; the pack path is
an app setting, not part of the scene file. 16 warm-up frames, fixed `frameTimeCounter`,
counting `frameCounter`. MSL checked on Metal here; HLSL through the census and handmade
packs in CI; Windows smoke test stays open as in M4. glslang built from source (ADR 0004),
cached in CI.

Tasks 2–11 were re-planned from the spike's results (2026-11-28; the old "reflection and
bindings" task is folded into the patcher, so the list is one shorter).

- [x] 0. **M4 leftovers** (docs): M4 still "In progress" in the milestone table; `naga`
      listed as used by `sp`; stale water open question in `render-core.md`;
      `shader-packs.md` status. *Verify:* docs read correctly.
- [x] 1. **Spike** (sp, deps): `shaderc` and the naga `spv-in`/`msl-out`/`hlsl-out`
      features; `pack_census.rs` (gated by `AKTIS_TEST_SHADERPACK`): `gbuffers_terrain`
      through includes/defines → glslang → naga parse → validate → MSL and HLSL, and how
      far every `world0` program gets. *Verify:* census table with the first error per
      stage, written up in `shader-packs.md` → "Spike results". *Done:* BSL v10.1.8: raw
      source reaches nothing (glslang has no legacy/compatibility path to SPIR-V); after
      glslang's preprocessor plus a crude 12-rule identifier patch, 59 of 63 stages reach
      MSL and HLSL (~150 ms for the pack); the 4 others need Distant Horizons, an
      off-by-default option or Iris's `MC_RENDER_STAGE_*` macros. `gbuffers_terrain`
      builds a Metal render pipeline under wgpu's default limits (287 ms). Key findings:
      naga needs textures and samplers split (also as function parameters); one layout per
      program; shadow compares need a workaround. `shaderc` (`build-from-source`), naga and
      wgpu `naga-ir` are dev-dependencies of `aktis-sp` until task 3. Complementary r5.10
      for reference: 55 of 73.
- [x] 2. **Pack loading** (sp): zip or folder, `shaders/` and `world0/`, program list with
      fallbacks, `#include` resolution, a `shaders.properties` subset (program enables,
      blend, buffer formats via `const`), option defaults (`#define` / `const` in the raw
      source), the macros Iris defines (`MC_*`, `MC_RENDER_STAGE_*`, `IRIS_*`). *Verify:*
      unit tests on a handmade test pack; BSL lists its programs and options. *Done:*
      `ShaderPack::open` (+ `Environment`), modules `macros`, `options`, `properties`,
      `programs` and a private preprocessor/expression evaluator for properties files.
      `MC_VERSION` follows Iris 1.11.4's rule: 26.3 → `260300` (maintainer default: copy
      Iris). 21 unit tests, 6 handmade-pack tests (folder, zip at the top and one folder
      down, unsafe zip path, old `MC_VERSION`, no `dimension.properties`, no `shaders/`).
      BSL v10.1.8 (`pack_listing`): 32 programs, composite2/3 and shadowcomp off at
      defaults, 385 options, 17 custom uniforms, opened in 4.5 ms; the census now uses the
      loader and the real macros: 60 of 63 stages compile (skybasic fixed). Changed from
      the plan: buffer formats and `DRAWBUFFERS` live in the preprocessed shader source, so
      they move to task 3; blend modes are kept as raw entries (no BSL program sets one).
      Found: BSL needs its custom uniforms (`timeAngle`, `timeBrightness`, `shadowFade`,
      `framemod8`) evaluated, so their expression language joins task 6.
- [x] 3. **Patcher and program layout** (sp): `aktis_sp::compile`: glslang preprocess →
      token patcher (the spike's rules done properly: comments, all legacy built-ins,
      `DRAWBUFFERS`/`RENDERTARGETS` → outputs, varyings by name across stages, samplers
      split with shared samplers; `const` buffer formats and `DRAWBUFFERS`/`RENDERTARGETS`
      comments kept through preprocessing as `#pragma`s) → SPIR-V → naga; one layout per
      program (fixed block for known built-ins + pack uniforms; texture bindings shared by
      the stages); shaderc and naga become normal dependencies; ADR 0014 (patch after
      preprocessing, by tokens; manual shadow compare in M5). *Verify:* a fixture test per
      rule; the census uses the real patcher: every BSL program the pipeline needs
      compiles; terrain GPU test stays. *Done:* `ProgramCompiler::compile` →
      `CompiledProgram` (naga modules, `ProgramLayout`, draw buffers, consts); modules
      `compile::{lex, directives, patch}`; ADR 0014. BSL v10.1.8: 29 of 32 programs to MSL
      and HLSL in ~200 ms, every program of the default pipeline (the rest: Distant Horizons
      and the disabled `shadowcomp`); errors name the pack file and line exactly;
      `gbuffers_terrain` builds a Metal pipeline (317 ms). Complementary r5.10: 28 of 33
      (open items for M6 in `shader-packs.md`). 9 end-to-end rule tests
      (`tests/compile_rules.rs`) and 14 unit tests. Changed from the plan (all in ADR
      0014): one sampler per texture, not shared (BSL's worst stage needs 8 of 16); a
      per-program block with offsets read from naga instead of a fixed built-in block; the
      vertex epilogue converts GL clip space (y flip, z remap) so buffers stay bottom-up as
      in GL, which task 7 must honour (clockwise front faces, final image flipped).
- [x] 4. **Light from saves** (world): per-section `SkyLight` / `BlockLight`. *Verify:*
      handmade NBT fixture tests. *Done:* `BlockGrid::light(pos) → Light { block, sky }`,
      `LightData` / `ChunkLight` / `Nibbles` (`light.rs`), `LoadStats::unlit`; arrays of
      every section of a loaded chunk kept (uniform ones as one value). Missing arrays:
      block 0; sky 15 above the highest sky array, 0 in sections holding blocks, else the
      bottom layer of the section above. Changed from the documented rule (bottom layer of
      the section above everywhere): in the Test save it lit whole stone sections and caves
      with 15. Unit tests, fixture world with light, real saves: all chunks lit, open sky
      15 in every column, all lava at block light 15, caves dark (Test) or falling off near
      openings (Test2).
- [x] 5. **Shader-pack geometry** (render, sp): 2D atlas (+ normals/specular), pack vertex
      format (lightmap, `mc_Entity` from `block.properties`, `mc_midTexCoord`, tangent),
      block-state index per quad; ADR 0015. *Verify:* mesh and atlas tests. *Done:*
      `QuadOrigin` per quad in the mesher (block position, kind, state); `aktis_sp::atlas`
      (grid of equal tiles, per-tile mips, LabPBR atlases, upload), `block_ids`
      (`ShaderPack::block_ids`), `geometry` (`PackVertex`, 52 B, Iris's terrain attributes
      at the patcher's locations; `build`). Vertex semantics from Iris: `mc_Entity` = (id
      or −1, −1 block / 1 fluid), `at_midBlock` = (centre − vertex) × 64 with w −1, colour
      alpha = AO. Flat lightmap, AO 1 (open question). Tests: unit, mesh origins,
      handmade-pack geometry, atlas upload on the GPU. Test save + BSL: radius 4 → 463 k
      quads, 92 MiB, 48 ms, 98 % with a block id; radius 8 → 274 MiB, 136 ms; atlas 180
      tiles of 64 px.
- [x] 6. **Built-in and custom uniforms** (sp): values for the fixed block (matrices and
      inverses, previous-frame values, sun, time, resolution, near/far…) from the scene;
      custom uniforms (`uniform.*` / `variable.*` from `shaders.properties`: the expression
      language and the functions BSL uses). *Verify:* unit tests against hand maths and
      handmade expressions. *Done:* `aktis_sp::uniforms`: `frame` (~100 built-ins from the
      scene, ADR 0016), `with_draw` (terrain / sky / full-screen matrices),
      `CustomUniforms` (OptiFine expression language), `write_block` (std140 by name).
      Patcher: `gl_Vertex` is camera-relative through a built-in `chunkOffset`, as in Iris.
      `sunAngle` from the sun's altitude and side of the sky, since BSL rebuilds its sun
      from it. Tests: sun angle per quadrant, GL matrix conventions, terrain and
      full-screen matrices, lightmap matrix, every expression feature, BSL's `timeAngle`
      chain at noon and sunset by hand, std140 writing. BSL and Complementary: every
      uniform of every enabled program gets a value (missing: none); unknown
      `BIOME_*` names are −1.
- [x] 7. **Pipeline runner** (sp): `colortex`/`depthtex` and formats, buffer swapping,
      clears, gbuffers terrain/water → deferred → composite → final, stand-in noise and
      shadow textures; pipelines built once per pack (Metal compiles take ~0.3 s each);
      clockwise front faces and a final y flip (ADR 0014). *Verify:* GPU test with a
      handmade pack and pixel checks. *Done:* `aktis_sp::runner::ShaderPackRenderer`
      (targets, formats with device fallbacks, Iris's clears and main/alt ping-pong,
      end-of-frame history copies, depth copies, explicit bind-group layouts, blend and
      alpha-test properties, generated lightmap and noise, shadow stand-ins; helper
      shaders `depth_copy.wgsl`, `flip.wgsl`); the patcher's alpha-test option
      (`ProgramOptions`). Handmade-pack GPU test checks exact pixels through every stage,
      orientation, the cutout alpha test and a three-frame history buffer; it found
      atlas bleeding at tile edges (fixed in geometry: UVs pulled 1/16 px in). BSL: all 12
      default-pipeline programs build in 1.85 s; frames run without validation errors.
      The `RenderEngine` hook-up stays with task 10.
- [x] 8. **Sky** (sp): `gbuffers_skybasic` (own dome), `gbuffers_skytextured` (sun and moon
      from the jar). *Verify:* GPU test. *Done:* `aktis_sp::sky` (disc, stars with the
      game's brightness curve, sun and moon quads; `CelestialTextures::load` for the 26.x
      `celestial/` textures and the older `sun.png` / `moon_phases.png`); the runner draws
      them after `prepare` (renderStage SKY, STARS, SUN, MOON; no depth; additive stars,
      sun, moon). Fix found on the way: the atlas was sampled as sRGB (packs would have
      linearized twice); it's raw now, like the game's textures (ADR 0015 addendum).
      Handmade-pack GPU test (disc, below-horizon clear, additive sun, full moon at night,
      no depth). BSL renders its sky, clouds and sun from the 26.3 jar (empty world).
- [x] 9. **BSL bring-up** (sp): fix until recognizable; warm-up frames. *Verify:* gated
      real-world GPU test saves a PNG; checked by eye. *Done:* `tests/pack_real.rs` (client
      jar + world + pack; overview camera or `AKTIS_TEST_CAMERA`, sun, radius, warm-up
      frames; no validation errors, not one colour, PNG). Fix found on the way: formats
      without alpha (`RGB16F`, `R11F_G11F_B10F`, …) stored into an alpha channel; their
      alpha is now masked off and cleared to 1, as GL reads it. BSL v10.1.8 on the Test
      save (radius 4, 1280×720, M5 Max): 16 programs, 3.9 ms per frame; day (trees, beach,
      ocean with sky reflections, ruined portal, clouds), a close-up (correct textures)
      and night (stars, lava and torch glow) are recognizable. Gaps left: no shadows
      (M6), flat light without AO or smooth lighting, water surface light.
- [x] 10. **App integration** (app): engine choice, pack picker, compiling in the
      background, warm-up, compile errors, PNG export. *Verify:* settings tests; smoke-test
      row. *Done:* `ShaderPackEngine` is a `RenderEngine` with a warm-up
      (`RenderEngine::warm_up`, a third engine kind); the viewport renders it live while
      moving and 16 warm-up frames for a still view. Render panel: Shader Pack engine, pack
      picker per instance (`shaderpacks/` + Add pack…), Rescan, Reload, status, Problems
      list. Worker thread reads, compiles and uploads (the compiled pack is reused when only
      the world changes); the preview stands in meanwhile. Save PNG after warm-up
      (`<world> <pack>.png`). `--shaderpack <path>`. BSL in the app: 16 programs compiled in
      1.7 s on the worker, world geometry 0.07 s (Test, radius 4). Smoke-test row 24 (not
      yet run by the maintainer).
- [x] 11. **Close M5**: compatibility table, timings, docs pass. *Verify:* smoke test on
      macOS. *Done:* timings (BSL, 1280×720, M5 Max: 2.3–2.4 ms per frame at radius
      4, 3.3–3.4 at radius 8 on Test and Test2; pack build 0.2–0.3 s with a warm shader
      cache, 1.7–1.85 s cold; table in `shader-packs.md` → Performance). Compatibility
      table: BSL renders; Complementary loads but every program needs 24 samplers per stage
      (Metal: 16). Fix found on the way: that crashed in wgpu; such programs are now
      skipped with an error (GPU test). Docs pass: README status and features, crate
      statuses, shader-packs status and design labels, glossary (warm-up), smoke-test row
      16. Smoke test on macOS (rows 1–24 of `testing.md`, shader-pack row 24 included):
      passed (maintainer, 2026-11-29, Apple M5 Max, Metal). Not run on Windows.

## M6: Shader-pack compatibility (done)

Goal: Complementary renders; BSL renders with shadows. Tested with BSL v10.1.8 and
Complementary Reimagined r5.10, both placed by the maintainer in the 26.3 Prism instance's
`shaderpacks/` (never committed; CI sees only handmade test packs).

Decisions (maintainer, 2026-11-30, all defaults): "Complementary renders" = a recognizable
image of the Test and Test2 saves by day and night at its default options, with shadows and
its clouds, no validation errors, and no programs skipped except Distant Horizons and those
off by default. Shadow compares stay manual, with the 2×2 hardware filter emulated by four
texel reads when `shadowHardwareFiltering` is on (ADR 0017). Unused textures leave the
layout and samplers are shared by filter state (addendum to ADR 0014). The shadow map gets
the whole loaded selection (no culling), entities drawn with the `shadow` program; the light
is Aktis's sun (`sunPathRotation` ignored), the moon at night. Custom textures: PNG paths
only (raw/`.dat` and resource locations logged as unsupported). No pack options UI (pack
defaults). Judged by eye (no in-game reference). Windows as in M5: HLSL through the census
and handmade packs in CI, smoke test open. Smooth lighting and AO out of scope. No shadow
speed target: timings recorded, shadow map at the pack's default resolution.

- [x] 0. **M5 leftovers + M6 start** (docs): M6 in progress with this checklist;
      compatibility table with the r5.10 census details (24 textures declared by every
      program, `deferred1`'s naga error, custom textures, per-buffer blends); per-buffer
      blends listed as unsupported. *Verify:* docs read correctly. *Done:* M5 audit:
      every item ticked, docs match the code except per-buffer blends being silently
      ignored (now listed); Windows smoke tests for M3 row 18, M4 and M5 row 24 still open.
      fmt, clippy and tests clean.
- [x] 1. **Sampler budget** (sp): textures a program never uses dropped from its layout;
      samplers shared by filter state (ADR 0014 addendum). *Verify:* fixture test (24
      declared, 3 used → 3 bound); BSL's `pack_real` image identical before and after; the
      census prints textures and samplers per program; every Complementary program fits 16
      samplers and its pipeline builds. *Done:* each stage's naga module is compacted
      after validation (unreachable functions and resources go); unused textures leave
      `ProgramLayout::textures` (`unused_textures`), texel-fetch-only textures lose their
      sampler; `CompiledProgram::share_samplers` rewrites the modules so textures of one
      `SamplerKind` (atlas, nearest + clamp, linear + clamp, linear + repeat) use one
      sampler; `ShaderPackRenderer::program_bindings`. Tests: two rule tests, a GPU test with
      19 textures in one pass (3 samplers), census columns. BSL: byte-identical images by
      day and night, worst program 8 textures / 4 samplers. Complementary: every pipeline
      program but `deferred1` builds (at most 14 textures / 4 samplers) and it already draws
      a recognizable image of the Test save (no clouds, no shadows).
- [x] 2. **Complementary compile fixes** (sp): `deferred1` (naga "Special type is not
      registered", probably a `modf`/`frexp` result) through a patch rule; Iris core
      uniforms used without a declaration (`projectionMatrix`, `modelViewMatrix`, …)
      declared by the patcher; Distant Horizons programs stay skipped. *Verify:* a rule test
      per fix; the census compiles every enabled non-DH program. *Done:* patcher rules 13–15:
      `modf`/`frexp` → helpers (naga can't type glslang's `ModfStruct`/`FrexpStruct`; both
      confirmed failing), Iris core uniforms and attributes declared when used undeclared
      (attributes in a legacy input's slot alias it), `gl_VertexID`/`gl_InstanceID` →
      Vulkan names (found on the way). Tests: three rule tests, a GPU test of the helpers'
      values. Census: Complementary 30 of 33 (only DH and the disabled `shadowcomp` left),
      all 15 pipeline programs build; BSL unchanged (29 of 32) with byte-identical images.
      Found: Complementary's clouds take their shape from a custom texture
      (`texture.deferred.colortex3`), so they look wrong until task 6.
- [x] 3. **Shadow pass** (sp): `shadowtex0/1`, `shadowcolor0/1` (formats, clears,
      `shadowMapResolution`); `shadow_solid`/`_cutout`/`_water` (→ `shadow`); solid and
      cutout → copy to `shadowtex1`, water → `shadowtex0`; `shadowModelView` from Aktis's
      sun with Iris's interval snapping, the moon at night. *Verify:* handmade-pack GPU test
      with pixel checks (a block's shadow where the maths puts it; translucent blocks in
      `shadowtex0`, not `shadowtex1`; `shadowcolor` written). *Done:* `runner::shadow`
      (`ShadowSettings` from consts / option defaults / Iris's defaults, `ShadowTargets`:
      depth, `shadowtex0/1` copies, `shadowcolor0–7` as used); frame step 0 draws solid,
      cutout (alpha test), copy, translucent (blended), copy, both sides of every face;
      `DrawKind::Shadow`; `shadowModelView` centred on the camera's interval cell
      (`FrameInputs::shadow_interval`, `shadow_centre`); `shadow` = shadowtex1 when
      `watershadow` is declared. Tests: `shadow_gpu.rs` (stone, water, glass shadows and
      `shadowcolor0`), unit tests. BSL and Complementary draw shadows (4.4 / 4.9 ms per
      frame). Found: both packs turn `shadowEntities` off, which Aktis doesn't honour yet
      (open question).
- [x] 4. **Shadow sampling** (sp): compare and filtering (`shadowHardwareFiltering`,
      `shadowtexNNearest`, `shadowcolorNNearest`); ADR 0017; closes the shadow-comparison
      open question. *Verify:* unit and GPU tests (lit 1, shadowed 0, edge ≈ 0.5 filtered).
      *Done:* every compare helper calls `aktis_shadow_cmp` (`texelFetch`; one texel, or
      GL's 2×2 filter of four compares). A specialization constant switches the filter
      (naga override `SHADOW_FILTER_CONSTANT`); the runner sets it per pipeline stage from
      `ShadowSettings::compare_filter`, one setting for both maps. `shadowcolor` is linear
      unless `shadowcolorNNearest`; plain `shadowtex` reads stay nearest (`R32Float`).
      Tests: settings unit test; rule test (constant emitted, MSL/HLSL with it off and on);
      `shadow_gpu.rs` compare test: lit 1, shadowed 0, one step without the filter, a ramp
      through 52 and 197 with it. The ≈ 0.5 check is a value on each side of 0.5, because
      pixels land on fixed points of the ramp. Census unchanged (29/32, 30/33); both packs
      render with softer edges, no validation errors (BSL 4.1–4.5 ms, Complementary 5.1 ms
      per frame).
- [x] 5. **BSL with shadows** (sp): bring-up. *Verify:* `pack_real` PNGs at noon, sunset
      and night checked by eye (trees cast shadows, no acne), no validation errors; shadow
      pass timings. *Done:* no code changes needed. Test and Test2, overview and ground
      cameras, noon, sunset (sun west at 3–20°) and night: trees, leaves, sand and snow steps
      cast shadows away from the light, longer as the sun drops, and the moon casts them at
      night. No acne, no validation errors, no unset uniforms. Two suspects explained: the
      beach goes dark below about 10° because the forest shades it; a square next to a plank
      wall is the wall's shadow (same by day with the sun where the moon was). Shadow pass
      ≈ 0.9 ms (Test) and 0.7 ms (Test2) per frame. That is BSL with and without its
      `shadow` program: 3.0 vs 2.0 and 2.7 vs 1.9 ms, 128 frames, 2048² map.
- [x] 6. **Custom textures and per-buffer blend** (sp): `texture.<stage>.<buffer>` PNGs,
      `blend.<program>.<buffer>`. *Verify:* handmade-pack GPU test with pixel checks.
      *Done:* `runner::custom` loads `texture.<stage>.<name>` (gbuffers also covers sky
      and shadow, composite also covers final), `customTexture.<name>` and `texture.noise`
      PNGs. Filtering comes from the `.mcmeta` (`blur`, `clamp`; default nearest +
      repeat); buffer names match by buffer (`gaux4` = `colortex7`). Raw and
      resource-location lines are logged. `blend.<program>.<buffer>` overrides one
      attachment. Tests: unit tests; GPU test (checker texels, linear clamped ramp, blend
      kept vs off). Complementary's blocky clouds now render in the sky. BSL's dirt texture
      loads, with byte-identical images. Found for task 7: a white haze in tree and island
      shapes over Complementary's sea, present before this task too.
- [x] 7. **Complementary bring-up** (sp): fix until it renders; re-planned from the first
      render. *Verify:* `pack_real` PNGs by day and night, no validation errors, only DH and
      off-by-default programs skipped. *Done:* the first render (Test and Test2; day,
      sunset, night; overview, ground and beach cameras) showed one problem, so no re-plan
      was needed: a white haze over the sea. Radius 2/4/8 renders showed it was
      Complementary's border fog at the edge of the loaded area, standing out because
      `fogColor`, which colortex0 clears to and which shows below the horizon, was the deep
      sky colour. Fix: `uniforms::fog_color`, the game's fog colour (plains `#C0D8FF`,
      moved towards the sky at short render distances). By day the edge now blends in; a
      faint edge stays at sunset and night. No validation errors; only `dh_terrain`,
      `dh_water` and the disabled `shadowcomp` don't build; 4.7–5.1 ms per frame. BSL's
      horizon is paler with the game's fog colour.
- [x] 8. **Close M6**: compatibility table, timings for both packs, docs pass, smoke-test
      row (shadows, Complementary in the app). *Verify:* smoke test on macOS. *Done:* timings (1280×720, M5 Max, 128 frames, with shadows; table in
      `shader-packs.md` → Performance): BSL 2.6–2.9 ms per frame at radius 4 and 4.6–4.7 ms
      at radius 8; Complementary 3.1–3.6 and 5.3–5.7 ms. Warm pack builds take 0.2–0.3 s
      (BSL) and 0.36–0.49 s (Complementary). The compatibility table is rewritten as
      current state for both packs (the history stays in this checklist). Docs pass:
      shader-packs status, performance and open questions (fog sunset tint, dark lower
      plane), README status and features, `aktis-sp` crate status. Two app hover texts
      still said "no shadows yet" and are fixed. Smoke-test row 25 added (shadows in BSL,
      Complementary in the app). Smoke test on macOS (rows 1–25 of `testing.md`): passed
      (maintainer, 2026-11-30, Metal). Not run on Windows.

M6 closed on 2026-11-30. Open for later: Windows (DX12/Vulkan) smoke tests (M3 row 18, M4
rows 18–23, M5 row 24, M6 row 25); `shadowEntities`, shadow culling and per-map compare
filtering (open questions in `shader-packs.md`).

## M7: Animation (done)

Goal: keyframe scene values on a timeline, play them back in the viewport, and render
animations and stills from a render queue to PNG sequences or video. Design:
[subsystems/animation.md](subsystems/animation.md), ADR 0018.

Decisions (maintainer, 2026-11-30, five interview rounds, all defaults except per-property
keys): a project file `*.aktis.toml` (world, packs, engine settings, scene, timeline,
output) with Open/Save, `app.ron` keeps UI state; every numeric scene field animatable as
its own track (After Effects style, a stopwatch per property), shader-pack
`frameTimeCounter` follows the timeline, animated block textures stay on the first frame;
key modes step/linear/smooth (non-overshooting auto tangents)/ease, no Bézier handles,
angles take the shorter way round; keys in seconds, project fps 24/25/30/60 (default 30).
Camera position is one vec3 track on a centripetal Catmull-Rom path with an optional
constant speed; optional Look at target; new `camera.roll`; the path drawn in the preview
(no 3D gizmo); one generator, Orbit. Bottom panel with Timeline and Render queue tabs;
dope sheet only (no graph editor); key select/drag (frame snap)/delete/copy-paste and a
right-click mode menu; undo/redo for scene and timeline edits; auto-key when a stopwatch
is on, the fly camera never auto-keys ("Key camera" button); real-time playback with
loop and in/out, K plays/pauses, path tracer shows the preview while playing. Fixed output
resolution (default 1920×1080) rendered offscreen, frame guide in the viewport; 8-bit PNG
sequences; video via the user's own ffmpeg (PATH or Settings, child process, never bundled
or linked) with MP4 H.264, MP4 H.265 and MOV ProRes 422 HQ presets, no audio; path tracer
fixed spp and a new seed per frame, OIDN per frame, no temporal denoising or motion blur;
shader packs warm up once, then one pack frame per output frame with real previous-frame
matrices. Jobs are snapshots, animations and stills, one at a time; video jobs write PNG
frames first and encode at the end (resume skips frames on disk, "Encode again" after a
failure); queue saved in `app.ron`; progress with ETA; no headless render, OS
notifications or keep-awake.

- [x] 0. **Design** (docs): interview, `animation.md`, ADR 0018, project-file format in
      `scene.md`, roadmap. *Verify:* docs read correctly and agree with each other.
      *Done:* M6 audit at the start of M7 (2026-11-30): every item ticked, docs match the
      code; fmt, clippy and 422 tests clean. Plan approved with tasks 5 and 9 split into
      5a–5c and 9a–9b (maintainer, all defaults: order kept, no new ADR, Windows smoke
      tests from M3–M6 stay open apart from M7, the ffmpeg test skips in CI).
- [x] 1. **Camera roll** (scene, render, pt, sp): `camera.roll` in `Scene`, the shared
      camera matrices and the shader-pack matrices; roll field in the Camera panel.
      *Verify:* unit tests (matrix with roll 90°, TOML default 0, old files load); GPU test
      renders a rolled red cube in preview and path tracer and compares pixels.
      *Done:* `Camera::roll` and `Camera::basis()` (rolled forward/right/up, positive =
      clockwise as seen through the camera); `CameraRig` takes its basis from it and
      `view()` uses the rig's `up`, so the path tracer's rays follow; the shader-pack
      model-view uses the same basis. Roll slider (−180…180°) in the Camera panel; the fly
      camera's mouse look turns yaw/pitch only and keeps the roll. Tests: scene (default 0,
      old files, round trip, basis at 90° and orthonormal for any angles), camera rig
      (rays project back with roll, roll 90° turns the image counter-clockwise, world up
      → view −X), sp (`gbufferModelView`, inverse, `upPosition` at roll 90°), GPU
      (`pt_gpu.rs`: rolled cube identical in preview and path tracer, and equal to the
      level image turned 90°).
- [x] 2. **Timeline model** (scene): `Timeline`, `Track`, `Key`, `Interp`, evaluation
      (`scene_at`), angle unwrapping, centripetal Catmull-Rom position path, constant-speed
      arc-length tables, Look at → yaw/pitch, TOML. *Verify:* unit tests for each mode
      (values at keys, midpoints, no overshoot for `smooth`, holds before/after), 350° → 10°
      wraps, uneven keys make no loops, constant speed gives equal steps, look-at angles,
      round trip.
      *Done:* `aktis_scene::timeline`. Decisions (maintainer, all defaults): `smooth` starts
      and ends at rest; the camera's distance along the path is interpolated with the key's
      mode (`smooth` = monotone Hermite over the keys' distances); constant speed ignores
      every key's mode; a too-close Look at target falls back to the yaw/pitch tracks; `out`
      is excluded (10 s at 30 fps = 300 frames). Also: `f64` key times, angles normalised,
      file clean-up with warnings (`log` added to `aktis-scene`), `PositionPath` built once
      and sampled many times. 19 unit tests; the no-loops test fails with uniform
      Catmull-Rom. Found for task 3: the TOML writer emits keys as `[[timeline.tracks.keys]]`
      tables, which makes project files long.
- [x] 3. **Project file** (app): `*.aktis.toml` Open/Save/Save As, last project in
      `app.ron`, missing world/instance warnings. *Verify:* round trip of every section;
      a file with a missing save opens with its timeline; by hand.
      *Done:* `project_file.rs` (`ProjectFile`, sections, clamping, atomic write, load
      request), `output.rs` (`[output]`, stored only), File menu New/Open/Save/Save As with
      shortcuts, title with `•`, "Save changes?" before New/Open. Decisions (maintainer, all
      defaults): the session wins on start (the file is read only to compare); New keeps
      world, packs, engine and scene; quitting doesn't ask; a project whose jar and save
      exist loads even if its instance isn't listed, else notes name what's missing and the
      world on screen stays; Save writes the world on screen (or the unloadable project's
      own world); keys written one per line (`Timeline::to_toml_section`). Tests: 7 project
      file tests, a panel test, a helper test, a compact-writer test. Smoke: the app starts
      and restores an old session. Not checked by hand yet: the menu, dialogs and opening a
      project with a missing save (maintainer).
- [x] 4. **Frame clock** (render, pt, sp): `FrameInput::clock`; per-frame path-tracer seed;
      shader-pack `frameTimeCounter`, `frameTime` and previous-frame matrices on
      consecutive frames. *Verify:* GPU tests: two frames with different `frame` give
      different noise, the same `frame` gives identical images; a handmade pack writes
      `frameTimeCounter` and a previous-matrix difference into pixels.
      *Done:* `aktis_render::FrameClock` (`STILL`, `animation(n, fps)`, `follows`) in
      `FrameInput::clock`, `FrameInput::still`. Path tracer: the frame index goes into the
      seed (`lights.z`); frame 0 and stills keep the old seed, so still images are unchanged.
      Shader packs: `frameTimeCounter` = clock time wrapped at 3600 s (as the game),
      `frameTime`/`frameTimeSmooth` = delta, previous-frame matrices and camera position from
      the last frame when the next one follows it (`FrameInputs::previous_camera`). Engines
      don't reset on a clock change; callers do. Tests: clock unit test, previous-camera
      uniform test, GPU tests (`pt_gpu.rs`: frames 1/2 differ in ~60 % of pixels, the same
      frame identical, frame 0 = still, same mean; `engine_gpu.rs`: clock and previous
      camera written into pixels by a handmade pack).
- [x] 5a. **Timeline panel: basics** (app): bottom panel with Timeline and Render queue
      tabs, dope sheet (groups, ruler, playhead, key diamonds), stopwatches, value fields,
      ◀ ◆ ▶ key navigation, auto-key, "Camera not keyed" and "Key camera". *Verify:* unit
      tests for the auto-key and Key camera rules; by hand.
      *Done:* `animate.rs` (base/shown scene, `route_edit`, `apply_fly` with a
      `CameraOverride`, `key_camera`, stopwatches, ◆ and ◀ ▶) and `timeline_panel.rs` (tab
      bar, header, ruler, groups, rows, painted keys and icons, stopwatch-off dialog);
      `Track::value_at` in `aktis-scene` for the Look at field. Decisions (maintainer, all
      defaults): override for animated camera values only; stopwatch on keys the shown value
      (Look at 16 blocks ahead), off asks and keeps the value; ◆ off without the stopwatch;
      header without Play/Orbit/queue yet; "No jobs yet."; playhead and panel state in the
      session. Changed while building: vertical scroll scrolls the property list, so
      horizontal scroll pans (zoom is Cmd/Ctrl + scroll as designed). Tests: 9 `animate`
      tests and a `value_at` test. Checked by screenshot on macOS: panel, rows and icons
      render (font glyphs for the arrows didn't, so icons are painted). Not checked by hand
      yet: clicking stopwatches and ◆, the ruler, zoom, the dialog and Key camera
      (maintainer).
- [x] 5b. **Timeline panel: key editing** (app): click/Shift/box selection, drag with frame
      snap (Alt: free), delete, copy-paste at the playhead, right-click mode and Constant
      speed menu. *Verify:* unit tests for snapping and paste offsets; by hand.
      *Done:* `animate.rs` key editing (`KeyRef` = property + time, `drag_delta`,
      `move_keys`, `delete_keys`, `set_interp`, `CopiedKeys` with clipboard text) and the
      panel's selection ring, key and group-mark drags, box selection, right-click menu and
      shortcuts (Delete/Backspace, Escape, Cmd/Ctrl-C/V). Choices made while building
      (reported): Copy uses the system clipboard as text, because Cmd/Ctrl-V only reaches
      the app with clipboard text (so keys also paste across projects); Escape clears the
      selection. Tests: 4 new `animate` tests. Not checked by hand yet (needs keys on
      screen): selection, drags, box, menu, copy-paste (maintainer).
- [x] 5c. **Undo/redo** (app): snapshots of (base scene, timeline), up to 100, one step per
      committed edit, Cmd/Ctrl-Z and Shift-Cmd/Ctrl-Z. *Verify:* unit tests for undo steps
      (drag = one step, limit, redo cleared by a new edit); by hand.
      *Done:* `history.rs` (`History`: undo/redo stacks and the recorded state) and an Edit
      menu. Answers (maintainer, all defaults): the app compares scene and timeline each
      frame and records a step once no mouse button is held and no text field is typed in;
      a step is base scene + timeline (not the playhead or selection); fly movement is
      never a step; engine, output and world settings aren't covered; text fields keep
      Cmd-Z; New/Open clear the history, not saved. Found while building (reported): a
      world load that moves the camera is a step (open question in app.md). Tests: 7
      `history` tests. Not checked by hand yet (maintainer).
- [x] 6. **Playback and overlays** (app, render): play/pause/loop/in-out, K, scheduler treats
      playback as movement, path overlay in the preview, frame guide. *Verify:* scheduler
      unit tests; preview GPU test draws the path line; by hand.
      *Done:* `aktis_render::path_overlay` (`PreviewRenderer::set_overlay`,
      `path_overlay.wgsl`), `playback.rs` (`Playback`, `clock`, `path_overlay`), `FrameKey`
      as a struct with the frame clock and overlay, Play/Pause and Loop in the header, K,
      the frame guide. Answers (maintainer, all defaults): Play from the playhead or in,
      stop on the last frame without Loop; Loop saved in `app.ron`; playhead moves drop the
      fly override; the viewport always passes the playhead's clock; overlay only with the
      Preview engine and the Timeline tab, 1-px line and 7-px dots, no Look at marker; Save
      PNG renders without it; frame guide always on. Tests: 7 `playback`, 3 viewport, 1 GPU.
      Checked by screenshot on macOS: header, Edit menu and frame guide with the shader
      pack. Not checked by hand yet: playing, Loop, K, the overlay on a keyed path
      (maintainer).
- [x] 7. **Orbit helper** (app): dialog and key generation, one undo step. *Verify:* unit
      tests: positions on the circle, turns and direction, look-at key, keys in range
      replaced.
      *Done:* `orbit.rs` (`Orbit::around`, `keys`, `apply`) and the Orbit… window. Answers
      (maintainer, all defaults): defaults start at the camera, positive turns clockwise
      from above, both stopwatches on, keys from start to end replaced, the timeline grows,
      no live preview. Changed while building (reported): 16 keys per turn instead of the
      agreed 8, because 8 let the path's first and last segment cut 4.9 % inside the
      circle; 16 keep it within 1.2 % (0.06 % in the middle). Tests: 8 `orbit` tests. Not
      checked by hand yet: the window and Create (maintainer).
- [x] 8. **Output resolution** (app, render): output settings, offscreen render at that
      size, Save PNG… at output resolution. *Verify:* GPU test renders 1920×1080 with a
      smaller viewport; by hand.
      *Done:* Output section (Render size Output/Viewport, presets, custom even sides, a
      note past the GPU limit), the viewport renders at the output size and draws it
      fitted (linear filtering when scaled), Save PNG saves that. Answers (maintainer, all
      defaults): Render size instead of a Save PNG option (a path-traced still accumulates
      visibly instead of freezing the click), Output by default, saved in `app.ron`; even
      sides, also when reading projects; fit to the GPU limit keeping the aspect. No
      render-crate change was needed: engines already size from `FrameInput::resolution`.
      Tests: 3 `output`, 1 viewport, 1 GPU. Checked by screenshot on macOS: the Output
      section and a 1920×1080 shader-pack image fitted in a wider viewport. Not checked by
      hand yet: Viewport mode, custom sizes, Save PNG at 4K with the path tracer
      (maintainer).
- [x] 9a. **Job runner** (app): one job (animation or still) rendered offscreen to PNG
      frames, pause/cancel, the viewport shows the frame and can't be flown, progress, ETA
      and one log line per frame. *Verify:* unit tests for frame naming and ETA; opt-in
      test renders a 10-frame job on the 26.3 world; by hand.
      *Done:* `job.rs` (snapshot, naming, status, ETA) and `job_runner.rs` (per-frame
      rendering in 50 ms slices, PNG writer thread, denoiser one frame at a time,
      pause/resume/cancel, log), Render animation… / Render still… and the job row in the
      Render queue tab, the job viewport and the locks. Answers (maintainer, all defaults).
      Found while building (handled): the denoiser worker skips older queued inputs, so
      only one frame is denoised at a time (the next frame still renders meanwhile).
      Tests: 5 `job`, 3 GPU `job_runner`, opt-in 10-frame job on the 26.3 world (preview
      0.03 s, path tracer 4 spp 0.05 s at 320×180, M5 Max release). Not checked by hand
      yet: the buttons, dialogs, job row and viewport in the app (maintainer).
- [x] 9b. **Render queue** (app): job snapshots, Add to queue (animation, still), the
      Render queue tab (reorder, remove, duplicate, open as project), world loads between
      jobs, queue saved in `app.ron`, resume skips frames on disk, quit confirmation.
      *Verify:* unit tests: snapshot isolation, resume skips existing frames, saved queue
      round trip; by hand.
      *Done:* `queue.rs` (`RenderQueue`, `QueuedJob` with the project as TOML, `spec_from`,
      `needs_load`), the queue driver in `app.rs` (world loads, `ShaderPacks::ready_for`,
      restoring the editor's world and pack), the job grid with its actions, Replace /
      Keep, Open as project (untitled), the quit dialog; the runner renders a frame list
      (resume), re-warms shader packs after gaps and writes `.part` files. Answers
      (maintainer, all defaults). Tests: 6 `queue`, 1 more `job`, 1 more GPU `job_runner`.
      Not checked by hand yet: the tab, a queue across two worlds and a shader-pack job,
      quitting mid-job and resuming (maintainer).
- [x] 10. **Video encoding** (app): ffmpeg discovery and Settings, presets, encode step,
      Keep frames, Encode again, errors in the job. *Verify:* unit tests for argument lists
      and discovery; opt-in test encodes a short sequence when ffmpeg is installed (skips
      otherwise); by hand on macOS and Windows.
      *Done:* `ffmpeg.rs` (discovery in PATH and install folders, version, `encode_args`,
      `Encoder`), Format / Quality / Keep frames and the ffmpeg line in the Output section,
      video targets (`<video>_frames/`), the Encoding step, frame clean-up, Encode again,
      Cancel/quit killing ffmpeg. Answers (maintainer, all defaults; the design gained
      BT.709 colour, `-start_number`, `-frames:v` and install-folder search). Tests: 6
      `ffmpeg`, 1 `job`, 1 `queue`; the encode test ran with ffmpeg 9.1 (Homebrew) on macOS:
      all three presets decode back to 10 frames. Not checked by hand yet: a video job in
      the app on macOS, anything on Windows (maintainer).
- [x] 11. **Close M7**: frame times per engine (1080p, path tracer at 256 spp, BSL and
      Complementary), docs pass, smoke-test rows (timeline, playback, queue, video).
      *Verify:* smoke test on macOS (and Windows if possible).
      *Done:* opt-in benchmark `m7_frame_times`; numbers in `animation.md` → "Performance"
      (1080p on Test2 radius 8, M5 Max: preview 9 ms, path tracer 256 spp 6.6 s with or
      without Denoise, BSL 17 ms, Complementary 16 ms per frame; encodes of 30 frames
      0.4–0.8 s). The warm-up question is answered: 16 frames are enough for both packs.
      Found while measuring and fixed: job renders now wait for the GPU, so a path-traced
      job no longer holds the UI for seconds per frame (longest step 76 ms). Docs pass:
      `animation.md` Working (it still said `[output]` was unused), `overview.md` (Working,
      Save PNG at the render size), `crates.md` (scene, render and app status). Smoke-test
      rows 26–29 added. Answers (maintainer, all defaults).

M7 closed on 2026-11-30 (maintainer: all defaults). Open: smoke-test rows 26–29 on macOS by
the maintainer (the agent can't drive the window), and Windows (DX12/Vulkan) smoke tests for
M7 as for M3 row 18, M4 and M5 row 24.

Out of scope for M7: animated block textures, motion blur, temporal denoising, graph editor
and Bézier handles, 16-bit PNG/EXR, audio, headless rendering, animating engine settings,
the world or packs.

## M8: Big worlds (done)

Goal: open a large map without running out of memory, with far terrain still visible.
Design: [subsystems/far-terrain.md](subsystems/far-terrain.md), ADRs 0019 and 0020.

Baseline (2026-11-30, `Test` save, M5 Max 64 GB, release, BSL selected): radius 32 = 4 217
chunks, 16.2 M quads, ready in 2.2 s, footprint 10 GB steady / 17 GB peak; radius 64 = 6 820
chunks (spawn is near the save's edge), 26.3 M quads, ready in 3.6 s + 4.3 s BSL geometry,
14 GB / 20 GB. About 2 MB per chunk steady; the geometry is held four times (CPU mesh,
preview, path tracer, shader pack) whichever engine is active.

Decisions (maintainer, 2026-11-30, all defaults): test world `Test` (task 1 adds a centre
setting to cover the whole save); re-centring the detail area, no chunk-by-chunk streaming;
far terrain is a column heightfield in LOD rings, read from chunk `Heightmaps` plus the top
section (ADR 0019); far terrain in preview, path tracer and shader packs (`dh_*` programs
when the pack has them); a memory budget (Auto = 50 % of system RAM, `sysinfo`) that
shrinks the detail radius, keeping the far terrain (ADR 0020); no CPU mesh copy, engine
geometry uploaded only for the engine in use; unseen cave faces stay (open question); Detail
radius 8 (max 128), Far radius 64 (max 512); disk cache for far tiles only if task 4 takes
more than ~5 s on the whole save; jobs never re-centre; `far_radius` and the budget as
optional project-file fields.

- [x] 0. **Design** (docs): `far-terrain.md`, ADRs 0019 and 0020, project-file fields in
      `scene.md`, roadmap. *Verify:* docs read correctly and agree with each other.
      *Done:* M7 audit at the start of M8 (2026-11-30): every item ticked, docs match the
      code; fmt, clippy and 530 tests clean; open from M7: smoke rows 26–29 by hand and the
      Windows smoke tests. Baseline measured (above, and in `far-terrain.md` →
      "Measurements"). `Heightmaps` checked in the `Test` save: all four maps, 37 longs of
      9-bit values. Pointers to M8 added in `world.md`, `render-core.md`,
      `path-tracer.md`, `shader-packs.md`, `app.md` and `overview.md`; glossary, docs
      index, ADR index and CHANGELOG updated; every relative link and anchor checked.
      Choice made while writing (flagged): project files without `far_radius` load with
      far terrain off, so M7 projects and queued jobs render as before.
- [x] 1. **Measure** (world, render, pt, sp, app): opt-in `m8_big_world` benchmark: time per
      load stage, bytes per structure (block grid, CPU mesh, quad grid, each engine's GPU
      data), `AKTIS_TEST_CENTER` to cover the whole save; baseline table in
      `far-terrain.md`. *Verify:* two runs agree within ±10 %; the gap between peak and
      steady footprint is explained.
      *Done:* `loader::bench::m8_big_world` (opt-in) with byte counts
      `BlockGrid::heap_bytes`, `WorldMesh::heap_bytes`, `PackMesh::heap_bytes` and
      `ShaderPackRenderer::world_gpu_bytes`; macOS footprint per step (malloc, GPU, peak)
      from the system `footprint` tool. Results in `far-terrain.md` → "Measurements": two
      runs at radius 32 and 64 agree within 1 % (steady, peak) and 8 % (times). Radius 64
      with BSL: steady 12.4 GiB (GPU 8.5, the shader pack's 52-byte vertices 5.1 of it),
      peak 21.6 GiB. The peak comes from the shader-pack build (CPU `PackMesh` + a per-pass
      copy + new GPU buffers at once), not from allocator retention (freeing everything
      returns to 0.2 GiB). Per chunk: grid 78 KiB, mesh 376, quad grid 257 (freed), preview
      242, path tracer 259, shader pack 785. Found: the `Test` save has only 6 820 full
      chunks, all within radius 64 of spawn; the CPU mesh carries ~30 % `Vec` slack; wgpu
      frees dropped buffers only after a later submission completes. Tests: 2 unit tests
      for the byte counts.
- [x] 2a. **One copy per engine** (app, render): upload path-tracer and shader-pack
      geometry only for the engine in use; keep the `BlockGrid`, not the CPU mesh, and
      re-mesh when a shader pack builds; trim the mesh's `Vec` slack (~30 %) when meshing
      ends. *Verify:* footprint at radius 64 before/after; tests for switching engines and
      rebuilding packs.
      *Done:* `loader::Residency` / `residency_plan` / `MeshTask`, loads build only the
      wanted geometry, `PackWorld` keeps blocks, entities and assets (no mesh), the
      shader-pack build meshes on its worker, `ShaderPacks::release_world` and
      `ShaderPackRenderer::clear_world` free pack geometry while keeping the compiled
      pack, `App::sync_residency` frees and builds each frame (the queue's current job's
      engine counts as in use and the queue waits for its geometry), Loaded box rows
      Preview / Path tracer / Shader pack, meshing trims `Vec` slack (100 → 70 bytes per
      quad). Radius 64 on `Test` (M5 Max): the app with BSL 6.2 GiB steady / 14.9 GiB peak
      (before 14 / 20), with the Path Tracer 7.0 / 10.9 GiB; benchmark Path Tracer 5.0 /
      11.3 GiB. Opening radius 64 for BSL: 0.7 s load + 6.1 s pack geometry. Switching
      engine costs a re-mesh (Path Tracer ~3 s, shader pack ~6 s). Found (reported): in
      the benchmark, switching from the Path Tracer to BSL leaves ~7.6 GiB of the build's
      freed temporaries held by malloc (a fresh app doesn't show it; task 2c removes the
      temporaries); `Status::Ready` reported a few nanoseconds instead of its documented 0 s
      compile time on reuse (fixed). Tests: 4 loader tests, 1 GPU shader-pack test, mesh
      byte test made exact. Not checked by hand yet: switching engines in the window, a
      queue mixing engines (maintainer).
- [x] 2b. **Parallel chunk reading** (world): regions read in parallel (`rayon`).
      *Verify:* the grid equals the single-threaded one (test); chunk time at radius 64.
      *Done:* batches of up to 4 096 chunks: regions read and chunk NBT parsed and checked
      in parallel, palettes interned in the original order (same ids as before), sections
      built in parallel without temporary index arrays. The pre-2b loader is kept as a
      test reference. Grid, stats and progress calls are equal for batches of 1/3/7/4 096
      on the fixture and a generated four-region world, and on `Test` (radius 8/32/64)
      and `Test2` (radius 64). Radius 64 on `Test`: 662 → 252 ms (radius 32 368 → 113 ms,
      radius 8 39 → 16 ms); benchmark chunk stage 0.69 → 0.28 s, Path Tracer steady 5.0 →
      4.2 GiB (three runs within 1 %), peak unchanged. Found: batches of 1 024 lose most of
      the gain (radius 64 371 ms); decompression stays sequential per region file (task 4
      revisits it). Tests: 2 new unit tests, 1 opt-in real-save test.
- [x] 2c. **Slimmer shader-pack geometry** (sp, app): a smaller `PackVertex` (half floats
      and normalised integers, ~52 → ~32 bytes) and an upload streamed batch by batch
      (no whole-world `PackMesh` and no per-pass copy at once). *Verify:* shader-pack GPU
      tests and the handmade-pack tests unchanged (pixels equal or within a stated
      tolerance); BSL and Complementary screenshots; `m8_big_world` steady and peak at
      radius 64 before/after. Added after task 1 (maintainer, 2026-11-30): the pack
      geometry is the largest per-chunk cost (785 KiB) and causes the load peak.
      *Done (2026-12-01):* `PackVertex` 52 → 44 bytes (`mc_Entity` as `Unorm16x2` + 1,
      `at_midBlock` as `Snorm8x4`; the patcher declares them `aktis_raw_*` and defines the
      pack's name as an exact decode). ~32 bytes would need 16-bit positions and a draw
      per region; not done (open question in shader-packs.md). The app streams sections
      through `SectionBuilder` and `WorldUpload` (32 MiB batches) instead of building a
      `PackMesh`. Radius 64 with BSL: build 5.8–7.4 → 4.8–5.2 s, Shader Pack steady 13.4
      → 5.5–5.6 GiB, process peak 18.6 → 11.5 GiB (now the path-tracer upload), 8.1 →
      1.1 GiB left after freeing everything. Images at radius 8: Complementary identical;
      BSL 29 of 921 600 pixels differ by ≤ 2/255. Tests: 1 unit, 1 compile rule, 1 GPU
      (a pack reads exact packed values); the handmade-pack GPU test also streams the
      world in one-quad batches and must render the same pixels.
- [x] 3. **Memory budget** (app, world): load-size estimate from task 1's per-chunk costs,
      a Memory budget setting (Auto), the detail radius shrinks over budget and the app says
      so; GPU out-of-memory errors caught. *Verify:* unit tests for the estimate; a low
      budget (e.g. 4 GB) on `Test` shrinks radius 64 (the save has only 6 820 full chunks,
      so radius 128 can't exceed the default budget there).
      *Done (2026-12-01):* choices (maintainer): the control in the Project panel, saved
      chunks counted from region headers (`World::chunk_rings`, 0.7 ms at radius 64),
      checked against the load's peak, jobs and CLI (`--memory-budget`) included.
      `budget.rs`: Auto = 50 % of RAM (`sysinfo`), estimate = 1.66 GiB + saved chunks ×
      600 / 1 450 / 1 180 KiB (Preview / Path Tracer / Shader Pack), the loader loads the
      largest radius that fits and says so; `memory_budget_gb` in project files; uploads
      in wgpu out-of-memory scopes (`aktis_render::catch_out_of_memory`). The first costs
      (from the benchmark) let BSL peak at 4.78 GB under 4 GB; refitted to the app's peaks
      at radius 0/16/32. Verified in the app, radius 64 requested on `Test`: 4 GB →
      radius 20 (BSL, peak 3.51 GB) / 18 (Path Tracer, 3.08 GB); 8 GB → 35 (7.54 GB) /
      31 (7.22 GB). Not verified: an actual GPU out-of-memory failure (can't be provoked
      safely); the panel's look (checked by code, not on screen). Open: switching to a
      costlier engine after a load isn't re-checked. Tests: 4 unit (budget), 1 world, CLI
      and project-file cases, 1 GPU, 1 opt-in real-save.
- [x] 4. **Far-terrain data** (world): `aktis_world::lod`: per-column top height, top block
      and water from `Heightmaps` + the top section, LOD levels 2/4/8/16 blocks per column,
      read in parallel. *Verify:* handmade chunk NBT tests; on the real save the columns
      match the top block of the full `BlockGrid`; time and memory for the whole save.
      *Done (2026-12-01):* `aktis_world::lod` (`FarArea`, `FarTerrain`, `Column`,
      `World::load_far`): `MOTION_BLOCKING` / `OCEAN_FLOOR` plus the two blocks each column
      points at (borrowed NBT data), a block scan for chunks without heightmaps, levels by
      ring (L0 1–16 … L4 beyond 240 chunks outside the detail area) keeping the highest
      column, regions in parallel with states interned in region order. Real saves:
      within radius 15 of spawn every level-0 column matches the block grid (`Test` and
      `Test2`, 246 016 columns each, 0 mismatches). Whole `Test` save 0.13 s, 4.8 MiB;
      D 8 / far 64 around spawn 6.4 MiB; far 512 0.22 s (missing region files skipped
      without per-chunk checks; 1.14 s before). No disk cache needed (threshold 5 s). Not
      covered: a real save without heightmaps (only the handmade chunk). Tests: 5 unit,
      2 opt-in real-save.
- [x] 5. **Far-terrain colours** (render): mean top-face colour per block state, tinted.
      *Verify:* handmade texture tests.
      *Done (2026-12-01):* `aktis_render::lod::LodPalette` (`build_for(&MeshAssets,
      &BlockStates)`): topmost up-facing quads' coverage-weighted linear mean × tint;
      fluids from their still texture × tint; waterlogged plants without an up face use
      water; models without an up face use all faces; grey without a model or texture.
      Found on `Test2`: snowy grass came out grey (its top is the untinted grass texture,
      hidden in game by a snow layer the heightmap skips), so `snowy=true` states use the
      snow colour. Real saves: grass `#526D30`, water `#29509F`, sand `#DBD0A4`, snow
      `#F9FEFE`; only chests stay grey. Tests: 2 unit, 1 opt-in real-save.
- [x] 6. **Far terrain in the preview** (render, app): LOD rings meshed as block columns
      beyond the detail radius, no overlap or gap at the edge; Project panel Detail radius
      + Far radius, `--far-radius`. *Verify:* GPU test on a generated world (no gap at the
      edge); screenshot of `Test` at far radius 128.
      *Done (2026-12-01):* `aktis_render::lod::mesh_far` (tops merged along rows, walls to
      the lowest neighbour, non-far neighbours count as y −64, water floor + translucent
      surface + sides, region tiles with a 12-byte vertex), `PreviewRenderer::upload_far`
      with two pipelines; `FarTerrain::from_chunks`; the app loads far terrain beyond the
      (possibly lowered) detail radius into the grid's states, meshes it with the preview
      geometry, Project panel Detail radius + Far radius (64), `--far-radius`,
      `far_radius` in project files (missing = 0), Loaded box row, far terrain in the
      memory estimate (160 B per column). Found in the screenshots: a light seam at the
      detail edge's water, from boundary water dipping (cells past the selection counted
      as air; now ignored, for every engine) and far water sitting 1/9 block too high
      (now at the detail mesh's 910/1024). `Test` D 8 / far 128: 823 k columns in 142 ms,
      839 k quads in 218 ms, 43 MiB GPU, frame 2.7 → 3.0 ms; app peak 1.4 GB (estimate
      2.1 GB). Not done: path tracer / shader packs (tasks 7, 8). Tests: 5 mesh, 1 GPU,
      budget/CLI/project-file cases, `preview_real.rs` far options.
- [x] 7. **Far terrain in the path tracer** (pt): heightfield traced beyond the near grid
      (min/max mip walk), sun shadows. *Verify:* GPU test: albedo matches the preview;
      ms per pass.
      *Done (2026-12-01):* `aktis_pt::far::FarField` (one `u32` storage buffer: max tops
      per 8 × 8 chunks and per chunk, chunk entries, 8-byte columns; binding 14, the 8th
      storage buffer) with a CPU reference walk checked against brute force (800 random
      rays); `trace_far` / `trace_scene` in `trace.wgsl` for every ray; far hits carry a
      made-up flat quad (`FLAT_BIT`, `FAR_WATER_BIT`) so materials, water, shadows and the
      views work unchanged. GPU: albedo matches the preview on a generated ring (0.05 % of
      pixels differ); a far wall shadows the detail floor. App: the field is built with the
      path-tracer geometry and uploaded after it; the estimate's far column cost 160 →
      176 B. `Test` D 8 / far 128: 6.8 MiB; path view 2 bounces 6.5 → 12.0 ms/spp with
      far terrain filling the horizon (more rays hit terrain and bounce). The design's
      "GPU textures with a min/max mip pyramid" became one buffer with max tops (the
      minimum is always the −64 bottom). Tests: 2 unit, 2 GPU, `pt_real.rs` far option.
- [x] 8. **Far terrain in shader packs** (sp): `dh_terrain`/`dh_water` with the `dh*`
      uniforms when the pack has them, else `gbuffers_terrain`. *Verify:* handmade pack
      test; BSL and Complementary screenshots.
      *Done (2026-12-01):* choices (maintainer): emulate Iris + Distant Horizons fully;
      packs without `dh_*` programs show no far terrain. `Environment::distant_horizons`
      defines `DISTANT_HORIZONS` for every program (the app recompiles when it changes);
      `dh_terrain` / `dh_water` roles with their own depth buffer (`dhDepthTex1`,
      `dhDepthTex0`), `dh*` uniforms (`dhNearPlane` 16, `DrawKind::Distant`), the patcher
      supplies `dhMaterialId` (location 5 over the `entity` bytes), `geometry::dh_material`
      and `FarPackMesh` from the preview's far quads (which now record a state per quad).
      Found in the BSL and Complementary screenshots: (1) BSL hides far terrain within `far`
      and detail terrain beyond it, so with an off-centre camera far terrain went missing —
      `far` is now the distance to the detail area's nearest edge while far terrain is drawn,
      and the far mesh also covers the detail area (`FarTerrain::with_detail_area`, columns
      scanned from the grid), as Distant Horizons does; (2) far water is depth-tested against
      the detail area through a depth merge in the far projection. `Test` D 8 / far 128:
      both packs build with no problems, 164 MiB of far vertices, BSL 6.0 → 8.2 ms per frame;
      app peak 2.3 GB (estimate 2.6 GB with the Shader Pack far column cost, now per engine:
      120 / 140 / 460 B). Not done: `dh_shadow`. Found on the way (pre-existing since M7,
      not fixed here): the app's saved state never decodes because the timeline's `in`/`out`
      are read as RON options. Tests: 1 GPU (handmade DH pack), 2 world, macros and budget
      cases, `pack_real.rs` far option.
- [x] 9. **Re-centring** (app): when the camera leaves the detail area, load the new one in
      the background and swap it in; far terrain stays. *Verify:* unit tests for the
      trigger; flying across the save by hand.
      *Done (2026-12-01):* `loader::recentre_target` (camera chunk more than max(D/2, 2)
      chunks from the centre's) and `App::maybe_recentre`: the same request centred on the
      camera, camera kept, old world shown until the swap; not while loading, playing back,
      rendering the queue or a job, or with a custom Centre; a failed re-centre isn't
      retried in the same chunk; Loaded box Centre row. Flight east across `Test` (D 8,
      far 128): a re-centre every 80 blocks, 0.38–0.46 s each (opt-in
      `real_world_recentring_flight`). Not verified: flying by hand in the app (for the
      smoke test, task 10). Tests: 1 unit, 1 opt-in real-save.
- [x] 10. **Close M8**: numbers, docs pass, smoke-test rows. *Verify:* smoke test on macOS
      (and Windows if possible).
      *Done (2026-12-01):* numbers in `far-terrain.md` → "M8 results". At radius 64 in the
      app: Preview 2.8 / 5.3 GB, Path Tracer 6.4 / 11.3 GB, BSL 6.5 / 8.2 GB steady / peak
      (before M8: 14 / 20 GB). At detail 16 / far 256 (967 k far columns): Path Tracer
      1.4 / 4.1 GB, BSL 2.8 / 4.8 GB. Found while measuring: a world opened without a
      centre loads around spawn even when the timeline keys the camera elsewhere, so it
      re-centres and loads twice (both under 1 s); left as an open question. Docs pass:
      `far-terrain.md` Working (task table; the "planned" leftovers and the far-columns
      residency row fixed; shader packs' far columns under the detail area noted),
      `overview.md` (M8 no longer planned). Smoke-test rows 30–35 added; they passed on
      macOS (maintainer, 2026-12-01). Not run: anything on Windows.

M8 closed on 2026-12-01 (maintainer: all defaults). Smoke-test rows 30–35 passed on macOS
(maintainer, 2026-12-01), including flying by hand for task 9. Open: Windows (DX12/Vulkan)
smoke tests for M8 (far terrain in all three engines, the budget's
RAM query). Open questions in `far-terrain.md`: re-centring reuses no overlap, the first
load ignores a keyed camera, `dh_shadow` programs aren't run, discrete-GPU memory isn't
counted on its own.

Out of scope for M8: chunk-by-chunk streaming, hiding unseen cave faces, a disk cache for
far tiles (unless task 4 needs it), overhangs and caves in far terrain, far entities.

## M9: Projects & workspaces (done)

Goal: the app opens on a Home screen of recent projects; a project is created as an Image or
a Video project, each with its own workspace layout and features, and a canvas size chosen
at creation and changeable in the workspace. Design: ADR 0022 and
[app.md → Projects and workspaces](subsystems/app.md#projects-and-workspaces-m9-design);
format in [scene.md → Project format 2](subsystems/scene.md#project-format-2-m9).

Decisions (maintainer, 2026-12-01, all defaults): a project is a folder `<Name>.aktis/`;
mode is fixed, switching is "Save a copy as …"; the world is optional in the New Project
dialog; autosave to a recovery file and ask on quit and on going Home; fixed layouts (no
`egui_dock`); one project open at a time; the Image render history keeps the last 20 renders
plus pinned ones; the vertical FOV stays fixed when the canvas changes.

- [x] 1. **Design** (docs): ADR 0022, M9 here, "Projects and workspaces" in `app.md`,
      "Project format 2" in `scene.md`, glossary. *Verify:* docs read correctly and agree
      with each other.
      *Done:* 2026-12-01. Choices made while writing (flagged, open questions in
      `app.md`): the render queue becomes per project and is saved in the project folder;
      format-1 files open with mode Video when their timeline has keys, else Image; a
      saved format-1 file becomes a folder beside it, the old file left alone; Preview
      scale is app-wide.
- [x] 2. **Project format 2** (app, scene): `[project] mode`, `[canvas]`, format 2,
      reading format 1 (migration table in `scene.md`), the project folder (create, open,
      atomic save, `thumbnail.png`), the recent-projects list and the Minecraft library in
      `app.ron`. *Verify:* round-trip and migration unit tests; old saved state seeds the
      library.
      *Done:* 2026-12-01. `project_file.rs` (format 2, `ProjectMode`, `View`,
      `normalized`), `project_dir.rs`, `recent.rs` (`Recents`, `Library`); File menu: Open…
      picks a folder, Open Project File… a `.toml`, Save writes folders (a format-1 file
      becomes a folder beside it). In memory the canvas is still `OutputSettings`
      width/height (task 6 renames it). Queue snapshots are always Video projects, so
      jobs keep their timeline and output. Tests: 10 new (format-2 round trips, Image
      projects dropping timeline/output, format-1 migration, job snapshots staying Video,
      folder save/locate/refusal, legacy folder names, thumbnail box filter, recents order
      and cap, entries, library seeding from 0.1.0 saved state) plus odd Image canvases in
      `output.rs`; 591 workspace tests pass. Interim, until task 8: Image
      projects open in today's layout and don't save timeline edits (a note says so).
      Smoke-test rows 36–38 added; not run by hand yet.
- [x] 3. **App shell** (app): `Screen` (Home / Workspace), a shared `Session` (world,
      engines, loader, job runner), `app.rs` split into `home/` and `workspace/{common,
      image,video}`; today's layout becomes the Video workspace. *Verify:* no visible
      change in a Video project; all tests pass.
      *Done:* 2026-12-01. `app.rs` (3 853 lines) became `app/mod.rs` (struct, `Session`,
      `Screen`, start-up, saved state), `app/session.rs`, `app/home.rs` and
      `app/workspace/{mod,file,panels,viewport,video}.rs`; no file over ~1 000 lines. Session
      fields: GPU and render state, the three engines, viewport, world, loads, mesh task,
      denoiser, job runner, encoder. Changes from the plan (flagged): "common" became
      `file`, `panels` and `viewport`; `image.rs` waits for task 8; File › Home shows a
      simple recent-projects list so the screen switch can be tried before task 4 (the
      app still starts in the workspace). Methods only moved; no behaviour change besides
      File › Home. fmt, clippy, `cargo doc` and 591 tests clean. Smoke row 39 added; not
      run by hand.
- [x] 4. **Home screen** (app): New Image / New Video / Open…, recents grid and list with
      thumbnail, mode badge, canvas, world and date; search, mode filter, sort; card menu
      (Open, Reveal, Duplicate, Rename, Remove from recents, Move to Trash); missing
      projects greyed with Locate…; drag and drop; the Minecraft library settings.
      *Verify:* unit tests for the recents list (order, cap, missing); smoke-test rows.
      *Done:* 2026-12-01. `app/home/mod.rs` and `app/home/library.rs`; the app starts on
      Home (a world on the command line skips it), with the last session as the Continue
      card. Decisions (maintainer, all defaults): `trash` crate for Move to Trash; `image`
      added to the app for thumbnails; New Image / New Video open an untitled project of
      that mode at 1920 × 1080 until task 5; Rename keeps the open project open, Move to
      Trash is greyed for it, Duplicate names "<name> copy" (then "copy 2" …); sort by Last
      opened or Name only; the library page lists install folders and added packs, and the
      Project panel keeps its controls for now. Tests: 5 new (recents remove/replace,
      filter and sort, dates, duplicate and rename, and `HomePrefs` in the saved-state
      round trip); 595 workspace tests pass. Start-up checked with an empty home folder
      (Metal, no errors); the screen itself not checked by hand: smoke rows 40–43 open.
- [x] 5. **New Project dialog** (app): mode tabs, per-mode presets, width × height with
      aspect lock and orientation swap, fps and duration (Video), name and location,
      optional instance and world, "Start from" another project. *Verify:* unit tests for
      presets, even sides and names; smoke-test rows.
      *Done:* 2026-12-01. `new_project.rs` (values and rules) and
      `app/home/new_project.rs` (the dialog, Create). File › New… and Cmd/Ctrl-N open it
      too; the old New (an untitled copy of the view) is gone. Choices made while building
      (flagged): Create writes the folder at once and opens it; the world pickers start at
      the Project panel's instance and world; a new project on the world already shown
      starts from the current camera, on another world the load places it; long aspect
      ratios show as decimals ("2.39:1"); duration 0.5–3 600 s. Tests: 4 new (presets per
      mode, canvas editing with lock and swap, names and what stops Create, `build` with
      and without Start from); 599 workspace tests pass. Start-up checked; the dialog not
      checked by hand: smoke rows 44–45 open.
- [x] 6. **Canvas** (app): header canvas chip and popover (presets, custom, lock, swap) as an
      undo step, fixed vertical FOV, Preview scale replacing Render size, frame guide and
      composition guides. *Verify:* tests for resize rules and undo; smoke-test rows.
      *Done:* 2026-12-01. `Canvas` split out of `OutputSettings` (`output.rs`; the
      project file's `canvas` field, queue specs and Recents read it), the header
      (`app/workspace/header.rs`: Home, name, mode badge, canvas chip and popover, Video's
      fps and length), canvas in the undo history, Preview scale (25/50/100 %) instead of
      Render size, composition guides and Video safe areas (`viewport.rs`). Choices made
      while building (flagged): the old Render size = Viewport is gone; Save PNG saves the
      preview size; the Output section (format, quality, ffmpeg) shows only for Video;
      safe areas are EBU R 95 (93 % / 90 %); 0.1.0 saved state takes the canvas from the
      open project file; engine and Render stay in the right panel until tasks 7–8. Tests:
      3 new (canvas undo keeps the FOV, guide lines and safe rects, preview sizes), the
      resize rules moved onto `Canvas` with the New Project tests covering them; 600
      workspace tests pass. Start-up checked; the header and popover not checked by hand:
      smoke rows 46–47 open.
- [x] 7. **Video workspace** (app): Animate page (transport bar under the viewport, ◆ key
      toggles in the Inspector, dope sheet, Library with Orbit…), Deliver page (output
      presets, destination, the per-project render queue, ffmpeg). *Verify:* existing
      timeline and queue tests; smoke-test rows for playback and a queued video.
      *Done:* 2026-12-01. Decisions (maintainer, all defaults): the Inspector with Camera,
      Light, Render and Post tabs (shared by both modes; ◆ in Video); the engine in the
      header, Render opens Deliver; the transport bar under the viewport (the timeline
      header keeps fps, duration, in/out); Camera moves with Orbit… in the left panel;
      Deliver presets Web / Small / Archive / Edit / Frames and the `exports/` destination;
      `queue.toml` written when the queue changes (progress at most every 2 s), an untitled
      project's queue in `app.ron`, the 0.1.0 queue handed to the open project once; the
      Video bottom panel is the timeline only; Image projects keep the old bottom tabs
      until task 8. Choices made while building (flagged): Image projects get the
      Inspector and the header's engine choice too (shared frame), without ◆; Exposure
      moved from the path-tracer controls to Post; the transport bar also shows on Deliver
      (to pick a still's frame); an untitled project with queued jobs counts as unsaved;
      a failed `queue.toml` write is logged, not shown. Tests: 3 new (queue file round trip
      and removal, any-property key navigation, output presets and destinations); 603
      workspace tests pass. Start-up checked; the pages not checked by hand: smoke rows
      48–50 open.
- [x] 8. **Image workspace** (app): Inspector, Views (camera bookmarks), Render Image to a
      target sample count in the background, Renders filmstrip (keep 20, pin), A/B compare
      slider, Export PNG. *Verify:* unit tests for the history (cap, pins, index file);
      smoke-test rows.
      *Done:* 2026-12-01. `app/workspace/image.rs` and `render_history.rs`; Image projects
      lose the timeline and render-queue tabs and the interim note. Choices made while
      building (flagged): Render Image runs as a hidden still job through the render queue
      (so it loads worlds and builds packs like any job), and an untitled project is
      saved first; besides Cancel, **Stop** keeps the path tracer's image as far as it got
      (marked "stopped"); renders deleted from the strip go to the Trash; compare is A =
      the shown render, B = the one right-clicked, fitted to A's size; views have no
      picture yet and aren't undo steps. Tests: 2 new (history numbering, cap and pins;
      index round trip skipping files deleted by hand); 605 workspace tests pass. Start-up
      checked; the workspace not checked by hand: smoke rows 51–53 open.
- [x] 9. **Autosave and recovery** (app): `.autosave.toml` every 30 s while dirty, Save /
      Don't Save / Cancel on Home and quit, recovery offer on open. *Verify:* unit tests
      for dirty tracking and recovery choice; smoke-test rows.
      *Done:* 2026-12-02. Decisions (maintainer, all defaults): Home keeps the project
      open (no question; ADR 0022 addendum); quitting asks Save / Don't Save / Cancel; the
      last project reopens from its file instead of the `app.ron` session; autosave every
      30 s while dirty to `.autosave.toml` (untitled: `untitled.autosave.toml` in the
      settings folder), deleted on Save, Don't Save and Discard; Recover / Discard when the
      autosave is newer than the file. Choices made while building (flagged): older
      single files don't autosave until saved as folders; an untitled session from before
      task 9 is restored once (`autosave_era`); the 0.1.0 queue migration still works when
      the project reopens from its file; recovery dates read "5 min ago" (no time-zone
      crate). Also fixed: M9 controls drew empty boxes for ⌂ ▶ ▾ 🔗 ⟲ ✕ ⋯ ▦ ☰ (the build's
      egui fonts have no emoji fonts); they're words now. Tests: 2 new (autosave timing
      and the same state not written twice; recovery only for a newer autosave, paths);
      607 workspace tests pass. Start-up checked (no font warnings on Home); quitting
      and recovery not checked by hand: smoke rows 54–56 open.

After task 9 (maintainer, 2026-12-02): `egui`'s `monochrome_emoji_fonts` feature turned
on, so the 0.1.0 controls' symbols (pack list ⏶ ⏷ ✕ ⚠, shader-pack ✕) draw again; the
queue's ▲ ▼, which no bundled font has, became ⏶ ⏷.

M9 tasks 1–9 are built (2026-12-02). Smoke-test rows 36–56 passed on macOS (maintainer,
2026-12-02).

M9 closed on 2026-12-02 (maintainer). Open: the Windows (DX12/Vulkan) smoke tests for
rows 36–56. Leftovers, moved to the planned milestones (now M21): a picture per view, undo for view edits, the
`.aktis` folder as a macOS document package, and the out-of-scope list below.

Out of scope for M9: dockable panels, several open projects, Image variants (one view at
several times of day), 360° panoramas, tiled rendering beyond the GPU's texture limit,
project templates, JPEG/EXR export.

## M10: Biomes & world look (done)

Goal: grass, leaves and water take their biome's colour, blended across biome edges, in every
engine and in far terrain.

Decisions (defaults in brackets):
1. Colour source: the pack's `colormap/grass.png`, `foliage.png` and `dry_foliage.png`, looked
   up by each biome's temperature and downfall, plus the fixed colours and modifiers of some
   biomes (swamp, badlands, dark forest). [Colormaps plus a built-in table of biome climate
   values and modifiers, with the save's datapack biomes read when present]
2. Blend radius. [2 blocks, setting 0–7, as in-game]
3. Where blended colours live: per vertex in the mesh, or a 3D biome texture on the GPU.
   [Per vertex: the tint is already a vertex attribute]
4. Shader packs: give them the biome colour through the vertex colour, like the game. [Yes]

Answers (maintainer, 2026-12-03, all defaults; Decision 1's default changed before asking,
because the 26.3 client jar holds every biome's climate and colours in
`data/minecraft/worldgen/biome/*.json`):

1. Biome files from the jar, the save's datapacks (`datapacks/*`, zip or folder) on top;
   grass, foliage and dry foliage from the stack's colormaps by temperature and downfall
   unless the biome fixes the colour; only the `dark_forest` and `swamp` modifiers are code
   (swamp: our own noise picks between the game's two colours, not bit-exact). Unknown
   biomes read as plains. No built-in climate table.
2. Blend radius 2, setting 0–7, a horizontal square at the block's height; saved as
   `[world] biome_blend`.
3. Per vertex (the vertex format is unchanged).
4. Shader packs get the colour through the vertex colour.
5. No seed-based biome jitter: the nearest 4×4×4 cell, smoothed by the blend.
6. The shader-pack `biome`, `temperature` and `rainfall` uniforms follow the biome at the
   camera (plains outside the detail area).
7. Path-traced water absorbs by the tint of the surface the ray entered.
8. Far terrain: one biome per column, at the column's top block, unblended.
9. Unknown blocks (no blockstate file) are marked by default with a magenta-black full
   opaque cube; `[world] unknown_blocks = "mark" | "hide"`, a Mark/Hide toggle in the
   project panel's World section.
10. The player: `level.dat` `Data.Player`, else the newest `playerdata/*.dat`; the camera at
    eye height (feet + 1.62) with the player's yaw and pitch; the button is disabled (with a
    tooltip) when the player is in another dimension.
11. A player outside the detail area: move the camera and use M8's re-centring; no
    "Player" world-centre choice.
12. `session.lock` held (std `File::try_lock`) → a one-line note in the World section; the
    world is still read, never written.
13. Live reload: off by default, `[world] watch`; region-file change times polled every
    2 s (no `notify` crate); only saved chunks in the detail area are read again and
    re-meshed, engines restart accumulating; far terrain isn't refreshed; paused during
    video and queue renders.

- [x] 1. **Biome reading** (world): decode the 4×4×4 biome palettes of 1.18+ sections into the
      `BlockGrid`; `World::load_far` keeps one biome per column. *Verify:* generated-chunk tests
      (single-value and packed palettes); a real save shows the expected biome at known spots.
      *Done:* `BiomeMap` in the grid (both loaders), one biome per far column; fixture and
      `world_real.rs` checks (Test: forest, beach, river…; Test2: snowy biomes).
- [x] 2. **Biome colours** (assets): colormap sampling, built-in climate table, special biomes,
      datapack biomes (`data/<ns>/worldgen/biome/*.json`). *Verify:* unit tests against
      handmade colormap PNGs.
      *Done:* `BiomeColors` from the jar's biome files and datapacks (no built-in table, see
      answer 1); unit tests plus `biome_real.rs` on the 26.3 jar (67 biomes).
- [x] 3. **Blended tints in meshing** (render): grass, foliage, dry foliage and water tint
      indexes take the blended colour; blend-radius setting in the load request (Apply
      rebuilds). *Verify:* a two-biome fixture has a smooth gradient over the radius; radius 0
      gives hard edges.
      *Done:* `BiomeTinting`, summed-area blend per section; `[world] biome_blend`; Apply
      rebuilds from reused blocks.
- [x] 4. **Engines and far terrain** (pt, sp, render): the path tracer and shader packs read
      the new tints; the far-terrain palette is tinted per column. *Verify:* GPU test: the same
      grass block renders a different colour in two biomes; the far edge matches the detail
      area.
      *Done:* `grass_takes_its_biomes_colour` GPU test; far palette `color_in` per column;
      path-tracer far field 3 words per column (water tint); shader-pack biome uniforms.
      Far edge vs. detail area: checked in the maintainer's smoke test.
- [x] 5. **Hide or mark unknown blocks** (render, app) *(Chunky: hideUnknownBlocks)*: blocks
      without a model draw as a magenta-black cube (default) or are hidden; a count in the
      Loaded box. *Verify:* fixture with an unknown block state.
      *Done:* Mark/Hide (`[world] unknown_blocks`), Unknown row in the Loaded box.
- [x] 6. **Camera to player** (world, app) *(Chunky: PlayerEntityData)*: read the player's
      position and look from `level.dat` / `playerdata`; a "To player" button in the Camera
      tab. *Verify:* unit test on a generated `level.dat`.
      *Done:* `World::player`, "To player" in the Camera tab; generated `level.dat` and
      `playerdata` tests.
- [x] 7. **Open-world warning and live reload** (world, app) *(Chunky: MCRegionChangeWatcher;
      [world.md](subsystems/world.md#open-questions))*: warn when `session.lock` shows the game
      has the world open; optional watching of region files that reloads changed chunks in
      the detail area. *Verify:* a test rewrites a region file and the changed chunk is
      reported; by hand with the game running.
      *Done:* `session_locked` note, `RegionWatcher` + `World::reload_chunks`, Live reload
      (`[world] watch`, 2 s polls); region-rewrite and reload tests. By hand with the game
      running: checked in the maintainer's smoke test.

M10 closed on 2026-12-03 (maintainer): reviewed and smoke-tested on macOS. Smoke-test rows
57–61 were written afterwards from that test, for the Windows run. Open: the Windows
(DX12/Vulkan) smoke test (rows 57–61, M23). Leftovers, moved to the planned milestones:
live reload that re-meshes and uploads only the changed sections and refreshes their far
columns (M22 task 5; M10 re-meshes the whole detail area), and biomes of 1.13–1.17 chunks
(M18 task 7). Open questions with accepted defaults stay in the subsystem docs: per-block
rather than per-vertex blending (`render-core.md`), unblended far biomes
(`far-terrain.md`), swamp patches and disabled datapacks (`assets.md`).

Out of scope for M10: seed-based biome jitter (answer 5), blended far-terrain biomes
(answer 8), file-system events instead of polling (answer 13).

## M11: Camera & lens (done)

Goal: photographic camera controls and non-pinhole projections in the path tracer, all
animatable where it makes sense.

Decisions:
1. Lens model: thin lens with aperture (f-stop or radius in blocks) and focus distance. [Radius
   in blocks, like Chunky; show an f-stop equivalent later if asked]
2. Projections in the preview and shader packs: they draw only pinhole (and orthographic,
   which a raster can do); other projections show the path tracer only, with the pinhole
   preview while moving. [Yes]
3. Panorama canvas: 360° projections set the canvas to 2:1 (or 1:1 for stacked stereo) when
   chosen. [Yes, with a note]
4. Motion blur: shutter angle per frame, sampled across the frame's time in the path tracer.
   [Shutter angle, default 180°, Video projects only]

Answers (maintainer, 2026-12-03, all defaults):

1. Thin lens: `camera.aperture` = lens radius in blocks, `camera.focus_distance` in blocks
   along the view direction. No f-stop field.
2. The preview and shader packs draw pinhole (with lens shift) and orthographic; other
   projections are path tracer only, with the pinhole preview while moving.
3. Choosing a 360° projection sets the canvas to 2:1 (stacked stereo 1:1), with a note.
4. `[output] shutter_angle`, default 180°, Video projects only, not animatable.
5. File shape: `camera.projection` = `perspective` (default) | `orthographic` | `fisheye` |
   `stereographic` | `equirectangular` | `panoramic_slot` | `ods_left` | `ods_right` |
   `ods_stacked`, plus flat optional fields `aperture`, `aperture_shape`, `focus_distance`,
   `shift_x`, `shift_y`, `ortho_height`, `eye_separation`. One ADR for the camera model
   (ADR 0025).
6. Tracks: aperture, focus distance, shift, orthographic height, eye separation.
   Projection and aperture shape aren't keyed.
7. `fov_y` is the vertical field of fisheye and stereographic; panoramic slot keeps it
   vertical and covers 360° across; equirectangular and ODS ignore it.
8. Orthographic size is the view **height** in blocks (`ortho_height`), like `fov_y`.
9. Orthographic rays start on the camera's plane (behind it is cut away).
10. Isometric presets at 35.26° ("Isometric").
11. Lens shift in fractions of the image height, both axes (`shift_y` 0.5 = up by half).
12. Aperture masks: PNG only, copied into the project folder (`lens/`), greyscale,
    resampled to 256².
13. Click to focus: "Pick" in the Camera tab, then click in the viewport, Esc cancels.
    Changed during task 2 (maintainer): the app doesn't keep the quad grid on the CPU
    (ADR 0020), so the pick steps through the kept `BlockGrid` (whole blocks).
14. Motion blur: `FrameInput` carries 8 camera snapshots across the shutter; the path tracer
    picks a time per sample and interpolates linearly. Only the camera moves.
15. See 4.
16. Eye separation 0.065 blocks; stacked = left eye on top.
17. `[[views]]` keep the lens fields; missing ones take the defaults.
18. All tasks in one run, uncommitted, a commit message per task; stop after task 1 for a
    check of the scene fields and ADR.

- [x] 1. **Depth of field** (scene, pt, app) *(Chunky: Camera dof / subjectDistance)*: thin
      lens in ray generation; `camera.aperture` and `camera.focus_distance`, both animatable.
      *Verify:* GPU test: a block at the focus distance stays sharp, one far behind blurs;
      aperture 0 equals today's image.
      *Done:* `CameraRig::lens_ray` + WGSL `camera_ray` (concentric disk, no extra random
      numbers at aperture 0); tracks `camera.aperture`, `camera.focus_distance`; Lens section
      in the Camera tab; views keep the lens; ADR 0025. GPU test
      `depth_of_field_keeps_the_focus_plane_sharp_and_blurs_behind`.
- [x] 2. **Click to focus** (app) *(Chunky)*: a picker in the Camera tab sets the focus
      distance from the hit under the cursor (CPU traversal). *Verify:* unit test with the CPU
      traversal on a fixture.
      *Done:* `BlockGrid::pick` (block DDA, answer 13) and `focus::pick_focus`; Pick in the
      Camera tab, crosshair, Esc cancels; unit tests on handmade grids.
- [x] 3. **Aperture shapes** (scene, pt) *(Chunky: ApertureShape)*: circle, hexagon, pentagon,
      star, gaussian, or a user-picked mask image, sampled by importance. Shapes are generated
      in code, not taken from Chunky's images. *Verify:* the bokeh of a point light takes the
      chosen shape.
      *Done:* `aktis_pt::lens::LensMask` (shapes rasterized in code, 2D CDF texture at
      binding 15), `camera.aperture_shape` / `aperture_mask`, Shape and Image in the Camera
      tab, images copied into `lens/`; GPU test `bokeh_takes_the_aperture_shape`.
- [x] 4. **Lens shift** (scene, pt, render) *(Chunky: ShiftProjector)*: horizontal and
      vertical shift, so tall buildings keep vertical lines; in all engines (it's an
      off-axis projection). *Verify:* camera-matrix unit tests; shift 0 unchanged.
      *Done:* `camera.shift_x` / `shift_y` (tracks), `CameraRig` shift and
      `camera::shift_matrix` (preview, path tracer, shader packs incl. `dhProjection`);
      Shift X/Y in the Camera tab; rig, shader-pack and GPU tests.
- [x] 5. **Orthographic projection** (scene, pt, render, sp) *(Chunky: ParallelProjector)*:
      view width in blocks; isometric presets (NE, NW, SE, SW at 30°) in the Camera tab.
      *Verify:* parallel edges stay parallel in a GPU test; presets give the expected angles.
      *Done:* `camera.projection` and `camera.ortho_height` (view height, answer 8; a
      track); `CameraRig::ray` and `camera::ortho_reverse` (rays from the camera's plane,
      answer 9) in the preview, path tracer (`pinhole_ray`) and shader packs; Projection,
      Height and Isometric NE/NW/SE/SW (35.26°, answer 10; `iso.rs`) in the Camera tab; GPU
      test `orthographic_keeps_parallel_edges_parallel`, preset and rig unit tests.
- [x] 6. **Wide projections** (pt) *(Chunky: Fisheye, Stereographic, Panoramic,
      PanoramicSlot projectors; roadmap M9 "360° panoramas")*: fisheye, stereographic,
      equirectangular 360°, panoramic slot. *Verify:* direction-mapping unit tests per
      projection (centre, edges, poles).
      *Done:* `Projection::{Fisheye, Stereographic, Equirectangular, PanoramicSlot}`
      (`fov_y` as in answer 7); `CameraRig::ray` → `Option` with `wide_dir`, mirrored by the
      WGSL `wide_dir`; no lens or shift; the raster engines draw a perspective stand-in
      (`raster_fov_y`, ≤ 110°); 360° sets the canvas to 2:1 with a note (answer 3). Unit
      tests per projection and GPU test `wide_projections_match_the_shared_camera`.
- [x] 7. **VR stereo** (pt) *(Chunky: ODS projectors)*: omni-directional stereo left, right
      and both eyes stacked, with eye separation. *Verify:* unit tests: the two eyes differ by
      the separation at the horizon and meet at the poles.
      *Done:* `Projection::{OdsLeft, OdsRight, OdsStacked}` and `camera.eye_separation`
      (0.065, a track; answer 16); `CameraRig::ods_ray` (offset × cos(latitude)) mirrored by
      the WGSL `ods_ray`; VR left/right/both and Eye gap in the Camera tab, canvas 2:1 or
      1:1 (`Canvas::with_ratio`); rig unit tests and the VR cases of
      `wide_projections_match_the_shared_camera`.
- [x] 8. **Motion blur** (pt, render, app) *(M7)*: rays at random times within the shutter,
      camera from the timeline at that time. *Verify:* a moving-camera test frame blurs along
      the motion; a still camera is unchanged.
      *Done:* `[output] shutter_angle` (default 180°, Video only, answer 4);
      `FrameInput::shutter` with `SHUTTER_SAMPLES` (8) cameras centred on the frame
      (`playback::shutter`, answer 14); the WGSL `set_camera` picks a time per sample and
      interpolates linearly; Shutter on the Render tab, shown in the viewport; GPU test
      `motion_blur_smears_along_the_motion_and_a_still_camera_is_unchanged`.

M11 closed on 2026-12-03 (maintainer): reviewed and smoke-tested on macOS. Smoke-test rows
62–69 were written afterwards from that test, for the Windows run. Open: the Windows
(DX12/Vulkan) smoke test (rows 62–69, M23). No other leftovers. Open questions with accepted
defaults stay in the subsystem docs: shader packs drawn through an orthographic camera
(`shader-packs.md`) and motion blur moving only the camera (`animation.md`).

Out of scope for M11: an f-stop field or display (answer 1), wide and VR projections in the
preview and shader packs, which draw a perspective stand-in (answer 2), depth of field and
lens shift for the wide and VR projections, and motion blur of anything but the camera
(answer 14).

## M12: Sky & atmosphere (done)

Goal: a physically based sky with real twilight, image-based skies, clouds and richer fog.

Decisions:
1. New default sky: keep Preetham, or switch to Nishita for new projects. [Nishita for new
   projects; old files keep Preetham]
2. Nishita on the GPU: bake a sky lookup texture when the sun moves. [Yes, 256×128,
   rebuilt on sun change]
3. HDRI formats: `.hdr` (Radiance) and `.exr`. [Both; needs an image dependency check]
4. Clouds: from the pack's `environment/clouds.png` as flat boxes like the game, or volumetric
   noise. [Game-style boxes, volumetric later]
5. Night sky: moon from the pack's moon phases texture and procedural stars. [Yes]

Answers (maintainer, 2026-12-03, all defaults):

1. New projects get Nishita (shown as "Physical"); files without `sky.model` keep Preetham.
2. A 256×128 lookup table (elevation × azimuth from the sun), baked on the **CPU** (the
   function the CPU tests use, a few ms) whenever the sun's altitude or the haze changes,
   sampled on the GPU.
3. `.hdr` and `.exr`, through the `image` crate's `hdr` and `exr` features.
4. Game-style cloud boxes from `environment/clouds.png`; volumetric later.
5. Moon from the pack's moon-phase texture, procedural stars.
6. See 2.
7. Nishita reuses Haze (`sky.turbidity`, Mie density × `(turbidity − 1)/2`) and Sky
   intensity; its sun colour comes from its own transmittance, scaled so an overhead
   turbidity-3 sun is still π.
8. File format: `[sky] model = "preetham" | "nishita" | "hdri" | "skybox" | "solid" |
   "gradient"` with sub-tables, plus `[clouds]`, `[[fog.layers]]` and `[night]`; every field
   optional, project format stays 2. One ADR for the sky models (ADR 0026).
9. Path tracer: everything. Preview: the chosen sky as its background (Nishita table, maps,
   gradient), clouds as simple boxes, layered fog in its plain fade. Shader packs keep their
   own sky and clouds; they get the sun/moon direction, `moonPhase` and `worldTime`.
10. Sky maps are copied into a project `sky/` folder, stored as `Rgba16Float`, downscaled
    to the device's largest texture.
11. Skybox: six pickers plus "Choose folder…" finding `px/nx/py/ny/pz/nz` or
    `right/left/top/bottom/front/back`.
12. Transparent background: only camera rays that miss get alpha 0 (bounces still see the
    sky); alpha = 1 − transmittance with fog; the denoiser keeps the alpha; checkerboard in
    the viewport; Video: PNG sequences and ProRes 4444 only, disabled with a note for
    H.264/H.265.
13. Sun position Manual | From time: latitude, longitude, date as plain fields, Time (hours)
    keyable and driving altitude and azimuth.
14. Moon opposite the sun; phase 0–7 (from the date in From time); full-moon brightness
    ~1/400 of the sun (artistic) with a Moon brightness slider; a faint night-sky glow.
15. Procedural stars fading in as the sun goes from −6° to −12°; one Stars slider.
16. Clouds off in new projects; height 192, 12×12×4 blocks per texel, translucent white,
    tiled to ~2048 blocks; height and X/Z offset keyable.
17. `sun.seen_intensity`, `sky.seen_intensity` (default 1) and `sun.draw_disc` (default
    true), for every sky model.
18. Gradient editor: 2–8 stops over elevation −90°…90°, linear colours, not keyable.
19. Keyable: time of day, cloud offset and height, HDRI yaw, seen and lighting intensities;
    model and paths step.
20. The Light tab gets sections Sun, Sky, Clouds, Night, Fog.
21. Order 1, 6, 4, 5, 2, 3, 7, 10, 8, 9; one commit message per task, all in one run.

- [x] 1. **Nishita sky** (scene, pt, render, sp) *(Chunky: NishitaSky; [path-tracer.md](subsystems/path-tracer.md#open-questions) "Preetham twilight")*:
      single-scattering Rayleigh + Mie atmosphere, sky model choice in the Sky tab. *Verify:*
      CPU tests: zenith bluer than horizon at noon, reddened horizon at sunset, dark at −10°.
      *Done:* the sky models moved to `aktis_render::sky` (shared with the preview);
      `sky::nishita` bakes the table (Rayleigh, Mie, ozone; 48 view × 8 light steps, rows in
      parallel); `NishitaCache` rebakes only on a new altitude or haze. The path tracer
      samples it from binding 16 (`sky_mode.x` = 1); the preview draws it behind the world
      (`sky::background`; Preetham keeps the flat clear colour). Light tab: Sky › Model
      (Physical, Preetham). CPU tests as asked (at −10° the horizon below the sun keeps a
      glow under 0.5 % of noon); GPU tests: path tracer and preview against the CPU table.
- [x] 2. **HDRI skymaps** (scene, pt, app) *(Chunky: SKYMAP_EQUIRECTANGULAR /
      SKYMAP_ANGULAR; path-tracer.md "HDR skymaps later")*: equirectangular and angular
      (light probe) maps with yaw, pitch, roll and mirror; importance sampling from a 2D CDF
      (Chunky samples them uniformly). *Verify:* a small handmade HDR with one bright spot
      lights the scene from that direction; noise lower than uniform sampling at equal spp.
      *Done:* `sky.model = "hdri"` with `[sky.map]` (path, projection, yaw keyable, pitch,
      roll, mirror); `image` gains `hdr` and `exr`. Maps load on the CPU
      (`sky::env::load_map`, angular → equirectangular) and stay in their own frame, turned
      by a world → map matrix; `EnvCdf` importance sampling with MIS at surfaces and in fog
      (binding 18). Light › Sky: Image (copied into `sky/`), Projection, Yaw, Pitch, Roll,
      Mirror; the preview shows it too. Tests: rotation, angular mapping, loading HDR/EXR/PNG,
      the CDF (∫pdf = 1, samples follow brightness), the import; GPU: the map seen directly
      against the CPU (turned and mirrored), a bright spot's shadow, 16× lower error at 16
      spp than BRDF sampling and the same image without it.
- [x] 3. **Skybox** (scene, pt) *(Chunky: SKYBOX)*: six face images. *Verify:* face
      orientation test.
      *Done:* `sky.model = "skybox"` with `sky.map.faces` (east, west, up, down, south,
      north; seen from inside, up and down continuing the north face). Faces convert on
      load to the image sky's equirectangular map (`sky::env::from_faces`), so rotation,
      importance sampling and the preview carry over. Light › Sky: Folder › Choose…
      (px…nz or right…back) and six face pickers. Tests: each face lands where it faces
      with its marker in the right corner, face corners meet, unequal faces are refused;
      finding faces by either naming.
- [x] 4. **Solid and gradient skies** (scene, pt, render, app) *(Chunky: SOLID_COLOR,
      GRADIENT, GradientEditor)*: a colour or a gradient by elevation with a gradient editor.
      *Verify:* unit tests for the gradient lookup.
      *Done:* `sky.model` `solid` / `gradient` with `sky.color` and `[[sky.gradient]]`;
      `sky::env::EnvMap` (world equirectangular sky maps, also the base for tasks 2 and 3),
      sampled by the path tracer as `sky_mode.x` = 2 and drawn by the preview's background
      pass. Light › Sky: Colour button or a gradient editor (strip, stop rows, Add stop).
      Unit tests: gradient lookup, map sampling and wrap, the cache; GPU: path tracer
      against the CPU map.
- [x] 5. **Transparent background** (pt, render, app) *(Chunky: transparentSky)*: primary
      rays that miss write alpha 0; PNG export with alpha; the denoiser keeps the alpha.
      *Verify:* exported PNG has alpha 0 over sky and 1 over blocks.
      *Done:* `sky.transparent`; the path tracer gives camera rays that reach the sky
      coverage 0 (fog: 1 − transmittance), sums it in the normal feature's w and
      un-premultiplies before tonemapping; the display pass reads the same alpha, so
      denoised images keep it. The preview clears to alpha 0 (translucent faces now
      composite alpha "over"). Light › Sky › Transparent; a checkerboard behind the
      viewport image; H.264/H.265 greyed out, ProRes as 4444 with alpha. Shader packs
      ignore it. GPU tests: path tracer (alpha 0/255, lit floor unchanged, PNG, denoised,
      fog) and preview.
- [x] 6. **Separate seen and lighting brightness** (scene, pt) *(Chunky: Sun
      apparentBrightness, Sky apparentSkyLightModifier, drawTexture)*: sun and sky each get a
      "seen" and a "lighting" intensity, and the sun disc can be hidden. *Verify:* changing
      seen brightness leaves lit surfaces unchanged.
      *Done:* `sun.seen_intensity`, `sun.draw_disc`, `sky.seen_intensity` (multiples of
      the lighting, so 1 = today); tracks `sun.seen_intensity`, `sky.seen_intensity`. The
      path tracer applies them to rays that haven't bounced (`sky_scale.yz`), the preview
      background to its sky. Light tab: Sun Intensity, Seen, Disc; Sky Intensity, Seen.
      GPU test: a lit floor stays byte-identical with the sky ×3, the disc ×5 and the disc
      hidden, while the sky brightens and the disc goes.
- [x] 7. **Sun from date, time and place** (scene, app): latitude, date and time of day give
      azimuth and altitude; animatable time of day. *Verify:* solar-position unit tests
      against published values.
      *Done:* `sun.mode = "time"` with `latitude`, `longitude`, `date`, `time` (keyable);
      `aktis_scene::solar` (Meeus's low-accuracy formulas, clock in the longitude's 15°
      zone) behind `Sun::position()`, which every engine now reads. Light › Sun: Position
      Manual | Time. Tests: Meeus's Julian day examples, example 25.a's declination and
      28.b's equation of time, solstice noon at Greenwich, an equinox day at the equator,
      Sydney in December, date parsing.
- [x] 8. **Clouds** (scene, assets, pt, render) *(Chunky: Clouds, CloudMaterial)*: game-style
      cloud layer from `clouds.png` with height, size and offset (animatable, so they drift).
      *Verify:* cloud shadow lands where the sun predicts.
      *Done:* `[clouds]` (`enabled`, `height`, `size`, `offset_x`, `offset_z`; tracks for the
      height and offsets); `aktis_assets::CloudMap`; `aktis_render::sky::clouds::CloudLayer`
      (2D DDA through the slab's columns, CPU mirror). Path tracer: binding 20, boxes stop
      rays with probability 0.8 as white Lambert surfaces, shadow rays × 0.2 per box. Preview:
      flat-shaded boxes in the background pass (also with Preetham). Light › Clouds; a
      Clouds group in the dope sheet. Tests: the march against brute force, faces, repeats,
      the range; GPU: a 3 × 3 box's shadow exactly where the CPU march predicts (12 cells at
      ~half brightness, all others lit), clouds off unchanged, the underside seen from
      below; the preview draws the box over the flat sky.
- [x] 9. **Layered fog** (scene, pt, render) *(Chunky: FogLayer, LAYERED)*: a list of
      horizontal layers (height, thickness, density) added to the existing height fog.
      *Verify:* extinction unit tests; empty list equals today.
      *Done:* `[[fog.layers]]` (`height`, `thickness`, `density`; at most 4, left out when
      empty); `fog::LayerModel` adds Gaussian bands, optical depth closed form via erf,
      free flight by bisection only when layers exist. Path tracer and preview fade; Fog
      panel Layer rows and Add layer (not keyed). Tests: erfc, layer depth against numeric
      integration, empty list identical to before, sampling inverts the depth; GPU: a sky seen
      through black layers within 0.7 % of `L e^(−τ)`, the preview's fade through layers.
- [x] 10. **Moon and stars** (scene, assets, pt) *(path-tracer.md "night lighting")*: moon
      disc with phase lighting the scene at night, star field. *Verify:* sun below −6° and
      moon up gives a dim, moon-lit scene.
      *Done:* `[night]` (`moon`, `stars`, `phase`); `Scene::moon_phase` (from the date with a
      sun from time, `solar::moon_phase`). Below the horizon the moon, opposite the sun,
      takes the directional light (1/400 of the sun × lit fraction, fading in by −6°);
      `aktis_assets::MoonPhases` reads the pack's phase textures (26.x files or the old
      grid), drawn as a sprite (binding 19; a drawn moon without them); Preetham and
      Nishita get a faint night glow and hashed stars (−6° to −12°). Shader packs get
      `moonPhase`. Light › Night: Moon, Phase, Stars. Tests: published moon phases, the
      model's handover and scaling, the loader; GPU: at −30° the floor is near black at EV
      0 and matches the moonlight at EV 8 with a shadow away from the moon; the moon shows
      its phase; stars only at night.

M12 closed on 2026-12-03 (maintainer): reviewed and smoke-tested on macOS. Smoke-test rows
70–79 were written afterwards from that test, for the Windows run. Leftovers: the Windows
(DX12/Vulkan) smoke test (rows 70–79, M23), and the shader packs' moon quad, which always
shows the full moon although packs get `moonPhase` (M19 task 6). Accepted limits stay
documented where they are: the sun still lighting with an image sky, the moon's size and
colour, and stars fixed to the world (`path-tracer.md`); HDRIs loading on the UI thread
(`app.md`); the preview's fog fading to the flat sky colour, clouds always behind
the world, and no moon or stars in the preview (`render-core.md`); the skybox face
convention (ADR 0026).

Out of scope for M12: volumetric clouds (answer 4), shader packs' own sky and clouds and a
transparent background in shader packs (answer 9), keying the gradient stops (answer 18)
and the sky model or map paths beyond stepping (answer 19), alpha in H.264/H.265 video
(answer 12), and daylight saving or political time zones for a sun from time (answer 13).

## M13: Water (done)

Goal: water that moves, reaches the horizon and can be clear or murky.

Decisions:
1. Wave model: procedural noise normals (no tiling), a tiled normal map, or still. [All three,
   noise by default; the tiled map is generated by Aktis, not Chunky's]
2. Wave animation follows timeline time. [Yes]
3. Caustics: through the sun-sampling mode (M14 task 6) or a separate photon pass. [Sun
   sampling mode]

Answers (maintainer, 2026-12-03, all defaults):

1. Waves: `noise`, `tiled` or `still`. Tiled is Aktis's own pattern: the same noise with its
   lattice wrapped every 8 waves (analytic, not a texture), so nothing comes from Chunky.
2. Waves follow timeline time (`FrameClock::time`); still images use t = 0.
3. Caustics move to M14 (sun-sampling modes, task 6); M13 has none.
4. Files without `[water]` keep today's look (still, biome colour, clarity 8); new projects
   get noise waves.
5. Waves tilt the normal only (no displacement), on block water, far water and the plane.
6. The preview shades waves with the same WGSL (`aktis_render::water`), shared with the path
   tracer.
7. Shader packs get no waves (task 1 drops `sp`).
8. Water plane: bottomless; the custom colour, or plains water in Biome mode; "outside only"
   means outside the detail area and the far terrain; not in shader packs.
9. Clarity in blocks replaces the 8-block constant; colour mode Biome or Custom.
10. Murk: one scattering value per block, coloured by the water, Henyey–Greenstein g = 0.7,
    through the fog's scattering-event code; fog layers stay air-only.
11. The preview uses `water_flow` on sloped tops and on sides, turned to the flow direction,
    first animation frame only; lava the same; shader packs get the UVs through the shared
    mesh.
12. Water shows from below in the preview: the translucent pipeline stops culling and its
    shader drops back faces except water tops.
13. Keyed: wave height, wave frequency, clarity, murk, custom colour, plane level. Modes and
    switches are not.
14. A Water section in the Light tab, after Fog.
15. One ADR, 0027 (wave model and water medium), extending ADR 0013.

- [x] 1. **Waves** (scene, pt, render) *(Chunky: WaterShadingStrategy, SimplexWaterShader;
      path-tracer.md "no waves")*: wave mode, height and frequency. *Verify:* still mode equals
      today; noise normals don't repeat over 1000 blocks.
      *Done:* `[water] waves`, `wave_height`, `wave_frequency`; `waves.wgsl` (3 octaves of
      3D gradient noise with analytic derivatives, integer-hashed lattice, time as the third
      axis) and its CPU mirror `aktis_render::water::Waves`, prepended to `trace.wgsl` and
      `preview.wgsl`. The path tracer tilts horizontal water faces' normal for Fresnel,
      reflection and refraction (flat when a tilt would send a ray the wrong way); the
      preview shades with it plus a sun glint. Tests: analytic slope against finite
      differences, no repeat over 1000 blocks, tiled repeats every tile, stays put across
      mesh origins, still is flat; GPU: waves break up a reflection and change with the
      clock, still unchanged.
- [x] 2. **Water plane** (scene, pt, render) *(Chunky: waterPlaneEnabled, waterPlaneHeight,
      waterPlaneChunkClip)*: endless water at a set height, optionally only outside the loaded
      chunks; works with far terrain. *Verify:* horizon test: water reaches the sky line.
      *Done:* `[water.plane]` (`enabled`, `height`, `outside_only`). Path tracer: a ray–plane
      hit turned into a made-up far water quad, hidden inside the grid box and over far chunks
      with columns when outside only. Preview: a full-screen pass that unprojects each pixel,
      clipped by the detail sections' box and a new far chunk mask (`FarMesh::chunks`,
      binding 3), writing depth. GPU tests: both engines reach the horizon; outside only
      leaves the loaded floor unchanged.
- [x] 3. **Clarity and colour** (scene, pt) *(Chunky: waterVisibility, waterOpacity,
      useCustomWaterColor; path-tracer.md "one clarity constant")*: clarity in blocks, biome
      water colour (M10) or a custom colour. *Verify:* absorption unit tests.
      *Done:* `clarity`, `color_mode`, `color`: σ = −ln(colour)/clarity, so `clarity` blocks
      of water take on the colour. The custom colour also tints the preview's water.
      Tests: `absorption_over` closed form; GPU: a wall behind 4 blocks of water within 0.1 %
      of the closed form for two clarities and a custom colour.
- [x] 4. **Murky water** (pt) *(path-tracer.md)*: scattering inside water through the fog
      medium. *Verify:* light shafts appear under water with scattering on.
      *Done:* `murk` (scattering per block): free-flight events inside water through the fog's
      event code, albedo the water's colour over its clarity, g = 0.7; shadow rays use σ +
      murk. GPU test: a sunlit shaft through a hole in a roof is ~14× brighter than the
      water beside it; murk 0 unchanged.
- [x] 5. **Water in the preview** (render) *([render-core.md](subsystems/render-core.md#open-questions))*:
      visible from below, flowing textures by direction. *Verify:* preview GPU test from below.
      *Done:* see answers 11 and 12; `fluid::flow_direction`, `flow_uv`; the path tracer
      also treats the flow layer as water. GPU test: the surface seen from below shows the
      custom colour and waves change it.

M13 closed on 2026-12-03 (maintainer): reviewed and smoke-tested on macOS. Smoke-test rows
80–85 were written afterwards from that test, for the Windows run. Leftovers: the Windows
(DX12/Vulkan) smoke test (rows 80–85, M23), and flowing water and lava textures that stay on
their first frame (M20 task 2, with the other animated block textures). Accepted limits stay
documented where they are: waves that tilt only the normal (no silhouettes or wave shadows)
and fog layers that don't scatter under water (`path-tracer.md`); the preview's shading-only
waves and its slightly different "outside only" clip at the edge of the loaded area
(`render-core.md`).

Out of scope for M13: caustics (answer 3, M14 task 6), waves and the water plane in shader
packs (answers 7 and 8), displaced wave geometry (answer 5), animated flow textures (answer
11) and scattering in fog layers under water (answer 10).

## M14: Materials & lighting (done)

Goal: material control without a PBR pack, and faster, cleaner lighting in scenes with many
lights.

Decisions:
1. Overrides: by block id, by block tag (`#minecraft:leaves`) and by built-in groups (all glass,
   all ores). [All three; saved in the project]
2. Overrides vs LabPBR maps: an override wins where set. [Yes]
3. Light grid: uniform grid of light lists, or a light BVH. [Uniform grid, cell size setting,
   like Chunky's emitter grid]

Answers (maintainer, 2026-12-04, all defaults):

1. Overrides target a block id, a block tag (`#minecraft:leaves`) or a built-in group, saved
   in the project.
2. An override wins for each field it sets; unset fields fall back to the LabPBR map or the
   vanilla look.
3. Light grid: a uniform grid with a cell-size setting.
4. Each quad gets a material index into a material table uploaded on its own; editing an
   override re-uploads that table and the light list, never the mesh.
5. Block tags are read from `data/<ns>/tags/block/*.json` in the jar and the save's
   datapacks, like biomes, with nested `#` references resolved.
6. Built-in groups, defined in Aktis code by name rules: Glass (blocks, panes, stained),
   Leaves, Plants (flowers, grass, crops, vines), Ores, Metal blocks.
7. Precedence: block id > tag > group; among equals the later entry wins.
8. Fields: emission strength (glows in the texture's colour), smoothness 0–1, metalness 0–1
   (F0 from the albedo when metal), index of refraction (sets a dielectric's F0),
   refractive on/off, subsurface 0–1. No separate F0 field.
9. Overrides apply with PBR off too; only overridden quads use the material code.
10. Emission overrides join the light list (rebuilt on edit).
11. Override values are not keyed in M14 (M20).
12. An ordered `[[materials]]` list in the scene file (`target = "minecraft:stone"`,
    `"#minecraft:leaves"`, `"group:glass"`); files without it look as before.
13. A Materials tab in the Inspector after Light: the list with Add and Remove; the picker
    is a searchable list of the loaded world's blocks, then tags, then groups. Viewport
    picking stays with M21 task 5.
14. The preview and shader packs ignore overrides (path tracer only).
15. Only blocks whose override turns refraction on refract. New projects get a Glass group
    override, refractive, index 1.52; old files keep pass-through glass.
16. Refractive glass: a texel's alpha is the chance of a diffuse hit (frames stay solid),
    otherwise a smooth Fresnel interface like water; joined glass is one volume whose tint
    absorbs through it (the full colour after 1 block); panes refract too.
17. Transmissivity cap: a path-tracer setting on the Render tab, default 1.
18. Shadow rays cross refractive glass unbent, like water (ADR 0013's double-counting rule);
    caustics only with the high-quality sun mode.
19. Subsurface scattering: thin-surface diffuse transmission, tinted by the albedo, with the
    sun and lights counted from behind; from the override or, with PBR, the LabPBR SSS
    channel. New projects give Leaves and Plants 0.4; old files are unchanged.
20. Light grid: each cell lists the lights near it, weighted by power ÷ squared distance,
    with a 10 % chance of picking from the global list instead (unbiased); cell size on the
    Render tab, 8 blocks (2–32); detail area only.
21. Light-sampling modes None, One (default), One block, All on the Render tab; Block light
    strength in the Light tab, keyed, scaling every kind of block emission, path tracer
    only.
22. Sun-sampling modes for the sun and the moon: Fast (default, today), Importance (MIS on
    bounces that hit the disk, also without PBR), High quality (water and refractive glass
    block sun shadow rays; refracted paths that reach the disk count it fully: caustics).
23. Map-only emitters: per-layer mean emission scanned at upload; quads with emission > 0
    join the light list when PBR is on; rebuilt when PBR is toggled.
24. Preview sorting: sections back to front each frame; translucent quads inside a section
    re-sorted on the CPU when the camera moves more than 1 block (per-section index buffer).
25. Two ADRs: 0028 (material overrides: file format, material table, glass medium) and 0029
    (light sampling: grid, light and sun modes).

- [x] 1. **Material overrides** (scene, pt, app) *(Chunky: Material, MaterialsTab)*: emission,
      smoothness, metalness / F0, refractive index per block, tag or group; a Materials page
      in the Inspector with a block picker. *Verify:* project round trip; an override on stone
      makes it glow.
      *Done:* `[[materials]]` in the scene (`MaterialOverride`; `MaterialTarget` = block id,
      `#tag` or `group:` with `MaterialGroup` name rules in `aktis-scene`); block tags from
      the jar and the save's datapacks (`aktis_assets::BlockTags`, nested tags resolved);
      `aktis_pt::materials::MaterialMap` picks each block state's winner (block > tag >
      group, later wins) into a material table (uniform, 255 entries) that a per-quad info
      texture points into, so edits never re-mesh. Inspector › Materials: the list, Add
      (search over the world's blocks, then tags, then groups; Enter takes a typed id),
      Remove, and the chosen override's fields. New projects get refractive glass (1.52)
      and subsurface 0.4 on leaves and plants. Tests: round trip and old files, precedence,
      clamping, tags (nesting, datapacks add or replace), the search; GPU: an emission
      override makes stone glow and light the floor.
- [x] 2. **Glass refraction** (pt) *(Chunky: refractive, ior; path-tracer.md "glass doesn't
      refract")*: blocks marked refractive bend rays with their index; a transmissivity cap
      *(Chunky)* to limit fireflies. *Verify:* a glass-block GPU test displaces the image
      behind it as Snell's law predicts.
      *Done:* refractive quads are a smooth Fresnel interface (a texel's alpha is the chance
      of a diffuse hit instead), joined glass is one medium absorbing its tint (the full
      colour after one block; Render › Tint cap scales it, 1–3), panes too. Shadow rays
      cross it unbent except in the High sun mode. GPU test: a glass block shifts the image
      behind it by Snell's law.
- [x] 3. **Subsurface scattering** (pt) *(Chunky: subSurfaceScattering; LabPBR SSS channel,
      unused today)*: diffuse transmission for leaves and plants. *Verify:* sunlight through a
      leaf block lights its shadow side.
      *Done:* thin diffuse transmission: a `subsurface` share of each hit continues through
      the back side (cosine, tinted by the albedo) and light samples behind the surface
      count; from the override or the LabPBR SSS channel (blue 65–255). GPU test: the
      shadow side of a lone leaf is black without and lit with subsurface scattering.
- [x] 4. **Light grid** (pt) *(Chunky: emitter grid; path-tracer.md "light list ignores
      distance")*: lights sampled from the cell's list. *Verify:* many-light test save:
      lower noise at equal spp; sum of light unchanged within noise.
      *Done:* lights grouped per light block; a uniform grid (Render › Light cell, 8 blocks,
      2–32) whose cells list the light blocks within one cell, weighted by power ÷ squared
      distance; 90 % of picks from the cell, 10 % from a global alias table, the same
      probabilities on the CPU and GPU (for MIS). GPU test (64 lamps on a floor): the same
      mean within 2 %, a third of the global list's floor noise at 16 spp.
- [x] 5. **Light-sampling modes and strength** (scene, pt) *(Chunky:
      EmitterSamplingStrategy, emitterIntensity)*: none, one, one block, all; a global light
      multiplier. *Verify:* modes converge to the same image.
      *Done:* Render › Lights None / One / Block / All; Light › Block light › Strength
      (keyed, `block_light.strength`, scales every kind of block emission). GPU test: the
      modes converge; strength scales the glow.
- [x] 6. **Sun-sampling modes** (scene, pt) *(Chunky: SunSamplingStrategy)*: fast (today),
      importance, high quality (correct caustics through water and glass). *Verify:* modes
      converge to the same image on a scene without refraction.
      *Done:* Render › Sun Fast / Importance / High. Importance MIS-weights bounces that hit
      the disk, also without PBR; High lets water and refractive glass block sun shadow rays
      and counts the disk on refracted paths (caustics). GPU tests: the modes converge
      without refraction; High lights the floor under glass through refracted paths.
- [x] 7. **Map-only emitters as lights** (pt) *(path-tracer.md)*: scan LabPBR emission maps so
      level-0 emitters are sampled. *Verify:* a map-only emitter lights a nearby wall.
      *Done:* each texture layer's mean `_s` emission is scanned at upload; with PBR on, quads
      of glowing layers join the light list (rebuilt when PBR is toggled). GPU test: a
      level-0 lamp with an emission map is sampled (same light, under half the noise of
      hit-only light); with PBR off it isn't a light.
- [x] 8. **Preview translucency sorting** (render) *(render-core.md)*: sort translucent quads
      per section by depth. *Verify:* stained glass in front of water blends in order.
      *Done:* translucent sections are drawn back to front each frame; each translucent batch
      has its own index buffer, and sections within 64 blocks re-sort their quads on the CPU
      when the camera moves more than a block. GPU test: red and blue stained glass seen from
      both sides, in one section and in two (fails without sorting).

M14 closed on 2026-12-04 (maintainer): reviewed and smoke-tested on macOS (rows 86–91).
Leftovers: the Windows (DX12/Vulkan) smoke test (rows 86–91, M23), keying override values
(M20 task 3) and lights in far terrain (M22 task 6). Accepted limits stay documented where
they are: thin subsurface scattering, the 255-override cap, map-only emitters weighted by
their layer's mean emission and slow caustics in the High sun mode (`path-tracer.md`); the
preview's per-section, 64-block translucent sorting (`render-core.md`).

Out of scope for M14: keyed override values (answer 11, M20 task 3), viewport picking
(answer 13, M21 task 5), overrides in the preview and shader packs (answer 14), a light BVH
(decision 3), and lights outside the detail area (answer 20, M22 task 6).

## M15: Output & render workflow (done)

Goal: deliver renders the way artists and render farms need them.

Decisions:
1. EXR crate and compression. [Pure-Rust `exr`, ZIP compression]
2. Render passes: saved as separate files or layers of one EXR. [Layers in one EXR, separate
   PNGs for 8-bit]
3. Render dump format: raw `f32` accumulation + sample count + project hash, compressed.
   [zstd-compressed, Aktis's own format]
4. Headless CLI name and flags. [`aktis render <project> --spp N --out file --set key=value`]

Answers (maintainer, 2026-12-04, all defaults):

1. EXR through the pure-Rust `exr` crate directly (the `image` crate writes only one RGBA
   layer), ZIP compression.
2. Passes are layers of one EXR; 8/16-bit PNG and JPEG hold the beauty only, passes as
   separate PNGs only when asked.
3. Render dumps: Aktis's own zstd-compressed format: a header (version, size, sample range,
   project hash), then the raw `f32` sums of every accumulated buffer, light groups included.
4. Headless: a subcommand, `aktis render <project> [--spp N] [--out file] [--set key=value]...
   [--frames a-b] [--queue]`; today's flag-only command line keeps working.
5. Built in four batches, each reviewed before the next: A = tasks 1, 2, 5, 8; B = 3, 4;
   C = 6, 7, 11; D = 9.
6. Passes and light groups are extra layers of the accumulation buffer (`vec4` × layers per
   pixel, only the layers turned on), since `trace.wgsl` already uses the 8 storage buffers a
   stage allows. Off by default: a Passes switch on the Render tab. Tiles (task 9) keep big
   images under the buffer limit.
7. The EXR holds linear radiance with exposure applied, before the tonemapper; premultiplied
   alpha with a transparent background. The beauty is denoised when denoise is on, with a
   `noisy` layer beside it.
8. A Format choice (PNG 8-bit, PNG 16-bit, JPEG, EXR) in the Image workspace's Export… and as
   image sequences in Deliver's presets. JPEG quality fixed at 92.
9. Each path-tracer render in an Image project also writes `renders/NNNN.exr`; renders made
   before that export to 8-bit formats only.
10. Tonemapper: a new optional `[post]` table, `tonemapper = "aces" | "agx" | "hable" |
    "reinhard" | "none"` (default `aces`); no curve parameters; not animatable. The path
    tracer and the preview's sky background follow it; shader packs keep their own.
11. Light-group mix: `[post.light_groups]`, sun, sky and block light, each a strength and a
    colour, animatable; a change reruns only the display pass. Only with light groups on.
12. Progress snapshots: Image renders only, every N spp (Render tab, 0 = off), saved as
    `renders/NNNN_s0064.png`, not shown in the strip.
13. Dumps: written on Stop, on closing mid-render and every N minutes, into
    `<project>/dumps/`. The project hash covers everything that changes the image except
    `[post]`. Merging needs different samples per machine: a sample offset
    (`--seed-offset`). Merge in the Renders strip's menu and with `aktis render --merge`.
14. Adaptive sampling: a spare layer holds the sum of squared luminance; finished pixels stop
    adding (their count is the sum's `w`). Off by default; when on, a noise threshold
    replaces the target spp. Dumps store it.
15. Temporal denoising needs our own reprojection pass (OIDN has none): moved to M20 (task 5).
16. More passes per frame: up to 12 ms of GPU work per displayed frame in the path view,
    measured with timestamp queries where the device has them, else from frame time. No
    setting.

Batch B answers (maintainer, 2026-12-04, all defaults):

1. One **Passes** switch on the Render tab (`[engine] passes`) turns on every extra layer;
   the light-group mix works only with it on.
2. Task 3's "direct sun, sky, block light" are the full light groups (direct and bounced), so
   tasks 3 and 4 share three layers that add up to the beauty. The moon counts as sun; stars
   and the night glow as sky.
3. The beauty layer stays; passes add 4 `vec4` layers per pixel (sun + depth sum, sky + hit
   count, block light, emission): 80 B per pixel instead of 16, only with Passes on. Albedo
   and normal come from the feature buffer.
4. Depth: distance in blocks from the camera to the first scattering point, the mean over
   the samples that hit; 1e10 where none did. Emission: the glow seen at the first hit (part
   of block light).
5. Denoising works on the mixed image; a mix change runs the denoiser again. Pass layers in
   the EXR stay noisy.
6. The EXR's beauty is the mixed image; layers `sun`, `sky`, `block`, `emission` (RGB,
   unmixed), `albedo` (RGB), `normal` (XYZ), `depth` (Z), plus `noisy`. Snapshots and the 8 and
   16-bit formats hold the beauty only.
7. Post › Light groups (only with Passes on): Sun, Sky, Block light, each a strength 0–8 and
   a linear colour, keyable; `[post.light_groups] sun = { strength, color }`, likewise `sky`
   and `block`.
8. No pass viewer in the viewport and no separate pass PNGs for now.

Batch C answers (maintainer, 2026-12-04, all defaults):

1. Dumps are compressed with the `zstd` crate (libzstd built through `cc`), level 3.
2. Render › Dump every (`[engine] dump_every`, minutes, default 10, 0 = off); path tracer
   only.
3. A stopped Image render keeps `dumps/NNNN.dump` until it is continued to the end or
   deleted; a queue job keeps its current frame's dump until the frame finishes; finished
   renders keep none unless the CLI's `--dump` asks.
4. Resume: right-click a stopped render › Continue (renders on to the target, same number);
   Start on an Interrupted queue job resumes its frame from the dump.
5. Merge: right-click a render › Merge… picks `.dump` files and saves the sum as a new
   render; another project hash or size, or overlapping sample ranges, are refused. CLI:
   `aktis render <project> --merge a.dump b.dump --out file`.
6. Render farms: CLI only, `--seed-offset N` (first sample index) and `--dump <file>`.
7. Render › Adaptive On/Off; on: Noise (relative standard error of a pixel's luminance,
   0.005–0.2, default 0.02) and the spp setting becomes the maximum; `[engine] adaptive`,
   `noise`.
8. One more `vec4` per pixel holds the sum of squared luminance; a pixel may stop after 16
   samples and then skips tracing; every 16 passes the CPU counts finished pixels; done when
   all are or at the maximum; progress shows "% done".
9. Headless default output: an Image project adds a history render (`renders/NNNN.png` and
   its EXR); a Video project renders its animation to the Deliver destination (ffmpeg for
   video); `--out` overrides (format from the extension); `--queue` runs the waiting queue
   jobs instead.
10. `--set key=value`: a dotted path into the project TOML before it's parsed, the value read
    as TOML (a bare word is a string); nothing is saved.
11. No window (a wgpu device of its own), all three engines, progress on stderr (a line per
    frame, every 10 % for stills), exit codes 0 / 1 failed / 2 bad arguments; today's
    flag-only command line keeps working.
12. Order: dumps, then adaptive sampling, then the CLI.

Batch D answers (maintainer, 2026-12-04, all defaults):

1. Tiles for the path tracer only; the preview and shader packs keep rendering past-limit
   canvases smaller.
2. Tiling is automatic, past the texture or storage-buffer limit, with no setting (tests can
   cap the tile side).
3. Equal tiles up to 4096 px that fit both limits.
4. Tile by tile, each to its full spp, rows from the top left.
5. Each tile uses the whole image's camera and pixel seeds, so a 2×2 tiled render equals the
   untiled one exactly.
6. Denoising per tile with a 64 px margin that is cut off.
7. One dump per tile (`dumps/0004.t03.dump`, dump format 2 with the tile); a resume skips
   finished tiles; Merge… merges tile by tile.
8. Stop saves the finished tiles and the current one, the rest transparent; Continue goes on
   at the first unfinished tile.
9. Snapshots are off for tiled renders.
10. The viewport shows the whole image scaled down, filled in tile by tile; progress reads
    "Tile 3 / 16 · 120 / 256 spp".
11. The canvas cap stays 16 384; the path tracer no longer shows the "Over the GPU limit"
    note.
12. Video jobs and `aktis render` tile the same way.

- [x] 1. **Float and 16-bit export** (render, app) *(M2, M7, M9; Chunky: PFM, TIFF32)*: EXR
      (linear, before tonemapping), 16-bit PNG, JPEG for stills and the render queue.
      *Verify:* round-trip tests; EXR values equal the accumulation buffer.
      *Done:* `aktis_render::export` (`ImageFormat`, `HdrImage`, `write_exr` with the `exr`
      crate: one part, ZIP, beauty `R G B A` plus prefixed layers); jobs write any format
      (`FrameOutput`), EXR frames hold the denoised beauty and `noisy`; Image renders also write
      `renders/NNNN.exr`; Export menu and EXR/16-bit/JPEG sequences in Deliver. Tests: EXR
      round-trips bit for bit and equals the accumulation mean × 2^EV; the job's PNG equals
      its EXR tonemapped. ADR 0030.
- [x] 2. **Tonemappers** (scene, pt) *(Chunky: Hable, UE4, ACES, gamma-only filters)*: ACES
      fit (today), AgX, Hable, Reinhard, none; choice in Post. *Verify:* curve unit tests.
      *Done:* `[post] tonemapper`; `TONEMAP_WGSL` shared by the path tracer and the preview's
      sky, CPU mirror in `aktis_render::tonemap`; Post › Tonemapping › Curve; a change redraws
      without new samples (`eq_except_post`, `apply_post`). Tests: curve properties and
      formulas; the GPU matches the CPU for every curve. Chunky's filters were not read.
- [x] 3. **Render passes** (pt, render): albedo, normal, depth, emission, direct sun, sky,
      block light. *Verify:* passes add up to the beauty image within noise.
      *Done:* Render › Passes (`[engine] passes`): the accumulation gets `PASS_LAYERS` (5)
      layers per pixel; every radiance term in `trace.wgsl` is credited to the sun, sky or
      block layer; depth and emission ride along (`aktis_pt::passes`). EXR frames, Image
      renders' EXR copies and stopped renders carry the layers (`ExrLayer` channel names).
      Tests: sun + sky + block equal the beauty per pixel (within 10⁻⁴); the beauty is
      bit-identical with passes on; depth and the EXR's layers. ADR 0031.
- [x] 4. **Light groups** (pt, app): sun, sky and block light accumulated separately, mixed in
      Post with per-group strength and colour, so a finished render can be relit. *Verify:*
      all groups at 1 equal the normal render.
      *Done:* `[post.light_groups]` (six tracks), Post › Light groups; the trace and display
      passes mix the layers (`Look::groups`); a remix redraws without new samples and changes
      the denoise `Stamp`, so the denoiser runs again. Tests: at weight 1 the image is the
      normal render bit for bit; a remix matches the CPU mix within 1/255 without samples.
- [x] 5. **Progress snapshots** (app) *(Chunky: saveSnapshots, dumpFrequency)*: save a PNG
      every N samples during a long render. *Verify:* snapshot count for a 256-spp render at
      N = 64.
      *Done:* Render › Snapshots (Image projects, `[engine] snapshot_every`), files
      `renders/NNNN_s0064.png` trashed with their render. Test: 3 snapshots (64, 128, 192).
- [x] 6. **Render dumps** (pt, app) *(Chunky: RenderDump, -merge-dump)*: save the accumulation
      buffer; resume after closing; merge dumps of the same project from several machines;
      the render queue resumes part-way through a frame. *Verify:* render 64 + resume 64 equals
      128 straight (same seeds); merging two 64-spp dumps gives a 128-spp image.
      *Done:* `aktis_pt::dump` (zstd, project hash, sample ranges) and a seed offset in the
      shader; dumps every `[engine] dump_every` minutes, on Stop and on quit; queue frames
      resume from theirs; the Renders strip's Continue and Merge…. Tests: resume is
      bit-identical to the straight render; offsets 0 + 8 merged match 16 straight samples
      within 10⁻⁴. ADR 0032.
- [x] 7. **Adaptive sampling** (pt): stop sampling pixels whose error estimate is below a
      threshold. *Verify:* equal error at fewer total samples on the test save.
      *Done:* Render › Adaptive and Noise; one more accumulation layer (squared luminance);
      pixels stop after 16 samples once their relative standard error is below the noise.
      Test (generated scene, not the test save): at equal total samples the 98th-percentile
      pixel error is 0.070 against 0.090 uniform; mean error is not lower.
- [x] 8. **More passes per frame** (pt, app) *(path-tracer.md)*: several passes per displayed
      frame within a time budget. *Verify:* spp per second rises when the GPU has headroom.
      *Done:* `PathTracer::set_frame_budget` (12 ms in the viewport, off in jobs), `PassTimer`
      (timestamps when plausible, else submit-to-done wall time; Metal's timestamps proved
      unusable), at most 64 passes and twice the last count. Test: 48 passes in 6 calls
      instead of 48, bit-identical image (M5 Max).
- [x] 9. **Tiled rendering** (pt, app) *(M9)*: images larger than the GPU texture limit, in
      tiles. *Verify:* a 2×2 tiled render equals the untiled one at a size both can do.
      *Done:* `aktis_pt::tiles` (`TilePlan`, `Assembly`), `PathTracer::set_tile` with the
      whole image's camera and seeds; the job runner renders, denoises (64 px margin) and
      dumps tile by tile; Stop, Continue and Merge… handle tiles; the viewport fills in a
      picture of the frame. Tests: 2×2 tiles with margins are bit-identical to the untiled
      render, passes included; a tiled job equals the whole job and resumes from tile dumps.
      ADR 0033.
- [ ] ~~10. Temporal denoising~~: moved to M20 task 5 (answer 15).
- [x] 11. **Headless rendering** (app) *(M7; Chunky: -render, -target, -set, -snapshot)*:
      render a project or queue from the command line with setting overrides, no window.
      *Verify:* CLI integration test renders a fixture project to PNG.
      *Done:* `aktis render <project>` with `--spp`, `--out`, `--set`, `--frames`, `--queue`,
      `--seed-offset`, `--dump` and `--merge` (`headless.rs`). Test: a handmade jar and world
      render to PNG, into the history, and as two dumps that merge.

M15 closed on 2026-12-04 (maintainer): reviewed and smoke-tested on macOS. Smoke-test rows
92–98 were written at closing, for the Windows run. Leftovers: the Windows (DX12/Vulkan)
smoke test (rows 92–98, M23), a pass viewer and separate pass PNGs (batch B answer 8, M21
task 10), Merge… and adaptive sampling's pixel count off the UI thread (M21 task 11) and
images past 16 384 px written tile by tile instead of put together in RAM (M22 task 7).
Accepted limits stay documented where they are:
- `path-tracer.md`: adaptive sampling lowers the worst pixels' error, not the mean; dumps are
  as large as the accumulation; tiles are denoised one by one, with the progress per tile.
- `app.md`: the project hash changes with a keyed post setting.

Out of scope for M15: temporal denoising (answer 15, M20 task 5), a pass viewer (batch B
answer 8, M21 task 10), curve parameters for the tonemappers (answer 10) and canvases past
16 384 px (batch D answer 11, M22 task 7).

## M16: Block entities (done)

Goal: the blocks the game draws with code instead of models look right.

Decisions:
1. Order of work: signs, banners, heads, chests and shulker boxes, beds first; the rest after.
   [Yes]
2. Sign text: drawn with the pack's font into a texture, or as quads per glyph. [Texture per
   sign]
3. Entity models: rebuilt in code from the game's geometry, described in Aktis's own data. [Yes;
   textures always from the user's jar]

Answers (maintainer, 2026-12-04, all defaults):

1. Order: signs, banners, heads, chests and shulker boxes, beds first; the rest after.
2. Sign text is drawn with the pack's font into a texture per sign face. Generated textures
   (sign text, banner designs, later maps) are packed several to a layer into the shared
   texture array, so no engine gets a new binding (ADR 0034). Text needs about 96 px per
   block: when a selection has generated textures the array's layer size rises to the cap
   (default 128; a lower cap gives blurrier text). Asked mid-task, answered: raise the array.
3. Entity models are Aktis's own tables in code, producing baked quads like block models;
   textures always come from the user's jar.
4. Built in rounds with a review between: tasks 1–3 first.
5. Block entities whose look depends only on the block state (chests, beds, shulker boxes,
   bells, lecterns, conduits) are extra models per state, meshed with the blocks; NBT is read
   only for signs, banners, heads, decorated pots, beacons and maps.
6. Sign text: colour, bold, italic (slanted), strikethrough, underline and the glow outline;
   obfuscated text is drawn plain.
7. Glowing sign text emits at level 15 in the path tracer; its small area keeps it a weak
   light.
8. Font providers: `bitmap`, `space` and `reference`; `unihex` later. Missing glyphs show the
   game's placeholder box.
9. Head skins: download with `ureq` (rustls) behind an app setting, off by default, cached in
   the app's cache folder; without it player heads use the default skin picked by UUID.
10. Copper chests join chests; shelves and campfires show their items; copper golem statues
    wait for M17's entity models.
11. Frozen states: chest lids closed, banners still, the enchanting-table book closed at a
    fixed angle, conduits inactive (shell only), bells still.
12. Shader packs draw block entities as terrain with the block's `mc_Entity` id until M19
    adds `gbuffers_block`; the beacon beam as translucent terrain.
13. Beacon beams reach the build limit even above the selection, with colours mixed from the
    stained glass above, emissive at level 15 and scaled by the block light strength.
14. Flames: emissive flame sprites above torches, soul torches and candles.
15. ADRs for block entities as mesh quads with Aktis's own geometry tables (0035) and for
    generated textures in the shared array (0034).

Found while building (26.3 jar, 2026-12-04): signs, hanging signs, beds, bells, lecterns and
enchanting tables already have JSON block models, which Aktis draws. Only 96 block states
still draw nothing: banners, chests (all kinds, copper included), shulker boxes, heads and
skulls, decorated pots, conduits, copper golem statues, end portals and gateways (plus air,
fluids, light, barrier, moving pistons). Task 2 is therefore only the sign text; the sign
boards come from the models.

Task 4 answers (maintainer, 2026-12-04, all defaults, plus custom heads): the Download
switch on Home › Minecraft, saved app-wide; with it on, skins named by a profile's textures
property are fetched from `textures.minecraft.net`, and profiles with only a UUID or name are
looked up on Mojang's APIs; skins are cached by texture hash forever and used with downloads
off too; downloads run in the Assets stage, 8 at once, 5 s each, and `aktis render` never
downloads; all seven head kinds; name-only heads without a skin show Steve; new
dependencies `ureq` (rustls) and `base64`. Custom texture heads (a textures property and no
real player) show their own skin. ADR 0036.

- [x] 1. **Block entity reading** (world) *([world.md](subsystems/world.md))*: `block_entities`
      per chunk with the NBT each type needs. *Verify:* generated-chunk tests.
      Done (2026-12-04): signs, banners, heads and decorated pots, 26.x and older spellings,
      text components from NBT or JSON; kept in the grid, cleared on reload.
- [x] 2. **Signs and hanging signs** (assets, render) *(Chunky: SignEntity, HangingSignEntity,
      font loaders)*: board, text with colours and glow. *Verify:* a fixture sign shows its text.
      Done (2026-12-04): the boards are 26.x block models; the text is drawn with the pack's
      bitmap font into images packed into the texture array (ADR 0034) and meshed on both
      sides (ADR 0035). Not yet checked by eye in a real save (no Minecraft install here).
- [x] 3. **Banners** (assets, render) *(Chunky: BannerDesign, StandingBanner, WallBanner)*:
      layered patterns from the pack. *Verify:* layer order test.
      Done (2026-12-04): standing and wall banners; identical designs share one image. Wall
      placement not yet compared with the game.
- [x] 4. **Heads and skulls** (assets, render) *(Chunky: HeadEntity, SkullEntity)*: mob skulls
      and player heads; skins from the profile in the NBT, downloaded only when the user turns
      it on. *Verify:* fixture with a skull.
      Done (2026-12-04): all seven kinds (hat layers, piglin ears, dragon jaws); player and
      custom heads from the profile's texture, skin or looked-up skin, else the default skin
      by UUID; the app's skin cache and opt-in downloads (ADR 0036). Not yet checked by eye:
      the test saves have no heads near spawn.
- [x] 5. **Chests, ender chests, shulker boxes, beds** (assets, render) *(Chunky: Chest,
      ShulkerBox, Bed)*. *Verify:* double chests join; beds take their colour.
      Done (2026-12-04): normal, trapped, ender and copper chests (every oxidation stage,
      waxed too), single and double, and the 17 shulker boxes, as models per block state
      meshed with the blocks (decision 5); lids closed, no Christmas textures. Beds need
      nothing: 26.x gives them block models with their colour. Checked by eye against the
      jar's textures in a scratch render; the test saves have no chests near spawn.
- [x] 6. **Lecterns, books, enchanting tables, bells, decorated pots, chiseled bookshelves,
      conduits** (assets, render) *(Chunky)*. *Verify:* fixture per block.
      Done (2026-12-04): the bell body, the open lectern book, the closed enchanting-table
      book and the inactive conduit shell as models per block state next to their block
      models; decorated pots per block entity with each side's sherd pattern. Chiseled
      bookshelves need nothing (26.x multipart models). Checked by eye against the jar's
      textures in a scratch render; the Test save's 32 pots mesh.
- [x] 7. **Beacon beams, campfire flames, end portals and gateways** (render, pt) *(Chunky:
      BeaconBeam, FlameParticles)*: beams and flames glow and light the scene. *Verify:* a
      beacon beam reaches the build limit and is a light.
      Answers (maintainer, 2026-12-04, all defaults): a beacon has a beam when the 3×3
      layer under it is a pyramid layer where it lies in the selection (assumed outside it);
      above the selection the column is clear; the game's rules for what blocks and tints
      it; the game's two layers (a 0.4-block inner beam and a translucent 0.5-block glow),
      not scrolling, both emitting at 15. End portals and gateways show a fixed picture
      composed once from `end_sky` and the tinted `end_portal` layers, packed into the
      texture array and emitting at 15 (portal top at 12/16, gateways all six faces, no
      gateway beam). Flames are two crossed quads about 1/8 block tall at the torch tip or
      candle wick, emitting at their block's level. Campfires need nothing (their fire is
      in the 26.x models); no smoke.
      Done (2026-12-04): beams with their glass colours as two translucent emitting
      layers to y 320, one light block per row; the starfield composed from the game's
      layer rules into a 64 px picture (end portal top and bottom faces as in the game,
      gateways' six); flames as models per block state. Checked by eye against the jar's
      textures in a scratch render; the test saves have no beacons or portals near spawn.
- [x] 8. **Maps in frames and item components** *([render-core.md](subsystems/render-core.md#open-questions),
      world.md)*: map pictures from `data/map_N.dat`, text displays, dyed colours and custom
      model data. *Verify:* fixture map renders its colours.
      Answers (maintainer, 2026-12-04, all defaults): framed maps show their 128×128
      picture over the frame's face at the framed item's depth, turned in quarter turns,
      see-through where uncoloured, one array layer per map id; a missing map file shows
      the map item as before; no markers; Aktis's own copy of the game's 62 base colours ×
      4 shades. Text displays are drawn with the pack's font, wrapped at `line_width`, with
      background, opacity, shadow and alignment, cut into pieces of at most 128 px, on both
      sides; a `brightness` override makes them emit at its block level. Components read:
      `dyed_color`, `custom_model_data`, `map_id`, `map_color`, `item_model`,
      `potion_contents` (custom colour) and every component's name for `has_component`,
      plus their pre-1.20.5 spellings; item models use them in `condition`
      (`custom_model_data`, `has_component`), `select` and `range_dispatch`
      (`custom_model_data`) and the `dye`, `custom_model_data`, `potion` and `map_color`
      tints. `World::load_entities` reads the framed maps' files.
      Done (2026-12-04): map pictures from `data/minecraft/maps/<id>.dat` or
      `data/map_<id>.dat`, shared between frames and packed one per id; text displays as
      tiles of at most 124 texels (a 128 px layer less the packing gutters), front and
      mirrored back; components from 1.20.5+ `components` and the older `tag`, keying the
      item cache with `item_model` swapping the definition. Checked on fixtures only (mesh
      tests: the map's colours, tints, text placement); the test saves have none of these.

M16 closed on 2026-12-04 (maintainer): reviewed and smoke-tested on macOS. Smoke-test rows
99–104 were written at closing, for the Windows run. Leftovers: the Windows (DX12/Vulkan)
smoke test (rows 99–104, M23), special item renderers (chests, banners, heads, shields,
pots and the like as items in frames, displays and hands) and copper golem statues (decision
10) with M17's entity models (M17 task 6), painting variants from the save's datapacks and
inline painting variants (M17 task 1), the `unihex` font fallback for text outside the
bitmap pages (decision 8, M21 task 12) and block entities in shader packs' own
`gbuffers_block` program (decision 12, M19 task 5). Accepted limits stay documented where
they are:
- `render-core.md`: beacon beams stop at y 320; the end portal picture is still and repeats
  per block; each sign side and text display adds its own picture to the texture array;
  billboarded displays face a fixed direction; map markers and decorations aren't drawn;
  some placements (hanging-sign text centre, wall banners, framed maps, text displays)
  haven't been measured against the game.
- `world.md`: `translate` text shows its fallback or key; item components are read only
  for framed and displayed items.
- `app.md`: looked-up player-head skins aren't cached between loads.

Out of scope for M16: animated block entities (decision 11: lids, banners, books and bells
stay still), map markers, and the end gateway's beam (task 7 answers).

## M17: Entities & players (done)

Goal: people and creatures in the scene, from the save or placed by hand.

Decisions:
1. Which mobs first. [Armor stands, players, cow, pig, sheep, chicken, squid, mooshroom, like
   Chunky; more on request]
2. Skins: from a file the user picks, or downloaded from Mojang by player name when the user
   asks. [Both; the download only on the user's click]
3. Placed props saved in the project. [Yes, `[[props]]` in the project file]

Answers (maintainer, 2026-12-05, all defaults):

1. Mobs first: armor stands, players, cow, pig, sheep, chicken, squid, mooshroom; more on
   request.
2. Skins from a file the user picks or downloaded by player name; the download happens only
   on the user's click, even with Home › Minecraft › Skins › Download off.
3. Props are saved in the project as `[[props]]`.
4. Props reach the engines through a separate small **prop layer** per engine (extra buffers
   in the preview, a second quad grid traced beside the first in the path tracer, an extra
   draw in the shader-pack terrain passes), rebuilt in milliseconds; new ADR. Save entities
   stay in the world mesh.
5. Entity geometry: Aktis's own box tables producing baked quads, as M16's heads (ADR 0035
   extended); textures always from the user's jar.
6. Entities from the save are drawn as saved and not editable in M17, with one switch each
   for Mobs, Armor stands and Players; Players from the save are off by default.
7. Mob pose: the rest pose, the whole mob turned by `Rotation` yaw and the head tilted by its
   pitch. Read baby, sheep colour and sheared, mooshroom red or brown, and the 1.21.5+ cow,
   pig and chicken variants; glow squid included, lit only by its texture.
8. Props are players and armor stands only; mobs as props later.
9. UI: a Props section with a list (add, rename, delete) and fields for position, yaw and
   head, body, arm and leg angles; **Place** reuses Focus's click-to-pick to drop a prop on
   the clicked block. No drag gizmo in M17.
10. Animation: tracks `props.<name>.position` (vec3), `.yaw`, and `.head`, `.body`,
    `.left_arm`, `.right_arm`, `.left_leg`, `.right_leg` (vec3 of degrees). Prop names are
    unique; renaming renames the tracks. Props live in `aktis_scene::Scene`, so `scene_at`
    animates them.
11. A picked or downloaded skin is copied into the project's `skins/` folder; Classic or Slim
    is a choice on the prop, guessed from the arm pixels when the skin is loaded.
12. Armor from the 1.21.2+ `equipment` assets with leather dye; no trims or glint. Held items
    use the item models' `thirdperson_*` display transforms.
13. Datapack paintings: `data/<ns>/painting_variant/*.json` from the save's `datapacks/`
    folders and zips enabled in `level.dat` (all when it lists none); textures from the
    resource packs.
14. Task 6: shields plain or with their banner pattern; tridents with their entity model;
    copper golem statues in all four poses and oxidation stages.
15. Shader packs draw entities and props as terrain with `mc_Entity` −1 until M19.
16. Built in rounds with a review between: tasks 1–3, then 4, then 5–6.

- [x] 1. **Entity reading** (world): mobs, armor stands, players from entity files and
      `playerdata`; painting variants from the save's datapacks and inline variants *(M16
      leftover; world.md, render-core.md)*. *Verify:* generated entity-file tests; a
      datapack painting variant shows. Done (round 1): players also from 26.x
      `players/data/`, which fixed "To player" on 26.x saves.
- [x] 2. **Armor stands** (render) *(Chunky: ArmorStand)*: pose, arms, base plate, worn armor
      and held items. *Verify:* fixture pose test.
- [x] 3. **Players and skins** (assets, render) *(Chunky: PlayerEntity, MojangApi)*: classic
      and slim models, second layer, skin from file or download. *Verify:* skin UV layout
      test with a handmade skin. Round 1: save players drawn with their profile or default
      skin (wide and slim, 64 × 32 skins), Mobs / Armor stands / Players switches;
      `skin_is_slim` is ready, the file picker and download by name come with task 4's
      props. Round 2: prop skins from a file or downloaded by name, copied into the
      project's `skins/`, Classic or Slim guessed from the arms; mesh test with a handmade
      skin file.
- [x] 4. **Pose editor and props** (app) *(Chunky: Poser dialog, EntitiesTab)*: place, move,
      pose and delete players and armor stands; head, arm and leg angles; animatable.
      *Verify:* project round trip. Done (round 2, ADR 0037): Inspector › Props, `[[props]]`,
      `props.<name>.<field>` tracks, Place by click; the path tracer's prop layer is a box
      table of at most 64 props traced beside the grid (not a second grid). Project round
      trip, prop mesh, prop layer, and GPU tests in all three engines.
- [x] 5. **Common mobs** (assets, render) *(Chunky: Cow, Pig, Sheep, Chicken, Squid,
      Mooshroom entities)*. *Verify:* fixture per mob. Drawn in round 1 with the entity
      reading (decision 1): mesh fixtures for cow, sheep and glow squid plus babies, unit
      tests for every model table and texture path; by eye on the Test save.
- [x] 6. **Special item renderers and copper golem statues** (assets, render) *(M16
      leftover, decision 10; assets.md "Item models")*: items whose definition is `special`
      (chests, shulker boxes, banners, heads, shields, tridents, decorated pots, conduits)
      drawn in frames, displays and hands with M16's block-entity geometry; copper golem
      statues with the golem's entity model. *Verify:* a framed chest and a head item match
      the placed blocks; fixture statue. Done (round 3): `special` nodes keep their fields and
      `base`, any node's `transformation` applies (which also fixed the 26.x bed items' foot);
      chest, shulker box, conduit, banner, head, player head, pot, shield (plain or with its
      pattern), trident and statue items drawn in frames, displays, hands and on heads; statue
      blocks in four poses and stages from the game's Bedrock geometry samples. Mesh test: a
      chest, skull and statue item match their blocks corner for corner; scratch renders with
      the 26.3 jar. No test save has these items; smoke-test rows 108–109.

M17 closed on 2026-12-05 (maintainer): reviewed and smoke-tested on macOS. Smoke-test row
110 (entities from the save) was written at closing, for the Windows run with rows
105–109. Leftovers: the Windows (DX12/Vulkan) smoke test (rows 105–110, M23); armour and
held items on props, mobs as props and a move gizmo for props (decisions 8–9, M20 task 6);
shader packs' own `gbuffers_entities` program for save entities and props (decision 15,
M19 task 5). Accepted limits stay documented where they are:
- `render-core.md`: mobs use the old baby layout with the adult texture, small armor
  stands are the big one at half size, no saddles, chicken tail planes or glow squid
  light; special items' in-use poses (shield blocking, trident throwing) aren't drawn; the
  statue block's facing and shields and tridents in hands haven't been compared with the
  game in a save.
- `path-tracer.md`: props get no material overrides, aren't lights, and at most 64 are
  traced.
- `world.md`: mobs read only what their rest pose shows; mobs other than the seven of
  decision 1 are skipped (more on request).
- `app.md`: a new prop skin reloads the world's assets.

Out of scope for M17: animated mobs and walking poses (decision 7: rest pose), armour trims
and enchantment glint (decision 12), and editing entities from the save (decision 6).

## M18: Selection & imports (done)

Goal: pick what to render on a map, cut into it, and render builds that aren't in a world.

Decisions:
1. Map rendering: top-down surface colours from heightmaps, biome layer from M10. [Yes, on the
   CPU, cached per region]
2. Free-shape selections: any set of chunks instead of centre + radius. [Yes; the radius stays
   the default tool]
3. Structure formats. [Vanilla `.nbt` structures, Sponge `.schem`, Litematica `.litematic`]

Answers (maintainer, 2026-12-05, all defaults):
1. The map is drawn on the CPU from chunk heightmaps (the far-terrain column reader at level
   0) with the far-terrain colours, biome tints and height shading; cached per region, in
   memory only.
2. Free-shape selections: any set of chunks; the radius tool stays the default.
3. Structures: vanilla `.nbt`, Sponge `.schem`, Litematica `.litematic`. MCEdit
   `.schematic` (numeric ids) is out.
4. The map is a Viewport | Map switch over the viewport area; the Project panel's Centre
   and Radius stay and follow the map.
5. Zoom from 8 px per block to 1 px per 16 blocks; regions load lazily as they come into
   view. Icons: spawn, every saved player (`load_players`) and the camera with its heading.
   The map shows the chosen dimension.
6. With a chunk set, far terrain stays a square around the set's bounding-box centre and
   leaves out the selected chunks; re-centring is off (as with a custom Centre); the memory
   estimate counts the set's chunks.
7. Project file: `[world] chunks = [[z, x0, x1], …]` row runs; present = it overrides
   `center` and `radius`. Format number stays 1; ADR.
8. Clip box: a full box (min/max x, y, z) in a new `[clip]` scene table, off by default,
   corners animatable.
9. Whole blocks; clips detail blocks, far terrain, entities and props; cut faces stay open
   (no caps).
10. Applied without reloading: a uniform test in the preview and path tracer (camera and
    shadow rays); shader packs get a discard injected into their terrain, entity and shadow
    programs.
11. Structures stand on a one-block grass floor under their footprint plus a 2-chunk
    margin (can be turned off); their block entities and entities are read with the world's
    readers.
12. File › Open Structure… and drag and drop; the project stores `[world] structure` in
    place of `save`; the jar comes from the Project panel's instance.
13. Launchers: MultiMC forks, CurseForge, Modrinth App, with handmade layout fixtures;
    also fix `scan_dir` on a single Prism instance assuming the default `InstanceDir`.
14. Mod jars: every `mods/*.jar` of the instance (`.disabled` skipped), sorted by name,
    above the client jar and below resource packs; on automatically and listed in the
    Loaded box. Blocks mods draw with their own code aren't supported.
15. Older worlds: 1.13–1.17 in M18 (pre-1.16 spanning long arrays, 1024-int biome arrays,
    a small rename table so old names find the current jar's models). Pre-1.13 numeric ids
    move to a later milestone.
16. Pack overlays: each overlay whose format range includes the jar's format applies over
    the base files, in listed order.
17. One task at a time in roadmap order, with a review after each. ADRs: the chunk set in
    the project file, the clip box across engines, structures as a world source.

- [x] 1. **Chunk map** (world, app) *(Chunky: ChunkMap, MapView, SurfaceLayer, BiomeLayer;
      M1 "map-based selection")*: pan and zoom a top-down map; spawn, player and camera icons.
      *Verify:* map tile tests on a generated world. Done: `World::load_map_region` (a
      region as far-terrain columns), `aktis_render::map` (Surface and Biomes pictures),
      the app's Viewport | Map switch with a tile worker; tile tests on a handmade region
      and tiles, 10–45 ms per region on the test saves. Not yet checked by eye in the app
      (smoke-test row 111). Chunky's map classes weren't read; the shading follows the
      game's own maps.
- [x] 2. **Selecting on the map** (app, world) *(Chunky: SelectChunksInRadiusDialog)*: radius
      tool and free chunk painting; the project stores the chunk set. *Verify:* project round
      trip; the loader reads only selected chunks. Done: `aktis_world::ChunkSet`,
      `World::load_only` / `load_far_around` / `saved_chunks`, `[world] chunks` row runs
      (ADR 0038), Radius | Chunks on the map, the panel's Chunks row and set estimate.
      Follow-up answers (maintainer, 2026-12-05, defaults): a set is never shrunk to the
      budget, only warned about; far levels count from the set's centre; Chunks starts from
      the radius square, Clear or Radius drops it; entities, players and live reload follow
      the set. Tests: round trip, set-only loading, far terrain without the set. Not yet
      checked by eye in the app (smoke-test row 112). Chunky's dialog wasn't read.
- [x] 3. **Clip box** (scene, pt, render, sp) *(Chunky: yClipMin / yClipMax)*: a box (or just
      Y limits) applied at render time without reloading, for cutaways; animatable.
      *Verify:* blocks outside the box don't render or cast shadows. Done:
      `aktis_scene::Clip` (`[clip]`, tracks `clip.min`/`clip.max`), a per-fragment discard
      in the preview, rejected hits in the path tracer's traversal (camera and shadow rays;
      cut lights don't light), an injected discard in shader-pack terrain, water, `dh_*`
      and shadow programs (patcher rule 16), Inspector › Light › Clip with Fit (ADR 0039).
      Defaults taken without asking: corners are `Vec3` rounded where used; the water
      plane, clouds and sky aren't clipped; packs with no free varying location skip the
      cut with a warning. Tests: scene round trip, the injected GLSL, preview and path
      tracer GPU tests. Not yet checked by eye in the app (smoke-test row 113). Chunky's
      code wasn't read.
- [x] 4. **Structure files** (world, app): open `.nbt`, `.schem`, `.litematic` as a world of
      their own on an empty ground. *Verify:* handmade structure fixtures. Done:
      `aktis_world::structure` (vanilla, Sponge v1–3, Litematica regions; floor; light
      worked out on load; block entities and entities through the save readers),
      `LoadRequest::structure`, `[world] structure` and `floor`, the panel's Structure and
      Floor rows, File › Open Structure…, drops on the workspace and Home, the framing
      camera, live reload by modification time (ADR 0040). Follow-up answers (maintainer,
      2026-12-05, defaults): lowest corner at (0, 64, 0); light from a column sky test and
      spread block light, with solid blocks guessed by name; plains; no map, far terrain,
      re-centring or shrinking; floor 32 blocks wider, a switch; Home drops start an Image
      project; the camera frames from the south-east 30° down; no instance = a note. One
      default changed while building: opening a structure isn't an undo step (undo covers
      the scene, timeline and canvas, not the world; choosing a save isn't one either). The
      light-level table moved to `aktis-world`. Tests: every format, light, the loader and
      the project file. Not yet checked by eye in the app (smoke-test row 114).
- [x] 5. **More launchers** *([assets.md](subsystems/assets.md#open-questions))*: MultiMC
      forks, CurseForge, Modrinth App. *Verify:* layout fixtures. Done: `LauncherKind`
      `MultiMc`, `CurseForge`, `Modrinth` (with `label()`), `install::scan_curseforge` and
      `scan_modrinth`, MultiMC-style folders told apart by `prismlauncher.cfg` /
      `polymc.cfg` / `multimc.cfg`, `scan_dir` taking data, instances or instance folders
      of every launcher. Follow-up answers (maintainer, 2026-12-05, defaults): no new
      dependency, so a Modrinth profile's version comes from `profile.json`, else the data
      version in its `options.txt` matched to the downloaded jars, else the only download;
      PolyMC, CurseForge (macOS, Windows) and Modrinth folders are scanned on start, MultiMC
      and portable Prism only by Add folder; modded instances are listed under their
      Minecraft version and greyed out without a jar; a single instance finds its data
      folder through the launcher's `InstanceDir` (this fixes the old Prism assumption);
      old MultiMC jars under `versions/`. Tests: handmade layouts of every launcher. Not
      yet checked against real installs (smoke-test row 115).
- [x] 6. **Modded assets** (assets) *(assets.md)*: mod jars as extra asset sources. *Verify:*
      handmade mod jar fixture. Done: `AssetSource::Mod`, `AssetStack::open_with_mods`,
      `read_each` (block tags add up over the jar and mods), `install::mod_jars` and
      `GameInstance::mods`, `LoadRequest::mods`, `[world] mods`, the panel's Mods switch,
      the Loaded box's Mods row, `--mod`; the chunk map uses the mods too. Follow-up
      answers (maintainer, 2026-12-05, defaults): top-level `mods/*.jar` only; bundled jars
      skipped with a log line; the mods' `data/` adds biomes and tags below the save's
      datapacks; no pack warnings for mods; no live reload of `mods/`. Defaults taken
      while building: a vanilla launcher root's `mods/` is never used (its versions don't
      load mods); the mod list is read when instances are scanned, so a mod added while
      the app runs needs Rescan. Tests: a handmade mod jar's block meshes with its own
      texture, stack order, tag merging, the folder listing, the project file and the
      CLI. Not yet checked against a real modpack (smoke-test row 116).
- [x] 7. **Older worlds** (world) *(Chunky: legacy blocks)*: 1.13–1.17 chunk formats (with
      their per-chunk biome arrays, which M10 doesn't read: those chunks show plains), then
      pre-1.13 numeric ids. Low priority. *Verify:* generated legacy chunks. Done:
      `aktis_world::legacy` turns a `Level` chunk into a 1.18+ one for the block loader
      and the far-terrain reader (map included): spanning and unspanned packing, 256- and
      1024-int biomes through a numeric biome table, renames (`legacy::rename`, also for
      structure palettes), `TileEntities`, heightmaps from y 0, in-chunk entities before
      20w45a; the panel's "Made before 1.13: not supported". Follow-up answers
      (maintainer, 2026-12-05, defaults): 1.13's `postprocessed`/`fullchunk` count as full;
      the packing follows the data version with the other as fallback; a 26.x jar is
      assumed; lit by `isLightOn` or (1.13) light arrays; pre-1.13 chunks fail with one
      log line. Pre-1.13 numeric ids move to a later milestone. Tests: generated 1.13,
      1.15 and 1.16 chunks and a pre-1.13 one in a handmade save. Not yet checked on a
      real old save (smoke-test row 117). Chunky's code wasn't read.
- [x] 8. **Large chunks and pack overlays** *(world.md, assets.md)*: external `.mcc` chunk
      files; `overlays.entries` in `pack.mcmeta`. *Verify:* fixtures. Done:
      `aktis_world::region::read_chunk` (crate-private) reads the `c.<x>.<z>.mcc` file
      when a region stub has bit `0x80` set (gzip, zlib, none, LZ4), for the block loader,
      far terrain, the map and entity files; `PackMeta::overlays` (`Overlay`) and overlays
      laid over a pack at push time by the jar's format. Follow-up answers (maintainer,
      2026-12-06, defaults): one shared region helper; LZ4 via fastanvil, a missing file
      or custom compression fails the chunk; later overlays win; both entry syntaxes, bad
      names and rangeless entries skipped, none without a jar format; packs only; log and
      API only, no UI. Tests: a handmade region with stubs and `.mcc` files in each
      compression; zip and folder packs with five overlay entries. LZ4 isn't covered by a
      fixture (no encoder among the dependencies). Not yet checked on a real world or
      pack (smoke-test row 118).

M18 closed on 2026-12-06 (maintainer): reviewed and smoke-tested on macOS (rows 111–118).
Leftovers: the Windows (DX12/Vulkan) smoke test (rows 111–118, M23); pre-1.13 saves with
numeric block ids (answer 15, M22 task 8). Accepted limits stay documented where they are:
- `world.md`: structures' sky light doesn't spread sideways or dim through leaves and
  water, solid blocks are guessed by name, and Sponge entity positions are taken from the
  lowest corner; the old-save rename table covers only renames that change a model; the
  LZ4 and custom `.mcc` compressions have no fixture.
- `assets.md`: a never-played Modrinth profile with several versions is skipped; only
  CurseForge's default instance folder is scanned; mod blocks drawn by the mod's own code
  show as unknown; a mod added while the app runs needs Rescan; pack overlays show only in
  the log, and mod jars' overlays are ignored.
- `app.md`: painting a chunk set isn't an undo step; the chunk map reads only the
  overworld and keeps no tiles on disk.
- `render-core.md` and `shader-packs.md`: the water plane, clouds and sky aren't clipped;
  a shader pack with no free varying location renders without the clip box (logged).

Out of scope for M18: MCEdit `.schematic` files (answer 3), caps on clip-box cut faces
(answer 9) and drawing blocks that mods draw with their own code (answer 14).

## M19: Shader-pack compatibility II (done)

Goal: more packs render fully, and their options can be changed. Items from
[shader-packs.md](subsystems/shader-packs.md#open-questions).

Decisions:
1. Options UI: generated from `shaders.properties` screens and sliders. [Yes]
2. Which packs to test against after BSL and Complementary. [Maintainer names them]

Answers (maintainer, 2026-12-06, all defaults):
1. Options UI generated from `shaders.properties` screens, sliders and profiles.
2. Packs after BSL and Complementary: Photon (compute, images, many options), Sildur's
   Vibrant (simple, classic) and Complementary Unbound (voxel coloured light through
   `shadowcomp`).
3. An Options button in the Render panel's Shader pack section opens a side panel: a
   breadcrumb through the screens, a Profile dropdown and Reset; booleans are checkboxes,
   `sliders=` options sliders, other value options dropdowns.
4. Labels from the pack's `lang/en_us.lang` (`option.X`, `screen.X`, `value.X.v`), else the
   raw name; `option.X.comment` is the tooltip.
5. Project file: `[engine.shader_options."<pack file name>"]` with only the values that
   differ from the defaults, keyed by file name (not path) so projects move between
   machines; other packs' tables are kept when switching. ADR.
6. Iris's `shaderpacks/<pack>.txt` is read once as the starting values when a project first
   uses that pack; never written.
7. A change rebuilds in the background after 0.5 s; the old image stays until the new one is
   ready. Render-queue jobs use the project's options.
8. Images in task 2 (`colorimgN`, `shadowcolorimgN`, `image.<name>=` custom images); formats
   Metal can't read-write get a write-only path or are logged. ADR for compute and images in
   the runner.
9. All compute programs with their dispatch sizes (`workGroups`, `workGroupsRender`):
   `setup`, `begin`, `shadowcomp` and the compute stages of `prepare`, `deferred` and
   `composite`; their `texture.begin/setup/shadowcomp.*` custom textures follow.
10. Raw textures: `TEXTURE_1D/2D/3D` with the common formats and pixel types (`sampler3D`
    support).
11. Resource-location textures (`minecraft:…`, `namespace:…`) read at runtime from the
    instance's asset stack (jar, mods, resource packs); nothing bundled.
12. `dh_shadow`: far terrain in the shadow pass only when the pack has `dh_shadow` (no
    fallback), limited to the shadow box (`shadowDistance`).
13. `gbuffers_clouds` draws the scene's `[clouds]` boxes with the jar's `clouds.png` when
    clouds are on, render stage CLOUDS.
14. Weather: an optional `[weather]` scene table (rain strength 0–1, animatable, off by
    default) driving `rainStrength`, `wetness` and `gbuffers_weather` streaks (rain or snow
    by biome temperature, the jar's `rain.png` / `snow.png`). Shader packs only; the path
    tracer ignores it for now (open question). ADR.
15. Entities, mobs, armour stands, players and props → `gbuffers_entities`; block entities
    → `gbuffers_block`; `entityId` / `blockEntityId` from `entity.properties` /
    `block.properties`, one draw per id group; in the shadow pass only when
    `shadowEntities` / `shadowBlockEntities` allow.
16. Moon phase: 26.x `celestial/moon/<phase>.png`, else the matching cell of
    `moon_phases.png`; a new moon draws nothing.
17. One task at a time in roadmap order, with a review after each. ADRs: pack options in
    the project file, compute and images in the runner, weather in the scene.

- [x] 1. **Pack options UI** (sp, app): screens, sliders, profiles; saved per pack per project.
      *Verify:* parsing tests; changing an option rebuilds the pack. Done:
      `ShaderPack::set_option_values` (values cleaned, declaring lines rewritten as
      OptiFine and Iris do, `shaders.properties` read again), `aktis_sp::menu`
      (`OptionMenu`: screens, sliders, profiles, lang labels), `parse_iris_options`; the
      app's Options row and panel (`pack_options`), `[engine.shader_options]` per pack file
      name (ADR 0041), seeding from Iris's `.txt`, a rebuild 0.5 s after the last edit, and
      the queue and `aktis render` using the job's values. Tests: parsing, rewriting,
      profiles, a handmade pack's enables and compiled uniforms, project round trip, and the
      GPU build test now rebuilds on an option change. Not yet checked by eye with a real
      pack (smoke-test row 119).
- [x] 2. **Compute passes** (sp): `.csh` programs and their dispatch sizes. *Verify:* fixture pack.
      Follow-up answers (maintainer, 2026-12-06, defaults): (1) compute files as Iris:
      `<pass>.csh`, then `_a`…`_z` without gaps, before that index's fragment program;
      compute-only indices allowed; `final.csh` too. (2) `setup` runs once per build before
      the first frame, and again when screen-relative images and buffers are recreated
      after a resize. (3) `begin` and `shadowcomp` fragment passes too: `begin` like
      `prepare` before the shadow pass, `shadowcomp` into shadowcolor at the shadow-map size
      with flipping (a second shadowcolor texture only where a `shadowcomp` pass writes
      it). (4) `shadowcomp` right after the shadow pass, before the clears and `prepare`.
      (5) `colorimgN` binds the side `colortexN` reads at that point; compute never flips;
      `shadowcolorimgN` the current shadowcolor side. (6) Images in fragment stages read
      and write, vertex stages read-only; `colorimg` of a buffer the same program renders
      into is an error. (7) `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES` requested when the
      adapter has it (`main.rs`, `headless.rs`); each image's access inferred from the
      shader's loads and stores; a read-write image this device can't read-write fails its
      program with an error. (8) `clear = true` images clear every frame before `begin`,
      `clear = false` keep their contents (cleared on creation); relative images follow the
      screen size; the sampler name (unless `none`) reads the image in every program; 1D
      images become 2D with height 1; 3D images bring `sampler3D` forward from task 3.
      (9) A handmade-pack GPU test with exact pixels; ADR 0042.
      Done (2026-12-06): `ProgramSet::computes` and `computes_for`; workgroups from
      `workGroups`/`workGroupsRender`; image access narrowed after compiling, formats set
      to the bound texture's, format-less images get a placeholder; runner passes for
      `setup`, `begin`, `shadowcomp` (compute and full-screen with flipping) and compute
      before every pass index; `colorimg`/`shadowcolorimg`/custom images (1D, 2D, 3D,
      relative, cleared or kept, sampler names with `sampler3D` and integer samplers); a
      copy before a program that samples what it writes; `OPTIONAL_FEATURES` requested by
      the app and `aktis render`. ADR 0042. *Verified:* `tests/compute_gpu.rs` (exact
      pixels); BSL with `MULTICOLORED_BLOCKLIGHT` builds and runs its `shadowcomp`.
      Deviation from answer (8): 1D images are real 1D textures (shaders declare
      `image1D`/`sampler1D`, which can't bind a 2D texture), not 2D with height 1. Limit:
      image writes from vertex stages (BSL's and Complementary's voxelisation) stay an
      error in wgpu, so those packs' shadow program fails with coloured light on.
      Not yet checked by eye (smoke-test row 120).
- [x] 3. **Raw and resource-location custom textures** (sp). *Verify:* fixture pack.
      Follow-up answers (maintainer, 2026-12-06, defaults): (1) raw `TEXTURE_1D/2D/3D`
      (`TEXTURE_RECTANGLE` as 2D), pixel formats `RED/RG/RGB/RGBA/BGR/BGRA` and their
      `_INTEGER` forms, types `(UNSIGNED_)BYTE/SHORT/INT`, `HALF_FLOAT`, `FLOAT`, converted
      on the CPU to the closest wgpu format (RGB → RGBA); packed types only where wgpu has
      the format, else logged. (2) A file shorter than its size is skipped and logged, a
      longer one uses its start (warned). (3) Raw textures take the `.mcmeta` rule; integer
      formats are always nearest. (4) Sampler type from the shader's declaration
      (`sampler1D`, `sampler3D`, `usampler`/`isampler`), matched to the texture; a mismatch
      fails the program. (5) Resource locations read through the world's asset stack (jar,
      mods, resource packs) at every pack build, `.mcmeta` from the stack, animated
      textures' first frame. (6) `minecraft:textures/atlas/blocks.png` binds the block
      atlas (mips, atlas sampler); other atlases are logged and keep the usual source.
      (7) Missing resources are logged and keep the usual source; the next build after a
      world load picks them up. (8) `texture.begin/setup/shadowcomp.*` apply to those
      passes; compute programs match by their pass, `final`'s as composite (task 2
      leftovers). (9) Handmade-pack GPU test with exact pixels; Complementary's
      `textureAtlas` checked; no new ADR.
      Done (2026-12-06): `runner::raw` parses raw lines and converts texels; `runner::custom`
      reads `Origin::{Pack, Resource, BlockAtlas}`, the new stages, an animation's first
      frame, and forces nearest for unfilterable formats; programs bind 1D/3D/integer
      custom textures matched to their declarations; `ShaderPackRenderer::with_assets` and
      `reload_resource_textures`; the app keeps the world's asset stack (`PackWorld::stack`)
      and passes it at every build, reloading on a kept pack. *Verified:*
      `tests/textures_gpu.rs` (exact pixels: raw 3D LUT, 1D `R32F`, `R8UI` through
      `usampler2D`, an animated resource-pack PNG and a reload from another stack, the
      atlas by location). Limit: Complementary's `textureAtlas` isn't exercised, because
      the programs that read it need `IRIS_FEATURE_CUSTOM_IMAGES`, which Aktis doesn't
      define yet (open question in shader-packs.md). Packed internal formats
      (`R11F_G11F_B10F`, `RGB10_A2`) are logged and skipped.
- [x] 4. **`dh_shadow`** (sp): far terrain in the shadow pass. *Verify:* far terrain casts shadows.
      Follow-up answers (maintainer, 2026-12-06, defaults): (1) `dh_shadow` runs only when
      the pack has it (no fallback to `shadow`, as Iris), is compiled with
      `DISTANT_HORIZONS`, the world has far terrain, a shadow pass runs and
      `dhShadow.enabled` isn't `false`. (2) Far land after the detail solid and cutout
      terrain, before the `shadowtex1` copy; far water after `shadow_water`, before the
      `shadowtex0` copy; same depth buffer and shadowcolors; water blended like
      `shadow_water` (or `blend.dh_shadow`); one program for both. (3) The shadow pass's
      matrices, so far terrain casts only within `shadowDistance`; no extra far shadow map.
      (4) Far fragments in the detail area's columns are discarded (an injected test like
      the clip box); the detail terrain casts there. (5) Inputs as `dh_terrain`:
      `dhMaterialId`, `dh*` uniforms, render stage 8 / 17, clip box, gbuffers custom
      textures. (6) Every far vertex drawn again, no culling; cull later if slow. (7) A
      handmade-pack GPU test with exact pixels (far pillar shadows the floor, far water only
      in `shadowtex0`, `dhShadow.enabled=false` turns it off); no ADR. Neither BSL nor
      Complementary has `dh_shadow` (both set `dhShadow.enabled=false`).
      Done (2026-12-06): roles `dh_shadow` and `dh_shadow_water` in the runner's shadow pass;
      `ProgramOptions::hole` injects the detail-area discard (`aktis_HoleMin/Max`, filled
      from the detail area that `upload_far` now takes); `program_names()` lists the `dh_*`
      programs. *Verified:* `tests/dh_shadow_gpu.rs` (exact pixels; mutation checks: without
      the hole or without the far water draw it fails), `the_detail_hole_test_is_injected`.
      Limit: no real pack uses `dh_shadow`, so nothing is checked by eye or timed.
- [x] 5. **Cloud, weather and entity programs** (sp): `gbuffers_clouds`, `_weather`,
      `_entities`, `_block` for block entities (M16 decision 12: drawn as terrain until
      then) and entities and props (M17 decision 15: drawn as terrain with `mc_Entity` −1
      until then). *Verify:* fixture pack.
      Follow-up answers (maintainer, 2026-12-06, defaults): (1) split into 5a entities and
      block entities, 5b clouds, 5c weather, a review after each. (2) `QuadOrigin` records
      the entity type (props: `minecraft:player` / `minecraft:armor_stand`). (3) Block
      entities = what Aktis's block-entity mesher makes; chests and the like stay terrain.
      (4) `blockEntityId` from `block.properties`; `mc_Entity` keeps the block id. (5) Beacon
      beams → `gbuffers_beaconbeam`. (6) Blended entity quads → `gbuffers_entities_translucent`
      after `gbuffers_water`. (7) Order: cutout terrain → entities (11) → block entities (12)
      → depth copies, deferred → water → translucent entities → clouds (20) → weather (21).
      (8) `shadow_entities` / `shadow_block`, `shadowEntities` / `shadowBlockEntities`
      default true. (9) `clouds=off|fast|fancy` honoured. (10) Cloud mesh over the whole
      cloud range, the game's alpha and face shading, `clouds.png` UVs, rebuilt on a cell
      change, no shadow. (11) `[weather]` with `rain` 0–1 (track `weather.rain`), no
      thunder, ADR. (12) `wetness` = `rain`. (13) Streaks within 10 blocks, snow below
      temperature 0.15, `rain.png` / `snow.png` scrolled by `frameTimeCounter`, not in the
      shadow pass. (14) Rain darkens `skyColor` / `fogColor` and fades sun, moon and stars;
      preview and path tracer ignore it; an inspector "Weather" section with "Rain".
      5a done (2026-12-06): `QuadKind::{BlockEntity, Beam}` and `EntityType`;
      `EntityIdMap` (`entity.properties`); `PackSection::groups` by `DrawGroup` and id;
      roles `entities`, `entities_translucent`, `block`, `block_translucent`,
      `beaconbeam`, `shadow_entities`, `shadow_block`, one draw and uniform buffer per id;
      props draw as entities. *Verified:* `tests/entities_gpu.rs` (exact pixels and shadow
      ids; mutation checks), `entity_ids_follow_file_order`, mesher origin tests. Not yet
      checked by eye with a real pack.
      5b done (2026-12-06): `aktis_sp::clouds` (`CloudMode`, `cloud_mesh`: merged runs, inner
      faces left out), the cloud map read with the sun and moon (`CelestialTextures::clouds`),
      role `clouds` after the translucent entities (stage 20), rebuilt on a column or layer
      change. *Verified:* `clouds.rs` unit tests, `tests/clouds_gpu.rs` (mutation check:
      wrong texture). Not checked by eye: BSL and Complementary set `clouds=off`.
      5c done (2026-12-06): `Scene::weather` (`[weather] rain`, track `weather.rain`, ADR
      0043); `rainStrength` = `wetness` = rain, `rain_sky` / `rain_fog` darken `skyColor` /
      `fogColor`, `sky_mesh` fades stars, sun and moon; `aktis_sp::weather` (columns from
      the grid, camera-facing streaks cut at texture wraps), role `weather` after the clouds
      (stage 21), rain then snow; the inspector's Weather section. *Verified:* scene,
      `weather.rs`, `sky.rs` and `frame.rs` unit tests, `tests/weather_gpu.rs` (mutation
      check: snow drawn with the rain texture). Not checked by eye with a real pack.
- [x] 6. **Moon phase sprite** (sp) *(M12 leftover; shader-packs.md "Sky")*: the
      `gbuffers_skytextured` moon quad shows `Scene::moon_phase`'s texture instead of always
      the full moon. *Verify:* handmade-pack GPU test: a new moon draws nothing, a quarter
      moon one half.
      Follow-up answers (maintainer, 2026-12-06, defaults): (1) reuse
      `aktis_assets::MoonPhases`, drop `moon_uv`. (2) The eight phases packed once into a
      4 × 2 texture, the phase picked by UVs each frame; sizes scaled to the largest.
      (3) Phase = `Scene::moon_phase()`. (4) The new moon is drawn with its (dark)
      texture. (5) Without a complete set, `full_moon.png` for every phase.
      Done (2026-12-06): `sky::moon_grid`, `sky::moon_uv`; `CelestialTextures::moon` is the
      grid. *Verified:* `moon_phases_pack_into_a_grid`, `tests/sky_gpu.rs` (a third quarter
      lights about half the full moon's pixels, a new moon draws the same picture as no
      moon; mutation check: always phase 0 fails it). Not checked by eye with a real pack.

M19 closed on 2026-12-06 (maintainer): reviewed and smoke-tested on macOS (rows 119–120).
Leftovers: the Windows (DX12/Vulkan) smoke test (rows 119–120, M23); checking Photon,
Sildur's Vibrant and Complementary Unbound (answer 2, M24 task 1); Iris's feature flags
(M24 task 2); image writes from vertex stages (task 2's limit, M24 task 3). Accepted
limits stay documented where they are:
- `shader-packs.md`: a resource-location texture that didn't load waits for the next
  build; clouds are white by day and night, `cloudHeight` stays 192, and the box round a
  camera inside the layer is culled with blended faces unsorted; rain falls in biomes
  without precipitation, snow ignores height, and streaks stop at any non-air block, with
  no splashes or thunder; chests, beds, bells and lectern books stay terrain; blended
  entities and beams cast no shadow; an entity group with no program on its fallback chain
  draws nothing; `dh_shadow` draws every far vertex with no culling; packed raw-texture
  formats (`R11F_G11F_B10F`, `RGB10_A2`) are skipped.
- ADR 0043: the preview and the path tracer ignore weather (answer 14).

## M20: Animation II (done)

Goal: finer animation control. Items from [animation.md](subsystems/animation.md#open-questions).

Decisions:
1. Graph editor in the timeline's bottom panel as a second view. [Yes]
2. Which engine settings can be animated. [Exposure, spp, fog, sky and water settings; not
   bounces or resolution]

Answers (maintainer, 2026-12-06, all defaults):
1. The graph editor is a second view of the timeline's bottom panel, switched with a
   Dope sheet / Graph segmented control.
2. Newly animatable (exposure, fog density, sky intensity and turbidity and most water values
   were already keyed): `engine.spp` (whole numbers; jobs render each frame to the spp at
   that frame), `sun.seen_intensity`, `sky.seen_intensity`, `sky.color`, `sky.map.pitch`
   and `roll`, each gradient stop's colour and elevation, `night.moon`, `night.stars`, each
   fog layer's height, thickness and density, and material override values (answer 10).
   Not bounces, resolution, switches or modes.
3. Handles: a new `Interp::Bezier` and optional per-key `in`/`out` handles (Δtime, Δvalue),
   aligned by default, Alt-drag breaks one side. Grabbing a handle of a `smooth` or `ease`
   key turns it into `Bezier` with handles from its current tangents, so the curve doesn't
   jump.
4. The position track shows x/y/z as read-only curves in the graph, without handles. Other
   vec3 tracks (look at, colours, prop angles) show one curve per component; a handle's time
   offset is shared, its value offset is per component.
5. Angles show unwrapped in the graph.
6. Keys store `in = [dt, dv…]` and `out = [dt, dv…]`, both optional; the project format stays 2.
   ADR for the key format.
7. Animated textures: each frame, only layers whose animation frame changed are uploaded
   again (no shader change, no extra memory); the shader-pack atlas region too.
8. Texture time: 20 ticks per second from `FrameClock::time`, with `frametime`, the
   `frames` list and `interpolate` (blended on the CPU). Image projects and stills stay at
   time 0 (first frame).
9. LabPBR `_n`/`_s` maps animate by the same rule from their own `.mcmeta`; shader-pack
   custom textures keep their first frame.
10. Material override tracks are `materials.<target>.<field>` (emission, smoothness,
    metalness, ior, subsurface); with repeated targets the track drives the last entry (the
    one that wins).
11. An animated `spp` also sets the viewport's target at the playhead.
12. The first load centres on the camera at the playhead (the first key at t = 0) only when
    the world has no custom centre, chunk set or structure; queue jobs use the camera at
    the in point.
13. Temporal denoising runs in animation jobs only.
14. Method: OIDN per frame, then a GPU pass blending with the previous denoised frame,
    reprojected with camera motion vectors and clamped to the current frame's neighbourhood
    colours (α ≈ 0.2); pixels whose depth, normal or albedo don't match are rejected (a new
    first-hit depth feature).
15. One Temporal checkbox under Denoise, Video projects only, `[engine] temporal_denoise =
    false`; no strength slider.
16. Verify with a GPU test on a short handmade pan: the mean frame-to-frame difference drops
    by a set fraction. ADR for the pass.
17. Prop equipment: `head`, `chest`, `legs`, `feet`, `mainhand`, `offhand` item ids and an
    optional leather dye `#rrggbb` per armour piece; no trims, glint or components; players
    and armor stands only.
18. Items are picked from a searchable combo box of the jar's items.
19. Every equipment layer is loaded up front; a held item whose textures aren't loaded
    reloads the assets, as a new skin does.
20. Mob props: cow, pig, sheep, chicken, squid, glow squid and mooshroom with their variants
    (temperature, sheep colour, sheared, baby, red or brown); position, yaw and head
    animatable; no body or leg pose.
21. Gizmo: three axis arrows and a yaw ring on the selected prop, painted by egui over the
    viewport in every engine; drags snap to 1/16 block (Shift: whole blocks, 15°) and
    auto-key with the stopwatch on.
22. ADRs for key handles and temporal denoising; prop equipment amends ADR 0037.
23. Built in rounds with a review between: tasks 1, 3, 4; then 2; then 6; then 5.

- [x] 1. **Graph editor and Bézier handles** (scene, app). *Verify:* interpolation tests.
      Done (round 1): `Interp::Bezier` with optional `in`/`out` key handles (ADR 0044), the
      Timeline tab's Graph view with key and handle drags; tests in `timeline/tests.rs` and
      `animate/tests.rs`. Found while building: the dope sheet lacked the Weather, Block
      light and Light groups groups, so their tracks had no rows; added with Night and Render.
- [x] 2. **Animated block textures** (assets, render, pt, sp): `.mcmeta` frames follow timeline
      time, the flowing water and lava textures included *(M13 leftover; render-core.md
      "Fluids")*. *Verify:* frame index at given times. Done (round 2):
      `aktis_assets::TextureAnimations` keeps every frame's mips; `TextureAnimator` writes
      only layers whose frame changed, in the preview, the path tracer (with LabPBR maps)
      and the shader-pack atlas. Frames change on whole ticks, as in the game.
- [x] 3. **Animating engine settings** (scene, app), material override values included
      *(M14 leftover; path-tracer.md "Material overrides")*. *Verify:* project round trip;
      values at the playhead. Done (round 1): `engine.spp`, sky colour and map pitch/roll,
      gradient stops, moon, stars, fog layers and `materials.<target>.<field>`; jobs set spp
      and resolve materials per frame. The new list tracks are keyed from the dope sheet
      (no Inspector ◆).
- [x] 4. **Centring the first load on a keyed camera** *(M8)*. *Verify:* load centre follows
      the first key. Done (round 1): `loader::keyed_centre`; the stored request keeps no
      centre, so re-centring and the render queue's comparison are unchanged.

- [x] 5. **Temporal denoising** (pt, app) *(M15 task 10, M7)*: a reprojection pass with
      motion vectors (OIDN has no temporal mode). *Verify:* lower frame-to-frame flicker on a
      test sequence. Done (round 4, ADR 0045): `aktis_pt::temporal` blends each denoised
      animation frame with the last, reprojected by the camera with a new depth feature
      (binding 25, only while a job asks); Temporal under Denoise in Video projects,
      `[engine] temporal_denoise`. A slow pan's mean frame-to-frame difference falls from 7.9
      to 2.5 per channel (`temporal_denoising_lowers_frame_to_frame_flicker`). Found while
      building: an albedo tolerance of 0.1 rejected most of the history at low spp (a
      textured pixel's mean albedo is noisy), so it is 0.3.
- [x] 6. **Props II** (scene, render, app) *(M17 leftover, decisions 8–9; render-core.md,
      scene.md)*: armour and held items on props (the save entities' equipment drawing),
      the seven save mobs as props, and a gizmo to drag a prop in the viewport. *Verify:*
      project round trip with equipment and a mob prop; a dragged prop's position. Done
      (round 3): `PropEquipment` and seven mob kinds (ADR 0037 amendment), item pickers and
      mob options in Inspector › Props, held items loaded with the world (a reload when a
      prop names a new one), and `gizmo.rs` with arrows and a yaw ring; tests in
      `prop.rs`, `project_file/tests.rs`, `mesh/tests.rs`, `loader.rs` and `gizmo.rs`.
      Found while building: a mooshroom's mushroom block was loaded even where the pack has
      none, which would have reported it as an unknown block; it now loads only when the
      blockstate file exists.

M20 closed on 2026-12-06 (maintainer): reviewed and smoke-tested on macOS (rows 121–123).
Leftovers: the Windows (DX12/Vulkan) smoke test (rows 121–123, M23). Accepted limits stay
documented where they are:
- `animation.md`: animated textures change on whole ticks (answer 8); the position track
  shows read-only curves without handles (answer 4); the new list tracks are keyed from the
  dope sheet only; motion blur moves only the camera.
- `render-core.md`, `shader-packs.md`, `assets.md`: Image projects and stills show the
  first animation frame; shader-pack custom textures keep their first frame (answer 9).
- `scene.md`, `render-core.md`: prop equipment has no trims, glint or other components and
  only players and armor stands wear it; mob props have no body or leg pose (answers
  17, 20).
- `app.md`: a new skin or held item reloads the world's assets; the gizmo has no plane
  handles and none for head or limb angles.
- `path-tracer.md`, ADR 0045: temporal denoising follows the camera only (moving props
  aren't reprojected), tiled frames aren't blended, a resumed job restarts the history,
  and the pass's cost on large frames isn't measured.

## M21: Projects II (done)

Goal: workspace comfort. Items from M9 and [app.md](subsystems/app.md#open-questions).

Decisions:
1. Image variants: one view rendered at several times of day or sky settings. [Variants override
   sun, sky and fog only]
2. Dockable panels: `egui_dock` or Aktis's own. [Ask; needs a dependency check]

Answers (maintainer, 2026-12-07, all defaults):
1. Variants override sun, sky and fog only; `[[variants]]` in Image projects (Video ignores
   them); Render variants renders the current view once per variant, labelled
   "View · Variant" in the Renders strip. No views × variants grid, no post settings.
2. `egui_dock` 0.22 (MIT, egui 0.37, Rust 1.95; 0.23 needs egui 0.38), with an ADR.
3. Order 2, 1, 3, 4, 6, 5, 10, 11, 12, 8, 7, 9; the agent stops after each task with its
   commit message.
4. View pictures: taken from the viewport image when a view is saved, stored as
   `views/<id>.png`; Update retakes picture and camera. Save, Rename, Delete and Update are
   undo steps.
5. Templates: File › Save as template… keeps mode, canvas, engine, lighting, materials,
   post and output, not camera, views or timeline; the world only with a check. Stored in
   the settings folder's `templates/`; listed in the New Project dialog's Start from. No
   built-in templates.
6. Copy settings: File › Copy settings from… (a recent project or a folder) with groups
   camera, sky (sun and sky), water, fog, materials, post, render and output (Video only);
   one undo step.
7. Inspect a block: an **Inspect** button like Pick; the next click shows position, state,
   properties, biome and material; Edit material opens Materials, adding an override if
   needed.
8. Diorama: a Camera-tab button setting the NE isometric orthographic view, a clip box equal
   to the loaded area and a transparent background, as one undo step.
9. Several open projects: tabs in the bar, up to 8; only the front project keeps its world
   (switching reloads unless it's the same world); back tabs keep scene, timeline, history
   and queue; no switching while a render runs.
10. Docking: Project panel, Views / Library, Inspector, bottom panel and viewport (not
    closable); one layout per mode in `app.ron`, Reset layout. Task 7 splits into 7a
    (docking) and 7b (several projects).
11. macOS package: exported UTI and document type in `Info.plist`, a document icon from the
    app icon; Open… picks `.aktis` packages as files on macOS. Finder double-click opening
    is out of scope (needs Apple events).
12. Translations: own module (`Lang`, per-language tables), no dependency; English only in
    M21; Chinese (needs a CJK font) is a follow-up.
13. Pass viewer: a Show choice in Render › Passes (passes and light groups, through the
    scene's tonemapper); a Pass PNGs switch writes `NNNN_<pass>.png` / `<frame>_<pass>.png`.
14. Merge… on a worker with a spinner in the strip, one at a time; adaptive sampling's count
    from a non-blocking read-back that may lag a pass or two.
15. `unihex` with zipped `.hex` and `size_overrides`; only the glyphs the world's text uses go
    into the texture; `ttf` stays skipped.
16. ADRs for variants (1), docking and several projects (7) and the macOS package (8).

- [x] 1. **Image variants** (app). *Verify:* one render per variant.
      *Done:* 2026-12-07. ADR 0046; `Variant`, `variant_jobs` and `variant_label` in
      `project_file.rs`, `[[variants]]` with full `sun`/`sky`/`fog` tables; Variants in the
      Image workspace's left panel (Save variant, click to use, ⋯ Update / Rename /
      Delete, Render variants); variants in the undo history. Choices made while building
      (flagged): a variant is a full copy of the three tables, not per-value overrides;
      using one copies it into the scene; Render variants takes one snapshot and runs the
      renders one after another, the bar counting "2 / 3"; Stop, Cancel or a failure end
      the batch; the label goes where a render keeps its view name. Tests: 3 new
      (`variants_change_only_sun_sky_and_fog`, `render_variants_makes_one_job_per_variant`,
      `variant_edits_are_steps`) plus variants in the Image round trip; 1 112 workspace
      tests pass. Not checked by hand: smoke row 125 open.
- [x] 2. **A picture per view and undo for view edits** (app). *Verify:* unit tests.
      *Done:* 2026-12-07. `view_pictures.rs`; `[[views]] picture = "views/NNNN.png"`; views
      in the undo history. Choices made while building (flagged): pictures stay in memory
      until Save (an untitled project has no folder), which writes the named ones, copies
      them on Save As and deletes the rest while keeping them for undo; names are never
      reused while the project is open; rows get a ⋯ menu (Update, Rename, Delete); no
      picture while a render holds the engines; autosave doesn't write pictures (open
      question in app.md). Tests: 5 new (`view_pictures` names, shrinking and numbering,
      save and undo, Save As and rename; `view_edits_are_steps`) plus the picture in the
      project round trip and `View::matches`; 1 109 workspace tests pass. The Views list
      not checked by hand: smoke row 124 open.
- [x] 3. **Project templates** (app). *Verify:* a new project from a template has its settings.
      *Done:* 2026-12-07. `template.rs`; File › Save as Template… (name, World); templates
      in Start from above the recent projects. Choices made while building (flagged): a
      template is a project folder `<Name>.aktis` in `templates/`, and a taken name
      replaces it; besides the camera it drops props and the clip box (placement in a
      world), keeps the frame rate and length (no keys) and the variants; picking a
      template sets the dialog's mode, canvas, fps and length; Start from (templates and
      projects) now also takes variants and output and copies the sky images the scene
      names; no delete or rename in the app (open question). Tests: 3 new (template
      contents, save/list/replace, a new project from a template); 1 115 workspace tests
      pass. Not checked by hand: smoke row 126 open.
- [x] 4. **Copy settings between projects** (app) *(Chunky: SettingsExport)*: choose groups
      (camera, sky, water, fog, materials, output) to copy from another project. *Verify:* only
      the chosen groups change.
      *Done:* 2026-12-07. `copy_settings.rs`; File › Copy Settings From… (a recent project
      or Open… a folder, eight groups with Post and Render added). Choices made while
      building (flagged): Camera and Output start unticked, the rest ticked; Sun and sky is
      `[sun]` and `[sky]` only (not night, clouds or weather) and copies a relative sky
      image into the project folder; Render is `[engine]` without the shader pack and its
      options; Output only Video to Video; the scene groups are one undo step, Render and
      Output aren't undone (like other engine settings). Tests: 2 new; 1 117 workspace tests
      pass. Not checked by hand: smoke row 127 open.
- [x] 5. **Inspect a block** (app): click a block in the viewport to see its state and
      material, and jump to its material override (M14). *Verify:* CPU pick test.
      *Done:* 2026-12-07. `inspect.rs`; Inspector › Materials › Inspect and a card at the
      viewport's bottom left. Choices made while building (flagged): the button sits in the
      Materials tab (where Edit material leads); the card shows id, position, properties,
      biome and the winning override (resolved as the path tracer does) and stays until ✕;
      Edit material adds a block override when none applies (an undo step), or notes that
      the list is full. Tests: 2 new (`the_centre_pixel_picks_the_block_ahead`,
      `the_winning_override_opens_or_one_is_added`); 1 120 workspace tests pass. Not
      checked by hand: smoke row 129 open.
- [x] 6. **Diorama preset** (app): orthographic camera (M11), clip box (M18) and transparent
      background (M12) in one step. *Verify:* preset sets all three.
      *Done:* 2026-12-07. `iso::diorama`; a Diorama button under Isometric in Inspector ›
      Camera. Choices made while building (flagged): the view is centred on the loaded
      area with Height fitted to show all of it on the canvas (5 % margin), the camera at
      least half the area's diagonal + 16 blocks back; the Height slider now reaches 4096
      blocks (`iso::MAX_ORTHO_HEIGHT`) so a big area fits; greyed without a world. Tests:
      1 new (`diorama_sets_view_clip_and_background_and_frames_the_box`); 1 118 workspace
      tests pass. Not checked by hand: smoke row 128 open.
- [x] 7. **Dockable panels and several open projects** (app). *Verify:* layout saved and restored.
      *7a done:* 2026-12-07. ADR 0048; `egui_dock` 0.22; `layout.rs` (`Pane`, default
      layouts, `Layouts` per mode with a version in `app.ron`) and
      `app/workspace/dock.rs`; Window menu (pane checkboxes, Reset Layout). Choices made
      while building (flagged): the Project panel and Views (Image: views and variants;
      Video: camera moves) are separate panes; Deliver, the transport bar and the
      shader-pack options panel stay fixed; no floating windows; a reopened pane goes to
      its default side of the whole area; the bottom pane keeps its size when the Timeline
      is collapsed. Tests: 5 in `layout.rs`; 1 130 workspace tests pass. Checked in the app
      (a temporary bundle): panes and tabs draw, the Window menu lists the panes, the layout
      was restored after a restart; this caught a wrong default split, now fixed and
      tested, and the fixed default seen. Not checked by hand: smoke row 134. 7b
      (several open projects) is next.
      *7b done:* 2026-12-07. ADR 0049; `app/tabs.rs` (`Tabs`, `BackProject`, park and
      restore around `apply_project`); tabs in the workspace bar from two projects; New and
      Open no longer ask to save; ✕ asks for a project with changes; Quit asks for each.
      Choices made while building (flagged): back tabs aren't restored after a restart;
      back projects don't autosave on the timer (a saved one is autosaved once when it goes
      to the back; untitled ones aren't); one project shows its name, not a tab; a new tab
      opens right after the front one; at 8 a note asks to close one; an untitled project
      without changes is replaced instead of kept; back projects free their full-size
      render textures. Tests: 5 in `tabs.rs`, 1 in `theme.rs`. Not checked by hand: smoke
      row 135.
- [x] 8. **`.aktis` as a macOS document package** (app, scripts). *Verify:* Finder shows one icon.
      *Done:* 2026-12-07. ADR 0047; `scripts/macos-info-plist.sh` (used by
      `package-macos.sh`, checked with `plutil -lint`) exports
      `io.github.tribinary.aktis.project` (conforms to `com.apple.package`) and claims it
      as a document type; `project_dir::pick_project` makes Open…, Locate… and Copy
      Settings' Open… file pickers for `aktis`/`toml` on macOS. Choices made while
      building (flagged): the document icon is system-drawn from the app icon
      (`CFBundleTypeIconSystemGenerated`, macOS 11+) instead of a new `.icns`; the picker
      also takes `project.aktis.toml`, so unbundled builds still open projects; role
      Editor, so a double-click starts Aktis on Home. Tests:
      `a_picked_package_or_its_file_opens_the_folder`; 1 125 workspace tests pass. Not
      checked by hand: smoke row 133 (Finder's one icon needs an installed app).
- [x] 9. **Translations** (app) *(app.md)*: English first, strings in one module, Chinese next.
      *Verify:* every UI string comes from the module.
      *Done:* 2026-12-07. `crates/aktis-app/src/strings/` (`Lang`, `tr()`, `fill`, the
      `strings!` macro) and `en.rs` with 840 strings; `lang` in `app.ron`. Moved with a
      one-off script (literals to `tr()`, `format!` text to `fill` with named
      placeholders), then by hand: six `const` tables became functions, two glued plurals
      became two strings each, unclear placeholder names renamed. Out of the table
      (flagged): log lines, command-line text, error chains, file names and keys. Tests: 5
      in `strings/tests.rs`, including the source check; 1 141 workspace tests pass. Not
      checked by hand in the app (the text is unchanged).
- [x] 10. **Pass viewer and pass PNGs** (pt, app) *(M15 leftover, batch B answer 8)*: show one
      render pass or light group in the viewport, and save passes as separate PNGs when
      asked. *Verify:* the shown pass equals its EXR layer tonemapped.
      *Done:* 2026-12-07. `aktis_pt::passes::Show` and `PathTracerSettings::show`: the mix
      uniform has a fourth (emission) weight, a shown pass is one layer at weight 1 in the
      trace and display shaders, so denoise, stamps and read-back follow it; Render › Show
      (with Passes on) and Render › Pass PNGs (`[engine] pass_pngs`, `FrameOutput`).
      Choices made while building (flagged): Show offers the four light passes and Image
      (albedo and normal keep their AOV views); Show isn't saved and renders always write
      the image; Pass PNGs are the raw (not denoised) passes; Merge… doesn't write them.
      Tests: 2 new (`pass_pngs_are_named_after_the_frame`,
      `pass_pngs_are_the_exr_layers_tonemapped`), the light-groups GPU test checks each
      shown pass, redrawn and traced, against its EXR layer tonemapped; 1 122 workspace
      tests pass. Not checked by hand: smoke row 130 open.
- [x] 11. **Render work off the UI thread** (pt, app) *(M15 leftover; app.md, path-tracer.md
      "Adaptive sampling")*: Merge… reads, sums and denoises on a worker; adaptive sampling
      counts finished pixels from an asynchronous read-back. *Verify:* no UI frame over
      100 ms during a 4K merge; the count still ends the render.
      *Done:* 2026-12-07. `dumps::merge_into` / `spawn_merge` run Merge… on a thread; the
      Image workspace polls it every frame (`poll_merge`) and the strip shows a spinner
      and "Merging". The path tracer's count copies the accumulation to a buffer mapped
      without waiting and counts it on a worker (`start_count`, `collect_count`), one at a
      time. Choices made while building (flagged): the merge's render number is taken when
      it starts, so renders can run during a merge; a merge ending after its project closed
      leaves its files unlisted; a loaded dump is still counted at once. Tests:
      `a_merge_runs_on_a_worker_and_saves_the_render`, and the adaptive GPU test checks the
      lagging count ends a loose-threshold render early (81 of 1 024 spp); 1 123 workspace
      tests pass. Not checked by hand: smoke row 131 (the 100 ms frame check) open.
- [x] 12. **Unicode font fallback** (assets) *(M16 leftover, decision 8; assets.md "Fonts")*:
      the `unihex` provider, so sign and text display text outside the bitmap pages (Chinese
      among it) shows its glyphs instead of the placeholder box. *Verify:* a handmade
      `.hex` file draws its glyph.
      *Done:* 2026-12-07. `unihex` in `font.rs`: zipped `.hex` files, `size_overrides`;
      `Font::load_for` reads only the characters the world's signs and text displays use
      and packs them into one page (scale 0.5, so such signs get 2× supersampling); `ttf`
      stays skipped. Choices made while building (flagged): advance = span ÷ 2 + 1 font px;
      an empty glyph advances 1; the first definition in the zip wins; `Font::load` reads
      no `unihex` glyphs. Tests: `unihex_glyphs_come_from_a_zipped_hex_file`, and
      `stack_real.rs` loads 中 from a real jar (opt-in, not run here: no jar on this
      machine); 1 124 workspace tests pass. Not checked by hand: smoke row 132 open.

M21 closed on 2026-12-07 (maintainer): reviewed and smoke-tested on macOS (rows 124–135).
Leftovers: the Windows (DX12/Vulkan) smoke test (rows 124–132, 134–135; row 133 is macOS
only) and Finder opening a double-clicked project (answer 11, ADR 0047), both M23 tasks 1
and 4; the Chinese UI (answer 12), M23 task 5. Accepted limits stay documented where they
are:
- `app.md`: a variant holds only sun, sky and fog; autosave doesn't write view pictures;
  templates can't be renamed or deleted in the app; a merge finishing after its project
  closed leaves its files unlisted; back tabs aren't restored after a restart and untitled
  back projects aren't autosaved; one field per English text, and error chains, log lines
  and command-line text stay in English.
- `path-tracer.md`: adaptive sampling's count lags a pass or two.
- `assets.md`: `unihex` advances and "first definition wins" aren't checked against the
  game; `ttf` providers stay skipped.
- ADR 0048: no floating panes; the bottom pane keeps its size when the Timeline is
  collapsed.

## M22: Big worlds II (done)

Goal: bigger and smoother worlds. Items from [far-terrain.md](subsystems/far-terrain.md#open-questions).

Decisions (the milestone had none listed; asked at its start):
1. Order of the tasks. [8, 3, 6, 7, then section-level engine geometry with 5, then 1, 2, 4;
   a check-in after each task]
2. ADRs. [Three: section-level engine geometry (1, 2, 5), far-terrain spans (4), images
   written to disk (7)]
3. What updates piece by piece. [A chunk column in every engine: pooled GPU buffers with a
   range per chunk (preview, shader packs: a slot allocator per pass; path tracer: quads and
   brick data in slot pools, the brick table rebuilt when the area moves); the CPU keeps
   per-chunk meshes]
4. Far terrain on re-centring. [Reuse the overlap: read only chunks that enter or get a
   finer level; coarser levels come from the columns in hand]
5. Chunk streaming. [In the editor the detail square slides ring by ring as the camera
   crosses chunks, loading in the background and dropping a ring 1 chunk past the radius;
   it replaces the full reload at `max(D/2, 2)`]
6. Render jobs. [A per-job Follow camera option, off by default; each frame's area depends
   only on its camera, so jobs stay deterministic]
7. Memory while streaming. [The budget sizes the radius as today; a slide peaks at steady
   plus one ring]
8. Hiding cave faces. [Flood-fill air from above the highest block and from the selection's
   sides through every block that isn't a full opaque cube; faces touching only unreached
   air are dropped; entities kept]
9. Camera in a cave; setting. [The camera's cell at load seeds the fill too; a project
   toggle Hide caves, on for new projects, off when missing]
10. Far overhangs. [Up to 4 solid spans per column in rings L0–L2 (a section scan), the
    heightfield beyond; gaps smaller than the column dropped; every engine draws them, the
    path tracer's max pyramid stays the bound]
11. Live reload of far terrain. [Also watch the far area's region headers and refresh their
    far columns]
12. Far lights. [A far column whose top or floor block glows is an emitter on its top face
    (area 2ⁿ × 2ⁿ), in the global alias table plus a 2D grid of one cell per chunk; the 3D
    grid stays on the detail area]
13. Canvas cap. [Image renders up to 65 536 px; video stays 16 384]
14. Big-image formats. [Only PNG and EXR above 16 384: EXR tile by tile with its pass
    layers, PNG row by row holding one tile row in 8 or 16 bits; `png` as a direct
    dependency; Stop finishes the file with the rows done (the rest transparent); dumps
    and resume per tile as now]
15. Pre-1.13 id table. [Handmade from documentation, every 1.12.2 id and data value; states
    from block entities (bed colour, flower pot, skull, banner, note block) read from them;
    neighbour-dependent states (fence, wall, pane and bar connections, stair shape, upper
    halves of doors and tall plants, snowy grass, chest type) set in one pass after the
    load; the rest default]
16. Pre-1.13 range. [Anvil saves 1.2–1.12.2; no McRegion (`.mcr`) or `.schematic`; old
    biome bytes through `legacy::biome_name`; old entity ids renamed for paintings, item
    frames and the seven mobs; a handmade NBT chunk as the fixture]
17. Platforms. [No wgpu feature missing on Metal or DX12/Vulkan; pooled buffers stay under
    `max_buffer_size`, like the streamed shader-pack upload]

Answers (maintainer, 2026-12-08, all defaults). Amended in task 3 (maintainer,
2026-12-08): decision 8 seeds a side only where no far terrain covers it, since far boxes
hide what the cut shows (measured 47 % fewer quads at radius 8, against 10 % with the sides).

- [x] 1. **Re-centring that keeps the overlap** (world, render, pt, sp). *Verify:* chunks in
      both areas aren't re-read.
      *Done:* 2026-12-08. A move worker (`app/move_area.rs`) moves the blocks
      (`World::move_area`: only entering chunks read), the far terrain (`World::move_far`)
      and the entities, builds the assets for the moved blocks with the same stack, and
      meshes the entering, leaving-adjacent and cave-changed chunks with their ring round
      the kept origin; the far geometry is rebuilt whole beside it. Every resident engine
      swaps the chunks in (the path tracer's box moves); a changed texture array, an
      origin drift past 4 096 blocks or busy engines rebuild from the moved blocks instead.
      Flight across `Test` (detail 8, far 128): 85 instead of 289 detail chunks read, the
      worker 0.33–0.47 s instead of 0.49–0.60 s, no whole-world rebuild on the main thread;
      two of eight moves rebuilt for new textures. Not verified: flying by hand in the app.
      Answers (maintainer, 2026-12-08, all defaults): the overlap keeps its
      blocks, mesh and per-chunk engine ranges; entering chunks are read and meshed with
      their ring, leaving ones freed; the mesh origin stays and moves (with a rebuild from
      the kept blocks) past 4 096 blocks; new block states and biomes are added to the
      assets in place, and a texture the array lacks (new sign text, banners, heads too)
      rebuilds engine geometry from the merged blocks without re-reading chunks; entities
      are read for entering chunks only, players whole; the path tracer's grid box moves,
      edge bricks, the coarse table and the light set rebuilt; far terrain reads only
      entering or finer chunks, coarser levels from columns in hand, chunks leaving the
      detail area from its blocks, engine far geometry rebuilt whole; the cave mask rebuilt
      whole with changed chunks re-meshed; anything that can't patch rebuilds engine
      geometry from the merged blocks; the trigger stays `max(D/2, 2)` until task 2; a
      moved-equals-fresh test, the flight measured before and after, one commit message.
- [x] 2. **Chunk streaming** around the camera. *Verify:* memory stays inside the budget on a
      long camera path. *Done (2026-12-08):* the area slides to the camera's chunk once the
      camera is two chunks out; texture arrays grow in place (`TextureArray::extended`,
      engines' `set_textures`, `Atlas::grown`); Follow camera jobs move the world before
      each frame (app: a move, command line: a fresh load); `real_world_streaming_flight`
      on `Test`: 62 slides over 2 000 blocks, none rebuilt, peak 542 MiB against a 1 994 MiB
      estimate (far-terrain.md → "Re-centring"); ADR 0051 amended.
      Answers (maintainer, 2026-12-08, all defaults): the detail square keeps
      radius D and its centre moves to the camera's chunk once the camera is more than 1
      chunk away (`recentre_target` becomes this rule); one slide at a time, the next
      jumping to where the camera is then; far terrain moves with every slide, its engine
      geometry rebuilt whole (measured; patching by chunk stays a follow-up); task 1's
      default 3 amended: new texture layers are appended so old layer numbers stay valid,
      engines upload only the new array and keep their geometry, a full rebuild only when
      the layer size changes or the array passes the device limit; slides pause during a
      load, playback, a queue run or a job, and with a custom Centre; render jobs get a
      per-job Follow camera (`[output] follow_camera`, snapshotted into queued jobs, one
      toggle, no CLI flag), each frame's area centred on its camera's chunk with no slack,
      moved synchronously before the frame; an opt-in `real_world_streaming_flight`
      (~2 000 blocks, macOS footprint under the budget estimate) and a handmade-save slide
      test; no new indicator; ADR 0051 amended; one commit message.
- [x] 3. **Hiding unseen cave faces** (render). *Verify:* fewer quads, same image from the
      surface.
      *Done:* 2026-12-08. `mesh/caves.rs`: `CaveMask` flood-fills every cell that isn't a
      full opaque cube from the selection's top, its open sides (`CaveSides`: those far
      terrain doesn't cover, amended decision 8) and the camera's cell (decision 9);
      uniform sections are one node, mixed ones a 4096-bit mask (~7 KiB per chunk). The
      mask rides in `MeshAssets`, so every later mesh agrees. Look setting Hide caves
      (on for new projects, off when a file lacks it). Test save, radius 8: 1.38 M → 0.73 M
      quads (47 %) with far terrain round it, 1.25 M (10 %) without; radius 32 with sides
      open: 12.5 %, 1.4 s, 32 MiB. Preview from 3 surface cameras: no pixel off by more than
      1 step (`tests/caves_real.rs`). Entities are kept.
- [x] 4. **Overhangs and caves far away** (world, render). *Verify:* an overhang shows in far
      terrain. *Done (2026-12-10):* far columns in rings L0–L2 keep up to three air gaps
      under their ground (`lod::Gap`, a section scan), and every engine draws the spans
      between them (`aktis_render::lod::spans`: preview and shader-pack quads with
      undersides, path-tracer gap records walked per cell); ADR 0052. `far_overhangs_match_the_preview`
      (GPU: albedo view = preview, 0.00 % differ; 14–20 % differ from the solid plateau),
      the brute-force walk with gaps and upward rays, a handmade arch chunk. `Test`, far 128:
      1.52 far quads per column (1.18 without gaps), far read 0.25–0.28 s (0.13 s before);
      `Test2` 1.86 (1.06); streaming slides 0.59–0.65 s of worker time (0.32–0.40 s), peak
      548 MiB against 2 077 MiB; the budget's bytes per far column 200 / 260 / 770 B
      (far-terrain.md → "Spans"). Not verified: in the app on a real world, and in a
      shader pack by eye.
      Answers (maintainer, 2026-12-10, all defaults, then one change): gaps in a per-chunk
      side table (10 B each), the column stays the top span; solid = `MOTION_BLOCKING`
      without fluids (leaves solid, plants and the like open); the first 3 gaps from the
      top, the lowest kept span to the bottom; gaps lower than the column's width filled;
      coarse cells open where all their columns are; heightmaps still give the top, the
      section scan the gaps; no setting, every save kind; tops and walls in the span's top
      block, undersides in the block over the gap; water unchanged; every engine draws
      spans, far lights stay on the column's top, the max pyramid stays the bound; moves
      and live reload carry gaps, the budget re-measured; ADR 0052, a handmade arch, one
      commit message. Changed after measuring (maintainer, 2026-12-10): only gaps that open
      air reaches within the chunk are kept ("sky-reached only"): every gap made 4.4× the
      far quads on `Test` (5.1 per column) with no visible difference from the surface.
- [x] 5. **Section-level live reload** (render, pt, sp, app) *(M10 leftover)*: when the game
      saves chunks, re-mesh and upload only their sections in each engine (M10 rebuilds the
      whole detail area from the reused blocks) and refresh their far columns. *Verify:*
      a changed chunk updates without a full rebuild; the image matches a fresh load.
      Answers (maintainer, 2026-12-08, all defaults): the unit is the chunk column,
      re-meshed with its 8 neighbours; the CPU keeps every chunk's `WorldMesh` sections
      whatever the engine, and path-tracer quads and pack vertices are derived per chunk,
      so switching engines no longer re-meshes (amends ADR 0020; budget per-chunk costs
      re-measured); the cave mask is rebuilt whole on the worker and chunks whose mask
      changed are re-meshed too; the path tracer keeps quads, brick data and quad info in
      slot pools (one buffer each, grown by copy within `max_storage_buffer_binding_size`),
      rebuilds the bricks of the changed chunks and their neighbours and the light set
      whole, and restarts accumulation; preview and shader packs match a fresh load pixel
      for pixel, the path tracer bit for bit without glowing blocks and within noise with
      them; far columns of reloaded chunks refresh, with decision 11; a full rebuild when
      more than 25 % of the area's chunks change or a pool can't grow; one task in steps,
      one commit per step.
      *Done:* 2026-12-08 (ADR 0051). Sections sorted by chunk column (`section_order`),
      `mesh_chunks` / `replace_chunks`, the mesh kept in `PackWorld`; `RangeAlloc` pools in
      the preview (pages per pass), the path tracer (`GridLayout`: chunk-aligned grid with
      a ring, a slot per chunk in the quad, brick and list pools, built batch by batch) and
      shader packs (pages, one draw list in mesh order); `update_world` in each engine. The
      reload worker reads the chunks, checks a patch is safe (no new states or biomes,
      block entities unchanged, at most a quarter of the chunks), rebuilds the cave mask
      and adds the chunks it changed, re-meshes them with their ring and builds far
      geometry; far chunks come from a second watcher over the far area
      (`World::reload_far`, decision 11), and the shader pack's Distant Horizons mesh is
      rebuilt when detail chunks change. Fresh-load equality checked in every engine on
      Metal (preview and shader packs 0 bytes off; path tracer bit-equal, means equal with
      glow). `m8_big_world` at radius 64: peak 11.5 → 11.9 GiB, shader-pack build 4.8 →
      2.8 s; budget Path Tracer 1 450 → 1 500 KiB, Shader Pack 1 180 → 1 500 KiB per chunk.
      Not done (accepted): far geometry is rebuilt whole when far chunks change; the app's
      own footprint wasn't measured again.
- [x] 6. **Lights in far terrain** (pt) *(M14 leftover; path-tracer.md "Glowing blocks as
      lights")*: glowing blocks beyond the detail area (lava, lit far columns) join the light
      grid. *Verify:* far lava lights the terrain round it; the sum of light unchanged within
      noise.
      *Done:* 2026-12-08. Answers (maintainer, all defaults): emission = material override,
      else light level ÷ 15 (no maps); far hits glow with MIS; `GRID_SHARE` split equally
      between the 3D and far grids at a point; the far grid lists far lights only, reach 1
      chunk; a light word per far column (+4 B); `light_count()` stays near quads, far
      columns in the log; no extra cap. `FarLightSource` / `FarEmitter` (`far.rs`),
      `LightSet::build_with_far` and `FarGrid` (`lights.rs`), the shader's far records, far
      grid and far-hit emission; mode All leaves far lights to bounces. Checked by
      `far_lava_lights_the_terrain_round_it` (light sampling 0.2022 vs hit-only 0.2021) and
      unit tests; `Test` at far 128: 302 glowing columns, 1 ms. Path-tracer far estimate
      140 → 160 B per column.
- [x] 7. **Images past 16 384 px** (pt, render, app) *(M15 leftover; app.md "Render queue" →
      Tiled frames)*: tiled frames written to disk tile by tile (EXR tiles, PNG rows) instead of
      put together in RAM, so the canvas cap can rise. *Verify:* a 32 768² render stays
      within a set memory bound and matches the in-RAM result at a size both can do.
      *Done:* 2026-12-08 (ADR 0050). Image canvases 16–65 536 px, Video 16–16 384
      (answer 13). `export::TileStream` (tiled EXR with the frame's tiles on its own
      thread; PNG through `png`'s stream writer a row of tiles at a time, 8 or 16 bits);
      every tiled PNG/EXR frame streams, with its EXR copy and pass PNGs, as `.part` files
      renamed at the end; a tiled JPEG keeps the in-RAM `Assembly`, JPEG greyed out in
      Export over 16 384 and big JPEG jobs write PNG (answer 14). Stop finishes the files
      with the tiles done and the current one (`JobRunner::stop_streamed`); a finished tile
      waits while one is queued for the writer. Checked by `export::stream` tests,
      `streamed_tiled_frames_equal_whole_frames` and the opt-in 32 768²
      `big_renders_stream_within_a_row_of_tiles` (Metal: 302 s in 4 096² tiles, the writer held at most 768 MiB, a band plus a tile;
      peak resident 10.4 GiB with the GPU tile buffers; EXR copy 6.6 GiB). Not done (accepted): Export
      from the history reads the whole file; a stopped denoised frame mixes denoised and
      raw tiles.
- [x] 8. **Pre-1.13 saves** (world) *(M18 leftover, answer 15; world.md "Older saves")*:
      numeric block ids and data values (`Blocks`, `Add`, `Data`) turned into today's
      block states through a handmade id table, with the old biome bytes, so 1.12 and older
      saves load (they fail with one log line since M18 task 7). The same table could
      later read MCEdit `.schematic` files (out of scope for M18, answer 3). *Verify:* a
      generated pre-1.13 chunk loads with today's names.
      *Done:* 2026-12-08. `legacy/ids.rs` (every 1.12.2 id and data value, answer 15),
      `legacy/numeric.rs` (chunk conversion; block-entity and vertical states),
      `legacy/connect.rs` (fences, panes, walls, stairs, chests, redstone wire over the
      grid after a load or live reload), `legacy::modernize_entity` (old entity ids, 2D
      item-frame facing, painting names; answer 16). McRegion saves show "Made before 1.2:
      not supported" (`LevelInfo::format_version`). Checked by `legacy/tests.rs` (a
      handmade 1.12.2 chunk) and `ids.rs` tests; smoke-test row 136 is for the
      maintainer. Not done (accepted): `.schematic`, item ids and damage values inside old
      item frames, note-block instruments, vine tops and stem attachment.

M22 closed on 2026-12-10 (maintainer): reviewed and smoke-tested on macOS (row 136).
Leftover: the Windows (DX12/Vulkan) smoke test of row 136 and of the flights, live reload,
Hide caves, big tiled renders and far overhangs it builds on, added to M23 task 1. Accepted
limits stay documented where they are:
- `far-terrain.md`: far geometry is rebuilt whole when far chunks change or the area moves
  (patching it by chunk if flights show it); an overhang opening only into the next chunk
  is drawn solid (ADR 0052); far lights are coarse (also `path-tracer.md`).
- `render-core.md`: the cave mask isn't redone when the camera moves into a sealed cave
  after the load.
- `app.md`: a streamed PNG holds a row of tiles and a tiled JPEG stays in RAM; Export from
  the history reads the whole file; a stopped denoised streamed frame mixes denoised and
  raw tiles.
- `world.md`: items inside old item frames and on armor stands keep their old ids;
  `.schematic` files, note-block instruments, vine tops and stem attachment aren't read.

## M24: Shader-pack compatibility III (done)

Goal: the packs named for M19 render fully, coloured light included. Items from M19's
leftovers and [shader-packs.md](subsystems/shader-packs.md#open-questions).

Decisions (answered 2026-12-10, all defaults):
1. `IRIS_FEATURE_<X>` is defined only when the pack lists X in
   `iris.features.required/optional` and Aktis supports it: `CUSTOM_IMAGES`,
   `COMPUTE_SHADERS`, `PER_BUFFER_BLENDING`, `HIGHER_SHADOWCOLOR`, `ENTITY_TRANSLUCENT`,
   plus `FADE_VARIABLE` and `BLOCK_EMISSION_ATTRIBUTE` (answer 3). A required flag Aktis
   lacks fails the build with an error naming it.
2. Vertex-stage image writes don't move to the fragment stage (a fragment exists only for
   quads that reach the shadow map, and Complementary's voxel volume is wider than its
   shadow distance). Instead the shadow vertex stage is compiled again as a compute
   shader that reads the pack's vertex buffer and runs once per vertex before the shadow
   pass, keeping only the image writes; the draw's vertex stage drops them. New ADR.
3. `FADE_VARIABLE`: `mc_chunkFade` = 1 (chunks are always faded in).
   `BLOCK_EMISSION_ATTRIBUTE`: `at_midBlock.w` = the quad's light emission 0–15.
4. `MC_OS_MAC` is no longer defined on macOS (its workarounds are for Apple's OpenGL;
   Complementary turns coloured light off with it). Windows and Linux keep theirs.
5. Storage buffers (`bufferObject.N`, flag `SSBO`) are out of scope: the flag stays
   undefined, so Unbound's world-space reflections stay off; recorded as an open
   question.
6. Packs: Photon v1.4, Sildur's Vibrant v2.02 High, Complementary Unbound r5.10.1 (from
   Modrinth).
7. Task 1: each pack at default options, plus the coloured-light options (Unbound
   `COLORED_LIGHTING=256`, Photon `COLORED_LIGHTS`). Photon's newer Iris program names are
   mapped as Iris does where Aktis has the geometry; Photonics and Voxy programs are
   ignored. Anything that's a project of its own is recorded, not fixed.
8. Order: task 2, then 3, then 1.
9. Tests: compile tests for the flags; a handmade-pack GPU test whose vertex-stage write
   lands, also for a quad outside the shadow frustum; census runs on the five packs; new
   smoke-test rows for the three packs and BSL with `MULTICOLORED_BLOCKLIGHT` (macOS by
   the maintainer; Windows rows join M23's list).

- [x] 1. **Test packs** (sp) *(M19 leftover, answer 2)*: Photon (compute, images, many
      options), Sildur's Vibrant (simple, classic) and Complementary Unbound (voxel coloured
      light through `shadowcomp`) build and render; fix what they need or record it.
      *Verify:* each builds without errors and renders a world (smoke-test rows).
      **Done:** Sildur's Vibrant (21 of 21 programs) and Unbound (30 of 33, the same as
      Reimagined) render cleanly; Photon builds 59 of 64 (the rest are disabled programs
      that `#error`, an inactive one and `dh_water` without Distant Horizons) and renders,
      with dark block sides away from the sun (recorded). Fixes: matrix and struct
      varyings split, unfed fragment inputs, narrow fragment outputs widened, `OpSMod` →
      `OpSRem`, stage files without `#version`, `SHADER_FLOAT16_IN_FLOAT32`, raw custom
      textures matched by dimension and keyed up to the first dot, `m.c.r` custom uniforms
      and `CAT_*`/`PPT_*`. Photon's program names already map (only Colorwheel, Photonics
      and Voxy programs are left out). Coloured light: Unbound `COLORED_LIGHTING=256` works;
      Photon `COLORED_LIGHTS` builds except `shadowcomp` (an image passed to a function
      without a format; recorded). Checked with `pack_real` on Test (`AKTIS_TEST_SP_OPTIONS`
      added there) and the census on all five packs; BSL and Reimagined unchanged at
      defaults. Smoke rows 140–141 (macOS rows by the maintainer).
- [x] 2. **Iris feature flags** (sp) *(M19 leftover; shader-packs.md)*:
      `iris.features.required/optional` and the `IRIS_FEATURE_*` macros
      (`IRIS_FEATURE_CUSTOM_IMAGES`, `IRIS_FEATURE_COMPUTE_SHADERS`, …) for what Aktis
      supports; a pack requiring a missing feature gets an error. *Verify:* compile tests;
      Complementary's `customTexture.textureAtlas` path is exercised.
      **Done:** `macros::SUPPORTED_FEATURES`, properties read again with the flags,
      `CompileError::MissingFeatures`; `MC_OS_MAC` dropped; `mc_chunkFade` = 1;
      `at_midBlock.w` = emission. Compile tests pass. The `textureAtlas` line sits behind
      `WORLD_SPACE_REFLECTIONS > 0`, which needs storage buffers (answer 5), so it isn't
      exercised; the block-atlas custom texture keeps its M19 test.
- [x] 3. **Image writes from vertex stages** (sp) *(M19 task 2 limit; shader-packs.md)*:
      BSL's and Complementary's voxelisation writes images in the shadow vertex stage,
      which wgpu forbids; move those writes to the fragment stage where possible, so
      coloured block light works. *Verify:* a handmade pack's vertex-stage write lands;
      BSL with `MULTICOLORED_BLOCKLIGHT` shows coloured light.
      **Done:** as answer 2, a compute replay of the shadow vertex stage (ADR 0054).
      `replay_gpu` lands writes inside and far outside the shadow distance (and fails
      without the dispatch). BSL `MULTICOLORED_BLOCKLIGHT` and Complementary
      `COLORED_LIGHTING=256` show coloured light at night. Vertex-stage image atomics are
      no-ops; entity and `dh_shadow` writes are dropped (recorded).

M24 closed on 2026-12-10 (maintainer): reviewed and smoke-tested on macOS (rows 140–141).
Leftovers:
- The Windows (DX12/Vulkan) smoke test of rows 140–141, with the inter-stage varying limit
  Photon's `deferred4` needs (19 locations): M23 task 7.
- Photon's dark block sides, Photon's coloured-light `shadowcomp` (an image passed to a
  function without a format), storage buffers (Unbound's world-space reflections and its
  `customTexture.textureAtlas`), and vertex-stage image atomics and entity shadow writes
  (Complementary's coloured light from items and entities): M25 tasks 1–4.

Accepted limits stay documented in `shader-packs.md` → Open questions: the vertex replay
runs every frame over every terrain vertex; `dh_shadow` vertex-stage writes are dropped;
`biome_category` is always 0.

## Planned milestones (M23, M25)

Everything planned after 0.1.0 lives here: the items from earlier milestones' out-of-scope notes
and the subsystem docs' open questions, plus features studied in
[Chunky](https://github.com/chunky-dev/chunky) (2026-12-03). Milestones are in suggested order,
but each one stands on its own and can be started in any order.

Rules for building them:

- **Clarify first** (CLAUDE.md §2). Each milestone lists its **Decisions**: questions with the
  default an agent would pick. Ask them, together with anything new, before writing code. Write
  the answers into the milestone, the way M2–M14 record theirs.
- **Chunky is GPL-3.0** (CLAUDE.md rule 6). Read it only to understand behaviour; re-implement
  from that understanding and name the Chunky class you read in the subsystem doc. Never copy its
  code or assets (for example its aperture-mask images or built-in water normal map).
- Tasks marked *(Chunky)* come from Chunky; the others come from the milestone or doc in
  brackets.
- Every task updates its subsystem doc, `CHANGELOG.md` and this file. Make an ADR for
  file-format or engine-architecture choices.
- New scene and project fields are optional and fall back to defaults, so older projects still
  open ([scene.md → File format](subsystems/scene.md#file-format)).

### M23: Platforms & signing (in progress)

Goal: the Windows build checked by hand and both platforms signed. Needs the maintainer
(hardware, certificates and a translator), so an agent can only prepare it. See
[ci-and-release.md](dev/ci-and-release.md).

Decisions (answered 2026-12-10, all defaults):
1. Task 1 is ticked (the maintainer ran the Windows smoke test); tasks 2–3 wait for
   certificates and stay open.
2. Finder opening: a macOS-only module installs an Apple-event handler for "open
   documents" from `NSApplicationWillFinishLaunchingNotification`, leaving winit's delegate
   alone; `objc2` 0.6 and `objc2-foundation` 0.3 become direct dependencies (AppKit's
   notification name is spelled as a string, so `objc2-app-kit` isn't needed).
3. A launch by double-click opens that project instead of the last one.
4. While running: each project opens in a new tab, or its tab comes to the front; nothing
   is asked.
5. macOS only (a project is a plain folder on Windows); ADR 0047 is updated, no new ADR.
6. Chinese is Simplified only (`Lang::ZhHans`).
7. The agent drafts the table; a translator reviews it (app.md says so until then).
8. Font: Noto Sans SC (OFL 1.1), one regular weight cut to GB2312 plus the table's
   characters, compiled in and kept behind Inter in every language.
9. Edit › Language next to Reduce motion, names in their own language, switching at once.
10. English until a language is picked; no locale detection.
11. Shader-pack option labels read the pack's `zh_cn.lang` in Chinese, else `en_us.lang`.
12. Tests: placeholders match English; the font has every glyph the table uses.
13. A new ADR for the CJK font.
14. Native menu bar (task 6): macOS only; Windows and Linux keep the in-window menus.
15. With `muda` (MIT/Apache-2.0), not hand-written `objc2` menus.
16. Menus: Aktis (About, Hide, Hide Others, Show All, Quit), File and Edit as before,
    Window as before plus Minimize; text from the strings table, rebuilt on a language
    change.
17. On Home the menu bar stays; items that need a project are greyed.
18. Menu shortcuts are native and run the same actions; no Cut/Copy/Paste/Select All items
    (text fields keep those keys); ⌘Z/⇧⌘Z go to a text field being edited, else the project.
19. Panel menus (⋯, Add, Export, Mob) stay in the window.
20. The workspace bar keeps the mark, project tabs and its other controls, without the
    three menus.

Decisions for task 8 (answered 2026-12-17, all defaults):
21. Ask once at the first start ("Check for updates?"); then at most once a day, with a
    switch in Edit › Updates.
22. Download in the background; install on quit, or at once with "Restart to update".
23. Channels Stable and Beta; an install follows its own version's channel until changed.
24. The manifest is signed with minisign; the maintainer makes the key, the public key is
    compiled in, the secret is a repository secret.
25. When the app's folder can't be written, open the download for the user instead.
26. The portable Windows `.zip` updates in place too.
27. A new crate, `aktis-update`, used only by the app.
28. Mirrors: a list compiled in (GitHub only for now) and `AKTIS_UPDATE_SOURCES` to
    override it; mirrors added by users and a signed mirror list come later.
29. Full packages only; no delta updates.

- [x] 1. **Windows smoke tests** for M3–M22 rows (DX12 and Vulkan; M21: rows 124–132,
      134–135; M22: row 136). *Passed* (the maintainer, 2026-12-10).
- [ ] 2. **Signed and notarized macOS builds** in the release workflow. *Waiting for an
      Apple Developer ID certificate.*
- [ ] 3. **Authenticode-signed Windows installer** in the release workflow. *Waiting for a
      code-signing certificate.*
- [x] 4. **Finder opens projects** (app) *(M21 leftover, answer 11; ADR 0047, app.md)*:
      handle macOS "open document" events, so a double-clicked `.aktis` package opens in
      Aktis (in a new tab when it's already running). *Verify:* with the installed app,
      a double-click opens the project. *Done 2026-12-10:* `open_documents.rs`, ADR 0047
      addendum; checked by hand with smoke-test row 137.
- [x] 5. **Chinese UI** (app) *(M21 leftover, answer 12; app.md "UI text")*: a Chinese
      table (`Lang` variant, every `Strings` field filled), a language choice, and a UI
      font with CJK glyphs (licence checked, both platforms). *Verify:* the table
      compiles and the UI shows Chinese without missing glyphs. *Done 2026-12-10:*
      `strings/zh_hans.rs` (draft, awaiting a translator's review), Edit › Language, pack
      labels from `zh_cn.lang`, Noto Sans SC cut to GB2312 (2.45 MB, ADR 0053); the glyph
      test covers the table; smoke-test row 138.
- [x] 6. **Native macOS menu bar** (app) *(added 2026-12-10, answers 14–20)*: File, Edit and
      Window move from the workspace bar to the system menu bar on macOS, with an Aktis
      app menu. *Verify:* the menus work from the menu bar on Home and in a workspace, and
      their shortcuts still work. *Done 2026-12-10:* `menu_bar.rs` with `muda`,
      `app/workspace/menus.rs`; smoke-test row 139.
- [ ] 7. **Windows smoke test for M24** *(M24 leftover)*: rows 140–141 on DX12 and Vulkan
      (Photon, Sildur's Vibrant and Complementary Unbound render; coloured block light in
      Complementary and BSL). Check that Photon's `deferred4` pipeline builds: it needs 19
      inter-stage locations (shader-packs.md → Open questions). *Verify:* the rows pass on
      both backends.
- [ ] 8. **App updates** (new crate `aktis-update`, app, release workflow) *(added
      2026-12-17, answers 21–29; ADR 0057, updates.md)*: check GitHub (and later mirrors)
      for a newer release, download it in the background and install it on quit.
      *Verify:* with a signing key and two signed releases, an installed `Aktis.app`, an
      installer install and a portable folder each update and restart. *Code done
      2026-12-17:* `aktis-update` (manifest, signature, sources, download, swap) with unit
      tests, `updates.rs`, Edit › Updates, the signed manifest in `release.yml`,
      `/RELAUNCH=1` in `aktis.iss`. *Waiting for* the maintainer's minisign key
      (`keys.rs` and the `UPDATE_SIGNING_KEY` secret) and a release to try it on.

### M25: Shader-pack compatibility IV (planned)

Goal: what M24 left of Photon and Complementary. Items from M24's leftovers and
[shader-packs.md](subsystems/shader-packs.md#open-questions).

Decisions (defaults in brackets):
1. Task 1: find the cause by rendering Photon in Iris side by side on the same world and
   comparing `deferred4`'s inputs (normals, light levels, AO), then fix it in Aktis.
   [Yes; if the cause is a pack bug that Iris hides, emulate what Iris does.]
2. Task 2: inline a function that takes an image parameter at each call with a global
   image, so the image keeps the global's format. [Yes, only when every call passes a
   global image; otherwise keep the error.]
3. Task 3: storage buffers (`bufferObject.N` as wgpu storage buffers, flag `SSBO`, M24
   answer 5). [In scope only if tasks 1–2 leave room; sizes above the device's
   `max_storage_buffer_binding_size` fail with a message. Needs an ADR.]
4. Task 4: replay vertex-stage image atomics by turning them into compute atomics in the
   replay (`atomicMax` on a storage buffer copy, or naga image atomics where the backend
   has them), and replay the entity and block-entity shadow programs too. [Yes for the
   entity replay; atomics only through what naga's SPIR-V reader accepts by then.]
5. Tests: a handmade-pack GPU test per task; census and `pack_real` on Photon and
   Complementary Unbound; smoke-test rows. [Yes.]

- [ ] 1. **Photon's side lighting** (sp) *(M24 leftover; shader-packs.md)*: block sides
      facing away from the sun render nearly black in Photon v1.4, though the ambient and
      sky SH values reach `deferred4`. *Verify:* Photon's sides look as in Iris on the
      Test world.
- [ ] 2. **Images passed to functions without a format** (sp) *(M24 leftover)*: Photon's
      `COLORED_LIGHTS` `shadowcomp` passes `writeonly image3D` to a function; glslang
      refuses a format on a parameter. *Verify:* a compile test; Photon's coloured lights
      build and show.
- [ ] 3. **Storage buffers** (sp) *(M24 answer 5)*: `bufferObject.N` and
      `IRIS_FEATURE_SSBO`, so Complementary Unbound's world-space reflections (and its
      `customTexture.textureAtlas` line) can run. *Verify:* a handmade pack reads back a
      buffer a compute pass wrote; Unbound with `WORLD_SPACE_REFLECTIONS` renders.
- [ ] 4. **Vertex-stage atomics and entity voxels** (sp) *(M24 leftover; ADR 0054)*:
      `imageAtomic*` in vertex stages are no-ops and entity shadow writes are dropped, so
      Complementary's dropped items and entities give no coloured light. *Verify:* a
      handmade pack's vertex-stage `imageAtomicMax` lands; a dropped glowstone item lights
      its surroundings in Complementary with `COLORED_LIGHTING`.

Not planned: a plugin system (Chunky has JAR plugins; Aktis keeps features built in, ADR 0024).
