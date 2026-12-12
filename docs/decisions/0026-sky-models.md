# 0026: Sky models

- **Status:** Accepted
- **Date:** 2026-12-03

## Context

M12 adds skies beyond the analytic Preetham model: a physically based Nishita atmosphere,
image skies (equirectangular and angular HDRIs, six-face skyboxes), solid colours and
gradients, a transparent background, a moon and stars. The path tracer must evaluate the sky
per ray; the preview should show the same sky behind the world; old projects must render as
before. The path tracer already uses the 8 storage buffers every device allows, so new data
has to come as textures and uniforms.

## Decision

1. **One `sky.model` enum** in `[sky]` (`preetham` default for old files, `nishita` for new
   projects; more variants as tasks land), with flat optional fields and sub-tables per
   model. The model isn't animatable; its numbers are tracks where M12 says so.
2. **The sky code lives in `aktis-render::sky`** (moved from `aktis-pt`; `aktis_pt::sky`
   re-exports it), so the preview and the path tracer share the CPU models and their tests.
3. **Nishita is a baked lookup table**, not evaluated per ray: 256 × 128 texels of radiance
   by view elevation (square-root spacing towards the horizon) × azimuth from the sun
   (0–180°, the sky is symmetric about the sun's vertical plane). It is baked on the CPU in
   `f64` (single scattering, Rayleigh, Mie, ozone) whenever the sun's altitude or the haze
   changes (`NishitaCache`), and sampled with hardware bilinear filtering. The same
   bilinear lookup on the CPU is the shader's mirror. Sky intensity is applied when sampling,
   so it never rebakes.
4. **Sky textures are `Rgba16Float`** (filterable everywhere, half the memory of `f32`),
   written through `sky::f16_bits`. The path tracer binds one sky texture (binding 16) and a
   linear sampler (binding 17); a 1×1 stand-in when the model needs none.
5. **The preview draws non-Preetham skies as a background pass**: a full-screen triangle
   sampling a 256 × 128 world equirectangular map baked from `SkyModel::radiance`,
   tonemapped like the path tracer (exposure, ACES). Preetham keeps the preview's flat
   clear colour, so old projects (and the preview tests) look as they did.

## Consequences

- Moving the sun rebakes the table (a few ms on the CPU per new altitude; azimuth changes
  only rotate the lookup). Animations that move the sun rebake once per frame, which is
  cheap next to a path-traced frame.
- The table's resolution limits the sharpest feature: the Mie glow around the sun is
  sampled every 1.4° of azimuth. The sun disk itself isn't in the table.
- Half floats cap sky radiance at 65 504; the Nishita sky stays far below it.
- Later M12 tasks add their textures (sky maps and their sampling CDF, the moon, clouds)
  next to binding 16 and extend `sky_mode`/`sky_scale`; this ADR gets an addendum per task
  that changes the design.

## Alternatives considered

- **Evaluate Nishita per ray in the shader:** exact, but ~400 exponentials per sky lookup,
  in every bounce that escapes; far too slow for a progressive renderer.
- **Bake on the GPU:** faster for big tables, but a second compute pipeline and a CPU
  mirror anyway for the tests; the CPU bake is fast enough at this size.
- **A world-space table for Nishita:** would rebake on every azimuth change and spend
  resolution on both sides of the sun's symmetric sky.
- **Draw the Preetham sky in the preview too:** consistent, but changes every old
  project's preview and its tests for little gain; the flat colour is its look.

## Addenda

- **Task 4 (solid and gradient skies):** every image-like sky is one **world
  equirectangular map** (`sky::env::EnvMap`: centre column north, `v` = 0 up, linear
  radiance), bound at binding 16 as `sky_mode.x` = 2 and sampled with `u` repeating and `v`
  clamped. A solid sky is a 1×1 map and a gradient a 1 × 256 column, so the shader has one
  sky-map path for them and for the later HDRI and skybox tasks (which convert to the same
  map on load). Each map has a unique `id`; engines re-upload only when it changes.
- **Task 5 (transparent background):** the path tracer stores coverage in the free `w`
  of the normal feature (`features[2i + 1].w`) instead of a new buffer (it already uses
  all 8 storage buffers). The accumulated colour is premultiplied; the trace and display
  passes un-premultiply before tonemapping and write straight alpha to the `Rgba8Unorm`
  output, which PNG export saves as is. The denoiser filters the premultiplied colour and
  the alpha passes through undenoised. Video keeps alpha only as ProRes 4444.
- **Task 2 (HDRI skies):** image skies stay in **their own frame** on the GPU and a
  world → map matrix (`frame.sky_rot`, orthogonal; mirroring makes it a reflection) turns
  lookups, so keying the yaw costs nothing per frame (only the preview's 256 × 128
  background rebakes). They are **importance-sampled** from a 2D CDF (`EnvCdf`, at most
  512 columns, an `R32Float` texture at binding 18) with MIS against BRDF and phase
  sampling, mirroring the sun. Texel weights use each texel's brightest 3 × 3 neighbour,
  because the bilinear lookup spreads bright texels into neighbours a plain luminance
  CDF would rarely pick (fireflies). Files load on the CPU through the `image` crate's
  `hdr` and `exr` features; maps are capped at 8192 columns (≈ 400 MB as `f32` on the
  CPU, 256 MB as half floats on the GPU).
- **Task 3 (skybox):** the six faces are resampled on load into the same map-frame
  equirectangular map an HDRI uses, rather than bound as a cube texture, so the shader,
  the importance sampling and the preview have a single image-sky path. Face convention:
  seen from inside with up at the top, the up and down faces unfolded from the north face;
  Mirror and Yaw fix packs made for other conventions.
- **Task 7 (sun from time):** the scene keeps both the manual angles and the place/date/time,
  and `Sun::position()` resolves them each time it is read rather than the app writing
  computed angles back into the scene; switching modes loses nothing, and keying Time
  animates the sun through the existing track machinery. The clock is the longitude's
  15° zone (no daylight saving or political time zones).
- **Task 10 (moon and stars):** at night the moon **takes over the one directional-light
  slot** (`SkyModel::light_dir`, `light_irradiance`) instead of adding a second light, so
  shadow rays, MIS and fog scattering work unchanged and nothing costs more by day. The
  handover is at the horizon, with the moon fading in to −6° (the sun's light is already 0
  there). The seen moon is the pack's phase texture as a sprite; bounces see a uniform disc
  that matches the shadow rays. Stars are hashed in the shader (no texture), seen only.
  Brightness is artistic (1/400 of the sun), not physical.
- **Task 8 (clouds):** clouds are traced as a **separate slab** after the world's grid (a 2D
  walk over the map's columns), not meshed into the quad grid: the layer repeats to 2048
  blocks round the camera, far outside the loaded area, and can move every frame (keyed
  offsets) without rebuilding anything. Translucency is a per-box chance (path rays) and its
  expected value (shadow rays), like translucent blocks. The preview draws them in the sky
  pass, so they are always behind the world.
- **Task 9 (fog layers):** layers are **Gaussian bands** (`d · e^(−((y − h)/w)²)`), whose
  optical depth along a straight ray has a closed form through erf, so shadow rays and the
  preview stay one evaluation per layer; only free-flight sampling with layers bisects the
  summed depth (32 steps), and with no layers the old closed form runs unchanged. Layers
  are capped at 4 (a fixed uniform array) and are not keyable.
