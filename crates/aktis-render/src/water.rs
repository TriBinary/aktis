//! Water waves (M13 task 1): the CPU mirror of `shaders/waves.wgsl`, which the path tracer
//! and the preview prepend to their shaders ([`WAVES_WGSL`]), and the uniform values both
//! engines pass it ([`Waves`]).
//!
//! The surface stays flat; the waves only tilt its normal. The height field is fractal
//! gradient noise (3 octaves) whose lattice gradients come from an integer hash, so it never
//! repeats; [`aktis_scene::WaveMode::Tiled`] wraps the lattice every
//! [`aktis_scene::WAVE_TILE`] cells instead. Time is the noise's third axis, so the waves
//! change (they don't travel) and follow the timeline ([`crate::FrameClock::time`]).

use aktis_scene::{WAVE_TILE, Water, WaveMode};
use glam::{IVec2, IVec3, Vec2, Vec3, Vec4};

/// WGSL source of the wave functions (`wave_normal`, `wave_slope`, `WaveParams`).
pub const WAVES_WGSL: &str = include_str!("../shaders/waves.wgsl");

/// Noise octaves (`WAVE_OCTAVES` in the shader).
pub const OCTAVES: u32 = 3;
/// Amplitude factor from one octave to the next (`WAVE_GAIN`).
pub const GAIN: f32 = 0.45;
/// Noise units per second along the time axis of the largest wave (`WAVE_SPEED`).
pub const SPEED: f32 = 0.4;
/// Speed factor from one octave to the next (`WAVE_SPEEDUP`, √2: smaller waves change
/// faster, as for deep-water waves).
pub const SPEEDUP: f32 = std::f32::consts::SQRT_2;

/// The wave settings of one frame, as the shaders get them (`WaveParams`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Waves {
    /// Wave height in blocks (0 = still water: the shaders skip the waves).
    pub amplitude: f32,
    /// Noise frequency of the largest wave, per block.
    pub frequency: f32,
    /// Seconds since the start of the animation.
    pub time: f32,
    /// Lattice cells per tile of the largest wave (0 = no tiling).
    pub tile: i32,
    /// Fractional part of the mesh origin's x, z × frequency.
    pub frac: Vec2,
    /// Integer part of the mesh origin's x, z × frequency (wrapping).
    pub cell: IVec2,
}

impl Waves {
    /// The waves of `water` for a mesh at `origin` at `time` seconds.
    pub fn new(water: &Water, origin: IVec3, time: f64) -> Self {
        let frequency = water.frequency();
        let o = [origin.x, origin.z].map(|c| f64::from(c) * f64::from(frequency));
        let floor = o.map(f64::floor);
        Self {
            amplitude: water.wave_amplitude(),
            frequency,
            time: time as f32,
            tile: if water.waves == WaveMode::Tiled {
                WAVE_TILE as i32
            } else {
                0
            },
            frac: Vec2::new((o[0] - floor[0]) as f32, (o[1] - floor[1]) as f32),
            cell: IVec2::new(floor[0] as i64 as i32, floor[1] as i64 as i32),
        }
    }

    /// Still water.
    pub const STILL: Self = Self {
        amplitude: 0.0,
        frequency: 1.0,
        time: 0.0,
        tile: 0,
        frac: Vec2::ZERO,
        cell: IVec2::ZERO,
    };

    /// Whether the surface is flat (amplitude 0).
    pub fn is_still(&self) -> bool {
        self.amplitude <= 0.0
    }

    /// The uniform values: `(amplitude, frequency, time, tile)`, `(frac.x, frac.y, 0, 0)` and
    /// `(cell.x, cell.y, 0, 0)`.
    pub fn uniform(&self) -> ([f32; 4], [f32; 4], [i32; 4]) {
        (
            [self.amplitude, self.frequency, self.time, self.tile as f32],
            [self.frac.x, self.frac.y, 0.0, 0.0],
            [self.cell.x, self.cell.y, 0, 0],
        )
    }

    /// Surface slope `(dh/dx, dh/dz)` at mesh-relative horizontal position `p` (x, z).
    pub fn slope(&self, p: Vec2) -> Vec2 {
        let mut slope = Vec2::ZERO;
        let mut amp = self.amplitude;
        let mut scale = 1.0f32;
        let mut iscale = 1i32;
        let mut rate = SPEED;
        for k in 0..OCTAVES as i32 {
            let fs = self.frac * scale;
            let fi = fs.floor();
            let local = p * (self.frequency * scale) + (fs - fi);
            let li = local.floor();
            let tz = self.time * rate;
            let ti = tz.floor();
            let base = IVec3::new(
                (li.x as i32)
                    .wrapping_add(fi.x as i32)
                    .wrapping_add(self.cell.x.wrapping_mul(iscale))
                    .wrapping_add(k * 1013),
                (li.y as i32)
                    .wrapping_add(fi.y as i32)
                    .wrapping_add(self.cell.y.wrapping_mul(iscale))
                    .wrapping_add(k * 7919),
                (ti as i32).wrapping_add(k * 4099),
            );
            let f = Vec3::new(local.x - li.x, local.y - li.y, tz - ti);
            let n = noise(base, f, self.tile.wrapping_mul(iscale));
            slope += amp * Vec2::new(n.y, n.z) * (self.frequency * scale);
            amp *= GAIN;
            scale *= 2.0;
            iscale = iscale.wrapping_mul(2);
            rate *= SPEEDUP;
        }
        slope
    }

