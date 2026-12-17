# App (`aktis-app`)

## Purpose

The desktop application (binary `aktis`): opening worlds and packs, a viewport, a simple
settings panel, rendering and export.

## Status

**Working** (M1–M9; 0.1.0 released M1–M8). Project panel picks an instance and a world, sets the selection and loads it
in the background into a fly-through preview viewport, with resource packs stacked per
instance; choices persist between runs. The
command line can load a world directly. The viewport can show the progressive path tracer
(preview while moving) with its controls, denoise it (the `denoise` feature, on by default), and
"Save PNG…" saves the current image. The Shader Pack engine renders the world with an
OptiFine/Iris pack chosen per instance, built in the background (see "Shader packs").
Projects open and save from the File menu as project folders (`<Name>.aktis/`, M9 task 2),
with an Image or Video mode; older single files still open (see "Project files"). A
bottom panel holds the timeline's dope sheet and, since M20, a graph editor (see "Timeline
panel" and "Graph editor"). Edit › Undo/Redo
step through scene and timeline edits (see "Undo and redo"). The timeline plays in real
time (K), the preview draws the camera path, and a frame guide shows the output's aspect
(see "Playback"). Orbit… writes camera keys around a circle (see "Orbit helper"). The viewport renders at the
canvas size times the Preview scale, and the header's canvas chip changes the canvas (see
"Canvas"). The Render queue tab renders an animation or a still to
PNG files or a video (the bundled ffmpeg, or your own) through a render queue (see "Render queue" and
"Video encoding"). Only the engine in use keeps world geometry (see "Engine geometry"), and
a memory budget lowers the radius of loads that wouldn't fit (see "Memory budget").
M10: worlds show biome colours with a blend setting, unknown blocks are marked or hidden,
the Camera tab moves the camera to the saved player, and the World section notes when the
game has the save open and can reload chunks the game saves (see "World look", "Live
reload"). M14 (done): the Inspector's Materials tab edits material overrides, the
Render tab has light and sun sampling, Light cell and Tint cap, the Light tab has Block
light strength, and new projects get refractive glass and subsurface leaves and plants
(see "Video workspace" and "Viewport").

**M9 (ADR 0022), done:** project folders, the mode and canvas in the file, the
recent-projects list and the Minecraft library in `app.ron` (task 2); a shared session and
the workspace split into modules (task 3); the app starts on a Home screen of recent projects
with a Minecraft library page (task 4, see "Home screen"); the New Project dialog (task 5);
the canvas chip, Preview scale and guides (task 6, see "Canvas"); the Video workspace with
the Inspector, the Animate and Deliver pages and a per-project render queue (task 7, see
"Video workspace"); the Image workspace with Views, Render Image, the Renders strip and
A/B compare (task 8, see "Image workspace"). See "Projects and workspaces".

**Restyle (ADR 0023), done:** the Graphite theme (see "Theme"): bundled Inter, JetBrains
Mono and a GFS Didot banner (ΑΚΤΙΣ on Home), square corners, 1 pt rules, one
white accent; Home without a sidebar; the menu bar and header merged into one bar; panels
as label/value rows; all UI text cut down (see "UI text"). Then motion and accessibility
(see "Motion" and "Focus and screen readers"): short fades and slides, Edit › Reduce
motion, keyboard focus rings, screen-reader names for custom-drawn widgets, and a New
Project dialog that keeps its size between modes.

**Output (M15, done, ADRs 0030–0033):** export and frames in PNG, PNG 16-bit, JPEG
and EXR (see "Image workspace", "Video encoding" and "Render queue"), Post › Tonemapping,
progress snapshots, several path-tracer passes per viewport frame (see "Viewport"), and
Render › Passes with Post › Light groups (see "Video workspace"); render dumps with Continue
and Merge… (see "Render dumps"), Render › Adaptive, and `aktis render` (see "Command line";
ADR 0032); path-traced frames past the GPU's limits render in tiles (see "Render queue" →
Tiled frames; ADR 0033).

**Projects II (M21, done 2026-12-07; ADRs 0046–0049):** view pictures and undo for view
edits (task 2), and lighting variants with Render variants (task 1), see "Image
workspace"; project templates (task 3, see "Templates"); copying settings from another
project (task 4, see "Copy settings"); the Camera tab's Diorama preset (task 6, see "Video
workspace"); inspecting a block (task 5, see "Inspect a block"); a pass viewer and pass
PNGs (task 10); Merge… and the adaptive count off the UI thread (task 11); `.aktis` as a
macOS document package (task 8, see "Project files"); docked panes (task 7a, see
"Workspace layout") and several open projects (task 7b, see "Open projects"); all UI text
from one table (task 9, see "UI text").

**Platforms (M23, in progress):** double-clicking a project in Finder opens it (task 4, see
"Opening from Finder"); a Simplified Chinese UI with Edit › Language and a bundled CJK font
(task 5, see "UI text"; ADR 0053); File, Edit and Window in the macOS menu bar (task 6, see
"Menus"). Signed builds (tasks 2–3) wait for certificates.

**Block entities (M16):** the loader meshes sign text, banners and heads; player-head skins
come from the cache, or from Mojang when Home › Minecraft › Skins › Download is on (see
"Player-head skins"; ADR 0036).

