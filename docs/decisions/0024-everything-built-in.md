# 0024: Every feature is built in: the denoiser is a default feature and releases ship an LGPL ffmpeg

- **Status:** Accepted
- **Date:** 2026-12-03
- **Supersedes:** parts of [0011](0011-denoising-with-oidn.md) (feature off by default, CI's
  separate denoise job) and of [0018](0018-animation-tracks-and-frame-output.md) (the user's
  own ffmpeg only, never bundled)

## Context

The maintainer asked that the denoiser be fully bundled and that users can reach every feature
without installing anything. Two things fell short:

- **Denoiser.** Releases already shipped OIDN (ADR 0011), but `denoise` was off by default. A
  plain `cargo build` or `cargo run` had no denoiser until a developer fetched OIDN, set
  `OIDN_DIR` and passed `--features denoise` (and on Windows, put the DLLs on `PATH`).
- **Video export.** MP4 and MOV needed the user's own ffmpeg (ADR 0018). Without it the video
  formats were greyed out. ADR 0018 didn't bundle ffmpeg because common builds include x264/x265
  (GPL) and carry patent risk for H.264/H.265.

The `oidn` crate's build script runs before ours and reads `OIDN_DIR`, so our build script can't
pass it a path at run time. It doesn't check that the folder exists, though, and linking happens
after every build script has run.

## Decision

1. **`denoise` is a default feature** of `aktis-pt` and `aktis-app`. The workspace depends on
   `aktis-pt` with `default-features = false`, so `aktis-app`'s own default turns the feature
   on and `--no-default-features` turns it off for the whole build.
2. **`.cargo/config.toml` sets `OIDN_DIR` to `.oidn/auto`** (relative to the workspace,
   git-ignored). An `OIDN_DIR` already in the environment wins: CI and the release use the
   pinned script's folder; an empty value means pkg-config.
3. **`crates/aktis-pt/build.rs` fills `.oidn/auto`** when `OIDN_DIR` points there. It
   downloads the official OIDN 2.5.1 package for the target (macOS arm64/x86_64, Windows x64,
   Linux x86_64) with the system's `curl`, checks Intel's published SHA-256 (`shasum`,
   `sha256sum` or `certutil`) and extracts it with `tar`. On Windows it uses the System32 tools,
   whose `tar` also reads `.zip`. A marker file names the package, so a later build or another
   target refetches only when needed. No new crates. Other targets fail with a message that
   lists the three ways out.
4. **Developer runs work as they are.** On macOS and Linux the binaries and tests get an rpath
   to `$OIDN_DIR/lib`. On Windows the build script copies the OIDN and TBB DLLs into
   `target/<profile>` and into its `OUT_DIR`. It adds that `OUT_DIR` as a link-search path,
   which Cargo puts on `PATH` for `cargo run` and `cargo test`.
5. **Releases ship a small LGPL ffmpeg built from source.** `scripts/build-ffmpeg.sh` builds
   the pinned FFmpeg 9.1 release (SHA-256 checked) with `--disable-everything`. It enables only
   what Aktis uses: PNG in, MP4/MOV out, BT.709 scaling, ProRes (`prores_ks`), and for the
   encode test, reading the result back. For H.264 and H.265 it uses the operating system's own
   encoders: **VideoToolbox** on macOS and **Media Foundation** on Windows (a static MinGW
   build in MSYS2). No GPL or non-free parts, no x264/x265, and no patent licence for us to
   carry (the OS vendor licenses its encoders). Binaries: about 5 MB on macOS.
6. **The ffmpeg sits next to `aktis`** (`Aktis.app/Contents/MacOS`, the Windows install
   folder). Lookup order: the executable chosen in the Output section, then the bundled one,
   then `PATH` and the usual install folders (unchanged).
7. **Encoder choice follows the ffmpeg in use.** `ffmpeg -encoders` is read when ffmpeg is
   found. H.264 uses `libx264` if present, else `h264_videotoolbox`, else `h264_mf`; H.265
   likewise. A user's GPL ffmpeg (chosen, or found when no bundled one exists) keeps CRF and
   x264/x265. The system encoders take a bitrate derived from the CRF setting, the frame size
   and the frame rate (0.1 bit per pixel at CRF 23, doubling every 6 steps lower, 60 % of that
   for H.265), so the Quality control keeps its meaning. A format with no encoder in the ffmpeg
   in use is greyed out ("Not in this ffmpeg").
8. **LGPL compliance.** Each package carries `licenses/ffmpeg/` (the LGPL 2.1 text, FFmpeg's
   `LICENSE.md` and `SOURCE.txt` with the source URL, digest and configure line). Each GitHub
   Release attaches the exact source archive (`ffmpeg-9.1.tar.xz`). ffmpeg runs as a separate
   process, as before.
9. **CI.** The Clippy & test jobs build with the denoiser (OIDN download cached). They also
   run clippy with `--no-default-features`. The separate `denoise` job is gone. A new `ffmpeg`
   job (macOS, Windows) builds the bundled ffmpeg (cached) and runs the encode test with it.

## Consequences

- A fresh checkout builds with the denoiser after a ~50 MB download on the first build. Offline
  builds need `--no-default-features` (or an existing `OIDN_DIR`).
- Release users have the denoiser and video export with nothing to install; packages grow by
  ~5 MB.
- Quality with the bundled ffmpeg is the system encoders', not x264's: good at the bitrates
  used, but less efficient per byte. Users who want x264/x265 choose their own ffmpeg.
- **H.265 on Windows** needs a hardware HEVC encoder (most GPUs since ~2016) or Microsoft's
  HEVC Video Extensions. Without one the encode fails with ffmpeg's message. H.264 and ProRes
  always work.
- The release workflow builds ffmpeg on every platform (~10 minutes uncached; cached on the
  script's hash). The Windows job needs MSYS2 (`msys2/setup-msys2`).
- Upgrading FFmpeg means changing the version and digest in `scripts/build-ffmpeg.sh`;
  upgrading OIDN means changing `crates/aktis-pt/build.rs`, `scripts/fetch-oidn.sh`,
  `aktis_pt::denoise::OIDN_VERSION` and the `oidn` crate together.
- The FFmpeg digest was recorded from ffmpeg.org on 2026-12-03 (FFmpeg publishes GPG
  signatures, not digests); checking the `.asc` signature is left to whoever bumps it.

## Alternatives considered

- **Keep `denoise` opt-in for source builds:** releases were already complete, but
  contributors and `cargo run` users would keep missing a feature. Not chosen.
- **The `oidn` crate's `bundled` feature:** downloads from its build script into the Cargo
  registry and pulls an HTTP client, TLS and archive crates into the build (ADR 0011). Not
  chosen; the system tools do the same job without new dependencies.
- **A GPL ffmpeg with x264/x265:** best quality per byte, but GPL distribution duties and
  patent exposure for H.264/H.265 encoders we'd ship. Not chosen.
- **OpenH264 (BSD) and kvazaar (BSD) in an LGPL ffmpeg:** consistent software encoders on every
  machine, but the patent licence only covers Cisco's own binaries, and more libraries to
  build. Not chosen.
- **Prebuilt LGPL ffmpeg downloads** (e.g. BtbN's Windows builds): no macOS equivalent, and
  rolling assets get pruned, so a pinned digest stops working. Not chosen.
- **A Rust-native encoder in-process:** no mature H.265 or ProRes encoder. Not chosen.
