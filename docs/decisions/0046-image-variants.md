# 0046: Image variants

- **Status:** Accepted
- **Date:** 2026-12-07

## Context

M21 task 1: render one view of an Image project at several times of day or with other sky
settings without copying the project. The maintainer decided that a variant overrides the
sun, sky and fog only (M21 answer 1). The project format must stay readable by older builds.

## Decision

- An Image project holds `[[variants]]`: a `name` and full `[variants.sun]`,
  `[variants.sky]` and `[variants.fog]` tables, in the same form as the scene's `[sun]`,
  `[sky]` and `[fog]` (missing fields take the defaults). Video projects don't read or
  write them; render-queue snapshots drop them.
- A variant isn't a layer on the scene: using it (a click in Variants) copies its three
  tables into the base scene, and Update copies the scene's back. The scene's own sun, sky
  and fog stay what the viewport shows and what Render uses.
- Render variants makes one still job per variant from one snapshot of the project, with
  that variant's tables swapped in (`project_file::variant_jobs`), and runs them one after
  another through the hidden Image render job. Each render's label is
  "View · Variant" (or the variant's name off any view), stored where a render keeps its
  view name. A finished render starts the next; Stop, Cancel or a failure end the batch.
- Variants are part of the undo history and of the project's unsaved changes. The format
  number stays 2: older builds ignore the unknown `[[variants]]` table.

## Consequences

- Each variant render is an ordinary history entry: it pins, exports, continues and
  compares like any render.
- The moon and stars (`[night]`), clouds, weather, water and post settings aren't part of a
  variant; a night variant uses the project's moon and stars. Adding a table later means
  another optional field in `[[variants]]`.
- No views × variants grid: Render variants uses the current camera only.

## Alternatives considered

- **Overrides of single values** (only what differs from the scene): smaller files, but
  the result changes when the base scene changes, and the UI would need a per-field
  "overridden" state. Rejected for plain copies.
- **Keyframes on a hidden timeline** (one frame per variant): reuses Video machinery but
  makes Image projects carry a timeline they otherwise drop. Rejected.
- **Variants in Video projects too:** a video renders one lighting over time already;
  left out (M21 answer 1).
