//! Adaptive sampling (M15 task 7, ADR 0032): with [`crate::PathTracerSettings::adaptive`] the
//! accumulation has one more `vec4` per pixel, after the others, whose `x` sums the squared
//! luminance of the samples. A pixel with at least [`MIN_SAMPLES`] samples whose mean
//! luminance has a relative standard error below the noise threshold gets no more samples:
//! the shader skips it. [`converged`] is the CPU mirror of the shader's test (`trace.wgsl`,
//! `adaptive_done`); the engine counts the pixels done every [`CHECK_EVERY`] passes.
//!
//! The error is measured against the mean luminance after exposure, but at least [`FLOOR`]
//! (a very dark grey), so dark pixels stop at a small absolute error instead of never.

use aktis_render::Converged;

/// Samples a pixel always gets before it may stop.
pub const MIN_SAMPLES: u32 = 16;
/// Passes between counts of the pixels done (a read-back of the accumulation).
pub const CHECK_EVERY: u32 = 16;
/// Range of the noise threshold the UI offers (relative standard error).
pub const NOISE_RANGE: std::ops::RangeInclusive<f32> = 0.005..=0.2;
/// Default noise threshold.
pub const DEFAULT_NOISE: f32 = 0.02;
/// Smallest mean luminance (after exposure) the error is measured against.
pub const FLOOR: f32 = 0.01;

/// Rec. 709 luminance of linear RGB.
pub fn luminance(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

/// Whether a pixel needs no more samples: `beauty` is its first layer (radiance sum, sample
/// count), `stats` its adaptive layer (squared-luminance sum in `x`), `threshold` the
/// noise threshold, `scale` the exposure (`2^exposure`).
pub fn converged(beauty: [f32; 4], stats: [f32; 4], threshold: f32, scale: f32) -> bool {
    let n = beauty[3];
    if n < MIN_SAMPLES as f32 {
        return false;
    }
    let mean = luminance([beauty[0], beauty[1], beauty[2]]) / n;
    let variance = (stats[0] / n - mean * mean).max(0.0);
    let error = (variance / n).sqrt();
    error < threshold * mean.max(FLOOR / scale.max(1e-6))
}

/// Counts the converged pixels of a raw accumulation of `layers` per pixel (the adaptive
/// layer last).
pub fn count(sums: &[[f32; 4]], layers: u32, threshold: f32, scale: f32) -> Converged {
    let layers = layers.max(2) as usize;
    let pixels = sums.chunks_exact(layers);
    let total = pixels.len() as u32;
    let done = pixels
        .filter(|px| converged(px[0], px[layers - 1], threshold, scale))
        .count() as u32;
    Converged {
        done,
        pixels: total,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pixel of `n` samples of luminance `a` and `b`, half each.
    fn pixel(n: f32, a: f32, b: f32) -> ([f32; 4], [f32; 4]) {
        let sum = (a + b) * n / 2.0;
        let sq = (a * a + b * b) * n / 2.0;
        ([sum, sum, sum, n], [sq, 0.0, 0.0, 0.0])
    }

    #[test]
    fn pixels_stop_when_their_error_is_small_enough() {
        // Mean 1, standard deviation 0.1: error 0.1 / √n.
        let (beauty, stats) = pixel(64.0, 0.9, 1.1);
        assert!(converged(beauty, stats, 0.02, 1.0), "0.0125 < 0.02");
        assert!(!converged(beauty, stats, 0.01, 1.0), "0.0125 > 0.01");
        // Too few samples, however clean.
        let (beauty, stats) = pixel(8.0, 1.0, 1.0);
        assert!(!converged(beauty, stats, 0.2, 1.0));
        // Black stops (no error at all); a dark pixel is measured against the floor.
        let (beauty, stats) = pixel(16.0, 0.0, 0.0);
        assert!(converged(beauty, stats, 0.005, 1.0));
        let (beauty, stats) = pixel(64.0, 0.0, 0.002);
        assert!(converged(beauty, stats, 0.02, 1.0), "error 1.25e-4 < 2e-4");
        // …and exposure makes the floor relatively lower: brighter, so it must be cleaner.
        assert!(!converged(beauty, stats, 0.02, 64.0));
    }

    #[test]
    fn counts_pixels_done_in_an_accumulation() {
        let (b1, s1) = pixel(64.0, 0.9, 1.1);
        let (b2, s2) = pixel(64.0, 0.0, 2.0);
        let sums = [b1, s1, b2, s2];
        assert_eq!(count(&sums, 2, 0.02, 1.0), Converged { done: 1, pixels: 2 });
        // With passes the adaptive layer is the sixth.
        let mut with_passes = vec![b1, [0.0; 4], [0.0; 4], [0.0; 4], [0.0; 4], s1];
        with_passes.extend([b2, [0.0; 4], [0.0; 4], [0.0; 4], [0.0; 4], s2]);
        assert_eq!(count(&with_passes, 6, 0.02, 1.0).done, 1);
        assert!(!count(&with_passes, 6, 0.02, 1.0).all());
        assert!(count(&with_passes, 6, 1.0, 1.0).all());
    }
}
