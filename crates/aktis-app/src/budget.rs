//! Memory budget (M8 task 3, ADR 0020): how much memory a load may use, an estimate of what
//! a detail radius needs for the engine in use, and the largest radius that fits.
//!
//! The estimate is the **peak** while loading (and building the engine's geometry), not the
//! steady footprint, so a load that fits doesn't run out of memory halfway. It counts the
//! chunks a save really has (region headers, [`aktis_world::World::chunk_rings`]) and
//! multiplies them by per-chunk costs measured with `m8_big_world` (see
//! `docs/subsystems/far-terrain.md` → "Measurements"); re-measure them when meshing or an
//! engine's data changes.

use std::sync::OnceLock;

use crate::project_file::EngineChoice;

/// Auto budget: this share of system RAM.
pub const AUTO_SHARE: f64 = 0.5;

/// Auto budget when the system RAM can't be read.
const FALLBACK_BYTES: u64 = 8 << 30;

/// Largest budget the panel and the project file accept, in GB.
pub const MAX_BUDGET_GB: u32 = 4096;

/// Memory the app uses at a load's peak whatever the radius: the window, the GPU device,
/// the texture array and its upload, the engine's pipelines and frame targets. Fitted to the
/// app's peak footprint on the `Test` save (128 px textures, BSL, 2026-12-01; see
/// `docs/subsystems/far-terrain.md` → "Memory budget"); larger texture caps add more.
pub const FIXED_BYTES: u64 = 1700 << 20;

const KIB: u64 = 1024;

/// Peak bytes per saved chunk while loading for `engine`. Fitted with [`FIXED_BYTES`] so
/// the estimate covers the app's measured peak footprint at radius 0, 16, 28 and 32 on the
/// 26.3 `Test` save (macOS `footprint`, M8 task 3), and the benchmark's at radius 64.
/// Saved chunks that aren't fully generated count as if they were (safe side).
///
/// | Engine | Measured per chunk (radius 16 → 32) | KiB used |
/// |---|---|---|
/// | Preview | ≤ 0.6 MB (grid, CPU mesh, preview buffers) | 600 |
/// | Path Tracer | 1.39–1.46 MB (grid, mesh, quad grid, preview, path tracer) | 1 450 |
/// | Shader Pack (BSL) | 0.92–1.18 MB (grid, mesh freed as it streams, pack vertices) | 1 180 |
pub fn peak_per_chunk(engine: EngineChoice) -> u64 {
    KIB * match engine {
        EngineChoice::Preview => 600,
        EngineChoice::PathTracer => 1450,
        EngineChoice::ShaderPack => 1180,
    }
}

/// Total system RAM in bytes, read once (`None` if the OS doesn't say).
pub fn total_ram() -> Option<u64> {
    static RAM: OnceLock<Option<u64>> = OnceLock::new();
    *RAM.get_or_init(|| {
        use sysinfo::{MemoryRefreshKind, RefreshKind, System};
        let refresh = RefreshKind::nothing().with_memory(MemoryRefreshKind::nothing().with_ram());
        let ram = System::new_with_specifics(refresh)
            .ok()
            .map(|s| s.total_memory())
            .filter(|&b| b > 0);
        match ram {
            Some(b) => log::info!("system RAM: {:.1} GiB", b as f64 / (1u64 << 30) as f64),
            None => log::warn!("can't read the system RAM; the Auto memory budget is 8 GiB"),
        }
        ram
    })
}

/// The budget in bytes for a setting in GB (0 = Auto: [`AUTO_SHARE`] of `ram`).
pub fn budget_bytes(gb: u32, ram: Option<u64>) -> u64 {
    match gb {
        0 => ram.map_or(FALLBACK_BYTES, |r| (r as f64 * AUTO_SHARE) as u64),
        gb => u64::from(gb.min(MAX_BUDGET_GB)) * 1_000_000_000,
    }
}

/// A load's budget: how many bytes it may use and what each saved chunk costs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    /// Bytes the load may use at its peak.
    pub bytes: u64,
    /// Peak bytes per saved chunk ([`peak_per_chunk`] of the costliest engine in use).
    pub per_chunk: u64,
}

impl Budget {
    /// The budget for setting `gb` (0 = Auto) with `engines` in use (the costliest counts).
    pub fn new(gb: u32, engines: impl IntoIterator<Item = EngineChoice>) -> Self {
        Self {
            bytes: budget_bytes(gb, total_ram()),
            per_chunk: engines.into_iter().map(peak_per_chunk).max().unwrap_or(0),
        }
    }

    /// Estimated peak bytes for `chunks` saved chunks.
    pub fn estimate(&self, chunks: u64) -> u64 {
        FIXED_BYTES + chunks * self.per_chunk
    }

