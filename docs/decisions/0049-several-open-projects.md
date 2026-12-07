# 0049: Several open projects in tabs

- **Status:** Accepted
- **Date:** 2026-12-07

## Context

Until M21 Aktis held one project: New or Open replaced it (after "Save changes?"). Users
asked to keep several projects open and switch between them (roadmap M21 task 7b,
decision 9). A world can take seconds and gigabytes to load, so keeping every project's
world on the GPU isn't affordable.

## Decision

- Up to **8** open projects (`tabs::MAX_PROJECTS`). The **front** project lives in the
  app as before; the others are **back projects** (`tabs::BackProject`): the project as
  Save would write it, its path and baseline (for `•`), undo history, render queue,
  render history and view state, playhead, camera override, Video page and notes.
- Only the front project keeps its world. Switching opens the back project the way Open
  does (`apply_project`), so the world reloads unless it's the same world, then puts the
  kept state back.
- With two or more projects the workspace bar shows a tab per project (name, `•` when
  unsaved, ✕); with one it shows the name as before.
- New, Open, a recent project, a drop, a template and a job's or structure's project open
  in a new tab right after the front one; an untitled project without changes is replaced
  instead. Opening a project that is already open switches to its tab. With 8 open, a note
  asks to close one first.
- New/Open no longer ask to save. ✕ asks "Save changes?" for a project with unsaved
  changes (a back one comes to the front first); closing the last project goes to Home
  with an empty untitled project. Quit asks for each project with unsaved changes in turn.
- No switching, opening into a tab or closing while a render runs (the job owns the
  engines and the world).
- A saved project with unsaved changes is autosaved once when it goes to the back; back
  projects don't autosave on the timer.
- Back projects aren't kept across restarts; the last front project reopens as before.
- Extends [0048](0048-dockable-panels.md): the dock layout is per mode, shared by all
  open projects.

## Consequences

- Switching between projects on different worlds costs a world load; between projects on
  the same world it is instant.
- Back projects hold CPU data (snapshots, histories) and small render thumbnails; their
  full-size render textures are freed and reload when shown. Memory grows with the undo
  histories, at most 100 steps each.
- Code that reads the open project keeps reading the app's fields; only the tab code knows
  about back projects.

## Alternatives considered

- **Keep every project's world loaded.** Instant switching, but the memory budget is
  sized for one world; two big worlds would not fit.
- **Separate windows per project.** eframe's extra viewports share one wgpu device and
  would still need one world per window; more work for the same memory problem.
- **Restore back tabs after a restart.** Possible later (store their paths in `app.ron`);
  left out to keep start-up loading one project.
