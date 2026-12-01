//! Emissive quads as light sources (ADR 0012), CPU side and mirror of the light sampling in
//! `trace.wgsl` (keep them in step).
//!
//! Every quad with a vertex light level > 0 (lava, model `light_emission`, the block light
//! table) is a light. One light is picked per shading point with probability proportional
//! to its [`power`] (area × level / 15) through an alias table (Vose), then a point on it
//! uniformly by area. Both sides of a quad emit, as both sides are surfaces in the path view.
//! Quads that glow only through a LabPBR emission map (level 0) aren't in the list; they are
//! found by bounces alone.

use glam::{Vec2, Vec3};

use crate::accel::Quad;

/// One entry of the alias table (16 bytes, `Pod`), matches `LightEntry` in `trace.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct LightEntry {
    /// Index of the light's quad in the quad grid.
    pub quad: u32,
    /// Probability of keeping this entry's own light when the bucket is picked.
    pub prob: f32,
    /// Entry index whose light is taken otherwise.
    pub alias: u32,
    /// Padding to 16 bytes.
    pub _pad: u32,
}

/// Light level 0–15 of a quad (its vertices' light bits).
pub fn light_level(q: &Quad) -> u8 {
    (q.color >> 28) as u8
}

/// Area of a quad (blocks²): the parallelogram's, or half of it for a triangle.
pub fn area(q: &Quad) -> f32 {
    let full = q.normal().length();
    if q.is_triangle() { full / 2.0 } else { full }
}

/// Sampling weight of a quad: area × level / 15 (0 for quads that don't glow).
pub fn power(q: &Quad) -> f32 {
    area(q) * f32::from(light_level(q)) / 15.0
}

/// The light list of a world: an alias table over its emissive quads.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LightList {
    entries: Vec<LightEntry>,
    total_power: f32,
}

impl LightList {
    /// Collects the emissive quads of `quads` (indices as in the quad grid) and builds the
    /// alias table.
    pub fn build(quads: &[Quad]) -> Self {
        let lights: Vec<(u32, f32)> = quads
            .iter()
            .enumerate()
            .filter_map(|(i, q)| {
                let p = power(q);
                (p > 0.0).then_some((i as u32, p))
            })
            .collect();
        let total: f64 = lights.iter().map(|&(_, p)| f64::from(p)).sum();
        if lights.is_empty() || total <= 0.0 {
            return Self::default();
        }
        let n = lights.len();
        // Vose's alias method: scaled probabilities, then pair small with large buckets.
        let mut scaled: Vec<f64> = lights
            .iter()
            .map(|&(_, p)| f64::from(p) / total * n as f64)
            .collect();
        let mut entries: Vec<LightEntry> = lights
            .iter()
            .enumerate()
            .map(|(i, &(quad, _))| LightEntry {
                quad,
                prob: 1.0,
                alias: i as u32,
                _pad: 0,
            })
            .collect();
        let (mut small, mut large): (Vec<usize>, Vec<usize>) =
            (0..n).partition(|&i| scaled[i] < 1.0);
        while let (Some(s), Some(&l)) = (small.pop(), large.last()) {
            entries[s].prob = scaled[s] as f32;
            entries[s].alias = l as u32;
            scaled[l] = scaled[l] + scaled[s] - 1.0;
            if scaled[l] < 1.0 {
                large.pop();
                small.push(l);
            }
        }
        // Leftovers (rounding) keep their own light: prob stays 1.
        Self {
            entries,
            total_power: total as f32,
        }
    }

    /// The alias table, one entry per light.
    pub fn entries(&self) -> &[LightEntry] {
        &self.entries
    }

    /// Number of lights.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the world has no lights.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Sum of all lights' [`power`].
    pub fn total_power(&self) -> f32 {
        self.total_power
    }

    /// Probability of picking quad `q` (0 if it isn't a light or the list is empty).
    pub fn pmf(&self, q: &Quad) -> f32 {
        if self.total_power > 0.0 {
            power(q) / self.total_power
        } else {
            0.0
        }
    }

