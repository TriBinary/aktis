// Aktis tonemappers (M15 task 2), shared by the path tracer (trace and display passes) and the
// preview's sky background: prepended to those shaders (aktis_render::tonemap::TONEMAP_WGSL).
// `tonemap(x, mode)` maps linear radiance (exposure applied) to linear display values in
// 0…1; the caller encodes sRGB. CPU mirror: aktis_render::tonemap::tonemap. Modes:
// aktis_scene::Tonemapper::code.

const TONEMAP_ACES: u32 = 0u;
const TONEMAP_AGX: u32 = 1u;
const TONEMAP_HABLE: u32 = 2u;
const TONEMAP_REINHARD: u32 = 3u;

// Narkowicz's ACES filmic fit.
fn tonemap_aces(x: vec3<f32>) -> vec3<f32> {
    let c = max(x, vec3<f32>(0.0));
    return clamp(c * (2.51 * c + 0.03) / (c * (2.43 * c + 0.59) + 0.14), vec3<f32>(0.0),
        vec3<f32>(1.0));
}

// AgX (Troy Sobotka) with the sixth-order sigmoid fit published by Benjamin Wrensch: inset
// matrix, log2 encoding over −12.47393…4.026069 EV, sigmoid, outset matrix; the result is
// display-encoded with a 2.2 power, so it is raised to 2.2 to give linear display values.
fn tonemap_agx(x: vec3<f32>) -> vec3<f32> {
    let inset = mat3x3<f32>(
        0.842479062253094, 0.0423282422610123, 0.0423756549057051,
        0.0784335999999992, 0.878468636469772, 0.0784336,
        0.0792237451477643, 0.0791661274605434, 0.879142973793104);
    let outset = mat3x3<f32>(
        1.19687900512017, -0.0528968517574562, -0.0529716355144438,
        -0.0980208811401368, 1.15190312990417, -0.0980434501171241,
        -0.0990297440797205, -0.0989611768448433, 1.15107367264116);
    let min_ev = -12.47393;
    let max_ev = 4.026069;
    var v = inset * max(x, vec3<f32>(0.0));
    v = clamp(log2(max(v, vec3<f32>(1e-10))), vec3<f32>(min_ev), vec3<f32>(max_ev));
    v = (v - min_ev) / (max_ev - min_ev);
    let v2 = v * v;
    let v4 = v2 * v2;
    v = 15.5 * v4 * v2 - 40.14 * v4 * v + 31.96 * v4 - 6.868 * v2 * v + 0.4298 * v2
        + 0.1191 * v - 0.00232;
    v = outset * v;
    return pow(clamp(v, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(2.2));
}

// One side of Hable's filmic curve (A–F as in his 2010 talk).
fn hable_partial(x: vec3<f32>) -> vec3<f32> {
    let a = 0.15;
    let b = 0.50;
    let c = 0.10;
    let d = 0.20;
    let e = 0.02;
    let f = 0.30;
    return (x * (a * x + c * b) + d * e) / (x * (a * x + b) + d * f) - e / f;
}

// Hable's filmic curve: exposure bias 2, white point 11.2.
fn tonemap_hable(x: vec3<f32>) -> vec3<f32> {
    let c = max(x, vec3<f32>(0.0));
    return clamp(hable_partial(c * 2.0) / hable_partial(vec3<f32>(11.2)), vec3<f32>(0.0),
        vec3<f32>(1.0));
}

fn tonemap(x: vec3<f32>, mode: u32) -> vec3<f32> {
    switch mode {
        case 0u: {
            return tonemap_aces(x);
        }
        case 1u: {
            return tonemap_agx(x);
        }
        case 2u: {
            return tonemap_hable(x);
        }
        case 3u: {
            let c = max(x, vec3<f32>(0.0));
            return c / (vec3<f32>(1.0) + c);
        }
        default: {
            return clamp(x, vec3<f32>(0.0), vec3<f32>(1.0));
        }
    }
}
