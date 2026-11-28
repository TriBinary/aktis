# Scene (`aktis-scene`)

## Purpose

Describe *how* to render: camera, sun, sky and fog, as plain, serializable data that the
renderers read and that a future animation system can interpolate.

## Status

**Working** for the current fields (defaults, TOML round-trip, missing fields fall back to
defaults). Height fog (M4): both engines read `[fog]`.

## Design

- Every field is a plain value (number, vector, enum). No GPU handles, no references.
- `#[serde(default)]` everywhere, so old scene files keep loading when fields are added.
- **Conventions:** coordinates are Minecraft's (x east, y up, z south). Camera yaw/pitch follow
  the game: yaw 0 looks south, 90 west, 180 north, 270 east; pitch +90 looks down, −90 up
  (`Camera::forward()`, `Camera::right()`). Sun azimuth is clockwise from north (0 north,
  90 east), altitude above the horizon (`Sun::direction()` points towards the sun).
- **Animation-ready:** M7 will add a timeline that interpolates these values per frame. Keep
  new fields interpolatable (numbers/vectors/colours), or document how they should step.

## File format

TOML, extension `.aktis-scene.toml` (planned). Example:

```toml
[camera]
position = [0.0, 80.0, 0.0]
yaw = 0.0
pitch = 20.0
fov_y = 70.0
exposure = 0.0      # EV; path tracer only (2^exposure before tonemapping)

[sun]
azimuth = 135.0
altitude = 45.0
intensity = 1.0
angular_diameter = 0.53   # degrees; 0 = point light (hard shadows); path tracer only

[sky]
intensity = 1.0
turbidity = 3.0           # haze for the Preetham sky: 2 very clear … 10 very hazy (1.7–10)

[fog]
density = 0.0             # extinction per block at base_height; 0 = no fog
height_falloff = 0.1      # per block: 1/e every 10 blocks upwards (min 0.01)
base_height = 63.0        # world y of `density`
color = [1.0, 1.0, 1.0]   # scattering colour (linear, 0–1): white haze … black smoke
anisotropy = 0.6          # Henyey–Greenstein g (−0.95…0.95), path tracer only
```

Fog extinction at height y: `density · e^(−height_falloff · (y − base_height))`. Files from
before M4 have only `density` (always 0 then) and load with the other defaults.

Breaking changes to this format need a CHANGELOG entry and a migration note here.

## Open questions

- Will a project file bundle scene + world path + asset stack + engine settings? (Default:
  yes, `project.aktis.toml`, decided in M1.)
