# 0050: Tiled PNG and EXR frames stream to their files tile by tile, so Image canvases go up to 65 536 px

- **Status:** Accepted (M22 task 7)
- **Date:** 2026-12-08
- **Extends:** [ADR 0033](0033-tiled-rendering.md)

## Context

ADR 0033 renders images past the GPU's limits in tiles but puts the whole frame together in
RAM before writing it (16 B per pixel, twice with denoising, plus the pass layers: ~13 GB
at 16 384²), so the canvas stayed capped at 16 384 px. A 65 536² frame would need 64 GiB
for the raw image alone.

## Decision

1. **Canvas cap:** Image canvases go up to 65 536 px a side; Video stays at 16 384. The
   preview and shader-pack engines render a larger canvas fitted to the GPU, as before.
2. **Stream PNG and EXR:** every tiled frame saved as PNG, 16-bit PNG or EXR goes to its
   files tile by tile (`aktis_render::export::TileStream`), whatever its size. The EXR copy
   and the pass PNGs are streams too, one each. Files are written as `<file>.part` and
   renamed when the last tile is in; Cancel, a failure or quitting deletes them.
3. **EXR:** a tiled EXR (32-bit float, ZIP) whose tiles are the frame's tile cores, written
   in any order (line order unspecified) with the `exr` crate's block writer on a thread of
   its own. A new tile waits until that thread has taken the last one.
4. **PNG:** rows written through the `png` crate's stream writer (now a direct dependency)
   a band at a time, a band being one row of tiles (8 or 16 bits per sample). The stream
   holds the bands begun and not written: about 2 GiB for a 16-bit band 65 536 px wide
   and 4 096 rows tall.
5. **JPEG** stops at 16 384 px: a tiled JPEG frame is still put together in RAM; the history
   Export greys JPEG out for larger renders, and a job asking for a larger JPEG writes PNG
   and logs it.
6. **Stop** finishes the streamed files with the tiles done, the tile with the denoiser
   (raw) and the current tile as far as it got; tiles that never came are transparent.
7. **Backpressure:** a finished tile waits while one is queued for the writer, so the writer
   holds at most one tile's images besides the streams' buffers.
8. **Dumps and resume** stay per tile (ADR 0033); a resumed frame streams again from its
   tile dumps.

## Consequences

- Writing a frame needs about one row of tiles of memory per PNG and one tile per EXR
  instead of the whole frame; a 65 536² 16-bit PNG still needs ~2 GiB for its band.
- EXR frames of tiled renders are tiled EXRs (readers handle both), with tiles up to
  4 096².
- A stopped denoised frame mixes denoised tiles with raw ones.
- Exporting a very large render from the history still reads the whole file.
- Checked by `export::stream` unit tests, `streamed_tiled_frames_equal_whole_frames` and an
  opt-in 32 768² test (`AKTIS_TEST_BIG_RENDER`).

## Alternatives considered

- **Keep the assembly, memory-mapped to a temporary file:** simple, but writes every pixel
  twice and still needs a scratch file the size of the raw frame (64 GiB at 65 536²).
- **Scanline EXR:** a band of f32 layers would need ~4 GiB per layer at 65 536 × 4 096.
- **Stream only above 16 384 px:** two write paths for the same formats; streaming always
  keeps one path tested.
- **Smaller EXR tiles (64²):** fewer bytes per chunk, but frame tiles wouldn't line up with
  them, so the stream would need to buffer partial EXR tiles across frame tiles.