    /// Unit normal of an upward-facing surface at `p` (straight up for still water).
    pub fn normal(&self, p: Vec2) -> Vec3 {
        if self.is_still() {
            return Vec3::Y;
        }
        let s = self.slope(p);
        Vec3::new(-s.x, 1.0, -s.y).normalize()
    }
}

fn hash(x: i32, y: i32, z: i32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ (z as u32).wrapping_mul(0xcb1a_b31f);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    h
}

fn grad(h: u32) -> Vec3 {
    let hh = h & 15;
    let su = if hh & 1 == 0 { 1.0 } else { -1.0 };
    let sv = if hh & 2 == 0 { 1.0 } else { -1.0 };
    let mut g = Vec3::ZERO;
    if hh < 8 {
        g.x = su;
    } else {
        g.y = su;
    }
    if hh < 4 {
        g.y += sv;
    } else if hh == 12 || hh == 14 {
        g.x += sv;
    } else {
        g.z += sv;
    }
    g
}

fn wrap(a: i32, period: i32) -> i32 {
    if period <= 0 { a } else { a.rem_euclid(period) }
}

fn corner(base: IVec3, o: IVec3, period: i32) -> Vec3 {
    let x = wrap(base.x.wrapping_add(o.x), period);
    let y = wrap(base.y.wrapping_add(o.y), period);
    grad(hash(x, y, base.z.wrapping_add(o.z)))
}

