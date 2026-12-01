# World (`aktis-world`)

## Purpose

Read Java Edition save folders and give the renderers the blocks, biomes and block entities
inside a selection.

## Status

**Working** for M1 (26.3 saves, blocks), M4 (data-driven entities) and M5 (saved light).
Implemented: `World::open` (reads `level.dat`), dimension folders, region reading, section
palette decoding into a `BlockGrid` with interned block states, saved block and sky light
(`BlockGrid::light`), `Selection` helpers, and reading paintings, item frames and display
entities (`World::load_entities`). Biomes, block entities
and other entities (mobs, armor stands) are `Planned`. `BlockGrid::heap_bytes()` (approximate heap bytes of blocks and light, M8 task 1).
Parallel chunk reading (M8 task 2b, see "Loading"); `BlockGrid`, `BlockStates` and
`LightData` compare with `==`. `World::chunk_rings` counts saved chunks per ring from region
headers (M8 task 3, see "Loading"). Far terrain: `World::load_far` reads one column per
`2ⁿ × 2ⁿ` blocks from chunk heightmaps (`lod`, M8 task 4), see "Far terrain".

## Design

| Piece | Status | Notes |
|---|---|---|
| Save discovery | Working | Done in `aktis-assets` (`GameInstance::saves()`). |
| `level.dat` | Working | Gzip NBT → `LevelInfo { name, data_version, version_name, spawn, spawn_dimension }`. |
| Dimensions | Working | 26.x `dimensions/minecraft/{overworld,the_nether,the_end}/region/` first, then the older `region/`, `DIM-1/region/`, `DIM1/region/`. |
| Region reading | Working | `fastanvil::Region` (zlib, gzip, uncompressed, LZ4). Each region file opened once per load. |
| Section palettes | Working | See "File format" below. |
| Block grid | Working | See "Block grid" below. |
| Light | Working (M5) | Saved `BlockLight` / `SkyLight`; see "Light" below. |
| Biomes | Planned | Needed for grass/foliage/water tint (M1 uses a fixed plains tint). |
| Block entities | Planned | Signs, chests, banners, heads… for special rendering. |
| Entities | Working (M4) | See "Entities" below: paintings, item frames, glow item frames, block and item displays. Mobs, armor stands and players: `Planned` (their geometry is in game code). |
| Selection | Working | Inclusive block box; `Selection::around(center, radius_chunks, min_y, max_y)` for whole chunks; the app will let users drag it on a map later. |
| Far terrain (`lod`) | Working (M8 task 4) | Columns from `Heightmaps` + the two blocks they point at; see "Far terrain" below. |
| Version range | Working (26.3) | 1.18+ section layout; palette forms of 26.x and earlier both decode. Older chunk formats `Planned`. |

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

`World::chunk_rings(dim, center_chunk, radius)` (M8 task 3, `rings.rs`) returns the number of
saved chunks at each Chebyshev distance `0..=radius` from a chunk; `cumulative` turns it
into chunks per radius. It reads only each region file's 4 KiB location table (a non-zero
entry = a saved chunk), so it doesn't know whether a chunk is fully generated. Missing
region files have no chunks; a short header is logged and counts as empty. 0.7 ms for
radius 64 on `Test`. The app's memory budget sizes the radius with it.

### Far terrain (`lod.rs`, M8 task 4)

