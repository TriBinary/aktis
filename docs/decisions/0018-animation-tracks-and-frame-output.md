# 0018: Animation is per-property keyframe tracks evaluated in aktis-scene; frames go to disk and the user's own ffmpeg encodes them

- **Status:** Accepted; partly superseded by [0024](0024-everything-built-in.md) (releases
  ship an LGPL ffmpeg next to `aktis`, found before the user's; point 3 otherwise stands)
- **Date:** 2026-11-30

## Context

M7 adds animation: keyframed scene values, playback, and rendering image sequences and
videos through a render queue. Several choices are hard to reverse once project files
exist and users have queued renders:

- How keyframes are stored, which shapes the project file format and the timeline UI.
- Where the timeline is evaluated, which decides whether engines need to know about it.
- How videos are encoded. Video codecs (H.264/H.265) are patent-encumbered, and the usual
  ffmpeg builds with x264/x265 are GPL. ADR 0001 and `CLAUDE.md` rule 6 keep GPL code out
  of the project, and releases must build on a fresh checkout on both platforms.
- How a long render survives a crash, a closed app or a failed encode.

The design was agreed with the maintainer in five interview rounds (2026-11-30); details
are in `docs/subsystems/animation.md`.

## Decision

1. **Per-property tracks.** Each animatable scene field is its own track with its own keys
   (After Effects style), stored as `property path → keys`. Camera position is a single
   vec3 track with a spatial path (centripetal Catmull-Rom). Keys are stored in seconds, and
   each key's mode (`step`, `linear`, `smooth`, `ease`) controls the segment that follows it.
2. **Evaluation lives in `aktis-scene`.** `Timeline::scene_at(base, t)` returns a plain
   `Scene`, with Look at already resolved to yaw and pitch. Engines get that `Scene` plus a
   small `FrameClock` (time, delta, frame index) in `FrameInput`, and never see tracks or
   keys. Only `camera.roll` is added to `Scene`.
3. **Frames to disk first, then the user's own ffmpeg.** Every job writes 8-bit PNG frames.
   A video job then runs ffmpeg as a child process over the sequence. Aktis neither bundles
   nor links ffmpeg: it uses `ffmpeg` on `PATH` or a path chosen in Settings. Without it,
   PNG sequences still work.
4. **Jobs are snapshots.** A queued job copies everything it needs (world, packs, engine
   settings, scene, timeline, output) in the project-file format. A resumed job skips
   frames already on disk.

## Consequences

- The project file (`*.aktis.toml`) and the render queue share one format, so a later
  headless `aktis render <project>` needs no format change.
- Engines stay simple and testable: an animation is a sequence of stills with a clock.
  Engine features that depend on time (path-tracer seed, shader-pack `frameTimeCounter`
  and previous-frame matrices) only read `FrameClock`.
- `aktis-scene` gets the timeline's maths (interpolation, angle unwrapping, arc-length
  tables), all unit testable without a GPU.
- Per-property tracks mean more rows in the UI than whole-scene snapshots. Group rows
  (Camera, Sun…) collapse them, and "Key camera" covers the common case.
- No new dependency and no native library: encoding uses `std::process::Command`. Releases
  stay free of GPL and patent-encumbered binaries. Users who want video must install ffmpeg
  themselves, and the available codecs depend on their build.
- Video jobs temporarily need disk space for their PNG frames (~3–6 MB per 1080p frame,
  ~1–2 GB for a 10 s 1080p60 clip). In return, a failed or cancelled encode never loses
  rendering, and the frames can be encoded again.
- Rendering through the viewport's engine instances means the viewport can't be flown
  while the queue runs, but no second copy of the world goes on the GPU.

## Alternatives considered

- **Whole-scene snapshot keys** (Chunky-style camera presets): simpler UI and file, but
  every key fixes every value, so the sun can't move on its own timing while the camera
  flies. The maintainer asked for per-property editing.
- **Per-axis position tracks (x, y, z separately):** easier to store, but spatial paths and
  constant speed need the three together, and three curves are harder to edit than one path.
- **Evaluating the timeline in `aktis-render` or the engines:** would spread timing logic
  over three crates and break the plain-data rule for scenes.
- **Bundling ffmpeg** (static GPL build) in releases: licence obligations, patent exposure
  and ~80 MB per platform. **Linking libav\*** via a Rust binding: a native library
  behind a feature with the same licensing questions, plus a C build on Windows.
  **A pure-Rust encoder** (e.g. AV1 via rav1e): no H.264/ProRes, which editors and
  video sites expect.
- **Piping raw frames into ffmpeg's stdin:** no temporary disk, but a crash or encode error
  loses the whole render, and a paused job can't resume. It stays an open question for later.
