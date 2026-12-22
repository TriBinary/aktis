# External dependencies

All versions are pinned in the root `Cargo.toml` under `[workspace.dependencies]`. Crates
reference them with `dep.workspace = true`.

**Status:** `Used` = a crate depends on it now · `Planned` = declared in the workspace, not yet
used.

## GPU & UI

| Crate | Version | Used by | Status | Purpose / notes |
|---|---|---|---|---|
| `wgpu` | 30 | render, pt, sp | Used | GPU API over Metal / DX12 / Vulkan. **Must match the wgpu major version used by `eframe`** (egui-wgpu shares the device). sp enables `naga-ir` (`ShaderSource::Naga`: pipelines are built from the compiled naga modules). |
| `eframe` | 0.38 | app | Used | egui windowing + wgpu integration. 0.38 uses wgpu 30. Features: `wgpu`, `default_fonts`, `persistence` (+ `x11`, `wayland` on Linux). |
| `egui_dock` | 0.23 | app | Used | Dockable workspace panes (M21 task 7a, ADR 0048). Feature `serde` (layouts saved in `app.ron`). 0.23 is the release for egui 0.38. MIT. Brings `duplicate` and `paste` (proc macros; `paste` is archived upstream, RUSTSEC-2024-0436, informational only). |
| `egui` | 0.38 | app | Used | Immediate-mode UI. Since 0.37, `eframe::App::ui(&mut Ui, …)` replaces `update(&Context, …)`, and `egui::Panel` replaces `SidePanel`. Feature `monochrome_emoji_fonts` (since 2026-12-02): egui 0.37's default fonts no longer include the emoji fonts, so symbols such as ⏶ ⏷ ✕ ⚠ drew as boxes; it adds NotoEmoji and emoji-icon-font (about 0.7 MB of binary). |
| `naga` | 30 | pt (tests), sp | Used | Shader translation/validation. pt: validates `trace.wgsl` in a unit test (`wgsl-in`), so CI without a GPU catches WGSL errors. sp: `spv-in` (SPIR-V from glslang → module, validated, uniform offsets read back); its tests add `msl-out`/`hlsl-out` (census). Same major version as wgpu. |
| `bytemuck` | 1 | render, pt, sp | Used | Safe casting of GPU buffer structs (sp: `PackVertex`). |
| `pollster` | 1 | render, pt (tests), sp, app | Used | Blocking on wgpu futures in tests; app: opening the GPU device for `aktis render` (M15 task 11); sp: reading the error scope after building a pipeline; render: reading the out-of-memory scope around uploads (`catch_out_of_memory`, M8 task 3). |
| `shaderc` | 0.10 | sp | Used | GLSL → SPIR-V via glslang for shader packs (ADR 0004, ADR 0014), and its preprocessor with an include callback. Feature `build-from-source`: always builds glslang (~1.5 min the first time on an M5 Max), never a system or Vulkan SDK library; needs CMake, Python 3 and a C++ toolchain for every build of `aktis-sp` and the app. |

## Data & formats

