# 0017: Shadow compares stay manual, with GL's 2×2 filter emulated

- **Status:** Accepted
- **Date:** 2026-11-30

## Context

Packs read the shadow map in two ways:

- **Plain reads:** `texture2D(shadowtex0, uv).r` gives the depth.
- **Compares:** `shadow2D(shadowtex0, vec3(uv, z))` on a `sampler2DShadow`, or
  `texture(shadowtex0, vec3(…))`, gives 1 where `z` is in front of the stored depth.

OptiFine and Iris turn on GL's depth-compare mode when the pack sets
`const bool shadowHardwareFiltering = true;`. With a linear filter, GL then compares the four
texels around the point and blends the four results bilinearly, so shadow edges are soft
(hardware PCF). Both target packs set it and use `shadow2D`. BSL adds 9 compares of its own
on top; Complementary adds up to 16.

GLSL can't declare a depth texture once samplers are split, as the patcher does (ADR 0014),
so naga rejects a comparison sample on the `texture2D` it sees ("Invalid scalar"). Since M5
the patcher has replaced every compare with a helper that reads one texel and compares by
hand. That gives hard edges, and BSL and Complementary look blockier than in game.

The filter is a pack-wide setting, read from `const` declarations in any program. A program
is compiled before the runner has seen the other programs' consts, so the patcher can't pick
the code per pack when it writes a program.

## Decision

1. **Compares stay manual.** Every compare helper (`aktis_shadow2D`, `aktis_shadow2DLod`,
   `aktis_shadow_texture`, `aktis_shadow_textureLod`) calls one helper, `aktis_shadow_cmp`.
   It reads texels with `texelFetch`, so the bound sampler doesn't matter, and compares with
   GL's default function (`z <= depth`).
2. **GL's 2×2 filter is emulated when the pack asks for it.** If the filter is on, the helper
   does what GL does:
   - find the four texels around `uv × size − 0.5`;
   - compare each one;
   - blend the four results with the fractional position.

   Coordinates are clamped to the edge. If the filter is off, the helper compares one texel
   (`floor(uv × size)`), which matches a nearest filter.
3. **A specialization constant switches the filter.** The helper reads
   `layout(constant_id = 0) const bool aktis_shadow_filter`, which naga keeps as an override
   (`compile::SHADOW_FILTER_CONSTANT`). When the runner makes a pipeline, it sets the value
   for each stage that has the override, so the shader isn't compiled again and doesn't
   branch per pixel.
4. **One setting for both maps.** The filter is on when `shadowHardwareFiltering0` is true,
   or `shadowHardwareFiltering` is true and `shadowHardwareFiltering0` isn't set, and
   `shadowtex0Nearest` (`shadowtexNearest`, `shadow0MinMagNearest`) is off.
   The value comes from `ShadowSettings::compare_filter`. A pack that asks for something
   different on `shadowtex1` gets a warning. Compares often reach the texture through a
   function parameter (BSL's `texture2DShadow(sampler2DShadow shadowtex, …)`), so at the
   call site the patcher can't tell which map it is.
5. **Plain reads of `shadowtex0/1` stay nearest.** The copies are `R32Float`, which is only
   filterable with `FLOAT32_FILTERABLE`. Aktis doesn't request that feature.
6. **`shadowcolor` sampling follows Iris:** linear when the format allows it, nearest when
   `shadowcolorNNearest` is set.

## Consequences

- Shadow edges are soft as in game. A filtered compare costs four texel reads and a
  constant check. The constant check is folded out when the pipeline is built.
- Shaders are compiled once per pack, as before. The filter only changes pipeline creation.
- Code that writes MSL or HLSL straight from a compiled module (the census) has to resolve
  the override first: `naga::back::pipeline_constants::process_overrides`.
- Gaps:
  - one filter for both maps;
  - plain reads of the depth copies are never linear;
  - `shadow2D` with a level of detail ignores the level (the maps have no mips);
  - `textureProj` and other compare forms on shadow samplers aren't rewritten.
- If packs need per-map filtering, the patcher can pass the map's index into the helper
  where the call site names the texture.

## Alternatives considered

- **Real depth textures with hardware compare.** Patch naga's module after parsing: retype
  the `texture2D` as a depth image and turn the manual helper into a comparison sample.
  This gives true hardware PCF and one read instead of four. It means rewriting naga IR
  (image class, sampler type, expressions) on every program, and the depth copies would have
  to become depth textures that the compare sampler can read on Metal, DX12 and Vulkan.
  Not chosen for M6 because it is too risky for what it gains. The emulated filter gives the
  same image.
- **Choose the helper at compile time.** Compile every program twice, or read all consts
  before compiling any program. Either way the patcher would need to know the setting.
  Not chosen: it slows pack builds or splits compiling in two, for a value a pipeline
  constant carries for free.
- **A uniform flag.** Not chosen: it adds a hidden uniform to every block that compares, and
  a branch per pixel.
- **Always filter.** Not chosen: packs that leave `shadowHardwareFiltering` off, and packs
  that set `shadowtex0Nearest`, expect hard compares, often because they do their own
  filtering.

Reference: GL 4.6 core spec §8.23 (texture comparison) and §8.14 (linear filtering); the
OptiFine shader documentation and Iris's shadow directives were read for the option names.
No code copied.
