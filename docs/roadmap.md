# Roadmap

Status: `Planned` · `In progress` · `Done`. Update this file whenever a milestone task starts or
finishes.

| # | Milestone | Scope | Status |
|---|---|---|---|
| M0 | Scaffold | Workspace, crate skeletons, docs system, CI and release workflows | Done |
| M1 | Viewer | Load vanilla jar + small world; rasterized fly-through preview in the app | Done |
| M2 | Path tracer | Progressive compute-shader path tracing; sun and sky; PNG export | Planned |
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
