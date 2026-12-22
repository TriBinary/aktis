# Crates

| Crate | Kind | Role | Depends on (internal) | Status |
|---|---|---|---|---|
| `aktis-assets` | lib | Install discovery, client jar + resource packs; blockstates, models, item models, painting variants, textures, LabPBR, biome colours | — | Working (discovery, jar/packs, blockstates, block and item models, painting variants, textures, LabPBR maps, biome colours; pack overlays and special renderers planned) |
| `aktis-world` | lib | Save folders, region/NBT, chunks, block states, biomes, selection, data-driven entities, the saved player, region watching | assets (directions) | Working (blocks, biomes, paintings/item frames/displays, far-terrain columns, player, live reload; block entities and mobs planned) |
| `aktis-scene` | lib | Camera, sun, sky, fog, water; TOML scene files; keyframe timeline and its evaluation (M7) | — | Working (data + TOML, keyframe timeline) |
| `aktis-render` | lib | wgpu context, `RenderEngine` trait, frame clock, camera math, CPU meshing with biome tints, preview engine with the camera-path overlay and sky background, daylight sky models (`sky`), the shared wave model (`water`, M13), far-terrain colours and mesh, readback, PNG export | scene, world, assets | Working (trait, frame clock, camera, meshing incl. fluids and entities, fog math, sky models, preview with far terrain and sky background, path overlay, readback, export) |
| `aktis-pt` | lib | Path-tracing engine | render, scene, world, assets (+ `oidn` with feature `denoise`) | Working (quad grid, GPU traversal, path + debug views, Preetham and Nishita skies, LabPBR materials, glowing blocks as lights, water, fog, denoising, far terrain) |
| `aktis-sp` | lib | Shader-pack engine | render, scene, world, assets (+ `shaderc`, `naga`) | Working (BSL with shadows and Complementary render; shadow pass, custom textures, far terrain through Distant Horizons programs; pack options and their menu, M19) |
| `aktis-update` | lib | App updates: signed update manifest, sources (GitHub, mirrors), download with hash check, staging and the `--finish-update` swap ([updates.md](../subsystems/updates.md), ADR 0057) | — | In progress (code and tests done; no signing key yet) |
| `aktis-app` | bin `aktis` | egui desktop app | all | Working (project panel, background loading, preview, path tracer, shader packs, project files, timeline and playback, render queue, video through ffmpeg, memory budget, re-centring; M9: Home screen, Image and Video projects with their own workspaces, project folders, autosave) |

## Rules

- Engines (`aktis-pt`, `aktis-sp`) never depend on each other. Shared GPU code belongs in
  `aktis-render`.
- Only `aktis-app` may depend on `eframe`/`egui`.
- Only `aktis-render` and the engines may depend on `wgpu`.
- Only `aktis-update` and `aktis-app` open network connections (`ureq`); only the app
  depends on `aktis-update`.
- New crates need an ADR and an entry here.
