# 0051: Engine geometry is kept chunk by chunk, so a chunk can be swapped in every engine

- **Status:** Accepted
- **Date:** 2026-12-08

## Context

Before M22 a live reload (M10 task 7) re-read only the chunks the game saved, then rebuilt
the whole detail area: re-meshed every section and uploaded every engine's geometry again
(seconds at radius 32, the viewport stalls and accumulation restarts from nothing). M22
also plans re-centring that keeps the overlap (task 1) and chunk streaming (task 2), which
need the same thing: replace a few chunks' geometry in place.

Each engine laid its geometry out as one stream with no way to find a chunk's part:

- the preview packed sections into 128 MiB vertex buffers in mesh order;
- the path tracer built one quad array and a quad grid over the whole box;
- the shader-pack upload streamed pack vertices into batches.

ADR 0020 also dropped the CPU `WorldMesh` after the uploads, so a change had to mesh from
the blocks again.

Agreed with the maintainer on 2026-12-08 (M22 decisions 3 and 17, task 5 answers, all
defaults).

## Decision

1. **The unit is the chunk column.** `WorldMesh` sections are sorted by `(z, x, y)`
   (`section_order`), so each column is one run (`WorldMesh::chunk`). A changed chunk is
   re-meshed with the ring of 8 chunks round it (faces and entity quads reach the next
   chunk): `mesh_chunks` meshes them, `replace_chunks` swaps them in.
2. **The CPU keeps the mesh, whatever the engine** (amends ADR 0020 decision 1). Path-tracer
   quads and pack vertices are derived from it per chunk; switching engines no longer
   re-meshes.
3. **Every engine keeps a range per chunk in pooled buffers.** A first-fit allocator with
   coalescing (`aktis_render::pool::RangeAlloc`) hands out ranges:
   - **Preview:** pages per pass, sized to the world plus 1/16 room. A chunk that fits in no
     page gets a new page. Translucent index ranges sit parallel to the vertices. Draws are
     rebuilt in mesh order, so blending matches a fresh upload.
   - **Path tracer:** a chunk-aligned grid with a ring of chunks round the selection
     (`GridLayout`). Each chunk owns its 2 × 2 × H/8 bricks, which list quads of the chunk
     and its 8 neighbours. Quads, brick data and lists live in one slot pool each, grown
     by copy within `max_storage_buffer_binding_size`. The coarse table and the light set
     are rebuilt whole, and accumulation restarts.
   - **Shader packs:** pages filled by the streamed upload, never splitting a chunk. One
     ordered draw list across pages in mesh order. Entity groups are kept per chunk and
     uploaded again after a change.
4. **A full rebuild when a patch isn't safe:**
   - more than 25 % of the loaded chunks change;
   - a chunk brings a new block state or biome (the assets index by id);
   - block entities in a changed chunk changed (their textures are baked at load);
   - engine geometry is being built;
   - a pool can't grow.
5. **Equal to a fresh load.** Preview and shader packs: pixel for pixel. Path tracer: bit
   for bit without glowing blocks, within noise with them (the light set's order changes).

## Consequences

- A saved chunk updates in milliseconds on the main thread (after the worker meshes it),
  without a load or a stall. Accumulation still restarts.
- The CPU holds the mesh all the time (~70 B per quad). The budget's per-chunk costs were
  re-measured (`far-terrain.md` → "Memory budget measurements").
- Engine switches skip meshing: the path tracer builds its grid from the kept mesh, and a
  shader pack streams the kept mesh.
- Pools keep some slack (1/16 in the preview, a quarter of the growth in the path tracer).
  The path tracer's grid covers a chunk ring past the selection.
- Coplanar quads from two chunks can tie in another order than a fresh mesh would give.
  None were seen in the tests. Entity quads that spill more than one chunk are clipped.
- The same pools carry re-centring that keeps the overlap and chunk streaming (M22 tasks 1
  and 2): they only swap other chunks in and out. Task 1 (2026-12-08) added what a moved
  area needs on top: the mesh origin stays put (a rebuild past 4 096 blocks), the path
  tracer's box moves with the selection (kept columns keep their slots), and the engines
  keep their geometry only while the new assets' texture array has the same layers; else
  the world is rebuilt from the moved blocks.

## Amendment (M22 task 2, 2026-12-08): chunk streaming

1. **The area streams.** The detail square keeps radius D and slides to the camera's chunk
   once the camera is more than one chunk from its centre, one slide at a time. Far terrain
   moves with every slide and its engine geometry is rebuilt whole (patching it by chunk
   is a follow-up).
2. **Texture arrays grow in place.** New textures are appended as new layers, so old layer
   numbers stay valid, and each engine uploads only the new array and keeps its geometry
   (shader packs keep their atlas grid while the new layers fit its spare tiles, else
   rebuild their world geometry). A full rebuild happens only when the layers would get
   bigger, LabPBR maps appear, or the array passes the GPU's layer limit. This replaces
   the "same layers" rule above. Layers no longer used stay until the next full load.
3. **Render jobs may follow the camera** (`[output] follow_camera`): each frame's area is
   centred on that frame's camera chunk with no slack, and the world moves before the
   frame, so a frame depends only on its own camera. Without it, jobs keep their fixed
   area as before.

## Alternatives considered

- **Section (16³) units:** finer, but a face change crosses into 26 neighbours. Region and
  entity data are per column anyway, and the bookkeeping grows 24×.
- **Rebuild only the engine in use:** still re-meshes and re-uploads the whole area.
- **Rebuild the path tracer's grid whole and patch only quads:** the grid build is the
  slow part at large radii.
- **Free the CPU mesh and re-mesh changed chunks from the blocks alone:** works for blocks,
  but the path tracer and shader packs then need their own per-chunk copies. The mesh is
  the smaller one to keep.
