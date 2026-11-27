# Render core (`aktis-render`)

## Purpose

Shared GPU layer: the wgpu device/queue, the `RenderEngine` trait, uploading world data, and
reading images back.

## Status

**In progress.** Implemented: `GpuContext`, `FrameInput`, `RenderError`, the `RenderEngine`
trait and CPU meshing (`mesh` module). GPU upload and readback are `Planned`.

## Design

- **One device.** The app gets the wgpu device from eframe's render state and wraps it in
  `GpuContext`, so engines render into textures the egui viewport can show without copies.
- **`RenderEngine` trait:** `name()` and `render(gpu, input)`. Progressive engines do one
  sample pass per call. The trait will gain resize/reset/output-texture methods in M1–M2;
  keep both engines in sync when it changes.
- **World upload (planned):** two representations built from the same world + assets:
  - voxel grid (chunk → 16³ brick) + material table + texture arrays → path tracer
  - meshed geometry (per-section vertex buffers) → preview and shader-pack engine
    (**CPU meshing: Working**, see below; GPU upload `Planned`)
- **Readback (planned):** copy the output texture into a buffer, map it, encode PNG
  (16-bit/EXR later).

### CPU meshing (`mesh`)

```text
MeshAssets::build(stack, grid.states())   blockstates → baked models (every weighted choice),
                                          texture array, per-state face coverage and tint
mesh_world(&grid, &assets) → WorldMesh    sections in parallel (rayon) → SectionMesh
```

- **Output:** `WorldMesh { origin, sections: Vec<SectionMesh>, stats }`. Each `SectionMesh`
  has `opaque`, `cutout` and `translucent` `MeshData` (vertices + `u32` triangle indices, two
  CCW triangles per quad). Vertex positions are relative to `origin` (the selection's min
  corner) to keep `f32` precise far from 0,0.
- **`Vertex` (32 bytes, `Pod`):** `position: [f32; 3]`, `uv: [f32; 2]`, `layer: u32` (texture
  array layer), `normal: [i8; 4]` (shading normal ×127; `w` = 1 shaded / 0 unshaded),
  `color: [u8; 4]` (tint rgb; `a` = emitted light ×17).
- **Passes:** from the texture's `AlphaKind`; `force_translucent` textures are translucent.
- **Culling:** a face with a `cullface` is skipped if the neighbour has a full (covers the
  whole 1×1 side) opaque face towards it, or if the neighbour is the same block state and both
  faces are full (glass next to glass; this also hides faces between identical leaves, like
  the game's "fast" leaves). With weighted models a side counts only if every choice covers
  it. Blocks outside the selection are air, so the selection's sides are drawn.
- **Tints (M1):** fixed plains colours, no biomes: grass `#91BD59`, foliage `#77AB2F`, water
  `#3F76E4`, plus birch/spruce leaves, lily pad, redstone wire (by power) and stems (by age).
  Unknown tinted blocks: `*_leaves` → foliage, anything else → grass.
- **Air** never gets geometry. Blocks without a blockstate file are invisible, hide nothing,
  and are listed in `MeshAssets::unknown_blocks()`.

26.3 test world around spawn (release build, Apple Silicon):

| Radius | Chunks | Load | Assets | Mesh | Quads (opaque / cutout) | Vertex data |
|---|---|---|---|---|---|---|
| 4 | 81 | 13 ms | 13 ms | 12 ms | 570 k / 102 k | 82 MiB |
| 8 | 289 | 38 ms | 10 ms | 37 ms | 1.88 M / 284 k | 264 MiB |

At radius 8, 88 % of the quads are below y = 64 (cave walls): 990 k below 0, 908 k in 0..64,
266 k above 64.

## Open questions

- Vertex memory: radius 8 is 264 MiB, mostly cave surfaces no one sees from above. Options:
  default the selection's bottom to a higher Y, a compact vertex format (~16 bytes, positions
  relative to the section), or cave culling. (Default: decide before Task 8.)
- Translucent quads are not sorted; overlapping stained glass/water may blend in the wrong
  order. (Default: accept for M1.)

- Texture array size: 26.3 needs ~1 250 layers but wgpu's default limit is 256. The device
  (created by eframe) must request the adapter's `max_texture_array_layers` (2 048 on Metal and
  DX12). (Default: set it in the app's wgpu setup in Task 8/9; error if still too small.)
- Output colour pipeline: linear HDR internally with tonemapping at the end? (Default: yes;
  `Rgba16Float` accumulation, ACES/AgX tonemap options.)
