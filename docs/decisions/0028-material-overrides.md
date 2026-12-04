# 0028: Material overrides are an ordered scene list resolved into a material table; refractive glass is a medium like water

- **Status:** Accepted (M14 tasks 1–3)
- **Date:** 2026-12-04
- **Extends:** [ADR 0010](0010-path-tracer-material-model.md), [ADR 0013](0013-water-and-media.md)

## Context

The path tracer's materials come from the vanilla look or a LabPBR pack (ADR 0010). M14
asks for material control without a PBR pack: glowing, smooth, metallic, refractive and
subsurface blocks, picked per block, per block tag or per kind of block, and saved with the
project. Glass passed light straight through (tinted, unbent). Constraints: editing a value
must not re-mesh or re-upload the world; old projects must look the same; the shader already
uses all 8 storage buffers per stage; Chunky (GPL-3.0, `Material`, `MaterialsTab`) may only
be read.

## Decision

1. **File format:** an ordered `[[materials]]` list in the scene. Each entry has a `target`
   (`"minecraft:stone"`, `"#minecraft:leaves"` or `"group:glass"`; no namespace means
   `minecraft:`) and optional `emission` (0–16), `smoothness`, `metalness`, `subsurface`
   (0–1), `ior` (1–3) and `refractive` (bool). Unset fields keep the LabPBR map or the
   vanilla look. Not keyed. A file without the list has no overrides (pass-through glass);
   new projects get `group:glass` refractive with ior 1.52 and `group:leaves` /
   `group:plants` subsurface 0.4.
2. **Precedence:** block id > tag > group; among equals the later entry wins. Only the
   winning entry applies (its unset fields fall back, not to a losing entry).
3. **Groups** (Glass, Leaves, Plants, Ores, Metal blocks) are name rules in
   `aktis_scene::MaterialGroup`. **Tags** are read like biomes (ADR 0013's datapack
   order): `data/<ns>/tags/block/*.json` from the jar, then the save's datapacks
   (`replace` honoured), nested tags resolved when asked (`aktis_assets::BlockTags`).
4. **Material table:** `aktis_pt::materials::MaterialMap` resolves the list per block state
   into a uniform table (binding 22, 256 entries × 32 B, entry 0 = none, −1 = unset). A
   per-quad `Rg32Uint` info texture (binding 21, 4096 texels wide) holds each quad's table
   entry and light data, written at upload and when the map changes. Editing a value
   rewrites the table (and the light list for emission); the mesh never changes. The
   preview and shader packs ignore overrides.
5. **Material model:** smoothness and metalness reshape the BRDF through a blend lobe
   (`Reflection::Blend`: dielectric F0 from `ior`, metal F0 from the albedo); emission
   glows in the texture's colour, times Block light strength, and joins the light list.
   Overrides apply with PBR off too.
6. **Refractive glass:** a texel's alpha is the chance of a diffuse hit; otherwise the hit
   is a smooth Fresnel interface (Snell with `ior`). Inside, the ray carries a glass medium
   `{sigma, ior}` (ADR 0013's medium, murk skipped): σ = −ln(tint)/1 block, divided by the
   transmissivity cap (Render › Tint cap, 1–3). Joined glass is one volume: a ray leaves
   only at a face into air. Panes refract too. Shadow rays cross glass unbent and
   attenuated (ADR 0013's double-counting rule); only the High sun mode (ADR 0029) blocks
   them and counts refracted paths.
7. **Subsurface scattering:** thin diffuse transmission. A hit continues through the back
   side with probability `subsurface` (cosine around −n, tinted by the albedo); light
   samples behind the surface count with weight `subsurface · albedo / π`. The value comes
   from the override or, with PBR, the LabPBR SSS channel (blue 65–255 → 0–1).

## Consequences

- Editing overrides is instant; a new world or override list costs one resolve over the
  block states and one info-texture write.
- At most 255 overrides are used (logged past that).
- Glass looks different in new projects than in old ones until the user adds the override.
- No volumetric subsurface: thick blocks look like two thin sheets.
- The Materials tab picks from a list; picking in the viewport waits for M21.

## Alternatives considered

- **Material ids baked into the mesh:** re-meshing on every edit; rejected.
- **Per-field precedence across entries** (a tag's emission plus a block's smoothness):
  harder to explain and to show in the UI; rejected for "one winner".
- **Glass as a thin refracting sheet per face:** wrong for joined blocks (double bending,
  no absorption through the volume).
- **A separate F0 field:** `ior` already sets a dielectric's F0 and metals take the albedo.
