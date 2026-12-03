//! Aperture shapes (M11 task 3): lens masks and their importance sampling.
//!
//! Every shape but the circle is a [`LensMask`]: a [`MASK_SIZE`]² grid of weights over the
//! unit lens square `[-1, 1]²` (row 0 at the top, so an image looks as it does on screen).
//! The built-in shapes are rasterized here in code ([`LensMask::shape`]); a user's image
//! comes in as greyscale ([`LensMask::from_luma`]). The path tracer samples a mask through
//! a 2D CDF texture ([`LensMask::cdf_texels`]): a binary search over the row marginal, then
//! over the row's conditional, then a uniform position inside the texel, which gives each
//! point a density proportional to its weight. [`LensMask::sample`] is the CPU mirror of
//! `sample_lens_mask` in `trace.wgsl`.

use aktis_scene::ApertureShape;
use glam::Vec2;

/// Side of a lens mask in texels.
pub const MASK_SIZE: usize = 256;

/// Sub-samples per texel side when rasterizing a built-in shape (anti-aliased edges).
const SUPERSAMPLE: usize = 4;

/// Standard deviation of [`ApertureShape::Gaussian`], in units of the aperture.
pub const GAUSSIAN_SIGMA: f32 = 0.4;

/// Weights over the unit lens square, `MASK_SIZE`² of them, row-major from the top.
#[derive(Debug, Clone, PartialEq)]
pub struct LensMask {
    weights: Vec<f32>,
    /// Row marginal CDF (`MASK_SIZE` entries, last = 1).
    rows: Vec<f32>,
    /// Conditional CDF per row (`MASK_SIZE`² entries, each row's last = 1).
    cols: Vec<f32>,
}

impl LensMask {
    /// The built-in mask of `shape`; `None` for [`ApertureShape::Circle`] (sampled
    /// exactly with the concentric mapping) and [`ApertureShape::Mask`] (the user's image).
    pub fn shape(shape: ApertureShape) -> Option<Self> {
        let inside: Box<dyn Fn(Vec2) -> f32> = match shape {
            ApertureShape::Circle | ApertureShape::Mask => return None,
            // Flat top and bottom: corners on the x axis.
            ApertureShape::Hexagon => Box::new(|p| f32::from(u8::from(in_polygon(p, 6, 0.0)))),
            // A corner at the top.
            ApertureShape::Pentagon => {
                Box::new(|p| f32::from(u8::from(in_polygon(p, 5, std::f32::consts::FRAC_PI_2))))
            }
            ApertureShape::Star => Box::new(|p| f32::from(u8::from(in_star(p)))),
            ApertureShape::Gaussian => {
                Box::new(|p| (-p.length_squared() / (2.0 * GAUSSIAN_SIGMA * GAUSSIAN_SIGMA)).exp())
            }
        };
        let n = MASK_SIZE * SUPERSAMPLE;
        let mut weights = vec![0.0; MASK_SIZE * MASK_SIZE];
        for y in 0..MASK_SIZE {
            for x in 0..MASK_SIZE {
                let mut sum = 0.0;
                for sy in 0..SUPERSAMPLE {
                    for sx in 0..SUPERSAMPLE {
                        let px = (x * SUPERSAMPLE + sx) as f32 + 0.5;
                        let py = (y * SUPERSAMPLE + sy) as f32 + 0.5;
                        sum += inside(Vec2::new(
                            px / n as f32 * 2.0 - 1.0,
                            1.0 - py / n as f32 * 2.0,
                        ));
                    }
                }
                weights[y * MASK_SIZE + x] = sum / (SUPERSAMPLE * SUPERSAMPLE) as f32;
            }
        }
        Self::from_weights(weights)
    }

    /// A mask from `MASK_SIZE`² greyscale bytes, row-major from the top (0 = closed,
    /// 255 = open); `None` if the size is wrong or every byte is 0.
    pub fn from_luma(luma: &[u8]) -> Option<Self> {
        if luma.len() != MASK_SIZE * MASK_SIZE {
            return None;
        }
        Self::from_weights(luma.iter().map(|&v| f32::from(v) / 255.0).collect())
    }

