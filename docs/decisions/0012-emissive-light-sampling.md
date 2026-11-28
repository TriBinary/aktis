# 0012: Glowing quads are sampled as lights from one power-weighted list, with MIS

- **Status:** Accepted
- **Date:** 2026-11-28

## Context

Until M4 the path tracer counted a glowing surface (lava, model `light_emission`, and since
M4 task 5 the block light table) only when a random bounce happened to hit it. That is
unbiased but very noisy for small or distant lights: a torch-lit cave or a lamp at night
converges slowly. The sun already has next event estimation (a shadow ray per hit) with MIS
against BRDF sampling (ADR 0010). Worlds hold from zero to tens of thousands of glowing quads
(the 26.3 test saves: 7 421 and 10 753 at radius 8, mostly lava). The shader may use at most
8 storage buffers per stage on every wgpu backend; it used 6.

## Decision

1. **Lights = quads with a vertex light level > 0.** Built on the CPU at upload
   (`aktis_pt::lights::LightList`) from the quad grid. Quads that glow only through a LabPBR
   emission map (level 0) are not lights; bounces still find them (MIS weight 1).
2. **One global list, picked by power** `area × level / 15` with an alias table (Vose; O(1)
   per pick, 16 bytes per light, one storage buffer, binding 13). The pick probability of a
   quad is recomputed in the shader from the quad itself (`level / total power`), so no
   reverse map is needed.
3. **Point uniform by area, both sides emit** (both sides of every quad are surfaces).
   Solid-angle density `pmf · d² / (area · |cos θ_light|)`.
4. **One shadow ray per surface vertex** to the sampled point, stopping just short of it;
   translucent layers attenuate as for the sun. The emitted radiance at the point is what a
   hit would count: albedo × max(level / 15, map emission) × `EMISSION_RADIANCE`, × the
   texel's alpha for translucent quads (a translucent hit is a surface only with probability
   alpha). Texels the alpha test removes contribute nothing.
5. **MIS, power heuristic,** between the light sample and the BRDF sample (Lambert cosine
   without maps, the GGX mixture with maps), on both sides: the light sample is weighted
   against the BRDF density, and a glowing quad hit after a bounce against the light density
   (distance measured from the last scattering point through translucent layers). At the
   path's last vertex no bounce follows, so the light sample gets full weight.
6. **Worlds without lights** run exactly as before (no extra random numbers or rays).
   `PathTracerSettings::light_sampling` turns the light sampling off for tests and
   comparisons (not in the UI).

## Consequences

- Glowing blocks light their surroundings with far less noise: 12× lower RMSE at 16 spp on a
  floor 5 blocks from a glowstone, 9× with a GGX floor, 3× for a translucent glowing block
  (GPU tests). The averages agree with the hit-only integrator within 1 % (tests) and with an
  analytic integration within 0.6 %.
- `max_bounces` now means: direct light from the sun and from glowing quads at every vertex,
  plus that many bounces; a hit-only render needs one bounce more for the same light.
- One more shadow ray per vertex in worlds with lights: +32–34 % per sample at 5 bounces on
  the real test saves (9.65 vs 7.30 and 13.02 vs 9.72 ms/spp), even where the lights are far
  away and contribute little (a daylit overview with lava in a corner).
- The list ignores distance and orientation: a distant lava lake takes most picks from a
  nearby torch. Many-light scenes will want a spatial structure later.
- 7 of 8 storage buffers are used.

## Alternatives considered

- **Uniform pick** over lights: simpler, but a 1×1 lava face and a torch's thin side would
  be equally likely regardless of size. Not chosen.
- **CDF with binary search:** same quality as the alias table, O(log n) per pick. Not chosen.
- **Light grid / light BVH** (pick by estimated contribution at the shading point): much
  better for many lights, but more memory, build time and shader code. Later, if many-light
  scenes are too noisy (M4 decision: global list first).
- **ReSTIR-style resampling:** best for huge light counts in real time; heavy and
  unnecessary for an offline still renderer at this stage.
- **No MIS** (light samples only, ignore glowing hits after bounces): fails for glossy
  surfaces reflecting a light (high variance) and for map-only emitters. Not chosen.
