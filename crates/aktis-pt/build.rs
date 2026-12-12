//! Build script for `aktis-pt`: makes the `denoise` feature (on by default) work with a plain
//! `cargo build`, `cargo run` or `cargo test`. See ADR 0011 and ADR 0024.
//!
//! - **Fetch.** When `OIDN_DIR` is the workspace's `.oidn/auto` (set in `.cargo/config.toml`),
//!   downloads the pinned official OIDN package for the target with the system's `curl`,
//!   checks its SHA-256 and extracts it there with `tar`. The `oidn` crate links from that
//!   folder; linking happens after this script has run. Another `OIDN_DIR` is used as it is.
//! - **Run time, macOS and Linux:** an rpath to `$OIDN_DIR/lib` for this crate's tests.
//! - **Run time, Windows:** copies the OIDN and TBB DLLs next to the binaries of the build
//!   profile (`target/<profile>`, for starting `aktis.exe` directly) and into `OUT_DIR`, which
//!   it adds as a link-search path: Cargo puts such folders inside the target directory on
//!   `PATH` for `cargo run` and `cargo test` (test binaries each live in a folder of their
//!   own).

use std::path::{Path, PathBuf};
use std::process::Command;

/// Must match `scripts/fetch-oidn.sh`, `aktis_pt::denoise::OIDN_VERSION` and the `oidn` crate.
const VERSION: &str = "2.5.1";

/// `(target arch, target os)` → (package platform, archive extension, published SHA-256).
fn package(arch: &str, os: &str) -> Option<(&'static str, &'static str, &'static str)> {
    Some(match (arch, os) {
        ("aarch64", "macos") => (
            "arm64.macos",
            "tar.gz",
            "98e0aca8e7ab69e9f4f0191582a500fd8b0d9085d68662f18ab6469e934a6efd",
        ),
        ("x86_64", "macos") => (
            "x86_64.macos",
            "tar.gz",
            "a4341639005a33ce0d944bd7c771ce34de1465be7eb3189b7c3b5b0064429832",
        ),
        ("x86_64", "windows") => (
            "x64.windows",
            "zip",
            "f11f91bc072a5e3a564515724cb72ab8fcfbc445c84a84c197ff9b16cc01396f",
        ),
        ("x86_64", "linux") => (
            "x86_64.linux",
            "tar.gz",
            "743c3e2aff8c220d5d70fe6cb970fb3d36f2702d2693c61d1d148e404cf37cd6",
        ),
        _ => return None,
    })
}

fn main() {
    println!("cargo:rerun-if-env-changed=OIDN_DIR");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_FEATURE_DENOISE").is_none() {
        return;
    }
    let Some(dir) = std::env::var_os("OIDN_DIR")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
    else {
        return; // pkg-config: a system OIDN, found by the loader as usual.
    };
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    if dir.ends_with(Path::new(".oidn").join("auto")) {
        let marker = dir.join("AKTIS-PACKAGE");
        println!("cargo:rerun-if-changed={}", marker.display());
        if let Err(e) = fetch(&dir, &marker, &arch, &os) {
            panic!(
                "\n\nCan't set up Intel Open Image Denoise for the `denoise` feature: {e}\n\
                 Build with `--no-default-features` to leave the denoiser out, set OIDN_DIR to \
                 an OIDN {VERSION} install, or set OIDN_DIR to an empty value to use pkg-config \
                 (docs/dev/getting-started.md → \"Denoiser\").\n\n"
            );
        }
    }
    match os.as_str() {
        "macos" | "linux" => {
            println!(
                "cargo:rustc-link-arg=-Wl,-rpath,{}",
                dir.join("lib").display()
            );
        }
        "windows" => copy_dlls(&dir.join("bin")),
        _ => {}
    }
}

