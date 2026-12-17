//! The path-tracing engine on the GPU: uploads a [`QuadGrid`] and the block textures, and
//! traces one pass per [`RenderEngine::render`] call in a compute shader (`shaders/trace.wgsl`).
//!
//! Views ([`PtView`]): **path** (sun with soft shadow rays, Preetham sky, diffuse bounces;
//! one sample per pixel per pass, accumulated in an `f32` buffer and tonemapped, ADR 0008),
//! and the one-pass debug views **albedo** (the preview's colours traced, should match the
//! preview), **normal map** and **specular map** (the LabPBR texels as stored).
//!
//! Every path pass also accumulates the **denoiser features** (first-hit albedo and shading
//! normal, [`Features`]); the progressive views **albedo AOV** and **normal AOV** show them.
//! [`PathTracer::denoise_input`] and [`PathTracer::show_denoised`] connect the path view to
//! [`crate::denoise`]; a small display pass (`shaders/display.wgsl`) tonemaps the denoised
//! image (or the accumulation again) into the output texture.

use aktis_assets::{
    DEFAULT_NORMAL, DEFAULT_SPECULAR, MISSING_LAYER, ResourceLocation, TextureArray,
};
use aktis_render::camera::CameraRig;
use aktis_render::fog::FogModel;
use aktis_render::textures::{self, GpuTextures};
use aktis_render::tonemap::Look;
use aktis_render::{
    EngineOutput, FrameInput, GpuContext, Progress, RenderEngine, RenderError, SHUTTER_SAMPLES,
    readback,
};
use aktis_scene::{ApertureShape, Projection, SkyKind};
use glam::IVec3;
use wgpu::util::DeviceExt;

use crate::accel::{
    EMPTY_BRICK, GridLayout, PASS_TRANSLUCENT, Quad, QuadGrid, QuadInfo, RING, UpdateError,
};
use crate::color::{SKY_SRGB, srgb_to_linear};
use crate::denoise::{DenoiseInput, DenoisedImage, Stamp};
use crate::dump::Accumulation;
use crate::far::FarField;
use crate::lens::{LensMask, MASK_SIZE};
use crate::lights::{Emitter, LightSet};
use crate::materials::{GpuMaterial, MaterialMap};
use crate::passes::{PASS_LAYERS, Show};
use crate::sky::{SkyCache, SkyModel};
use crate::timer::{MAX_PASSES_PER_FRAME, PassTimer, next_pass_count};
use crate::{LightMode, PathTracerSettings, PtView};

/// Format of the output texture: sRGB-encoded values in a non-sRGB format (storage textures
/// can't be sRGB), which is also what egui and readback expect.
pub const OUTPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Compute workgroup size (both axes), matching `@workgroup_size` in the shader.
const WORKGROUP: u32 = 8;
/// View modes passed to the shader (`size.w`).
const VIEW_ALBEDO: u32 = 0;
const VIEW_PATH: u32 = 1;
const VIEW_NORMAL_MAP: u32 = 2;
const VIEW_SPECULAR_MAP: u32 = 3;
const VIEW_ALBEDO_AOV: u32 = 4;
const VIEW_NORMAL_AOV: u32 = 5;
/// First bounce at which Russian roulette may end a path.
const ROULETTE_START: u32 = 3;
use crate::tiles::{
    ACCUM_BYTES_PER_PIXEL, DEPTH_BYTES_PER_PIXEL, FEATURE_BYTES_PER_PIXEL, Limit, Placement, Rect,
    Tile,
};
/// Most pixels traced by one dispatch. A pass is split into bands of rows, each submitted on
/// its own, so no single GPU submission runs long enough to trip a driver watchdog (Windows
/// TDR, ~2 s) on slow GPUs or large images.
pub const MAX_PIXELS_PER_DISPATCH: u32 = 1 << 19;
/// Most pixels of one band under a frame budget ([`PathTracer::set_frame_budget`]): small,
/// so the budget can stop part-way through a pass and a slow pass spans several frames
/// instead of holding up the UI (ADR 0056).
pub const BUDGET_PIXELS_PER_BAND: u32 = 1 << 16;
/// Bytes of one band's uniform (`Band` in the shader).
const BAND_BYTES: u64 = 16;
/// Texels per row of the per-quad info texture (binding 21, `QUAD_INFO_WIDTH` in the
/// shader).
pub const QUAD_INFO_WIDTH: u32 = 4096;
/// Entries of the material uniform (binding 22): "none" plus one per override.
const MATERIAL_SLOTS: usize = aktis_scene::material::MAX_MATERIALS + 1;

/// Rows per band for an image `width` pixels wide: as many as fit in
/// [`MAX_PIXELS_PER_DISPATCH`], a multiple of the workgroup height, at least one workgroup.
pub fn band_rows(width: u32) -> u32 {
    band_rows_within(width, MAX_PIXELS_PER_DISPATCH)
}

/// Rows per band for an image `width` pixels wide with at most `pixels` pixels per band (a
/// multiple of the workgroup height, at least one workgroup).
fn band_rows_within(width: u32, pixels: u32) -> u32 {
    let rows = pixels / width.max(1);
    (rows / WORKGROUP * WORKGROUP).max(WORKGROUP)
}

/// The per-band uniform for `size` split into bands of `rows` rows: the buffer, the stride
/// between bands and the band count.
fn make_bands(gpu: &GpuContext, size: (u32, u32), rows: u32) -> (wgpu::Buffer, u32, u32) {
    let band_count = size.1.div_ceil(rows);
    let band_stride = gpu
        .device
        .limits()
        .min_uniform_buffer_offset_alignment
        .max(BAND_BYTES as u32);
    let mut band_data = vec![0u8; (band_stride * band_count) as usize];
    for b in 0..band_count {
        let first = b * rows;
        let end = (first + rows).min(size.1);
        let at = (b * band_stride) as usize;
        band_data[at..at + 8].copy_from_slice(bytemuck::cast_slice(&[first, end]));
    }
    let bands = gpu
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("aktis path tracer bands"),
            contents: &band_data,
            usage: wgpu::BufferUsages::UNIFORM,
        });
    (bands, band_stride, band_count)
}

/// GPU memory of the uploaded world.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PtStats {
    /// Quads uploaded.
    pub quads: u64,
    /// Bytes of quads, grid, lists and textures on the GPU (far terrain included).
    pub gpu_bytes: u64,
    /// Bytes of the far terrain's buffer (also in `gpu_bytes`; M8 task 7).
    pub far_bytes: u64,
}

/// Denoiser features of the current accumulation: per pixel, rows top to bottom, the mean
/// over the passes so far of
/// - `albedo`: the first-hit reflectance (diffuse colour, or a conductor's F0), times the
///   colour of translucent layers passed on the way; 1 (or that colour) where the path
///   reached the sky first; always within 0–1;
/// - `normal`: the first-hit shading normal in world space (normal map applied); 0 where the
///   path reached the sky first. Means of unit vectors, so not normalized (length ≤ 1).
///
/// These are the auxiliary images Intel Open Image Denoise takes (`albedo`, `normal`).
#[derive(Debug, Clone, PartialEq)]
pub struct Features {
    /// Image size in pixels.
    pub size: (u32, u32),
    /// Mean albedo per pixel (linear RGB).
    pub albedo: Vec<[f32; 3]>,
    /// Mean shading normal per pixel (world space).
    pub normal: Vec<[f32; 3]>,
    /// Mean coverage per pixel: the alpha with a transparent background (M12), else 1.
    pub coverage: Vec<f32>,
}

impl Features {
    /// Means from the raw feature buffer: per pixel `[albedo sum, count]`,
    /// `[normal sum, coverage sum]`.
    pub(crate) fn from_sums(size: (u32, u32), sums: &[[f32; 4]]) -> Self {
        let pairs = sums.as_chunks::<2>().0;
        let mut albedo = Vec::with_capacity(pairs.len());
        let mut normal = Vec::with_capacity(pairs.len());
        let mut coverage = Vec::with_capacity(pairs.len());
        for [a, n] in pairs {
            let count = a[3].max(1.0);
            albedo.push([a[0] / count, a[1] / count, a[2] / count]);
            normal.push([n[0] / count, n[1] / count, n[2] / count]);
            coverage.push((n[3] / count).clamp(0.0, 1.0));
        }
        Self {
            size,
            albedo,
            normal,
            coverage,
        }
    }
}

/// Mean depths from the depth feature's sums (`[depth sum, hits]` per pixel) and the
/// feature sums (the sample count in the albedo's w): [`crate::passes::NO_DEPTH`] where
/// fewer than half the samples hit.
pub(crate) fn depth_means(depth: &[[f32; 2]], features: &[[f32; 4]]) -> Vec<f32> {
    depth
        .iter()
        .zip(features.iter().step_by(2))
        .map(|(&[sum, hits], a)| {
            if hits > 0.0 && hits * 2.0 >= a[3] {
                sum / hits
            } else {
                crate::passes::NO_DEPTH
            }
        })
        .collect()
}

/// Uniform block of the display pass, matches `Display` in `display.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct DisplayUniform {
    size: [u32; 4],
    params: [f32; 4],
    passes: [u32; 4],
    mix: [[f32; 4]; 4],
}

/// What the output texture shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Shown {
    /// The current view, as the last pass (or [`PathTracer::show_raw`]) drew it.
    #[default]
    Raw,
    /// A denoised image of the current accumulation.
    Denoised,
}

/// Uniform block, matches `Frame` in `trace.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct FrameUniform {
    eye: [f32; 4],
    forward: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
    grid_min: [f32; 4],
    dims: [u32; 4],
    size: [u32; 4],
    sun: [f32; 4],
    sky: [f32; 4],
    params: [f32; 4],
    config: [u32; 4],
    sun_light: [f32; 4],
    sun_disk: [f32; 4],
    perez: [[f32; 4]; 5],
    zenith: [f32; 4],
    lights: [u32; 4],
    fog: [f32; 4],
    fog_color: [f32; 4],
    far_min: [f32; 4],
    far_dims: [u32; 4],
    far_misc: [u32; 4],
    lens: [f32; 4],
    projection: [f32; 4],
    motion: [u32; 4],
    sky_mode: [u32; 4],
    sky_scale: [f32; 4],
    sky_rot: [[f32; 4]; 3],
    light: [f32; 4],
    moon: [f32; 4],
    night: [f32; 4],
    clouds: [f32; 4],
    cloud_grid: [f32; 4],
    fog_layers: [[f32; 4]; aktis_scene::MAX_FOG_LAYERS],
    water: [f32; 4],
    water_color: [f32; 4],
    water_misc: [u32; 4],
    waves: [f32; 4],
    wave_frac: [f32; 4],
    wave_cell: [i32; 4],
    light_layout: [u32; 4],
    light_grid: [f32; 4],
    light_dims: [u32; 4],
    config2: [u32; 4],
    config3: [f32; 4],
    shutter: [[f32; 4]; 4 * SHUTTER_SAMPLES],
    passes: [u32; 4],
    mix: [[f32; 4]; 4],
    tile: [u32; 4],
    /// Clip box ([`aktis_render::preview::clip_uniform`]).
    clip_min: [f32; 4],
    clip_max: [f32; 4],
    /// Far grid (M22 task 6): mesh-relative x, z of cell (0, 0) and its size in cells.
    far_light_grid: [i32; 4],
    /// x = first far grid cell record (0 = none), y = first far light block.
    far_light_misc: [u32; 4],
}

/// The water plane's texel for the albedo view without far terrain (sRGB rgba8: a mid grey
/// at the far water's opacity, tinted by the plane's colour in the shader).
const PLANE_TEXEL: u32 = u32::from_le_bytes([160, 160, 160, aktis_render::lod::WATER_ALPHA]);

/// The path tracer's shader: the shared wave functions ([`aktis_render::water::WAVES_WGSL`])
/// and tonemappers ([`aktis_render::tonemap::TONEMAP_WGSL`]), then `trace.wgsl`.
fn trace_source() -> String {
    format!(
        "{}\n{}\n{}",
        aktis_render::water::WAVES_WGSL,
        aktis_render::tonemap::TONEMAP_WGSL,
        include_str!("../shaders/trace.wgsl")
    )
}

/// The display pass's shader: the shared tonemappers, then `display.wgsl`.
fn display_source() -> String {
    format!(
        "{}\n{}",
        aktis_render::tonemap::TONEMAP_WGSL,
        include_str!("../shaders/display.wgsl")
    )
}

/// Motion blur (M11 task 8): `(count, snapshots)` for the frame uniform from
/// `FrameInput::shutter`, each snapshot as eye (relative to `origin`), forward, right, up;
/// count 0 (no blur) for fewer than two cameras or cameras that are all in one place
/// facing one way, so a still camera renders exactly as without.
fn shutter_uniform(
    cameras: &[aktis_scene::Camera],
    origin: glam::IVec3,
    size: (u32, u32),
) -> (u32, [[f32; 4]; 4 * SHUTTER_SAMPLES]) {
    let mut out = [[0.0; 4]; 4 * SHUTTER_SAMPLES];
    let cameras = &cameras[..cameras.len().min(SHUTTER_SAMPLES)];
    let placement = |c: &aktis_scene::Camera| (c.position, c.yaw, c.pitch, c.roll);
    let moves = cameras
        .iter()
        .any(|c| placement(c) != placement(&cameras[0]));
    if cameras.len() < 2 || !moves {
        return (0, out);
    }
    for (i, c) in cameras.iter().enumerate() {
        let rig = CameraRig::new(c, origin, size);
        out[4 * i] = rig.eye.extend(0.0).to_array();
        out[4 * i + 1] = rig.forward.extend(0.0).to_array();
        out[4 * i + 2] = rig.right.extend(0.0).to_array();
        out[4 * i + 3] = rig.up.extend(0.0).to_array();
    }
    (cameras.len() as u32, out)
}

