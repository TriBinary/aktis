# Render core (`aktis-render`)

## Purpose

Shared GPU layer: the wgpu device/queue, the `RenderEngine` trait, uploading world data, and
reading images back.

## Status

**Working** (0.1.0). Implemented: `GpuContext`, `FrameInput` (with `FrameClock` since M7), `RenderError`, the `RenderEngine`
trait (with `output()`, `reset()`, `progress()`, `warm_up()`), shared camera math (`camera`), the shared block texture upload (`textures`), CPU meshing (`mesh`, including water and lava and, since M4, paintings, item frames and display entities; since M16, framed maps' pictures, text displays, item components, sign text, banners, heads and skulls, chests and shulker boxes, decorated pots, bell bodies, lectern and enchanting-table books, conduit shells, beacon beams, end portals and gateways, and torch and candle flames; since M17, mobs, armor stands with their armour and items, players with their skins, special item renderers and copper golem statues; since M22, the cave mask that hides faces only sealed caves show and chunk-by-chunk re-meshing, ADR 0051), the rasterized
preview engine (`preview`) with its camera-path overlay (`path_overlay`, M7), RGBA8 readback (`readback`), image export (`export`: PNG, 16-bit PNG, JPEG and multilayer EXR
since M15 task 1) and the shared tonemappers (`tonemap`, M15 task 2). `catch_out_of_memory(device, f)` (M8
task 3) runs uploads in a wgpu out-of-memory error scope and returns
`RenderError::OutOfMemory` instead of letting the uncaptured-error handler end the app. `WorldMesh::heap_bytes()` / `SectionMesh::heap_bytes()` / `MeshData::heap_bytes()` count
the mesh's memory (M8 task 1); meshing trims each section's lists to their length
(`shrink_to_fit`, M8 task 2a: 100 → 70 bytes per quad, no slack). Far-terrain colours: `lod::LodPalette` (M8 task 5), one linear colour per block
state from the meshing assets, see
[far-terrain.md → Far-terrain colours](far-terrain.md#far-terrain-colours-aktis_renderlod-task-5-working).
Map pictures (M18 task 1): `map::paint_tile` paints a map tile on the CPU, `map::map_palette`
builds its colours, see "Map pictures" below.
Clip box (M18 task 3, ADR 0039): the preview discards fragments outside `scene.clip`;
`preview::clip_uniform` gives the preview and the path tracer the box relative to the mesh
origin. See "Preview engine" → Clip box.
Far terrain in the preview (M8 task 6): `lod::mesh_far` meshes the columns per region tile
(12-byte `FarVertex`), `PreviewRenderer::upload_far` / `clear_far` and two more pipelines
draw them; see [far-terrain.md → Preview far terrain](far-terrain.md#preview-far-terrain-aktis_renderlodmesh_far-task-6-working).
Water corners ignore cells past the selection's sides (they counted as open air and made
boundary water dip). Biome tints (M10 tasks 3–5): `BiomeTinting` blends grass, foliage, dry
foliage and water colours per block; the far palette tints per column biome; unknown blocks
are marked or hidden (`UnknownBlocks`). See "Biome tints" below. Skies (M12, ADR 0026):
`sky` holds the daylight models (Preetham, moved from `aktis-pt`, and the baked Nishita
table), equirectangular helpers and the `Rgba16Float` sky texture upload; the preview draws
the non-Preetham skies behind the world (`sky::background`). See "Skies" below. Water (M13,
ADR 0027): `water` holds the wave model (`WAVES_WGSL`, prepended to the path tracer's and
the preview's shaders, and its CPU mirror `Waves`); the preview shows water from below,
shades waves, draws the water plane and uses the flowing textures. See "Water in the
preview" below. Translucent sorting (M14 task 8): the preview draws translucent sections
back to front and re-sorts the quads of nearby sections; see "Preview engine". Output (M15
tasks 1–2): `tonemap` holds the five curves (`TONEMAP_WGSL` and its CPU mirror, `Look`) and
`export` writes every still and frame format; `RenderEngine::apply_post` lets an engine
redraw after a `[post]` change without new samples. See "Tonemappers" and "Export".
Props (M17 task 4, ADR 0037): `mesh::PropSource` meshes the scene's props apart from the
world, and `RenderEngine::set_prop_source` hands it to each engine; the preview draws them
from buffers of their own. See "Props" below. Special items and copper golem statues (M17
task 6): items whose definition names a `special` renderer are built from the block-entity
geometry (`mesh/special_item.rs`), and statue blocks and items share the golem's model
(`mesh/copper_golem.rs`). See "Special item renderers" and "Copper golem statues" below.

## Design

- **One device.** The app gets the wgpu device from eframe's render state and wraps it in
  `GpuContext`, so engines render into textures the egui viewport can show without copies.
- **DXC on Windows (ADR 0055).** `build.rs` fetches Microsoft's pinned `dxcompiler.dll` for
  Windows targets into `.dxc/auto` and copies it next to the binaries and into a link-search
  folder, so wgpu compiles DX12 shaders with DXC in `cargo run`, `cargo test` and releases.
  A failed download only warns; wgpu then uses FXC. Other targets skip the script.
- **`FrameInput`:** `scene`, `resolution`, `clock: FrameClock` (M7 task 4, ADR 0018) and
  `shutter: &[Camera]` (M11 task 8, ADR 0025): for motion blur, the camera at
  `SHUTTER_SAMPLES` (8) evenly spaced times while the shutter is open, empty for none; the
  path tracer uses them, the preview and shader packs ignore them.
  `FrameInput::still(scene, resolution)` builds a still. Engines read time only from the
  clock, never from the timeline:

  | `FrameClock` field | `FrameClock::STILL` | `FrameClock::animation(n, fps)` |
  |---|---|---|
  | `time` (s, `f64`) | 0.0 | n / fps |
  | `delta` (s) | 1/60 | 1/fps |
  | `frame` | `None` | `Some(n)` |

  `follows(previous)` tells whether a frame directly follows another. Engines don't reset
  themselves when the clock changes; the caller resets them as for a scene change. The
  preview ignores the clock.
- **`RenderEngine` trait:** `name()`, `render(gpu, input)`, `output()`, `reset()`,
  `progress()` and `warm_up()`. `render` (re)creates the output texture at `input.resolution`; `output()`
  returns an `EngineOutput { view, texture, size, generation }` (`texture` for readback and
  export; the generation changes when the
  texture is recreated, so the UI re-registers it). Default `output()` is `None`. Three engines
  exist: Preview (here), Path Tracer (`aktis-pt`) and Shader Pack (`aktis-sp`). See ADR 0006.
  `apply_post(gpu, scene)` (M15) redraws the output after a change that
  `Scene::eq_except_post` ignores (default: nothing; the path tracer re-runs its display or
  denoise pass with the new curve, keeping its samples).
  `set_sample_limit(Option<u32>)` (ADR 0056) makes a progressive engine stop at fewer
  samples than its target for now (the viewport's preview samples); others ignore it.

  | Kind | `progress()` | `render` adds | Caller |
  |---|---|---|---|
  | One-shot (Preview) | `None` (default) | A finished frame | Renders when scene, size or world change |
  | Progressive (Path Tracer) | `Some(Progress { samples, target })` | One sample pass to the accumulation | Calls `reset()` when the input changes, then `render` until `Progress::is_done()` |
  | Real-time with warm-up (Shader Pack) | `None`; `warm_up()` = `Some(Progress { frames, target })` | A finished frame | Renders every frame while the input changes (calling `reset()` on each change), then keeps rendering a still view until the warm-up is done (temporal effects settle) |

  `Progress::converged` (M15 task 7): `Some(Converged { done, pixels })` while adaptive
  sampling runs (pixels that need no more samples, counted every 16 passes), else `None`;
  `is_done()` is also true when every pixel is done. `Converged::all()`, `fraction()`.

- **Camera (`camera`):** `CameraRig::new(&camera, origin, size)` gives the eye relative to
  the mesh origin, an orthonormal basis (`forward`, `right`, `up`) from `Camera::basis()`
  (roll included; at roll 0 `right` is parallel to the ground), `view()` (looks along
  `forward` with the rig's `up`), `proj()`
  (reverse-Z, infinite far, near `NEAR` = 0.05, wgpu clip space), `view_proj()`,
  `ray_dir(pixel)` (primary ray for the path tracer) and `project(point)`. Lens shift (M11
  task 4): `shift` (image heights, y up) moves the window off-axis: `ray_dir` adds
  `2·shift·tan(fov/2)` along `right` and `up`, and `proj()` is `shift_matrix(shift, aspect)`
  × the perspective (a clip-space shear, `x −= 2·shift.x/aspect·w`, `y −= 2·shift.y·w`), which
  the shader packs reuse; the identity at shift 0. Unit tests: shifted rays still project
  onto their pixel, a level camera keeps verticals vertical, the frame moves by the
  documented amount. Standard off-axis projection; Chunky's `ShiftProjector` wasn't read.
  Orthographic (M11 task 5): `ortho_height` is `Some(height)` for `Projection::Orthographic`
  (clamped to ≥ `MIN_ORTHO_HEIGHT`). `ray(pixel)` → `(origin, dir)` is the pinhole ray: from
  the eye for perspective; for orthographic every ray points along `forward` and starts on
  the camera's plane, `height / 2` blocks per half image height off the eye (shift
  included), so what lies behind the camera is cut away. `proj()` is then
  `shift_matrix × ortho_reverse(height, aspect, ORTHO_FAR)` (depth 1 on the camera's plane,
  0 at `ORTHO_FAR` = 16384 blocks, `w = 1`), and `project` drops points behind the plane.
  The preview's fog starts on the plane too (`forward.w` = 1 in its frame uniform). Unit
  tests: parallel rays land back on their pixel, the image is `height` blocks tall at any
  distance, depth runs 1 → 0, shift and the lens work as in perspective. Standard
  parallel projection; Chunky's `ParallelProjector` wasn't read.
  Wide projections (M11 task 6): `ray(pixel)` returns `Option` and maps
  through `wide_dir` in camera space, from the eye, without lens shift or lens. Fisheye
  (equidistant): angle from `forward` θ = r · fov/2, r = distance from the centre in half
  image heights; `None` past θ = 180° (a 360° fisheye's corners). Stereographic:
  θ = 2·atan(r · tan(fov/4)). Equirectangular: longitude = (2x/width − 1)·180°, latitude
  = (1 − 2y/height)·90° (fov ignored). Panoramic slot: the same longitude, perspective up
  and down (`ndc.y · tan(fov/2)`, fov below 180°). All in the camera's basis, so pitch and
  roll tilt the panorama. `pixel_angle()` is the angle a pixel spans near the centre (the
  path tracer's mip level). The preview draws them through six cube faces (see "Preview
  engine" → Wide projections); shader packs draw them as perspective:
  `raster_fov_y(camera)` clamps the field of view to `MAX_PERSPECTIVE_FOV` (179°) for
  perspective and `STAND_IN_FOV` (110°) for the shader packs' stand-in; `tan_half_fov`, `proj()` and
  `ray_dir()` use it. Unit tests per projection: centre, edges and poles (equirectangular),
  the angle laws, nothing beyond 360°, no lens. Standard mappings; Chunky's projector code
  wasn't read. VR stereo (M11 task 7, `ods_ray`): an equirectangular panorama per eye; each
  ray starts `eye_separation / 2 · cos(latitude)` beside the eye, horizontal and at right
  angles to its own direction (left eye to the left), so the eyes are the full separation
  apart at the horizon and meet at the poles. `OdsStacked`: left eye in the top half, right
  eye in the bottom half. Unit tests: the eyes look the same way, sit the separation apart,
  sideways, either side of the eye at the horizon, meet at both poles, and the stacked image
  is the two eyes. Built from the omni-directional stereo idea (rays tangent to a viewing
  circle); Chunky's ODS projectors weren't read. Thin lens (M11,
  ADR 0025): `aperture` and `focus_distance` (clamped to ≥ 0 and ≥ `MIN_FOCUS_DISTANCE`),
  `lens_ray(pixel, lens_point)` → `(origin, dir)` from a point on the unit lens (× aperture;
  `concentric_disk(sample)` for a round lens, a lens mask's sample for other shapes, M11
  task 3) towards the focus plane, starting from `ray(pixel)`; aperture 0 (and every wide
  projection) gives `ray(pixel)`. Unit tests: every lens ray of a pixel meets on the focus plane;
  the disk mapping stays inside the unit disk. The preview ignores the lens. Pixel
  coordinates: (0, 0) is the image's top-left corner, y down, pixel centres at `i + 0.5`.
  Both engines use it, so their images line up; a unit test checks that every primary ray
  projects back onto its pixel.
- **Block textures (`textures`):** `upload(gpu, &TextureArray)` (all mips, `Rgba8UnormSrgb`,
  `DeviceLimit` if the device's layer count or size is exceeded), `placeholder(gpu)` (1×1
  magenta, bound before a world loads) and `sampler(device)` (nearest texels, linear between
  mips, repeat). The preview and the path tracer both use them. LabPBR maps:
  `upload_pbr(gpu, &TextureArray)` → `Some((normal, specular))` arrays shaped like the albedo
  array in `MAP_FORMAT` (`Rgba8Unorm`, linear data), `None` if the array has no maps;
  `default_map(gpu, texel)` is a 1×1 stand-in. Only the path tracer binds them.
- **World data:** one representation, the meshed geometry (`WorldMesh`, see below), feeds
  every engine: the preview draws it (**Working**), the path tracer sorts the same quads into
  its own grid (`aktis_pt::accel`, ADR 0007), and the shader-pack engine will draw it (M5).
- **Fog (`fog`, M4):** `FogModel::new(&scene.fog, origin_y)`: the scene's height fog with
  heights relative to the mesh origin (falloff ≥ 0.01, |g| ≤ 0.95, albedo clamped).
  `extinction(y)`, `optical_depth(y0, dy, t)` (closed form; infinite `t` finite only going
  up), `transmittance`, `sample_distance(y0, dy, u)` (exact free-flight sampling, `None`
  when the ray gets through), `hg_phase`, `hg_sample_cos`. Fog layers (M12 task 9):
  `LayerModel` per `scene.fog.layers` entry (at most `MAX_FOG_LAYERS` = 4, thickness ≥ 0.5,
  empty ones dropped) adds `d · e^(−((y − h)/w)²)`; `extinction` and `optical_depth` sum the
  height fog and the layers (layer depth closed form via `erf_diff`, A&S 7.1.26 `erfc`), and
  `sample_distance` bisects the summed depth when there are layers. CPU reference for the fog in
  `preview.wgsl` and the path tracer's `trace.wgsl` (ADR 0013).
- **Readback:** `readback::read_rgba8(gpu, texture)` copies an RGBA8 texture into tightly
  packed bytes; `readback::read_buffer(gpu, buffer)` copies a whole buffer (needs
  `COPY_SRC`; used for the path tracer's denoiser features). Both block.
- **Export (`export`, M15 task 1):** `ImageFormat` `Png` (8-bit sRGB, the default) | `Png16`
  (16-bit sRGB) | `Jpeg` (quality `JPEG_QUALITY` = 92, alpha dropped) | `Exr` (`label()`,
  `extension()`, `wants_radiance()` for the two that keep more than 8 bits). `HdrImage` =
  linear radiance with exposure applied, premultiplied alpha (`from_srgb8`, `to_srgb8`,
  `to_srgb16`: un-premultiply, tonemap, sRGB). Writers: `write_png(path, w, h, rgba)` (checks
  the buffer size), `write_png16`, `write_jpeg`, `write_exr(path, layers)`: one part,
  ZIP-compressed `f32` channels, the beauty as plain `R G B A` and each `ExrLayer` prefixed
  (`noisy.R` …); a layer's `channels` name its image's first components (`ExrLayer::RGBA`,
  `RGB`, `XYZ`, `Z`; `ExrLayer::rgba(name, image)`). `read_exr` / `read_exr_layer(path,
  name)` read RGB(A) back, `read_exr_channels(path, name, channels)` any channels. `save_hdr(path,
  format, image, tonemapper, extra)` writes radiance in any format (extra layers only in EXR);
  `save_rgba8` writes an 8-bit image in any format (16-bit = value × 257; EXR from sRGB);
  `save_png(gpu, texture, path)` = readback + `write_png`. Errors: `ExportError::{Readback,
  Size, Write, Png, Io, Tile, Exr, NoBeauty}` (the message names the file).
- **Streamed output (`export::stream`, M22 task 7, ADR 0050):** `TileStream::png(path,
  image, tile, sixteen, tonemapper)` / `TileStream::exr(path, image, tile, layers)` open a
  file fed tile by tile; `tile(core, from, layers)` writes one tile of the grid (the tile size
  from the top left, the edges cut; `core` inside `from`, the rectangle the layers' images
  cover; else `ExportError::Tile`); `finish()` writes tiles that never came as transparent
  black; `buffered_bytes()`. A PNG (through the `png` crate's stream writer, fast
  compression) holds the bands (rows of tiles) begun and writes each in order once whole;
  an EXR is tiled, its tiles the grid's, ZIP `f32` channels named and sorted as
  `write_exr`'s, compressed on its own thread (a rendezvous channel: one tile waits at most),
  in any order (line order unspecified). Dropping a stream unfinished leaves a broken file.
  `PixelRect` is the rectangle type.

### CPU meshing (`mesh`)

```text
MeshAssets::build(stack, grid.states())   blockstates → baked models (every weighted choice),
                                          texture array, per-state face coverage and tint
mesh_world(&grid, &assets) → WorldMesh    sections in parallel (rayon) → SectionMesh
mesh_entities(&entities, &assets, &mut m) entity quads added to the sections (M4)
mesh_block_entities(&grid, &assets, &mut m) sign text, banner and head quads (M16)
mesh_chunks(&grid, &entities, &assets, &chunks) → WorldMesh   only those chunk columns (M22)
mesh.replace_chunks(&chunks, part)        swap re-meshed columns in (M22 task 5)
```

**Chunk columns (M22 task 5, ADR 0051).** Sections are sorted by `section_order(key)` =
`(z, x, y)`, so each chunk column (`chunk_of(key)`) is one run: `WorldMesh::chunks()` walks
them and `chunk(c)` finds one by binary search. `WorldMesh::selection` records the meshed
selection. `mesh_chunks` meshes the sections of the given columns plus the entities and
block entities within one chunk of them, and keeps only those columns' sections, as
`mesh_world` + `mesh_entities` + `mesh_block_entities` would. Quads of an entity more than a
chunk from its column are lost. `mesh_chunks_masked` takes a cave mask in place of the
assets' one: a live reload meshes with its new mask before swapping it in
(`MeshAssets::replace_cave_mask`, behind a lock, so shared assets can take it). It also
takes the origin: a moved selection (M22 task 1) keeps the mesh's origin, so its parts are
meshed round it, and the app sets `WorldMesh::selection` to the new selection after
`replace_chunks`. Section vertices don't depend on the origin. Test:
`re_meshing_changed_chunks_matches_a_fresh_mesh`.

**Pools (`pool.rs`, M22 task 5).** `RangeAlloc` is a first-fit allocator over `0..capacity`
that coalesces freed ranges and can `grow`. Every engine uses it for its per-chunk ranges.

`MeshAssets::build_capped(stack, states, max_texture_size)` limits the texture layer size
(ADR 0009); `build` uses the default 128 px. `build_with_entities(stack, states, entities,
max_texture_size)` also loads what the entities need (see "Entities" below);
`build_for_grid(stack, &grid, entities, &skins, max_texture_size)` (M16) also makes the
pictures of the grid's block entities, player heads taking their skins from `skins` (see
"Block entities" below). The app uses `build_for_grid`.

- **Output:** `WorldMesh { origin, sections: Vec<SectionMesh>, stats }`. Each `SectionMesh`
  has `opaque`, `cutout` and `translucent` `MeshData` (four vertices per quad, CCW; no index
  data: `quad_indices(n)` gives the shared pattern `4k + [0,1,2, 0,2,3]`). A vertex's world
  position is `key × 16 − origin + local_position()`, relative to `origin` (the selection's
  min corner) to keep `f32` precise far from 0,0.
- **Quad origins (M5, ADR 0015):** `MeshData::origins` has one `QuadOrigin { local, kind,
  state }` per quad: the block position relative to the section corner (`i8`s;
  `block_pos(key)` gives the world position), `QuadKind::{Block, Fluid, Entity,
  BlockEntity, Beam}` and the block state. Fluid faces carry the state that holds the fluid
  (waterlogged blocks included); an entity quad takes the block holding its centre, moved
  1/1000 against its normal so boundary faces count towards their own block, and its
  `state` holds the entity's type instead (`EntityType`, the entity id such as
  `minecraft:pig` interned for the process; `QuadOrigin::entity_type()`; M19 task 5).
  Block-entity quads are `BlockEntity` and beacon beams `Beam`, with their block's state
  (M19 task 5; `Block` before). 6 bytes per quad; only the shader-pack engine reads them.
- **`Vertex` (16 bytes, `Pod`), ADR 0006:**

  | Bytes | Field | wgpu format | Meaning |
  |---|---|---|---|
  | 0–5 | `position: [u16; 3]` | `Uint16x4` (with layer) | `(local + 16) × 1024`: section-local, −16..48 blocks, 1/1024 precision |
  | 6–7 | `layer: u16` | ″ | Texture array layer |
  | 8–11 | `uv: [u16; 2]` | `Unorm16x2` | 0..1 |
  | 12–15 | `color: [u8; 4]` | `Uint8x4` | rgb = tint (sRGB); a = direction (bits 0–2) \| shaded (bit 3) \| light 0–15 (bits 4–7) |

  Helpers: `Vertex::new`, `local_position`, `uv`, `direction`, `shaded`, `emission`, `tint`.
- **Passes:** from the texture's `AlphaKind`; `force_translucent` textures are translucent.
- **Culling:** a face with a `cullface` is skipped if the neighbour has a full (covers the
  whole 1×1 side) opaque face towards it, or if the neighbour is the same block state and both
  faces are full (glass next to glass; this also hides faces between identical leaves, like
  the game's "fast" leaves). With weighted models a side counts only if every choice covers
  it. Blocks outside the selection are air, so the selection's sides are drawn.
- **Tints:** `tint_kind(name, props)` gives each tinted state a `TintKind`: `Grass`,
  `Foliage`, `DryFoliage` (leaf litter), `Water` or `Fixed(rgb)` (birch/spruce leaves, lily
  pad, redstone wire by power, stems by age). Unknown tinted blocks: `*_leaves` → foliage,
  anything else → grass. The colour of the biome kinds comes from `BiomeTinting` (see
  "Biome tints"); without one (`MeshAssets::set_biomes(None)`) they are plains: grass
  `#91BD59`, foliage `#77AB2F`, dry foliage `#A37546`, water `#3F76E4`.
- **Block light** (`aktis_world::light_level`, M4; in `mesh/light.rs` until M18, when it
  moved to the world crate for structure light, re-exported as `mesh::light_level`): `light_level(name, props)` gives the light level of
  blocks that glow by block state rather than by model (`MeshAssets` stores it per state,
  after missing properties are filled with their defaults). Our own table from the publicly
  documented Java Edition levels:

  | Level | Blocks |
  |---|---|
  | 15 | glowstone, sea lantern, shroomlight, jack o'lantern, beacon, conduit, lantern, copper lanterns, froglights, fire, lava cauldron, end portal/gateway; lit: redstone lamp, campfire, copper bulb (exposed 12, weathered 8, oxidized 4) |
  | 14 | torch (wall, copper), end rod; cave vines with berries |
  | 13 / 11 / 10 | lit furnace, blast furnace, smoker / nether portal / soul torch, soul lantern, soul fire, crying obsidian, lit soul campfire |
  | 9 / 7 / 6 / 5 / 4 / 3 / 2 / 1 | lit redstone ore / glow lichen, enchanting table, ender chest, lit redstone torch / sculk catalyst / amethyst cluster / large bud / magma block, lit candle cake / medium bud, firefly bush / small bud, brewing stand, brown mushroom, dragon egg, end portal frame, sculk sensors |
  | By count | lit candles 3 per candle (1–4); waterlogged sea pickles 6/9/12/15; respawn anchor 0/3/7/11/15 by charges; light block = `level` |

  Every quad of such a block emits `max(element light_emission, level)`: the whole model
  glows (M4 decision; the path tracer's LabPBR emission maps still decide per texel). Left
  out (unsure levels): vaults, trial spawners, creaking hearts. Lava is lit by the fluid code.
- **Fluids** (`mesh/fluid.rs`): fluid block models have no geometry (the game draws fluids in
  code), so the mesher adds a box per fluid block:

  | Rule | Detail |
  |---|---|
  | Which blocks | `water`, `lava`; any state with `waterlogged=true`; always-underwater plants (`seagrass`, `tall_seagrass`, `kelp`, `kelp_plant`, `bubble_column`) hold a water source |
  | Height | Per block: `level` 0 or ≥ 8 → 8/9; 1–7 → (8 − level)/9 |
  | Corners (M4) | Each top corner from the four cells that share it (`fluid::corner_height`, Aktis's own rule after the game's look): 1 if any holds the same fluid with the same fluid above; else the weighted mean of same-fluid heights (weight 10 at height ≥ 0.8, else 1) and open cells (height 0, weight 1; air, plants, glass, other fluids); full opaque blocks don't count. Neighbours share their corners, so the surface is continuous. Example: a lone source has corners at 10·(8/9)/13 ≈ 0.68 |
  | Faces | Top through the four corners (not flat when they differ; drawn as triangles 0-1-2, 0-2-3, and the path tracer splits it the same way, ADR 0007 addendum); sides follow their two top corners (trapezoids); all corners 1 (same fluid above) → no top face |
  | Culling | A face is skipped next to the same fluid or a full opaque neighbour face; the top is kept under an opaque block if the surface is below 1 |
  | Look | `block/water_still` (translucent pass, water tint) / `block/lava_still` (opaque pass, light 15); animated with the clock since M20 task 2 (first frame for stills). Flow textures (M13 task 5): `block/water_flow` / `block/lava_flow` on sloped tops (turned so the texture runs down the slope: `flow_direction` = the corners' negative gradient, `flow_uv`) and on sides (flow texture at half scale, as the game samples it); flat tops and bottoms keep the still texture. Without a flow texture everything stays still. The path tracer treats the flow layer as water too |

  With the block light table, glowing blocks also look fully bright in the preview (its
  lighting raises a face to at least light/15).

  The fluid textures (still and flow) are added to the texture array only when the grid
  contains that fluid (`MeshAssets::fluid_layers`).
- **Air** never gets geometry. Blocks without a blockstate file (and states whose models all
  fail) are listed in `MeshAssets::unknown_blocks()` and drawn by `UnknownBlocks`
  (`set_unknown_blocks`): `Mark` (default) is a full opaque cube with Aktis's magenta-black
  `MISSING_LAYER` texture that culls like stone; `Hide` draws nothing and hides nothing.

### Hidden caves (`mesh/caves.rs`, M22 task 3)

`CaveMask::build(&grid, &assets, sides, seed)` flood-fills the open cells (every block that
isn't a full opaque cube: air, glass, leaves, slabs, fluids) so the mesher can skip what
only sealed caves see. Set it with `MeshAssets::set_cave_mask`; every later mesh of those
assets (preview, path tracer, shader packs) then agrees.

| Piece | Rule |
|---|---|
| Seeds | The open cells of the selection's top layer, of each open side (`CaveSides`), and the camera's cell (`seed`) |
| Sides | The loader closes a side that far terrain reaches past (far boxes stand down to the world's bottom there); without far terrain all four are open |
| Fill | 6-connected through open cells; uniform and missing sections are one node, mixed ones keep a 4096-bit mask (512 bytes) |
| Mesher | Skips a block in an unreached open cell, and a face towards an unreached cell; full opaque cubes are always meshed. Entities are kept. Counted in `MeshStats::hidden` |
| Outside | Cells outside the selection count as seen |
| Diff (M22 task 5) | `changed_chunks(&other)`: the columns of `self` whose sections see different cells. Sections are matched by key (M22 task 1), so masks over different areas compare: a section the other lacks or cuts differently counts as changed, and every column does when the heights differ. A live reload or a move re-meshes them with their ring |

Test save (radius 8, sides closed as under far terrain): 1.38 M → 0.73 M quads, 47 % fewer
(below y 0: 536 k → 143 k); with the sides open 1.25 M (10 %). Radius 32, sides open: 12.5 %
fewer, mask 1.4 s and 32 MiB (~7 KiB per chunk). The preview from three surface cameras
differs by at most 1 colour step, the same as rendering one mesh twice.

### Biome tints (`mesh/biome.rs`, M10 task 3)

`BiomeTinting::new(&BiomeColors, grid.biome_map().biomes(), radius)` holds every grid
biome's `BiomeTints` and the blend radius (0–7, default 2 in the app);
`MeshAssets::set_biomes(Some(..))` hands it to the mesher. Per section, the mesher builds a
summed-area table per (tint kind, y) on first use over the section plus `radius` blocks
around it, then gives each block the mean of integer sRGB colours over the `(2r+1)²` square
at its height, skipping columns without biome data (as the game does). Radius 0 is the
block's own biome. The blend is per block (all vertices of a block share it), computed once
per block and only for blocks with a tinted quad. Swamp grass takes the modifier at each
column. Fluids take the blended water tint.

- Fixed tints and untinted quads ignore biomes; entities use plains.
- Checked: a two-biome fixture gives reds 0, 40, 80, 120, 160, 200 across a radius-2 edge
  and a hard edge at radius 0 (`biome_tints_blend_over_the_radius`); the GPU test
  `grass_takes_its_biomes_colour` renders one grass block in two biomes.

26.3 test world around spawn (release build, Apple Silicon):

| Radius | Chunks | Load | Assets | Mesh | Quads (opaque / cutout / translucent) | Vertex data |
|---|---|---|---|---|---|---|
| 4 | 81 | 18 ms | 16 ms | 20 ms | 346 k / 103 k / 14 k | 28 MiB |
| 8 | 289 | 27 ms | 11 ms | 59 ms | 1.02 M / 297 k / 65 k | 84 MiB |

(Quads are opaque / cutout / translucent, including fluids.) Entities at radius 4: 2
paintings, 42 quads (Test save; Test2 has none of the drawn types). At radius 8, 79 % of the quads
are below y = 64 (cave walls): 535 k below 0, 557 k in 0..64, 288 k above 64. Earlier
measurements were higher because bare default states (deepslate among them) were invisible
and exposed the faces around them.

### Entities (`mesh/entity.rs`, `mesh/map.rs`, M4, M16 task 8)

`mesh_entities(&entities, &assets, &mut mesh) → EntityMeshStats` meshes the entities read by
`World::load_entities` into the same `WorldMesh`, so both engines draw them with no other
change. `assets` must come from `MeshAssets::build_with_entities` with the same entities:
it loads painting variants (`aktis_assets::PaintingVariant`), the item frame block states
(`item_frame[map=…]`, `glow_item_frame[map=…]`), item definitions per (effective item id,
components, display context) and block display states (same per-state data as grid
blocks), and adds their textures to the one texture array. Since M16 task 8 it also packs
framed maps' pictures (one image per map id) and text display pictures into the array,
after the block entities' images (ADR 0034).

| Entity | Geometry and placement |
|---|---|
| Painting | A box `width × height × 1/16` centred on the entity position, turned to `facing`. Front: the variant's texture; back: `painting/back` once per block; edges: a one-texel strip of the back texture per block |
| Item frame | The frame block model at `block_pos`, turned to `facing` (blockstate-style: model faces north; east y 90, south y 180, west y 270, up x 270, down x 90); `map=true` model for `filled_map`; none when `invisible`. Glow frames use their own model and are **not** emissive (maintainer, 2026-11-28) |
| Framed item | Its `fixed` models, then scale ½, then `item_rotation` × 45° about the frame's axis (clockwise seen from the front), centred 7/16 block from the block centre towards the wall; then the frame's rotation |
| Framed map (M16) | With a picture (`ItemStack::map`): one 1 × 1 quad over the frame face, 1/128 block in front of the framed item's plane, picture top-left at the viewer's top-left, turned by (`item_rotation` % 4) × 90° like items; cut out where the map has no colour (base colour 0); shaded, not emissive (glow frames neither). Colours: the game's 62 base colours × shade 180, 220, 255 or 135 / 255 (`map.rs`). Without a picture: the `filled_map` item as above |
| Item components (M16) | `item_model` replaces the item's definition; the components pick branches and tints (`ItemDefinition::select_with`, see assets.md → "Item models"), for framed items and item displays |
| Block display | Position · Ry(−yaw) · Rx(pitch) · `transformation` · the block model (0..1, corner at the position). Tint and the block light table as for blocks (glowing displays are lights) |
| Item display | Position · Ry(−yaw) · Rx(pitch) · `transformation` · Ry(180°) · the item's display transform for its mode (`none` = identity) · model, centred on the position |
| Text display (M16) | Text drawn with the pack's default font (`text.rs`): wrapped at `line_width` font px (at spaces, `\n`, or inside words too long for a line), lines 10 font px apart and aligned left, centred or right within the widest; the background (`default_background` → `0x40000000`) over `[−1, w) × [−1, h)`; white default colour; `text_opacity` as alpha; `shadow` one font px right and down in the colour × 0.25. The picture is cut into tiles of at most 124 texels (one 128 px layer less the packing gutters). Placement: Position · Ry(−yaw) · Rx(pitch) · `transformation` · font px (x, y) at `0.025 × (x + 1 − w/2, h − y, 0)`, front facing +Z; each tile twice, the back facing −Z (the picture mirrored). Unshaded; emission = `brightness.block` (0 without it); pass by the layer's alpha (translucent with the default background) |

- **Quads** are transformed corner by corner; a mirroring transform (negative determinant)
  swaps corners 1 and 3 so fronts stay counter-clockwise. Normals, shading direction and
  pass come from the result; no face culling for entities. Quads without area are dropped.
- **Sections:** each quad goes to the section holding its centre (created if missing, the
  list stays sorted; `stats.sections` and `stats.quads` include them). Vertices keep the
  fixed-point format, so an entity quad may reach at most 16 blocks outside its section
  (bigger quads are clamped).
- **Billboards** (`vertical`, `horizontal`, `center`) are drawn with their fixed rotation and
  counted (`EntityMeshStats::billboards`); the mesh is built without a camera.
- **Skipped** (counted, logged): unknown painting variants, items without a definition or
  whose only models are unknown types or special renderers Aktis can't build, blocks without
  models, empty invisible frames, text displays without visible text (or with no default
  font).
- **Node transforms** (M17 task 6): each model and special renderer of an item carries the
  product of its definition nodes' `transformation`s (`ItemModelRef::transform`), applied
  after the display transform: display · `transformation` · model. The 26.x beds use it to
  put the foot model one block behind the head.
- Checked: mesh tests for every entity type (positions, orientation, UVs, tints, light,
  mirroring, new sections) and a GPU test where a block display turned 90° renders pixel for
  pixel like the same block placed with blockstate `y: 90`. By eye on the 26.3 test save:
  both paintings the right way round, plus added frames (sword turned 45°, leather helmet in
  its default dye, map, block item, glow frame), an item display and a 2× lantern display
  lighting the sand in the path view. M16 task 8: mesh tests for a fixture map (its red
  top-left pixel at the viewer's top-left, see-through where uncoloured, quarter turns, the
  item fallback), custom model data, dye and `item_model` choosing models and tints in
  frames, and text displays (placement, both sides, glow, background and text texels, two
  tiles meeting edge to edge); unit tests for the map palette, wrapping, alignment, opacity
  and shadow.

### Mobs, armor stands and players (`mesh/living.rs`, M17)

`mesh_entities` draws `EntityKind::Mob`, `ArmorStand` and `Player` from Aktis's own box
tables (ADR 0035, extended to entity models), in their rest pose, through the same sink as
other entities. `MeshAssets::build_for_grid` loads their textures (mob textures, skins from
`Skins`, equipment layers) into the shared texture array and the item and block models
their gear and mushrooms need.

| Piece | Detail |
|---|---|
| Model space | Game units: pixels, y down, front −Z, feet at y 24. A part moves to its offset and turns Z · Y · X; a box is `from`, `size`, `grow` (inflate) and a texture offset with the game's box UV layout |
| Root | `T(pos) · Ry(−yaw) · S(scale) · T(0, lift, 0) · diag(1, −1, −1) / 16`: lift 1.501 px (squid 0.801), scale 0.9375 for players, 0.5 for small armor stands and baby squid |
| Pitch | Mobs' and players' saved head pitch turns the head; nothing else moves (legs straight, arms down) |
| Cow, mooshroom | 26.x (64 × 64 textures): body, head with horns and muzzle; `cold` adds the horns' and body's cold parts, `warm` its side horns. 64 × 32 textures (older jars) use the old cow. Textures `entity/cow/cow_<variant>`, `mooshroom_<red/brown>`, then the older names. Adult mooshrooms carry their mushroom's block model: two on the back, one on the head, placed as the game's mushroom layer does |
| Pig | Body, head, snout, legs; `cold` adds its fur layer (64 × 64 textures) |
| Sheep | The body texture, then the wool model (`sheep_wool`, grown) tinted with the wool colour: the dye's texture colour × 0.75, white `#E6E6E6`. Sheared sheep show `sheep_wool_undercoat` instead, when the jar has it |
| Chicken | Body, head, beak, wattle, wings, legs; `cold` adds its comb |
| Squid, glow squid | Body and eight tentacles in a ring, hanging straight. The glow squid is unshaded with no light |
| Babies | The old baby layout: the head at full size moved by (0, y, z) px (cow 10, 4; pig 4, 4; sheep 8, 4; chicken 5, 2), the rest at half size; adult textures |
| Armor stand | Base plate (counter-turned so it stays square to the world; not with `NoBasePlate` or `Marker`), the two leg sticks, the hip and shoulder bars, the body sticks, neck and, with `ShowArms`, arms; every part follows `Pose`. `Invisible` hides the stand, not its gear |
| Player | The skin: head, body, arms (4 px, 3 px when slim), legs, each with its second layer grown 0.25 px (hat 0.5); 64 × 32 skins mirror the right limbs and have no second layer. Skin: the profile's (`Skins` owner by UUID, slim from its metadata), else `default_skin(uuid)` (slim when its path has `/slim/`) |
| Armour | The humanoid armour model on 64 × 32 equipment textures, grown 1 px (helmet with hat 1.5 px; chest, boots) or 0.5 px (leggings), following the same pose; each layer tinted (`EquipmentLayer::tint`). Armour sits on the stand's head (0, 1, 0) and legs (±1.9, 11) joints |
| Head items | Items without an equipment asset in the head slot: head · `T(0, −4, 0) · Ry(π) · S(10, −10, −10)` with the item's `head` display transform |
| Held items | Arm · `Rx(−90°) · Ry(180°) · T(±1, 2, −10) · S(16)` with `thirdperson_righthand` / `_lefthand`; `LeftHanded` swaps the hands |

- **Skipped:** an entity with no texture found draws nothing and counts as skipped. Since
  task 6, worn heads and held shields, tridents, banners and the like are drawn through the
  special item renderers below.
- **Reference:** Chunky's `ArmorStand`, `PlayerEntity`, `CowEntity`, `MooshroomEntity`,
  `PigEntity`, `ChickenEntity`, `SheepEntity` and `SquidEntity` were read for the 26.x part
  sizes and offsets only (GPL-3.0; no code taken). Tables were re-derived in the game's
  y-down space and checked by mesh tests.
- **Checked:** unit tests for the model tables (cow bounds and cold horns, the root's
  orientation, the armor stand's pose, the player's layout and slim arms, armour parts, wool
  colours, the squid ring, texture paths) and mesh tests with handmade textures (stand pose
  with armour and items, a player's skin texels on the right faces, wide and slim, mob
  variant textures and models, baby heads). By eye on the 26.3 Test save (path tracer):
  sheep, a grey sheep, chickens and pigs in place and the right way up.

### Special item renderers (`mesh/special_item.rs`, M17 task 6)

Items whose definition reaches a `special` node (`ItemSelection::specials`) are drawn in
frames, displays, hands and on heads with geometry Aktis builds for each renderer, reusing
M16's block-entity models (ADR 0035) so an item looks like its block. Each renderer's
geometry is built where the **vanilla** definition's `transformation` puts it in the item
model's space; the item part gets `local = definition transform · vanilla⁻¹` (the identity
for the game's own definitions, so a pack's own `transformation` still applies) and the
`base` model's display transforms. Drawn as display · `local` · geometry.

| `model.type` | Geometry (item space, vanilla transform applied) | Texture | Vanilla `transformation` |
|---|---|---|---|
| `chest` | The single chest block facing south | `entity/chest/<texture>` | none |
| `shulker_box` | The shulker box block, lid up | `entity/shulker/<texture>` | `T(½, 1.4995, ½) · Rx(180°) · S(0.9995)` |
| `conduit` | The conduit shell | `conduit/base` | `T(½, ½, ½)` |
| `decorated_pot` | The pot, front south, sides from `pot_decorations` | pot base and sides | none |
| `banner` | The standing banner, cloth to the south | `color` and `banner_patterns` composed (a picture) | `T(½, 0, ½) · S(⅔, −⅔, −⅔)` |
| `head`, `player_head` | The floor head, face south | `kind`'s mob texture, or `texture`; player heads: the `profile`'s skin, else the default (as head blocks) | `T(½, 0, ½) · Rx(180°)` |
| `shield` | The game's shield: plate 12×22×1 from (−6, −11, −2), texture (0, 0); handle 2×6×6 from (−1, −3, −1), texture (26, 0); y-down px, flipped | `shield_base_nopattern`; with `base_color` or `banner_patterns`, `shield_base` under the base colour (white if none) and the layers' `entity/shield/<pattern>` masks (a picture) | `S(1, −1, −1)` |
| `trident` | The game's trident: pole 1×25×1 from (−0.5, 2, −0.5), texture (0, 6); base 3×2×1 from (−1.5, 0, −0.5), texture (4, 0); prongs 1×4×1 from (−2.5, −3, −0.5) and (1.5, −3, −0.5) (mirrored), texture (4, 3), and (−0.5, −4, −0.5), texture (0, 0); 32×32 texture, flipped | `entity/trident/trident` | `S(1, −1, −1)` |
| `copper_golem_statue` | The statue in `pose` (below), upside down (the template model's display transforms turn it over) | `texture` (a `textures/…png` path) | `T(½, 1.5, ½) · S(1, −1, −1)` |

- Shields and tridents are centred on the item origin, as the game's renderers draw them:
  their display transforms (which move a model by −½ first) are made for that.
- Pictures (banners, patterned shields, heads) are drawn on the CPU when the assets load,
  one per design, and packed with the entity images; their quads carry no texture and
  `uv` 0…1 over the picture.
- The definitions' runtime properties stay neutral (assets.md → "Item models"): shields and
  tridents are never in use (no blocking pose, no throwing pose), the chest's `local_time`
  never picks Christmas, and statue items always stand (their `block_state` select falls
  back).
- An unknown renderer type draws nothing and is logged.
- Checked: unit tests per renderer (the chest item equals the chest block facing south,
  heads and banners as pictures placed like their blocks, plain and patterned shields,
  tridents, the statue under its vanilla transform) and a mesh test where a chest, a
  skeleton skull and a statue item shown by `fixed` item displays match their blocks corner
  for corner. Also drawn with the 26.3 jar in frames and `gui` item displays (scratch
  preview renders): every item upright and facing out, the pot's front sherd to the front,
  the bed's foot behind its head.

### Copper golem statues (`mesh/copper_golem.rs`, M17 task 6)

The copper golem's body in the statue's four poses (`standing`, `sitting`, `running`,
`star`), for the `[waxed_][exposed_|weathered_|oxidized_]copper_golem_statue` blocks (a
`special_model` per state, meshed with the blocks like chests) and their items.

| Piece | Detail |
|---|---|
| Geometry | The game's published Bedrock geometry samples per pose (`copper_golem*.geo.json`: y up, feet at 0, absolute cube origins, bones and cubes with pivots and turns). Turned into Java model space as `y → 24 − y` for points and pivots; sizes, texture corners, inflation and turns (degrees, Z · Y · X) unchanged |
| Texture | `entity/copper_golem/copper_golem[_exposed\|_weathered\|_oxidized]` (64×64); waxed blocks use their stage's. The eyes are in this texture; the eye textures glow only in Bedrock's Vibrant Visuals and are not drawn, and statues give no light |
| Block | Feet on the block's floor at its centre, the face towards `facing` (south 0°, east 90°, north 180°, west 270° about Y): `T(½, 0, ½) · Ry · T(0, 1.5, 0) · Rx(180°)` · model px / 16. That the face points the way of `facing` hasn't been checked in the game |
| Item | `T(½, 0, ½) · Ry(180°)` · model px / 16 (upside down, face south), the shape the game's renderer and the definition's `transformation` give |

- Reference: the Bedrock samples (Mojang's published add-on samples, read for numbers;
  nothing shipped) and Chunky's `CopperGolemStatueEntity` (behaviour only, GPL; no code
  taken) to cross-check the poses.
- Checked: unit tests (blocks by id, the standing statue on the floor facing its way, the
  sitting legs flat and forward, every pose built) and a mesh test where the statue item,
  turned over as its display does, matches the statue block corner for corner.

### Props (`mesh/props.rs`, M17 task 4, M20 task 6, ADR 0037)

Props (`aktis_scene::Prop`: players, armor stands and mobs placed by hand) are meshed apart from
the world, one `WorldMesh` per prop, so a pose edit never touches the world mesh.

| Piece | Detail |
|---|---|
| `prop_entity(&Prop)` | The entity a prop draws as (id `minecraft:player` or `minecraft:armor_stand` since M19 task 5, so shader packs give it that `entityId`): a player with the prop's pose, `skin` (its file key, or none for the default) and `slim`; an armor stand with the pose, `ShowArms`, `NoBasePlate` and `Small`. Feet at `position`, turned by `yaw`. Players and stands carry the prop's equipment (M20). A mob prop (M20) draws as that mob (`mob_kind`: cow, mooshroom, pig, sheep, chicken, squid, glow squid) with its variant (`minecraft:<variant>`), wool colour, sheared, baby and `Mob::head` |
| `prop_item(id, dye)` | An equipment slot as an `ItemStack`: `minecraft:` added to a bare id, a leather dye as `dyed_color`; `None` for an empty slot |
| `Mob::head` | Head angles (degrees, the armor stand `Pose` convention) added on top of the mob's own head pitch. Zero for save mobs; mob props set it from `Prop::head` |
| `mesh_props(props, assets, origin)` | `PropMeshes { origin, props }`: each prop through its own entity sink; `merged()` joins them for one upload |
| `PropSource` | An `Arc<MeshAssets>` and the world's mesh origin. `update(&scene.props)` returns new meshes only when the props differ from the last call; `invalidate()` forces the next |
| `RenderEngine::set_prop_source` | Default: ignored. The preview, the path tracer and the shader-pack engine keep it and call `update` at the top of each `render`, so every render path (viewport, export, jobs, headless, timeline frames) draws props |
| Textures | `LivingAssets::load_prop_textures` always loads the armor stand, the wide Steve and slim Alex skins and every skin in `Skins::prop_skins()`, so adding a prop needs no asset rebuild. Since M20 it also loads every mob prop's textures in every variant, the sheep's wool and undercoat, the mooshrooms' mushroom blocks (where the pack has them) and every vanilla armour material's layers (`PROP_ARMOUR`; copper only where the jar has `equipment/copper.json`; turtle helmet) |
| Prop items (M20) | Held items and non-armour head items need their models loaded: `MeshAssets::build_with_prop_items(…, prop_items, …)` passes the ids to `EntityAssets::load`, which loads them through `load_prop_items`. An item that isn't loaded draws nothing until the app reloads (app.md → "Props") | A prop without a load-time plan picks its skin when drawn: its file if loaded, else the default for its model |
| Preview | A second `GpuWorld` (`props`), uploaded from `merged()` when the source returns meshes and drawn after the world in the opaque, cutout and translucent passes (translucent quads sorted like the world's). `upload_world` invalidates the source; `clear_world` drops the props |

- **Checked:** `props_mesh_with_their_pose_and_skin_file` (default skin quads at the prop's
  feet, the stand drawn, a raised arm reaching forward, the skin file's texels used),
  `mob_props_and_prop_equipment` (a cold cow's 11 boxes, a turned head moving only the head,
  an iron chestplate adding boxes), `prop_items_name_minecraft_by_default_and_carry_their_dye`, and
  GPU tests that a prop shows in the preview and the path tracer (`aktis-pt/tests/pt_gpu.rs`)
  and in a shader pack (`aktis-sp/tests/engine_gpu.rs`).

### Block entities (`mesh/block_entity.rs`, `mesh/text.rs`, M16)

`mesh_block_entities(&grid, &assets, &mut mesh) → BlockEntityMeshStats { drawn, skipped,
quads }` adds what the game draws in code for the block entities `aktis-world` reads, and
for beacons, end portals and end gateways (found by block state, task 7), into the same
`WorldMesh` as blocks and entities, so every engine draws them. `assets` must come
from `MeshAssets::build_for_grid` with the same grid: it draws sign text and banner designs
on the CPU and packs them into the shared texture array (ADR 0034; see
[assets.md → Textures](assets.md#textures)). Geometry is Aktis's own tables (ADR 0035).
Quads go through the entity sink (sections, fixed-point vertices, light as for entities), but
their `QuadOrigin` is `QuadKind::BlockEntity` with the block's state (M19 task 5;
`QuadKind::Block` before), so shader packs draw them with `gbuffers_block` and the block's
id (decision 12).

In 26.x the sign boards, beds, chiseled bookshelves and the frames, stands and tables of
bells, lecterns and enchanting tables are ordinary block models; done so far: **sign text**
(task 2), **banners** (task 3), **heads and skulls** (task 4), **chests and shulker boxes**
(task 5); in task 6, **decorated pots** (per block entity) and the **bell body**,
**lectern and enchanting-table books** and **conduit shell** (models per block state; see
"Models per block state" below); in task 7, **beacon beams**, **end portals and gateways**
and **flames** over torches and candles (models per block state). Campfires need nothing:
their fire is in the 26.x block models.

**Sign text.** One image per sign side with text, drawn with the pack's default font
(`aktis_assets::Font`, loaded with `Font::load_for` and the characters of every sign side,
or of every text display, so the `unihex` Unicode fallback reads only those; M21 task 12):

| | Standing / wall sign | Hanging / wall hanging sign |
|---|---|---|
| Line height, max width (font px) | 10, 90 | 9, 60 |
| Block per font px | 1/96 | 0.9/64 |
| Board centre (block px, x, y) | standing (8, 13.333), wall (8, 8.333) | (8, 5) |
| Front / back face z (block px) | standing 8.667 / 7.333, wall 1.667 / 0.333 | 9 / 7 |

- The image is (max width + 4) × (4 × line height + 4) font px: a 2 px margin round four
  lines, each line centred and cut at the max width. Finer fonts than vanilla (glyph scale
  < 1) draw at 2–4 texels per font px.
- Styles: colour (a span's own colour, else the sign's dye `text_rgb`), bold (drawn twice,
  1 px apart, +1 advance), italic (slanted a quarter pixel per pixel, top to the right),
  underline, strikethrough;
  obfuscated is drawn plain.
- Plain text uses the dark colour (dye text colour × 0.4). **Glowing** text uses the dye
  colour with a one-pixel outline in eight directions in the dark colour (black glowing text:
  cream `#F0EBCC`), is unshaded and emits at block light 15.
- The text quad floats 0.08 block px off the board. The back side is the front turned 180°
  about the board's middle, so it reads the right way from behind.
- Turn (clockwise seen from above): standing kinds `rotation × 22.5°`; wall kinds facing
  south 0°, west 90°, north 180°, east 270°.
- Signs without text, or whose block isn't a sign, draw nothing and count as `skipped`.

**Banners.** The game's banner model (a 20×40×1 cloth, a 2×42×2 pole, a 20×2×2 bar in
model px) at 2/3 scale, 1/24 block per model px; faces are box-unwrapped in the 64×64 banner
texture (cloth at (0, 0), pole at (44, 0), bar at (0, 42)).

| | Pole | Bar (y) | Cloth (y, z) |
|---|---|---|---|
| Standing | x, z 0.5 ± 1/24, y 0..1.75 | 1.75..1.833 | 1/6..1.833, 0.542..0.583 |
| Wall | none | 0.771..0.854 | −0.8125..0.854, 0.104..0.146 |

- Standing banners turn by `rotation × 22.5°`, wall banners by `facing` as wall signs.
- Each banner's design is `banner_base` plus the `base` pattern in the banner's colour,
  then its layers, tinted with the dyes' `texture_rgb` (`aktis_assets::compose_banner`).
  Identical designs (same colour and layers) share one image; pattern masks are loaded once.
  A missing pattern texture leaves that layer out (logged).
- Banners stand still (decision 11): no wind.

**Heads and skulls.** The game's head models, box-unwrapped from their textures like its
entity models (`Cuboid`: mirrored parts, faces left out where parts touch); each texture is
packed once into the array (ADR 0034) and shared by every head using it.

| Kind | Texture | Model (block px, x centred, y from the bottom, face +Z before turning) |
|---|---|---|
| Skeleton, wither skeleton, creeper | `entity/skeleton/skeleton`, `…/wither_skeleton`, `entity/creeper/creeper` (64×32) | 8×8×8 box from (0, 0) |
| Zombie, player | `entity/zombie/zombie`, the skin (64×64 or 64×32) | 8×8×8 box plus the hat layer from (32, 0), ¼ px bigger all round |
| Piglin | `entity/piglin/piglin` | 10×8×8 head, 4×4×1 snout and two 1×2×1 tusks on the face, two 1×5×4 ears from 6 px up at the sides, hanging out 40° |
| Dragon | `entity/enderdragon/dragon` (256×256) | The dragon's head at ¾: 12³ head, upper jaw 9×3.75×12 and lower jaw 9×3×12 reaching 18 px forward (the lower one hinged at the mouth's back, 0.2 rad open), nostrils and the two scales on top |

- **Placement:** on the floor at the block's middle, turned by `rotation × 22.5°` clockwise
  with rotation 0 facing north; on a wall (`*_wall_*`) facing `facing`, its back against the
  block behind, a quarter block up. The dragon's snout reaches out of its block.
- **Player heads** take, in order: the profile's `texture` (a pack texture), its skin
  (`textures` property, custom heads included) or the skin looked up for its UUID or name
  when `skins` has it, else the default skin for its UUID (`aktis_assets::default_skin`).
- Heads stand still (decision 11): mouths closed or at rest, no animation when powered.

**Decorated pots** (task 6). The game's pot model, unwrapped like its entity models: the
32×32 `entity/decorated_pot/decorated_pot_base` for the neck, lip, top and bottom, and one
16×16 texture per side. Each texture is packed once and shared.

| Part (block px, front to the south before turning) | Size | Texture |
|---|---|---|
| Sides (back, left, right, front; one face each, 1 px in from the block edge) | 14×16 | the side's sherd: `<name>_pottery_pattern` for `<name>_pottery_sherd`, else `decorated_pot_side` |
| Top and bottom (both faces), y 16 and 0 | 14×14 | base, from (−14, 13) |
| Neck, y 15.8..17.2 | 6×1×6, 0.2 px bigger all round | base, from (0, 5) |
| Lip, y 17.1..19.9 | 8×3×8, 0.1 px smaller all round | base, from (0, 0) |

- `sherds` are back, left, right, front; left is west when the front faces south. A sherd
  whose pattern texture is missing gives a plain side.
- The front faces away from `facing` (the way the placer looked), so it faces them.
- Pots stand still (decision 11): no wobble.

**Beacon beams** (`mesh/beacon.rs`, task 7, decision 13). Every `beacon` in the selection
is checked when meshing:

| Step | Rule |
|---|---|
| Pyramid | The 3×3 layer under it must be iron, gold, emerald, diamond or netherite blocks where it lies in the selection; outside it, it is taken as there |
| Column | Up from the beacon: the first stained glass or pane starts a segment of its dye's `texture_rgb`; a later one of another colour starts a segment of the average of the two (same colour: nothing changes). An opaque block (all faces occluding) or tinted glass means no beam at all, as in the game; bedrock lets it through. Above the selection the column is taken as clear |
| Height | From the beacon's own block to the build limit, y 320 (`BEAM_TOP`) |

| Layer | Width (blocks) | Turn | Texture repeats every | Opacity |
|---|---|---|---|---|
| Inner beam | 0.4 | 45° | 0.4 blocks | as the texture |
| Glow | 0.5 | none | 1 block | 32/255 |

- Texture `entity/beacon/beacon_beam` (26.x; `entity/beacon_beam` before), packed twice
  (ADR 0034): as it is for the inner beam and with alpha 32 for the glow. Not scrolling.
- Each layer is four outward faces, cut where the texture repeats, tinted with the
  segment's colour, unshaded, emitting at 15 and in the translucent pass (decision 12).
  Each block row is its own light block in the path tracer (`QuadOrigin` at that row, with
  the beacon's state; `QuadKind::Beam` since M19 task 5, for `gbuffers_beaconbeam`).
- A beacon without a beam counts as `skipped`. A beam from y 64 is about 3,600 quads.

**End portals and gateways** (`mesh/portal.rs`, task 7). The game draws a starfield in
screen space: `environment/end_sky` times the first colour, plus 15 (portal) or 16 (gateway)
layers of `entity/end_portal/end_portal` (`entity/end_portal` before 26.x), layer *i*
scaled by `(4.5 − i/4) × 2`, turned by `(i² × 4321 + i × 9) × 2`°, shifted `17/i` across,
halved about the middle and tinted with its own colour. Aktis composes it once per kind at
time 0 (no scrolling), for one block standing for 1/16 of the screen, as a 64×64 picture
(4×4 samples a pixel) packed into the array.

| Block | Faces | Hidden by |
|---|---|---|
| `end_portal` | top at y 12/16, bottom at y 6/16 (facing down) | nothing |
| `end_gateway` | all six sides of the block | an opaque neighbour |

- Opaque pass, unshaded, emitting at 15. Every block shows the same picture, so it repeats
  block by block. The gateway's beam isn't drawn.

**Flames** (`mesh/flame.rs`, task 7, decision 14). The game's flame particles face the
camera; Aktis draws each as two upright quads crossed at 45° (each seen from both sides),
added per block state through `special_model`, so they glow at the block's light level
(torches 14, soul torches 10, candles 3 per lit candle). Unshaded; cutout like the sprite.

| Block | Sprite (`particle/…`) | Size (block px) | Centre (block px) |
|---|---|---|---|
| `torch`, `soul_torch`, `copper_torch` | `flame`, `soul_fire_flame`, `copper_fire_flame` | 2 | (8, 11.2, 8) |
| `wall_torch`, `soul_wall_torch`, `copper_wall_torch` | same | 2 | 14.72 up, 4.32 from the centre towards the wall (the side `facing` points away from) |
| lit `candle`, `<colour>_candle` (1–4) | `flame` (the game's small flame) | 1 | 1 px above each wick of the 26.x candle models: (8, 8, 8); (6, 7, 8), (10, 8, 7); (8, 5, 10), (6, 7, 8), (9, 8, 7); (7, 5, 9), (10, 7, 9), (6, 7, 6), (9, 8, 6) |
| lit `candle_cake`, `<colour>_candle_cake` | `flame` | 1 | (8, 16, 8) |

- Redstone torches (dust, not flames) and campfires (fire in the model) get none; no smoke.

**Models per block state** (`mesh/special.rs`, tasks 5–6). Chests, shulker boxes, the bell
body, lectern and enchanting-table books and the conduit shell depend only on the block
state (decision 5), so `special_model(name, props)` builds a `BakedModel` per state from
Aktis's box tables (`mesh/cuboid.rs`, the same unwrap as heads), added to the state's entry
by `MeshAssets` next to its block model. They are meshed with the blocks (`mesh_world`):
culling, saved light, the light table (ender chests glow at 7, conduits at 15), shader-pack
block ids and far-terrain colours work as for any block. They hide nothing (no cull faces).
Lids are closed, bells still, conduits inactive (decision 11).

| Blocks | Texture (`entity/…`, 64×64) | Model (block px, y up, before turning) |
|---|---|---|
| `chest`, `trapped_chest`, `[waxed_][exposed_\|weathered_\|oxidized_]copper_chest` | `chest/normal`, `trapped`, `copper[_exposed\|_weathered\|_oxidized]`, plus `_left` / `_right` for `type=left` / `right` | Bottom 14×10×14 from (1, 0, 1), texture (0, 19); lid 14×5×14 from (1, 9, 1), texture (0, 0); lock 2×4×1 from (7, 7, 15), texture (0, 0). Double halves are 15 px wide, reaching the block edge towards their partner (left: clockwise of `facing`), each with a 1 px half of the lock at that edge |
| `ender_chest` | `chest/ender` | Single always |
| `shulker_box`, `<colour>_shulker_box` | `shulker/shulker`, `shulker/shulker_<colour>` | Base 16×8×16, texture (0, 28); lid 16×12×16 over it from 4 px up, texture (0, 0) |

- Chests face `facing` (default north; the lock side); shulker boxes turn their lid to
  `facing` (default up) with the game's roll for each side.
- The game unwraps these models as y-down ones although they are built y up, which is why
  the chest textures look upside down in the file; Aktis builds them half-turned about X
  and turns them back.
- Where the lid overlaps the lower box, the lower box is pulled in by 0.005 px so their
  shared sides don't flicker.
- Christmas chests (the game's December 24–26 textures) aren't used.
- Copper golem statues also come through `special_model` (see "Copper golem statues").

The game builds the task 6 models as y-down model parts (`Cuboid::model`, posed by
`part_pose`: offset, then turned X, Y, Z) and draws them in block space without flipping:

| Block | Texture (`entity/…`) | Model (block px) |
|---|---|---|
| `bell` (any attachment) | `bell/bell_body` (32×32) | Body 6×7×6 from (5, 6, 5), texture (0, 0); lip 8×2×8 from (4, 4, 4), texture (0, 13). Not turned by `facing`, as in the game |
| `lectern` with `has_book=true` | `enchantment/enchanting_table_book` (64×32) | The game's book (covers 6×10 from (0, 0) and (16, 0), spine from (12, 0), pages 5×8×1 from (0, 10) and (12, 10), two loose pages from (24, 10)), open 1.5 rad with the loose pages at 0.1 and 0.9; placed at (8, 17, 8), turned by the yaw of the facing's clockwise neighbour, tipped 67.5° about Z, then lowered 2 px |
| `enchanting_table` | same | The book closed (no loose pages) at (8, 13.6, 8), tipped 80° about Z, spine along X (the game's bob and slow turn frozen at their start) |
| `conduit` | `conduit/base` (32×16) | The shell, 6×6×6 at the centre (inactive: no cage, eye or wind) |

Reference (behaviour only, GPL; nothing copied): Chunky's `SignEntity`, `HangingSignEntity`,
`WallSignEntity`, `StandingBanner`, `WallBanner`, `BannerDesign`, `SkullEntity` (dragon
and piglin proportions, the 40° piglin ears), `ChestModel` and `SplitLargeChestTexture`
(double-chest halves and the flipped texture layout), `BellModel` (bell size and place),
`DecoratedPotModel` (neck, lip and side texture rectangles), `ConduitModel`, `Book` and
`Lectern` (book texture layout). Numbers from the
game's published sign and banner renderer behaviour, checked against Chunky's. Task 7
didn't use Chunky: beam and flame placement follow the game's behaviour, the candle wicks
the 26.x models, and the starfield's colours and layer transform the game's end portal
shader (read in the user's jar; nothing of it is shipped).

Checked: mesh tests for text position, glow, turning and both sides; signs without text;
banner layer order and shared designs; head rotation, wall placement, the hat layer, each
player-head skin source, piglin and dragon shapes; chest and shulker textures, turns and
double halves, and chests meshed with the blocks; bell, conduit and book models and the
lectern book's lean per facing; pot geometry, sherd textures and turning, meshed per block
entity; beam pyramid, column colours, blocking, height and rings; portal faces, hiding and
the picture's layer sum; flame placement, sprites and light; text layout and style tests;
packing tests in `aktis-assets`. The task 6 and 7 models were also drawn with the 26.3
jar's textures (scratch renders) and the Test save's 32 pots meshed.

### Map pictures (`map`, M18 task 1)

`paint_tile(&MapRegion, &LodPalette, &Biomes, MapLayer)` → RGBA8 (sRGB, straight alpha), one
pixel per column, row by row. Columns without blocks are transparent.

| Layer | Pixel |
|---|---|
| `Surface` | The top block's far-terrain colour in its biome (`LodPalette::color_in`). Under water: the ground's colour behind the water's, `min(0.5 + 0.03 · depth, 0.9)` water. Dry columns shaded like the game's maps by the column to the north: higher × 1.0, level × 0.86, lower × 0.71 (a tile's first row counts as level) |
| `Biomes` | `biome_color(name)`: oceans blue (deep darker, cold and frozen paler), rivers light blue, beaches and deserts sand, badlands orange, snowy, frozen and ice biomes near white, swamps olive, jungles green, nether biomes red, crimson, warped, basalt and soul tones, the end purple; others a hue from an FNV-1a hash of the name (saturation 0.55, lightness 0.5), so a biome keeps its colour everywhere |

`map_palette(stack, states, biomes, colors)` builds the colours: `MeshAssets::build_capped`
with 16 px textures (`MAP_TEXTURE_SIZE`; only texture means are used), `BiomeTinting` with no
blend, then `LodPalette::build_for`. The app rebuilds it when its map's state or biome table
grows.

### Preview engine (`preview`)

`PreviewRenderer::new(gpu)`, `upload_world(gpu, &mesh, assets.textures())`, then
`render(gpu, &FrameInput)` like any engine. Shader: `shaders/preview.wgsl`.

| Piece | Detail |
|---|---|
| Output | `Rgba8UnormSrgb` (`RENDER_ATTACHMENT \| TEXTURE_BINDING \| COPY_SRC`), recreated on resize. `EngineOutput::view` is an `Rgba8Unorm` view of it (`view_formats`): egui samples textures as already gamma-encoded, so an sRGB view would be decoded twice and look dark |
| Depth | `Depth32Float`, reverse-Z, infinite far plane (near 0.05), compare `GreaterEqual` (so coplanar faces drawn later, like the grass block's side overlay, cover the face below, as in the game), clear 0 |
| Camera | `CameraRig::view_proj()` (see Camera above): view relative to the mesh origin, `glam::camera::rh` (`directx` projection = wgpu's 0..1 depth) |
| Textures | One 2D array (`Rgba8UnormSrgb`, all mips), nearest mag/min, linear between mips, repeat. Upload fails with `DeviceLimit` if layers/size exceed the device limits. |
| Geometry | Per pass, pages of vertex buffers ≤ 128 MiB (and ≤ `max_buffer_size`), sized to the world plus 1/16 room. Each chunk column has one range per pass (`RangeAlloc`, M22 task 5, ADR 0051); a chunk that fits in no page opens a new one. One shared `u32` quad index buffer for the opaque and cutout passes; one instance buffer of section offsets. One `draw_indexed` per section and pass (`base_vertex`, instance = section), in mesh order. |
| Chunk updates (M22 task 5) | `update_world(gpu, &mesh, &chunks)`: frees the chunks' ranges, places their sections from the updated mesh, and rebuilds the draw list and the instance buffer in mesh order. The result draws like a fresh `upload_world` (`updating_changed_chunks_draws_like_a_fresh_upload`: 0 bytes differ) |
| Grown textures (M22 task 2) | `set_textures(gpu, textures)`: uploads a grown texture array (old layers at their indices, new ones appended) and rebinds it with the animator and the water layers; the geometry stays. `MeshAssets::build_over(base, …)` builds a world's assets over an array the engines hold, appending what it lacks (`TextureArray::extended`), else builds a fresh one |
| Translucent order (M14 task 8) | Each translucent page has its own index buffer (`COPY_DST`), parallel to its vertices (quad k's indices start at k·6); ties in the sort keep mesh order; the CPU keeps each section's centre and its quads' centres. Every frame the translucent sections are drawn back to front by centre distance from the eye. When the eye has moved more than `RESORT_STEP` (1 block) since the last sort, sections within `RESORT_RADIUS` (64 blocks) re-sort their quads back to front (`back_to_front`) and rewrite their index range; farther sections keep their last order. Faces that cross each other still can't blend right (no per-fragment sorting) |
| Passes | Opaque (no blend) → cutout (`discard` if alpha < 0.5) → translucent (alpha blend, no depth write; alpha composited "over" (`OVER`: one + one − source alpha), so it stays 1 over the world and builds up over a transparent background). Back faces culled (CCW front) in the opaque and cutout passes; the translucent pass culls in its shader (see "Water in the preview"). |
| Lighting | Shaded faces: per-face brightness (up 1.0, down 0.5, N/S 0.8, W/E 0.6) × (0.6 + 0.4 × sun diffuse × intensity). Unshaded faces: 1.0. Emission raises the factor to at least light/15. Tint converted sRGB → linear. No shadows or AO. |
| Fog | With `fog.density` > 0 or fog layers (M12 task 9; `fog.w` = layer count, `fog_layers` in the frame uniform) each fragment fades to `fog.color × sky colour` by the fog's transmittance between the eye and the fragment (`mix(fog, c, e^−τ)`, same optical depth as `aktis_render::fog`); the cleared sky behind isn't fogged. Frame uniform: `eye`, `fog`, `fog_color` (binding 0 visible to the fragment stage) |
| Sky | Preetham: clear colour sRGB (0.53, 0.72, 1.0) × `sky.intensity`, as before M12. Other models: the sky background pass (see "Skies") draws first in the same pass. `sky.transparent` (M12 task 5): clears to (0, 0, 0, 0) and draws no background; fog fades fragments only, so the sky stays at alpha 0 |
| Water (M13) | See "Water in the preview" |
| Clip box (M18 task 3, ADR 0039) | `clip_min`, `clip_max` in the frame uniform (`clip_uniform`: mesh-relative faces `lo .. hi + 1`, w = 1 when on). `fs_opaque`, `fs_cutout`, `fs_translucent` and `fs_far` discard a fragment whose position, moved 1/256 block against its face normal (from the direction bits; far terrain passes them as a flat `dir` varying), is outside `[min, max)`. Props use the same shaders. The water plane isn't clipped. Test: `the_clip_box_hides_blocks_outside_it` (GPU) |
| Wide projections | Fisheye, stereographic, 360°, panoramic and VR (`!Projection::is_raster`): `render` draws the world six times, once per cube face (`CameraRig::cube_face`: square perspective views round the eye, turned with the camera, order ahead, behind, right, left, above, below = `CUBE_FACES`), into a six-layer `Rgba8UnormSrgb` texture with its own depth (`cube_view::CubeView`; side = half the output's longer side, 64–2048, `cube_side`). Each face's field of view is a little over 90° (`cube_tan_half`: `side / (side − 2)`), so faces overlap by a pixel and filtering never crosses an edge. Then a full-screen pass (`shaders/cube_remap.wgsl`) turns each output pixel into its projection's camera-space direction (the mirror of `CameraRig::wide_local_dir`), picks the face of its largest axis and samples it bilinearly (`cube_lookup`). Pixels that show nothing (a fisheye's corners beyond 360°) are black, or alpha 0 with a transparent background. Each face is its own submit with its own frame uniform (`draw_view`); translucent sorting is done once for the eye. VR shows without the eye offset (both eyes the same panorama). About 6× the preview's drawing while such a projection is chosen. Tests: `cube_faces_cover_every_direction_where_the_lookup_says` (unit), `wide_projections_show_what_is_behind_the_camera` (GPU) |
| Path overlay | `set_overlay(Option<PathOverlay>)` (world-space points, key points, highlighted key): drawn last in the same pass by `shaders/path_overlay.wgsl` — a `LineStrip` (1 px) and instanced 7-px screen-space squares, depth-tested (`GreaterEqual`) without depth writes, colours linear (line and keys orange-yellow, highlight blue). Uploaded relative to the mesh origin when it or the origin changes. The app sets it only for the screen |

### Water in the preview (`water`, M13)

| Piece | Detail |
|---|---|
| From below (task 5) | The translucent pipeline has culling off; `fs_translucent` drops back faces except water tops (`dir` 1), so the surface shows from below and water sides don't double up |
| Colour (task 3) | Water vertices (flat `info` bit `INFO_WATER`) take the custom colour when set (`water.z`), else their biome tint |
| Waves (task 1) | Same `waves.wgsl` as the path tracer (`Waves::uniform` in the frame): horizontal water faces get the wave normal's sun diffuse plus a glint `pow(max(r·sun, 0), 400) × 2`; still water is unchanged |
| Water plane (task 2) | A full-screen triangle (`vs_plane`/`fs_plane`) after far water: each pixel's ray from `inv_view_proj` meets the plane at `water.x`; shaded like water (plane colour × 0.45 texture weight, alpha 0.745) with waves, `frag_depth` written so the world in front covers it (depth test, no depth write). Outside only: clipped by the detail box (`plane_detail`, from the uploaded sections' bounds) and the far chunk mask |
| Far chunk mask | `lod::ChunkMask` from `mesh_far` (1 byte per chunk of the far square: has columns), uploaded by `upload_far` as an `R8Uint` texture at binding 3 (1×1 empty without far terrain); `plane_far` = (corner x, z, side) |

GPU tests: the surface seen from below shows the custom colour and waves change it; the plane
fills the lower half of the image to the horizon outside the detail area and leaves the
floor inside alone.

### Skies (`sky`, M12)

Path-tracer details (formulas, units) are in [path-tracer.md → Sky and sun](path-tracer.md#sky-and-sun-aktis_rendersky-working).

| Piece | Detail |
|---|---|
| `SkyModel` | Per-frame sky and sun constants for `scene`; `radiance(dir)` (× sky intensity, no sun disk), `sun_disk_radiance()`, `irradiance(normal, steps)`; what the camera sees (M12 task 6): `seen_radiance(dir)`, `seen_sun_disk_radiance()` (× `sky_seen`, `sun_seen`; the preview background uses `sky_seen`). Night (task 10): `light_dir`, `light_irradiance`, `light_disk_radiance()` (the sun, or the moon once the sun is at or below the horizon), `moon: Option<MoonView>` (phase, seen radiance), `night_glow` (added by `radiance` for Preetham and Nishita), `stars` |
| `clouds` | The cloud layer (M12 task 8): `CloudLayer::new(&clouds, map_size, origin)` (mesh-relative bottom, thickness, column width, texel corner moved by whole repeats near the origin, reach), `is_box`, `march` (2D DDA over the columns inside the slab, calling back at every box entered), `first_hit`, `transmittance` ((1 − `CLOUD_ALPHA`) per box); the path tracer's and the background's shaders mirror it. `CLOUD_ALPHA` 0.8, `CLOUD_ALBEDO` 0.9 |
| `moon` | The night sky's constants (M12 task 10): `MOON_RATIO` (1/400), the moon's fade (sun 0° → −6°) and the stars' (−6° → −12°), `NIGHT_GLOW`, `STAR_RADIANCE`, `fade`, `illuminated_fraction(phase)`, `drawn_moon(phase, size)` (the moon drawn when no texture was found) |
| `nishita` | `NishitaLut::bake(turbidity, altitude)` (CPU, `f64`, rows in parallel with rayon); `NishitaCache::get` rebakes only for a new altitude or haze; `lut_coords` is the lookup the shaders mirror |
| `env` | `EnvMap` (size, linear texels, a unique `id` engines re-upload on): `solid`, `gradient(stops)`, `sample(dir)` (the shaders' bilinear lookup), `resized`; `gradient_color(stops, elevation)`. `SkyCache::map_for(sky)` keeps the solid or gradient map until its colours change (task 4). Image skies (task 2): `load_map(path, projection)` / `from_texels` (errors: `SkyMapError`), skyboxes (task 3) `load_skybox(paths)` / `from_faces`, `skybox_uv`, `angular_uv`, `map_rotation(&SkyMap)`, `EnvCdf` (`build`, `sample`, `pdf`; the shader's mirror), `luminance`. `SkyCache::set_image` holds the app's loaded map and builds its table; `SkyModel` then has `env`, `rotation`, `cdf` (Preetham until a map is set) |
| Equirect | `equirect_dir(u, v)` / `equirect_uv(dir)`: world maps, centre column north (−z), `u` growing east, `v` 0 up; `bake_equirect(model, size)` |
| Textures | `SKY_TEXTURE_FORMAT` = `Rgba16Float`; `upload_rgb(gpu, label, size, texels)`; `f16_bits` (round to nearest even, clamped to ±65 504); `sampler` (linear; repeat in `u`, clamp in `v`) |
| Preview background | `background::SkyBackground` (image sky via `PreviewRenderer::set_sky_image`): for non-Preetham skies, a 256 × 128 world equirect map baked from `SkyModel::radiance` when the sky changes (model, sun direction, haze, intensity, seen, sky map id, map rotation, night glow); it shows the night glow but not the moon or the stars; the cloud layer (`PreviewRenderer::set_cloud_map`, task 8) on top: the first box each pixel's ray enters (`cloud_face`, from the camera's eye, so orthographic views place them approximately) in the preview's flat face shading (top 1, bottom 0.5, north/south 0.8, west/east 0.6, × (0.6 + 0.4 sun diffuse)) at alpha 0.8 over the sky, also over the flat Preetham colour (the pass then runs for Preetham too, `eye.w` = 1); the world draws over it, so clouds are always behind; a full-screen triangle (`shaders/sky_background.wgsl`) at depth 0, no depth test or writes, unprojects two points per pixel (works for orthographic cameras), samples the map (repeat round the horizon) and shows `tonemap(L × 2^exposure)` with the scene's curve (M15), like the path tracer. The preview's fog still fades towards the flat sky colour |

### Tonemappers (`tonemap`, M15 task 2)

| Curve (`Tonemapper`) | Formula (x = linear radiance × 2^EV) |
|---|---|
| ACES (default) | Narkowicz's fit: `x(2.51x + 0.03) / (x(2.43x + 0.59) + 0.14)`, clamped (ADR 0008) |
| AgX | Inset matrix, log2 between −12.47 and +4.03 EV, Wrensch's 6th-order sigmoid fit, outset matrix, then `^2.2` so the result is linear like the others |
| Hable | Uncharted 2 curve (A 0.15, B 0.50, C 0.10, D 0.20, E 0.02, F 0.30) of 2x, divided by its value at white W = 11.2 |
| Reinhard | `x / (1 + x)` |
| None | Clamped to 0–1 |

`TONEMAP_WGSL` (`tonemap(x, mode)`, mode = `Tonemapper::code()`) is prepended to the path
tracer's trace and display shaders and the preview's sky background; the CPU mirror
(`aces`, `agx`, `hable`, `reinhard`, `tonemap`, `linear_to_srgb`) is what exports and tests
use. `Look { exposure, tonemapper, groups }` (`Look::of(scene)`, `encode(radiance)`) bundles what
turns radiance into display values; `groups` are the light-group weights (`post.light_groups`,
M15 task 4) for engines with light groups (the path tracer with passes), `mixes()` tells
whether any isn't 1. AgX and Hable were written from their published
formulas (Wrensch's AgX fit, Hable's GDC 2010 talk); no code was copied. Shader packs keep
their own tonemapping.

Radius 8 of the 26.3 test world: 1.38 M quads in 4 114 draws, 85 MiB on the GPU, upload
15 ms, ~2.9 ms per 1280×720 frame (M5 Max, Metal, release).

### Animated textures (M20 task 2)

`aktis_render::textures`: `TextureAnimator::new(array.animations().clone())` starts at
tick 0, the frames the upload already holds. `advance(time, wanted)` returns the animations
whose frame changed since the last tick it saw; `update(gpu, time, albedo, normal,
specular)` writes them with `write_layer` (one `write_texture` per mip level of that
layer). Every engine keeps its own animator with its world and calls it at the start of
`render` with `FrameInput::clock.time`, so only layers whose frame changed are written, with
no shader change and no extra GPU memory.

| Engine | Writes |
|---|---|
| Preview | The albedo array (it has no LabPBR maps) |
| Path tracer | Albedo, and `_n`/`_s` when the world has maps; a change restarts the accumulation (a new clock already does) |
| Shader packs | The atlas tile of each changed layer at every mip level (`Atlas::write_tile`), albedo and the LabPBR atlases; the block atlas used as a custom texture is the same texture |

Stills and Image projects render at time 0: the first frames. Video projects show the
playhead's frame (the viewport and jobs pass the frame's clock).

## Open questions

- Tonemappers have no parameters (AgX is the base look, no Punchy or Golden; Hable's white
  point is fixed) and aren't animatable; the preview's terrain isn't tonemapped, only its sky
  background. (Decided M15.)
- EXR is single-part with prefixed layers rather than one part per pass: the most widely read
  layout (Nuke, Blender, Resolve). Deep data and half floats aren't written. (Default: `f32`
  only.)

- Chunk updates (ADR 0051): coplanar quads from two chunks can tie in another order than a
  fresh mesh gives, and entity quads more than a chunk from their column are clipped by
  `mesh_chunks`. Neither showed in the tests. (Default: accept.)

- Block entities: the hanging-sign text's vertical centre is an approximation, and wall
  banner placement, the piglin's tusk and ear textures and the dragon head's scales haven't
  been compared with the game in a save yet (the test saves have no signs, banners or heads
  near spawn). (Accepted at M16's review and smoke test; smoke-test rows 99–100 cover
  them.)
- Beacon beams stop at y 320 in every dimension (the grid doesn't know its dimension's
  height), where the game draws them on far above; the column above the selection and a
  pyramid outside it are assumed. (Default: accept.)
- The end portal picture is the same in every block, so stars repeat and break at block
  edges; the game's starfield moves with the camera. (Default: accept; a parallax shader in
  each engine if it matters.)
- Every sign side with text adds an image to the texture array (about a quarter of a 128 px
  layer per side); a selection with thousands of signs grows the array accordingly.
  (Default: accept; dedupe identical text if it matters.)

- Entity placement details not compared with the game yet: the framed item's depth (7/16)
  and rotation direction, the item display's extra 180° turn, and the display rotation
  `Ry(−yaw) · Rx(pitch)`. The test saves have no item frames or displays to compare with
  (maintainer, end of M4). (Default: check once such a save exists.)
- Billboarded displays face a fixed direction; facing the render camera would need meshing
  per camera. (Default: fixed.)
- Painting variants from the save's datapacks and inline variants are drawn like registry
  ones since M17 (`PaintingRef`).
- Mobs (M17) approximations: 26.x babies have their own models and textures, but Aktis
  draws the old baby layout with the adult texture; small armor stands are scaled 0.5
  everywhere (the game's small model differs slightly); the pig's front legs sit at z −5
  px (Chunky has −6); the mirroring of the warm cow's side horns isn't checked; no pig
  saddles, chicken tail planes or glow squid light. (Accepted at M17's review and smoke
  test.)
- Special items (M17 task 6) are checked on fixtures only: no test save has framed or held
  chests, banners, heads, shields, tridents or statues. The statue block's facing, the
  shield and trident placement in hands, and the item poses the game uses while an item is
  in use (shield blocking, trident throwing) aren't compared with the game; Aktis never
  draws the in-use poses. (Accepted at M17's review and smoke test; smoke-test rows
  108–109 cover them.)
- Prop equipment has no armour trims, enchantment glint or other item components, and
  only players and armor stands wear it; mob props have no body or leg pose. (Decided at
  M20.)
- Framed maps, text displays and item components are checked on fixtures only (neither test
  save has them): the map's 1/128 lift and turn direction, the text display's 1 px shift and
  its back face haven't been compared with the game. Map markers and the frame's map
  decorations aren't drawn. Billboarded text displays face a fixed direction like other
  displays. (Accepted at M16's review and smoke test; smoke-test row 103 covers them.)
- Every text display adds its own picture (tiles of up to 124 texels); thousands of long
  texts grow the texture array accordingly. (Default: accept, like sign text.)

- Hidden caves: a cave that a chunk set's gap or an uncovered side opens still counts as
  seen, and a cave seen only through glass from a sealed room is kept too (glass is
  open). The mask isn't redone when the camera moves into a sealed cave after the load;
  Apply rebuilds it. (Default: accept.)
- Preview water: flow textures animate with the clock since M20 task 2; waves only shade (no
  reflections or refraction); the plane's "outside only" clip uses the detail sections'
  bounding box and the far chunk mask, while the path tracer uses its grid box and far chunk
  table, so the two can differ by part of a section at the edge. (Decided M13.)
- The biome blend is per block, not per vertex as the game does (a vertex there averages
  the blocks around its corner), so a gradient steps once per block. (Default: accept.)
- The preview's fog fades towards the flat sky colour, also with the new skies, so fogged
  terrain doesn't blend into a Nishita horizon. (Default: accept; fade to the background's
  horizon colour later.)
- Translucent quads are sorted by centre per section, and only within 64 blocks: quads
  that intersect, or big faces whose centres mislead, can still blend in the wrong order;
  the far terrain's water isn't sorted. (Decided M14.)
- Output colour pipeline: decided for M2 (linear `f32` accumulation, exposure + tonemapper,
  sRGB; see [path-tracer.md](path-tracer.md)); M15 added the curve choice, 16-bit PNG, JPEG
  and EXR (ADR 0030).
