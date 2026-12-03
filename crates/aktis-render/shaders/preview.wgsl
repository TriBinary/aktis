// Aktis rasterized preview.
//
// Vertex layout (16 bytes, see `aktis_render::mesh::Vertex`):
//   location 0  Uint16x4  xyz = (local + 16) * 1024, w = texture layer
//   location 1  Unorm16x2 uv
//   location 2  Uint8x4   rgb = tint (sRGB), a = dir (bits 0-2) | shaded (bit 3) | light (bits 4-7)
// Instance layout (one per section draw):
//   location 3  Float32x3 section offset from the mesh origin, in blocks

struct Frame {
    view_proj: mat4x4<f32>,
    // xyz = direction towards the sun, w = sun intensity.
    sun: vec4<f32>,
    // xyz = eye relative to the mesh origin.
    eye: vec4<f32>,
    // Height fog (aktis_render::fog): x = density (0 = none), y = falloff, z = base height,
    // w = number of fog layers (M12 task 9).
    fog: vec4<f32>,
    // rgb = colour the fog fades to.
    fog_color: vec4<f32>,
    // xyz = unit view direction, w = 1 for an orthographic camera (M11), 0 for perspective.
    forward: vec4<f32>,
    // Fog layers (aktis_render::fog::LayerModel): height, thickness, density.
    fog_layers: array<vec4<f32>, 4>,
}

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var blocks: texture_2d_array<f32>;
@group(0) @binding(2) var blocks_sampler: sampler;

struct VertexIn {
    @location(0) pos_layer: vec4<u32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<u32>,
    @location(3) section: vec3<f32>,
}

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) layer: u32,
    // Linear tint multiplied by the lighting factor.
    @location(2) shade: vec3<f32>,
    // Position relative to the mesh origin (for fog).
    @location(3) world: vec3<f32>,
}

fn direction_normal(dir: u32) -> vec3<f32> {
    switch dir {
        case 0u: { return vec3<f32>(0.0, -1.0, 0.0); }
        case 1u: { return vec3<f32>(0.0, 1.0, 0.0); }
        case 2u: { return vec3<f32>(0.0, 0.0, -1.0); }
        case 3u: { return vec3<f32>(0.0, 0.0, 1.0); }
        case 4u: { return vec3<f32>(-1.0, 0.0, 0.0); }
        default: { return vec3<f32>(1.0, 0.0, 0.0); }
    }
}

