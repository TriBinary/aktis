# World (`aktis-world`)

## Purpose

Read Java Edition save folders and give the renderers the blocks, biomes and block entities
inside a selection.

## Status

**Working** for M1 (26.3 saves, blocks), M4 (data-driven entities), M5 (saved light),
M10 (biomes, the saved player, live reload), M16 task 1 (block entities), M16 task 8
(item components, framed maps' pictures, text displays), M17 tasks 1–3 (mobs, armor
stands, players, datapack painting variants), M17 task 6 (what special items carry:
`ItemBlockData`), M18 task 1 (map tiles), M18 task 2 (chunk sets), M18 task 4
(structure files), M18 task 7 (1.13–1.17 saves), M18 task 8 (oversized chunks) and M22
task 8 (1.2–1.12.2 saves, see "Older saves").
Implemented: `World::open` (reads `level.dat`), dimension folders, region reading, section
palette decoding into a `BlockGrid` with interned block states, saved block and sky light
(`BlockGrid::light`), `Selection` helpers, and reading paintings, item frames and display
entities (`World::load_entities`). Biomes are read into the grid (`BlockGrid::biome`,
M10 task 1, see "Biomes"). `World::player` reads the saved player (M10 task 6);
`RegionWatcher`, `World::reload_chunks` and `session_locked` support live reload and the
open-world note (M10 task 7, see "Live reload"). Block entities (signs, banners, heads,
decorated pots) are read into the grid (`BlockGrid::block_entities`, M16 task 1, see "Block
entities"). Mobs, armor stands and players (M17) are read as entities; `World::load_players`
reads every player of the save (see "Entities"). `BlockGrid::heap_bytes()` (approximate heap bytes of blocks and light, M8 task 1).
Parallel chunk reading (M8 task 2b, see "Loading"); `BlockGrid`, `BlockStates` and
`LightData` compare with `==`. `World::chunk_rings` counts saved chunks per ring from region
headers (M8 task 3, see "Loading"). Far terrain: `World::load_far` reads one column per
`2ⁿ × 2ⁿ` blocks from chunk heightmaps (`lod`, M8 task 4), with the biome at each column's
top (M10), see "Far terrain". Picking (M11 task 2): `BlockGrid::pick` finds the first
visible block along a ray (see "Selection" below). Map tiles (M18 task 1):
`World::load_map_region` reads one region as top-down columns, `World::map_regions` lists
the region files (see "Map tiles"). Structure files (M18 task 4, ADR 0040):
`structure::load_structure` reads `.nbt`, `.schem` and `.litematic` into a lit grid with
its entities (see "Structure files"). The block light-level table lives here since M18
(`light_level`, module `emission`; `aktis_render::mesh::light_level` re-exports it).

## Design

| Piece | Status | Notes |
|---|---|---|
| Save discovery | Working | Done in `aktis-assets` (`GameInstance::saves()`). |
| `level.dat` | Working | Gzip NBT → `LevelInfo { name, data_version, version_name, spawn, spawn_dimension, format_version }` (`format_version`: `version`, `ANVIL` 19133 or `MC_REGION` 19132). |
| Dimensions | Working | 26.x `dimensions/minecraft/{overworld,the_nether,the_end}/region/` first, then the older `region/`, `DIM-1/region/`, `DIM1/region/`. |
| Region reading | Working | `fastanvil::Region` (zlib, gzip, uncompressed, LZ4). Each region file opened once per load. |
| Section palettes | Working | See "File format" below. |
| Block grid | Working | See "Block grid" below. |
| Light | Working (M5) | Saved `BlockLight` / `SkyLight`; see "Light" below. |
| Biomes | Working (M10) | 4×4×4 cells per section into a `BiomeMap`; see "Biomes" below. Colours are `aktis-assets`' and `aktis-render`'s job. |
| Player | Working (M10, M17) | `World::player()`: `level.dat` `Data.Player`, else the newest player file (`players/data/*.dat` on 26.x saves, `playerdata/*.dat` before) → `Player { position, yaw, pitch, dimension }`. Before M17 only `playerdata/` was searched, so "To player" found nothing on 26.x saves without `Data.Player`. |
| Live reload | Working (M10) | `RegionWatcher`, `World::reload_chunks`, `session_locked`; see "Live reload" below. |
| Moving the selection | Working (M22 task 1) | `BlockGrid::moved`, `World::move_area`, `World::move_far`, `World::load_entities_in`; see "Live reload" below. |
| Block entities | Working (M16) | Signs, banners, heads, decorated pots with the NBT their look needs; see "Block entities" below. |
| Entities | Working (M4, M16, M17) | See "Entities" below: paintings (also inline and datapack variants), item frames, glow item frames, block, item and text displays, item components and framed maps' pictures; cows, mooshrooms, pigs, sheep, chickens, squid and glow squid, armor stands, and players. |
| Selection | Working | Inclusive block box; `Selection::around(center, radius_chunks, min_y, max_y)` for whole chunks; the app will let users drag it on a map later. |
| Picking (`pick`) | Working | `BlockGrid::pick(origin, dir, max_t, solid)` → `BlockHit { block, t, normal }`: clips the ray to the selection box and steps cell by cell (Amanatides–Woo DDA) to the first block whose id is `true` in `solid`. `BlockStates::pickable()` builds that table: everything but air, cave air, void air, barrier, light and structure void (`is_unseen`). Whole blocks only: a slab or flower counts as its full cube. Used by click to focus (M11). |
| Far terrain (`lod`) | Working (M8 task 4) | Columns from `Heightmaps` + the two blocks they point at; see "Far terrain" below. |
| Map tiles (`map`) | Working (M18 task 1) | One region file as far-terrain columns for the chunk map; see "Map tiles" below. |
| Chunk sets (`chunks`) | Working (M18 task 2) | `ChunkSet`: free-shape selections, loaded through their bounding box; see "Chunk sets" below. |
| Version range | Working (1.2–26.3) | 1.18+ section layout; palette forms of 26.x and earlier both decode. 1.2–1.17 chunks are converted (M18 task 7, M22 task 8, see "Older saves"). McRegion saves (before 1.2) aren't read. |

### Loading

`World::load(dim, &selection, progress)` returns `(BlockGrid, LoadStats)`.

- Only chunks with `Status` = `minecraft:full` are loaded (what the game shows); others count
  as `not_full`. Loaded chunks saved without light (`isLightOn` missing or 0) count as
  `unlit` (also loaded). Missing chunks count as `missing`; unreadable chunks are logged and count as
  `failed`. None of these stop the load; only a full block-state table does
  (`TooManyStates`).
- `progress(done, total)` is called after every chunk, for the app's progress bar (in
  bursts: once per batch, see below).
