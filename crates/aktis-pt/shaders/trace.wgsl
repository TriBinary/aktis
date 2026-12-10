// Aktis path tracer: ray traversal through the quad grid (a port of
// `aktis_pt::accel::QuadGrid::trace`; keep the two in step), the path-traced view, the
// debug views and the denoiser features. Colour pipeline (ADR 0008, mirrored by
// `aktis_pt::color`): linear radiance accumulated in f32 → × 2^exposure → the scene's
// tonemapper (`tonemap.wgsl`, prepended; M15) → sRGB → rgba8unorm output.
//
// Buffers (see `docs/subsystems/path-tracer.md`):
//   quads       56-byte parallelograms (or triangles, TRIANGLE_BIT), preview draw order
//   bricks      one u32 per 8³ brick: offset into brick_data, or EMPTY_BRICK
//   brick_data  per filled brick: 16 mask words, start offsets of occupied cells, end offset
//   lists       quad indices per cell
//   far         far terrain (aktis_pt::far::FarField, M8 task 7): group and chunk max tops,
//               chunk entries, columns; walked by trace_far after the quad grid

struct Frame {
    // xyz = eye relative to the mesh origin, w = tan(fov_y / 2).
    eye: vec4<f32>,
    // xyz = unit forward, w = aspect (width / height).
    forward: vec4<f32>,
    // xyz = unit right, w = horizontal lens shift (image heights, M11).
    right: vec4<f32>,
    // xyz = unit up, w = vertical lens shift (image heights).
    up: vec4<f32>,
    // xyz = mesh-origin position of grid cell (0, 0, 0).
    grid_min: vec4<f32>,
    // xyz = grid size in bricks, w = quad count (0 = no world).
    dims: vec4<u32>,
    // xy = image size in pixels, z = sample index, w = view mode.
    size: vec4<u32>,
    // xyz = direction towards the sun, w = sun intensity.
    sun: vec4<f32>,
    // rgb = the preview's sky colour (albedo view only).
    sky: vec4<f32>,
    // x = exposure scale (2^EV), y = total power of the light blocks (aktis_pt::lights).
    params: vec4<f32>,
    // x = max bounces, y = first bounce with Russian roulette, z = 1 if LabPBR maps are bound,
    // w = 1 if the path view uses them (maps bound and the PBR setting on).
    config: vec4<u32>,
    // rgb = sun irradiance after the atmosphere (0 below the horizon), w = cos(sun radius).
    sun_light: vec4<f32>,
    // rgb = sun disk radiance (0 for a point sun).
    sun_disk: vec4<f32>,
    // Preetham sky (see aktis_pt::sky::SkyModel): Perez A–E and zenith, each as (Y, x, y).
    perez_a: vec4<f32>,
    perez_b: vec4<f32>,
    perez_c: vec4<f32>,
    perez_d: vec4<f32>,
    perez_e: vec4<f32>,
    zenith: vec4<f32>,
    // x = number of light blocks to sample (0: no light sampling, glowing quads are only
    // hit), y = water texture layer + 1 (0: no water), z = animation frame index (0 for a
    // still: the random seed of a still image never changes), w = light mode (M14 task 5:
    // 1 one, 2 one block, 3 all).
    lights: vec4<u32>,
    // Height fog (aktis_render::fog::FogModel): x = extinction per block at the base height
    // (0 = no fog), y = height falloff per block, z = base height (mesh-relative), w = HG g.
    fog: vec4<f32>,
    // rgb = fog scattering colour (albedo), w = number of fog layers (M12 task 9, 0–4).
    fog_color: vec4<f32>,
    // Far terrain (aktis_pt::far::FarField): x, z = mesh-relative corner of its chunk grid,
    // y = offset from a stored height to a mesh-relative y, w = highest top (mesh-relative).
    far_min: vec4<f32>,
    // xy = chunk grid size, zw = group grid size (x = 0: no far terrain).
    far_dims: vec4<u32>,
    // x = chunk table offset, y = column offset (u32s), z = water texel (sRGB rgba8),
    // w = unused (each column carries its biome's water tint, M10).
    far_misc: vec4<u32>,
    // Thin lens (M11): x = lens radius in blocks (0 = pinhole), y = focus distance along
    // forward (blocks), z = 1 to sample the lens mask (binding 15), 0 for a round lens,
    // w = eye separation in blocks (VR projections, which have no lens).
    lens: vec4<f32>,
    // Projection (M11, aktis_scene::Projection): x = 0 perspective, 1 orthographic,
    // 2 fisheye, 3 stereographic, 4 equirectangular, 5 panoramic slot, 6 ODS left eye,
    // 7 ODS right eye, 8 ODS both eyes stacked (left on top); y = orthographic view
    // height in blocks; z = angle per pixel near the centre (CameraRig::pixel_angle, for mip
    // levels); w = fov_y in radians (wide projections).
    projection: vec4<f32>,
    // Motion blur (M11): x = camera snapshots across the shutter (0 = none, else 2..8).
    motion: vec4<u32>,
    // Sky (M12): x = model (0 Preetham from perez/zenith, 1 Nishita from the sky texture,
    // 2 an equirectangular sky map in the sky texture: solid, gradient, image); y = 1:
    // transparent background (camera rays that reach the sky add nothing and get alpha 0);
    // z = 1: importance-sample the image sky from `sky_cdf` (M12 task 2).
    sky_mode: vec4<u32>,
    // x = sky light intensity (sky.intensity); what the camera sees directly (bounce 0, also
    // through glass and water) as a multiple of the lighting: y = sky (sky.seen_intensity),
    // z = sun disk (sun.seen_intensity, 0 with the disc hidden) (M12 task 6).
    sky_scale: vec4<f32>,
    // World → sky map frame, as three rows (image skies; identity otherwise) (M12 task 2).
    sky_rot: array<vec4<f32>, 3>,
    // Directional light (M12 task 10): xyz = unit direction towards it (the sun, or the moon
    // opposite it once the sun is at or below the horizon), w = 1 when it is the moon.
    // `sun_light` and `sun_disk` hold its irradiance and uniform disk radiance.
    light: vec4<f32>,
    // The moon seen directly: rgb = radiance of a white texel of its texture (binding 19),
    // w = tan of its angular radius (the sprite's half width).
    moon: vec4<f32>,
    // Night sky: rgb = glow added to the Preetham and Nishita skies (before the sky
    // intensity), w = star brightness as seen (0: none).
    night: vec4<f32>,
    // Cloud layer (M12 task 8, aktis_render::sky::clouds::CloudLayer): x = mesh-relative y of
    // the boxes' bottoms, y = box height, z = column width, w = 1 when on.
    clouds: vec4<f32>,
    // xy = mesh-relative x, z of texel (0, 0)'s corner, z = reach round the camera, w = the
    // chance a ray stops at a box (CLOUD_ALPHA).
    cloud_grid: vec4<f32>,
    // Fog layers (M12 task 9, aktis_render::fog::LayerModel): x = mesh-relative height of the
    // middle, y = thickness, z = density; the first `fog_color.w` are used.
    fog_layers: array<vec4<f32>, 4>,
    // Water (M13): x = absorption distance in blocks (water.clarity), y = scattering per block
    // inside water (water.murk, 0 = clear), z = mesh-relative y of the water plane's surface,
    // w unused.
    water: vec4<f32>,
    // rgb = the custom water colour (linear) when water_misc.w = 1, else the water plane's
    // colour (plains).
    water_color: vec4<f32>,
    // x = `block/water_flow` texture layer + 1 (0 = none), y = the water plane's texel (sRGB
    // rgba8, albedo view), z = water plane: 0 off, 1 everywhere, 2 only outside the loaded
    // terrain, w = 1: custom water colour.
    water_misc: vec4<u32>,
    // Waves (aktis_render::water::Waves, M13 task 1): amplitude (0 = still), frequency,
    // time, tile cells; the mesh origin × frequency as fraction (xy) and lattice cell (xy).
    waves: vec4<f32>,
    wave_frac: vec4<f32>,
    wave_cell: vec4<i32>,
    // Light set (M14, aktis_pt::lights::LightSet::records): record offsets of the light
    // quads (x), the grid cells (y) and the cell entries (z); w = light quad count.
    light_layout: vec4<u32>,
    // Light grid (M14 task 4): xyz = mesh-relative corner of cell (0, 0, 0), w = cell size in
    // blocks (0 = no grid: the global list only).
    light_grid: vec4<f32>,
    // xyz = light grid size in cells.
    light_dims: vec4<u32>,
    // x = sun mode (M14 task 6: 0 fast, 1 importance, 2 high quality), y = 1 when some
    // material override is refractive, z = 1 when some quad has a material override, w =
    // tonemapper (M15, aktis_scene::Tonemapper::code).
    config2: vec4<u32>,
    // x = block light strength (M14 task 5), y = transmissivity cap (M14 task 2), z =
    // adaptive sampling's noise threshold (M15 task 7; 0 = off, else the last accumulation
    // layer sums the squared luminance).
    config3: vec4<f32>,
    // Snapshot i: eye (mesh-relative), forward, right, up at 4i..4i+3 (xyz).
    shutter: array<vec4<f32>, 32>,
    // Render passes (M15 tasks 3–4): x = accumulation layers per pixel (1, or PASS_LAYERS
    // with passes: beauty, sun + depth sum, sky + hit count, block light, emission); y = 1:
    // weigh the pass layers by `mix` (sun, sky, block light, emission weights in xyz; one
    // layer at 1 shows that pass alone, M21 task 10); z = seed
    // offset added to the sample index (M15 task 6); w = 1: record the depth feature
    // (`depth_feature`, M20 task 5).
    passes: vec4<u32>,
    mix: array<vec4<f32>, 4>,
    // Tiled rendering (M15 task 9): xy = the tile's top-left pixel in the whole image, zw =
    // the whole image's size. `size.xy` is the tile's (the output texture and the
    // accumulation); the camera and the pixels' seeds use the whole image, so a tile traces
    // the untiled render's samples. Untiled: (0, 0, size.xy).
    tile: vec4<u32>,
    // Clip box (M18 task 3, aktis_render::preview::clip_uniform): the kept space's
    // mesh-relative min (xyz; w = 1 when on) and max block faces.
    clip_min: vec4<f32>,
    clip_max: vec4<f32>,
    // Far grid (M22 task 6, LightSet::far_grid): mesh-relative x, z of cell (0, 0), size in
    // cells (z, w).
    far_light_grid: vec4<i32>,
    // x = first far grid cell record (0 = no far grid), y = first far light block.
    far_light_misc: vec4<u32>,
}

// The whole image's size in pixels (the camera's image; see `Frame::tile`).
fn image_size() -> vec2<f32> {
    return vec2<f32>(frame.tile.zw);
}

// The camera that makes this sample's ray (see `set_camera`); ray generation reads these,
// not the frame's eye and basis, so motion blur can move it per sample.
var<private> cam_eye: vec3<f32>;
var<private> cam_forward: vec3<f32>;
var<private> cam_right: vec3<f32>;
var<private> cam_up: vec3<f32>;

// The frame's camera, or with motion blur the camera at a random time while the shutter is
// open: linear between the two nearest snapshots, the basis made orthonormal again. Draws a
// random number only with motion blur, so other images stay exactly as before.
fn set_camera(blur: bool) {
    cam_eye = frame.eye.xyz;
    cam_forward = frame.forward.xyz;
    cam_right = frame.right.xyz;
    cam_up = frame.up.xyz;
    let n = frame.motion.x;
    if !blur || n < 2u {
        return;
    }
    let x = rand() * f32(n - 1u);
    let i = min(u32(x), n - 2u);
    let f = x - f32(i);
    let a = 4u * i;
    let b = a + 4u;
    cam_eye = mix(frame.shutter[a].xyz, frame.shutter[b].xyz, f);
    let fwd = normalize(mix(frame.shutter[a + 1u].xyz, frame.shutter[b + 1u].xyz, f));
    let r = mix(frame.shutter[a + 2u].xyz, frame.shutter[b + 2u].xyz, f);
    cam_forward = fwd;
    cam_right = normalize(r - fwd * dot(r, fwd));
    cam_up = cross(cam_right, fwd);
}

struct Quad {
    ox: f32, oy: f32, oz: f32,
    ax: f32, ay: f32, az: f32,
    bx: f32, by: f32, bz: f32,
    uv_origin: u32,
    uv_a: u32,
    uv_b: u32,
    // bits 0-15 texture layer, bits 16-17 pass
    layer: u32,
    // tint rgb (sRGB bytes), top byte: direction (bits 0-2) | shaded (bit 3) | light (bits 4-7)
    color: u32,
}

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<storage, read> quads: array<Quad>;
@group(0) @binding(2) var<storage, read> bricks: array<u32>;
@group(0) @binding(3) var<storage, read> brick_data: array<u32>;
@group(0) @binding(4) var<storage, read> lists: array<u32>;
@group(0) @binding(5) var blocks: texture_2d_array<f32>;
@group(0) @binding(6) var blocks_sampler: sampler;
@group(0) @binding(7) var output: texture_storage_2d<rgba8unorm, write>;
// Per pixel: rgb = sum of sample radiance, a = sample count.
@group(0) @binding(8) var<storage, read_write> accum: array<vec4<f32>>;

// The rows this dispatch traces (a pass is split into bands, one submission each).
struct Band {
    first_row: u32,
    end_row: u32,
}
@group(0) @binding(9) var<uniform> band: Band;
// LabPBR maps (linear), same layers as `blocks`; 1×1 defaults when `frame.config.z == 0`.
@group(0) @binding(10) var normal_maps: texture_2d_array<f32>;
@group(0) @binding(11) var specular_maps: texture_2d_array<f32>;
// Denoiser features, two entries per pixel (2i, 2i + 1): rgb = sum of first-hit albedo,
// a = sample count; xyz = sum of first-hit shading normals (world space), w unused.
@group(0) @binding(12) var<storage, read_write> features: array<vec4<f32>>;
// The light set (aktis_pt::lights::LightSet::records, M14): per light block two records
// (first quad record, count, power, global prob) and (centre xyz, global alias), then the
// light quads (quad, share, cumulative share, 0), the grid cells (first entry, count,
// weight, 0) and the cells' alias entries (block, prob, alias, 0); floats as bits.
@group(0) @binding(13) var<storage, read> lights: array<vec4<u32>>;

@group(0) @binding(14) var<storage, read> far: array<u32>;
// The first-hit depth feature (M20 task 5, temporal denoising), one entry per pixel when
// `frame.passes.w == 1` (else a single unused entry): x = sum of the first scattering
// point's distance from the camera ray's origin over the samples that hit something, y =
// those samples' count.
@group(0) @binding(25) var<storage, read_write> depth_feature: array<vec2<f32>>;
// Lens mask CDF (aktis_pt::lens): LENS_MASK columns × LENS_MASK + 1 rows of f32; rows
// 0..LENS_MASK are each row's conditional CDF, the last row the row marginal. 1×1 when
// the lens is round.
@group(0) @binding(15) var lens_cdf: texture_2d<f32>;
// Sky texture (M12): the Nishita table (aktis_render::sky::nishita, elevation × azimuth from
// the sun) or a world equirectangular sky map (aktis_render::sky::EnvMap); a 1×1 stand-in
// for Preetham. The sampler repeats across and clamps top and bottom.
@group(0) @binding(16) var sky_map: texture_2d<f32>;
@group(0) @binding(17) var sky_sampler: sampler;
// Image sky importance sampling (M12 task 2): `R32Float`, w × (h + 1): rows 0..h-1 hold each
// row's cumulative distribution (the last texel 1), row h the distribution over rows
// (`aktis_render::sky::EnvCdf`). 1×1 when unused.
@group(0) @binding(18) var sky_cdf: texture_2d<f32>;
// The moon's texture for this phase (M12 task 10), `Rgba8UnormSrgb`, read with `textureLoad`
// (pixel art, nearest texel); black or transparent around the moon.
@group(0) @binding(19) var moon_tex: texture_2d<f32>;
// The cloud map (M12 task 8): `R8Unorm`, 1 = cloud, repeating; 1×1 clear without one.
@group(0) @binding(20) var cloud_map: texture_2d<f32>;
// Per quad (M14, QUAD_INFO_WIDTH texels per row, quad i at (i % width, i / width)):
// x = material table entry (bits 0-7) | (light block + 1) << 8 (0: not a light), y = the
// quad's share of its block's light power (f32 bits).
@group(0) @binding(21) var quad_info_tex: texture_2d<u32>;
// The material table (aktis_pt::materials::GpuMaterial, entry 0 = none): entry i at
// m[2i] = (emission, smoothness, metalness, ior), m[2i + 1] = (refractive, subsurface, 0,
// 0); −1 = not set.
struct Materials {
    m: array<vec4<f32>, 512>,
}
@group(0) @binding(22) var<uniform> materials: Materials;
// The prop layer (M17 task 4, aktis_pt::props): count.x boxes, box i at boxes[2i] = (lo,
// first quad as u32 bits), boxes[2i + 1] = (hi, end quad as u32 bits); the props' quads,
// traced beside the grid (hits carry their quad as far hits do: quad = FAR_QUAD, fq).
struct PropTable {
    count: vec4<u32>,
    boxes: array<vec4<f32>, 128>,
}
@group(0) @binding(23) var<uniform> prop_table: PropTable;
@group(0) @binding(24) var<storage, read> prop_quads: array<Quad>;

const BRICK: i32 = 8;
const EMPTY_BRICK: u32 = 0xffffffffu;
const MASK_WORDS: u32 = 16u;
const EDGE_SLACK: f32 = 1e-5;
// Stand-in for infinity (WGSL has no portable infinity).
const BIG: f32 = 1e30;

const VIEW_ALBEDO: u32 = 0u;
const VIEW_PATH: u32 = 1u;
const VIEW_NORMAL_MAP: u32 = 2u;
const VIEW_SPECULAR_MAP: u32 = 3u;
const VIEW_ALBEDO_AOV: u32 = 4u;
const VIEW_NORMAL_AOV: u32 = 5u;
// aktis_assets::DEFAULT_NORMAL / DEFAULT_SPECULAR as unorm values.
const DEFAULT_NORMAL: vec4<f32> = vec4<f32>(128.0 / 255.0, 128.0 / 255.0, 1.0, 1.0);
const DEFAULT_SPECULAR: vec4<f32> = vec4<f32>(0.0, 0.0, 0.0, 1.0);
const PI: f32 = 3.14159265358979;

const PASS_OPAQUE: u32 = 0u;
const PASS_CUTOUT: u32 = 1u;
const PASS_TRANSLUCENT: u32 = 2u;
// aktis_pt::accel::TRIANGLE_BIT: the quad is the triangle alpha + beta <= 1 of its
// parallelogram.
const TRIANGLE_BIT: u32 = 0x40000u;
// Far-terrain quads (made up by trace_far, never in the buffer): no texture, their texel
// colour (sRGB rgba8) in uv_origin; FAR_WATER_BIT marks a far water surface.
const FLAT_BIT: u32 = 0x80000u;
const FAR_WATER_BIT: u32 = 0x100000u;
// Hit.quad of a far hit (the quad is Hit.fq).
const FAR_QUAD: u32 = 0xffffffffu;
const FAR_BIAS: f32 = 2048.0;
const FAR_GROUP: i32 = 8;
const FAR_WALL_BOTTOM: f32 = -64.0;
const FAR_WATER_DROP: f32 = 114.0 / 1024.0;
const FAR_HEIGHT_EPS: f32 = 1e-3;
// Texels per row of the per-quad info texture (aktis_pt's QUAD_INFO_WIDTH).
const QUAD_INFO_WIDTH: u32 = 4096u;
// Index of refraction of refractive overrides that set none (GLASS_IOR).
const GLASS_IOR: f32 = 1.52;

struct Hit {
    found: bool,
    quad: u32,
    t: f32,
    ab: vec2<f32>,
    uv: vec2<f32>,
    front: bool,
    // Mip level the hit was sampled at.
    lod: f32,
    // The face of a far hit (quad == FAR_QUAD).
    fq: Quad,
}

