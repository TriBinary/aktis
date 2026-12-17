// Wide projections in the preview: each pixel looks its projection's direction up in the
// six 90° views drawn round the eye (aktis_render::cube_view). Mirrors
// CameraRig::wide_local_dir and camera::cube_lookup.

struct Remap {
    // x = projection (2 fisheye, 3 stereographic, 4 360°, 5 panoramic slot, 6 VR left,
    // 7 VR right, 8 VR both stacked), y = fov in radians, z = width / height,
    // w = 1 for a transparent background.
    params: vec4<f32>,
    // xy = output size in pixels, z = a face's tan(fov / 2), w = the slot's tan(fov / 2).
    size: vec4<f32>,
}

@group(0) @binding(0) var<uniform> remap: Remap;
@group(0) @binding(1) var faces: texture_2d_array<f32>;
@group(0) @binding(2) var face_sampler: sampler;

const PI: f32 = 3.14159265358979;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

// Latitude-longitude direction (0, 0 straight ahead).
fn sphere(longitude: f32, latitude: f32) -> vec3<f32> {
    let cl = cos(latitude);
    return vec3<f32>(cl * sin(longitude), sin(latitude), cl * cos(longitude));
}

// Camera-space direction through `pixel`, or zero where the image shows nothing.
fn wide_dir(pixel: vec2<f32>) -> vec3<f32> {
    let size = remap.size.xy;
    let kind = remap.params.x;
    let fov = remap.params.y;
    if kind > 5.5 {
        var y = pixel.y;
        var height = size.y;
        if kind > 7.5 {
            height = size.y * 0.5;
            if y >= height {
                y = y - height;
            }
        }
        return sphere((2.0 * pixel.x / size.x - 1.0) * PI, (1.0 - 2.0 * y / height) * 0.5 * PI);
    }
    let ndc = vec2<f32>(2.0 * pixel.x / size.x - 1.0, 1.0 - 2.0 * pixel.y / size.y);
    if kind < 3.5 {
        let p = vec2<f32>(ndc.x * remap.params.z, ndc.y);
        let r = length(p);
        var theta = r * fov * 0.5;
        if kind > 2.5 {
            theta = 2.0 * atan(r * tan(fov * 0.25));
        }
        if theta > PI {
            return vec3<f32>(0.0);
        }
        var side = vec2<f32>(0.0);
        if r > 0.0 {
            side = p / r;
        }
        return vec3<f32>(side * sin(theta), cos(theta));
    }
    if kind < 4.5 {
        return sphere(ndc.x * PI, ndc.y * 0.5 * PI);
    }
    return vec3<f32>(sin(ndc.x * PI), ndc.y * remap.size.w, cos(ndc.x * PI));
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let dir = wide_dir(pos.xy);
    if all(dir == vec3<f32>(0.0)) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0 - remap.params.w);
    }
    // camera::cube_lookup: the face of the largest axis, then its (right, up) / forward.
    let a = abs(dir);
    var face = 0;
    var f = vec3<f32>(0.0, 0.0, 1.0);
    var u = vec3<f32>(0.0, 1.0, 0.0);
    if a.z >= a.x && a.z >= a.y {
        if dir.z <= 0.0 {
            face = 1;
            f = vec3<f32>(0.0, 0.0, -1.0);
        }
    } else if a.x >= a.y {
        face = 2;
        f = vec3<f32>(1.0, 0.0, 0.0);
        if dir.x <= 0.0 {
            face = 3;
            f = vec3<f32>(-1.0, 0.0, 0.0);
        }
    } else {
        face = 4;
        f = vec3<f32>(0.0, 1.0, 0.0);
        u = vec3<f32>(0.0, 0.0, -1.0);
        if dir.y <= 0.0 {
            face = 5;
            f = vec3<f32>(0.0, -1.0, 0.0);
            u = vec3<f32>(0.0, 0.0, 1.0);
        }
    }
    let r = cross(u, f);
    let st = vec2<f32>(dot(dir, r), dot(dir, u)) / (dot(dir, f) * remap.size.z);
    let uv = vec2<f32>(0.5 + 0.5 * st.x, 0.5 - 0.5 * st.y);
    return textureSampleLevel(faces, face_sampler, uv, face, 0.0);
}
