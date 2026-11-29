# 0015: Shader packs get a 2D atlas and their own vertex buffers, built from the shared mesh

- **Status:** Accepted (M5 task 5)
- **Date:** 2026-11-29

## Context

Packs are written for the game's terrain:
- a 2D block atlas (`gtexture`, `normals`, `specular`, with an `atlasSize` uniform), where
  texture coordinates are atlas coordinates and parallax or `mc_midTexCoord` maths stays
  inside a tile;
- a vertex format with more than Aktis's 16-byte mesh vertex: a lightmap coordinate
  (`gl_MultiTexCoord1`), a block id from the pack's `block.properties` (`mc_Entity`), the
  tile centre (`mc_midTexCoord`), a tangent and the offset to the block centre
  (`at_midBlock`).

Aktis has one meshed representation for every engine (`WorldMesh`, ADR 0006/0007): a
texture array, section-local fixed-point positions, and no block identity per quad. The
saved light is in the world grid (M5 task 4). The patcher (ADR 0014) gives vertex inputs
fixed locations by meaning.

## Decision

1. **The mesher records where each quad came from.** `MeshData::origins` holds one
   `QuadOrigin` per quad: the block position inside the section, the kind (block, fluid,
   entity), and the block state. That's 6 bytes per quad. Entity quads take the block that
   holds their centre, nudged against the face normal. The preview and the path tracer
   ignore it.
2. **A 2D atlas is built from the texture array.** Every layer has the same size
   (ADR 0009), so the atlas is a near-square grid of equal tiles in layer order. Atlas mip k
   is the grid of each layer's mip k, so no tile bleeds into another. The LabPBR normal and
   specular atlases use the same layout. The atlas is limited to the device's
   `max_texture_dimension_2d` (`aktis_sp::atlas`).
3. **Pack vertices are 52 bytes**, matching Iris's terrain format at the patcher's
   locations:

   | Location | Data | Format |
   |---|---|---|
   | 0 | position relative to the mesh origin | `Float32x3` |
   | 1 | colour: tint, alpha = ambient occlusion (`separateAo` style) | `Unorm8x4` |
   | 2 | atlas UV | `Unorm16x2` |
   | 3 | lightmap: block × 16, sky × 16 | `Float16x2` |
   | 4 | normal | `Snorm8x4` |
   | 6 | `mc_Entity`: id, render type (−1 block, 1 fluid) | `Float32x2` |
   | 7 | `mc_midTexCoord` | `Unorm16x2` |
   | 8 | `at_tangent` | `Snorm8x4` |
   | 9 | `at_midBlock`: (centre − vertex) × 64, w = −1 | `Float16x4` |

   All of these are float formats, because packs declare these inputs as `vec*`. Quad
   order and the shared index pattern stay as in `WorldMesh`.
4. **Block ids** come from `block.properties`, preprocessed like the other properties
   files. An entry is `name` or `[ns:]name:key=value…`, comma alternatives are allowed, the
   first matching entry wins, and an unlisted block gets −1. Fluid faces use the id of
   `water` or `lava`, which covers waterlogged blocks. Entity quads get −1. Tags (`%…`)
   aren't supported.
5. **Lighting is flat, with no ambient occlusion yet.** A face lying on its block's boundary
   takes the saved light of the block it faces; anything else (plants, slab tops, water
   below full height, entities) takes its own block's light. Alpha (AO) is 1.

## Consequences

- Shader-pack vertex memory is 3.25 × the preview's: on the Test save, radius 4 is 92 MiB
  and radius 8 is 274 MiB (1.38 M quads). M8 (big worlds) has to address this, for example
  by dropping unlit cave walls or streaming sections.
- The atlas is small, because the tiles are only as big as the largest texture (Test save:
  180 tiles of 64 px, 896×832). With the 128 px cap, 4 096 tiles fit in 8 192².
- BSL's `block.properties` gives 98 % of the quads at spawn an id.
- Pack integer attribute declarations (`in ivec2 mc_Entity`) don't match the float formats.
  Task 7 will report that as an error until a pack needs it.
- `vaUV1` (overlay, location 5) and `at_velocity` aren't in the buffer. Task 7 must supply
  constants if a program declares them.
- Smooth lighting, AO and the directional shade (Iris `oldLighting`) are open questions.
  The flat values are what the save holds.

## Alternatives considered

- **Patching texture lookups to sample the array.** Packs compute atlas coordinates
  themselves (parallax, `atlasSize`, `mc_midTexCoord`), so the array can't stand in.
- **Recovering blocks from quad centres instead of recording origins.** It fails for faces
  on block boundaries and for entities, and it costs a grid lookup per quad anyway.
- **A packed 32-byte vertex** (fixed-point positions, integer ids). Packs use `gl_Vertex`
  directly, and integer formats can't feed `vec4` inputs.
- **Building the atlas with a rectangle packer**, as the game does. With equal tiles a grid
  is exact, and mips stay inside their tiles.

## Addendum (2026-11-29, M5 task 6)

Pack vertex positions stay relative to the mesh origin; the patcher makes `gl_Vertex`
camera-relative by adding the `chunkOffset` uniform (ADR 0016).

## Addendum (2026-11-29, M5 task 8)

The colour atlas is uploaded as `Rgba8Unorm` and sampled raw (gamma-encoded), like the
game's GL textures; packs linearize it themselves (`pow(albedo, 2.2)`). It was first
uploaded as `Rgba8UnormSrgb`, which would have linearized twice.
