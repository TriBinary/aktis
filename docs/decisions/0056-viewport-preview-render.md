# 0056: Path-tracer preview samples, Render button and a bounded GPU queue

- **Status:** Accepted
- **Date:** 2026-12-17

## Context

Once the camera stopped, the viewport path-traced straight to the full target (256 spp by
default). Each frame traced at least one whole pass, however long it took. A pass at
1920×1080 with several bounces takes tens of ms on a fast GPU and far more on a slow one,
so frames got long. Nothing waited for the GPU either, so work queued up behind the UI.
Pause, clicks and the next camera move were handled several frames late, and the full
render cost GPU time even when the user only wanted to check the framing.

## Decision

- **Preview samples, then Render.** After the camera stops, the path tracer renders only
  a few samples (Render › Preview, 16 spp by default, saved in `app.ron` with the other
  path-tracer settings) and stops. The panel's **Render** button starts the full render
  to the target for that view. Any change of the frame key apart from post settings
  (camera, sun, sky, world, size), or a settings change that invalidates the viewport,
  ends the full render. The next settled view gets the preview's samples again.
  The engine side is `RenderEngine::set_sample_limit`. While moving, the raster preview
  still stands in.
- **Passes span frames under a budget.** With a frame budget, the path tracer splits a pass
  into small bands (`BUDGET_PIXELS_PER_BAND`, 65 536 px). It traces only as many bands per
  `render` as the measured time allows (at least one), and the next call goes on where the
  pass stopped. Each band keeps the pass's sample index, so the image stays bit-identical
  to whole passes. A call's bands of one pass go in one submission.
- **One frame of work on the GPU at most.** A budgeted `render` traces nothing while the
  last call's work hasn't finished (a work-done callback clears a flag), so the queue
  never holds more than about one budget of path tracing. Pause and camera moves take
  effect on the next frame.
- Render jobs and headless renders keep one whole pass per call, with large bands and no
  limit.

## Consequences

- The UI stays responsive while rendering. On a slow GPU a pass now takes several frames,
  so the image fills in by bands instead of freezing the UI.
- Waiting for the GPU leaves a little GPU time unused between frames, so the full render
  is somewhat slower than with an unbounded queue (not measured yet).
- Between frames, some rows can have one more sample than others. Per-pixel sample counts
  keep the display, denoiser input and adaptive count right. `Progress::samples` counts
  whole passes only.
- Switching the budget on or off while a pass is part-way through restarts the image (the
  bands change).

## Alternatives considered

- **Lower the 12 ms budget only:** a single pass is still the smallest unit, so slow passes
  still block.
- **Path-trace at low resolution while moving:** more GPU load during the moves that already
  felt slow. The raster preview stays (decided with the maintainer).
- **Tracing on a separate queue or thread:** wgpu has one queue per device on every target
  platform, so it doesn't help.
