# 0016: Shader-pack uniforms describe a still image taken from the Aktis scene

- **Status:** Accepted (M5 task 6)
- **Date:** 2026-11-29

## Context

Packs read the game's state through about 100 built-in uniforms: camera matrices and
their previous-frame versions, sun and moon positions, time of day (`worldTime`,
`sunAngle`), weather, player state, fog, and the per-draw `gl_*` matrices. They also read
custom uniforms that `shaders.properties` computes from those with an expression language.
Aktis has no game behind it, only a `Scene` (camera, sun azimuth and altitude, sky, fog) and
the world's saved data. It renders still images, warmed up over several frames for temporal
effects. BSL doesn't use `sunPosition` for its sun: it rebuilds the direction from
`sunAngle` (through its custom `timeAngle`) and `sunPathRotation`, i.e. on the game's
east-west arc.

## Decision

1. **Camera.**
   - `gbufferModelView` is the camera rotation alone; positions are camera-relative.
   - `gbufferProjection` is a GL projection (depth −1..1) with near 0.05 and far =
     4 × `far` (the render distance in blocks), as in the game.
   - The previous-frame matrices and `previousCameraPosition` equal the current ones, so
     there are no motion vectors and TAA converges on the still image.
2. **Terrain `gl_Vertex` is camera-relative, as in Iris.** The patcher rewrites `gl_Vertex`
   (and `ftransform()`) as `aktis_Vertex + vec4(chunkOffset, 0)`, where `chunkOffset` =
   mesh origin − camera position, computed in f64. `gl_ModelViewMatrix` is therefore the
   camera rotation, Iris's `modelViewMatrix`/`chunkOffset` pair means the same, and packs
   that use `gl_Vertex.xyz` as a player-space position work. Full-screen passes draw a 0..1
   quad with an orthographic `gl_ProjectionMatrix`. `gl_TextureMatrix[1]` maps lightmap
   coordinates to (v + 8) / 256.
3. **The sun is put on the game's daily arc by its altitude.** `sunAngle` = altitude / 360
   in the east half of the sky (morning) and 0.5 − altitude / 360 in the west half
   (afternoon), continuing below the horizon (night 0.5–1). Then `worldTime` = 24000 ×
   `sunAngle`. `sunPosition`, `moonPosition` and `shadowLightPosition` use Aktis's real sun
   direction. Packs that derive the sun from time (BSL) put it on their own arc at the right
   height and ignore Aktis's azimuth.
4. **A still image has no weather and no player.** Rain, wetness and thunder are 0; there's
   no held item (−1); the player-state flags are 0; `moonPhase` is 0; `screenBrightness` is
   0.5 (the game's default). `eyeBrightness`/`eyeBrightnessSmooth` come from the saved
   light at the camera's block, and `isEyeInWater` from the block itself.
5. **Time is frozen.** `frameTimeCounter` comes from the caller (fixed for a still) while
   `frameCounter` counts warm-up frames. Custom `smooth(…)` returns its target value
   (smoothing has settled), and `random()` is 0.5, so images repeat exactly.
6. **Biomes.** `biome` is plains, matching the M1 fixed tints. `BIOME_*` constants number
   vanilla's biomes alphabetically; names the version lacks are −1.

## Consequences

- Every uniform BSL v10.1.8's enabled programs declare gets a value (103 named values,
  17 of them BSL's custom uniforms); the same holds for Complementary r5.10.
- Moving the sun in Aktis changes BSL's time of day (colours, shadow fade) consistently.
  Aktis's sun azimuth isn't reproduced by packs that compute the sun themselves.
- Animated effects (waves, waving plants, clouds) freeze at the chosen time. M7
  (animation) will advance `frameTimeCounter` and `worldTime`.
- No real biomes: per-biome pack effects (cold, desert, swamp) stay off until Aktis reads
  biomes.
- `centerDepthSmooth` (depth of field focus) is a constant 1.0 until a depth readback
  exists.

## Alternatives considered

- **Driving the time of day from `worldTime` in the scene**, ignoring Aktis's sun direction.
  This would conflict with the path tracer and the preview, which use the scene's sun.
- **Leaving `gl_Vertex` mesh-relative** with the translation in `gl_ModelViewMatrix`.
  Correct for packs that only use the matrices (BSL), wrong for the many that treat
  `gl_Vertex.xyz` as camera-relative.
- **Simulating `smooth` over the warm-up frames.** The result would depend on the number
  of warm-up frames, and the settled value is what a player standing still sees.