/// Uploaded far terrain ([`FarField`], M8 task 7).
struct GpuFar {
    buffer: wgpu::Buffer,
    /// Where the columns' light words start in the buffer, in words (M22 task 6).
    light_offset: u32,
    /// The columns as possible lights (M22 task 6).
    source: crate::far::FarLightSource,
    /// Counts uploads, so the lights know when to rebuild (never 0).
    generation: u64,
    corner: [f32; 2],
    height_offset: f32,
    max_y: f32,
    dims: [u32; 4],
    misc: [u32; 4],
    bytes: u64,
}

/// The uploaded world.
struct GpuWorld {
    origin: IVec3,
    grid_min: IVec3,
    dims: [u32; 3],
    quad_count: u32,
    quads: wgpu::Buffer,
    bricks: wgpu::Buffer,
    brick_data: wgpu::Buffer,
    lists: wgpu::Buffer,
    textures: GpuTextures,
    /// LabPBR `_n` and `_s` arrays, or 1×1 defaults when the world has no maps.
    normal_maps: GpuTextures,
    specular_maps: GpuTextures,
    /// The world has LabPBR maps (else the shader uses the defaults without sampling).
    has_pbr: bool,
    /// Which frame each animated texture shows (M20 task 2).
    animator: textures::TextureAnimator,
    /// Where each chunk's quads, bricks and lists are, and where each quad came from (16
    /// bytes per quad slot): material overrides and the light set are resolved from it
    /// without the mesh (M14), and a live reload patches the pools through it (M22 task 5).
    layout: GridLayout,
    /// Mean LabPBR map emission per texture layer (empty without maps).
    layer_emission: Vec<f32>,
    /// Per-quad info texture (binding 21): material entry and light block.
    quad_info: (wgpu::Texture, wgpu::TextureView),
    /// The light set's records (binding 13; one zeroed record when there are none), built
    /// by [`PathTracer::prepare_lights`].
    lights: wgpu::Buffer,
    /// What the light set and the info texture were built for (`None`: not yet).
    light_key: Option<LightKey>,
    /// Light quads and blocks, total power, record layout, grid corner and size, grid dims.
    light_count: u32,
    light_blocks: u32,
    light_power: f32,
    light_layout: [u32; 4],
    light_grid: [f32; 4],
    light_dims: [u32; 4],
    /// The far grid and first far block for the frame (M22 task 6).
    far_light_grid: [i32; 4],
    far_light_misc: [u32; 4],
    /// Far lights in the light set.
    far_lights: u32,
    /// Some quad has a material override / a refractive one.
    has_materials: bool,
    has_refractive: bool,
    /// Texture layer of the water surface + 1 when the world has water quads, else 0.
    water: u32,
    /// Texture layer of flowing water (`block/water_flow`) + 1 when quads use it, else 0.
    water_flow: u32,
    /// Bytes of the quad grid's pools and coarse array (part of `stats.gpu_bytes`).
    grid_bytes: u64,
    stats: PtStats,
}

/// What a world's light set and per-quad info were built for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LightKey {
    materials: u64,
    pbr: bool,
    cell: u32,
    /// [`GpuFar::generation`] of the far terrain the lights were built with (0 = none).
    far: u64,
}

/// Output texture, accumulation buffer and per-band offsets.
/// Adaptive sampling's count in flight ([`PathTracer::start_count`]).
struct PendingCount {
    /// The accumulation it counts; a restart since makes it stale.
    accumulation: u64,
    /// The count, from its worker thread.
    result: std::sync::mpsc::Receiver<aktis_render::Converged>,
}

struct Target {
    size: (u32, u32),
    /// Accumulation layers per pixel: 1, or [`PASS_LAYERS`] with passes (M15), and one more
    /// with adaptive sampling.
    layers: u32,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    accum: wgpu::Buffer,
    /// Denoiser features (see [`Features`]).
    features: wgpu::Buffer,
    /// The depth feature (M20 task 5): `vec2<f32>` per pixel when recorded, else one entry.
    depth: wgpu::Buffer,
    /// Whether [`Self::depth`] is recorded.
    records_depth: bool,
    /// The last denoised image shown, `vec4<f32>` per pixel (a = 1); created when needed.
    denoised: Option<wgpu::Buffer>,
    /// One `Band` uniform per band, `band_stride` bytes apart (dynamic offsets).
    bands: wgpu::Buffer,
    band_stride: u32,
    band_rows: u32,
    band_count: u32,
    generation: u64,
}

/// The path-tracing engine.
pub struct PathTracer {
    /// Current settings.
    pub settings: PathTracerSettings,
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    display_pipeline: wgpu::ComputePipeline,
    display_layout: wgpu::BindGroupLayout,
    frame_buffer: wgpu::Buffer,
    sampler: wgpu::Sampler,
    world: Option<GpuWorld>,
    /// Bound when no world is loaded (bindings can't be empty).
    empty: GpuWorld,
    /// Far terrain walked after the quad grid ([`Self::upload_far`]).
    far: Option<GpuFar>,
    /// Far uploads so far ([`GpuFar::generation`]).
    far_generation: u64,
    /// Bound when there's no far terrain.
    empty_far: wgpu::Buffer,
    target: Option<Target>,
    generations: u64,
    /// Passes accumulated for the current input.
    samples: u32,
    /// Material overrides ([`PathTracer::set_materials`]) and their generation.
    materials: (MaterialMap, u64),
    /// The material uniform (binding 22) and the generation it holds.
    material_buffer: (wgpu::Buffer, u64),
    /// Meshes the scene's props (M17 task 4).
    prop_source: Option<aktis_render::mesh::PropSource>,
    /// The prop table (binding 23: count, then two `vec4`s per prop) and quads (binding 24).
    prop_table: wgpu::Buffer,
    prop_quads: wgpu::Buffer,
    /// The prop buffers may hold another world's props: empty them before the next frame.
    props_stale: bool,
    /// Accumulations started so far (part of [`Stamp`]).
    accumulation: u64,
    shown: Shown,
    /// The lens CDF texture (binding 15) and the mask it holds (`None`: the 1×1 stand-in).
    lens: (wgpu::Texture, wgpu::TextureView, Option<LensKey>),
    /// The user's aperture mask ([`PathTracer::set_aperture_mask`]) and its generation.
    user_mask: Option<(LensMask, u64)>,
    /// The sky texture (binding 16: the Nishita table) and what it holds (`None`: the 1×1
    /// stand-in).
    sky_texture: (wgpu::Texture, wgpu::TextureView, Option<SkyTextureKey>),
    /// The image sky's importance-sampling table (binding 18) and the map id it belongs to.
    sky_cdf: (wgpu::Texture, wgpu::TextureView, Option<u64>),
    /// Importance-sample image skies (on; tests turn it off to compare noise).
    env_sampling: bool,
    /// Binding 17.
    sky_sampler: wgpu::Sampler,
    /// The last baked Nishita table and sky map.
    sky_cache: SkyCache,
    /// The last pass's `sky.transparent`: the display pass reads the alpha then (M12).
    transparent: bool,
    /// Exposure and tonemapper the output texture was last drawn with (M15).
    look: Look,
    /// The [`PathTracerSettings::show`] it was last drawn with (M21 task 10).
    drawn_show: Show,
    /// GPU time per frame for passes (`None`: one pass per `render`; M15 task 8).
    frame_budget: Option<std::time::Duration>,
    /// Bands the next `render` traces under the budget.
    bands_per_frame: u32,
    /// GPU time per pass from the last measured batch.
    pass_time: Option<std::time::Duration>,
    /// The band the current pass goes on from (0: at a pass boundary). Only a frame budget
    /// stops part-way through a pass (ADR 0056).
    next_band: u32,
    /// Set while the last budgeted `render`'s work is on the GPU; cleared by the queue's
    /// work-done callback. A budgeted `render` traces nothing while it is set, so work never
    /// piles up behind the UI (ADR 0056).
    in_flight: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Samples to stop at for now ([`RenderEngine::set_sample_limit`]).
    sample_limit: Option<u32>,
    /// Measures batches of passes for the budget.
    timer: PassTimer,
    /// The moon's phase textures ([`PathTracer::set_moon_phases`]) and their generation.
    moon_phases: (Option<std::sync::Arc<aktis_assets::MoonPhases>>, u64),
    /// The moon texture (binding 19) and (generation, phase) it holds.
    moon_texture: (wgpu::Texture, wgpu::TextureView, Option<(u64, u8)>),
    /// The cloud map ([`PathTracer::set_cloud_map`], M12 task 8) and its texture (binding
    /// 20; 1×1 clear without a map).
    clouds: Option<std::sync::Arc<aktis_assets::CloudMap>>,
    cloud_texture: (wgpu::Texture, wgpu::TextureView),
    /// Added to every pass's sample index, the random seed ([`Self::set_seed_offset`]).
    seed_offset: u32,
    /// Record the depth feature in the path view ([`Self::set_depth_feature`]).
    depth_feature: bool,
    /// Adaptive sampling: the pixels done at the last count.
    converged: Option<aktis_render::Converged>,
    /// Adaptive sampling: the count in flight (M21 task 11), at most one.
    counting: Option<PendingCount>,
    /// Adaptive sampling: a count is due and starts once the one in flight is in.
    count_due: bool,
    /// The tile being rendered ([`Self::set_tile`], M15 task 9); `None`: the whole image.
    tile: Option<Tile>,
    /// The whole image's size at the last `render`.
    image_size: (u32, u32),
    /// Caps the tile side for tests ([`Self::set_max_tile_side`]).
    max_tile_side: Option<u32>,
}

/// An `R8Unorm` texture of `map`'s cells (read with `textureLoad`).
fn cloud_texture(
    gpu: &GpuContext,
    map: &aktis_assets::CloudMap,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = gpu.device.create_texture_with_data(
        &gpu.queue,
        &wgpu::TextureDescriptor {
            label: Some("aktis pt clouds"),
            size: wgpu::Extent3d {
                width: map.size.0,
                height: map.size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &map.cells,
    );
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

/// Texels of the moon drawn when no phase textures were set.
const DRAWN_MOON_SIZE: u32 = 32;

/// An `Rgba8UnormSrgb` image texture of `size` from RGBA8 `texels` (read with
/// `textureLoad`); an empty image becomes one black texel.
fn rgba_texture(
    gpu: &GpuContext,
    label: &str,
    size: (u32, u32),
    texels: &[u8],
) -> (wgpu::Texture, wgpu::TextureView) {
    let (size, texels) = if size.0 == 0 || size.1 == 0 {
        ((1, 1), &[0u8, 0, 0, 255][..])
    } else {
        (size, texels)
    };
    let texture = gpu.device.create_texture_with_data(
        &gpu.queue,
        &wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        texels,
    );
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

/// What the sky texture holds.
#[derive(Debug, Clone, Copy, PartialEq)]
enum SkyTextureKey {
    /// The Nishita table for (turbidity, sun altitude).
    Nishita(f32, f32),
    /// The sky map with this id.
    Map(u64),
}

/// Which mask the lens texture holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LensKey {
    Shape(ApertureShape),
    /// The user's mask of this generation.
    User(u64),
}

/// The lens CDF texture: `R32Float`, `MASK_SIZE` × `MASK_SIZE + 1` (or 1×1 when unused).
fn lens_texture(
    gpu: &GpuContext,
    size: (u32, u32),
    texels: &[f32],
) -> (wgpu::Texture, wgpu::TextureView) {
    cdf_texture(gpu, "aktis pt lens cdf", size, texels)
}

/// An `R32Float` table texture (read with `textureLoad`).
fn cdf_texture(
    gpu: &GpuContext,
    label: &str,
    size: (u32, u32),
    texels: &[f32],
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = gpu.device.create_texture_with_data(
        &gpu.queue,
        &wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        bytemuck::cast_slice(texels),
    );
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

impl std::fmt::Debug for PathTracer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PathTracer")
            .field("settings", &self.settings)
            .field("world", &self.world.as_ref().map(|w| w.stats))
            .field("target", &self.target.as_ref().map(|t| t.size))
            .field("samples", &self.samples)
            .finish_non_exhaustive()
    }
}

/// A LabPBR map array binding (filterable float `D2Array`).
fn map_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2Array,
            multisampled: false,
        },
        count: None,
    }
}

fn storage_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    storage_entry_rw(binding, false)
}

