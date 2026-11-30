# Crates

| Crate | Kind | Role | Depends on (internal) | Status |
|---|---|---|---|---|
| `aktis-assets` | lib | Install discovery, client jar + resource packs; blockstates, models, item models, painting variants, textures, LabPBR | — | In progress (discovery, jar/packs, blockstates, block and item models, painting variants, textures, LabPBR maps) |
| `aktis-world` | lib | Save folders, region/NBT, chunks, block states, selection, data-driven entities | assets (directions) | Working (blocks, paintings/item frames/displays; biomes, block entities and mobs planned) |
| `aktis-scene` | lib | Camera, sun, sky, fog; TOML scene files; keyframe timeline and its evaluation (M7) | — | Working (data + TOML, keyframe timeline) |
| `aktis-render` | lib | wgpu context, `RenderEngine` trait, frame clock, camera math, CPU meshing, preview engine with the camera-path overlay, readback, PNG export | scene, world, assets | In progress (trait, frame clock, camera, meshing incl. fluids and entities, fog math, preview, path overlay, readback, export) |
| `aktis-pt` | lib | Path-tracing engine | render, scene, world, assets (+ `oidn` with feature `denoise`) | Working for M4 (quad grid, GPU traversal, path + debug views, Preetham sky, LabPBR materials, glowing blocks as lights, water, fog, denoising) |
| `aktis-sp` | lib | Shader-pack engine | render, scene, world, assets (+ `shaderc`, `naga`) | Working (M5 MVP, M6: BSL with shadows and Complementary render; shadow pass, custom textures; pack options planned) |
| `aktis-app` | bin `aktis` | egui desktop app | all | In progress (project panel, background loading, preview, path tracer, shader packs, project files, timeline and playback, render queue, video through ffmpeg) |

## Rules

- Engines (`aktis-pt`, `aktis-sp`) never depend on each other. Shared GPU code belongs in
  `aktis-render`.
- Only `aktis-app` may depend on `eframe`/`egui`.
- Only `aktis-render` and the engines may depend on `wgpu`.
- New crates need an ADR and an entry here.
