//! Denoising with Intel Open Image Denoise (OIDN), ADR 0011.
//!
//! OIDN is a native library, so it is behind the Cargo feature `denoise` (off for a plain
//! `cargo build`; release builds turn it on and ship the library next to `aktis`). This
//! module exists either way: without the feature, [`AVAILABLE`] is false and everything that
//! would run OIDN fails with [`DenoiseError::NotBuilt`], so callers need no `cfg`.
//!
//! Flow: [`crate::PathTracer::denoise_input`] reads the path view's mean colour and the
//! [`Features`] back from the GPU → [`denoise`] (or a [`Denoiser`] worker thread) runs OIDN's
//! `RT` filter on the CPU → [`crate::PathTracer::show_denoised`] uploads the result and
//! tonemaps it into the output texture. Each input carries the [`Stamp`] of the accumulation
//! it came from, so a result that arrives after the image moved on is ignored.
//!
//! The albedo and normal images are the accumulated means as they are (OIDN's mode for
//! auxiliary images that may hold some noise: `cleanAux` off, no prefiltering; the `oidn`
//! crate can't prefilter, see `docs/subsystems/path-tracer.md` → "Denoiser").

use std::sync::mpsc;
use std::time::Duration;

use thiserror::Error;

use aktis_render::export::HdrImage;

use crate::Features;

/// Whether this build includes OIDN (the `denoise` feature).
pub const AVAILABLE: bool = cfg!(feature = "denoise");

/// OIDN version this build is made for (`scripts/fetch-oidn.sh` downloads it).
pub const OIDN_VERSION: &str = "2.5.1";

/// A denoising failure.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum DenoiseError {
    /// This build has no OIDN (built without the `denoise` feature).
    #[error("this build of Aktis has no denoiser (built without the `denoise` feature)")]
    NotBuilt,
    /// OIDN reported an error (for example its device libraries are missing).
    #[error("Open Image Denoise: {0}")]
    Oidn(String),
    /// The colour and feature images don't have one value per pixel.
    #[error("denoiser input of {got} values doesn't match {width}×{height} pixels")]
    Size {
        /// Image width.
        width: u32,
        /// Image height.
        height: u32,
        /// Values found in the shortest of the three images.
        got: usize,
    },
}

/// Which accumulation (and how far into it) an image belongs to. Changes when the path
/// tracer starts over (reset, new world, new size) and with every pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stamp {
    /// Counter of accumulations started by the engine.
    pub accumulation: u64,
    /// Passes in the accumulation when the image was taken.
    pub samples: u32,
    /// The light-group mix the colour was taken with (M15; 0: none, the image as rendered).
    pub mix: u64,
}

/// What the denoiser works on: the path view's mean colour (linear radiance, before
/// exposure) and the denoiser features, rows top to bottom.
#[derive(Debug, Clone, PartialEq)]
pub struct DenoiseInput {
    /// Mean radiance per pixel.
    pub color: Vec<[f32; 3]>,
    /// First-hit albedo and normal (the image size is `features.size`).
    pub features: Features,
    /// The pass layers, with the engine's passes on (M15 task 3).
    pub passes: Option<crate::passes::Passes>,
    /// The accumulation the images come from.
    pub stamp: Stamp,
}

impl DenoiseInput {
    /// The raw image for saving (M15): mean colour × `scale` (`2^exposure`), alpha the
    /// coverage. The colour is premultiplied already (a transparent background adds zero).
    pub fn hdr(&self, scale: f32) -> HdrImage {
        HdrImage {
            size: self.features.size,
            rgba: self
                .color
                .iter()
                .zip(&self.features.coverage)
                .map(|(c, &a)| [c[0] * scale, c[1] * scale, c[2] * scale, a])
                .collect(),
        }
    }
    /// The pass layers for an EXR (empty without passes; see
    /// [`crate::passes::Passes::exr_layers`]).
    pub fn pass_layers(&self, scale: f32) -> Vec<crate::passes::ExrPass> {
        self.passes
            .as_ref()
            .map(|p| p.exr_layers(scale, &self.features))
            .unwrap_or_default()
    }
}

/// A denoised image.
#[derive(Debug, Clone, PartialEq)]
pub struct DenoisedImage {
    /// Image size in pixels.
    pub size: (u32, u32),
    /// Denoised linear radiance per pixel, rows top to bottom.
    pub color: Vec<[f32; 3]>,
    /// The accumulation the input came from.
    pub stamp: Stamp,
    /// Time OIDN took (CPU).
    pub elapsed: Duration,
}

impl DenoisedImage {
    /// The image for saving (M15): colour × `scale` (`2^exposure`) with the raw image's
    /// alpha (`raw`, from [`DenoiseInput::hdr`]: OIDN got the premultiplied colour, so it
    /// stays premultiplied). Alpha 1 where `raw` has no pixel.
    pub fn hdr(&self, scale: f32, raw: &HdrImage) -> HdrImage {
        HdrImage {
            size: self.size,
            rgba: self
                .color
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let a = raw.rgba.get(i).map_or(1.0, |p| p[3]);
                    [c[0] * scale, c[1] * scale, c[2] * scale, a]
                })
                .collect(),
        }
    }
}

