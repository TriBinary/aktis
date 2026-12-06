# 0042: Shader-pack compute passes run as separate dispatches; images bind the textures they name, with access taken from the shader

- **Status:** Accepted
- **Date:** 2026-12-06

## Context

M19 task 2 runs the compute programs (`.csh`) of OptiFine/Iris shader packs and the
storage images they use (`colorimgN`, `shadowcolorimgN`, `image.<name>` custom images). The
follow-up answers (maintainer, 2026-12-06, defaults) set the behaviour. Iris (LGPL-3.0) is
the behavioural reference; no code is copied. A few choices are hard to change later,
because packs depend on them: when compute runs, which texture side an image binds, how
access and formats are settled, and how a texture that a program both samples and writes
is handled. GL allows things that wgpu doesn't: read-write images in any format, images
without a format, writes from the vertex stage, and sampling a texture while writing it.

## Decision

- **Files and order:** a pass's compute programs are `<pass>.csh`, then `<pass>_a.csh` …
  `_z` up to the first missing letter (`setupN.csh` has no letters). They run before that
  index's full-screen program, and an index may have only compute programs. `final.csh`
  and its letters run before `final`. `ProgramSet::computes` holds them apart from the
  drawable programs.
- **Frame order:** `setup` (once per build and after every resize), then `begin`, the
  shadow pass, `shadowcomp`, the clears, `prepare` and on as before. Custom images with
  `clear = true` are zeroed before `setup`/`begin`.
- **Dispatch:** each compute program is its own compute pass (wgpu then orders its writes
  before the next program, the barrier Iris adds). `workGroups` (an `ivec3`) is an
  absolute group count. `workGroupsRender` (a `vec2`, default 1 × 1) gives
  `ceil(ceil(size × scale) / local size)` per axis. The size is the render size, the
  shadow map's in `shadowcomp`, and 1 × 1 in `setup`.
- **Sides:** `colorimgN` binds the side of colortexN being read at that point;
  `shadowcolorimgN` binds shadowcolorN's current side. Compute never flips. `shadowcomp`
  full-screen passes read one shadowcolor side, write the other and flip, as composite
  passes do. A shadowcolor gets an alt texture only where that is needed.
- **Access and format:** after compiling, each image's access is narrowed to what the stage
  does (loads → read, stores → write, atomics → atomic; a module that passes images to its
  own functions keeps the declared access). Images declared without a format get a
  placeholder format of the right kind. When the program is built, the declared format is
  replaced by the bound texture's format (a mismatched kind, such as `uimage2D` on a float
  buffer, is an error). Read-write access in a format the device can't read and write fails
  that program with an error, as do vertex-stage writes and an image of a buffer the same
  program renders into.
- **Sampling what you write:** when a program samples a texture that it also writes as an
  image, the runner copies that texture to its other side first (colour buffers,
  shadowcolors) or to a twin texture (custom images), and the program's sampler reads the
  copy. It sees the contents from before it ran.
- **Device features:** the app asks for `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES` and
  `CLEAR_TEXTURE` when the adapter has them (`aktis_sp::OPTIONAL_FEATURES`). Whether a
  format can be a storage image is tested by creating one inside an error scope. Without
  `CLEAR_TEXTURE`, images with `clear = true` are made again every frame.

## Consequences

- Packs' voxel lighting (BSL's and Complementary's `shadowcomp`, with 3D images and
  `usampler3D`) builds and runs. Their voxelisation still fails, because it writes images
  from the shadow program's vertex stage, which wgpu forbids.
- One compute pass per program costs a little in packs with many small dispatches, but
  needs no barrier logic.
- The copy before a program that samples what it writes costs one texture copy per run
  (8 MiB for BSL's 128 × 64 × 128 light volume), and a twin texture per such image.
- A format the device can't use as a storage image fails its program with an error
  message, not a crash: the storage probe and the error scope around layout creation
  catch it.

## Alternatives considered

- **One compute pass for a whole group, with explicit barriers:** wgpu has no barrier
  call. It orders work only between passes.
- **Failing programs that sample what they write:** BSL's light propagation does exactly
  that, alternating two volumes, so it would never run.
- **Binding the other side for sampling without a copy (the gbuffers rule):** that side
  holds older contents, so packs would read stale data.
- **Creating every buffer with `STORAGE_BINDING`:** many render formats can't be storage
  textures, so creation would fail; only buffers bound as images get it.
