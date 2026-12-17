//! Rasterized preview: draws a [`WorldMesh`] with the block texture array into an offscreen
//! texture. Simple flat lighting (per-face shade + sun diffuse), no shadows.
//!
//! GPU layout:
//! - One shared index buffer with the quad pattern ([`quad_indices`]).
//! - Per pass (opaque, cutout, translucent) the section meshes are packed into one or more
//!   vertex buffers ("batches", each at most [`MAX_BATCH_BYTES`]). Each section is one
//!   `draw_indexed` with `base_vertex` = its first vertex and one instance whose attribute is
//!   the section's offset from the mesh origin.
//! - Translucent sorting (M14 task 8): translucent sections are drawn back to front each
//!   frame; each translucent batch has its own index buffer, and the quads of sections
//!   within [`RESORT_RADIUS`] are re-sorted back to front on the CPU (and their indices
//!   rewritten) when the camera has moved more than [`RESORT_STEP`] since the last sort.
//! - Colour target `Rgba8UnormSrgb`, depth `Depth32Float` with reverse-Z (clear 0, `GreaterEqual`).
//! - Far terrain (M8 task 6, [`crate::lod::FarMesh`]): its own vertex format and two pipelines
//!   (opaque, translucent water), one instance per region tile. Drawn after the detail
//!   area's opaque and cutout passes, water before the detail area's translucent pass.
//! - Water (M13): wave shading and a sun glint on water faces ([`crate::water`]), the custom
//!   water colour, water seen from below (translucent faces drawn without culling, backs of
//!   non-water faces discarded), and the water plane: a full-screen pass after the far
//!   water that intersects each pixel's ray with the plane and writes its depth.

use std::collections::{BTreeMap, HashSet};

use aktis_assets::TextureArray;
use wgpu::util::DeviceExt;

use crate::camera::CameraRig;
use crate::cube_view::{CubeView, cube_side};
use crate::fog::FogModel;
use crate::lod::{FarMesh, FarVertex};
use crate::mesh::{MeshData, Vertex, WorldMesh, quad_indices};
use crate::path_overlay::{OverlayRenderer, PathOverlay};
use crate::pool::RangeAlloc;
use crate::sky::background::SkyBackground;
use crate::water::{WAVES_WGSL, Waves};

/// Blending for translucent faces: colour mixed by alpha, alpha composited "over" (stays 1
/// over the world, and builds up from 0 over a transparent background, M12).
const OVER: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::SrcAlpha,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
};
use crate::textures;
use crate::{EngineOutput, FrameInput, GpuContext, RenderEngine, RenderError};

/// Colour format of the preview's output texture.
pub const OUTPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// Format of [`EngineOutput::view`]: the same sRGB-encoded bytes read without decoding, as
/// egui expects for its textures.
pub const DISPLAY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Upper bound for one vertex buffer (also capped by the device's `max_buffer_size`).
pub const MAX_BATCH_BYTES: u64 = 128 << 20;
/// Sky colour (sRGB) behind the world.
const SKY_SRGB: [f64; 3] = [0.53, 0.72, 1.0];

/// Memory and draw counts of the uploaded world.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PreviewStats {
    /// Quads uploaded (all passes).
    pub quads: u64,
    /// Section draw calls per frame.
    pub draws: u64,
    /// Bytes of vertex, index, instance and texture data on the GPU (far terrain included).
    pub gpu_bytes: u64,
    /// Far-terrain quads uploaded ([`PreviewRenderer::upload_far`]).
    pub far_quads: u64,
    /// Far-terrain bytes on the GPU (also in `gpu_bytes`).
    pub far_bytes: u64,
}

/// A vertex buffer and the section draws inside it.
struct Batch {
    vertices: wgpu::Buffer,
    /// (first vertex, quad count, instance index)
    draws: Vec<(u32, u32, u32)>,
    /// Translucent batches: their own index buffer, sorted per section (M14 task 8).
    indices: Option<wgpu::Buffer>,
}

/// Camera movement (blocks) after which nearby translucent sections are re-sorted.
pub const RESORT_STEP: f32 = 1.0;
/// Translucent sections whose centre is within this distance (blocks) of the camera are
/// re-sorted quad by quad; farther ones keep their last order.
pub const RESORT_RADIUS: f32 = 64.0;

/// One translucent section's draw, for sorting.
struct SortedSection {
    /// Batch in the translucent pass.
    batch: usize,
    /// First vertex in the batch.
    first: u32,
    quads: u32,
    instance: u32,
    /// First index in the batch's index buffer.
    index_offset: u32,
    /// Centre of the section, relative to the mesh origin.
    centre: glam::Vec3,
    /// Centre of each quad, relative to the mesh origin.
    quad_centres: std::sync::Arc<[glam::Vec3]>,
}

/// The translucent pass's sort state.
#[derive(Default)]
struct Translucency {
    sections: Vec<SortedSection>,
    /// Sections back to front for the last frame.
    order: Vec<u32>,
    /// Eye (relative to the mesh origin) of the last quad sort.
    sorted_eye: Option<glam::Vec3>,
}

/// Index data for `centres` (one per quad, 4 vertices each) drawing the farthest quad from
/// `eye` first, with the quad pattern of [`quad_indices`].
pub fn back_to_front(centres: &[glam::Vec3], eye: glam::Vec3) -> Vec<u32> {
    let mut order: Vec<u32> = (0..centres.len() as u32).collect();
    let d: Vec<f32> = centres.iter().map(|c| c.distance_squared(eye)).collect();
    order.sort_by(|&a, &b| d[b as usize].total_cmp(&d[a as usize]));
    order
        .into_iter()
        .flat_map(|k| [0, 1, 2, 0, 2, 3].map(|i| 4 * k + i))
        .collect()
}

