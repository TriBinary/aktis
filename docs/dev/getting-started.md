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
| Intel Open Image Denoise | 2.5.1 | Optional: only for the `denoise` feature (see "Denoiser" below); `curl` and `tar`/`unzip` to fetch it |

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

## Checks (same as CI)

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
```

The `cargo doc` step fails on doc-comment mistakes such as a bare `<placeholder>` (read as an
unclosed HTML tag); put such text in backticks (`CLAUDE.md` §7).

## Denoiser (optional, feature `denoise`)

The path tracer's denoiser uses Intel Open Image Denoise, a native library (ADR 0011). A
plain `cargo build` leaves it out. To build with it, fetch the pinned official package
(macOS arm64/x86_64, Windows x64; ~50 MB, checked against its SHA-256, into the git-ignored
`.oidn/`) and point `OIDN_DIR` at it:

```sh
export OIDN_DIR="$PWD/$(scripts/fetch-oidn.sh)"
cargo run --release --features denoise
cargo test --workspace --features aktis-pt/denoise,aktis-app/denoise
```

On Windows, run the script from Git Bash, then in PowerShell:

```powershell
$env:OIDN_DIR = "$PWD\.oidn\oidn-2.5.1.x64.windows"
$env:PATH = "$env:OIDN_DIR\bin;$env:PATH"   # the DLLs must be on PATH for cargo run/test
cargo run --release --features denoise
```

On macOS the build adds an rpath to `$OIDN_DIR/lib`, so nothing else is needed. A system
OIDN found by pkg-config (e.g. Homebrew `open-image-denoise`, Linux packages) works without
`OIDN_DIR`. With `RUST_LOG=info` the app logs `denoiser: Open Image Denoise 2.5.1 (CPU)` at
start-up when the library loads.