fn no_quad() -> Quad {
    return Quad(0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0u, 0u, 0u, 0u, 0u);
}

fn no_hit() -> Hit {
    return Hit(false, 0u, BIG, vec2<f32>(0.0), vec2<f32>(0.0), true, 0.0, no_quad());
}

// The quad a hit is on: from the buffer, or the far face it carries.
fn hit_quad(h: Hit) -> Quad {
    if h.quad == FAR_QUAD {
        return h.fq;
    }
    return quads[h.quad];
}

fn tie_epsilon(t: f32) -> f32 {
    return max(t * 2e-6, 1e-4);
}

fn quad_origin(q: Quad) -> vec3<f32> { return vec3<f32>(q.ox, q.oy, q.oz); }
fn quad_a(q: Quad) -> vec3<f32> { return vec3<f32>(q.ax, q.ay, q.az); }
fn quad_b(q: Quad) -> vec3<f32> { return vec3<f32>(q.bx, q.by, q.bz); }

fn quad_uv(q: Quad, ab: vec2<f32>) -> vec2<f32> {
    return unpack2x16unorm(q.uv_origin) + unpack2x16snorm(q.uv_a) * ab.x
        + unpack2x16snorm(q.uv_b) * ab.y;
}

// Mip level for a primary-ray hit: the pixel footprint at distance t (stretched by the
// viewing angle) in texels, like the preview's derivative-based level.
fn hit_lod(q: Quad, t: f32, dir: vec3<f32>) -> f32 {
    let a = quad_a(q);
    let b = quad_b(q);
    let n = normalize(cross(a, b));
    let cos_theta = max(abs(dot(n, dir)), 0.05);
    var footprint = t * 2.0 * frame.eye.w / f32(frame.tile.w) / cos_theta;
    if frame.projection.x == 1.0 {
        // Parallel rays: a pixel covers the same width at every distance.
        footprint = frame.projection.y / f32(frame.tile.w) / cos_theta;
    } else if frame.projection.x > 1.5 {
        footprint = t * frame.projection.z / cos_theta;
    }
    let uv_per_block = max(
        length(unpack2x16snorm(q.uv_a)) / max(length(a), 1e-6),
        length(unpack2x16snorm(q.uv_b)) / max(length(b), 1e-6),
    );
    let texels = footprint * uv_per_block * f32(textureDimensions(blocks).x);
    return max(log2(max(texels, 1e-8)), 0.0);
}

fn sample_quad(q: Quad, uv: vec2<f32>, lod: f32) -> vec4<f32> {
    if (q.layer & FLAT_BIT) != 0u {
        let c = unpack4x8unorm(q.uv_origin);
        return vec4<f32>(srgb_to_linear(c.rgb), c.a);
    }
    return textureSampleLevel(blocks, blocks_sampler, uv, q.layer & 0xffffu, lod);
}

// LabPBR `_n` texel (normal x/y, AO, height) of a quad, or the default without maps.
fn sample_normal_map(q: Quad, uv: vec2<f32>, lod: f32) -> vec4<f32> {
    if frame.config.z == 0u || (q.layer & FLAT_BIT) != 0u {
        return DEFAULT_NORMAL;
    }
    return textureSampleLevel(normal_maps, blocks_sampler, uv, q.layer & 0xffffu, lod);
}

// LabPBR `_s` texel (smoothness, F0/metal, porosity/SSS, emission), or the default.
fn sample_specular_map(q: Quad, uv: vec2<f32>, lod: f32) -> vec4<f32> {
    if frame.config.z == 0u || (q.layer & FLAT_BIT) != 0u {
        return DEFAULT_SPECULAR;
    }
    return textureSampleLevel(specular_maps, blocks_sampler, uv, q.layer & 0xffffu, lod);
}

// The per-quad info of quad `qi` (zero for far faces and without a world).
fn quad_info(qi: u32) -> vec2<u32> {
    if qi == FAR_QUAD || qi >= frame.dims.w {
        return vec2<u32>(0u);
    }
    return textureLoad(quad_info_tex, vec2<u32>(qi % QUAD_INFO_WIDTH, qi / QUAD_INFO_WIDTH),
        0).xy;
}

// Material table entry of quad `qi` (0 = no override).
fn material_index(qi: u32) -> u32 {
    if frame.config2.z == 0u {
        return 0u;
    }
    return quad_info(qi).x & 0xffu;
}

fn mat_a(i: u32) -> vec4<f32> { return materials.m[2u * i]; }
fn mat_b(i: u32) -> vec4<f32> { return materials.m[2u * i + 1u]; }

// Whether entry `i` makes its blocks refractive (glass refraction, M14 task 2).
fn mat_refractive(i: u32) -> bool {
    return i != 0u && mat_b(i).x > 0.5;
}

// Whether quad `qi` is refractive glass (only path rays see it so: the albedo view keeps
// matching the preview).
fn quad_refractive(qi: u32) -> bool {
    return frame.config2.y != 0u && uses_path_rays() && mat_refractive(material_index(qi));
}

// Alpha test: opaque quads always count; cutout quads where alpha ≥ 0.5; translucent quads
// where they aren't fully clear.
// Whether the clip box removes the surface of quad `q` at mesh-relative point `p` (moved a
// little against the face's normal so a face on the box's side belongs to the block behind
// it). Every ray skips removed surfaces: camera, bounce and shadow rays alike.
fn clipped(q: Quad, p: vec3<f32>) -> bool {
    if frame.clip_min.w < 0.5 {
        return false;
    }
    let inward = p - normalize(cross(quad_a(q), quad_b(q))) * (1.0 / 256.0);
    return any(inward < frame.clip_min.xyz) || any(inward >= frame.clip_max.xyz);
}

fn accept(q: Quad, uv: vec2<f32>, lod: f32) -> bool {
    let kind = (q.layer >> 16u) & 3u;
    if kind == PASS_OPAQUE {
        return true;
    }
    let a = sample_quad(q, uv, lod).a;
    if kind == PASS_CUTOUT {
        return a >= 0.5;
    }
    return a > 0.0;
}

// Tests quad `qi` and makes it the best hit if it is nearer (or tied with a lower index)
// and accepted.
fn consider(qi: u32, ro: vec3<f32>, d: vec3<f32>, t_min: f32, t_max: f32, both: bool,
            best: ptr<function, Hit>) {
    let q = quads[qi];
    let o = quad_origin(q);
    let a = quad_a(q);
    let b = quad_b(q);
    let n = cross(a, b);
    let denom = dot(d, n);
    if denom == 0.0 {
        return;
    }
    let front = denom < 0.0;
    if !both && !front {
        return;
    }
    let t = dot(o - ro, n) / denom;
    if t < t_min || t > t_max {
        return;
    }
    let p = ro + d * t - o;
    let nn = dot(n, n);
    let alpha = dot(cross(p, b), n) / nn;
    let beta = dot(cross(a, p), n) / nn;
    if alpha < -EDGE_SLACK || alpha > 1.0 + EDGE_SLACK || beta < -EDGE_SLACK
        || beta > 1.0 + EDGE_SLACK {
        return;
    }
    // Triangles (split non-parallelogram quads) keep only alpha + beta <= 1.
    if (q.layer & TRIANGLE_BIT) != 0u && alpha + beta > 1.0 + EDGE_SLACK {
        return;
    }
    if (*best).found {
        let eps = tie_epsilon((*best).t);
        let beats = t < (*best).t - eps || (t <= (*best).t + eps && qi > (*best).quad);
        if !beats {
            return;
        }
    }
    let ab = vec2<f32>(alpha, beta);
    let uv = quad_uv(q, ab);
    // The albedo view matches the preview's mip choice; path tracing samples full-resolution
    // texels and anti-aliases by accumulating jittered samples.
    var lod = 0.0;
    if !uses_path_rays() {
        lod = hit_lod(q, t, d);
    }
    if clipped(q, ro + d * t) {
        return;
    }
    // Refractive glass (M14 task 2): clear texels are the glass's surface too.
    if accept(q, uv, lod) || quad_refractive(qi) {
        *best = Hit(true, qi, t, ab, uv, front, lod, no_quad());
    }
}

// The path view and the feature views share the path's rays (level-0 texels, jitter).
fn uses_path_rays() -> bool {
    let v = frame.size.w;
    return v == VIEW_PATH || v == VIEW_ALBEDO_AOV || v == VIEW_NORMAL_AOV;
}

struct Dda {
    cell: vec3<i32>,
    step: vec3<i32>,
    t_next: vec3<f32>,
    t_delta: vec3<f32>,
    // Distance at which the ray entered `cell`.
    t: f32,
}

// Starts a grid walk at distance t; `ro` in grid coordinates, `lo`/`hi` in units of `size`.
fn dda_new(ro: vec3<f32>, d: vec3<f32>, t: f32, size: f32, lo: vec3<i32>, hi: vec3<i32>) -> Dda {
    let cell = clamp(vec3<i32>(floor((ro + d * t) / size)), lo, hi);
    let pos = d > vec3<f32>(0.0);
    let moving = d != vec3<f32>(0.0);
    let step = select(select(vec3<i32>(0), vec3<i32>(-1), d < vec3<f32>(0.0)), vec3<i32>(1), pos);
    let boundary = (vec3<f32>(cell) + select(vec3<f32>(0.0), vec3<f32>(1.0), pos)) * size;
    let safe_d = select(vec3<f32>(1.0), d, moving);
    let t_next = select(vec3<f32>(BIG), (boundary - ro) / safe_d, moving);
    let t_delta = select(vec3<f32>(BIG), vec3<f32>(size) / abs(safe_d), moving);
    return Dda(cell, step, t_next, t_delta, t);
}

fn dda_exit(dda: Dda) -> f32 {
    return min(dda.t_next.x, min(dda.t_next.y, dda.t_next.z));
}

// Moves to the next cell; false when it leaves lo..=hi.
fn dda_step(dda: ptr<function, Dda>, lo: vec3<i32>, hi: vec3<i32>) -> bool {
    let tn = (*dda).t_next;
    var k = 2;
    if tn.x <= tn.y && tn.x <= tn.z {
        k = 0;
    } else if tn.y <= tn.z {
        k = 1;
    }
    // Masked updates, not `cell[k] += ...`: FXC (DX12) rejects writes to a vector
    // component with a runtime index.
    let m = vec3<i32>(0, 1, 2) == vec3<i32>(k);
    (*dda).cell = select((*dda).cell, (*dda).cell + (*dda).step, m);
    (*dda).t = tn[k];
    (*dda).t_next = select(tn, tn + (*dda).t_delta, m);
    let c = (*dda).cell[k];
    return c >= lo[k] && c <= hi[k];
}

fn brick_index(b: vec3<i32>) -> u32 {
    return u32(b.x) + frame.dims.x * (u32(b.y) + frame.dims.y * u32(b.z));
}

// Nearest accepted hit with t_min ≤ t ≤ t_max (see QuadGrid::trace).
fn trace(origin: vec3<f32>, d: vec3<f32>, t_min: f32, t_max: f32, both: bool) -> Hit {
    var best = no_hit();
    if frame.dims.w == 0u {
        return best;
    }
    let ro = origin - frame.grid_min.xyz;
    let dims = vec3<i32>(frame.dims.xyz);
    let size = vec3<f32>(dims * BRICK);

    // Clip to the grid box.
    var t0 = t_min;
    var t1 = t_max;
    for (var k = 0; k < 3; k++) {
        if d[k] == 0.0 {
            if ro[k] < 0.0 || ro[k] > size[k] {
                return best;
            }
            continue;
        }
        let a = (0.0 - ro[k]) / d[k];
        let b = (size[k] - ro[k]) / d[k];
        t0 = max(t0, min(a, b));
        t1 = min(t1, max(a, b));
    }
    if t0 > t1 {
        return best;
    }

    let brick_hi = dims - vec3<i32>(1);
    var outer = dda_new(ro, d, t0, f32(BRICK), vec3<i32>(0), brick_hi);
    loop {
        let brick_exit = min(dda_exit(outer), t1);
        let entry = bricks[brick_index(outer.cell)];
        if entry != EMPTY_BRICK {
            let lo = outer.cell * BRICK;
            let hi = lo + vec3<i32>(BRICK - 1);
            var inner = dda_new(ro, d, outer.t, 1.0, lo, hi);
            loop {
                let cell_exit = min(dda_exit(inner), brick_exit);
                let local = inner.cell - lo;
                let bit = u32(local.x + BRICK * (local.y + BRICK * local.z));
                let word_index = bit / 32u;
                let word = brick_data[entry + word_index];
                let mask = 1u << (bit % 32u);
                if (word & mask) != 0u {
                    var rank = countOneBits(word & (mask - 1u));
                    for (var w = 0u; w < word_index; w++) {
                        rank += countOneBits(brick_data[entry + w]);
                    }
                    let s = entry + MASK_WORDS + rank;
                    let first = brick_data[s];
                    let end = brick_data[s + 1u];
                    for (var i = first; i < end; i++) {
                        consider(lists[i], origin, d, t_min, t_max, both, &best);
                    }
                }
                if best.found && best.t <= cell_exit + tie_epsilon(best.t) {
                    return best;
                }
                if cell_exit >= brick_exit || !dda_step(&inner, lo, hi) {
                    break;
                }
            }
        }
        if brick_exit >= t1 || !dda_step(&outer, vec3<i32>(0), brick_hi) {
            return best;
        }
    }
    return best;
}

// ---- Far terrain (port of aktis_pt::far::FarField::trace; keep the two in step) ----

struct Dda2 {
    cell: vec2<i32>,
    step: vec2<i32>,
    t_next: vec2<f32>,
    t_delta: vec2<f32>,
    t: f32,
    // Axis crossed to enter `cell`: 0 = x, 1 = z, -1 = from inside or above.
    axis: i32,
}

fn dda2_new(p: vec3<f32>, d: vec3<f32>, t: f32, size: f32, lo: vec2<i32>, hi: vec2<i32>,
            axis: i32) -> Dda2 {
    let at = p.xz + d.xz * t;
    let dxz = d.xz;
    let cell = clamp(vec2<i32>(floor(at / size)), lo, hi);
    let pos = dxz > vec2<f32>(0.0);
    let moving = dxz != vec2<f32>(0.0);
    let step = select(select(vec2<i32>(0), vec2<i32>(-1), dxz < vec2<f32>(0.0)), vec2<i32>(1),
        pos);
    let boundary = (vec2<f32>(cell) + select(vec2<f32>(0.0), vec2<f32>(1.0), pos)) * size;
    let safe_d = select(vec2<f32>(1.0), dxz, moving);
    let t_next = select(vec2<f32>(BIG), (boundary - p.xz) / safe_d, moving);
    let t_delta = select(vec2<f32>(BIG), vec2<f32>(size) / abs(safe_d), moving);
    return Dda2(cell, step, t_next, t_delta, t, axis);
}

fn dda2_exit(dda: Dda2) -> f32 {
    return min(dda.t_next.x, dda.t_next.y);
}

fn dda2_step(dda: ptr<function, Dda2>, lo: vec2<i32>, hi: vec2<i32>) -> bool {
    var k = 1;
    if (*dda).t_next.x <= (*dda).t_next.y {
        k = 0;
    }
    // Masked updates for FXC, as in dda_step.
    let m = vec2<i32>(0, 1) == vec2<i32>(k);
    let tn = (*dda).t_next;
    (*dda).cell = select((*dda).cell, (*dda).cell + (*dda).step, m);
    (*dda).t = tn[k];
    (*dda).t_next = select(tn, tn + (*dda).t_delta, m);
    (*dda).axis = k;
    let c = (*dda).cell[k];
    return c >= lo[k] && c <= hi[k];
}

fn far_height(stored: u32) -> f32 {
    return f32(stored) + frame.far_min.y;
}

// The far face of a hit: a cell's top or side, or a water surface (see the Quad layout).
fn far_quad(dir: u32, x: vec2<f32>, z: vec2<f32>, y: vec2<f32>, texel: u32, water: bool,
            water_tint: u32) -> Quad {
    let sx = x.y - x.x;
    let sz = z.y - z.x;
    let h = y.y - y.x;
    var o = vec3<f32>(x.x, y.x, z.x);
    var a = vec3<f32>(0.0, 0.0, sz);
    var b = vec3<f32>(sx, 0.0, 0.0);
    switch dir {
        // An underside (M22 task 4): facing down.
        case 0u: { a = vec3<f32>(sx, 0.0, 0.0); b = vec3<f32>(0.0, 0.0, sz); }
        case 4u: { a = vec3<f32>(0.0, 0.0, sz); b = vec3<f32>(0.0, h, 0.0); }
        case 5u: { o.x = x.y; a = vec3<f32>(0.0, h, 0.0); b = vec3<f32>(0.0, 0.0, sz); }
        case 2u: { a = vec3<f32>(0.0, h, 0.0); b = vec3<f32>(sx, 0.0, 0.0); }
        case 3u: { o.z = z.y; a = vec3<f32>(sx, 0.0, 0.0); b = vec3<f32>(0.0, h, 0.0); }
        default: {}
    }
    var layer = FLAT_BIT;
    var tint = 0xffffffu;
    if water {
        layer = FLAT_BIT | FAR_WATER_BIT | (PASS_TRANSLUCENT << 16u);
        tint = water_tint & 0xffffffu;
    }
    let color = tint | ((dir | 8u) << 24u);
    return Quad(o.x, o.y, o.z, a.x, a.y, a.z, b.x, b.y, b.z, texel, 0u, 0u, layer, color);
}

// Words per far column and per gap record (aktis_pt::far::COLUMN_WORDS, GAP_WORDS).
const FAR_COLUMN_WORDS: u32 = 4u;
const FAR_GAP_WORDS: u32 = 3u;