fn storage_entry_rw(binding: u32, writable: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage {
                read_only: !writable,
            },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

/// Bytes of the prop table uniform: a count (padded to 16 bytes), then two `vec4`s per prop.
const PROP_TABLE_BYTES: u64 = 16 + 32 * crate::props::MAX_PROP_BOXES as u64;

impl PathTracer {
    /// Creates the pipeline and an empty world (the sky is drawn until a world is uploaded).
    pub fn new(gpu: &GpuContext) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("aktis path tracer shader"),
            source: wgpu::ShaderSource::Wgsl(trace_source().into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("aktis path tracer bind group layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                storage_entry(1),
                storage_entry(2),
                storage_entry(3),
                storage_entry(4),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: OUTPUT_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                storage_entry_rw(8, true),
                wgpu::BindGroupLayoutEntry {
                    binding: 9,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: wgpu::BufferSize::new(BAND_BYTES),
                    },
                    count: None,
                },
                map_entry(10),
                map_entry(11),
                storage_entry_rw(12, true),
                storage_entry(13),
                storage_entry(14),
                wgpu::BindGroupLayoutEntry {
                    binding: 15,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 16,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 17,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 18,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 19,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 20,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 21,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 22,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                // The prop layer (M17 task 4): boxes (uniform) and quads (storage).
                wgpu::BindGroupLayoutEntry {
                    binding: 23,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                storage_entry(24),
                storage_entry_rw(25, true),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("aktis path tracer pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("aktis path tracer pipeline"),
            layout: Some(&pipeline_layout),
            module: &shader,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let (display_pipeline, display_layout) = display_pipeline(device);
        let frame_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("aktis path tracer frame"),
            size: std::mem::size_of::<FrameUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let empty = GpuWorld {
            origin: IVec3::ZERO,
            grid_min: IVec3::ZERO,
            dims: [0; 3],
            quad_count: 0,
            quads: storage(
                device,
                "aktis pt quads",
                bytemuck::bytes_of(&<Quad as bytemuck::Zeroable>::zeroed()),
            ),
            bricks: storage(device, "aktis pt bricks", bytemuck::bytes_of(&EMPTY_BRICK)),
            brick_data: storage(device, "aktis pt brick data", &[0; 4]),
            lists: storage(device, "aktis pt lists", &[0; 4]),
            textures: textures::placeholder(gpu),
            normal_maps: textures::default_map(gpu, DEFAULT_NORMAL),
            specular_maps: textures::default_map(gpu, DEFAULT_SPECULAR),
            has_pbr: false,
            animator: textures::TextureAnimator::default(),
            layout: GridLayout::default(),
            layer_emission: Vec::new(),
            quad_info: quad_info_texture(gpu, &[[0, 0]]),
            lights: storage(device, "aktis pt lights", &[0; 16]),
            light_key: None,
            light_count: 0,
            light_blocks: 0,
            light_power: 0.0,
            light_layout: [0; 4],
            light_grid: [0.0; 4],
            light_dims: [0; 4],
            far_light_grid: [0; 4],
            far_light_misc: [0; 4],
            far_lights: 0,
            has_materials: false,
            has_refractive: false,
            water: 0,
            water_flow: 0,
            grid_bytes: 0,
            stats: PtStats::default(),
        };
        Self {
            settings: PathTracerSettings::default(),
            pipeline,
            layout,
            display_pipeline,
            display_layout,
            frame_buffer,
            sampler: textures::sampler(device),
            world: None,
            empty,
            far: None,
            far_generation: 0,
            empty_far: storage(device, "aktis pt far terrain (none)", &[0; 4]),
            prop_source: None,
            props_stale: false,
            prop_table: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("aktis path tracer prop table"),
                size: PROP_TABLE_BYTES,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            prop_quads: storage(
                device,
                "aktis path tracer prop quads (none)",
                bytemuck::bytes_of(&<crate::accel::Quad as bytemuck::Zeroable>::zeroed()),
            ),
            target: None,
            generations: 0,
            samples: 0,
            materials: (MaterialMap::default(), 0),
            material_buffer: (
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("aktis path tracer materials"),
                    size: (MATERIAL_SLOTS * std::mem::size_of::<GpuMaterial>()) as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                u64::MAX,
            ),
            accumulation: 0,
            shown: Shown::Raw,
            lens: {
                let (t, v) = lens_texture(gpu, (1, 1), &[1.0]);
                (t, v, None)
            },
            user_mask: None,
            sky_texture: {
                let (t, v) = aktis_render::sky::upload_rgb(
                    gpu,
                    "aktis pt sky (none)",
                    (1, 1),
                    &[glam::Vec3::ZERO],
                );
                (t, v, None)
            },
            sky_cdf: {
                let (t, v) = cdf_texture(gpu, "aktis pt sky cdf (none)", (1, 1), &[1.0]);
                (t, v, None)
            },
            env_sampling: true,
            sky_sampler: aktis_render::sky::sampler(device),
            sky_cache: SkyCache::default(),
            transparent: false,
            look: Look::default(),
            drawn_show: Show::Image,
            frame_budget: None,
            bands_per_frame: 1,
            pass_time: None,
            next_band: 0,
            in_flight: Default::default(),
            sample_limit: None,
            timer: PassTimer::new(gpu),
            moon_phases: (None, 0),
            moon_texture: {
                let (t, v) = rgba_texture(gpu, "aktis pt moon (none)", (0, 0), &[]);
                (t, v, None)
            },
            clouds: None,
            cloud_texture: cloud_texture(gpu, &aktis_assets::CloudMap::default()),
            seed_offset: 0,
            depth_feature: false,
            tile: None,
            image_size: (1, 1),
            max_tile_side: None,
            converged: None,
            counting: None,
            count_due: false,
        }
    }

    /// Sets the cloud map, read by the app from the asset stack
    /// ([`aktis_assets::CloudMap::load`], M12 task 8); without one there are no clouds.
    /// Restarts the accumulation.
    pub fn set_cloud_map(
        &mut self,
        gpu: &GpuContext,
        map: Option<std::sync::Arc<aktis_assets::CloudMap>>,
    ) {
        let empty = aktis_assets::CloudMap::default();
        self.cloud_texture = cloud_texture(gpu, map.as_deref().unwrap_or(&empty));
        self.clouds = map;
        self.restart();
    }

    /// Makes the moon texture (binding 19) hold `phase`: the set phase textures, or a drawn
    /// moon without them.
    fn prepare_moon(&mut self, gpu: &GpuContext, phase: u8) {
        let key = (self.moon_phases.1, phase);
        if self.moon_texture.2 == Some(key) {
            return;
        }
        let drawn;
        let image = match &self.moon_phases.0 {
            Some(phases) => phases.phase(phase),
            None => {
                drawn = aktis_render::sky::moon::drawn_moon(phase, DRAWN_MOON_SIZE);
                &drawn
            }
        };
        let (t, v) = rgba_texture(gpu, "aktis pt moon", image.dimensions(), image.as_raw());
        self.moon_texture = (t, v, Some(key));
    }

    /// Sets the moon's phase textures, read by the app from the asset stack
    /// ([`aktis_assets::MoonPhases::load`], M12 task 10); `None` draws a plain moon.
    /// Restarts the accumulation.
    pub fn set_moon_phases(&mut self, phases: Option<std::sync::Arc<aktis_assets::MoonPhases>>) {
        self.moon_phases = (phases, self.moon_phases.1 + 1);
        self.restart();
    }

    /// Makes the sky texture hold what `model` needs (the Nishita table or a sky map);
    /// returns the shader's sky mode (0 Preetham, 1 Nishita, 2 sky map).
    /// Makes the sky texture (and an image sky's sampling table) hold `model`'s sky; returns
    /// `sky_mode` (x = model, z = 1: importance-sample the image sky).
    fn prepare_sky(&mut self, gpu: &GpuContext, model: &SkyModel) -> [u32; 2] {
        if let Some(map) = &model.env {
            let key = SkyTextureKey::Map(map.id);
            if self.sky_texture.2 != Some(key) {
                // Wider than the device allows: box-filtered down (M12 task 2).
                let max = gpu.device.limits().max_texture_dimension_2d;
                let fitted;
                let map = if map.size.0 > max || map.size.1 > max {
                    let h = (u64::from(map.size.1) * u64::from(max) / u64::from(map.size.0))
                        .clamp(1, u64::from(max));
                    fitted = map.resized((max, h as u32));
                    &fitted
                } else {
                    map.as_ref()
                };
                let (t, v) =
                    aktis_render::sky::upload_rgb(gpu, "aktis pt sky map", map.size, &map.texels);
                self.sky_texture = (t, v, Some(key));
            }
            let sampled = match &model.cdf {
                Some(cdf) if self.env_sampling => {
                    if self.sky_cdf.2 != Some(cdf.map) {
                        let size = (cdf.size.0, cdf.size.1 + 1);
                        let (t, v) = cdf_texture(gpu, "aktis pt sky cdf", size, &cdf.data);
                        self.sky_cdf = (t, v, Some(cdf.map));
                    }
                    1
                }
                _ => 0,
            };
            return [2, sampled];
        }
        match (model.kind, &model.nishita) {
            (SkyKind::Nishita, Some(lut)) => {
                let key = SkyTextureKey::Nishita(lut.turbidity, lut.altitude);
                if self.sky_texture.2 != Some(key) {
                    let (t, v) = aktis_render::sky::upload_rgb(
                        gpu,
                        "aktis pt nishita sky",
                        (
                            aktis_render::sky::nishita::LUT_WIDTH as u32,
                            aktis_render::sky::nishita::LUT_HEIGHT as u32,
                        ),
                        &lut.texels,
                    );
                    self.sky_texture = (t, v, Some(key));
                }
                [1, 0]
            }
            _ => [0, 0],
        }
    }

    /// Sets the image sky's map, loaded by the app from `sky.map` (M12 task 2); `None` until
    /// it loads (an image sky then renders the Preetham sky). Restarts the accumulation.
    pub fn set_sky_image(&mut self, map: Option<std::sync::Arc<aktis_render::sky::EnvMap>>) {
        self.sky_cache.set_image(map);
        self.restart();
    }

    /// Turns the image sky's importance sampling off or on (on by default); for tests that
    /// compare noise. Restarts the accumulation.
    #[doc(hidden)]
    pub fn set_env_sampling(&mut self, on: bool) {
        self.env_sampling = on;
        self.restart();
    }

    /// Uploads a quad grid and its texture array, replacing any previous world, and restarts
    /// the accumulation. Fails with [`RenderError::DeviceLimit`] if a buffer is larger than
    /// the device's storage-buffer limit or the textures exceed its texture limits.
    pub fn upload_world(
        &mut self,
        gpu: &GpuContext,
        grid: &QuadGrid,
        origin: IVec3,
        textures: &TextureArray,
    ) -> Result<(), RenderError> {
        let device = &gpu.device;
        let limits = device.limits();
        let max = limits
            .max_storage_buffer_binding_size
            .min(limits.max_buffer_size);
        let parts: [(&'static str, &[u8]); 4] = [
            ("path-tracer quads", bytemuck::cast_slice(grid.quads())),
            ("path-tracer bricks", bytemuck::cast_slice(grid.bricks())),
            (
                "path-tracer brick data",
                bytemuck::cast_slice(grid.brick_data()),
            ),
            ("path-tracer lists", bytemuck::cast_slice(grid.lists())),
        ];
        for (what, data) in parts {
            if data.len() as u64 > max {
                return Err(RenderError::DeviceLimit {
                    what,
                    needed: data.len() as u64,
                    available: max,
                });
            }
        }
        if grid.quads().is_empty() {
            self.world = None;
            self.restart();
            return Ok(());
        }
        let gpu_textures = textures::upload(gpu, textures)?;
        let (normal_maps, specular_maps, has_pbr) = match textures::upload_pbr(gpu, textures)? {
            Some((n, s)) => (n, s, true),
            None => (
                textures::default_map(gpu, DEFAULT_NORMAL),
                textures::default_map(gpu, DEFAULT_SPECULAR),
                false,
            ),
        };
        let water = water_layer(grid.infos(), textures, "minecraft:block/water_still");
        let water_flow = water_layer(grid.infos(), textures, "minecraft:block/water_flow");
        let quad_count = grid.quads().len() as u32;
        let info_rows = quad_count.div_ceil(QUAD_INFO_WIDTH);
        if info_rows > limits.max_texture_dimension_2d {
            return Err(RenderError::DeviceLimit {
                what: "path-tracer quad info rows",
                needed: u64::from(info_rows),
                available: u64::from(limits.max_texture_dimension_2d),
            });
        }
        let quad_info = quad_info_texture(gpu, &vec![[0, 0]; quad_count as usize]);
        let layer_emission = layer_emission(textures);
        let buffers = parts.map(|(what, data)| pool_buffer(device, what, data));
        let [quads, bricks, brick_data, lists] = buffers;
        let stats = PtStats {
            quads: grid.stats().quads as u64,
            gpu_bytes: grid.stats().bytes
                + gpu_textures.bytes
                + normal_maps.bytes
                + specular_maps.bytes
                + u64::from(info_rows * QUAD_INFO_WIDTH) * 8,
            far_bytes: 0,
        };
        log::info!(
            "path tracer upload: {} quads, {:.1} MiB on the GPU",
            stats.quads,
            stats.gpu_bytes as f64 / 1048576.0
        );
        let d = grid.dims();
        self.world = Some(GpuWorld {
            origin,
            grid_min: grid.grid_min(),
            dims: [d.x, d.y, d.z],
            quad_count: grid.quads().len() as u32,
            quads,
            bricks,
            brick_data,
            lists,
            textures: gpu_textures,
            normal_maps,
            specular_maps,
            has_pbr,
            animator: textures::TextureAnimator::new(textures.animations().clone()),
            layout: grid.layout().clone(),
            layer_emission,
            quad_info,
            lights: storage(device, "aktis pt lights", &[0; 16]),
            light_key: None,
            light_count: 0,
            light_blocks: 0,
            light_power: 0.0,
            light_layout: [0; 4],
            light_grid: [0.0; 4],
            light_dims: [0; 4],
            far_light_grid: [0; 4],
            far_light_misc: [0; 4],
            far_lights: 0,
            has_materials: false,
            has_refractive: false,
            water,
            water_flow,
            grid_bytes: grid.stats().bytes,
            stats,
        });
        self.prepare_lights(gpu);
        self.props_stale = true;
        self.restart();
        Ok(())
    }

    /// Replaces the geometry of chunk columns `chunks` with their sections in `mesh` (a
    /// live reload, M22 task 5): their quads and the bricks round them are written into the
    /// pools (grown by copying where full), the light set is rebuilt and the accumulation
    /// restarts. `mesh` must be the uploaded world's mesh with those chunks re-meshed
    /// ([`WorldMesh::replace_chunks`]). On an error the caller uploads the world again:
    /// after [`UpdateError::TooLarge`] the world is cleared.
    ///
    /// [`WorldMesh::replace_chunks`]: aktis_render::mesh::WorldMesh::replace_chunks
    pub fn update_world(
        &mut self,
        gpu: &GpuContext,
        mesh: &aktis_render::mesh::WorldMesh,
        chunks: &std::collections::HashSet<glam::IVec2>,
        textures: &TextureArray,
    ) -> Result<(), UpdateError> {
        let limits = gpu.device.limits();
        let max = limits
            .max_storage_buffer_binding_size
            .min(limits.max_buffer_size);
        let world = self.world.as_mut().ok_or(UpdateError::NoWorld)?;
        let patch = world.layout.update(mesh, chunks)?;
        let [quads, bricks, lists] = patch.capacity.map(u64::from);
        let rows = (quads as u32).div_ceil(QUAD_INFO_WIDTH);
        let coarse = world.layout.bricks().len() as u64 * 4;
        let needs = [
            (
                "path-tracer quads",
                quads * std::mem::size_of::<Quad>() as u64,
                max,
            ),
            ("path-tracer brick data", bricks * 4, max),
            ("path-tracer lists", lists * 4, max),
            (
                "path-tracer quad info rows",
                u64::from(rows),
                u64::from(limits.max_texture_dimension_2d),
            ),
            ("path-tracer bricks", coarse, max),
        ];
        if let Some(&(what, needed, available)) = needs.iter().find(|(_, n, a)| n > a) {
            self.clear_world();
            return Err(UpdateError::TooLarge {
                what,
                needed,
                available,
            });
        }
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let swap = |b: &mut wgpu::Buffer, size: u64, label: &str, e: &mut wgpu::CommandEncoder| {
            let old = std::mem::replace(
                b,
                gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: None,
                    size: 4,
                    usage: wgpu::BufferUsages::STORAGE,
                    mapped_at_creation: false,
                }),
            );
            *b = grown(gpu, e, old, size, label);
        };
        swap(&mut world.quads, needs[0].1, needs[0].0, &mut encoder);
        swap(&mut world.brick_data, needs[1].1, needs[1].0, &mut encoder);
        swap(&mut world.lists, needs[2].1, needs[2].0, &mut encoder);
        // The copies go first: writes queued now land after this submission.
        gpu.queue.submit([encoder.finish()]);
        for (at, data) in &patch.quads {
            let at = u64::from(*at) * std::mem::size_of::<Quad>() as u64;
            gpu.queue
                .write_buffer(&world.quads, at, bytemuck::cast_slice(data));
        }
        for (at, data) in &patch.brick_data {
            gpu.queue.write_buffer(
                &world.brick_data,
                u64::from(*at) * 4,
                bytemuck::cast_slice(data),
            );
        }
        for (at, data) in &patch.lists {
            gpu.queue
                .write_buffer(&world.lists, u64::from(*at) * 4, bytemuck::cast_slice(data));
        }
        // A moved grid (M22 task 1) has a coarse array of another size and another box.
        if world.bricks.size() != coarse {
            world.bricks = pool_buffer(
                &gpu.device,
                "path-tracer bricks",
                bytemuck::cast_slice(world.layout.bricks()),
            );
        } else {
            gpu.queue.write_buffer(
                &world.bricks,
                0,
                bytemuck::cast_slice(world.layout.bricks()),
            );
        }
        let d = world.layout.dims();
        world.grid_min = world.layout.grid_min();
        world.dims = [d.x, d.y, d.z];
        if rows > world.quad_info.0.height() {
            world.quad_info = quad_info_texture(gpu, &vec![[0, 0]; quads as usize]);
        }
        world.quad_count = quads as u32;
        world.water = water_layer(
            world.layout.infos(),
            textures,
            "minecraft:block/water_still",
        );
        world.water_flow =
            water_layer(world.layout.infos(), textures, "minecraft:block/water_flow");
        let old_grid = world.stats.gpu_bytes;
        world.stats.quads = u64::from(world.layout.quad_count());
        world.stats.gpu_bytes = old_grid
            .saturating_sub(world.grid_bytes)
            .saturating_add(world.layout.bytes());
        world.grid_bytes = world.layout.bytes();
        world.light_key = None;
        self.prepare_lights(gpu);
        self.restart();
        Ok(())
    }

    /// Uploads `textures` in place of the world's texture array (and its LabPBR maps),
    /// keeping its geometry: the array must keep every layer the quads use
    /// ([`TextureArray::keeps_layers`]), as a grown one does (M22 task 2). The light set is
    /// rebuilt (layer emission may change) and the accumulation restarts.
    pub fn set_textures(
        &mut self,
        gpu: &GpuContext,
        textures: &TextureArray,
    ) -> Result<(), RenderError> {
        let Some(world) = self.world.as_mut() else {
            return Ok(());
        };
        let gpu_textures = textures::upload(gpu, textures)?;
        let (normal_maps, specular_maps, has_pbr) = match textures::upload_pbr(gpu, textures)? {
            Some((n, s)) => (n, s, true),
            None => (
                textures::default_map(gpu, DEFAULT_NORMAL),
                textures::default_map(gpu, DEFAULT_SPECULAR),
                false,
            ),
        };
        let old = world.textures.bytes + world.normal_maps.bytes + world.specular_maps.bytes;
        let new = gpu_textures.bytes + normal_maps.bytes + specular_maps.bytes;
        world.stats.gpu_bytes = world.stats.gpu_bytes.saturating_sub(old) + new;
        world.textures = gpu_textures;
        world.normal_maps = normal_maps;
        world.specular_maps = specular_maps;
        world.has_pbr = has_pbr;
        world.animator = textures::TextureAnimator::new(textures.animations().clone());
        world.layer_emission = layer_emission(textures);
        world.water = water_layer(
            world.layout.infos(),
            textures,
            "minecraft:block/water_still",
        );
        world.water_flow =
            water_layer(world.layout.infos(), textures, "minecraft:block/water_flow");
        world.light_key = None;
        self.prepare_lights(gpu);
        self.props_stale = true;
        self.restart();
        Ok(())
    }

    /// Drops the uploaded world and its far terrain (only the sky is drawn afterwards).
    pub fn clear_world(&mut self) {
        self.world = None;
        self.props_stale = true;
        self.far = None;
        self.restart();
    }

    /// Uploads far terrain (M8 task 7), walked after the quad grid by every ray (shadows
    /// too), replacing any previous far terrain, and restarts the accumulation. `field` must
    /// be built with the quad grid's mesh origin. Fails with [`RenderError::DeviceLimit`] if
    /// its buffer exceeds the storage-buffer limit.
    pub fn upload_far(&mut self, gpu: &GpuContext, field: &FarField) -> Result<(), RenderError> {
        let device = &gpu.device;
        let limits = device.limits();
        let max = limits
            .max_storage_buffer_binding_size
            .min(limits.max_buffer_size);
        if field.bytes() > max {
            return Err(RenderError::DeviceLimit {
                what: "path-tracer far terrain",
                needed: field.bytes(),
                available: max,
            });
        }
        self.far_generation += 1;
        let generation = self.far_generation;
        self.far = (!field.is_empty()).then(|| {
            log::info!(
                "path tracer far terrain: {:.1} MiB on the GPU",
                field.bytes() as f64 / 1048576.0
            );
            GpuFar {
                // COPY_DST: the lights rewrite the columns' light words.
                buffer: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("aktis pt far terrain"),
                    contents: bytemuck::cast_slice(&field.data),
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                }),
                light_offset: field.light_offset,
                source: field.lights.clone(),
                generation,
                corner: field.corner,
                height_offset: field.height_offset,
                max_y: field.max_y,
                dims: [
                    field.chunks[0],
                    field.chunks[1],
                    field.groups[0],
                    field.groups[1],
                ],
                // w: the columns' light words (M22 task 6).
                misc: [
                    field.chunk_offset,
                    field.column_offset,
                    field.water_texel,
                    field.light_offset,
                ],
                bytes: field.bytes(),
            }
        });
        self.restart();
        Ok(())
    }

    /// Sets the image mask used when the camera's aperture shape is
    /// [`ApertureShape::Mask`] (`None`: such a lens is a circle). Restarts the image.
    pub fn set_aperture_mask(&mut self, mask: Option<LensMask>) {
        let generation = self.user_mask.as_ref().map_or(0, |(_, g)| g + 1);
        self.user_mask = mask.map(|m| (m, generation));
        self.restart();
    }

    /// Makes the lens texture hold `shape`'s mask; returns whether the shader should sample
    /// it (false: a circle, or a missing user mask).
    fn prepare_lens(&mut self, gpu: &GpuContext, shape: ApertureShape) -> bool {
        let key = match shape {
            ApertureShape::Circle => return false,
            ApertureShape::Mask => match &self.user_mask {
                Some((_, g)) => LensKey::User(*g),
                None => return false,
            },
            s => LensKey::Shape(s),
        };
        if self.lens.2 != Some(key) {
            let mask = match key {
                LensKey::User(_) => self.user_mask.as_ref().map(|(m, _)| m.clone()),
                LensKey::Shape(s) => LensMask::shape(s),
            };
            let Some(mask) = mask else {
                return false;
            };
            let size = (MASK_SIZE as u32, MASK_SIZE as u32 + 1);
            let (t, v) = lens_texture(gpu, size, &mask.cdf_texels());
            self.lens = (t, v, Some(key));
        }
        true
    }

    /// Drops the far terrain.
    pub fn clear_far(&mut self) {
        if self.far.take().is_some() {
            self.restart();
        }
    }

    /// Whether the uploaded world has water surfaces (traced as water, ADR 0013).
    pub fn has_water(&self) -> bool {
        self.world
            .as_ref()
            .is_some_and(|w| w.water != 0 || w.water_flow != 0)
    }

    /// Number of emissive quads sampled as lights in the uploaded world (0 without a world).
    pub fn light_count(&self) -> u32 {
        self.world.as_ref().map_or(0, |w| w.light_count)
    }

    /// Sets the material overrides resolved for the uploaded world
    /// ([`MaterialMap::resolve`], M14 task 1). The material table, the per-quad info and the
    /// light set follow on the next pass; restarts the accumulation when they change.
    pub fn set_materials(&mut self, map: MaterialMap) {
        if self.materials.0 != map {
            self.materials = (map, self.materials.1 + 1);
            self.restart();
        }
    }

    /// Rebuilds the light set and the per-quad info of the world when the materials, the
    /// PBR setting or the light-grid cell size changed since they were built. Emitters: quads
    /// with an emission override (its value), else the brighter of their light level ÷ 15
    /// and (with PBR) their layer's mean map emission; power = area × that.
    fn prepare_lights(&mut self, gpu: &GpuContext) {
        let pbr = self.settings.pbr;
        // 0 = no grid (tests and comparisons); otherwise within the allowed range.
        let cell = match self.settings.light_cell {
            0 => 0,
            c => c.clamp(
                *crate::LIGHT_CELL_RANGE.start(),
                *crate::LIGHT_CELL_RANGE.end(),
            ),
        };
        let materials = &self.materials;
        let far = self.far.as_ref();
        let Some(world) = self.world.as_mut() else {
            return;
        };
        let key = LightKey {
            materials: materials.1,
            pbr: pbr && world.has_pbr,
            cell,
            far: far.map_or(0, |f| f.generation),
        };
        if world.light_key == Some(key) {
            return;
        }
        let map = &materials.0;
        let infos = world.layout.infos();
        let mut info: Vec<[u32; 2]> = vec![[0, 0]; infos.len()];
        let mut emitters = Vec::new();
        let (mut any, mut refractive) = (false, false);
        for (i, q) in infos.iter().enumerate() {
            let entry = map.entry(q.state);
            info[i][0] = u32::from(entry);
            let m = map.material(q.state);
            any |= entry != 0;
            refractive |= m.refractive();
            let e = m.emission().unwrap_or_else(|| {
                let map_e = if key.pbr {
                    world
                        .layer_emission
                        .get(usize::from(q.layer))
                        .copied()
                        .unwrap_or(0.0)
                } else {
                    0.0
                };
                (f32::from(q.level) / 15.0).max(map_e)
            });
            if e > 0.0 {
                emitters.push(Emitter {
                    quad: i as u32,
                    block: q.block(),
                    power: q.area * e,
                });
            }
        }
        // Far columns whose top glows (M22 task 6): the override's emission, else the light
        // level; no textures, so no map emission.
        let far_emitters = far.map_or_else(Vec::new, |f| {
            f.source.emitters(|state, level| {
                map.material(state)
                    .emission()
                    .unwrap_or(f32::from(level) / 15.0)
            })
        });
        let set = LightSet::build_with_far(emitters, far_emitters, (cell > 0).then_some(cell));
        for (quad, block, share) in set.quad_blocks() {
            let slot = &mut info[quad as usize];
            slot[0] |= (block + 1) << 8;
            slot[1] = share.to_bits();
        }
        let (records, layout) = set.records();
        let limits = gpu.device.limits();
        let max = limits
            .max_storage_buffer_binding_size
            .min(limits.max_buffer_size);
        let bytes: &[u8] = bytemuck::cast_slice(&records);
        let set = if bytes.len() as u64 > max {
            log::warn!(
                "light set of {} bytes exceeds the storage-buffer limit; no light sampling",
                bytes.len()
            );
            LightSet::default()
        } else {
            set
        };
        let (records, layout) = if set.is_empty() {
            (vec![[0u32; 4]], crate::lights::RecordLayout::default())
        } else {
            (records, layout)
        };
        if let Some(f) = far {
            let words = f.source.light_words(set.far_columns());
            gpu.queue.write_buffer(
                &f.buffer,
                u64::from(f.light_offset) * 4,
                bytemuck::cast_slice(&words),
            );
        }
        write_quad_info(gpu, &world.quad_info.0, &info);
        world.lights = storage(
            &gpu.device,
            "aktis pt lights",
            bytemuck::cast_slice(&records),
        );
        world.light_count = set.near_quads() as u32;
        world.light_blocks = set.len() as u32;
        world.light_power = set.total_power();
        world.light_layout = [
            layout.quads,
            layout.cells,
            layout.entries,
            layout.near_quads,
        ];
        world.far_lights = set.far_len() as u32;
        world.far_light_grid = set.far_grid().map_or([0; 4], |g| {
            [g.min.x, g.min.y, g.dims.x as i32, g.dims.y as i32]
        });
        world.far_light_misc = [layout.far_cells, layout.first_far, 0, 0];
        (world.light_grid, world.light_dims) = set.grid().map_or(([0.0; 4], [0; 4]), |g| {
            (
                g.min.as_vec3().extend(g.cell as f32).to_array(),
                [g.dims.x, g.dims.y, g.dims.z, 0],
            )
        });
        world.has_materials = any;
        world.has_refractive = refractive;
        world.light_key = Some(key);
        log::info!(
            "path tracer lights: {} quads in {} blocks, {} far columns{}",
            world.light_count,
            world.light_blocks - world.far_lights,
            world.far_lights,
            set.grid().map_or(String::new(), |g| format!(
                ", grid {}×{}×{} cells of {}",
                g.dims.x, g.dims.y, g.dims.z, g.cell
            ))
        );
    }

    /// Whether the uploaded world has LabPBR maps (false without a world).
    pub fn has_pbr_maps(&self) -> bool {
        self.world.as_ref().is_some_and(|w| w.has_pbr)
    }

    /// Counts for the uploaded world and far terrain; zero if none.
    pub fn stats(&self) -> PtStats {
        let mut stats = self.world.as_ref().map(|w| w.stats).unwrap_or_default();
        if let Some(far) = &self.far {
            stats.far_bytes = far.bytes;
            stats.gpu_bytes += far.bytes;
        }
        stats
    }

    /// The output colour texture (for readback), if a pass has been rendered.
    pub fn output_texture(&self) -> Option<&wgpu::Texture> {
        self.target.as_ref().map(|t| &t.texture)
    }

    /// Reads the denoiser features of the current accumulation back to the CPU (blocks until
    /// the GPU is done). `None` before the first pass or after a reset; the features are
    /// written by the path view and the two AOV views.
    pub fn read_features(&self, gpu: &GpuContext) -> Result<Option<Features>, RenderError> {
        let Some(target) = self.target.as_ref().filter(|_| self.samples > 0) else {
            return Ok(None);
        };
        let bytes = readback::read_buffer(gpu, &target.features)?;
        let sums: &[[f32; 4]] = bytemuck::cast_slice(&bytes);
        Ok(Some(Features::from_sums(target.size, sums)))
    }

    /// Records the first-hit depth feature in the path view (M20 task 5, temporal
    /// denoising), read with [`Self::read_depth`]. A change takes effect at the next
    /// render and restarts the accumulation; off, the feature costs one 8-byte buffer.
    pub fn set_depth_feature(&mut self, on: bool) {
        self.depth_feature = on;
    }

    /// Reads the depth feature back (blocks until the GPU is done): per pixel, rows top to
    /// bottom, the mean distance from the camera ray's origin to the first scattering point
    /// (surface, cloud or fog event) over the samples that hit something, or
    /// [`crate::passes::NO_DEPTH`] where fewer than half the pixel's samples did. `None`
    /// when the feature isn't recorded (see [`Self::set_depth_feature`]; path view only)
    /// or before the first pass.
    pub fn read_depth(&self, gpu: &GpuContext) -> Result<Option<Vec<f32>>, RenderError> {
        let Some(target) = self
            .target
            .as_ref()
            .filter(|t| t.records_depth && self.samples > 0)
        else {
            return Ok(None);
        };
        let depth = readback::read_buffer(gpu, &target.depth)?;
        let features = readback::read_buffer(gpu, &target.features)?;
        Ok(Some(depth_means(
            bytemuck::cast_slice(&depth),
            bytemuck::cast_slice(&features),
        )))
    }

    /// Identifies the current accumulation and how many passes it has.
    pub fn stamp(&self) -> Stamp {
        Stamp {
            accumulation: self.accumulation,
            samples: self.samples,
            mix: self.mix_key(),
        }
    }

    /// Whether the output texture shows a denoised image (until the next pass or
    /// [`Self::show_raw`]).
    pub fn showing_denoised(&self) -> bool {
        self.shown == Shown::Denoised
    }

    /// Reads the path view's mean colour (with passes: the light groups mixed as shown) and
    /// the denoiser features back to the CPU (blocks until the GPU is done), and the pass
    /// layers when there are any. `None` outside the path view or before the first pass.
    pub fn denoise_input(&self, gpu: &GpuContext) -> Result<Option<DenoiseInput>, RenderError> {
        Ok(self
            .read_accumulation(gpu)?
            .map(|acc| acc.denoise_input_shown(&self.look, self.drawn_show, self.stamp())))
    }

    /// Reads the path view's raw sums back to the CPU (blocks until the GPU is done), for a
    /// render dump (M15 task 6). `None` outside the path view or before the first pass.
    pub fn read_accumulation(&self, gpu: &GpuContext) -> Result<Option<Accumulation>, RenderError> {
        if self.settings.view != PtView::Path {
            return Ok(None);
        }
        let Some(target) = self.target.as_ref().filter(|_| self.samples > 0) else {
            return Ok(None);
        };
        let accum = readback::read_buffer(gpu, &target.accum)?;
        let features = readback::read_buffer(gpu, &target.features)?;
        Ok(Some(Accumulation {
            tile: self.tile.map(|tile| Placement {
                tile,
                image: self.image_size,
            }),
            size: target.size,
            layers: target.layers,
            samples: self.samples,
            accum: bytemuck::cast_slice(&accum).to_vec(),
            features: bytemuck::cast_slice(&features).to_vec(),
        }))
    }

    /// Starts a new accumulation from `acc`'s sums (a render dump, M15 task 6): the next pass
    /// adds to them. Its layers must be the ones the settings ask for (passes, adaptive
    /// sampling) in the path view; set the seed offset ([`Self::set_seed_offset`]) so that
    /// the next pass's sample index follows the dump's.
    pub fn load_accumulation(
        &mut self,
        gpu: &GpuContext,
        acc: &Accumulation,
    ) -> Result<(), RenderError> {
        if self.settings.view != PtView::Path {
            return Err(RenderError::MissingInput("the path view (to load a dump)"));
        }
        if acc.layers != self.wanted_layers() {
            return Err(RenderError::MissingInput(
                "the dump's passes and adaptive sampling settings",
            ));
        }
        if !acc.is_consistent() || acc.samples == 0 {
            return Err(RenderError::MissingInput("a complete dump"));
        }
        if acc.tile.map(|t| t.tile) != self.tile {
            return Err(RenderError::MissingInput(
                "a dump of the tile being rendered",
            ));
        }
        if let Some(t) = acc.tile {
            self.image_size = t.image;
        }
        self.ensure_target(gpu, acc.size, acc.layers)?;
        self.restart();
        let target = self.target.as_ref().expect("target just created");
        gpu.queue
            .write_buffer(&target.accum, 0, bytemuck::cast_slice(&acc.accum));
        gpu.queue
            .write_buffer(&target.features, 0, bytemuck::cast_slice(&acc.features));
        // Dumps hold no depth feature: it counts only the passes from here on.
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("aktis path tracer depth clear"),
            });
        encoder.clear_buffer(&target.depth, 0, None);
        gpu.queue.submit([encoder.finish()]);
        self.samples = acc.samples;
        let look = self.look;
        self.show_raw(gpu, look);
        self.count_converged(gpu)
    }

    /// Sets the number added to every pass's sample index (0 by default): renders of one
    /// image with offsets far enough apart trace different samples, so their dumps can be
    /// merged (M15 task 6). Takes effect from the next pass.
    pub fn set_seed_offset(&mut self, offset: u32) {
        self.seed_offset = offset;
    }

    /// The seed offset ([`Self::set_seed_offset`]).
    pub fn seed_offset(&self) -> u32 {
        self.seed_offset
    }

    /// Renders only `tile`'s render rectangle of the image (M15 task 9; `None`: all of it,
    /// the default). The camera and the pixels' random seeds stay those of the whole image
    /// ([`aktis_render::FrameInput::resolution`]), so a tile's samples are the untiled
    /// render's at those pixels; the output texture and accumulation cover the tile only,
    /// and [`Self::read_accumulation`] records where it sits. Changing it restarts the
    /// accumulation.
    pub fn set_tile(&mut self, tile: Option<Tile>) {
        if self.tile != tile {
            self.tile = tile;
            self.restart();
        }
    }

    /// The tile being rendered ([`Self::set_tile`]).
    pub fn tile(&self) -> Option<Tile> {
        self.tile
    }

    /// The largest tile this device renders with the current settings (passes and adaptive
    /// sampling change the accumulation's size): its texture and storage-buffer limits
    /// ([`crate::tiles::TilePlan::new`]).
    pub fn tile_limit(&self, gpu: &GpuContext) -> Limit {
        let limits = gpu.device.limits();
        let max = limits
            .max_storage_buffer_binding_size
            .min(limits.max_buffer_size);
        let mut limit =
            Limit::of_device(limits.max_texture_dimension_2d, max, self.layers_for_path());
        if let Some(side) = self.max_tile_side {
            limit.side = limit.side.min(side.max(1));
        }
        limit
    }

    /// Caps [`Self::tile_limit`]'s side, so tests can tile small images.
    #[doc(hidden)]
    pub fn set_max_tile_side(&mut self, side: Option<u32>) {
        self.max_tile_side = side;
    }

    /// Shows `image` in the output texture with `look` (exposure and tonemapper), if it
    /// belongs to the current accumulation at its current pass count and size; returns
    /// whether it did. A later pass or [`Self::show_raw`] replaces it.
    pub fn show_denoised(
        &mut self,
        gpu: &GpuContext,
        image: &DenoisedImage,
        look: Look,
    ) -> Result<bool, RenderError> {
        let stamp = self.stamp();
        let Some(target) = self.target.as_mut() else {
            return Ok(false);
        };
        if image.stamp != stamp
            || image.size != target.size
            || image.color.len() != (target.size.0 * target.size.1) as usize
            || self.settings.view != PtView::Path
        {
            return Ok(false);
        }
        let data: Vec<[f32; 4]> = image
            .color
            .iter()
            .map(|c| [c[0], c[1], c[2], 1.0])
            .collect();
        let bytes: &[u8] = bytemuck::cast_slice(&data);
        let buffer = target.denoised.get_or_insert_with(|| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("aktis path tracer denoised image"),
                size: bytes.len() as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        gpu.queue.write_buffer(buffer, 0, bytes);
        let target = self.target.as_ref().expect("checked above");
        self.display(
            gpu,
            target,
            target.denoised.as_ref().expect("just set"),
            1,
            look,
        );
        self.look = look;
        self.drawn_show = self.settings.show;
        self.shown = Shown::Denoised;
        Ok(true)
    }

    /// Shows the path view's accumulation again (after [`Self::show_denoised`], or with a new
    /// `look`) without tracing a pass. Does nothing outside the path view or before the first
    /// pass.
    pub fn show_raw(&mut self, gpu: &GpuContext, look: Look) {
        if self.settings.view != PtView::Path || self.samples == 0 {
            return;
        }
        if let Some(target) = self.target.as_ref() {
            self.display(gpu, target, &target.accum, target.layers, look);
        }
        self.look = look;
        self.drawn_show = self.settings.show;
        self.shown = Shown::Raw;
    }

    /// The exposure and tonemapper the output texture was last drawn with.
    pub fn look(&self) -> Look {
        self.look
    }

    /// Whether the accumulation has pass layers (M15 task 3; from the next pass after
    /// [`PathTracerSettings::passes`] changes).
    pub fn has_passes(&self) -> bool {
        self.target
            .as_ref()
            .is_some_and(|t| t.layers >= PASS_LAYERS)
    }

    /// Identifies the light-group mix (or the pass, [`PathTracerSettings::show`]) the shown
    /// colour uses: 0 without passes or for the image with every weight 1 (part of
    /// [`Stamp`], so a denoised image of another mix is stale).
    fn mix_key(&self) -> u64 {
        let layers = self.target.as_ref().map_or(0, |t| t.layers);
        let (mixing, weights) = mix_uniform(self.look, self.drawn_show, layers);
        if mixing == 0 {
            return 0;
        }
        // FNV-1a over the weights' bits.
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for w in weights {
            for x in w {
                h = (h ^ u64::from(x.to_bits())).wrapping_mul(0x0100_0000_01b3);
            }
        }
        h.max(1)
    }

    /// GPU time each [`RenderEngine::render`] may spend on passes (M15 task 8): with a
    /// budget it traces as many bands of rows as fit (measured, at least one band, ramping
    /// up), so a pass may span several calls, and traces nothing while the last call's work
    /// is still on the GPU (ADR 0056); `None` (the default) traces one whole pass per call,
    /// as render jobs need.
    pub fn set_frame_budget(&mut self, budget: Option<std::time::Duration>) {
        self.frame_budget = budget;
        self.bands_per_frame = 1;
    }

    /// The budget set with [`Self::set_frame_budget`].
    pub fn frame_budget(&self) -> Option<std::time::Duration> {
        self.frame_budget
    }

    /// Bands of rows the next `render` traces under a budget (a pass is
    /// [`Self::bands_per_pass`] bands; 1 without a budget, which traces whole passes).
    pub fn bands_per_frame(&self) -> u32 {
        self.bands_per_frame
    }

    /// Bands one pass is split into at the current size (1 before the first render).
    pub fn bands_per_pass(&self) -> u32 {
        self.target.as_ref().map_or(1, |t| t.band_count)
    }

    /// Whether the last budgeted `render`'s work is still running on the GPU (polls the
    /// device without blocking).
    fn gpu_busy(&self, gpu: &GpuContext) -> bool {
        use std::sync::atomic::Ordering;
        if !self.in_flight.load(Ordering::Acquire) {
            return false;
        }
        let _ = gpu.device.poll(wgpu::PollType::Poll);
        self.in_flight.load(Ordering::Acquire)
    }

    /// GPU time per pass from the last measured batch (under a frame budget).
    pub fn pass_time(&self) -> Option<std::time::Duration> {
        self.pass_time
    }

    /// Whether pass times come from GPU timestamps (else from when the GPU reports done).
    pub fn has_gpu_timer(&self) -> bool {
        self.timer.uses_timestamps()
    }

    /// The bands this `render` traces: without a budget the rest of the pass (a whole
    /// pass); under a budget, as many as fit (updated from the last measured batch), never
    /// more than the samples left up to the limit, and at least one.
    fn bands_this_call(&mut self, gpu: &GpuContext, band_count: u32) -> u32 {
        let Some(budget) = self.frame_budget else {
            return band_count - self.next_band.min(band_count - 1);
        };
        if let Some((time, bands)) = self.timer.poll(gpu) {
            self.pass_time = Some(time / bands.max(1) * band_count);
            self.bands_per_frame = next_pass_count(
                budget,
                time,
                bands,
                self.bands_per_frame,
                MAX_PASSES_PER_FRAME.saturating_mul(band_count),
            );
        }
        let left = u64::from(self.sample_cap().saturating_sub(self.samples))
            * u64::from(band_count)
            - u64::from(self.next_band).min(u64::from(band_count));
        (u64::from(self.bands_per_frame).min(left.max(1))) as u32
    }

    /// Tonemaps `image` (`layers` `vec4` per pixel, the first rgb sum and count; with pass
    /// layers mixed by `look`'s light groups, or the pass [`PathTracerSettings::show`]
    /// picks) into the output texture.
    fn display(
        &self,
        gpu: &GpuContext,
        target: &Target,
        image: &wgpu::Buffer,
        layers: u32,
        look: Look,
    ) {
        let (mixing, mix) = mix_uniform(look, self.settings.show, layers);
        let uniform = DisplayUniform {
            size: [
                target.size.0,
                target.size.1,
                u32::from(self.transparent),
                look.tonemapper.code(),
            ],
            params: [look.scale(), 0.0, 0.0, 0.0],
            passes: [layers, mixing, 0, 0],
            mix,
        };
        let uniform = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("aktis path tracer display"),
                contents: bytemuck::bytes_of(&uniform),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("aktis path tracer display"),
            layout: &self.display_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: image.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&target.view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: target.features.as_entire_binding(),
                },
            ],
        });
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("aktis path tracer display"),
            });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("aktis path tracer display"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.display_pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.dispatch_workgroups(
                target.size.0.div_ceil(WORKGROUP),
                target.size.1.div_ceil(WORKGROUP),
                1,
            );
        }
        gpu.queue.submit([encoder.finish()]);
    }

    /// Starts a new accumulation: the next pass overwrites the sums.
    /// Re-meshes and uploads the props when they changed (restarting the accumulation).
    fn prepare_props(&mut self, gpu: &GpuContext, props: &[aktis_scene::Prop]) {
        if self.props_stale {
            self.props_stale = false;
            self.upload_prop_layer(gpu, &crate::props::PropLayer::default());
            if let Some(s) = &mut self.prop_source {
                s.invalidate();
            }
        }
        if self.world.is_none() {
            return;
        }
        let Some(meshes) = self.prop_source.as_mut().and_then(|s| s.update(props)) else {
            return;
        };
        let layer = crate::props::PropLayer::build(&meshes);
        self.upload_prop_layer(gpu, &layer);
        self.restart();
    }

    /// Writes `layer` to the prop buffers.
    fn upload_prop_layer(&mut self, gpu: &GpuContext, layer: &crate::props::PropLayer) {
        let mut table = vec![0u8; PROP_TABLE_BYTES as usize];
        let n = layer.boxes.len().min(crate::props::MAX_PROP_BOXES);
        table[..4].copy_from_slice(&(n as u32).to_le_bytes());
        let boxes: &[u8] = bytemuck::cast_slice(&layer.boxes[..n]);
        table[16..16 + boxes.len()].copy_from_slice(boxes);
        gpu.queue.write_buffer(&self.prop_table, 0, &table);
        if !layer.quads.is_empty() {
            self.prop_quads = storage(
                &gpu.device,
                "aktis path tracer prop quads",
                bytemuck::cast_slice(&layer.quads),
            );
        }
    }

    fn restart(&mut self) {
        self.samples = 0;
        self.next_band = 0;
        self.converged = None;
        self.counting = None;
        self.count_due = false;
        self.accumulation += 1;
        self.shown = Shown::Raw;
    }

    /// Samples per pixel the current view needs: one for the debug views.
    fn target_samples(&self) -> u32 {
        if self.settings.view.is_progressive() {
            self.settings.target_spp.max(1)
        } else {
            1
        }
    }

    /// Samples to trace for now: the target, or the sample limit when it is lower.
    fn sample_cap(&self) -> u32 {
        self.target_samples()
            .min(self.sample_limit.unwrap_or(u32::MAX))
            .max(1)
    }

    /// Accumulation layers the settings ask for in the path view: [`PASS_LAYERS`] with
    /// passes, else 1; one more with adaptive sampling.
    fn wanted_layers(&self) -> u32 {
        if self.settings.view != PtView::Path {
            return 1;
        }
        self.layers_for_path()
    }

    /// Accumulation layers of the path view with the current settings.
    fn layers_for_path(&self) -> u32 {
        let base = if self.settings.passes { PASS_LAYERS } else { 1 };
        base + u32::from(self.settings.adaptive)
    }

    /// Adaptive sampling's noise threshold for the shader: 0 when off or outside the path
    /// view.
    fn noise_threshold(&self) -> f32 {
        if self.settings.adaptive && self.settings.view == PtView::Path {
            self.settings.noise.clamp(
                *crate::adaptive::NOISE_RANGE.start(),
                *crate::adaptive::NOISE_RANGE.end(),
            )
        } else {
            0.0
        }
    }

    /// Counts the converged pixels (adaptive sampling) from a read-back of the accumulation,
    /// waiting for it (a loaded dump; passes count with [`Self::start_count`]).
    fn count_converged(&mut self, gpu: &GpuContext) -> Result<(), RenderError> {
        let threshold = self.noise_threshold();
        let Some(target) = self.target.as_ref().filter(|_| threshold > 0.0) else {
            self.converged = None;
            return Ok(());
        };
        let bytes = readback::read_buffer(gpu, &target.accum)?;
        self.converged = Some(crate::adaptive::count(
            bytemuck::cast_slice(&bytes),
            target.layers,
            threshold,
            self.look.scale(),
        ));
        Ok(())
    }

    /// Starts adaptive sampling's count without waiting (M21 task 11): copies the
    /// accumulation to a buffer that is mapped when the GPU gets there and counted on a
    /// worker thread; [`Self::collect_count`] takes the result a pass or two later.
    fn start_count(&mut self, gpu: &GpuContext) {
        let threshold = self.noise_threshold();
        let Some(target) = self.target.as_ref().filter(|_| threshold > 0.0) else {
            return;
        };
        let size = target.accum.size();
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("aktis path tracer count readback"),
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("aktis path tracer count readback"),
            });
        encoder.copy_buffer_to_buffer(&target.accum, 0, &buffer, 0, size);
        gpu.queue.submit([encoder.finish()]);
        let (tx, result) = std::sync::mpsc::channel();
        let (layers, scale) = (target.layers, self.look.scale());
        let mapped = buffer.clone();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            if let Err(e) = r {
                log::warn!("adaptive sampling count: {e}");
                return;
            }
            // Counting a large image takes milliseconds: not on the thread that polls.
            let spawned = std::thread::Builder::new()
                .name("aktis adaptive count".into())
                .spawn(move || {
                    let counted = mapped.get_mapped_range(..).map(|view| {
                        crate::adaptive::count(
                            bytemuck::cast_slice(&view),
                            layers,
                            threshold,
                            scale,
                        )
                    });
                    mapped.unmap();
                    match counted {
                        Ok(c) => {
                            let _ = tx.send(c);
                        }
                        Err(e) => log::warn!("adaptive sampling count: {e}"),
                    }
                });
            if let Err(e) = spawned {
                log::warn!("adaptive sampling count: {e}");
            }
        });
        self.counting = Some(PendingCount {
            accumulation: self.accumulation,
            result,
        });
    }

    /// Takes a finished count without blocking (polls the device once), then starts a due
    /// one when none is in flight.
    fn collect_count(&mut self, gpu: &GpuContext) {
        if self.counting.is_some() {
            let _ = gpu.device.poll(wgpu::PollType::Poll);
        }
        if let Some(pending) = self.counting.as_ref() {
            match pending.result.try_recv() {
                Ok(c) => {
                    if pending.accumulation == self.accumulation {
                        self.converged = Some(c);
                    }
                    self.counting = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.counting = None,
            }
        }
        if self.count_due && self.counting.is_none() {
            self.count_due = false;
            self.start_count(gpu);
        }
    }

    fn ensure_target(
        &mut self,
        gpu: &GpuContext,
        size: (u32, u32),
        layers: u32,
    ) -> Result<(), RenderError> {
        let size = (size.0.max(1), size.1.max(1));
        let records_depth = self.depth_feature && self.settings.view == PtView::Path;
        let rows = band_rows_within(
            size.0,
            if self.frame_budget.is_some() {
                BUDGET_PIXELS_PER_BAND
            } else {
                MAX_PIXELS_PER_DISPATCH
            },
        );
        if let Some(t) = self
            .target
            .as_mut()
            .filter(|t| t.size == size && t.layers == layers && t.records_depth == records_depth)
        {
            if t.band_rows != rows {
                // The budget was set or cleared: new bands. A pass part-way through can't go
                // on in other bands, so the image starts over then.
                (t.bands, t.band_stride, t.band_count) = make_bands(gpu, size, rows);
                t.band_rows = rows;
                if self.next_band > 0 {
                    self.restart();
                }
            }
            return Ok(());
        }
        let limits = gpu.device.limits();
        let pixels = u64::from(size.0) * u64::from(size.1);
        let max = limits
            .max_storage_buffer_binding_size
            .min(limits.max_buffer_size);
        for (what, bytes) in [
            (
                "path-tracer accumulation buffer",
                pixels * ACCUM_BYTES_PER_PIXEL * u64::from(layers),
            ),
            (
                "path-tracer feature buffer",
                pixels * FEATURE_BYTES_PER_PIXEL,
            ),
            (
                "path-tracer depth buffer",
                pixels * DEPTH_BYTES_PER_PIXEL * u64::from(records_depth),
            ),
        ] {
            if bytes > max {
                return Err(RenderError::DeviceLimit {
                    what,
                    needed: bytes,
                    available: max,
                });
            }
        }
        let accum = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("aktis path tracer accumulation"),
            size: pixels * ACCUM_BYTES_PER_PIXEL * u64::from(layers),
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let features = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("aktis path tracer features"),
            size: pixels * FEATURE_BYTES_PER_PIXEL,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let depth = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("aktis path tracer depth"),
            size: if records_depth {
                pixels * DEPTH_BYTES_PER_PIXEL
            } else {
                DEPTH_BYTES_PER_PIXEL
            },
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("aktis path tracer output"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OUTPUT_FORMAT,
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        // Band offsets never change for a size (and budget): write them once.
        let (bands, band_stride, band_count) = make_bands(gpu, size, rows);
        self.generations += 1;
        self.restart();
        self.target = Some(Target {
            size,
            layers,
            view: texture.create_view(&Default::default()),
            texture,
            accum,
            features,
            depth,
            records_depth,
            denoised: None,
            bands,
            band_stride,
            band_rows: rows,
            band_count,
            generation: self.generations,
        });
        Ok(())
    }
}

/// Texture layer + 1 of a water texture (`block/water_still` or `block/water_flow`,
/// translucent pass) if any quad of `grid` uses it, else 0. The shader treats those quads as
/// water (ADR 0013).
fn water_layer(infos: &[QuadInfo], textures: &TextureArray, texture: &str) -> u32 {
    let Ok(loc) = ResourceLocation::parse(texture) else {
        return 0;
    };
    let layer = textures.layer(&loc);
    let used = layer != MISSING_LAYER
        && infos
            .iter()
            .any(|q| u32::from(q.layer) == layer && u32::from(q.pass) == PASS_TRANSLUCENT);
    if used { layer + 1 } else { 0 }
}

/// The shaders' `passes.y` flag (1: weigh the pass layers) and `mix` uniform (the sun,
/// sky, block and emission weights, [`Show::weights`]) for `look` and `show` with `layers`
/// accumulation layers: no weighing without passes, nor for the image with every light
/// group at 1.
fn mix_uniform(look: Look, show: Show, layers: u32) -> (u32, [[f32; 4]; 4]) {
    let mixing = layers >= PASS_LAYERS && (look.mixes() || show != Show::Image);
    let weights = show.weights(look.groups).map(|w| w.extend(0.0).to_array());
    (u32::from(mixing), weights)
}

/// The display pass (`shaders/display.wgsl`) and its bind group layout.
fn display_pipeline(device: &wgpu::Device) -> (wgpu::ComputePipeline, wgpu::BindGroupLayout) {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("aktis path tracer display shader"),
        source: wgpu::ShaderSource::Wgsl(display_source().into()),
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("aktis path tracer display layout"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            storage_entry(1),
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::StorageTexture {
                    access: wgpu::StorageTextureAccess::WriteOnly,
                    format: OUTPUT_FORMAT,
                    view_dimension: wgpu::TextureViewDimension::D2,
                },
                count: None,
            },
            storage_entry(3),
        ],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("aktis path tracer display pipeline layout"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("aktis path tracer display pipeline"),
        layout: Some(&pipeline_layout),
        module: &shader,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    (pipeline, layout)
}

/// The per-quad info texture (binding 21, `Rg32Uint`, [`QUAD_INFO_WIDTH`] texels a row)
/// holding `info`.
fn quad_info_texture(gpu: &GpuContext, info: &[[u32; 2]]) -> (wgpu::Texture, wgpu::TextureView) {
    let rows = (info.len() as u32).div_ceil(QUAD_INFO_WIDTH).max(1);
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("aktis path tracer quad info"),
        size: wgpu::Extent3d {
            width: QUAD_INFO_WIDTH,
            height: rows,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rg32Uint,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    write_quad_info(gpu, &texture, info);
    let view = texture.create_view(&Default::default());
    (texture, view)
}

/// Writes `info` into the per-quad info texture (padded to whole rows).
fn write_quad_info(gpu: &GpuContext, texture: &wgpu::Texture, info: &[[u32; 2]]) {
    let rows = texture.height();
    let mut data = vec![[0u32; 2]; (rows * QUAD_INFO_WIDTH) as usize];
    data[..info.len()].copy_from_slice(info);
    gpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        bytemuck::cast_slice(&data),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(QUAD_INFO_WIDTH * 8),
            rows_per_image: Some(rows),
        },
        wgpu::Extent3d {
            width: QUAD_INFO_WIDTH,
            height: rows,
            depth_or_array_layers: 1,
        },
    );
}

