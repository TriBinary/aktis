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
holds). Tasks: [roadmap.md → M8](../roadmap.md#m8-big-worlds-in-progress).

## Status

**Planned.** M8 design agreed with the maintainer on 2026-11-30 (all defaults). Nothing
below is built yet; each part names the M8 task that builds it.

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

Far levels (planned default, tuned with screenshots in task 6): each level is twice as
coarse and covers a ring twice as wide as the one inside it, so the on-screen size of a
column stays roughly the same.

| Level | Blocks per column | Columns per chunk | Ring (`d`) |
|---|---|---|---|
| L0 | 1 | 256 | `D` + 1 … `D` + 16 |
| L1 | 2 | 64 | … `D` + 48 |
| L2 | 4 | 16 | … `D` + 112 |
| L3 | 8 | 4 | … `D` + 240 |
| L4 | 16 | 1 | … far radius |

Far terrain is never drawn inside the detail area, so the two never overlap. At the edge,
far columns start exactly where the detail area's blocks end.

### Far-terrain data (`aktis_world::lod`, task 4)

One `Column` per far column:

| Field | Type | Meaning |
|---|---|---|
| `top` | `i16` | Highest block that stops motion (`MOTION_BLOCKING`: solid blocks, leaves, water) |
| `state` | `BlockId` | The block at `top` (interned in the same `BlockStates` as the detail grid) |
| `floor` | `i16` | Top of the ground under water (`OCEAN_FLOOR`); equals `top` without water |
| `floor_state` | `BlockId` | The block at `floor` (`AIR` when equal to `top`) |

8 bytes per column. The far area at the defaults (D 8, far 64) is about 1.3 M columns
(~10 MB); far radius 512 is about 3.4 M columns (~27 MB).

**Reading** (cheap, without decoding the whole chunk):

- Chunks with `Status = minecraft:full` only, as for the detail area.
- `Heightmaps` in the chunk NBT: long arrays of 256 values, `⌈log2(height + 1)⌉` bits each
  (9 bits for −64…319), no spanning across longs (7 values per long, 37 longs), index
  `z·16 + x`. A value is the highest block's y − `min_y` + 1 (0 = no block). Checked in the
  `Test` save (2026-11-30): all four maps (`WORLD_SURFACE`, `MOTION_BLOCKING`,
  `MOTION_BLOCKING_NO_LEAVES`, `OCEAN_FLOOR`) are present; an ocean chunk reads water top
  62 over a floor at 47–55.
- The block at `top` and `floor`: decode only the palette and data of the sections that
  hold them.
- No `Heightmaps` (older or edited saves): fall back to a full decode of the chunk and scan
  each column downwards.
- Regions in parallel (`rayon`, task 2b). Coarser levels keep the **highest** column of
  each `2ⁿ × 2ⁿ` block (hills and trees keep their silhouette) and its states.
- A disk cache for far tiles comes only if reading the whole `Test` save takes more than
  ~5 s (task 4 measures it).

Biomes aren't read (as for the detail area); tints are the fixed plains colours.

### Far-terrain colours (`aktis_render`, task 5)

`LodPalette`: one linear RGB colour per block state, the mean of its model's up-facing
texture (first weighted choice, coverage-weighted alpha), multiplied by the state's tint.
Water uses the water texture's mean times the water tint. States without an up face (or
without a model) use the mean of all their faces, else a neutral grey.

### Engines

| Engine | Far terrain (task) | How |
|---|---|---|
| Preview | Task 6 | Columns meshed as boxes: a top face per column and side walls down to each lower neighbour, flat-shaded with the palette colour and the preview's face brightness, sun and fog. Own vertex format (tile-local position, colour, direction), not the 16-byte block vertex, whose positions only reach 16 blocks past a section. Water columns: a translucent top at `top` over the floor's colour |
| Path tracer | Task 7 | The heightfield as GPU textures (heights, colours) with a min/max mip pyramid, walked after a ray leaves the near quad grid (and for shadow rays). Diffuse with the palette colour; water as a flat surface with the water material's Fresnel reflection over the floor colour. No LabPBR maps or block light far away |
| Shader packs | Task 8 | Packs with `dh_terrain` (and `dh_water`) get the far columns through those programs, as Iris does for Distant Horizons: per-vertex colour, `dhMaterialId` (`DH_BLOCK_*`), and the `dhProjection`, `dhNearPlane`, `dhFarPlane`, `dhRenderDistance` uniforms; `DISTANT_HORIZONS` is defined for them. Other packs get the columns through `gbuffers_terrain` with a white atlas texel and the colour in the vertex colour |

The shader packs' `far` stays the detail distance; `dhRenderDistance` is the far radius in
blocks. Fog and the packs' border fog then fade at the far edge instead of the detail edge.

