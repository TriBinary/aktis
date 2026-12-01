# 0007: The path tracer traces the mesher's quads in a brick grid

- **Status:** Accepted
- **Date:** 2026-11-27

## Context

The path tracer (M2) needs ray–world intersection for Minecraft blocks: full cubes, but also
slabs, stairs, plants on diagonal planes, rotated elements, fluids with level-dependent
heights and grass blocks with a coplanar overlay face. The preview (ADR 0006) already turns
the world into quads with every one of these rules applied: blockstate and weighted model
choice, culling against neighbours, tints, fluid boxes and passes. The first check of the path
tracer's correctness is that its geometry matches the preview's.

## Decision

1. The path tracer's geometry is the **preview's `WorldMesh`**: every quad of every pass.
   `aktis_pt::accel::QuadGrid::build` converts each quad to a 56-byte parallelogram (corner +
   two edges, UV origin + two UV edges, layer, tint/flag byte) relative to the mesh origin.
2. Quads are sorted into a **two-level grid**: a coarse array with one `u32` per 8³-cell
   brick (offset or empty), and per filled brick a 512-bit occupancy mask, compacted cell start
   offsets and quad-index lists. A quad is listed in every cell its bounding box touches
   (half-open, except along a flat axis, so faces on block borders are in both cells).
3. Traversal is a **two-level Amanatides–Woo DDA** (bricks, then cells), testing the quads of
   each occupied cell and stopping once the nearest accepted hit lies within the current cell.
4. **Ties** (hits within `max(1e-4, 2e-6·t)` blocks) go to the higher quad index. Quads are
   numbered in the preview's draw order (opaque, cutout, translucent; sections in mesh order),
   which reproduces the preview's `GreaterEqual` depth test for coplanar faces.
5. The CPU traversal (`QuadGrid::trace`) is the reference; the WGSL traversal mirrors it.

## Consequences

- Geometry matches the preview by construction; new block rules (biome tints, block
  entities) are written once, in the mesher.
- No per-state model tables, weighted-variant hashing or culling logic in WGSL.
- Memory is per quad, not per block state: a radius-8 area (~1.4 M quads) needs ~77 MiB of
  quads plus the grid, on top of the preview's meshes. Instancing by block state would be
  smaller; revisit for big worlds (M8).
- Faces the mesher culls are gone for the path tracer too. That is correct for closed solid
  regions; any culling rule that is wrong becomes visible in both engines.
- Rays exactly along a free edge (no neighbouring face) may miss it because of the half-open
  cell ranges; neighbouring faces cover shared edges.
- Changing the world means rebuilding the grid (fast, parallel; see path-tracer.md).

## Alternatives considered

- **Voxel grid of block-state ids + per-state model instancing:** less memory and the classic
  voxel-path-tracer design (the original plan), but it re-implements culling, tints, fluids
  and position-seeded weighted variants in WGSL, and geometry could drift from the preview.
- **BVH over quads:** general and handles any geometry, but deeper traversal stacks and
  slower builds than a grid for block-aligned scenes; no benefit from Minecraft's structure.
- **Dense cell array (no bricks):** simplest lookup, but one `u32` per block for a radius-8
  area of 384 rows is over 100 MiB, mostly air.
- **Hardware ray queries:** not portable across Metal/DX12 in wgpu (ADR 0001).

## Addendum (2026-11-28, M4): triangles for faces that aren't parallelograms

M4 gives fluids sloped surfaces: a water block's four top corners can sit at different
heights, so its top (and the trapezoid sides) are not parallelograms. The preview draws every
mesh quad as triangles 0-1-2 and 0-2-3, which handles them; a parallelogram can't. Such quads
(corners or UVs more than two fixed-point steps off a parallelogram) are now stored as two
**triangles** split exactly like the preview's: corners 0-1-2 (origin corner 1) and 0-2-3
(origin corner 3), flagged with `TRIANGLE_BIT` (bit 18 of `layer`) and accepted only where
α + β ≤ 1. Everything else stays a parallelogram. Geometry still matches the preview by
construction (maintainer, 2026-11-28; alternatives were flat tops at the average height, or
slopes in the preview only).

