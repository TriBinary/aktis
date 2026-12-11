//! Build script for `aktis-render`: gives Windows builds Microsoft's DXC shader compiler
//! (ADR 0055).
//!
//! wgpu compiles shaders for DX12 with DXC when `dxcompiler.dll` can be loaded, and falls back
//! to the old FXC otherwise. FXC takes many minutes on the path tracer's shader, so on a
//! Windows target this script:
//!
//! - **Fetches** the pinned official DXC release into the workspace's `.dxc/auto`
//!   (git-ignored) with the system's `curl`, checks its SHA-256 and extracts it with `tar`. A
//!   marker file names the release, so later builds skip the download.
//! - **Copies `dxcompiler.dll`** next to the binaries of the build profile (`target/<profile>`,
//!   for starting `aktis.exe` directly) and into `OUT_DIR`, which it adds as a link-search
//!   path: Cargo puts such folders inside the target directory on `PATH` for `cargo run` and
//!   `cargo test` of this crate and every crate that depends on it.
//!
//! A failed download only warns: wgpu then uses FXC, which works but is slow. Releases ship
//! `dxcompiler.dll` and its licences next to `aktis.exe` (`.github/workflows/release.yml`).
//! Other targets skip all of this.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The pinned DXC release (`v1.9.2609`, "DX Compiler Release for September 2026").
const TAG: &str = "v1.9.2609";
/// Its Windows archive.
const ARCHIVE: &str = "dxc_2026_09_29.zip";
/// The archive's SHA-256, as GitHub publishes it for the release asset.
const SHA256: &str = "ad31b1fc8443175d204f77a611fdb3ef2ec42759bdc2f1167368de24a4a7e7f1";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") => "x64",
        Ok("aarch64") => "arm64",
        _ => return,
    };
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("set by Cargo"));
    let Some(root) = manifest.ancestors().nth(2) else {
        return;
    };
    let dir = root.join(".dxc").join("auto");
    let marker = dir.join("AKTIS-PACKAGE");
    println!("cargo:rerun-if-changed={}", marker.display());
    if let Err(e) = fetch(&dir, &marker) {
        println!(
            "cargo:warning=no DXC shader compiler ({e}); DX12 falls back to FXC, which takes \
             minutes on the path tracer"
        );
        return;
    }
    copy_dll(&dir.join("bin").join(arch).join("dxcompiler.dll"));
}

/// Makes `dir` hold the pinned release, unless its marker says it already does.
fn fetch(dir: &Path, marker: &Path) -> Result<(), String> {
    let name = format!("dxc-{TAG}");
    if std::fs::read_to_string(marker).is_ok_and(|m| m.trim() == name) {
        return Ok(());
    }
    let cache = dir.parent().expect(".dxc/auto has a parent");
    std::fs::create_dir_all(cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    let archive = cache.join(ARCHIVE);
    if !archive.is_file() || sha256(&archive)? != SHA256 {
        let url = format!(
            "https://github.com/microsoft/DirectXShaderCompiler/releases/download/{TAG}/{ARCHIVE}"
        );
        println!("cargo:warning=downloading the DXC shader compiler {TAG}");
        let part = archive.with_extension("part");
        run(Command::new(tool("curl"))
            .args(["-fsSL", "--retry", "3", "-o"])
            .arg(&part)
            .arg(&url))?;
        let actual = sha256(&part)?;
        if actual != SHA256 {
            let _ = std::fs::remove_file(&part);
            return Err(format!(
                "SHA-256 mismatch for {url}: {actual}, want {SHA256}"
            ));
        }
        std::fs::rename(&part, &archive).map_err(|e| format!("{}: {e}", archive.display()))?;
    }
    // Extract next to the cache, then swap the folder in (a cancelled build leaves no
    // half-extracted release behind).
    let tmp = cache.join(format!("extract-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    run(Command::new(tool("tar"))
        .arg("-xf")
        .arg(&archive)
        .arg("-C")
        .arg(&tmp))?;
    if !tmp.join("bin").join("x64").join("dxcompiler.dll").is_file() {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(format!("no bin/x64/dxcompiler.dll in {ARCHIVE}"));
    }
    std::fs::write(tmp.join("AKTIS-PACKAGE"), &name).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(dir);
    std::fs::rename(&tmp, dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(())
}

/// A system tool: Windows 10 1803 and later ship `curl.exe`, `tar.exe` (which also reads
/// `.zip`) and `certutil.exe` in System32. The full path skips other `tar`s on `PATH` (Git
/// Bash's GNU tar can't read `.zip`). The same rule as `aktis-pt`'s build script.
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

/// Copies `dll` into `OUT_DIR` (on `PATH` for `cargo run` and `cargo test`) and the profile
/// folder (`target/<profile>`, where `aktis.exe` goes), unless it is already there.
fn copy_dll(dll: &Path) {
    let Some(out) = std::env::var_os("OUT_DIR").map(PathBuf::from) else {
        return;
    };
    println!("cargo:rustc-link-search=native={}", out.display());
    let mut dest_dirs = vec![out.clone()];
    // OUT_DIR is `<profile>/build/<pkg>-<hash>/out`.
    if let Some(profile) = out
        .ancestors()
        .find(|a| a.file_name().is_some_and(|n| n == "build"))
        .and_then(Path::parent)
    {
        dest_dirs.push(profile.to_path_buf());
    }
    let len = std::fs::metadata(dll).map(|m| m.len()).ok();
    if len.is_none() {
        println!("cargo:warning=no {}", dll.display());
        return;
    }
    for dest_dir in &dest_dirs {
        let dest = dest_dir.join("dxcompiler.dll");
        if std::fs::metadata(&dest).map(|m| m.len()).ok() == len {
            continue;
        }
        if let Err(e) = std::fs::copy(dll, &dest) {
            println!("cargo:warning=can't copy {}: {e}", dll.display());
        }
    }
}
