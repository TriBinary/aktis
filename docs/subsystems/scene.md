# Scene (`aktis-scene`)

## Purpose

Describe *how* to render: camera, sun, sky and fog, as plain, serializable data that the
renderers read and that a future animation system can interpolate.

## Status

**Working** for the current fields (defaults, TOML round-trip, missing fields fall back to
defaults). Height fog (M4): both engines read `[fog]`; fog layers (M12, `[[fog.layers]]`): the path tracer and the preview, not shader packs. `camera.roll` (M7): all three engines
apply it; `Camera::basis()` gives the rolled image axes. The timeline (M7): the `timeline`
module reads, writes and evaluates `[timeline]` (`Timeline::scene_at`). Project files (M7):
read and written by `aktis-app` (`project_file.rs`); see "Project file".
Project format 2 (M9 task 2: project folders, Image/Video mode, canvas, views): read and
written by `aktis-app` (`project_file.rs`, `project_dir.rs`); format-1 files still open. See
"Project format 2". Camera lens (M11 task 1, ADR 0025): `camera.aperture` and
`camera.focus_distance`, read by the path tracer; files without them are pinhole. Aperture
shape (task 3): `camera.aperture_shape` and `camera.aperture_mask`. Lens shift (task 4):
`camera.shift_x`, `camera.shift_y`, read by all three engines. Orthographic (task 5):
`camera.projection` (`perspective` | `orthographic`) and `camera.ortho_height`, read by all
three engines. Wide projections (task 6): `fisheye`, `stereographic`, `equirectangular`,
`panoramic_slot` (`Projection::is_raster` is false: the path tracer traces them, the
preview draws them from six cube faces, shader packs draw a perspective stand-in). VR
stereo (task 7): `ods_left`, `ods_right`, `ods_stacked` and `camera.eye_separation`; the
eye offset is path tracer only (the preview shows both eyes alike). Sky model (M12 task 1, ADR
0026): `sky.model` (`preetham` | `nishita` | `solid` | `gradient`); files without it keep
Preetham, new projects write `nishita`. Solid and gradient skies (task 4): `sky.color` and
`[[sky.gradient]]` stops (`Sky::gradient_stops()` cleans them up: elevations clamped to
±90°, at most 8, sorted, the default gradient when fewer than 2 remain). Transparent
background (task 5): `sky.transparent`, default false. Sun from time (task 7):
`sun.mode`, `latitude`, `longitude`, `date`, `time` (track `SunTime`, not wrapping);
`Sun::position()` resolves the mode to `(azimuth, altitude)` with `solar::position`
(Meeus's low-accuracy apparent longitude, declination and equation of time; UTC offset
`round(longitude / 15)`; no refraction) and `direction()` uses it. Engines read
`position()`/`direction()`, never the two fields. Image skies (task 2): `[sky.map]`
(`SkyMap`, `MapProjection`); `sky.map.yaw` is the track `SkyMapYaw` (wraps like the
azimuth). Skyboxes (task 3): `sky.map.faces` in `SKYBOX_FACES` order (east +x, west −x,
up, down, south +z, north −z), each seen from inside with up at the top; the up face's
bottom edge meets the north face's top, the down face's top meets its bottom; yaw, pitch,
roll and mirror turn it like an HDRI. Seen brightness (task 6): `sun.seen_intensity`, `sun.draw_disc`,
`sky.seen_intensity`; the two intensities are tracks. Clouds (task 8): `[clouds]` (`Clouds`; `cell_size()` ≥ 1, `thickness()` = a third of
it, `CLOUD_RANGE` = 2048); `clouds.height`, `offset_x`, `offset_z` are the tracks
`CloudHeight`, `CloudOffsetX`, `CloudOffsetZ`. Weather (M19 task 5c, ADR 0043):
`[weather]` (`Weather`: `rain`; `rain()` clamps to 0–1, NaN to 0), track `weather.rain`;
files without it are clear; only shader packs draw it. Night (task 10): `[night]` (`Night`:
`moon`, `stars`, `phase`; `night.moon` and `night.stars` are tracks since M20, `phase`
isn't); `Scene::moon_phase()` gives `night.phase` with a
manual sun and `solar::moon_phase` (the mean lunar month from a new moon on 2000-01-06
18:14 UT, cut into eight phases centred on the named ones, Minecraft's numbering) with a sun
from time. Water (M13, ADR 0027): `[water]` (`Water`: `waves` `still` | `noise` | `tiled`,
`wave_height`, `wave_frequency`, `color_mode` `biome` | `custom`, `color`, `clarity`,
`murk`) and `[water.plane]` (`WaterPlane`: `enabled`, `height`, `outside_only`). Files
without `[water]` keep still water, the biome colour and clarity 8; new projects write
`noise`. `wave_amplitude()` is 0 for still water; `absorption_distance()` and
`frequency()` clamp to `MIN_WATER_CLARITY` and `MIN_WAVE_FREQUENCY`…`MAX_WAVE_FREQUENCY`;
`WaterPlane::surface_y()` = `height + 1 − WATER_SOURCE_DROP` (the top of a source block).
Tracks: `water.wave_height`, `water.wave_frequency`, `water.color`, `water.clarity`,
`water.murk`, `water.plane.height`; modes and switches are not keyed. Materials (M14, ADR
0028): `[[materials]]` (`MaterialOverride`: `target` = `MaterialTarget` block id, `#tag` or
`group:<id>` of `MaterialGroup`, plus optional `emission`, `smoothness`, `metalness`,
`ior`, `refractive`, `subsurface`; `MAX_MATERIALS` = 255 used), path tracer only; since
M20 task 3 the set number fields are tracks `materials.<target>.<field>` (the last entry with
that target, the one that wins; `refractive` isn't keyed); files without it have no overrides, new projects get
`MaterialOverride::new_project_defaults()`. `[block_light]` (`BlockLight`: `strength`,
track `block_light.strength`; `strength()` clamps to ≥ 0). Post (M15 task 2): `[post]`
(`Post`: `tonemapper`, a `Tonemapper` `aces` | `agx` | `hable` | `reinhard` | `none`, with
`ALL`, `label()` and `code()` 0–4 for the shaders), not animatable; files without it keep
ACES. Light groups (M15 task 4, ADR 0031): `[post.light_groups]` (`LightGroups`: `sun`,
`sky`, `block`, each a `LightGroup` with `strength` and `color`; `weight()` = strength ≥ 0 ×
colour clamped to 0–1, `weights()`, `is_identity()`; `MAX_GROUP_STRENGTH` 8 for the UI),
used only with the path tracer's Passes on; tracks `post.light_groups.<group>.strength` and
`.color` (vec3). `Scene::eq_except_post` compares everything but `post`, so engines can tell a change
that only needs a redraw from one that needs new samples. Props (M17 task 4, ADR 0037):
`[[props]]` (`Prop`, module `prop`), see "Props"; every engine draws them through its prop
layer (render-core.md → "Props"). Clip box (M18 task 3, ADR 0039): `[clip]` (`Clip`:
`enabled`, `min`, `max` as `Vec3`; `blocks()` rounds and orders the corners and is `None`
when off, `space()` gives the kept faces `lo .. hi + 1`, `keeps(pos)`), tracks `clip.min`
and `clip.max` (vec3); files without it have no clip box.

## Design

- Every field is a plain value (number, vector, enum). No GPU handles, no references.
- `#[serde(default)]` everywhere, so old scene files keep loading when fields are added.
- **Conventions:** coordinates are Minecraft's (x east, y up, z south). Camera yaw/pitch follow
  the game: yaw 0 looks south, 90 west, 180 north, 270 east; pitch +90 looks down, −90 up
  (`Camera::forward()`, `Camera::right()`). Sun azimuth is clockwise from north (0 north,
  90 east), altitude above the horizon (`Sun::direction()` points towards the sun).
- **Animation-ready:** M7 adds a `timeline` module (`Planned`) whose `Timeline::scene_at`
  evaluates per-property keyframe tracks into a plain `Scene` per frame (ADR 0018,
  [animation.md](animation.md)). Keep new fields interpolatable (numbers/vectors/colours),
  or document how they should step; angles that wrap must be listed in `animation.md`.

### Props (`prop`, M17 task 4; M20 task 6)

Players, armor stands and a few mobs placed by hand: `Scene::props`, at most `MAX_PROPS`
(64) drawn.

| Piece | Detail |
|---|---|
| `Prop` | `name`, `kind` (`player` \| `armor_stand`), `position` (feet, world blocks), `yaw` (degrees, the game's: 0 south, 90 west), part angles `head`, `body`, `left_arm`, `right_arm`, `left_leg`, `right_leg` (x, y, z degrees, the armor stand `Pose` convention), `skin` (project-relative PNG, empty = the default skin), `model` (`classic` \| `slim`), `arms`, `base_plate`, `small` (armor stands). The pose fields are flat on the prop (no nested table) |
| Mob kinds (M20) | `cow`, `pig`, `chicken` (`variant` `temperate` \| `cold` \| `warm`), `mooshroom` (`variant` `red` \| `brown`), `sheep` (`color`: a dye name, empty = white; `sheared`), `squid`, `glow_squid`. Every mob has `baby`. `PropKind::is_mob`, `variants()` (first = default), `fields()`. A mob animates only `position`, `yaw` and `head` (added to the model's own head angles); its other pose fields and `equipment` are ignored |
| `PropEquipment` (M20) | `Prop::equipment`, players and armor stands only: item ids `head`, `chest`, `legs`, `feet`, `mainhand`, `offhand` (empty = nothing; no namespace = `minecraft:`) and `head_dye` … `feet_dye` (`DyeRgb`, `#rrggbb` in files, for leather). No trims, glint or other components. `EquipmentSlot` names a slot; `item`, `item_mut`, `dye`, `dye_mut` reach it |
| `Prop::new(kind, name, position)` | The kind's default pose: zero for players, `PropPose::ARMOR_STAND` (the game's: left arm (−10, 0, −10), right arm (−15, 0, 10), left leg (−1, 0, −1), right leg (1, 0, 1)) for stands |
| Names | Unique in the scene; `valid_prop_name`: 1–32 characters, no `.`, `"` or control characters, not only spaces. `unique_prop_name(props, base)` gives `base`, `"<base> 2"`, `"<base> 3"`… |
| Tracks | `props.<name>.position` (vec3), `.yaw` (wraps, normalised to 0–360), `.head`, `.body`, `.left_arm`, `.right_arm`, `.left_leg`, `.right_leg` (vec3 degrees; mobs: the first three only): `Property::Prop(PropName, PropField)`. `PropName` is a process-wide interned handle, so `Property` stays `Copy`. `Property::every(scene)` lists the fixed properties plus every prop field; `Timeline::rename_prop` and `remove_prop` follow renames and deletes |

## File format

TOML, extension `.aktis-scene.toml` (planned). Example:

```toml
[camera]
position = [0.0, 80.0, 0.0]
yaw = 0.0
pitch = 20.0
roll = 0.0          # degrees; positive turns the camera clockwise as seen through it
projection = "perspective"  # perspective | orthographic | fisheye | stereographic |
                    # equirectangular | panoramic_slot | ods_left | ods_right |
                    # ods_stacked (M11); not animatable
fov_y = 70.0        # vertical, degrees: perspective (< 180), fisheye and stereographic
                    # (≤ 360), panoramic_slot's strip; equirectangular ignores it
ortho_height = 32.0 # orthographic view height in blocks (min 0.1); width follows the canvas
eye_separation = 0.065  # blocks between the eyes, VR projections (ods_*)
exposure = 0.0      # EV; path tracer only (2^exposure before tonemapping)
aperture = 0.0      # lens radius in blocks; 0 = pinhole (all sharp); path tracer only
focus_distance = 16.0  # blocks along the view direction in focus (min 0.05); path tracer only
shift_x = 0.0       # lens shift in image heights, + = frame right; all engines
shift_y = 0.0       # + = frame up (a level camera sees higher, verticals stay vertical)
aperture_shape = "circle"  # circle | hexagon | pentagon | star | gaussian | mask; not animatable
aperture_mask = ""     # mask only: PNG path relative to the project folder ("lens/x.png") or absolute

[sun]
azimuth = 135.0           # manual position: compass bearing (0 north, 90 east)
altitude = 45.0
mode = "manual"           # | "time": from latitude, longitude, date, time (M12); not animatable
latitude = 45.0           # time: degrees north
longitude = 0.0           # time: degrees east; its 15° zone sets the clock
date = "2026-06-21"       # time: YYYY-MM-DD (an invalid date reads as 2026-06-21)
time = 12.0               # time: hours 0–24 in the zone; animatable
intensity = 1.0
angular_diameter = 0.53   # degrees; 0 = point light (hard shadows); path tracer only
seen_intensity = 1.0      # disk as the camera sees it, × its lighting (M12); path tracer only
draw_disc = true          # false hides the disk from the camera; it still lights (M12)

[sky]
model = "nishita"         # preetham (files without it) | nishita (new projects) | hdri | skybox | solid | gradient (M12); not animatable
color = [0.15, 0.3, 0.6]  # solid sky: linear RGB radiance (before intensity)
transparent = false       # camera rays that reach the sky get alpha 0; the sky still lights (M12); not animatable
intensity = 1.0           # sky light on the scene
seen_intensity = 1.0      # sky as the camera sees it, × its lighting (M12)
turbidity = 3.0           # haze: 2 very clear … 10 very hazy (1.7–10); Nishita: Mie × (t − 1)/2

[sky.map]                 # image sky (model = "hdri" or "skybox", M12)
path = "sky/studio.hdr"   # hdri: .hdr, .exr (linear) or .png (sRGB); relative to the project folder or absolute
projection = "equirectangular"  # hdri: | "angular" (light probe)
faces = ["sky/px.png", "sky/nx.png", "sky/py.png", "sky/ny.png", "sky/pz.png", "sky/nz.png"]  # skybox: east, west, up, down, south, north
yaw = 0.0                 # degrees clockwise from above: 90 puts the map's centre east; animatable
pitch = 0.0               # degrees the centre tilts up
roll = 0.0                # degrees about the centre
mirror = false            # left to right

[[sky.gradient]]          # gradient sky: 2–8 stops, linear between them, flat beyond the ends
elevation = 0.0           # degrees, −90 (down) … 90 (up)
color = [0.45, 0.55, 0.65]
[[sky.gradient]]
elevation = 90.0
color = [0.1, 0.25, 0.6]

[clouds]                  # the pack's clouds.png as boxes (M12; shader packs since M19); off in new projects
enabled = false           # not animatable
height = 192.0            # world y of the boxes' bottoms; animatable
size = 12.0               # blocks per texel across (≥ 1); boxes are a third as high; not animatable
offset_x = 0.0            # world x, z of the texture's corner; animatable, so the clouds drift
offset_z = 0.0

[weather]                 # rain and snow (M19, ADR 0043); shader packs only; clear in new projects
rain = 0.0                # 0 clear … 1 full rain (clamped); animatable; snow in cold biomes

[night]                   # moon and stars (M12); path tracer only; moon and stars animatable (M20), phase not
moon = 1.0                # moonlight × this (a full moon is 1/400 of the sun); also the night glow
stars = 1.0               # star brightness; they fade in as the sun goes from −6° to −12°
phase = 0                 # 0 full, 1 waning gibbous, 2 last quarter, 3 waning crescent, 4 new, 5 waxing crescent, 6 first quarter, 7 waxing gibbous; a sun from time uses the date instead

[fog]
density = 0.0             # extinction per block at base_height; 0 = no fog
height_falloff = 0.1      # per block: 1/e every 10 blocks upwards (min 0.01)
base_height = 63.0        # world y of `density`
color = [1.0, 1.0, 1.0]   # scattering colour (linear, 0–1): white haze … black smoke
anisotropy = 0.6          # Henyey–Greenstein g (−0.95…0.95), path tracer only

[[fog.layers]]            # layered fog (M12); up to 4, added to the height fog; fields animatable by index (M20): fog.layers.<i>.height
height = 64.0             # world y of the layer's middle
thickness = 4.0           # blocks from the middle to 1/e of its density (min 0.5)
density = 0.05            # extinction per block in the middle

[water]                   # M13; files without it: still, biome colour, clarity 8
waves = "noise"           # still (files without it) | noise (new projects) | tiled (repeats every 8 waves); not animatable
wave_height = 0.1         # blocks; tilts the normal only, the surface stays flat
wave_frequency = 0.4      # largest waves per block (0.01–8)
color_mode = "biome"      # biome (block tint) | custom; not animatable
color = [0.05, 0.18, 0.78]  # custom: linear RGB the water takes on over `clarity` blocks
clarity = 8.0             # blocks (min 0.1); path tracer only
murk = 0.0                # scattering per block inside water (g = 0.7); path tracer only

[water.plane]             # endless water surface; path tracer and preview, not shader packs
enabled = false           # not animatable
height = 62               # y of the top water block (62 = sea level); animatable
outside_only = true       # hidden over the loaded area and the far terrain; not animatable
```

```toml
[clip]                    # M18 cutaway box; every engine; files without it: off
enabled = false           # not animatable
min = [-20.0, 40.0, -20.0]  # a corner block; rounded to whole blocks where used; animatable
max = [20.0, 120.0, 20.0]   # the opposite corner block (kept, inclusive); animatable
```

```toml
[block_light]             # M14; path tracer only
strength = 1.0            # × every kind of block emission (light levels, maps, overrides); animatable

[[materials]]             # M14 overrides, in order; path tracer only; set number fields animatable (M20): materials.<target>.<field>
target = "group:glass"    # block id ("minecraft:stone"; no namespace = minecraft), "#minecraft:leaves" (block tag) or group:glass | leaves | plants | ores | metals
refractive = true         # a smooth interface instead of pass-through; texel alpha = chance of a diffuse hit
ior = 1.52                # 1–3: refraction and the dielectric F0
[[materials]]
target = "minecraft:stone"
emission = 1.0            # 0–16: glows in the texture's colour (1 = a light level 15 block)
smoothness = 0.8          # 0–1
metalness = 0.0           # 0–1 (metal F0 = albedo)
subsurface = 0.0          # 0–1: share of light passing through to the back side
```

```toml
[post]                    # M15; files without it: aces
tonemapper = "aces"       # aces | agx | hable | reinhard | none; not animatable; path tracer and the preview's sky, not shader packs

[post.light_groups.sun]   # M15; path tracer with Passes on; files without it: all 1
strength = 1.0            # 0 or more (UI 0–8); animatable
color = [1.0, 1.0, 1.0]   # linear RGB 0–1; animatable
[post.light_groups.sky]
strength = 1.0
color = [1.0, 1.0, 1.0]
[post.light_groups.block]
strength = 1.0
color = [1.0, 1.0, 1.0]
```

```toml
[[props]]                 # M17; players and armor stands placed by hand; at most 64 drawn
name = "Steve"            # unique; names the tracks props.<name>.<field>
kind = "player"           # player | armor_stand
position = [3.5, 64.0, -2.5]  # feet, world blocks; animatable
yaw = 180.0               # degrees, 0 south, 90 west; animatable (wraps)
head = [-20.0, 30.0, 0.0] # x, y, z degrees; head, body, left_arm, right_arm, left_leg,
body = [0.0, 0.0, 0.0]    # right_leg are all animatable
left_arm = [0.0, 0.0, 0.0]
right_arm = [-90.0, 0.0, 10.0]
left_leg = [0.0, 0.0, 0.0]
right_leg = [0.0, 0.0, 0.0]
skin = "skins/steve.png"  # in the project folder; "" = the default skin
model = "slim"            # classic | slim
arms = true               # armor stands: arms shown
base_plate = true         # armor stands: base plate shown
small = false             # armor stands: half size

[props.equipment]         # M20; players and armor stands; empty slots are left out
head = "minecraft:leather_helmet"   # head, chest, legs, feet, mainhand, offhand
head_dye = "#a06540"      # leather: head_dye, chest_dye, legs_dye, feet_dye
mainhand = "minecraft:diamond_sword"

[[props]]
name = "Sheep"
kind = "sheep"            # cow | mooshroom | pig | sheep | chicken | squid | glow_squid
position = [5.5, 64.0, -2.5]
color = "lime"            # sheep: dye name ("" = white)
sheared = true            # sheep
baby = true               # every mob
# variant = "cold"        # cow, pig, chicken: temperate | cold | warm; mooshroom: red | brown
```

An empty `equipment` table and empty or false `variant`, `color`, `sheared` and `baby` are
left out; the pose fields are always written, mobs included. Missing prop fields take `Prop::default()`'s values; a file without `[[props]]` has none
and writes none.

Every override field is optional: unset fields keep the LabPBR map or the vanilla look. Per
block the winner is: block id > tag > group, and among equals the later entry; only the
winner applies. New projects write a `group:glass` entry (refractive, ior 1.52) and
`group:leaves` / `group:plants` entries (subsurface 0.4); files without `[[materials]]` keep
pass-through glass.

Fog extinction at height y: `density · e^(−height_falloff · (y − base_height))`, plus
`density · e^(−((y − height)/thickness)²)` for each layer. An empty list is left out of the
file and renders as before. Files from
before M4 have only `density` (always 0 then) and load with the other defaults.

Breaking changes to this format need a CHANGELOG entry and a migration note here.

### Project file

`<name>.aktis.toml` holds everything a render needs; render-queue jobs store the same
format (ADR 0018). This section shows **format 1** (M7–M8); since M9 task 2 the app writes
format 2 into a project folder (see "Project format 2"), which differs only in
`[project]`, `[canvas]`, `[output]` and `[[views]]`. Built in M7 task 3 (`aktis-app/src/project_file.rs`; the File menu is in
[app.md → Project files](app.md#project-files)). The scene tables above appear unchanged at
the top level. Paths are absolute, written with the OS's separators. Every table and field
is optional and falls back to its default; an empty path (`""`) means none, and optional
paths that are none aren't written.

```toml
[project]
format = 1                       # bumped on breaking changes

[world]
game_folder = "/Users/me/Library/Application Support/PrismLauncher/instances/26.3/minecraft"
jar = "/Users/me/Library/Application Support/PrismLauncher/libraries/com/mojang/minecraft/26.3/minecraft-26.3-client.jar"
save = "/Users/me/Library/Application Support/PrismLauncher/instances/26.3/minecraft/saves/Test"
structure = "/Users/me/Builds/tower.schem"  # optional (M18, ADR 0040): .nbt, .schem or .litematic; present = the world instead of save
floor = false                    # grass under a structure; missing = on, written only when off
center = [0, 0]                  # block x, z; omitted = spawn
radius = 8                       # chunks: the detail radius
chunks = [                       # optional chunk set (M18, ADR 0038): row runs [z, x0, x1];
    [-3, 4, 9],                  #   present = these chunks replace center and radius,
    [-2, 4, 6],                  #   far terrain is a square around their box's centre
]
far_radius = 64                  # chunks of far terrain beyond radius, 0 = off
memory_budget_gb = 0             # GB; 0 = Auto, 50 % of RAM; lowers radius to fit
y_range = [-64, 319]
max_texture_size = 128
biome_blend = 2                  # blocks, 0–7
unknown_blocks = "mark"          # mark | hide
mobs = true                      # draw the save's mobs (M17)
armor_stands = true              # draw the save's armor stands (M17)
players = false                  # draw the save's players (M17)
watch = false                    # live reload
mods = false                     # the instance's mod jars (M18); missing = on, written only when off
hide_caves = true                # skip faces only sealed caves show (M22); missing = false

[packs]
enabled = ["/path/to/pbr-pack.zip"]   # highest priority first

[engine]
kind = "PathTracer"              # Preview | PathTracer | ShaderPack
spp = 256
bounces = 5
pbr = true
denoise = true
temporal_denoise = false         # M20: Video projects, blend denoised animation frames (ADR 0045)
lights = "one"                   # M14: none | one | block | all (path tracer light sampling)
light_cell = 8                   # M14: light-grid cell in blocks (2–32)
sun = "fast"                     # M14: fast | importance | high (high: caustics)
tint_cap = 1.0                   # M14: transmissivity cap of tinted glass (1–3)
snapshot_every = 0               # M15: Image renders save renders/NNNN_sNNNN.png every N spp; 0 = off
passes = false                   # M15: path tracer render passes and light groups
adaptive = false                 # M15: adaptive sampling (pixels stop at the noise below)
noise = 0.02                     # M15: its noise threshold, relative standard error (0.005–0.2)
dump_every = 10                  # M15: minutes between render dumps (0 = only on Stop and quit; ≤ 1440)
pass_pngs = false                # M21: with passes, renders also write NNNN_sun.png, _sky, _block, _emission
shader_pack = ""                 # path; used with kind = "ShaderPack"

[engine.shader_options."BSL_v10.1.8.zip"]   # M19: per pack file name, only non-default values (ADR 0041)
SHADOW_QUALITY = "2"                       # value options: one of the pack's listed values
BLOOM = "false"                            # on/off options: "true" / "false"

# [camera], [sun], [sky], [fog] as above: the base scene

[timeline]
fps = 30                         # 24 | 25 | 30 | 60
duration = 10.0                  # seconds
in = 0.0
out = 10.0

[[timeline.tracks]]
property = "camera.position"     # see animation.md → "What can be animated"
enabled = true                   # the stopwatch
constant_speed = true            # camera.position only
keys = [
  { time = 0.0, value = [10.0, 80.0, 10.0], interp = "smooth" },
  { time = 5.0, value = [40.0, 90.0, -20.0], interp = "smooth" },
]

[[timeline.tracks]]
property = "sun.altitude"
enabled = true
keys = [
  { time = 0.0, value = 30.0, interp = "ease" },  # step | linear | smooth | ease | bezier
  { time = 6.0, value = 12.0, interp = "bezier", in = [-1.0, 4.0], out = [1.5, -2.0] },
  { time = 10.0, value = 5.0, interp = "linear", in = [-0.5, 0.0] },
]

[[timeline.tracks]]
property = "fog.color"           # a vector track's handles: [dt, dx, dy, dz]
keys = [
  { time = 0.0, value = [1.0, 1.0, 1.0], interp = "bezier", out = [0.5, 0.0, -0.2, 0.1] },
  { time = 2.0, value = [0.8, 0.6, 0.5] },
]

[output]
width = 1920
height = 1080
format = "mp4_h264"              # png | mp4_h264 | mp4_h265 | mov_prores
quality = 18                     # CRF for H.264/H.265
path = "/Users/me/Movies/flyover.mp4"   # a folder for png
keep_frames = false
shutter_angle = 180              # motion blur, degrees of a frame; 0 = off (M11, Video only)
follow_camera = false            # jobs centre each frame's detail area on its camera chunk (M22)
```

Track values are a number, or `[x, y, z]` for vector properties (`camera.position`,
`camera.look_at`, colours, clip corners, prop angles). Keys are kept sorted by `time`; an unknown `property` is skipped with a
warning, so newer files open in older builds with the known tracks.

Reading `[timeline]` (`aktis_scene::timeline`, built) cleans the file up and logs a warning
for each fix:

| Input | Result |
|---|---|
| `fps` not 24/25/30/60 | 30 |
| `duration` missing, not positive or not finite | 10 |
| `in` missing | 0 |
| `out` missing | `duration`; `in` and `out` clamped to 0…duration with `in ≤ out` |
| Unknown `property`, or a second track for one | Track skipped |
| A key of the wrong kind (number vs `[x, y, z]`) or not finite | Key skipped |
| Keys out of order, or two at the same time | Sorted; the later one in the file wins |
| `interp` missing | `smooth` |
| `in` / `out` handle missing (M20) | None: the segment takes the `smooth` tangent there |
| A handle that isn't `[dt, dv]` or `[dt, dx, dy, dz]` | The file doesn't read (as any malformed key) |
| `enabled` missing | `true` |

The same reader takes the timeline in the app's RON saved state, where `in`/`out` are plain
numbers (`in:0.0`), not `Some(0.0)`: a present value counts as given, a missing one as
missing.
| `constant_speed` on a track other than `camera.position` | Ignored |

`Timeline::to_toml_section` writes the section compactly, one line per key as above
(floats in their shortest round-trip form); `toml`'s own writer would give each key a
`[[timeline.tracks.keys]]` table, which reads the same. `constant_speed` is written only
when on, handles only when set.

M20 ([ADR 0044](../decisions/0044-bezier-key-handles.md)): keys may carry Bézier handles,
`in` (towards the previous key, `dt` ≤ 0) and `out` (towards the next, `dt` ≥ 0): the
control point's offset in seconds and in value. `[dt, dv]` for numbers; vector tracks share
`dt` and write `[dt, dx, dy, dz]` (a handle whose y and z offsets are 0 is written short).
A segment uses its start key's `out` and its end key's `in` only when the start key is
`bezier`; other modes ignore stored handles. New property paths: `engine.spp`,
`sky.color`, `sky.map.pitch`, `sky.map.roll`, `night.moon`, `night.stars`,
`fog.layers.<0–3>.<height|thickness|density>`, `sky.gradient.<0–7>.<elevation|color>` and
`materials.<target>.<emission|smoothness|metalness|ior|subsurface>` (the target in its file
form; one without a namespace names the same track as with `minecraft:`). The format number
is unchanged: older builds skip the new tracks (unknown property) and ignore `in`/`out`,
but refuse a file with an `interp = "bezier"` key (unknown mode).

M8 ([far-terrain.md](far-terrain.md#settings), ADRs 0019 and 0020): `memory_budget_gb`
(task 3: whole GB, missing or 0 = Auto, clamped to 4096; always written): a load whose
estimate is over it loads a smaller radius. `far_radius` (task 6: 0–512 chunks, clamped;
missing = 0 so files from before M8 render as they did; always written, new projects take
the Project panel's, 64 by default). `radius` keeps its meaning as the detail radius. The
format number stays 1: both fields are optional.

M18 task 6: `mods`, whether the instance's mod jars (`<game_folder>/mods/*.jar`, found again
on each load, `.disabled` ones skipped) are loaded; written only when off, missing = on. The
mod list itself isn't stored. The format number is unchanged; older versions ignore it.

M19 task 1 ([ADR 0041](../decisions/0041-shader-pack-options.md)): `[engine.shader_options]`,
one table per shader pack, keyed by its file or folder name (not its path), holding the
options that differ from the pack's defaults as strings (`"true"`/`"false"` for on/off
options). Written only when some pack has a table; a table, even empty, means the project
has used that pack (Iris's `.txt` isn't read again). Unknown names and invalid values are
ignored on load. The format number is unchanged; older versions ignore it and render with
the defaults.

M18 task 4 ([ADR 0040](../decisions/0040-structures-as-a-world-source.md)): `structure`, a
structure file (`.nbt`, `.schem`, `.litematic`), written only when one is open. When
present it is the world: `save` stays in the file but isn't loaded, and the area fields
(`center`, `radius`, `chunks`, `far_radius`, `y_range`) aren't used; `memory_budget_gb`
only warns. `floor` (grass under the structure) is written only when off; missing = on. A
project whose structure file is gone says "Structure not found: …". The format number is
unchanged; older versions ignore both keys and load the save.

M18 task 2 ([ADR 0038](../decisions/0038-chunk-sets.md)): `chunks`, a free-shape
selection as row runs `[z, x0, x1]` (chunks `x0..=x1` of row `z`; ends in either order,
runs may overlap). Written only when set, one run per line, rows north to south. When
present the set is the detail area: `center` and `radius` stay in the file but aren't used,
the far terrain is a square of `far_radius` around the set's bounding-box centre without
the set's chunks, and the memory budget only warns. An empty list is no set. The format
number is unchanged; older versions ignore the key and load the square.

M10: `biome_blend` (0–7 blocks, clamped; missing = 2), `unknown_blocks` (`"mark"` or
`"hide"`; missing = mark) and `watch` (live reload; missing = false), all always written.
Files from before M10 open with these defaults; the format number stays 1.

M17: `mobs`, `armor_stands` (missing = true) and `players` (missing = false), always
written; they pick which save entities are drawn. The format number doesn't change.

M22: `hide_caves` (always written) hides faces only sealed caves show. New projects write
true; a file without it opens with false, so older projects render as before. The format
number doesn't change.

Reading the rest of a project file clamps hand-edited values: radius 0–128, `y_range`
into −64…319 and ordered, `max_texture_size` to the cap range, `spp` 1–1 048 576,
`bounces` 0–32, output sides 16–16 384 rounded up to even (video codecs need even sides;
Image canvases: see below),
`quality` 0–51. A `format` newer than this build's
loads with a warning and is written back as this build's format. Output `format` is one of
`png`, `mp4_h264` (default), `mp4_h265`, `mov_prores`; `quality` defaults to 18.

### Project format 2 (M9)

M9 task 2 (ADR 0022, [app.md → Projects and workspaces](app.md#projects-and-workspaces-m9-design)).
On macOS an installed `Aktis.app` declares `.aktis` a document package, so Finder shows a
project folder as one file (M21 task 8, ADR 0047); the folder itself is unchanged.
The app writes format 2; it reads format 1 too (table below). Render-queue snapshots are
format-2 text since then, always with `mode = "video"`; format-1 snapshots in `app.ron`
read as Video projects whether or not they have keys, so their output settings stay.

A project is a folder:

```
Castle.aktis/
  project.aktis.toml   # format 2, below
  thumbnail.png        # longest side 512 px; written on save
  lens/                # aperture images (M11), copied in by the Camera tab's Image › Choose…
  skins/               # prop skins (M17), copied in by Props › Skin › Choose… or Download
  renders/             # Image only: NNNN.png + index.toml (the Renders strip)
  views/               # Image only: NNNN.png, a picture per view (M21 task 2; written on save)
  exports/             # Video only: default output destination (created when a job is added)
  queue.toml           # Video only: the render queue (written when it changes)
  .autosave.toml       # recovery copy while there are unsaved changes (deleted on Save)
```

Changes to `project.aktis.toml` from format 1:

```toml
[project]
format = 2
mode = "image"                   # image | video; fixed for the project

[canvas]                         # replaces [output] width/height
width = 3840                     # 16 … GPU limit; Video rounds up to even
height = 2160

[[views]]                        # Image only: camera bookmarks
name = "Gate"
position = [10.0, 80.0, 10.0]
yaw = 45.0
pitch = -10.0
roll = 0.0
fov_y = 70.0
projection = "perspective"       # M11; missing = perspective
ortho_height = 32.0              # M11; missing = 32
eye_separation = 0.065           # M11; missing = 0.065
aperture = 0.0                   # M11; missing = 0 (pinhole)
focus_distance = 16.0            # M11; missing = 16
shift_x = 0.0                    # M11; missing = 0
shift_y = 0.0
aperture_shape = "circle"        # M11; missing = circle
aperture_mask = ""               # M11; missing = none
picture = "views/0001.png"       # M21 task 2; missing = no picture; only views/NNNN.png names are read

[[variants]]                     # Image only (M21 task 1, ADR 0046): lighting variants
name = "Dusk"
[variants.sun]                   # as [sun]; missing fields take the defaults
altitude = 4.0
[variants.sky]                   # as [sky]
[variants.fog]                   # as [fog]
density = 0.02

# Video only: [timeline] as in format 1, and [output] without width/height
```

| Table | Image | Video |
|---|---|---|
| `[world]`, `[packs]`, `[engine]`, scene tables | ✓ | ✓ |
| `[canvas]` | ✓ | ✓ |
| `[[views]]` | ✓ | ignored |
| `[[variants]]` (M21) | ✓ | ignored |
| `[timeline]`, `[output]` | ignored, not written | ✓ |

Reading format 1 (migration):

| Format 1 | Format 2 |
|---|---|
| No `[project] format` (or `format = 1`) | Format 1 |
| No `mode` | `video` when `[timeline]` has a key, else `image` |
| `[output] width/height` | `[canvas]` (Image keeps the values as they are) |
| `[output]` other fields | Kept for Video, dropped for Image |
| Single file `name.aktis.toml` | Opens as is; Save writes `name.aktis/` beside it and leaves the file alone |

A missing or unknown `mode` in a format-2 file reads as `video` with a warning; a missing
`[canvas]` falls back to `[output]`'s `width`/`height`. Canvas sides are clamped to
16–65 536 for Image (odd sides kept; M22 task 7) and 16–16 384 for Video, rounded up to
even.
`[[views]]` fields missing in a view take the default camera's values. Sections are written
in this order: `[project]`, `[canvas]`, `[world]`, `[packs]`, `[engine]`, the scene tables,
then `[timeline]` and `[output]` (Video) or `[[views]]` and `[[variants]]` (Image, each
only when there are any). Render-queue snapshots drop variants.

### Render dumps (M15 task 6, ADR 0032)

A path-traced frame's accumulation, saved as `<project>/dumps/<frame file stem>.dump` (or
where `aktis render --dump` says); a tiled frame has one per tile, `<stem>.t01.dump`…. Read and written by `aktis_pt::dump`; all numbers
little-endian:

| Field | Type | Meaning |
|---|---|---|
| magic | 8 bytes | `AKTISDMP` |
| version | u32 | 2 (version 1, without the tile fields, still reads); newer versions are refused |
| width, height | u32 × 2 | Image size |
| layers | u32 | `vec4` per pixel: 1, or 5 with passes; +1 with adaptive sampling |
| samples | u32 | Samples in the sums (the most any pixel got) |
| frame | u32 | Frame index (0 for stills) |
| tile | u32 × 9 | Version 2 (M15 task 9): 1 for a tile, else 0; the render rectangle's x, y (its size is width, height above); the whole image's width, height; the core rectangle's x, y, width, height |
| hash | u64 | Project hash (`dumps::dump_hash`: FNV-1a of the project without post, spp, denoise, snapshots, dumps, shader pack, output, views, canvas and watch, paths by file name, plus the size) |
| ranges | u32 count, then u32 start/end pairs | Sample indices traced (end exclusive); several after a merge |
| project | u32 length + UTF-8 | The project text the render used |
| payload | u64 length + zstd (level 3) | The accumulation `f32`s, then the denoiser features (albedo and normal sums) |

Two dumps merge (sums add) when hash, frame, size, tile and layers match and their ranges
don't overlap; adjacent ranges join.

## Open questions

- Clip box caps: cut faces stay open (M18 answer 9). Closing them would need a remesh or a
  second pass; not planned.

- None open for the scene data itself; animation questions are in
  [animation.md](animation.md#open-questions). (The project-file question from M1 is
  settled: `*.aktis.toml`, M7.)
