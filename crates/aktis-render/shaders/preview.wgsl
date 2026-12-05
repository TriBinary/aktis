// Aktis rasterized preview. Prepended with `waves.wgsl` (aktis_render::water::WAVES_WGSL).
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
    // Clip space → mesh-relative world (the water plane's rays, M13 task 2).
    inv_view_proj: mat4x4<f32>,
    // Water (M13): x = mesh-relative y of the water plane's surface, y = plane mode (0 off,
    // 1 everywhere, 2 only outside the loaded terrain), z = 1: custom water colour, w unused.
    water: vec4<f32>,
    // rgb = the custom water colour (linear) when water.z = 1, else the plane's colour.
    water_color: vec4<f32>,
    // x = `block/water_still` layer + 1, y = `block/water_flow` layer + 1 (0 = none).
    water_layers: vec4<u32>,
    // The detail area's box (mesh-relative x, z min and max; min > max = none).
    plane_detail: vec4<f32>,
    // Far chunk mask (binding 3): xy = mesh-relative corner of its chunk (0, 0), z = chunks
    // per side (0 = no far terrain).
    plane_far: vec4<f32>,
    // xy = output size in pixels.
    screen: vec4<f32>,
    // Waves (aktis_render::water::Waves): amplitude (0 = still), frequency, time, tile;
    // the mesh origin × frequency as fraction and lattice cell.
    waves: vec4<f32>,
    wave_frac: vec4<f32>,
    wave_cell: vec4<i32>,
    // Clip box (M18 task 3): the kept space, mesh-relative block faces min (xyz) and max
    // (xyz); clip_min.w = 1 when on.
    clip_min: vec4<f32>,
    clip_max: vec4<f32>,
}

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var blocks: texture_2d_array<f32>;
@group(0) @binding(2) var blocks_sampler: sampler;
// One texel per far chunk: 1 where far terrain is loaded (aktis_render::lod::ChunkMask).
@group(0) @binding(3) var far_mask: texture_2d<u32>;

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
    // Linear tint without lighting (water's wave shading).
    @location(4) tint: vec3<f32>,
    // Bits 0-2 face direction, bit 3 shaded, bit 8 water.
    @location(5) @interpolate(flat) info: u32,
}

const INFO_WATER: u32 = 256u;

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

// Whether the clip box hides the surface at mesh-relative `p` facing `n`: the point is
// moved a little into its block (against the face's normal) so faces on the box's sides
// belong to the block behind them.
fn clipped(p: vec3<f32>, n: vec3<f32>) -> bool {
    if frame.clip_min.w < 0.5 {
        return false;
    }
    let q = p - n * (1.0 / 256.0);
    return any(q < frame.clip_min.xyz) || any(q >= frame.clip_max.xyz);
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

    // Water faces (still or flowing texture) take the custom water colour when set.
    let layer = in.pos_layer.w + 1u;
    let water = (frame.water_layers.x != 0u && layer == frame.water_layers.x)
        || (frame.water_layers.y != 0u && layer == frame.water_layers.y);
    var tint = srgb_to_linear(vec3<f32>(in.color.xyz) / 255.0);
    if water && frame.water.z > 0.5 {
        tint = frame.water_color.rgb;
    }

    var out: VertexOut;
    out.clip = frame.view_proj * vec4<f32>(world, 1.0);
    out.uv = in.uv;
    out.layer = in.pos_layer.w;
    out.shade = tint * light;
    out.world = world;
    out.tint = tint;
    out.info = (flags & 15u) | select(0u, INFO_WATER, water);
    return out;
}

fn frame_waves() -> WaveParams {
    return WaveParams(frame.waves.x, frame.waves.y, frame.waves.z, i32(frame.waves.w),
        frame.wave_frac.xy, frame.wave_cell.xy);
}

// Unit vector from `world` towards the camera (along the view for an orthographic camera).
fn to_eye(world: vec3<f32>) -> vec3<f32> {
    if frame.forward.w > 0.5 {
        return -frame.forward.xyz;
    }
    return normalize(frame.eye.xyz - world);
}

// Water lit with the wave normal (M13 task 1): the face shade of a top face with the tilted
// normal, plus a glint where the sun's mirror image lies. `up` = seen from above.
fn wavy_water(base: vec3<f32>, world: vec3<f32>, up: bool) -> vec3<f32> {
    let n = wave_normal(world.xz, frame_waves());
    let diffuse = max(dot(n, frame.sun.xyz), 0.0) * frame.sun.w;
    var c = base * (0.6 + 0.4 * diffuse);
    if up && frame.sun.y > 0.0 {
        let r = reflect(-to_eye(world), n);
        c += vec3<f32>(pow(max(dot(r, frame.sun.xyz), 0.0), 400.0) * 2.0 * frame.sun.w);
    }
    return c;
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
    if clipped(in.world, direction_normal(in.info & 7u)) {
        discard;
    }
    let c = sample_block(in);
    return vec4<f32>(apply_fog(c.rgb * in.shade, in.world), 1.0);
}

