# Crates

| Crate | Kind | Role | Depends on (internal) | Status |
|---|---|---|---|---|
| `aktis-assets` | lib | Install discovery, client jar + resource packs; blockstates, models, item models, painting variants, textures, LabPBR | — | In progress (discovery, jar/packs, blockstates, block and item models, painting variants, textures, LabPBR maps) |
| `aktis-world` | lib | Save folders, region/NBT, chunks, block states, selection, data-driven entities | assets (directions) | Working (blocks, paintings/item frames/displays; biomes, block entities and mobs planned) |
| `aktis-scene` | lib | Camera, sun, sky, fog; TOML scene files | — | Working (data + TOML) |
| `aktis-render` | lib | wgpu context, `RenderEngine` trait, camera math, CPU meshing, preview engine, readback, PNG export | scene, world, assets | In progress (trait, camera, meshing incl. fluids and entities, fog math, preview, readback, export) |
| `aktis-pt` | lib | Path-tracing engine | render, scene, world, assets (+ `oidn` with feature `denoise`) | Working for M4 (quad grid, GPU traversal, path + debug views, Preetham sky, LabPBR materials, glowing blocks as lights, water, fog, denoising) |
| `aktis-sp` | lib | Shader-pack engine | render, scene, world, assets (+ `shaderc`, `naga`) | In progress (pack loading; compiling programs to naga modules with shared layouts; atlas, block ids and pack vertices; engine still a stub) |
| `aktis-app` | bin `aktis` | egui desktop app | all | In progress (project panel, background loading, fly-through preview) |

## Rules

- Engines (`aktis-pt`, `aktis-sp`) never depend on each other. Shared GPU code belongs in
  `aktis-render`.
- Only `aktis-app` may depend on `eframe`/`egui`.
- Only `aktis-render` and the engines may depend on `wgpu`.
- New crates need an ADR and an entry here.
