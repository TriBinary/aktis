//! Memory budget (M8 task 3, ADR 0020): how much memory a load may use, an estimate of what
//! a detail radius needs for the engine in use, and the largest radius that fits.
//!
//! The estimate is the **peak** while loading (and building the engine's geometry), not the
//! steady footprint, so a load that fits doesn't run out of memory halfway. It counts the
//! chunks a save really has (region headers, [`aktis_world::World::chunk_rings`]) and
//! multiplies them by per-chunk costs measured with `m8_big_world` (see
//! `docs/subsystems/far-terrain.md` → "Measurements"); re-measure them when meshing or an
//! engine's data changes.

use crate::strings::{fill, tr};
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
/// | Path Tracer | 1.39–1.46 MB (grid, mesh, quad grid, preview, path tracer) | 1 500 |
/// | Shader Pack (BSL) | 0.92–1.18 MB (grid, mesh freed as it streams, pack vertices) | 1 500 |
///
/// Since the CPU keeps the mesh (ADR 0051, M22 task 5) the benchmark's peak at radius 64
/// grew by 58 KiB per chunk with the path tracer and its shader-pack steady state by
/// 320 KiB per chunk (the mesh no longer freed as it streams), added to the fitted costs.
pub fn peak_per_chunk(engine: EngineChoice) -> u64 {
    KIB * match engine {
        EngineChoice::Preview => 600,
        EngineChoice::PathTracer => 1500,
        EngineChoice::ShaderPack => 1500,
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
    /// Peak bytes per far column ([`far_per_column`] of the costliest engine in use).
    pub per_far_column: u64,
}

impl Budget {
    /// The budget for setting `gb` (0 = Auto) with `engines` in use (the costliest counts).
    pub fn new(gb: u32, engines: impl IntoIterator<Item = EngineChoice> + Clone) -> Self {
        Self {
            bytes: budget_bytes(gb, total_ram()),
            per_chunk: engines
                .clone()
                .into_iter()
                .map(peak_per_chunk)
                .max()
                .unwrap_or(0),
            per_far_column: engines.into_iter().map(far_per_column).max().unwrap_or(0),
        }
    }

    /// Estimated peak bytes of the far terrain between `detail_radius` and `far_radius`.
    pub fn far(&self, rings: &[u64], detail_radius: i32, far_radius: i32) -> u64 {
        far_columns(rings, detail_radius, far_radius) * self.per_far_column
    }

    /// Estimated peak bytes of the far terrain around a chunk set (M18 task 2): the square
    /// out to `far_radius` around chunk `center` without a detail radius
    /// (`rings` around `center`), less the set's chunks at their levels. Set chunks that
    /// aren't saved are subtracted too, so it may come out a little low.
    pub fn far_around(
        &self,
        rings: &[u64],
        set: &aktis_world::ChunkSet,
        center: (i32, i32),
        far_radius: i32,
    ) -> u64 {
        use aktis_world::lod::{level_for_offset, side};
        let inside: u64 = set
            .iter()
            .map(|(x, z)| (x - center.0).abs().max((z - center.1).abs()))
            .filter(|&d| d <= far_radius)
            .map(|d| (side(level_for_offset(d + 1)) as u64).pow(2))
            .sum();
        far_columns(rings, -1, far_radius).saturating_sub(inside) * self.per_far_column
    }

    /// Estimated peak bytes for `chunks` saved chunks.
    pub fn estimate(&self, chunks: u64) -> u64 {
        FIXED_BYTES + chunks * self.per_chunk
    }

    /// Estimated peak bytes of detail radius `radius` plus far terrain out to `far_radius`,
    /// from `rings[d]` = saved chunks `d` chunks from the centre
    /// ([`aktis_world::World::chunk_rings`]; rings past its end have none).
    pub fn total(&self, rings: &[u64], radius: i32, far_radius: i32) -> u64 {
        self.estimate(detail_chunks(rings, radius)) + self.far(rings, radius, far_radius)
    }

    /// The largest detail radius up to `requested` whose [`Self::total`] fits, with far
    /// terrain out to `far_radius` (kept whatever the detail radius). Never below 0: radius
    /// 0 is loaded even if it doesn't fit.
    pub fn fit(&self, rings: &[u64], requested: i32, far_radius: i32) -> i32 {
        (0..=requested.max(0))
            .rev()
            .find(|&r| self.total(rings, r, far_radius) <= self.bytes)
            .unwrap_or(0)
    }
}

/// Saved chunks within `radius` (the sum of `rings[0..=radius]`).
pub fn detail_chunks(rings: &[u64], radius: i32) -> u64 {
    rings.iter().take(radius.max(-1) as usize + 1).sum()
}

/// Peak bytes per far column for `engine`, rounded up. Every engine keeps the column (10 B)
/// and its gaps (M22 task 4: 10 B each, 0.06–0.23 per column on the test saves). Far
/// overhangs raised the far quads from ~1.1 to 1.5–1.9 per column (`Test` 1.52, `Test2`
/// 1.86 at far radius 64–128); the costs below use `Test2`'s.
///
/// | Engine | What else is alive at the peak | B |
/// |---|---|---|
/// | Preview | the far mesh on the CPU before upload and on the GPU (2 × ~93 B) | 200 |
/// | Path Tracer | the preview's, plus its packed column, gap word, light word and gap records on the CPU and GPU (2 × ~23 B; task 7, M22 tasks 4 and 6) and its light source (2 × 4 B) | 260 |
/// | Shader Pack | the far mesh (~93 B), its pack vertices on the CPU until upload and on the GPU (2 × ~330 B; task 8) | 770 |
pub fn far_per_column(engine: EngineChoice) -> u64 {
    match engine {
        EngineChoice::Preview => 200,
        EngineChoice::PathTracer => 260,
        EngineChoice::ShaderPack => 770,
    }
}

/// Far columns between `detail_radius` and `far_radius`: each saved chunk's columns at its
/// ring's level.
pub fn far_columns(rings: &[u64], detail_radius: i32, far_radius: i32) -> u64 {
    use aktis_world::lod::{level_for_offset, side};
    (detail_radius.max(-1) + 1..=far_radius)
        .map(|d| {
            let chunks = rings.get(d as usize).copied().unwrap_or(0);
            let n = side(level_for_offset(d - detail_radius.max(-1))) as u64;
            chunks * n * n
        })
        .sum()
}

/// "32 GB" for a byte count (decimal gigabytes, as the setting).
pub fn gb_label(bytes: u64) -> String {
    let gb = bytes as f64 / 1e9;
    if gb >= 10.0 {
        fill(tr().gb, &[("gb", &format!("{:.0}", gb))])
    } else {
        fill(tr().gb, &[("gb", &format!("{:.1}", gb))])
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
    /// Estimated peak bytes of the loaded radius and the far terrain.
    pub estimate: u64,
    /// The far terrain's share of `estimate`.
    pub far_estimate: u64,
    /// The budget.
    pub budget: u64,
}

impl Fitted {
    /// Whether the radius was lowered.
    pub fn lowered(&self) -> bool {
        self.radius < self.requested
    }

    /// Whether the load is over the budget all the same (a chunk set, which is never
    /// shrunk, or radius 0).
    pub fn over(&self) -> bool {
        self.estimate > self.budget
    }

    /// "Detail radius lowered from 64 to 40 to fit the 32 GB memory budget", or, when it
    /// still doesn't fit, "Needs ≈ 40 GB, over the 32 GB memory budget"; `None` otherwise.
    pub fn message(&self) -> Option<String> {
        if self.lowered() {
            Some(fill(
                tr().detail_radius_lowered_from_to_to,
                &[
                    ("requested", &self.requested),
                    ("radius", &self.radius),
                    ("budget", &(gb_label(self.budget))),
                ],
            ))
        } else if self.over() {
            Some(fill(
                tr().needs_about_over_the_memory_budget,
                &[
                    ("need", &(gb_label(self.estimate))),
                    ("budget", &(gb_label(self.budget))),
                ],
            ))
        } else {
            None
        }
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
            peak_per_chunk(EngineChoice::ShaderPack) <= peak_per_chunk(EngineChoice::PathTracer)
        );
        assert_eq!(b.estimate(0), FIXED_BYTES);
        assert_eq!(b.estimate(10), FIXED_BYTES + 10 * b.per_chunk);
    }

    #[test]
    fn fit_picks_the_largest_radius_that_fits() {
        let b = Budget {
            bytes: FIXED_BYTES + 100,
            per_chunk: 10,
            per_far_column: 1,
        };
        // Saved chunks per ring 0..=4: 1, 4, 4 (a sparse ring), 16, 24 → within radius
        // 0..=4: 1, 5, 9, 25, 49.
        let rings = [1, 4, 4, 16, 24];
        assert_eq!(detail_chunks(&rings, 2), 9);
        assert_eq!(
            detail_chunks(&rings, 9),
            49,
            "rings past the list are empty"
        );
        assert_eq!(b.fit(&rings, 4, 0), 2, "9 chunks fit, 25 don't");
        assert_eq!(b.fit(&rings, 1, 0), 1, "never above the request");
        assert_eq!(b.fit(&rings, 9, 0), 2);
        let tiny = Budget { bytes: 0, ..b };
        assert_eq!(tiny.fit(&rings, 4, 0), 0, "radius 0 at least");
        let roomy = Budget {
            bytes: u64::MAX,
            ..b
        };
        assert_eq!(roomy.fit(&rings, 4, 0), 4);
        assert_eq!(roomy.fit(&[], 3, 0), 3, "no chunks at all fit");
    }

    #[test]
    fn far_terrain_counts_its_columns_by_level() {
        // One saved chunk in every ring out to 300.
        let rings = vec![1u64; 301];
        let far_bytes = |d: i32, f: i32| far_columns(&rings, d, f);
        // Detail radius 8: rings 9..=24 are level 0 (256 columns), 25..=56 level 1 (64).
        assert_eq!(far_bytes(8, 24), 16 * 256);
        assert_eq!(far_bytes(8, 56), 16 * 256 + 32 * 64);
        assert_eq!(far_bytes(8, 8), 0, "no far area");
        assert_eq!(far_bytes(8, 4), 0);
        // Beyond 240 chunks outside: one column per chunk.
        assert_eq!(far_bytes(0, 300) - far_bytes(0, 240), 60);
        // A smaller detail radius moves the fine rings inwards: more far bytes.
        assert!(far_bytes(4, 56) > far_bytes(8, 56));
        assert!(
            far_per_column(EngineChoice::ShaderPack) > far_per_column(EngineChoice::PathTracer)
        );
        assert!(far_per_column(EngineChoice::PathTracer) > far_per_column(EngineChoice::Preview));
        // The far terrain stays; the detail radius shrinks until both fit (4 detail chunks
        // within radius 3 at 100 kB each).
        let b = Budget {
            bytes: FIXED_BYTES + 4 * 100_000 + far_bytes(3, 40) * 170,
            per_chunk: 100_000,
            per_far_column: 170,
        };
        assert_eq!(b.fit(&rings, 10, 40), 3);
        assert_eq!(b.total(&rings, 3, 40), b.bytes);
    }

    #[test]
    fn fitted_says_when_it_lowered() {
        let f = Fitted {
            requested: 64,
            radius: 40,
            chunks: 3000,
            estimate: 3 * GIB,
            far_estimate: 0,
            budget: 4_000_000_000,
        };
        assert_eq!(
            f.message().unwrap(),
            "Detail radius lowered from 64 to 40 to fit the 4.0 GB memory budget."
        );
        assert_eq!(
            Fitted {
                radius: 64,
                ..f.clone()
            }
            .message(),
            None
        );
        // A chunk set isn't shrunk: over the budget, it says so.
        let set = Fitted {
            requested: 0,
            radius: 0,
            estimate: 5_000_000_000,
            ..f
        };
        assert!(set.over() && !set.lowered());
        assert_eq!(
            set.message().unwrap(),
            "Needs ≈ 5.0 GB, over the 4.0 GB memory budget."
        );
    }

    #[test]
    fn far_terrain_around_a_set_leaves_its_chunks_out() {
        let b = Budget {
            bytes: 0,
            per_chunk: 0,
            per_far_column: 1,
        };
        // A saved chunk in every ring; the set holds the centre and one chunk 3 away.
        let rings = vec![1u64; 41];
        let set = aktis_world::ChunkSet::from_runs([[0, 0, 0], [3, 2, 2]]);
        assert_eq!(
            b.far_around(&rings, &set, (0, 0), 40),
            far_columns(&rings, -1, 40) - 2 * 256
        );
        assert_eq!(b.far_around(&rings, &set, (0, 0), 0), 0);
    }
}
