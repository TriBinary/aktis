# 0033: Images past the GPU's limits render tile by tile with the whole image's camera and seeds, denoised per tile with a margin, and put together on the CPU

- **Status:** Accepted (M15 task 9)
- **Date:** 2026-12-04
- **Extends:** [ADR 0031](0031-render-passes-and-light-groups.md), [ADR 0032](0032-render-dumps-adaptive-sampling-and-headless-rendering.md)

## Context

The path tracer's output texture is limited by `max_texture_dimension_2d` (16 384 on Apple
Silicon and DX12), and its accumulation by the storage-buffer binding limit: an 8K image
needs about 0.5 GB without passes and 2.6 GB with them, past the limit on many GPUs.
Until now such canvases rendered smaller ("Over the GPU limit: renders at …").

## Decision

1. **Tiles only when needed:** `TilePlan::new` gives one tile when the image fits the
   device's limits (`PathTracer::tile_limit`), else equal tiles up to 4096 px whose render
   rectangles fit. No setting. Only the path tracer tiles.
2. **Same samples as untiled:** the engine renders a tile's rectangle into a tile-sized
   texture and accumulation, but the camera and each pixel's random seed come from the
   whole image (the frame's `tile` uniform: tile origin, whole size). Tiled and untiled
   renders are equal bit for bit, so tiles join without seams in the raw image and dumps
   from either could be compared.
3. **Tile after tile:** each tile renders to its full spp before the next; keeping all
   tiles' sums on the GPU would bring back the memory limit tiling avoids.
4. **Denoise per tile with a margin:** a tile renders 64 px beyond its core on each side
   (less for small tiles); the denoised core is kept. OIDN never sees the whole image, so
   RAM for denoising stays bounded by the tile.
5. **Assemble on the CPU:** the job runner pastes each tile's raw and denoised image and its
   pass layers into a whole-frame `Assembly`, then writes the frame as usual.
6. **Dumps per tile:** dump format 2 records the tile (core and render rectangles, image
   size). Each finished tile is dumped at once, so a resume reloads finished tiles and goes
   on in the first unfinished one; Merge… merges per tile and pastes.

## Consequences

- The whole frame lives in RAM while it is put together (16 B per pixel, twice with
  denoising, plus passes); the canvas stays capped at 16 384 px. (Since M22 task 7, ADR
  0050, PNG and EXR frames stream to disk tile by tile and Image canvases go to 65 536 px;
  only JPEG frames are still put together.)
- Snapshots are off for tiled renders, adaptive sampling's progress is per tile, and Stop
  leaves later tiles transparent.
- The margin costs extra samples (about 6 % for 4096 px tiles).
- A tile plan depends on the device and settings: a dump made on a GPU with other limits
  doesn't continue on this one (its tiles differ), though Merge… still pastes it.

## Alternatives considered

- **Render the whole image at the texture limit and upscale:** loses detail; the old fit.
- **Interleave passes over all tiles:** progressive over the whole image, but needs every
  tile's sums at once (on the GPU or streamed through the CPU every pass).
- **Denoise the assembled image:** no seams by construction, but ~13 GB of RAM at 16K.
