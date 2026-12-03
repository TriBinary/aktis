// Aktis path tracer display pass: shows an HDR image (the accumulation, or a denoised image
// uploaded in the same layout) in the output texture. Per pixel: rgb / a (a = sample count,
// 1 for a denoised image) × 2^exposure → ACES fit → sRGB → rgba8unorm. Same colour pipeline
// as the path view in `trace.wgsl` and `aktis_pt::color` (ADR 0008); keep them in step.

struct Display {
    // xy = image size in pixels; z = 1: transparent background (alpha from the features).
    size: vec4<u32>,
    // x = exposure scale (2^EV).
    params: vec4<f32>,
}

@group(0) @binding(0) var<uniform> display: Display;
@group(0) @binding(1) var<storage, read> image: array<vec4<f32>>;
@group(0) @binding(2) var output: texture_storage_2d<rgba8unorm, write>;
// The path tracer's feature sums (albedo + count, normal + coverage per pixel): the alpha.
@group(0) @binding(3) var<storage, read> features: array<vec4<f32>>;

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let x = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let lo = x * 12.92;
    let hi = 1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, x <= vec3<f32>(0.0031308));
}

// Narkowicz's ACES filmic fit (same as `aktis_pt::color::aces`).
fn aces(x: vec3<f32>) -> vec3<f32> {
    let c = max(x, vec3<f32>(0.0));
    return clamp(c * (2.51 * c + 0.03) / (c * (2.43 * c + 0.59) + 0.14), vec3<f32>(0.0),
        vec3<f32>(1.0));
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= display.size.x || id.y >= display.size.y {
        return;
    }
    let index = id.y * display.size.x + id.x;
    let v = image[index];
    var mean = v.rgb / max(v.a, 1.0);
    var alpha = 1.0;
    if display.size.z != 0u {
        // Premultiplied colour (also when denoised): un-premultiply, keep the raw coverage.
        alpha = features[2u * index + 1u].w / max(features[2u * index].a, 1.0);
        mean = select(vec3<f32>(0.0), mean / alpha, alpha > 0.0);
    }
    let shown = linear_to_srgb(aces(mean * display.params.x));
    textureStore(output, vec2<i32>(id.xy), vec4<f32>(shown, alpha));
}
