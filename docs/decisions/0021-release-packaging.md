# 0021: Releases ship as a `.dmg` with an ad-hoc-signed `Aktis.app` and an Inno Setup installer `.exe`

- **Status:** Accepted
- **Date:** 2026-12-01

## Context

Until now, releases were archives: a `.tar.gz` per macOS architecture and a `.zip` for Windows,
each holding the bare `aktis` binary with the OIDN runtime next to it (ADR 0011). That is not how
desktop apps are usually installed. On macOS a bare binary has no Dock icon or app name, can't
be dragged to Applications, and opens a Terminal window when double-clicked. On Windows a
loose folder has no Start menu entry and no uninstaller. The maintainer asked for a `.dmg` on
macOS and an `.exe` on Windows.

Constraints: no developer certificates yet (Apple Developer ID, Authenticode), the release
runs on GitHub-hosted runners, and no Rust dependencies should be added just for packaging. The
`aktis.exe` can't stand alone either, because it needs the OIDN DLLs beside it.

## Decision

1. **macOS: `Aktis.app` in a `.dmg`, one per architecture.** `scripts/package-macos.sh` builds
   the bundle: `Info.plist` (`io.github.tribinary.aktis`, macOS 11.0+, version from the tag),
   the binary and OIDN dylibs in `Contents/MacOS` (the existing `@executable_path` rpath
   finds them, so `build.rs` is unchanged), docs and licences in `Contents/Resources`. The
   script then builds a UDZO image with `hdiutil`, with a link to `/Applications` beside the
   app. Builds stay separate for arm64 and x86_64. A universal binary would roughly double the
   download (OIDN is ~53 MB per architecture).
2. **Ad-hoc signature.** The dylibs and then the bundle are signed with `codesign --sign -`.
   This needs no certificate. It is required because Apple Silicon refuses unsigned code, and
   because macOS reports a bundle with a missing or broken signature as "damaged". Gatekeeper
   still warns on first launch (users click Open Anyway).
3. **Windows: an Inno Setup installer `.exe`**, `scripts/aktis.iss`. It installs per user
   (`PrivilegesRequired=lowest`, `%LOCALAPPDATA%\Programs\Aktis`), adds a Start menu shortcut,
   an optional desktop shortcut and an uninstaller, and upgrades in place through a fixed
   `AppId`. The runner installs Inno Setup with Chocolatey.
4. **The portable Windows `.zip` stays**, built from the same folder as the installer, for
   users who don't want to install. The macOS `.tar.gz` files are dropped.

## Consequences

- Users install the usual way on both platforms. Release assets are 2 `.dmg`, 1 `.exe`,
  1 `.zip` and `SHA256SUMS.txt`.
- The packaging tools ship with macOS or are installed on the runner, so `Cargo.toml` is unchanged.
- First launch still warns (Gatekeeper, SmartScreen) until real signing arrives. Then the
  same scripts gain a Developer ID identity, the hardened runtime and `notarytool` on macOS
  (the bundled dylibs must be signed with the same identity), and `signtool` on Windows.
- App icon (added after this decision, unreleased): the bundle has `Aktis.icns`
  (`CFBundleIconFile`), the installer `SetupIconFile = aktis.ico`, and `aktis.exe` an icon
  resource from `build.rs`. See `docs/dev/ci-and-release.md` → "App icon".
- `aktis.exe` is a console-subsystem binary, so starting it from the Start menu also opens a
  console window. Fixing that is a code change in `aktis-app` (it has a CLI) and isn't part of
  this decision.
- Release jobs need macOS runners for the `.dmg` (`hdiutil` and `codesign` exist only on macOS).

## Alternatives considered

- **`cargo-bundle` / `cargo-packager`:** they would add a tool and its configuration for steps
  that take only a few lines of shell. They also handle bundled dylibs and Inno Setup less
  directly than the scripts do.
- **`create-dmg` (Homebrew), with a styled window and background:** a nicer window, but an
  extra runner dependency, and it scripts Finder over AppleScript, which can be flaky on CI.
  It can come later along with an icon.
- **WiX / MSI on Windows:** good for enterprise deployment, but the user asked for an `.exe`,
  and WiX v4+ toolsets are heavier to set up. NSIS would work too, but Inno Setup's script is
  simpler and does per-user installs and upgrades out of the box.
- **A bare `aktis.exe` as the `.exe` download:** it can't run without the OIDN DLLs.
  Self-extracting or static linking would mean changing how OIDN ships (ADR 0011).
- **A universal macOS `.dmg`:** a single download, but about twice the size. It can come later
  if users find the choice confusing.