/// Mean LabPBR emission (0–1, `_s` alpha 0–254 → 0–1, 255 = none) of each texture layer at
/// full size; empty without maps (M14 task 7: map-only emitters as lights).
fn layer_emission(textures: &TextureArray) -> Vec<f32> {
    let Some(data) = textures.specular_mip_data(0) else {
        return Vec::new();
    };
    let texels = (textures.size() * textures.size()) as usize;
    data.chunks_exact(4 * texels)
        .map(|layer| {
            let sum: f64 = layer
                .as_chunks::<4>()
                .0
                .iter()
                .map(|t| {
                    if t[3] == 255 {
                        0.0
                    } else {
                        f64::from(t[3]) / 254.0
                    }
                })
                .sum();
            (sum / texels as f64) as f32
        })
        .collect()
}

/// A world pool's storage buffer: written in place and copied when it grows (M22 task 5).
fn pool_buffer(device: &wgpu::Device, label: &str, data: &[u8]) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: data,
        usage: wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_DST
            | wgpu::BufferUsages::COPY_SRC,
    })
}

/// `buffer` at `size` bytes or more (a new buffer with the old contents copied in), or
/// `buffer` itself when it is large enough.
fn grown(
    gpu: &GpuContext,
    encoder: &mut wgpu::CommandEncoder,
    buffer: wgpu::Buffer,
    size: u64,
    label: &str,
) -> wgpu::Buffer {
    let size = size.next_multiple_of(4);
    if size <= buffer.size() {
        return buffer;
    }
    let new = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: buffer.usage(),
        mapped_at_creation: false,
    });
    encoder.copy_buffer_to_buffer(&buffer, 0, &new, 0, buffer.size());
    new
}

