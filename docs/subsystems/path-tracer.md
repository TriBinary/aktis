# Path tracer (`aktis-pt`)

## Purpose

Photoreal, progressive, GPU path tracing of Minecraft scenes, with PBR materials.

## Status

**In progress** (M2). Working: the acceleration structure (`accel::QuadGrid`) with a CPU
reference traversal; the `PathTracer` engine with GPU upload, the WGSL traversal and the
**albedo view** (matches the preview); selectable in the app. Integrator, sky, materials and
the settings UI are `Planned` (M2 tasks 4–8).

## Design

### Geometry: quad grid (`accel`, Working)

The path tracer traces the **preview's quads** (`WorldMesh`), so geometry matches the preview
by construction (ADR 0007).

```text
QuadGrid::build(&world_mesh)              quads → parallelograms, sorted into bricks/cells
grid.trace(&ray, t_min, t_max, faces, accept) → Option<Hit { quad, t, ab, uv, front }>
```

| Piece | Detail |
|---|---|
| Quad (56 B, `Pod`) | `origin` = corner 1, `edge_a` = c2 − c1, `edge_b` = c0 − c1 (f32, relative to the mesh origin); UV origin unorm16×2, UV edges snorm16×2; layer; the mesh vertex's colour/flag bytes. Front normal `edge_a × edge_b`. Corners/UVs more than two fixed-point steps off a parallelogram are counted in `stats.skewed` (0 expected: model faces are rectangles). |
| Order | Quad index = preview draw order: opaque pass, then cutout, then translucent; sections in mesh order |
| Grid | Coarse `u32` per 8³ brick (offset into brick data or `EMPTY_BRICK`), index `x + dims.x·(y + dims.y·z)`. Brick data: 16 mask words (bit `x + 8y + 64z`), start offsets of occupied cells in bit order, one end offset. Lists: quad indices. Cell (0,0,0) is at `grid_min` (blocks from the mesh origin). |
| Cell assignment | Every cell the quad's box touches; half-open along non-flat axes, both neighbours along a flat axis (a face on a block border is in both cells). A unit block face is in 2 cells. |
| Traversal | Clip to the grid box; DDA over bricks, skipping empty ones; DDA over the brick's cells; test each occupied cell's quads; return when the nearest accepted hit is within the current cell |
| Hit rule | `t_min ≤ t ≤ t_max`; `Faces::Front` skips back faces (matches the preview's culling), `Faces::Both` hits both sides; `accept(quad, uv)` (alpha test) is asked only about hits that would become the nearest; ties within `max(1e-4, 2e-6·t)` go to the higher index (coplanar overlays win, as in the preview) |
| Build | Parallel (rayon): bounds, (cell, quad) pairs, parallel sort, emit |
| Reference | `trace_brute_force` tests every quad; tests compare the two |

Measurements: `cargo test -p aktis-pt --test accel_real -- --nocapture` with the real-asset
variables (see `docs/dev/testing.md`) prints memory, build time and CPU trace speed; numbers
are recorded here once measured (M2 task 9).

### Engine (`PathTracer`, Working)

```text
PathTracer::new(gpu)
pt.upload_world(gpu, &quad_grid, mesh.origin, assets.textures())   replaces the world
pt.render(gpu, &FrameInput)   one pass (compute dispatch, 8×8 workgroups)
```

| Piece | Detail |
|---|---|
| Shader | `shaders/trace.wgsl`: `trace()` is a line-by-line port of `QuadGrid::trace` (keep them in step); `BIG = 1e30` replaces infinity. A unit test validates it with naga, so CI (no GPU) catches WGSL errors. |
| Bindings | Uniform `Frame` (camera rig, grid min/dims, quad count, size, sample, view, sun, sky); read-only storage: quads, bricks, brick data, lists; block texture array + sampler (shared `aktis_render::textures`); output storage texture |
| Output | `Rgba8Unorm` storage texture (`STORAGE_BINDING \| TEXTURE_BINDING \| COPY_SRC`) holding sRGB-encoded values, the same convention as the preview's display view; recreated on resize |
| Limits | `upload_world` fails with `DeviceLimit` if a buffer exceeds `max_storage_buffer_binding_size`/`max_buffer_size`; with no world (or no quads) only the sky is drawn |
| Progress | `progress()` = passes / target; `reset()` restarts. The albedo view's target is 1 pass |
| Alpha | `accept`: opaque quads always; cutout where alpha ≥ 0.5; translucent where alpha > 0 (sampled at the hit's mip level) |
| Mip level | Primary hits estimate the preview's level: pixel footprint `t · (2·tan(fov/2)/height) / abs(cos θ)` × UV per block × layer size, `log2` |

**Albedo view** (the only view until task 4): one ray per pixel centre, front faces only
(like the preview's culling), colour = texture × tint × the preview's face lighting (fixed
face brightness × (0.6 + 0.4 × sun diffuse), emission floor), translucent layers blended front
to back (up to 8) over the first opaque/cutout hit, preview sky colour behind. It exists to
check geometry against the preview; the GPU tests require the two to match pixel for pixel on
handmade blocks.

### Rendering (Planned)

| Piece | Notes |
|---|---|
| Traversal | Done (see Engine). No hardware RT required (ADR 0001). |
| Integrator | Unidirectional path tracing with next event estimation for sun and emissive blocks; Russian roulette. |
| Materials | Vanilla albedo + LabPBR (roughness from smoothness, F0/metals, normal maps, emission). |
| Sky | Analytic sky model plus optional HDR skymaps. |
| Accumulation | Linear RGB in an `f32` storage buffer (4 floats per pixel; read-write `Rgba32Float` storage textures aren't portable across Metal/DX12/Vulkan); one or more spp per frame; reset when the scene changes. A display pass applies exposure + ACES fit tonemap → 8-bit sRGB. M2 task 4, ADR 0008. |
| Denoise | OIDN on final output (M4). |
| Shaders | WGSL in `crates/aktis-pt/shaders/`. |

## Open questions

- Memory: quads are stored per instance (~56 B each plus lists), on top of the preview's
  meshes. Instancing by block state or dropping the preview's copy may be needed for big
  worlds. (Default: accept for M2; revisit in M8.)
- The albedo view picks mip levels from an estimate, so distant textures can differ slightly
  from the preview. (Default: accept; the path-traced views will accumulate jittered samples.)
- Both engines upload their own world copy and texture array, even when the path tracer
  isn't selected. (Default: accept for M2; upload lazily if memory gets tight.)
- Rays exactly along a free edge (no neighbouring face) can miss it (half-open cells).
  (Default: accept; neighbouring faces cover shared edges.)
- Water and glass: refraction model and caustics budget?
- Spectral vs RGB rendering? (Default: RGB.)
