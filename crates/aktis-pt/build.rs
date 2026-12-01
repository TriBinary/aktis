//! With the `denoise` feature on macOS, lets this crate's test binaries find the OIDN
//! libraries in `$OIDN_DIR/lib` (the official packages use `@rpath` install names). See
//! ADR 0011.

fn main() {
    println!("cargo:rerun-if-env-changed=OIDN_DIR");
    let denoise = std::env::var_os("CARGO_FEATURE_DENOISE").is_some();
    let macos = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos");
    if denoise
        && macos
        && let Some(dir) = std::env::var_os("OIDN_DIR").filter(|d| !d.is_empty())
    {
        let lib = std::path::Path::new(&dir).join("lib");
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", lib.display());
    }
}
