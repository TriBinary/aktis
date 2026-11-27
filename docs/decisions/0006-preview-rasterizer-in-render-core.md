# 0006: Preview rasterizer and compact meshes live in aktis-render

- **Status:** Accepted
- **Date:** 2026-11-27

## Context

M1 needs a fast rasterized fly-through preview. It isn't the path tracer or the shader-pack
engine, but the shader-pack engine (M5) will need the same meshed world (its `gbuffers_*`
programs draw terrain geometry), and the path tracer will want a fast preview while
navigating. A first measurement showed that meshes are large: a radius-8 area of a real 26.3
world is 2.16 M quads, 264 MiB of 32-byte vertices plus 52 MiB of indices, mostly cave walls.

## Decision

1. CPU meshing (`aktis_render::mesh`) and the preview engine (`aktis_render::preview`,
   `PreviewRenderer`, a third `RenderEngine`) live in `aktis-render`, which therefore depends on
   `aktis-assets` directly (baked models, texture array).
2. Meshes use a **16-byte vertex** (section-local fixed-point position, u16 layer, unorm16 UV,
   tint + packed direction/shade/light byte) and **no index data**: every quad is four
   consecutive vertices, drawn with one shared quad index buffer and `base_vertex`. Each section
   is one draw whose single instance carries the section's offset from the mesh origin.
3. `RenderEngine` gains `output() -> Option<EngineOutput>` (texture view, size, generation);
   engines recreate their output at `FrameInput::resolution`.

## Consequences

- Radius 8 is 132 MiB on the GPU (half), with ~3 400 draw calls; 1280×720 renders in ~3 ms on
  an M5 Max.
- The shader-pack engine can reuse the mesh format and section draws.
- Draws rely on `base_vertex` and instance offsets in direct draws, available on Metal, DX12
  and Vulkan (not WebGL, which Aktis doesn't target).
- Lighting information is limited to six face directions (shading normals are axis-aligned
  anyway); smooth lighting/AO would need extra vertex bits or a new format.
- Per-section draw calls may become a bottleneck for very large selections (M8): merge sections
  or use indirect draws then.

## Alternatives considered

- Preview in `aktis-app`: the app can't hold wgpu pipelines by our crate rules, and the
  shader-pack engine couldn't reuse it.
- A separate `aktis-preview` crate: more crates for little gain; the mesh format is shared GPU
  data, which is what `aktis-render` is for.
- 32-byte float vertices with `u32` indices: simpler, but twice the memory plus index data.
- One vertex buffer per section: no `base_vertex` needed, but ~10 000 buffers for a radius-8
  area.
