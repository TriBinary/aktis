# CI and releases

## Workflows (`.github/workflows/`)

| Workflow | Trigger | What it does |
|---|---|---|
| `ci.yml` | push to `main`, every PR | `fmt --check`, `clippy -D warnings`, `test` and `cargo doc` (`RUSTDOCFLAGS=-D warnings`) on **macOS (arm64)** and **Windows (x64)**; the same clippy and tests with the `denoise` feature against the pinned OIDN package (job `denoise`, package cached); docs check on PRs. The tests build glslang from source for `shaderc` (CMake and Python come with the runners; `Swatinem/rust-cache` keeps the build) |
| `release.yml` | push of tag `v*.*.*` (**upstream only**); manual run (dry run, any fork) | Builds release binaries with `--features denoise`, packages them with the OIDN runtime (a `.dmg` on macOS, an installer `.exe` and a `.zip` on Windows), creates a GitHub Release with notes taken from `CHANGELOG.md`. A dry run builds and packages every platform as workflow artifacts (`aktis-<version>-dryrun-…`) and publishes nothing |

Forks run CI too (useful before opening a PR), but `release.yml` is skipped unless
`github.repository == 'TriBinary/aktis'`.

### Docs check

On pull requests, CI fails if files under `crates/` or `Cargo.toml` changed and nothing under
`docs/`, `CHANGELOG.md`, `README.md` or `CLAUDE.md` changed. To bypass it (e.g. pure internal
refactor), add the `no-docs` label to the PR.

## Release artifacts

Packaging is described in ADR 0021.

| Platform | Target | File |
|---|---|---|
| macOS Apple Silicon | `aarch64-apple-darwin` | `aktis-<version>-macos-arm64.dmg` |
| macOS Intel | `x86_64-apple-darwin` | `aktis-<version>-macos-x64.dmg` |
| Windows x64 | `x86_64-pc-windows-msvc` | `aktis-<version>-windows-x64-setup.exe` (installer) |
| Windows x64 | `x86_64-pc-windows-msvc` | `aktis-<version>-windows-x64.zip` (portable) |

Every package carries the binary, `README.md`, `CHANGELOG.md`, the licences, and the
Intel Open Image Denoise runtime (`scripts/bundle-oidn.sh`, ADR 0011): the OIDN core and
CPU device libraries (plus the Metal device on macOS), TBB, and OIDN's licence and
third-party notices in `licenses/oidn/`. This adds ~53 MB per package. The SIL OFL texts
of the bundled fonts (ADR 0023) go in `licenses/fonts/`. The release job
fetches the pinned OIDN package with `scripts/fetch-oidn.sh` and sets
`AKTIS_OIDN_RELEASE=1` so macOS binaries only search `@executable_path`. A
`SHA256SUMS.txt` file is attached as well.

### macOS: `.dmg` (`scripts/package-macos.sh`)

The disk image holds `Aktis.app` and a link to `/Applications`:

```
Aktis.app/Contents/
  Info.plist        io.github.tribinary.aktis, macOS 11.0+, version from the tag,
                    CFBundleIconFile = Aktis
  MacOS/            aktis + the OIDN/TBB dylibs (found through @executable_path)
  Resources/        Aktis.icns, README, CHANGELOG, licences, licenses/oidn/,
                    licenses/fonts/
```

The script signs the dylibs and then the bundle **ad hoc** (`codesign --sign -`, no
certificate), because Apple Silicon won't run unsigned code, and then builds a compressed
image with `hdiutil` (UDZO). Both tools ship with macOS, so the runner needs nothing extra.
To build one locally after a release build:

```sh
scripts/package-macos.sh target/release/aktis .oidn/oidn-2.5.1.arm64.macos 0.1.0 dist/aktis.dmg
```

### Windows: installer `.exe` (`scripts/aktis.iss`)

The workflow copies the binary, docs and OIDN DLLs into a folder, zips that folder (the
portable `.zip`), and compiles the same folder into an [Inno Setup](https://jrsoftware.org/isinfo.php)
installer. The runner gets Inno Setup through `choco upgrade innosetup` (the script needs
6.3 or later). The installer:

- installs per user into `%LOCALAPPDATA%\Programs\Aktis` (no administrator prompt);
- adds a Start menu shortcut, an optional desktop shortcut and an uninstaller
  (Settings → Apps);
- upgrades in place, because the `AppId` in `aktis.iss` stays the same. **Never change it.**

The installer's own icon is `SetupIconFile` (`aktis.ico`); `aktis.exe` carries the same icon
as a Windows resource, which `crates/aktis-app/build.rs` embeds with `winresource` (MSVC's
`rc.exe`, present on the runner). Shortcuts and the uninstaller entry take it from the `.exe`.

### App icon

The icons are committed in `crates/aktis-app/assets/icon/`, generated from the 1024×1024
master `aktis.png` (Apple's icon grid: an 824 px tile with a transparent margin):

| File | Used by |
|---|---|
| `aktis.png` | Master; the README logo |
| `aktis.icns` | `Aktis.app` (`package-macos.sh`), 16–1024 px |
| `aktis.ico` | `aktis.exe` resource and the installer; the tile cropped to a 4% margin (Windows icons don't use Apple's margin), 16–256 px |
| `aktis-256.png` | Window/Dock icon at run time on macOS (it replaces the bundle icon in the Dock while running) |
| `aktis-tile-256.png` | Window/taskbar icon at run time on Windows and Linux |

After changing the master, run `scripts/make-icons.sh` (macOS: `sips`, `iconutil`, and
Python 3 with Pillow) and commit the outputs. CI and release builds only read them.

### Signing

Packages are **not signed with a developer certificate or notarized yet**. On macOS, the
first launch says Apple can't verify the app: users open System Settings → Privacy &
Security → **Open Anyway** (or run `xattr -dr com.apple.quarantine /Applications/Aktis.app`).
On Windows, SmartScreen warns: **More info** → **Run anyway**. Developer ID signing with
notarization, and Authenticode signing, are planned.

## How to release

Released so far: `v0.1.0` (beta, 2026-12-01). 0.1.1 (beta) is prepared in `CHANGELOG.md` →
`## [0.1.1] - 2026-12-02` and `Cargo.toml`, waiting for the `v0.1.1` tag.


1. On a branch: bump `version` in the root `Cargo.toml` (`[workspace.package]`), move the
   `## [Unreleased]` entries in `CHANGELOG.md` under `## [X.Y.Z] - YYYY-MM-DD`, and merge via PR.
2. Tag the merge commit on upstream and push the tag:
   ```sh
   git fetch upstream
   git tag -a vX.Y.Z upstream/main -m "Aktis vX.Y.Z"
   git push upstream vX.Y.Z
   ```
3. `release.yml` checks that the tag matches the Cargo version, builds, and publishes the
   release. Tags containing `-` (e.g. `v0.2.0-beta.1`) are marked as pre-releases.

### Dry run

Actions → Release → Run workflow (on the fork or upstream) builds and packages all three
platforms without the tag check and without publishing. Download the artifacts to check a
package. For example, mount the `.dmg` and run
`RUST_LOG=info /Volumes/Aktis*/Aktis.app/Contents/MacOS/aktis`, which should log
`denoiser: Open Image Denoise 2.5.1 (CPU)`. On Windows, run the installer and start Aktis
from the Start menu.

## Dependabot

`.github/dependabot.yml` opens weekly PRs for Cargo and GitHub Actions updates. Remember that
`wgpu` and `naga` must stay on the major version `eframe` uses, and an `oidn` bump must
come with the matching OIDN version and digests in `scripts/fetch-oidn.sh`.