/// Sorts the translucent sections back to front from `eye`, and re-sorts the quads of
/// nearby sections when the eye moved more than [`RESORT_STEP`] (M14 task 8).
fn sort_translucent(gpu: &GpuContext, world: &mut GpuWorld, eye: glam::Vec3) {
    let t = &mut world.translucency;
    let sections = &t.sections;
    // Ties go by mesh order, so the order doesn't depend on earlier frames or on where
    // reloads put the sections.
    t.order.sort_by(|&a, &b| {
        let (sa, sb) = (&sections[a as usize], &sections[b as usize]);
        sb.centre
            .distance_squared(eye)
            .total_cmp(&sa.centre.distance_squared(eye))
            .then(a.cmp(&b))
    });
    if t.sorted_eye.is_some_and(|e| e.distance(eye) <= RESORT_STEP) {
        return;
    }
    t.sorted_eye = Some(eye);
    for s in &t.sections {
        if s.quads < 2 || s.centre.distance(eye) > RESORT_RADIUS {
            continue;
        }
        if let Some(buffer) = &world.passes[2][s.batch].indices {
            let data = back_to_front(&s.quad_centres, eye);
            gpu.queue.write_buffer(
                buffer,
                u64::from(s.index_offset) * 4,
                bytemuck::cast_slice(&data),
            );
        }
    }
}

/// Where one chunk column's quads of a pass are: its page and range (in quads).
#[derive(Debug, Clone, Copy)]
struct Slot {
    page: usize,
    /// First quad.
    first: u64,
    /// Quads.
    quads: u64,
}

/// One chunk column's geometry in the pools (M22, section-level engine geometry).
struct ChunkGeometry {
    /// Per pass, the chunk's range; `None` where it has no quads.
    slots: [Option<Slot>; 3],
    /// Its sections in mesh order: key and quads per pass (consecutive in each slot).
    sections: Vec<(glam::IVec3, [u32; 3])>,
    /// Centres of each section's translucent quads, relative to the mesh origin.
    centres: Vec<std::sync::Arc<[glam::Vec3]>>,
}

/// Bytes of one vertex-buffer quad.
const QUAD_BYTES: u64 = 4 * std::mem::size_of::<Vertex>() as u64;
/// Bytes of one quad's indices in a translucent page.
const INDEX_BYTES: u64 = 6 * 4;
/// Smallest page added when a chunk fits in no page (quads).
const MIN_PAGE_QUADS: u64 = 4096;
/// Staged upload bytes after which a full upload submits, so staging memory stays bounded.
const UPLOAD_FLUSH_BYTES: u64 = 64 << 20;

/// A mesh's vertex, instance and index buffers (the world's, or the props'): pooled pages
/// per pass with one range per chunk column, so [`GpuWorld::update`] rewrites only the
/// chunks a live reload changed.
fn gpu_mesh(gpu: &GpuContext, mesh: &WorldMesh) -> GpuWorld {
    let cap = page_quads(&gpu.device);
    let mut world = GpuWorld {
        origin: mesh.origin,
        passes: Default::default(),
        allocs: Default::default(),
        chunks: BTreeMap::new(),
        translucency: Translucency::default(),
        instances: gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("aktis preview section offsets"),
            size: 12,
            usage: wgpu::BufferUsages::VERTEX,
            mapped_at_creation: false,
        }),
        indices: gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("aktis preview quad indices"),
            size: 24,
            usage: wgpu::BufferUsages::INDEX,
            mapped_at_creation: false,
        }),
        index_quads: 0,
        stats: PreviewStats::default(),
    };
    // Pages for each pass's quads plus 1/16 room for reloads.
    for pass in 0..3 {
        let total: u64 = mesh
            .sections
            .iter()
            .map(|s| pass_data(s, pass).quad_count() as u64)
            .sum();
        let mut left = total + total / 16;
        while left > 0 {
            let quads = left.min(cap);
            world.add_page(&gpu.device, pass, quads);
            left -= quads;
        }
    }
    let mut staged = 0;
    for (c, sections) in mesh.chunks() {
        staged += world.place(gpu, c, sections, mesh.origin);
        if staged > UPLOAD_FLUSH_BYTES {
            gpu.queue.submit([]);
            staged = 0;
        }
    }
    world.rebuild(gpu);
    world
}

/// Quads per pooled page: [`MAX_BATCH_BYTES`] or the device's largest buffer.
fn page_quads(device: &wgpu::Device) -> u64 {
    (MAX_BATCH_BYTES.min(device.limits().max_buffer_size) / QUAD_BYTES).max(1)
}

/// A section's quads of `pass` (0 opaque, 1 cutout, 2 translucent).
fn pass_data(s: &crate::mesh::SectionMesh, pass: usize) -> &MeshData {
    match pass {
        0 => &s.opaque,
        1 => &s.cutout,
        _ => &s.translucent,
    }
}

/// Uploaded world geometry.
struct GpuWorld {
    origin: glam::IVec3,
    /// Pages per pass: opaque, cutout, translucent. Their draws are rebuilt from `chunks`.
    passes: [Vec<Batch>; 3],
    /// Free and used ranges of each page (quads), parallel to `passes`.
    allocs: [Vec<RangeAlloc>; 3],
    /// Every chunk column's ranges, by (z, x) like the mesh.
    chunks: BTreeMap<(i32, i32), ChunkGeometry>,
    /// The translucent pass's draws and their order (M14 task 8).
    translucency: Translucency,
    instances: wgpu::Buffer,
    indices: wgpu::Buffer,
    /// Quads the shared index buffer covers.
    index_quads: u32,
    stats: PreviewStats,
}

