// Water waves (M13 task 1): normals from a height field of fractal gradient noise.
// Mirror of `aktis_render::water::Waves` (keep the two in step). Prepended to the path
// tracer's `trace.wgsl` and the preview's `preview.wgsl`; it has no bindings of its own.
//
// Height h(x, z, t) = amplitude · Σ_k GAIN^k · n(2^k · (frequency · (x, z)) + offset_k,
// time · WAVE_SPEED · WAVE_SPEEDUP^k), n = 3D gradient noise (quintic fade) with integer-hashed
// lattice gradients, so it never repeats (tiled: lattice x, z wrapped every tile · 2^k
// cells). Positions are mesh-relative; the mesh origin × frequency is split into an integer
// lattice cell and a fraction on the CPU (f64), so the pattern stays put in the world and
// keeps its precision far from 0, 0.

const WAVE_OCTAVES: u32 = 3u;
const WAVE_GAIN: f32 = 0.45;
const WAVE_SPEED: f32 = 0.4;
const WAVE_SPEEDUP: f32 = 1.41421356;

struct WaveParams {
    // Wave height in blocks (0: still water).
    amplitude: f32,
    // Noise frequency of the largest wave (per block).
    frequency: f32,
    // Seconds since the start of the animation.
    time: f32,
    // Lattice cells per tile of the largest wave (0: no tiling).
    tile: i32,
    // The mesh origin × frequency: fractional and integer parts.
    frac: vec2<f32>,
    cell: vec2<i32>,
}

fn wave_hash(x: i32, y: i32, z: i32) -> u32 {
    var h = (bitcast<u32>(x) * 0x8da6b343u) ^ (bitcast<u32>(y) * 0xd8163841u)
        ^ (bitcast<u32>(z) * 0xcb1ab31fu);
    h = h ^ (h >> 16u);
    h = h * 0x7feb352du;
    h = h ^ (h >> 15u);
    h = h * 0x846ca68bu;
    h = h ^ (h >> 16u);
    return h;
}

// One of the 12 cube-edge gradients (Perlin's improved-noise set, 16 entries).
fn wave_grad(h: u32) -> vec3<f32> {
    let hh = h & 15u;
    let su = select(-1.0, 1.0, (hh & 1u) == 0u);
    let sv = select(-1.0, 1.0, (hh & 2u) == 0u);
    var g = vec3<f32>(0.0);
    if hh < 8u {
        g.x = su;
    } else {
        g.y = su;
    }
    if hh < 4u {
        g.y += sv;
    } else if hh == 12u || hh == 14u {
        g.x += sv;
    } else {
        g.z += sv;
    }
    return g;
}

fn wave_wrap(a: i32, period: i32) -> i32 {
    if period <= 0 {
        return a;
    }
    return ((a % period) + period) % period;
}

fn wave_corner(base: vec3<i32>, o: vec3<i32>, period: i32) -> vec3<f32> {
    let x = wave_wrap(base.x + o.x, period);
    let y = wave_wrap(base.y + o.y, period);
    return wave_grad(wave_hash(x, y, base.z + o.z));
}

// Gradient noise at lattice cell `base` plus fraction `f` (each component in [0, 1)):
// x = value, yzw = derivative (after Quílez's analytic form for value-noise derivatives,
// with gradients at the corners).
fn wave_noise(base: vec3<i32>, f: vec3<f32>, period: i32) -> vec4<f32> {
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let du = 30.0 * f * f * (f * (f - 2.0) + 1.0);
    let ga = wave_corner(base, vec3<i32>(0, 0, 0), period);
    let gb = wave_corner(base, vec3<i32>(1, 0, 0), period);
    let gc = wave_corner(base, vec3<i32>(0, 1, 0), period);
    let gd = wave_corner(base, vec3<i32>(1, 1, 0), period);
    let ge = wave_corner(base, vec3<i32>(0, 0, 1), period);
    let gf = wave_corner(base, vec3<i32>(1, 0, 1), period);
    let gg = wave_corner(base, vec3<i32>(0, 1, 1), period);
    let gh = wave_corner(base, vec3<i32>(1, 1, 1), period);
    let va = dot(ga, f);
    let vb = dot(gb, f - vec3<f32>(1.0, 0.0, 0.0));
    let vc = dot(gc, f - vec3<f32>(0.0, 1.0, 0.0));
    let vd = dot(gd, f - vec3<f32>(1.0, 1.0, 0.0));
    let ve = dot(ge, f - vec3<f32>(0.0, 0.0, 1.0));
    let vf = dot(gf, f - vec3<f32>(1.0, 0.0, 1.0));
    let vg = dot(gg, f - vec3<f32>(0.0, 1.0, 1.0));
    let vh = dot(gh, f - vec3<f32>(1.0, 1.0, 1.0));
    let k1 = vb - va;
    let k2 = vc - va;
    let k3 = ve - va;
    let k4 = va - vb - vc + vd;
    let k5 = va - vc - ve + vg;
    let k6 = va - vb - ve + vf;
    let k7 = -va + vb + vc - vd + ve - vf - vg + vh;
    let value = va + u.x * k1 + u.y * k2 + u.z * k3 + u.x * u.y * k4 + u.y * u.z * k5
        + u.z * u.x * k6 + u.x * u.y * u.z * k7;
    let grad = ga + u.x * (gb - ga) + u.y * (gc - ga) + u.z * (ge - ga)
        + u.x * u.y * (ga - gb - gc + gd) + u.y * u.z * (ga - gc - ge + gg)
        + u.z * u.x * (ga - gb - ge + gf) + u.x * u.y * u.z * (-ga + gb + gc - gd + ge - gf - gg + gh)
        + du * vec3<f32>(
            k1 + u.y * k4 + u.z * k6 + u.y * u.z * k7,
            k2 + u.z * k5 + u.x * k4 + u.z * u.x * k7,
            k3 + u.x * k6 + u.y * k5 + u.x * u.y * k7,
        );
    return vec4<f32>(value, grad);
}

// Surface slope (dh/dx, dh/dz) at mesh-relative horizontal position `p` (x, z).
fn wave_slope(p: vec2<f32>, w: WaveParams) -> vec2<f32> {
    var slope = vec2<f32>(0.0);
    var amp = w.amplitude;
    var scale = 1.0;
    var iscale = 1;
    var rate = WAVE_SPEED;
    for (var k = 0u; k < WAVE_OCTAVES; k++) {
        let fs = w.frac * scale;
        let fi = floor(fs);
        let local = p * (w.frequency * scale) + (fs - fi);
        let li = floor(local);
        let tz = w.time * rate;
        let ti = floor(tz);
        let off = vec2<i32>(i32(k) * 1013, i32(k) * 7919);
        let base = vec3<i32>(
            vec2<i32>(li) + vec2<i32>(fi) + w.cell * iscale + off,
            i32(ti) + i32(k) * 4099,
        );
        let n = wave_noise(base, vec3<f32>(local - li, tz - ti), w.tile * iscale);
        slope += amp * n.yz * (w.frequency * scale);
        amp *= WAVE_GAIN;
        scale *= 2.0;
        iscale *= 2;
        rate *= WAVE_SPEEDUP;
    }
    return slope;
}

// Unit normal of an upward-facing wavy surface at `p` (straight up for still water).
fn wave_normal(p: vec2<f32>, w: WaveParams) -> vec3<f32> {
    if w.amplitude <= 0.0 {
        return vec3<f32>(0.0, 1.0, 0.0);
    }
    let s = wave_slope(p, w);
    return normalize(vec3<f32>(-s.x, 1.0, -s.y));
}
