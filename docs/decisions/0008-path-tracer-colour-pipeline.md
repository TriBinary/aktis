# 0008: Path-tracer colour pipeline: linear f32 accumulation, exposure, ACES fit, sRGB

- **Status:** Accepted
- **Date:** 2026-11-27
- **Extended by:** [ADR 0030](0030-image-output-and-tonemappers.md) (M15: a choice of tonemapper, float and 16-bit output from the accumulation)

## Context

The path tracer accumulates many noisy samples per pixel into an image that refines over
frames, shows it in the egui viewport and will save it as PNG (M2 task 7). It needs a place
to keep the running sum, a radiance scale, and a way to map unbounded radiance to display
values. The format must work on Metal, DX12 and Vulkan through wgpu.

## Decision

1. **Accumulation:** one `vec4<f32>` per pixel in a read-write **storage buffer** (rgb = sum
   of sample radiance, a = sample count). Pass 0 overwrites, later passes add. Not an
   `Rgba32Float` storage texture: read-write access to that format isn't available
   everywhere without adapter-specific features.
2. **Radiance is linear RGB** (sRGB/Rec. 709 primaries). Textures are decoded from sRGB on
   sampling; tints are decoded in the shader.
3. **Units:** the sun at intensity 1 delivers irradiance π on a surface facing it (so a white
   diffuse surface facing the sun reflects radiance 1); the constant sky (until the Preetham
   sky, M2 task 5) is the preview's sky colour, linear, × 0.5 × intensity.
4. **Display**, in the same compute pass that adds the sample: mean radiance × `2^exposure`
   (`camera.exposure`, EV) → **Narkowicz's ACES fit** per channel → sRGB encoding → written
   to an `Rgba8Unorm` storage texture (sRGB-encoded values in a non-sRGB format, the
   convention egui and readback already use).
5. NaN samples are dropped and sample radiance is clamped to 10⁴ before accumulating.
6. `aktis_pt::color` mirrors the curve on the CPU (`aces`, `linear_to_srgb`, `display`) for
   tests and future export code.

## Consequences

- 16 bytes per pixel: 32 MiB at 1920×1080, 127 MiB at 3840×2160; the engine returns
  `DeviceLimit` if the device's storage-buffer binding limit is lower.
- Exact sums for thousands of samples (f32 precision is ample for 8-bit output).
- The displayed image is tonemapped per pass, so the viewport always shows the current mean;
  PNG export reads the same texture (8-bit). 16-bit PNG/EXR export would read the buffer
  instead (later).
- ACES fit slightly desaturates and shifts hue in bright areas; AgX or other curves can be
  added as options without changing the accumulation.

## Alternatives considered

- **`Rgba16Float` accumulation:** half the memory, but sums of many samples lose precision.
- **`Rgba32Float` storage texture:** read-write access needs adapter-specific format support.
- **A separate display pass:** cleaner separation, but an extra dispatch per pass for no
  benefit while display is a per-pixel function of the sum.
- **Reinhard / no tonemap (clamp):** simpler, but either washed out or harshly clipped
  highlights in sunlit scenes.
