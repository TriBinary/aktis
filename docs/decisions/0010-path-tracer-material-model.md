# 0010: Path-tracer material model: LabPBR 1.3, GGX + Smith + Fresnel, sun MIS

- **Status:** Accepted
- **Date:** 2026-11-28

## Context

M3 makes LabPBR resource packs change how materials react to light in the path tracer. The
`_s` map gives perceptual smoothness, F0 (dielectric) or a metal code, porosity/SSS and
emission per texel (LabPBR 1.3, see `subsystems/assets.md`). The path tracer so far has one
material: Lambert diffuse, with the sun as a small disk sampled by shadow rays and bounce
rays ignoring the disk. Smooth surfaces need a sharp sun reflection, metals need coloured
reflections, and worlds without maps must render exactly as before. The model must run in a
WGSL compute shader on every wgpu backend and be checkable on the CPU.

## Decision

1. **Only LabPBR 1.3** is read (`decode_specular`). Older LabPBR versions and other PBR
   layouts are read as 1.3.
2. **Material per hit** (`aktis_pt::brdf::Material`, mirrored in `trace.wgsl`):
   - GGX alpha = LabPBR roughness `(1 − smoothness)²`, at least `ALPHA_MIN` = 0.002 (no
     perfect mirrors: the sun's light samples couldn't reach them).
   - Green 0: **no specular lobe** (plain Lambert). This is the default for unmapped textures,
     so they keep the vanilla look; real dielectrics in packs use F0 ≥ ~0.02 (green ≥ 5).
   - Green 1–229: dielectric, F0 = G/255, **Schlick** Fresnel. Diffuse = Lambert ×
     (1 − F(n·v)) (1 − F(n·l)) (reciprocal, and diffuse + specular ≤ 1).
   - Green 230–237: the spec's metals, **exact conductor Fresnel** from n, k per RGB channel,
     multiplied by the albedo (LabPBR: the albedo tints metal reflections); no diffuse.
   - Green 238–255: metal with F0 = albedo (Schlick); 255 per spec, 238–254 (unlisted)
     treated the same; no diffuse.
   - Specular: GGX distribution × height-correlated Smith visibility × Fresnel. Single
     scattering only.
3. **Sampling:** the specular lobe by GGX visible normals (Heitz 2018) with probability
   Schlick-F(n·v) clamped to 0.05–0.95 for dielectrics (1 for metals, 0 without a lobe), else
   cosine-weighted; the path weight is f·cos / (mixture pdf).
4. **Sun MIS:** shadow-ray samples of the sun disk (uniform in its cone, density 1/Ω) and
   BRDF-sampled bounce rays that escape inside the disk are combined with the **power
   heuristic**. A point sun (diameter 0) keeps light sampling only. Camera rays (and rays
   that only passed through glass) still see the disk directly, as before.
5. **Translucent blocks** keep the M2 pass-through: the material applies only when the ray
   takes the "surface" branch (no refraction until M4).
6. **Worlds without maps** run the M2 Lambert integrator unchanged (same random numbers), so
   vanilla images are identical; the maps' presence is a frame flag.

## Consequences

- Smooth surfaces show a correct, sharp sun reflection; metals reflect the sky and sun in
  colour; rough metals lose some energy (no multiple scattering) and look slightly dark.
- The CPU mirror (`aktis_pt::brdf`) is tested for reciprocity, energy ≤ 1, a pdf that matches
  the samples and exact Lambert for the default texel; GPU tests check a mirror against the
  sky and the gold highlight against disk radiance × conductor Fresnel (catches double
  counting).
- Two code paths in the shader (with and without maps) must be kept consistent with the CPU
  mirror; the no-maps path must not change.
- Porosity, subsurface scattering, height (POM) and the `_n` AO channel stay unused.
- Emission from the `_s` alpha (task 9) is added as max(light level / 15, map); emissive
  surfaces are still not sampled as lights (M4); only the sun gets MIS.

## Alternatives considered

- **Disney/Burley diffuse with retro-reflection.** More realistic grazing diffuse but not
  reciprocal and adds a parameter LabPBR doesn't give. The Fresnel-weighted Lambert is simple
  and energy-safe.
- **Schlick for metals too** (F0 from n, k). Cheaper, but the spec lists n and k so packs
  expect the real curve; the exact formula costs a few instructions.
- **Multiple-scattering energy compensation** (Kulla–Conty). Needs precomputed tables
  (textures or buffers); deferred until rough metals visibly suffer.
- **Treat 230–255 all as albedo metals** (as some shader packs do). Ignores the spec's table;
  rejected.
- **Light sampling only, no MIS.** Simple, but smooth surfaces then show the sun as noise or
  not at all (a near-mirror's lobe is far narrower than the disk's samples cover).
- **Spectral rendering for conductors.** Better gold/copper hues, but the whole renderer is
  RGB (see open questions in `path-tracer.md`).