// The nearest hit inside one far cell between the walk's entry (cell.t) and `exit`: each
// of the column's spans (M22 task 4: cut by its gaps) can be hit on the side the walk came
// in through, on its top from above or on its underside from below.
fn far_cell(cell: Dda2, index: u32, s: f32, p: vec3<f32>, d: vec3<f32>, exit: f32,
            t_min: f32, both: bool, best: ptr<function, Hit>) {
    let i = frame.far_misc.y + FAR_COLUMN_WORDS * index;
    let packed = far[i];
    let top_s = packed & 0xffffu;
    if top_s == 0u {
        return;
    }
    let top = far_height(top_s);
    let water_s = packed >> 16u;
    let texel = far[i + 1u];
    let gaps = far[i + 3u];
    let enter = cell.t;
    let y_enter = p.y + d.y * enter;
    let corner = frame.far_min.xz;
    let x = vec2<f32>(f32(cell.cell.x) * s, f32(cell.cell.x + 1) * s) + corner.x;
    let z = vec2<f32>(f32(cell.cell.y) * s, f32(cell.cell.y + 1) * s) + corner.y;
    let bottom = FAR_WALL_BOTTOM + FAR_BIAS + frame.far_min.y;
    var t = BIG;
    var dir = 0u;
    var y = vec2<f32>(0.0);
    var color = texel;
    var water = false;
    var front = true;
    // Whether the hit is the column's own top face (its light word applies to it only).
    var surface_top = false;
    // Spans from the top down: span k runs from its bottom (gap k's underside, or the
    // bottom) up to span_top.
    var span_top = top;
    var span_color = texel;
    let count = gaps >> 30u;
    let first = gaps & 0x3fffffffu;
    for (var k = 0u; k <= count; k++) {
        var span_bottom = bottom;
        var has_under = false;
        var under = 0u;
        var below = 0u;
        var below_color = 0u;
        if k < count {
            let r = (first + k) * FAR_GAP_WORDS;
            let ys = far[r];
            span_bottom = far_height(ys & 0xffffu);
            has_under = true;
            under = far[r + 1u];
            below = ys >> 16u;
            below_color = far[r + 2u];
        }
        if cell.axis >= 0 && y_enter <= span_top && y_enter >= span_bottom && enter < t {
            let kk = select(2, 0, cell.axis == 0);
            let positive = d[kk] > 0.0;
            if cell.axis == 0 {
                dir = select(5u, 4u, positive);
            } else {
                dir = select(3u, 2u, positive);
            }
            t = enter;
            y = vec2<f32>(span_bottom, span_top);
            color = span_color;
        }
        if d.y < 0.0 && y_enter >= span_top - FAR_HEIGHT_EPS {
            let tt = (span_top - p.y) / d.y;
            if tt < t && tt >= t_min {
                t = tt;
                dir = 1u;
                y = vec2<f32>(span_top, span_top);
                color = span_color;
                surface_top = k == 0u;
            }
        }
        if has_under && d.y > 0.0 && y_enter <= span_bottom + FAR_HEIGHT_EPS {
            let tt = (span_bottom - p.y) / d.y;
            if tt < t && tt >= t_min {
                t = tt;
                dir = 0u;
                y = vec2<f32>(span_bottom, span_bottom);
                color = under;
            }
        }
        if k == count || below == 0u {
            break;
        }
        span_top = far_height(below);
        span_color = below_color;
    }
    if water_s != 0u && d.y != 0.0 {
        let w = far_height(water_s) - FAR_WATER_DROP;
        let down = d.y < 0.0 && y_enter >= w - FAR_HEIGHT_EPS;
        let up = both && d.y > 0.0 && y_enter < w && y_enter >= top;
        if down || up {
            let tw = (w - p.y) / d.y;
            if tw < t {
                t = tw;
                dir = 1u;
                y = vec2<f32>(w, w);
                water = true;
                front = down;
            }
        }
    }
    if t < t_min || t > exit || t >= (*best).t {
        return;
    }
    let tex = select(color, frame.far_misc.z, water);
    var q = far_quad(dir, x, z, y, tex, water, far[i + 2u]);
    // A glowing top face carries its light block + 1 (M22 task 6).
    if dir == 1u && !water && surface_top && frame.far_misc.w != 0u {
        q.uv_a = far[frame.far_misc.w + index];
    }
    if clipped(q, p + vec3<f32>(corner.x, 0.0, corner.y) + d * t) {
        return;
    }
    // Barycentric position on the face (as `consider`).
    let n = cross(quad_a(q), quad_b(q));
    let rel = p + vec3<f32>(corner.x, 0.0, corner.y) + d * t - quad_origin(q);
    let nn = dot(n, n);
    let ab = vec2<f32>(dot(cross(rel, quad_b(q)), n) / nn, dot(cross(quad_a(q), rel), n) / nn);
    *best = Hit(true, FAR_QUAD, t, ab, vec2<f32>(0.0), front, 0.0, q);
}

// Nearest far hit with t_min ≤ t ≤ t_max (both: water surfaces from below count too).
fn trace_far(origin: vec3<f32>, d: vec3<f32>, t_min: f32, t_max: f32, both: bool) -> Hit {
    var best = no_hit();
    if frame.far_dims.x == 0u {
        return best;
    }
    let corner = frame.far_min.xz;
    let p = origin - vec3<f32>(corner.x, 0.0, corner.y);
    let size = vec2<f32>(frame.far_dims.xy) * 16.0;
    var t0 = t_min;
    var t1 = t_max;
    var axis = -1;
    for (var k = 0; k < 2; k++) {
        let dk = select(d.z, d.x, k == 0);
        let pk = select(p.z, p.x, k == 0);
        if dk == 0.0 {
            if pk < 0.0 || pk > size[k] {
                return best;
            }
            continue;
        }
        let a = (0.0 - pk) / dk;
        let b = (size[k] - pk) / dk;
        let enter = min(a, b);
        if enter > t0 {
            t0 = enter;
            axis = k;
        }
        t1 = min(t1, max(a, b));
    }
    let max_y = frame.far_min.w;
    if d.y > 0.0 {
        t1 = min(t1, (max_y - p.y) / d.y);
    } else if p.y > max_y {
        if d.y == 0.0 {
            return best;
        }
        let enter = (max_y - p.y) / d.y;
        if enter > t0 {
            t0 = enter;
            axis = -1;
        }
    }
    if t0 > t1 {
        return best;
    }
    let ng = vec2<i32>(frame.far_dims.zw);
    let nc = vec2<i32>(frame.far_dims.xy);
    let g_hi = ng - vec2<i32>(1);
    var groups = dda2_new(p, d, t0, f32(FAR_GROUP * 16), vec2<i32>(0), g_hi, axis);
    loop {
        let g_exit = min(dda2_exit(groups), t1);
        let gmax = far[u32(groups.cell.y * ng.x + groups.cell.x)];
        let g_low = min(p.y + d.y * groups.t, p.y + d.y * g_exit) - FAR_HEIGHT_EPS;
        if gmax != 0u && g_low <= far_height(gmax) {
            let lo = groups.cell * FAR_GROUP;
            let hi = min(lo + vec2<i32>(FAR_GROUP - 1), nc - vec2<i32>(1));
            var chunks = dda2_new(p, d, groups.t, 16.0, lo, hi, groups.axis);
            loop {
                let c_exit = min(dda2_exit(chunks), g_exit);
                let e = frame.far_misc.x + 2u * u32(chunks.cell.y * nc.x + chunks.cell.x);
                let start = far[e];
                let info = far[e + 1u];
                let c_low = min(p.y + d.y * chunks.t, p.y + d.y * c_exit) - FAR_HEIGHT_EPS;
                if start != 0xffffffffu && c_low <= far_height(info >> 16u) {
                    let n = 16 >> (info & 7u);
                    let s = 16.0 / f32(n);
                    let clo = chunks.cell * n;
                    let chi = clo + vec2<i32>(n - 1);
                    var cells = dda2_new(p, d, chunks.t, s, clo, chi, chunks.axis);
                    loop {
                        let exit = min(dda2_exit(cells), c_exit);
                        let ij = cells.cell - clo;
                        far_cell(cells, start + u32(ij.y * n + ij.x), s, p, d, exit, t_min,
                            both, &best);
                        if best.found {
                            return best;
                        }
                        if exit >= c_exit || !dda2_step(&cells, clo, chi) {
                            break;
                        }
                    }
                }
                if c_exit >= g_exit || !dda2_step(&chunks, lo, hi) {
                    break;
                }
            }
        }
        if g_exit >= t1 || !dda2_step(&groups, vec2<i32>(0), g_hi) {
            return best;
        }
    }
    return best;
}

// Whether the water plane is hidden at mesh-relative `p` (x, z) because terrain is loaded
// there: inside the quad grid's box less its ring of chunks (`grid_min.w` blocks), or in a
// far chunk that has columns.
fn plane_clipped(p: vec2<f32>) -> bool {
    let lo = frame.grid_min.xz + frame.grid_min.w;
    let hi = frame.grid_min.xz + vec2<f32>(frame.dims.xz) * f32(BRICK) - frame.grid_min.w;
    if frame.dims.w > 0u && all(p >= lo) && all(p < hi) {
        return true;
    }
    if frame.far_dims.x == 0u {
        return false;
    }
    let c = vec2<i32>(floor((p - frame.far_min.xz) / 16.0));
    let nc = vec2<i32>(frame.far_dims.xy);
    if any(c < vec2<i32>(0)) || any(c >= nc) {
        return false;
    }
    return far[frame.far_misc.x + 2u * u32(c.y * nc.x + c.x)] != 0xffffffffu;
}

// The water plane (M13 task 2) with t_min ≤ t < t_max: from above, or from below with
// `both`. Its face is a made-up far water quad around the hit (FAR_WATER_BIT), carrying the
// plane's colour as its tint.
fn trace_plane(origin: vec3<f32>, d: vec3<f32>, t_min: f32, t_max: f32, both: bool) -> Hit {
    var h = no_hit();
    if frame.water_misc.z == 0u || d.y == 0.0 {
        return h;
    }
    let y = frame.water.z;
    let t = (y - origin.y) / d.y;
    let front = d.y < 0.0;
    if t < t_min || t >= t_max || (!front && !both) {
        return h;
    }
    let p = origin + d * t;
    if frame.water_misc.z == 2u && plane_clipped(p.xz) {
        return h;
    }
    let x = vec2<f32>(floor(p.x), floor(p.x) + 1.0);
    let z = vec2<f32>(floor(p.z), floor(p.z) + 1.0);
    let tint = pack4x8unorm(vec4<f32>(linear_to_srgb(frame.water_color.rgb), 0.0));
    h.found = true;
    h.quad = FAR_QUAD;
    h.t = t;
    h.front = front;
    h.ab = vec2<f32>(p.z - z.x, p.x - x.x);
    h.fq = far_quad(1u, x, z, vec2<f32>(y, y), frame.water_misc.y, true, tint);
    return h;
}

// Whether the ray enters the box lo..hi between t_min and t_max (slab test).
fn hits_box(ro: vec3<f32>, d: vec3<f32>, lo: vec3<f32>, hi: vec3<f32>, t_min: f32,
            t_max: f32) -> bool {
    // No division by zero (WGSL leaves it undefined): a still axis gets a huge slope.
    let moving = d != vec3<f32>(0.0);
    let inv = select(vec3<f32>(BIG), 1.0 / select(vec3<f32>(1.0), d, moving), moving);
    let a = (lo - ro) * inv;
    let b = (hi - ro) * inv;
    let n = min(a, b);
    let f = max(a, b);
    let near = max(max(n.x, n.y), max(n.z, t_min));
    let far = min(min(f.x, f.y), min(f.z, t_max));
    return near <= far;
}

// Nearest accepted prop hit with t_min ≤ t ≤ t_max (PropLayer::trace): boxes first, then
// their quads, as `consider` tests grid quads.
fn trace_props(origin: vec3<f32>, d: vec3<f32>, t_min: f32, t_max: f32, both: bool) -> Hit {
    var best = no_hit();
    let n = min(prop_table.count.x, 64u);
    for (var i = 0u; i < n; i++) {
        let lo = prop_table.boxes[2u * i];
        let hi = prop_table.boxes[2u * i + 1u];
        let limit = select(t_max, best.t, best.found);
        if !hits_box(origin, d, lo.xyz, hi.xyz, t_min, limit) {
            continue;
        }
        for (var qi = bitcast<u32>(lo.w); qi < bitcast<u32>(hi.w); qi++) {
            let q = prop_quads[qi];
            let o = quad_origin(q);
            let a = quad_a(q);
            let b = quad_b(q);
            let nrm = cross(a, b);
            let denom = dot(d, nrm);
            if denom == 0.0 {
                continue;
            }
            let front = denom < 0.0;
            if !both && !front {
                continue;
            }
            let t = dot(o - origin, nrm) / denom;
            if t < t_min || t > select(t_max, best.t, best.found) {
                continue;
            }
            let p = origin + d * t - o;
            let nn = dot(nrm, nrm);
            let alpha = dot(cross(p, b), nrm) / nn;
            let beta = dot(cross(a, p), nrm) / nn;
            if alpha < -EDGE_SLACK || alpha > 1.0 + EDGE_SLACK || beta < -EDGE_SLACK
                || beta > 1.0 + EDGE_SLACK {
                continue;
            }
            if (q.layer & TRIANGLE_BIT) != 0u && alpha + beta > 1.0 + EDGE_SLACK {
                continue;
            }
            if clipped(q, origin + d * t) {
                continue;
            }
            let ab = vec2<f32>(alpha, beta);
            let uv = quad_uv(q, ab);
            var lod = 0.0;
            if !uses_path_rays() {
                lod = hit_lod(q, t, d);
            }
            if accept(q, uv, lod) {
                best = Hit(true, FAR_QUAD, t, ab, uv, front, lod, q);
            }
        }
    }
    return best;
}

// Nearest hit of the quad grid, the props, the far terrain (the far walk only up to the near
// hit) and the water plane (only strictly nearer than those, so a detail or far water
// surface at the same height wins).
fn trace_scene(origin: vec3<f32>, d: vec3<f32>, t_min: f32, t_max: f32, both: bool) -> Hit {
    var best = trace(origin, d, t_min, t_max, both);
    if prop_table.count.x != 0u {
        let p = trace_props(origin, d, t_min, select(t_max, best.t, best.found), both);
        if p.found {
            best = p;
        }
    }
    let f = trace_far(origin, d, t_min, select(t_max, best.t, best.found), both);
    if f.found {
        best = f;
    }
    if frame.water_misc.z != 0u {
        let limit = select(t_max, best.t - tie_epsilon(best.t), best.found);
        let w = trace_plane(origin, d, t_min, limit, both);
        if w.found {
            return w;
        }
    }
    return best;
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

// Same per-face brightness as the preview.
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

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let x = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let lo = x * 12.92;
    let hi = 1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, x <= vec3<f32>(0.0031308));
}

// Albedo view colour of a hit: texture × tint × the preview's face lighting (linear).
fn albedo_shade(q: Quad, h: Hit) -> vec4<f32> {
    let flags = q.color >> 24u;
    let dir = flags & 7u;
    let shaded = (flags >> 3u) & 1u;
    let emission = f32(flags >> 4u) / 15.0;
    var light = 1.0;
    if shaded == 1u {
        let diffuse = max(dot(direction_normal(dir), frame.sun.xyz), 0.0) * frame.sun.w;
        light = face_shade(dir) * (0.6 + 0.4 * diffuse);
    }
    light = max(light, emission);
    let tint = srgb_to_linear(unpack4x8unorm(q.color).rgb);
    let tex = sample_quad(q, h.uv, h.lod);
    return vec4<f32>(tex.rgb * tint * light, tex.a);
}

// Where `pixel` lies on the image window in half image heights, lens shift included
// (CameraRig::window mirror).
fn image_window(pixel: vec2<f32>) -> vec2<f32> {
    let size = image_size();
    let ndc = vec2<f32>(2.0 * pixel.x / size.x - 1.0, 1.0 - 2.0 * pixel.y / size.y);
    return vec2<f32>(ndc.x * frame.forward.w, ndc.y) + 2.0 * vec2<f32>(frame.right.w, frame.up.w);
}

// Shirley–Chiu concentric map of [0, 1)² onto the unit disk (aktis_render::camera mirror).
fn concentric_disk(u: vec2<f32>) -> vec2<f32> {
    let o = 2.0 * u - vec2<f32>(1.0);
    if o.x == 0.0 && o.y == 0.0 {
        return vec2<f32>(0.0);
    }
    var r: f32;
    var theta: f32;
    if abs(o.x) > abs(o.y) {
        r = o.x;
        theta = 0.25 * PI * (o.y / o.x);
    } else {
        r = o.y;
        theta = 0.5 * PI - 0.25 * PI * (o.x / o.y);
    }
    return r * vec2<f32>(cos(theta), sin(theta));
}

const LENS_MASK: i32 = 256;