/// What [`probe`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DenoiserInfo {
    /// The device OIDN runs on (`"CPU"` in M4).
    pub device: &'static str,
}

/// Checks that OIDN works: creates a CPU device and denoises a tiny constant image (which
/// loads OIDN's CPU device module and its trained weights).
pub fn probe() -> Result<DenoiserInfo, DenoiseError> {
    imp::probe()
}

/// Denoises `input` on the calling thread (creates an OIDN device each time; a [`Denoiser`]
/// keeps one). Takes tens to hundreds of milliseconds for a 1280×720 image.
pub fn denoise(input: &DenoiseInput) -> Result<DenoisedImage, DenoiseError> {
    check_size(input)?;
    let mut device = None;
    imp::denoise(&mut device, input)
}

fn check_size(input: &DenoiseInput) -> Result<(), DenoiseError> {
    let (width, height) = input.features.size;
    let pixels = width as usize * height as usize;
    let got = input
        .color
        .len()
        .min(input.features.albedo.len())
        .min(input.features.normal.len());
    let longest = input
        .color
        .len()
        .max(input.features.albedo.len())
        .max(input.features.normal.len());
    if got != pixels || longest != pixels || pixels == 0 {
        return Err(DenoiseError::Size { width, height, got });
    }
    Ok(())
}

/// A worker thread that keeps one OIDN device and denoises the inputs it is given, newest
/// first: inputs that are still queued when a newer one arrives are skipped. Dropping it
/// stops the thread once the current image is done.
#[derive(Debug)]
pub struct Denoiser {
    jobs: Option<mpsc::Sender<DenoiseInput>>,
    results: mpsc::Receiver<Result<DenoisedImage, DenoiseError>>,
}

impl Default for Denoiser {
    fn default() -> Self {
        Self::new()
    }
}

impl Denoiser {
    /// Starts the worker thread (the OIDN device is created with the first input).
    pub fn new() -> Self {
        let (jobs, job_rx) = mpsc::channel::<DenoiseInput>();
        let (result_tx, results) = mpsc::channel();
        std::thread::Builder::new()
            .name("aktis denoiser".into())
            .spawn(move || {
                let mut device = None;
                while let Ok(mut job) = job_rx.recv() {
                    while let Ok(newer) = job_rx.try_recv() {
                        job = newer;
                    }
                    let result = check_size(&job).and_then(|()| imp::denoise(&mut device, &job));
                    if result_tx.send(result).is_err() {
                        break;
                    }
                }
            })
            .expect("spawning the denoiser thread");
        Self {
            jobs: Some(jobs),
            results,
        }
    }

    /// Queues `input`.
    pub fn submit(&self, input: DenoiseInput) {
        if let Some(jobs) = &self.jobs {
            // The worker only stops when `self` is dropped.
            let _ = jobs.send(input);
        }
    }

    /// The next finished result, if any (doesn't block).
    pub fn try_recv(&self) -> Option<Result<DenoisedImage, DenoiseError>> {
        self.results.try_recv().ok()
    }

    /// Waits up to `timeout` for the next result.
    pub fn recv_timeout(&self, timeout: Duration) -> Option<Result<DenoisedImage, DenoiseError>> {
        self.results.recv_timeout(timeout).ok()
    }
}

impl Drop for Denoiser {
    fn drop(&mut self) {
        // Closing the channel ends the worker's loop.
        self.jobs = None;
    }
}

#[cfg(feature = "denoise")]
mod imp {
    use std::time::Instant;

    use super::{DenoiseError, DenoiseInput, DenoisedImage, DenoiserInfo};

    fn oidn_err(e: oidn::Error) -> DenoiseError {
        DenoiseError::Oidn(e.to_string())
    }

    fn device(cache: &mut Option<oidn::Device>) -> Result<&oidn::Device, DenoiseError> {
        if cache.is_none() {
            *cache = Some(oidn::Device::cpu().map_err(oidn_err)?);
        }
        Ok(cache.as_ref().expect("just created"))
    }

    /// Runs OIDN's `RT` filter on one image: HDR colour, albedo and normal as given.
    fn filter(
        device: &oidn::Device,
        size: (u32, u32),
        color: &[f32],
        aux: Option<(&[f32], &[f32])>,
    ) -> Result<Vec<f32>, DenoiseError> {
        let mut output = vec![0.0f32; color.len()];
        let mut rt = oidn::RayTracing::try_new(device).map_err(oidn_err)?;
        rt.hdr(true)
            .image_dimensions(size.0 as usize, size.1 as usize);
        if let Some((albedo, normal)) = aux {
            let albedo = device.create_buffer(albedo).map_err(oidn_err)?;
            let normal = device.create_buffer(normal).map_err(oidn_err)?;
            rt.albedo_normal_buffer(albedo, normal).map_err(oidn_err)?;
        }
        rt.filter(color, &mut output).map_err(oidn_err)?;
        device.get_error().map_err(oidn_err)?;
        Ok(output)
    }

