# Roadmap

Status: `Planned` · `In progress` · `Done`. Update this file whenever a milestone task starts or
finishes.

| # | Milestone | Scope | Status |
|---|---|---|---|
| M0 | Scaffold | Workspace, crate skeletons, docs system, CI and release workflows | Done |
| M1 | Viewer | Load vanilla jar + small world; rasterized fly-through preview in the app | Done |
| M2 | Path tracer | Progressive compute-shader path tracing; sun and sky; PNG export | Done |
| M3 | PBR & packs | Resource-pack stacking UI; LabPBR normal/specular maps in the path tracer | Planned |
| M4 | Polish | Denoising (OIDN), water, fog, emissive blocks, block light, entities | Planned |
| M5 | Shader packs MVP | Parse pack, GLSL → SPIR-V → native, gbuffers/composite/final; BSL renders | Planned |
| M6 | Shader-pack compatibility | Shadow pass, custom textures, more built-in inputs; Complementary renders | Planned |
| M7 | Animation | Keyframe timeline, frame sequences, video via ffmpeg (to be designed later) | Planned |
| M8 | Big worlds | Chunk streaming, lower detail for far terrain, memory limits | Planned |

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
      M1; no Windows (DX12) smoke-test result is recorded yet, so run the checklist there
      before the first release.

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
The maintainer closed M2 on 2026-11-27 without the manual smoke test: rows 10–17 of the
smoke test (`dev/testing.md`) have not been run on macOS or Windows, and no real-world
timings from `pt_real.rs` are recorded yet. Run both before the first release.

Out of scope for M2: LabPBR maps (M3), denoising, refraction, block light and fog (M4),
headless rendering, fixed export resolution, 16-bit PNG/EXR.
