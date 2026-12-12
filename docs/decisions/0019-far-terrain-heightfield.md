# 0019: Far terrain is a column heightfield in LOD rings, read from chunk heightmaps and drawn by every engine

- **Status:** Accepted (decision 1 amended by [0052](0052-far-terrain-spans.md): far columns in rings L0–L2 keep air gaps)
- **Date:** 2026-11-30

## Context

M8 must show terrain far beyond what fits in memory block by block. Before M8 a loaded
chunk costs about 2 MB (14 GB footprint for 6 820 chunks at radius 64 on the `Test` save),
so the detail area can't simply grow. Whatever represents the far terrain must:

- be cheap to read (a far radius of 512 chunks touches up to a million chunks),
- be small (megabytes, not gigabytes),
- work in all three engines (preview raster, path tracer, shader packs),
- fit what shader packs already expect. BSL and Complementary ship `dh_terrain`/`dh_water`
  programs for Distant Horizons (Iris): untextured, per-vertex-coloured far terrain with its
  own projection uniforms.

Agreed with the maintainer on 2026-11-30 (M8 plan, all defaults). Details are in
[far-terrain.md](../subsystems/far-terrain.md).

## Decision

1. **Heightfield of columns.** Far terrain is one column per `2ⁿ × 2ⁿ` blocks: top height and
   block (`MOTION_BLOCKING`), plus the ground under water (`OCEAN_FLOOR`), 8 bytes per
   column. There are no overhangs or caves, and the column's colour stands in for its texture.
2. **LOD rings around a static centre.** The far area is a square around the detail area's
   centre. Levels L0–L4 (1–16 blocks per column) cover rings that double in width. Far terrain
   is never drawn inside the detail area. The far area moves only when the detail area is
   re-centred (no chunk-by-chunk streaming).
3. **Read from the saved heightmaps.** Columns come from the chunk's `Heightmaps` plus a
   decode of only the sections holding the top and floor blocks. Chunks without heightmaps
   fall back to a full decode.
4. **One data source, three drawings.** The preview meshes columns as boxes in its own vertex
   format. The path tracer walks the heightfield (min/max mips) after leaving its quad grid.
   Shader packs get it through `dh_terrain`/`dh_water` with Distant Horizons' uniforms when
   they have them, else through `gbuffers_terrain`.

## Consequences

- Far terrain costs about 10 MB at the default far radius (64 chunks), and ~27 MB at 512.
  Reading is dominated by NBT parsing of mostly unused chunk data, so parallel region
  reading (task 2b) matters. A disk cache comes only if measurements demand it.
- Far terrain looks blocky in the same way the game does (columns, not smoothed meshes).
  Overhangs, arches, floating islands and cave mouths vanish beyond the detail area.
- Packs with Distant Horizons support can blend the two areas with their own fog and
  shading. Aktis must then provide the `dh*` uniforms and `dhMaterialId`, and define
  `DISTANT_HORIZONS` only when it really draws far terrain.
- The path tracer gets a second traversal (heightfield after quad grid), and shadow rays
  must cross both.
- `aktis-world` gains a reader for heightmaps that stays separate from the full chunk
  decode, with its own tests on handmade NBT.

## Alternatives considered

- **Downsampled voxels** (several vertical segments per column, as Distant Horizons does):
  keeps overhangs and cliffs under ledges, but every chunk must be fully decoded and the data
  is several times larger. Hard to justify for terrain that covers a few pixels; it can
  extend the column format later.
- **Simplified meshes of real chunks** (mesh decimation): needs the full blocks first, which
  is exactly the memory problem.
- **A panorama or skybox** baked from far terrain: cheap, but wrong as soon as the camera
  moves (animations), and useless for the path tracer's light and shadows.
- **Chunk-by-chunk streaming of full detail:** keeps memory bounded only near the camera, so
  nothing is visible past it. It also needs incremental updates in every engine (the path
  tracer's grid, shader-pack buffers). Re-centring the detail area (M8 task 9) covers flying
  around for far less work.
