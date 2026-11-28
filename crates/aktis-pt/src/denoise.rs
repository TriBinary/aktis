//! Denoising with Intel Open Image Denoise (OIDN), ADR 0011.
//!
//! OIDN is a native library, so it is behind the Cargo feature `denoise` (off for a plain
//! `cargo build`; release builds turn it on and ship the library next to `aktis`). This
//! module exists either way: without the feature, [`AVAILABLE`] is false and [`probe`] fails
//! with [`DenoiseError::NotBuilt`], so callers need no `cfg`. The denoiser itself (colour +
//! [`crate::Features`] → clean image) comes in M4 task 3.

use thiserror::Error;

/// Whether this build includes OIDN (the `denoise` feature).
pub const AVAILABLE: bool = cfg!(feature = "denoise");

/// OIDN version this build is made for (`scripts/fetch-oidn.sh` downloads it).
pub const OIDN_VERSION: &str = "2.5.1";

/// A denoising failure.
#[derive(Debug, Error)]
pub enum DenoiseError {
    /// This build has no OIDN (built without the `denoise` feature).
    #[error("this build of Aktis has no denoiser (built without the `denoise` feature)")]
    NotBuilt,
    /// OIDN reported an error (for example its device libraries are missing).
    #[error("Open Image Denoise: {0}")]
    Oidn(String),
}

/// What [`probe`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DenoiserInfo {
    /// The device OIDN runs on (`"CPU"` in M4).
    pub device: &'static str,
}

/// Checks that OIDN works: creates a CPU device and denoises a tiny constant image (which
/// loads OIDN's CPU device module and its trained weights). Takes a few milliseconds.
pub fn probe() -> Result<DenoiserInfo, DenoiseError> {
    imp::probe()
}

#[cfg(feature = "denoise")]
mod imp {
    use super::{DenoiseError, DenoiserInfo};

    const SIZE: usize = 8;

    pub fn probe() -> Result<DenoiserInfo, DenoiseError> {
        let oidn_err = |e: oidn::Error| DenoiseError::Oidn(e.to_string());
        let device = oidn::Device::cpu().map_err(oidn_err)?;
        let color = vec![0.5f32; SIZE * SIZE * 3];
        let mut output = vec![0.0f32; SIZE * SIZE * 3];
        oidn::RayTracing::try_new(&device)
            .map_err(oidn_err)?
            .hdr(true)
            .image_dimensions(SIZE, SIZE)
            .filter(&color, &mut output)
            .map_err(oidn_err)?;
        device.get_error().map_err(oidn_err)?;
        // A flat image must stay roughly flat (OIDN moves an 8×8 one by ~3 %); garbage or
        // zeros mean a broken install.
        if output.iter().any(|v| (v - 0.5).abs() > 0.1) {
            return Err(DenoiseError::Oidn(format!(
                "probe image changed: {:?}",
                &output[..3]
            )));
        }
        Ok(DenoiserInfo { device: "CPU" })
    }
}

#[cfg(not(feature = "denoise"))]
mod imp {
    use super::{DenoiseError, DenoiserInfo};

    pub fn probe() -> Result<DenoiserInfo, DenoiseError> {
        Err(DenoiseError::NotBuilt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_matches_the_build() {
        match (AVAILABLE, probe()) {
            (true, Ok(info)) => assert_eq!(info.device, "CPU"),
            (false, Err(DenoiseError::NotBuilt)) => {}
            (true, Err(e)) => panic!("OIDN is built in but doesn't work: {e}"),
            (false, other) => panic!("no OIDN in this build, yet probe gave {other:?}"),
        }
    }
}
