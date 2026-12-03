//! The game-style cloud layer (M12 task 8): where the boxes are, and the march through them
//! that the path tracer's shader (`cloud_march` in `trace.wgsl`) and the preview's
//! background (`sky_background.wgsl`) mirror. One slab `thickness` high; across it a grid of
//! `cell`-sized columns, each a box where the [`CloudMap`] texel (repeating) is cloud and the
//! column's centre lies within [`CloudLayer::range`] of the camera. A ray walks the columns
//! it crosses inside the slab (2D DDA) and meets a box where it goes from a clear column (or
//! from outside the slab) into a cloudy one.

use aktis_assets::CloudMap;
use aktis_scene::{CLOUD_RANGE, Clouds};
use glam::{IVec3, Vec2, Vec3};

/// Chance that a ray meeting a box stops there (the rest pass through): "translucent".
pub const CLOUD_ALPHA: f32 = 0.8;
/// Albedo of the boxes' white, diffuse surface (path tracer).
pub const CLOUD_ALBEDO: f32 = 0.9;
/// Most columns one ray walks (a ray across the whole layer at the range crosses ~350).
pub const MAX_STEPS: u32 = 512;

/// The layer's placement in mesh-relative coordinates (as the engines trace).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CloudLayer {
    /// Mesh-relative y of the boxes' bottoms.
    pub bottom: f32,
    /// Box height.
    pub thickness: f32,
    /// Column width (blocks per texel).
    pub cell: f32,
    /// Mesh-relative x, z of a corner of texel (0, 0), moved by whole map repeats to lie
    /// within one repeat of the mesh origin (keeps the numbers small).
    pub corner: Vec2,
    /// Map size in texels.
    pub map_size: (u32, u32),
    /// Horizontal reach round the camera ([`CLOUD_RANGE`]).
    pub range: f32,
}

impl CloudLayer {
    /// The layer for `clouds` over a world meshed at `origin`, with a map of `map_size`;
    /// `None` when the clouds are off.
    pub fn new(clouds: &Clouds, map_size: (u32, u32), origin: IVec3) -> Option<Self> {
        if !clouds.enabled {
            return None;
        }
        let cell = clouds.cell_size();
        let repeat = |offset: f32, at: i32, texels: u32| {
            let period = f64::from(cell) * f64::from(texels.max(1));
            (f64::from(offset) - f64::from(at)).rem_euclid(period) as f32
        };
        Some(Self {
            bottom: (f64::from(clouds.height) - f64::from(origin.y)) as f32,
            thickness: clouds.thickness(),
            cell,
            corner: Vec2::new(
                repeat(clouds.offset_x, origin.x, map_size.0),
                repeat(clouds.offset_z, origin.z, map_size.1),
            ),
            map_size,
            range: CLOUD_RANGE,
        })
    }

    /// Whether column `(x, z)` (texel coordinates, unwrapped) holds a box for a camera at
    /// mesh-relative `eye` (x, z).
    pub fn is_box(&self, map: &CloudMap, column: (i64, i64), eye: Vec2) -> bool {
        let centre = self.corner
            + (Vec2::new(column.0 as f32, column.1 as f32) + Vec2::splat(0.5)) * self.cell;
        centre.distance(eye) <= self.range && map.is_cloud(column.0, column.1)
    }