    /// Picks a light with two uniform numbers in 0..1: `u_bucket` chooses an entry, `u_coin`
    /// its own light or its alias. Returns the quad index. Panics on an empty list.
    pub fn pick(&self, u_bucket: f32, u_coin: f32) -> u32 {
        let n = self.entries.len();
        let i = ((u_bucket * n as f32) as usize).min(n - 1);
        let e = self.entries[i];
        if u_coin < e.prob {
            e.quad
        } else {
            self.entries[e.alias as usize].quad
        }
    }
}

/// A point of `q` for uniform numbers `u`, `v` in 0..1 (uniform by area) and its
/// parallelogram coordinates. For a triangle, points beyond `u + v = 1` are folded back
/// (`1 − u`, `1 − v`).
pub fn sample_point(q: &Quad, u: f32, v: f32) -> (Vec3, Vec2) {
    let (u, v) = if q.is_triangle() && u + v > 1.0 {
        (1.0 - u, 1.0 - v)
    } else {
        (u, v)
    };
    let p = Vec3::from(q.origin) + Vec3::from(q.edge_a) * u + Vec3::from(q.edge_b) * v;
    (p, Vec2::new(u, v))
}

/// Solid-angle density of choosing a point on `q` seen at distance `dist` under
/// `cos_light` (cosine between the quad's normal and the direction to the shading point,
/// either side), when `q` is picked with probability `pmf`.
pub fn solid_angle_pdf(pmf: f32, q: &Quad, dist: f32, cos_light: f32) -> f32 {
    let c = cos_light.abs();
    let a = area(q);
    if pmf <= 0.0 || c <= 1e-6 || a <= 0.0 {
        return 0.0;
    }
    pmf * dist * dist / (a * c)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A quad with corner `origin`, edges `a`, `b` and light `level`.
    fn quad(origin: Vec3, a: Vec3, b: Vec3, level: u8) -> Quad {
        Quad {
            origin: origin.to_array(),
            edge_a: a.to_array(),
            edge_b: b.to_array(),
            uv_origin: 0,
            uv_a: 0,
            uv_b: 0,
            layer: 0,
            color: u32::from(level) << 28 | 0x00ff_ffff,
        }
    }

    fn unit(level: u8) -> Quad {
        quad(Vec3::ZERO, Vec3::X, Vec3::Z, level)
    }

    /// Probability of each entry's quad implied by the alias table.
    fn implied(list: &LightList) -> Vec<f64> {
        let n = list.len() as f64;
        let mut p = vec![0.0; list.len()];
        for (i, e) in list.entries().iter().enumerate() {
            p[i] += f64::from(e.prob) / n;
            p[e.alias as usize] += (1.0 - f64::from(e.prob)) / n;
        }
        p
    }

    #[test]
    fn power_is_area_times_level() {
        assert_eq!(light_level(&unit(15)), 15);
        assert!((power(&unit(15)) - 1.0).abs() < 1e-6);
        assert!((power(&unit(3)) - 0.2).abs() < 1e-6);
        let big = quad(Vec3::ZERO, Vec3::X * 2.0, Vec3::Y * 0.5, 15);
        assert!((area(&big) - 1.0).abs() < 1e-6);
        assert_eq!(power(&unit(0)), 0.0);
    }

    #[test]
    fn only_glowing_quads_are_lights_and_the_table_matches_their_power() {
        let levels = [0u8, 15, 1, 0, 7, 15, 3, 12, 0, 9];
        let quads: Vec<Quad> = levels.iter().map(|&l| unit(l)).collect();
        let list = LightList::build(&quads);
        let lights: Vec<u32> = list.entries().iter().map(|e| e.quad).collect();
        assert_eq!(lights, vec![1, 2, 4, 5, 6, 7, 9]);
        let total: f32 = levels.iter().map(|&l| f32::from(l) / 15.0).sum();
        assert!((list.total_power() - total).abs() < 1e-5);
        for (i, p) in implied(&list).iter().enumerate() {
            let q = &quads[list.entries()[i].quad as usize];
            assert!(
                (*p as f32 - list.pmf(q)).abs() < 1e-6,
                "entry {i}: {p} vs {}",
                list.pmf(q)
            );
        }
        assert_eq!(list.pmf(&quads[0]), 0.0);
    }

    #[test]
    fn picking_follows_the_power() {
        let quads = vec![
            unit(15),
            unit(5),
            quad(Vec3::ZERO, Vec3::X * 3.0, Vec3::Z, 5),
        ];
        let list = LightList::build(&quads);
        let mut counts = [0u32; 3];
        let n = 300;
        // A stratified grid of (bucket, coin) numbers: exact up to the grid's resolution.
        for i in 0..n {
            for j in 0..n {
                let q = list.pick((i as f32 + 0.5) / n as f32, (j as f32 + 0.5) / n as f32);
                counts[q as usize] += 1;
            }
        }
        // Powers 1, 1/3, 1 → 3/7, 1/7, 3/7.
        for (c, want) in counts.iter().zip([3.0 / 7.0, 1.0 / 7.0, 3.0 / 7.0]) {
            let got = f64::from(*c) / f64::from(n * n);
            assert!((got - want).abs() < 0.01, "{got} vs {want}");
        }
        // Edge values stay in range.
        list.pick(1.0, 1.0);
        list.pick(0.0, 0.0);
    }

    #[test]
    fn triangles_have_half_the_area_and_samples_stay_inside() {
        let mut t = unit(15);
        t.layer |= crate::accel::TRIANGLE_BIT;
        assert!((area(&t) - 0.5).abs() < 1e-6);
        assert!((power(&t) - 0.5).abs() < 1e-6);
        let n = 64;
        let mut sum = Vec2::ZERO;
        for i in 0..n {
            for j in 0..n {
                let (_, ab) =
                    sample_point(&t, (i as f32 + 0.5) / n as f32, (j as f32 + 0.5) / n as f32);
                assert!(ab.x + ab.y <= 1.0 + 1e-6, "{ab}");
                sum += ab;
            }
        }
        // Uniform over the triangle: centroid (1/3, 1/3).
        let c = sum / (n * n) as f32;
        assert!(
            (c - Vec2::splat(1.0 / 3.0)).abs().max_element() < 0.01,
            "{c}"
        );
    }

    #[test]
    fn empty_lists() {
        let list = LightList::build(&[unit(0), unit(0)]);
        assert!(list.is_empty());
        assert_eq!(list.total_power(), 0.0);
        assert_eq!(list.pmf(&unit(15)), 0.0);
        assert!(LightList::build(&[]).is_empty());
    }

    #[test]
    fn solid_angle_pdf_integrates_to_the_pick_probability() {
        // A 1×1 light 2 blocks above the origin, facing down; integrate the pdf over the
        // directions that reach it (by sampling points on it): Σ pdf · dω = pmf.
        let q = quad(Vec3::new(-0.5, 2.0, -0.5), Vec3::X, Vec3::Z, 15);
        let pmf = 0.25;
        let n = 200;
        let mut integral = 0.0f64;
        for i in 0..n {
            for j in 0..n {
                let (p, _) =
                    sample_point(&q, (i as f32 + 0.5) / n as f32, (j as f32 + 0.5) / n as f32);
                let d = p.length();
                let cos_light = q.normal().normalize().dot(p / d);
                let pdf = solid_angle_pdf(pmf, &q, d, cos_light);
                // dω of the point's area element: dA · cos / d².
                let d_omega = area(&q) / (n * n) as f32 * cos_light.abs() / (d * d);
                integral += f64::from(pdf * d_omega);
            }
        }
        assert!((integral - f64::from(pmf)).abs() < 1e-4, "{integral}");
        // Edge-on or unpicked: no density.
        assert_eq!(solid_angle_pdf(pmf, &q, 2.0, 0.0), 0.0);
        assert_eq!(solid_angle_pdf(0.0, &q, 2.0, 1.0), 0.0);
    }
}
