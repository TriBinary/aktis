# CI and releases

## Workflows (`.github/workflows/`)

| Workflow | Trigger | What it does |
|---|---|---|
| `ci.yml` | push to `main`, every PR | `fmt --check`, `clippy -D warnings`, `test` (`--no-fail-fast`: one run shows every failing test binary; images a failed GPU comparison saves in `target/tmp` are uploaded as `failed-images-<OS>`) and `cargo doc` (`RUSTDOCFLAGS=-D warnings`) on **macOS (arm64)** and **Windows (x64)**, with the default `denoise` feature (the OIDN download in `.oidn/` is cached, and on Windows the DXC download in `.dxc/`, ADR 0055), plus clippy with `--no-default-features`; job `ffmpeg` builds the bundled LGPL ffmpeg (`scripts/build-ffmpeg.sh`, cached; MSYS2 on Windows) and runs the encode test with it (`AKTIS_TEST_FFMPEG`); docs check on PRs. The tests build glslang from source for `shaderc` (CMake and Python come with the runners; `Swatinem/rust-cache` keeps the build) |
| `release.yml` | push of tag `v*.*.*` (**upstream only**); manual run (dry run, any fork) | Builds release binaries (the denoiser is a default feature) and the LGPL ffmpeg, packages them with the OIDN runtime (a `.dmg` on macOS, an installer `.exe` and a `.zip` on Windows), creates a GitHub Release with notes taken from `CHANGELOG.md`, attaches the ffmpeg source archive and the signed update manifest (ADR 0057). A dry run builds and packages every platform as workflow artifacts (`aktis-<version>-dryrun-…`) and publishes nothing |

Forks run CI too (useful before opening a PR), but `release.yml` is skipped unless
`github.repository == 'TriBinary/aktis'`.

### Docs check

On pull requests, CI fails if files under `crates/` or `Cargo.toml` changed and nothing under
`docs/`, `CHANGELOG.md`, `README.md` or `CLAUDE.md` changed. To bypass it (e.g. pure internal
refactor), add the `no-docs` label to the PR.

## Release artifacts

Packaging is described in ADR 0021; the bundled ffmpeg in ADR 0024.

| Platform | Target | File |
|---|---|---|
| macOS Apple Silicon | `aarch64-apple-darwin` | `aktis-<version>-macos-arm64.dmg` |
| macOS Intel | `x86_64-apple-darwin` | `aktis-<version>-macos-x64.dmg` |
| Windows x64 | `x86_64-pc-windows-msvc` | `aktis-<version>-windows-x64-setup.exe` (installer) |
| Windows x64 | `x86_64-pc-windows-msvc` | `aktis-<version>-windows-x64.zip` (portable) |
| All | | `ffmpeg-9.1.tar.xz`: the exact source of the bundled ffmpeg (LGPL) |
| All | | `aktis-update.json` and `aktis-update.json.minisig`: the signed update manifest installed apps read (only with the `UPDATE_SIGNING_KEY` secret; see "App updates") |

Every package carries the binary, `README.md`, `CHANGELOG.md`, the licences, and the
Intel Open Image Denoise runtime (`scripts/bundle-oidn.sh`, ADR 0011): the OIDN core and
CPU device libraries (plus the Metal device on macOS), TBB, and OIDN's licence and
third-party notices in `licenses/oidn/`. This adds ~53 MB per package. Windows packages also
carry DXC's `dxcompiler.dll` next to `aktis.exe` (from `.dxc/auto`, which the build fetches;
ADR 0055), with its licence files in `licenses/dxc/`. The SIL OFL texts
of the bundled fonts (ADR 0023) go in `licenses/fonts/`. Every package also has **ffmpeg**
next to the binary (`ffmpeg` / `ffmpeg.exe`, ~5 MB; ADR 0024), built by
`scripts/build-ffmpeg.sh` from the pinned FFmpeg 9.1 source with only the parts Aktis uses
and the system's H.264/H.265 encoders (VideoToolbox, Media Foundation). Its LGPL text,
`LICENSE.md` and `SOURCE.txt` (source URL, digest, configure line) go in `licenses/ffmpeg/`.
The x86_64 macOS ffmpeg is cross-compiled on the arm64 runner; the Windows one is a static
MinGW build in MSYS2 (`msys2/setup-msys2`). Both are cached on the script's hash. The release job
fetches the pinned OIDN package with `scripts/fetch-oidn.sh` and sets
`AKTIS_OIDN_RELEASE=1` so macOS binaries only search `@executable_path`. A
`SHA256SUMS.txt` file is attached as well.

### macOS: `.dmg` (`scripts/package-macos.sh`)

The disk image holds `Aktis.app` and a link to `/Applications`:

