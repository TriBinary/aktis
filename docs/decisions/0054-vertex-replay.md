# 0054: Vertex-stage image writes run in a compute replay

- **Status:** Accepted
- **Date:** 2026-12-10

## Context

BSL (`MULTICOLORED_BLOCKLIGHT`) and Complementary (`COLORED_LIGHTING`) build their
coloured block light from a voxel volume that the shadow program's vertex stage writes
with `imageStore`, once per quad (`gl_VertexID % 4 == 0`). OpenGL allows storage writes in
a vertex shader; wgpu (WebGPU) doesn't, on any backend. Until M24 the whole shadow program
failed when such an option was on (M19 task 2).

The volume is wider than the shadow distance (Complementary's is 128 or more blocks
across), and a fragment only exists for a quad that reaches the shadow map, inside the
shadow frustum and not clipped or culled. Writes moved to the fragment stage would miss
much of the volume, and a quad would write once per covered texel instead of once.

## Decision

A shadow program whose vertex stage uses `imageStore` (or `imageAtomic*`) is compiled
twice (`ProgramOptions::replay_vertex_writes`):

- the draw's vertex stage with `imageStore` and `imageAtomic*` defined away;
- a compute "replay": the same patched vertex source with its `main` renamed, inputs,
  outputs and vertex built-ins made private globals, and a new `main` (64 invocations per
  group, one per vertex) that decodes the vertex's inputs from the pack vertex buffer,
  bound as a read-only storage buffer, skips vertices outside the clip box and calls the
  pack's `main`. Only the image writes have an effect.

Before each terrain shadow pass draws, the runner records one compute pass with one
dispatch per draw; a 16-byte range uniform with a dynamic offset gives each dispatch its
first vertex and count. Samples in the replay use mip level 0. Image atomics are no-ops in
both, since naga's SPIR-V reader can't read them. Entity, block-entity and `dh_shadow`
programs drop their vertex-stage writes without a replay.

Iris (LGPL-3.0) needs none of this (OpenGL); nothing is copied.

## Consequences

- Coloured block light works in BSL and Complementary (Reimagined and Unbound), with the
  whole volume written, also outside the shadow frustum.
- Pack vertex pages get `STORAGE` usage (they stay at most 32 MiB, within every storage
  binding limit).
- Each terrain vertex runs the vertex shader once more per frame in the shadow passes.
  Not measured as a problem yet; skipping unchanged frames is the follow-up if it is.
- Atomics in vertex stages (Complementary's dropped items and entities) and entity and far
  shadow writes are lost. Recorded in shader-packs.md → Open questions.
- The replay sees exactly the pack's vertex code, so packs that write from other
  inputs (`gl_VertexID` patterns, `mc_Entity`, `at_midBlock`) behave as in Iris.

## Alternatives considered

- **Move the writes to the fragment stage:** misses quads outside the shadow frustum and
  writes per texel; rejected (M24 answer 2).
- **A geometry or mesh shader:** not available in wgpu on all backends.
- **Rewrite the volume on the CPU from the world:** would re-implement each pack's voxel
  encoding; packs differ and change between versions.
- **Leave the programs failing:** coloured light is one of the most wanted options of both
  packs.