@fragment
fn fs_cutout(in: VertexOut) -> @location(0) vec4<f32> {
    if clipped(in.world, direction_normal(in.info & 7u)) {
        discard;
    }
    let c = sample_block(in);
    if c.a < 0.5 {
        discard;
    }
    return vec4<f32>(apply_fog(c.rgb * in.shade, in.world), 1.0);
}

// Translucent faces are drawn without culling, so a water surface shows from below (M13
// task 5; its top face's back, as the game draws the top twice); every other back face
// (water sides and bottoms included) is dropped here.
@fragment
fn fs_translucent(in: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let water = (in.info & INFO_WATER) != 0u;
    let dir = in.info & 7u;
    if !front && !(water && dir == 1u) {
        discard;
    }
    if clipped(in.world, direction_normal(dir)) {
        discard;
    }
    let c = sample_block(in);
    var rgb = c.rgb * in.shade;
    if water && frame.waves.x > 0.0 && dir <= 1u {
        rgb = wavy_water(c.rgb * in.tint, in.world, front);
    }
    return vec4<f32>(apply_fog(rgb, in.world), c.a);
}

// ---- Water plane (M13 task 2): a full-screen pass that intersects each pixel's ray ----

// Linear brightness of the water texture's mean (the far palette's water ÷ its tint), so
// the plane matches far water.
const PLANE_TEXTURE: f32 = 0.45;
// Opacity of the plane (the far water's, WATER_ALPHA / 255).
const PLANE_ALPHA: f32 = 0.745;

struct PlaneOut {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
}

@vertex
fn vs_plane(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

// Whether the plane is hidden at mesh-relative `p` (x, z): in the detail area's box, or in
// a far chunk with terrain (mode 2 only).
fn plane_clipped(p: vec2<f32>) -> bool {
    if frame.water.y < 1.5 {
        return false;
    }
    let d = frame.plane_detail;
    if p.x >= d.x && p.y >= d.y && p.x < d.z && p.y < d.w {
        return true;
    }
    let n = i32(frame.plane_far.z);
    if n == 0 {
        return false;
    }
    let c = vec2<i32>(floor((p - frame.plane_far.xy) / 16.0));
    if any(c < vec2<i32>(0)) || any(c >= vec2<i32>(n)) {
        return false;
    }
    return textureLoad(far_mask, c, 0).r != 0u;
}

@fragment
fn fs_plane(@builtin(position) pos: vec4<f32>) -> PlaneOut {
    let ndc = vec2<f32>(pos.x / frame.screen.x * 2.0 - 1.0, 1.0 - pos.y / frame.screen.y * 2.0);
    // Two points on the pixel's ray (reverse-Z: 1 = near).
    let p0 = frame.inv_view_proj * vec4<f32>(ndc, 1.0, 1.0);
    let p1 = frame.inv_view_proj * vec4<f32>(ndc, 0.5, 1.0);
    let a = p0.xyz / p0.w;
    let d = normalize(p1.xyz / p1.w - a);
    let y = frame.water.x;
    if d.y == 0.0 {
        discard;
    }
    let t = (y - a.y) / d.y;
    if t <= 0.0 {
        discard;
    }
    let p = a + d * t;
    if plane_clipped(p.xz) {
        discard;
    }
    let clip = frame.view_proj * vec4<f32>(p, 1.0);
    let up = a.y > y;
    let base = frame.water_color.rgb * PLANE_TEXTURE;
    var rgb = base * (0.6 + 0.4 * max(frame.sun.y, 0.0) * frame.sun.w);
    if frame.waves.x > 0.0 {
        rgb = wavy_water(base, p, up);
    }
    var out: PlaneOut;
    out.color = vec4<f32>(apply_fog(rgb, p), PLANE_ALPHA);
    out.depth = clamp(clip.z / clip.w, 0.0, 1.0);
    return out;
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
    @location(2) @interpolate(flat) dir: u32,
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
    out.dir = dir;
    return out;
}

@fragment
fn fs_far(in: FarOut) -> @location(0) vec4<f32> {
    if clipped(in.world, direction_normal(in.dir)) {
        discard;
    }
    return vec4<f32>(apply_fog(in.color.rgb, in.world), in.color.a);
}