impl GpuWorld {
    /// Adds an empty page of `quads` quads to `pass`.
    fn add_page(&mut self, device: &wgpu::Device, pass: usize, quads: u64) {
        let vertices = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("aktis preview vertices"),
            size: quads * QUAD_BYTES,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Translucent pages: indices parallel to the vertices, sorted per section.
        let indices = (pass == 2).then(|| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("aktis preview translucent indices"),
                size: quads * INDEX_BYTES,
                usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        self.passes[pass].push(Batch {
            vertices,
            draws: Vec::new(),
            indices,
        });
        self.allocs[pass].push(RangeAlloc::new(quads));
    }

    /// Writes chunk `c`'s `sections` into free ranges (adding a page where none fits);
    /// returns the bytes written. The chunk must not be placed already.
    fn place(
        &mut self,
        gpu: &GpuContext,
        c: glam::IVec2,
        sections: &[crate::mesh::SectionMesh],
        origin: glam::IVec3,
    ) -> u64 {
        let mut chunk = ChunkGeometry {
            slots: [None; 3],
            sections: sections
                .iter()
                .map(|s| {
                    (
                        s.key,
                        [0, 1, 2].map(|p| pass_data(s, p).quad_count() as u32),
                    )
                })
                .collect(),
            centres: sections
                .iter()
                .map(|s| {
                    let offset = (s.key * 16 - origin).as_vec3();
                    s.translucent
                        .vertices
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|q| {
                            offset + q.iter().map(Vertex::local_position).sum::<glam::Vec3>() / 4.0
                        })
                        .collect()
                })
                .collect(),
        };
        let mut written = 0;
        for pass in 0..3 {
            let quads: u64 = chunk.sections.iter().map(|s| u64::from(s.1[pass])).sum();
            if quads == 0 {
                continue;
            }
            let found = self.allocs[pass]
                .iter_mut()
                .enumerate()
                .find_map(|(page, a)| a.alloc(quads).map(|first| (page, first)));
            let (page, first) = found.unwrap_or_else(|| {
                let total: u64 = self.allocs[pass].iter().map(RangeAlloc::capacity).sum();
                let size = (total / 16)
                    .max(MIN_PAGE_QUADS)
                    .min(page_quads(&gpu.device))
                    .max(quads);
                self.add_page(&gpu.device, pass, size);
                let page = self.allocs[pass].len() - 1;
                (page, self.allocs[pass][page].alloc(quads).expect("fits"))
            });
            let mut vertices: Vec<Vertex> = Vec::with_capacity(quads as usize * 4);
            for s in sections {
                vertices.extend_from_slice(&pass_data(s, pass).vertices);
            }
            let batch = &self.passes[pass][page];
            gpu.queue.write_buffer(
                &batch.vertices,
                first * QUAD_BYTES,
                bytemuck::cast_slice(&vertices),
            );
            written += quads * QUAD_BYTES;
            if let Some(indices) = &batch.indices {
                let data: Vec<u32> = chunk
                    .sections
                    .iter()
                    .flat_map(|s| quad_indices(s.1[pass]))
                    .collect();
                gpu.queue
                    .write_buffer(indices, first * INDEX_BYTES, bytemuck::cast_slice(&data));
                written += quads * INDEX_BYTES;
            }
            chunk.slots[pass] = Some(Slot { page, first, quads });
        }
        self.chunks.insert((c.y, c.x), chunk);
        written
    }

    /// Frees chunk `c`'s ranges.
    fn remove(&mut self, c: glam::IVec2) {
        if let Some(chunk) = self.chunks.remove(&(c.y, c.x)) {
            for (pass, slot) in chunk.slots.iter().enumerate() {
                if let Some(s) = slot {
                    self.allocs[pass][s.page].free(s.first, s.quads);
                }
            }
        }
    }

    /// Replaces the geometry of `chunks` with their sections in `mesh` (M22 task 5).
    fn update(&mut self, gpu: &GpuContext, mesh: &WorldMesh, chunks: &HashSet<glam::IVec2>) {
        for &c in chunks {
            self.remove(c);
        }
        let mut sorted: Vec<glam::IVec2> = chunks.iter().copied().collect();
        sorted.sort_by_key(|c| (c.y, c.x));
        for c in sorted {
            let sections = mesh.chunk(c);
            if !sections.is_empty() {
                self.place(gpu, c, sections, mesh.origin);
            }
        }
        self.rebuild(gpu);
    }

    /// Rebuilds the draws, section offsets, translucent sort list, shared indices and
    /// counters from the placed chunks, in mesh order.
    fn rebuild(&mut self, gpu: &GpuContext) {
        let device = &gpu.device;
        for batch in self.passes.iter_mut().flatten() {
            batch.draws.clear();
        }
        let mut translucency = Translucency::default();
        let mut offsets: Vec<[f32; 3]> = Vec::new();
        let mut stats = PreviewStats::default();
        let mut max_quads = 0;
        for chunk in self.chunks.values() {
            let mut at = [0u64; 3];
            for (i, &(key, quads)) in chunk.sections.iter().enumerate() {
                let instance = offsets.len() as u32;
                let offset = (key * 16 - self.origin).as_vec3();
                offsets.push(offset.to_array());
                for pass in 0..3 {
                    let (q, Some(slot)) = (quads[pass], chunk.slots[pass]) else {
                        continue;
                    };
                    if q == 0 {
                        continue;
                    }
                    let first_quad = slot.first + at[pass];
                    at[pass] += u64::from(q);
                    let first = (first_quad * 4) as u32;
                    self.passes[pass][slot.page]
                        .draws
                        .push((first, q, instance));
                    stats.quads += u64::from(q);
                    stats.draws += 1;
                    max_quads = max_quads.max(q);
                    if pass == 2 {
                        translucency.order.push(translucency.sections.len() as u32);
                        translucency.sections.push(SortedSection {
                            batch: slot.page,
                            first,
                            quads: q,
                            instance,
                            index_offset: (first_quad * 6) as u32,
                            centre: offset + glam::Vec3::splat(8.0),
                            quad_centres: std::sync::Arc::clone(&chunk.centres[i]),
                        });
                    }
                }
            }
        }
        self.translucency = translucency;
        self.instances = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("aktis preview section offsets"),
            contents: bytemuck::cast_slice(if offsets.is_empty() {
                &[[0.0f32; 3]][..]
            } else {
                &offsets
            }),
            usage: wgpu::BufferUsages::VERTEX,
        });
        if max_quads > self.index_quads {
            self.index_quads = max_quads;
            self.indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("aktis preview quad indices"),
                contents: bytemuck::cast_slice(&quad_indices(max_quads)),
                usage: wgpu::BufferUsages::INDEX,
            });
        }
        stats.gpu_bytes = self
            .passes
            .iter()
            .flatten()
            .map(|b| b.vertices.size() + b.indices.as_ref().map_or(0, wgpu::Buffer::size))
            .sum::<u64>()
            + self.indices.size()
            + self.instances.size();
        self.stats = stats;
    }
}

/// Uploaded far terrain.
struct GpuFar {
    /// Batches per pass: opaque, water. Draw = (first vertex, quads, tile instance).
    passes: [Vec<Batch>; 2],
    instances: wgpu::Buffer,
    indices: wgpu::Buffer,
    quads: u64,
    bytes: u64,
}

