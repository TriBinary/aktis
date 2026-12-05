# 0040: Structure files load into the same block grid as a save, at a fixed origin, lit on load

- **Status:** Accepted
- **Date:** 2026-12-05

## Context

M18 task 4 opens builds that aren't in a world: vanilla structure files (`.nbt`), Sponge
schematics (`.schem`) and Litematica schematics (`.litematic`). Answers 3, 11 and 12 of M18
(maintainer, 2026-12-05) and the task-4 follow-up answers (defaults, same day) fixed the
behaviour. Every engine, the mesh builder and the project file assume a save; this records
how a structure fits in.

## Decision

- **Reader:** `aktis_world::structure` reads the three formats (gzip or plain NBT, the
  extension first, then the contents) into a `BlockGrid`, like a save's selection.
  Vanilla: `size`, `palette` or the first of `palettes`, `blocks` with their `nbt`,
  `entities`. Sponge: versions 1–3 (v3 nests under `Schematic` and `Blocks`), varint
  `BlockData`. Litematica: every region at its `Position` (negative sizes allowed), tightly
  packed `BlockStates`. Block names are used as saved; renames are task 7's.
- **Placement:** the structure's lowest corner goes to `ORIGIN` = (0, 64, 0), whatever
  offset the file saves. A grass floor (`grass_block`, `snowy=false`) lies at y 63 under the
  footprint, `FLOOR_MARGIN` = 32 blocks wider on each side, unless turned off. The grid's
  selection is the structure's box plus the floor.
- **Block entities and entities:** the save readers parse them after they are moved into
  place: block entities get `x`, `y`, `z`; entities' `Pos` and block positions move by the
  difference between where they were saved and where they go. Positions some writers leave
  in the old world's coordinates are tidied: a block position more than 2 blocks from `Pos`
  becomes the block at `Pos`, a passenger more than 4 blocks from its vehicle is put on it.
- **Light:** structures carry none, so it is worked out on load and stored as saved light:
  sky 15 down each column to the first solid block, block light spread from blocks with a
  light level (1 less per step through non-solid blocks). "Solid" is guessed from the block
  name, since the world crate has no models. The light-level table moved from
  `aktis-render` to `aktis-world` for this (`aktis_world::light_level`, re-exported as
  `aktis_render::mesh::light_level`).
- **Biomes:** none are stored; every engine treats the blocks as plains.
- **App:** `LoadRequest::structure` (`Some(StructureOptions)`) marks `world` as a structure
  file. The loader builds no far terrain and never shrinks to the memory budget (over it, it
  warns). The project file stores `[world] structure` (the save stays in the file) and
  `floor` (written only when off); the format number is unchanged. Re-centring and the chunk
  map are off; live reload reloads the whole file when its modification time changes.

## Consequences

- Every engine draws structures with no change: they are a grid like any other.
- Sea level, clouds and fog heights act as in a normal world, since the structure stands at
  y 64.
- Light in shader packs is close to the game's but not equal: sky light doesn't spread
  sideways or dim through leaves and water, and the solid guess misses some blocks.
- Old structures (before 1.13 names) show unknown blocks until task 7's rename table.

## Alternatives considered

- **Placing the structure at its saved offset:** Sponge offsets and Litematica origins are
  often far from 0 or below the world; a fixed origin is simpler and predictable.
- **No light (full sky light everywhere):** simpler, but interiors are bright and torches
  don't glow in shader packs.
- **Light from the meshing assets (real occlusion):** the grid is built before the assets
  are loaded and is reused across asset reloads; lighting it from models would tie the
  blocks to a resource pack.
- **A separate structure type beside `BlockGrid`:** every engine and the mesher would need
  a second path.
