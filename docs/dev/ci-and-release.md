# CI and releases

## Workflows (`.github/workflows/`)

| Workflow | Trigger | What it does |
|---|---|---|
| `ci.yml` | push to `main`, every PR | `fmt --check`, `clippy -D warnings`, `test` on **macOS (arm64)** and **Windows (x64)**; the same clippy and tests with the `denoise` feature against the pinned OIDN package (job `denoise`, package cached); docs check on PRs. The tests build glslang from source for `shaderc` (CMake and Python come with the runners; `Swatinem/rust-cache` keeps the build) |
| `release.yml` | push of tag `v*.*.*` (**upstream only**); manual run (dry run, any fork) | Builds release binaries with `--features denoise`, packages them with the OIDN runtime, creates a GitHub Release with notes taken from `CHANGELOG.md`. A dry run builds and packages every platform as workflow artifacts (`aktis-<version>-dryrun-…`) and publishes nothing |

Forks run CI too (useful before opening a PR), but `release.yml` is skipped unless
`github.repository == 'TriBinary/aktis'`.

### Docs check

On pull requests, CI fails if files under `crates/` or `Cargo.toml` changed and nothing under
`docs/`, `CHANGELOG.md`, `README.md` or `CLAUDE.md` changed. To bypass it (e.g. pure internal
refactor), add the `no-docs` label to the PR.

## Release artifacts

| Platform | Target | File |
|---|---|---|
| macOS Apple Silicon | `aarch64-apple-darwin` | `aktis-<version>-macos-arm64.tar.gz` |
| macOS Intel | `x86_64-apple-darwin` | `aktis-<version>-macos-x64.tar.gz` |
| Windows x64 | `x86_64-pc-windows-msvc` | `aktis-<version>-windows-x64.zip` |

Each archive contains the binary plus `README.md`, `CHANGELOG.md` and the licences, and the
Intel Open Image Denoise runtime next to the binary (`scripts/bundle-oidn.sh`, ADR 0011):
the OIDN core and CPU device libraries (plus the Metal device on macOS), TBB, and OIDN's
licence and third-party notices in `licenses/oidn/`. This adds ~53 MB per archive. The
release job fetches the pinned OIDN package with `scripts/fetch-oidn.sh` and sets
`AKTIS_OIDN_RELEASE=1` so macOS binaries only search `@executable_path`. A
`SHA256SUMS.txt` file is attached as well. Binaries are **not signed or notarized yet**. On
macOS, users must right-click → Open (or `xattr -d com.apple.quarantine aktis`). Signing,
notarization and a `.app` bundle are planned.

## How to release

Released so far: none tagged yet; 0.1.0 (beta) is prepared in `CHANGELOG.md` → `## [0.1.0] - 2026-12-01`
and `Cargo.toml`, waiting for the `v0.1.0` tag.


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
platforms without the tag check and without publishing. Download the artifacts to check an
archive, e.g. that `aktis` starts and logs `denoiser: Open Image Denoise 2.5.1 (CPU)` with
`RUST_LOG=info`.

## Dependabot

`.github/dependabot.yml` opens weekly PRs for Cargo and GitHub Actions updates. Remember that
`wgpu` and `naga` must stay on the major version `eframe` uses, and an `oidn` bump must
come with the matching OIDN version and digests in `scripts/fetch-oidn.sh`.