/// Makes `dir` hold the package for the target, unless its marker says it already does.
fn fetch(dir: &Path, marker: &Path, arch: &str, os: &str) -> Result<(), String> {
    let (platform, ext, sha) = package(arch, os)
        .ok_or_else(|| format!("Intel publishes no OIDN package for {arch} {os}"))?;
    let name = format!("oidn-{VERSION}.{platform}");
    if std::fs::read_to_string(marker).is_ok_and(|m| m.trim() == name) {
        return Ok(());
    }
    let cache = dir.parent().expect(".oidn/auto has a parent");
    std::fs::create_dir_all(cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    let archive = cache.join(format!("{name}.{ext}"));
    if !archive.is_file() || sha256(&archive)? != sha {
        let url = format!(
            "https://github.com/OpenImageDenoise/oidn/releases/download/v{VERSION}/{name}.{ext}"
        );
        println!("cargo:warning=downloading Intel Open Image Denoise {VERSION} ({platform})");
        let part = archive.with_extension("part");
        run(Command::new(tool("curl"))
            .args(["-fsSL", "--retry", "3", "-o"])
            .arg(&part)
            .arg(&url))?;
        let actual = sha256(&part)?;
        if actual != sha {
            let _ = std::fs::remove_file(&part);
            return Err(format!("SHA-256 mismatch for {url}: {actual}, want {sha}"));
        }
        std::fs::rename(&part, &archive).map_err(|e| format!("{}: {e}", archive.display()))?;
    }
    // Extract next to the cache, then swap the folder in (a cancelled build leaves no
    // half-extracted package behind).
    let tmp = cache.join(format!("extract-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    run(Command::new(tool("tar"))
        .arg("-xf")
        .arg(&archive)
        .arg("-C")
        .arg(&tmp))?;
    let extracted = tmp.join(&name);
    if !extracted.join("lib").is_dir() {
        return Err(format!(
            "{}: no lib folder after extraction",
            extracted.display()
        ));
    }
    std::fs::write(extracted.join("AKTIS-PACKAGE"), &name).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(dir);
    std::fs::rename(&extracted, dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let _ = std::fs::remove_dir_all(&tmp);
    Ok(())
}

/// A system tool: Windows 10 1803 and later ship `curl.exe`, `tar.exe` (which also reads
/// `.zip`) and `certutil.exe` in System32. The full path skips other `tar`s on `PATH` (Git
/// Bash's GNU tar can't read `.zip`).
fn tool(name: &str) -> PathBuf {
    if cfg!(windows) {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        Path::new(&root)
            .join("System32")
            .join(format!("{name}.exe"))
    } else {
        PathBuf::from(name)
    }
}

fn run(cmd: &mut Command) -> Result<String, String> {
    let out = cmd
        .output()
        .map_err(|e| format!("can't run {:?}: {e}", cmd.get_program()))?;
    if !out.status.success() {
        return Err(format!(
            "{:?} failed ({}): {}",
            cmd.get_program(),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The file's SHA-256 in lower-case hex, from the system's own tool.
fn sha256(file: &Path) -> Result<String, String> {
    let out = if cfg!(windows) {
        run(Command::new(tool("certutil"))
            .arg("-hashfile")
            .arg(file)
            .arg("SHA256"))?
    } else if cfg!(target_os = "macos") {
        run(Command::new("shasum").args(["-a", "256"]).arg(file))?
    } else {
        run(Command::new("sha256sum").arg(file))?
    };
    // shasum/sha256sum: "<hex>  <file>"; certutil: a header line, then the hex (older
    // versions put spaces between the bytes).
    out.lines()
        .map(|l| l.split("  ").next().unwrap_or("").replace(' ', ""))
        .find(|h| h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit()))
        .map(|h| h.to_ascii_lowercase())
        .ok_or_else(|| format!("no SHA-256 in the output for {}", file.display()))
}

/// Copies OIDN's runtime DLLs into `OUT_DIR` (on `PATH` for `cargo run` and `cargo test`)
/// and the profile folder (`target/<profile>`, where `aktis.exe` goes). Skips files that are
/// already up to date.
fn copy_dlls(bin: &Path) {
    let Some(out) = std::env::var_os("OUT_DIR").map(PathBuf::from) else {
        return;
    };
    println!("cargo:rustc-link-search=native={}", out.display());
    let mut dest_dirs = vec![out.clone()];
    // OUT_DIR is `<profile>/build/<pkg>/<hash>/out` (`<profile>/build/<pkg>-<hash>/out` in
    // older Cargo).
    if let Some(profile) = out
        .ancestors()
        .find(|a| a.file_name().is_some_and(|n| n == "build"))
        .and_then(Path::parent)
    {
        dest_dirs.push(profile.to_path_buf());
    }
    let Ok(entries) = std::fs::read_dir(bin) else {
        println!("cargo:warning=no OIDN DLLs in {}", bin.display());
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let n = name.to_string_lossy().to_ascii_lowercase();
        // The core, the CPU device and TBB (as scripts/bundle-oidn.sh ships), no debug TBB.
        let wanted =
            matches!(
                n.as_str(),
                "openimagedenoise.dll"
                    | "openimagedenoise_core.dll"
                    | "openimagedenoise_device_cpu.dll"
            ) || (n.starts_with("tbb") && n.ends_with(".dll") && !n.ends_with("_debug.dll"));
        if !wanted {
            continue;
        }
        let src = entry.path();
        let len = std::fs::metadata(&src).map(|m| m.len()).ok();
        for dest_dir in &dest_dirs {
            let dest = dest_dir.join(&name);
            if std::fs::metadata(&dest).map(|m| m.len()).ok() == len {
                continue;
            }
            if let Err(e) = std::fs::copy(&src, &dest) {
                println!("cargo:warning=can't copy {}: {e}", src.display());
            }
        }
    }
}
