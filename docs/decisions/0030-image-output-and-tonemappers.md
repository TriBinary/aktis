# 0030: Images are saved as radiance before the tonemapper; EXR is one multilayer part; the tonemapper is a `[post]` setting

- **Status:** Accepted (M15 tasks 1, 2, 5)
- **Date:** 2026-12-04
- **Extends:** [ADR 0008](0008-path-tracer-colour-pipeline.md)

## Context

Until M15 every saved image was the 8-bit sRGB texture the viewport shows (ADR 0008), with
the ACES fit baked in. Compositors and render farms want linear float images, several layers
in one file and a choice of curve; artists want 16-bit PNG and JPEG too. The path tracer's
accumulation buffer already holds linear radiance, so the question is what to save, in which
layout, and where the curve lives.

## Decision

1. **Formats:** PNG (8-bit), PNG 16-bit, JPEG (quality 92, no alpha) and EXR
   (`aktis_render::export::ImageFormat`), for Image-project exports and as image sequences in
   Deliver. Everything goes through `HdrImage`: linear radiance with exposure applied,
   premultiplied alpha.
2. **EXR:** written with the pure-Rust `exr` crate (the `image` crate writes only one RGBA
   layer), ZIP compression, `f32`. One part: the beauty as plain `R G B A`, other layers
   prefixed (`noisy.R` …; later passes and light groups the same way). The values are the
   radiance before the tonemapper; the beauty is denoised when denoise is on, with the raw
   image in `noisy`.
3. **8 and 16-bit** formats are tonemapped on the CPU (`aktis_render::tonemap`, the shaders'
   mirror) from the same radiance, so a 16-bit PNG has real extra precision rather than an
   8-bit image × 257.
4. **History:** each path-traced Image render also writes `renders/NNNN.exr`, so any later
   export can be any format; renders made before that (and preview or shader-pack renders)
   convert from their 8-bit PNG.
5. **Tonemapper:** `[post] tonemapper` (ACES default, AgX, Hable, Reinhard, none), one WGSL
   function shared by the path tracer and the preview's sky (`TONEMAP_WGSL`). Not animatable,
   no parameters. A `[post]` change keeps the samples: `Scene::eq_except_post` and
   `RenderEngine::apply_post` redraw without restarting. Shader packs keep their own curve.
6. **Progress snapshots** are always 8-bit PNG (`renders/NNNN_sNNNN.png`) and belong to their
   render (deleted and trashed with it).

## Consequences

- EXR values equal the accumulation mean × 2^EV exactly (tested), so external tools can
  re-grade and re-tonemap.
- A path-traced still now needs a radiance readback (16 bytes per pixel) and an EXR write
  next to the PNG; the writer thread does the encoding.
- Older renders can't give a true float export; their EXR is the PNG decoded to linear.
- Passes and light groups (M15 tasks 3–4) slot in as more EXR layers without a format change.

## Alternatives considered

- **One EXR part per layer:** cleaner in the spec, but fewer tools read multi-part files;
  single-part prefixed channels open everywhere.
- **Saving tonemapped values in EXR:** simpler, but defeats the point of a float format.
- **`image`'s EXR writer:** one RGBA layer, so no `noisy` or passes.
- **Tonemapper as an engine setting:** it changes the look, not the samples, and belongs
  with exposure on the Post tab; as scene data it is saved with the project and its views.
- **Curve parameters (AgX looks, Hable white point):** more UI for little gain now; can be
  added to `[post]` later without breaking files.
