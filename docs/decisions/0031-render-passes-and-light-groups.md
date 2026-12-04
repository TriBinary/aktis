# 0031: Render passes are extra layers of the accumulation; the light groups split the radiance by source and are mixed at display

- **Status:** Accepted (M15 tasks 3–4)
- **Date:** 2026-12-04
- **Extends:** [ADR 0008](0008-path-tracer-colour-pipeline.md), [ADR 0030](0030-image-output-and-tonemappers.md)

## Context

Compositing wants the image split into passes (light per source, emission, depth, albedo,
normal), and artists want to relight a finished render (more sun, less sky, warmer lamps)
without rendering it again. `trace.wgsl` already uses the 8 storage buffers a shader stage
may have everywhere wgpu runs, so new buffers are not an option.

## Decision

1. **Layers, not buffers:** with the engine's Passes on, the accumulation holds
   `PASS_LAYERS` (5) `vec4<f32>` per pixel: beauty (rgb, count), sun (rgb, depth sum), sky
   (rgb, hit count), block light (rgb), emission (rgb). Off, it holds one, as before.
   Albedo and normal come from the existing feature buffer.
2. **Light groups by source:** every place `trace.wgsl` adds radiance is credited to exactly
   one group: sun and moon (shadow rays, the disk and the moon seen, MIS-weighted disk hits),
   sky (sky samples, misses, stars, the night glow) or block light (light samples and
   emission). So sun + sky + block = beauty for the same samples; the beauty layer stays for
   speed and exactness.
3. **Mix at display:** `[post.light_groups]` (strength × colour per group, animatable) is a
   post setting: the trace and display passes show Σ weight × group when any weight isn't 1,
   else the beauty layer. A remix needs no samples (`RenderEngine::apply_post`) and changes
   the denoise `Stamp`, so the denoiser runs again on the mixed image.
4. **Depth** is the mean camera distance over the samples that hit (1e10 where none did);
   **emission** is the glow seen before the first bounce.
5. **EXR:** the beauty is the mixed image; the layers are written unmixed and noisy (`sun`,
   `sky`, `block`, `emission` RGB, `albedo` RGB, `normal` XYZ, `depth` Z).

## Consequences

- Passes cost 4 more `vec4` per pixel (80 B instead of 16: 166 MiB at 1080p, 663 MiB at 4K)
  and four more read-modify-writes per pass; off by default. Tiles (task 9) will bound big
  images.
- New radiance terms in `trace.wgsl` must go through `to_sun`, `to_sky` or `to_block`, or the
  groups stop adding up (the GPU test catches it).
- Fog's in-scattering belongs to the light that scattered; there is no separate fog group.

## Alternatives considered

- **More storage buffers:** past the 8-per-stage limit on some devices.
- **Direct-only light passes:** what task 3 named, but they don't add up to the beauty and
  can't relight; the full groups can.
- **Drop the beauty layer (beauty = sum):** 20 % less memory, but every reader changes and the
  passes-on image would differ from passes-off by rounding.
- **Denoise each group:** relighting a denoised image without denoising again, at 3× the
  denoise time; not worth it while OIDN runs on the CPU.
