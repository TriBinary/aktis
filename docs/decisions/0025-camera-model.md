# 0025: Camera model: flat lens fields, a projection enum, and shutter snapshots

- **Status:** Accepted
- **Date:** 2026-12-03

## Context

M11 adds depth of field, aperture shapes, lens shift, orthographic, wide and 360° projections,
VR stereo and motion blur. Each adds camera data to the scene file and the timeline, and each
changes how primary rays (and for some, the raster matrices) are made. The scene file must
keep opening older projects (`#[serde(default)]`), and timeline tracks are per numeric field
(ADR 0018), so the shape of the data decides what can be animated.

## Decision

- **Flat optional fields on `[camera]`**, each with a default that reproduces today's pinhole
  image: `aperture` (lens radius in blocks, 0 = pinhole), `focus_distance` (blocks along the
  view direction, default 16), `aperture_shape` (circle, hexagon, pentagon, star, gaussian,
  mask) with `aperture_mask` (a PNG path relative to the project folder, copied into
  `lens/`), and later `shift_x`, `shift_y` (fractions of the image height), `ortho_height`
  (blocks) and `eye_separation` (blocks, default 0.065).
- **One `camera.projection` enum** (later): `perspective` (default) | `orthographic` |
  `fisheye` | `stereographic` | `equirectangular` | `panoramic_slot` | `ods_left` |
  `ods_right` | `ods_stacked`. Fields a projection doesn't use stay in the file and are
  ignored, so switching projections back and forth loses nothing.
- **Numbers are tracks, choices are not.** Aperture, focus distance, shift, orthographic
  height and eye separation are timeline properties; projection and aperture shape aren't
  keyed.
- **Thin lens in the shared rig.** `CameraRig` carries the lens and gives `lens_ray(pixel,
  sample)`; the path tracer's `camera_ray` mirrors it. The disk is sampled with Shirley and
  Chiu's concentric mapping. With aperture 0 no random numbers are drawn, so pinhole images
  are bit-identical to before. Every other aperture shape is one mechanism: a 256² weight
  mask (built-in shapes rasterized in code, or the user's image) importance-sampled through
  a 2D CDF texture, so a new shape is only a new mask.
- **Raster engines stay pinhole.** The preview and shader packs ignore the lens (and, later,
  draw only perspective with shift and orthographic). Other projections are path tracer only.
  *Amended (after 0.2.0):* the preview now draws the wide and VR projections too, from six
  cube faces remapped per pixel (render-core.md → Preview engine → Wide projections); only
  shader packs still show them as perspective. The lens stays path tracer only.
- **Motion blur (later)** is a shutter angle in `[output]` (Video only, not animated); the
  app evaluates the timeline at 8 times across the shutter and passes those cameras in
  `FrameInput`, and the path tracer picks a time per sample and interpolates linearly.

## Consequences

- Older files open as pinhole; new fields never need a format bump.
- Every new numeric field is animatable with no new timeline machinery.
- Two places make camera rays (Rust rig, WGSL); unit tests on the rig plus GPU tests keep
  them in step, as for the existing pinhole rays.
- A flat `[camera]` grows long; fields unused by the current projection are visible in the
  file.

## Alternatives considered

- **Nested tables per projection** (`[camera.orthographic] height = …`): tidier files, but
  per-projection tracks and switching projections would need extra rules. Rejected.
- **f-stop instead of a radius:** photographic, but needs a focal length that Minecraft
  scenes don't have; a radius in blocks is what Chunky uses and is easy to reason about. An
  f-stop display can be added later.
- **Motion blur from the whole timeline on the GPU:** the engine would need the timeline;
  engines only ever see a `Scene` (ADR 0018). Snapshots keep that rule.