### Memory budget and residency (ADR 0020; tasks 1, 2a, 3)

What each part holds after a load:

| Data | Today | M8 |
|---|---|---|
| `BlockGrid` (detail) | CPU, kept | CPU, kept (source for re-meshing and Apply) |
| `WorldMesh` (CPU) | Kept for shader-pack builds | Dropped after the uploads; a shader-pack build re-meshes from the grid on its worker |
| Preview vertex buffers | Always | When the Preview or Path Tracer engine is in use (the path tracer shows the preview while moving) |
| Path tracer quads + quad grid | Always | Only while the Path Tracer engine is in use; uploaded when it's first chosen |
| Shader-pack geometry | When a pack is built | Only while the Shader Pack engine is in use |
| Far columns | — | CPU (small), plus each engine's far data while that engine is in use |

Switching engine then costs an upload or a build (at radius 64: preview 0.25 s, path tracer
~1 s, shader pack ~4 s plus re-meshing ~2 s).

**Budget:** Settings → Memory budget, *Auto* = 50 % of system RAM (`sysinfo`), or a number
of GB. Before a load the app estimates the detail area's bytes from the chunk count (per-
chunk costs measured in task 1, for the engine in use) plus the far area's. Over budget, the
detail radius shrinks to the largest that fits, the far terrain stays, and the Project panel
says so ("Detail radius lowered to 40 to fit the 32 GB memory budget"). GPU allocation
failures are caught (wgpu error scopes): the engine that failed is disabled with a message,
as the path tracer already is when it can't hold a world.

### Re-centring (task 9)

When the camera's chunk is more than `max(D / 2, 2)` chunks from the detail centre, the app
loads a new detail area around the camera in the background (same radius and budget) and
swaps it in when ready; the far terrain is rebuilt around the new centre. The old world stays
on screen until then. No re-centring while playing back, while a render job runs or with a
custom Centre in the Project panel (the user chose the area). Render jobs keep their own
fixed detail and far areas (deterministic): a camera path leaving the detail area sees far
terrain.

### Settings

| Where | Setting | Default |
|---|---|---|
| Project panel | Detail radius (was Radius) | 8 chunks (0–128) |
| Project panel | Far radius | 64 chunks (0 = off, up to 512) |
| Project panel | Estimate | Chunks and GB for the detail and far areas |
| Settings | Memory budget | Auto (50 % of RAM) |
| CLI | `--radius` (detail), `--far-radius` | as above |
| Project file | `[world] radius`, `far_radius`, `memory_budget_gb` | see [scene.md → Project file](scene.md#project-file) |

### Measurements

Baseline before M8 (2026-11-30, `Test` save around spawn, Apple M5 Max 64 GB, release, the
real app with BSL selected, `footprint` sampled each second; the first two rows from the
opt-in tests under `/usr/bin/time -l`):

| Radius | Chunks | Quads | Ready | BSL geometry | Preview GPU | Path tracer GPU | Footprint steady / peak |
|---|---|---|---|---|---|---|---|
| 8 | 289 | 1.4 M | 0.1 s | — | 85 MiB | 91 MiB | 0.36 GB (test) |
| 16 | 1 089 | 4.4 M | 0.4 s | — | 272 MiB | 286 MiB | 2.2 GB (test) |
| 32 | 4 217 | 16.2 M | 2.2 s | 1.9 s | 996 MiB | 1 066 MiB | 10 GB / 17 GB |
| 64 | 6 820 | 26.3 M | 3.6 s | 4.3 s | 1 613 MiB | 1 723 MiB | 14 GB / 20 GB |

Radius 64 stages: chunks 0.73 s, assets 0.03 s, meshing 2.17 s, quad grid 0.72 s. Spawn is
near the save's edge, so radius 64 finds 6 820 of 16 641 chunks (5 546 missing, 4 275 not
fully generated). About 2 MB per chunk steady and 3 MB at peak: radius 128 on a fully
generated map (66 k chunks) would need ~140 GB. 35 % of quads lie below y 0 and 85 % below
y 64. Task 1 replaces this table with the benchmark's breakdown.

## Open questions

- Unseen cave faces (35–50 % of quads) stay in M8: hiding them by light or by a flood fill
  from the surface risks holes. (Default: keep; revisit after M8.)
- Discrete GPUs on Windows have their own memory, which wgpu can't query. The budget
  counts CPU and GPU bytes together. (Default: one budget; a separate GPU cap later if
  needed.)
- Far columns have no overhangs, caves, entities or biome tints. (Default: accept.)
- Ring widths and the "highest column" rule are a first guess. (Default: tune in task 6.)
- Old project files without `far_radius` load with far terrain off, so M7 renders and queued
  jobs look as before; new projects write 64. (Default: off when missing.)
