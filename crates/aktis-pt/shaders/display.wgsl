// Aktis path tracer display pass: shows an HDR image (the accumulation, or a denoised image
// in its first layer's layout) in the output texture. Per pixel: rgb / a (a = sample count,
// 1 for a denoised image; with passes and a mix, the light groups weighted and summed, M15)
// × 2^exposure → tonemapper (`tonemap.wgsl`, prepended; M15) → sRGB →
// rgba8unorm. Same colour pipeline as the path view in `trace.wgsl` and
// `aktis_render::tonemap::Look` (ADR 0008); keep them in step.

struct Display {
    // xy = image size in pixels; z = 1: transparent background (alpha from the features);
    // w = tonemapper (aktis_scene::Tonemapper::code).
    size: vec4<u32>,
    // x = exposure scale (2^EV).
    params: vec4<f32>,
    // x = layers per pixel in `image` (1, or the path tracer's pass layers, M15); y = 1: mix
    // the pass layers with `mix` (sun, sky, block light, emission weights in xyz; one layer
    // at 1 to show that pass alone, M21 task 10).
    passes: vec4<u32>,
    mix: array<vec4<f32>, 4>,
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

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= display.size.x || id.y >= display.size.y {
        return;
    }
    let index = id.y * display.size.x + id.x;
    let base = index * display.passes.x;
    let v = image[base];
    var mean = v.rgb / max(v.a, 1.0);
    if display.passes.x > 1u && display.passes.y != 0u {
        mean = (display.mix[0].xyz * image[base + 1u].rgb + display.mix[1].xyz
            * image[base + 2u].rgb + display.mix[2].xyz * image[base + 3u].rgb
            + display.mix[3].xyz * image[base + 4u].rgb) / max(v.a, 1.0);
    }
    var alpha = 1.0;
    if display.size.z != 0u {
        // Premultiplied colour (also when denoised): un-premultiply, keep the raw coverage.
        alpha = features[2u * index + 1u].w / max(features[2u * index].a, 1.0);
        mean = select(vec3<f32>(0.0), mean / alpha, alpha > 0.0);
    }
    let shown = linear_to_srgb(tonemap(mean * display.params.x, display.size.w));
    textureStore(output, vec2<i32>(id.xy), vec4<f32>(shown, alpha));
}
