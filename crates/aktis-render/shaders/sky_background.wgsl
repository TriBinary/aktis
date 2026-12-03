// Aktis preview sky background (M12): a full-screen triangle behind the world that looks up
// each pixel's view direction in a world equirectangular map of the sky (baked on the CPU
// from aktis_render::sky::SkyModel) and shows it like the path tracer: × 2^exposure → ACES
// fit; the sRGB target encodes it. With the Preetham sky (`eye.w` = 1) the flat clear colour
// instead. The cloud layer (M12 task 8) goes over either as translucent, flat-shaded boxes
// (the world is drawn after, so the clouds are always behind it).

struct Background {
    // Inverse of the camera's view-projection (mesh-relative; only directions are used).
    inv_view_proj: mat4x4<f32>,
    // x = exposure scale (2^EV).
    params: vec4<f32>,
    // xyz = the camera's mesh-relative position, w = 1: show `flat_sky` instead of the map.
    eye: vec4<f32>,
    // rgb = the flat Preetham sky colour (linear, as the clear colour).
    flat_sky: vec4<f32>,
    // xyz = unit direction towards the sun, w = its intensity (the preview's face lighting).
    sun: vec4<f32>,
    // Cloud layer (aktis_render::sky::clouds::CloudLayer): x = mesh-relative y of the boxes'
    // bottoms, y = box height, z = column width, w = 1 when on.
    clouds: vec4<f32>,
    // xy = mesh-relative x, z of texel (0, 0)'s corner, z = reach round the camera, w = alpha.
    cloud_grid: vec4<f32>,
}

@group(0) @binding(0) var<uniform> bg: Background;
@group(0) @binding(1) var sky_map: texture_2d<f32>;
@group(0) @binding(2) var sky_sampler: sampler;
// The cloud map: `R8Unorm`, 1 = cloud, repeating.
@group(0) @binding(3) var cloud_map: texture_2d<f32>;

const BIG: f32 = 1e30;
const CLOUD_STEPS: u32 = 512u;

const PI: f32 = 3.14159265358979;

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) ndc: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VertexOut {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - vec2<f32>(1.0);
    var out: VertexOut;
    // Depth 0: the far end of the reverse-Z range, behind everything.
    out.clip = vec4<f32>(p, 0.0, 1.0);
    out.ndc = p;
    return out;
}

// Narkowicz's ACES filmic fit (same as `aktis_pt::color::aces`).
fn aces(x: vec3<f32>) -> vec3<f32> {
    let c = max(x, vec3<f32>(0.0));
    return clamp(c * (2.51 * c + 0.03) / (c * (2.43 * c + 0.59) + 0.14), vec3<f32>(0.0),
        vec3<f32>(1.0));
}

// Whether column `c` holds a box (mirror of CloudLayer::is_box).
fn cloud_is_box(c: vec2<i32>) -> bool {
    let centre = bg.cloud_grid.xy + (vec2<f32>(c) + vec2<f32>(0.5)) * bg.clouds.z;
    if distance(centre, bg.eye.xz) > bg.cloud_grid.z {
        return false;
    }
    let size = vec2<i32>(textureDimensions(cloud_map));
    let w = ((c % size) + size) % size;
    return textureLoad(cloud_map, vec2<u32>(w), 0).r > 0.5;
}

// The face normal of the first box the ray from the eye along `rd` enters (mirror of
// CloudLayer::first_hit), or 0 for none.
fn cloud_face(rd: vec3<f32>) -> vec3<f32> {
    let ro = bg.eye.xyz;
    let y0 = bg.clouds.x;
    let y1 = y0 + bg.clouds.y;
    let cell = bg.clouds.z;
    var t0 = 0.0;
    var t1 = BIG;
    if abs(rd.y) < 1e-8 {
        if ro.y < y0 || ro.y > y1 {
            return vec3<f32>(0.0);
        }
    } else {
        let ta = (y0 - ro.y) / rd.y;
        let tb = (y1 - ro.y) / rd.y;
        t0 = max(t0, min(ta, tb));
        t1 = min(t1, max(ta, tb));
    }
    let along = length(rd.xz);
    if along > 1e-8 {
        t1 = min(t1, (bg.cloud_grid.z + 2.0 * cell) / along);
    }
    if t0 >= t1 {
        return vec3<f32>(0.0);
    }
    var normal = vec3<f32>(0.0, -sign(rd.y), 0.0);
    let p = ro + rd * t0;
    let local = (p.xz - bg.cloud_grid.xy) / cell;
    var column = vec2<i32>(floor(local));
    let step = vec2<i32>(sign(rd.xz));
    var t_next = vec2<f32>(BIG);
    var delta = vec2<f32>(BIG);
    if step.x != 0 {
        t_next.x = t0 + (f32(column.x + select(0, 1, step.x > 0)) - local.x) * cell / rd.x;
        delta.x = cell / abs(rd.x);
    }
    if step.y != 0 {
        t_next.y = t0 + (f32(column.y + select(0, 1, step.y > 0)) - local.y) * cell / rd.z;
        delta.y = cell / abs(rd.z);
    }
    var inside = t0 <= 0.0 && cloud_is_box(column);
    for (var i = 0u; i < CLOUD_STEPS; i++) {
        let solid = cloud_is_box(column);
        if solid && !inside {
            return normal;
        }
        inside = solid;
        if t_next.x < t_next.y {
            if t_next.x >= t1 {
                break;
            }
            column.x += step.x;
            t_next.x += delta.x;
            normal = vec3<f32>(-f32(step.x), 0.0, 0.0);
        } else {
            if t_next.y >= t1 {
                break;
            }
            column.y += step.y;
            t_next.y += delta.y;
            normal = vec3<f32>(0.0, 0.0, -f32(step.y));
        }
    }
    return vec3<f32>(0.0);
}

// The preview's flat face brightness for a box face (as `face_shade` in preview.wgsl: top 1,
// bottom 0.5, north/south 0.8, west/east 0.6) × (0.6 + 0.4 × sun diffuse).
fn cloud_shade(n: vec3<f32>) -> f32 {
    var face = 0.6;
    if n.y > 0.5 {
        face = 1.0;
    } else if n.y < -0.5 {
        face = 0.5;
    } else if abs(n.z) > 0.5 {
        face = 0.8;
    }
    let diffuse = max(dot(n, bg.sun.xyz), 0.0) * bg.sun.w;
    return face * (0.6 + 0.4 * diffuse);
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    // Two points on the pixel's ray (reverse-Z: 1 = near plane), so orthographic cameras
    // work too.
    let a = bg.inv_view_proj * vec4<f32>(in.ndc, 1.0, 1.0);
    let b = bg.inv_view_proj * vec4<f32>(in.ndc, 0.5, 1.0);
    let dir = normalize(b.xyz / b.w - a.xyz / a.w);
    // aktis_render::sky::equirect_uv.
    let u = 0.5 + atan2(dir.x, -dir.z) / (2.0 * PI);
    let v = acos(clamp(dir.y, -1.0, 1.0)) / PI;
    let l = textureSampleLevel(sky_map, sky_sampler, vec2<f32>(fract(u), v), 0.0).rgb;
    var color = aces(l * bg.params.x);
    if bg.eye.w > 0.5 {
        color = bg.flat_sky.rgb;
    }
    if bg.clouds.w > 0.5 {
        let n = cloud_face(dir);
        if dot(n, n) > 0.0 {
            color = mix(color, vec3<f32>(cloud_shade(n)), bg.cloud_grid.w);
        }
    }
    return vec4<f32>(color, 1.0);
}
