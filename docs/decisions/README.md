# Architecture Decision Records

An ADR records one significant decision: context, the decision itself, and its consequences.
ADRs are never deleted; a newer ADR can supersede an older one.

To add one: copy `0000-template.md` to `NNNN-short-title.md` (next number) and add a row below.

| # | Title | Status |
|---|---|---|
| [0001](0001-rust-wgpu-egui.md) | Rust + wgpu + egui as the stack | Accepted |
| [0002](0002-no-bundled-mojang-assets.md) | Never bundle Mojang assets | Accepted |
| [0003](0003-two-render-engines.md) | Two engines: path tracer and shader-pack engine | Accepted |
| [0004](0004-shader-pack-translation.md) | Shader packs via GLSL → SPIR-V → naga | Accepted |
| [0005](0005-docs-and-review-workflow.md) | Docs-with-every-change and review-before-commit workflow | Accepted |
| [0006](0006-preview-rasterizer-in-render-core.md) | Preview rasterizer and compact meshes live in aktis-render | Accepted |
| [0007](0007-path-tracer-traces-mesher-quads.md) | The path tracer traces the mesher's quads in a brick grid | Accepted (addendum 2026-11-28: triangles) |
| [0008](0008-path-tracer-colour-pipeline.md) | Path-tracer colour pipeline: linear f32 accumulation, exposure, ACES fit, sRGB | Accepted |
| [0009](0009-texture-arrays-with-a-size-cap.md) | Block textures stay in one array per map, with a layer-size cap | Accepted |
| [0010](0010-path-tracer-material-model.md) | Path-tracer material model: LabPBR 1.3, GGX + Smith + Fresnel, sun MIS | Accepted |
| [0011](0011-denoising-with-oidn.md) | Denoising with Intel Open Image Denoise, an optional feature bundled in releases | Accepted; partly superseded by 0024 |
| [0012](0012-emissive-light-sampling.md) | Glowing quads are sampled as lights from one power-weighted list, with MIS | Accepted |
| [0013](0013-water-and-media.md) | Water is a refracting surface around an absorbing medium; shadow rays cross it unbent (addendum: height fog) | Accepted |
| [0014](0014-shader-pack-patching.md) | Pack GLSL is patched by tokens after glslang's preprocessor, into GL-convention core GLSL | Accepted (addendum 2026-11-30: unused textures dropped, shared samplers) |
| [0015](0015-shader-pack-geometry.md) | Shader packs get a 2D atlas and their own vertex buffers, built from the shared mesh | Accepted |
| [0016](0016-shader-pack-uniforms.md) | Shader-pack uniforms describe a still image taken from the Aktis scene | Accepted |
| [0017](0017-shadow-compares.md) | Shadow compares stay manual, with GL's 2×2 filter emulated by a pipeline constant | Accepted |
| [0018](0018-animation-tracks-and-frame-output.md) | Animation is per-property keyframe tracks evaluated in aktis-scene; frames go to disk and the user's own ffmpeg encodes them | Accepted; partly superseded by 0024 |
| [0019](0019-far-terrain-heightfield.md) | Far terrain is a column heightfield in LOD rings, read from chunk heightmaps and drawn by every engine | Accepted |
| [0020](0020-memory-budget-and-residency.md) | A memory budget sizes the detail area, and only the engine in use holds its geometry | Accepted (amended by 0051) |
| [0021](0021-release-packaging.md) | Releases ship as a `.dmg` with an ad-hoc-signed `Aktis.app` and an Inno Setup installer `.exe` | Accepted |
| [0022](0022-projects-and-workspaces.md) | The app opens on a Home screen of projects; each project is an Image or a Video project with its own workspace | Accepted |
| [0023](0023-graphite-theme-and-plain-text.md) | The Graphite theme: one theme module, bundled OFL fonts, the ΑΚΤΙΣ banner, and plain UI text | Accepted |
| [0024](0024-everything-built-in.md) | Every feature is built in: the denoiser is a default feature and releases ship an LGPL ffmpeg | Accepted |
| [0025](0025-camera-model.md) | The camera is flat optional `[camera]` fields plus one projection enum; numbers are tracks; thin-lens rays come from the shared rig; motion blur passes camera snapshots | Accepted |
| [0026](0026-sky-models.md) | Sky models: one `sky.model` enum, sky code shared in aktis-render, Nishita as a CPU-baked half-float table, a preview background pass for the new skies | Accepted |
| [0027](0027-water-waves-and-medium.md) | Water waves are an analytic noise normal shared by both engines; clarity, colour, murk and the water plane are scene settings | Accepted |
| [0028](0028-material-overrides.md) | Material overrides are an ordered scene list resolved into a material table; refractive glass is a medium like water | Accepted |
| [0029](0029-light-sampling.md) | Lights are sampled per light block from a uniform grid; light and sun sampling modes are engine settings | Accepted |
| [0030](0030-image-output-and-tonemappers.md) | Images are saved as radiance before the tonemapper; EXR is one multilayer part; the tonemapper is a `[post]` setting | Accepted |
| [0031](0031-render-passes-and-light-groups.md) | Render passes are extra layers of the accumulation; the light groups split the radiance by source and are mixed at display | Accepted |
| [0032](0032-render-dumps-adaptive-sampling-and-headless-rendering.md) | Render dumps are zstd files of the raw accumulation tied to a project hash and sample ranges; adaptive sampling adds a layer; `aktis render` runs the queue machinery without a window | Accepted |
| [0033](0033-tiled-rendering.md) | Images past the GPU's limits render tile by tile with the whole image's camera and seeds, denoised per tile with a margin, and put together on the CPU | Accepted |
| [0034](0034-generated-textures-in-the-shared-array.md) | Generated textures (sign text, banner designs) are packed several to a layer into the shared texture array, whose layer size rises for them | Accepted |
| [0035](0035-block-entities-as-mesh-quads.md) | Block entities are meshed into the shared world mesh from Aktis's own geometry tables, as terrain for shader packs; since M17 also save mobs, armor stands and players, special items and copper golem statues | Accepted |
| [0036](0036-player-head-skin-downloads.md) | Player-head skins are downloaded only when the user turns it on, only from Mojang's hosts, by the app; cached by texture hash and used offline | Accepted |
| [0037](0037-prop-layer-per-engine.md) | Props are a small layer of their own in every engine (preview buffers, a path-traced box table, an extra shader-pack draw), meshed by each engine from the kept assets; since M20 also mobs and equipment | Accepted |
| [0038](0038-chunk-sets.md) | Free-shape selections are a `ChunkSet` written as `[world] chunks` row runs; loaded through its bounding box, far terrain around its centre leaves it out, never shrunk to the budget | Accepted |
| [0039](0039-clip-box.md) | The clip box is a `[clip]` scene setting tested per fragment and per ray in every engine (an injected discard in shader packs); cut faces stay open | Accepted |
| [0040](0040-structures-as-a-world-source.md) | Structure files (`.nbt`, `.schem`, `.litematic`) load into a `BlockGrid` at (0, 64, 0) on a grass floor, lit on load; `[world] structure` replaces the save | Accepted |
| [0041](0041-shader-pack-options.md) | Shader-pack option values are applied by rewriting the declaring source lines; projects save them per pack file name in `[engine.shader_options]`, seeded once from Iris's `.txt` | Accepted |
| [0042](0042-compute-passes-and-images.md) | Shader-pack compute programs run as one compute pass each, before their pass index's full-screen program; images bind the side being read, take access from the shader and the bound texture's format, and a texture sampled while written is copied first | Accepted |
| [0043](0043-weather-for-shader-packs.md) | Weather is a `[weather] rain` scene setting (0–1, keyable, no thunder) drawn only by shader packs: `rainStrength` / `wetness`, a darker sky and `gbuffers_weather` streaks; the save's weather isn't read | Accepted |
| [0044](0044-bezier-key-handles.md) | Keys gain a `bezier` mode and optional `in`/`out` handles, offsets `(dt, dv…)` from the key; missing handles stand for the `smooth` tangent; handle times are clamped so time stays monotone; the format stays 2 | Accepted |
| [0045](0045-temporal-denoising.md) | Animation jobs blend each OIDN-denoised frame with the previous one in a GPU pass, reprojected by the camera with a new first-hit depth feature, rejected on depth, normal or albedo mismatch and clamped to the 3 × 3 neighbourhood (α = 0.2) | Accepted |
| [0046](0046-image-variants.md) | Image projects hold `[[variants]]` (name plus full sun, sky and fog tables); using one copies them into the scene; Render variants makes one still job per variant from one snapshot, labelled "View · Variant"; format stays 2 | Accepted |
| [0047](0047-macos-document-package.md) | On macOS `Aktis.app` exports `.aktis` as a document package type (`io.github.tribinary.aktis.project`) with a system-drawn document icon; project dialogs there pick files (`aktis` or `toml`); Finder double-click opening through an Apple-event handler since M23 | Accepted (addendum 2026-12-10: opening from Finder) |
| [0048](0048-dockable-panels.md) | The Image workspace and Video › Animate dock their panes (Project, Views, Inspector, Renders / Timeline, viewport) with `egui_dock` 0.22; one versioned layout per mode in `app.ron`; Window menu with the panes and Reset Layout; the viewport can't be closed | Accepted |
| [0049](0049-several-open-projects.md) | Up to 8 open projects as tabs in the workspace bar; only the front one keeps its world (switching reopens it like Open, reloading unless it's the same world); back projects keep scene, history, queue and render history; no switching while a render runs; not restored after a restart | Accepted |
| [0050](0050-streamed-tiled-frames.md) | Tiled PNG and EXR frames stream to their files tile by tile (tiled EXR with the frame's tiles, PNG a row of tiles at a time); Image canvases go up to 65 536 px, Video stays 16 384; JPEG stops at 16 384; Stop finishes the files with the tiles done | Accepted |
| [0051](0051-section-level-engine-geometry.md) | Engine geometry is kept chunk by chunk (the CPU mesh always, pooled GPU ranges per chunk in every engine), so a saved chunk is swapped in without a rebuild; amends 0020; amended for chunk streaming (M22 task 2) | Accepted |
| [0052](0052-far-terrain-spans.md) | Far columns in rings L0–L2 keep up to three air gaps under their ground that open air reaches within the chunk (a section scan), drawn as solid spans by every engine; L3 and L4 stay a heightfield; amends 0019 | Accepted |
| [0053](0053-cjk-ui-font.md) | The Chinese UI uses Noto Sans SC (OFL), one regular weight cut to GB2312 plus the Chinese table (2.45 MB), compiled in and last in every font family in every language | Accepted |
| [0054](0054-vertex-replay.md) | Vertex-stage image writes in terrain shadow programs run again in a compute "replay" of the vertex stage over the pack vertex buffer, before each shadow pass; the draw drops them; image atomics in vertex stages and entity and `dh_shadow` writes are dropped | Accepted |
| [0055](0055-dxc-on-windows.md) | Windows builds compile DX12 shaders with Microsoft's DXC: `aktis-render`'s build script fetches the pinned `dxcompiler.dll` (v1.9.2609, SHA-256 checked) into `.dxc/auto` and puts it on the run path; releases ship it next to `aktis.exe`; without it wgpu falls back to FXC | Accepted |
| [0056](0056-viewport-preview-render.md) | The viewport's path tracer renders a few preview samples (16 by default) once the camera stops, and the full target only after Render, until the view changes; under the frame budget a pass is split into small bands that span frames, and nothing new is traced while the last frame's work is on the GPU | Accepted |
| [0057](0057-app-updates.md) | The app updates itself: a minisign-signed `aktis-update.json` per release names each package's size and SHA-256, so packages may come from GitHub or any mirror (tried in order); asked once, checked daily, downloaded in the background and installed on quit (silent installer on Windows, a swap by the new binary for `Aktis.app` and the portable folder); new crate `aktis-update` | Accepted |
