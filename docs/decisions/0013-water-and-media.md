# 0013: Water is a refracting surface around an absorbing medium; shadow rays cross it unbent

- **Status:** Accepted (water, M4 task 8; fog will extend the medium in task 9)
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
