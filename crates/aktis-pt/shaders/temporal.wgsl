// Aktis temporal denoising (M20 task 5, ADR 0045): blends a denoised frame with the previous
// blended frame, reprojected with the camera's motion. Per pixel: the first-hit point
// (camera ray × depth feature) is projected into the previous camera; the history there is
// kept only when its depth, normal and albedo match, clamped to the current frame's 3 × 3
// neighbourhood, and mixed with the current colour by `params.x`. Elsewhere the current
// colour passes unchanged. The uniform is built by `aktis_pt::temporal`; GPU tests in
// `tests/temporal_gpu.rs`.

struct Temporal {
    // xy = image size; z = 1: there is a history; w = 1: the current camera is
    // orthographic.
    size: vec4<u32>,
    // x = weight of the current frame (α), y = relative depth tolerance, z = least cosine
    // between normals, w = largest albedo difference per channel.
    params: vec4<f32>,
    // Current clip → world (relative to `origin` on the CPU side), reverse Z.
    inv_view_proj: mat4x4<f32>,
    // Current eye.
    eye: vec4<f32>,
    // World → previous clip.
    prev_view_proj: mat4x4<f32>,
    // Previous eye; w = 1: the previous camera was orthographic.
    prev_eye: vec4<f32>,
    // Previous unit forward.
    prev_forward: vec4<f32>,
}

@group(0) @binding(0) var<uniform> t: Temporal;
// Current denoised colour, premultiplied linear RGBA.
@group(0) @binding(1) var<storage, read> current: array<vec4<f32>>;
// Current guide, two entries per pixel: (albedo, depth), (normal, 0).
@group(0) @binding(2) var<storage, read> guide: array<vec4<f32>>;
// The previous blended colour and its guide.
@group(0) @binding(3) var<storage, read> history: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read> history_guide: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read_write> blended: array<vec4<f32>>;

// Depths at or past this are "no hit" (`aktis_pt::passes::NO_DEPTH` is 1e10).
const SKY_DEPTH: f32 = 1e9;

fn unproject(ndc: vec2<f32>, z: f32) -> vec3<f32> {
    let p = t.inv_view_proj * vec4<f32>(ndc, z, 1.0);
    return p.xyz / p.w;
}

fn history_at(p: vec2<i32>) -> vec4<f32> {
    let size = vec2<i32>(t.size.xy);
    let q = clamp(p, vec2<i32>(0), size - vec2<i32>(1));
    return history[u32(q.y) * t.size.x + u32(q.x)];
}

// Whether the history pixel `q` shows the same surface: depth near `expected`, normal and
// albedo close to the current ones.
fn same_surface(q: u32, expected: f32, sky: bool, albedo: vec3<f32>, normal: vec3<f32>) -> bool {
    let h0 = history_guide[2u * q];
    let h1 = history_guide[2u * q + 1u];
    let h_sky = h0.w >= SKY_DEPTH;
    if sky || h_sky {
        return sky && h_sky;
    }
    if abs(h0.w - expected) > t.params.y * expected + 0.05 {
        return false;
    }
    let ln = length(normal);
    let lh = length(h1.xyz);
    if (ln > 0.1) != (lh > 0.1) {
        return false;
    }
    if ln > 0.1 && dot(normal / ln, h1.xyz / lh) < t.params.z {
        return false;
    }
    return all(abs(albedo - h0.xyz) <= vec3<f32>(t.params.w));
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let w = t.size.x;
    let h = t.size.y;
    if id.x >= w || id.y >= h {
        return;
    }
    let i = id.y * w + id.x;
    let cur = current[i];
    if t.size.z == 0u {
        blended[i] = cur;
        return;
    }
    let g0 = guide[2u * i];
    let g1 = guide[2u * i + 1u];

    // The first-hit point of this pixel's (pinhole, centre) ray.
    let ndc = vec2<f32>(
        2.0 * (f32(id.x) + 0.5) / f32(w) - 1.0,
        1.0 - 2.0 * (f32(id.y) + 0.5) / f32(h),
    );
    let near = unproject(ndc, 1.0);
    let dir = normalize(unproject(ndc, 0.5) - near);
    let ortho = t.size.w != 0u;
    let origin = select(t.eye.xyz, near, ortho);
    let sky = g0.w >= SKY_DEPTH;
    let prev_ortho = t.prev_eye.w != 0.0;

    // Where it was in the previous frame.
    var clip: vec4<f32>;
    var expected = 0.0;
    if sky {
        if ortho || prev_ortho {
            // Parallel rays: the sky behind a pixel doesn't move with the camera.
            clip = vec4<f32>(ndc, 0.0, 1.0);
        } else {
            // A point at infinity: only the turn counts.
            clip = t.prev_view_proj * vec4<f32>(dir, 0.0);
        }
    } else {
        let p = origin + dir * g0.w;
        clip = t.prev_view_proj * vec4<f32>(p, 1.0);
        if prev_ortho {
            expected = dot(p - t.prev_eye.xyz, t.prev_forward.xyz);
        } else {
            expected = distance(p, t.prev_eye.xyz);
        }
    }
    if clip.w <= 1e-6 || (!sky && expected <= 0.0) {
        blended[i] = cur;
        return;
    }
    let prev_ndc = clip.xy / clip.w;
    let prev_px = vec2<f32>(
        (prev_ndc.x + 1.0) * 0.5 * f32(w),
        (1.0 - prev_ndc.y) * 0.5 * f32(h),
    );
    let nearest = floor(prev_px);
    if any(nearest < vec2<f32>(0.0)) || nearest.x >= f32(w) || nearest.y >= f32(h) {
        blended[i] = cur;
        return;
    }
    let q = u32(nearest.y) * w + u32(nearest.x);
    if !same_surface(q, expected, sky, g0.xyz, g1.xyz) {
        blended[i] = cur;
        return;
    }

    // Bilinear history, clamped to the current 3 × 3 neighbourhood.
    let s = prev_px - vec2<f32>(0.5);
    let b = vec2<i32>(floor(s));
    let f = s - floor(s);
    let hist = mix(
        mix(history_at(b), history_at(b + vec2<i32>(1, 0)), f.x),
        mix(history_at(b + vec2<i32>(0, 1)), history_at(b + vec2<i32>(1, 1)), f.x),
        f.y,
    );
    var lo = cur;
    var hi = cur;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let p = clamp(
                vec2<i32>(id.xy) + vec2<i32>(dx, dy),
                vec2<i32>(0),
                vec2<i32>(i32(w) - 1, i32(h) - 1),
            );
            let c = current[u32(p.y) * w + u32(p.x)];
            lo = min(lo, c);
            hi = max(hi, c);
        }
    }
    blended[i] = mix(clamp(hist, lo, hi), cur, t.params.x);
}
