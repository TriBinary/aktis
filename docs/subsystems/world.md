# World (`aktis-world`)

## Purpose

Read Java Edition save folders and give the renderers the blocks, biomes and block entities
inside a selection.

## Status

**Working** for M1 (26.3 saves, blocks only). Implemented: `World::open` (reads `level.dat`),
dimension folders, region reading, section palette decoding into a `BlockGrid` with interned
block states, and `Selection` helpers. Biomes and block entities are `Planned`.

## Design

| Piece | Status | Notes |
|---|---|---|
| Save discovery | Working | Done in `aktis-assets` (`GameInstance::saves()`). |
| `level.dat` | Working | Gzip NBT → `LevelInfo { name, data_version, version_name, spawn, spawn_dimension }`. |
| Dimensions | Working | 26.x `dimensions/minecraft/{overworld,the_nether,the_end}/region/` first, then the older `region/`, `DIM-1/region/`, `DIM1/region/`. |
| Region reading | Working | `fastanvil::Region` (zlib, gzip, uncompressed, LZ4). Each region file opened once per load. |
| Section palettes | Working | See "File format" below. |
| Block grid | Working | See "Block grid" below. |
| Biomes | Planned | Needed for grass/foliage/water tint (M1 uses a fixed plains tint). |
| Block entities | Planned | Signs, chests, banners, heads… for special rendering. |
| Selection | Working | Inclusive block box; `Selection::around(center, radius_chunks, min_y, max_y)` for whole chunks; the app will let users drag it on a map later. |
| Version range | Working (26.3) | 1.18+ section layout; palette forms of 26.x and earlier both decode. Older chunk formats `Planned`. |

### Loading

`World::load(dim, &selection, progress)` returns `(BlockGrid, LoadStats)`.

- Only chunks with `Status` = `minecraft:full` are loaded (what the game shows); others count
  as `not_full`. Missing chunks count as `missing`; unreadable chunks are logged and count as
  `failed`. None of these stop the load; only a full block-state table does
  (`TooManyStates`).
- `progress(done, total)` is called after every chunk, for the app's progress bar.
- Single-threaded for now: a 9×9-chunk area of the 26.3 test world loads in ~21 ms
  (release), so `rayon` isn't needed yet.

### File format (26.3, data version 5023)

| Data | Shape |
|---|---|
| `level.dat` | Gzip NBT. `Data.LevelName`, `Data.DataVersion`, `Data.Version.Name`, `Data.spawn = {pos: [I; x, y, z], dimension, yaw, pitch}` (older: `SpawnX/Y/Z`). |
| Chunk | `{DataVersion, Status, xPos, yPos, zPos, sections: [...], block_entities, ...}` |
| Section | `{Y: byte, block_states: {palette, data?}, biomes: {palette, data?}}` |
| Palette entry | `"minecraft:stone"` (all-string list), `{"": "minecraft:stone"}` (string inside a mixed list), `{id, properties}` (26.x), or `{Name, Properties}` (before 26.x) |
| `data` | Long array of palette indices, `max(4, ⌈log2(len)⌉)` bits each, no spanning across longs, index = `y·256 + z·16 + x`. Absent when the palette has one entry. |

### Block grid

- `BlockStates`: each distinct `BlockState` gets a `BlockId` (`u16`); `AIR` = 0 always.
- `BlockGrid`: the selection plus a map of section coordinates → `Section` (`Uniform(id)` or
  `Dense([id; 4096])`). Blocks outside the selection are cleared to air when a section is
  inserted; all-air sections aren't stored. `get(pos)` returns `AIR` outside the selection;
  `set(pos, id)` changes one block (used by tests and future editing).
- Sparse storage keeps memory proportional to non-air sections, which matters for the
  radius limits in the app and for M8.

## Open questions

- Should Aktis read worlds while the game has them open? (Default: yes, read-only; warn the
  user about stale data. The warning is `Planned` for the app.)
- Oversized chunks stored in external `c.<x>.<z>.mcc` files are not read (they count as
  `failed`). Rare; add if a real world needs it.
- `BlockId` is `u16` (65 536 states). Enough for vanilla; revisit for heavily modded worlds.