- **Parallel** (M8 task 2b, `rayon`), in batches of up to 4 096 chunks (whole regions):
  1. In parallel per region: the region file is read with one handle (fastanvil
     decompresses each chunk), then the chunks' NBT is parsed in parallel. Parsing also
     checks every section's packed indices (length, inside the palette) without unpacking
     them into memory.
  2. In order (region, then chunk, as before): light is stored, palettes are interned and
     the counts kept. This is the only sequential part and touches only palette entries.
  3. In parallel: sections are built (indices unpacked straight into grid ids), then
     inserted.

  Merging in the original order gives the same block-state ids as a sequential load: the
  pre-2b loader is kept as a test reference (`load/sequential.rs`). Tests compare every
  field of the grid, the stats and the progress calls for several batch sizes, plus an
  opt-in run on a real save. A section with bad data still fails its chunk after the
  sections before it, and its palette is still interned, as before.
- Times (release, M5 Max, 18 threads, `Test` save around spawn): radius 8 39 → 16 ms,
  radius 32 368 → 113 ms, radius 64 (6 820 chunks) 662 → 252 ms. `Test2` radius 64 (1 804
  chunks): 206 → 87 ms. The load holds ~40 MiB more while it runs (parsed chunks of one
  batch). Decompression stays sequential within a region file. That matters for few, big
  regions (radius 8 spans ~2 regions); task 4 revisits it when far terrain reads many
  chunks.

Oversized chunks (`region.rs`, M18 task 8): a chunk over 255 sectors (about 1 MiB
compressed) is saved by the game in `c.<x>.<z>.mcc` next to its region (world chunk
coordinates). The region keeps a one-sector stub whose compression byte has bit `0x80` set;
fastanvil stops there with `UnknownCompression`. `region::read_chunk` catches that and reads
the file instead. Every region reader goes through it: the block loader, far terrain, the
map and entity files.

| Low 7 bits | `.mcc` holds |
|---|---|
| 1 | gzip |
| 2 | zlib (what the game writes) |
| 3 | uncompressed |
| 4 | LZ4 (fastanvil's decoder; untested, no encoder in the dependencies) |
| other (127 = custom) | `failed`, logged |

A missing `.mcc` file also counts as `failed`. Ring counts already saw these chunks (the
stub is in the header).

`World::chunk_rings(dim, center_chunk, radius)` (M8 task 3, `rings.rs`) returns the number of
saved chunks at each Chebyshev distance `0..=radius` from a chunk; `cumulative` turns it
into chunks per radius. It reads only each region file's 4 KiB location table (a non-zero
entry = a saved chunk), so it doesn't know whether a chunk is fully generated. Missing
region files have no chunks; a short header is logged and counts as empty. 0.7 ms for
radius 64 on `Test`. The app's memory budget sizes the radius with it.

### Far terrain (`lod.rs`, M8 task 4)

