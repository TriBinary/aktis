# 0011: Denoising with Intel Open Image Denoise, an optional feature bundled in releases

- **Status:** Accepted; partly superseded by [0024](0024-everything-built-in.md) (`denoise` is
  now a default feature fetched by `crates/aktis-pt/build.rs`; CI has no separate denoise job)
- **Date:** 2026-11-28

## Context

M4 makes the path tracer's images clean at low sample counts. Intel Open Image Denoise
(OIDN) is the standard tool: a trained filter that takes the noisy colour plus first-hit
albedo and normal images (M4 task 1) and runs on the CPU on every platform Aktis targets
(also Metal on Apple GPUs, CUDA/HIP/SYCL elsewhere). It is a native C++ library
(Apache-2.0) of about 50 MB, mostly trained weights, with oneTBB (Apache-2.0) as a
dependency. Building it from source needs CMake, ISPC and TBB. Intel publishes prebuilt
packages for macOS arm64, macOS x86_64 and Windows x64 with SHA-256 digests. The Rust
binding `oidn` (MIT) links the library from `OIDN_DIR` or pkg-config; its version follows
OIDN's.

Constraints: `cargo build` must keep working on a fresh checkout without extra downloads
(CLAUDE.md, CI jobs), both platforms must keep working, and shipped binaries must run without
the user installing anything.

## Decision

1. **Optional Cargo feature.** `aktis-pt` has a feature `denoise` (`dep:oidn`, default
   features: `OIDN_DIR` or pkg-config); `aktis-app` forwards it. Off for a plain
   `cargo build`. The module `aktis_pt::denoise` exists either way: `AVAILABLE` says whether
   OIDN is built in, `probe()` fails with `NotBuilt` without it, so callers need no `cfg`.
2. **Pinned official packages.** `scripts/fetch-oidn.sh` downloads OIDN **2.5.1** for
   `arm64.macos`, `x86_64.macos` or `x64.windows` from the GitHub release, checks the
   published SHA-256 and extracts it into the git-ignored `.oidn/`; its output is the
   `OIDN_DIR`. Developers, CI and the release workflow use the same script. Upgrading OIDN
   means changing the version and digests there and the `oidn` crate version together.
3. **Dynamic linking, libraries next to the binary.** Releases build with
   `--features denoise` and `scripts/bundle-oidn.sh` copies the runtime next to `aktis`:
   the core library, the CPU device, the Metal device (macOS), TBB, and OIDN's licence and
   third-party notices in `licenses/oidn/`. The CUDA, HIP and SYCL device libraries are left
   out (M4 uses the CPU device). macOS binaries get an `@executable_path` rpath
   (`crates/aktis-app/build.rs`); Windows finds DLLs beside the `.exe`.
4. **Developer runs.** With `OIDN_DIR` set, the build scripts of `aktis-pt` and `aktis-app`
   add an rpath to `$OIDN_DIR/lib` on macOS so `cargo run` and the tests find the libraries
   (`AKTIS_OIDN_RELEASE` turns this off for shipped binaries). On Windows, `$OIDN_DIR\bin`
   goes on `PATH`.
5. **CI.** The existing jobs build without the feature. A `denoise` job (macOS arm64,
   Windows x64) fetches the package (cached) and runs clippy and the tests with it.
   `release.yml` gains a manual dry run (`workflow_dispatch`) that builds and packages every
   platform without publishing.
6. **CPU device only in M4**, used through host buffers (readback). GPU devices and buffer
   sharing with wgpu are later work.

## Consequences

- A fresh checkout builds and tests as before; the denoiser is one environment variable and
  one flag away (`docs/dev/getting-started.md`).
- Release archives grow by ~53 MB (61 MB unpacked on macOS arm64), almost all OIDN's weights.
- Features that use OIDN must keep working when `AVAILABLE` is false (the UI hides them).
- macOS release binaries are still unsigned; when signing and notarization come, the bundled
  dylibs must be signed too.
- Linux, Windows arm64 and other targets aren't covered by the fetch script (no official
  package); they can use pkg-config with a system OIDN.
- The release job downloads ~50 MB per platform (cached in CI).

## Alternatives considered

- **Load the library at run time** (`libloading` and our own binding to OIDN's C API): every
  build compiles and the denoiser turns on when the library is found. More code of our own
  for little gain once releases bundle the library. Not chosen (maintainer, 2026-11-28).
- **Build OIDN from source in `build.rs`:** needs CMake, ISPC and TBB on every machine and
  long builds. Not chosen.
- **The `oidn` crate's `bundled` feature:** downloads the package from its build script,
  into the crate's folder in the Cargo registry, and pulls an HTTP client and archive crates
  into the build. Network access from a build script and writes into the registry are
  harder to cache and audit than one pinned script; not chosen.
- **Always on (feature on by default):** every contributor and CI job would need the
  download. Not chosen.
- **A built-in GPU denoiser** (à-trous / SVGF-style filter in WGSL) instead of OIDN: no
  native dependency, but far lower quality on path-traced stills. Possible later as a
  fallback for builds without OIDN.