    /// Walks the ray `ro + t·rd` (t up to `t_max`) through the layer and calls `enter(t,
    /// normal)` at every box it goes into (normal: the face it enters, facing the ray), in
    /// order, until `enter` returns true. `eye`: the camera's mesh-relative x, z.
    pub fn march(
        &self,
        map: &CloudMap,
        eye: Vec2,
        ro: Vec3,
        rd: Vec3,
        t_max: f32,
        mut enter: impl FnMut(f32, Vec3) -> bool,
    ) {
        let (y0, y1) = (self.bottom, self.bottom + self.thickness);
        let (mut t0, mut t1) = (0.0f32, t_max);
        if rd.y.abs() < 1e-8 {
            if ro.y < y0 || ro.y > y1 {
                return;
            }
        } else {
            let (ta, tb) = ((y0 - ro.y) / rd.y, (y1 - ro.y) / rd.y);
            t0 = t0.max(ta.min(tb));
            t1 = t1.min(ta.max(tb));
        }
        let flat = Vec2::new(rd.x, rd.z);
        let along = flat.length();
        if along > 1e-8 {
            let start = Vec2::new(ro.x, ro.z).distance(eye);
            t1 = t1.min((self.range + start + 2.0 * self.cell) / along);
        }
        if t0 >= t1 {
            return;
        }
        let from_outside = t0 > 0.0;
        let mut normal = Vec3::new(0.0, -rd.y.signum(), 0.0);
        let p = ro + rd * t0;
        let local = (Vec2::new(p.x, p.z) - self.corner) / self.cell;
        let mut column = (local.x.floor() as i64, local.y.floor() as i64);
        let step = (sign(rd.x), sign(rd.z));
        let next = |l: f32, c: i64, s: i64, d: f32| {
            if s == 0 {
                f32::INFINITY
            } else {
                t0 + ((c + i64::from(s > 0)) as f32 - l) * self.cell / d
            }
        };
        let mut t_next = (
            next(local.x, column.0, step.0, rd.x),
            next(local.y, column.1, step.1, rd.z),
        );
        let delta = (
            if step.0 == 0 {
                f32::INFINITY
            } else {
                self.cell / rd.x.abs()
            },
            if step.1 == 0 {
                f32::INFINITY
            } else {
                self.cell / rd.z.abs()
            },
        );
        let mut t = t0;
        let mut inside = !from_outside && self.is_box(map, column, eye);
        for _ in 0..MAX_STEPS {
            let solid = self.is_box(map, column, eye);
            if solid && !inside && enter(t, normal) {
                return;
            }
            inside = solid;
            if t_next.0 < t_next.1 {
                t = t_next.0;
                if t >= t1 {
                    return;
                }
                column.0 += step.0;
                t_next.0 += delta.0;
                normal = Vec3::new(-step.0 as f32, 0.0, 0.0);
            } else {
                t = t_next.1;
                if t >= t1 {
                    return;
                }
                column.1 += step.1;
                t_next.1 += delta.1;
                normal = Vec3::new(0.0, 0.0, -step.1 as f32);
            }
        }
    }

    /// The first box the ray enters: `(t, normal)`.
    pub fn first_hit(
        &self,
        map: &CloudMap,
        eye: Vec2,
        ro: Vec3,
        rd: Vec3,
        t_max: f32,
    ) -> Option<(f32, Vec3)> {
        let mut hit = None;
        self.march(map, eye, ro, rd, t_max, |t, n| {
            hit = Some((t, n));
            true
        });
        hit
    }

    /// Light that gets through along the ray: `(1 − CLOUD_ALPHA)` per box entered (the
    /// shadow rays' smooth version of the path's random pass-through).
    pub fn transmittance(&self, map: &CloudMap, eye: Vec2, ro: Vec3, rd: Vec3, t_max: f32) -> f32 {
        let mut t = 1.0;
        self.march(map, eye, ro, rd, t_max, |_, _| {
            t *= 1.0 - CLOUD_ALPHA;
            false
        });
        t
    }
}

