# 0032: Render dumps are zstd files of the raw accumulation tied to a project hash and sample ranges; adaptive sampling adds a layer; `aktis render` runs the queue machinery without a window

- **Status:** Accepted (M15 tasks 6, 7 and 11)
- **Date:** 2026-12-04
- **Extends:** [ADR 0008](0008-path-tracer-colour-pipeline.md), [ADR 0031](0031-render-passes-and-light-groups.md)

## Context

Long renders need to survive a quit or crash, go on later with more samples, and be split
across machines. Noise is uneven across an image, so uniform sampling wastes samples on
clean pixels. Render farms and scripts need to render without a window. Chunky has render
dumps, `-merge-dump` and `-render`; its code was read for behaviour only (RenderDump,
command-line options), none was copied.

## Decision

1. **A dump is the raw accumulation:** every layer's sums and the denoiser feature sums, as
   `f32`, compressed with zstd (level 3), behind a small little-endian header (magic
   `AKTISDMP`, version 1, size, layers, samples, frame, hash, sample ranges, the project
   text). Tonemapping, post and denoising happen when the image is made, so a dump keeps
   everything a later export needs.
2. **Seed offset and ranges:** the shader seeds sample `i` as `offset + i`. A dump records
   the sample ranges it holds. Merging adds sums and is refused for overlapping ranges, so
   two machines that render one image must use different offsets (`--seed-offset`).
3. **Project hash:** a dump stores an FNV-1a hash of the project without the settings that
   don't change samples (post, spp, denoise, snapshots, dumps, shader pack, output, views,
   canvas, watch), with paths reduced to file names, plus the image size. Continue, resume and
   merge require the same hash; a dump of another hash is ignored and overwritten.
4. **When:** path-traced jobs dump every `[engine] dump_every` minutes (default 10), on Stop
   and on quit, to `<project>/dumps/<frame stem>.dump`, written by the job's writer thread
   (to `.part`, then renamed). A finished frame's dump is deleted unless `--dump` asked to
   keep it. A queue frame starts from its dump when hash, frame, size and range match.
5. **Adaptive sampling** adds one accumulation layer, after the others, whose `x` sums the
   squared luminance. A pixel with at least 16 samples stops when the standard error of its
   mean luminance is below the noise threshold times max(mean, 0.01 / 2^EV). The CPU counts
   stopped pixels every 16 passes; the render ends when all stopped or at spp.
6. **Headless:** `aktis render` (in `aktis-app`, no new crate) opens its own GPU device and
   drives the same `JobRunner` the queue uses, so command-line output equals the app's.
   `--set key=value` edits the project TOML by dotted path before parsing. Exit codes: 0
   done, 1 failed, 2 bad arguments.

## Consequences

- Dumps are as large as the accumulation before compression (16 B per pixel, 80 B with
  passes, +16 with adaptive), and the format is tied to the layer layout: a layout change
  needs a new version.
- A changed setting outside the hash list makes old dumps unusable (intended), and a
  hashed setting that doesn't really change samples (a post key on the timeline) does too.
- Adaptive sampling's count is a blocking read-back every 16 passes; the threshold is per
  pixel luminance, so colour noise in equal-luminance pixels is not seen.
- The command line can't show a window or a world picker: a project's world must be found
  from its file.

## Alternatives considered

- **Store the tonemapped image or the EXR:** can't resume or merge exactly.
- **Random seeds per machine:** a repeated seed would merge the same samples twice without
  any sign; explicit ranges make that mistake an error.
- **Hash the whole project file:** a post or spp change would make dumps unusable.
- **A tile- or block-based adaptive test:** smoother, but needs shared memory and a second
  pass; per pixel was enough for the test scene.
- **A separate `aktis-cli` binary:** duplicates the app's job and world loading.
