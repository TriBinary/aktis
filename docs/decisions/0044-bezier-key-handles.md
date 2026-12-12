# 0044: Bézier key handles

- **Status:** Accepted
- **Date:** 2026-12-06

## Context

M7's interpolation modes (`step`, `linear`, `smooth`, `ease`) give no control over a
curve's shape between keys (ADR 0018). M20 adds a graph editor, and it needs keys whose
tangents can be dragged. The key format must stay readable by older builds and keep
projects at format 2.

## Decision

- A fifth mode, `Interp::Bezier` (`interp = "bezier"`), and two optional fields per key,
  `in` and `out` (`Key::in_handle`, `Key::out_handle`): offsets `(dt, dv)` from the key in
  seconds and in value. Vector tracks share `dt` and keep one value offset per component,
  written `[dt, dx, dy, dz]`; scalars write `[dt, dv]`.
- A segment is Bézier when its start key is `bezier`; it uses the start key's `out` and
  the end key's `in`. A missing handle stands for the `smooth` tangent, a third of the
  segment long, so converting a key to `bezier` (`Track::make_bezier`) keeps its curve.
  Other modes ignore stored handles; the editor clears them when it sets another mode.
- Time stays monotone: `out.dt` is clamped to 0…h and `in.dt` to −h…0; if together they
  exceed h, both shrink by one factor (slopes kept). The value at a time is found by
  bisecting the Bézier's x(u).
- Handles are aligned by default (the editor keeps both sides' slopes equal); Alt-drag
  breaks one side. Alignment is an editor rule, not stored.
- The camera position (a spatial path) has no handles; `bezier` behaves as `smooth` there.
- The project format number stays 2: older builds read `bezier` as an unknown mode and
  fail the file (as for any unknown mode) only if a Bézier key is present; files without
  Bézier keys are unchanged.

## Consequences

- The graph editor can shape any scalar or vector track without changing the other modes.
- Pasted keys keep their handles (the clipboard uses the same TOML).
- Stored handles of keys in other modes are dropped by the editor when the mode changes,
  so a file never keeps handles that do nothing after an edit (hand-written ones are kept
  and ignored).
- Handles have no "auto" or "vector" types; if those are wanted later they become an
  extra optional key field.

## Alternatives considered

- **Absolute control points** (time, value): simpler to read but every key move would
  need to move its handles too. Offsets move with the key.
- **Tangent slope plus weight:** compact but harder to edit by hand and to clamp.
- **Handles on every mode** (Blender's per-key handle types): more states for little gain
  in a dope-sheet-first editor; the existing modes already cover the automatic cases.
- **A new project format number:** unnecessary, since every new field is optional.
