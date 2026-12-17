# Getting started

## Requirements

| Tool | Version | Notes |
|---|---|---|
| Rust | stable, ≥ MSRV in `Cargo.toml` (1.95) | `rust-toolchain.toml` selects stable with rustfmt + clippy |
| macOS | Apple Silicon recommended | Xcode Command Line Tools (`xcode-select --install`) |
| Windows | 10/11 | Visual Studio Build Tools (C++ workload) |
| Minecraft Java Edition | any recent | Needed at runtime for vanilla assets |
| CMake + Python 3 | any recent | For `shaderc` (glslang built from source), a dependency of `aktis-sp` and so of every build of the app since M5 task 3; the first build takes ~1.5 min longer |
| Python 3 + Pillow | any recent | Only to regenerate the app icons (`scripts/make-icons.sh`, macOS; see `ci-and-release.md` → "App icon") |
| Intel Open Image Denoise | 2.5.1 | Nothing to install: the first build downloads it (~50 MB, needs network and the system's `curl` and `tar`; see "Denoiser" below) |
| ffmpeg | any | Optional, for video export in `cargo run` builds (releases ship their own; see "Video export" below) |

IDE: RustRover (JetBrains) or any editor with rust-analyzer.

## Build and run

```sh
cargo run                 # debug build of the app (dependencies are optimised, see Cargo.toml profiles)
cargo run --release       # full optimisation
RUST_LOG=aktis=debug cargo run   # verbose logs (PowerShell: $env:RUST_LOG="aktis=debug")
```

Pick the instance and world in the app's Project panel. You can also load a world directly
from the command line by passing the client jar and a save folder. Prism Launcher on macOS,
for example:

```sh
P="$HOME/Library/Application Support/PrismLauncher"
cargo run --release -- --jar "$P/libraries/com/mojang/minecraft/26.3/minecraft-26.3-client.jar" \
  --world "$P/instances/26.3/minecraft/saves/<save>" --radius 8
```

`aktis --help` lists all flags; controls are in `docs/subsystems/app.md`.

Local builds never check for or install app updates: only the release workflow's builds
(`AKTIS_RELEASE=1` at build time) do. To try the updater against a local mirror, run with
`AKTIS_UPDATE_SOURCES=http://127.0.0.1:8000` (see `docs/subsystems/updates.md`).

## Checks (same as CI)

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
```

The `cargo doc` step fails on doc-comment mistakes such as a bare `<placeholder>` (read as an
unclosed HTML tag); put such text in backticks (`CLAUDE.md` §7).

## Denoiser (feature `denoise`, on by default)

The path tracer's denoiser uses Intel Open Image Denoise, a native library (ADR 0011, ADR 0024).
It is a default feature, and nothing has to be installed. `.cargo/config.toml` points
`OIDN_DIR` at the git-ignored `.oidn/auto`. On the first build, `crates/aktis-pt/build.rs`
downloads the pinned official package for the target there (macOS arm64/x86_64, Windows x64,
Linux x86_64; ~50 MB), checks its SHA-256 and extracts it. Later builds reuse it.
`cargo run` and `cargo test` find the libraries: on macOS and Linux through an rpath, on
Windows because the DLLs are copied next to the binaries.

| To… | Do |
|---|---|
| Build offline or without the denoiser | `cargo build --no-default-features` (also `cargo test --workspace --no-default-features`) |
| Use another OIDN 2.5.x | set `OIDN_DIR` to its folder (e.g. `export OIDN_DIR="$PWD/$(scripts/fetch-oidn.sh)"`); an `OIDN_DIR` in the environment wins over `.cargo/config.toml` |
| Use a system OIDN (pkg-config; Homebrew `open-image-denoise`, Linux packages, Linux arm64) | set `OIDN_DIR` to an empty value |
| Fetch again | delete `.oidn/` |

With `RUST_LOG=info` the app logs `denoiser: Open Image Denoise 2.5.1 (CPU)` at start-up when
the library loads.

## DX12 shader compiler (Windows)

On Windows targets, `crates/aktis-render/build.rs` downloads Microsoft's DXC (`v1.9.2609`,
~31 MB archive, SHA-256 checked) into the git-ignored `.dxc/auto` on the first build and copies
`dxcompiler.dll` next to the binaries, so `cargo run` and `cargo test` compile DX12 shaders
with DXC (ADR 0055). Without it (offline, or the download failed: the build warns) wgpu uses
FXC, which takes many minutes on the path tracer. To fetch again, delete `.dxc/`.

## Video export (ffmpeg)

Releases ship a small LGPL ffmpeg next to `aktis` (ADR 0024). A `cargo run` build has no
bundled one and uses an ffmpeg on `PATH` (e.g. Homebrew's), or one chosen in the Output
section. To use the same ffmpeg the releases ship, build it once (FFmpeg 9.1 from source,
~3 minutes on Apple Silicon; into the git-ignored `.ffmpeg/`) and choose it, or copy it next
to `target/debug/aktis`:

```sh
scripts/build-ffmpeg.sh             # prints the folder holding ffmpeg
```

On Windows the script runs in an MSYS2 MINGW64 shell with `make diffutils tar xz curl
mingw-w64-x86_64-gcc mingw-w64-x86_64-nasm mingw-w64-x86_64-zlib mingw-w64-x86_64-pkgconf`
installed. To package a macOS build yourself, see `ci-and-release.md` → "macOS app bundle".
