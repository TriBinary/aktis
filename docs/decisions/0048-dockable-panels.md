# 0048: Dockable workspace panels with `egui_dock`

- **Status:** Accepted
- **Date:** 2026-12-07

## Context

Until M21 the Image workspace and Video › Animate were fixed `egui::Panel`s: the Project
panel (with Views or Camera moves under it) on the left, the Inspector on the right, the
Renders strip or Timeline at the bottom and the viewport in the middle. Users asked to
move, stack and close panels (roadmap M21 task 7a, decision 2). We could write our own
docking or use a crate.

## Decision

- Use **`egui_dock` 0.22** (MIT, built for egui 0.37, Rust 1.95, the workspace's MSRV;
  0.23 needs egui 0.38). Feature `serde`, to save layouts.
- Five panes (`layout::Pane`): Project, Views (Image: views and variants; Video: camera
  moves), Inspector, the bottom pane (Image: Renders; Video: Timeline) and the viewport.
  All but the viewport can be closed; panes can be dragged to tabs or splits. Floating
  windows are off.
- The default layout matches the old arrangement. One layout per mode (Image, Video) is
  kept in `app.ron` (`Saved::layouts`), with a version: layouts saved with another version,
  or without the viewport, or with a pane twice, fall back to the default.
- **Window** menu in the workspace bar: a checkbox per closable pane (reopened on its
  default side) and **Reset Layout**.
- Not docked: the workspace bar, project notes, the Video transport bar, the shader-pack
  options panel and the Deliver page, which keep their fixed places.
- The dock's look comes from `theme::dock_style`.

## Consequences

- Panels can be rearranged without code changes; the layout survives restarts.
- The bottom pane keeps its size when the Timeline is collapsed (the dock owns the size);
  close the pane instead to free the space.
- A new dependency (with `duplicate` and `paste`, both small proc-macro crates; `paste` is
  archived upstream). Upgrading egui needs the matching `egui_dock` release.
- M21 task 7b (several open projects) builds on the same workspace: see
  [0049](0049-several-open-projects.md). The layout is shared by all open projects.

## Alternatives considered

- **Our own docking.** Splits, drag targets, tab bars and saving are a lot of code to own
  for one feature.
- **`egui_tiles`.** Also MIT and capable, but its tile tree and behaviour trait are a
  larger change to our panel code, and its releases lag egui more often.
- **Only resizable/collapsible fixed panels.** Less work, but no moving or stacking, which
  is what was asked for.