// First index in a CDF row of the lens texture whose value exceeds u, and where u falls
// in that bin (aktis_pt::lens::search mirror).
fn lens_search(row: i32, u: f32) -> vec2<f32> {
    var lo = 0;
    var hi = LENS_MASK - 1;
    while lo < hi {
        let mid = (lo + hi) / 2;
        if textureLoad(lens_cdf, vec2<i32>(mid, row), 0).r > u {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    var before = 0.0;
    if lo > 0 {
        before = textureLoad(lens_cdf, vec2<i32>(lo - 1, row), 0).r;
    }
    let width = textureLoad(lens_cdf, vec2<i32>(lo, row), 0).r - before;
    var f = 0.5;
    if width > 0.0 {
        f = clamp((u - before) / width, 0.0, 0.999999);
    }
    return vec2<f32>(f32(lo), f);
}

// A point on the unit lens with density proportional to the mask (LensMask::sample mirror).
fn sample_lens_mask(u: vec2<f32>) -> vec2<f32> {
    let y = lens_search(LENS_MASK, u.y);
    let x = lens_search(i32(y.x), u.x);
    let n = f32(LENS_MASK);
    return vec2<f32>((x.x + x.y) / n * 2.0 - 1.0, 1.0 - (y.x + y.y) / n * 2.0);
}

struct Ray {
    origin: vec3<f32>,
    dir: vec3<f32>,
}

// Direction through `pixel` of a wide projection in camera space (x right, y up, z forward),
// or zero where the image shows nothing (CameraRig::wide_dir mirror).
fn wide_dir(pixel: vec2<f32>) -> vec3<f32> {
    let size = image_size();
    let ndc = vec2<f32>(2.0 * pixel.x / size.x - 1.0, 1.0 - 2.0 * pixel.y / size.y);
    let fov = frame.projection.w;
    let longitude = ndc.x * PI;
    let kind = frame.projection.x;
    if kind == 2.0 || kind == 3.0 {
        let p = vec2<f32>(ndc.x * frame.forward.w, ndc.y);
        let r = length(p);
        var theta = r * fov * 0.5;
        if kind == 3.0 {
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
    if kind == 4.0 {
        let latitude = ndc.y * 0.5 * PI;
        return vec3<f32>(cos(latitude) * sin(longitude), sin(latitude),
            cos(latitude) * cos(longitude));
    }
    // Panoramic slot: perspective up and down, below 180°.
    let tan_half = tan(min(fov, radians(179.0)) * 0.5);
    return vec3<f32>(sin(longitude), ndc.y * tan_half, cos(longitude));
}

// Omni-directional stereo (CameraRig::ods_ray mirror): an equirectangular panorama per eye,
// rays starting half the eye separation beside the eye, at right angles to their direction,
// scaled by cos(latitude) so the eyes meet at the poles.
fn ods_ray(pixel: vec2<f32>) -> Ray {
    let size = image_size();
    var side = -1.0;
    var y = pixel.y;
    var height = size.y;
    if frame.projection.x == 7.0 {
        side = 1.0;
    } else if frame.projection.x == 8.0 {
        height = size.y * 0.5;
        if pixel.y >= height {
            side = 1.0;
            y = pixel.y - height;
        }
    }
    let longitude = (2.0 * pixel.x / size.x - 1.0) * PI;
    let latitude = (1.0 - 2.0 * y / height) * 0.5 * PI;
    let cl = cos(latitude);
    let d = vec3<f32>(cl * sin(longitude), sin(latitude), cl * cos(longitude));
    let o = vec3<f32>(cos(longitude), 0.0, -sin(longitude)) * (side * 0.5 * frame.lens.w * cl);
    let origin = cam_eye + cam_right * o.x + cam_forward * o.z;
    return Ray(origin, normalize(cam_right * d.x + cam_up * d.y
        + cam_forward * d.z));
}

// Pinhole ray through `pixel` (CameraRig::ray mirror): from the eye for perspective and the
// wide projections; for orthographic, parallel to forward from the camera's plane. A zero
// direction marks a pixel that shows nothing (a fisheye's corners beyond 360°).
fn pinhole_ray(pixel: vec2<f32>) -> Ray {
    if frame.projection.x > 5.5 {
        return ods_ray(pixel);
    }
    if frame.projection.x > 1.5 {
        let d = wide_dir(pixel);
        if d.z == 0.0 && d.x == 0.0 && d.y == 0.0 {
            return Ray(cam_eye, d);
        }
        return Ray(cam_eye, normalize(cam_right * d.x + cam_up * d.y
            + cam_forward * d.z));
    }
    let w = image_window(pixel);
    if frame.projection.x == 1.0 {
        let o = w * (0.5 * frame.projection.y);
        return Ray(cam_eye + cam_right * o.x + cam_up * o.y, cam_forward);
    }
    let tan_half = frame.eye.w;
    return Ray(cam_eye, normalize(cam_forward + cam_right * (w.x * tan_half)
        + cam_up * (w.y * tan_half)));
}

// Camera ray through `pixel` with the thin lens (CameraRig::lens_ray mirror). Aperture 0
// draws no random numbers, so pinhole images stay exactly as before; the wide projections
// have no lens.
fn camera_ray(pixel: vec2<f32>) -> Ray {
    let start = pinhole_ray(pixel);
    let dir = start.dir;
    if frame.lens.x <= 0.0 || frame.projection.x > 1.5 {
        return start;
    }
    let focus = start.origin + dir * (frame.lens.y / dot(dir, cam_forward));
    let u = vec2<f32>(rand(), rand());
    var unit = concentric_disk(u);
    if frame.lens.z > 0.5 {
        unit = sample_lens_mask(u);
    }
    let disk = unit * frame.lens.x;
    let origin = start.origin + cam_right * disk.x + cam_up * disk.y;
    return Ray(origin, normalize(focus - origin));
}

// Albedo view: what the preview shows, traced. Front faces only (the preview culls back
// faces); translucent layers are blended front to back over the first opaque/cutout hit.
fn albedo(origin: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    var color = vec3<f32>(0.0);
    var transmit = 1.0;
    var t_min = 0.0;
    for (var layer = 0; layer < 8; layer++) {
        let h = trace_scene(origin, d, t_min, BIG, false);
        if !h.found {
            return color + transmit * frame.sky.rgb;
        }
        let q = hit_quad(h);
        let c = albedo_shade(q, h);
        if ((q.layer >> 16u) & 3u) != PASS_TRANSLUCENT {
            return color + transmit * c.rgb;
        }
        color += transmit * c.a * c.rgb;
        transmit *= 1.0 - c.a;
        t_min = h.t + tie_epsilon(h.t);
    }
    return color + transmit * frame.sky.rgb;
}

// Map debug views: the stored `_n` or `_s` texel (RGB) of the first front-facing surface,
// black where nothing is hit.
fn map_view(origin: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    let h = trace_scene(origin, d, 0.0, BIG, false);
    if !h.found {
        return vec3<f32>(0.0);
    }
    let q = hit_quad(h);
    if frame.size.w == VIEW_NORMAL_MAP {
        return sample_normal_map(q, h.uv, h.lod).rgb;
    }
    return sample_specular_map(q, h.uv, h.lod).rgb;
}

// ---- Random numbers (PCG, per pixel and sample) ----

var<private> rng_state: u32;

fn pcg_hash(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

// Seed per pixel, sample and animation frame. Frame 0 leaves the seed as it was before
// animation existed, so still images are unchanged.
fn rng_seed(pixel: u32, sample: u32, anim_frame: u32) {
    let frame_mix = select(0u, pcg_hash(anim_frame ^ 0x68e31da4u), anim_frame != 0u);
    rng_state = pcg_hash(pixel ^ pcg_hash(sample * 0x9e3779b9u + 1u + frame_mix));
}

// Uniform in [0, 1).
fn rand() -> f32 {
    rng_state = pcg_hash(rng_state);
    return f32(rng_state >> 8u) * (1.0 / 16777216.0);
}

// Cosine-weighted direction around unit normal n (Duff et al. orthonormal basis).
fn cosine_dir(n: vec3<f32>) -> vec3<f32> {
    let r1 = rand();
    let r2 = rand();
    let phi = 2.0 * PI * r1;
    let r = sqrt(r2);
    let local = vec3<f32>(r * cos(phi), r * sin(phi), sqrt(max(0.0, 1.0 - r2)));
    let sign = select(-1.0, 1.0, n.z >= 0.0);
    let a = -1.0 / (sign + n.z);
    let b = n.x * n.y * a;
    let t = vec3<f32>(1.0 + sign * n.x * n.x * a, sign * b, -sign * n.x);
    let bt = vec3<f32>(b, sign + n.y * n.y * a, -n.y);
    return normalize(t * local.x + bt * local.y + n * local.z);
}

// ---- Path tracing ----

// Offset (blocks) of secondary ray origins from the surface, along the normal.
const RAY_OFFSET: f32 = 1e-3;

// ---- Sky and sun (mirror of aktis_pt::sky) ----

const MIN_COS_THETA: f32 = 0.01;

// `dir` lifted to at least MIN_COS_THETA above the horizon, keeping its compass direction.
fn above_horizon(dir: vec3<f32>) -> vec3<f32> {
    if dir.y >= MIN_COS_THETA {
        return dir;
    }
    var flat = vec3<f32>(dir.x, 0.0, dir.z);
    if dot(flat, flat) < 1e-8 {
        flat = vec3<f32>(0.0, 0.0, -1.0);
    } else {
        flat = normalize(flat);
    }
    let s = sqrt(1.0 - MIN_COS_THETA * MIN_COS_THETA);
    return vec3<f32>(flat.x * s, MIN_COS_THETA, flat.z * s);
}

fn xyy_to_linear_srgb(c: vec3<f32>) -> vec3<f32> {
    let big_y = c.x;
    let y = max(c.z, 1e-6);
    let big_x = c.y / y * big_y;
    let big_z = (1.0 - c.y - c.z) / y * big_y;
    return max(vec3<f32>(
        3.2406 * big_x - 1.5372 * big_y - 0.4986 * big_z,
        -0.9689 * big_x + 1.8758 * big_y + 0.0415 * big_z,
        0.0557 * big_x - 0.2040 * big_y + 1.0570 * big_z,
    ), vec3<f32>(0.0));
}

// Texture coordinates of unit `dir` in the Nishita table for a sun in unit direction `sun`
// (mirror of aktis_render::sky::nishita::lut_coords): columns = sqrt(elevation / 90°),
// rows = azimuth from the sun 0–180°, texel centres at the ends.
fn nishita_uv(dir: vec3<f32>, sun: vec3<f32>) -> vec2<f32> {
    let size = vec2<f32>(textureDimensions(sky_map));
    let elevation = asin(clamp(dir.y, 0.0, 1.0));
    let x = sqrt(elevation / (0.5 * PI)) * (size.x - 1.0);
    let c = abs(dir.x * sun.z - dir.z * sun.x);
    let d = dir.x * sun.x + dir.z * sun.z;
    var azimuth = 0.0;
    if c > 1e-9 || abs(d) > 1e-9 {
        azimuth = atan2(c, d);
    }
    let y = azimuth / PI * (size.y - 1.0);
    return (vec2<f32>(x, y) + vec2<f32>(0.5)) / size;
}

// Texture coordinates of unit `dir` in a world equirectangular map (mirror of
// aktis_render::sky::equirect_uv: centre column north, u growing east, v = 0 up).
fn equirect_uv(dir: vec3<f32>) -> vec2<f32> {
    var u = 0.5;
    if abs(dir.x) > 1e-9 || abs(dir.z) > 1e-9 {
        u = 0.5 + atan2(dir.x, -dir.z) / (2.0 * PI);
    }
    return vec2<f32>(u, acos(clamp(dir.y, -1.0, 1.0)) / PI);
}

// Unit direction of map coordinates (inverse of `equirect_uv`).
fn equirect_dir(uv: vec2<f32>) -> vec3<f32> {
    let phi = (uv.x - 0.5) * 2.0 * PI;
    let theta = uv.y * PI;
    return vec3<f32>(sin(theta) * sin(phi), cos(theta), -sin(theta) * cos(phi));
}

// World direction → the sky map's frame (`frame.sky_rot`, orthogonal).
fn to_sky_map(d: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(frame.sky_rot[0].xyz, d), dot(frame.sky_rot[1].xyz, d),
        dot(frame.sky_rot[2].xyz, d));
}

// Sky map frame → world (the transpose).
fn from_sky_map(m: vec3<f32>) -> vec3<f32> {
    return m.x * frame.sky_rot[0].xyz + m.y * frame.sky_rot[1].xyz + m.z * frame.sky_rot[2].xyz;
}

// Whether image-sky light is sampled directly (next to the sun and the glowing blocks).
fn env_sampling() -> bool {
    return frame.sky_mode.z != 0u;
}

fn cdf_at(x: u32, row: u32) -> f32 {
    return textureLoad(sky_cdf, vec2<i32>(i32(x), i32(row)), 0).r;
}

// Probability of texel `x` of `row` (the CDF step up to it).
fn cdf_step(x: u32, row: u32) -> f32 {
    var lo = 0.0;
    if x > 0u {
        lo = cdf_at(x - 1u, row);
    }
    return cdf_at(x, row) - lo;
}

// First index in 0..n whose cumulative value exceeds `u` (mirror of `EnvCdf::find`).
fn cdf_find(row: u32, n: u32, u: f32) -> u32 {
    var lo = 0u;
    var hi = n - 1u;
    loop {
        if lo >= hi {
            break;
        }
        let mid = (lo + hi) / 2u;
        if cdf_at(mid, row) > u {
            hi = mid;
        } else {
            lo = mid + 1u;
        }
    }
    return lo;
}

// Density per steradian of the table's texel (x, y) at map row coordinate `v`.
fn env_texel_pdf(x: u32, y: u32, v: f32) -> f32 {
    let dims = textureDimensions(sky_cdf);
    let w = dims.x;
    let h = dims.y - 1u;
    let s = sin(v * PI);
    if s <= 0.0 {
        return 0.0;
    }
    let p = cdf_step(y, h) * cdf_step(x, y);
    return p * f32(w * h) / (2.0 * PI * PI * s);
}

// A world direction towards the image sky, picked by its brightness, with its density per
// steradian in w (mirror of `EnvCdf::sample`).
fn sample_env() -> vec4<f32> {
    let dims = textureDimensions(sky_cdf);
    let w = dims.x;
    let h = dims.y - 1u;
    let y = cdf_find(h, h, rand());
    let x = cdf_find(y, w, rand());
    let uv = vec2<f32>((f32(x) + rand()) / f32(w), (f32(y) + rand()) / f32(h));
    return vec4<f32>(from_sky_map(equirect_dir(uv)), env_texel_pdf(x, y, uv.y));
}

// Density per steradian with which `sample_env` picks world direction `dir` (mirror of
// `EnvCdf::pdf`).
fn env_pdf(dir: vec3<f32>) -> f32 {
    let dims = textureDimensions(sky_cdf);
    let w = dims.x;
    let h = dims.y - 1u;
    let uv = equirect_uv(to_sky_map(dir));
    let x = min(u32(uv.x * f32(w)), w - 1u);
    let y = min(u32(uv.y * f32(h)), h - 1u);
    return env_texel_pdf(x, y, uv.y);
}

// Sky radiance in unit direction `dir` (no sun disk), × the sky intensity: the Preetham
// formula, the Nishita table or a sky map.
fn sky_radiance(dir: vec3<f32>) -> vec3<f32> {
    if frame.sky_mode.x == 2u {
        return textureSampleLevel(sky_map, sky_sampler, equirect_uv(to_sky_map(dir)), 0.0).rgb
            * frame.sky_scale.x;
    }
    // The atmospheres get the night glow (0 by day, M12 task 10).
    if frame.sky_mode.x == 1u {
        let uv = nishita_uv(dir, frame.sun.xyz);
        return (textureSampleLevel(sky_map, sky_sampler, uv, 0.0).rgb + frame.night.rgb)
            * frame.sky_scale.x;
    }
    return (preetham_radiance(dir) + frame.night.rgb) * frame.sky_scale.x;
}

// ---- Night sky (M12 task 10; mirror of aktis_render::sky::moon) ----

// The moon's texture seen in unit direction `dir` (linear, premultiplied by its alpha), 0
// outside its square sprite. The sprite faces the viewer with its top towards the zenith.
fn moon_seen(dir: vec3<f32>) -> vec3<f32> {
    let l = frame.light.xyz;
    let c = dot(dir, l);
    if c <= 0.0 || frame.moon.w <= 0.0 {
        return vec3<f32>(0.0);
    }
    // Sprite axes: right (horizontal) and up, both perpendicular to the moon direction.
    var right = cross(l, vec3<f32>(0.0, 1.0, 0.0));
    if dot(right, right) < 1e-8 {
        right = vec3<f32>(1.0, 0.0, 0.0);
    }
    right = normalize(right);
    let up = cross(right, l);
    // Gnomonic coordinates on the plane tangent to the sky at the moon, -1..1 across it.
    let p = dir / c;
    let xy = vec2<f32>(dot(p, right), dot(p, up)) / frame.moon.w;
    if abs(xy.x) >= 1.0 || abs(xy.y) >= 1.0 {
        return vec3<f32>(0.0);
    }
    let size = textureDimensions(moon_tex);
    let uv = vec2<f32>(xy.x * 0.5 + 0.5, 0.5 - xy.y * 0.5);
    let texel = min(vec2<u32>(uv * vec2<f32>(size)), size - vec2<u32>(1u));
    let t = textureLoad(moon_tex, texel, 0);
    return t.rgb * t.a * frame.moon.rgb;
}

// Hash of three integers to 0..1 (for the stars).
fn hash3(c: vec3<i32>) -> f32 {
    let h = pcg_hash(bitcast<u32>(c.x) ^ pcg_hash(bitcast<u32>(c.y) ^ pcg_hash(bitcast<u32>(c.z))));
    return f32(h) / 4294967295.0;
}

// Cells per unit along each axis of the star grid: about 0.19° per cell on the sky.
const STAR_CELLS: f32 = 300.0;
// Chance that a cell the sphere passes through holds a star (a few thousand above the
// horizon).
const STAR_CHANCE: f32 = 0.004;
// Angular radius of a star, in cells (each sits in its cell's middle 60 %, so it never spills
// into a neighbour).
const STAR_RADIUS: f32 = 0.18;
// Peak radiance of the brightest star at Stars 1 (aktis_render::sky::moon::STAR_RADIANCE).
const STAR_RADIANCE: f32 = 0.03;

// Procedural stars seen in unit direction `dir`, × the night's star brightness: the sphere is
// cut by a 3D grid; a hashed few of its cells hold a small round star of random brightness
// and a slight colour. They fade towards the horizon and are fixed to the world.
fn stars_seen(dir: vec3<f32>) -> vec3<f32> {
    if frame.night.w <= 0.0 || dir.y <= 0.0 {
        return vec3<f32>(0.0);
    }
    let g = dir * STAR_CELLS;
    let cell = vec3<i32>(floor(g));
    if hash3(cell) >= STAR_CHANCE {
        return vec3<f32>(0.0);
    }
    let jitter = vec3<f32>(hash3(cell + vec3<i32>(17, 0, 0)), hash3(cell + vec3<i32>(0, 31, 0)),
        hash3(cell + vec3<i32>(0, 0, 47)));
    let star = normalize(vec3<f32>(cell) + vec3<f32>(0.2) + 0.6 * jitter);
    let r = STAR_RADIUS / STAR_CELLS;
    let d = length(dir - star);
    if d >= r {
        return vec3<f32>(0.0);
    }
    let shade = hash3(cell + vec3<i32>(5, 9, 13));
    let brightness = pow(hash3(cell + vec3<i32>(3, 7, 11)), 3.0);
    // From slightly orange to slightly blue.
    let tint = mix(vec3<f32>(1.0, 0.85, 0.7), vec3<f32>(0.75, 0.85, 1.0), shade);
    let horizon = smoothstep(0.0, 0.15, dir.y);
    return tint * (brightness * STAR_RADIANCE * frame.night.w * horizon);
}

// Preetham sky radiance in unit direction `dir` (no sun disk, sky intensity not applied).
fn preetham_radiance(dir: vec3<f32>) -> vec3<f32> {
    let d = above_horizon(dir);
    let gamma = acos(clamp(dot(d, frame.sun.xyz), -1.0, 1.0));
    let cg = cos(gamma);
    let f = (vec3<f32>(1.0) + frame.perez_a.xyz * exp(frame.perez_b.xyz / d.y))
        * (vec3<f32>(1.0) + frame.perez_c.xyz * exp(frame.perez_d.xyz * gamma)
            + frame.perez_e.xyz * cg * cg);
    return xyy_to_linear_srgb(frame.zenith.xyz * f);
}

// A direction towards a uniformly chosen point of the sun disk (the sun direction itself for
// a point sun).
fn sample_sun_dir() -> vec3<f32> {
    let cos_radius = frame.sun_light.w;
    let s = frame.light.xyz;
    if cos_radius >= 1.0 {
        return s;
    }
    let cos_t = 1.0 - rand() * (1.0 - cos_radius);
    let sin_t = sqrt(max(0.0, 1.0 - cos_t * cos_t));
    let phi = 2.0 * PI * rand();
    let sign = select(-1.0, 1.0, s.z >= 0.0);
    let a = -1.0 / (sign + s.z);
    let b = s.x * s.y * a;
    let t = vec3<f32>(1.0 + sign * s.x * s.x * a, sign * b, -sign * s.x);
    let bt = vec3<f32>(b, sign + s.y * s.y * a, -s.y);
    return normalize(t * (sin_t * cos(phi)) + bt * (sin_t * sin(phi)) + s * cos_t);
}

// ---- Normal mapping (mirror of aktis_pt::shading) ----

// Smallest dot(shading normal, towards viewer) a normal map may leave.
const MIN_VIEW_COS: f32 = 0.01;

struct TangentFrame {
    t: vec3<f32>,
    b: vec3<f32>,
    n: vec3<f32>,
}

// Directions of increasing u (t) and v (b, down the texture) on a quad, and its front normal.
fn tangent_frame(q: Quad) -> TangentFrame {
    let a = quad_a(q);
    let b = quad_b(q);
    let uv_a = unpack2x16snorm(q.uv_a);
    let uv_b = unpack2x16snorm(q.uv_b);
    let n = normalize(cross(a, b));
    let det = uv_a.x * uv_b.y - uv_b.x * uv_a.y;
    if abs(det) < 1e-12 {
        // Degenerate UVs: any frame around n (same basis as cosine_dir).
        let sign = select(-1.0, 1.0, n.z >= 0.0);
        let k = -1.0 / (sign + n.z);
        let m = n.x * n.y * k;
        return TangentFrame(vec3<f32>(1.0 + sign * n.x * n.x * k, sign * m, -sign * n.x),
            vec3<f32>(m, sign + n.y * n.y * k, -n.y), n);
    }
    let dp_du = (a * uv_b.y - b * uv_a.y) / det;
    let dp_dv = (b * uv_a.x - a * uv_b.x) / det;
    let t = normalize(dp_du - n * dot(n, dp_du));
    let side = cross(n, t);
    return TangentFrame(t, select(-side, side, dot(side, dp_dv) >= 0.0), n);
}

// Decoded LabPBR normal (DirectX: +x = +u, +y = +v) from an `_n` texel.
fn decode_normal(texel: vec4<f32>) -> vec3<f32> {
    var xy = texel.xy * 2.0 - vec2<f32>(1.0);
    let len2 = dot(xy, xy);
    if len2 > 1.0 {
        xy = xy / sqrt(len2);
    }
    return vec3<f32>(xy, sqrt(max(0.0, 1.0 - dot(xy, xy))));
}

// Shading normal: the map normal in the quad's frame, mirrored through the surface on its back
// side, pulled towards the viewer if it faces away. `geometric` faces the ray's side.
fn shading_normal(f: TangentFrame, m: vec3<f32>, geometric: vec3<f32>, to_viewer: vec3<f32>)
    -> vec3<f32> {
    var s = f.t * m.x + f.b * m.y + f.n * m.z;
    let len = length(s);
    if len == 0.0 {
        return geometric;
    }
    s = s / len;
    if dot(geometric, f.n) < 0.0 {
        s = s - f.n * (2.0 * dot(s, f.n));
    }
    let facing = dot(s, to_viewer);
    if facing < MIN_VIEW_COS {
        s = normalize(s + to_viewer * (MIN_VIEW_COS - facing));
    }
    return s;
}

// ---- Materials (mirror of aktis_pt::brdf, ADR 0010) ----

const ALPHA_MIN: f32 = 0.002;
const SPEC_P_MIN: f32 = 0.05;
const SPEC_P_MAX: f32 = 0.95;
const REFL_NONE: u32 = 0u;
const REFL_DIELECTRIC: u32 = 1u;
const REFL_CONDUCTOR: u32 = 2u;
const REFL_ALBEDO_METAL: u32 = 3u;
// A metalness override (M14): F0 between the dielectric's and the albedo, diffuse × (1 − m).
const REFL_BLEND: u32 = 4u;

// LabPBR 1.3 hard-coded metals (_s green 230–237): refractive index n and extinction k.
const METAL_N = array<vec3<f32>, 8>(
    vec3<f32>(2.9114, 2.9497, 2.5845), vec3<f32>(0.18299, 0.42108, 1.3734),
    vec3<f32>(1.3456, 0.96521, 0.61722), vec3<f32>(3.1071, 3.1812, 2.3230),
    vec3<f32>(0.27105, 0.67693, 1.3164), vec3<f32>(1.9100, 1.8300, 1.4400),
    vec3<f32>(2.3757, 2.0847, 1.8453), vec3<f32>(0.15943, 0.14512, 0.13547));
const METAL_K = array<vec3<f32>, 8>(
    vec3<f32>(3.0893, 2.9318, 2.7670), vec3<f32>(3.4242, 2.3459, 1.7704),
    vec3<f32>(7.4746, 6.3995, 5.3031), vec3<f32>(3.3314, 3.3291, 3.1350),
    vec3<f32>(3.6092, 2.6248, 2.2921), vec3<f32>(3.5100, 3.4000, 3.1800),
    vec3<f32>(4.2655, 3.7153, 3.1365), vec3<f32>(3.9291, 3.1900, 2.3808));

struct Material {
    albedo: vec3<f32>,
    alpha: f32,
    kind: u32,
    f0: f32,
    n: vec3<f32>,
    k: vec3<f32>,
    // REFL_BLEND: metalness 0–1.
    metal: f32,
}

fn lambert(albedo: vec3<f32>) -> Material {
    return Material(albedo, 1.0, REFL_NONE, 0.0, vec3<f32>(0.0), vec3<f32>(0.0), 0.0);
}

// F0 of a dielectric with index of refraction `ior` (against air).
fn ior_f0(ior: f32) -> f32 {
    let r = (ior - 1.0) / (ior + 1.0);
    return r * r;
}

// Whether material entry `i` changes the reflection (smoothness, metalness or ior set).
fn mat_shapes_brdf(i: u32) -> bool {
    let a = mat_a(i);
    return i != 0u && (a.y >= 0.0 || a.z >= 0.0 || a.w >= 0.0);
}

// `m` with the reflection fields of material entry `i` applied (aktis_pt::brdf::
// Material::with_override): a Lambert surface becomes a dielectric (F0 0.04, rough);
// smoothness sets alpha, ior sets a dielectric's F0, metalness makes it REFL_BLEND.
fn apply_override(m: Material, i: u32) -> Material {
    let a = mat_a(i);
    var r = m;
    if !mat_shapes_brdf(i) {
        return r;
    }
    if r.kind == REFL_NONE {
        r.kind = REFL_DIELECTRIC;
        r.f0 = 0.04;
    }
    if a.y >= 0.0 {
        r.alpha = max((1.0 - a.y) * (1.0 - a.y), ALPHA_MIN);
    }
    if a.z >= 0.0 {
        if r.kind != REFL_DIELECTRIC {
            r.f0 = 0.04;
        }
        r.kind = REFL_BLEND;
        r.metal = a.z;
    }
    if a.w >= 0.0 && (r.kind == REFL_DIELECTRIC || r.kind == REFL_BLEND) {
        r.f0 = ior_f0(a.w);
    }
    return r;
}

// Material from the albedo and a LabPBR `_s` texel (unorm values).
fn material_from(albedo: vec3<f32>, s: vec4<f32>) -> Material {
    let smoothness = s.r;
    var m = lambert(albedo);
    m.alpha = max((1.0 - smoothness) * (1.0 - smoothness), ALPHA_MIN);
    let g = u32(round(s.g * 255.0));
    if g == 0u {
        m.kind = REFL_NONE;
    } else if g <= 229u {
        m.kind = REFL_DIELECTRIC;
        m.f0 = f32(g) / 255.0;
    } else if g <= 237u {
        m.kind = REFL_CONDUCTOR;
        m.n = METAL_N[g - 230u];
        m.k = METAL_K[g - 230u];
    } else {
        m.kind = REFL_ALBEDO_METAL;
    }
    return m;
}

// Emission 0–1 of a LabPBR `_s` texel: alpha 0–254 → 0–1, 255 = none (spec 1.3).
fn map_emission(s: vec4<f32>) -> f32 {
    let a = round(s.a * 255.0);
    if a >= 255.0 {
        return 0.0;
    }
    return a / 254.0;
}

// Subsurface scattering 0–1 of a LabPBR `_s` texel: blue 65–255 → 0–1, 0–64 is porosity.
fn labpbr_sss(s: vec4<f32>) -> f32 {
    let b = round(s.b * 255.0);
    if b < 65.0 {
        return 0.0;
    }
    return (b - 65.0) / 190.0;
}

fn schlick(f0: f32, c: f32) -> f32 {
    return f0 + (1.0 - f0) * pow(1.0 - clamp(c, 0.0, 1.0), 5.0);
}

fn schlick_rgb(f0: vec3<f32>, c: f32) -> vec3<f32> {
    return f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - clamp(c, 0.0, 1.0), 5.0);
}

// Exact unpolarized conductor Fresnel per channel.
fn fresnel_conductor(n: vec3<f32>, k: vec3<f32>, cos_theta: f32) -> vec3<f32> {
    let c = clamp(cos_theta, 0.0, 1.0);
    let c2 = c * c;
    let s2 = 1.0 - c2;
    let t0 = n * n - k * k - vec3<f32>(s2);
    let a2b2 = sqrt(t0 * t0 + 4.0 * n * n * k * k);
    let t1 = a2b2 + vec3<f32>(c2);
    let a = sqrt(max(0.5 * (a2b2 + t0), vec3<f32>(0.0)));
    let t2 = 2.0 * c * a;
    let rs = (t1 - t2) / (t1 + t2);
    let t3 = c2 * a2b2 + vec3<f32>(s2 * s2);
    let t4 = t2 * s2;
    let rp = rs * (t3 - t4) / (t3 + t4);
    return 0.5 * (rp + rs);
}

fn ggx_d(cos_h: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    let d = cos_h * cos_h * (a2 - 1.0) + 1.0;
    return a2 / (PI * d * d);
}

fn smith_visibility(cos_v: f32, cos_l: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    let gv = cos_l * sqrt(cos_v * cos_v * (1.0 - a2) + a2);
    let gl = cos_v * sqrt(cos_l * cos_l * (1.0 - a2) + a2);
    return 0.5 / (gv + gl);
}

fn smith_g1(c: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    return 2.0 * c / (c + sqrt(a2 + (1.0 - a2) * c * c));
}

fn specular_probability(m: Material, cos_v: f32) -> f32 {
    if m.kind == REFL_NONE {
        return 0.0;
    }
    if m.kind == REFL_DIELECTRIC {
        return clamp(schlick(m.f0, cos_v), SPEC_P_MIN, SPEC_P_MAX);
    }
    if m.kind == REFL_BLEND {
        return mix(clamp(schlick(m.f0, cos_v), SPEC_P_MIN, SPEC_P_MAX), 1.0, m.metal);
    }
    return 1.0;
}

fn fresnel(m: Material, c: f32) -> vec3<f32> {
    if m.kind == REFL_DIELECTRIC {
        return vec3<f32>(schlick(m.f0, c));
    }
    if m.kind == REFL_CONDUCTOR {
        return fresnel_conductor(m.n, m.k, c) * m.albedo;
    }
    if m.kind == REFL_ALBEDO_METAL {
        return schlick_rgb(m.albedo, c);
    }
    if m.kind == REFL_BLEND {
        return mix(vec3<f32>(schlick(m.f0, c)), schlick_rgb(m.albedo, c), m.metal);
    }
    return vec3<f32>(0.0);
}

// BRDF × cos(n, l); directions point away from the surface.
fn brdf_eval(m: Material, n: vec3<f32>, v: vec3<f32>, l: vec3<f32>) -> vec3<f32> {
    let cos_v = dot(n, v);
    let cos_l = dot(n, l);
    if cos_v <= 0.0 || cos_l <= 0.0 {
        return vec3<f32>(0.0);
    }
    var diffuse = vec3<f32>(0.0);
    if m.kind == REFL_NONE {
        diffuse = m.albedo / PI;
    } else if m.kind == REFL_DIELECTRIC {
        diffuse = m.albedo / PI * (1.0 - schlick(m.f0, cos_v)) * (1.0 - schlick(m.f0, cos_l));
    } else if m.kind == REFL_BLEND {
        diffuse = m.albedo / PI * (1.0 - m.metal) * (1.0 - schlick(m.f0, cos_v))
            * (1.0 - schlick(m.f0, cos_l));
    }
    var specular = vec3<f32>(0.0);
    if m.kind != REFL_NONE {
        let h = normalize(v + l);
        specular = ggx_d(max(dot(n, h), 0.0), m.alpha) * smith_visibility(cos_v, cos_l, m.alpha)
            * fresnel(m, max(dot(v, h), 0.0));
    }
    return (diffuse + specular) * cos_l;
}

// Solid-angle density of brdf_sample choosing l.
fn brdf_pdf(m: Material, n: vec3<f32>, v: vec3<f32>, l: vec3<f32>) -> f32 {
    let cos_v = dot(n, v);
    let cos_l = dot(n, l);
    if cos_v <= 0.0 || cos_l <= 0.0 {
        return 0.0;
    }
    let p = specular_probability(m, cos_v);
    var specular = 0.0;
    if p > 0.0 {
        let h = normalize(v + l);
        specular = ggx_d(max(dot(n, h), 0.0), m.alpha) * smith_g1(cos_v, m.alpha) / (4.0 * cos_v);
    }
    return p * specular + (1.0 - p) * cos_l / PI;
}

// GGX visible normal in the local frame (z = normal), Heitz 2018.
fn sample_vndf(v: vec3<f32>, alpha: f32, u1: f32, u2: f32) -> vec3<f32> {
    let vh = normalize(vec3<f32>(alpha * v.x, alpha * v.y, v.z));
    let lensq = vh.x * vh.x + vh.y * vh.y;
    var t1 = vec3<f32>(1.0, 0.0, 0.0);
    if lensq > 0.0 {
        t1 = vec3<f32>(-vh.y, vh.x, 0.0) / sqrt(lensq);
    }
    let t2 = cross(vh, t1);
    let r = sqrt(u1);
    let phi = 2.0 * PI * u2;
    let p1 = r * cos(phi);
    let s = 0.5 * (1.0 + vh.z);
    let p2 = (1.0 - s) * sqrt(max(0.0, 1.0 - p1 * p1)) + s * r * sin(phi);
    let nh = t1 * p1 + t2 * p2 + vh * sqrt(max(0.0, 1.0 - p1 * p1 - p2 * p2));
    return normalize(vec3<f32>(alpha * nh.x, alpha * nh.y, max(nh.z, 0.0)));
}

// A direction from the material's lobes; w = 0 if it points below the surface.
fn brdf_sample(m: Material, n: vec3<f32>, v: vec3<f32>) -> vec4<f32> {
    let cos_v = dot(n, v);
    if cos_v <= 0.0 {
        return vec4<f32>(0.0);
    }
    let u0 = rand();
    let u1 = rand();
    let u2 = rand();
    // Orthonormal basis around n (Duff et al.).
    let sign = select(-1.0, 1.0, n.z >= 0.0);
    let ka = -1.0 / (sign + n.z);
    let kb = n.x * n.y * ka;
    let t = vec3<f32>(1.0 + sign * n.x * n.x * ka, sign * kb, -sign * n.x);
    let b = vec3<f32>(kb, sign + n.y * n.y * ka, -n.y);
    var l: vec3<f32>;
    if u0 < specular_probability(m, cos_v) {
        let hl = sample_vndf(vec3<f32>(dot(v, t), dot(v, b), cos_v), m.alpha, u1, u2);
        let h = t * hl.x + b * hl.y + n * hl.z;
        l = 2.0 * dot(v, h) * h - v;
    } else {
        let r = sqrt(u1);
        let phi = 2.0 * PI * u2;
        l = t * (r * cos(phi)) + b * (r * sin(phi)) + n * sqrt(max(0.0, 1.0 - u1));
    }
    if dot(n, l) <= 0.0 {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(normalize(l), 1.0);
}

// Power-heuristic MIS weight of density a against b.
fn power_heuristic(a: f32, b: f32) -> f32 {
    let a2 = a * a;
    let b2 = b * b;
    if a2 + b2 > 0.0 {
        return a2 / (a2 + b2);
    }
    return 0.0;
}

// Translucent layers a ray may pass through before it gives up (glass walls, water).
const MAX_PASS_THROUGH: u32 = 16u;
// Radiance of an emissive surface at light level 15, times its albedo.
const EMISSION_RADIANCE: f32 = 4.0;

// Surface colour of a hit: rgb = texture (level 0) × tint, linear; a = texture alpha.
fn hit_color(q: Quad, h: Hit) -> vec4<f32> {
    let tint = srgb_to_linear(unpack4x8unorm(q.color).rgb);
    let tex = sample_quad(q, h.uv, 0.0);
    return vec4<f32>(tex.rgb * tint, tex.a);
}

fn is_translucent(q: Quad) -> bool {
    return ((q.layer >> 16u) & 3u) == PASS_TRANSLUCENT;
}

// ---- Fog (mirror of aktis_render::fog, ADR 0013) ----

fn fog_on() -> bool {
    return frame.fog.x > 0.0 || frame.fog_color.w > 0.0;
}

// Number of fog layers in use (M12 task 9).
fn fog_layer_count() -> u32 {
    return u32(frame.fog_color.w);
}

// Extinction per block at height `y` of the height fog: density · e^(−k (y − base)).
fn fog_extinction(y: f32) -> f32 {
    return frame.fog.x * exp(clamp(-frame.fog.y * (y - frame.fog.z), -80.0, 80.0));
}

// The height fog's optical depth along `t` blocks from height `y0` with vertical direction
// `dy`; `t` ≥ BIG/2 means to infinity (finite only going up; BIG otherwise).
fn fog_height_depth(y0: f32, dy: f32, t: f32) -> f32 {
    let s0 = fog_extinction(y0);
    if s0 <= 0.0 {
        return 0.0;
    }
    let a = frame.fog.y * dy;
    if t >= 0.5 * BIG {
        if a > 0.0 {
            return s0 / a;
        }
        return BIG;
    }
    let x = a * t;
    if abs(x) < 1e-4 {
        return s0 * t * (1.0 - 0.5 * x);
    }
    return s0 * (1.0 - exp(clamp(-x, -80.0, 80.0))) / a;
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

// erf(b) − erf(a) without cancellation near ±1 (mirror of aktis_render::fog::erf_diff).
fn erf_diff(a: f32, b: f32) -> f32 {
    if a >= 0.0 && b >= 0.0 {
        return erfc(a) - erfc(b);
    }
    if a <= 0.0 && b <= 0.0 {
        return erfc(-b) - erfc(-a);
    }
    return erfc(a) - erfc(b);
}

// Extinction of layer `l` (height, thickness, density) at height `y`.
fn fog_layer_extinction(l: vec4<f32>, y: f32) -> f32 {
    let u = (y - l.x) / l.y;
    return l.z * exp(-min(u * u, 80.0));
}

// Optical depth of layer `l` (mirror of LayerModel::optical_depth); `t` ≥ BIG/2 = infinity.
fn fog_layer_depth(l: vec4<f32>, y0: f32, dy: f32, t: f32) -> f32 {
    let w = l.y;
    let u0 = (y0 - l.x) / w;
    if t >= 0.5 * BIG {
        if abs(dy) < 1e-8 {
            return select(0.0, BIG, fog_layer_extinction(l, y0) > 0.0);
        }
        let rest = select(erfc(-u0), erfc(u0), dy > 0.0);
        return l.z * w / abs(dy) * 0.8862269 * rest;
    }
    if abs(dy * t) < 0.01 * w {
        let mid = fog_layer_extinction(l, y0 + 0.5 * dy * t);
        return t / 6.0 * (fog_layer_extinction(l, y0) + 4.0 * mid
            + fog_layer_extinction(l, y0 + dy * t));
    }
    let u1 = (y0 + dy * t - l.x) / w;
    return max(l.z * w / dy * 0.8862269 * erf_diff(u0, u1), 0.0);
}

// Optical depth of all the fog (height fog and layers) along `t` blocks from height `y0` with
// vertical direction `dy`; `t` ≥ BIG/2 means to infinity.
fn fog_depth(y0: f32, dy: f32, t: f32) -> f32 {
    var d = fog_height_depth(y0, dy, t);
    for (var i = 0u; i < fog_layer_count(); i++) {
        d += fog_layer_depth(frame.fog_layers[i], y0, dy, t);
    }
    return min(d, BIG);
}

// Free-flight distance for uniform `u` (P(t > s) = fog transmittance over s); BIG if the
// ray gets through the fog. The height fog alone: closed form (as before layers); with
// layers: doubling then bisection on fog_depth (mirror of FogModel::sample_distance).
fn fog_sample_distance(y0: f32, dy: f32, u: f32) -> f32 {
    let tau = -log(max(1.0 - u, 1e-12));
    if fog_layer_count() == 0u {
        let s0 = fog_extinction(y0);
        if s0 <= 0.0 {
            return BIG;
        }
        let a = frame.fog.y * dy;
        if abs(a) < 1e-6 {
            return tau / s0;
        }
        let x = tau * a / s0;
        if x >= 1.0 {
            return BIG;
        }
        return -log(1.0 - x) / a;
    }
    if fog_depth(y0, dy, BIG) <= tau {
        return BIG;
    }
    var hi = 1.0;
    for (var i = 0u; i < 64u; i++) {
        if fog_depth(y0, dy, hi) >= tau {
            break;
        }
        hi *= 2.0;
    }
    var lo = 0.0;
    for (var i = 0u; i < 32u; i++) {
        let mid = 0.5 * (lo + hi);
        if fog_depth(y0, dy, mid) < tau {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    return 0.5 * (lo + hi);
}

// Henyey–Greenstein phase function for the cosine between travel and scattered direction.
fn hg_phase(cos_theta: f32, g: f32) -> f32 {
    let g2 = g * g;
    let d = max(1.0 + g2 - 2.0 * g * cos_theta, 1e-6);
    return (1.0 - g2) / (4.0 * PI * d * sqrt(d));
}

// A direction scattered from `dir` by the HG phase function.
fn hg_sample(dir: vec3<f32>, g: f32) -> vec3<f32> {
    let u = rand();
    var c = 1.0 - 2.0 * u;
    if abs(g) >= 1e-3 {
        let s = (1.0 - g * g) / (1.0 - g + 2.0 * g * u);
        c = clamp((1.0 + g * g - s * s) / (2.0 * g), -1.0, 1.0);
    }
    let sin_t = sqrt(max(0.0, 1.0 - c * c));
    let phi = 2.0 * PI * rand();
    let sign = select(-1.0, 1.0, dir.z >= 0.0);
    let ka = -1.0 / (sign + dir.z);
    let kb = dir.x * dir.y * ka;
    let t = vec3<f32>(1.0 + sign * dir.x * dir.x * ka, sign * kb, -sign * dir.x);
    let b = vec3<f32>(kb, sign + dir.y * dir.y * ka, -dir.y);
    return normalize(t * (sin_t * cos(phi)) + b * (sin_t * sin(phi)) + dir * c);
}

// ---- Water (mirror of aktis_pt::water, ADR 0013) ----

const WATER_IOR: f32 = 1.33;
// Henyey–Greenstein anisotropy of murky water's scattering (M13 task 4): mostly forward.
const WATER_G: f32 = 0.7;

// The medium a ray travels in: air, or water (or refractive glass, `glass`, M14 task 2)
// with absorption coefficient `sigma` (per block). Murk scatters in water only.
struct Medium {
    inside: bool,
    sigma: vec3<f32>,
    glass: bool,
}

fn air() -> Medium {
    return Medium(false, vec3<f32>(0.0), false);
}

// The medium inside refractive glass entered through a texel of colour `c`: the colour
// (clear texels: none) brightened by up to the transmissivity cap so its brightest channel
// stays at most 1, taken on after 1 block.
fn glass_medium(c: vec4<f32>) -> Medium {
    var col = select(c.rgb, vec3<f32>(1.0), c.a < 0.5 / 255.0);
    let peak = max(col.x, max(col.y, col.z));
    col = min(col * min(frame.config3.y, 1.0 / max(peak, 1e-4)), vec3<f32>(1.0));
    return Medium(true, -log(max(col, vec3<f32>(1e-4))), true);
}

// Index of refraction of refractive material entry `i`.
fn glass_ior(i: u32) -> f32 {
    let n = mat_a(i).w;
    return select(GLASS_IOR, n, n >= 1.0);
}

// Water surface quads: the still or flowing water texture's layer (`frame.lights.y`,
// `frame.water_misc.x` = layer + 1, 0 without) in the translucent pass, and far water and
// water-plane faces (FAR_WATER_BIT).
fn is_water(q: Quad) -> bool {
    if (q.layer & FAR_WATER_BIT) != 0u {
        return true;
    }
    if !is_translucent(q) || (q.layer & FLAT_BIT) != 0u {
        return false;
    }
    let layer = (q.layer & 0xffffu) + 1u;
    return (frame.lights.y != 0u && layer == frame.lights.y)
        || (frame.water_misc.x != 0u && layer == frame.water_misc.x);
}

// Whether the scene has water anywhere (detail water quads or the water plane).
fn has_water() -> bool {
    return frame.lights.y != 0u || frame.water_misc.x != 0u || frame.water_misc.z != 0u;
}

// Colour of the water behind quad `q` (linear): the custom colour, or its tint (the biome's
// water colour; the water plane carries the plains colour).
fn water_color(q: Quad) -> vec3<f32> {
    if frame.water_misc.w != 0u {
        return frame.water_color.rgb;
    }
    return srgb_to_linear(unpack4x8unorm(q.color).rgb);
}

// Absorption coefficient of the water behind quad `q`: −ln(colour) / clarity.
fn water_sigma(q: Quad) -> vec3<f32> {
    return -log(max(water_color(q), vec3<f32>(1e-4))) / frame.water.x;
}

// Extinction inside water (absorption + murk's scattering), per block.
fn water_extinction(m: Medium) -> vec3<f32> {
    if m.glass {
        return m.sigma;
    }
    return m.sigma + vec3<f32>(frame.water.y);
}

// Murky water's scattering colour: the water colour, recovered from the absorption.
fn water_albedo(m: Medium) -> vec3<f32> {
    return exp(-m.sigma * frame.water.x);
}

fn waves_on() -> bool {
    return frame.waves.x > 0.0;
}

fn frame_waves() -> WaveParams {
    return WaveParams(frame.waves.x, frame.waves.y, frame.waves.z, i32(frame.waves.w),
        frame.wave_frac.xy, frame.wave_cell.xy);
}

// The wavy normal of a water surface at `p` with flat normal `nf` (facing the ray): horizontal
// surfaces (tops seen from above or below, also sloped ones) are tilted by the waves' slope;
// sides keep `nf`. Falls back to `nf` where the tilted normal would turn a reflection or
// refraction to the wrong side of the surface.
fn water_normal(p: vec3<f32>, nf: vec3<f32>, rd: vec3<f32>, eta: f32) -> vec3<f32> {
    if !waves_on() || abs(nf.y) <= 0.5 {
        return nf;
    }
    let s = wave_slope(p.xz, frame_waves());
    let ns = normalize(nf + sign(nf.y) * vec3<f32>(-s.x, 0.0, -s.y));
    if dot(rd, ns) >= 0.0 || dot(reflect(rd, ns), nf) <= 0.0 {
        return nf;
    }
    let t = refract(rd, ns, eta);
    if dot(t, t) > 0.0 && dot(t, nf) >= 0.0 {
        return nf;
    }
    return ns;
}

// Unpolarized Fresnel reflectance of a smooth dielectric interface: `cos_i` on the incoming
// side, `eta` = n_incident / n_transmitted; 1 for total internal reflection.
fn fresnel_dielectric(cos_i: f32, eta: f32) -> f32 {
    let c = clamp(cos_i, 0.0, 1.0);
    let sin_t2 = eta * eta * (1.0 - c * c);
    if sin_t2 >= 1.0 {
        return 1.0;
    }
    let cos_t = sqrt(1.0 - sin_t2);
    let rs = (eta * c - cos_t) / (eta * c + cos_t);
    let rp = (c - eta * cos_t) / (c + eta * cos_t);
    return 0.5 * (rs * rs + rp * rp);
}

// Whether the camera at `origin` is under water: the first water surface straight above it
// is seen from its back (inside) before any opaque surface. Glass and other translucent
// layers are skipped.
fn camera_medium(origin: vec3<f32>) -> Medium {
    var m = air();
    if !has_water() {
        return m;
    }
    var t_min = 0.0;
    for (var i = 0u; i < MAX_PASS_THROUGH; i++) {
        let h = trace_scene(origin, vec3<f32>(0.0, 1.0, 0.0), t_min, BIG, true);
        if !h.found {
            return m;
        }
        let q = hit_quad(h);
        if is_water(q) {
            if !h.front {
                m = Medium(true, water_sigma(q), false);
            }
            return m;
        }
        if !is_translucent(q) {
            return m;
        }
        t_min = h.t + tie_epsilon(h.t);
    }
    return m;
}

// ---- Clouds (M12 task 8; mirror of aktis_render::sky::clouds::CloudLayer::march) ----

// Albedo of the cloud boxes' white diffuse surface (CLOUD_ALBEDO).
const CLOUD_ALBEDO: f32 = 0.9;
// Most columns one ray walks (MAX_STEPS).
const CLOUD_STEPS: u32 = 512u;

fn clouds_on() -> bool {
    return frame.clouds.w > 0.5;
}

// Whether column `c` (texel coordinates, unwrapped) holds a box: cloud in the repeating map
// and its centre within reach of the camera.
fn cloud_is_box(c: vec2<i32>) -> bool {
    let centre = frame.cloud_grid.xy + (vec2<f32>(c) + vec2<f32>(0.5)) * frame.clouds.z;
    if distance(centre, frame.eye.xz) > frame.cloud_grid.z {
        return false;
    }
    let size = vec2<i32>(textureDimensions(cloud_map));
    let w = ((c % size) + size) % size;
    return textureLoad(cloud_map, vec2<u32>(w), 0).r > 0.5;
}

struct CloudHit {
    // Distance to the box the ray stopped at (< 0: none).
    t: f32,
    // The face it entered, facing the ray.
    n: vec3<f32>,
    // Shadow mode: the light let through, (1 − alpha) per box entered.
    trans: f32,
}

// Walks `ro + t·rd` (t < t_max) through the cloud layer's columns. Path rays (`shadow`
// false) stop at a box they enter with probability alpha (else pass through it); shadow rays
// multiply (1 − alpha) per box instead (the smooth expected value).
fn cloud_march(ro: vec3<f32>, rd: vec3<f32>, t_max: f32, shadow: bool) -> CloudHit {
    var out = CloudHit(-1.0, vec3<f32>(0.0), 1.0);
    let y0 = frame.clouds.x;
    let y1 = y0 + frame.clouds.y;
    let cell = frame.clouds.z;
    var t0 = 0.0;
    var t1 = t_max;
    if abs(rd.y) < 1e-8 {
        if ro.y < y0 || ro.y > y1 {
            return out;
        }
    } else {
        let ta = (y0 - ro.y) / rd.y;
        let tb = (y1 - ro.y) / rd.y;
        t0 = max(t0, min(ta, tb));
        t1 = min(t1, max(ta, tb));
    }
    let along = length(rd.xz);
    if along > 1e-8 {
        let start = distance(ro.xz, frame.eye.xz);
        t1 = min(t1, (frame.cloud_grid.z + start + 2.0 * cell) / along);
    }
    if t0 >= t1 {
        return out;
    }
    let from_outside = t0 > 0.0;
    var normal = vec3<f32>(0.0, -sign(rd.y), 0.0);
    let p = ro + rd * t0;
    let local = (p.xz - frame.cloud_grid.xy) / cell;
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
    var t = t0;
    var inside = !from_outside && cloud_is_box(column);
    for (var i = 0u; i < CLOUD_STEPS; i++) {
        let solid = cloud_is_box(column);
        if solid && !inside {
            if shadow {
                out.trans *= 1.0 - frame.cloud_grid.w;
                if out.trans < 1e-4 {
                    out.trans = 0.0;
                    return out;
                }
            } else if rand() < frame.cloud_grid.w {
                out.t = t;
                out.n = normal;
                return out;
            }
        }
        inside = solid;
        if t_next.x < t_next.y {
            t = t_next.x;
            if t >= t1 {
                break;
            }
            column.x += step.x;
            t_next.x += delta.x;
            normal = vec3<f32>(-f32(step.x), 0.0, 0.0);
        } else {
            t = t_next.y;
            if t >= t1 {
                break;
            }
            column.y += step.y;
            t_next.y += delta.y;
            normal = vec3<f32>(0.0, 0.0, -f32(step.y));
        }
    }
    return out;
}

// Light the clouds let through along a shadow ray (1 without clouds).
fn cloud_transmittance(ro: vec3<f32>, rd: vec3<f32>, t_max: f32) -> f32 {
    if !clouds_on() {
        return 1.0;
    }
    return cloud_march(ro, rd, t_max, true).trans;
}

// Fraction of light (per channel) that reaches `origin` from direction `dir` unblocked,
// starting in `medium`: 0 at the first opaque or cutout surface; each translucent layer lets
// (1 − alpha) × its colour through (the expected value of the path rays' random choice, so
// shadows are smooth); a water surface lets 1 − Fresnel through, unbent (no caustics), water
// absorbs along the way (Beer–Lambert), and so does the fog in the air (light shafts).
fn transmittance(origin: vec3<f32>, dir: vec3<f32>, medium: Medium) -> vec3<f32> {
    return transmittance_to(origin, dir, BIG, medium, false);
}

// `transmittance` for the sun (and moon): with the high-quality sun mode (M14 task 6) water
// and refractive glass block it, as refracted paths that reach the disk count it instead.
fn sun_transmittance(origin: vec3<f32>, dir: vec3<f32>, medium: Medium) -> vec3<f32> {
    return transmittance_to(origin, dir, BIG, medium, frame.config2.x == 2u);
}

// Like `transmittance`, for surfaces closer than `t_max` only (shadow rays to a light).
// `caustic`: water and refractive glass block the ray instead of letting it through
// unbent. Refractive glass otherwise acts like water (1 − Fresnel through each surface,
// absorption inside), its texels' alpha like a translucent layer's.
fn transmittance_to(origin: vec3<f32>, dir: vec3<f32>, t_max: f32, medium: Medium,
                    caustic: bool) -> vec3<f32> {
    var t = vec3<f32>(1.0);
    var t_min = 0.0;
    var m = medium;
    var outer = air();
    var last = 0.0;
    for (var i = 0u; i < MAX_PASS_THROUGH; i++) {
        let h = trace_scene(origin, dir, t_min, t_max, true);
        if !h.found {
            if m.inside {
                if t_max >= BIG {
                    return vec3<f32>(0.0);
                }
                t *= exp(-water_extinction(m) * (t_max - last));
            } else {
                if fog_on() {
                    t *= exp(-fog_depth(origin.y + dir.y * last, dir.y,
                        select(t_max - last, BIG, t_max >= BIG)));
                }
                // Above the world: the cloud layer's shadow (M12 task 8).
                t *= cloud_transmittance(origin, dir, t_max);
            }
            return t;
        }
        if m.inside {
            t *= exp(-water_extinction(m) * (h.t - last));
        } else if fog_on() {
            t *= exp(-fog_depth(origin.y + dir.y * last, dir.y, h.t - last));
        }
        let q = hit_quad(h);
        let mi = material_index(h.quad);
        if is_water(q) {
            if caustic {
                return vec3<f32>(0.0);
            }
            let nq = normalize(cross(quad_a(q), quad_b(q)));
            let entering = dot(dir, nq) < 0.0;
            let eta = select(WATER_IOR, 1.0 / WATER_IOR, entering);
            t *= 1.0 - fresnel_dielectric(abs(dot(dir, nq)), eta);
            if entering {
                m = Medium(true, water_sigma(q), false);
            } else {
                m = air();
            }
        } else if mat_refractive(mi) && frame.config2.y != 0u {
            let c = hit_color(q, h);
            if caustic && c.a < 1.0 {
                return vec3<f32>(0.0);
            }
            let nq = normalize(cross(quad_a(q), quad_b(q)));
            let entering = dot(dir, nq) < 0.0;
            let ior = glass_ior(mi);
            let eta = select(ior, 1.0 / ior, entering);
            t *= (1.0 - c.a) * (1.0 - fresnel_dielectric(abs(dot(dir, nq)), eta));
            if entering {
                outer = m;
                m = glass_medium(c);
            } else if m.glass {
                m = outer;
            }
        } else if is_translucent(q) {
            let c = hit_color(q, h);
            t *= (1.0 - c.a) * c.rgb;
        } else {
            return vec3<f32>(0.0);
        }
        if max(t.x, max(t.y, t.z)) < 1e-4 {
            return vec3<f32>(0.0);
        }
        last = h.t;
        t_min = h.t + tie_epsilon(h.t);
    }
    return vec3<f32>(0.0);
}

// ---- Glowing quads as lights (mirror of aktis_pt::lights, ADR 0012, ADR 0029) ----

// Chance of picking from the light grid's cell list (lights::GRID_SHARE) and the cells
// around a light block's own cell that list it (GRID_REACH).
const GRID_SHARE: f32 = 0.9;
const GRID_REACH: f32 = 1.0;
// Far lights (M22 task 6): the quad record of a far light block (lights::FAR_LIGHT) and the
// far grid's cell size (lights::FAR_CELL).
const FAR_LIGHT: u32 = 0xffffffffu;
const FAR_CELL: f32 = 16.0;

// The last scattering point a light sample was taken from (for the MIS density when a
// bounce from there hits a glowing quad).
var<private> last_p: vec3<f32>;

fn block_power(b: u32) -> f32 {
    return bitcast<f32>(lights[2u * b].z);
}

fn block_centre(b: u32) -> vec3<f32> {
    let r = lights[2u * b + 1u];
    return vec3<f32>(bitcast<f32>(r.x), bitcast<f32>(r.y), bitcast<f32>(r.z));
}

// The light-grid cell holding `p` if it has a list, else −1 (LightSet::listed_cell).
fn light_cell(p: vec3<f32>) -> i32 {
    let s = frame.light_grid.w;
    if s <= 0.0 {
        return -1;
    }
    let c = floor((p - frame.light_grid.xyz) / s);
    let d = vec3<f32>(frame.light_dims.xyz);
    if any(c < vec3<f32>(0.0)) || any(c >= d) {
        return -1;
    }
    let ci = vec3<u32>(c);
    let index = ci.x + frame.light_dims.x * (ci.y + frame.light_dims.y * ci.z);
    if lights[frame.light_layout.y + index].y == 0u {
        return -1;
    }
    return i32(index);
}

// The far-grid cell holding `p` if it has a list, else −1 (LightSet::listed_far_cell).
fn far_light_cell(p: vec3<f32>) -> i32 {
    if frame.far_light_misc.x == 0u {
        return -1;
    }
    let g = frame.far_light_grid;
    let c = floor((p.xz - vec2<f32>(f32(g.x), f32(g.y))) / FAR_CELL);
    if any(c < vec2<f32>(0.0)) || any(c >= vec2<f32>(f32(g.z), f32(g.w))) {
        return -1;
    }
    let ci = vec2<u32>(c);
    let index = ci.x + u32(g.z) * ci.y;
    if lights[frame.far_light_misc.x + index].y == 0u {
        return -1;
    }
    return i32(index);
}

// Probability of picking light block `b` from a point in light-grid `cell` and far-grid
// `fcell` (−1: no list), LightSet::block_pmf: GRID_SHARE split between the lists there.
fn block_pmf(b: u32, cell: i32, fcell: i32) -> f32 {
    let global = block_power(b) / frame.params.y;
    let lists = select(0.0, 1.0, cell >= 0) + select(0.0, 1.0, fcell >= 0);
    if lists == 0.0 {
        return global;
    }
    let far_block = b >= frame.far_light_misc.y;
    let centre = block_centre(b);
    var listed = 0.0;
    if cell >= 0 && !far_block {
        let index = u32(cell);
        let record = lights[frame.light_layout.y + index];
        let dx = frame.light_dims.x;
        let dy = frame.light_dims.y;
        let c = vec3<f32>(vec3<u32>(index % dx, (index / dx) % dy, index / (dx * dy)));
        let s = frame.light_grid.w;
        let bc = floor((centre - frame.light_grid.xyz) / s);
        let gap = abs(bc - c);
        if max(gap.x, max(gap.y, gap.z)) <= GRID_REACH {
            let cell_centre = frame.light_grid.xyz + (c + 0.5) * s;
            let d = centre - cell_centre;
            let half = s * 0.5;
            listed = block_power(b) / max(dot(d, d), half * half) / bitcast<f32>(record.z);
        }
    }
    if fcell >= 0 && far_block {
        let index = u32(fcell);
        let record = lights[frame.far_light_misc.x + index];
        let g = frame.far_light_grid;
        let c = vec2<f32>(f32(index % u32(g.z)), f32(index / u32(g.z)));
        let corner = vec2<f32>(f32(g.x), f32(g.y));
        let bc = floor((centre.xz - corner) / FAR_CELL);
        let gap = abs(bc - c);
        if max(gap.x, gap.y) <= GRID_REACH {
            let d = centre.xz - (corner + (c + 0.5) * FAR_CELL);
            let half = FAR_CELL * 0.5;
            listed = block_power(b) / max(dot(d, d), half * half) / bitcast<f32>(record.z);
        }
    }
    return GRID_SHARE / lists * listed + (1.0 - GRID_SHARE) * global;
}

// Picks a light block from a point in `cell` and `fcell` (LightSet::pick_block): three
// random numbers.
fn pick_block(cell: i32, fcell: i32) -> u32 {
    let u_choice = rand();
    let u_bucket = rand();
    let u_coin = rand();
    if (cell >= 0 || fcell >= 0) && u_choice < GRID_SHARE {
        var use_far = fcell >= 0;
        if cell >= 0 && fcell >= 0 {
            use_far = u_choice >= GRID_SHARE * 0.5;
        }
        var record = vec4<u32>(0u);
        if use_far {
            record = lights[frame.far_light_misc.x + u32(fcell)];
        } else {
            record = lights[frame.light_layout.y + u32(cell)];
        }
        let e = lights[record.x + min(u32(u_bucket * f32(record.y)), record.y - 1u)];
        if u_coin < bitcast<f32>(e.y) {
            return e.x;
        }
        return lights[e.z].x;
    }
    let n = frame.lights.x;
    let i = min(u32(u_bucket * f32(n)), n - 1u);
    if u_coin < bitcast<f32>(lights[2u * i].w) {
        return i;
    }
    return lights[2u * i + 1u].w;
}

// Record index of a quad of light block `b` picked by share with `u` (LightSet::pick_quad).
fn pick_quad(b: u32, u: f32) -> u32 {
    let block = lights[2u * b];
    let first = frame.light_layout.x + block.x;
    for (var k = 0u; k + 1u < block.y; k++) {
        if u < bitcast<f32>(lights[first + k].z) {
            return first + k;
        }
    }
    return first + block.y - 1u;
}

fn quad_area(q: Quad) -> f32 {
    let full = length(cross(quad_a(q), quad_b(q)));
    return select(full, full * 0.5, (q.layer & TRIANGLE_BIT) != 0u);
}

// Solid-angle density of the light sampling choosing a point of quad `qi` at distance
// `dist` under `cos_light` (between the quad's normal and the direction, either side), from
// the last scattering point (`last_p`): the block's pick probability there (× the quad's
// share in mode one; 1 per quad in mode all) × d² / (area · |cos|).
// 0 when light sampling is off or the quad isn't a light.
fn light_pdf(qi: u32, q: Quad, dist: f32, cos_light: f32) -> f32 {
    var info = quad_info(qi);
    let fl = far_light_of(qi, q);
    if fl != 0u {
        // Mode all samples the near quads only: far lights are found by bounces alone.
        if frame.lights.w == 3u {
            return 0.0;
        }
        info = vec2<u32>(fl << 8u, bitcast<u32>(1.0));
    }
    let c = abs(cos_light);
    if frame.lights.x == 0u || (info.x >> 8u) == 0u || c <= 1e-6 || frame.params.y <= 0.0 {
        return 0.0;
    }
    let b = (info.x >> 8u) - 1u;
    var pmf = 1.0;
    if frame.lights.w != 3u {
        pmf = block_pmf(b, light_cell(last_p), far_light_cell(last_p));
        if frame.lights.w == 1u {
            pmf *= bitcast<f32>(info.y);
        }
    }
    return pmf * dist * dist / (quad_area(q) * c);
}

// Light block + 1 of a far hit's glowing top face (M22 task 6), else 0.
fn far_light_of(qi: u32, q: Quad) -> u32 {
    if qi != FAR_QUAD || (q.layer & FLAT_BIT) == 0u || (q.layer & FAR_WATER_BIT) != 0u
        || ((q.color >> 24u) & 7u) != 1u {
        return 0u;
    }
    return q.uv_a;
}

// The top face of far light block `b` from its quad record `r` (FAR_LIGHT, side, 1,
// column), as far_cell would hit it.
fn far_light_quad(b: u32, r: vec4<u32>) -> Quad {
    let s = bitcast<f32>(r.y);
    let o = block_centre(b) - vec3<f32>(0.5 * s, 0.0, 0.5 * s);
    let texel = far[frame.far_misc.y + FAR_COLUMN_WORDS * r.w + 1u];
    return Quad(o.x, o.y, o.z, 0.0, 0.0, s, s, 0.0, 0.0, texel, b + 1u, 0u, FLAT_BIT,
        0xffffffu | (9u << 24u));
}

// Emission 0–1 (× block light strength) of quad `qi` at a texel with `_s` texel `spec`:
// the override's if set, else the brighter of the light level and (with PBR) the map.
fn quad_emission(qi: u32, q: Quad, spec: vec4<f32>) -> f32 {
    // A far light's emission is its power over its area (the override's or its level's).
    let fl = far_light_of(qi, q);
    if fl != 0u {
        return block_power(fl - 1u) / quad_area(q) * frame.config3.x;
    }
    var e = f32(q.color >> 28u) / 15.0;
    if frame.config.w != 0u {
        e = max(e, map_emission(spec));
    }
    let mi = material_index(qi);
    if mi != 0u && mat_a(mi).x >= 0.0 {
        e = mat_a(mi).x;
    }
    return e * frame.config3.x;
}

// Radiance a glowing quad emits at `uv` (both sides): albedo × quad_emission ×
// EMISSION_RADIANCE, as a path that hits it counts it. A translucent quad is a surface (and
// glows) only with probability alpha, so its expected emission is × alpha.
fn emitted(qi: u32, q: Quad, uv: vec2<f32>) -> vec3<f32> {
    let tint = srgb_to_linear(unpack4x8unorm(q.color).rgb);
    let tex = sample_quad(q, uv, 0.0);
    var spec = DEFAULT_SPECULAR;
    if frame.config.w != 0u {
        spec = sample_specular_map(q, uv, 0.0);
    }
    var le = tex.rgb * tint * (quad_emission(qi, q, spec) * EMISSION_RADIANCE);
    if is_translucent(q) {
        le *= tex.a;
    }
    return le;
}

// A shading point for the light samples: `p` the point offset to the side the ray came
// from, `n`/`ng` shading and geometric normals facing that side, `v` towards the viewer,
// `sss` the share of diffuse light the surface lets through to its back (M14 task 3: back-
// side samples start from `p` moved through the surface). `fog_scatter`: a scattering
// point in the fog (no surface: the HG phase function replaces the BRDF, `n`/`ng` ignored).
struct Shading {
    p: vec3<f32>,
    n: vec3<f32>,
    ng: vec3<f32>,
    v: vec3<f32>,
    mat: Material,
    use_pbr: bool,
    sss: f32,
    fog_scatter: bool,
}

// The surface's scattering towards `l` (BSDF × cos) and its sampling density: the BRDF ×
// (1 − sss) in front, sss × albedo / π × |cos| behind (thin diffuse transmission), or the
// phase function in fog.
fn shading_bsdf(s: Shading, l: vec3<f32>) -> vec4<f32> {
    if s.fog_scatter {
        let ph = hg_phase(dot(-s.v, l), frame.fog.w);
        return vec4<f32>(vec3<f32>(ph), ph);
    }
    let cos_g = dot(s.ng, l);
    if cos_g < 0.0 {
        if s.sss <= 0.0 {
            return vec4<f32>(0.0);
        }
        let c = -cos_g;
        return vec4<f32>(s.mat.albedo * (s.sss * c / PI), s.sss * c / PI);
    }
    let n_dot_l = dot(s.n, l);
    if n_dot_l <= 0.0 || cos_g <= 0.0 {
        return vec4<f32>(0.0);
    }
    let k = 1.0 - s.sss;
    if s.use_pbr {
        return vec4<f32>(brdf_eval(s.mat, s.n, s.v, l) * k, brdf_pdf(s.mat, s.n, s.v, l) * k);
    }
    return vec4<f32>(s.mat.albedo * (n_dot_l / PI) * k, n_dot_l / PI * k);
}

// Where a shadow ray towards `l` starts: `p`, or through the surface for back-side light.
fn shadow_origin(s: Shading, l: vec3<f32>) -> vec3<f32> {
    if !s.fog_scatter && dot(s.ng, l) < 0.0 {
        return s.p - s.ng * (2.0 * RAY_OFFSET);
    }
    return s.p;
}

// One light sample on quad `qi`, picked with probability `pmf`: a point uniformly on it,
// f · cos · L_e · T / pdf × the power-heuristic MIS weight against the BSDF's density (1
// at the path's last vertex). Texels the alpha test removes give nothing.
fn light_sample(qi: u32, q: Quad, pmf: f32, s: Shading, last: bool, medium: Medium)
    -> vec3<f32> {
    var ab = vec2<f32>(rand(), rand());
    // Triangles: fold the far half of the parallelogram back onto the triangle.
    if (q.layer & TRIANGLE_BIT) != 0u && ab.x + ab.y > 1.0 {
        ab = vec2<f32>(1.0) - ab;
    }
    let point = quad_origin(q) + quad_a(q) * ab.x + quad_b(q) * ab.y;
    // A light the clip box removes doesn't shine.
    if clipped(q, point) {
        return vec3<f32>(0.0);
    }
    let to_light = point - s.p;
    let dist = length(to_light);
    if dist <= 1e-4 {
        return vec3<f32>(0.0);
    }
    let l = to_light / dist;
    let fp = shading_bsdf(s, l);
    if fp.w <= 0.0 {
        return vec3<f32>(0.0);
    }
    let uv = quad_uv(q, ab);
    if !accept(q, uv, 0.0) {
        return vec3<f32>(0.0);
    }
    let c = abs(dot(normalize(cross(quad_a(q), quad_b(q))), l));
    if c <= 1e-6 {
        return vec3<f32>(0.0);
    }
    let pdf = pmf * dist * dist / (quad_area(q) * c);
    if pdf <= 0.0 {
        return vec3<f32>(0.0);
    }
    // Stop just short of the light so its own surface doesn't shadow it.
    let t = transmittance_to(shadow_origin(s, l), l, dist - max(1e-3, dist * 1e-4), medium,
        false);
    if max(t.x, max(t.y, t.z)) <= 0.0 {
        return vec3<f32>(0.0);
    }
    var w = 1.0;
    if !last {
        w = power_heuristic(pdf, fp.w);
    }
    return fp.xyz * emitted(qi, q, uv) * t * (w / pdf);
}

// A light sample on the quad of light block `b` with quad record `r` (a quad index, or a far
// light's FAR_LIGHT record), picked with probability `pmf`.
fn record_sample(b: u32, r: vec4<u32>, pmf: f32, s: Shading, last: bool, medium: Medium)
    -> vec3<f32> {
    if r.x == FAR_LIGHT {
        return light_sample(FAR_QUAD, far_light_quad(b, r), pmf, s, last, medium);
    }
    return light_sample(r.x, quads[r.x], pmf, s, last, medium);
}

// Next event estimation for the glowing quads at shading point `s`, by the light mode:
// one (a block from the light grid, one of its quads by share), one block (every quad of
// the picked block) or all (every light quad). Records `last_p` for the hit side's MIS.
fn sample_lights(s: Shading, last: bool, medium: Medium) -> vec3<f32> {
    last_p = s.p;
    let mode = frame.lights.w;
    var sum = vec3<f32>(0.0);
    if mode == 3u {
        let first = frame.light_layout.x;
        // The near quads only (far lights are left to bounces in this mode).
        for (var k = 0u; k < frame.light_layout.w; k++) {
            let qi = lights[first + k].x;
            sum += light_sample(qi, quads[qi], 1.0, s, last, medium);
        }
        return sum;
    }
    let cell = light_cell(s.p);
    let fcell = far_light_cell(s.p);
    let b = pick_block(cell, fcell);
    let pmf = block_pmf(b, cell, fcell);
    if mode == 2u {
        let block = lights[2u * b];
        let first = frame.light_layout.x + block.x;
        for (var k = 0u; k < block.y; k++) {
            sum += record_sample(b, lights[first + k], pmf, s, last, medium);
        }
        return sum;
    }
    let r = lights[pick_quad(b, rand())];
    var share = 1.0;
    if r.x != FAR_LIGHT {
        share = bitcast<f32>(r.y);
    }
    return record_sample(b, r, pmf * share, s, last, medium);
}

// Denoiser features of the current path sample (see path_radiance).
var<private> feature_albedo: vec3<f32>;
var<private> feature_normal: vec3<f32>;
// Coverage of the current path sample (M12 task 5): 0 when the camera ray reached the sky
// without scattering (transparent background), else 1. Accumulated in the normal feature's w.
var<private> path_alpha: f32;
// Render passes (M15 tasks 3–4): the path's radiance split by light source (sun and moon,
// sky, glowing blocks; they add up to the radiance), the glow seen at the first hit, and the
// distance from the camera to the first scattering point (−1: none).
var<private> group_sun: vec3<f32>;
var<private> group_sky: vec3<f32>;
var<private> group_block: vec3<f32>;
var<private> group_emission: vec3<f32>;
var<private> path_depth: f32;

fn to_sun(c: vec3<f32>) -> vec3<f32> {
    group_sun += c;
    return c;
}

fn to_sky(c: vec3<f32>) -> vec3<f32> {
    group_sky += c;
    return c;
}

fn to_block(c: vec3<f32>) -> vec3<f32> {
    group_block += c;
    return c;
}

// Block light, also counted as emission when seen before the first bounce.
fn to_block_seen(c: vec3<f32>, seen: bool) -> vec3<f32> {
    if seen {
        group_emission += c;
    }
    return to_block(c);
}

// Reflectance at normal incidence, for the albedo feature: the diffuse colour, or a
// conductor's F0 (OIDN's advice for metals).
fn feature_reflectance(m: Material) -> vec3<f32> {
    if m.kind == REFL_CONDUCTOR {
        return fresnel_conductor(m.n, m.k, 1.0) * m.albedo;
    }
    return m.albedo;
}

// One path sample:
// - camera ray, jittered (in main);
// - water surface (ADR 0013): reflect with the Fresnel probability, else refract (Snell),
//   switching between air and water; inside water the throughput is absorbed (Beer–Lambert);
//   not a bounce. Light found after a refraction since the last bounce isn't counted again
//   (the shadow rays cross water unbent and already count it); after reflections only, it is;
// - translucent hit: with probability alpha a diffuse surface, else the ray passes straight
//   through, filtered by the surface colour (no refraction; not a bounce);
// - surface: emission (light level × albedo, counted on every hit since emissive blocks
//   with LabPBR maps the brighter of the light level and the `_s` map's emission; after a
//   bounce weighted by MIS against the light sampling below); the sun via a shadow ray
//   towards a random point of its
//   disk (soft shadows, attenuated by translucent layers); then a bounce with Russian
//   roulette: cosine-weighted (Lambert) without LabPBR maps, else sampled from the material's
//   lobes, with the sun's light samples and BRDF samples that reach the disk combined by MIS;
//   glowing quads: one shadow ray to a point on a light picked by power, MIS with bounces;
//   Lighting uses the shading normal (normal map); offsets and the "above the surface" tests
//   use the geometric normal;
// - fog (in the air): free-flight distance sampling; an event before the next surface scatters
//   (× fog colour) with the HG phase function: sun and light samples, then a phase-sampled
//   bounce (MIS like a BRDF); shadow rays are attenuated by the fog's optical depth;
// - miss: Preetham sky; rays that haven't bounced yet (camera, or through glass) also see the
//   sun disk, bounce rays don't (the shadow rays already count the sun).
// Both faces of every quad are surfaces.
// Denoiser features (`feature_albedo`, `feature_normal`) come from the first surface the path
// scatters at (translucent layers it passed through tint the albedo, as the colour behind
// them is tinted); a path that leaves to the sky first gets albedo = the tint (1 without
// glass) and normal 0. With `features_only` the path stops there (feature views); the random
// numbers up to that point are the same, so the features equal the path view's.
fn path_radiance(origin: vec3<f32>, dir: vec3<f32>, features_only: bool) -> vec3<f32> {
    var radiance = vec3<f32>(0.0);
    var throughput = vec3<f32>(1.0);
    var ro = origin;
    var rd = dir;
    let sun = frame.sun_light.rgb;
    let has_sun = max(sun.x, max(sun.y, sun.z)) > 0.0;
    // LabPBR materials (normal maps, specular lobes, sun MIS, emission maps) only when the
    // world has maps and the PBR setting is on; otherwise the M2 Lambert integrator below runs
    // unchanged (same random numbers, same images).
    let use_pbr = frame.config.w != 0u;
    // Sun samples and bounces that reach the disk are combined by MIS with PBR and in the
    // importance and high-quality sun modes (M14 task 6); otherwise only shadow rays count.
    let sun_mis = use_pbr || frame.config2.x != 0u;
    // Whether the last bounce's vertex weighted its sun sample by MIS.
    var last_sun_mis = false;
    // Solid-angle density of the sun's light samples (0 for a point sun: no MIS needed).
    var sun_pdf = 0.0;
    if has_sun && frame.sun_light.w < 1.0 {
        sun_pdf = 1.0 / (2.0 * PI * (1.0 - frame.sun_light.w));
    }
    // Density of the last BRDF-sampled bounce direction (for MIS when it hits the sun disk).
    var last_pdf = 0.0;
    var bounce = 0u;
    var passes = 0u;
    var recorded = false;
    // Distance travelled since the last scattering point (through translucent layers), for
    // the light sampling's density when a bounce hits a glowing quad.
    var seg_t = 0.0;
    // Air or water (the camera may start under water), and the specular events since the
    // last bounce (water reflections / refractions).
    var medium = camera_medium(origin);
    // The medium outside the refractive glass the path is in (M14 task 2).
    var outer = air();
    var spec_chain = false;
    var refracted = false;
    feature_albedo = vec3<f32>(1.0);
    feature_normal = vec3<f32>(0.0);
    path_alpha = 1.0;
    group_sun = vec3<f32>(0.0);
    group_sky = vec3<f32>(0.0);
    group_block = vec3<f32>(0.0);
    group_emission = vec3<f32>(0.0);
    path_depth = -1.0;
    loop {
        let h = trace_scene(ro, rd, 0.0, BIG, true);
        // Murky water (M13 task 4): a free-flight distance shorter than the next surface is a
        // scattering event inside the water.
        var water_event = BIG;
        if medium.inside && !medium.glass && frame.water.y > 0.0 {
            let ts = -log(max(1.0 - rand(), 1e-12)) / frame.water.y;
            if ts < select(BIG, h.t, h.found) {
                water_event = ts;
            }
        }
        if medium.inside {
            // Absorbed along the way (all of it if the ray leaves the world under water).
            throughput *= exp(-medium.sigma * min(select(BIG, h.t, h.found), water_event));
        }
        // A cloud box before the next surface (M12 task 8): the ray may stop there.
        var surface_t = select(BIG, h.t, h.found);
        var cloud = CloudHit(-1.0, vec3<f32>(0.0), 1.0);
        if clouds_on() && !medium.inside {
            cloud = cloud_march(ro, rd, surface_t, false);
            if cloud.t >= 0.0 {
                surface_t = cloud.t;
            }
        }
        // Fog in the air: a free-flight distance shorter than the next surface is a scattering
        // event (a "bounce" in the fog: HG phase function instead of a BRDF). Murky water's
        // events (above) scatter the same way with the water's colour and WATER_G.
        var scatter_t = BIG;
        var scatter_albedo = frame.fog_color.rgb;
        var g = frame.fog.w;
        if water_event < BIG {
            scatter_t = water_event;
            scatter_albedo = water_albedo(medium);
            g = WATER_G;
        } else if fog_on() && !medium.inside {
            let ts = fog_sample_distance(ro.y, rd.y, rand());
            if ts < surface_t {
                scatter_t = ts;
            }
        }
        if scatter_t < BIG {
            let p = ro + rd * scatter_t;
            throughput *= scatter_albedo;
            if !recorded {
                recorded = true;
                path_depth = distance(origin, p);
                feature_albedo = clamp(throughput, vec3<f32>(0.0), vec3<f32>(1.0));
                feature_normal = vec3<f32>(0.0);
                if features_only {
                    break;
                }
            }
            if has_sun {
                let l = sample_sun_dir();
                let ph = hg_phase(dot(rd, l), g);
                var w = 1.0;
                if sun_mis && sun_pdf > 0.0 && bounce < frame.config.x {
                    w = power_heuristic(sun_pdf, ph);
                }
                radiance += to_sun(throughput * ph * sun * sun_transmittance(p, l, medium) * w);
            }
            if env_sampling() {
                // Image sky light, weighted against the phase-sampled bounce.
                let es = sample_env();
                if es.w > 0.0 {
                    let ph = hg_phase(dot(rd, es.xyz), g);
                    var w = 1.0;
                    if bounce < frame.config.x {
                        w = power_heuristic(es.w, ph);
                    }
                    radiance += to_sky(throughput * ph * sky_radiance(es.xyz)
                        * transmittance(p, es.xyz, medium) * (w / es.w));
                }
            }
            if frame.lights.x > 0u {
                let last = bounce == frame.config.x;
                radiance += to_block(throughput * sample_lights(Shading(p, rd, rd, -rd,
                    lambert(vec3<f32>(1.0)), false, 0.0, true), last, medium));
            }
            if bounce == frame.config.x {
                break;
            }
            last_sun_mis = sun_mis;
            let nd = hg_sample(rd, g);
            last_pdf = hg_phase(dot(rd, nd), g);
            if bounce + 1u >= frame.config.y {
                let survive = clamp(max(throughput.x, max(throughput.y, throughput.z)), 0.05,
                    0.95);
                if rand() >= survive {
                    break;
                }
                throughput /= survive;
            }
            ro = p;
            rd = nd;
            seg_t = 0.0;
            spec_chain = false;
            refracted = false;
            bounce++;
            continue;
        }
        if cloud.t >= 0.0 {
            // A cloud box's white diffuse surface: Lambert with the sun, image-sky and glowing
            // quad samples a surface gets, then a cosine-sampled bounce.
            let n = cloud.n;
            let p = ro + rd * cloud.t + n * RAY_OFFSET;
            let albedo = vec3<f32>(CLOUD_ALBEDO);
            if !recorded {
                recorded = true;
                path_depth = distance(origin, ro + rd * cloud.t);
                feature_albedo = clamp(throughput * albedo, vec3<f32>(0.0), vec3<f32>(1.0));
                feature_normal = n;
                if features_only {
                    break;
                }
            }
            if has_sun {
                let l = sample_sun_dir();
                let c = dot(n, l);
                if c > 0.0 {
                    var w = 1.0;
                    if sun_mis && sun_pdf > 0.0 && bounce < frame.config.x {
                        w = power_heuristic(sun_pdf, c / PI);
                    }
                    radiance += to_sun(throughput * albedo / PI * c * sun
                        * sun_transmittance(p, l, medium) * w);
                }
            }
            if env_sampling() {
                let es = sample_env();
                let c = dot(n, es.xyz);
                if es.w > 0.0 && c > 0.0 {
                    var w = 1.0;
                    if bounce < frame.config.x {
                        w = power_heuristic(es.w, c / PI);
                    }
                    radiance += to_sky(throughput * albedo / PI * c * sky_radiance(es.xyz)
                        * transmittance(p, es.xyz, medium) * (w / es.w));
                }
            }
            if frame.lights.x > 0u {
                let last = bounce == frame.config.x;
                radiance += to_block(throughput * sample_lights(Shading(p, n, n, -rd, lambert(albedo),
                    false, 0.0, false), last, medium));
            }
            if bounce == frame.config.x {
                break;
            }
            last_sun_mis = sun_mis;
            let nd = cosine_dir(n);
            last_pdf = max(dot(n, nd), 0.0) / PI;
            throughput *= albedo;
            if bounce + 1u >= frame.config.y {
                let survive = clamp(max(throughput.x, max(throughput.y, throughput.z)), 0.05,
                    0.95);
                if rand() >= survive {
                    break;
                }
                throughput /= survive;
            }
            ro = p;
            rd = nd;
            seg_t = 0.0;
            spec_chain = false;
            refracted = false;
            bounce++;
            continue;
        }
        if !h.found {
            if !recorded {
                feature_albedo = clamp(throughput, vec3<f32>(0.0), vec3<f32>(1.0));
            }
            if bounce == 0u && frame.sky_mode.y != 0u {
                // Transparent background: nothing behind, alpha 0 (fog scattering before
                // this point made it 1, so the mean is 1 − the fog's transmittance).
                path_alpha = 0.0;
                break;
            }
            var sky = sky_radiance(rd);
            if env_sampling() && bounce > 0u {
                // Also reached by the image sky's light samples: weighted against them. After
                // water since the last bounce: reflected, no sample takes that path (counts);
                // refracted, the unbent samples counted it (as for the sun disk).
                if spec_chain {
                    sky *= select(1.0, 0.0, refracted);
                } else {
                    sky *= power_heuristic(last_pdf, env_pdf(rd));
                }
            }
            let in_disk = dot(rd, frame.light.xyz) >= frame.sun_light.w;
            // The sun disk and the moon belong to the sun's light group, the rest to the sky's
            // (M15 task 4).
            var disk = vec3<f32>(0.0);
            if bounce == 0u {
                // Seen directly (M12 task 6): the seen multipliers, not the lighting ones.
                // At night the moon's texture and the stars (M12 task 10).
                sky *= frame.sky_scale.y;
                if frame.light.w > 0.5 {
                    disk = moon_seen(rd);
                    sky += stars_seen(rd);
                } else if in_disk {
                    disk = frame.sun_disk.rgb * frame.sky_scale.z;
                }
            } else if spec_chain {
                // Reflected off water or glass after a bounce: no shadow ray takes that path,
                // count it. Refracted: the shadow rays (unbent) counted it already, except in
                // the high-quality sun mode, where they stop at water and glass (caustics).
                if in_disk && (!refracted || frame.config2.x == 2u) {
                    disk = frame.sun_disk.rgb;
                }
            } else if last_sun_mis && in_disk && sun_pdf > 0.0 {
                // A BRDF-sampled bounce found the sun: weighted against the sun's own samples.
                disk = frame.sun_disk.rgb * power_heuristic(last_pdf, sun_pdf);
            }
            radiance += to_sky(throughput * sky) + to_sun(throughput * disk);
            break;
        }
        let q = hit_quad(h);
        if is_water(q) && passes < MAX_PASS_THROUGH {
            passes++;
            var nf = normalize(cross(quad_a(q), quad_b(q)));
            let entering = dot(rd, nf) < 0.0;
            if !entering {
                nf = -nf;
            }
            let eta = select(WATER_IOR, 1.0 / WATER_IOR, entering);
            let hit_p = ro + rd * h.t;
            seg_t += h.t;
            spec_chain = true;
            // Waves tilt the normal the path reflects and refracts about (M13 task 1); offsets
            // keep using the flat one.
            let ns = water_normal(hit_p, nf, rd, eta);
            let refr = refract(rd, ns, eta);
            if rand() < fresnel_dielectric(-dot(rd, ns), eta) || dot(refr, refr) == 0.0 {
                rd = reflect(rd, ns);
                ro = hit_p + nf * RAY_OFFSET;
            } else {
                rd = normalize(refr);
                ro = hit_p - nf * RAY_OFFSET;
                refracted = true;
                if entering {
                    medium = Medium(true, water_sigma(q), false);
                } else {
                    medium = air();
                }
            }
            continue;
        }
        let c = hit_color(q, h);
        let mi = material_index(h.quad);
        let glass = mat_refractive(mi) && frame.config2.y != 0u;
        if glass && passes < MAX_PASS_THROUGH && rand() >= c.a {
            // Refractive glass (M14 task 2): a clear texel is a smooth dielectric surface,
            // like water; inside, the glass's tint absorbs. Not a bounce.
            passes++;
            var nf = normalize(cross(quad_a(q), quad_b(q)));
            let entering = dot(rd, nf) < 0.0;
            if !entering {
                nf = -nf;
            }
            let ior = glass_ior(mi);
            let eta = select(ior, 1.0 / ior, entering);
            let hit_p = ro + rd * h.t;
            seg_t += h.t;
            spec_chain = true;
            let refr = refract(rd, nf, eta);
            if rand() < fresnel_dielectric(-dot(rd, nf), eta) || dot(refr, refr) == 0.0 {
                rd = reflect(rd, nf);
                ro = hit_p + nf * RAY_OFFSET;
            } else {
                rd = normalize(refr);
                ro = hit_p - nf * RAY_OFFSET;
                refracted = true;
                if entering {
                    outer = medium;
                    medium = glass_medium(c);
                } else if medium.glass {
                    medium = outer;
                }
            }
            continue;
        }
        if !glass && is_translucent(q) && passes < MAX_PASS_THROUGH && rand() >= c.a {
            throughput *= c.rgb;
            ro = ro + rd * (h.t + RAY_OFFSET);
            seg_t += h.t + RAY_OFFSET;
            passes++;
            continue;
        }
        let albedo = c.rgb;
        // LabPBR `_s` texel of the hit (the default, no emission, without PBR).
        var spec = DEFAULT_SPECULAR;
        if use_pbr {
            spec = sample_specular_map(q, h.uv, 0.0);
        }
        // The block's light level or the map's emission, whichever is brighter, or the
        // override's; × the block light strength.
        let emission = quad_emission(h.quad, q, spec);
        // After a bounce, a glowing quad that light sampling could have chosen is weighted
        // against that strategy (power heuristic).
        var emission_weight = 1.0;
        if bounce > 0u && emission > 0.0 {
            if spec_chain {
                // Through water: refracted paths were counted by the (unbent) light samples;
                // reflected ones can't be, so they count fully.
                if refracted && frame.lights.x > 0u {
                    emission_weight = 0.0;
                }
            } else {
                let lp = light_pdf(h.quad, q, seg_t + h.t,
                    dot(normalize(cross(quad_a(q), quad_b(q))), rd));
                if lp > 0.0 {
                    emission_weight = power_heuristic(last_pdf, lp);
                }
            }
        }
        radiance += to_block_seen(throughput * albedo * (emission * EMISSION_RADIANCE) * emission_weight, bounce == 0u);

        // Geometric normal on the ray's side: ray offsets and what's above the surface.
        var ng = normalize(cross(quad_a(q), quad_b(q)));
        if dot(ng, rd) > 0.0 {
            ng = -ng;
        }
        // Shading normal and material: from the LabPBR maps when the world has them.
        var n = ng;
        var mat = lambert(albedo);
        if use_pbr {
            let m = decode_normal(sample_normal_map(q, h.uv, 0.0));
            n = shading_normal(tangent_frame(q), m, ng, -rd);
            mat = material_from(albedo, spec);
        }
        // Material overrides (M14 task 1): the BRDF code also runs without PBR for quads
        // whose override sets smoothness, metalness or ior.
        let mat_pbr = use_pbr || mat_shapes_brdf(mi);
        mat = apply_override(mat, mi);
        // Subsurface scattering (M14 task 3): the override's, else the LabPBR SSS channel.
        var sss = 0.0;
        if use_pbr {
            sss = labpbr_sss(spec);
        }
        if mi != 0u && mat_b(mi).y >= 0.0 {
            sss = mat_b(mi).y;
        }
        let sh = Shading(ro + rd * h.t + ng * RAY_OFFSET, n, ng, -rd, mat, mat_pbr, sss, false);
        if !recorded {
            recorded = true;
            path_depth = distance(origin, ro + rd * h.t);
            feature_albedo = clamp(throughput * feature_reflectance(mat), vec3<f32>(0.0),
                vec3<f32>(1.0));
            feature_normal = n;
            if features_only {
                break;
            }
        }
        let v = -rd;
        let p = sh.p;
        if has_sun {
            let l = sample_sun_dir();
            // Light from below the geometric surface reaches it only through subsurface
            // scattering, whatever the normal map says.
            let fp = shading_bsdf(sh, l);
            if fp.w > 0.0 {
                var w = 1.0;
                if (sun_mis || mat_pbr) && sun_pdf > 0.0 && bounce < frame.config.x {
                    w = power_heuristic(sun_pdf, fp.w);
                }
                radiance += to_sun(throughput * fp.xyz * sun
                    * sun_transmittance(shadow_origin(sh, l), l, medium) * w);
            }
        }
        if env_sampling() {
            // Image sky light (M12 task 2), weighted against the BRDF-sampled bounce (full
            // weight at the last vertex, which doesn't bounce).
            let es = sample_env();
            let l = es.xyz;
            if es.w > 0.0 {
                let fp = shading_bsdf(sh, l);
                if fp.w > 0.0 {
                    var w = 1.0;
                    if bounce < frame.config.x {
                        w = power_heuristic(es.w, fp.w);
                    }
                    radiance += to_sky(throughput * fp.xyz * sky_radiance(l)
                        * transmittance(shadow_origin(sh, l), l, medium) * (w / es.w));
                }
            }
        }
        if frame.lights.x > 0u {
            let last = bounce == frame.config.x;
            radiance += to_block(throughput * sample_lights(sh, last, medium));
        }
        if bounce == frame.config.x {
            break;
        }
        // Subsurface: with probability sss the bounce leaves through the back (diffuse).
        var back = false;
        if sss > 0.0 {
            back = rand() < sss;
        }
        if back {
            // (sss · albedo / π · cos) / (sss · cos / π) = albedo.
            throughput *= albedo;
        } else if mat_pbr {
            // BRDF sampling: specular (GGX visible normals) or diffuse lobe.
            let s = brdf_sample(mat, n, v);
            if s.w == 0.0 {
                break;
            }
            let pdf = brdf_pdf(mat, n, v, s.xyz);
            if pdf <= 0.0 {
                break;
            }
            throughput *= brdf_eval(mat, n, v, s.xyz) / pdf;
            last_pdf = pdf * (1.0 - sss);
            rd = s.xyz;
        } else {
            // Lambertian BRDF (albedo / π) × cos / cosine pdf (cos / π) = albedo.
            throughput *= albedo;
        }
        if bounce + 1u >= frame.config.y {
            let survive = clamp(max(throughput.x, max(throughput.y, throughput.z)), 0.05, 0.95);
            if rand() >= survive {
                break;
            }
            throughput /= survive;
        }
        ro = p;
        seg_t = 0.0;
        spec_chain = false;
        refracted = false;
        if back {
            ro = p - ng * (2.0 * RAY_OFFSET);
            rd = cosine_dir(-ng);
            last_pdf = sss * max(dot(-ng, rd), 0.0) / PI;
        } else {
            if !mat_pbr {
                rd = cosine_dir(n);
                last_pdf = max(dot(n, rd), 0.0) / PI * (1.0 - sss);
            }
            // A bounce around a tilted shading normal can point into the surface: absorbed.
            if dot(rd, ng) <= 0.0 {
                break;
            }
        }
        last_sun_mis = sun_mis || mat_pbr;
        bounce++;
    }
    return radiance;
}

// A light group's sample made safe like the radiance: NaNs dropped, clamped to 10⁶.
fn clean(c: vec3<f32>) -> vec3<f32> {
    return min(select(c, vec3<f32>(0.0), c != c), vec3<f32>(1e6));
}

// Rec. 709 luminance (`aktis_pt::adaptive::luminance`).
fn luminance(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// Adaptive sampling (M15 task 7): whether a pixel needs no more samples, from its beauty sums
// and its squared-luminance sum; mirror of `aktis_pt::adaptive::converged`.
const ADAPTIVE_MIN_SAMPLES: f32 = 16.0;
const ADAPTIVE_FLOOR: f32 = 0.01;
fn adaptive_done(beauty: vec4<f32>, stats: vec4<f32>) -> bool {
    let n = beauty.w;
    if n < ADAPTIVE_MIN_SAMPLES {
        return false;
    }
    let mean = luminance(beauty.rgb) / n;
    let variance = max(stats.x / n - mean * mean, 0.0);
    let error = sqrt(variance / n);
    return error < frame.config3.z * max(mean, ADAPTIVE_FLOOR / max(frame.params.x, 1e-6));
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    // `gid`: the pixel in the tile (texture and buffers); `px`: in the whole image.
    let gid = vec2<u32>(id.x, id.y + band.first_row);
    if gid.x >= frame.size.x || gid.y >= band.end_row || gid.y >= frame.size.y {
        return;
    }
    let px = gid + frame.tile.xy;
    if frame.size.w == VIEW_ALBEDO {
        let pixel = vec2<f32>(px) + vec2<f32>(0.5);
        set_camera(false);
        let ray = pinhole_ray(pixel);
        var color = vec3<f32>(0.0);
        if any(ray.dir != vec3<f32>(0.0)) {
            color = albedo(ray.origin, ray.dir);
        }
        textureStore(output, vec2<i32>(gid.xy), vec4<f32>(linear_to_srgb(color), 1.0));
        return;
    }
    if frame.size.w == VIEW_NORMAL_MAP || frame.size.w == VIEW_SPECULAR_MAP {
        // Data, not colour: stored as is (no sRGB encoding), so the output bytes are the
        // map's bytes.
        let pixel = vec2<f32>(px) + vec2<f32>(0.5);
        set_camera(false);
        let ray = pinhole_ray(pixel);
        var data = vec3<f32>(0.0);
        if any(ray.dir != vec3<f32>(0.0)) {
            data = map_view(ray.origin, ray.dir);
        }
        textureStore(output, vec2<i32>(gid.xy), vec4<f32>(data, 1.0));
        return;
    }

    let index = gid.y * frame.size.x + gid.x;
    let layers = frame.passes.x;
    let base = index * layers;
    // Adaptive sampling: a pixel whose noise is low enough gets no more samples.
    let adaptive = frame.config3.z > 0.0 && frame.size.w == VIEW_PATH;
    if adaptive && frame.size.z > 0u
        && adaptive_done(accum[base], accum[base + layers - 1u]) {
        return;
    }
    rng_seed(px.y * frame.tile.z + px.x, frame.size.z + frame.passes.z, frame.lights.z);
    // Jittered position inside the pixel (anti-aliasing).
    let pixel = vec2<f32>(px) + vec2<f32>(rand(), rand());
    let feature_view = frame.size.w != VIEW_PATH;
    set_camera(true);
    let ray = camera_ray(pixel);
    var l = vec3<f32>(0.0);
    if any(ray.dir != vec3<f32>(0.0)) {
        l = path_radiance(ray.origin, ray.dir, feature_view);
    } else {
        // Outside a fisheye's 360° circle: black, with empty denoiser features (and
        // transparent with a transparent background).
        feature_albedo = vec3<f32>(0.0);
        feature_normal = vec3<f32>(0.0);
        path_depth = -1.0;
        path_alpha = select(1.0, 0.0, frame.sky_mode.y != 0u);
    }

    // Denoiser features, accumulated like the radiance (same jitter, so the same pixel filter);
    // the normal's w sums the coverage.
    var albedo_sum = vec4<f32>(feature_albedo, 1.0);
    var normal_sum = vec4<f32>(feature_normal, path_alpha);
    if frame.size.z > 0u {
        albedo_sum += features[2u * index];
        normal_sum += features[2u * index + 1u];
    }
    features[2u * index] = albedo_sum;
    features[2u * index + 1u] = normal_sum;
    if frame.passes.w != 0u {
        let hit = select(0.0, 1.0, path_depth >= 0.0);
        var depth_sum = vec2<f32>(max(path_depth, 0.0) * hit, hit);
        if frame.size.z > 0u {
            depth_sum += depth_feature[index];
        }
        depth_feature[index] = depth_sum;
    }
    if feature_view {
        let albedo_mean = albedo_sum.rgb / albedo_sum.a;
        var shown = linear_to_srgb(albedo_mean);
        if frame.size.w == VIEW_NORMAL_AOV {
            // Data, not colour: x, y, z in −1…1 → 0…1, no sRGB encoding.
            shown = normal_sum.xyz / albedo_sum.a * 0.5 + vec3<f32>(0.5);
        }
        textureStore(output, vec2<i32>(gid.xy), vec4<f32>(shown, 1.0));
        return;
    }
    // Drop NaNs and clamp infinities so one bad sample can't ruin the image (the sun disk's
    // radiance is ~4·10⁴ and must pass). A dropped sample drops its passes too.
    let bad = any(l != l);
    l = select(l, vec3<f32>(0.0), l != l);
    l = min(l, vec3<f32>(1e6));
    var sum = vec4<f32>(l, 1.0);
    if frame.size.z > 0u {
        sum += accum[base];
    }
    accum[base] = sum;
    var mean = sum.rgb / sum.a;
    var pass_layers = layers;
    if adaptive {
        pass_layers = layers - 1u;
        let y = luminance(l);
        var stats = vec4<f32>(y * y, 0.0, 0.0, 0.0);
        if frame.size.z > 0u {
            stats += accum[base + pass_layers];
        }
        accum[base + pass_layers] = stats;
    }
    if pass_layers > 1u {
        // Passes: the light groups (clamped like the radiance), the depth (summed over the
        // samples that hit, with their count) and the glow seen.
        let keep = select(1.0, 0.0, bad);
        let hit = select(0.0, 1.0, path_depth >= 0.0 && !bad);
        var sun_sum = vec4<f32>(clean(group_sun) * keep, max(path_depth, 0.0) * hit);
        var sky_sum = vec4<f32>(clean(group_sky) * keep, hit);
        var block_sum = vec4<f32>(clean(group_block) * keep, 0.0);
        var emission_sum = vec4<f32>(clean(group_emission) * keep, 0.0);
        if frame.size.z > 0u {
            sun_sum += accum[base + 1u];
            sky_sum += accum[base + 2u];
            block_sum += accum[base + 3u];
            emission_sum += accum[base + 4u];
        }
        accum[base + 1u] = sun_sum;
        accum[base + 2u] = sky_sum;
        accum[base + 3u] = block_sum;
        accum[base + 4u] = emission_sum;
        if frame.passes.y != 0u {
            mean = (frame.mix[0].xyz * sun_sum.rgb + frame.mix[1].xyz * sky_sum.rgb
                + frame.mix[2].xyz * block_sum.rgb + frame.mix[3].xyz * emission_sum.rgb)
                / sum.a;
        }
    }
    // Mean colour; with a transparent background it is premultiplied by the coverage, so
    // un-premultiply before tonemapping (`aktis_pt::color::display_rgba`).
    var alpha = 1.0;
    if frame.sky_mode.y != 0u {
        alpha = normal_sum.w / albedo_sum.a;
        mean = select(vec3<f32>(0.0), mean / alpha, alpha > 0.0);
    }
    let shown = linear_to_srgb(tonemap(mean * frame.params.x, frame.config2.w));
    textureStore(output, vec2<i32>(gid.xy), vec4<f32>(shown, alpha));
}
