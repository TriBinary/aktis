# 0022: The app opens on a Home screen of projects; each project is an Image or a Video project with its own workspace

- **Status:** Accepted
- **Date:** 2026-12-01

## Context

Up to 0.1.0 the app is one window: Project panel, viewport, Render panel and a bottom panel
with the timeline and render queue. Stills and animations share it, so a user who wants a
single wallpaper still sees keyframes, fps and video encoders, and an animation's output
size is a setting buried in the Render panel. The open project lives in `app.ron` as a
session; project files (`*.aktis.toml`, M7) are one file each, with nowhere to keep a
thumbnail, earlier renders or recovery data. There is no list of recent projects.

The maintainer asked (2026-12-01) for a projects view on start, a choice of Image or Video
mode when creating a project, separate layouts and features per mode, and a canvas size
chosen at creation and changeable in the workspace. The design borrows from mainstream
tools: DaVinci Resolve and Premiere (project home, a separate Deliver page), Photoshop (New
Document presets, canvas size), Lightroom and Blender (render filmstrip, A/B compare,
workspace tabs).

## Decision

1. **Screens.** The app has two screens: **Home** (recent projects, New Image, New Video,
   Open…, the Minecraft library) and the **workspace** of the one open project. One project
   is open at a time; Home closes it (asking to save). *Changed, see the addendum:* Home
   keeps the project open behind a Continue card.
2. **Mode is fixed per project.** `[project] mode = "image" | "video"`. Image projects have
   no timeline, playback, keyframes, render queue or video encoding; Video projects have no
   render history or A/B compare. Switching mode is "Save a copy as Image/Video project":
   Video → Image takes the scene at the playhead; Image → Video uses the scene as the base
   scene with an empty timeline.
3. **Canvas.** Each project has a canvas (`[canvas] width, height`) chosen in the New
   Project dialog from per-mode presets or custom, and changed in the workspace from the
   header's canvas chip (an undoable edit). Image canvases may have odd sides; Video
   canvases are rounded up to even (codecs need it). The camera's vertical FOV
   (`camera.fov_y`, already vertical) stays fixed on a resize, so a wider canvas shows more
   at the sides. A **Preview scale** (25 / 50 / 100 % of the canvas) replaces the Render size
   Output/Viewport setting.
4. **Project folder.** A project is a folder `<Name>.aktis/` holding `project.aktis.toml`
   (format 2), `thumbnail.png`, `renders/` (Image render history), `exports/` (default
   Video output) and `.autosave.toml` (recovery). Format-1 single files still open; saving
   one writes a project folder beside it and leaves the old file alone.
5. **Workspaces.** Both share a header (Home, name, mode, canvas chip, engine, Render), a
   World panel on the left and an Inspector on the right (Camera, Light, Render, Post).
   - *Image:* composition guides, Views (camera bookmarks), Render Image (background
     render to a target sample count), a Renders filmstrip (last 20 kept, pinned ones
     never dropped) with A/B compare and Export.
   - *Video:* two pages. **Animate**: transport bar, key toggles (◆) in the Inspector, the
     existing dope sheet, orbit helper and camera-path overlay. **Deliver**: output
     presets, destination and the render queue.
6. **Saving.** The workspace autosaves to `.autosave.toml` in the project folder; going
   Home or quitting with unsaved changes asks Save / Don't Save / Cancel; a newer
   autosave than the project file is offered for recovery when the project opens.
   `app.ron` keeps only app-wide state: the Minecraft library (install folders, per-instance
   resource and shader pack lists), the recent-projects list, preferences and window state.
7. **Fixed layouts.** Panels collapse but don't dock or float; no docking dependency.

## Consequences

- Each mode shows only what it needs; the timeline and queue stop cluttering stills.
- The project folder gives thumbnails, render history and recovery a home, and makes
  projects easy to move or share as one folder.
- `app.rs` (3 600+ lines) gets split as part of the change (done in M9 task 3): a shared `Session` (world,
  engines, loader), a Home screen and per-mode workspace modules.
- The session no longer lives in `app.ron`, so autosave and a quit prompt replace "quitting
  keeps the changes"; old saved state is read once to seed the library.
- The render queue becomes per project (Video only); jobs from several projects can't share
  one queue any more (see the open question in `app.md`).
- Users with M7 single-file projects get a folder next to the file on the next save.

## Alternatives considered

- **One layout with a mode toggle** (show/hide panels). Cheaper, but the two modes keep
  sharing state and the "mixing together" the maintainer wants gone stays.
- **Keep single-file projects** with thumbnails and renders in an app cache. Simpler format,
  but moving a project loses its renders and the cache grows without an owner.
- **Switching mode in place.** Image → Video is harmless, but Video → Image silently drops
  a timeline; a copy keeps both.
- **Dockable panels (`egui_dock`).** Flexible, but a new dependency and much more layout
  state to persist; fixed layouts first, docking can come later.
- **Several open projects in tabs.** Each would hold its own world and engine geometry,
  multiplying memory that M8's budget assumes is spent once.

## Addendum (2026-12-02, M9 tasks 4 and 9)

Decided with the maintainer while building:

- **Home keeps the project open** (task 4): going Home asks nothing; the project waits as
  the Continue card with its world loaded. The question comes when another project
  replaces it (New, Open, a recent project, a drop) and on quit.
- **The session isn't restored from `app.ron`** (task 9): the last project reopens from its
  file; unsaved changes live in the autosave and are offered for recovery. An untitled
  project autosaves to `untitled.autosave.toml` in the app's settings folder.
- **Symbols:** the M9 controls use words (Home, Render, Lock, Swap, Delete, Grid, List)
  instead of symbols. They were found drawing as boxes because egui 0.37's default fonts
  have no emoji fonts; `egui`'s `monochrome_emoji_fonts` feature now restores the older
  controls' symbols, and the words stay as the clearer labels.