| Crate | Version | Used by | Status | Purpose / notes |
|---|---|---|---|---|
| `glam` | 0.34 | assets, world, scene, render, pt, sp, app | Used | Vector/matrix math (`serde`, `bytemuck` features). |
| `serde` | 1 | assets, world, scene, render, update, app | Used | Serialization derive (render: `ImageFormat`, M15). |
| `serde_json` | 1 | assets, world, sp, app, update | Used | Blockstate/model JSON; world: text components of pre-1.21.5 signs (JSON strings, M16); sp: custom textures' `.mcmeta` filtering; app: Mojang's profile answers for skins (M16), and tests parse saved settings; update: the update manifest and GitHub's release list. |
| `base64` | 0.23 | assets (render, app, update: tests only) | Used | Decodes a player profile's `textures` property (M16 task 4). MIT/Apache-2.0; same version `ureq` uses. |
| `toml` | 1 | scene, app | Used | Scene files and the timeline (scene); project files (app). |
| `ron` | 0.12 | scene, app (tests only) | Used | Tests decode the saved state the way eframe's `persistence` does; keep on eframe's version. |
| `zip` | 9 | assets, sp, update, app (tests only) | Used | Reading the client jar and zipped resource packs (`deflate` only); zipped shader packs (`ShaderPack::open`); app tests write a handmade jar for `aktis render`; update: unpacks the portable Windows `.zip` (ADR 0057). |
| `zstd` | 0.14 | pt | Used | Compresses render dumps (level 3; M15 task 6, ADR 0032). Builds the zstd C library with the `cc` crate (C toolchain, already needed on both platforms). |
| `image` | 0.25 | assets, render, sp, app (pt: tests only) | Used | PNG decode/encode; `jpeg` (M15 task 1) writes JPEG exports and frames (brings `zune-jpeg`, MIT/Apache-2.0/Zlib, already in the tree); `hdr` and `exr` (M12 task 2) decode HDRI skies (`aktis_render::sky::env::load_map`), bringing `exr` (BSD-3-Clause) with `lebe` (BSD-3-Clause) and `zune-inflate` (MIT/Apache-2.0/Zlib); render: PNG export; app: decoding project thumbnails on the Home screen (M9 task 4); sp: a pack's custom textures (`texture.noise`, `texture.<stage>.<name>`, `customTexture.<name>`), and its tests write handmade textures. |
| `exr` | 1.74 | render | Used | Multilayer OpenEXR output and reading (M15 task 1, ADR 0030): `aktis_render::export::write_exr` / `read_exr`; `image` writes only one RGBA layer. BSD-3-Clause; already in the tree through `image`, the same release; its default `rayon` feature compresses lines in parallel (adds `rayon-core`, already in the tree). Since M22 task 7 its block writer also streams tiled EXRs (`export::TileStream`). |
| `png` | 0.18 | render | Used | Streamed PNG output of tiled frames (M22 task 7, ADR 0050): `export::TileStream` writes rows through `png::StreamWriter` a row of tiles at a time; `image` encodes only whole images. MIT/Apache-2.0; already in the tree through `image`, the same release. |
| `fastanvil` | 0.32 | world | Used | Region (`.mca`) reading and chunk decoding. |
| `fastnbt` | 2 | world; app (dev) | Used | NBT via serde (chunks, `level.dat`, structure files). The app's tests write a handmade structure file with it (M18 task 4). |
| `flate2` | 1 | world, app (tests only) | Used | Gzip for `level.dat` (app tests write a handmade one). Already in the tree through `fastanvil`; pure Rust backend (miniz_oxide). |

## Rendering extras

| Crate | Version | Used by | Status | Purpose / notes |
|---|---|---|---|---|
| `oidn` | 2.5 | pt (feature `denoise`, on by default) | Used | Intel Open Image Denoise binding (MIT); default features (finds the library through `OIDN_DIR` or pkg-config; brings `pkg-config`, `bitflags`, `num_enum`). Links the native OIDN library dynamically (Apache-2.0, with oneTBB, Apache-2.0): 2.5.1, which `crates/aktis-pt/build.rs` downloads into `.oidn/auto` with the system's `curl`/`tar` (`.cargo/config.toml` sets `OIDN_DIR`; ADR 0024) and the release fetches with `scripts/fetch-oidn.sh`, shipped next to `aktis` in releases with its licence files. Keep the crate version on the OIDN version the script pins. Its `clean_aux()` sets a misnamed parameter (no effect) and its `RT` filter can't prefilter aux images; we use neither. ADR 0011. |

## Utilities

