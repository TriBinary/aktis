# 0013: Water is a refracting surface around an absorbing medium; shadow rays cross it unbent

- **Status:** Accepted (water: M4 task 8; fog: task 9, see "Addendum: fog")
- **Date:** 2026-11-28

## Context

Until M4 water was an ordinary translucent block in the path tracer: with probability alpha
a diffuse surface, else the ray passed straight through, filtered by the dark blue water
colour. Underwater scenes came out too dark, the surface had no reflections, and depth didn't
matter. Real water needs a reflecting/refracting surface and colour that grows with the
distance light travels through it. Constraints: the tracer sees only quads (ADR 0007), not
blocks; the sun is a delta-like light sampled with shadow rays; glowing quads are sampled
with shadow rays and MIS (ADR 0012); everything must run in WGSL on every backend.

## Decision

1. **Water quads** are the quads of the water texture's layer in the translucent pass (the
   engine finds the layer at upload; `frame.lights.y` = layer + 1). Their front normals point
   out of the water (fluid faces wind outwards), so crossing a face against its normal enters
   water and with it leaves.
2. **Surface:** a smooth dielectric, index 1.33, flat (the mesh's slopes, no waves). Each
   crossing reflects with the exact unpolarized Fresnel probability, else refracts (Snell);
   total internal reflection when leaving beyond the critical angle. The texture is not used
   at all; the tint sets the absorption. No η² radiance scaling (consistent with rule 4).
   Water events are not bounces (like glass pass-throughs; at most 16 per path).
3. **Medium:** inside water the throughput is absorbed by `exp(−σ d)` per segment, σ =
   −ln(tint) / 8 blocks per channel (light is filtered by the tint colour after 8 blocks).
   The medium is switched at every refraction. Whether the **camera** starts under water is
   found per sample by tracing straight up: the first water face seen from behind (before any
   opaque surface) means under water.
4. **Shadow rays** (sun, glowing quads) cross water surfaces **unbent**, multiplied by
   1 − Fresnel per crossing and by the absorption of the segments inside water. Caustics are
   not rendered; sunlight under water is a smooth approximation.
5. **No double counting:** a path that refracted since its last bounce and then finds the
   sun disk or a glowing quad doesn't count it (the unbent shadow rays from that bounce
   already did); if it only reflected, it counts fully (no shadow ray follows mirror paths).
   Camera paths (no bounce yet) always count what they see, so the sun glints in water and
   the sky is seen through the water's surface from below.
6. Denoiser features skip water events and come from the first surface behind them (tinted
   by the absorption on the way).

## Consequences

- Water reflects the sky and the shore at grazing angles, shows the floor through shallow
  water and turns blue with depth; underwater views are clear but coloured. GPU tests match
  the closed forms within 0.1–0.7 % (absorption both ways, grazing Fresnel, underwater view).
- One extra upward trace per sample in worlds with water, longer paths under water: +15 %
  per sample on the 26.3 test save at 5 bounces.
- Approximations: no caustics, no light scattering inside water (only absorption), no η²,
  sunlight under the surface ignores refraction. A thin "film" of water on a block side next
  to an opaque block is handled by the mesher's culling (those faces don't exist).
- One constant (8 blocks) sets water clarity for every world; biome water colours would
  change σ through the tint once biomes are read.

## Alternatives considered

- **Keep the M2 alpha pass-through:** no reflections, no depth. Not chosen (M4 goal).
- **Refracted shadow rays / caustics** (photon mapping, manifold next event estimation):
  physically right under a sunlit surface, far more complex. Later, if underwater lighting
  looks wrong.
- **Medium from the block grid** (look up the camera's block on the CPU): exact, but the
  engine has no block grid (only quads), and the app would have to pass it each frame.
- **Rough (microfacet) water surface or wave normal maps:** more natural glints; deferred
  (M4 decision: flat surface).
- **Absorption and scattering (a participating medium):** murky water; the fog medium of
  task 9 may be reused for it later.

## Addendum: fog (2026-11-28, M4 task 9)

**Height fog in the air** (scene `[fog]`): extinction `density · e^(−k (y − base))` per block
(k ≥ 0.01 so the fog has a top and the sun reaches into it), grey extinction, scattering
colour = albedo, Henyey–Greenstein phase function (g 0.6 by default). Shared math in
`aktis_render::fog` (preview and path tracer).

- **Path tracer:** on every path segment in the air, a free-flight distance is sampled
  exactly from the closed-form optical depth; if it comes before the next surface, the path
  scatters there (throughput × albedo): sun and light samples with the phase function (MIS
  like a BRDF), then a phase-sampled bounce (counts towards `max_bounces`, Russian roulette
  as for surfaces). Shadow rays multiply by the fog's transmittance on their air segments,
  which gives light shafts and fog shadows. Inside water there's no fog. Denoiser features at
  a fog vertex: albedo = its colour, normal 0. No fog → no extra random numbers (same images).
- **Preview:** fades each fragment to fog colour × sky colour by the same transmittance.
- **Cost:** heavy where the fog is thick: 34.5 ms/spp at 5 bounces on the Test save with
  density 0.03 at sea level (11.3 without fog), half of it light samples from fog vertices.
- **Alternatives:** homogeneous fog (no top, the sun can't get in), ray marching (biased or
  slow), delta tracking for arbitrary density fields (not needed for an analytic profile),
  fog only as a post effect (no shafts, no scattering).


## Addendum: M13 (2026-12-03)

Decision 2's flat surface and decision 3's 8-block constant are extended by
[ADR 0027](0027-water-waves-and-medium.md): waves tilt the normal of horizontal water faces,
clarity and colour are scene settings, murk adds scattering inside water, and a water plane
can reach the horizon. Still water with clarity 8 and the biome colour is unchanged.
