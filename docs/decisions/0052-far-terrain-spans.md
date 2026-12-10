# 0052: Far columns in rings L0–L2 keep up to three seen air gaps, drawn as spans by every engine

- **Status:** Accepted
- **Date:** 2026-12-10

## Context

ADR 0019 made far terrain a heightfield: one box per column from the bottom of the world up
to its surface. Overhangs, arches, cave mouths in cliffs and the air under tree canopies
fill in solid far away, so a coast with a sea arch or a forest seen from below looks like a
wall. M22 task 4 asks for overhangs in far terrain without giving up what ADR 0019 bought:
cheap reads, a few bytes per column, and the same data drawn by the preview, the path tracer
and shader packs (whose `dh_terrain` programs take any untextured, per-vertex-coloured
geometry).

Agreed with the maintainer on 2026-12-10 (M22 decision 10 and the task's questions, all
defaults), with one change after measuring (see Decision 3). Details are in
[far-terrain.md → Spans](../subsystems/far-terrain.md#spans-m22-task-4-working-adr-0052).

## Decision

1. **Gaps beside the column.** A far column keeps its `Column` (the top span, from the
   heightmaps as before) plus up to three `Gap`s under its ground in a per-chunk side list
   (10 bytes each: column, highest and lowest open block, the blocks over and under the
   gap). Gaps cut the column into up to four solid spans; the lowest reaches the bottom.
   Columns without gaps cost nothing extra.
2. **Rings L0–L2 only, from a section scan.** Chunks at levels 0–2 have their sections
   decoded; L3 and L4 stay a heightfield. A gap passes through air and blocks that don't
   stop motion (a name list); fluids and leaves are solid. Coarser cells are open where all
   their columns are; gaps lower than a column is wide are filled. The first three gaps from
   the top are kept.
3. **Only gaps open air reaches (amended after measuring).** A flood fill within the chunk,
   from every open cell beside a column whose ground lies lower, keeps the gaps it reaches;
   enclosed caves are dropped. Keeping every gap (the first answer) made 4.4× the far quads
   on `Test` (5.1 per column instead of 1.15) with no visible difference from the surface;
   the reached gaps make 1.5–1.9 quads per column.
4. **One shape, three drawings.** `aktis_render::lod::spans` turns a column and its gaps into
   boxes. The preview meshes each span (tops, undersides, walls where the neighbours' spans
   leave a side open); shader packs get those quads as Distant Horizons vertices; the path
   tracer stores a gap word per column and three-word gap records, and tests each span in
   the cell its walk visits. The max-top pyramid stays the walk's bound.

## Consequences

- Far overhangs, arches, canopies and cliff caves show in every engine, and moves, live
  reload and the detail area's blocks (shader packs' far terrain under it) give the same
  gaps.
- Reading far terrain takes about twice as long (every L0–L2 section is decoded: 0.25–0.28 s
  instead of 0.13 s on `Test`), and the budget's bytes per far column rise (Preview 120 →
  200 B, Path Tracer 160 → 260 B, Shader Pack 460 → 770 B), so the detail radius shrinks a
  little sooner.
- An overhang whose only opening lies in the next chunk is drawn solid; flooding across
  chunk edges would need the neighbours' grounds after the parallel read (a follow-up if it
  shows). Moving the area coarsens kept gaps, so a coarse gap under a fourth span may differ
  from a fresh read.
- New non-blocking blocks have to be added to the name list, or they count as solid.

## Alternatives considered

- **Every gap, as first agreed.** 4.4× the far quads and ~3.4× the CPU mesh on `Test` for
  faces no one sees; rejected after measuring (maintainer, 2026-12-10).
- **Seeding the fill at chunk edges too.** Keeps 99 % of the gaps (caves touch edges), so it
  costs nearly as much as every gap.
- **A sparse 3D occupancy (voxel bricks) far away.** Exact, but far more memory and a new
  structure in each engine; the spans keep the column layout every engine already walks.
- **Gaps in L3 and L4 too.** A gap must be at least 8–16 blocks tall there to survive the
  width rule, and those rings are small on screen.
