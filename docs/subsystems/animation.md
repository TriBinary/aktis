# Animation (M7)

## Purpose

Turn a still into a shot: keyframe scene values on a timeline, play them back in the
viewport, and render every frame with either engine to a PNG sequence or a video. Jobs
(animations and stills) wait in a render queue and run one after another.

## Status

**M20 (done 2026-12-06; [ADR 0044](../decisions/0044-bezier-key-handles.md),
[ADR 0045](../decisions/0045-temporal-denoising.md)):** a graph editor as the Timeline
tab's second view, `bezier` keys with editable handles, more keyed values (`engine.spp`,
sky colour and map pitch/roll, gradient stops, moon and stars, fog layers, material
override values), and the first load centred on the keyed camera (tasks 1, 3, 4);
animated block textures follow the timeline clock (task 2); mob props animate position,
yaw and head, and a viewport gizmo keys prop moves (task 6); temporal denoising blends the
denoised frames of animation jobs (task 5).

**M9 (ADR 0022):** the timeline, playback, Orbit helper and render queue live in Video
projects' Animate and Deliver pages since task 7 ([app.md → Video
workspace](app.md#video-workspace-m9-task-7)), with a per-project `queue.toml` and output
presets; Image projects have none of them since task 8.

**Working** (M7 closed). Design agreed with the maintainer on 2026-11-30 (five interview
rounds; all defaults except per-property keys, which the maintainer asked for explicitly).
Built: `camera.roll` in the scene and all three engines (task 1); the timeline model and its
evaluation in `aktis_scene::timeline` (task 2); project files with a File menu (task 3);
the frame clock in all three engines (task 4);
the bottom panel with the dope sheet, stopwatches, value fields, auto-key and Key camera
(task 5a); key selection, dragging, delete, copy-paste and the mode menu (task 5b);
undo/redo (task 5c); playback, the path overlay and the frame guide (task 6); the Orbit
helper (task 7); the output resolution and Render size (task 8; since M9 task 6 the canvas and Preview scale, [app.md → Canvas](app.md#canvas)); render jobs to PNG (since M15 also PNG 16-bit, JPEG and EXR) and the
render queue (tasks 9a, 9b); video encoding through ffmpeg (task 10; releases ship an LGPL
ffmpeg since ADR 0024); frame
times and the warm-up check (task 11, see "Performance"). Headless rendering is `Planned`.
Decisions with long-term weight are in [ADR 0018](../decisions/0018-animation-tracks-and-frame-output.md);
the task list is in [roadmap.md](../roadmap.md#m7-animation-done).

## Design

### Where the code goes

No new crate. Everything stays inside the existing dependency direction.

| Crate | Gets |
|---|---|
| `aktis-scene` | `camera.roll`; the `timeline` module: `Timeline`, `Track`, `Key`, `Interp`, evaluation `Timeline::scene_at(&Scene, t) -> Scene`, TOML (de)serialization. Pure data, no GPU, unit tested |
| `aktis-render` | `FrameInput::clock` (`FrameClock`, see "Engines"); roll in the shared camera matrices; the preview draws the camera path overlay; readback at any resolution (already exists in `export`) |
| `aktis-pt` | Per-frame random seed from `FrameClock::frame` |
| `aktis-sp` | `frameTimeCounter`, `frameTime` and previous-frame matrices from `FrameClock` |
| `aktis-app` | Project file, timeline panel, playback, undo/redo, Orbit helper, render queue, ffmpeg encoding |

Engines never see the timeline. They get a finished `Scene` plus a `FrameClock` for each
frame, as `overview.md` foresaw.

### What can be animated

Every numeric field of `Scene`, each as its own track. The camera's position is one 3D
track; everything else is a scalar track.

| Group | Tracks |
|---|---|
| Camera | `position` (vec3, spatial path), `yaw`, `pitch`, `roll` (new), `fov_y`, `exposure`, `aperture`, `focus_distance`, `shift_x`, `shift_y`, `ortho_height`, `eye_separation` (M11), `look_at` (vec3, optional, see "Camera paths") |
| Sun | `azimuth`, `altitude`, `intensity`, `angular_diameter` |
| Sky | `intensity`, `turbidity` |
| Fog | `density`, `height_falloff`, `base_height`, `color` (vec3, linear RGB), `anisotropy` |
| Water (M13) | `water.wave_height`, `water.wave_frequency`, `water.color` (vec3, linear RGB), `water.clarity`, `water.murk`, `water.plane.height`; wave mode, colour mode and the plane switches are not keyed. Waves also move with the timeline clock (`FrameClock::time`) without any key |
| Block light (M14) | `block_light.strength` |
| Weather (M19 task 5c) | `weather.rain` (0–1; shader packs only) |
| Clip (M18 task 3) | `clip.min`, `clip.max` (vec3, the corner blocks; rounded to whole blocks when used, so a moving box steps a block at a time); the On switch is not keyed. The dope sheet has a Clip group |
| Props (M17 task 4) | Per prop: `props.<name>.position` (vec3), `.yaw` (wraps like the camera's yaw), `.head`, `.body`, `.left_arm`, `.right_arm`, `.left_leg`, `.right_leg` (vec3 degrees, each component on its own). Renaming a prop renames its tracks; deleting it removes them. The dope sheet shows one group per prop, named after it, with rows Position, Yaw, Head, Body, Left arm, Right arm, Left leg, Right leg; a mob prop (M20) has only `.position`, `.yaw` and `.head` (`PropKind::fields`), and its group only those rows. The viewport gizmo (app.md → "Gizmo") keys position and yaw like the Inspector fields |
| Light groups (M15) | `post.light_groups.sun.strength`, `.sun.color`, `.sky.strength`, `.sky.color`, `.block.strength`, `.block.color` (colours vec3, linear RGB); path tracer with Passes on |
| Sky (M20) | `sky.color` (vec3, the Colour mode's colour), `sky.map.pitch`, `sky.map.roll` (wrap, −180…180°), `sky.gradient.<i>.elevation` and `.color` (vec3) per stop (index 0–7) |
| Night (M20) | `night.moon`, `night.stars` (path tracer); the phase isn't keyed |
| Fog layers (M20) | `fog.layers.<i>.height`, `.thickness`, `.density` per layer (index 0–3) |
| Materials (M20) | `materials.<target>.<field>`, field `emission`, `smoothness`, `metalness`, `ior` or `subsurface`. The track drives the last override with that target (the one that wins), and only fields that override sets; `refractive` isn't keyed. Path tracer only |
| Render (M20) | `engine.spp`: not a scene value. Rounded to a whole number (at least 1); jobs render each frame to the spp at that frame (clamped to the Samples range), and in a Video project the viewport's target follows the playhead while no job runs |

Not keyframed, but driven by the timeline clock:

- **Shader-pack time:** `frameTimeCounter` = timeline time in seconds, `frameTime` = 1/fps.
  `worldTime` still comes from the sun's position, as ADR 0016 says.

List entries (fog layers, gradient stops) are keyed by index: removing an entry leaves a
track whose index no longer exists, which has no effect until an entry fills it again. A
material track whose target no longer exists does nothing in the same way.

Not animated: engine settings other than spp (bounces, denoise, shader pack and its
options), switches and modes, resolution, the world, the selection and resource packs.

Driven by the clock without keys (M20 task 2): animated block textures (`.mcmeta` frames,
water and lava flow included) show their frame at `FrameClock::time`, 20 ticks per second,
in every engine; stills and Image projects show the first frame ([render-core.md →
Animated textures](render-core.md#animated-textures-m20-task-2)).

### Data model

Code: `aktis_scene::timeline` (`Timeline`, `Track`, `Key`, `Value`, `Interp`, `Property`,
`PositionPath`, `look_angles`). Built (task 2).

- **Timeline:** `fps` (24, 25, 30 or 60; default 30), `duration` (seconds, default 10),
  `in`/`out` (render range, default 0…duration) and a list of tracks, at most one per
  property. **`out` is excluded:** frames run from `round(in · fps)` to `round(out · fps)`
  − 1, so 0–10 s at 30 fps is frames 0–299, a clip exactly 10 s long
  (`Timeline::frame_range`). Frame `n` is at time `n / fps`.
- **Track:** a property path (`camera.position`, `sun.altitude`…), `enabled` (the
  stopwatch), optional `constant_speed` (position only) and keys sorted by time. A property
  with no enabled track keeps the base scene's value.
- **Key:** `time` (seconds, `f64`), `value` (f32 or vec3) and `interp`, which controls the
  segment from this key to the next one. At most one key per time (`Track::set_key`
  replaces).
- **Times are seconds,** so changing the fps never moves a key. The UI snaps edits to whole
  frames.

Interpolation modes (`Interp`):

| Mode | Segment to the next key |
|---|---|
| `step` | Holds this key's value until the next key |
| `linear` | Straight line |
| `smooth` (default) | Cubic Hermite with automatic tangents: Catmull-Rom slopes at inner keys, clamped to 3 × the smaller neighbouring slope (Fritsch–Carlson), so the curve never overshoots and is monotone where the keys are; slope 0 at a local peak or dip and at the first and last key (it starts and ends at rest, so two `smooth` keys move like `ease`) |
| `ease` | Cubic ease in and out (zero slope at both keys) |
| `bezier` (M20) | Cubic Bézier through this key's `out` handle and the next key's `in` handle |

**Handles (M20, ADR 0044):** a key may store `in` and `out` handles, each an offset
`(dt, dv)` from the key (seconds, value; vector tracks share `dt` and keep one `dv` per
component). A `bezier` segment uses them; a missing handle stands for the `smooth` tangent
a third of the segment long, so turning a `smooth`, `linear` or `ease` key into `bezier`
(`Track::make_bezier`) doesn't change its curve. The `out` handle's `dt` is clamped to
0…h and the next key's `in` to −h…0 (h = segment length); if together they exceed h, both
shrink by the same factor, keeping their slopes, so time never runs backwards. The value is
found by bisecting the curve's time. Other modes ignore stored handles; choosing one
clears that segment's handles. The camera position has no handles (its path is spatial):
`bezier` acts as `smooth` there.

Before the first key a track holds the first value; after the last key it holds the last.

**Angles** (`yaw`, `roll`, `sun.azimuth`, prop yaw) take the shorter way round: before interpolating,
each key is unwrapped against the previous one (350° → 10° goes through 360°/0°); a
difference of exactly 180° goes the positive way. Results are normalised: yaw, prop yaw
and azimuth to 0–360°, roll to −180…180°. `pitch` and `sun.altitude` are not wrapped (they are clamped
ranges). Vector tracks other than position (`look_at`, `fog.color`) interpolate each
component on its own.

### Camera paths

- **Position** is one vec3 track with a **spatial path**: a centripetal Catmull-Rom curve
  (α = 0.5) through the position keys, so it doesn't loop or cusp when keys are uneven.
  The ends continue the first and last segment (phantom points `2·P₀ − P₁`). Each segment
  stores a table of 64 arc-length samples, so positions are looked up by distance.
- **Timing:** key times fix where the camera is at each key; the distance travelled along
  the path is interpolated over time with the key's mode:

  | Mode | Shape of the segment | Speed in the segment |
  |---|---|---|
  | `step` | Holds the key's position, jumps at the next key | — |
  | `linear` | Straight line | Steady |
  | `smooth` | Curve | Distance is a monotone Hermite curve over the keys' distances: speed changes smoothly through keys, never runs backwards, starts and ends at rest |
  | `ease` | Curve | Slows to a stop at both keys |

- **Constant speed** (track option): the time between the first and last key is spread
  over the whole path by arc length, so the camera doesn't slow down at keys. Every segment
  follows the curve and **every key's mode is ignored**, the first key's included (the UI
  greys out the menu). Times of interior keys are then only where the curve passes.
- **`PositionPath`** is built once from the track and sampled many times (the path overlay
  samples one point per frame without rebuilding the tables).
- **Look at:** an optional vec3 track. When it has keys and is enabled, evaluation computes
  yaw and pitch from `position` towards the target and ignores the yaw/pitch tracks. Roll
  still applies. A target closer than 0.01 blocks gives no direction; evaluation keeps no
  memory of earlier frames, so the yaw/pitch tracks (or the base scene) apply then.
- **Roll:** scene field `camera.roll` (degrees, default 0, positive turns the camera
  clockwise as seen through it, so the horizon tilts counter-clockwise in the image).
  `Camera::basis()` returns the rolled `(forward, right, up)`; the shared `CameraRig` (preview
  and path tracer) and the shader-pack `gbufferModelView` are built from it. Old files load
  with 0. Built (task 1).
- **Path overlay:** the preview draws the evaluated position path as a line strip (one
  vertex per frame, depth-tested, drawn last), a dot at each position key, and the playhead's
  key in a highlight colour. Shown only in the preview and only while the Timeline tab is
  open; never in renders or exports. Built (task 6): `aktis_render::path_overlay`
  (`PreviewRenderer::set_overlay`), a 1-px line strip from the first position key to the
  last and 7-px square dots, depth-tested without depth writes; only with the Preview engine
  selected (not when it stands in for the path tracer); Save PNG renders without it.
- **Orbit helper** (Timeline tab, "Orbit…"): centre (default: the selection's centre at the
  camera's height), radius, height, start angle, turns (±, sign = direction), start time and
  duration. It writes position keys (16 per turn, `smooth`, `constant_speed` on) and a single
  Look at key on the centre, replacing existing keys in that time range. One undo step.
  Built (task 7), with these details (maintainer, all defaults, except the key count, see
  below): the defaults start the orbit where the camera is (its distance, at least 8
  blocks, its height and its angle around the centre), one turn of 10 s from the playhead;
  positive turns go clockwise seen from above; both stopwatches turn on; position and Look
  at keys from start to end are replaced; the timeline grows to fit. **Keys per turn:** the
  design said 4, which makes the Catmull-Rom path cut 12 % inside the circle between keys.
  8 per turn were agreed, but measured they keep the middle within 0.85 % and let the first
  and last segment cut 4.9 % inside (the curve's ends continue straight); 16 per turn keep
  the middle within 0.06 % and the ends within 1.2 % (decided while building, reported).
  Details: [app.md → Orbit helper](app.md#orbit-helper).

### Project file

M7 adds the project file the scene doc planned: `<name>.aktis.toml`. It holds everything a
render needs, so the render queue and a later headless `aktis render` can use it directly.

| Section | Content |
|---|---|
| `[project]` | `format = 1` |
| `[world]` | Game folder, client jar, save folder, selection (centre, radius, Y range), texture cap |
| `[packs]` | Enabled resource packs, highest priority first |
| `[engine]` | Engine; path-tracer settings (view, spp, bounces, PBR); denoise; shader pack path |
| `[scene]` … | The base scene (`[camera]`, `[sun]`, `[sky]`, `[fog]` as in `scene.md`) |
| `[timeline]` | fps, duration, in/out, tracks with keys |
| `[output]` | Resolution, format, preset, quality, output path, keep frames |

The full format is in [scene.md → File format](scene.md#file-format). New/Open/Save/Save
As live in a File menu ([app.md → Project files](app.md#project-files)). `app.ron` keeps
the session (including the timeline) and the open project's path; the session wins on
start. A project that refers to a missing instance or save opens with a warning and its
timeline intact. Built (task 3).

### Timeline panel

A collapsible bottom panel with two tabs, **Timeline** and **Render queue** (built in task
5a; the Render queue tab holds the render job since task 9a). What it looks like and does
today is in [app.md → Timeline panel](app.md#timeline-panel) and
[app.md → Render queue](app.md#render-queue).

**Base and shown scene (built, task 5a):** the app keeps the base scene (saved in projects)
and the timeline; the image and the panels show `scene_at(base, playhead)` with the fly
camera's override on top. Code: `aktis-app/src/animate.rs`.

**Header:** Play/Pause, Loop, current time (`mm:ss.ff` and frame number), fps, duration, in/out
fields and Orbit…. Jobs are added from the Render queue tab (Add animation… / Add still…,
task 9b), not from the header.

**Dope sheet (After Effects style):**

| Left (property list) | Right (keys) |
|---|---|
| Groups Camera / Sun / Sky / Clouds / Fog / Water, collapsible (Clouds: height and offsets, M12; Water: M13) | Time ruler with frame ticks, in/out shading, the playhead |
| Per property: **stopwatch** (turns the track on; turning it off asks before it deletes the keys), the value at the playhead (drag or type), ◀ ◆ ▶ (previous key, add/remove key here, next key) | A diamond per key; its shape shows the mode (step ■, linear ◆, smooth ●, ease ⧗) |
| Group rows show a combined key row (keys of any child) | Horizontal scroll = pan, Cmd/Ctrl + scroll = zoom (vertical scroll scrolls the property list, which doesn't fit the panel; decided while building task 5a) |

**Editing:**

| Action | Effect |
|---|---|
| Click / Shift-click / box drag | Select keys |
| Drag selected keys | Move in time, snapped to frames (Alt: free) |
| Delete | Remove selected keys |
| Cmd/Ctrl-C, Cmd/Ctrl-V | Copy keys; paste with the earliest at the playhead, onto the same properties |
| Right-click | Interpolation mode; Constant speed (position) |
| Escape | Clear the selection (added in task 5b) |
| Click the ruler / drag the playhead | Move the playhead; the scene shows the evaluated values |
| K | Play/Pause (Space is taken by the fly camera) |

Editing is built (task 5b), with these details: a drag snaps the grabbed key to a frame
(Alt: free) and stops when the earliest key reaches 0; moved or pasted keys replace keys
they land on; group-row marks select and drag every child key at that time; Copy puts the
keys on the system clipboard as text (`# aktis keys 1` + TOML), so they also paste into
another project, and other clipboard text is never pasted as keys; deleting keys leaves
the stopwatch on. With Constant speed on, the position keys' mode menu is greyed out.

**Auto-key:** with a property's stopwatch on, changing its value (Camera/Sun/Fog panels or
the value field) sets or updates its key at the playhead. With the stopwatch off, a change
edits the base scene. The **fly camera never auto-keys.** When the camera differs from
the timeline's values at the playhead, the viewport shows "Camera not keyed" with a
**Key camera** button. It keys `position`, `yaw` and `pitch`, turning on their stopwatches
if needed (it keys `position` only when Look at is on). Moving the playhead or starting
playback puts the camera back on the timeline. Built (task 5a), with these details
(maintainer, all defaults): flying moves only the animated camera values into a temporary
override; values that aren't animated go to the base as before. A stopwatch turned on
keys the value at the playhead unless the track has keys; Look at's first key is 16
blocks ahead of the camera. Turning it off asks "Delete N keys of Group › Name?" and keeps
the value at the playhead as the base. ◆ is disabled while the stopwatch is off; a key
within half a frame of the playhead counts as "here".

**Undo/redo** (Cmd/Ctrl-Z, Shift-Cmd/Ctrl-Z, Edit menu): snapshots of (base scene, timeline),
up to 100. One step per committed edit (end of a drag, a key press, Orbit…). Covers timeline
and scene edits only. Fly-camera movement isn't recorded until it's keyed. Built (task 5c),
with these details (maintainer, all defaults): an edit is committed once nothing is being
dragged or typed (the app compares the state each frame, so no edit site needs its own
record call); the playhead and selection aren't part of a step; text fields keep Cmd-Z for
their own undo; New and Open clear the history and it isn't saved. Details:
[app.md → Undo and redo](app.md#undo-and-redo).

### Playback

- Real-time: each frame the app advances the playhead by wall-clock time (wrapping with
  Loop between in and out, else stopping at out) and shows the scene at that time. It
  drops frames rather than slowing down.
- **Engines while playing:** Preview and Shader Pack render live (Shader Pack gets the clock,
  so its waves and clouds move). With Path Tracer selected, playback shows the preview. The
  path tracer accumulates only while stopped on a frame (the scheduler treats playback like
  camera movement).
- **Frame guide:** when the output aspect differs from the viewport's, the viewport darkens
  the area outside the output frame. Off for stills that use the viewport size.

Built (task 6), with these details (maintainer, all defaults): Play starts at the playhead,
or at in when it is outside in/out or on the last frame; without Loop it stops on the last
frame before out; Loop is saved with the panel layout (`app.ron`), not in the project; the
playhead always lands on frames; each playhead move drops the fly camera's override; the
viewport always passes the playhead's clock to the engines (not only while playing); the
frame guide shows around the output (task 8; since M9 task 6 the canvas, always shown). Details:
[app.md → Playback](app.md#playback).

### Engines

`FrameInput` has `clock: FrameClock` (built, task 4; details in
[render-core.md](render-core.md#design)):

| Field | Still (today's behaviour) | Animation frame |
|---|---|---|
| `time` | 0.0 | Timeline seconds |
| `delta` | 1/60 | 1/fps |
| `frame` | `None` | `Some(n)`, frame index from 0 |

- **Path tracer:** the per-pixel seed mixes in `frame` so each frame has its own noise
  (built; frame 0 keeps the still seed).
  Each frame accumulates to the job's spp from a reset (since M20 the spp at that frame
  when `engine.spp` is keyed, `JobSpec::spp_at`). Material override values are resolved
  per frame too: when a frame's overrides differ from the last frame's, the job pauses for
  one step so the app can rebuild the material map before the frame traces
  (`JobRunner::materials`). With Denoise on, OIDN runs per
  frame on the denoise worker while the next frame traces; with Temporal on (M20 task 5) each
denoised frame is then blended with the last (path-tracer.md → "Temporal denoising"). Motion
  blur (M11 task 8, ADR 0025): with `[output] shutter_angle` above 0 (Video projects,
  default 180°), the app evaluates the timeline at `SHUTTER_SAMPLES` (8) times spread over
  `shutter_angle / 360` of a frame, centred on the frame's time (`playback::shutter`,
  `JobSpec::shutter_at`), and passes those cameras in `FrameInput::shutter`. Each path
  sample picks a random time and interpolates the camera linearly between the two nearest
  snapshots (eye and basis; lens, field of view and the rest come from the frame's scene).
  Only the camera moves; snapshots that are all the same are ignored, so frames without
  camera motion are exactly as before.
- **Follow camera** (M22 task 2, `[output] follow_camera`, the Deliver page's toggle): the
  job waits before a frame whose camera chunk isn't the detail area's centre until the
  world has moved there (`JobRunner::next_area`, `set_area`), so a long camera path stays in
  loaded terrain; off, the job keeps the area it started with. Details:
  [app.md → Re-centring](app.md).
- **Shader packs:** before the first frame, the 16 warm-up frames run at that frame's
  scene and time. After that, each output frame is exactly one pack frame. When `frame` is
  the previous frame plus one, the engine keeps its previous-frame matrices and camera
  position (`gbufferPreviousModelView`, `previousCameraPosition`…) from the last frame;
  otherwise (a still, or a jump) previous = current, as today. TAA and pack motion blur then
  behave as in the game at that fps. `frameTimeCounter` wraps at 3600 s as in the game.
  (Clock, time uniforms and previous frame built; the warm-up before frame 0 is the render
  queue's job, task 9.)
- **Preview:** ignores the clock.

### Output

| Setting | Values (default) |
|---|---|
| Resolution | 1280×720, 1920×1080 (default), 2560×1440, 3840×2160, custom (each side 16 to the device's `max_texture_dimension_2d`); "Viewport size" for stills |
| Format | PNG sequence; PNG 16-bit, JPEG and EXR sequences (M15 task 1); MP4 H.264; MP4 H.265; MOV ProRes 422 HQ |
| Quality | Slider per codec: H.264/H.265 CRF 0–51 (18 / 22); ProRes fixed (hidden) |
| Keep frames | Video only: keep the PNG frames after encoding (off) |
| Shutter | Video only, path tracer: motion blur shutter angle 0–360° (180°; 0 = off), on the Inspector's Render tab (M11) |

- Frames render offscreen at the output resolution: the engines already size their output
  from `FrameInput::resolution`, so a job renders through the same engine instances as the
  viewport (no second copy of the world on the GPU). Frames are read back tonemapped
  (8-bit sRGB, as Save PNG does); 16-bit PNG and EXR frames from the path tracer read its
  radiance instead (M15, ADR 0030; the preview and shader packs convert their 8-bit image).
- **PNG sequence:** `<folder>/<name>_0001.png` (4 digits, more when needed; numbered from
  the frame index + 1); the other image sequences name their files the same way with their
  extension (`.png`, `.jpg`, `.exr`). Video formats encode from 8-bit PNG frames.
- **Save PNG…** gains an option to render at the output resolution instead of the viewport
  size. Built differently (task 8, agreed with the maintainer): a **Render size** setting
  (Output, the default, or Viewport) makes the viewport's engines render at the output
  resolution, shown scaled to fit; Save PNG saves what is shown. A path-traced still then
  accumulates visibly with its usual controls instead of freezing the app inside the click.
  Custom sides are rounded up to even; sizes beyond the GPU's limit render at the largest
  size with the same aspect. Details: [app.md → Canvas](app.md#canvas) (the Output section until M9 task 6).

### Video encoding (ffmpeg)

- **Which ffmpeg** (ADR 0018, ADR 0024): an executable chosen in Settings (saved in
  `app.ron`), else the one **shipped next to `aktis`** in releases (a small LGPL build,
  `scripts/build-ffmpeg.sh`), else `ffmpeg` on `PATH` or in the usual install folders. Aktis
  never links ffmpeg; it runs it as a separate process. It runs `ffmpeg -version` and
  `ffmpeg -encoders` to check it. Without ffmpeg (a `cargo run` build with none installed),
  video formats are greyed out with a hint on how to install it, and PNG sequences still
  work. A format the ffmpeg has no encoder for is greyed out ("Not in this ffmpeg"); with a transparent background (M12) so are H.264 and H.265 ("No transparency").
- **Frames first:** video jobs always write PNG frames to `<name>_frames/` next to the
  output file, then run ffmpeg once over the sequence as a child process
  (`std::process::Command`, no shell). Afterwards the frames are deleted unless Keep frames
  is on. This makes jobs resumable and an encode failure cheap: "Encode again" reuses the
  frames. Cost: ~3–6 MB of temporary disk per 1080p frame.

Each preset uses the first encoder the ffmpeg has, in this order (`ffmpeg::Codec::choose`):

| Preset | Encoder | ffmpeg arguments (after `-framerate <fps> -i <name>_frames/<name>_%04d.png`) |
|---|---|---|
| MP4 H.264 | `libx264` (GPL builds, e.g. Homebrew's) | `-c:v libx264 -crf <q> -preset slow -pix_fmt yuv420p -movflags +faststart` |
| | `h264_videotoolbox` (bundled, macOS) | `-c:v h264_videotoolbox -b:v <rate> -allow_sw 1 -profile:v high -pix_fmt yuv420p -movflags +faststart` |
| | `h264_mf` (bundled, Windows) | `-c:v h264_mf -b:v <rate> -pix_fmt nv12 -movflags +faststart` |
| MP4 H.265 | `libx265` | `-c:v libx265 -crf <q> -preset medium -pix_fmt yuv420p -tag:v hvc1 -movflags +faststart` |
| | `hevc_videotoolbox` | `-c:v hevc_videotoolbox -b:v <rate> -allow_sw 1 -profile:v main -pix_fmt yuv420p -tag:v hvc1 -movflags +faststart` |
| | `hevc_mf` | `-c:v hevc_mf -b:v <rate> -pix_fmt nv12 -tag:v hvc1 -movflags +faststart` |
| MOV ProRes 422 HQ | `prores_ks` (every build) | `-c:v prores_ks -profile:v 3 -pix_fmt yuv422p10le` |
| | with a transparent background (M12, `EncodeInput::alpha`) | `-c:v prores_ks -profile:v 4 -pix_fmt yuva444p10le -alpha_bits 16` (ProRes 4444 with alpha) |

`<rate>` (`ffmpeg::bitrate_kbps`): the system encoders have no CRF, so the Quality (CRF)
setting becomes a bitrate. It is 0.1 bit per pixel at CRF 23, doubling every 6 steps lower
(as x264's output size roughly does), times width × height × fps, 60 % of that for H.265,
and at least 100 kbit/s. Examples at 1080p30: CRF 18 → 11.1 Mbit/s (H.264), CRF 22 → 4.2
Mbit/s (H.265), CRF 28 → 3.5 Mbit/s (H.264). The frame size is read from the first frame's
PNG header. `-allow_sw 1` lets VideoToolbox fall back to its software encoder on Macs
without a hardware one. On Windows, `hevc_mf` needs a GPU with an HEVC encoder or
Microsoft's HEVC Video Extensions; without one the encode fails with ffmpeg's message.

No audio. ffmpeg's stderr goes to the log, and its last lines show in the job on failure.

Built (task 10, maintainer, all defaults), with these additions to the table: every preset
also gets `-hide_banner -nostdin -nostats -loglevel warning -y` (the save dialog already
asked about replacing), `-start_number <first frame number>` (frames are numbered from the
in point), the pattern's digit count matching the frame names, `-frames:v <count>` (leftover
frames from a longer earlier render aren't swept in), and BT.709 colour:
`-vf scale=out_color_matrix=bt709:out_range=tv -colorspace bt709 -color_primaries bt709
-color_trc bt709` (ffmpeg would otherwise convert the sRGB PNGs with BT.601 and leave the
file untagged, so players shift the colours). ffmpeg is also looked for in the usual
install folders, since an app started from Finder doesn't get the shell's `PATH`. The
"Settings" for ffmpeg are a line in the Output section. Details:
[app.md → Video encoding](app.md#video-encoding).

### Render queue

The Render queue tab lists jobs in order.

- **A job is a snapshot,** taken at "Add to queue": world, selection, packs, texture cap,
  engine and its settings, base scene, timeline, range and output. Later edits to the
  project don't change it. The job list shows name, kind, frames, engine, resolution and
  output path. Jobs can be reordered, removed, duplicated, and opened as a project (which
  loads the snapshot into the editor).
- **Kinds:** **Animation** (frames in to out) and **Still** (the frame at the playhead, at
  the output resolution and the job's spp). "Add to queue" offers both.
- **Running:** Start runs jobs top to bottom, one at a time. If a job's world, selection,
  packs or texture cap differ from what's loaded, the queue loads them first (the normal
  background load). While it runs, the viewport shows the frame being rendered and can't be
  flown. The panels stay editable for the project, but changes only affect new jobs.
  Selecting a different engine or loading a world is disabled.
- **Pause** finishes the current frame, then stops. **Cancel** stops the job now (frames
  written so far stay). Closing the app while the queue runs asks first.
- **Resume:** the queue (jobs, status, frames done) is saved in `app.ron`. Resuming a job
  skips frames whose PNG already exists, then renders the rest and encodes.
- **Progress:** per job: status (queued, loading, rendering, encoding, done, failed,
  cancelled), frame n / N bar, elapsed, ETA (mean frame time × frames left), and the last
  error. One log line per frame (`frame 37/300 · 4.1 s`). No OS notifications or keep-awake
  in M7.
Built so far (task 9a, maintainer, all defaults): one job at a time started from the Render
queue tab (Render animation… / Render still…), PNG only, using the world on screen; the
snapshot, per-frame rendering (path tracer to its spp, shader-pack warm-up before the first
frame only), a PNG writer thread and per-frame denoising overlapping the next frame,
Pause/Resume/Cancel, progress, time left and the per-frame log line; the viewport shows the
job's frame and can't be flown. Then task 9b (maintainer, all defaults): the queue itself —
Add animation… / Add still… snapshot the project as `*.aktis.toml` text; Start runs jobs top
to bottom, loading each job's world and building its shader pack, and gives the editor its
world and pack back afterwards; a failed job doesn't stop the queue, Cancel does; Replace /
Keep when frames exist; runs skip frames on disk (PNGs written to `.part` then renamed);
reorder, duplicate, run again, remove, open as project, clear finished; saved in `app.ron`
with running jobs coming back Interrupted; quitting while it runs asks first. Details:
[app.md → Render queue](app.md#render-queue).

- **Headless** (`aktis render <project>`): not in M7 (`Planned`). The job format and project
  file are designed so it needs no format change.

## Performance

M7 task 11, `job_runner::bench::m7_frame_times` (opt-in, see `testing.md`): render jobs at
1920×1080 on Test2 (26.3, radius 8, 1.39 M quads), a 30-frame camera flight with a turn,
release build, Apple M5 Max (Metal). "Per frame" is the job's wall time / frames and
includes reading back and writing the PNG (the writer overlaps the next frame); "longest UI
step" is the longest the window waits for one job slice.

| Engine | Per frame | Slowest frame | Longest UI step |
|---|---|---|---|
| Preview | 9 ms | 31 ms | 27 ms |
| Path tracer, 256 spp (5 bounces, PBR) | 6.6 s | 7.1 s | 76 ms |
| Path tracer, 256 spp + Denoise (OIDN 2.5.1, CPU) | 6.6 s | 7.3 s | 76 ms |
| Shader pack: BSL v10.1.8 | 17 ms | 146 ms (first: 16 warm-up frames) | 52 ms |
| Shader pack: Complementary Reimagined r5.10 | 16 ms | 160 ms (first: 16 warm-up frames) | 54 ms |

Denoising adds no wall time: OIDN works on a frame while the next one traces; only the
last frame waits for it. A 10-second 1080p animation (300 frames) therefore takes about 3 s
with the preview, 5 s with a shader pack and 33 minutes with the path tracer at 256 spp.

Encoding the 30 preview frames (1080p) with the user's ffmpeg 9.1 (Homebrew, x264/x265;
measured before ADR 0024, the bundled VideoToolbox build isn't benchmarked yet):

| Preset | Time | Size |
|---|---|---|
| MP4 H.264 (CRF 18, slow) | 0.7 s | 4.4 MB |
| MP4 H.265 (CRF 22, medium) | 0.8 s | 3.9 MB |
| MOV ProRes 422 HQ | 0.4 s | 19.5 MB |

**Shader-pack warm-up** (the open question, answered): frame 0 rendered after 16 warm-up
frames against 16 again (the pack's own frame-to-frame noise: dithering, TAA jitter) and
against 64 (mean channel difference 0–255, share of pixels differing by more than 8):

| Pack | 16 vs 16 | 16 vs 64 |
|---|---|---|
| BSL v10.1.8 | 0.46, 0.88 % | 0.54, 1.19 % |
| Complementary Reimagined r5.10 | 0.74, 2.07 % | 0.89, 2.67 % |

64 warm-up frames change the image barely more than the noise between two 16-frame runs,
so one warm-up of 16 frames before a job's first frame (and after a skipped stretch) is
enough for both packs.

Found while measuring (fixed): `RenderEngine::render` only submits GPU work, so a job slice
queued a whole path-traced frame (256 passes) ahead of the GPU and the read-back then held
the UI for ~6.6 s per frame. Each job render now waits for the GPU, which bounds a slice to
about 50 ms of GPU work (76 ms worst case above) without changing throughput.

## Open questions

- ~~Should the timeline also animate animated block textures?~~ Built in M20 task 2.
- Animated textures change on whole ticks like the game, so at 30 or 60 fps some frames
  repeat and interpolated textures step. (Default: keep the game's timing; blend by
  fractional ticks if renders look jerky.)
- ~~Temporal denoising for the path tracer?~~ Built in M20 task 5 (ADR 0045).
- Motion blur moves only the camera: moving sun, fog or other animated values stay at the
  frame's value. (Default: keep it; snapshot more of the scene if renders need it.)
- ~~Graph editor (value curves) and Bézier handles?~~ Built in M20 task 1 (ADR 0044).
- Is the bundled ffmpeg's bitrate mapping right (ADR 0024)? Compare VideoToolbox / Media
  Foundation at the mapped bitrate with x264 at the same CRF on real renders. (Default: keep
  0.1 bit per pixel at CRF 23 until a comparison says otherwise.)
- Pipe frames straight into ffmpeg to skip the temporary PNGs? (Default: no, resume and
  re-encoding are worth the disk space.)
- ~~Shader-pack warm-up per job vs per jump~~: answered in task 11 — 16 warm-up frames are
  enough for BSL and Complementary (see "Performance").
- Path-traced animations are slow at high spp (6.6 s per 1080p frame at 256 spp on an M5
  Max). Adaptive sampling or temporal reuse? (Default: after M7; the denoiser already
  allows lower spp.)
