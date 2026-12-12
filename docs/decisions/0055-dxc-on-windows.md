# 0055: Windows builds compile DX12 shaders with Microsoft's DXC, shipped as `dxcompiler.dll`

- **Status:** Accepted
- **Date:** 2026-12-11

## Context

wgpu compiles WGSL for DX12 through HLSL. Its default (`Dx12Compiler::Auto`) uses DXC when
DXC is linked in (`static-dxc` feature) or `dxcompiler.dll` can be loaded, and the old FXC
otherwise. Aktis had neither, so it used FXC.

FXC is slow on big shaders. The path tracer's WGSL doubled between 0.1.1 and 0.2.0 (about
1 900 → 3 900 lines). On Windows CI, `shaders_compile_on_any_adapter` took about 84 s on
2026-12-01 and didn't finish in 25 minutes on 2026-12-11. The compile happens on the CPU
before any GPU work, so a user's first path-traced render on DX12 would wait just as long.

## Decision

1. **Ship Microsoft's official `dxcompiler.dll`.** It is pinned to the DXC release
   `v1.9.2609` (`dxc_2026_09_29.zip`), checked against the SHA-256 GitHub publishes for the
   asset. wgpu 30 needs only `dxcompiler.dll` (DXC 1.8.2502 or later), not `dxil.dll`.
2. **`crates/aktis-render/build.rs` fetches it** for Windows targets, into the git-ignored
   `.dxc/auto`, with the System32 `curl`, `tar` and `certutil` (the same way as OIDN,
   ADR 0024). It copies the DLL into `OUT_DIR`, which it adds as a link-search path (so
   Cargo puts it on `PATH` for `cargo run` and `cargo test` of every crate that depends on
   `aktis-render`), and next to the profile's binaries. Other targets skip the script.
3. **A failed download only warns.** wgpu then falls back to FXC, which works, slowly. So an
   offline build still succeeds, and nothing needs a Cargo feature.
4. **Releases ship it next to `aktis.exe`**, where wgpu's `LoadLibrary("dxcompiler.dll")`
   finds it first, with the archive's licence files in `licenses/dxc/`. The installer and the
   zip both carry it. CI caches `.dxc/` on the build script's hash.

## Consequences

- Windows compiles the path tracer in seconds instead of many minutes; CI's Windows tests
  finish again.
- Windows packages grow by `dxcompiler.dll` (about 20 MB uncompressed).
- A Windows build without network warns and uses FXC. The WGSL rules for FXC (no write to a
  vector component with a runtime index) stay, since FXC remains the fallback.
- Bumping DXC means changing `TAG`, `ARCHIVE` and `SHA256` in the build script.

## Alternatives considered

- **wgpu's `static-dxc` feature.** One line in `Cargo.toml`, but it links a third-party build
  of DXC (`mach-dxcompiler-rs`) that is downloaded at build time. Not chosen: the official
  Microsoft binary with a pinned digest is easier to trust and to update.
- **Prefer Vulkan on Windows.** Avoids HLSL entirely, but not every Windows GPU has a good
  Vulkan driver, and WARP (Windows CI) is DX12 only.
- **Make the shader smaller for FXC.** The shader keeps growing with features, and FXC's time
  grows faster than its size; this would be a fight with every milestone.
