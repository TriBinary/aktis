//! With the `denoise` feature on macOS: an `@executable_path` rpath, so a release finds the
//! OIDN libraries shipped next to `aktis`, and (unless `AKTIS_OIDN_RELEASE` is set) one to
//! `$OIDN_DIR/lib` so `cargo run` and the tests find them in a developer's download. See
//! ADR 0011.

fn main() {
    println!("cargo:rerun-if-env-changed=OIDN_DIR");
    println!("cargo:rerun-if-env-changed=AKTIS_OIDN_RELEASE");
    let denoise = std::env::var_os("CARGO_FEATURE_DENOISE").is_some();
    let macos = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos");
    if !(denoise && macos) {
        return;
    }
    println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path");
    let release = std::env::var_os("AKTIS_OIDN_RELEASE").is_some();
    if !release && let Some(dir) = std::env::var_os("OIDN_DIR").filter(|d| !d.is_empty()) {
        let lib = std::path::Path::new(&dir).join("lib");
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", lib.display());
    }
}
