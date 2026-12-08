# 0020: A memory budget sizes the detail area, and only the engine in use holds its geometry

- **Status:** Accepted
- **Date:** 2026-11-30

## Context

Before M8 a load keeps the world's geometry four times, whichever engine is shown:

- the CPU `WorldMesh` (kept for shader-pack builds),
- the preview's vertex buffers,
- the path tracer's quads and quad grid,
- the shader pack's own vertex buffers.

On the `Test` save, radius 64 (6 820 chunks) needs a 14 GB steady and 20 GB peak footprint.
The Project panel offers radius 128, which would need ~140 GB on a fully generated map. The
only guard is a warning above radius 32. On Apple Silicon, GPU buffers come out of the same
RAM, so every copy counts twice against the same pool.

The `Platform rules` keep Aktis on wgpu only. wgpu can't report free GPU memory or the size
of a discrete GPU's memory.

Agreed with the maintainer on 2026-11-30 (M8 plan, all defaults). Details are in
[far-terrain.md](../subsystems/far-terrain.md#memory-budget-and-residency-adr-0020-tasks-1-2a-3).

## Decision

1. **One copy per engine in use.** After the uploads the CPU keeps the `BlockGrid`, not the
   mesh. Preview geometry is uploaded for the Preview and Path Tracer engines. Path-tracer
   data is uploaded and shader-pack geometry built only while that engine is in use, and
   freed when another engine is chosen. A shader-pack build re-meshes from the grid on its
   worker thread.
2. **A budget, estimated before loading.** Settings → Memory budget, *Auto* = 50 % of
   system RAM (total RAM read with the `sysinfo` crate), or a number of GB. The app estimates
   a load from its chunk count and per-chunk costs measured on real saves, for the engine in
   use, plus the far terrain. Over budget, the detail radius shrinks to the largest that
   fits, and the user is told. The far terrain is kept.
3. **GPU allocation failures are errors, not crashes.** Uploads run inside wgpu error scopes.
   An out-of-memory failure disables that engine with a message.

## Consequences

- Peak and steady memory fall by roughly the size of the copies no longer kept. Task 1
  measures it, and task 2a reports before/after.
- Switching engine is no longer instant on big worlds. It costs an upload (path tracer ~1 s
  at radius 64) or a shader-pack build plus re-meshing (~6 s at radius 64). The UI shows
  progress as it does for loads.
- Job renders that switch engines between queued jobs pay the same cost. That's accepted:
  the queue already reloads worlds between jobs.
- The estimate is only as good as the measured per-chunk costs. Caves, oceans and builds
  differ. The table lives with the code and is re-measured when meshing or engine data
  change.
- New dependency `sysinfo` (total RAM only), recorded in `dependencies.md` when task 3
  adds it.
- On Windows with a discrete GPU, one budget for CPU and GPU together can overrun the GPU's
  memory when it's smaller than half of RAM. Error scopes keep that from crashing. A separate
  GPU cap stays an open question.

## Amendments

- **2026-12-01 (task 3, maintainer):** the control lives in the Project panel (the app has
  no Settings window); saved chunks are counted from region headers rather than assumed
  from `(2r + 1)²`; the estimate is the load's peak; queued jobs and the command line
  (`--memory-budget`) follow the budget too. Per-chunk costs are fitted to the app's
  measured peak footprint (`far-terrain.md` → "Memory budget measurements").
- **2026-12-08 (M22 task 5, ADR 0051):** the CPU keeps the `WorldMesh` whatever the engine
  (decision 1 no longer drops it), so every engine's geometry is derived from it chunk by
  chunk and switching engines doesn't re-mesh. The per-chunk costs were re-measured.

## Alternatives considered

- **Keep every engine's data resident** (as before): instant engine switches, but it costs
  most of the memory this milestone is meant to save.
- **Query GPU memory per platform** (DXGI `QueryVideoMemoryInfo`, Metal
  `recommendedMaxWorkingSetSize`): accurate, but it breaks the wgpu-only rule and needs
  `unsafe` platform code on each OS. Revisit if wgpu exposes it.
- **Hard radius limit** (e.g. max 32): simple, but wrong on both ends: too strict for
  64 GB machines, too loose for 16 GB laptops and sparse vs. dense maps.
- **Read RAM size with per-OS calls** (`sysctl`, `GlobalMemoryStatusEx`) instead of
  `sysinfo`: no dependency, but `unsafe` FFI on two platforms for one number.
- **Memory-mapped or disk-backed geometry:** helps the CPU side only. GPU copies are the
  larger part, and wgpu buffers can't be backed by files.