/// Output colour + depth textures.
struct Target {
    size: (u32, u32),
    color: wgpu::Texture,
    color_view: wgpu::TextureView,
    /// Non-sRGB view of `color` for display (see [`DISPLAY_FORMAT`]).
    display_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    generation: u64,
}

/// The rasterized preview engine.
pub struct PreviewRenderer {
    pipelines: [wgpu::RenderPipeline; 3],
    /// The water plane's full-screen pass (M13 task 2).
    plane_pipeline: wgpu::RenderPipeline,
    /// The block texture array's view (to rebuild the bind group).
    blocks_view: wgpu::TextureView,
    /// The world's block texture array, for animated textures (none before a world).
    blocks_texture: Option<wgpu::Texture>,
    /// Which frame each animated texture shows (M20 task 2).
    animator: textures::TextureAnimator,
    /// The far chunk mask (binding 3; 1×1 zero without far terrain).
    far_mask: wgpu::TextureView,
    /// Mesh-relative corner x, z of the far mask and its side in chunks.
    far_square: [f32; 4],
    /// Still and flowing water texture layers + 1 (0 = none).
    water_layers: [u32; 2],
    /// The detail area's mesh-relative x, z box ([`NO_BOX`] without a world).
    detail_box: [f32; 4],
    /// Far terrain: opaque, water.
    far_pipelines: [wgpu::RenderPipeline; 2],
    far: Option<GpuFar>,
    bind_group_layout: wgpu::BindGroupLayout,
    bind_group: wgpu::BindGroup,
    frame_buffer: wgpu::Buffer,
    sampler: wgpu::Sampler,
    world: Option<GpuWorld>,
    /// Meshes the scene's props (M17 task 4), if the world has one.
    prop_source: Option<crate::mesh::PropSource>,
    /// The props' geometry, drawn after the world's in each pass.
    props: Option<GpuWorld>,
    texture_bytes: u64,
    target: Option<Target>,
    generations: u64,
    /// Camera-path overlay drawn after the world ([`Self::set_overlay`]).
    overlay: OverlayRenderer,
    /// The sky behind the world for the M12 sky models (Preetham keeps the clear colour).
    background: SkyBackground,
    /// Six-face views for the wide projections (fisheye, panoramas, VR).
    cube: CubeView,
}

impl std::fmt::Debug for PreviewRenderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreviewRenderer")
            .field("world", &self.world.as_ref().map(|w| w.stats))
            .field("target", &self.target.as_ref().map(|t| t.size))
            .finish_non_exhaustive()
    }
}

/// Uniform block, matches `Frame` in `preview.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct FrameUniform {
    view_proj: [[f32; 4]; 4],
    sun: [f32; 4],
    /// xyz = eye relative to the mesh origin.
    eye: [f32; 4],
    /// Height fog ([`crate::fog::FogModel`]): density (0 = none), falloff, base, number of
    /// layers.
    fog: [f32; 4],
    /// rgb = colour the fog fades to: its scattering colour × the sky colour.
    fog_color: [f32; 4],
    /// xyz = unit view direction, w = 1 for an orthographic camera (fog starts on its
    /// plane), 0 for perspective.
    forward: [f32; 4],
    /// Fog layers (M12 task 9): height, thickness, density; `fog.w` of them used.
    fog_layers: [[f32; 4]; aktis_scene::MAX_FOG_LAYERS],
    /// Clip space → mesh-relative world.
    inv_view_proj: [[f32; 4]; 4],
    /// Plane surface y (mesh-relative), plane mode (0 off, 1 everywhere, 2 outside), 1 =
    /// custom colour, unused.
    water: [f32; 4],
    /// rgb = custom water colour (linear), or the plane's colour.
    water_color: [f32; 4],
    /// Still and flowing water texture layers + 1 (0 = none).
    water_layers: [u32; 4],
    /// The detail area's box: x, z min and max (mesh-relative).
    plane_detail: [f32; 4],
    /// Far chunk mask: mesh-relative corner x, z, chunks per side, unused.
    plane_far: [f32; 4],
    /// Output size in pixels.
    screen: [f32; 4],
    /// [`Waves::uniform`].
    waves: [f32; 4],
    wave_frac: [f32; 4],
    wave_cell: [i32; 4],
    /// Clip box: the kept space's mesh-relative min (xyz, w = 1 when on) and max.
    clip_min: [f32; 4],
    clip_max: [f32; 4],
}

/// The preview's shader: the shared wave functions and `preview.wgsl`.
fn preview_source() -> String {
    format!("{WAVES_WGSL}\n{}", include_str!("../shaders/preview.wgsl"))
}

/// The clip box as two `vec4`s for the engines' shaders (M18 task 3): the kept space's
/// min and max block faces relative to the mesh `origin`, `min.w` = 1 when on (all zero
/// when off).
pub fn clip_uniform(clip: &aktis_scene::Clip, origin: glam::IVec3) -> ([f32; 4], [f32; 4]) {
    match clip.space() {
        Some((lo, hi)) => {
            let o = origin.as_vec3();
            (
                (lo - o).extend(1.0).to_array(),
                (hi - o).extend(0.0).to_array(),
            )
        }
        None => ([0.0; 4], [0.0; 4]),
    }
}

/// A box no point is inside (no detail area).
const NO_BOX: [f32; 4] = [1.0, 1.0, 0.0, 0.0];