    pub fn probe() -> Result<DenoiserInfo, DenoiseError> {
        const SIZE: u32 = 8;
        let mut cache = None;
        let device = device(&mut cache)?;
        let color = vec![0.5f32; (SIZE * SIZE * 3) as usize];
        let output = filter(device, (SIZE, SIZE), &color, None)?;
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

    pub fn denoise(
        cache: &mut Option<oidn::Device>,
        input: &DenoiseInput,
    ) -> Result<DenoisedImage, DenoiseError> {
        let start = Instant::now();
        let device = device(cache)?;
        let f = &input.features;
        let output = filter(
            device,
            f.size,
            input.color.as_flattened(),
            Some((f.albedo.as_flattened(), f.normal.as_flattened())),
        )?;
        let color = output
            .as_chunks::<3>()
            .0
            .iter()
            .map(|c| c.map(|v| if v.is_finite() { v.max(0.0) } else { 0.0 }))
            .collect();
        Ok(DenoisedImage {
            size: f.size,
            color,
            stamp: input.stamp,
            elapsed: start.elapsed(),
        })
    }
}

#[cfg(not(feature = "denoise"))]
mod imp {
    use super::{DenoiseError, DenoiseInput, DenoisedImage, DenoiserInfo};

    pub fn probe() -> Result<DenoiserInfo, DenoiseError> {
        Err(DenoiseError::NotBuilt)
    }

    pub fn denoise(
        _cache: &mut Option<()>,
        _input: &DenoiseInput,
    ) -> Result<DenoisedImage, DenoiseError> {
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

    /// A noisy flat grey wall with a sharp albedo edge: left half albedo 0.2, right 0.8,
    /// radiance = albedo × 2 plus deterministic noise of ±100 %.
    fn noisy_wall(size: u32) -> (DenoiseInput, Vec<[f32; 3]>) {
        let n = (size * size) as usize;
        let mut state = 0x9e37_79b9u32;
        let mut rand = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as f32 / u32::MAX as f32
        };
        let mut color = Vec::with_capacity(n);
        let mut clean = Vec::with_capacity(n);
        let mut albedo = Vec::with_capacity(n);
        for i in 0..n {
            let a = if (i as u32 % size) < size / 2 {
                0.2
            } else {
                0.8
            };
            let r = a * 2.0;
            clean.push([r; 3]);
            albedo.push([a; 3]);
            let noise = 2.0 * rand();
            color.push([r * noise; 3]);
        }
        let input = DenoiseInput {
            color,
            features: Features {
                size: (size, size),
                albedo,
                normal: vec![[0.0, 0.0, 1.0]; n],
                coverage: vec![1.0; n],
            },
            passes: None,
            stamp: Stamp {
                accumulation: 7,
                samples: 4,
                mix: 0,
            },
        };
        (input, clean)
    }

    fn rmse(a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
        let sum: f32 = a
            .iter()
            .zip(b)
            .map(|(x, y)| (0..3).map(|c| (x[c] - y[c]).powi(2)).sum::<f32>())
            .sum();
        (sum / (a.len() * 3) as f32).sqrt()
    }

    #[test]
    fn denoising_removes_noise_and_keeps_the_stamp() {
        let (input, clean) = noisy_wall(64);
        match (AVAILABLE, denoise(&input)) {
            (true, Ok(out)) => {
                assert_eq!(out.size, (64, 64));
                assert_eq!(out.stamp, input.stamp);
                let before = rmse(&input.color, &clean);
                let after = rmse(&out.color, &clean);
                eprintln!("RMSE {before} → {after} in {:?}", out.elapsed);
                assert!(after < before / 4.0, "RMSE {before} → {after}");
            }
            (false, Err(DenoiseError::NotBuilt)) => {}
            (_, other) => panic!("OIDN built in: {AVAILABLE}, got {other:?}"),
        }
    }

    #[test]
    fn mismatched_sizes_are_rejected() {
        let (mut input, _) = noisy_wall(8);
        input.color.pop();
        assert_eq!(
            denoise(&input),
            Err(DenoiseError::Size {
                width: 8,
                height: 8,
                got: 63
            })
        );
    }

    #[test]
    fn the_worker_skips_stale_inputs() {
        let denoiser = Denoiser::new();
        let (input, _) = noisy_wall(16);
        for samples in 1..=3 {
            let mut job = input.clone();
            job.stamp.samples = samples;
            denoiser.submit(job);
        }
        let mut last = None;
        while let Some(result) = denoiser.recv_timeout(Duration::from_secs(30)) {
            match result {
                Ok(image) => {
                    let done = image.stamp.samples == 3;
                    last = Some(image.stamp.samples);
                    if done {
                        break;
                    }
                }
                Err(DenoiseError::NotBuilt) if !AVAILABLE => return,
                Err(e) => panic!("{e}"),
            }
        }
        // The newest input is always denoised; the ones queued behind it may be skipped.
        assert_eq!(last, Some(3));
    }
}