**Mobs, armor stands and players (M17):** the loader reads the save's players with its
entities and draws mobs, armor stands and players; World › Mobs, Armor stands and Players
switch them (see "World look"). Players' skins are looked up like heads' (see "Player-head
skins"). Props (task 4, ADR 0037): Inspector › Props places, poses and animates players and
armor stands, with skins from a file or downloaded by name (see "Props"); M20 task 6 adds
mobs, equipment and a viewport gizmo.

## Design

- **eframe 0.37 + wgpu.** Implement `eframe::App::ui`. Engines render into wgpu textures shown
  in the central panel.
- **Layout:** top = one 38 pt bar (the ΑΚΤΙΣ mark for Home, File, Edit, name, mode, canvas
  chip, engine, page and Render; see "Workspace bar"), with the project notes under it when
  there are any; left = Project panel (World, Resource packs, Area); centre = viewport
  (overlay: frame rate, engine, samples); right = the Inspector (Camera, Light, Render, Post
  tabs); bottom = the Timeline. Video projects have the Animate and Deliver pages (see
  "Video workspace"), Image projects Views, the Renders strip and Render (see "Image
  workspace").
- **Theme:** the Graphite theme (ADR 0023, `theme.rs`); see "Theme" below.
- **Simplicity rule:** each panel shows basic settings first; advanced ones go in collapsible
  sections. Text follows "UI text" below.
- **Persistence:** window state and the app's choices (the whole session, including the
  timeline) through eframe `persistence` (see "Saved state"); project files
  (project folders, `scene.md` → "Project file") through the File menu (see "Project
  files").

### Theme

The Graphite theme (ADR 0023). Dark only; every colour, font and shared widget comes from
`theme.rs`, installed once at start-up (`theme::install`).

| Token | Value | Use |
|---|---|---|
| `BG` | `#0d0d0e` | Window and Home background |
| `PANEL` | `#131315` | Panels, bars, popups |
| `FIELD` | `#18181b` | Text fields, slider rails, empty thumbnails |
| `RAISED` | `#202024` | Hovered widgets |
| `LINE` / `LINE_STRONG` | `#27272b` / `#3a3a40` | Rules and panel edges / button and field outlines |
| `INK` / `DIM` / `FAINT` | `#ecece9` / `#86868c` / `#55555b` | Text / labels and secondary text / disabled marks |
| `ERROR` / `WARN` | `#f05a5a` / `#e8b04a` | Errors / warnings and timeline keys |

| Type | Font | Size |
|---|---|---|
| Body, buttons | Inter (variable, weight 400) | 13 pt |
| Headings, `theme::strong` | Inter 600 | 15 pt |
| Small | Inter | 11 pt |
| Numbers (`theme::num`), monospace | JetBrains Mono (variable, 400) | 12 pt |
| Banner | GFS Didot (Greek and Latin subset), capitals, letter spacing 0.12 × size | 96 pt on Home, 20 pt in the bar |

| Chinese, in every family and language | Noto Sans SC (regular, cut to GB2312 and the Chinese table; ADR 0053) | As the family |

The fonts are bundled from `crates/aktis-app/assets/fonts/` (SIL OFL 1.1; how they were
made is in that folder's `README.md`); egui's own fonts stay behind them as fallbacks, and
Noto Sans SC comes last, so Chinese names show in English too.

Style: square corners everywhere, 1 pt strokes, no shadows, outlined buttons, sliders with a
2 pt rail and a rectangular handle. Shared widgets:

| Widget | Look |
|---|---|
| `primary` | The main action: filled white, dark text (New image, Continue, Load, Render, Create, Save) |
| `segmented` | Joined choices, the chosen one inverted; the inverted block slides to a new choice and the text inverts as it passes (engine, Animate / Deliver, Grid / List, mode filter, Spawn / Custom) |
| `tabs` | Full-width text tabs with a 2 pt underline that slides to the chosen tab (Inspector) |
| `nav_tab` | A text link with a 1 pt underline that grows from the centre (Home's Projects / Minecraft, the timeline tab) |
| `modal` | A dialog that fades in and rises 4 pt into place (every modal) |
| `section` / `rule` | A small dim section title / a 1 pt rule; replace headings and group frames |
| `row` | A dim label in an 88 pt column, then the control (Project panel, Inspector, Deliver) |
| `slider` | A slider sized to the rest of its row, leaving room for the widest its value box has been (56 pt until first drawn) |
| `no_widen` | Lays out a panel's content so a row wider than the panel is clipped instead of widening it (Inspector). egui panels keep their content's width, and row-filling sliders would then fill the extra width again, so the panel grew every frame |

### Motion

Every animation is short, eased out (cubic) and comes from `theme.rs`:

| What | How | Length |
|---|---|---|
| Hover on custom widgets (segments, tabs, nav tabs, thumbnails, the ΑΚΤΙΣ mark) | Colour fade (`theme::fade`) | 80 ms |
| `segmented`, `tabs` | The highlight or underline slides (`theme::glide`); offsets from the row's left edge, so resizing a panel doesn't animate it | 120 ms |
| Home ↔ workspace, Animate ↔ Deliver | The new screen or page fades in (`theme::fade_in_on_change`); the workspace bar stays put | 120 ms |
| Modals | egui's fade plus a 4 pt rise (`theme::modal`) | 120 ms |
| Popovers, menus, collapsing sections, scrolling | egui's own, at `Style::animation_time` | 120 ms |

`theme::MOTION` (0.12 s) is egui's `animation_time`. **Edit › Reduce motion** (saved as
`reduce_motion`) sets it and scroll animation to zero, which turns every animation above
off. egui can't read the OS setting, so this is the switch. Paint callbacks (the engines'
viewport image) don't take opacity and so don't fade.

### Focus and screen readers

- **Focus ring:** custom-drawn widgets (`segmented`, `tabs`, `nav_tab`, Home thumbnails and
  list names, the ΑΚΤΙΣ mark, the timeline's stopwatches and icon buttons) draw a 1 pt
  white outline 2 pt outside themselves when they have keyboard focus (`theme::focus_ring`).
  Only after Tab or an arrow key: a pointer press hides it again (`theme::begin_frame`).
  egui's own widgets show focus with the `active` outline.
- **Activation:** Tab moves focus; Space or Enter activates the focused widget.
- **Screen readers (AccessKit):** segments are buttons with a selected state, Inspector and
  Home tabs are tabs, thumbnails are buttons named after the project, the ΑΚΤΙΣ mark is a
  "Home" link, timeline icons are named ("Previous key", "Play", "Collapse" …). `theme::row`
  labels are real labels, read before their control.
- **Pointer:** clickable labels and thumbnails show the pointing hand (`theme::clickable`).
- **Contrast:** `INK` and `DIM` on `PANEL` pass WCAG AA (`DIM` ≈ 5:1). `FAINT` is for
  disabled marks only.

### UI text

Every label, button, tooltip and message keeps to these rules (ADR 0023):

- Labels name things; they don't explain them. No hint paragraphs under controls.
- Sentence case: "New image", "Save view". No trailing period on labels, tooltips or notes.
- Tooltips only where a label can't say it, and then a few words ("Per pixel", "0 = off").
- Notes and errors say what happened in one line ("A render is running", "No world").
- Numbers with units, in the monospace face (`1920 × 1080`, `412 spp`, `8 chunks`).
- Empty states are one or two words: "No projects", "None", "No renders".

**Where the text lives (M21 task 9).** Every string the app shows comes from
`crate::strings` (`strings/`), never a literal in UI code:

| Piece | Does |
|---|---|
| `strings/en.rs` | The English table: `strings! { save: "Save", … }`, one line per string, grouped by the file that first uses it. The macro defines `Strings` (one `&'static str` field per line) and `EN` |
| `tr()` | The current language's table: `ui.button(tr().save)` |
| `fill(template, &[("name", &value)])` | Fills `{name}` placeholders (`{{`/`}}` for braces): `fill(tr().save_changes_to, &[("name", &name)])`. Format numbers first (`&format!("{x:.1}")`) |
| `Lang` | The UI's language, saved in `app.ron` (`lang`): `En` or `ZhHans` (M23 task 5); `name()` is its name in its own words, `minecraft_code()` picks a shader pack's lang file |
| `strings/zh_hans.rs` | The Simplified Chinese table (`ZH_HANS`), drafted from English; **awaiting a translator's review** |

**Edit › Language** lists each language in its own words ("English", "简体中文"); the
choice applies at once, without a restart, to the window, the macOS menu bar and the shader
pack's option labels (the pack's `lang/zh_cn.lang`, falling back to `en_us.lang`).

- **Adding text:** add a line to `en.rs` (field named after the words; reuse a field with
  the same English text) and read it with `tr()`. Placeholders are plain lowercase names.
- **Plurals:** one field per form (`one_frame_already_there`, `frames_already_there`), not
  an `s` glued on.
- **Another language** is a `const` of type `Strings` in its own file plus a `Lang`
  variant (with `name` and `minecraft_code`); it doesn't compile until every field is
  filled. Its characters need glyphs in a bundled font: Chinese uses Noto Sans SC (ADR
  0053), and a character outside its cut means making the font again (`assets/fonts/README.md`).
- `strings::tests::chinese_strings_keep_the_english_placeholders` checks every Chinese
  string has its English one's `{placeholders}`; `theme::tests::the_chinese_table_has_every_glyph`
  checks the fonts draw every character of the table.
- **Not in the table:** log lines, `--help` and other command-line text (`cli.rs`,
  `headless.rs`), error chains (`anyhow` contexts, `map_err` messages, the library crates'
  errors, shown as they are), file names and keys, and names that never change (fonts,
  `Aktis`).
- `strings::tests::every_ui_string_comes_from_the_table` reads the app's sources and fails
  on a UI-looking literal outside the table (rules and a short allowlist in the test).

### Modules

| Module | Does |
|---|---|
| `theme.rs` | The Graphite theme: colour tokens, bundled fonts, type scale, egui style, shared widgets (see "Theme"), motion helpers and Reduce motion (see "Motion"), focus rings (see "Focus and screen readers") |
| `main.rs` | Runs `--finish-update` (the swap after an update, `aktis-update`) before anything else, parses arguments, starts listening for Finder's "open documents" events, sets up eframe with the adapter's full wgpu limits, starts the app |
| `open_documents.rs` | Opening from Finder (M23 task 4, ADR 0047): on macOS an Apple-event handler queues double-clicked projects' paths; `take` hands them to the app |
| `menu_bar.rs` | Menus (M23 task 6): `MenuAction`, `MenuState` (what's greyed and checked), and on macOS `MenuBar`, the system menu bar built with `muda` |
| `app/workspace/menus.rs` | The File, Edit and Window menus in the workspace bar (not macOS), the menu state each frame, the native bar's tick, and running a `MenuAction` |
| `cli.rs` | Hand-parsed command line (no extra dependency); `Command::parse` picks the window or `render` (`RenderArgs`) |
| `headless.rs` | `aktis render` (M15 task 11): plans the job from the project and flags, loads world and packs, runs `JobRunner` without a window; `--merge` |
| `dumps.rs` | Render dumps in the app (M15 task 6): `dump_hash`, `DumpPlan`, `save_images`, `merge_files` |
| `loader.rs` | `LoadTask`: opens the world, with a `Budget` lowers the radius to fit it (`fit`: saved chunks from region headers), reads the far terrain beyond the detail radius into the grid's block-state table and, for the preview, meshes it (`build_far_mesh`; M8 task 6), reads the selection's blocks and drawable entities (a failed entity read only loses entities, logged), builds `MeshAssets` and, only for the engines in use (`Residency`), meshes blocks and entities and builds the quad grid on a worker thread, or rebuilds from reused blocks (`Reuse`, see "Apply"); progress over a channel; per-stage times in the log; dropping it cancels. `MeshTask` builds an engine's geometry later from the kept world; `residency_plan` decides what to free and build (see "Engine geometry") |
| `world_look.rs` | `WorldLook` (biome blend, unknown blocks) and `UnknownBlocksChoice` (M10, see "World look") |
| `app/live_reload.rs` | Live reload of the shown world (M10 task 7, see "Live reload") |
| `app/move_area.rs` | Re-centring that keeps the overlap (M22 task 1, see "Re-centring"): the move worker and swapping its result in |
| `project.rs` | `ProjectPanel`: instance/world pickers, selection fields, memory budget and estimate, Load/Cancel; `ProjectSettings` (saved) |
| `budget.rs` | Memory budget (M8 task 3, ADR 0020): system RAM (`sysinfo`), budget bytes (Auto = 50 %), per-chunk peak costs per engine, the estimate and the largest radius that fits (`Budget::fit_radius`), `Fitted` (what a load did) |
| `packs.rs` | Resource Packs section: `PackChoice` (saved per instance), `PacksCache` (pack details), the lists and Apply |
| `app/mod.rs` | `AktisApp` (since M9 task 3): the `Session`, the `Screen` shown (Home or Workspace), the open project's state; start-up, saved state (`Saved`), the quit dialog, the per-frame order (loads, residency, shader packs, queue, then the screen) |
| `app/session.rs` | `Session` methods: starting and polling loads, re-centring, uploading and freeing engine geometry, shader-pack builds, reading back the shown image |
| `app/home/mod.rs` | The Home screen (see "Home screen"): the banner with Projects / Minecraft, the bar (New image / New video / Open / Open file, search, mode filter, sort, grid or list), the Continue card, recents as cards or rows with thumbnails (decoded with `image`, a few per frame, reloaded when `thumbnail.png` changes), each project's menu and its actions (Rename and Move to Trash dialogs, Locate…), dropping a project on the window; `HomePrefs` (saved) |
| `app/home/new_project.rs` | The New Project dialog (see "New Project dialog") and Create; its values and rules are in `new_project.rs` |
| `inspect.rs` | Inspect a block (M21 task 5): `pick_block` (the block under a pixel), `info` (id, properties, biome), `override_for` (the winning override), `edit_target` (open or add one) |
| `copy_settings.rs` | Copy settings (M21 task 4): `Group` (label, which modes it applies to, ticked at first), `copy` (only the chosen groups; Render keeps the shader pack), `Dialog` (the dialog's picks) |
| `template.rs` | Project templates (M21 task 3): `dir` (`templates/` in the settings folder), `of` (what a template keeps), `save` (replacing one of the same name), `list` (by name), `copy_scene_files` (sky images into a template or a new project) |
| `new_project.rs` | `NewProject`: per-mode presets, `take_template`, sides clamped for the mode, aspect lock, swap, aspect label, name ("Untitled 2" …), target folder and what stops Create, `build` (the new `ProjectFile`, with "Start from"), `world_sections` for a chosen save, the default location |
| `app/home/library.rs` | Home › Minecraft: install folders (Add folder…, Rescan, Remove), Skins › Download (M16), each instance with its client jar and the resource and shader packs added to it (Forget) |
| `app/workspace/mod.rs` | The workspace (`workspace_ui`: the bar, notes, then the page: Image and Video › Animate dock their panes, `dock.rs`), project notes, fly camera, undo/redo; the menus are in `menus.rs` |
| `app/workspace/dock.rs` | The docked panes (M21 task 7a): `egui_dock`'s tab viewer drawing each `layout::Pane` for the mode |
| `layout.rs` | Workspace layout (M21 task 7a, ADR 0048): `Pane`, the default layout per mode, reopening a closed pane, checking a saved layout, `Layouts` (one per mode, versioned, in `app.ron`) |
| `strings/` | UI text (M21 task 9, see "UI text"): `Lang`, `tr()`, `fill`, the English table `en.rs` and the Chinese one `zh_hans.rs` (M23 task 5) |
| `app/tabs.rs` | Open projects (M21 task 7b, ADR 0049): `Tabs` (order, front, at most 8), `BackProject` (a project in a back tab), parking and restoring the front project, switching, closing, the tabs in the bar |
| `app/workspace/file.rs` | Project snapshots, unsaved changes, New/Open/Save/Save As, opening a path, the title |
| `app/workspace/panels.rs` | The Project panel, the right panel (render, scene, fog, output settings) and Save PNG |
| `app/workspace/header.rs` | The workspace bar: the ΑΚΤΙΣ mark (Home), File, Edit and Window (not on macOS, see "Menus"), name and `•` (or the project tabs, `tabs.rs`), mode, the canvas chip and its popover, Video's fps and length, the engine choice, and Render (Video: Animate / Deliver too) |
| `app/workspace/inspector.rs` | The Inspector (right panel): Camera, Light, Materials, Render, Post tabs; ◆ key toggles in Video projects |
| `app/workspace/materials.rs` | Inspector › Materials (M14): the override list, Add with its search, Remove, the chosen override's fields |
| `autosave.rs` | Autosave timing (`Autosaver`: 30 s while dirty, never the same state twice), the autosave path (`.autosave.toml` in the folder, `untitled.autosave.toml` in the settings folder), writing, deleting, and what can be recovered (newer than the file) |
| `app/recovery.rs` | The autosave tick, the quit question (Save / Don't Save / Cancel), the recovery question (Recover / Discard), an untitled reset at start-up |
| `app/workspace/image.rs` | The Image workspace: Views (with pictures), Variants and Render variants (a batch of still jobs), Render Image (a hidden still job into `renders/`, Stop and Cancel), the Renders strip, showing a render, A/B compare, Export… |
| `view_pictures.rs` | View pictures (M21 task 2): `ViewPictures` (in memory until Save; `add` names `views/NNNN.png`, never reused; `get` reads from the project folder; `write` saves the named ones, copies them on Save As and deletes the others, keeping them for undo; `moved` after Home › Rename) |
| `render_history.rs` | An Image project's renders: `renders/NNNN.png` and `renders/index.toml` (engine, spp, size, time, view, pinned, stopped, tonemapper), keep 20 unpinned, numbering, delete dropped files; companions (`NNNN.exr`, `NNNN_s<digits>.png`, `dumps/NNNN.dump`) go with their render; `can_export` / `export` in any format (M15) |
| `app/workspace/deliver.rs` | Video › Deliver: output presets, format details, ffmpeg, destination, what a render covers, the frame at the playhead and the render queue |
| `app/workspace/viewport.rs` | The viewport: engines at the canvas times the Preview scale, overlays, frame guide, composition guides and safe areas, Key camera, the job's view; `view_area_ui` (Viewport \| Map switch, M18) |
| `app/workspace/video.rs` | Video parts: playback, the transport bar, Camera moves, the Orbit helper, the bottom panel, the render queue (adding jobs to the destination), jobs and encoding |
| `project_dir.rs` | Project folders (M9): picking one (`pick_project`: a file picker on macOS, where `.aktis` is a document package, ADR 0047), finding a picked project (`locate`: folder, its file, or a format-1 file), folder names, Save into a folder (refuses unrelated folders), a format-1 file's folder, the shown name, `thumbnail.png` (box-filtered to 512 px) |
| `recent.rs` | The recent-projects list (`Recents`, up to 50, most recent first) and the Minecraft `Library` (install folders, resource and shader pack lists), both in `app.ron` |
| `project_file.rs` | `ProjectFile`: the project file format (format 2: mode, canvas, views, variants (`Variant`, `variant_jobs`, `variant_label`); reading format 1; sections, clamping, compact writer, atomic write), its load request, `EngineChoice` |
| `output.rs` | `Canvas` (`[canvas]`: sides clamped per mode, lock-aware resizing, swap, aspect label, fitting to the GPU limit, the preview size), `PreviewScale`, `OutputSettings` / `OutputFormat` (`[output]`) |
| `animate.rs` | Rules between base scene, timeline and shown scene: auto-key routing, fly-camera override, Key camera, stopwatches, key navigation, labels and field ranges |
| `playback.rs` | Play/pause and the wall-clock playhead, the engines' frame clock at the playhead, the camera-path overlay data |
| `orbit.rs` | The Orbit helper's values and key generation |
| `job.rs` | What a job run renders (`JobSpec`), frame file names, frames to render, status, time left |
| `ffmpeg.rs` | Finding ffmpeg (bundled first), choosing an encoder it has, the argument list per preset, the encoder child process |
| `queue.rs` | The render queue: jobs as project snapshots, order, status, saved form |
| `job_runner.rs` | Runs one job through the viewport's engines, a slice per UI frame, with a PNG writer thread and the denoiser |
| `history.rs` | Undo/redo: snapshots of the base scene, timeline, canvas, views and variants, one step per finished edit |
| `timeline_panel.rs` | The bottom panel: tab bar, header, dope sheet (ruler, groups, rows, painted keys and icons), the stopwatch-off dialog |
| `viewport.rs` | Schedules and renders the engines at the panel's pixel size and shows the output in egui |
| `updates.rs` | App updates (ADR 0057): `Updates` (the daily check and download on a worker thread, Restart, applying the update on exit), `UpdatePrefs` (saved); see [updates.md](updates.md) |
| `app/updates.rs` | The "Check for updates?" question on Home's first start and the update's status on Home's banner row (Restart to update, Open) |
| `skins.rs` | Player-head skins (M16 task 4) and drawn players' skins (M17): which skins a world's heads and players need, the skin cache, lookups and downloads (`gather`, `Http`), the Download switch (see "Player-head skins") |
| `shader_pack.rs` | Shader packs: `ShaderPackChoice` (saved per instance), `PackWorld` (the loaded world kept on the CPU: blocks, entities, assets, sun and moon; every engine's geometry is meshed from it), the background build (`ShaderPacks::sync` / `poll`, keyed by pack, option values and world version), the Render panel section and image names |
| `pack_options.rs` | The shader-pack options panel (M19 task 1): screens, breadcrumb, profiles, checkboxes, dropdowns and sliders over the built pack's `OptionMenu`; `set_value` and `valid_path` |
| `pt_panel.rs` | Path-tracer controls (view, exposure, samples, bounces, progress, Pause/Restart/Continue), their saved form and the render-time clock |
| `fly.rs` | `FlyCamera`: movement, look and speed, and the orthographic map controls (slide, zoom, orbit, pan); edits `scene.camera` directly |
| `framing.rs` | Frame the loaded area (F, Frame button): the box to frame and the camera that shows it |
| `lens.rs` | Aperture images (M11): `import` into `lens/`, `load` (greyscale = luma × alpha, padded to a square, resampled to 256²), `resolve` against the project folder. `sync_aperture_mask` (Inspector) hands the shown camera's image to the path tracer each frame it changes; an unreadable image is a project note and the lens is round |
| `map_view.rs` | The chunk map (M18 tasks 1–2): `MapView` (tiles as textures, pan, zoom, icons, area outline, hover line, the Radius click and chunk painting), its worker thread (reads and paints tiles), `level_for`, `biome_label`, `chunk_line`, `paint`; see "Chunk map" |
| `focus.rs` | Click to focus (M11): `pick_focus` = the focus distance of the block under a pixel (`BlockGrid::pick` along the pinhole ray, distance along the view direction) |

### Command line

```sh
aktis --jar <client.jar> --world <save folder> [--mod <jar>]... [--pack <path>]... [--radius <chunks>] [--center <x>,<z>] [--far-radius <chunks>] [--memory-budget <GB>] [--shaderpack <path>]
```

| Flag | Default | Meaning |
|---|---|---|
| `--jar` | — | Client jar with the vanilla assets (Prism: `libraries/com/mojang/minecraft/<v>/minecraft-<v>-client.jar`) |
| `--world` | — | Save folder (contains `level.dat`), or a structure file (`.nbt`, `.schem`, `.litematic`, M18 task 4: loaded with its floor, the area flags unused); must be given with `--jar` |
| `--mod` | none | Mod jar whose assets and data go between the jar and the packs (M18 task 6); repeatable, later mods win; needs `--jar`/`--world`. A project uses its instance's mods by itself |
| `--pack` | none | Resource pack (zip or folder) on top of the jar; repeatable, **later packs win**; needs `--jar`/`--world` |
| `--radius` | 8 | Detail radius around the centre; lowered to fit the memory budget |
| `--far-radius` | the panel's | Far-terrain radius in chunks (0–512, 0 = none) |
| `--center` | world spawn | Block `x,z` to centre the selection on |
| `--memory-budget` | the panel's | Memory budget in whole GB for this load (0 = Auto, half of the RAM; up to 4096) |
| `--shaderpack` | none | Shader pack (zip or folder): selects the Shader Pack engine with this pack for the run; works without `--jar`/`--world`; neither is saved |

The command line overrides the saved choices for that run: its world loads instead of the
saved one, with the panel's Y range. It is not remembered, so the next run without arguments
reopens the last world loaded from the panel.

**`aktis render`** (M15 task 11, `cli.rs` `RenderArgs`, `headless.rs`; ADR 0032) renders
without a window; `aktis render --help` prints the full usage:

```sh
aktis render <project> [--spp <n>] [--out <file>] [--set <key>=<value>]... [--frames <a>-<b>] [--seed-offset <n>] [--dump <file>]
aktis render <project> --queue
aktis render <project> --merge <a.dump> <b.dump>... --out <file> [--dump <file>]
```

| Flag | Meaning |
|---|---|
| `<project>` | A project folder (`Name.aktis/`) or project file |
| `--spp` | Path tracer samples (with Adaptive, the most) |
| `--out` | Output file; the extension picks the format (`.png`, `.jpg`, `.exr`; Video also `.mp4`, `.mov`, or an image extension for `<stem>_0001.png`…). Without it an Image project adds a render to `renders/` (history) and a Video project renders to its Deliver destination |
| `--set` | `key=value`: a dotted path into the project file and a TOML value (a bare word is a string), e.g. `camera.yaw=90`; repeatable |
| `--frames` | Video: frames `a` to `b`, numbered from 1 as in the files |
| `--seed-offset` | Path tracer: first sample index, for renders of one image on several machines |
| `--dump` | Path tracer, one frame: keep the finished render's dump at this file |
| `--queue` | Run the project's waiting queue jobs instead |
| `--merge` | Sum dumps of one image (no GPU), save the image to `--out` and optionally the summed dump; tile dumps merge per tile into one image, and `--dump a.dump` then writes `a.t01.dump`… |

It opens its own GPU device (high-performance adapter), loads the project's world and packs
the way the queue does (`Stage::prepare`: world, materials, sky image, shader pack built
synchronously), and runs the same `JobRunner` with progress lines on stderr (each frame;
every 10 % for path-traced stills, of all tiles when tiled: "40 % · tile 2/4 · …"). Exit codes: 0 done, 1 failed (`Failure::Render`), 2 bad
arguments or a missing project (`Failure::Args`).

### Project panel

| Control | Does |
|---|---|
| Instance | Instances from `install::discover()` plus added folders; versions without a client jar are greyed out ("No client jar") |
| Add folder | Native folder dialog (`rfd`); accepts a launcher's data folder, its instances folder or one instance (vanilla, Prism, MultiMC forks, CurseForge, Modrinth App); hover text "A launcher folder or one instance"; remembered |
| Rescan | Re-reads install folders and saves |
| Structure | Only with a structure file open (M18 task 4, ADR 0040; File › Open Structure… or a drop): its file name and Clear (back to the save); once loaded "Sponge v2 · 31 × 18 × 24" (format and size), or "File not found". Choosing a save clears it. The chosen instance's jar loads it |
| Save | Saves of the chosen instance; shows the in-game name and version from `level.dat`. "Open in Minecraft" (warning colour) when the game holds the save's `session.lock` (checked at most every 5 s, `aktis_world::session_locked`); the world is still read, never written. "Made before 1.2: not supported" (warning colour) for a McRegion save (`level.dat` `version` 19132, M22 task 8); saves from 1.2 on load (before 1.13 through the numeric id table, world.md → "Older saves") |
| Resource packs | See "Resource packs" below |
| Biome blend | 0–7 blocks (default 2): the square grass, foliage and water colours are averaged over (see "World look") |
| Unknown | Mark (default) / Hide: blocks without a model show as a magenta-black cube or nothing (hover: "Blocks without a model") |
| Hide caves | On for new projects (M22 task 3): skips faces only sealed caves show (hover: "Skips faces only sealed caves show"; render-core.md → "Hidden caves"). The load seeds the fill with the camera's block, so a camera in a cave keeps it. `[world] hide_caves`; a change enables Apply |
| Live reload | Off by default: reads chunks again when the game saves them (see "Live reload") |
| Mods | Only when the instance has mod jars (M18 task 6): on by default, loads them between the jar and the packs (hover: "37 mod jars"); `[world] mods`. A change enables Apply. The list is read when instances are scanned (start, Add folder, Rescan) |
| Apply | See "Resource packs" below: now also enabled when Biome blend, Unknown or Hide caves differ from the loaded world |
| Floor | Only with a structure, in place of Chunks, Centre, Radius, Far, Height and the estimate (M18 task 4): grass under the structure and 32 blocks around it, on by default (`[world] floor`). Memory stays; a structure over the budget loads whole and warns |
| Chunks | Only with a chunk set from the map (M18 task 2): the number of chunks and Clear (back to Centre and Radius). Centre and Radius are greyed out while a set is chosen |
| Centre | Spawn (default) or Custom block X/Z; "From camera" copies the camera's column |
| Radius | 0–128 chunks (default 8): every block is loaded within it (the former Radius) |
| Far | 0–512 chunks (default 64, 0 = none; M8 task 6): beyond the detail radius the terrain loads as coloured columns that get coarser with distance ([far-terrain.md](far-terrain.md#preview-far-terrain-aktis_renderlodmesh_far-task-6-working)); drawn by the preview, the path tracer and shader packs with Distant Horizons programs. Saved with the app and in project files (`far_radius`) |
| Memory | Auto (half of the RAM, shown in GB) or Custom whole GB (M8 task 3, ADR 0020); saved with the app and in project files (`memory_budget_gb`) |
| Estimate | "289 chunks · ≈ 2.1 GB": chunks in the square and the estimated peak for the engines in use, far terrain included; the tooltip adds the chunks the save has (region headers out to radius 512, cached per world and centre chunk) and the budget. Over budget, a warning names the radius Load will use ("Over budget: loads radius 21 (1849 chunks, ≈ 3.8 GB)"). With a chunk set: the set's chunks and the peak of its saved chunks (`World::saved_chunks`, cached per world and set) plus the far square around it less the set (`Budget::far_around`); over budget it warns "Over the 4.0 GB budget" and loads the whole set |
| Height | Lowest and highest row (default −64 to 319, the full 1.18+ height) |
| Load / Cancel | Starts a background load with the instance's enabled packs; Cancel stops it at the next stage (a chunk read finishes first) |

Loading progress shows in the viewport. When it finishes the world replaces the previous one
(the old world's GPU data is freed first), the camera moves to an overview of the centre
(a structure, M18 task 4: from the south-east, 30° down, far enough that its box fits the
field of view; an orthographic camera's height fits it too; a reopened project keeps its
camera; a structure is never re-centred), the "Loaded" box shows a structure's Size,
and the "Loaded" box lists the centre ("…, … (follows the camera)" when it re-centres, M8
task 9), the detail radius actually loaded (hover: saved chunks and the estimated
peak against the budget), quads ("—" until a mesh was built), Preview ("85 MiB · 4114
draws" or "not loaded"; far terrain included), Far terrain when loaded ("radius 128 · 0.82 M
columns · 0.84 M quads", the quads while the preview holds them), Path tracer (its GPU memory, "not loaded", or "unavailable" if its
upload failed; the preview still works and an error explains why), Shader pack (its
geometry's GPU memory or "not loaded"), the number of resource packs ("vanilla" for none),
Mods when mod jars were loaded (their count; hover: the first 20 file names, then "…", M18
task 6), the
texture array ("1250 × 128 px · 104 MiB", plus ", LabPBR: 900 normal, 1100 specular maps"
when a pack has maps and "(37 scaled down from up to 512 px)" when the cap applied; memory
includes the maps), Unknown when the world has blocks without a model ("3 · marked" or
"3 · hidden"; hover lists their names, M10 task 5) and load time, followed by any pack warnings (left out, no `pack.mcmeta`, made for another game
version) in the warning colour. When the memory budget lowered the radius, "Detail radius
lowered from 64 to 21 to fit the 4.0 GB memory budget." comes first, in the warning colour (also
logged, which is what a queued job shows).

### Resource packs

A collapsible section of the project panel, shown once an instance is chosen. Choices are
saved per instance (`project.packs`, keyed by game folder).

| Control | Does |
|---|---|
| Enabled (top wins) | Enabled packs, highest priority first, like the game's pack screen. ⏶/⏷ move a pack, − disables it. "None: vanilla textures" when empty |
| Available | The instance's `resourcepacks/` (zips and folders with `pack.mcmeta`) plus added packs, sorted by name; + enables a pack on top; ✕ forgets an added pack |
| Add | Zip file… or Folder… (native dialog); the pack is remembered for this instance and enabled on top |
| Rescan | Re-reads `resourcepacks/` and every pack's `pack.mcmeta` |
| Max texture size | 16–512 px (default 128; `project.max_texture_size`, for all instances and also for command-line loads). Textures larger than this are scaled down (ADR 0009). With a world on screen it shows "Up to N MiB per texture map" for its layer count; warns above 256 px |
| Apply | Below the section (M10: outside it, so it stays when the section is closed). Shown when the world on screen was loaded from this instance's jar and the chosen world; enabled when the enabled packs, the texture size or the world look (Biome blend, Unknown, Hide caves) differ from what it was loaded with. Reloads that world (its selection, not the panel's current one) with the new packs and texture size and keeps the camera, without reading chunks again (see below) |

Each pack shows its file or folder name; hover for its description, path and any format note.
A ⚠ in the warning colour marks a pack that is missing, can't be opened (it will be left out)
or was made for another game version (pack formats: `subsystems/assets.md`). Without a world
of this instance on screen the section says "Used on the next Load."

**Apply reuses the blocks.** The world on screen keeps its block grid (`Reuse`: name, centre,
`Arc<BlockGrid>`; at most 8 KiB per stored section, ~20 MiB for radius 8). When the Apply
request reads the same blocks as the shown world (`LoadRequest::same_blocks`: world, radius,
centre, Y range; jar and packs may differ), the worker skips opening the save and only builds
assets, meshes and the quad grid. The "Loaded" box then shows the load time with "(blocks
reused)". Measured on the 26.3 test world (warm disk cache): radius 8 full load 0.15 s,
rebuild 0.11 s; radius 16 0.51 s and 0.38 s. Chunk reading is the smaller part on a fast SSD,
so the gain grows with slow disks, cold caches and big radii. The worker also builds the path tracer's quad
grid after meshing ("Preparing the path tracer…"); both engines are uploaded on load.

### World look (M10)

`world_look.rs`: `WorldLook { biome_blend, unknown_blocks, mobs, armor_stands, players }`
travels in the load request
(`LoadRequest::look`), so Apply rebuilds with it from the reused blocks
(`same_blocks` ignores it). The load builds `BiomeColors` from the stack and the save's
datapacks, hands `BiomeTinting::new(.., biome_blend)` to `MeshAssets::set_biomes`, and sets
`set_unknown_blocks`. The shader-pack engine gets the same tinting with its world
(`ShaderPackEngine::set_biomes`, for the biome uniforms). Saved in project files as
`[world] biome_blend` and `unknown_blocks` (see scene.md → "Project file").

**Entities (M17):** the World section's Mobs, Armor stands and Players checkboxes (Players
off by default) pick which save entities are drawn; paintings, frames and displays always
are. `read_blocks` appends `World::load_players` to `load_entities`' list and keeps all of
them in `Reuse`; the load meshes `WorldLook::shown(&entities)` and keeps that list as
`LoadedWorld::shown_entities` for the engines' `PackWorld`, so a switch is applied by Apply
without reading chunks again. Saved as `[world] mobs`, `armor_stands`, `players`.

### Live reload (M10 task 7, chunk by chunk since M22 task 5)

`app/live_reload.rs`, on while `[world] watch` (Live reload) is set and a world is shown.
Per world version it opens a `RegionWatcher` over the detail area's chunks and, with far
terrain, one over the far square (M22 decision 11; detail chunks filtered out). Every 2 s
(`request_repaint_after`, so it runs while idle) it polls the region headers. Paused while a
load runs, during video renders and while the queue runs (`job_active`); chunks saved
meanwhile are reported at the next poll. A structure (M18 task 4) is watched by its file's
modification time instead: when it changes the whole file loads again, camera kept.

Changed chunks go to a worker thread (`reload`, ADR 0051):

1. Read them into a copy of the grid (`World::reload_chunks`), and changed far chunks into a
   copy of the far terrain (`World::reload_far`).
2. Check a patch is safe, else rebuild whole (`Why`):
   - no new block state or biome (`NewIds`);
   - block entities unchanged in the changed chunks (`BlockEntities`);
   - with Hide caves, a mask to compare with (`NoCaveMask`);
   - at most a quarter of the loaded chunks to re-mesh (`TooManyChunks`).
3. With Hide caves, build the cave mask again whole (seeded at the camera's block) and add
   the chunks whose view changed (`CaveMask::changed_chunks`).
4. Re-mesh the chunks with the ring round them (`mesh_chunks_masked`).
5. Build far geometry for the engines holding it: preview far mesh and path-tracer far field
   when far chunks changed; the shader pack's Distant Horizons mesh also when near chunks
   changed (it covers the detail area).

The main thread then swaps the result in (`apply_reload`), when no engine geometry is being
built (`MeshTask`, shader-pack build) and nothing else holds the kept world:

- the new cave mask into the assets, the new grid and far terrain into the kept world;
- `WorldMesh::replace_chunks`;
- `PreviewRenderer::update_world` (+ `upload_far`), `PathTracer::update_world` (+
  `upload_far`), `ShaderPacks::update_world`; each engine restarts its accumulation.

Otherwise, or when the path tracer's pools can't grow, the world is rebuilt from the new
blocks like Apply (`start_load` with `Reuse`, camera kept, a re-centred world keeps
following the camera). The world version doesn't change on a patch. Tests:
`a_saved_chunk_is_patched_like_a_fresh_mesh`, `unsafe_patches_rebuild_the_world`. Live
reload waits while a move (see "Re-centring") runs, and a move waits for a reload.

### Player-head skins (M16 task 4, ADR 0036)

`skins.rs`. In the load's Assets stage, `gather(grid, entities, downloads(), cache_dir(),
&Http)` finds the skins of the grid's player heads and of the shown players (M17) and hands
them to `MeshAssets::build_for_grid`; heads and players without one show a default skin
(render-core.md → "Heads", "Mobs, armor stands and players").

| Head's profile | Skin |
|---|---|
| `texture` (a pack texture) | Not fetched; drawn from the packs |
| `textures` property (player heads, custom heads) | `https://textures.minecraft.net/texture/<hash>` |
| UUID only | Download on: `sessionserver.mojang.com/session/minecraft/profile/<uuid>`, then its skin |
| Name only | Download on: `api.mojang.com/users/profiles/minecraft/<name>` (names of 1–16 letters, digits, `_`), then as a UUID |
| A drawn player (M17) | Download on: by the player's UUID, as above. Download off: the default skin (lookups aren't cached) |

- **Switch:** Home › Minecraft › Skins › Download, off by default, saved as
  `library.download_skins` and shared by every project; it takes effect on the next load.
  `aktis render` never downloads.
- **Cache:** `<OS cache folder>/Aktis/skins/<hash>.png` (macOS `~/Library/Caches`, Windows
  `%LOCALAPPDATA%`), written atomically, never expired (a texture's URL changes with its
  picture). Cached skins are used with Download off too. Lookups by UUID or name aren't
  cached between loads.
- **Network:** `ureq` with rustls, 5 s per request, at most 1 MiB, 8 at once. Only
  `textures.minecraft.net` URLs are fetched for skins; a response that isn't a 64×64 or
  64×32-shaped PNG is dropped. Failures are logged and the head keeps its default skin.

### Props (M17 task 4, M20 task 6, ADR 0037)

Inspector › Props (`inspector/props.rs`) edits `scene.props` (scene.md → "Props").

| Piece | Detail |
|---|---|
| Add | **Player** / **Armor stand** / **Mob** ▸ Cow, Mooshroom, Pig, Sheep, Chicken, Squid, Glow squid (disabled at 64 props): a prop named after its kind ("Player", "Armor stand", "Cow"…, then "Player 2"…) on the block in the middle of the view (`focus::pick_place` on the centre pixel), else 4 blocks in front of the camera, facing the camera; it becomes the chosen prop |
| List | One selectable row per prop; "No props." when empty |
| Name | Committed when the field loses focus if `valid_prop_name` and not taken ("Name taken" / "Not a valid name" while typing); renames the prop's tracks (`Timeline::rename_prop`) |
| Position, Yaw, parts | Position (three drag boxes, 0.05 blocks), **Place**, Yaw (degrees), Head, Body, Left arm, Right arm, Left leg, Right leg (x, y, z degrees; mobs: Head only); each with its ◆. Edits go through `animate::route_edit`, so they key where a track is on |
| Place | Disabled without a world. While on, a crosshair and "Click to place `<name>`" show; a click on the viewport image stands the prop on top of the block under it (`focus::pick_place`, through `route_edit`, an undo step); the sky changes nothing; Esc or Place again cancels |
| Player | **Skin**: the file name or "Default"; **Choose…** copies a PNG into the project's `skins/` (`skins::import_prop_skin`; an untitled project is saved first; numbered on a name clash) and sets Model from its arm pixels (`skin_is_slim`); **Default** clears it. **Download**: a player name and **Get** (on click only, also with Home › Minecraft › Skins › Download off): `skins::download_by_name` on its own thread (`SkinDownload`), the profile API then the texture host as for heads, copied into `skins/` as `<name>.png`, Model from the profile. **Model**: Classic / Slim |
| Armor stand | Arms, Base plate, Small |
| Mob (M20) | **Variant** (segmented: Temperate / Cold / Warm, or Red / Brown) where the kind has variants; sheep: **Wool** (combo of the 16 dye colours) and **Sheared**; **Baby** |
| Equipment (M20) | Players and armor stands: Head, Chest, Legs, Feet, Main hand, Off hand, each a searchable combo of the world's items (`loader::item_ids`: the stack's `items/` definitions, else `models/item/`; "None" clears; the search text lives in egui memory while the list is open). Without a world, an "Item id" text field. A `leather_` item gets a **Dye** checkbox and a colour button. Not animatable |
| Delete | Removes the prop and its tracks (`Timeline::remove_prop`) |

- **Skins and items in the texture array:** a load reads the skin files the props name
  (`loader::prop_assets`, from the project folder) into `Skins::insert_prop_skin`, and
  loads the models of the items players and stands hold or wear on the head (armour is
  always loaded; mob props have no equipment). When props name a skin or item the shown
  world lacks (`PropAssets::covers`), `maybe_reload_prop_assets` reloads with the same
  blocks (Apply's path), keeping the camera; not while loading, playing or rendering jobs.
  `aktis render` loads the job's prop skins and items with its world.
- **Engines:** `install_world` gives the preview and the path tracer `PackWorld::prop_source()`;
  the shader-pack engine gets it when its build is picked up (`ShaderPacks::poll`,
  `build_now`). `aktis render` does the same for its engines. `PackWorld::assets` is an
  `Arc<MeshAssets>` shared with the sources.
- The dope sheet shows one group per prop, mobs with position, yaw and head only
  (animation.md).

### Gizmo (M20 task 6)

The selected prop's move gizmo, painted by egui over the viewport image (`gizmo.rs` for the
maths, `viewport.rs` → `gizmo_ui`), so it shows in every engine and never in saved images.

| Piece | Detail |
|---|---|
| When | Inspector › Props is open, a prop is selected, the camera is perspective or orthographic (`gizmo::rig`), and neither Pick (focus) nor Place is on |
| Shape | Three arrows from the prop's feet along +x, +y, +z (`theme::AXES`) and a horizontal yaw ring (`theme::WARN`), 12 % of the image height long at the prop (`gizmo::world_size`); the hovered or dragged handle is drawn thicker, an arrow in `INK` |
| Hit | Within 6 points of an arrow, then of the ring (`gizmo::hit`) |
| Arrow drag | The prop moves along that axis to where the mouse ray passes closest to it (`axis_param`); the amount moved snaps to 1/16 block, Shift: whole blocks, so a prop off the grid stays off it |
| Ring drag | The prop turns by the change of the mouse's angle round its feet on the horizontal plane (`ring_yaw`); snaps to 1°, Shift: 15° |
| Edits | Each frame of a drag goes through `animate::route_edit` (keyed where the stopwatch is on); the history takes the whole drag as one undo step (it records once the mouse is up). Left drags only; mouse look stays on the right button |
| Checked | `gizmo::tests` (no gizmo for fisheye, shape and hits, snapped arrow drags, an off-grid prop keeping its offset, ring turns with Shift) |

### Saved state

eframe storage (macOS `~/Library/Application Support/Aktis/app.ron`, Windows
`%APPDATA%\Aktis\data\app.ron`), key `aktis`, written every 30 s and on exit:

| Field | Content |
|---|---|
| `library` | The Minecraft library (M9): `extra_dirs` (install folders added with "Add folder…"), `packs` (per game folder: `enabled`, highest priority first, and `added` resource packs), `shader_packs` (per game folder: `selected` pack and `added` packs), `download_skins` (M16, default off). Saved state from before M9 has none; it's filled once from the old `project.extra_dirs`, `project.packs` and `shader_packs`, which are read but no longer written |
| `recent` | Recent projects (M9), most recent first, up to 50: path (project folder or older file), name, mode, canvas, fps and duration (Video), world folder name, last opened or saved (Unix seconds) |
| `mode`, `views` | The open project's mode and an Image project's views |
| `home` | Home's `view` (`Grid` or `List`) and `sort` (`LastOpened` or `Name`) |
| `reduce_motion` | Edit › Reduce motion; missing = `false` |
| `updates` | App updates (ADR 0057): `check` (`None` until the first-start question is answered, then `Some(true/false)`), `channel` (`Stable`/`Beta`; missing = the running version's), `last_check` (Unix seconds); missing = ask |
| `lang` | M21 task 9: the UI's language (`En`, or `ZhHans` since M23 task 5); missing = English |
| `layouts` | M21 task 7a: the docked workspace's layout per mode (`image`, `video`; `egui_dock` trees) and `version`; missing or another version = the default layouts (see "Workspace layout") |
| `autosave_era` | `true` from M9 task 9 on: the session's scene, timeline, canvas and output are no longer restored at start-up (the project file is). Missing in older state, whose untitled session is restored once |
| `new_project_location` | Where the New Project dialog last created a project; missing = `~/Aktis Projects` |
| `project.instance` / `world` | Chosen game folder and save folder |
| `project.selection` | Centre, radius, min/max Y |
| `project.reopen` | A world from the panel was shown at exit |
| `project.max_texture_size` | Texture layer cap in px (default 128; clamped on use) |
| `scene` | Camera, sun, sky, fog |
| `speed` | Fly speed |
| `engine` | Selected engine (`Preview`, `PathTracer` or `ShaderPack`; not changed by `--shaderpack`) |
| `path_tracer` | View, samples target, bounces (clamped on load: 1–1 048 576 spp, 0–32 bounces), `pbr` (default true when missing) |
| `denoise` | `enabled`, `auto`, `show_denoised` (all default true when missing) |
| `timeline` | The timeline being edited (`[timeline]` form) |
| `output` | Output settings (`[output]` form) |
| `project_path` | The open project file (a folder's `project.aktis.toml`, or an older single file); missing = untitled |
| `world_override` | The open project's `[world]` and `[packs]` when its world couldn't be loaded |
| `playhead` | Playhead time in seconds (snapped to a frame on start) |
| `timeline_panel` | Bottom panel open/collapsed, tab, collapsed groups, zoom (`view`), Loop |
| `canvas` | The open project's canvas (M9 task 6; missing in older state, which takes the open project file's) |
| `preview_scale` | `Quarter`, `Half` or `Full` (see "Canvas"); replaces `render_size`, which is ignored |
| `guides` | `composition` (`Off`, `Thirds`, `Golden`, `Centre`) and `safe_areas` (see "Canvas") |
| `ffmpeg_path` | The ffmpeg chosen with "Choose…"; missing = search automatically |
| `queue` | The render queue as last shown (see "Render queue"): an untitled project's, or the open project's (whose `queue.toml` wins when the app starts) |

On start without arguments, the open project (`project_path`) is read from its file and
opened, world included; the session's scene, timeline, canvas and output in `app.ron` are
ignored since M9 task 9 (unsaved changes come back through the autosave; see "Autosave and
recovery"). Without a project, if `reopen` is set and the instance (with its client jar) and
the save still exist, the Project panel's world is loaded again.

eframe writes the state with `ron::ser::to_string` and reads it with `ron::from_str`; if it
doesn't decode, eframe logs that only at debug level and the app starts with defaults for
everything. `saved_state_round_trips_through_ron` guards this. (Until the fix in
[Unreleased] the timeline's `in`/`out` never decoded, so no saved state was ever restored.)

### Menus

File, Edit and Window (M7 task 3; Window since M21 task 7a) sit in the workspace bar on
Windows and Linux. On macOS (M23 task 6) they are in the system menu bar instead, built
with `muda`, and the workspace bar has none. Both kinds run the same `MenuAction`s
(`app/workspace/menus.rs`).

| Menu | Items |
|---|---|
| Aktis (macOS only) | About Aktis, Hide Aktis ⌘H, Hide Others ⌥⌘H, Show All, Quit Aktis ⌘Q |
| File | See "Project files" |
| Edit | Undo ⌘Z, Redo ⇧⌘Z, Reduce motion, Language › English / 简体中文, Updates › Check Now / Check automatically / Beta versions / Restart to Update (ADR 0057; greyed in builds that don't update, Restart only when an update is ready) |
| Window | Minimize ⌘M (macOS only), the closable panes (checked when open), Reset Layout |

- **Greyed (macOS):** on Home, Home, Open Structure…, Copy Settings From…, Save as
  Template…, Undo, Redo and Window's panes; New, Open and Save work everywhere, as their
  shortcuts always have. Window's panes also on Deliver (not docked).
- **Shortcuts (macOS):** the menu takes ⌘N, ⌘O, ⌘S, ⇧⌘S, ⌘Z and ⇧⌘Z before egui sees them
  and runs the item. While a text field is being typed in, Undo and Redo are enabled and
  go back to the field as its own ⌘Z / ⇧⌘Z. There are no Cut, Copy, Paste or Select All
  items, so those keys still reach text fields.
- **Quit Aktis** closes the window, so a running queue and unsaved changes are asked
  about as for the close button (not AppKit's immediate quit).
- **While a dialog is open** only Quit, Reduce motion and Language run.
- The menu bar shows the state of each frame (`MenuState`); only changed items are
  updated, and it is rebuilt when the language changes.

### Opening from Finder (M23 task 4, ADR 0047)

On macOS, double-clicking a `.aktis` package (or choosing Open With › Aktis) opens it:

- `main` installs `open_documents` before the event loop. At
  `NSApplicationWillFinishLaunchingNotification` (AppKit's own handlers are in place) it
  sets an Apple-event handler for "open documents" (`aevt`/`odoc`) in place of AppKit's;
  winit's delegate is left alone. The handler queues each file URL's path and wakes the UI.
- **Launched by a double-click:** the event arrives while the app finishes launching, so
  start-up skips reopening the last project and the queued project opens on the first
  frame.
- **Already running:** each project opens in a new tab, or its tab comes to the front
  (`ReplaceProject::OpenPath`, as dropping it on the window); nothing is asked. Not while a
  render runs (a note says so).
- Other systems: nothing (a project is a plain folder there).

### Project files

A File menu (M7 task 3; project folders since M9 task 2; on macOS in the menu bar since
M23 task 6, see "Menus"). The format and the
folder layout are in [scene.md → Project file](scene.md#project-file) and
[Project format 2](scene.md#project-format-2-m9).

| Item | Shortcut | Does |
|---|---|---|
| Home | — | Shows the Home screen (see "Home screen"); the project stays open, with its world, and Continue returns to it |
| New… | Cmd/Ctrl-N | Opens the New Project dialog on the open project's mode (see "New Project dialog"); Home's New Image / New Video open it on that mode. Create opens the project in a new tab (see "Open projects") |
| Open… | Cmd/Ctrl-O | Picks a project folder (`<Name>.aktis`) and opens it in a new tab, or switches to its tab when it's already open (see "Open projects"); a folder without `project.aktis.toml` is refused ("… is not an Aktis project folder"). On macOS (M21 task 8, ADR 0047) it's a file picker for `aktis` packages or the `project.aktis.toml` inside a folder (`project_dir::pick_project`), as are Home › Locate… and Copy Settings' Open… |
| Open File… | — | Picks a `.toml` file: an older single-file project, or the `project.aktis.toml` inside a project folder (which opens that folder) |
| Open Structure… | — | Picks a `.nbt`, `.schem` or `.litematic` file and makes it the open project's world, like choosing a save (M18 task 4, ADR 0040): it loads with the Project panel's instance (without one, a note asks for it) and the camera frames it. Not an undo step, as choosing a save isn't |
| Save | Cmd/Ctrl-S | Writes the open project folder; Save As when untitled. An older single file `name.aktis.toml` is saved as the folder `name.aktis/` beside it (`name 2.aktis/` … when that name is taken by another folder) and the file is left alone; a note says so |
| Save As… | Shift-Cmd/Ctrl-S | Asks for a name and place, then writes the folder `<name>.aktis` there (a `.toml` or `.aktis.toml` ending is dropped). An existing project folder is overwritten (the dialog asks first); an existing folder that isn't empty and isn't a project folder is refused |
| Copy Settings From… | — | Copies chosen groups of settings from another project (M21 task 4, see "Copy settings") |
| Save as Template… | — | Saves the open project's settings as a template (M21 task 3, see "Templates") |

- **Writing a folder:** creates it if needed, writes `project.aktis.toml` (through a
  `.tmp` file), then `thumbnail.png` from the image the viewport shows for the selected
  engine (read back from the GPU, longest side 512 px; skipped while a job holds the
  engines or nothing is rendered, keeping the old one). `renders/`, `exports/`, `queue.toml`
  and `.autosave.toml` are Planned (tasks 7–9). Each open and save puts the project first in
  the recent-projects list (see "Saved state").
- **Mode:** chosen in the New Project dialog; Save As keeps it. File shortcuts (Cmd/Ctrl-N, -O, -S, Shift-Cmd/Ctrl-S) work on Home too. An Image project has no
  timeline or output settings (they're dropped when an older file opens as Image); its
  views are saved.
- **Title:** `Castle • — Aktis` for a project folder, `flyover.aktis.toml • — Aktis` for an
  older single file, or `Untitled — Aktis`; `•` = unsaved changes.
  A saved project has unsaved changes when the current state written as a project differs
  from what was last opened or saved (moving the camera counts: it is in the file). An
  untitled project has them only when its timeline has keys.
- **New and Open** ask "Save changes to …?" (Save / Don't Save / Cancel) when there are
  unsaved changes; Save on an untitled project asks for a file first and Cancel there
  cancels New/Open. Quitting asks too (since M9 task 9; see "Autosave and recovery").
- **What Save writes** for `[world]` and `[packs]`: the open project's world when it
  couldn't be loaded (until a world is loaded from the panel), else the world being loaded,
  else the world on screen, else the Project panel's choices. `game_folder` is the panel's
  instance whose client jar matches. Engine view settings (path-tracer view, denoise auto /
  show denoised) stay in `app.ron`. Files are written to `<file>.tmp` and renamed.
- **Open** takes the scene, timeline, output and engine settings (`--shaderpack` no longer
  applies), sets the Project panel to the file's instance, world, selection, texture cap and
  packs (packs outside the instance's `resourcepacks/` are added to its list) and the
  instance's shader pack. When the jar and the save exist it loads the world, keeping the
  file's camera, even if the instance isn't listed in the panel; when that world is already
  on screen with the same packs and selection, it isn't loaded again. Otherwise the world
  on screen stays and notes under the menu name what's missing:

  | Note | When |
  |---|---|
  | "Client jar not found: …" / "The project names no client jar." | `[world] jar` missing on disk / empty |
  | "World not found: …" / "The project names no world." | No `level.dat` in `[world] save` / empty |
  | "Minecraft instance not found in the Project panel: …" | `game_folder` isn't a scanned instance (the world still loads if jar and save exist) |
  | "Shader pack not found: …" | `[engine] shader_pack` missing on disk |

  Missing resource packs are reported by the load as before. Read and write errors show
  as red notes. "Dismiss" clears the notes.

### Timeline panel

The bottom panel (M7 task 5a; design in [animation.md](animation.md#timeline-panel)). A tab
bar with a collapse arrow and the **Timeline** and **Render queue** tabs (the queue tab holds
the render queue, see "Render queue"). Collapsed, only the tab bar shows. In Video projects
(M9 task 7) only the Timeline tab is there (the queue is on Deliver), and Play, Loop, time,
frame and Orbit… are in the transport bar and Camera moves instead of the header.

**Base and shown scene.** The app keeps the base scene (`scene`, saved in projects and the
session) and the timeline. The viewport, Save PNG and the Camera/Sun/Fog panels show
`timeline.scene_at(base, playhead)` with the fly camera's override on top. An edit in those
panels or in a value field sets a key at the playhead when the property's stopwatch is on,
else changes the base (`animate::route_edit`).

**Header:** time (`mm:ss.ff`), frame (drag to scrub), fps (24/25/30/60; keys stay in
seconds, the playhead snaps), duration (an out point at the end follows it), in and out (in
seconds, frame steps). On the right (M20) a **Dope sheet / Graph** segmented control
switches the key area between the dope sheet and the graph editor (saved with the panel).

**Dope sheet:**

| Part | Does |
|---|---|
| Ruler | Labelled ticks at least 70 px apart, frame ticks when frames are 6 px apart, in/out shading, the playhead (blue). Click or drag to move the playhead (snapped to frames) |
| Group rows | Camera, Sun, Sky, Clouds, Weather, Night, Fog, Water, Block light, Clip, Light groups and Render (M20 added the missing Weather, Block light and Light groups groups, plus Night and Render), then one group per material override target (rows Emission, Smoothness, Metalness, IOR, Subsurface: the fields that override sets) and one per prop; each with a disclosure arrow (all but Camera start collapsed) and every child's keys as small grey marks. Fog layers and gradient stops are rows of Fog and Sky ("Layer 1 height", "Stop 2 colour") |
| Property rows | Stopwatch (filled = animated), name, value fields at the playhead (three for position, Look at and fog colour, which also has a colour button), then ◀ ◆ ▶ |
| Keys | Painted per mode: step ■, linear ◆, smooth ●, ease ⧗, Bézier (M20) a dot on a short bar; yellow on an enabled track, dark grey on a disabled one |
| Scrolling | Vertical: the property list. Horizontal: pans time. Cmd/Ctrl + scroll: zooms around the pointer |

| Control | Does |
|---|---|
| Stopwatch on | Animates the value; adds a key at the playhead with the shown value unless the track has keys (Look at: 16 blocks ahead of the camera) |
| Stopwatch off | No keys: stops at once. With keys: "Delete N keys of Group › Name?" (Delete keys / Cancel); the value at the playhead becomes the base |
| ◆ | Removes the key within half a frame of the playhead, or adds one; disabled while the stopwatch is off |
| ◀ ▶ | Playhead to the previous/next key (more than half a frame away); disabled when there is none |
| Value fields | Drag or type; yaw and pitch are greyed out while Look at has keys |

Key editing (M7 task 5b):

| Action | Does |
|---|---|
| Click a key | Selects it (a ring shows the selection); Shift-click adds or removes it |
| Click empty key space | Clears the selection (not with Shift) |
| Drag from empty key space | Box selection across rows (Shift adds) |
| Drag a key | Moves the selected keys; the grabbed key snaps to frames (Alt: free), nothing goes before 0, keys landed on are replaced |
| Group-row mark | Stands for every child key at that time: click selects them all, drag moves them |
| Right-click a key | Mode (Step, Linear, Smooth, Ease in and out, Bézier; Bézier not for position keys) for the selected keys; Constant speed for position keys (the mode is greyed out while it's on) |
| Delete / Backspace | Removes the selected keys (the stopwatch stays on) |
| Escape | Clears the selection |
| Cmd/Ctrl-C | Copies the selected keys to the system clipboard as text (`# aktis keys 1` + TOML) |
| Cmd/Ctrl-V | Pastes clipboard keys with the earliest at the playhead's frame, onto the same properties (stopwatches turned on); the pasted keys become the selection |

Shortcuts work while the Timeline tab is open and no text field has the keyboard. A drag
rebuilds the timeline from where it started every frame, so keys never drift.

**Fly camera.** Flying changes the shown camera. Camera values the timeline animates
(position when its stopwatch is on; yaw and pitch when theirs is on or Look at has keys)
go to a temporary override; the rest go to the base, so without camera tracks flying works
as before. While the override differs from the timeline, the viewport shows "Camera not
keyed" with **Key camera**, which keys position, yaw and pitch at the playhead (position
only with Look at), turning their stopwatches on. Moving the playhead, New and Open drop
the override. Opening a project puts the playhead at its in point; New at 0.

Icons (arrows, stopwatch, ◀ ◆ ▶) are painted, not font glyphs, because the default fonts
lack some of them.

**Samples (M20).** Render › Samples is the `engine.spp` track. It isn't a scene value, so
the panel handles it itself: the value field and ◆ read and write the path tracer's target
spp, turning its stopwatch off with keys sets the target to the value at the playhead, and
in a Video project the target follows the track at the playhead while no job runs
(`sync_animated_spp`). Moving the Inspector's Samples slider keys it when the stopwatch is on.

### Graph editor

The Timeline tab's second view (M20 task 1, ADR 0044; code `timeline_panel/graph.rs`). The
property list stays on the left; the key area becomes a graph over the same time axis
(ruler, zoom and pan as in the dope sheet).

| Part | Does |
|---|---|
| Curves | Every keyed track of the listed rows; clicking a property name shows only it (Shift adds, clicking the only picked name again shows all). Scalars cycle yellow, purple and teal; vectors draw x, y, z in red, green, blue (`theme::CURVES`). Angles show unwrapped. Disabled tracks are faded |
| Value axis | Fits the shown curves, their keys and the selected keys' handles; grid lines on round numbers with labels. It stays fixed during a drag |
| Keys | Dots; click, Shift-click and box drag select (shared with the dope sheet) |
| Handles | Shown on selected keys: a line and a dot per side, where the segment can be shaped (not at the ends' outer side or next to a step segment) |
| Read only | The camera position (x, y, z; its path has no handles) and disabled tracks |

| Action | Does |
|---|---|
| Drag a key | Moves the selected keys in time (snapped to frames, Alt: free) and the grabbed track's selected keys in value |
| Drag a handle | Shapes the segment; the key turns Bézier with handles from its current curve, so nothing jumps. Aligned: the opposite handle keeps the same slope (and that segment turns Bézier too). Alt: moves one side only. A handle can't cross its key; one longer than the segment is shortened when evaluated |
| Right-click | The mode menu for the selected keys, as in the dope sheet |
| Delete, copy, paste, Escape | As in the dope sheet (paste keeps handles) |

"No keys" shows when nothing is keyed. Drags rebuild the timeline from where they started,
and each finished drag is one undo step.

### Undo and redo

An Edit menu next to File (M7 task 5c; in the macOS menu bar since M23 task 6, see "Menus"):

| Item | Shortcut | Does |
|---|---|---|
| Undo | Cmd/Ctrl-Z | Goes back one step; greyed out when there is none |
| Redo | Shift-Cmd/Ctrl-Z | Goes forward one step; greyed out when there is none |
| Reduce motion | | A check: turns the UI's animations off (see "Motion") |
| Language | | English or 简体中文 (M23 task 5, see "UI text") |

- **What a step holds:** the base scene, the whole timeline (keys, stopwatches, modes,
  fps, duration, in/out), the canvas (M9 task 6) and an Image project's views with their
  picture names (M21 task 2) and variants (M21 task 1). Not the playhead (clamped to the
  duration after a step), the selection (keys that are gone drop out of it), engine, output
  or world settings.
- **When a step is made** (`history.rs`): once per frame the app compares the scene,
  timeline and canvas with the last recorded state. A difference becomes one step when it is
  *settled*: no mouse button held and no text field being typed in. So a key drag, a
  slider pull or a frame scrub is one step, and every edit site is covered without its own
  record call. Undo while an edit isn't recorded yet undoes that edit.
- **Not steps:** fly-camera movement, the orthographic scroll zoom included (taken into
  the recorded state as it happens; Key camera, F and keys 1–5 are steps). A world load that moves the camera is a step.
- **Limits:** 100 steps; the oldest is dropped. A new edit clears Redo. New and Open clear
  the history; Save doesn't. It isn't saved between runs.
- **Shortcuts** are left to a text field that has the keyboard (its own text undo), and do
  nothing while a mouse button is held or the "Save changes?" dialog is open. Undo and Redo
  drop the fly camera's override, like moving the playhead.

### Playback

M7 task 6; design in [animation.md](animation.md#playback).

| Control | Does |
|---|---|
| ▶ / ‖ (header), K | Play/Pause. Play starts at the playhead, or at in when the playhead is outside in/out or on the last frame; disabled when in = out. K works anywhere unless a text field has the keyboard (Space is the fly camera's) |
| Loop (header) | Past the last frame before out, wrap to in; off: stop on that last frame. Saved with the panel layout in `app.ron`, not in the project |

- **Timing** (`playback::Playback`, unit tested): the exact time runs on with the wall clock
  (`Instant` between frames, at most 0.25 s per frame after a stall) and the playhead is the
  frame that time is in, so slow frames skip frames instead of slowing down. Moving the
  playhead while playing continues from there. New and Open stop playback.
- **Camera:** every frame the playhead moves, the fly camera's override is dropped (camera
  values without keys can still be flown). Edits while playing auto-key at the moving
  playhead as usual.
- **Engines:** the viewport always passes the playhead's clock
  (`FrameClock::animation(frame, fps)`), playing or not, so a shader pack shows its waves
  and clouds at the playhead's time and the path tracer the frame's own noise (frame 0 =
  the still seed). Playing counts as camera movement for the scheduler: the path tracer
  shows the preview and accumulates once playback stops.
- **Path overlay:** with the Preview engine selected and the Timeline tab open, the preview
  draws the camera path (one point per frame from the first position key to the last; 1-px
  line, hidden behind blocks), a 7-px dot per position key and the key at the playhead in
  blue (`aktis_render::path_overlay`). Not when the preview stands in for the path tracer.
  Save PNG renders the preview again without it.
- **Frame guide:** when the canvas's aspect differs from the viewport's by more than 0.5 %,
  the area outside the fitted image is darkened and the image outlined (egui paint, never
  in saved images), for every engine.

### Canvas

The project's image size (`[canvas]`, M9 task 6; before that the Output section's
resolution, M7 task 8). Renders and jobs always use the whole canvas; the viewport shows it
fitted, with the frame guide around it.

**Canvas chip** in the header (`3840 × 2160`): a popover (stays open until a click
outside; greyed while a job runs):

| Control | Does |
|---|---|
| Presets | The mode's presets, as in the New Project dialog |
| Width × height | Image 16–65 536 px, odd sides kept (M22 task 7: the path tracer renders past the GPU in tiles and streams PNG and EXR; JPEG stops at 16 384); Video 16–16 384 px, rounded up to even (H.264/H.265 need even sides) |
| Lock | Keep the aspect: the other side follows (not saved) |
| Swap | Swap width and height |
| Notes | "Aspect 16:9"; past the GPU's `max_texture_dimension_2d`, "renders at …" (the largest even size with the same aspect, `Canvas::fitted`; not with the path tracer, which renders full size in tiles, M15 task 9); "The vertical field of view stays: a wider canvas shows more at the sides." |

- **Undo:** a canvas change is one step (a drag or a typed value counts once; see "Undo and
  redo"). `camera.fov_y` is vertical, so it never changes with the canvas.
- **Viewport section** in the right panel (replaces the Output section's Render size):

  | Control | Does |
  |---|---|
  | Preview scale | 25 % / 50 % / 100 % (default): the viewport's engines render at that fraction of the fitted canvas (`Canvas::preview_size`), shown scaled to fit; smaller is faster. Saved in `app.ron`, not in projects. The old Render size = Viewport (rendering at the panel's own pixel size) is gone |
  | Guides | Off (default) / Rule of thirds / Golden ratio (0.382, 0.618) / Centre cross: 1-px lines over the canvas frame |
  | Safe areas | Video only: action safe 93 % and title safe 90 % (EBU R 95), drawn in amber |

  Guides are egui paint, never in saved images; saved as `guides` in `app.ron`.
- **Output settings** (Video projects only) are on the Deliver page (see "Video workspace"
  and "Video encoding").
- **Display** (`viewport::display`): the image is drawn at 1:1 with nearest filtering when
  its pixels match the screen, else scaled with linear filtering.
- The path tracer accumulates, and the denoiser runs, at the preview size. The preview's
  path overlay is drawn into the image, so it scales with it; the text overlays stay on the
  viewport.
- **Save PNG…** saves what is shown: the canvas at 100 %, smaller at 25 % or 50 %.

### Render queue

M7 tasks 9a (one job), 9b (the queue) and 10 (video, see "Video encoding"); design in
[animation.md](animation.md#render-queue).

| Control (Render queue tab; Video › Deliver since M9 task 7) | Does |
|---|---|
| Add animation… | With a destination (Deliver: the chosen place or the project's `exports/` folder) no dialog: the job writes there (see "Video workspace"). Otherwise, with a video format: a save dialog for the video (`<name>.mp4` / `.mov`); frames go to `<video name>_frames/` next to it. Else picks a folder (remembered in `[output] path`) and queues a snapshot of the project; frames in to out go to `<name>_0001.png`… (numbered from the frame index + 1, 4 digits or more; `<name>` = the project file's name, else the world's, made file-safe). If frames with those names exist: "N frames are already there" with **Replace** (render every frame again), **Keep** (render only the missing ones) or Cancel. Disabled when in = out |
| Add still… | Save dialog (suggests `<name>_<frame>.png`; it asks about replacing the file), then queues the frame at the playhead |
| Start | Runs the Queued and Interrupted jobs from the top. Disabled while a load runs or nothing waits |
| Cancel | (while running) Stops the running or loading job and the queue; frames written stay |
| Clear finished | Removes the Done jobs |

**Job list** (a grid): name, kind, frames (`31–60 (30)` or `frame 46`), engine, output size,
output path, status, actions. The running job shows a bar with status, n / N and time left
(elapsed on hover); others show their status (Queued, Loading, Rendering, Paused, Done,
Failed with the error on hover, Cancelled, Interrupted; finished ones with the frames
written). The latest failure's message shows under the list.

| Row action | Does |
|---|---|
| Pause / Resume | The running job (as in task 9a) |
| ⏶ ⏷ | Reorder; the running job and its place stay put |
| Duplicate | A queued copy right below (it resumes over what's on disk) |
| Run again | Done, Failed or Cancelled → Queued; its run skips frames on disk (then encodes, for a video) |
| Encode again | Failed or Cancelled video jobs: runs only ffmpeg over the frames on disk (no world load) |
| Open as project | Loads the snapshot into the editor as an untitled project (asking about unsaved changes first); disabled while the queue runs |
| Remove | Not for the running job |

- **Snapshot** (`queue::QueuedJob`): at Add, the whole project in the `*.aktis.toml`
  format (world, selection, packs, texture cap, engine and its settings, base scene,
  timeline, output) plus kind, the still's frame, target, Replace, status and frames
  written. Later edits don't change it. The fly camera's unkeyed moves aren't in it. Since
  M9 task 2 a snapshot is format-2 text written as a Video project whatever the editor's
  mode (`ProjectFile::for_job`), so the timeline and output always go with the job;
  format-1 snapshots from 0.1.0 read as Video projects (`ProjectFile::from_job_toml`). When it
  runs, `job::JobSpec` is made from it: engine, path-tracer spp/bounces/PBR and Denoise,
  scene, timeline, frames, output size (fitted to the GPU, except for the path tracer, which
  tiles: M15 task 9), target, and whether to skip frames on disk.
- **Between jobs** (`app/workspace/video.rs`, once per UI frame, whichever screen is shown): if the job's world, selection, packs or
  texture cap differ from what's on screen (`queue::needs_load`), the queue loads them (the
  normal background load, keeping the editor's camera; status Loading); a failed load or a
  missing jar or world fails the job. A shader-pack job then builds its pack for that world
  and waits (`ShaderPacks::ready_for`); no pack named or a failed build fails the job. A
  failed job doesn't stop the queue. When the queue stops (no waiting jobs, or Cancel), the
  editor's world is loaded back if a job changed it and the editor's shader pack is used
  again. Meanwhile the world on screen is the job's (Save would write it).
- **Resume:** each run skips frames whose PNG exists, unless the job was added with
  Replace (only its first run replaces). PNGs are written to `<file>.part` and renamed, so
  a frame cut off by a crash never counts as written. A shader pack warms up again after a
  skipped stretch.
- **Saved** per project (M9 task 7) as `queue.toml` in the project folder: jobs, status,
  frames written. It's written whenever jobs are added, removed, reordered or change status,
  progress at most every 2 s, and when the app saves its state (every 30 s and on quit);
  an empty queue removes the file. Opening a project reads its queue (none for an older
  single file); an untitled project's queue lives in `app.ron` and goes into the folder on
  its first Save. An untitled project with jobs counts as unsaved. 0.1.0 kept one queue in
  `app.ron`: the first start hands it to the open project. Jobs that were loading,
  rendering or paused when the app closed come back **Interrupted**; nothing starts until
  Start.
- **Quitting** while the queue runs asks "Stop rendering and quit?" (Quit / Cancel). Quit
  dumps a path-traced frame in progress (see "Render dumps"), stops the job as Interrupted,
  waits for the writer and closes; the queue is saved.
- **Render dumps** (M15 task 6, `dumps.rs`, ADR 0032): path-traced jobs of a saved project
  carry a `DumpPlan`. The frame in progress is dumped every Render › **Dump every** minutes
  (`[engine] dump_every`, default 10, 0 = only on Stop and quit) to
  `<project>/dumps/<frame file stem>.dump`, on the writer thread. When a frame starts and its
  dump matches (project hash, frame, size, a single range from the job's seed offset, no more
  samples than the target), the engine loads it and goes on; a dump already at the target
  finishes the frame at once. A finished frame's dump is deleted, unless the plan keeps it
  (`aktis render --dump`). So Start after an Interrupted job loses at most the minutes since
  the last dump.

- **Running** (`job_runner::JobRunner`, on the UI thread, at most 50 ms of GPU work per UI
  frame; each render waits for the GPU before the next, so a slice never queues work ahead
  of it): per frame the engine is reset, then rendered: the preview once; the path tracer
  (path view, the job's settings; the panel's are restored afterwards) pass after pass
  until its spp; a shader pack once, after 16 warm-up renders before the job's first frame,
  so consecutive frames get the previous frame's matrices (TAA, motion blur). The image is
  read back (tonemapped RGBA8) and a writer thread encodes the file while the next frame
  renders; at most 2 frames wait. With Denoise (builds with OIDN) the path tracer's
  radiance goes to a denoiser worker, one frame at a time (it skips older queued inputs),
  and the writer tonemaps the result like the path tracer's display. With Temporal
  (`JobSpec::wants_temporal`: a denoised path-traced animation; M20 task 5, ADR 0045) the
  job turns the path tracer's depth feature on for its run, keeps each frame's albedo,
  normal, depth and camera beside the denoiser input, and blends the denoised frame with
  the previous one (`aktis_pt::temporal::TemporalDenoiser`, on the UI thread when the
  denoiser answers) before it is written; the EXR's `noisy` layer stays the raw image. The
  history starts over at the first frame and after a gap (frames a resume skipped); tiled
  jobs aren't blended (logged). Checked by `temporal_denoising_lowers_frame_to_frame_flicker`
  (`job_runner/tests.rs`, GPU and OIDN builds): a slow pan over a handmade textured floor
  at 2 spp, the mean frame-to-frame difference at least halved (7.9 → 2.5 on Metal). Formats (M15 task 1,
  `JobSpec::output: FrameOutput`): PNG, PNG 16-bit, JPEG or EXR (`aktis_render::export`).
  A JPEG job with a side over 16 384 px writes PNG instead (a `.jpg` file target becomes
  `.png`; `aktis render` reports the PNG) and logs why (M22 task 7, `JobSpec::jpeg_to_png`).
  The path tracer's radiance is read back instead of the RGBA8 texture when the frame is
  denoised, the format keeps more than 8 bits, or the job writes an EXR copy; EXR frames
  hold the denoised beauty and a `noisy` layer, and with Passes the pass layers (`sun`,
  `sky`, `block`, `emission`, `albedo`, `normal`, `depth`; M15 task 3; also in Image
  renders' EXR copies, stopped ones included). Files are written as `.part` and renamed.
  Image renders (`QueuedJob::history`) also write `NNNN.exr` beside a path-traced PNG
  (`JobSpec::exr_copy_path`) and, with `[engine] snapshot_every`, an 8-bit
  `NNNN_s0064.png` at each multiple below the target (`job::snapshot_due`,
  `snapshot_path`). With Passes and `[engine] pass_pngs` (M21 task 10,
  `FrameOutput::pass_pngs`, `JobSpec::writes_pass_pngs`) every path-traced frame also
  writes its light passes as 8-bit PNGs beside it, `0001_sun.png`, `_sky`, `_block`,
  `_emission` (`job::pass_png_path`): the EXR layers (exposure applied, raw even when the
  frame is denoised) through the scene's tonemapper, the colours Show draws for that pass.
  Merge… and the writes from render dumps don't write them.
- **Tiled frames** (M15 task 9, ADR 0033): at the first frame of a path-traced job the
  runner plans tiles (`aktis_pt::tiles::TilePlan` from `PathTracer::tile_limit`, with a
  64 px denoise margin when the job denoises). When the canvas fits the GPU there is one tile
  and nothing changes. Otherwise each tile renders to the spp in turn (`set_tile`), is read
  back and denoised on its own (when denoised; the next tile renders meanwhile). A PNG,
  16-bit PNG or EXR frame is **streamed** (M22 task 7, ADR 0050): each tile goes straight to
  every file of the frame (the frame, its EXR copy, its pass PNGs) through
  `aktis_render::export::TileStream`, written as `<file>.part` and renamed when the last
  tile is in (`job_runner/streamed.rs`). A PNG goes out a row of tiles at a time (it holds
  the band begun: ~2 GiB for a 16-bit band 65 536 px wide and 4 096 tall); an EXR is a tiled
  EXR whose tiles are the frame's tiles (one in the writer at a time). A finished tile waits
  while one is queued for the writer (`MAX_QUEUED_TILES`), so tiles don't pile up. A JPEG
  frame is pasted into the frame's `Assembly` and written when the last tile is in (JPEG
  stops at 16 384 px, see "Canvas"). With a dump plan each finished tile is dumped at once
  (`dumps/0004.t01.dump`…, `DumpPlan::tile_path`), and the periodic dumps, Stop and quit dump
  the current tile, so a resume reloads the finished tiles and goes on in the first
  unfinished one; the frame's tile dumps are deleted when it is written (unless kept).
  Snapshots are off for tiled frames. `JobRunner::tile_progress`, `current_tile`,
  `overview` (a ≤ 1024 px picture of the tiles done), `stop_streamed` (Stop of a streamed
  frame: its files are finished with the tiles done, the one with the denoiser raw, and the
  current one as far as it got; the rest transparent) and `partial_image` (the same image of
  a JPEG frame, in memory). Cancel, a failure or quitting deletes a streamed frame's
  `.part` files.
- **While the queue runs** (also while loading or paused): the viewport shows the job's
  engine output, fitted, with "Render job · status · frame n / N (· tile t / T) (· spp)"
  (a tiled frame: the overview with the live tile's core drawn where it sits, outlined),
  and can't be
  flown (while a job's world loads it shows the editor's scene). Playback, K, Orbit…, the
  Project panel, New/Open and the Render and Output sections are disabled; the scene panels,
  the timeline and Add stay usable for the project and new jobs (the viewport shows edits
  once the job ends).
- **Pause** finishes the frame being rendered (and its writes), then waits; **Resume**
  continues with the next frame. **Cancel** stops at once; frames already written stay
  (frames being written still finish).
- **Log:** one line per written frame (`frame 37/300 · 4.1 s`, the time from the frame's
  start to its file), plus a line at start and at the end. A render, read-back, denoise or
  write error fails the job with the message.

### Video encoding

M7 task 10 (ADR 0018; the bundled ffmpeg: ADR 0024; presets and encoders in
[animation.md](animation.md#video-encoding-ffmpeg)).

**Output settings** (Video › Deliver since M9 task 7; the Output section under the resolution
before):

| Control | Does |
|---|---|
| Format | PNG sequence, PNG 16-bit sequence, JPEG sequence, EXR sequence (M15 task 1), MP4 H.264 (default), MP4 H.265, MOV ProRes 422 HQ. Video formats are greyed out without ffmpeg ("Needs ffmpeg") or when the ffmpeg has no encoder for them ("Not in this ffmpeg"). With a transparent background (M12) H.264, H.265 and JPEG are greyed out ("No transparency", `OutputFormat::keeps_alpha`), a format already chosen shows "Drops transparency", and ProRes encodes as 4444 with alpha. Stills (Add still) use the format's image type (`OutputFormat::frames`: PNG for the video formats). Changing it resets the quality to the codec's default |
| Quality (CRF) | H.264/H.265 only: 0–51 (18 / 22). The bundled ffmpeg's system encoders get a bitrate derived from it |
| Keep frames | Video only: keep the PNG frames after encoding |
| ffmpeg line | "9.1" (path on hover; in releases the bundled one), or "Not found" with how to install it (Homebrew / winget; only `cargo run` builds without one get there). **Choose…** picks the executable (saved as `ffmpeg_path` in `app.ron`), **Automatic** searches again |

- **Finding ffmpeg** (`ffmpeg::find`, at start and when the choice changes): the chosen
  executable, else the **bundled** one next to the `aktis` executable (`ffmpeg::bundled`:
  `Aktis.app/Contents/MacOS/ffmpeg`, `ffmpeg.exe` in the Windows install folder), else the
  first working one on `PATH`, then in the usual folders (macOS
  `/opt/homebrew/bin`, `/usr/local/bin`, `/opt/local/bin`, `/usr/bin`; Windows winget's
  `%LOCALAPPDATA%\Microsoft\WinGet\Links`, `~\scoop\shims`, `C:\ffmpeg\bin`). An app started
  from Finder doesn't get the shell's `PATH`, hence the folders. "Working" = `ffmpeg
  -version` prints `ffmpeg version …`; `ffmpeg -encoders` then lists its encoders
  (`Ffmpeg::encoders`), from which `Ffmpeg::codec` picks one per format.
- **Encode step** (`ffmpeg::Encoder`): after a video job's last frame, its status becomes
  Encoding and ffmpeg runs as a child process (no shell; no console window on Windows)
  with `ffmpeg::encode_args`; its output goes to the log and its last 12 lines into the
  error. All frames must be on disk first (else the job fails, naming how many are
  missing). Success: the job's frames are deleted (and the folder if it's empty) unless
  Keep frames, then Done. Failure: Failed with ffmpeg's message; the frames stay for Encode
  again. The queue waits for the encode before the next job. Cancel kills ffmpeg (job
  Cancelled); quitting kills it (job Interrupted: the next Start finds every frame and only
  encodes). No ffmpeg when a video job gets there: it fails with the install hint; an ffmpeg without
  an encoder for the job's format: it fails saying so.

### Orbit helper

"Orbit…" in the timeline header (in Video projects: Camera moves in the left panel, M9
task 7) (M7 task 7; design in
[animation.md](animation.md#camera-paths)) opens a small window:

| Field | Default |
|---|---|
| Centre (x, y, z) | The selection's centre at the camera's height (no world: 32 blocks ahead of the camera) |
| Radius | The camera's horizontal distance from the centre, at least 8 blocks |
| Height | The camera's height above the centre (0 with the default centre) |
| Start angle | The camera's angle around the centre, so the orbit starts where the camera is. 0° = south of the centre, 90° = west |
| Turns | 1; positive = clockwise seen from above (the way yaw grows), negative = counter-clockwise |
| Start | The playhead |
| Duration | 10 s |

**Create** (`orbit::Orbit::apply`, unit tested), one undo step:
- Removes Position and Look at keys from start to end (both included, half a frame of
  tolerance); keys outside stay.
- Writes 16 position keys per turn (fractional turns: `ceil(|turns| × 16)` segments, the
  last key on the exact end angle), evenly spread in angle and time, mode smooth, with
  Constant speed on. The curve stays within 0.1 % of the circle, 1.2 % in the first and
  last segment.
- Writes one Look at key on the centre at the start; turns both stopwatches on. Yaw and
  pitch keys are left alone (Look at overrides them while it has keys).
- Grows the duration to the next frame after the end when the orbit runs past it (out
  moves with it when it was at the end), up to 3600 s.

Cancel or the window's close button discards the values. The window doesn't preview the
circle; the path overlay shows it after Create.

### Engine geometry (M8 task 2a, ADR 0020)

Only the engines in use keep world geometry on the GPU; the CPU keeps the blocks, entities,
far terrain, assets and, since M22 task 5 (ADR 0051), the mesh (`PackWorld::mesh`). The far terrain's preview mesh goes with
the preview geometry and its path-tracer field (`build_far_field`, M8 task 7) with the
path-tracer data (both built by the load or a `MeshTask`, uploaded with `upload_far`; a GPU
out-of-memory failure there drops only that engine's far terrain, with a message).

| Engine in use | Preview geometry | Path-tracer data | Shader-pack geometry |
|---|---|---|---|
| Preview | Yes | — | — |
| Path Tracer | Yes (shown while moving) | Yes | — |
| Shader Pack | — | — | Yes (built by `ShaderPacks`) |

"In use" = the viewport's engine plus the render queue's current job's engine while it
prepares or renders (`queue_engine`). Each frame `sync_residency` asks `residency_plan` what
to free (at once: `clear_world`, `ShaderPacks::release_world`) and what to build; missing
preview or path-tracer geometry is built from the kept mesh on a worker (`MeshTask`,
"Building the world's geometry for this engine…" in the viewport; no re-meshing since
ADR 0051) and uploaded when done. A load builds only what is wanted when it starts; anything wanted later comes
from a `MeshTask`. A path tracer that couldn't hold the world isn't retried until the next
load. The queue waits until its job's engine geometry is on the GPU before starting the job.

Costs at radius 64 on the `Test` save (M5 Max, M8): switching to the Path Tracer re-meshed
(~2.1 s) and built the quad grid (~0.7 s); switching to a shader pack meshed and built its
geometry (~6 s). Since ADR 0051 the meshing part is gone. Memory in the app with BSL: steady 6.2 GiB, peak 14.9 GiB (before: 14 /
20 GiB); with the Path Tracer: 7.0 / 10.9 GiB.

### Memory budget (M8 task 3, ADR 0020)

A load gets a `Budget` from the request's `memory_budget_gb` (Project panel, project file,
or `--memory-budget`) and the costliest engine in use (viewport plus the queue's job). Before
reading chunks the loader counts the save's chunks per ring from region headers
(`World::chunk_rings`, under 1 ms at radius 64) and loads the largest radius up to the
request whose estimate `FIXED_BYTES + saved chunks × peak_per_chunk(engine)` plus the far
terrain's (`Budget::far`: each far ring's saved chunks × its level's columns × the costliest
engine's bytes per column, 200 / 260 / 770 B for Preview / Path Tracer / Shader Pack, M8 tasks
6–8, raised for far overhangs in M22 task 4) fits; radius 0 always loads, and the far terrain is kept. Reused blocks (Apply) keep their radius. The request keeps the radius asked
for (so the panel and queue don't see a change and reload); `WorldInfo.radius` and the
shader packs' render distance use the radius loaded.

The costs are fitted to the app's peak footprint on `Test` (see
[far-terrain.md → Memory budget](far-terrain.md#memory-budget-measurements-task-3)):
1.66 GiB fixed, per saved chunk 600 KiB (Preview), 1 500 KiB (Path Tracer), 1 500 KiB
(Shader Pack; both raised in M22 task 5, as the CPU keeps the mesh, ADR 0051). The engine is the one in use when the load starts: switching to a costlier
engine later doesn't reload or re-check (open question).

GPU uploads run inside `aktis_render::catch_out_of_memory` (a wgpu out-of-memory error
scope): a preview that can't be uploaded is cleared with "Can't show this world: out of GPU
memory…", a path tracer is marked unavailable (the preview still works), and a shader-pack
build fails with "the GPU can't hold this world's shader-pack geometry" instead of the app
ending on wgpu's uncaptured-error panic.

### Re-centring (M8 task 9; keeps the overlap since M22 task 1; streams since task 2)

`maybe_recentre` runs each frame after `poll_load` and `poll_move`: when the shown camera's
chunk is more than `SLIDE_SLACK` (1) chunk from the loaded centre's chunk
(`loader::recentre_target`; half the detail radius before M22 task 2), it starts a move to
the camera (`start_move`, seeded at the camera's block for the cave mask); the old world
stays on screen meanwhile. It waits while a load, a move or a live reload runs, during
playback, while the render queue or a job runs, and does nothing when the Project panel's
Centre is custom (worlds loaded with Spawn, or already re-centred
(`WorldInfo::auto_centre`), follow the camera).

The move worker (`move_area::move_world`) moves the blocks (`World::move_area`), the far
terrain (`World::move_far`) and the entities (kept ones still inside, the entering chunks',
every player again), builds the assets for the moved blocks with the same stack
(`loader::mesh_assets`, also used by loads), and meshes the entering chunks, the chunks
whose cave view changed and those next to a leaving chunk, with the ring round them
(`mesh_chunks_masked`, round the kept origin), while a scoped thread builds the far
geometry again whole. `poll_move` then swaps it in (`apply_move`) as live reload does: the
new grid, entities, assets and far terrain into the kept world, `replace_chunks` with the
leaving chunks emptied, the mesh's selection moved, then each resident engine's
`update_world` and far upload, the prop sources, and material overrides resolved again. The
world version doesn't change; live reload starts watching the new area.

The assets are built over the shown texture array (`mesh_assets` with a base,
`MeshAssets::build_over`): new textures are appended as new layers (`TextureArray::extended`,
M22 task 2), and `apply_move` uploads the grown array to each resident engine before the
chunks (`PreviewRenderer::set_textures`, `PathTracer::set_textures`,
`ShaderPacks::set_textures`, which keeps the pack's atlas grid while the new layers fit its
spare tiles, `Atlas::grown`, and otherwise frees the pack's world geometry so it is built
again). It rebuilds the world from the moved blocks instead (`start_load` with `Reuse`, no
chunks read, camera kept) when the grown array doesn't keep the old layers or passes the
GPU's layer limit (`TextureArray::keeps_layers`, `max_texture_array_layers`), when an engine
can't take the new array, when the selection's corner is more than
`MAX_ORIGIN_DRIFT` (4 096) blocks from the mesh origin, when engine geometry is being built
or something else holds the kept mesh, or when the path tracer can't patch. A failed move
records its chunk (`recentre_failed`) and isn't retried there; a move started before a load
or another world is dropped. Tests: `a_moved_area_meshes_like_a_fresh_load` (only the
entering column read, the patched mesh equal to a fresh load's, a new block state without a
rebuild, its texture appended, the origin limit). Timings:
[far-terrain.md → Re-centring](far-terrain.md#re-centring-task-9-working-chunk-streaming-since-m22-task-2).

**Follow camera jobs (M22 task 2).** A job with `[output] follow_camera` (the Deliver page's
Follow camera toggle, snapshotted with the job and saved in `queue.toml` through its project
text) stops before each frame whose camera chunk (`JobSpec::area_at`) isn't the area's
centre (`JobRunner::next_area`). `step_queue` then calls `follow_job_camera`, which starts a
move to that chunk (seeded at the frame's camera), waits for it (or its rebuild) and for the
job's engine geometry or shader pack, and tells the job (`JobRunner::set_area`). The area
moves even with a custom Centre; a chunk set or a structure doesn't follow
(`stop_following`). A move or rebuild that leaves the area elsewhere fails the job ("moving
the area failed: …"). The command line does the same with a fresh load round the chunk
(`Stage::follow`). Test: `a_follow_camera_job_waits_for_each_new_chunk`.

### GPU device

eframe creates the wgpu device. `main.rs` replaces `WgpuSetupCreateNew::device_descriptor` so
the device gets **`adapter.limits()`**: the block texture array can need more than wgpu's
default 256 layers (up to ~1 250 for every 26.3 texture; Metal and DX12 allow 2 048). It also
asks for `TIMESTAMP_QUERY` when the adapter has it (the path tracer's pass timer, M15 task
8), and for `aktis_sp::OPTIONAL_FEATURES` (adapter-specific format features and
`CLEAR_TEXTURE`, for shader-pack compute passes and images, M19 task 2); `aktis render`
asks for the same. The app shares eframe's device and queue with the engines through `GpuContext`.

### App icon

`main.rs` sets the window icon (`ViewportBuilder::with_icon`) from a PNG embedded with
`include_bytes!`: `assets/icon/aktis-256.png` on macOS, `aktis-tile-256.png` elsewhere.
Without it eframe shows egui's default icon, and on macOS that would also replace the bundle's
`.icns` in the Dock. On Windows, `build.rs` embeds `assets/icon/aktis.ico` and version info in
`aktis.exe` (`winresource`, Windows hosts only). How the files are made and packaged:
`docs/dev/ci-and-release.md` → "App icon".

### Start-up

The app opens on Home (M9 task 4). A world on the command line (`--jar` and `--world`)
skips Home and opens the workspace on it. Otherwise the last project opens from its file
(M9 task 9; its world loads, an autosave newer than the file is offered for recovery) and
Home shows it as the Continue card; without one, an untitled project starts empty (see
"Autosave and recovery"). A launch by double-clicking a project in Finder (macOS, M23 task
4) opens that project instead of the last one (see "Opening from Finder").

With the `denoise` feature (on by default), `main` probes Open Image Denoise on a worker thread
(`aktis_pt::denoise::probe`) and logs `denoiser: Open Image Denoise 2.5.1 (CPU)` or a warning
with the reason. Builds without the feature skip it.

### Viewport

- Each frame the render resolution is the canvas fitted to `max_texture_dimension_2d`,
  times the Preview scale; see "Canvas".
- **Scheduling** (`viewport::Scheduler`, pure logic, unit tested). The frame key
  (`FrameKey`) is scene, size, world version, the playhead's frame clock and the preview's
  path overlay. Playback counts as the camera moving:

  | Selected engine | While the camera moves or the key just changed | Once the key is stable |
  |---|---|---|
  | Preview, or a one-shot engine | Render when the key changed, else reuse the image | Same |
  | Progressive (Path Tracer) | Show the **preview** instead (less GPU load); the accumulation is left alone | `reset()` if the accumulation belongs to another key, then `render` each frame (as much as fits the frame budget) and a repaint request until the **preview samples** are reached, or, after **Render**, `Progress::is_done()` (ADR 0056) |
  | Real-time with warm-up (Shader Pack) | Render every frame the key changes (`reset()` each time); never the preview | Render until the warm-up is done, then reuse the image; Pause doesn't apply |
  | Progressive, paused | Preview, as above | Its image stays and gets no samples, no repaint requests; if the view changed since that image, the preview is shown until Resume |

  "Moves" means W/A/S/D/Space/Shift held or a right-drag look in progress. Returning to the
  exact same view keeps the accumulation.
- **Preview samples and Render** (ADR 0056). `Scheduler::preview_spp` (from Render ›
  Preview) caps a progressive engine through `RenderEngine::set_sample_limit`, set before
  every render. `start_full_render` (the panel's Render) records the current key. While
  the key stays equal apart from post settings, the limit is lifted and the engine goes
  on to its target. Any other key change, or `invalidate` (a settings change, an engine
  switch, Preview scale), ends the full render. `Shown::full` says which applies;
  `Scheduler::limited` lowers the target the plan and `wants_redraw` see. The overlay
  shows "Path Tracer · Preview 12 / 16 spp" before Render. Render jobs clear the limit. A render error forgets the current images, so the
  next frame starts over.
- The shown engine's `EngineOutput` view is registered once with egui-wgpu
  (`register_native_texture`, nearest filtering, 1:1 pixels) and re-pointed with
  `update_egui_texture_from_wgpu_texture` when its `generation` changes (resize).
- The preview submits its command buffer on the shared queue before egui's, so egui samples
  the finished frame.
- Overlays: frame rate, the engine whose image is on screen (with samples, see below) ("Preview" also while it stands
  in for the path tracer) and speed (top left); loading progress, errors or the no-world hint
  (centre).
- Sun panel: **Position** (M12 task 7: Manual | Time, not keyed), then Altitude and Azimuth
  (Manual) or **Latitude**, **Longitude** (sets the zone), **Date** (year, month, day
  drag values), **Time** (◆ keyable, shown as `HH:MM`, typed as `h:mm` or hours) and the
  position they give as read-only Altitude and Azimuth (Time); **Size** (`sun.angular_diameter`, 0–10°; path tracer
  only), **Intensity** (`sun.intensity`, 0–4), **Seen** (`sun.seen_intensity`, 0–4, how
  bright the disc looks; M12) and **Disc** (`sun.draw_disc`, a checkbox; not keyed). Sky
  panel (M12): **Model** (Physical = Nishita, Preetham, HDRI, Colour, Gradient; not keyed, so
  it edits the base scene through `animate::route_unkeyed`), then per model: for HDRI
  (task 2) **Image** (file name and **Choose…**: an HDR, EXR or PNG copied into the project's
  `sky/` folder by `sky_map::import`, numbered when another file has the name, saving an
  untitled project first), **Projection** (Panorama = equirectangular, Probe = angular),
  **Yaw** (◆ keyable, 0–360°), **Pitch**, **Roll**, **Mirror**; for Skybox (task 3)
  **Folder** › Choose… (`sky_map::find_faces`: `px nx py ny pz nz` or `right left top
  bottom front back`, any case, any accepted extension; all six imported into `sky/`) and
  one row per face (East, West, Up, Down, South, North) with its file name and Choose…,
  then the same Yaw, Pitch, Roll, Mirror; the app loads the file (or the six faces)
  (`sky_map::load`, on the UI thread) into both the path tracer and the preview whenever
  the shown scene's path, projection or project folder changes (`sync_sky_map`; a load error
  goes to the project notes); otherwise **Haze**
  (`sky.turbidity`, 1.7–10; Physical and Preetham), **Colour** (`sky.color`, a colour
  button) or the gradient editor (`gradient_ui`: a strip from straight down to straight up
  showing the cleaned-up stops, one row per stop with elevation, colour and −, and Add stop
  halfway into the widest gap; 2–8 stops, rows keep their stored order while editing, not
  keyed), then **Intensity** (`sky.intensity`, 0–4), **Seen** (`sky.seen_intensity`, 0–4)
  and **Transparent** (`sky.transparent`, a checkbox, M12 task 5; not keyed): the viewport
  (and a job's frame) then shows the image over a checkerboard (`paint_checkerboard`, 10 px
  squares in the theme's field colours). The texture is drawn as egui draws any image
  (premultiplied blending), so partly covered edges look slightly bright in the viewport
  only; saved files are right.
- Clouds panel (`clouds_ui`, M12 task 8): **Clouds** (`clouds.enabled`, a checkbox; not
  keyed), and when on **Height** (−64…512, keyable), **Size** (blocks per texel, 1–48; not
  keyed) and **Offset X** / **Offset Z** (drag values in blocks, keyable: key two offsets
  to make them drift). The loader reads the cloud map with the world (`LoadedWorld::clouds`)
  and hands it to the path tracer and the preview; shader packs read it with the sun and
  moon (`CelestialTextures::clouds`, M19 task 5b). The dope sheet has a Clouds group.
- Weather panel (M19 task 5c): **Rain** (`weather.rain`, 0–1 slider, keyable) and the
  note "Shader packs only." The dope sheet has a Weather group.
- Night panel (`night_ui`, M12 task 10; none keyed): **Moon** (`night.moon`, 0–4),
  **Phase** (`night.phase`, a 0–7 slider showing the phase's name; with Position › Time the
  date's phase, read only) and **Stars** (`night.stars`, 0–4). The loader reads the moon's
  phase textures with the world (`LoadedWorld::moon`) and hands them to the path tracer.
- Fog panel (`fog_ui`): Density (0–0.5, logarithmic; 0 = off), and when on: Height falloff
  (0.01–1), Base height (y −64…320), Colour (linear RGB picker), Forward scattering
  (anisotropy −0.9…0.9, path tracer only). Between Base height and Colour, the fog layers
  (`fog_layers_ui`, M12 task 9; not keyed): a **Layer n** row each with Height, Thickness
  and Density drag values and "−", then **Add layer** while there are fewer than 4. Colour
  and Forward are enabled with density > 0 or any layer. Part of the scene: saved, and
  changing it starts the path tracer over.
- Water panel (`water_ui`, M13, after Fog): **Waves** (Noise, Tiled, Still), and unless
  still **Height** (0–0.5, keyed) and **Frequency** (0.05–2, logarithmic, keyed; tooltip
  "Waves per block"); **Colour** (Biome or Custom, then a keyed colour button with Custom);
  **Clarity** (0.5–64 blocks, logarithmic, keyed) and **Murk** (0–0.5, logarithmic, keyed),
  both path tracer only (tooltips); **Plane** (checkbox), then **Level** (drag value, keyed;
  tooltip "Top water block; 62 = sea level") and **Outside** (tooltip "Only where no
  terrain is loaded"). New projects start with Noise waves.
- Engine selector (the header since M9 task 7; the Render panel before): Preview, Path
  Tracer or Shader Pack (see "Shader packs").
  Switching engine forgets the current images so the new one renders at once.
- Path-tracer controls (shown with the path tracer selected, `pt_panel`):

  | Control | Does |
  |---|---|
  | View | Path traced / Albedo (debug) / Normal map (debug) / Specular map (debug) / Albedo AOV (denoiser) / Normal AOV (denoiser); changing it starts over. The map views show the LabPBR texels as stored; the AOV views show the denoiser features and accumulate up to Samples like the path view, with the progress bar (see `path-tracer.md`) |
  | Exposure | −6…+6 EV (`scene.camera.exposure`); starts over (scene change). On the Inspector's Post tab since M9 task 7 |
  | Samples | Target spp, 1–4096 on the slider (typed values up to 1 048 576); raising it continues the current image, lowering it below the current count finishes it |
  | Preview | Samples rendered after the camera stops, until Render (ADR 0056); default 16, 1–1 048 576 typed; tooltip "Samples after the camera stops". At or above Samples, the image goes straight to the target |
  | Bounces | 0–16 on the slider (up to 32 typed); changing it starts over |
  | PBR materials | On by default: the path view uses the packs' LabPBR maps (normal maps, specular, metals, emission). Off renders like a world without maps. Switching starts over, without a reload. Disabled (hover says why) when the loaded packs have no maps; the map debug views show the maps either way |
  | Lights | None / One / Block / All (M14 task 5): shadow rays to glowing blocks per point (path view only); starts over |
  | Light cell | 2–32 blocks (M14 task 4): the light grid's cell; disabled with Lights None; starts over |
  | Sun | Fast / Importance / High (M14 task 6): how the sun and moon are sampled; High gives caustics through water and refractive glass; starts over |
  | Tint cap | 1–3 (M14 task 2): the transmissivity cap; above 1 tinted glass lets more light through; starts over |
  | Progress bar | "37 / 256 spp · 4.2 s · 113 ms/spp" (· paused); before Render "Preview · 12 / 16 spp" and the bar fills to the preview samples. Time counts the frames that traced (a pass can span several frames) or added a sample (paused, idle and preview frames don't count) |
  | Render | Primary button, shown until Render is pressed (and only while Preview is below Samples): renders the current view to the full samples (also resumes). Moving the camera or changing the scene goes back to the preview |
  | Pause / Resume | Stops / continues adding samples (disabled once finished) |
  | Restart | Discards the samples and starts again (also resumes) |
  | Continue ×2 | Once the full render is finished: doubles the target and keeps refining the same image |
  | Shutter | Video projects only (M11 task 8): motion blur's shutter angle, 0–360° (`[output] shutter_angle`, default 180°, not keyed; 0 = off). The viewport shows the blur at the playhead as renders will: `playback::shutter` builds the camera snapshots for `FrameKey::shutter`, so a change restarts the accumulation; a still camera looks exactly as without |

  View, Samples, Preview, Bounces, PBR materials, Lights, Light cell, Sun and Tint cap are saved (`path_tracer`; Preview as `preview_spp`, app only; the M14 four also in the project's `[engine]` and in queued jobs); the overlay adds "(paused)".
- Denoise controls (path view only; hidden in builds made with `--no-default-features`;
  `denoising` module, ADR 0011):

  | Control | Does |
  |---|---|
  | Denoise | On by default. Off: no denoising, the raw image is shown |
  | When finished | On by default: when the sample target is reached, the image is read back and sent to the denoiser worker (`aktis_pt::denoise::Denoiser`, CPU); once per image (stamp), also after a failure |
  | Denoised / Raw | Which image to show when a denoised one exists for the current image; switching is instant (the denoised image is kept, `show_denoised` / `show_raw`) |
  | Denoise now | Denoises the current image when it is finished or paused (disabled while samples are being added) |
  | Temporal (M20 task 5) | Video projects only, off by default: animation renders blend each denoised frame with the previous one (see "Render jobs"; ADR 0045). The viewport is unchanged. Saved in the project as `[engine] temporal_denoise` and copied into queued jobs (`PtJobSettings::temporal_denoise`) |
  | Status | Spinner "Denoising…", "Denoised in 146 ms", or "Denoising failed: …" |

  A result for an image that has moved on (more samples, reset, resize) is kept but not
  shown. While a job runs the app repaints every 30 ms to pick up the result. The overlay
  adds "· denoised". Saved as `denoise` (see "Saved state").
- **Save PNG…** (Render panel): native save dialog (`rfd`); saves the selected engine's
  current image at the viewport's render size, the canvas times the Preview scale (the
  preview without the path overlay; the path tracer's image as far as it has
  converged, tonemapped). With Denoise on and "Denoised" selected, the path tracer's image is
  denoised first if it isn't yet (the app waits, a fraction of a second), so the file is the
  denoised image; with "Raw", the raw one. Suggested name: the world name made file-safe plus
  `<n>spp` (`<n>spp denoised`) or `preview`; `.png` is added if missing. The panel shows "Saved <path>" or the error.
  Disabled until the engine has rendered once.
- While the path tracer is on screen the overlay shows its progress ("Path Tracer 37 / 256
  spp"); it adds samples until the target and then idles: as many passes per frame as fit
  in 12 ms of GPU time (M15 task 8, `VIEWPORT_PASS_BUDGET`; see
  [path-tracer.md → Frame budget](path-tracer.md#frame-budget-timer-m15-task-8-working)).
  A Post change (exposure, tonemapper) redraws without starting over: the scheduler compares
  scenes with `FrameKey::eq_except_post` and calls `RenderEngine::apply_post`.
- When a world finishes loading, the camera is put 40 blocks south-east of the centre and 30
  up, looking at it.

### Shader packs

Shown on the Inspector's Render tab (the Render panel before M9 task 7) with Shader Pack selected (`shader_pack` module, M5 task 10).

| Control | Does |
|---|---|
| Pack | None, or a pack from the chosen instance's `shaderpacks/` (`aktis_sp::find_packs`: zips and folders with `shaders/`) plus added packs; ✕ forgets an added pack. Saved per instance. With `--shaderpack` it shows that pack instead |
| Add | Zip file… or Folder… (native dialog); remembered for this instance and selected |
| Rescan | Lists `shaderpacks/` again |
| Reload | Reads and compiles the pack again (after editing it) |
| Options (M19 task 1) | "Defaults" or "n changed" (options that differ from the pack's defaults in this project); a click opens or closes the options panel (below) |
| Status | Spinner "Reading / Compiling / Building geometry for / Uploading <pack>…", then "16 programs · 1.7 s · world 0.1 s", or the error. With far terrain loaded, a line says "Far terrain through the pack's Distant Horizons programs" or warns "No far terrain: this pack has no Distant Horizons programs." (M8 task 8) |
| Problems (n) | Programs that failed, unsupported passes, custom uniforms that didn't parse |

**Building** (`ShaderPacks`): while the engine is selected and no world load is running,
each frame compares (pack, option values, world version) with what was built. On a change a worker thread
(`aktis-shader-pack`) reads the pack, compiles its programs into a renderer, builds the
atlas, meshes the kept world (`PackWorld`: block grid, entities, texture array, sun and
moon textures, kept after every load; the mesh itself isn't kept, ADR 0020), turns the mesh
into pack vertices, drops it and uploads them. With far terrain (M8 task 8) the pack is
compiled with `DISTANT_HORIZONS` and, if its `dh_*` programs built, the far terrain (under the
detail area too) goes up as far pack vertices after the world. When only the world changed,
the compiled pack is handed to the worker and reused (geometry only; Ready then reports 0 s
compiling), unless the world's far terrain switches `DISTANT_HORIZONS` on or off or the
option values changed (M19 task 1: always compiled again).
The pack's resource-location custom textures (M19 task 3) are read from the world's asset
stack (`PackWorld::stack`, kept from the load as `LoadedWorld::stack`) when the pack is
built; a reused pack reads them again from the new world's stack.
A new change drops the running build (it stops at the next step; compiling, once started,
finishes). A failed build isn't retried until the pack or world changes or Reload. Leaving
the engine frees the pack's world geometry (`ShaderPacks::release_world`: a running build
is cancelled, the renderer drops its vertex buffers and keeps its compiled programs), so
switching back rebuilds only the geometry (radius 64: ~6 s, meshing included).

**Options panel** (`pack_options` module, M19 task 1, ADR 0041): a panel left of the
Inspector while it's open, the Shader Pack engine is selected and a pack is chosen
("Building" with a spinner until the pack has been built once). It is drawn from the built
pack's menu ([shader-packs.md → Options](shader-packs.md#options-m19-task-1-working)):

| Part | Does |
|---|---|
| Header | "Pack options", **Reset** (back to the pack's defaults; disabled at the defaults), ✕ closes; the pack's name under it |
| Breadcrumb | "Main › Lighting › Shadows" on sub-screens; a click goes back to that screen. Screens an option change removed are left |
| Profile | A dropdown of the pack's profiles, or "Custom" when none matches; where the pack puts `<profile>`, else at the top of the main screen |
| Items | On/off options are checkboxes; value options are dropdowns, or sliders when listed in `sliders`; links open sub-screens; `<empty>` is a gap. Labels and value names come from the pack's lang file; the tooltip is `option.X.comment`, else the comment in the source |

Disabled while a render job runs. Edits go into the project's values for the pack at once
(and mark the project changed). The build gets them `REBUILD_DELAY` (0.5 s) after the last
edit (`shader_options_applied`), so dragging a slider compiles once; the old image stays
until the new build is ready. Values are saved in the project file as
`[engine.shader_options."<pack file name>"]`, only those that differ from the defaults;
other packs' tables are kept. The first time a project uses a pack (no table for it), the
values are seeded from Iris's `<pack>.txt` next to the pack if it exists (read once per
session; never written). Queue jobs build the pack with their project's values;
`aktis render` too.

**Viewport:** until the pack is built, the preview is shown (without world geometry, which
the Shader Pack engine doesn't keep: sky only, M8) with "Preparing <pack>…", "Choose a shader pack on the Inspector's Render tab." or a build-error
hint. Once built, the pack renders every frame while the view changes (no preview stand-in;
BSL takes ~4 ms per frame) and 16 warm-up frames for a still view, then idles (scheduler
kind "warm-up"). The overlay shows "Shader Pack · <pack>" and "· warming up n / 16". Save
PNG… is enabled after the warm-up and suggests `<world> <pack>.png` (`.zip` dropped).

### Chunk map (M18 task 1)

**Viewport | Map** in the top-right corner of the viewport area (Animate, and Image's live
view) switches the middle of the workspace to a top-down map of the Project panel's save;
**Radius | Chunks** beside it picks the selecting tool (M18 task 2), and **Surface |
Biomes** picks the layer. While a job holds the engines the viewport
shows and the switch is hidden. Not saved: the app starts on Viewport. With a structure as
the world (M18 task 4) there is no map: the switch is hidden and the viewport shows.

| Piece | Does |
|---|---|
| Source | The Project panel's instance (client jar and enabled packs) and save, as Load would use them; "Choose an instance and a save" without them. A new save starts over; new packs repaint the tiles. The overworld only (the app loads only the overworld) |
| Worker | A thread per source: opens the save (region list, spawn, every saved player via `load_players`), the asset stack and biome colours, then reads wanted tiles (`World::load_map_region`) nearest the middle first and paints them (`aktis_render::map`). One block-state and biome table for the whole map; the palette is rebuilt when it grows. Tiles sent are not read again until the UI drops them |
| Tiles | One region at the far-terrain level for the zoom: `level_for(blocks per pixel)` = 0 below 2, else ⌊log₂⌋ up to 4, so a tile is never coarser than the screen. Textures magnify with nearest and minify linearly. While a tile is read, another level of it (if held) is drawn. Least recently drawn tiles are dropped past 384 MiB (RGBA plus biome ids, `TILE_BUDGET`). Layers are separate tiles |
| Pan, zoom | With Radius a drag pans; a middle drag pans with either tool. The scroll wheel zooms around the pointer, 1/8 to 16 blocks per point. The map opens on the area's centre (the chunk set's box centre, Custom centre or spawn) at 1 block per point and keeps its view while the save stays |
| Radius | A click sets the Project panel's Centre to the block clicked (Custom) |
| Chunks | Choosing it turns the radius square into a chunk set (`SelectionSettings::chunks`, ADR 0038). A drag (or click) adds the chunks under the pointer, a right or Shift drag removes them; fast drags fill the chunks between frames (`chunk_line`); the last chunk can't be removed. Choosing Radius again, or Clear in the Project panel, drops the set |
| Marks | The detail square (ink) or the chunk set (chunks filled faint ink, its bounding box outlined in ink), and the far square (dim) of the Area settings, in whole chunks; spawn (a warning-colour diamond), saved players (ink dots), the camera (an error-colour arrow along its heading). Bottom left: the block x, z under the pointer and its biome ("Dark forest", other namespaces in brackets) |

**Loading a chunk set:** the request carries the set (`LoadRequest::chunks`, part of
`same_blocks`). The loader centres on the set's bounding box, loads its box with
`World::load_only`, reads far terrain around it without the set's chunks
(`World::load_far_around`, far-terrain.md → "Areas"), keeps only entities and players
standing in the set, and uses the set's reach (`loader::set_radius`) as the loaded radius,
which sets the shader packs' render distance. The memory budget never shrinks a set:
`loader::fit_set` estimates it, and over the budget `Fitted::message` says "Needs ≈ …,
over the … memory budget." Re-centring is off, live reload reads only the set's chunks
again, and the Loaded box shows "Chunks" in place of "Radius".

### To player (M10 task 6)

The Camera tab's "To player" button puts the camera at the saved player's eyes (feet +
1.62) with their yaw and pitch (`aktis_world::World::player`: `level.dat` `Data.Player`,
else the newest `players/data/*.dat` or `playerdata/*.dat`; 26.x saves use the first, which
was missed before M17). The player is read once per loaded world and again on
click, since the game may have saved since. Disabled with a tooltip when the save has no
player ("No saved player") or the player is in another dimension (only the overworld
loads). Like any camera edit it goes through the timeline (keys in Video projects). A player
outside the detail area is reached by re-centring (M8), when the centre follows the camera.

### Fly camera

| Input | Action |
|---|---|
| W / S | Forward / back along the view direction |
| A / D | Left / right, parallel to the ground |
| Space / Shift | Straight up / down |
| Ctrl (held) | ×4 speed |
| Right-drag | Look (0.2° per unit of raw mouse motion; pitch limited to ±89.5°). The cursor is hidden and held where the drag started. Turns yaw and pitch only; roll (Camera panel) stays as set |
| Scroll (over viewport) | Speed ×1.2 per wheel notch, 0.5–500 blocks/s (default 10) |
| F | Frame the loaded area (also the viewport's **Frame** button, top right under the Viewport / Map switch; hidden without a world): the camera keeps its direction and projection and moves to show it (`framing::frame`); a world is framed round its surface at the centre column (±16 blocks, `framing::area`), a structure (selection under 64 blocks tall) whole. Perspective backs off until the box's bounding sphere fits the narrower field of view (5 % room); wide projections fit it into half their field of view (20–90°); orthographic stands at least 256 blocks back and fits the view height (`iso::fit_height`, as Diorama) |
| 1 / 2 / 3 / 4 | Isometric NE / NW / SE / SW (the Camera tab's buttons, `iso::preset`) |
| 5 | Top-down map: orthographic, yaw 180° (north at the top), pitch 89.5°, roll 0, 256 blocks above the block in the middle of the view (`iso::top_down`; 89.5° because exactly 90° can flip the image's axes by rounding) |

F and 1–5 work without modifiers while no text field has the keyboard, and each is one
edit (one undo step) routed like the Camera tab's (`set_shown_camera`: keyed values at the
playhead, the rest and the projection on the base; the fly override is dropped).

**Orthographic map controls.** With an orthographic camera the fly controls change, because
moving along the view does nothing visible there except cut into the world, and turning in
place swings a camera that stands 256 blocks back far off the map (`fly.rs`):

| Input | Action |
|---|---|
| W / S | Along the ground the way the camera faces (screen up when looking down) |
| A / D | Left / right, parallel to the ground |
| Space / Shift | Straight up / down (moves where the view cuts in) |
| Ctrl (held) | ×4 speed |
| Speed | 0.6 view heights per second (`FlyCamera::ortho_speed`), so the map slides at the same pace at every zoom; the viewport readout shows it |
| Scroll | Zoom: view height ×1.2 per notch, 0.1–4096, keeping the point under the cursor still (`FlyCamera::zoom_ortho`). While Height is keyed (its stopwatch on) scroll changes the fly speed as before |
| Right-drag | Orbit round the first block on the view axis (or the focus point; `iso::target`, taken when the drag starts), keeping its distance, so that block stays in the middle |
| Middle-drag | Pan: the ground follows the mouse (`FlyCamera::pan_ortho`) |

A compass under the Frame button shows where north (−Z) lies on the image (red end; only
"N" when north points into the image).

**Mouse look and the cursor:** on a right-drag the app hides the cursor and grabs it
(`ViewportCommand::CursorGrab`): `Locked` on macOS, `Confined` elsewhere, because winit can't
lock it on Windows. The camera turns by raw mouse motion (`egui::Event::MouseMoved`), which
keeps arriving while the cursor is held still or stuck at the window edge. On release the
grab ends and the cursor is moved back to where the drag started (`CursorPosition`) and
shown again, so long drags never leave it at the edge.

Keys are ignored while a text field has keyboard focus. The app redraws continuously only
while the camera moves or turns; the frame rate readout shows "idle" otherwise.

### Video workspace (M9 task 7)

A Video project's workspace (ADR 0022). The bar (see "Workspace bar") holds the mode
"Video", fps and length, and on the right the engine, **Animate** / **Deliver** and
**Render** (opens Deliver). The page isn't saved; projects open on Animate.

**Workspace bar** (both modes; `header.rs`, ADR 0023): one row of 38 pt replaces the menu
bar and the header. Left to right: the ΑΚΤΙΣ mark (Home), File, Edit, the project name
(`•` when unsaved), the mode, the canvas chip `1920 × 1080`, Video's `30 fps · 0:10`; on
the right the engine (Preview / Path tracer / Shader pack, a segmented control; choosing one
shows the Inspector's Render tab), then Video's Animate / Deliver and Render, or Image's
Render. Project notes (missing world, errors) show in a strip under the bar, with Dismiss.

**Animate**

| Area | Content |
|---|---|
| Left | Project panel, then **Camera moves** with Orbit… (see "Orbit helper"), as two panes |
| Centre | Viewport (canvas frame, guides, safe areas, the camera path in the preview) |
| Transport bar (under the viewport) | \|◀ to the in point, ◀ previous key (any property, more than half a frame away), ▶/‖ Play (K), ▶ next key, ▶\| to the last frame before out, Loop, time, frame (drag to scrub). Greyed while a job runs |
| Bottom | The Timeline (dope sheet; its header keeps fps, duration, in and out) |
| Right | The Inspector |

**Inspector** (both modes; `inspector.rs`), one tab at a time (not saved; Camera first):

| Tab | Content |
|---|---|
| Camera | Position, yaw and pitch readouts, Roll, **Projection** (M11 tasks 5–6: Perspective, Orthographic, Fisheye, Stereographic, 360° (equirectangular), Panoramic (slot), VR left, VR right, VR both (M11 task 7: omni-directional stereo, both = left eye on top); tooltip "Fisheye, panoramas and VR: not in shader packs": the preview draws them through six cube faces (see render-core.md → Preview engine), shader packs show a perspective stand-in and the Camera tab then says "Shader packs show this as perspective."; not keyed, so it edits the base scene; choosing 360° or one VR eye sets the canvas to 2:1 and VR both to 1:1, `Canvas::with_ratio` from `Projection::canvas_ratio`, keeping the width, even sides in Video, and a note under it says "Canvas set to 2:1" (or 1:1), or warns "Canvas isn't 2:1" with **Fix** if the canvas was changed since; with a VR projection, **Eye gap**: eye separation in blocks, 0–1, ◆ keyable), FOV (vertical; stays when the canvas changes; up to 110° for perspective, 360° fisheye, 300° stereographic, 150° panoramic; none for 360°) or **Height** (orthographic view height in blocks, 0.1–4096 (1024 before M21 task 6), logarithmic, ◆ keyable) instead, **Isometric** (M11 task 5): NE, NW, SE, SW buttons turn the camera into an orthographic view from that corner (`iso::preset`: yaw 45/315/135/225°, pitch 35.26° = atan(1/√2), roll 0), keeping the first block on the view axis (or the focus point) in the middle and putting the camera 256 blocks back from it, **Diorama** (M21 task 6; greyed without a world): one edit (one undo step; in Video the keyed values key as for any edit) that sets the NE isometric view centred on the loaded area with Height fitted so the whole area shows on the canvas (5 % margin; the camera far enough back to have it all in front), turns the clip box on at the loaded area and the background transparent (`iso::diorama`), Shift X and Shift Y (M11 task 4: lens shift in image heights, −1…1, all engines, ◆ keyable), To player (M10 task 6), Fly speed; **Lens** (M11): Aperture (lens radius in blocks, 0–2, 0 = all sharp) and Focus (distance in blocks, 0.05–1024, logarithmic), both with ◆ and a "Path tracer only" tooltip; **Pick** (M11 task 2, disabled without a world): the next click on the viewport image sets Focus from the block under the cursor (`focus::pick_focus`, through `animate::route_edit`, so it keys when Focus's stopwatch is on, and is an undo step); a crosshair and "Click to focus" show while it's on; a click on the sky changes nothing and keeps picking; Esc or Pick again cancels; **Shape** (M11 task 3): Circle, Hexagon, Pentagon, Star, Soft (gaussian), Image; not keyed, so it edits the base scene; with Image, an **Image** row shows the file name and **Choose…** (a PNG; an untitled project is saved first) copies it into the project's `lens/` folder (`lens::import`, a number added when another file has the name) and sets `aperture_mask`; the Controls help |
| Light | Sun (altitude, azimuth, size, intensity, seen, disc), Sky (Model: Physical, Preetham, HDRI, Skybox, Colour or Gradient; haze, image or faces and their orientation, colour or gradient stops, intensity, seen, transparent), Clouds (on, then Height, Size, Offset X, Offset Z; M12 task 8), Weather (Rain, ◆ keyable, shader packs only; M19 task 5c), Night (Moon, Phase: a slider with the phase's name, or the date's phase read only with Position › Time, Stars; M12 task 10), Block light (Strength, ◆ keyable, path tracer only; M14 task 5), Clip (M18 task 3, ADR 0039: On, which fills the loaded area when the box is empty; then Min and Max as x, y, z block fields, each ◆ keyable, and Fit, which sets the box to the loaded area), then Fog (density, height falloff, base height, layers, colour, forward scattering), then Water (waves, height, frequency, colour, clarity, murk, plane; M13). New projects start with the Physical sky (M12) and Noise waves (M13) |
| Props | M17 task 4, see "Props" |
| Materials | M14 task 1 (ADR 0028), a "Path tracer only." note, then **Overrides**: the scene's `[[materials]]` in order, each a selectable row with its target and **−** (Remove). **Add**: a search field ("Block, #tag or group") listing up to 8 matches: the loaded world's block ids, then block tags (`#…`), then groups (`group:…`), leaving out targets already in the list; a click adds that target, Enter adds the first match or the typed id. The chosen override's section: Emission (0–16), Smoothness, Metalness, IOR (1–3), Refractive (On/Off), Subsurface, each behind a checkbox that sets the field (unset = the pack's or vanilla look). Not keyed from the Inspector (no ◆): since M20 the set number fields are keyed in the dope sheet's group for the target (`materials.<target>.<field>`); edits here go to the base scene and are undo steps. The app resolves the list with the world's block tags whenever it or the world changes (`sync_materials`): the base list without material tracks, else the scene at the playhead; while a job runs, the overrides of the frame it renders (`JobRunner::materials`). New projects start with Glass refractive and Leaves and Plants at subsurface 0.4 |
| Render | The engine's controls (shader pack list; path tracer view, samples, bounces, PBR, progress, denoise; lighting: Lights, Light cell, Sun, Tint cap and **Passes** On/Off (M15 task 3: render passes and light groups, saved as `[engine] passes` in `Lighting`), with Passes on **Show** (M21 task 10: Image, Sun, Sky, Block light, Emission; `PathTracerSettings::show`, only redraws, not saved) and, below the lighting, **Pass PNGs** On/Off (renders also write each light pass, `[engine] pass_pngs`); **Adaptive** On/Off and **Noise** (M15 task 7: adaptive sampling, a log slider 0.005–0.2, saved as `[engine] adaptive`/`noise` in `Lighting`); Image projects: **Snapshots**, every N spp, 0 = off, M15 task 5; **Dump every**, minutes, M15 task 6), Save PNG, the Viewport section (see "Canvas"; shown once: before ADR 0023 it showed twice). Locked while a job runs ("Rendering") |
| Post | Exposure (EV, moved here from the path-tracer controls); **Tonemapping** › Curve (M15 task 2): ACES, AgX, Hable, Reinhard, None (`scene.post.tonemapper`; hover "Path tracer and preview sky"; not keyed); **Light groups** (M15 task 4, only with Passes on): Sun, Sky, Block light, each a strength slider (0–8) and a Colour button, all ◆ keyable; changing any of these keeps the path tracer's samples (after a remix, automatic denoising runs again) |

In Video projects a **◆** stands in front of each animatable field (position, yaw, pitch,
roll, FOV, sun, haze, every fog value, exposure): filled when a key is at the playhead.
Clicking it removes that key, or adds one with the value shown; on a value that isn't
animated yet it turns its stopwatch on with a key at the playhead
(`animate::stopwatch_on`). Image projects have no ◆.

**Deliver** (`deliver.rs`)

| Area | Content |
|---|---|
| Left: Output | Presets: **Web** (H.264, CRF 18), **Small** (H.264, CRF 28), **Archive** (H.265, CRF 22), **Edit** (ProRes 422 HQ), **Frames** (PNG sequence), **EXR** (EXR sequence, M15); Custom shows when the settings match none. Video presets are greyed without ffmpeg, and H.264/H.265 ones with a transparent background. Below: format, quality, Keep frames, ffmpeg (see "Video encoding") |
| Left: Destination | The file or folder animation jobs write: by default `<project>/exports/<name>.mp4` (`.mov` for ProRes; a folder `exports/<name>/` for frames), created when a job is added. **Choose…** picks a video file or a frames folder (`[output] path`); **Default** goes back to the exports folder. A chosen file adapts to the format (`fly.mp4` → `fly.mov`, or the folder `fly/` for frames). An untitled project without a chosen place asks when a job is added, as before |
| Left: Render | Frames in to out, the fps, the canvas size, the engine (and spp) |
| Centre | The frame at the playhead, with the transport bar under it |
| Bottom | The render queue (see "Render queue"): Add animation (no dialog when there is a destination), Add still, Start, Cancel, Clear finished, the job list |

### Workspace layout (M21 task 7a, ADR 0048)

The Image workspace and Video › Animate are docked with `egui_dock` (`layout.rs`,
`app/workspace/dock.rs`). The areas in the two tables above are the **default layout**;
each is a pane with a tab:

| Pane | Image | Video › Animate |
|---|---|---|
| Project | The Project panel | The Project panel |
| Views | Views and Variants | Camera moves |
| Inspector | The Inspector | The Inspector |
| Bottom | Renders (the strip) | Timeline |
| Viewport | The viewport, a render or a comparison | The viewport |

- Drag a tab onto another pane's tabs to stack it, or to an edge to split. Every pane but
  the viewport has a close button. No floating windows.
- **Window** menu (bar, after Edit; greyed on Deliver): a checkbox per closable pane
  (ticking reopens it on its default side: left for Project and Views, right for the
  Inspector, bottom for the bottom pane) and **Reset Layout**.
- One layout per mode is saved in `app.ron` (`layouts`, with a version): a saved layout
  without the viewport, with a pane twice, with a floating window or of another version
  is replaced by the default.
- Not docked: the bar and notes, the Video transport bar (under the panes), the
  shader-pack options panel (right edge) and the Deliver page.
- The look is `theme::dock_style`: tab bars on the window background, panes on the panel
  fill, 1 pt rules between them.

### Open projects (M21 task 7b, ADR 0049)

Up to 8 projects can be open (`app/tabs.rs`). With two or more the workspace bar shows a
tab per project in place of the name: the name (shortened, `•` when unsaved) and ✕.

| What | Does |
|---|---|
| New, Open, a recent project, a drop, a job's project, a structure opened from Home | Opens in a new tab right after the front one. An untitled project without changes is replaced instead. A project that's already open: its tab comes to the front |
| 8 open | Opening another is refused with the note "8 projects are open: close one first" |
| Click a tab | Switches: the project opens as Open opens it (its world loads unless it's the world on screen), with its undo history, `•`, render queue, renders, view and variant state, playhead, Video page and notes as they were |
| ✕ | Closes the tab; with unsaved changes asks "Save changes to …?" first. Closing the last project shows Home with an empty untitled project |
| While a render runs | Tabs are greyed; switching, closing and opening into a tab are refused ("A render is running") |
| Back projects | Keep their state on the CPU; only the front project keeps its world and full-size render textures. A saved project with unsaved changes is autosaved once when it goes to the back; back projects don't autosave on the timer |
| Restart | Only the last front project reopens (back tabs aren't saved) |

The dock layout is per mode and shared by all open projects.

### Autosave and recovery (M9 task 9)

| What | Does |
|---|---|
| Autosave | While the project has unsaved changes, every 30 s (from the first change, then from the last autosave; the same state isn't written twice) the project as Save would write it goes to `.autosave.toml` in its folder, or for an untitled project to `untitled.autosave.toml` in the app's settings folder (next to `app.ron`). An older single file has none until it's saved as a folder. Not while a recovery question is open. The render queue and render history save themselves (see "Render queue", "Image workspace") |
| Save | Deletes the autosave (an untitled one too when it becomes a folder) |
| Quit | With unsaved changes (in any open project, asked one project at a time): "Save changes to … before quitting?" Save (Save As for an untitled project; cancelling it cancels the quit) / Don't Save (deletes the autosave) / Cancel. A running render queue asks "Stop rendering and quit?" first, then this |
| New, Open, a recent project, a drop | Don't ask: the open project stays in a tab (M21 task 7b, see "Open projects") |
| ✕ on a project tab | With unsaved changes: "Save changes to …?" (a back project comes to the front first); Don't Save deletes the autosave |
| Home | Doesn't ask: the project stays open behind Continue (task 4) |
| Start-up | The last project opens from its file (its world loads; Home shows it as Continue), not from `app.ron`. An untitled session starts empty (the Project panel's world still reloads, with the camera placed afresh). State from before task 9 (`autosave_era` missing) restores an untitled session once, as before |
| Recovery | When a project opens (start-up, Open, Home, a drop) and its autosave is newer than its file, or at start-up when an untitled autosave exists: "Recover unsaved changes?" — "Castle has changes autosaved 5 min ago that were never saved". **Recover** opens the autosaved state with the file as the baseline (so it shows `•`; Save keeps it); **Discard** deletes the autosave. Recover keeps the autosave until the next Save or Don't Save |

`autosave.rs` holds the timing (`Autosaver`), the paths and `recovery`; `app/recovery.rs`
the tick, the quit and recovery dialogs.

### Image workspace (M9 task 8)

An Image project's workspace (ADR 0022). The bar (see "Workspace bar") holds the mode
"Image", and on the right the engine and **Render**. There is no timeline,
playback, render queue or Output section; the Inspector has no ◆.

| Area | Content |
|---|---|
| Left | Project panel, then the **Views** pane: Views, then **Variants** (M21 task 1) |
| Centre | The live viewport, a finished render, or two renders compared |
| Right | The Inspector (see "Video workspace": Camera, Light, Render, Post) |
| Bottom | The **Renders** strip |

**Views:** saved cameras (position, yaw, pitch, roll, FOV, and since M11 aperture, focus
distance, lens shift, aperture shape and image, projection, orthographic height and eye separation; `View::of`, `apply`, `matches`) as `[[views]]` in the
project.
**Save view** adds "View 1", "View 2" … from the current camera; clicking a name moves the
camera there (and shows the live view); **Rename** edits the name in place (Enter or a click
elsewhere ends it); **Delete** removes it. The view the camera is exactly on is highlighted and its
name goes into renders made from it. Views are part of the project's unsaved changes and,
since M21 task 2, of undo (Save view, Update, Rename and Delete are steps).

**View pictures** (M21 task 2, `view_pictures.rs`): each row starts with a 48 × 27 pt
picture (an empty box without one; outlined white for the view the camera is on; a click
goes there, like the name). Save view takes it from the image the viewport shows for the
bar's engine, shrunk to 256 px on the longest side; ⋯ › **Update** moves the view to the
camera and retakes it (⋯ also holds Rename and Delete). No picture is taken while a render
holds the engines. Pictures stay in memory until Save, which writes the ones the views name
as `views/NNNN.png` (`[[views]] picture`, see scene.md) and deletes the folder's others,
keeping a copy in memory so undo can bring a view back with its picture; Save As copies
them into the new folder. A name is never reused while the project is open and a written
file never changes, so a step only needs the name.

**Variants** (M21 task 1, ADR 0046): saved sun, sky and fog (`[[variants]]`, see
scene.md). **Save variant** adds "Variant 1", "Variant 2" … from the scene's sun, sky and
fog; clicking a name copies them into the scene (and shows the live view); the variant the
scene matches is highlighted; ⋯ holds **Update** (takes the scene's sun, sky and fog),
**Rename** and **Delete**. Everything else (camera, moon and stars, clouds, water, post)
stays the project's. **Render variants** (greyed without variants or while a job runs)
renders the current camera once per variant, in the list's order, from one snapshot of the
project (`project_file::variant_jobs`): each is an ordinary render whose label is
"View · Variant" (the variant's name alone when the camera is on no view). The bar shows
"2 / 3 · 120 / 256 spp"; a finished render starts the next; Stop keeps the current one and
Cancel discards it, and both end the batch, as a failure does. Variant edits are undo steps
and unsaved changes.

**Render** renders the canvas with the bar's engine: the path tracer to the
Render tab's samples (with denoise as set there), the preview and shader packs one frame.
It runs as a still job through the render queue machinery (hidden in Image projects:
loading the project's world and building its pack as needed), into `renders/NNNN.png` in the
project folder (path tracer: also `renders/NNNN.exr`, the radiance before the tonemapper, and
with Snapshots `renders/NNNN_s0064.png`… while it runs; M15); an untitled project is saved first. While it runs the bar shows
"120 / 256 spp" (with Adaptive also "62 % done"; in tiles "Tile 3 / 16 · …"; or "Preparing") and a spinner with **Stop** (path tracer: saves the image as
far as it got, marked "stopped", with its EXR and its dump for Continue) and **Cancel** (throws it away, dump included), and the viewport shows the
render as it accumulates. A finished render joins the strip and is shown.

**Renders strip** (`render_history.rs`): newest first, with a thumbnail (decoded once,
192 px), "#4 · 256 spp" and "pinned". Click shows the render fitted in the centre with its
details ("#4 · Path tracer · 256 spp · 1920 × 1080 · 12 s · Gate"); **Live** or Esc goes
back to the engine. Right-click: **Compare** (with the shown render), **Pin** (always keep) /
Unpin, **Move to Trash** (its EXR, snapshots and dumps go too), **Continue** (M15 task 6: a
stopped path-traced render whose dump, or a tile's dump, exists; queues it again from the dump's project into
the same entry, which keeps its number and pin and adds up the seconds) and **Merge…** (picks
dump files, sums them with `dumps::merge_files`, saves the image, denoised if the project
says so, as a new render; tile dumps merge per tile and are pasted into one image,
`dumps::merge_tiles`). Since M21 task 11 the merge runs on a worker thread
(`dumps::spawn_merge` → `merge_into`), one at a time: the strip shows a spinner and
"Merging", Merge… is greyed until it's done, and the render's number is taken when it
starts, so renders can run meanwhile. The result is picked up every frame on any screen
(`poll_merge`); a merge that ends after its project closed leaves its files unlisted. **Export** (M15 task 1) is a menu of
formats: PNG, PNG 16-bit, JPEG, EXR; the chosen one saves the shown render anywhere
(suggested "<project> 0004.png", the format's extension). Renders with an EXR convert from it
(tonemapped with the curve they were made with, `RenderEntry::tonemapper`); older ones offer
only PNG and JPEG (`render_history::can_export`); JPEG is greyed out ("Too large for JPEG")
for a render with a side over 16 384 px (M22 task 7). The last 20 unpinned renders are kept; older ones are
deleted when a new one arrives; pinned ones never drop. `renders/index.toml` lists them;
an entry whose file was deleted by hand is dropped, and numbers are never reused.

**Compare:** A (the render that was shown) on the left, B on the right, cut at a split you
drag or click (starts in the middle; the cursor shows ↔); labels "A #3" and "B #4". Both are
drawn fitted to A's size.

### Home screen (M9 task 4)

The start screen (ADR 0022; restyled in ADR 0023). Top: the banner ΑΚΤΙΣ (ἀκτίς, Greek for
"ray", in capitals) in GFS Didot, with the Projects and Minecraft tabs on the right and a
rule under both. Projects: **New image** (the primary button), New video, Open (a project
folder, Cmd/Ctrl-O), Open file (a `.toml`), and on the right search, the mode filter (All /
Image / Video), sort (Recent / Name) and Grid / List. There is no sidebar.

| Part | Does |
|---|---|
| Continue | A strip for the open project (thumbnail, name, mode, canvas, world or "loading", "unsaved"), shown when it has a file, a world or a load; Continue (or the thumbnail) shows its workspace |
| Recents | `recent` from `app.ron`, filtered by the mode filter and the search (name or world, ignoring case), sorted by Recent (last opened, default) or Name. Grid: borderless cards that share the row's width (at least 200 pt each) with an outlined 16:9 thumbnail (an empty box without one; white outline for the open project), name with its age ("3 h ago", "Yesterday", then the date; "open" for the open project) and ⋯, then mode and canvas (Video adds `30 fps · 0:10`). List: one row each with a small thumbnail, mode and canvas, world and age. Click opens (asking to save first, as Open does). Empty: "No projects", or "No matches" |
| Project menu | ⋯ on the card or row, or right-click: Open, Reveal (Finder `open -R`, Explorer `/select,`, Linux opens the folder), Duplicate (`"<name> copy"`, `"<name> copy 2"` …; a folder is copied whole except `.autosave.toml`, and the copy goes first in Recents), Rename… (a dialog; refuses a taken name; the open project keeps working under its new path), Remove from recent, Move to Trash… / Move to Recycle Bin… (confirmed; greyed for the open project; `trash` crate) |
| Missing project | Greyed, "Missing" with Locate: a folder (or a `.toml` for an older file) is picked and the entry points there, keeping its place and date |
| Drop | Dropping a project folder or `.aktis.toml` file anywhere on the window opens it (asking to save first); "Drop to open" covers the window while files hover. A structure file (M18 task 4) dropped on a workspace becomes its world (as Open Structure…); dropped on Home it starts a new untitled Image project on it (asking to save the open one first) |
| Minecraft | Installs found and folders added (Add folder, Rescan, Remove), and per instance its game folder, a warning when it has no client jar, and the resource and shader packs added from outside its own folders, each with Forget. Choosing worlds and enabling packs stays in the workspace's Project panel for now |
| Notes | Errors (a failed rename, trash, open or locate) show at the top, with Dismiss |

Saved: `home` in `app.ron` (grid or list, sort). The page, search and filter aren't saved.

### New Project dialog (M9 task 5)

Opened by Home's New Image / New Video and File › New… (Cmd/Ctrl-N, on the open project's
mode). A modal with Image / Video tabs, the mode's presets on the left and the fields on the
right.

| Control | Image | Video |
|---|---|---|
| Presets | Wallpaper HD 1920 × 1080 (default), Wallpaper QHD 2560 × 1440, Wallpaper 4K 3840 × 2160, Ultrawide 3440 × 1440, Phone 1170 × 2532, Square 2048 × 2048, Portrait 1080 × 1350, Poster A4 (300 dpi) 2480 × 3508, Thumbnail 1280 × 720; Custom is shown when the size matches none | 720p, 1080p (default), 1440p, 4K, Vertical 1080 × 1920, Square 1080 × 1080; Custom |
| Size | Width × height, 16–65 536 px (M22 task 7), any parity; Lock keeps the aspect (the other side follows); Swap swaps; "Aspect 16:9" (long ratios as decimals: "2.39:1"); a note when a side is larger than the GPU's `max_texture_dimension_2d` (renders then fit it, as for the output today) | 16–16 384 px, rounded up to even ("Video sizes are rounded up to even") |
| Frame rate, duration | — | 24 / 25 / 30 / 60 fps (default 30); duration 0.5–3 600 s (default 10); the render range is the whole duration |
| Name, location | "Untitled" ("Untitled 2" … when taken); the folder `<Name>.aktis` goes in the location (default `~/Aktis Projects`, created when needed; the last one used is remembered) | Same |
| World (optional) | Instance (only versions with a client jar) and its worlds, starting at the Project panel's choice; "None: choose later" | Same |
| Start from | Blank, a template (M21 task 3, listed first under "Templates"; picking one also sets the mode, canvas, frame rate and length) or a recent project (under "Projects"): its world, packs, engine settings, scene look, variants and output settings, not its camera, timeline or views; picking one fills the world pickers; the sky images its scene names are copied into the new folder | Same |

Switching tabs keeps the size when it suits the other mode (Video needs even sides), else
takes that mode's default. Create is greyed with the reason shown when the name is empty or
the folder already exists; otherwise the line under the fields names the folder it creates.
That line is one line either way (truncated), and the dialog keeps its size between modes:
Image draws the Video rows invisibly, and the shorter presets list is padded with invisible
rows. Enter creates (unless a list is open), as the Create button does.

**Create** asks to save the open project first (as Open does), then writes the project
folder and opens it in the workspace (it goes first in Recents). With a world: `[world]`
takes the instance's client jar, the save, and the Project panel's radius, far radius,
memory budget, Y range and texture cap with the centre at spawn; `[packs]` the instance's
enabled resource packs. The same world as "Start from" keeps that project's centre and
radius. On the world already on screen the new project starts from the current camera;
another world loads with the camera placed as for any new world. Without a world, the note
"New project without a world: choose one in the Project panel and press Load." shows.

Saved: `new_project_location` in `app.ron`.

### Templates (M21 task 3)

File › **Save as Template…** opens a dialog: a name (the project's to start with; a taken
name shows "Replaces the template" and Save replaces it), **World** (off: the template has
no world or packs) and Save / Cancel. A template is a project folder `<Name>.aktis` in the
settings folder's `templates/` (`template.rs`), made by `template::of`:

| Kept | Not kept |
|---|---|
| Mode, canvas, frame rate and length, engine settings, output settings, the scene's sun, sky, fog, clouds, weather, night, water, block light, materials and post, variants; the world and packs with World on; sky images the scene names (copied into the template) | Camera, props, clip box, views, keys and in/out (the range is the whole length) |

The New Project dialog's Start from lists templates by name above the recent projects (see
"New Project dialog"). There are no built-in templates, and templates are removed in the
file manager (none of the app's menus deletes one).

### Inspect a block (M21 task 5)

Inspector › Materials › **Inspect** (greyed without a world; on like the Camera tab's Pick,
and turning one on turns the other off): the cursor is a crosshair and "Click a block"
shows; the next click on the viewport image picks the first visible block under it along
the pinhole ray (`inspect::pick_block`, as Pick does); a click on the sky keeps picking, Esc
cancels. The picked block's card stays at the viewport's bottom left until ✕:

| Line | Shows |
|---|---|
| Title | Block id (`minecraft:oak_stairs`) |
| Position | `x, y, z` |
| One row per property | `facing` `north` … (sorted by key) |
| Biome | The biome at the block ("Desert"), or None where the save had none |
| Material | The override that applies (a block beats a tag, a tag a group, the later of equals wins, as the path tracer resolves it; `inspect::override_for`), or None |

**Edit material** opens the Materials tab with that override chosen; without one it first
adds a block override for the id (an undo step), or notes "Material overrides are full" at
the limit. The card is a snapshot: it isn't updated when the world reloads.

### Copy settings (M21 task 4)

File › **Copy Settings From…** (`copy_settings.rs`; behaviour studied in Chunky's
`SettingsExport`, re-implemented): pick a recent project (the open one isn't listed) or
**Open…** a project folder, tick groups, **Copy**. Copy is greyed until a project reads and
a group is ticked; a project that doesn't read shows why.

| Group | Copies | Ticked at first |
|---|---|---|
| Camera | `[camera]`: placement and lens (the fly camera's override is dropped) | No |
| Sun and sky | `[sun]`, `[sky]`; a relative sky image is copied into the open project's folder (an untitled project gets a note to save) | Yes |
| Water | `[water]` | Yes |
| Fog | `[fog]` | Yes |
| Materials | `[[materials]]` | Yes |
| Post | `[post]` | Yes |
| Render | `[engine]` but the shader pack and its options (they belong to the instance) | Yes |
| Output | `[output]`; only from a Video project to a Video project (greyed otherwise) | No |

Only the chosen groups change; world, packs, clip box, props, keys, views and variants are
never copied. The scene groups are one undo step; Render and Output aren't undo steps, as
other engine and output settings aren't. In a Video project a keyed value keeps following
its keys (Copy changes the base scene).

### Projects and workspaces (M9, design)

Design for M9 ([roadmap](../roadmap.md#m9-projects--workspaces-done), ADR 0022), kept as
the record of the plan; every part is built (M9 closed 2026-12-02), and the sections above
describe what the app does where they differ from this plan.
Built so far: project folders, mode, canvas and views in the file, the recent-projects list
and the library in `app.ron` (task 2; see "Project files" and "Saved state"); the app shell
(task 3): `Screen` (Home / Workspace), the shared `Session`, `app/` split into modules (see
"Modules"); autosave, the quit question and recovery (task 9, see "Autosave and recovery");
the Home screen (task 4, see "Home screen"); the New Project dialog (task 5, see
"New Project dialog"); the Video workspace (task 7, see "Video workspace"); the Image
workspace (task 8, see "Image workspace"); the header with Home, name, mode badge and the canvas chip,
Preview scale, composition guides and safe areas (task 6, see "Canvas"). Home in the header (or File › Home)
leaves the workspace.

**Screens.** The app starts on **Home**; opening or creating a project enters its
**workspace**; Home leaves it (the project stays open behind Continue; changed from the
first design, see ADR 0022's addendum). One project is open at a time. The command
line's `--world` keeps working: it opens an untitled Video project on that world.

**Home:** built in task 4; see "Home screen" above.

**New Project dialog:** built in task 5; see "New Project dialog" above.

**Workspace frame (both modes)**

| Area | Content |
|---|---|
| Bar | ΑΚΤΙΣ (Home) · File · Edit · name (`•` unsaved) · mode · canvas chip `3840 × 2160` (Video adds `30 fps · 0:10`) · engine (Preview / Path tracer / Shader pack) · Video: Animate / Deliver, Render (built: tasks 6–7; one bar since ADR 0023) |
| Left: World | World and selection (today's Project panel minus the install lists), resource packs, shader pack, memory budget |
| Centre | Viewport showing the canvas frame; Fit / 100 %; Preview scale 25 / 50 / 100 % |
| Right: Inspector | Tabs Camera (FOV, roll, speed), Light (sun, sky, fog), Render (engine settings, samples, denoise), Post (exposure, tonemapping) (built: task 7, see "Video workspace") |

**Canvas chip:** a popover with the mode's presets, custom width × height, aspect lock and
orientation swap. A change is one undo step. `camera.fov_y` stays, so a wider canvas shows
more at the sides. **Preview scale** (app-wide, saved in `app.ron`) replaces Render size:
the viewport's engines render at that fraction of the canvas, drawn scaled to fit. Built in
task 6; see "Canvas".

**Image workspace:** built in task 8; see "Image workspace" above.

**Video workspace:** built in task 7; see "Video workspace" above. As designed:

| Page | Content |
|---|---|
| Animate | Viewport with safe areas and the camera path; transport bar under it (⏮, ◀◆, ▶, ◆▶, ⏭, Loop, timecode); ◆ key toggles next to animatable Inspector fields (today's stopwatches); the dope sheet below (today's Timeline tab); Library in the left panel with Orbit… |
| Deliver | Output presets (PNG sequence, H.264, H.265, ProRes; today's `[output]` settings), destination (default `exports/`), ffmpeg, a preview of the frame at the playhead, and the project's render queue |

**Saving and recovery:** built in task 9; see "Autosave and recovery". Home doesn't close
the project (it waits behind Continue); quitting asks.

**Saved state after M9.** `app.ron` keeps: the Minecraft library (today's `extra_dirs`,
`packs`, `shader_packs` lists and `max_texture_size`), the recent-projects list (path, mode,
name, canvas, world name, last opened; cached so Home doesn't read every project; up to
50), the last location, Preview scale, path-tracer view and denoise view settings, ffmpeg
path, panel state. Scene, timeline, output, queue and selection move into the project. Old
saved state is read once: its lists seed the library, its session is dropped (the open
project file, if any, joins the recents).

**Modules:** as planned, with autosave in its own `autosave.rs` and `app/recovery.rs` (see "Modules").

## Open questions

- M21 task 9: one field per English text, so a word used in two senses ("Still" the frame,
  "Still" the water) shares one translation; error chains stay in English. (Default:
  accept; split a field when a translation needs it.)

- M21 task 7b: back tabs aren't restored after a restart, and untitled back projects
  aren't autosaved (a saved one is autosaved once when it goes to the back). (Default:
  accept; save the tabs' paths in `app.ron` if users ask.)
- M21 task 7b: with one project open the bar shows its name, not a tab; a new tab opens
  right after the front one. (Default: accept.)

- Pack options: the Options row counts changes only once the pack has been built, and
  the panel shows the menu of the last build, so screens hidden by an option appear or go
  only after the rebuild. (Default: accept.)

- Props: a new skin or held item reloads the world's assets (seconds on a big world)
  because skins and item textures live in the shared texture array; a missing skin file
  falls back to the default skin with a log line only. (Default: accept.)
- Gizmo: there is no plane handle (drag in two axes at once) and no gizmo for head or limb
  angles; drag the Inspector fields instead. (Decided at M20.)
- Player-head skins looked up by UUID or name aren't cached between loads, so with
  Download on every load asks Mojang again (rate limits: about 200 lookups a minute).
  (Default: accept; cache lookups for a day if worlds with many named heads hit the limit.)

- M18 task 2: painting a chunk set isn't an undo step (the Project panel's Area settings
  aren't in the history), and choosing Radius drops the set. (Default: accept; add undo
  for the Area settings if sets get lost by accident.)
- ADR 0023: a light Graphite theme, if users ask for one. (Default: dark only.)
- A world load that moves the camera (Load, Open with another world) is an undo step, so
  Undo can put the camera back in the old world's coordinates. (Default: keep it; revisit
  if it surprises in use.)

- The memory budget is checked for the engines in use when a load starts; switching to a
  costlier engine afterwards (Shader Pack → Path Tracer) builds its geometry for the radius
  already loaded, which can exceed the budget by up to ~25 %. (Default: accept; the GPU
  out-of-memory scope keeps it from crashing. Revisit with re-centring, task 9.)
- M18: the chunk map reads only the overworld, as loads do, and keeps no tiles on disk (a
  big save is read again each run; about 10–45 ms per region). (Default: accept.)
- Changing the selection doesn't reload by itself; press Load. (Default: explicit loads, since
  a big radius takes seconds.)
- Raw mouse motion units differ by platform (macOS vs Windows raw input), so look speed may
  feel different on each. (Default: tune with a sensitivity setting if it does.)
- M23 task 5: the Chinese table is an agent's draft, waiting for a translator's review.
  (Default: ship it marked as a draft in the changelog until reviewed.)
- M23 task 5: Noto Sans SC is cut to GB2312 plus the table, so rarer characters in names
  (outside GB2312) show as boxes. (Default: accept; ship the full font if users ask, ADR
  0053.)
- M23 task 6: the macOS menu items have native shortcuts, so the in-window shortcut text is
  gone there and the menu runs New/Open/Save even while a non-modal popup is open.
  (Default: accept.)
- M23 task 4: Finder opening is checked by hand only (it needs the installed app); no
  automated test sends an Apple event. (Default: accept.)
- M9: the render queue becomes per project (saved as `queue.toml` in the project folder)
  and runs only while that project is open. (Default: accept; a global queue across
  projects can come later if needed.)
- M9: format-1 files open as Video when their timeline has keys, else Image; Save writes
  a project folder beside the old file and leaves the file alone. (Default: as written.)
- M9: Preview scale is app-wide, not per project. (Default: app-wide.)
- M22 task 7: a streamed PNG holds a row of tiles (~2 GiB for a 16-bit band 65 536 px
  wide); a tiled JPEG frame is still put together in RAM (at most 16 384², ~13 GB with
  denoise and passes). (Default: accept.)
- M22 task 7: Export of a render from the history reads the whole file (16-bit PNG and EXR
  from the EXR copy), so exporting a very large render needs that much memory. (Default:
  accept; streaming exports can come later.)
- M22 task 7: Stop of a denoised streamed frame writes the tile with the denoiser and the
  current tile raw, the tiles before them denoised. (Default: accept.)
- M15: the dump hash changes when a post setting is keyed on the timeline, so such dumps
  don't continue after a post edit. (Default: accept.)
- M21 task 11: a merge that finishes after its project was closed leaves its PNG and EXR
  in `renders/` without a history entry. (Default: accept.)
- M21 task 3: templates can't be renamed or deleted in the app (use the file manager in
  the settings folder's `templates/`). (Default: accept; add a manage list if wanted.)
- M21 task 1: a variant holds only sun, sky and fog, so a night variant uses the project's
  moon and stars and clouds. (Decided at M21; add tables to `[[variants]]` if needed.)
- M21 task 2: autosave writes only the project file, so a recovered project loses the
  pictures of views saved since the last Save (the views come back without them).
  (Default: accept.)