impl PreviewRenderer {
    /// Creates pipelines and an empty world (the sky is drawn until a world is uploaded).
    pub fn new(gpu: &GpuContext) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("aktis preview shader"),
            source: wgpu::ShaderSource::Wgsl(preview_source().into()),
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("aktis preview bind group layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    // The fragment stage reads the fog parameters.
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("aktis preview pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let vertex_attrs = wgpu::vertex_attr_array![
            0 => Uint16x4,
            1 => Unorm16x2,
            2 => Uint8x4,
        ];
        let instance_attrs = wgpu::vertex_attr_array![3 => Float32x3];
        let buffers = [
            Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &vertex_attrs,
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: 12,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &instance_attrs,
            }),
        ];
        let pipeline = |label: &str,
                        fs: &str,
                        blend: Option<wgpu::BlendState>,
                        write: bool,
                        cull: Option<wgpu::Face>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &buffers,
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: cull,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(write),
                    // GreaterEqual (reverse-Z "less or equal"): coplanar faces drawn later, such as
                    // the grass block's side overlay, must pass over the face below them.
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: OUTPUT_FORMAT,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let far_vertex_attrs = wgpu::vertex_attr_array![0 => Uint16x4, 1 => Unorm8x4];
        let far_instance_attrs = wgpu::vertex_attr_array![2 => Float32x3];
        let far_buffers = [
            Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<FarVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &far_vertex_attrs,
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: 12,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &far_instance_attrs,
            }),
        ];
        let far_pipeline = |label: &str, blend: Option<wgpu::BlendState>, write: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_far"),
                    compilation_options: Default::default(),
                    buffers: &far_buffers,
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: Some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(write),
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_far"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: OUTPUT_FORMAT,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let far_pipelines = [
            far_pipeline("aktis preview far terrain", None, true),
            far_pipeline("aktis preview far water", Some(OVER), false),
        ];
        let back = Some(wgpu::Face::Back);
        let pipelines = [
            pipeline("aktis preview opaque", "fs_opaque", None, true, back),
            pipeline("aktis preview cutout", "fs_cutout", None, true, back),
            // No culling: water shows from below; the shader drops other faces' backs.
            pipeline(
                "aktis preview translucent",
                "fs_translucent",
                Some(OVER),
                false,
                None,
            ),
        ];
        let plane_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("aktis preview water plane"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_plane"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_plane"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: OUTPUT_FORMAT,
                    blend: Some(OVER),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let frame_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("aktis preview frame uniform"),
            size: std::mem::size_of::<FrameUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = textures::sampler(device);
        // Placeholder until a world's textures arrive.
        let placeholder = textures::placeholder(gpu);
        let far_mask = mask_texture(gpu, 1, &[0]);
        let bind_group = make_bind_group(
            device,
            &bind_group_layout,
            &frame_buffer,
            &placeholder.view,
            &sampler,
            &far_mask,
        );
        Self {
            pipelines,
            plane_pipeline,
            blocks_view: placeholder.view.clone(),
            blocks_texture: None,
            animator: textures::TextureAnimator::default(),
            far_mask,
            far_square: [0.0; 4],
            water_layers: [0; 2],
            detail_box: NO_BOX,
            far_pipelines,
            far: None,
            bind_group_layout,
            bind_group,
            frame_buffer,
            sampler,
            world: None,
            prop_source: None,
            props: None,
            texture_bytes: 0,
            target: None,
            generations: 0,
            overlay: OverlayRenderer::new(gpu, OUTPUT_FORMAT, DEPTH_FORMAT),
            background: SkyBackground::new(gpu, OUTPUT_FORMAT, DEPTH_FORMAT),
            cube: CubeView::new(gpu, OUTPUT_FORMAT),
        }
    }

    /// Sets the camera-path overlay drawn over the world from the next frame on (`None` =
    /// none). Only the preview draws it; callers that save the image should render without
    /// it.
    pub fn set_overlay(&mut self, overlay: Option<PathOverlay>) {
        self.overlay.set(overlay);
    }

    /// The overlay set with [`Self::set_overlay`].
    pub fn overlay(&self) -> Option<&PathOverlay> {
        self.overlay.get()
    }

    /// Uploads a meshed world and its texture array, replacing any previous world.
    ///
    /// Fails with [`RenderError::DeviceLimit`] if the texture array has more layers, or a
    /// larger size, than the device allows.
    pub fn upload_world(
        &mut self,
        gpu: &GpuContext,
        mesh: &WorldMesh,
        textures: &TextureArray,
    ) -> Result<(), RenderError> {
        let device = &gpu.device;
        let gpu_textures = textures::upload(gpu, textures)?;
        let texture_bytes = gpu_textures.bytes;
        self.blocks_view = gpu_textures.view.clone();
        self.blocks_texture = Some(gpu_textures.texture.clone());
        self.animator = textures::TextureAnimator::new(textures.animations().clone());
        self.rebind(device);
        self.texture_bytes = texture_bytes;
        self.water_layers =
            ["minecraft:block/water_still", "minecraft:block/water_flow"].map(|t| {
                aktis_assets::ResourceLocation::parse(t)
                    .ok()
                    .map(|loc| textures.layer(&loc))
                    .filter(|&l| l != aktis_assets::MISSING_LAYER)
                    .map_or(0, |l| l + 1)
            });
        self.detail_box = detail_box(mesh);
        let mut world = gpu_mesh(gpu, mesh);
        world.stats.gpu_bytes += texture_bytes;
        log::info!(
            "preview upload: {} quads in {} draws, {:.1} MiB on the GPU",
            world.stats.quads,
            world.stats.draws,
            world.stats.gpu_bytes as f64 / 1048576.0
        );
        self.world = Some(world);
        if let Some(src) = &mut self.prop_source {
            src.invalidate();
        }
        Ok(())
    }

    /// Uploads `textures` in place of the world's texture array, keeping its geometry: the
    /// array must keep every layer the geometry uses ([`TextureArray::keeps_layers`]), as a
    /// grown one does (M22 task 2).
    pub fn set_textures(
        &mut self,
        gpu: &GpuContext,
        textures: &TextureArray,
    ) -> Result<(), RenderError> {
        let gpu_textures = textures::upload(gpu, textures)?;
        let old = std::mem::replace(&mut self.texture_bytes, gpu_textures.bytes);
        self.blocks_view = gpu_textures.view.clone();
        self.blocks_texture = Some(gpu_textures.texture.clone());
        self.animator = textures::TextureAnimator::new(textures.animations().clone());
        self.rebind(&gpu.device);
        // Water may have entered with the new layers.
        self.water_layers =
            ["minecraft:block/water_still", "minecraft:block/water_flow"].map(|t| {
                aktis_assets::ResourceLocation::parse(t)
                    .ok()
                    .map(|loc| textures.layer(&loc))
                    .filter(|&l| l != aktis_assets::MISSING_LAYER)
                    .map_or(0, |l| l + 1)
            });
        if let Some(world) = &mut self.world {
            world.stats.gpu_bytes = world.stats.gpu_bytes - old + self.texture_bytes;
        }
        if let Some(src) = &mut self.prop_source {
            src.invalidate();
        }
        Ok(())
    }

    /// Replaces the geometry of chunk columns `chunks` with their sections in `mesh` (a
    /// live reload, M22 task 5): only their ranges in the pooled pages are rewritten. `mesh`
    /// must be the uploaded world's mesh with those chunks re-meshed
    /// ([`WorldMesh::replace_chunks`]). Without an uploaded world nothing happens.
    pub fn update_world(
        &mut self,
        gpu: &GpuContext,
        mesh: &WorldMesh,
        chunks: &HashSet<glam::IVec2>,
    ) {
        let Some(world) = &mut self.world else {
            return;
        };
        world.update(gpu, mesh, chunks);
        world.stats.gpu_bytes += self.texture_bytes;
        self.detail_box = detail_box(mesh);
        log::info!(
            "preview: {} chunks updated, {} quads in {} draws",
            chunks.len(),
            world.stats.quads,
            world.stats.draws
        );
    }

    /// Uploads far terrain (M8 task 6), replacing any previous far terrain. `origin` must be
    /// the detail mesh's origin ([`WorldMesh::origin`]); the far terrain is drawn with the
    /// world until [`Self::clear_far`] or [`Self::clear_world`].
    pub fn upload_far(&mut self, gpu: &GpuContext, mesh: &FarMesh, origin: glam::IVec3) {
        let device = &gpu.device;
        let cap = MAX_BATCH_BYTES.min(device.limits().max_buffer_size);
        let offsets: Vec<[f32; 3]> = mesh
            .tiles
            .iter()
            .map(|t| t.offset(origin).to_array())
            .collect();
        let instances = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("aktis preview far tiles"),
            contents: bytemuck::cast_slice(if offsets.is_empty() {
                &[[0.0f32; 3]][..]
            } else {
                &offsets
            }),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let (mut quads, mut bytes, mut max_quads) = (0u64, 0u64, 0u32);
        let passes: [Vec<Batch>; 2] = std::array::from_fn(|pass| {
            let mut batches = Vec::new();
            let mut verts: Vec<FarVertex> = Vec::new();
            let mut draws = Vec::new();
            let mut flush = |verts: &mut Vec<FarVertex>, draws: &mut Vec<(u32, u32, u32)>| {
                if draws.is_empty() {
                    return;
                }
                batches.push(Batch {
                    vertices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("aktis preview far vertices"),
                        contents: bytemuck::cast_slice(verts),
                        usage: wgpu::BufferUsages::VERTEX,
                    }),
                    draws: std::mem::take(draws),
                    indices: None,
                });
                verts.clear();
            };
            for (instance, tile) in mesh.tiles.iter().enumerate() {
                let data = if pass == 0 { &tile.opaque } else { &tile.water };
                if data.is_empty() {
                    continue;
                }
                let size = std::mem::size_of_val(data.as_slice()) as u64;
                if !verts.is_empty() && std::mem::size_of_val(verts.as_slice()) as u64 + size > cap
                {
                    flush(&mut verts, &mut draws);
                }
                let n = (data.len() / 4) as u32;
                draws.push((verts.len() as u32, n, instance as u32));
                verts.extend_from_slice(data);
                quads += u64::from(n);
                bytes += size;
                max_quads = max_quads.max(n);
            }
            flush(&mut verts, &mut draws);
            batches
        });
        let index_data = quad_indices(max_quads.max(1));
        let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("aktis preview far indices"),
            contents: bytemuck::cast_slice(&index_data),
            usage: wgpu::BufferUsages::INDEX,
        });
        bytes += std::mem::size_of_val(index_data.as_slice()) as u64
            + std::mem::size_of_val(offsets.as_slice()) as u64;
        log::info!(
            "preview far terrain: {quads} quads in {} tiles, {:.1} MiB on the GPU",
            mesh.tiles.len(),
            bytes as f64 / 1048576.0
        );
        self.far = Some(GpuFar {
            passes,
            instances,
            indices,
            quads,
            bytes,
        });
        let mask = &mesh.chunks;
        if mask.side > 0 {
            self.far_mask = mask_texture(gpu, mask.side, &mask.bytes);
            self.far_square = [
                (mask.corner.0 * 16 - origin.x) as f32,
                (mask.corner.1 * 16 - origin.z) as f32,
                mask.side as f32,
                0.0,
            ];
        } else {
            self.far_mask = mask_texture(gpu, 1, &[0]);
            self.far_square = [0.0; 4];
        }
        self.rebind(device);
    }

    fn rebind(&mut self, device: &wgpu::Device) {
        self.bind_group = make_bind_group(
            device,
            &self.bind_group_layout,
            &self.frame_buffer,
            &self.blocks_view,
            &self.sampler,
            &self.far_mask,
        );
    }

    /// Sets the image sky's map, loaded by the app from `sky.map` (M12); `None` until it
    /// loads (an image sky then shows the flat Preetham colour).
    pub fn set_sky_image(&mut self, map: Option<std::sync::Arc<crate::sky::EnvMap>>) {
        self.background.set_image(map);
    }

    /// Sets the cloud map (M12 task 8, [`aktis_assets::CloudMap::load`]); the background
    /// pass draws the cloud layer from it when `clouds.enabled`. `None`: no clouds.
    pub fn set_cloud_map(
        &mut self,
        gpu: &GpuContext,
        map: Option<std::sync::Arc<aktis_assets::CloudMap>>,
    ) {
        self.background.set_clouds(gpu, map);
    }

    /// Drops the far terrain.
    pub fn clear_far(&mut self) {
        self.far = None;
        self.far_square = [0.0; 4];
    }

    /// Drops the uploaded world and its far terrain (only the sky is drawn afterwards).
    pub fn clear_world(&mut self) {
        self.world = None;
        self.props = None;
        if let Some(src) = &mut self.prop_source {
            src.invalidate();
        }
        self.far = None;
        self.far_square = [0.0; 4];
        self.detail_box = NO_BOX;
        self.water_layers = [0; 2];
    }

    /// Counts for the uploaded world and far terrain; zero if none.
    pub fn stats(&self) -> PreviewStats {
        let mut stats = self.world.as_ref().map(|w| w.stats).unwrap_or_default();
        if let Some(far) = &self.far {
            stats.far_quads = far.quads;
            stats.far_bytes = far.bytes;
            stats.gpu_bytes += far.bytes;
        }
        stats
    }

    fn ensure_target(&mut self, gpu: &GpuContext, size: (u32, u32)) {
        let size = (size.0.max(1), size.1.max(1));
        if self.target.as_ref().is_some_and(|t| t.size == size) {
            return;
        }
        let extent = wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        };
        let color = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("aktis preview output"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OUTPUT_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[DISPLAY_FORMAT],
        });
        let depth = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("aktis preview depth"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        self.generations += 1;
        self.target = Some(Target {
            size,
            color_view: color.create_view(&Default::default()),
            display_view: color.create_view(&wgpu::TextureViewDescriptor {
                label: Some("aktis preview display view"),
                format: Some(DISPLAY_FORMAT),
                ..Default::default()
            }),
            depth_view: depth.create_view(&Default::default()),
            color,
            generation: self.generations,
        });
    }

    /// The output colour texture (for readback), if a frame has been rendered.
    pub fn output_texture(&self) -> Option<&wgpu::Texture> {
        self.target.as_ref().map(|t| &t.color)
    }

    /// Draws the world as `rig` sees it into `color_view` (and `depth_view`, both
    /// `rig.size`): sky, world, far terrain, water plane, translucent faces, overlay. One
    /// submit, so several views can be drawn in a row with their own uniforms.
    fn draw_view(
        &mut self,
        gpu: &GpuContext,
        input: &FrameInput<'_>,
        rig: &CameraRig,
        origin: glam::IVec3,
        color_view: &wgpu::TextureView,
        depth_view: &wgpu::TextureView,
    ) {
        let sun = input.scene.sun.direction();
        let fog = FogModel::new(&input.scene.fog, origin.y);
        let sky_linear =
            SKY_SRGB.map(|c| srgb_to_linear(c) as f32 * input.scene.sky.intensity.max(0.0));
        let water = &input.scene.water;
        let plane_mode = match (water.plane.enabled, water.plane.outside_only) {
            (false, _) => 0u32,
            (true, false) => 1,
            (true, true) => 2,
        };
        let waves = Waves::new(water, origin, input.clock.time).uniform();
        let clip = clip_uniform(&input.scene.clip, origin);
        let frame = FrameUniform {
            view_proj: rig.view_proj().to_cols_array_2d(),
            sun: [sun.x, sun.y, sun.z, input.scene.sun.intensity.max(0.0)],
            eye: rig.eye.extend(0.0).to_array(),
            fog: [
                if fog.enabled() { fog.density } else { 0.0 },
                fog.falloff,
                fog.base,
                fog.layer_count as f32,
            ],
            fog_layers: fog.layers.map(|l| [l.height, l.thickness, l.density, 0.0]),
            fog_color: (fog.albedo * glam::Vec3::from(sky_linear))
                .extend(0.0)
                .to_array(),
            forward: rig
                .forward
                .extend(if rig.ortho_height.is_some() { 1.0 } else { 0.0 })
                .to_array(),
            inv_view_proj: rig.view_proj().inverse().to_cols_array_2d(),
            water: [
                water.plane.surface_y() - origin.y as f32,
                plane_mode as f32,
                if water.custom_color().is_some() {
                    1.0
                } else {
                    0.0
                },
                0.0,
            ],
            water_color: water.plane_color().extend(0.0).to_array(),
            water_layers: [self.water_layers[0], self.water_layers[1], 0, 0],
            plane_detail: if self.world.is_some() {
                self.detail_box
            } else {
                NO_BOX
            },
            plane_far: if self.far.is_some() {
                self.far_square
            } else {
                [0.0; 4]
            },
            screen: [rig.size.0 as f32, rig.size.1 as f32, 0.0, 0.0],
            waves: waves.0,
            wave_frac: waves.1,
            wave_cell: waves.2,
            clip_min: clip.0,
            clip_max: clip.1,
        };
        gpu.queue
            .write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(&frame));
        let overlay = self.overlay.prepare(gpu, origin, rig.view_proj(), rig.size);
        let transparent = input.scene.sky.transparent;
        // A transparent background (M12) clears to alpha 0 and draws no sky.
        let background = !transparent
            && self.background.prepare(
                gpu,
                input.scene,
                rig.view_proj(),
                rig.eye,
                origin,
                sky_linear,
            );

        let sky = if transparent {
            [0.0; 3]
        } else {
            SKY_SRGB.map(|c| srgb_to_linear(c) * f64::from(input.scene.sky.intensity.max(0.0)))
        };
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("aktis preview frame"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("aktis preview pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: sky[0],
                            g: sky[1],
                            b: sky[2],
                            a: if transparent { 0.0 } else { 1.0 },
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if background {
                self.background.draw(&mut pass);
            }
            pass.set_bind_group(0, &self.bind_group, &[]);
            let draw = |pass: &mut wgpu::RenderPass<'_>,
                        pipeline: &wgpu::RenderPipeline,
                        batches: &[Batch]| {
                pass.set_pipeline(pipeline);
                for batch in batches {
                    pass.set_vertex_buffer(0, batch.vertices.slice(..));
                    for &(first, quads, instance) in &batch.draws {
                        pass.draw_indexed(0..quads * 6, first as i32, instance..instance + 1);
                    }
                }
            };
            let use_world = |pass: &mut wgpu::RenderPass<'_>, world: &GpuWorld| {
                pass.set_index_buffer(world.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.set_vertex_buffer(1, world.instances.slice(..));
            };
            let use_far = |pass: &mut wgpu::RenderPass<'_>, far: &GpuFar| {
                pass.set_index_buffer(far.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.set_vertex_buffer(1, far.instances.slice(..));
            };
            // Detail opaque and cutout, far terrain, far water, detail translucent.
            for world in self.world.iter().chain(&self.props) {
                use_world(&mut pass, world);
                draw(&mut pass, &self.pipelines[0], &world.passes[0]);
                draw(&mut pass, &self.pipelines[1], &world.passes[1]);
            }
            if let Some(far) = &self.far {
                use_far(&mut pass, far);
                draw(&mut pass, &self.far_pipelines[0], &far.passes[0]);
                draw(&mut pass, &self.far_pipelines[1], &far.passes[1]);
            }
            if plane_mode != 0 {
                pass.set_pipeline(&self.plane_pipeline);
                pass.draw(0..3, 0..1);
            }
            // Back to front, each section with its own sorted indices (M14 task 8); the
            // props' after the world's.
            for world in self.world.iter().chain(&self.props) {
                pass.set_vertex_buffer(1, world.instances.slice(..));
                pass.set_pipeline(&self.pipelines[2]);
                let mut bound = usize::MAX;
                for &k in &world.translucency.order {
                    let s = &world.translucency.sections[k as usize];
                    let batch = &world.passes[2][s.batch];
                    let Some(indices) = &batch.indices else {
                        continue;
                    };
                    if s.batch != bound {
                        pass.set_vertex_buffer(0, batch.vertices.slice(..));
                        pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
                        bound = s.batch;
                    }
                    pass.draw_indexed(
                        s.index_offset..s.index_offset + s.quads * 6,
                        s.first as i32,
                        s.instance..s.instance + 1,
                    );
                }
            }
            if overlay {
                self.overlay.draw(&mut pass);
            }
        }
        gpu.queue.submit([encoder.finish()]);
    }
}