```
Aktis.app/Contents/
  Info.plist        io.github.tribinary.aktis, macOS 11.0+, version from the tag,
                    CFBundleIconFile = Aktis; exports the `.aktis` project type
                    as a document package (scripts/macos-info-plist.sh, ADR 0047)
  MacOS/            aktis, ffmpeg, the OIDN/TBB dylibs (found through @executable_path)
  Resources/        Aktis.icns, README, CHANGELOG, licences, licenses/oidn/,
                    licenses/fonts/, licenses/ffmpeg/
```

`scripts/macos-info-plist.sh <version>` prints the `Info.plist`; the packaging script
checks it with `plutil -lint`. Its exported type (`io.github.tribinary.aktis.project`,
extension `aktis`, conforming to `com.apple.package`) makes Finder show project folders
as one file with a document icon the system draws from the app icon
(`CFBundleTypeIconSystemGenerated`). **Never change the type identifier.**

The script signs the dylibs, ffmpeg and then the bundle **ad hoc** (`codesign --sign -`, no
certificate), because Apple Silicon won't run unsigned code, and then builds a compressed
image with `hdiutil` (UDZO). Both tools ship with macOS, so the runner needs nothing extra.
To build one locally after a release build:

```sh
AKTIS_OIDN_RELEASE=1 cargo build --release -p aktis-app
scripts/package-macos.sh target/release/aktis .oidn/auto "$(scripts/build-ffmpeg.sh)" 0.1.0 dist/aktis.dmg
```

### Windows: installer `.exe` (`scripts/aktis.iss`)

The workflow copies the binary, docs, OIDN DLLs and `ffmpeg.exe` (with `licenses/ffmpeg/`) into a folder, zips that folder (the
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

Released so far: `v0.1.0` (beta, 2026-12-01), `v0.1.1` (beta, 2026-12-02), `v0.2.0` (beta,
2026-12-10). 0.2.1 (beta) is prepared in `CHANGELOG.md` → `## [0.2.1] - 2026-12-17` and
`Cargo.toml`, waiting for the `v0.2.1` tag.


1. On a branch: bump `version` in the root `Cargo.toml` (`[workspace.package]`), move the
   `## [Unreleased]` entries in `CHANGELOG.md` under `## [X.Y.Z] - YYYY-MM-DD`, update the
   README feature list if needed, the roadmap's releases table and the "Released so far"
   line above, and merge via PR. With Claude Code, ask "update the version to X.Y.Z": the
   `bump-version` skill (`.claude/skills/bump-version/SKILL.md`) does this step, runs the
   checks and proposes the commit message; it never commits, pushes or tags.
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
`denoiser: Open Image Denoise 2.5.1 (CPU)` and `ffmpeg 9.1 at …/Aktis.app/Contents/MacOS/ffmpeg`.
On Windows, run the installer and start Aktis from the Start menu; the Output section's
ffmpeg line shows 9.1 with the install folder's `ffmpeg.exe` on hover.

## App updates

Installed apps find new releases through `aktis-update.json`, a list of each package's
size and SHA-256 signed with minisign (ADR 0057, [updates.md](../subsystems/updates.md)).

- The build step sets `AKTIS_RELEASE=1`: only those binaries install updates.
- The publish job writes the manifest with `scripts/update-manifest.sh`, signs it with the
  `UPDATE_SIGNING_KEY` secret (`minisign` from apt), checks the signature against the first
  key in `crates/aktis-update/src/keys.rs`, and attaches both files. Without the secret
  it warns and publishes the release without them. With the secret but no key in
  `keys.rs`, it fails.
- `scripts/aktis.iss` restarts the app after a silent install run with `/RELAUNCH=1`.

### Update signing key

One-time setup by the maintainer (keep `aktis-update.key` offline as well; a lost key
means users must install the next release by hand):

```sh
minisign -G -W -p aktis-update.pub -s aktis-update.key   # -W: no password, for CI
```

1. Put the second line of `aktis-update.pub` (it starts with `RW`) in `PUBLIC_KEYS` in
   `crates/aktis-update/src/keys.rs`, and release that.
2. Add the whole of `aktis-update.key` as the repository secret `UPDATE_SIGNING_KEY`
   (upstream only).
3. To change keys, list the old and new public keys for one release, then switch the
   secret, then drop the old key from `keys.rs`.

## Dependabot

`.github/dependabot.yml` opens weekly PRs for Cargo and GitHub Actions updates. `wgpu` and
`naga` must stay on the major version `eframe` uses, so Dependabot ignores their major
updates: bump them by hand together with the `eframe` release that moves to the new wgpu.
After a bump, `cargo tree -i wgpu` must show one version (it reports an ambiguity if there
are two). An `oidn` bump must come with the matching OIDN version and digests in `scripts/fetch-oidn.sh` and
`crates/aktis-pt/build.rs`. FFmpeg isn't a Cargo dependency: bump it by hand in
`scripts/build-ffmpeg.sh` (version and SHA-256).