    fn from_weights(weights: Vec<f32>) -> Option<Self> {
        let mut cols = vec![0.0; MASK_SIZE * MASK_SIZE];
        let mut row_sums = vec![0.0f64; MASK_SIZE];
        for y in 0..MASK_SIZE {
            let row = &weights[y * MASK_SIZE..(y + 1) * MASK_SIZE];
            let total: f64 = row.iter().map(|&w| f64::from(w.max(0.0))).sum();
            row_sums[y] = total;
            let mut acc = 0.0f64;
            for x in 0..MASK_SIZE {
                acc += f64::from(row[x].max(0.0));
                cols[y * MASK_SIZE + x] = if total > 0.0 {
                    (acc / total) as f32
                } else {
                    (x + 1) as f32 / MASK_SIZE as f32
                };
            }
            cols[y * MASK_SIZE + MASK_SIZE - 1] = 1.0;
        }
        let total: f64 = row_sums.iter().sum();
        if total <= 0.0 {
            return None;
        }
        let mut rows = vec![0.0; MASK_SIZE];
        let mut acc = 0.0f64;
        for y in 0..MASK_SIZE {
            acc += row_sums[y];
            rows[y] = (acc / total) as f32;
        }
        rows[MASK_SIZE - 1] = 1.0;
        Some(Self {
            weights,
            rows,
            cols,
        })
    }

    /// The weight of texel `(x, y)` (row 0 at the top).
    pub fn weight(&self, x: usize, y: usize) -> f32 {
        self.weights[y * MASK_SIZE + x]
    }

    /// The CDF texture's texels: `MASK_SIZE` columns × `MASK_SIZE + 1` rows of `f32`;
    /// rows `0..MASK_SIZE` are the conditional CDFs, the last row the row marginal.
    pub fn cdf_texels(&self) -> Vec<f32> {
        let mut t = self.cols.clone();
        t.extend_from_slice(&self.rows);
        t
    }

    /// A point on the unit lens (x right, y up, in `[-1, 1]²`) for a uniform sample `u` in
    /// `[0, 1)²`, with density proportional to the mask.
    pub fn sample(&self, u: Vec2) -> Vec2 {
        let (y, fy) = search(&self.rows, u.y);
        let (x, fx) = search(&self.cols[y * MASK_SIZE..(y + 1) * MASK_SIZE], u.x);
        let n = MASK_SIZE as f32;
        Vec2::new(
            (x as f32 + fx) / n * 2.0 - 1.0,
            1.0 - (y as f32 + fy) / n * 2.0,
        )
    }
}