impl RenderEngine for PreviewRenderer {
    fn name(&self) -> &'static str {
        "Preview"
    }

    fn set_prop_source(&mut self, source: Option<crate::mesh::PropSource>) {
        self.prop_source = source;
        self.props = None;
    }

    fn render(&mut self, gpu: &GpuContext, input: &FrameInput<'_>) -> Result<(), RenderError> {
        self.ensure_target(gpu, input.resolution);
        // Animated textures show their frame at the clock's time (the preview has no
        // LabPBR maps).
        if let Some(blocks) = &self.blocks_texture {
            self.animator
                .update(gpu, input.clock.time, blocks, None, None);
        }
        let target = self.target.as_ref().expect("target just created");
        let (size, color_view, depth_view) = (
            target.size,
            target.color_view.clone(),
            target.depth_view.clone(),
        );

        let origin = self.world.as_ref().map_or(glam::IVec3::ZERO, |w| w.origin);
        let rig = CameraRig::new(&input.scene.camera, origin, size);
        if let Some(src) = &mut self.prop_source
            && self.world.is_some()
            && let Some(meshes) = src.update(&input.scene.props)
        {
            let merged = meshes.merged();
            self.props = (!merged.sections.is_empty()).then(|| gpu_mesh(gpu, &merged));
        }
        if let Some(world) = &mut self.world {
            sort_translucent(gpu, world, rig.eye);
        }
        if let Some(props) = &mut self.props {
            sort_translucent(gpu, props, rig.eye);
        }
        if rig.projection.is_raster() {
            self.draw_view(gpu, input, &rig, origin, &color_view, &depth_view);
            return Ok(());
        }
        // Fisheye, panoramas and VR: six 90° views round the eye, then each pixel looks its
        // direction up in them (`cube_view`).
        let side = cube_side(size, gpu.device.limits().max_texture_dimension_2d);
        let faces = self.cube.faces(gpu, side, OUTPUT_FORMAT, DEPTH_FORMAT);
        let (layers, face_depth) = (faces.layers.clone(), faces.depth.clone());
        for (face, layer) in layers.iter().enumerate() {
            let face_rig = rig.cube_face(face, side);
            self.draw_view(gpu, input, &face_rig, origin, layer, &face_depth);
        }
        self.cube
            .remap(gpu, &rig, input.scene.sky.transparent, &color_view)
    }

    fn output(&self) -> Option<EngineOutput> {
        self.target.as_ref().map(|t| EngineOutput {
            view: t.display_view.clone(),
            texture: t.color.clone(),
            size: t.size,
            generation: t.generation,
        })
    }
}