fn storage(device: &wgpu::Device, label: &str, data: &[u8]) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: data,
        usage: wgpu::BufferUsages::STORAGE,
    })
}

impl RenderEngine for PathTracer {
    fn name(&self) -> &'static str {
        "Path Tracer"
    }

    fn set_prop_source(&mut self, source: Option<aktis_render::mesh::PropSource>) {
        self.prop_source = source;
        self.props_stale = true;
        self.restart();
    }

    fn render(&mut self, gpu: &GpuContext, input: &FrameInput<'_>) -> Result<(), RenderError> {
        // Under a frame budget, add nothing while the last call's work is still running:
        // queued work would delay every UI frame behind it (ADR 0056).
        if self.frame_budget.is_some() && self.gpu_busy(gpu) {
            return Ok(());
        }
        let image = (input.resolution.0.max(1), input.resolution.1.max(1));
        let tile = self
            .tile
            .map(|t| t.render)
            .filter(|r| Rect::full(image).contains(r) && r.pixels() > 0)
            .unwrap_or(Rect::full(image));
        self.image_size = image;
        // Animated textures show their frame at the clock's time (M20 task 2). A new frame
        // means a new clock, which restarts the image anyway; restarting here too keeps an
        // image from mixing two frames.
        let changed = self.world.as_mut().is_some_and(|world| {
            let maps = world
                .has_pbr
                .then_some((&world.normal_maps.texture, &world.specular_maps.texture));
            world.animator.update(
                gpu,
                input.clock.time,
                &world.textures.texture,
                maps.map(|m| m.0),
                maps.map(|m| m.1),
            )
        });
        if changed && self.samples > 0 {
            self.restart();
        }
        self.ensure_target(gpu, tile.size(), self.wanted_layers())?;
        let band_count = self
            .target
            .as_ref()
            .expect("target just created")
            .band_count;
        let bands = self.bands_this_call(gpu, band_count);
        let shaped_lens = input.scene.camera.aperture > 0.0
            && self.prepare_lens(gpu, input.scene.camera.aperture_shape);
        let model = SkyModel::with_cache(input.scene, &mut self.sky_cache);
        self.transparent = input.scene.sky.transparent;
        self.look = Look::of(input.scene);
        self.drawn_show = self.settings.show;
        let sky_mode = self.prepare_sky(gpu, &model);
        if let Some(moon) = &model.moon {
            self.prepare_moon(gpu, moon.phase);
        }
        self.prepare_lights(gpu);
        self.prepare_props(gpu, &input.scene.props);
        if self.material_buffer.1 != self.materials.1 {
            let mut table = vec![GpuMaterial::NONE; MATERIAL_SLOTS];
            for (slot, m) in table.iter_mut().zip(self.materials.0.table()) {
                *slot = *m;
            }
            gpu.queue
                .write_buffer(&self.material_buffer.0, 0, bytemuck::cast_slice(&table));
            self.material_buffer.1 = self.materials.1;
        }
        let target = self.target.as_ref().expect("target just created");
        let world = self.world.as_ref().unwrap_or(&self.empty);
        let (mixing, mix) = mix_uniform(self.look, self.drawn_show, target.layers);

        let rig = CameraRig::new(&input.scene.camera, world.origin, image);
        let (shutter_count, shutter) = shutter_uniform(input.shutter, world.origin, image);
        let scene = input.scene;
        let sun = scene.sun.direction();
        let view = match self.settings.view {
            PtView::Path => VIEW_PATH,
            PtView::Albedo => VIEW_ALBEDO,
            PtView::NormalMap => VIEW_NORMAL_MAP,
            PtView::SpecularMap => VIEW_SPECULAR_MAP,
            PtView::AlbedoAov => VIEW_ALBEDO_AOV,
            PtView::NormalAov => VIEW_NORMAL_AOV,
        };
        let sky = SKY_SRGB.map(|c| srgb_to_linear(c) * scene.sky.intensity.max(0.0));
        let g = world.grid_min.as_vec3();
        let fog = FogModel::new(&scene.fog, world.origin.y);
        let clip = aktis_render::preview::clip_uniform(&scene.clip, world.origin);
        let cloud_layer = self.clouds.as_ref().and_then(|map| {
            aktis_render::sky::clouds::CloudLayer::new(&scene.clouds, map.size, world.origin)
        });
        let water = &scene.water;
        let wave_uniform =
            aktis_render::water::Waves::new(water, world.origin, input.clock.time).uniform();
        let mut frame = FrameUniform {
            eye: rig.eye.extend(rig.tan_half_fov).to_array(),
            forward: rig.forward.extend(rig.aspect).to_array(),
            right: rig.right.extend(rig.shift.x).to_array(),
            up: rig.up.extend(rig.shift.y).to_array(),
            // w: the ring round the chunks (the detail area is inside it, M22).
            grid_min: g.extend(RING as f32).to_array(),
            dims: [
                world.dims[0],
                world.dims[1],
                world.dims[2],
                world.quad_count,
            ],
            size: [target.size.0, target.size.1, self.samples, view],
            sun: sun.extend(scene.sun.intensity.max(0.0)).to_array(),
            sky: [sky[0], sky[1], sky[2], 0.0],
            params: [scene.camera.exposure.exp2(), world.light_power, 0.0, 0.0],
            passes: [
                target.layers,
                mixing,
                self.seed_offset,
                u32::from(target.records_depth),
            ],
            mix,
            tile: [tile.x, tile.y, image.0, image.1],
            clip_min: clip.0,
            clip_max: clip.1,
            light_layout: world.light_layout,
            light_grid: world.light_grid,
            light_dims: world.light_dims,
            far_light_grid: world.far_light_grid,
            far_light_misc: world.far_light_misc,
            config2: [
                self.settings.sun_mode.code(),
                u32::from(world.has_refractive),
                u32::from(world.has_materials),
                scene.post.tonemapper.code(),
            ],
            config3: [
                scene.block_light.strength(),
                self.settings
                    .transmissivity_cap
                    .clamp(1.0, crate::MAX_TRANSMISSIVITY_CAP),
                self.noise_threshold(),
                0.0,
            ],
            config: [
                self.settings.max_bounces,
                ROULETTE_START,
                u32::from(world.has_pbr),
                u32::from(world.has_pbr && self.settings.pbr),
            ],
            sun_light: model
                .light_irradiance
                .extend(model.sun_cos_radius)
                .to_array(),
            sun_disk: model.light_disk_radiance().extend(0.0).to_array(),
            perez: model.perez.map(|p| p.extend(0.0).to_array()),
            zenith: model.zenith.extend(0.0).to_array(),
            lights: [
                // No light samples with the mode off or the glow turned down to nothing.
                if self.settings.light_mode == LightMode::None
                    || scene.block_light.strength() <= 0.0
                {
                    0
                } else {
                    world.light_blocks
                },
                world.water,
                // Animation frames get their own noise; a still (and frame 0) keeps seed 0.
                input.clock.frame.unwrap_or(0),
                self.settings.light_mode.code(),
            ],
            fog: [
                if fog.enabled() { fog.density } else { 0.0 },
                fog.falloff,
                fog.base,
                fog.g,
            ],
            fog_color: fog.albedo.extend(fog.layer_count as f32).to_array(),
            far_min: self.far.as_ref().map_or([0.0; 4], |f| {
                [f.corner[0], f.height_offset, f.corner[1], f.max_y]
            }),
            far_dims: self.far.as_ref().map_or([0; 4], |f| f.dims),
            far_misc: self.far.as_ref().map_or([0; 4], |f| f.misc),
            lens: [
                rig.aperture,
                rig.focus_distance,
                if shaped_lens { 1.0 } else { 0.0 },
                rig.eye_separation,
            ],
            motion: [shutter_count, 0, 0, 0],
            sky_mode: [
                sky_mode[0],
                u32::from(input.scene.sky.transparent),
                sky_mode[1],
                0,
            ],
            sky_scale: [model.intensity, model.sky_seen, model.sun_seen, 0.0],
            sky_rot: {
                let r = model.rotation.transpose(); // rows of world → map
                [r.x_axis, r.y_axis, r.z_axis].map(|row| row.extend(0.0).to_array())
            },
            light: model
                .light_dir
                .extend(if model.moon.is_some() { 1.0 } else { 0.0 })
                .to_array(),
            moon: model.moon.map_or([0.0; 4], |m| {
                let radius = model.sun_cos_radius.clamp(-1.0, 1.0).acos();
                m.seen_radiance.extend(radius.tan()).to_array()
            }),
            night: model.night_glow.extend(model.stars).to_array(),
            fog_layers: fog.layers.map(|l| [l.height, l.thickness, l.density, 0.0]),
            water: [
                water.absorption_distance(),
                water.scattering(),
                water.plane.surface_y() - world.origin.y as f32,
                0.0,
            ],
            water_color: water.plane_color().extend(0.0).to_array(),
            water_misc: [
                world.water_flow,
                self.far.as_ref().map_or(PLANE_TEXEL, |f| f.misc[2]),
                match (water.plane.enabled, water.plane.outside_only) {
                    (false, _) => 0,
                    (true, false) => 1,
                    (true, true) => 2,
                },
                u32::from(water.custom_color().is_some()),
            ],
            waves: wave_uniform.0,
            wave_frac: wave_uniform.1,
            wave_cell: wave_uniform.2,
            clouds: cloud_layer.map_or([0.0; 4], |c| [c.bottom, c.thickness, c.cell, 1.0]),
            cloud_grid: cloud_layer.map_or([0.0; 4], |c| {
                [
                    c.corner.x,
                    c.corner.y,
                    c.range,
                    aktis_render::sky::clouds::CLOUD_ALPHA,
                ]
            }),
            shutter,
            projection: [
                match rig.projection {
                    Projection::Perspective => 0.0,
                    Projection::Orthographic => 1.0,
                    Projection::Fisheye => 2.0,
                    Projection::Stereographic => 3.0,
                    Projection::Equirectangular => 4.0,
                    Projection::PanoramicSlot => 5.0,
                    Projection::OdsLeft => 6.0,
                    Projection::OdsRight => 7.0,
                    Projection::OdsStacked => 8.0,
                },
                rig.ortho_height.unwrap_or(0.0),
                rig.pixel_angle(),
                rig.fov,
            ],
        };
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("aktis path tracer bind group"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.frame_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: world.quads.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: world.bricks.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: world.brick_data.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: world.lists.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&world.textures.view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(&target.view),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: target.accum.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 10,
                    resource: wgpu::BindingResource::TextureView(&world.normal_maps.view),
                },
                wgpu::BindGroupEntry {
                    binding: 11,
                    resource: wgpu::BindingResource::TextureView(&world.specular_maps.view),
                },
                wgpu::BindGroupEntry {
                    binding: 12,
                    resource: target.features.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 13,
                    resource: world.lights.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 14,
                    resource: self
                        .far
                        .as_ref()
                        .map_or(&self.empty_far, |f| &f.buffer)
                        .as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 15,
                    resource: wgpu::BindingResource::TextureView(&self.lens.1),
                },
                wgpu::BindGroupEntry {
                    binding: 16,
                    resource: wgpu::BindingResource::TextureView(&self.sky_texture.1),
                },
                wgpu::BindGroupEntry {
                    binding: 17,
                    resource: wgpu::BindingResource::Sampler(&self.sky_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 18,
                    resource: wgpu::BindingResource::TextureView(&self.sky_cdf.1),
                },
                wgpu::BindGroupEntry {
                    binding: 19,
                    resource: wgpu::BindingResource::TextureView(&self.moon_texture.1),
                },
                wgpu::BindGroupEntry {
                    binding: 20,
                    resource: wgpu::BindingResource::TextureView(&self.cloud_texture.1),
                },
                wgpu::BindGroupEntry {
                    binding: 21,
                    resource: wgpu::BindingResource::TextureView(&world.quad_info.1),
                },
                wgpu::BindGroupEntry {
                    binding: 22,
                    resource: self.material_buffer.0.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 23,
                    resource: self.prop_table.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 24,
                    resource: self.prop_quads.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 25,
                    resource: target.depth.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &target.bands,
                        offset: 0,
                        size: wgpu::BufferSize::new(BAND_BYTES),
                    }),
                },
            ],
        });
        // Under a frame budget, time this batch unless a measurement is in flight.
        let budgeted = self.frame_budget.is_some();
        let measuring = budgeted && self.timer.begin();
        let mut band = self.next_band.min(band_count - 1);
        let mut done_passes = 0;
        let mut encoder: Option<wgpu::CommandEncoder> = None;
        for i in 0..bands {
            if i == 0 || band == 0 {
                // Each pass has its own sample index (the random seed). The uniform is
                // written before the pass's submissions: what's recorded for the last pass
                // goes in first, as a queue write lands before the next submission.
                if let Some(e) = encoder.take() {
                    gpu.queue.submit([e.finish()]);
                }
                frame.size[2] = self.samples + done_passes;
                gpu.queue
                    .write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(&frame));
            }
            let e = encoder.get_or_insert_with(|| {
                gpu.device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("aktis path tracer band"),
                    })
            });
            {
                let first = i == 0;
                let last = i + 1 == bands;
                let mut pass = e.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("aktis path tracer trace"),
                    timestamp_writes: if measuring {
                        self.timer.writes(first, last)
                    } else {
                        None
                    },
                });
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &bind_group, &[band * target.band_stride]);
                pass.dispatch_workgroups(
                    target.size.0.div_ceil(WORKGROUP),
                    target.band_rows.div_ceil(WORKGROUP),
                    1,
                );
            }
            // Without a budget, one submission per band of rows (see
            // MAX_PIXELS_PER_DISPATCH); under one, a call's bands of a pass go in one
            // submission (the budget keeps it short).
            if !budgeted && let Some(e) = encoder.take() {
                gpu.queue.submit([e.finish()]);
            }
            band += 1;
            if band == band_count {
                band = 0;
                done_passes += 1;
            }
        }
        if let Some(e) = encoder.take() {
            gpu.queue.submit([e.finish()]);
        }
        if measuring {
            self.timer.end(gpu, bands);
        }
        if budgeted {
            use std::sync::atomic::Ordering;
            self.in_flight.store(true, Ordering::Release);
            let flag = self.in_flight.clone();
            gpu.queue
                .on_submitted_work_done(move || flag.store(false, Ordering::Release));
        }
        self.next_band = band;
        let passes = done_passes;
        let before = self.samples;
        self.samples = (self.samples + passes).min(self.target_samples());
        if self.samples >= self.target_samples() {
            self.next_band = 0;
        }
        self.shown = Shown::Raw;
        // Adaptive sampling: count the pixels done every CHECK_EVERY passes, from a
        // read-back that doesn't block (M21 task 11): the count lags a pass or two.
        let every = crate::adaptive::CHECK_EVERY;
        if self.noise_threshold() > 0.0
            && self.samples >= crate::adaptive::MIN_SAMPLES
            && before / every != self.samples / every
        {
            self.count_due = true;
        }
        self.collect_count(gpu);
        Ok(())
    }

    fn output(&self) -> Option<EngineOutput> {
        self.target.as_ref().map(|t| EngineOutput {
            view: t.view.clone(),
            texture: t.texture.clone(),
            size: t.size,
            generation: t.generation,
        })
    }

    fn reset(&mut self) {
        self.restart();
    }

    /// Draws the current image again when the scene's look (exposure, tonemapper, light-group
    /// mix) differs
    /// from the one it was drawn with: raw or denoised, as shown (M15).
    fn apply_post(&mut self, gpu: &GpuContext, scene: &aktis_scene::Scene) {
        let look = Look::of(scene);
        let show = self.settings.show;
        if (look == self.look && show == self.drawn_show)
            || self.settings.view != PtView::Path
            || self.samples == 0
        {
            return;
        }
        if let Some(target) = self.target.as_ref() {
            // A denoised image holds the old light-group mix or pass: show the raw image
            // until the denoiser has the new one (the stamp changes with the mix).
            let mix_changed = target.layers >= PASS_LAYERS
                && (look.groups != self.look.groups || show != self.drawn_show);
            if mix_changed {
                self.shown = Shown::Raw;
            }
            let (image, layers) = match (self.shown, target.denoised.as_ref()) {
                (Shown::Denoised, Some(denoised)) => (denoised, 1),
                _ => (&target.accum, target.layers),
            };
            self.display(gpu, target, image, layers, look);
        }
        self.look = look;
        self.drawn_show = show;
    }

    fn set_sample_limit(&mut self, limit: Option<u32>) {
        self.sample_limit = limit;
    }

    fn progress(&self) -> Option<Progress> {
        Some(Progress {
            samples: self.samples,
            target: self.target_samples(),
            converged: self.converged.filter(|_| self.noise_threshold() > 0.0),
        })
    }
}

