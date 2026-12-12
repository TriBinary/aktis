# 0043: Weather is a scene setting drawn only by shader packs

- **Status:** Accepted
- **Date:** 2026-12-06

## Context

Shader packs read the game's weather (`rainStrength`, `wetness`, `thunderStrength`) and
draw rain and snow with `gbuffers_weather` (M19 task 5). Aktis had no weather: the
uniforms were 0 and the program never ran, so packs' wet surfaces, rain fog and streaks
could not be shown. The world save's own weather is a single moment and not what a render
wants; the user should choose it and animate it.

## Decision

- The scene gets a `[weather]` table with one value, `rain` 0–1 (default 0, clamped when
  read), animatable as the track `weather.rain`. No thunder: `thunderStrength` stays 0.
- Only the shader-pack engine draws it:
  - `rainStrength` = `wetness` = rain (a still image has no build-up);
  - `skyColor` and `fogColor` darken as the game's do, and the stars, sun and moon fade by
    (1 − rain);
  - `gbuffers_weather` draws camera-facing streaks in the block columns within 10 blocks
    of the camera, above each column's highest block, with the jar's `rain.png`, or
    `snow.png` where the column's biome is colder than 0.15, scrolled by
    `frameTimeCounter`. Never in the shadow pass.
- The preview and the path tracer ignore it; the inspector says "Shader packs only."
- The world save's weather is not read.

## Consequences

- Packs' rain looks (wet blocks, puddles, rain fog) work and can be keyed over an
  animation; old projects stay clear.
- The engines disagree on the same scene while it rains; switching engines changes the
  picture. Rain in the path tracer (wet materials, overcast sky) would be its own task.
- Streaks are rebuilt every frame (about 2,000 quads), a small cost only while it rains.
- Biomes without precipitation still rain (open question in shader-packs.md).

## Alternatives considered

- **Read the save's weather.** Rejected: a render picks its own look, and the save's
  value can't be animated.
- **Separate rain, thunder and wetness values.** Rejected for now: thunder only flashes
  in the game and `wetness` follows the rain anyway; a field can be added later without
  breaking files.
- **Weather in every engine.** Rejected for this task: the path tracer would need wet
  materials and an overcast sky model, much larger work than the pack uniforms.