/// An `R8Uint` texture of `side × side` chunk flags ([`crate::lod::ChunkMask`]).
/// The detail area for the shaders: the sections' x, z bounds relative to the origin.
fn detail_box(mesh: &WorldMesh) -> [f32; 4] {
    mesh.sections
        .iter()
        .map(|s| s.key * 16 - mesh.origin)
        .fold(None, |b: Option<(glam::IVec3, glam::IVec3)>, k| {
            Some(b.map_or((k, k), |(lo, hi)| (lo.min(k), hi.max(k))))
        })
        .map_or(NO_BOX, |(lo, hi)| {
            [
                lo.x as f32,
                lo.z as f32,
                (hi.x + 16) as f32,
                (hi.z + 16) as f32,
            ]
        })
}

fn mask_texture(gpu: &GpuContext, side: u32, bytes: &[u8]) -> wgpu::TextureView {
    let texture = gpu.device.create_texture_with_data(
        &gpu.queue,
        &wgpu::TextureDescriptor {
            label: Some("aktis preview far chunk mask"),
            size: wgpu::Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Uint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        bytes,
    );
    texture.create_view(&Default::default())
}

fn make_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    frame: &wgpu::Buffer,
    textures: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
    far_mask: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("aktis preview bind group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: frame.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(textures),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(far_mask),
            },
        ],
    })
}

fn srgb_to_linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    #[test]
    fn back_to_front_draws_the_farthest_quad_first() {
        let centres = [
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.0, 0.0, 5.0),
            Vec3::ZERO,
        ];
        let from_front = back_to_front(&centres, Vec3::new(0.0, 0.0, -2.0));
        assert_eq!(
            from_front,
            [4, 5, 6, 4, 6, 7, 0, 1, 2, 0, 2, 3, 8, 9, 10, 8, 10, 11]
        );
        let from_back = back_to_front(&centres, Vec3::new(0.0, 0.0, 9.0));
        assert_eq!(&from_back[..6], &[8, 9, 10, 8, 10, 11]);
        assert!(back_to_front(&[], Vec3::ZERO).is_empty());
    }
}