| Crate | Version | Used by | Status | Purpose / notes |
|---|---|---|---|---|
| `thiserror` | 2 | all libs | Used | Error enums in libraries. |
| `anyhow` | 1 | app | Used | Error handling in the binary only. |
| `log` | 0.4 | most (scene since M7: timeline load warnings) | Used | Logging facade. |
| `env_logger` | 0.11 | app | Used | Log output (`RUST_LOG=aktis=debug`). |
| `rayon` | 1 | world, render, pt | Used | Parallel chunk parsing and section building (world, M8 task 2b); parallel meshing of sections; parallel quad-grid build. |
| `directories` | 6 | assets, app | Used | OS-specific data folders for finding vanilla and Prism Launcher installs; app: the cache folder for player-head skins (M16). |
| `ureq` | 3 | app, update | Used | Downloads player-head skins when the user turns it on (M16 task 4, ADR 0036); update: manifests and packages (ADR 0057). MIT/Apache-2.0. `default-features = false`, features `rustls` and `gzip`: pulls in `rustls` with `ring` (C and assembly built by `cc`; no OpenSSL, no extra tools on macOS or Windows MSVC) and `webpki-roots` (Mozilla's root certificates, CDLA-Permissive-2.0). |
| `rfd` | 0.18 | app | Used | Native folder dialog ("Add folder…" in the project panel). |
| `objc2` | 0.6 | app (macOS only) | Used | Objective-C runtime bindings: the Apple-event handler class that opens projects double-clicked in Finder (M23 task 4, ADR 0047). MIT. The release winit already pulls in. |
| `objc2-foundation` | 0.3 | app (macOS only) | Used | Foundation bindings for that handler (`NSAppleEventManager`, `NSAppleEventDescriptor`, `NSNotificationCenter`, `NSURL`); default features off, only those classes. MIT. Already in the tree through winit. |
| `muda` | 0.22 | app (macOS only) | Used | The native macOS menu bar (M23 task 6): File, Edit, Window and the app menu, with shortcuts. MIT/Apache-2.0 (Tauri). Default features off (no GTK); only built on macOS. Brings `crossbeam-channel`, `keyboard-types`, `dpi` and `objc2-app-kit`/`objc2-core-foundation` 0.3 (already in the tree through winit). |
| `trash` | 5 | app | Used | Move to Trash / Recycle Bin for projects on the Home screen (M9 task 4). MIT. macOS asks Finder through `osascript` (the default; keeps "Put Back"), Windows uses the shell's `IFileOperation`; default features. |
| `winresource` | 0.1 | app (build, Windows hosts) | Used | Embeds `aktis.ico` and version info in `aktis.exe` from `build.rs`. MIT. Needs the Windows SDK's `rc.exe` (MSVC toolchains have it); a build-dependency only on `cfg(windows)` hosts, so macOS builds never compile it. |
| `sysinfo` | 0.40 | app, update | Used | Total system RAM for the memory budget's Auto setting (M8 task 3, ADR 0020); update: `--finish-update` waits for the old app's process to end (ADR 0057). `default-features = false`, feature `system` only; read once. MIT. Pure Rust (on macOS through `objc2-core-foundation` / `objc2-io-kit` and `libc`; no C build). |
| `minisign-verify` | 0.3 | update | Used | Checks the minisign (Ed25519) signature of the update manifest (ADR 0057). MIT, by minisign's author; no dependencies (its own Ed25519, BLAKE2b and SHA-256). |
| `semver` | 1 | update | Used | Compares versions, pre-releases included, so only a newer version is offered (ADR 0057). MIT/Apache-2.0; already in the tree. |
| `ring` | 0.17 | update | Used | SHA-256 of downloaded packages (ADR 0057); its tests sign throwaway manifests with Ed25519. Apache-2.0 AND ISC; already in the tree through `rustls` (same release), so nothing new is built. |

## Bundled assets

| Asset | Licence | Used by | Notes |
|---|---|---|---|
| Inter (variable) | SIL OFL 1.1 | app | UI text (`theme.rs`, ADR 0023). |
| JetBrains Mono (variable) | SIL OFL 1.1 | app | Numbers and monospace. |
| GFS Didot, Greek/Latin subset | SIL OFL 1.1 | app | The ΑΚΤΙΣ banner. Subset with fontTools; name table (with licence) kept. |
| Noto Sans SC, regular, GB2312 subset | SIL OFL 1.1 | app | Chinese text (M23 task 5, ADR 0053), 2.45 MB. Pinned to weight 400 and subset with fontTools; name table (with licence) kept. |

| DXC `dxcompiler.dll` v1.9.2609 (Windows) | LLVM Release License (NCSA) and MIT, per the archive's licence files | render (loaded by wgpu at run time) | Windows only (ADR 0055). `crates/aktis-render/build.rs` downloads Microsoft's release archive into `.dxc/auto` (SHA-256 checked) and puts the DLL next to the binaries; releases ship it next to `aktis.exe` with the licence files in `licenses/dxc/`. Without it wgpu uses FXC. Not a Cargo dependency, not in the repository. |
| ffmpeg 9.1 (LGPL build, executable) | GNU LGPL 2.1+ | app (child process) | Releases only, next to `aktis` (ADR 0024). Built by `scripts/build-ffmpeg.sh` from the pinned source (SHA-256 checked): no GPL or non-free parts, H.264/H.265 through VideoToolbox (macOS) or Media Foundation (Windows), ProRes with `prores_ks`. Licence texts and `SOURCE.txt` in `licenses/ffmpeg/`; the source archive is attached to each GitHub Release. Not a Cargo dependency, not in the repository. |

The fonts live in `crates/aktis-app/assets/fonts/` with their licence texts and a README giving
sources and the subset commands; they are embedded in the binary with `include_bytes!`.
Release packages also carry the `OFL-*.txt` texts in `licenses/fonts/`.

## Adding a dependency

1. Add it to `[workspace.dependencies]` with minimal features.
2. Reference it from the crate with `.workspace = true`.
3. Add a row here (purpose, features, platform notes).
4. If it brings native code, a heavy build, or licence concerns, write an ADR.
5. Dependency licences must be compatible with MIT/Apache-2.0 distribution.
