# 0045: Temporal denoising with a reprojection pass

- **Status:** Accepted
- **Date:** 2026-12-06

## Context

OIDN (ADR 0011) denoises each frame on its own, so a path-traced animation at low spp
shimmers: the blotches the denoiser leaves change from frame to frame. OIDN has no temporal
mode. M20 task 5 (answers 13–16) asks for a pass of our own, in animation jobs only.

## Decision

- **Where:** after OIDN, in render jobs of Video projects (`JobSpec::wants_temporal`: an
  animation, path-traced, denoised, with `[engine] temporal_denoise = true`). The viewport
  and stills are unchanged.
- **The pass** (`aktis_pt::temporal`, `shaders/temporal.wgsl`, a compute pass over images
  handed in from the CPU): per pixel, the first-hit point (the pixel's pinhole ray × the
  depth feature) is projected with the previous frame's camera. The history there is used
  only when the previous pixel's depth (5 % + 0.05 blocks), normal (cos ≥ 0.9) and albedo
  (0.3 per channel) match; then it is sampled bilinearly, clamped to the current frame's
  3 × 3 min/max and mixed with α = 0.2 for the current frame. Sky pixels reproject by
  direction. Elsewhere the current frame passes unchanged.
- **A new depth feature:** the path tracer sums the first scattering point's distance and
  the hit count per pixel in a buffer of its own (binding 25), only while asked
  (`set_depth_feature`); otherwise the buffer is 8 bytes. Feature and dump layouts stay as
  they are.
- **Camera motion only.** No motion vectors from props or other moving objects: their
  pixels fail the depth or normal test, or the clamp limits the ghosting.
- **History breaks:** the first frame, a gap in the frames (a resume skipped some),
  tiled frames (each tile is denoised alone, so tiled jobs aren't blended), projections
  other than perspective and orthographic.

## Consequences

- On the test pan (handmade floor, 2 spp) the mean frame-to-frame difference drops from
  7.9 to 2.5 per 8-bit channel.
- A job costs one more readback (depth and features) and an upload, a dispatch and a
  readback per frame (not measured on big frames; buffer copies, against OIDN's 146 ms at
  1280×720).
- A resumed job blends from the first frame it renders, so its frames can differ slightly
  from an uninterrupted run's; a frame resumed from a dump has no depth feature for the
  passes it loaded and is mostly passed through.
- The loose albedo tolerance trades a little ghosting on texture changes at the same depth
  for keeping the history at low spp, where a pixel's mean albedo is noisy.

## Alternatives considered

- **OIDN on several frames at once:** OIDN has no such mode.
- **Blending on the CPU:** simple, but the decision was a GPU pass, and the pass is cheap
  and stays fast at 4K.
- **Depth in the render passes' layer (M15):** needs the passes on (four more `vec4`s per
  pixel) and mixes them into every job.
- **A fourth feature `vec4` per pixel:** changes the render dump format and costs 16 bytes
  per pixel for every render.
- **Variance clipping or a wider neighbourhood:** on the test floor neither changed the
  result much; the albedo test was what rejected the history.