`World::load_far(dim, &FarArea, &mut BlockStates, &mut Biomes, progress)` returns
`(FarTerrain, FarStats)`: for every saved, fully generated chunk of the far area,
`side(level)²` `Column`s (`top`, `state`, `floor`, `floor_state`, `biome`, 10 bytes) from
`Heightmaps.MOTION_BLOCKING` and `OCEAN_FLOOR`, reading only the two blocks each column
points at; chunks without heightmaps are scanned. `biome` is the biome cell at the top block
(plains for an empty column or a section without biomes). States and biomes are interned
into the tables passed in (the detail grid's, `BlockGrid::tables_mut()`), in region order. Regions run in parallel; the whole `Test` save
takes 0.13 s for 4.8 MiB. Format, levels, measurements and the check against the block
grid: [far-terrain.md → Far-terrain data](far-terrain.md#far-terrain-data-aktis_worldlod-task-4-working).
`FarTerrain::from_chunks(area, chunks)` builds far terrain from columns in hand (generated
worlds in tests, M8 task 6). `lod::grid_columns(&grid)` scans a block grid's whole chunks into
level-0 columns (highest non-air block; under fluids the highest other block; plants count),
and `FarTerrain::with_detail_area(&grid)` adds them under the detail area (shader packs'
Distant Horizons programs, M8 task 8).

### Map tiles (`map.rs`, M18 task 1)

`World::load_map_region(dim, (rx, rz), level, &mut BlockStates, &mut Biomes)` returns a
`MapRegion`: the region's 32 × 32 chunks as far-terrain `Column`s at `level` (0–4), a tile
`32 · (16 >> level)` columns a side, row by row from the north-west, with `FarStats` for its
1024 chunks. Columns come from the same chunk parser as far terrain (heightmaps, else a
block scan; `lod::parse_read`), so a tile's columns equal far terrain's for the same chunks.
Chunks that are missing, not fully generated or unreadable stay `Column::EMPTY`; a missing
region file is an empty tile. The chunks' bytes are read from the file in order and parsed
in parallel (`rayon`); states and biomes are interned in chunk order, so ids don't depend on
thread timing. `World::map_regions(dim)` lists `r.<x>.<z>.mca` files of at least a header
(8 KiB), sorted. `MapRegion::set_chunk` places one chunk's columns (generated tiles in
tests).

Times (release, M5 Max, every region of the save, 2026-12-05; `lod_real.rs` →
`map_tiles_time`): `Test` 16 regions (6 820 chunks) 44 ms per region at level 0, 18 ms at
levels 2 and 4; `Test2` 9 regions (1 804 chunks) 25 and 10 ms. Level 0 includes the first
reads from disk.

### Chunk sets (`chunks.rs`, M18 task 2, ADR 0038)

`ChunkSet` is an ordered set of chunks `(x, z)`, kept row by row (z, then x).

| API | Does |
|---|---|
| `square(center, r)`, `from_runs`, `FromIterator` | Build a set; runs are `[z, x0, x1]` with ends in either order |
| `runs()` | The set as row runs, north to south, west to east, touching chunks merged; serde reads and writes this list |
| `insert`, `remove`, `contains`, `contains_block`, `len`, `iter` | Set operations on chunk `(x, z)` |
| `bounds()`, `center()`, `selection(min_y, max_y)` | The bounding box in chunks, its middle chunk (rounded down), and its whole chunks as a `Selection` |

`World::load_only(dim, &selection, &set, progress)` is `World::load` that reads only the
chunks of `selection` in `set`; the rest stay air and, since sections are stored sparsely,
take no memory. Progress counts only the set's chunks. `World::load_far_around` reads far
terrain leaving the set's chunks out (see far-terrain.md → "Areas"), and
`World::saved_chunks(dim, &set)` counts the set's chunks the save has, from region headers.

### Structure files (`structure.rs`, `structure/`, M18 task 4, ADR 0040)

`load_structure(path, StructureOptions { floor })` → `StructureWorld { grid, entities, info }`
(`StructureInfo`: name, `StructureFormat`, size, data version, blocks placed;
`StructureWorld::bounds`). `is_structure_file` checks the extension.

| Piece | Rule |
|---|---|
| Decoding | Gzip (magic `1f 8b`) or plain NBT. The extension picks the reader (`nbt`, `schem`/`schematic`, `litematic`); otherwise `Regions` → Litematica, `blocks` → vanilla, else Sponge |
| Vanilla (`vanilla.rs`) | `size`, `palette` (or the first of `palettes`), `blocks` (`pos`, `state`, optional `nbt`; outside the size skipped), `entities` (`pos` relative, `nbt` with the saved `Pos`), `DataVersion` |
| Sponge (`sponge.rs`) | `Version` 1–3 (other: `Unsupported`); v3 under `Schematic` with blocks under `Blocks`. `Width`/`Height`/`Length` (unsigned shorts), `Palette` (`name[props]` → index), varint `BlockData`/`Data` in `x + z·W + y·W·L` order. Block entities (`BlockEntities`, v1 `TileEntities`: `Pos`, `Id`, data inline or v3 `Data`), entities (v2, v3: `Pos` relative to the lowest corner, `Id`, data). `Offset` ignored |
| Litematica (`litematica.rs`) | Every region of `Regions`: `Position`, `Size` (a negative side grows to lower coordinates), `BlockStatePalette`, `BlockStates` packed tightly (`max(2, ⌈log2 n⌉)` bits, values span longs), `TileEntities` (`x`, `y`, `z` in the region), `Entities` (`Pos` in the region). The lowest corner of all regions is the structure's; `Metadata.Name` names it |
| Placement | Lowest corner at `ORIGIN` (0, 64, 0). Air, cave and void air and `structure_void` place nothing. Names without a namespace get `minecraft:` |
| Floor | With `floor` (default): `grass_block[snowy=false]` at y 63 over the box `FLOOR_MARGIN` (32) blocks wider on each side; the grid's selection is that box up to the structure's top. Without: the structure's box |
| Block entities | Moved (`x`, `y`, `z` set) and parsed by the save reader |
| Entities | `Pos`, `block_pos`/`TileX–Z` and passengers move with the entity (`rebase`, `shift_entity`); then `tidy_positions`: a block position more than 2 blocks from `Pos` becomes the block at `Pos`, a passenger more than 4 blocks from its vehicle is put on it. Parsed by the save reader (supported types only) |
| Light (`structure/light.rs`) | Sky: 15 down each column to the highest solid block, 0 from it down. Block: breadth-first from blocks with a `light_level`, 1 less per step into non-solid neighbours. Stored as saved light for every section of the grid's box. Solid = `blocks_light(state)`: not air, fluid, glass, leaves, plants, slabs, stairs, fences, doors, torches and other partial blocks (by name) |
| Biomes | None stored: plains |

Tests: `structure/tests.rs` (handmade files built in the test: vanilla with floor, sign,
riding entities and several palettes; Sponge v1–v3 with two-byte varints; Litematica with a
negative region and spanning values; light; reading by path; solid guesses).

### File format (26.3, data version 5023)

| Data | Shape |
|---|---|
| `level.dat` | Gzip NBT. `Data.LevelName`, `Data.DataVersion`, `Data.Version.Name`, `Data.spawn = {pos: [I; x, y, z], dimension, yaw, pitch}` (older: `SpawnX/Y/Z`). |
| Chunk | `{DataVersion, Status, isLightOn: byte, xPos, yPos, zPos, sections: [...], block_entities, ...}` |
| Section | `{Y: byte, block_states: {palette, data?}, biomes: {palette, data?}, BlockLight?: [B; 2048], SkyLight?: [B; 2048]}`; light-only sections (no `block_states`) may exist above and below the blocks |
| `BlockLight` / `SkyLight` | 4096 nibbles, index `y·256 + z·16 + x`, even index in the low nibble. Left out when uniform (see "Light") |
| Palette entry | `"minecraft:stone"` (all-string list), `{"": "minecraft:stone"}` (string inside a mixed list), `{id, properties}` (26.x), or `{Name, Properties}` (before 26.x) |
| `data` | Long array of palette indices, `max(4, ⌈log2(len)⌉)` bits each, no spanning across longs, index = `y·256 + z·16 + x`. Absent when the palette has one entry. |
| `biomes` | `{palette: ["minecraft:plains", …], data?}`: 64 cells of 4×4×4 blocks, `⌈log2(len)⌉` bits each (no minimum), no spanning, index = `y·16 + z·4 + x`. Absent `data` = one biome. |
| `Data.Player` / `players/data/<uuid>.dat` (26.x) / `playerdata/<uuid>.dat` (older) | `Pos: [d; x, y, z]` (feet), `Rotation: [f; yaw, pitch]`, `Dimension: "minecraft:overworld"` (before 1.16 an int: −1, 0, 1). |
| Region header | 8 KiB: 1024 location entries (offset, sectors), then 1024 big-endian save times (seconds), entry = `x + 32·z` of the chunk in the region. |

### Older saves (`legacy.rs`, M18 task 7)

A chunk with a `Level` compound (data version below 2844) is turned into the NBT of a
1.18+ chunk by `legacy::modernize`, then parsed like any other; the detail loader and
the far-terrain reader (so far terrain and the chunk map too) share it.

| Data version | Layout | Handling |
|---|---|---|
| < 1451 (before 1.13; 1.2–1.12.2) | `Blocks` byte arrays, numeric ids | Converted through the id table (see "Before 1.13" below) |
| 1451–2202 (1.13–1.14) | `Level.Biomes`: 256 ints, one per column | Each 4×4×4 cell takes the column near its middle |
| 2203–2843 (1.15–1.17) | `Level.Biomes`: 1024 ints, cells `y·16 + z·4 + x` from y 0 | Section `Y` takes ints `Y·64…Y·64+63` |
| < 2529 (before 1.16) | `BlockStates` and heightmaps span longs | Unpacked spanning (the other layout is tried if the length doesn't fit), packed again unspanned |
| < 2681 (before 20w45a) | Entities in `Level.Entities` | Read from the chunk region files when `level.dat` is older and there is no `entities/` folder |
| all | `Status` `full` (1.13: `postprocessed`, `fullchunk`) | Fully generated |
| all | `TileEntities`, `Heightmaps` (from y 0, `yPos` 0) | Read as `block_entities` and the far-terrain heightmaps |

Light: `isLightOn`, or (1.13, which has none) any section light array. Biome ids become
names through `legacy::biome_name` (vanilla ids; removed biomes get what 1.18 turned them
into, e.g. `mountains` → `windswept_hills`; others plains). Block names go through
`legacy::rename`, also used for structure palettes:

| Old | Now |
|---|---|
| `grass` | `short_grass` |
| `grass_path` | `dirt_path` |
| `sign`, `wall_sign` | `oak_sign`, `oak_wall_sign` |
| `chain` | `iron_chain` |
| `stone_slab` (before 18w43a) | `smooth_stone_slab` |
| `cauldron` with `level` 1–3 | `water_cauldron` (level 0: `cauldron` without it) |
| `*_wall` sides `true` / `false` | `low` / `none` |

A 26.x jar is assumed; older client jars aren't supported. Old worlds span y 0–255, so
the default height of −64…319 finds nothing below 0.

#### Before 1.13 (`legacy/ids.rs`, `legacy/numeric.rs`, `legacy/connect.rs`, M22 task 8)

A chunk saved with numeric ids (data version below 1451, none before 1.9, or sections
with `Blocks` and no `Palette`) goes through `numeric::convert` instead, into the same
1.18+ NBT, so the detail loader, far terrain and the chunk map read it unchanged. Saves
in the McRegion format (before 1.2: `.mcr` files, `level.dat` `version` 19132) aren't
read; the Project panel says "Made before 1.2: not supported".

| Old | Now |
|---|---|
| `Blocks` (4096 bytes) + `Add` (4096 nibbles, id bits 8–11) and `Data` (4096 nibbles), index `y·256 + z·16 + x` | `ids::flatten(id, data)`: one state per id and data value of 1.12.2, handmade from each id's documented data bits (colours, wood and stone types, facings, halves, axes, ages, levels, powered, …); one palette per section. Ids 1.12 doesn't define become `legacy:block_<id>` (shown as unknown) |
| `Biomes`: 256 bytes, one per column (255 = unset → plains) | Like 1.13's 256 ints: each 4×4×4 cell takes the column near its middle, through `biome_name` |
| `TerrainPopulated` 1 (or missing) / 0 | `Status` `minecraft:full` / not fully generated |
| `LightPopulated` | `isLightOn` (only with light arrays); `BlockLight`, `SkyLight` as before |
| `HeightMap` (light heights, not motion) | Dropped: far terrain scans the blocks |
| `TileEntities`, ids `Sign`, `Banner`, `Skull`, `FlowerPot` before 1.11 | `block_entities`, `minecraft:` ids; skulls' `Owner` → `SkullOwner`; banner `Base` and pattern `Color` are dye-damage numbers (0 black … 15 white), turned into today's (15 − n); pattern codes (`bs`, `cbo`, …) into ids (`minecraft:stripe_bottom`, …) |

States that 1.12 kept outside the id and data value:

| From | States | Where |
|---|---|---|
| The block entity (same chunk) | Bed colour (`color`, default red), potted plant (`Item` name or old number + `Data`), skull type and floor rotation (`SkullType`, `Rot`), banner colour (`Base`) | `numeric` |
| The block above or below (same chunk) | Door halves share facing and open (lower) with hinge and powered (upper); a tall plant's upper half takes the lower half's name (`tall_grass` without one); grass, podzol and mycelium are snowy under snow | `numeric` |
| Sideways neighbours (maybe the next chunk) | Fences (same kind, gates across their opening, solid blocks), panes and bars (panes, walls, solid incl. glass), walls (`low`/`none`, `up` unless straight), stair shapes (inner/outer from the stairs in front and behind), chest pairs (`left`/`right`), redstone wire (`side`, `up`, a line with one connection) | `connect::connect` over the grid, after every load and live reload, for the converted chunks only (they carry an `AktisPreFlattening` tag); "solid" guessed from the name |

Entities in old chunks (`modernize_entity`): ids before 1.11 (`Painting`, `ItemFrame`,
`ArmorStand`, `MushroomCow`, `Cow`, `Pig`, `Sheep`, `Chicken`, `Squid`) get `minecraft:`
ids; item frames' 2D `Facing` (0 south, 1 west, 2 north, 3 east) becomes the 3D byte;
painting names (`SkullAndRoses`) become ids (`minecraft:skull_and_roses`). `level.dat`
without a data version (before 1.9) also reads entities from the chunks. Not converted:
item ids and damage values inside frames and on armor stands (`minecraft:wool` with
damage 14 shows as unknown), note-block instruments, vine tops, stems' attachment.

### Block grid

- `BlockStates`: each distinct `BlockState` gets a `BlockId` (`u16`); `AIR` = 0 always.
- `BlockGrid`: the selection plus a map of section coordinates → `Section` (`Uniform(id)` or
  `Dense([id; 4096])`). Blocks outside the selection are cleared to air when a section is
  inserted; all-air sections aren't stored. `get(pos)` returns `AIR` outside the selection;
  `set(pos, id)` changes one block (used by tests and future editing).
- Sparse storage keeps memory proportional to non-air sections, which matters for the
  radius limits in the app and for M8.

### Biomes (`biome.rs`, M10 task 1)

- `Biomes` interns biome names to `BiomeId` (`u16`; `PLAINS` = 0 is always interned first).
- `BiomeSection` is `Uniform(id)` or `Cells([id; 64])`; `BiomeMap` maps section coordinates
  to them. `BlockGrid::biome(pos)` gives the cell holding `pos`, `None` where no section with
  biomes was loaded (outside the selection's height, or chunks without data).
- Both loaders (parallel and the sequential reference) read `biomes` of every section in the
  selection's height, before its blocks. A bad palette or data length is logged and the
  section's biomes are left out.
- No per-block jitter: the game offsets the cell lookup by seed-based noise; Aktis uses the
  nearest cell and lets the blend smooth the steps (M10 answer 5).

### Live reload (`watch.rs`, M10 task 7)

- `RegionWatcher::new(region_dir, &selection)` (or `World::watch(dim, &selection)`) records
  each watched region file's modification time and length. `poll()` reads the 8 KiB header
  of files whose time or length changed and returns the watched chunks whose location or
  save-time entry changed (sorted, each reported once). A removed file or chunk counts.
  Polling, no file-system events (no `notify` crate).
- `World::reload_chunks(dim, &mut grid, &chunks)` drops each chunk's blocks, light and
  biomes and reads it again; ids are interned into the grid's tables, so existing ids stay
  valid. Chunks gone from the file stay empty; chunks that fail or aren't fully generated
  keep what they had; chunks outside the selection are ignored.
- `World::reload_far(dim, &far, &chunks, states, biomes)` (M22 task 5): a copy of `far` with
  those chunks read again at their levels; chunks outside the far area or in its detail set
  are ignored, and a chunk now missing or not fully generated is dropped. New ids are
  interned into `states` and `biomes` (the app compares their lengths). Test:
  `reloading_far_chunks_matches_a_fresh_load`.

Moving the selection (M22 task 1, re-centring that keeps the overlap):

- `BlockGrid::moved(selection)`: a grid over `selection` keeping the sections, light, biomes
  and block entities of the chunks both selections cover. The states and biome tables are
  copied whole, so every id stays valid.
- `World::move_area(dim, &grid, selection)` → `MovedArea { grid, entering, stats }`:
  `moved` plus `reload_chunks` of the chunks the new selection adds (`entering`, sorted).
  Test: `a_moved_grid_reads_only_entering_chunks_and_matches_a_fresh_load` (7 of 16 chunks
  read, the same blocks, light, biomes and block entities as a fresh load).
- `World::load_entities_in(dim, &selection, &chunks)`: the entities of those chunks only.
- `World::move_far(dim, &far, area, &detail, states, biomes)` → `(FarTerrain, read)`
  (`lod::moved`): far terrain for `area` from `far`, the old detail grid and the save. Per
  chunk of the new area: a level at least as coarse as before comes from the columns in
  hand (`coarsen`, the highest column per block); a chunk leaving the detail area is
  scanned from `detail`'s blocks; the rest (entering, or wanting a finer level) is read.
  Test: `moved_far_terrain_matches_a_fresh_load_and_reads_only_new_chunks`. A column from
  blocks is cut at the selection's height and counts plants as tops, as the region scan
  doesn't; accepted.
- Empty far columns are always `Column::EMPTY`, whatever the palette held, so a column read
  from the save equals one scanned from blocks.
- `session_locked(root)`: the game holds a lock on `session.lock` while the world is open.
  Aktis takes a shared lock with `File::try_lock_shared` and drops it at once; `WouldBlock`
  means open. macOS (`flock`) and Windows (`LockFileEx`) both see the game's lock (Java
  `FileChannel.tryLock`). The world is only ever read.
- Reference: Chunky's `MCRegionChangeWatcher` (read for behaviour only).

### Light (`light.rs`, M5)

`BlockGrid::light(pos) → Light { block, sky }` (0–15 each), for the shader-pack lightmap.
`World::load` keeps the arrays of every section of each loaded chunk (not only the
selection's height: a missing sky array depends on the sections above), plus which sections
hold any non-air block. Uniform arrays shrink to one value (`Nibbles::Uniform`).

| Case | Light |
|---|---|
| Section has the array | Its nibble |
| `BlockLight` missing | 0 |
| `SkyLight` missing, above the chunk's highest section with one (or the chunk has none) | 15 |
| `SkyLight` missing, the section holds any non-air block | 0 |
| `SkyLight` missing, all-air section below the top | Bottom layer (same x, z) of the nearest section above that has one |
| Chunk not loaded, or saved without light | `Light::FALLBACK` = block 0, sky 15 |

The game leaves out uniform arrays. The format documentation (minecraft.wiki "Chunk
format") says a missing sky array repeats the bottom layer of the section above; in the
Test save that lit whole stone sections under grass with 15, down into caves at y −38 (sky
arrays only at the two surface sections of those chunks). A section with any opaque block
can't be uniformly 15, so Aktis reads such sections as dark.

Real 26.3 saves (radius 4, release): every loaded chunk is saved with light; Test has 367
`BlockLight` / 233 `SkyLight` arrays in 81 chunks (Test2 301 / 319). Sky 15 above the top
block in all 20 736 columns of both saves; all 3 953 (Test) / 3 590 (Test2) lava blocks have
block light 15; sampled cave air below y 0 is dark in Test (18 426 of 18 426) and falls off
1–14 near openings in Test2 (5 935 of 6 619 dark, none at 15). Load time unchanged
(18 ms / 9 ms).

### Entities (`entities.rs`, M4)

```text
world.load_entities(dim, &selection) → (Vec<Entity>, EntityStats)
read_map(&root, id) → Option<MapPicture>
```

| Piece | Detail |
|---|---|
| Files | `entities/r.X.Z.mca` next to the dimension's region folder (`World::entity_dir`); chunk NBT `{DataVersion, Position, Entities: [...]}`. No folder or region file → no entities |
| Kept | `minecraft:painting`, `item_frame`, `glow_item_frame`, `block_display`, `item_display`, `text_display`, `cow`, `mooshroom`, `pig`, `sheep`, `chicken`, `squid`, `glow_squid`, `armor_stand` whose `Pos` (floored) is inside the selection; riders (`Passengers`) included. Other types count as `skipped` |
| Common | `Entity { id, pos: DVec3 (Pos), rotation: [yaw, pitch] (Rotation, default 0), kind }` |
| Painting | `variant`: `PaintingRef::Id` (string id; also `Variant`/`Motive`) or `PaintingRef::Inline` (an inline `{asset_id, width, height}` compound, M17; also an id the save's datapacks define, see below), `facing` (byte 0 south, 1 west, 2 north, 3 east; key `facing` or `Facing`), `block_pos` (int array, or `TileX/Y/Z`, else floor of Pos) |
| Item frame | `glow`, `Facing` (byte 0 down, 1 up, 2 north, 3 south, 4 west, 5 east), `block_pos`, `Item` (`ItemStack { id, count, components, map, block_data }`, see "Item components" below), `ItemRotation` 0–7, `Invisible` |
| Block display | `block_state` as `{Name, Properties}` or `{id, properties}` → `BlockState`; `Display` |
| Item display | `item`, `item_display` mode string (default `none`); `Display` |
| Text display (M16) | `text` (a text component, as for signs), `line_width` (default 200), `background` (ARGB int, default `0x40000000`), `default_background`, `text_opacity` (byte, default 255), `shadow`, `see_through` (kept, not drawn differently), `alignment` (`center` / `left` / `right`), `brightness: {block, sky}` (only `block` kept); `Display` |
| Display | `transformation`: 16 floats (row-major) or `{translation, left_rotation, scale, right_rotation}` (rotations as `[x, y, z, w]` quaternions or `{angle, axis}`) → `Mat4` = T · L · S · R, identity if missing; `billboard` fixed / vertical / horizontal / center |
| Mob (M17) | `Mob { kind, baby, variant, color, sheared }`: `baby` from `Age` < 0 or `IsBaby` 1; `variant` from `variant` (cows, pigs, chickens, 1.21.5+, e.g. `minecraft:cold`) or `Type` (mooshrooms, `red` / `brown`); sheep `Color` (dye id 0–15) and `Sheared` |
| Armor stand (M17) | `ArmorStand { pose, small, show_arms, base_plate, invisible, marker, equipment }`: `Pose.{Head, Body, LeftArm, RightArm, LeftLeg, RightLeg}` (degrees; missing parts keep the game's default pose), `Small`, `ShowArms`, `NoBasePlate`, `Invisible`, `Marker` |
| Equipment (M17) | `Equipment { head, chest, legs, feet, mainhand, offhand, left_handed }`: the 1.21.5+ `equipment` compound, else `ArmorItems` (feet first) and `HandItems`; `LeftHanded`. Items read like framed items, with `equippable.asset_id` as `ItemComponents::equipment_asset` |
| Errors | Unreadable chunks → `failed_chunks`; supported entities without required data (Pos, facing, block state) → `invalid`, both logged; the load goes on |

**Item components** (M16 task 8, `aktis_assets::ItemComponents`): read from the stack's
`components` compound (1.20.5+) or its older `tag`:

| Field | 1.20.5+ component | Older `tag` |
|---|---|---|
| `dyed_color` | `dyed_color` (int, or `{rgb}`) | `display.color` |
| `custom_model_data` | `custom_model_data` (`{floats, flags, strings, colors}`; an int before 1.21.4 → `floats[0]`) | `CustomModelData` (int) |
| `map_id` | `map_id` | `map` |
| `map_color` | `map_color` | `display.MapColor` |
| `item_model` | `item_model` | — |
| `potion_color` | `potion_contents.custom_color` | `CustomPotionColor` |
| `present` | every component name, namespaced (for `has_component`; `!name` removals left out) | the names of the rows above that are set |

**Special item data** (M17 task 6, `ItemStack::block_data: ItemBlockData`): what the
special item renderers draw, read like a block entity's NBT:

| Field | 1.20.5+ component | Older `tag` |
|---|---|---|
| `banner_patterns` (`Vec<BannerLayer>`) | `banner_patterns` | `BlockEntityTag.Patterns` |
| `base_color` (a shield's) | `base_color` (dye name) | `BlockEntityTag.Base` (dye id) |
| `profile` | `profile` (compound or name) | `SkullOwner` |
| `pot_sherds` (back, left, right, front) | `pot_decorations` | `BlockEntityTag.sherds` |

**Map pictures** (`maps.rs`): `load_entities` reads the map file of every framed
`filled_map` with a `map_id`, once per id, and shares it between frames
(`ItemStack::map: Option<Arc<MapPicture>>`; `EntityStats::maps` counts the files read). Files:
`data/minecraft/maps/<id>.dat` (26.x), then `data/map_<id>.dat` (older); gzipped NBT whose
`data` compound (or root) holds `colors`, 128 × 128 bytes, rows top to bottom. A missing or
malformed file (not 16 384 colours) is logged and leaves `map` empty. Markers, banners and
the scale aren't read.

**Players** (M17): `world.load_players(dim, &selection) → Vec<Entity>` reads `level.dat`'s
`Data.Player` and every `players/data/*.dat` and `playerdata/*.dat`, once per UUID (`UUID`
int array, or `UUIDMost` / `UUIDLeast`), keeping those in `dim` whose feet are inside the
selection. Each is an `EntityKind::Player(PlayerData { id, equipment })` with `Pos` and
`Rotation`; armour comes from `Inventory` slots 100–103, the off hand from slot −106 and the
main hand from the hotbar slot `SelectedItemSlot`. Unreadable files are logged and skipped.
The app appends them to `load_entities`' list.

**Datapack painting variants** (M17, `datapacks.rs`): when the selection holds paintings
with an id, `load_entities` reads `data/<ns>/painting_variant/*.json` from the save's
enabled datapacks (`level.dat` `DataPacks.Enabled` entries `file/<name>`, as folders or
zips in `datapacks/`; every pack there when `DataPacks` is missing) and turns the ids they
define into `PaintingRef::Inline`. Built-in packs (`vanilla`, feature packs) are the jar's.

Real 26.3 saves (radius 4 around spawn): Test has 2 paintings (`changing`, `fighters`, facing
east, `block_pos` form) among 86 entities; Test2 has none of the supported types (122 others).
M17 (radius 8 around spawn, 2026-12-05): Test keeps 49 (2 paintings, chickens, pigs, cows,
sheep and squid, one a baby), 28 others skipped; Test2 keeps 26 mobs plus its one player
(read from `players/data/`), 141 others skipped. Both list only `vanilla` in
`DataPacks.Enabled`.

### Block entities (`block_entities.rs`, `text.rs`, M16 task 1)

Each chunk's `block_entities` list is read with its blocks (parallel and sequential loads
alike) and kept in the grid, ordered by y, z, x:
`grid.block_entities()`, `grid.block_entity(pos)`, `grid.block_entity_count()`. Only
entries inside the selection are kept; reloading a chunk (live reload) drops its old ones.

| `id` | Kept as | NBT read (26.x, then older spellings) |
|---|---|---|
| `sign`, `hanging_sign` | `Sign { front, back, waxed }` | `front_text` / `back_text`: `messages` (4 text components), `color` (dye name, default black), `has_glowing_text`; older saves: `Text1…4`, `Color`, `GlowingText` (front only). `is_waxed` |
| `banner` | `Banner { patterns }` | `patterns: [{pattern, color}]` (`pattern` an id or an inline `{asset_id}`); older: `Patterns: [{Pattern, Color: int}]` |
| `skull` | `Skull { profile }` | `profile` as a name string or `{name, id: int[4], properties: [{name: "textures", value}], texture}` (`texture`: a pack texture, 1.21.9+); older: `SkullOwner` with `Id` as int[4] or a hyphenated string and `Properties: {textures: [{Value}]}`. Custom heads carry only the textures property |
| `decorated_pot` | `DecoratedPot { sherds }` | `sherds` (4 item ids, back/left/right/front, default `minecraft:brick`) |

- **Others** (chests, furnaces, beacons, …) look the same whatever their NBT says and are
  skipped silently; a kept type without a usable `x/y/z` is logged as invalid.
- **Text components** (`text.rs`): read from NBT (26.x) or JSON strings (older saves) into
  `Vec<TextSpan { text, style }>`. Styles (`color` as one of 16 names or `#RRGGBB`, `bold`,
  `italic`, `underlined`, `strikethrough`, `obfuscated`) inherit from parent to child; a
  list's first element is the parent of the rest. `translate` keys are shown as their
  `fallback`, or the key itself; `keybind` as the key name; scores, selectors and NBT
  components show nothing.

## Open questions

- Structures (M18 task 4): sky light doesn't spread sideways or dim through leaves and
  water, and the solid-block guess is by name. Sponge entity positions are taken as
  relative to the lowest corner (the format's documents differ between versions).
  Pre-1.13 structure formats (MCEdit `.schematic`) aren't read.

- Block entities read only the NBT their look needs (signs, banners, heads, decorated
  pots); chests, beacons and the rest look the same whatever their NBT says, and beacon
  colours come from blocks. (Decided M16.)
- Item components are read only for item frames and item displays and only the ones that
  change an item's look (list above); maps are read only when framed. Neither test save has
  framed maps, text displays or customised items. (Accepted at M16's review and smoke
  test; smoke-test row 103 covers them.)
- Sign text components with `translate` keys show the fallback or the key, not the
  translated text (no language files are read). (Default: accept.)

- Picking treats every visible block as a full cube, and blocks hidden by the app's
  Unknown → Hide setting still stop it. Error up to a block on partial blocks. (Decided M11:
  no extra memory; the quad grid isn't kept on the CPU, ADR 0020.)

- Reading worlds the game has open: answered in M10 (read-only, a note in the app,
  optional live reload). A chunk saved while Aktis reads its region could read as failed;
  the next save reports it again.
- Older saves (M18 task 7): the rename table covers only renames that change a model;
  other old states (e.g. a property the game later changed) may show as unknown. Old
  entities and block entities go through today's readers; fields that changed name since
  are lost. (Default: add renames when seen.)
- Pre-1.13 saves (M22 task 8): items inside old item frames and on armor stands keep
  their old ids and damage values, so flattened items (coloured wool, logs, dyes) show
  as unknown; a reloaded chunk's neighbours keep their connections from the last load;
  fences, panes and walls guess "solid" by name. Not checked against a real 1.12 save yet
  (smoke-test row 136). (Default: accept; add an item table if frames show it.)
- Oversized chunks (M18 task 8): the LZ4 and custom compressions of `.mcc` files aren't
  covered by a fixture (the game writes zlib by default). (Default: test LZ4 if a save uses
  it.)
- `BlockId` is `u16` (65 536 states). Enough for vanilla; revisit for heavily modded worlds.
- Mobs read only what their rest pose shows (variant, baby, wool); their equipment, names,
  leashes, saddles and riders' seats aren't read. Mobs other than the seven above count as
  `skipped`. (Decided M17: mobs first.)
- Players are drawn where the save last saw them, at their saved yaw, standing. A player
  file that names another dimension is left out. (Default: accept.)
- The rule for missing sky arrays in sections that hold blocks is inferred from the test
  saves (the documented rule contradicts them). A uniformly lit section made only of glass,
  or a fully dark all-air cave section under an open column, would read wrong. (Default:
  keep; check against the game when BSL renders the test saves, task 9.)
- `light(pos)` walks a small `BTreeMap` per lookup; meshing calls it per face. (Default:
  keep until meshing times show it.)