/// The first index whose CDF value exceeds `u`, and where `u` falls inside that bin (0–1).
fn search(cdf: &[f32], u: f32) -> (usize, f32) {
    // Binary search for the first entry > u (same steps as the shader).
    let (mut lo, mut hi) = (0usize, cdf.len() - 1);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if cdf[mid] > u {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    let before = if lo == 0 { 0.0 } else { cdf[lo - 1] };
    let width = cdf[lo] - before;
    let f = if width > 0.0 {
        ((u - before) / width).clamp(0.0, 0.999_999)
    } else {
        0.5
    };
    (lo, f)
}

/// Whether `p` lies in the regular `sides`-gon of circumradius 1 with a corner at angle
/// `start` (radians from +x, counter-clockwise).
fn in_polygon(p: Vec2, sides: u32, start: f32) -> bool {
    let step = std::f32::consts::TAU / sides as f32;
    // The apothem direction of each edge is half a step past a corner.
    let apothem = (step * 0.5).cos();
    (0..sides).all(|i| {
        let a = start + step * (i as f32 + 0.5);
        p.dot(Vec2::new(a.cos(), a.sin())) <= apothem
    })
}

/// Whether `p` lies in the five-pointed star of outer radius 1 with a point at the top
/// (inner radius 0.382, the regular pentagram's).
fn in_star(p: Vec2) -> bool {
    const INNER: f32 = 0.381_966;
    let r = p.length();
    if r > 1.0 {
        return false;
    }
    if r <= INNER * (36f32.to_radians().cos()) {
        return true;
    }
    // Fold the angle into one tenth of the star: between a point (0) and a notch (36°).
    let tenth = 36f32.to_radians();
    let a = (p.y.atan2(p.x) - std::f32::consts::FRAC_PI_2).rem_euclid(2.0 * tenth);
    let a = if a > tenth { 2.0 * tenth - a } else { a };
    // The edge from the point (1, angle 0) to the notch (INNER, angle 36°).
    let q = Vec2::new(a.cos(), a.sin()) * r;
    let (tip, notch) = (
        Vec2::new(1.0, 0.0),
        Vec2::new(tenth.cos(), tenth.sin()) * INNER,
    );
    let edge = notch - tip;
    let rel = q - tip;
    // Inside when on the centre's side of the edge.
    let cross = |a: Vec2, b: Vec2| a.x * b.y - a.y * b.x;
    cross(edge, rel).signum() == cross(edge, -tip).signum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(mask: &LensMask) -> f32 {
        let mut sum = 0.0;
        for y in 0..MASK_SIZE {
            for x in 0..MASK_SIZE {
                sum += mask.weight(x, y);
            }
        }
        // The square is 2 × 2.
        sum / (MASK_SIZE * MASK_SIZE) as f32 * 4.0
    }

    #[test]
    fn shapes_have_their_areas() {
        let tau = std::f32::consts::TAU;
        let polygon = |n: f32| 0.5 * n * (tau / n).sin();
        let hex = LensMask::shape(ApertureShape::Hexagon).unwrap();
        assert!((area(&hex) - polygon(6.0)).abs() < 0.01, "{}", area(&hex));
        let pent = LensMask::shape(ApertureShape::Pentagon).unwrap();
        assert!((area(&pent) - polygon(5.0)).abs() < 0.01, "{}", area(&pent));
        // A regular pentagram: 10 triangles of the outer and inner radius, 36° apart.
        let star = LensMask::shape(ApertureShape::Star).unwrap();
        let want = 10.0 * 0.5 * 0.381_966 * 36f32.to_radians().sin();
        assert!(
            (area(&star) - want).abs() < 0.01,
            "{} vs {want}",
            area(&star)
        );
        assert!(LensMask::shape(ApertureShape::Circle).is_none());
        assert!(LensMask::shape(ApertureShape::Mask).is_none());
    }

    #[test]
    fn shapes_point_the_documented_way() {
        let texel = |p: Vec2| {
            let x = ((p.x + 1.0) * 0.5 * MASK_SIZE as f32) as usize;
            let y = ((1.0 - p.y) * 0.5 * MASK_SIZE as f32) as usize;
            (x.min(MASK_SIZE - 1), y.min(MASK_SIZE - 1))
        };
        let at = |m: &LensMask, p: Vec2| {
            let (x, y) = texel(p);
            m.weight(x, y)
        };
        let star = LensMask::shape(ApertureShape::Star).unwrap();
        assert_eq!(at(&star, Vec2::new(0.0, 0.9)), 1.0, "a point at the top");
        assert_eq!(
            at(&star, Vec2::new(0.0, -0.9)),
            0.0,
            "a notch at the bottom"
        );
        let pent = LensMask::shape(ApertureShape::Pentagon).unwrap();
        assert_eq!(at(&pent, Vec2::new(0.0, 0.95)), 1.0);
        assert_eq!(at(&pent, Vec2::new(0.0, -0.95)), 0.0);
        let hex = LensMask::shape(ApertureShape::Hexagon).unwrap();
        assert_eq!(at(&hex, Vec2::new(0.95, 0.0)), 1.0, "a corner on the side");
        assert_eq!(at(&hex, Vec2::new(0.0, 0.95)), 0.0, "flat on top");
    }

    #[test]
    fn samples_follow_the_mask() {
        // Left half open, right half closed, top half twice as bright as the bottom.
        let mut luma = vec![0u8; MASK_SIZE * MASK_SIZE];
        for y in 0..MASK_SIZE {
            for x in 0..MASK_SIZE / 2 {
                luma[y * MASK_SIZE + x] = if y < MASK_SIZE / 2 { 200 } else { 100 };
            }
        }
        let m = LensMask::from_luma(&luma).unwrap();
        let (mut top, mut n) = (0, 0);
        for j in 0..64 {
            for i in 0..64 {
                let u = Vec2::new((i as f32 + 0.5) / 64.0, (j as f32 + 0.5) / 64.0);
                let p = m.sample(u);
                assert!(p.x <= 0.0 && p.x >= -1.0 && p.y.abs() <= 1.0, "{p}");
                n += 1;
                top += usize::from(p.y > 0.0);
            }
        }
        let share = top as f32 / n as f32;
        assert!((share - 2.0 / 3.0).abs() < 0.02, "{share}");
    }

    #[test]
    fn cdfs_end_at_one_and_rise() {
        let m = LensMask::shape(ApertureShape::Gaussian).unwrap();
        let t = m.cdf_texels();
        assert_eq!(t.len(), MASK_SIZE * (MASK_SIZE + 1));
        for row in t.chunks(MASK_SIZE) {
            assert_eq!(row[MASK_SIZE - 1], 1.0);
            assert!(row.windows(2).all(|w| w[0] <= w[1]));
        }
        // Gaussian samples cluster in the middle.
        let near = (0..1000)
            .map(|i| {
                let u = Vec2::new((i as f32 * 0.618_034).fract(), (i as f32 + 0.5) / 1000.0);
                m.sample(u).length()
            })
            .filter(|&r| r < GAUSSIAN_SIGMA)
            .count();
        assert!(near > 300, "{near}");
    }

    #[test]
    fn empty_or_wrong_masks_are_refused() {
        assert!(LensMask::from_luma(&vec![0; MASK_SIZE * MASK_SIZE]).is_none());
        assert!(LensMask::from_luma(&[255; 16]).is_none());
    }
}
