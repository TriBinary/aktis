//! Build script for `aktis`.
//!
//! - On Windows: embeds `assets/icon/aktis.ico` and version info in `aktis.exe` as a resource,
//!   so Explorer, the taskbar and shortcuts show the Aktis logo (needs the Windows SDK's
//!   `rc.exe`, which MSVC toolchains have).
//! - With the `denoise` feature on macOS: an `@executable_path` rpath, so a release finds the
//!   OIDN libraries shipped next to `aktis`, and (unless `AKTIS_OIDN_RELEASE` is set) one to
//!   `$OIDN_DIR/lib` so `cargo run` and the tests find them in a developer's download. See
//!   ADR 0011.

fn main() {
    println!("cargo:rerun-if-changed=assets/icon/aktis.ico");
    println!("cargo:rerun-if-env-changed=OIDN_DIR");
    println!("cargo:rerun-if-env-changed=AKTIS_OIDN_RELEASE");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "windows" {
        windows_resources();
    }
    let denoise = std::env::var_os("CARGO_FEATURE_DENOISE").is_some();
    if !(denoise && target_os == "macos") {
        return;
    }
    println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path");
    let release = std::env::var_os("AKTIS_OIDN_RELEASE").is_some();
    if !release && let Some(dir) = std::env::var_os("OIDN_DIR").filter(|d| !d.is_empty()) {
        let lib = std::path::Path::new(&dir).join("lib");
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", lib.display());
    }
}

/// Icon and version resource for `aktis.exe`. `winresource` only builds on Windows hosts;
/// cross-compiling from elsewhere skips the resource with a warning.
#[cfg(windows)]
fn windows_resources() {
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon/aktis.ico")
        .set("ProductName", "Aktis")
        .set("FileDescription", "Aktis");
    if let Err(e) = res.compile() {
        panic!("embedding the Windows icon resource failed: {e}");
    }
}

#[cfg(not(windows))]
fn windows_resources() {
    println!("cargo:warning=not on a Windows host: aktis.exe gets no icon resource");
}