#[cfg(test)]
mod tests {
    /// Parses and validates the shader without a GPU, so CI (no adapter) catches WGSL errors.
    #[test]
    fn shaders_are_valid_wgsl() {
        for source in [
            super::trace_source(),
            super::display_source(),
            include_str!("../shaders/temporal.wgsl").to_owned(),
        ] {
            let module = naga::front::wgsl::parse_str(&source)
                .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::empty(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("{e:?}"));
        }
    }

    /// Metal inlines every function call into the kernel, so each call site of the heavy
    /// traversal is compiled again. At 25 copies of `trace_scene` the pipeline took 13 s on
    /// an M-series Mac and failed on CI's paravirtual GPU ("Compilation failed"); keep the
    /// copies the entry point reaches low (counted with every call inlined).
    #[test]
    fn heavy_functions_are_inlined_few_times() {
        use std::collections::HashMap;

        fn calls_in(block: &naga::Block, out: &mut HashMap<String, usize>, module: &naga::Module) {
            for stmt in block.iter() {
                match stmt {
                    naga::Statement::Call { function, .. } => {
                        let name = module.functions[*function].name.clone().unwrap_or_default();
                        *out.entry(name).or_default() += 1;
                    }
                    naga::Statement::Block(b) => calls_in(b, out, module),
                    naga::Statement::If { accept, reject, .. } => {
                        calls_in(accept, out, module);
                        calls_in(reject, out, module);
                    }
                    naga::Statement::Switch { cases, .. } => {
                        for case in cases {
                            calls_in(&case.body, out, module);
                        }
                    }
                    naga::Statement::Loop {
                        body, continuing, ..
                    } => {
                        calls_in(body, out, module);
                        calls_in(continuing, out, module);
                    }
                    _ => {}
                }
            }
        }

        let source = super::trace_source();
        let module = naga::front::wgsl::parse_str(&source).unwrap();
        let mut graph: HashMap<String, HashMap<String, usize>> = HashMap::new();
        for (_, f) in module.functions.iter() {
            let mut out = HashMap::new();
            calls_in(&f.body, &mut out, &module);
            graph.insert(f.name.clone().unwrap_or_default(), out);
        }
        let entry = module
            .entry_points
            .iter()
            .find(|e| e.name == "main")
            .unwrap();
        let mut copies: HashMap<String, usize> = HashMap::new();
        let mut stack: Vec<(String, usize)> = Vec::new();
        let mut top = HashMap::new();
        calls_in(&entry.function.body, &mut top, &module);
        stack.extend(top);
        while let Some((name, n)) = stack.pop() {
            *copies.entry(name.clone()).or_default() += n;
            for (callee, k) in &graph[&name] {
                stack.push((callee.clone(), n * k));
            }
        }
        for (name, budget) in [
            ("trace_scene", 8),
            ("transmittance_to", 3),
            ("light_sample", 1),
        ] {
            let n = copies.get(name).copied().unwrap_or(0);
            assert!(n <= budget, "{name} is inlined {n} times (budget {budget})");
        }
    }

    #[test]
    fn display_uniform_is_16_byte_aligned() {
        assert_eq!(std::mem::size_of::<super::DisplayUniform>() % 16, 0);
    }

    #[test]
    fn bands_cover_images_within_the_pixel_budget() {
        use super::{MAX_PIXELS_PER_DISPATCH, WORKGROUP, band_rows};
        for w in [1, 7, 640, 1280, 1920, 3840, 8192, 20000] {
            let rows = band_rows(w);
            assert!(
                rows >= WORKGROUP && rows.is_multiple_of(WORKGROUP),
                "width {w}: {rows}"
            );
            assert!(
                w * rows <= MAX_PIXELS_PER_DISPATCH || rows == WORKGROUP,
                "width {w}"
            );
        }
        // 1280×720 fits in two bands; 4K needs several.
        assert_eq!(720u32.div_ceil(band_rows(1280)), 2);
        assert!(2160u32.div_ceil(band_rows(3840)) >= 16);
    }

    #[test]
    fn frame_uniform_is_16_byte_aligned() {
        assert_eq!(std::mem::size_of::<super::FrameUniform>() % 16, 0);
    }
}