/// −1, 0 or 1.
fn sign(x: f32) -> i64 {
    if x > 0.0 {
        1
    } else if x < 0.0 {
        -1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 4×4 map with cloud at texels (1, 1) and (2, 1).
    fn map() -> CloudMap {
        let mut cells = vec![0; 16];
        cells[4 + 1] = 255;
        cells[4 + 2] = 255;
        CloudMap {
            size: (4, 4),
            cells,
        }
    }

    fn layer() -> CloudLayer {
        let clouds = Clouds {
            enabled: true,
            height: 100.0,
            ..Clouds::default()
        };
        CloudLayer::new(&clouds, (4, 4), IVec3::new(0, 64, 0)).unwrap()
    }

    #[test]
    fn placement_is_mesh_relative_and_wrapped() {
        let clouds = Clouds {
            enabled: true,
            height: 192.0,
            offset_x: 10.0,
            offset_z: -5.0,
            ..Clouds::default()
        };
        assert!(
            CloudLayer::new(&Clouds::default(), (4, 4), IVec3::ZERO).is_none(),
            "off"
        );
        let l = CloudLayer::new(&clouds, (4, 4), IVec3::new(1000, 64, -2000)).unwrap();
        assert_eq!((l.bottom, l.thickness, l.cell), (128.0, 4.0, 12.0));
        // Period 48: (10 − 1000) mod 48 = 18, (−5 + 2000) mod 48 = 27.
        assert_eq!(l.corner, Vec2::new(18.0, 27.0));
    }

    #[test]
    fn straight_up_meets_the_bottom_face_of_a_cloudy_column() {
        let (l, m) = (layer(), map());
        // Column (1, 1) spans x, z 12–24; the slab y 36–40 (mesh-relative).
        let hit = l.first_hit(&m, Vec2::ZERO, Vec3::new(18.0, 0.0, 18.0), Vec3::Y, 1e9);
        assert_eq!(hit, Some((36.0, Vec3::NEG_Y)));
        assert!(
            l.first_hit(&m, Vec2::ZERO, Vec3::new(6.0, 0.0, 18.0), Vec3::Y, 1e9)
                .is_none()
        );
        assert!(
            l.first_hit(&m, Vec2::ZERO, Vec3::new(18.0, 0.0, 18.0), Vec3::Y, 30.0)
                .is_none(),
            "beyond t_max"
        );
        // Repeats: the same column one map (48 blocks) east.
        assert!(
            l.first_hit(&m, Vec2::ZERO, Vec3::new(66.0, 0.0, 18.0), Vec3::Y, 1e9)
                .is_some()
        );
        // From above, the top face.
        let down = l.first_hit(
            &m,
            Vec2::ZERO,
            Vec3::new(18.0, 50.0, 18.0),
            Vec3::NEG_Y,
            1e9,
        );
        assert_eq!(down, Some((10.0, Vec3::Y)));
    }

    #[test]
    fn sideways_inside_the_slab_meets_the_side_faces() {
        let (l, m) = (layer(), map());
        // Along +x at z = 18, y = 38: clear column 0, then into column 1 at x = 12.
        let ro = Vec3::new(2.0, 38.0, 18.0);
        let mut entries = Vec::new();
        l.march(&m, Vec2::ZERO, ro, Vec3::X, 100.0, |t, n| {
            entries.push((t, n));
            false
        });
        // Columns 1 and 2 are one box run: entered once (x = 12), then again one repeat on
        // (x = 60).
        assert_eq!(entries, vec![(10.0, Vec3::NEG_X), (58.0, Vec3::NEG_X)]);
        let tr = l.transmittance(&m, Vec2::ZERO, ro, Vec3::X, 100.0);
        assert!((tr - 0.2 * 0.2).abs() < 1e-6);
        // Starting inside a box: no entry until the next one.
        let inside = l.first_hit(&m, Vec2::ZERO, Vec3::new(14.0, 38.0, 18.0), Vec3::X, 100.0);
        assert_eq!(inside, Some((46.0, Vec3::NEG_X)));
        // Along −x from the east side of the run: enters through the +x face.
        let (t, n) = l
            .first_hit(
                &m,
                Vec2::ZERO,
                Vec3::new(40.0, 38.0, 18.0),
                Vec3::NEG_X,
                100.0,
            )
            .unwrap();
        assert!((t - 4.0).abs() < 1e-4 && n == Vec3::X, "{t} {n}");
    }

    #[test]
    fn a_slanted_ray_matches_brute_force_and_the_range_ends_the_layer() {
        let (l, m) = (layer(), map());
        // Brute force: step finely along the ray and look for the first point in a box.
        let ro = Vec3::new(-30.0, 0.0, 10.0);
        for k in 0..40 {
            let a = k as f32 * 0.157;
            let rd = Vec3::new(a.cos() * 0.8, 0.5, a.sin() * 0.8).normalize();
            let want = (0..200_000).map(|i| i as f32 * 0.002).find(|&t| {
                let p = ro + rd * t;
                let col = (
                    ((p.x - l.corner.x) / l.cell).floor() as i64,
                    ((p.z - l.corner.y) / l.cell).floor() as i64,
                );
                p.y >= l.bottom && p.y <= l.bottom + l.thickness && l.is_box(&m, col, Vec2::ZERO)
            });
            let got = l.first_hit(&m, Vec2::ZERO, ro, rd, 1e9).map(|h| h.0);
            match (want, got) {
                (None, None) => {}
                (Some(w), Some(g)) => assert!((w - g).abs() < 0.01, "{k}: {w} vs {g}"),
                other => panic!("{k}: {other:?}"),
            }
        }
        // Past the range round the camera there are no boxes.
        let far = Vec2::new(5000.0, 0.0);
        assert!(
            l.first_hit(&m, far, Vec3::new(18.0, 0.0, 18.0), Vec3::Y, 1e9)
                .is_none()
        );
    }
}
