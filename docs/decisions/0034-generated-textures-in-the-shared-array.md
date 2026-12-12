# 0034: Generated textures are packed, several to a layer, into the shared texture array, whose layer size rises for them

- **Status:** Accepted (M16 tasks 2–3)
- **Date:** 2026-12-04
- **Extends:** [ADR 0009](0009-texture-arrays-with-a-size-cap.md)

## Context

Sign text and banner designs are pictures no texture file holds: Aktis draws them on the CPU
from the pack's font, banner masks and the save's NBT. Every engine (preview, path tracer,
shader packs) samples blocks from one texture array of equal layers (ADR 0009), and the
shader-pack engine turns that array into its atlas. Sign text needs about 96 texels per
block to stay readable; vanilla block textures are 16 px.

## Decision

1. **Same array, no new binding:** generated images become extra layers of the shared
   `TextureArray` (`build_with_images`), after the textures. Quads point at them with a
   layer and a UV rectangle like any other quad, so no engine changes.
2. **Several to a layer:** images are shelf-packed (tallest first) with a 2-texel
   transparent gutter so mips and filtering don't bleed between them; an image that fills
   the layer has no gutter. `PackedImage { layer, uv }` says where each landed.
3. **Layer size rises:** the natural size is at least the next power of two of the largest
   image side, within the cap (default 128). A selection with signs or banners therefore
   has 128 px layers; one without keeps its old size. Under a lower cap images are halved
   until they fit (blurrier text).
4. **Shared designs:** the caller dedupes images (identical banner designs share one).

## Consequences

- A world with signs uses a 128 px array: 4× the memory of a 64 px one (26.3 vanilla: about
  104 MiB instead of 26 MiB). Each sign side with text adds about a quarter of a layer.
- Generated layers have no LabPBR maps; they're diffuse in the path tracer.
- Map pictures (one per map id) and text display tiles (M16 task 8) use the same path,
  packed after the block entities' images.

## Alternatives considered

- **A second texture array or atlas for generated images:** sharper control of its size, but
  every engine and shader-pack program would need another binding and a per-quad switch.
- **Quads per glyph:** no new textures, but thousands of tiny quads per sign, and glyph
  pages of other sizes in the array anyway.
- **Keep the layer size and squeeze the text:** at 64 px a sign's text is 32 texels wide per
  line, unreadable.
