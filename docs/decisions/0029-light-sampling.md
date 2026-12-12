# 0029: Lights are sampled per light block from a uniform grid; light and sun sampling modes are engine settings

- **Status:** Accepted (M14 tasks 4–7)
- **Date:** 2026-12-04
- **Extends:** [ADR 0012](0012-emissive-light-sampling.md)

## Context

ADR 0012 samples one glowing quad per shading point, picked by power from one global list.
In worlds with many lights, most picks go to lights far away and noise stays high; Chunky
(GPL-3.0, `EmitterSamplingStrategy`, `SunSamplingStrategy`, its emitter grid) offers modes
and a grid. M14 also adds emission overrides and LabPBR-only emitters (light level 0), and
wants caustics through water and glass as an option. Constraints: estimates must stay
unbiased (MIS with bounces needs the same pick probability on both sides); no more storage
buffers are free.

## Decision

1. **Light blocks:** glowing quads are grouped by block. A block's power is the sum of its
   quads' area × emission; a quad is picked within its block by its share.
2. **Grid:** a uniform grid over the detail area (cell 8 blocks, 2–32, Render › Light cell).
   Each cell lists the light blocks within one cell around it (Chebyshev), weighted by
   power ÷ max(d², (cell/2)²) from the cell centre, with an alias table. A pick takes the
   cell's list with probability 0.9, else a global alias table by power (0.1), so every
   light keeps a non-zero probability. `block_pmf` (the combined probability) is computed
   the same way on the CPU (tests) and in WGSL (MIS on bounce hits). Cells and entries are
   capped (2²² cells, 2²⁴ entries); past that the grid is dropped (global list only).
3. **One buffer:** blocks, quads, cells and cell entries share the light storage buffer
   (binding 13, `array<vec4<u32>>`), with offsets in the frame uniform.
4. **Light modes** (Render › Lights): None (bounces only), One (default: one quad of one
   block), Block (every quad of one block), All (every glowing quad). **Block light
   strength** (Light tab, keyed) scales all block emission; 0 turns light sampling off.
5. **Sun modes** (Render › Sun), for the sun and the moon: Fast (as before), Importance
   (MIS between sun samples and bounces that hit the disk, also without PBR), High (water
   and refractive glass block sun shadow rays, and refracted paths that reach the disk
   count it: caustics).
6. **Emitters:** a quad glows with its emission override if set, else the brighter of its
   light level ÷ 15 and, with PBR, its texture layer's mean `_s` emission (scanned at
   upload). The light set is rebuilt when materials, PBR or the cell size change.

## Consequences

- Fewer samples wasted on far lights: a third of the noise on a 64-lamp test floor at
  equal samples, with the same mean.
- Grid memory grows with lights × cells in reach; large cells cost more per pick table.
- Lights outside the detail area (far terrain) are not sampled.
- High sun mode converges slowly on caustics (no photon pass).

## Alternatives considered

- **A light BVH:** better for very uneven scenes but more code and GPU traversal; the
  uniform grid matches the decision and Chunky's behaviour.
- **Grid only (no global share):** biased where a cell misses a light that still reaches.
- **Per-quad lists instead of light blocks:** more entries per cell, no Block mode.
