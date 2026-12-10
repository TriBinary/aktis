# 0047: `.aktis` project folders as a macOS document package

- **Status:** Accepted
- **Date:** 2026-12-07

## Context

Since M9 (ADR 0022) a project is a folder, `<Name>.aktis/`, holding `project.aktis.toml`,
its thumbnail, renders, dumps and more. In Finder it shows as an ordinary folder whose
insides are easy to move or break, and it doesn't look like a document of the app. macOS
can show such a folder as one file (a *package*) when an installed app declares its
extension as a type that conforms to `com.apple.package`. That changes how open dialogs
treat it: folder pickers can no longer choose a package, file pickers can.

## Decision

- `Aktis.app`'s `Info.plist` (written by `scripts/macos-info-plist.sh`) exports the type
  `io.github.tribinary.aktis.project` ("Aktis Project", extension `aktis`, conforming to
  `com.apple.package` and `public.composite-content`) and claims it in
  `CFBundleDocumentTypes` (role Editor, rank Owner, `LSTypeIsPackage`).
- The document icon is drawn by the system from the app icon
  (`CFBundleTypeIconSystemGenerated`), so no second icon is kept in the repository.
- On macOS, every dialog that picks a project (Open…, Home › Locate…, Copy Settings'
  Open…) is a **file** picker accepting `aktis` and `toml` (`project_dir::pick_project`):
  the package when the type is registered, or `project.aktis.toml` inside a plain folder
  when it isn't (a `cargo run` build, or before the app was first opened). Windows and
  Linux keep folder pickers.
- The folder layout and project format are unchanged; a project stays a plain folder on
  disk and on other systems.
- Opening a project by double-clicking it in Finder is **not** handled: it needs the app to
  answer Apple's "open document" events, which winit/eframe don't pass on. Double-clicking
  starts Aktis on the Home screen. (Superseded by the addendum below.)

## Consequences

- Finder shows a project as one item with a document icon once `Aktis.app` has been
  registered by Launch Services (copied to /Applications and opened once).
- "Show Package Contents" is needed to look inside a project in Finder; Terminal and the
  app's own Reveal are unaffected.
- A follow-up can open documents from Finder (an Apple-event handler) without changing the
  type.
- The type identifier must not change once released, or existing projects lose their icon
  until re-registered.

## Alternatives considered

- **A single-file project (zip or SQLite).** Hides the insides too, but renders, dumps and
  autosaves would be rewritten into one file on each save; rejected in ADR 0022.
- **A drawn document icon (`.icns`) from `make-icons.sh`.** Works on older macOS too, but
  adds an asset to keep in step with the app icon; macOS 11+ (the minimum) draws one from
  the app icon.
- **Keeping folder pickers on macOS.** They can't choose a registered package, so Open…
  would break for installed builds.
- **Setting the folder's bundle bit (`SetFile -a B`) on save.** Works without the app, but
  per folder, lost when copied by some tools, and needs a non-standard tool.

## Addendum (2026-12-10, M23 task 4): opening from Finder

- `crates/aktis-app/src/open_documents.rs` handles "open documents" (`aevt`/`odoc`) itself.
  `main` registers an observer for `NSApplicationWillFinishLaunchingNotification` before
  the event loop; at that point AppKit has installed its own Apple-event handlers, and ours
  replaces AppKit's "open documents" one through `NSAppleEventManager`. Winit's
  application delegate is not touched (no method swizzling or added delegate methods).
- The handler reads the event's direct-object list as file URLs, queues their paths and
  wakes the UI. A launch by double-click skips reopening the last project; while running,
  each project opens in a new tab or its tab comes to the front.
- Dependencies: `objc2` 0.6 and `objc2-foundation` 0.3 (the releases winit already uses),
  macOS only. AppKit's notification name is spelled as a string, so no AppKit binding
  crate is needed for this.
- The type identifier and `Info.plist` are unchanged.