`World::load_far(dim, &FarArea, &mut BlockStates, progress)` returns `(FarTerrain,
FarStats)`: for every saved, fully generated chunk of the far area, `side(level)²`
`Column`s (`top`, `state`, `floor`, `floor_state`, 8 bytes) from
`Heightmaps.MOTION_BLOCKING` and `OCEAN_FLOOR`, reading only the two blocks each column
points at; chunks without heightmaps are scanned. States are interned into the table passed
in (the detail grid's), in region order. Regions run in parallel; the whole `Test` save
takes 0.13 s for 4.8 MiB. Format, levels, measurements and the check against the block
grid: [far-terrain.md → Far-terrain data](far-terrain.md#far-terrain-data-aktis_worldlod-task-4-working).
`FarTerrain::from_chunks(area, chunks)` builds far terrain from columns in hand (generated
worlds in tests, M8 task 6). `lod::grid_columns(&grid)` scans a block grid's whole chunks into
level-0 columns (highest non-air block; under fluids the highest other block; plants count),
and `FarTerrain::with_detail_area(&grid)` adds them under the detail area (shader packs'
Distant Horizons programs, M8 task 8).

### File format (26.3, data version 5023)

| Data | Shape |
|---|---|
| `level.dat` | Gzip NBT. `Data.LevelName`, `Data.DataVersion`, `Data.Version.Name`, `Data.spawn = {pos: [I; x, y, z], dimension, yaw, pitch}` (older: `SpawnX/Y/Z`). |
| Chunk | `{DataVersion, Status, isLightOn: byte, xPos, yPos, zPos, sections: [...], block_entities, ...}` |
| Section | `{Y: byte, block_states: {palette, data?}, biomes: {palette, data?}, BlockLight?: [B; 2048], SkyLight?: [B; 2048]}`; light-only sections (no `block_states`) may exist above and below the blocks |
| `BlockLight` / `SkyLight` | 4096 nibbles, index `y·256 + z·16 + x`, even index in the low nibble. Left out when uniform (see "Light") |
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
```

| Piece | Detail |
|---|---|
| Files | `entities/r.X.Z.mca` next to the dimension's region folder (`World::entity_dir`); chunk NBT `{DataVersion, Position, Entities: [...]}`. No folder or region file → no entities |
| Kept | `minecraft:painting`, `item_frame`, `glow_item_frame`, `block_display`, `item_display` whose `Pos` (floored) is inside the selection; riders (`Passengers`) included. Other types count as `skipped` |
| Common | `Entity { id, pos: DVec3 (Pos), rotation: [yaw, pitch] (Rotation, default 0), kind }` |
| Painting | `variant` (string id; also `Variant`/`Motive`; `None` if inline), `facing` (byte 0 south, 1 west, 2 north, 3 east; key `facing` or `Facing`), `block_pos` (int array, or `TileX/Y/Z`, else floor of Pos) |
| Item frame | `glow`, `Facing` (byte 0 down, 1 up, 2 north, 3 south, 4 west, 5 east), `block_pos`, `Item` (`ItemStack { id, count }`; components not read), `ItemRotation` 0–7, `Invisible` |
| Block display | `block_state` as `{Name, Properties}` or `{id, properties}` → `BlockState`; `Display` |
| Item display | `item`, `item_display` mode string (default `none`); `Display` |
| Display | `transformation`: 16 floats (row-major) or `{translation, left_rotation, scale, right_rotation}` (rotations as `[x, y, z, w]` quaternions or `{angle, axis}`) → `Mat4` = T · L · S · R, identity if missing; `billboard` fixed / vertical / horizontal / center |
| Errors | Unreadable chunks → `failed_chunks`; supported entities without required data (Pos, facing, block state) → `invalid`, both logged; the load goes on |

Real 26.3 saves (radius 4 around spawn): Test has 2 paintings (`changing`, `fighters`, facing
east, `block_pos` form) among 86 entities; Test2 has none of the supported types (122 others).

## Open questions

- Should Aktis read worlds while the game has them open? (Default: yes, read-only; warn the
  user about stale data. The warning is `Planned` for the app.)
- Oversized chunks stored in external `c.<x>.<z>.mcc` files are not read (they count as
  `failed`). Rare; add if a real world needs it.
- `BlockId` is `u16` (65 536 states). Enough for vanilla; revisit for heavily modded worlds.
- Item components (custom model data, dyed colours, …) aren't read; item models that depend
  on them will show their default look. (Default: id and count only for M4.)
- Inline painting variants (a compound instead of an id) aren't supported. (Default: `None`,
  drawn as nothing; revisit if worlds use them.)
- The rule for missing sky arrays in sections that hold blocks is inferred from the test
  saves (the documented rule contradicts them). A uniformly lit section made only of glass,
  or a fully dark all-air cave section under an open column, would read wrong. (Default:
  keep; check against the game when BSL renders the test saves, task 9.)
- `light(pos)` walks a small `BTreeMap` per lookup; meshing calls it per face. (Default:
  keep until meshing times show it.)
