# Big worlds and far terrain (M8)

## Purpose

Open large maps without running out of memory, with the terrain beyond the loaded blocks
still visible. Three parts work together:

- **Detail area:** the selection loaded block by block, as today.
- **Far area:** a much larger square around the same centre, loaded only as a coarse
  heightfield and drawn by every engine (LOD, "level of detail").
- **Memory budget:** an estimate before each load that keeps the detail area small enough
  to fit, and one copy of the geometry per engine in use.

Decisions: ADR 0019 (far-terrain shape), ADR 0020 (memory budget and what each engine
holds). Tasks: [roadmap.md → M8](../roadmap.md#m8-big-worlds-done).

## Status

**Working** (M8 closed on 2026-12-01). Built, by M8 task:

| Task | What | Where |
|---|---|---|
| 1 | `m8_big_world` benchmark, bytes per structure | "Measurements" |
| 2a | One geometry copy per engine in use | "Memory budget and residency" |
| 2b | Parallel chunk reading | [world.md → Loading](world.md#loading) |
| 2c | 44-byte shader-pack vertices, streamed pack upload | [shader-packs.md → Geometry](shader-packs.md#geometry-m5-task-5-working) |
| 3 | Memory budget and estimate | "Memory budget and residency" |
| 4 | Far-terrain data (`aktis_world::lod`) | "Far-terrain data" |
| 5 | Far-terrain colours (`aktis_render::lod::LodPalette`) | "Far-terrain colours" |
| 6 | Preview far terrain; Detail radius / Far radius, `--far-radius`, `far_radius` | "Preview far terrain", "Settings" |
| 7 | Path-tracer far terrain | [path-tracer.md → Far terrain](path-tracer.md#far-terrain-far-m8-task-7-working) |
| 8 | Shader-pack far terrain through Distant Horizons programs | [shader-packs.md → Distant Horizons](shader-packs.md#distant-horizons-m8-task-8-working) |
| 9 | Re-centring on the camera | "Re-centring" |
| 10 | Final numbers, smoke-test rows | "M8 results", [testing.md](../dev/testing.md) |

Packs without `dh_terrain` show no far terrain (as agreed for task 8). Not yet checked on
Windows. Since M22 task 5 live reload also watches the far area's region headers and swaps
far chunks the game saved into the far terrain (`World::reload_far`; see
[app.md → Live reload](app.md#live-reload-m10-task-7-chunk-by-chunk-since-m22-task-5)):
each engine holding far geometry gets it built again whole on the reload worker, and a
shader pack's Distant Horizons mesh (which covers the detail area) also when detail chunks
change. Since M18 task 2 the detail area can be a chunk set ("Around a chunk set" below).
Since M22 task 4 far columns in rings L0–L2 keep up to three air gaps under their ground
(overhangs, arches, cave mouths, the air under canopies), and every engine draws the solid
spans between them ("Spans" below, [ADR 0052](../decisions/0052-far-terrain-spans.md)).

## Design

### Areas

```text
┌──────────────────── far radius (default 64 chunks) ───────────────────┐
│ L4 … L2 (16 … 4 blocks per column)                                    │
│        ┌─────────────────── L1 (2 blocks per column) ──────┐          │
│        │        ┌───────── L0 (1 block per column) ─┐      │          │
│        │        │        ┌─────────────────┐        │      │          │
│        │        │        │ detail radius D │        │      │          │
│        │        │        │ (every block)   │        │      │          │
│        │        │        └─────────────────┘        │      │          │
│        │        └───────────────────────────────────┘      │          │
│        └───────────────────────────────────────────────────┘          │
└───────────────────────────────────────────────────────────────────────┘
```

Both areas are squares of whole chunks around one centre (the selection's centre).
Distances below are Chebyshev distances in chunks from the centre chunk (`d`), with the
detail radius `D`.

| Area | Chunks | Holds |
|---|---|---|
| Detail | `d ≤ D` | Every block (`BlockGrid`), meshed and drawn as today |
| Far, level `n` (0–4) | `D < d ≤ far radius`, level by the table below | One column per `2ⁿ × 2ⁿ` blocks |

Far levels (kept after the task 6 screenshots): each level is twice as
coarse and covers a ring twice as wide as the one inside it, so the on-screen size of a
column stays roughly the same.

| Level | Blocks per column | Columns per chunk | Ring (`d`) |
|---|---|---|---|
| L0 | 1 | 256 | `D` + 1 … `D` + 16 |
| L1 | 2 | 64 | … `D` + 48 |
| L2 | 4 | 16 | … `D` + 112 |
| L3 | 8 | 4 | … `D` + 240 |
| L4 | 16 | 1 | … far radius |

**Around a chunk set** (M18 task 2, [ADR 0038](../decisions/0038-chunk-sets.md)): the far
square is centred on the set's bounding-box centre chunk with no detail radius (`D` = −1,
so levels count from the centre: L0 out to 15 chunks), and the set's chunks are left out
(`World::load_far_around`). Chunks inside the bounding box but not in the set are far
terrain. `FarTerrain` keeps the set: `in_detail(cx, cz)` is true within `D` or in the set,
and the preview's far mesh uses it where far water meets the detail area. Next to a set
wider than about 32 chunks, far terrain starts one level coarser than next to a square of
that size. Re-centring is off for a set.

The preview and the path tracer never draw far terrain inside the detail area, so the two
never overlap; at the edge, far columns start exactly where the detail area's blocks end.
Shader packs also get far columns under the detail area, because packs hide their
Distant Horizons terrain only where vanilla terrain covers it (task 8).

### Far-terrain data (`aktis_world::lod`, task 4, working)

```text
FarArea { center, detail_radius, far_radius }      far chunks: detail_radius < d ≤ far_radius
world.load_far(dim, &area, grid.states_mut(), progress) → (FarTerrain, FarStats)
far.chunks()  → [FarChunk { cx, cz, level }] sorted by (cx, cz)
far.columns(&chunk) / far.get(cx, cz)  → side(level)² columns, row by row (z · side + x)
```

`level_for_offset(d − D)` gives the ring's level (table under "Areas"); `detail_radius` −1
means no detail area. Chunks that are missing, not fully generated or unreadable are gaps
(counted in `FarStats`). All columns live in one list (10 bytes each, plus 16 bytes per
chunk), so L4 chunks don't each carry a `Vec`.

One `Column` per far column:

| Field | Type | Meaning |
|---|---|---|
| `top` | `i16` | Highest block that stops motion (`MOTION_BLOCKING`: solid blocks, leaves, water) |
| `state` | `BlockId` | The block at `top` (interned in the same `BlockStates` as the detail grid) |
| `floor` | `i16` | Top of the ground under water (`OCEAN_FLOOR`); equals `top` without water |
| `floor_state` | `BlockId` | The block at `floor` (`AIR` when equal to `top`) |
| `biome` | `BiomeId` | The biome cell at `top` (M10; interned in the detail grid's `Biomes`; plains when unknown) |

10 bytes per column (8 before M10). The far area at the defaults (D 8, far 64) is about
1.3 M columns (~13 MB) on a fully generated map; far radius 512 is about 3.4 M columns
(~34 MB). A column
without blocks (heightmap 0) is `Column::EMPTY` (`top` = `i16::MIN`). A column is wet when
`floor < top`; when `OCEAN_FLOOR` is 0 or not below the top (only water down to the
bottom), it's dry: `floor = top`, `floor_state = AIR`.

**Reading** (cheap, without decoding the whole chunk):

- Chunks with `Status = minecraft:full` only, as for the detail area.
- `Heightmaps` in the chunk NBT: long arrays of 256 values, `⌈log2(height + 1)⌉` bits each
  (9 bits for −64…319), no spanning across longs (7 values per long, 37 longs), index
  `z·16 + x`. A value is the highest block's y − `min_y` + 1 (0 = no block). Checked in the
  `Test` save (2026-11-30): all four maps (`WORLD_SURFACE`, `MOTION_BLOCKING`,
  `MOTION_BLOCKING_NO_LEAVES`, `OCEAN_FLOOR`) are present; an ocean chunk reads water top
  62 over a floor at 47–55.
- `min_y` is the chunk's `yPos` × 16 (lowest section without it); the bits per value
  follow from the array's length, so other heights work too.
- The block at `top` and `floor`: the NBT is parsed borrowing the packed data, and only the
  two entries are read from their sections (the palettes are still parsed).
- No `Heightmaps` (older or edited saves): the sections are unpacked and each column
  scanned downwards: `top` = highest non-air block, `floor` = highest block under it that
  isn't water, lava or a bubble column. This approximates the heightmaps, which also skip
  plants and other blocks that don't stop motion (counted in `FarStats::from_blocks`).
- Regions in parallel (`rayon`), each region's chunks one after another (a missing region
  file costs nothing per chunk). Each chunk collects its few states in a local palette;
  merging interns them in region order into the caller's `BlockStates`, so ids don't
  depend on thread timing. Coarser levels keep the **highest** column of each `2ⁿ × 2ⁿ`
  block (hills and trees keep their silhouette) and its states; ties keep the first.
- **No disk cache:** the whole `Test` save reads in 0.13 s (threshold 5 s).

Measured (release, M5 Max, 2026-12-01; `lod_real.rs`):

| Save, area | Far chunks read | Columns | Memory | Time |
|---|---|---|---|---|
| `Test` whole save (centre −512, 512; no detail; far 64) | 6 820 | 612 k (L0 246 k, L1 364 k, L2 3 k) | 4.8 MiB | 0.13–0.14 s |
| `Test` around spawn, D 8, far 64 | 6 531 | 823 k (L0 541 k, L1 283 k) | 6.4 MiB | 0.12–0.13 s |
| `Test` around spawn, D 8, far 512 (1.05 M chunks, mostly empty) | 6 531 | 823 k | 6.4 MiB | 0.22 s (1.14 s before skipping missing region files) |

Checked against the full block grid: within radius 15 of spawn every level-0 column's top
and floor block equals the grid's block there, and no column's top lies above the grid's
highest block: `Test` 246 016 columns (117 163 wet), `Test2` 246 016 (21 498 wet),
0 mismatches. 8–53 % of columns have non-blocking blocks (grass, flowers, snow) above their
top, as `MOTION_BLOCKING` intends.

Each column keeps the biome at its top block (M10 task 4; one biome, unblended).

#### Spans (M22 task 4, working; [ADR 0052](../decisions/0052-far-terrain-spans.md))

```text
far.gaps(&chunk) → [Gap { column, hi, lo, roof, ground }]   by column, from the top down
far.column_gaps(&chunk, i)                                    one column's (0–3)
aktis_render::lod::spans(&column, gaps, &palette) → Spans     the boxes engines draw
```

A `Gap` (10 bytes) is air from block `hi` down to block `lo` under a column's ground
(`floor`); `roof` is the block over it, `ground` the block under it (`AIR`: the gap reaches
the bottom of the world). Gaps cut the column's box into **spans**: the first from the
surface down to the first gap, one more under each gap with ground, the lowest down to y −64.

| Rule | |
|---|---|
| Levels | L0–L2 (`GAP_LEVEL`); L3 and L4 stay a heightfield. The overview map reads no gaps |
| Open blocks | Air, and blocks that don't stop motion: plants, crops, vines, torches, signs, banners, buttons, pressure plates, rails, redstone wire, ladders, snow layers, cobwebs, fire (`is_open`, a name list approximating `MOTION_BLOCKING`). Fluids, leaves and every other block are solid, so the top span matches the heightmap |
| Reading | Sections from the bottom up to the chunk's highest ground are classified per palette entry (a section without an open entry isn't unpacked); each level-0 column is scanned down from its ground for runs of open blocks |
| Seen gaps only (maintainer, task 4) | A flood fill through open cells under the grounds, seeded beside every column whose ground lies lower (open sky or water there), within the chunk: gaps it doesn't reach are dropped. Enclosed caves would otherwise make 4.4× the far quads on `Test` without changing a pixel from the surface (three views: 0.00 % differ); an opening that lies only in the next chunk is dropped too |
| Coarser levels | A `2ⁿ × 2ⁿ` cell is open where all its columns are (above its own ground a column counts as open), under the highest column's ground; gaps lower than `2ⁿ` blocks are filled. Roof and ground blocks come from the column whose gap or ground bounds the gap |
| Cap | The first three gaps from the top (`MAX_GAPS`): four spans; below the third the column is solid to the bottom |
| Detail blocks | `GridScan` finds the same gaps from a `BlockGrid` (chunks leaving the detail area, shader packs' far terrain under it) |
| Moves | `coarsen` merges a finer level's kept gaps the same way; under a member's fourth span a coarse gap may be missing (a fresh read sees every gap) |

`Test` around spawn, D 8 (release, M5 Max, 2026-12-10; `lod_real.rs`): 72 921 gaps (L0 53 k
in 50 k of 541 k columns, L1 20 k in 18 k of 283 k), 8.7 MiB instead of 6.4 MiB, read in
0.25–0.28 s instead of 0.12–0.13 s at far radius 64–128 (every L0–L2 chunk's sections are
decoded now). `Test2` (snowy spruce forest), far 64: 90 k gaps in 59 k of 388 k columns,
0.17 s.

### Far-terrain colours (`aktis_render::lod`, task 5, working)

`LodPalette::build_for(&mesh_assets, &states)`: one linear RGB colour per block state
(`color(id)`), from the same `MeshAssets` the detail area meshes with. Since M10 each colour
is kept as an untinted share plus a tinted share and its `TintKind`; `color_in(id, biome)`
multiplies the tinted share by the biome's colour (from `MeshAssets::biomes()`, unblended;
swamp grass is the mean of its two greens), and `water_tint(biome)` gives the biome's
water tint. All engines' far terrain (preview mesh, path-tracer far field, shader-pack far
vertices) colours columns with `color_in(state, column.biome)`; merged runs need equal
colours. `color(id)` is the plains colour.

| State | Colour |
|---|---|
| A model with up-facing quads | Mean of the **topmost** up-facing quads' textures (first weighted choice of each part; a carpet or slab top wins over what's under it), coverage-weighted by alpha, averaged in linear space, × the state's tint on tinted quads |
| `snowy=true` (grass block, podzol, mycelium) | The snow texture's mean, else `LodPalette::SNOW`: their top is hidden under a snow layer, which doesn't stop motion, so the heightmap points at the block below it |
| No up-facing quad, waterlogged (seagrass, kelp) | Water |
| No up-facing quad otherwise (torches, signs) | The same mean over all its quads |
| Water, lava (no model geometry) | The still texture's mean × the fluid's tint (water: plains blue) |
| No model, no usable texture, air | `LodPalette::GREY` (sRGB 128) |

`light(id)` (M22 task 6) is each state's light level for far lights in the path tracer:
the state's own level, lava's 15, or a model element's `light_emission`, whichever is
brightest (`with_light` sets them for generated palettes).

Means use the full texture (not the quad's UV rectangle) at mip 0, skipping the
missing-texture layer, once per layer. Building takes 0.1–0.2 ms for the ~80–200 states of the
test saves' far terrain.

Real saves (`lod_palette_real.rs`, 26.3 jar, far radius 32 around spawn), sRGB of the most
common column blocks:

| `Test` | | `Test2` | |
|---|---|---|---|
| water 35 % | `#29509F` | ice 28 % | `#92B8FE` |
| grass block 20 % | `#526D30` | snowy grass block 26 % | `#F9FEFE` (snow; `#959595` before the snow rule) |
| sand 16 % | `#DBD0A4` | water 9 % | `#29509F` |
| gravel 15 % | `#858180` | spruce leaves 13 % | `#2E4C2E` |
| dirt 4 % | `#8A6346` | snow block 4 % | `#F9FEFE` |
| oak / birch leaves 4 % | `#426217` / `#3F5428` | stone 0.5 % | `#7E7E7E` |

Only chests stay grey (drawn in code, ~0.0003 % of columns).

### Engines

| Engine | Far terrain (task) | How |
|---|---|---|
| Preview | Task 6 (**working**) | Columns meshed as boxes, one per span since M22 task 4 (see "Preview far terrain"): a top face per span, undersides over gaps, and side walls where the neighbours leave a span's side open, flat-shaded with the palette colour and the preview's face brightness, sun and fog. Own 12-byte vertex format (tile-local position, colour, direction), not the 16-byte block vertex, whose positions only reach 16 blocks past a section. Water columns: an opaque top at the floor and a translucent surface at the detail area's water height |
| Path tracer | Task 7 (**working**) | The heightfield in one storage buffer with max tops per chunk and per 8 × 8 chunks (a max pyramid; the minimum is always the −64 bottom, so it isn't stored), walked after the near quad grid by every ray, shadow rays included; since M22 task 4 each column's spans (its gap records) are tested in its cell (see [path-tracer.md → Far terrain](path-tracer.md#far-terrain-far-m8-task-7-working)). Diffuse with the palette colour; water as a flat surface with the water material's Fresnel and absorption over the floor. No LabPBR maps or block light far away |
| Shader packs | Task 8 (**working**) | Packs with `dh_terrain` (and `dh_water`) get the far columns (the preview's far quads, spans and undersides included) through those programs, as Iris does for Distant Horizons: `DISTANT_HORIZONS` defined for every program, per-vertex colour, `dhMaterialId` (`DH_BLOCK_*`), the `dh*` uniforms and depth textures, the far columns under the detail area too (see [shader-packs.md → Distant Horizons](shader-packs.md#distant-horizons-m8-task-8-working)). Packs without `dh_terrain` show none (maintainer, task 8: the `gbuffers_terrain` fallback was dropped; the projection's far plane would clip it) |

The shader packs' `far` stays the detail distance; `dhRenderDistance` is the far radius in
blocks. Fog and the packs' border fog then fade at the far edge instead of the detail edge.

### Preview far terrain (`aktis_render::lod::mesh_far`, task 6, working)

```text
LodPalette::build_for(&assets, grid.states()) → mesh_far(&far, &palette) → FarMesh { tiles }
preview.upload_far(gpu, &far_mesh, world_mesh.origin)     drawn until clear_far / clear_world
```

| Piece | Rule |
|---|---|
| Tops | One per column at its surface (+1: block top), merged along x within a chunk row when height and block are equal |
| Walls | On each side, every part of each span that not all neighbours along that edge cover with their spans (a coarse cell next to finer ones looks at each of them); without gaps that is from the surface down to the **lowest** neighbour. Neighbours that aren't far terrain (the detail area, missing or not fully generated chunks, beyond the far radius) cover nothing, so walls reach y −64 and no gap shows. Coloured like the span's top |
| Spans (M22 task 4) | Each span below the first gets a top face (the gap's ground block), each span over a gap an underside (direction 0, the gap's roof block); not merged |
| Water | Columns whose top block holds water and lies above their floor: an opaque top at the floor, a translucent surface (alpha 190) at the top, and translucent sides down to the floor where the neighbouring far terrain is lower, missing or past the far radius, never towards the detail area (its water continues there). Water vertices carry `SURFACE_FLAG`: the shader lowers them 114/1024 block, to the source height the detail mesh stores (8/9 rounded to 1/1024), so the two water surfaces are one plane |
| Lava and other wet tops | Drawn opaque at their top |
| Vertex (12 B) | `Uint16x4` x, z in blocks from the tile corner (0–512), y + 2048, direction (+ 8 = surface flag); `Unorm8x4` sRGB colour and alpha |
| Tiles | One per region (32 × 32 chunks): positions fit in 16 bits, and the preview draws one instance per tile (14 tiles at far radius 128, ~1 100 at 512) instead of one per chunk |
| Drawing | `vs_far` / `fs_far` in `preview.wgsl`: the preview's face brightness × (0.6 + 0.4 sun), fog as for blocks. Order: detail opaque, detail cutout, far opaque, far water, the water plane (M13), detail translucent; reverse-Z with an infinite far plane, so no far-plane clipping |
| Chunk mask (M13) | `FarMesh::chunks` (`ChunkMask`): one byte per chunk of the far square, 1 where the chunk has columns; the preview uploads it so the water plane's "outside only" hides over far terrain. Far water also gets the wave shading (render-core.md → "Water in the preview") |
| Detail mesh edge | Water corners no longer count cells past the selection's sides as open air (they made boundary water dip to ~0.81 block and left a seam against far water); those cells are ignored now, for every engine |

`Test` around spawn, detail 8, far 128 (release, M5 Max, 2026-12-01): 823 k columns in
142 ms, 839 k far quads (1.0 per column) meshed in 218 ms, 38 MiB on the CPU until the
upload, 43 MiB on the GPU; the frame at 1280×720 takes ~3.0 ms instead of ~2.7 ms. The app
peaked at 1.4 GB with the Preview engine (estimate 2.1 GB).

Memory estimate (task 3's budget): each saved chunk of a far ring adds its level's columns
× the costliest engine's bytes per column (`budget::far_per_column`): Preview 200 B (the
column and its gaps, the CPU mesh before upload and the GPU mesh, 1.5–1.9 quads of 48 B per
column measured on `Test` and `Test2` since M22 task 4, 1.05–1.18 before), Path Tracer
260 B (plus its packed column, gap word, light word, gap records and light source, task 7,
M22 tasks 4 and 6), Shader Pack 770 B (the far pack vertices on the CPU until upload and on
the GPU, task 8).

Far quads with spans (release, 2026-12-10; `lod_palette_real.rs` meshes the same columns with
and without their gaps):

| Save, far radius | Quads per column | CPU mesh | Mesh time |
|---|---|---|---|
| `Test`, 32 | 1.45 (1.12 without gaps) | 31.5 MiB (73 B per column) | 269 ms (244 ms) |
| `Test`, 128 | 1.52 (1.18) | 45.0 MiB (76 B) | 392 ms (354 ms) |
| `Test2`, 64 | 1.86 (1.06) | 26.6 MiB (93 B) | 133 ms (108 ms) |
| `Test`, 128, every gap kept (as first agreed) | 5.11 | 151 MiB (256 B) | 624 ms |

Preview screenshots from three surface cameras on `Test` (far 64, not committed): the gaps
change 0.3–1.9 % of pixels against the heightfield, and keeping every gap instead of only
the reached ones changes none. The detail radius shrinks for the budget; the far
terrain stays (and grows inwards as the detail radius shrinks).

Screenshots at far radius 128 on `Test` (`preview_real.rs` with `AKTIS_TEST_FAR=128`) were
checked by eye: forest edges run into the far columns, coasts and ocean floors show under
the water, and no seam shows at the detail edge after the water fixes above. They aren't
committed (they show Mojang textures).

### Memory budget and residency (ADR 0020; tasks 1, 2a, 3)

What each part holds after a load (task 2a **Working**, details in
[app.md → Engine geometry](app.md#engine-geometry-m8-task-2a-adr-0020)):

| Data | Before M8 | Now |
|---|---|---|
| `BlockGrid` (detail) | CPU, kept | CPU, kept (source for re-meshing and Apply) |
| `WorldMesh` (CPU) | Kept for shader-pack builds | Kept whatever the engine since M22 task 5 (ADR 0051): every engine's geometry is derived from it chunk by chunk, and a live reload swaps chunks in; growth slack trimmed (100 → 70 bytes per quad). M8 to M21 built it only for the engines in use and dropped it after the uploads |
| Preview vertex buffers | Always | While the Preview or Path Tracer engine is in use (the path tracer shows the preview while moving) |
| Path tracer quads + quad grid | Always | Only while the Path Tracer engine is in use |
| Shader-pack geometry | Kept after the first build | Only while the Shader Pack engine is in use (compiled programs kept) |
| Far columns | — | CPU `FarTerrain` (10 bytes per column, kept for re-meshing and engine switches), plus each engine's far data while that engine is in use (preview far mesh, path-tracer far field, shader-pack far vertices) |

"In use" includes the render queue's current job's engine. Switching engine costs an
upload or a build from the kept mesh, at radius 64: Path Tracer ~1.3 s (quad grid 0.4 s,
uploads 0.9 s), shader pack ~2.8 s (M8, with re-meshing: ~3 s and ~6 s).

**Budget** (task 3, **Working**; details in
[app.md → Memory budget](app.md#memory-budget-m8-task-3-adr-0020)): Project panel → Memory
budget, *Auto* = 50 % of system RAM (`sysinfo`), or a whole number of GB; also
`memory_budget_gb` in project files and `--memory-budget`. Before a load the app counts the
save's chunks within each radius from region headers (no chunk is decompressed) and
estimates the load's **peak** for the costliest engine in use: 1.66 GiB fixed plus a cost per
saved chunk. Over budget, the detail radius shrinks to the largest that fits, and the app
says so ("Detail radius lowered from 64 to 21 to fit the 4.0 GB memory budget."; the Project
panel warns before Load). The far terrain adds its own estimate (task 6, see "Preview far
terrain") and is kept when the detail radius shrinks. GPU allocation
failures are caught (wgpu out-of-memory scopes): the engine that failed is disabled with a
message.

#### Memory budget measurements (task 3)

The app's peak footprint (`footprint` every 0.5 s, release, `Test` around spawn, 128 px
textures, BSL, M5 Max 64 GB, 2026-12-01) at fixed radii, unlimited budget:

| Engine | Radius 0 (1 chunk) | Radius 16 (1 089) | Radius 32 (4 225) |
|---|---|---|---|
| Preview | 0.98 GB | 2.09 GB | 2.38 GB |
| Path Tracer | 0.93 GB | 3.29 GB | 7.93 GB |
| Shader Pack | 1.14 GB | 2.96 GB | 6.76 GB |

Fitted (the estimate covers every point, and the benchmark's 11.5 GiB at radius 64):
`FIXED_BYTES` 1 700 MiB, per saved chunk Preview 600 KiB, Path Tracer 1 450 KiB, Shader
Pack 1 180 KiB. The first try, built from the benchmark's per-structure bytes (fixed
512 MiB, 1 010 KiB per chunk for shader packs), let BSL peak at 4.78 GB under a 4 GB
budget: the app holds more than the benchmark (window, pack targets and pipelines, the
world mesh's growth while meshing).

**M22 task 5 (ADR 0051): the CPU keeps the mesh.** `m8_big_world` again (radius 64,
6 820 chunks, 26.3 M quads, BSL, M5 Max, 2026-12-08), after the quad grid became chunk by
chunk and its build went batch by batch (`BUILD_BATCH` 256 columns):

| `m8_big_world`, radius 64 | M8 (after task 2c) | M22 task 5 |
|---|---|---|
| Quad grid build | 0.67 s, +2.8 GiB footprint | 0.38 s, +2.0 GiB (+4.4 GiB before batching) |
| Process peak (the path-tracer upload) | 11.5 GiB | 11.9 GiB |
| Steady: Path Tracer engine | 4.2–4.3 GiB | 9.7 GiB (mesh 1.7 GiB kept; malloc still holds the freed quad grid) |
| Steady: Shader Pack engine | 5.5–5.6 GiB | 7.6 GiB (mesh kept) |
| Shader-pack build | 4.8–5.2 s (meshing included) | 2.8 s (from the kept mesh) |

Per loaded chunk: grid 80 KiB, mesh 268, quad grid 259, preview 265, path tracer 291, pack
vertices 706. The budget's costs went up by the measured growth: Path Tracer 1 450 → 1 500
KiB, Shader Pack 1 180 → 1 500 KiB (the mesh is no longer freed as the pack geometry
streams); Preview stays at 600 (its peak already held the mesh). The app's own footprint
wasn't measured again (open question).

With the fitted costs (M8), radius 64 requested on `Test`:

| Engine | Budget | Radius loaded | Saved chunks | Estimate | Peak measured |
|---|---|---|---|---|---|
| Shader Pack | 4 GB | 20 | 1 681 | 3.8 GB | 3.51 GB |
| Shader Pack | 8 GB | 35 | 5 041 | 7.9 GB | 7.54 GB |
| Path Tracer | 4 GB | 18 | 1 369 | 3.8 GB | 3.08 GB |
| Path Tracer | 8 GB | 31 | 3 969 | 7.7 GB | 7.22 GB |

Counting the rings takes 0.7 ms at radius 64. Saved chunks include ones that aren't fully
generated (`Test` has 11 095 saved, 6 820 full within radius 64), so sparse saves are
estimated on the safe side.

### Re-centring (task 9, working; chunk streaming since M22 task 2)

When the camera's chunk is more than `SLIDE_SLACK` = 1 chunk (Chebyshev) from the detail
centre's chunk (`loader::recentre_target`; `max(D / 2, 2)` chunks before M22 task 2), the
app slides the detail area to the camera's block x, z in the background, keeping the radius
it loaded with and the camera. The detail square keeps radius D round the camera, so the
area streams: a slide fires when the camera is two chunks out, so it moves the square two
chunks, reading two rows of 2D + 1 chunks and dropping the two far rows. One slide runs at a
time; the next one goes to wherever the camera is then. Since M22
task 1 the move keeps the overlap: the chunks both areas cover keep their blocks and their
geometry in every engine; only entering chunks are read, and leaving ones are freed. Far
terrain reads only the chunks that enter the far square or want a finer level; coarser
levels come from the columns in hand and chunks leaving the detail area from their blocks
(`World::move_far`). The far geometry is built again whole. Details of the patch and when it
falls back to a rebuild from the moved blocks: [app.md → Re-centring](app.md). The old world
stays on screen until the move is swapped in. No
re-centring while a load runs, while playing back, while the render queue or a job runs, or
with a custom Centre in the Project panel (the user chose the area); worlds loaded with
the Spawn centre, and worlds already re-centred, follow the camera. A failed re-centring load
isn't retried until the camera reaches another chunk. The Loaded box shows the actual centre
("…, … (follows the camera)"). Render jobs keep their own fixed detail and far areas
(deterministic) unless the job has Follow camera on (`[output] follow_camera`, M22 task
2): then each frame's area is centred on that frame's camera chunk with no slack, and the
world moves before the frame (in the app with a move, on the command line with a fresh load
round the chunk), so a frame depends only on its own camera.

A slide whose blocks need new textures (a new block, sign text, a banner or a head) grows
the engines' texture array in place since M22 task 2: new layers are appended, so the kept
geometry's layer numbers stay valid, and the engines upload only the new array
(`TextureArray::extended`). It rebuilds only when the layers would get bigger, LabPBR maps
appear, or the array passes the GPU's layer limit.

Flight east across `Test` (detail 8, far 128, preview geometry, release, M5 Max;
`real_world_recentring_flight`): a re-centre every 80 blocks (5 chunks).

| | Before (full load, 2026-12-01) | M22 task 1 (2026-12-08) |
|---|---|---|
| Worker time | 0.38–0.46 s (0.49–0.60 s on 2026-12-08, Hide caves on) | 0.33–0.47 s |
| Chunks read | 289 detail, all far chunks | 85 detail (the entering columns), ~3 300 far |
| Re-meshed | every chunk | 208–374 columns (entering, leaving, the ring, and cave views that changed) |
| Main thread | whole upload (preview ~20 ms; a shader pack rebuilds its world geometry, ~1 s; the path tracer its quad grid) | the swapped chunks only |

Chunk streaming (M22 task 2, 2026-12-08; `real_world_streaming_flight`, `Test`, detail 8,
far 128, preview geometry, release, M5 Max): 2 000 blocks east of spawn in 4-block steps.

| | Value |
|---|---|
| Slides | 62 (one every 32 blocks), 0 rebuilt: the texture array grew from 260 to 269 layers in place |
| Worker time per slide | 0.32–0.40 s while both rows are saved, 0.08–0.30 s past the save's edge; 0.20 s on average |
| Chunks read per slide | 34 detail (two rows of 17), 1 320 far |
| Process memory (macOS footprint) | 280–540 MiB, peak 542 MiB; the budget's estimate for the area is 1 994 MiB |

With far spans (M22 task 4, 2026-12-10, same flight): 62 slides, 0 rebuilt (260 → 288
layers); 0.59–0.65 s per slide while both rows are saved (every entering far chunk's
sections are decoded, and the far mesh has more quads), 0.12–0.35 s past the save's edge,
0.35 s on average; peak 548 MiB against an estimate of 2 077 MiB.

Two of the eight moves rebuilt instead: their entering chunks brought block textures the
array lacked (raw iron, sand…), so the engines' texture arrays changed (0.58–0.63 s, like a
full load). The far geometry, built again whole on every move, is now the largest part.

### Settings

| Where | Setting | Default |
|---|---|---|
| Project panel | Detail radius (was Radius) | 8 chunks (0–128) |
| Project panel | Far radius | 64 chunks (0 = off, up to 512); saved with the app |
| Project panel | Estimate | Chunks (in the square and saved) and the peak GB of the detail area plus the far terrain ("peak ≈ 2.1 GB (far terrain 0.2 GB) of 34 GB") |
| Project panel | Memory budget | Auto (50 % of RAM) |
| CLI | `--radius` (detail), `--far-radius` (0–512; default the panel's), `--memory-budget` | as above |
| Project file | `[world] radius`, `far_radius`, `memory_budget_gb` | see [scene.md → Project file](scene.md#project-file) |

### Measurements

Benchmark `m8_big_world` (task 1; `aktis-app/src/loader/bench.rs`, how to run it is in
[testing.md](../dev/testing.md)) runs the app's load stage by stage and samples the
process footprint (macOS `footprint`: `phys_footprint`, split into malloc and GPU, plus
its peak) after each step. `Test` save, Apple M5 Max 64 GB, release, BSL, 2026-11-30.
Two runs each agreed within 1 % on steady and peak footprint and within 8 % on stage
times.

**The `Test` save holds 6 820 fully generated chunks.** Radius 64 around spawn already
reads all of them: centring on the middle of its regions (`AKTIS_TEST_CENTER=-512,512`)
loads the same 6 820. Radius 128 can't load more here.

Cost per loaded chunk (the same at radius 8, 32 and 64):

| Structure | KiB per chunk | Bytes per quad | Kept after a load (today) |
|---|---|---|---|
| Block grid + light | 78 | 21 | Yes (CPU) |
| Mesh | 376 | 100 (70 used; the rest is `Vec` growth slack) | Yes (CPU, for shader-pack builds) |
| Quad grid | 257 | 68 | No (freed after the path-tracer upload) |
| Preview | 242 | 64 | Yes (GPU) |
| Path tracer | 259 | 69 | Yes (GPU) |
| Shader pack (vertices, 52 bytes each; 44 since task 2c: 663 KiB, 176 B) | 785 | 209 | Yes (GPU) |

Radius 64 (6 820 chunks, 26.3 M quads), run 2:

| Step | Time | Made | Footprint | Malloc | GPU | Peak |
|---|---|---|---|---|---|---|
| Start (GPU device open) | | | 0.1 GiB | 0.0 | 0.1 | 0.1 |
| Chunks → block grid | 0.69 s | 0.5 GiB | 0.5 | 0.5 | 0.0 | 0.6 |
| Assets | 0.03 s | 8 MiB | 0.6 | 0.6 | 0.0 | 0.6 |
| Mesh | 2.12 s | 2.4 GiB | 2.8 | 2.8 | 0.0 | 2.8 |
| Quad grid | 0.67 s | 1.7 GiB | 5.6 | 5.6 | 0.0 | 5.6 |
| Preview upload | 0.20 s | 1.6 GiB | 7.7 | 5.9 | 1.7 | 9.2 |
| Path-tracer upload | 0.20 s | 1.7 GiB | 9.4 | 5.9 | 3.4 | 11.0 |
| Shader-pack geometry | 3.88 s | 5.1 GiB | 13.3 | 3.9 | 9.4 | **21.6** |
| **Steady** (as the app) | | | **12.4** | 3.9 | 8.5 | 21.6 |
| Free shader pack, preview, path tracer | | | 4.0 | 3.9 | 0.2 | |
| Free mesh, assets, grid | | | 0.2 | 0.1 | 0.0 | |

(The table is in GiB. Radius 32: steady 9.5–9.6 GiB, peak 15.4 GiB. Without a shader pack
at radius 64: steady 9.3 GiB, peak 11.0 GiB.)

**Where the memory goes**

- **Steady 12.4 GiB** = CPU 3.9 GiB (grid 0.5 + mesh 2.4 + ~1 of malloc-held free space)
  + GPU 8.5 GiB (shader pack 5.1 + path tracer 1.7 + preview 1.6 + device and textures).
  The shader pack's 52-byte vertices are the largest item, 3.2× the preview's.
- **Peak − steady (~9 GiB) is the shader-pack build:**
  - the CPU `PackMesh` (5.1 GiB);
  - `upload_world` collecting each pass into one more `Vec` (up to the solid pass, ~3.5 GiB);
  - the new GPU buffers (5.1 GiB) and the driver's transient upload copies, all alive at
    once.

  The same pattern, smaller, happens earlier: GPU use briefly reaches about twice the
  uploaded size during the preview and path-tracer uploads, and the quad-grid build adds
  ~1.2 GiB of temporaries on top of its 1.7 GiB.
- **The allocator keeps freed memory only briefly.** After freeing the quad grid, malloc's
  footprint stays put until the next large allocation reuses it. After freeing everything,
  the footprint returns to 0.2 GiB at radius 64 (0.6–0.7 GiB at radius 32). So retention
  doesn't explain the gap.
- GPU memory comes back a moment after it's freed (Metal releases buffers asynchronously),
  so a "free" row can show memory that the previous step released.

**After task 2a** (one copy per engine, mesh slack trimmed; radius 64, BSL, same machine):

| Where | Engine | Steady | Peak | Before |
|---|---|---|---|---|
| `m8_big_world` | Path Tracer | 5.0 GiB | 11.3 GiB | 9.3 / 11.0 GiB (no shader pack) |
| `m8_big_world` | Shader Pack (after switching from the Path Tracer) | 12.8 GiB | 18.0 GiB | 12.4 / 21.6 GiB (everything kept) |
| The app (`footprint` each second) | Path Tracer | 7.0 GiB | 10.9 GiB | 14 / 20 GiB (BSL selected) |
| The app | Shader Pack (BSL) | 6.2 GiB | 14.9 GiB | 14 / 20 GiB |

Two benchmark runs agree within 1 %. The app opens radius 64 for BSL in 0.7 s plus 6.1 s of
pack geometry (before 3.6 s + 4.3 s), since the load no longer meshes for a shader pack. In
the benchmark the Shader Pack row stays high because malloc keeps ~7.6 GiB of the build's
freed temporaries (world mesh, `PackMesh`, per-pass copy) dirty: even after everything is
freed the footprint stays at 7.7 GiB. A fresh app building only for BSL doesn't show this
(steady 6.2 GiB ≈ grid + assets + 5.1 GiB of pack vertices). Task 2c's streamed upload
removes those temporaries.

**After task 2c** (44-byte pack vertices, streamed upload; radius 64, BSL, same machine,
two runs each of the committed tree and the change, back to back):

| `m8_big_world` | Before | After |
|---|---|---|
| Shader-pack build time | 5.8–7.4 s | 4.8–5.2 s |
| Pack vertices on the GPU | 5.1 GiB (785 KiB per chunk) | 4.3 GiB (663 KiB per chunk) |
| Footprint after the build | 15.0 GiB | 5.6–6.0 GiB |
| Steady: Shader Pack engine | 13.4 GiB | 5.5–5.6 GiB |
| Process peak | 18.6 GiB (the shader-pack build) | 11.5 GiB (the path-tracer upload, unchanged) |
| Footprint after freeing everything | 8.1 GiB (malloc keeps the build's temporaries) | 1.1–1.2 GiB |

The build now holds the world mesh (1.7 GiB, freed section by section) and at most one
32 MiB batch per pass on the CPU, so malloc no longer keeps gigabytes of freed
temporaries. The Path Tracer rows are unchanged (steady 4.2–4.3 GiB).

**Consequences for the next tasks:** with one engine's data kept (task 2a), steady memory at
radius 64 would be ~3.9 GiB with the path tracer (grid + preview + path tracer) and ~5.7 GiB
with a shader pack (grid + its vertices). The shader-pack build peak stays unless its
`PackMesh` and per-pass copy are streamed into the GPU buffers batch by batch. The
per-chunk costs above are the estimate's input for task 3.

Baseline before the benchmark (the real app, `footprint` sampled each second, same day):

| Radius | Chunks | Quads | Ready | BSL geometry | Footprint steady / peak |
|---|---|---|---|---|---|
| 32 | 4 217 | 16.2 M | 2.2 s | 1.9 s | 10 GB / 17 GB |
| 64 | 6 820 | 26.3 M | 3.6 s | 4.3 s | 14 GB / 20 GB |

35 % of quads lie below y 0 and 85 % below y 64. At ~1.8 MB per chunk steady (all
engines), radius 128 on a fully generated map (66 k chunks) would need ~120 GB.

### M8 results

The real app on `Test` (Apple M5 Max 64 GB, macOS, release, auto budget 34 GB,
`footprint` sampled each second, 2026-12-01). "Estimate" is the budget's peak estimate
from the log.

**Radius 64, as before M8** (detail 64, far 64, so no far terrain; BSL for Shader Pack):

| Engine | Steady | Peak | Estimate | Before M8 (BSL selected) |
|---|---|---|---|---|
| Preview | 2.8 GB | 5.3 GB | 8.6 GB | 14 GB / 20 GB |
| Path Tracer | 6.4 GB | 11.3 GB | 18 GB | 14 GB / 20 GB |
| Shader Pack (BSL) | 6.5 GB | 8.2 GB | 15 GB | 14 GB / 20 GB |

The estimates sit well above the peaks because they count every saved chunk (11 095 within
radius 64) and only 6 820 are fully generated. `m8_big_world` at radius 64 with BSL, two
runs: Path Tracer steady 5.4 GiB (malloc 2.0, GPU 3.5), peak 11.5 GiB (the path-tracer
upload); Shader Pack steady 5.3–5.4 GiB; pack build 4.7 s.

**Big world, small detail** (detail 16, far 256):

| Engine | Far data | Steady | Peak | Estimate |
|---|---|---|---|---|
| Path Tracer | 967 k columns (7.5 MiB CPU, 156 ms), preview far mesh 43 MiB, path-tracer far field 9.4 MiB | 1.4 GB | 4.1 GB | 3.6 GB |
| Shader Pack (BSL) | Same columns plus the detail area's, 171 MiB of far vertices in 1.4 s | 2.8 GB | 4.8 GB | 3.7 GB |

Both runs loaded twice: the saved timeline keyed the camera at about (−161, −123), outside
the spawn-centred detail area, so re-centring fired right after the first load (each load
under 1 s). The peaks above the estimate likely come from that: the first world's blocks
stay on the CPU while the second loads. A single load wasn't measured separately.

Far radius 256 over a map of 6 820 generated chunks shows all of it (the rest of the
square has no region files). The far data costs megabytes where the detail area costs
gigabytes, so a map can be shown far past what its blocks would fit in.

## Open questions

- Unseen cave faces: answered in M22 task 3 by a flood fill (render-core.md "Hidden
  caves"); far terrain closes the selection's sides it covers, so caves they cut are hidden.
- Discrete GPUs on Windows have their own memory, which wgpu can't query. The budget
  counts CPU and GPU bytes together. (Default: one budget; a separate GPU cap later if
  needed.)
- Far columns have no entities, and their biome tint isn't blended, so a biome edge shows
  as a step in far terrain. (Default: accept.) Overhangs and cave mouths: answered in M22
  task 4 ("Spans") for rings L0–L2; L3 and L4 stay a heightfield.
- Far gaps are kept only when open air reaches them within their chunk, so an overhang
  whose only opening lies in the next chunk is drawn solid; `is_open` is a name list, so a
  modded or new non-blocking block counts as solid. (Default: accept; flood across chunk
  edges with the neighbours' grounds if a cut overhang shows.)
- Reading L0–L2 chunks now decodes every section: about twice the far read time (0.25–0.28 s
  on `Test` instead of 0.13 s). (Default: accept; skip sections below the lowest ground
  that no open cell reaches if it matters on bigger saves.)
- Ring widths and the "highest column" rule: kept as designed after the task 6 screenshots
  (no visible step at the level boundaries at far radius 128). (Default: revisit if larger
  far radii show steps.)
- Far tops merged along x meet finer or differently merged neighbours at T-junctions, which
  can leave single-pixel cracks; none showed in the screenshots. (Default: split the merged
  tops along level and detail boundaries if they show.)
- ~~Re-centring reloads the whole detail area and far terrain, though most of it overlaps
  the old one~~: answered in M22 task 1 (see "Re-centring"); new textures grow the array in
  place since task 2. Still open: the far geometry is built again whole on every slide
  (0.1–0.4 s of worker time at far radius 128), and a grown array keeps layers no longer
  used until the next full load. (Default: accept; patch far geometry by chunk if flights
  stall at large radii.)
- ~~A world opened without a centre loads around spawn even when the timeline puts the
  shown camera elsewhere, so re-centring loads it a second time right away~~: answered in
  M20 task 4. In Video projects with an enabled, keyed camera position, a load without a
  centre, chunk set or structure (and not reusing chunks) is read around the camera at the
  playhead (`loader::keyed_centre`); queued jobs and headless renders use the camera at the
  job's in point. The stored request keeps no centre, so the world still counts as
  spawn-centred, follows the camera and matches the render queue's requests.
- Live reload rebuilds an engine's far geometry whole when far chunks change (the far
  mesh and field aren't kept chunk by chunk). (Default: accept; a far chunk is rare to
  change while the game plays near the detail area.)
- The budget's costs since M22 task 5 come from the benchmark's growth; the app's own
  peak footprint wasn't measured again. (Default: measure it with the next budget change.)
- Old project files without `far_radius` load with far terrain off, so M7 renders and queued
  jobs look as before; new projects write 64. (Default: off when missing.)