    /// The largest radius up to `requested` whose chunks fit, from `per_radius[r]` = saved
    /// chunks within radius `r` ([`aktis_world::cumulative`]; radii past its end have its
    /// last count). Never below 0: radius 0 is loaded even if it doesn't fit.
    pub fn fit_radius(&self, per_radius: &[u64], requested: i32) -> i32 {
        let last = per_radius.last().copied().unwrap_or(0);
        let chunks = |r: i32| per_radius.get(r as usize).copied().unwrap_or(last);
        (0..=requested.max(0))
            .rev()
            .find(|&r| self.estimate(chunks(r)) <= self.bytes)
            .unwrap_or(0)
    }
}

/// "32 GB" for a byte count (decimal gigabytes, as the setting).
pub fn gb_label(bytes: u64) -> String {
    let gb = bytes as f64 / 1e9;
    if gb >= 10.0 {
        format!("{gb:.0} GB")
    } else {
        format!("{gb:.1} GB")
    }
}

/// What a load did about the budget, for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fitted {
    /// Radius asked for.
    pub requested: i32,
    /// Radius loaded (≤ `requested`).
    pub radius: i32,
    /// Saved chunks within the loaded radius.
    pub chunks: u64,
    /// Estimated peak bytes of the loaded radius.
    pub estimate: u64,
    /// The budget.
    pub budget: u64,
}

impl Fitted {
    /// Whether the radius was lowered.
    pub fn lowered(&self) -> bool {
        self.radius < self.requested
    }

    /// "Radius lowered to 40 to fit the 32 GB memory budget", or `None` if it wasn't.
    pub fn message(&self) -> Option<String> {
        self.lowered().then(|| {
            format!(
                "Radius lowered from {} to {} to fit the {} memory budget.",
                self.requested,
                self.radius,
                gb_label(self.budget)
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;

    #[test]
    fn auto_is_half_of_ram_and_custom_is_decimal_gb() {
        assert_eq!(budget_bytes(0, Some(64 * GIB)), 32 * GIB);
        assert_eq!(budget_bytes(0, None), FALLBACK_BYTES);
        assert_eq!(budget_bytes(4, Some(64 * GIB)), 4_000_000_000);
        assert_eq!(
            budget_bytes(u32::MAX, None),
            u64::from(MAX_BUDGET_GB) * 1_000_000_000
        );
        assert_eq!(gb_label(32 * GIB), "34 GB");
        assert_eq!(gb_label(4_000_000_000), "4.0 GB");
    }

    #[test]
    fn the_costliest_engine_in_use_counts() {
        let b = Budget::new(4, [EngineChoice::Preview, EngineChoice::PathTracer]);
        assert_eq!(b.per_chunk, peak_per_chunk(EngineChoice::PathTracer));
        assert!(peak_per_chunk(EngineChoice::Preview) < peak_per_chunk(EngineChoice::ShaderPack));
        assert!(
            peak_per_chunk(EngineChoice::ShaderPack) < peak_per_chunk(EngineChoice::PathTracer)
        );
        assert_eq!(b.estimate(0), FIXED_BYTES);
        assert_eq!(b.estimate(10), FIXED_BYTES + 10 * b.per_chunk);
    }

    #[test]
    fn fit_radius_picks_the_largest_that_fits() {
        let b = Budget {
            bytes: FIXED_BYTES + 100,
            per_chunk: 10,
        };
        // Chunks within radius 0..=4: 1, 5, 9 (a sparse ring), 25, 49.
        let per_radius = [1, 5, 9, 25, 49];
        assert_eq!(b.fit_radius(&per_radius, 4), 2, "9 chunks fit, 25 don't");
        assert_eq!(b.fit_radius(&per_radius, 1), 1, "never above the request");
        assert_eq!(
            b.fit_radius(&per_radius, 9),
            2,
            "rings past the list are ignored"
        );
        let tiny = Budget { bytes: 0, ..b };
        assert_eq!(tiny.fit_radius(&per_radius, 4), 0, "radius 0 at least");
        let roomy = Budget {
            bytes: u64::MAX,
            ..b
        };
        assert_eq!(roomy.fit_radius(&per_radius, 4), 4);
        assert_eq!(roomy.fit_radius(&per_radius, 9), 9);
        assert_eq!(roomy.fit_radius(&[], 3), 3, "no chunks at all fit");
    }

    #[test]
    fn fitted_says_when_it_lowered() {
        let f = Fitted {
            requested: 64,
            radius: 40,
            chunks: 3000,
            estimate: 3 * GIB,
            budget: 4_000_000_000,
        };
        assert_eq!(
            f.message().unwrap(),
            "Radius lowered from 64 to 40 to fit the 4.0 GB memory budget."
        );
        assert_eq!(
            Fitted {
                radius: 64,
                ..f.clone()
            }
            .message(),
            None
        );
    }
}
