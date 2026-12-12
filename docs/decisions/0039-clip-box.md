# 0039: The clip box is a scene setting tested per fragment and per ray in every engine

- **Status:** Accepted
- **Date:** 2026-12-05

## Context

M18 task 3 adds a cutaway box: blocks outside it don't render. Answers 8–10 of M18
(maintainer, 2026-12-05) fixed the behaviour: a full box in a new `[clip]` scene table, off
by default, corners animatable; whole blocks; it cuts detail blocks, far terrain, entities
and props; cut faces stay open; it applies without reloading, as a uniform test in the
preview and path tracer (camera and shadow rays) and as a discard injected into shader
packs. This records how it is built.

## Decision

- **Data:** `aktis_scene::Clip { enabled, min, max }` with `Vec3` corners, so they key and
  interpolate like other vec3 tracks (`clip.min`, `clip.max`). Corners are rounded to whole
  blocks and ordered where used (`Clip::blocks`); the kept space is blocks `lo..=hi`, faces
  `lo .. hi + 1` (`Clip::space`).
- **Test:** a surface point is kept when, moved 1/256 block against its face normal (into
  the block it belongs to), it lies in `[lo, hi + 1)` on every axis. The nudge makes faces
  on the box's edge belong to the right block, so a block's outer face shows and its cut
  neighbour's doesn't.
- **Preview:** two vec4 in the frame uniform (`clip_min`, `clip_max`; mesh-relative; w = 1
  when on), from `aktis_render::preview::clip_uniform`. The opaque, cutout, translucent and
  far fragment shaders discard clipped fragments; the face normal comes from the quad's
  direction bits (far terrain gained a flat `dir` varying). Props use the same shaders.
- **Path tracer:** the same two vec4. A clipped hit is rejected inside the traversal
  (`consider`, far cells, props), so the ray goes on to what's behind it; since shadow and
  camera rays share that code, clipped blocks cast no shadow. A clipped light block isn't
  sampled (it contributes 0), so it doesn't light the scene.
- **Shader packs:** the compiler injects `aktis_ClipPos` (a vec3 varying: camera-relative
  position = the pack's vertex position + `chunkOffset` − normal/256), the uniforms
  `aktis_ClipMin` and `aktis_ClipMax` (camera-relative, filled each frame), and a discard
  at the top of the fragment `main` (before the pack's own `main`). It's on for the
  terrain, water, `dh_*` and shadow programs, off for sky programs, composites and finals.
  A program with no free varying location below 15 skips it with a warning.
- **Not clipped:** the water plane, clouds and the sky.
- **Reloading:** none. Changing the box only changes uniforms; the path tracer restarts
  its accumulation as for any scene change.

## Consequences

- Moving the box is instant in every engine and can be animated.
- Cut faces stay open: faces between two blocks were culled when meshing, so a cut
  through solid ground shows into it. Caps would need a remesh or a second pass.
- Geometry outside the box is still uploaded and traversed: no memory or speed is saved.
- A pack that uses every varying location can't be clipped; it renders whole and logs why.

## Alternatives considered

- **Remeshing without the cut blocks:** gives closed caps, but a move takes a remesh and
  can't animate smoothly.
- **Y limits only (Chunky's `yClipMin`/`yClipMax`):** simpler, but answer 8 asked for a
  full box. Chunky's code wasn't read.
- **Integer corners:** clean in the file, but tracks interpolate floats; rounding where
  used keeps animation and whole blocks.
- **Clipping in the shader packs' composite passes:** too late; depth and shadows would
  already include the cut blocks.
