# Architecture overview

## Layers

```
                ┌───────────────────────────────┐
                │           aktis-app           │  egui UI, project files, render queue
                └───────┬───────────────┬───────┘
                        │  (also aktis-update: app updates, used only by the app)
                        │               │
              ┌─────────▼──────┐ ┌──────▼─────────┐
              │    aktis-pt    │ │    aktis-sp    │  the two engines (never depend on each other)
              │  path tracer   │ │  shader packs  │
              └─────────┬──────┘ └──────┬─────────┘
                        │               │
                ┌───────▼───────────────▼───────┐
                │         aktis-render          │  wgpu context, RenderEngine trait, upload, readback
                └───────┬───────────────┬───────┘
                        │               │
              ┌─────────▼──────┐ ┌──────▼─────────┐
              │  aktis-scene   │ │  aktis-world   │  scene data · world data
              └────────────────┘ └──────┬─────────┘
                                        │
                                ┌───────▼────────┐
                                │  aktis-assets  │  jar + packs → models, textures, PBR
                                └────────────────┘
```

Dependency direction is strictly downward. Crate details: [crates.md](crates.md).

## Data flow (stills)

1. **Assets:** the user points Aktis at their Minecraft install; `aktis-assets` builds an
   asset stack (jar + resource packs) and resolves blockstates → models → textures.
2. **World:** `aktis-world` opens a save and reads the chunks (and data-driven entities) inside the selection.
3. **Scene:** `aktis-scene` holds camera, sun, sky and fog (saved as TOML).
4. **Upload:** `aktis-render` turns world + assets into GPU data (it depends on
   `aktis-assets` directly for baked models and the texture array): section meshes + one
   block texture array for the preview (Working) and the shader-pack engine. The path tracer
   sorts the same quads into a brick grid (`aktis-pt`, ADR 0007; Working). Steps 1–4 up to meshing run on a background thread in the app;
   only the GPU upload happens on the UI thread. Since M8 task 2a only the engines in use
   get geometry: the CPU keeps the blocks, entities and assets, and meshes again when
   another engine is chosen (ADR 0020). Since M8 a far-terrain heightfield
   around the detail area is drawn by every engine, a memory budget sizes the detail area,
   and the detail area re-centres on the camera
   ([far-terrain.md](../subsystems/far-terrain.md), ADRs 0019 and 0020).
5. **Render:** the active engine renders into a texture shown in the egui viewport: the
   rasterized Preview (ADR 0006), the Path Tracer or a Shader Pack. The path tracer accumulates samples progressively, one pass
   per frame, and the preview stands in while the camera moves.
6. **Export:** `aktis_render::export::save_png` reads the selected engine's output back and
   writes an 8-bit PNG at the viewport's render size (the canvas times the Preview scale); the
   app's "Save PNG…" picks the file (Working).

Animation (M7, `Working`): `aktis-scene`'s timeline evaluates keyframe tracks into a
`Scene` per frame, and the app's render queue loops steps 5–6 at the project's canvas size
through the viewport's own engine instances, writing PNG frames that ffmpeg (shipped next to `aktis` in releases, or the user's own)
encodes into a video as a child process (ADR 0024). Engines only gain a `FrameClock` (time,
delta, frame index) in `FrameInput`; no other layer changes (ADR 0018,
[animation.md](../subsystems/animation.md)).

## Platform rules

| Rule | Why |
|---|---|
| Use wgpu only; no direct Metal/D3D/Vulkan calls | One codebase for both platforms |
| Check `adapter.features()` / `limits()` before using optional features, and provide a fallback | Metal and DX12 differ (e.g. binding limits, hardware ray queries) |
| Direct draws use `base_vertex` and a non-zero first instance (preview, ADR 0006) | Supported on Metal, DX12 and Vulkan |
| No hardware ray-tracing requirement | Voxel traversal works on every GPU; hardware RT may be an optional speed-up later |
| In WGSL, never write a vector component with a runtime index (`v[k] = …`); use a masked `select` | FXC (DX12) fails with X3500 "array reference cannot be used as an l-value"; Metal accepts it, so only Windows CI catches it. FXC is only the fallback since ADR 0055, but it still runs when DXC is missing |
| In the path tracer, call the heavy functions (`trace_scene`, `transmittance_to`, `light_sample`) from as few places as possible: set up one shared call instead of a copy per case. `heavy_functions_are_inlined_few_times` enforces a budget | Metal inlines every call, so each call site is compiled again: at 25 copies of `trace_scene` the pipeline took 13 s on an M-series Mac and failed on CI's paravirtual GPU |
| On Windows, DX12 shaders compile with DXC: `aktis-render`'s build script fetches the pinned `dxcompiler.dll` and releases ship it next to `aktis.exe` (ADR 0055) | wgpu falls back to FXC without it, which takes many minutes on the path tracer |
| Keep shader-pack translation backend-neutral (GLSL → SPIR-V → naga) | Same pipeline on Metal and DX12 |
| Paths via `std::path` + `directories`; never hard-code `/` or `\` | Windows and macOS file layouts differ |
| Native libraries behind a Cargo feature that `--no-default-features` turns off, with a pinned prebuilt package for each release platform that the build fetches itself (OIDN: feature `denoise`, on by default, ADR 0011, ADR 0024). Tools Aktis runs as a process (ffmpeg) ship next to `aktis` in releases and are found on `PATH` otherwise | `cargo build` must work on a fresh checkout on both platforms, and users install nothing extra |
| OS integrations without a wgpu or egui equivalent go behind `cfg(target_os = …)` with a no-op elsewhere (macOS: Finder's "open documents" events, the native menu bar; M23) | Each platform keeps a working build; the in-window menus stay on Windows and Linux |
| Updates apply per install kind (`Aktis.app`, the Windows installer, the portable folder) with tools each OS ships (`hdiutil`, `ditto`, `open`; the Inno Setup installer); other installs only announce a new version (ADR 0057) | No updater framework per OS, and both platforms keep one update path |
| Find launcher folders per OS (vanilla `minecraft`/`.minecraft`, `PrismLauncher`) via `directories`; see [assets.md](../subsystems/assets.md#install-discovery) | Default asset discovery |

## Key decisions

See [../decisions/README.md](../decisions/README.md).
