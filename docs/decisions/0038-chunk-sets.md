# 0038: Free-shape selections are a chunk set stored as row runs

- **Status:** Accepted
- **Date:** 2026-12-05

## Context

Until M18 a load was always a square of chunks around a centre (`[world] center` and
`radius`). M18 task 2 lets the user paint any set of chunks on the chunk map. The set has to
be saved in project files and given to the loader, the far terrain, the memory estimate,
live reload and the entity readers, which all assumed a square. Answers 6 and 7 of M18
(maintainer, 2026-12-05) fixed the behaviour; this records how it is built.

## Decision

- **Type:** `aktis_world::ChunkSet`, an ordered set of chunk `(x, z)` (kept row by row).
  `Selection` stays a box: a set is loaded through its bounding box
  (`ChunkSet::selection`) with `World::load_only`, which reads only the set's chunks. Other
  chunks in the box stay air and take no memory, since the grid stores sections sparsely.
- **Project file:** `[world] chunks = [[z, x0, x1], …]`, a row run for each `x0..=x1` of row
  `z`, written one run per line. When present it overrides `center` and `radius`, which stay
  in the file. An empty list means no set. The format number is unchanged (2): older Aktis
  ignores the key and loads the square.
- **Far terrain:** a square of `far_radius` around the set's bounding-box centre chunk with
  no detail radius (`detail_radius = −1`), leaving out the set's chunks
  (`World::load_far_around`). The far terrain records the set, so
  `FarTerrain::in_detail` (used where far water meets the detail area) counts the set's
  chunks. `FarArea` is unchanged.
- **Memory:** a set is never shrunk. The estimate is its saved chunks (region headers,
  `World::saved_chunks`) times the per-chunk cost, plus the far square less the set's
  chunks (`Budget::far_around`). Over the budget it only warns ("Needs ≈ …, over the …
  memory budget.").
- **Elsewhere:** re-centring is off for a set. Entities, players and live reload keep only
  the set's chunks. The load's "radius" (render distance, the Loaded box) is the set's reach
  from its centre to the bounding box's farthest edge (`loader::set_radius`).

## Consequences

- Painted shapes stay short in project files: a filled square is one run per row.
- Code that takes a `Selection` keeps working unchanged. Only the loader, far terrain,
  estimate, live reload and entity filter needed to know about sets.
- Far terrain next to a set wider than about 32 chunks is one level coarser than next to a
  detail square of the same size, because levels count from the centre, not the set's edge.
- The far estimate also subtracts set chunks the save doesn't have, so it may come out a
  little low.

## Alternatives considered

- **A list of chunk pairs `[[x, z], …]`:** simpler, but a painted area of a few thousand
  chunks becomes thousands of lines.
- **A set inside `Selection`:** `Selection` is `Copy` and used by every crate. Giving it a
  heap set would have changed dozens of call sites for something only loading needs.
- **A set field in `FarArea`:** it would no longer be `Copy`, and about 25 places build it.
  Keeping the set in `FarTerrain` was enough.
- **Shrinking a set to fit the budget:** a hand-picked shape has no obvious smaller version.
  Warning is clearer.