/// Gradient noise at lattice cell `base` plus fraction `f`: `x` = value, `yzw` = its
/// derivative. Lattice x and y wrap every `period` cells (0 = never).
pub fn noise(base: IVec3, f: Vec3, period: i32) -> Vec4 {
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let du = 30.0 * f * f * (f * (f - 2.0) + 1.0);
    let c = |x, y, z| corner(base, IVec3::new(x, y, z), period);
    let (ga, gb, gc, gd) = (c(0, 0, 0), c(1, 0, 0), c(0, 1, 0), c(1, 1, 0));
    let (ge, gf, gg, gh) = (c(0, 0, 1), c(1, 0, 1), c(0, 1, 1), c(1, 1, 1));
    let va = ga.dot(f);
    let vb = gb.dot(f - Vec3::X);
    let vc = gc.dot(f - Vec3::Y);
    let vd = gd.dot(f - Vec3::new(1.0, 1.0, 0.0));
    let ve = ge.dot(f - Vec3::Z);
    let vf = gf.dot(f - Vec3::new(1.0, 0.0, 1.0));
    let vg = gg.dot(f - Vec3::new(0.0, 1.0, 1.0));
    let vh = gh.dot(f - Vec3::ONE);
    let k1 = vb - va;
    let k2 = vc - va;
    let k3 = ve - va;
    let k4 = va - vb - vc + vd;
    let k5 = va - vc - ve + vg;
    let k6 = va - vb - ve + vf;
    let k7 = -va + vb + vc - vd + ve - vf - vg + vh;
    let value = va
        + u.x * k1
        + u.y * k2
        + u.z * k3
        + u.x * u.y * k4
        + u.y * u.z * k5
        + u.z * u.x * k6
        + u.x * u.y * u.z * k7;
    let g = ga
        + u.x * (gb - ga)
        + u.y * (gc - ga)
        + u.z * (ge - ga)
        + u.x * u.y * (ga - gb - gc + gd)
        + u.y * u.z * (ga - gc - ge + gg)
        + u.z * u.x * (ga - gb - ge + gf)
        + u.x * u.y * u.z * (-ga + gb + gc - gd + ge - gf - gg + gh)
        + du * Vec3::new(
            k1 + u.y * k4 + u.z * k6 + u.y * u.z * k7,
            k2 + u.z * k5 + u.x * k4 + u.z * u.x * k7,
            k3 + u.x * k6 + u.y * k5 + u.x * u.y * k7,
        );
    Vec4::new(value, g.x, g.y, g.z)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise_at(p: Vec3, period: i32) -> Vec4 {
        let b = p.floor();
        noise(
            IVec3::new(b.x as i32, b.y as i32, b.z as i32),
            p - b,
            period,
        )
    }

    #[test]
    fn noise_derivative_matches_finite_differences() {
        let h = 1e-3;
        for i in 0..200 {
            let p = Vec3::new(
                i as f32 * 0.137 - 9.0,
                i as f32 * 0.291 + 3.0,
                i as f32 * 0.071,
            );
            let n = noise_at(p, 0);
            for axis in 0..3 {
                let mut e = Vec3::ZERO;
                e[axis] = h;
                let fd = (noise_at(p + e, 0).x - noise_at(p - e, 0).x) / (2.0 * h);
                assert!(
                    (fd - n[axis + 1]).abs() < 2e-2,
                    "{p} axis {axis}: {fd} vs {n}"
                );
            }
            assert!(n.x.abs() < 1.5);
        }
        // Zero at lattice points (gradient noise).
        assert_eq!(noise_at(Vec3::new(3.0, -2.0, 5.0), 0).x, 0.0);
    }

    #[test]
    fn noise_is_continuous_across_cells() {
        for i in 0..50 {
            let y = i as f32 * 0.31;
            let a = noise_at(Vec3::new(4.0 - 1e-4, y, 0.5), 0);
            let b = noise_at(Vec3::new(4.0 + 1e-4, y, 0.5), 0);
            assert!((a - b).abs().max_element() < 1e-2, "{a} {b}");
        }
    }

    fn waves(mode: WaveMode, origin: IVec3, time: f64) -> Waves {
        let water = Water {
            waves: mode,
            ..Water::default()
        };
        Waves::new(&water, origin, time)
    }

    #[test]
    fn still_water_is_flat() {
        let w = waves(WaveMode::Still, IVec3::ZERO, 3.0);
        assert!(w.is_still());
        assert_eq!(w.normal(Vec2::new(1.3, 4.5)), Vec3::Y);
        assert_eq!(Waves::STILL.normal(Vec2::ONE), Vec3::Y);
    }

    #[test]
    fn waves_tilt_the_normal_by_a_few_degrees() {
        let w = waves(WaveMode::Noise, IVec3::ZERO, 0.0);
        let mut sum = 0.0;
        let mut max = 0.0f32;
        for i in 0..400 {
            let p = Vec2::new(i as f32 * 0.173, (i * 7 % 41) as f32 * 0.37);
            let n = w.normal(p);
            assert!((n.length() - 1.0).abs() < 1e-5 && n.y > 0.0);
            let tilt = n.y.acos().to_degrees();
            sum += tilt;
            max = max.max(tilt);
        }
        let mean = sum / 400.0;
        assert!(mean > 0.5 && mean < 10.0, "mean tilt {mean}°");
        assert!(max < 30.0, "max tilt {max}°");
    }

    /// Mean |slope difference| between the field and itself shifted by `shift` blocks,
    /// relative to the mean |slope|.
    fn self_difference(w: &Waves, shift: Vec2) -> f32 {
        let (mut diff, mut mag) = (0.0, 0.0);
        for i in 0..64 {
            let p = Vec2::new((i % 8) as f32 * 0.61 + 0.2, (i / 8) as f32 * 0.53 + 0.1);
            let a = w.slope(p);
            diff += (a - w.slope(p + shift)).length();
            mag += a.length();
        }
        diff / mag
    }

    #[test]
    fn noise_waves_do_not_repeat_over_1000_blocks() {
        let w = waves(WaveMode::Noise, IVec3::new(-12_345, 0, 67_890), 0.0);
        for s in 1..=1000 {
            for shift in [Vec2::new(s as f32, 0.0), Vec2::new(0.0, s as f32)] {
                let d = self_difference(&w, shift);
                assert!(d > 0.3, "shift {shift}: {d}");
            }
        }
    }

    #[test]
    fn tiled_waves_repeat_every_tile() {
        let w = waves(WaveMode::Tiled, IVec3::new(100, 0, -300), 1.5);
        let tile = WAVE_TILE as f32 / w.frequency;
        assert!(self_difference(&w, Vec2::new(tile, 0.0)) < 1e-3);
        assert!(self_difference(&w, Vec2::new(0.0, 2.0 * tile)) < 1e-3);
        assert!(self_difference(&w, Vec2::new(tile / 2.0, 0.0)) > 0.3);
    }

    #[test]
    fn the_pattern_stays_put_in_the_world() {
        // The same world point seen from two mesh origins gives the same normal.
        let a = waves(WaveMode::Noise, IVec3::new(1_000_000, 0, -2_000_000), 2.0);
        let b = waves(WaveMode::Noise, IVec3::new(1_000_016, 0, -1_999_968), 2.0);
        for i in 0..20 {
            let p = Vec2::new(20.0 + i as f32 * 0.7, 40.0 - i as f32 * 0.3);
            let na = a.normal(p);
            let nb = b.normal(p - Vec2::new(16.0, 32.0));
            assert!((na - nb).length() < 1e-3, "{na} {nb}");
        }
    }

    #[test]
    fn waves_change_with_time() {
        let a = waves(WaveMode::Noise, IVec3::ZERO, 0.0);
        let b = waves(WaveMode::Noise, IVec3::ZERO, 2.0);
        let p = Vec2::new(3.3, 7.1);
        assert!((a.normal(p) - b.normal(p)).length() > 1e-3);
        // Smoothly: a frame later at 60 fps it has barely moved.
        let c = waves(WaveMode::Noise, IVec3::ZERO, 2.0 + 1.0 / 60.0);
        assert!((b.normal(p) - c.normal(p)).length() < 0.02);
    }
}
