# 0009: Block textures stay in one array per map, with a layer-size cap

- **Status:** Accepted
- **Date:** 2026-11-28

## Context

Every block texture is a layer of one 2D array texture (`TextureArray`), and every layer has
the size of the largest texture. Vanilla 26.3 needs 64 px (one texture), ~26 MiB. Resource
packs ship 32 px to 512 px textures, and M3 adds two more arrays of the same layout for the
LabPBR `_n` and `_s` maps. Memory for ~1 250 layers, per map, with mips:

| Layer size | One map | Albedo + `_n` + `_s` |
|---|---|---|
| 128 px | 104 MiB | 312 MiB |
| 256 px | 416 MiB | 1.2 GiB |
| 512 px | 1.6 GiB | 4.9 GiB |

A single 512 px texture in a pack would make every layer 512 px. The layout must stay simple
for both engines (the preview samples it by layer; the path tracer by quad layer in WGSL) and
work on Metal, DX12 and Vulkan without bindless textures.

## Decision

1. **Keep one array per map**, all layers the same size; the PBR maps (task 5) use the same
   layer index as the albedo layer, so a quad's single `layer` addresses all three.
2. **Cap the layer size.** The layer size is the largest texture's size, rounded up to a power
   of two, but at most the cap: a user setting ("Max texture size"), 16–512 px in powers of
   two, **default 128 px**, saved in the project settings and part of the load request (Apply
   rebuilds with a new value). The panel shows a memory estimate and warns above 256 px.
3. **Scale big textures down with the mip filter.** A texture larger than the layer size is
   scaled nearest-neighbour to a power-of-two square, then halved with the same 2×2
   linear-light, alpha-weighted box filter as the mips until it fits. The result equals that
   texture's own mip level, so downscaling and mipmapping agree. Smaller textures are still
   scaled up nearest-neighbour. Alpha kinds (opaque/cutout/translucent) come from the
   original pixels.

## Consequences

- Memory is bounded and predictable: layers × cap² × 4 × 4/3 per map.
- High-resolution packs render at the cap. 512 px packs lose detail at the default 128 px;
  users who have the memory raise the cap.
- Packs mixing sizes still waste memory on small textures (a 16 px texture in a 128 px
  layer). Accepted for M3.
- `TextureArray::build_capped` and `MeshAssets::build_capped` take the cap; the old `build`
  uses the default. The Loaded box shows layers, size, memory and how many layers were scaled
  down.

## Alternatives considered

- **No cap.** Simplest, but one big texture can exhaust GPU memory (several GiB with three
  maps), and fails on smaller GPUs.
- **One array per size class** (16/32/64/… px). Saves memory with mixed packs, but every
  quad then needs a class index, the shaders need one binding per class (or a branch), and
  the preview and path tracer both change. Revisit if mixed-size packs are common.
- **2D atlas.** Packs different sizes tightly, but mips bleed between neighbours, UV
  wrapping needs care, and atlas size limits (8 192–16 384 px) are hit quickly at high
  resolution.
- **Bindless texture arrays** (`binding_array`). Not available on every backend wgpu
  supports without native-only features; breaks the "both platforms" rule.
- **Per-map caps** (e.g. smaller normal maps). Adds settings without a clear need; one cap
  keeps the three maps aligned.