// Fixed per-face brightness, like the game's flat shading: top 1.0, bottom 0.5,
// north/south 0.8, west/east 0.6.
fn face_shade(dir: u32) -> f32 {
    switch dir {
        case 0u: { return 0.5; }
        case 1u: { return 1.0; }
        case 2u, 3u: { return 0.8; }
        default: { return 0.6; }
    }
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

@vertex
fn vs_main(in: VertexIn) -> VertexOut {
    let local = vec3<f32>(in.pos_layer.xyz) / 1024.0 - 16.0;
    let world = in.section + local;

    let flags = in.color.w;
    let dir = flags & 7u;
    let shaded = (flags >> 3u) & 1u;
    let emission = f32(flags >> 4u) / 15.0;

    var light = 1.0;
    if shaded == 1u {
        let diffuse = max(dot(direction_normal(dir), frame.sun.xyz), 0.0) * frame.sun.w;
        light = face_shade(dir) * (0.6 + 0.4 * diffuse);
    }
    light = max(light, emission);

    var out: VertexOut;
    out.clip = frame.view_proj * vec4<f32>(world, 1.0);
    out.uv = in.uv;
    out.layer = in.pos_layer.w;
    out.shade = srgb_to_linear(vec3<f32>(in.color.xyz) / 255.0) * light;
    out.world = world;
    return out;
}

// erfc, Abramowitz & Stegun 7.1.26 (mirror of aktis_render::fog::erfc).
fn erfc(x: f32) -> f32 {
    let z = abs(x);
    let t = 1.0 / (1.0 + 0.3275911 * z);
    let poly = t * (0.254829592 + t * (-0.284496736 + t * (1.421413741 + t * (-1.453152027
        + t * 1.061405429))));
    let r = poly * exp(-z * z);
    return select(2.0 - r, r, x >= 0.0);
}

// erf(b) − erf(a) (mirror of aktis_render::fog::erf_diff).
fn erf_diff(a: f32, b: f32) -> f32 {
    if a <= 0.0 && b <= 0.0 {
        return erfc(-b) - erfc(-a);
    }
    return erfc(a) - erfc(b);
}

fn fog_layer_extinction(l: vec4<f32>, y: f32) -> f32 {
    let u = (y - l.x) / l.y;
    return l.z * exp(-min(u * u, 80.0));
}

// Optical depth of fog layer `l` along `t` blocks (mirror of LayerModel::optical_depth).
fn fog_layer_depth(l: vec4<f32>, y0: f32, dy: f32, t: f32) -> f32 {
    let w = l.y;
    if abs(dy * t) < 0.01 * w {
        let mid = fog_layer_extinction(l, y0 + 0.5 * dy * t);
        return t / 6.0 * (fog_layer_extinction(l, y0) + 4.0 * mid
            + fog_layer_extinction(l, y0 + dy * t));
    }
    let u0 = (y0 - l.x) / w;
    let u1 = (y0 + dy * t - l.x) / w;
    return max(l.z * w / dy * 0.8862269 * erf_diff(u0, u1), 0.0);
}

fn fog_on() -> bool {
    return frame.fog.x > 0.0 || frame.fog.w > 0.0;
}

// Optical depth of the fog (height fog and layers) between the ray's start and `world`
// (mirror of aktis_render::fog::FogModel::optical_depth): the eye, or for an orthographic
// camera the point on its plane straight behind `world`.
fn fog_depth(world: vec3<f32>) -> f32 {
    var start = frame.eye.xyz;
    if frame.forward.w > 0.5 {
        start = world - frame.forward.xyz * dot(world - frame.eye.xyz, frame.forward.xyz);
    }
    let v = world - start;
    let t = length(v);
    if !fog_on() || t <= 0.0 {
        return 0.0;
    }
    let dy = v.y / t;
    var d = 0.0;
    for (var i = 0u; i < u32(frame.fog.w); i++) {
        d += fog_layer_depth(frame.fog_layers[i], start.y, dy, t);
    }
    if frame.fog.x <= 0.0 {
        return d;
    }
    let s0 = frame.fog.x * exp(clamp(-frame.fog.y * (start.y - frame.fog.z), -80.0, 80.0));
    let x = frame.fog.y * dy * t;
    if abs(x) < 1e-4 {
        return d + s0 * t * (1.0 - 0.5 * x);
    }
    return d + s0 * (1.0 - exp(clamp(-x, -80.0, 80.0))) / (frame.fog.y * dy);
}

// Fades `c` towards the fog colour by the fog's transmittance (unchanged without fog).
fn apply_fog(c: vec3<f32>, world: vec3<f32>) -> vec3<f32> {
    if !fog_on() {
        return c;
    }
    return mix(frame.fog_color.rgb, c, exp(-fog_depth(world)));
}

fn sample_block(in: VertexOut) -> vec4<f32> {
    return textureSample(blocks, blocks_sampler, in.uv, in.layer);
}

@fragment
fn fs_opaque(in: VertexOut) -> @location(0) vec4<f32> {
    let c = sample_block(in);
    return vec4<f32>(apply_fog(c.rgb * in.shade, in.world), 1.0);
}

@fragment
fn fs_cutout(in: VertexOut) -> @location(0) vec4<f32> {
    let c = sample_block(in);
    if c.a < 0.5 {
        discard;
    }
    return vec4<f32>(apply_fog(c.rgb * in.shade, in.world), 1.0);
}

@fragment
fn fs_translucent(in: VertexOut) -> @location(0) vec4<f32> {
    let c = sample_block(in);
    return vec4<f32>(apply_fog(c.rgb * in.shade, in.world), c.a);
}

// ---- Far terrain (M8 task 6, aktis_render::lod::FarVertex) ----
// Vertex layout (12 bytes):
//   location 0  Uint16x4  x, z = blocks from the tile corner, y = world y + Y_BIAS,
//                         w = direction | 8 on water-surface vertices (drawn 114/1024 lower)
//   location 1  Unorm8x4  rgb = sRGB colour, a = opacity (water)
// Instance layout (one per region tile):
//   location 2  Float32x3 tile corner relative to the mesh origin (y = −origin.y − Y_BIAS)

struct FarIn {
    @location(0) pos: vec4<u32>,
    @location(1) color: vec4<f32>,
    @location(2) tile: vec3<f32>,
}

struct FarOut {
    @builtin(position) clip: vec4<f32>,
    // Linear colour × lighting, alpha = opacity.
    @location(0) color: vec4<f32>,
    @location(1) world: vec3<f32>,
}

@vertex
fn vs_far(in: FarIn) -> FarOut {
    var world = in.tile + vec3<f32>(in.pos.xyz);
    let dir = in.pos.w & 7u;
    if (in.pos.w & 8u) != 0u {
        // Source water's surface is 8/9 of a block high; the detail mesh stores it rounded to
        // 1/1024 block (910/1024), so far water uses the same value and the two surfaces are
        // one plane.
        world.y -= 114.0 / 1024.0;
    }
    let diffuse = max(dot(direction_normal(dir), frame.sun.xyz), 0.0) * frame.sun.w;
    let light = face_shade(dir) * (0.6 + 0.4 * diffuse);
    var out: FarOut;
    out.clip = frame.view_proj * vec4<f32>(world, 1.0);
    out.color = vec4<f32>(srgb_to_linear(in.color.rgb) * light, in.color.a);
    out.world = world;
    return out;
}

@fragment
fn fs_far(in: FarOut) -> @location(0) vec4<f32> {
    return vec4<f32>(apply_fog(in.color.rgb, in.world), in.color.a);
}
