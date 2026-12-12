//! Running a shader pack's pipeline (M5 task 7): render targets, one wgpu pipeline per
//! program, and a frame in Iris's order.
//!
//! ```text
//! ShaderPackRenderer::new(gpu, pack)          compile programs, build pipelines (once)
//!   .upload_world(gpu, &pack_mesh, &atlas)    vertex buffers, atlas textures
//!     (or begin_world → WorldUpload::push per section → finish_world, streamed)
//!   .render(gpu, &frame_inputs)               one frame → output() (top-down Rgba8Unorm)
//!
//! frame: shadow pass (solid, cutout → shadowtex1, translucent → shadowtex0)
//!        → clear → prepare* → sky (disc, stars, sun, moon) → terrain solid → terrain cutout (alpha test) → depth copies
//!        → deferred* → water (blended) → depth copies → composite* → final → flip to output
//!        → copy flipped history buffers (not cleared) alt → main
//! ```
//!
//! Buffer ping-pong follows Iris: every colour buffer has a main and an alt texture; a
//! full-screen pass reads one side and writes the other, and the buffers it wrote flip;
//! gbuffers programs write the side being read. Details in `docs/subsystems/shader-packs.md`
//! → "Pipeline runner".

mod custom;
pub mod images;
mod pool;
mod raw;
mod resources;
pub mod shadow;
mod targets;

pub use resources::{Resources, lightmap_texels, noise_texels};
pub use targets::{
    BUFFERS, BufferSettings, LEGACY_NAMES, Targets, buffer_index, buffer_settings, has_alpha,
    pack_format,
};

use std::collections::BTreeMap;

use aktis_render::mesh::quad_indices;
use aktis_render::{GpuContext, RenderError};

use self::custom::CustomTextures;
use self::images::{GpuImage, ImageSpec};
use self::shadow::{SHADOW_COLORS, ShadowSettings, ShadowTargets, shadow_color_index};
use crate::atlas::Atlas;
use crate::compile::{
    CompiledProgram, ProgramLayout, ProgramOptions, SHADOW_FILTER_CONSTANT, TextureSlot, WorkGroups,
};
use crate::geometry::{DrawGroup, PackMesh, PackVertex};
use crate::pack::ShaderPack;
use crate::programs::{ProgramSource, Stage};
use crate::uniforms::{CustomUniforms, DrawKind, FrameInputs, Uniforms, Value, frame, write_block};
use crate::{CompileError, ProgramCompiler};

/// Largest vertex buffer the runner creates (sections are split across several).
const MAX_BATCH_BYTES: u64 = 32 * 1024 * 1024;

/// Where a sampler's texture comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    Atlas,
    AtlasNormal,
    AtlasSpecular,
    Lightmap,
    Noise,
    Buffer(usize),
    Depth(usize),
    /// `dhDepthTex0` (far terrain with water) or `dhDepthTex1` (before water), M8 task 8;
    /// the stand-in (depth 1) without far terrain.
    DhDepth(usize),
    /// `shadowtex0` (everything) or `shadowtex1` (before translucents); the stand-in
    /// (depth 1) without a shadow pass or inside it.
    ShadowTex(usize),
    /// `shadowcolorN`; white without a shadow pass, inside it, or if not created.
    ShadowColor(usize),
    Black,
    /// The sun or moon texture (sky programs), white for the disc and stars.
    SkyTexture,
    /// A custom texture (`texture.<stage>.<name>`, `customTexture.<name>`, `texture.noise`):
    /// its index in `Resources::custom`.
    Custom(usize),
    /// A custom image read through its sampler name (M19 task 2): its index in the pack's
    /// image list.
    Image(usize),
}

/// The texture a storage image binds (M19 task 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ImageSource {
    /// `colorimgN`: the side of colortexN being read.
    Buffer(usize),
    /// `shadowcolorimgN`: the current side of shadowcolorN.
    ShadowColor(usize),
    /// A custom image (`image.<name>`).
    Custom(usize),
}

#[derive(Debug)]
struct ImageSlot {
    binding: u32,
    source: ImageSource,
}

/// A program's pipeline.
#[derive(Debug)]
enum Pipeline {
    Render(wgpu::RenderPipeline),
    /// A compute program (M19 task 2) and its dispatch: groups and local size.
    Compute(wgpu::ComputePipeline, WorkGroups, [u32; 3]),
}

/// What a program draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// World geometry into the gbuffers.
    Gbuffers,
    /// The sky (disc, stars, sun, moon) into the gbuffers, before the world.
    Sky,
    /// A full-screen or compute pass (setup, begin, prepare, deferred, composite, final).
    FullScreen,
    /// World geometry into the shadow map (`shadow*` programs).
    Shadow,
    /// A `shadowcomp` pass: full-screen into the shadowcolor buffers, or compute.
    ShadowComp,
}

/// How a texture is sampled; textures of one kind share a sampler (ADR 0014 addendum).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum SamplerKind {
    /// The block atlas: nearest, linear between mips, repeat.
    Atlas,
    /// Nearest, clamped (depth, unfilterable buffers, sun/moon, stand-ins). Also fits
    /// unfilterable textures.
    NearestClamp,
    /// Linear, clamped (filterable buffers and shadowcolors, the lightmap).
    LinearClamp,
    /// Linear, repeating (noise).
    LinearRepeat,
    /// Nearest, repeating (custom textures without `blur`).
    NearestRepeat,
}

impl SamplerKind {
    fn of(source: Source, filterable: bool) -> Self {
        match source {
            Source::Atlas | Source::AtlasNormal | Source::AtlasSpecular => Self::Atlas,
            Source::Lightmap => Self::LinearClamp,
            Source::Noise => Self::LinearRepeat,
            // Custom textures carry their own kind (see `build_program`).
            Source::Custom(_) | Source::Image(_) => Self::LinearClamp,
            Source::Buffer(_) | Source::ShadowColor(_) if filterable => Self::LinearClamp,
            Source::Buffer(_)
            | Source::Depth(_)
            | Source::DhDepth(_)
            | Source::ShadowTex(_)
            | Source::ShadowColor(_)
            | Source::Black
            | Source::SkyTexture => Self::NearestClamp,
        }
    }

    fn binding_type(self) -> wgpu::SamplerBindingType {
        match self {
            Self::NearestClamp | Self::NearestRepeat => wgpu::SamplerBindingType::NonFiltering,
            _ => wgpu::SamplerBindingType::Filtering,
        }
    }
}

#[derive(Debug)]
struct Slot {
    texture_binding: u32,
    source: Source,
}

/// wgpu formats of the targets programs write and sample: (format, filterable, has
/// alpha) per colour buffer and per shadowcolor buffer (filterable is off for a
/// `shadowcolorNNearest` buffer); and the shadow-compare filter.
#[derive(Debug, Clone, Copy)]
struct Formats {
    buffers: [(wgpu::TextureFormat, bool, bool); BUFFERS],
    shadow_colors: [(wgpu::TextureFormat, bool, bool); SHADOW_COLORS],
    /// Shadow compares use the 2×2 filter ([`ShadowSettings::compare_filter`]).
    compare_filter: bool,
}

/// What a built program binds ([`ShaderPackRenderer::program_bindings`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramBindings {
    /// Program name.
    pub name: String,
    /// Textures it samples (unused declarations dropped).
    pub textures: usize,
    /// Samplers after sharing (one per way of sampling).
    pub samplers: usize,
}

/// One built program.
#[derive(Debug)]
struct Program {
    name: String,
    role: &'static str,
    render_stage: i32,
    layout: ProgramLayout,
    pipeline: Pipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    uniform_buffer: Option<wgpu::Buffer>,
    slots: Vec<Slot>,
    /// Storage images.
    images: Vec<ImageSlot>,
    /// Textures the program both samples and writes as an image: before it runs they are
    /// copied to their other side (or twin), which its samplers read.
    conflicts: Vec<ImageSource>,
    /// Shared samplers: (binding, kind).
    samplers: Vec<(u32, SamplerKind)>,
    /// (fragment output location, colour buffer).
    outputs: Vec<(u32, usize)>,
    warned_missing: std::cell::Cell<bool>,
    /// One uniform buffer per entity or block-entity group drawn this frame (M19 task 5):
    /// the groups differ in `entityId` / `blockEntityId`, and every write lands before the
    /// frame's commands run, so they can't share [`Self::uniform_buffer`].
    group_uniforms: std::cell::RefCell<Vec<wgpu::Buffer>>,
    /// The vertex replay (M24 task 3, ADR 0054): a compute program run over the draw's
    /// vertices before it, doing the vertex stage's image writes.
    replay: Option<Box<Program>>,
    /// For a replay: the binding of the vertex storage buffer; the range uniform block is
    /// the next one.
    vertex_buffer: Option<u32>,
    /// For a replay: the ranges of this frame's draws (first vertex, count), one per
    /// [`replay_stride`] bytes.
    ranges: std::cell::RefCell<Option<wgpu::Buffer>>,
}

impl Program {
    /// The render pipeline (full-screen and geometry programs; compute programs are
    /// dispatched instead and never reach a render pass).
    fn render_pipeline(&self) -> &wgpu::RenderPipeline {
        match &self.pipeline {
            Pipeline::Render(p) => p,
            Pipeline::Compute(..) => unreachable!("{} is a compute program", self.name),
        }
    }
}

/// A vertex buffer of the world (a page).
#[derive(Debug)]
struct WorldBatch {
    buffer: wgpu::Buffer,
}

/// The world's vertices on the GPU, per pass.
#[derive(Debug, Default)]
struct GpuWorld {
    origin: glam::IVec3,
    /// Vertex buffers per pass: solid, cutout, translucent.
    passes: [Vec<WorldBatch>; 3],
    /// Draws per pass in order: (buffer, first quad, quads).
    draws: [Vec<(usize, u32, u32)>; 3],
    index: Option<wgpu::Buffer>,
    /// Quads the index buffer covers.
    index_quads: u32,
}

impl GpuWorld {
    /// Adds `buffer` to `pass`, drawn whole (`quads` quads).
    fn push_whole(&mut self, pass: usize, buffer: wgpu::Buffer, quads: u32) {
        self.draws[pass].push((self.passes[pass].len(), 0, quads));
        self.passes[pass].push(WorldBatch { buffer });
    }

    /// Makes the index buffer cover runs of `quads` quads (kept when it already does).
    fn set_index(&mut self, gpu: &GpuContext, quads: u32) {
        use wgpu::util::DeviceExt;
        if quads == 0 || (self.index.is_some() && quads <= self.index_quads) {
            return;
        }
        self.index_quads = quads;
        self.index = Some(
            gpu.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("shader-pack indices"),
                    contents: bytemuck::cast_slice(&quad_indices(quads)),
                    usage: wgpu::BufferUsages::INDEX,
                }),
        );
    }

    /// Bytes of the vertex and index buffers.
    fn gpu_bytes(&self) -> u64 {
        self.passes
            .iter()
            .flatten()
            .map(|b| b.buffer.size())
            .chain(self.index.as_ref().map(wgpu::Buffer::size))
            .sum()
    }
}

/// Entity and block-entity quads on the GPU (M19 task 5): one vertex buffer, each
/// (group, id) a contiguous run drawn with its own `entityId` / `blockEntityId`.
#[derive(Debug, Default)]
struct GpuGroups {
    origin: glam::IVec3,
    vertices: Option<wgpu::Buffer>,
    /// Indices for the largest run.
    index: Option<wgpu::Buffer>,
    /// (group, id, first quad, quads), sorted by group then id.
    draws: Vec<(DrawGroup, i32, u32, u32)>,
}

impl GpuGroups {
    /// Uploads `groups` (positions relative to `origin`). Runs past the device's largest
    /// buffer are left out with a warning.
    fn upload(
        gpu: &GpuContext,
        origin: glam::IVec3,
        groups: &BTreeMap<(DrawGroup, i32), Vec<PackVertex>>,
    ) -> Self {
        use wgpu::util::DeviceExt;
        let max = gpu.device.limits().max_buffer_size / PackVertex::SIZE;
        let mut all: Vec<PackVertex> = Vec::new();
        let mut draws = Vec::new();
        let mut largest = 0;
        for (&(group, id), vertices) in groups {
            if (all.len() + vertices.len()) as u64 > max {
                log::warn!("shader pack: too many entity vertices; {group:?} {id} left out");
                continue;
            }
            let quads = (vertices.len() / 4) as u32;
            if quads == 0 {
                continue;
            }
            draws.push((group, id, (all.len() / 4) as u32, quads));
            largest = largest.max(quads);
            all.extend_from_slice(&vertices[..quads as usize * 4]);
        }
        if all.is_empty() {
            return Self {
                origin,
                ..Self::default()
            };
        }
        let buffer = |label, contents: &[u8], usage| {
            gpu.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(label),
                    contents,
                    usage,
                })
        };
        Self {
            origin,
            vertices: Some(buffer(
                "shader-pack entity vertices",
                bytemuck::cast_slice(&all),
                wgpu::BufferUsages::VERTEX,
            )),
            index: Some(buffer(
                "shader-pack entity indices",
                bytemuck::cast_slice(&quad_indices(largest)),
                wgpu::BufferUsages::INDEX,
            )),
            draws,
        }
    }

    fn gpu_bytes(&self) -> u64 {
        self.vertices
            .iter()
            .chain(self.index.iter())
            .map(wgpu::Buffer::size)
            .sum()
    }
}

/// What the cloud quads were built for (M19 task 5b): rebuilt when the camera enters
/// another cloud column or the layer changes.
#[derive(Debug, Clone, PartialEq)]
struct CloudKey {
    column: (i64, i64),
    clouds: aktis_scene::Clouds,
    map: (u32, u32),
}

pub use self::pool::WorldUpload;

/// Renders a shader pack.
#[derive(Debug)]
pub struct ShaderPackRenderer {
    shadow_solid: Option<Program>,
    shadow_cutout: Option<Program>,
    shadow_water: Option<Program>,
    sky_basic: Option<Program>,
    stars: Option<Program>,
    sun: Option<Program>,
    moon: Option<Program>,
    terrain_solid: Option<Program>,
    terrain_cutout: Option<Program>,
    water: Option<Program>,
    /// Entity and block-entity programs (M19 task 5).
    entities: Option<Program>,
    entities_translucent: Option<Program>,
    block: Option<Program>,
    block_translucent: Option<Program>,
    beaconbeam: Option<Program>,
    /// `gbuffers_clouds` (M19 task 5b; not built with `clouds=off`), the pack's `clouds=`
    /// mode, the cloud quads (pass 0, relative to their origin) and what they were built for.
    clouds: Option<Program>,
    cloud_mode: crate::clouds::CloudMode,
    cloud_mesh: GpuWorld,
    cloud_key: Option<CloudKey>,
    /// `gbuffers_weather` (M19 task 5c), this frame's streaks (pass 0 rain, pass 1 snow) and
    /// the columns round the camera the engine found in the world (`None`: open columns).
    weather: Option<Program>,
    weather_mesh: GpuWorld,
    weather_columns: Option<Vec<crate::weather::WeatherColumn>>,
    /// Their shadow programs (unless `shadowEntities` / `shadowBlockEntities` is false).
    shadow_entities: Option<Program>,
    shadow_block: Option<Program>,
    /// The pack's `entity.properties`, for the prop layer's `entityId`.
    entity_ids: crate::block_ids::EntityIdMap,
    /// Distant Horizons programs (M8 task 8; only compiled with `DISTANT_HORIZONS`).
    dh_terrain: Option<Program>,
    dh_water: Option<Program>,
    /// `dh_shadow` for the far land and, blended, the far water in the shadow pass (M19
    /// task 4; only with `DISTANT_HORIZONS` and `dhShadow.enabled` not `false`).
    dh_shadow: Option<Program>,
    dh_shadow_water: Option<Program>,
    /// Far terrain for the `dh_*` programs: solid in pass 0, water in pass 2.
    far: GpuWorld,
    /// `dhRenderDistance` in blocks while far terrain is uploaded, else 0.
    far_distance: f32,
    /// The detail area (lowest block corner, highest block corner + 1) whose columns
    /// `dh_shadow` leaves out, while far terrain is uploaded.
    far_detail: Option<(glam::IVec3, glam::IVec3)>,
    /// Passes in run order; a pass's compute programs come before its full-screen one
    /// (M19 task 2). `setup` is compute only and runs once per build and resize.
    setup: Vec<Program>,
    begin: Vec<Program>,
    shadowcomp: Vec<Program>,
    prepare: Vec<Program>,
    deferred: Vec<Program>,
    composite: Vec<Program>,
    /// `final.csh` and friends, before `final`.
    final_computes: Vec<Program>,
    final_pass: Option<Program>,
    /// The `setup` passes run before the next frame.
    setup_pending: bool,
    /// Whether shadow programs built (the shadow targets also exist for `shadowcomp`
    /// and shadowcolor images).
    shadow_programs: bool,
    /// Custom images: specs, which are bound as images, which need a twin.
    image_specs: Vec<ImageSpec>,
    image_storage: Vec<bool>,
    image_twins: Vec<bool>,
    /// The images, once the first frame created them.
    images: Vec<GpuImage>,
    storage_buffers: [bool; BUFFERS],
    errors: Vec<String>,
    settings: [BufferSettings; BUFFERS],
    used: [bool; BUFFERS],
    custom: CustomUniforms,
    shadow_settings: ShadowSettings,
    /// The shadow map, when the pack has shadow programs that built.
    shadow: Option<ShadowTargets>,
    resources: Resources,
    targets: Option<Targets>,
    world: GpuWorld,
    /// Where each chunk's vertices are in the world's pages (M22 task 5).
    pool: pool::WorldPool,
    /// The world's entity and block-entity quads (M19 task 5).
    groups: GpuGroups,
    /// The prop layer (M17 task 4, ADR 0037): entity groups drawn after the world's, with
    /// the world's mesh origin.
    props: GpuGroups,
    /// The uploaded atlas's layout (no texels), for the prop layer's vertices.
    atlas_layout: Option<Atlas>,
    /// Which frame each animated texture shows in the atlas (M20 task 2).
    atlas_animator: aktis_render::textures::TextureAnimator,
    quad: wgpu::Buffer,
    quad_index: wgpu::Buffer,
    depth_copy: (wgpu::RenderPipeline, wgpu::BindGroupLayout),
    flip: (wgpu::RenderPipeline, wgpu::BindGroupLayout),
    /// Writes the detail depth into the far depth buffer before `dh_water` (M8 task 8).
    dh_merge: DhMerge,
}

/// The pipeline and plane uniform of [`ShaderPackRenderer`]'s depth merge.
#[derive(Debug)]
struct DhMerge {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    planes: wgpu::Buffer,
}

impl DhMerge {
    fn new(gpu: &GpuContext) -> Self {
        let device = &gpu.device;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("far depth merge"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../../shaders/dh_depth_merge.wgsl").into(),
            ),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("far depth merge"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("far depth merge"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("far depth merge"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: targets::DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[],
            }),
            multiview_mask: None,
            cache: None,
        });
        let planes = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("far depth merge planes"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            layout,
            planes,
        }
    }

    /// Writes `depth` (the detail area's, pack projection `near`..`far`) into `dh_depth`
    /// (projection `dh_near`..`dh_far`), keeping the nearer value.
    #[allow(clippy::too_many_arguments)]
    fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        gpu: &GpuContext,
        depth: &wgpu::TextureView,
        dh_depth: &wgpu::TextureView,
        planes: [f32; 4],
    ) {
        gpu.queue
            .write_buffer(&self.planes, 0, bytemuck::cast_slice(&planes));
        let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("far depth merge"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(depth),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.planes.as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("far depth merge"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: dh_depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

impl ShaderPackRenderer {
    /// Compiles the overworld programs of `pack` and builds their pipelines. Programs that
    /// fail are skipped and listed in [`Self::errors`]; the frame runs without them.
    pub fn new(gpu: &GpuContext, pack: &ShaderPack) -> Result<Self, CompileError> {
        Self::with_assets(gpu, pack, None)
    }

    /// Like [`Self::new`], with the world's asset stack for custom textures given as
    /// resource locations (M19 task 3); without one they keep their samplers' usual
    /// sources.
    pub fn with_assets(
        gpu: &GpuContext,
        pack: &ShaderPack,
        assets: Option<&aktis_assets::AssetStack>,
    ) -> Result<Self, CompileError> {
        if !pack.missing_features().is_empty() {
            return Err(CompileError::MissingFeatures(
                pack.missing_features().to_vec(),
            ));
        }
        let compiler = ProgramCompiler::new()?;
        let set = pack.programs("minecraft:overworld");
        let props = pack.properties();
        let mut errors = Vec::new();

        // Compile: (phase, name, source, options).
        let alpha = |name: &str, default: Option<f32>| -> Option<f32> {
            match props.get(&format!("alphaTest.{name}")) {
                Some(v) => parse_alpha_test(v),
                None => default,
            }
        };
        let mut compiled: Vec<(&'static str, CompiledProgram)> = Vec::new();
        let mut compile =
            |role: &'static str, source: Option<&ProgramSource>, options: ProgramOptions| {
                let Some(source) = source else { return };
                match compiler.compile_with(pack, source, &options) {
                    Ok(p) => compiled.push((role, p)),
                    Err(e) => errors.push(e.to_string()),
                }
            };
        // Shadow pass: one program per terrain pass (all fall back to `shadow`); cutout
        // geometry gets the same alpha test as in the gbuffers.
        for (role, name, default) in [
            ("shadow_solid", "shadow_solid", None),
            ("shadow_cutout", "shadow_cutout", Some(0.1)),
            ("shadow_water", "shadow_water", None),
        ] {
            let source = set.resolve(name);
            compile(
                role,
                source,
                ProgramOptions {
                    alpha_test: source.and_then(|p| alpha(&p.name, default)),
                    clip: true,
                    hole: false,
                    // Voxelising packs write images here (M24 task 3).
                    replay_vertex_writes: true,
                },
            );
        }
        let skybasic = set.resolve("gbuffers_skybasic");
        let skytextured = set.resolve("gbuffers_skytextured");
        for (role, source) in [
            ("sky", skybasic),
            ("stars", skybasic),
            ("sun", skytextured),
            ("moon", skytextured),
        ] {
            compile(
                role,
                source,
                ProgramOptions {
                    alpha_test: source.and_then(|p| alpha(&p.name, None)),
                    clip: false,
                    hole: false,
                    replay_vertex_writes: false,
                },
            );
        }
        let solid = set.resolve("gbuffers_terrain_solid");
        let cutout = set.resolve("gbuffers_terrain_cutout");
        let water = set.resolve("gbuffers_water");
        compile(
            "solid",
            solid,
            ProgramOptions {
                alpha_test: solid.and_then(|p| alpha(&p.name, None)),
                clip: true,
                hole: false,
                replay_vertex_writes: false,
            },
        );
        compile(
            "cutout",
            cutout,
            ProgramOptions {
                alpha_test: cutout.and_then(|p| alpha(&p.name, Some(0.1))),
                clip: true,
                hole: false,
                replay_vertex_writes: false,
            },
        );
        compile(
            "water",
            water,
            ProgramOptions {
                alpha_test: water.and_then(|p| alpha(&p.name, None)),
                clip: true,
                hole: false,
                replay_vertex_writes: false,
            },
        );
        // Entities and block entities (M19 task 5): opaque and cutout quads with Iris's
        // alpha test (0.1), blended ones blended like water; their shadow programs unless
        // `shadowEntities` / `shadowBlockEntities` is false.
        let shadow_on = |key: &str| {
            props
                .get(key)
                .is_none_or(|v| !v.trim().eq_ignore_ascii_case("false"))
        };
        for (role, name, default, on) in [
            ("entities", "gbuffers_entities", Some(0.1), true),
            (
                "entities_translucent",
                "gbuffers_entities_translucent",
                Some(0.1),
                true,
            ),
            ("block", "gbuffers_block", Some(0.1), true),
            (
                "block_translucent",
                "gbuffers_block_translucent",
                Some(0.1),
                true,
            ),
            ("beaconbeam", "gbuffers_beaconbeam", None, true),
            (
                "shadow_entities",
                "shadow_entities",
                Some(0.1),
                shadow_on("shadowEntities"),
            ),
            (
                "shadow_block",
                "shadow_block",
                Some(0.1),
                shadow_on("shadowBlockEntities"),
            ),
        ] {
            if !on {
                continue;
            }
            let source = set.resolve(name);
            compile(
                role,
                source,
                ProgramOptions {
                    alpha_test: source.and_then(|p| alpha(&p.name, default)),
                    clip: true,
                    hole: false,
                    // The shadow programs fall back to `shadow`, which may voxelise (M24
                    // task 3); their replay isn't run, so entities write no voxels.
                    replay_vertex_writes: role.starts_with("shadow_"),
                },
            );
        }
        // The scene's cloud layer (M19 task 5b), unless the pack sets `clouds=off`.
        let cloud_mode = crate::clouds::CloudMode::parse(props.get("clouds"));
        if cloud_mode != crate::clouds::CloudMode::Off {
            let source = set.resolve("gbuffers_clouds");
            compile(
                "clouds",
                source,
                ProgramOptions {
                    alpha_test: source.and_then(|p| alpha(&p.name, Some(0.1))),
                    clip: false,
                    hole: false,
                    replay_vertex_writes: false,
                },
            );
        }
        // Rain and snow (M19 task 5c).
        let source = set.resolve("gbuffers_weather");
        compile(
            "weather",
            source,
            ProgramOptions {
                alpha_test: source.and_then(|p| alpha(&p.name, Some(0.1))),
                clip: false,
                hole: false,
                replay_vertex_writes: false,
            },
        );
        // Distant Horizons programs, when far terrain is drawn (`DISTANT_HORIZONS`, M8 task 8).
        if pack.macros().contains_key("DISTANT_HORIZONS") {
            for (role, name) in [("dh_terrain", "dh_terrain"), ("dh_water", "dh_water")] {
                let source = set.resolve(name);
                compile(
                    role,
                    source,
                    ProgramOptions {
                        alpha_test: source.and_then(|p| alpha(&p.name, None)),
                        clip: true,
                        hole: false,
                        replay_vertex_writes: false,
                    },
                );
            }
            // `dh_shadow` (M19 task 4): far terrain in the shadow pass, once for the land
            // and once, blended, for the water; off with `dhShadow.enabled = false`.
            let dh_shadow_on = props
                .get("dhShadow.enabled")
                .is_none_or(|v| !v.trim().eq_ignore_ascii_case("false"));
            if dh_shadow_on {
                let source = set.resolve("dh_shadow");
                for role in ["dh_shadow", "dh_shadow_water"] {
                    compile(
                        role,
                        source,
                        ProgramOptions {
                            alpha_test: source.and_then(|p| alpha(&p.name, None)),
                            clip: true,
                            hole: true,
                            // As the entity shadow programs: writes dropped, not replayed.
                            replay_vertex_writes: true,
                        },
                    );
                }
            } else if set.resolve("dh_shadow").is_some() {
                log::info!("shader pack: dh_shadow is off (dhShadow.enabled = false)");
            }
        }
        // Passes: each index's compute programs, then its full-screen program (M19 task 2).
        for group in [
            "setup",
            "begin",
            "shadowcomp",
            "prepare",
            "deferred",
            "composite",
        ] {
            for index in set.pass_indices(group) {
                let name = crate::programs::pass_name(group, index);
                for c in set.computes_for(&name) {
                    compile(group, Some(c), ProgramOptions::default());
                }
                if group != "setup" {
                    compile(group, set.get(&name), ProgramOptions::default());
                }
            }
        }
        for c in set.computes_for("final") {
            compile("final_compute", Some(c), ProgramOptions::default());
        }
        compile("final", set.get("final"), ProgramOptions::default());

        // Buffer formats and clears from every program's directives.
        // Iris's rule looks at declarations, used or not.
        let gdepth = compiled.iter().any(|(_, p)| {
            p.layout.textures.iter().any(|t| t.name == "gdepth")
                || p.layout.unused_textures.iter().any(|t| t == "gdepth")
        });
        let settings = buffer_settings(compiled.iter().flat_map(|(_, p)| p.consts.iter()), gdepth);
        // `watershadow` declared anywhere: `shadow` then means shadowtex1.
        let watershadow = compiled.iter().any(|(_, p)| {
            p.layout.textures.iter().any(|t| t.name == "watershadow")
                || p.layout.unused_textures.iter().any(|t| t == "watershadow")
        });
        let options: std::collections::BTreeMap<String, String> = pack
            .options()
            .values
            .keys()
            .filter_map(|k| Some((k.clone(), pack.options().value(k, pack.option_values())?)))
            .collect();
        let shadow_settings = ShadowSettings::from_consts(
            compiled.iter().flat_map(|(_, p)| p.consts.iter()),
            &options,
            gpu.device.limits().max_texture_dimension_2d,
        );
        let features = gpu.device.features();
        let (image_specs, image_errors) = images::parse_images(props, features);
        errors.extend(image_errors);
        let mut used = [false; BUFFERS];
        let mut used_shadow = [false; SHADOW_COLORS];
        let mut storage_buffers = [false; BUFFERS];
        let mut storage_shadow = [false; SHADOW_COLORS];
        let mut alt_shadow = [false; SHADOW_COLORS];
        let mut image_storage = vec![false; image_specs.len()];
        let mut image_twins = vec![false; image_specs.len()];
        // A program's vertex replay (M24 task 3) binds images the program itself no longer
        // does.
        let with_replays = compiled.iter().flat_map(|(role, p)| {
            std::iter::once((role, p)).chain(p.replay.as_deref().map(|r| (role, r)))
        });
        for (role, p) in with_replays {
            let phase = phase_of(role);
            let mut sampled = Vec::new();
            let mut written = Vec::new();
            for t in &p.layout.textures {
                if t.is_image() {
                    let Some(source) = image_source(&t.name, &image_specs) else {
                        continue;
                    };
                    match source {
                        ImageSource::Buffer(i) => (used[i], storage_buffers[i]) = (true, true),
                        ImageSource::ShadowColor(i) => {
                            (used_shadow[i], storage_shadow[i]) = (true, true);
                        }
                        ImageSource::Custom(i) => image_storage[i] = true,
                    }
                    if p.image(t.texture_binding)
                        .is_some_and(|i| i.access.contains(naga::StorageAccess::STORE))
                    {
                        written.push(source);
                    }
                    continue;
                }
                match sampled_source(&t.name, phase, watershadow, &image_specs) {
                    Source::Buffer(i) => {
                        used[i] = true;
                        sampled.push(ImageSource::Buffer(i));
                    }
                    Source::ShadowColor(i) if phase != Phase::Shadow => {
                        used_shadow[i] = true;
                        sampled.push(ImageSource::ShadowColor(i));
                    }
                    Source::Image(i) => sampled.push(ImageSource::Custom(i)),
                    _ => {}
                }
            }
            for w in written.iter().filter(|w| sampled.contains(w)) {
                match *w {
                    ImageSource::ShadowColor(i) => alt_shadow[i] = true,
                    ImageSource::Custom(i) => image_twins[i] = true,
                    ImageSource::Buffer(_) => {}
                }
            }
            let shadow_outputs = writes_shadow(phase);
            let (outputs, count) = if shadow_outputs {
                (&mut used_shadow[..], SHADOW_COLORS)
            } else {
                (&mut used[..], BUFFERS)
            };
            for (_, b) in output_buffers(p) {
                if b < count {
                    outputs[b] = true;
                    if phase == Phase::ShadowComp && p.stage(Stage::Fragment).is_some() {
                        alt_shadow[b] = true;
                    }
                }
            }
        }
        used[0] = true; // the default output when there's no final pass

        let format_of = |s: &BufferSettings| {
            let (f, filterable) = pack_format(&s.format, features);
            (f, filterable, has_alpha(&s.format))
        };
        let formats = Formats {
            buffers: std::array::from_fn(|i| format_of(&settings[i])),
            // `shadowcolorNNearest` samples without filtering.
            shadow_colors: std::array::from_fn(|i| {
                let (f, filterable, alpha) = format_of(&shadow_settings.colors[i]);
                (f, filterable && !shadow_settings.color_nearest[i], alpha)
            }),
            compare_filter: shadow_settings.compare_filter,
        };
        // Which formats can be storage images here (buffers and images bound as one).
        let mut storage_ok = std::collections::HashMap::new();
        let mut can_store = |f: wgpu::TextureFormat| {
            *storage_ok
                .entry(f)
                .or_insert_with(|| images::storage_supported(gpu, f))
        };
        let storage = Storage {
            buffers: std::array::from_fn(|i| storage_buffers[i] && can_store(formats.buffers[i].0)),
            shadow_colors: std::array::from_fn(|i| {
                storage_shadow[i] && can_store(formats.shadow_colors[i].0)
            }),
            images: image_specs
                .iter()
                .zip(&image_storage)
                .map(|(s, &u)| u && can_store(s.format))
                .collect(),
        };
        let custom_textures = CustomTextures::load(gpu, pack, assets);
        let mut programs: Vec<(&'static str, Program)> = Vec::new();
        for (role, p) in compiled {
            let input = BuildInput {
                formats: &formats,
                watershadow,
                customs: &custom_textures,
                images: &image_specs,
                storage: &storage,
            };
            match build_program(gpu, props, role, p, &input) {
                Ok(prog) => programs.push((role, prog)),
                Err(e) => errors.push(e),
            }
        }
        let take = |programs: &mut Vec<(&'static str, Program)>, role: &str| -> Vec<Program> {
            let (hit, rest): (Vec<_>, Vec<_>) = programs.drain(..).partition(|(r, _)| *r == role);
            *programs = rest;
            hit.into_iter().map(|(_, p)| p).collect()
        };
        let one = |v: Vec<Program>| v.into_iter().next();
        let shadow_solid = one(take(&mut programs, "shadow_solid"));
        let shadow_cutout = one(take(&mut programs, "shadow_cutout"));
        let shadow_water = one(take(&mut programs, "shadow_water"));
        let shadow_entities = one(take(&mut programs, "shadow_entities"));
        let shadow_block = one(take(&mut programs, "shadow_block"));
        let shadow_programs =
            shadow_solid.is_some() || shadow_cutout.is_some() || shadow_water.is_some();
        let setup = take(&mut programs, "setup");
        let begin = take(&mut programs, "begin");
        let shadowcomp = take(&mut programs, "shadowcomp");
        let shadow = (shadow_programs || !shadowcomp.is_empty() || storage_shadow.contains(&true))
            .then(|| {
                ShadowTargets::new(
                    gpu,
                    &shadow_settings,
                    &used_shadow,
                    &alt_shadow,
                    &storage.shadow_colors,
                )
            });
        let sky_basic = one(take(&mut programs, "sky"));
        let stars = one(take(&mut programs, "stars"));
        let sun = one(take(&mut programs, "sun"));
        let moon = one(take(&mut programs, "moon"));
        let terrain_solid = one(take(&mut programs, "solid"));
        let terrain_cutout = one(take(&mut programs, "cutout"));
        let water = one(take(&mut programs, "water"));
        let entities = one(take(&mut programs, "entities"));
        let entities_translucent = one(take(&mut programs, "entities_translucent"));
        let block = one(take(&mut programs, "block"));
        let block_translucent = one(take(&mut programs, "block_translucent"));
        let beaconbeam = one(take(&mut programs, "beaconbeam"));
        let clouds = one(take(&mut programs, "clouds"));
        let weather = one(take(&mut programs, "weather"));
        let dh_terrain = one(take(&mut programs, "dh_terrain"));
        let dh_water = one(take(&mut programs, "dh_water"));
        let dh_shadow = one(take(&mut programs, "dh_shadow"));
        let dh_shadow_water = one(take(&mut programs, "dh_shadow_water"));
        let prepare = take(&mut programs, "prepare");
        let deferred = take(&mut programs, "deferred");
        let composite = take(&mut programs, "composite");
        let final_computes = take(&mut programs, "final_compute");
        let final_pass = one(take(&mut programs, "final"));

        let (custom, custom_errors) = CustomUniforms::parse(&props.custom_uniforms);
        errors.extend(custom_errors.into_iter().map(|e| e.to_string()));
        for e in &errors {
            log::warn!("shader pack: {e}");
        }

        let quad: Vec<PackVertex> = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
            .into_iter()
            .map(|(x, y)| PackVertex {
                position: [x, y, 0.0],
                color: [255; 4],
                uv: [(x * 65535.0) as u16, (y * 65535.0) as u16],
                lightmap: [crate::geometry::f16_bits(240.0); 2],
                normal: [0, 0, 127, 0],
                entity: PackVertex::NO_ENTITY,
                mid_uv: [32768; 2],
                tangent: [127, 0, 0, 127],
                mid_block: [0; 4],
            })
            .collect();
        let buffer = |label: &str, data: &[u8], usage: wgpu::BufferUsages| {
            use wgpu::util::DeviceExt;
            gpu.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(label),
                    contents: data,
                    usage,
                })
        };
        Ok(Self {
            shadow_solid,
            shadow_cutout,
            shadow_water,
            sky_basic,
            stars,
            sun,
            moon,
            terrain_solid,
            terrain_cutout,
            water,
            entities,
            entities_translucent,
            block,
            block_translucent,
            beaconbeam,
            clouds,
            cloud_mode,
            cloud_mesh: GpuWorld::default(),
            cloud_key: None,
            weather,
            weather_mesh: GpuWorld::default(),
            weather_columns: None,
            shadow_entities,
            shadow_block,
            entity_ids: pack.entity_ids(),
            dh_terrain,
            dh_water,
            dh_shadow,
            dh_shadow_water,
            far: GpuWorld::default(),
            far_distance: 0.0,
            far_detail: None,
            setup,
            begin,
            shadowcomp,
            prepare,
            deferred,
            composite,
            final_computes,
            final_pass,
            setup_pending: true,
            shadow_programs,
            image_twins,
            image_storage: storage.images,
            image_specs,
            images: Vec::new(),
            storage_buffers: storage.buffers,
            errors,
            settings,
            used,
            custom,
            shadow_settings,
            shadow,
            resources: Resources::new(gpu, custom_textures),
            targets: None,
            world: GpuWorld::default(),
            pool: pool::WorldPool::default(),
            groups: GpuGroups::default(),
            props: GpuGroups::default(),
            atlas_layout: None,
            atlas_animator: Default::default(),
            quad: buffer(
                "full-screen quad",
                bytemuck::cast_slice(&quad),
                wgpu::BufferUsages::VERTEX,
            ),
            quad_index: buffer(
                "full-screen quad indices",
                bytemuck::cast_slice(&quad_indices(1)),
                wgpu::BufferUsages::INDEX,
            ),
            dh_merge: DhMerge::new(gpu),
            depth_copy: helper_pipeline(
                gpu,
                "depth copy",
                include_str!("../../shaders/depth_copy.wgsl"),
                targets::DEPTH_COPY_FORMAT,
                true,
            ),
            flip: helper_pipeline(
                gpu,
                "flip",
                include_str!("../../shaders/flip.wgsl"),
                targets::OUTPUT_FORMAT,
                false,
            ),
        })
    }

    /// Programs that failed to compile or build, custom uniforms that didn't parse, and
    /// passes that aren't supported.
    pub fn errors(&self) -> &[String] {
        &self.errors
    }

    /// Names of the built programs in frame order (for reports).
    pub fn program_names(&self) -> Vec<&str> {
        self.programs().map(|p| p.name.as_str()).collect()
    }

    fn programs(&self) -> impl Iterator<Item = &Program> {
        self.setup
            .iter()
            .chain(self.begin.iter())
            .chain(self.shadow_solid.iter())
            .chain(self.shadow_cutout.iter())
            .chain(self.shadow_entities.iter())
            .chain(self.shadow_block.iter())
            .chain(self.dh_shadow.iter())
            .chain(self.shadow_water.iter())
            .chain(self.dh_shadow_water.iter())
            .chain(self.shadowcomp.iter())
            .chain(self.prepare.iter())
            .chain(self.sky_basic.iter())
            .chain(self.stars.iter())
            .chain(self.sun.iter())
            .chain(self.moon.iter())
            .chain(self.dh_terrain.iter())
            .chain(self.terrain_solid.iter())
            .chain(self.terrain_cutout.iter())
            .chain(self.entities.iter())
            .chain(self.block.iter())
            .chain(self.deferred.iter())
            .chain(self.dh_water.iter())
            .chain(self.water.iter())
            .chain(self.entities_translucent.iter())
            .chain(self.block_translucent.iter())
            .chain(self.beaconbeam.iter())
            .chain(self.clouds.iter())
            .chain(self.weather.iter())
            .chain(self.composite.iter())
            .chain(self.final_computes.iter())
            .chain(self.final_pass.iter())
    }

    /// Textures and shared samplers each built program binds, in frame order (for
    /// reports and tests).
    pub fn program_bindings(&self) -> Vec<ProgramBindings> {
        self.programs()
            .map(|p| ProgramBindings {
                name: p.name.clone(),
                textures: p.slots.len(),
                samplers: p.samplers.len(),
            })
            .collect()
    }

    /// The atlas size to put in [`FrameInputs::atlas_size`].
    pub fn atlas_size(&self) -> (u32, u32) {
        self.resources.atlas_size
    }

    /// The pack's `shadowDistance` for [`FrameInputs::shadow_distance`].
    pub fn shadow_distance(&self) -> f32 {
        self.shadow_settings.distance
    }

    /// The pack's `shadowIntervalSize` for [`FrameInputs::shadow_interval`].
    pub fn shadow_interval(&self) -> f32 {
        self.shadow_settings.interval
    }

    /// The shadow map's settings (resolution, distance, interval, shadowcolor formats).
    pub fn shadow_settings(&self) -> &ShadowSettings {
        &self.shadow_settings
    }

    /// Whether the pack's shadow pass runs (it has shadow programs that built).
    pub fn has_shadow_pass(&self) -> bool {
        self.shadow_programs
    }

    /// The last frame's image (top-down `Rgba8Unorm`), once a frame has been rendered.
    pub fn output(&self) -> Option<&wgpu::Texture> {
        self.targets.as_ref().map(|t| &t.output.0)
    }

    /// A view of [`Self::output`].
    pub fn output_view(&self) -> Option<&wgpu::TextureView> {
        self.targets.as_ref().map(|t| &t.output.1)
    }

    /// Reads the custom textures given as resource locations again from another world's
    /// asset stack (a pack kept across world loads). Ones that didn't load when the pack was
    /// built need a new build ([`Self::with_assets`]).
    pub fn reload_resource_textures(
        &mut self,
        gpu: &GpuContext,
        assets: &aktis_assets::AssetStack,
    ) {
        self.resources.custom.reload_resources(gpu, assets);
    }

    /// Takes the sun and moon textures and the cloud map ([`crate::sky::CelestialTextures::load`]
    /// reads them from the client jar and resource packs). Without them the sun, moon and
    /// clouds aren't drawn.
    pub fn set_celestial(&mut self, gpu: &GpuContext, textures: &crate::sky::CelestialTextures) {
        self.resources.set_celestial(gpu, textures);
        self.cloud_key = None;
    }

    /// Frees the world's vertex and index buffers (the compiled programs, targets and atlas
    /// stay), e.g. while another engine is in use. Draws nothing until the next
    /// [`Self::upload_world`].
    pub fn clear_world(&mut self) {
        self.world = GpuWorld::default();
        self.pool = pool::WorldPool::default();
        self.groups = GpuGroups::default();
        self.props = GpuGroups::default();
        self.clear_far();
    }

    /// The uploaded atlas's layout (no texels), once a world was uploaded: builds the prop
    /// layer's vertices ([`crate::geometry::SectionBuilder`]).
    pub fn atlas_layout(&self) -> Option<&Atlas> {
        self.atlas_layout.as_ref()
    }

    /// Replaces the prop layer (M17 task 4) with `sections`, positions relative to `origin`
    /// (the world's mesh origin); no sections draw no props.
    pub fn set_props(
        &mut self,
        gpu: &GpuContext,
        origin: glam::IVec3,
        sections: &[crate::geometry::PackSection],
    ) {
        // Props are entities: only their groups draw (M19 task 5).
        let mut groups: BTreeMap<(DrawGroup, i32), Vec<PackVertex>> = BTreeMap::new();
        for s in sections {
            for (key, vertices) in &s.groups {
                groups.entry(*key).or_default().extend_from_slice(vertices);
            }
        }
        self.props = GpuGroups::upload(gpu, origin, &groups);
    }

    /// The pack's `entity.properties` (M19 task 5): builds the prop layer's vertices.
    pub fn entity_ids(&self) -> &crate::block_ids::EntityIdMap {
        &self.entity_ids
    }

    /// Whether the pack's Distant Horizons programs built (it was compiled with
    /// `DISTANT_HORIZONS` and has `dh_terrain` or `dh_water`), so far terrain can be drawn.
    pub fn has_dh_programs(&self) -> bool {
        self.dh_terrain.is_some() || self.dh_water.is_some()
    }

    /// Uploads far terrain for the `dh_*` programs (M8 task 8), positions relative to
    /// `origin` (the world's mesh origin), out to `far_distance` blocks (`dhRenderDistance`).
    /// `detail` is the detail area, lowest and highest block (both inclusive): `dh_shadow`
    /// leaves its columns to the detail terrain (M19 task 4). Replaces any previous far
    /// terrain.
    pub fn upload_far(
        &mut self,
        gpu: &GpuContext,
        origin: glam::IVec3,
        mesh: &crate::geometry::FarPackMesh,
        far_distance: f32,
        detail: (glam::IVec3, glam::IVec3),
    ) {
        use wgpu::util::DeviceExt;
        let batch = (MAX_BATCH_BYTES.min(gpu.device.limits().max_buffer_size)
            / (4 * PackVertex::SIZE))
            .max(1) as usize;
        let mut far = GpuWorld {
            origin,
            ..GpuWorld::default()
        };
        let mut largest = 0;
        for (pass, list) in [(0, &mesh.solid), (2, &mesh.water)] {
            for part in list.chunks(batch * 4) {
                let quads = (part.len() / 4) as u32;
                if quads == 0 {
                    continue;
                }
                let buffer = gpu
                    .device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("shader-pack far vertices"),
                        contents: bytemuck::cast_slice(&part[..quads as usize * 4]),
                        usage: wgpu::BufferUsages::VERTEX,
                    });
                far.push_whole(pass, buffer, quads);
                largest = largest.max(quads);
            }
        }
        far.set_index(gpu, largest);
        self.far = far;
        self.far_distance = far_distance;
        self.far_detail = Some((detail.0, detail.1 + glam::IVec3::ONE));
    }

    /// Drops the far terrain.
    pub fn clear_far(&mut self) {
        self.far = GpuWorld::default();
        self.far_distance = 0.0;
        self.far_detail = None;
    }

    /// `dhRenderDistance` for the frame: the uploaded far terrain's radius in blocks, 0
    /// without far terrain.
    pub fn far_distance(&self) -> f32 {
        self.far_distance
    }

    /// Bytes of the far terrain's vertex and index buffers on the GPU.
    pub fn far_gpu_bytes(&self) -> u64 {
        self.far.gpu_bytes()
    }

    /// Bytes of the world's vertex and index buffers on the GPU (not the atlas).
    pub fn world_gpu_bytes(&self) -> u64 {
        self.world.gpu_bytes() + self.groups.gpu_bytes()
    }

    /// Uploads the world's pack vertices and its atlas (all at once; the app streams them
    /// with [`Self::begin_world`]).
    pub fn upload_world(&mut self, gpu: &GpuContext, mesh: &PackMesh, atlas: &Atlas) {
        let mut upload = Self::begin_world(gpu, mesh.origin);
        for s in &mesh.sections {
            upload.push(gpu, s);
        }
        self.finish_world(gpu, upload, atlas);
    }

    /// Starts a streamed world upload with positions relative to `origin`: push sections
    /// with [`WorldUpload::push`] in mesh order, then [`Self::finish_world`]. The world drawn
    /// so far stays until then.
    pub fn begin_world(gpu: &GpuContext, origin: glam::IVec3) -> WorldUpload {
        let max = MAX_BATCH_BYTES.min(gpu.device.limits().max_buffer_size);
        WorldUpload::new(origin, (max / (PackVertex::SIZE * 4)).max(1))
    }

    /// Brings animated textures in the atlas to their frame at `time` seconds (M20 task 2):
    /// only tiles whose frame changed are written. Shader-pack custom textures other than
    /// the block atlas keep their first frame.
    pub fn animate_textures(&mut self, gpu: &GpuContext, time: f64) {
        use aktis_assets::TextureMap;
        let Some(atlas) = &self.atlas_layout else {
            return;
        };
        let maps = atlas.has_maps();
        let changed = self
            .atlas_animator
            .advance(time, |m| m == TextureMap::Albedo || maps);
        let anims = self.atlas_animator.animations();
        for (i, state) in changed {
            let (layer, map) = anims.target(i);
            let texture = match map {
                TextureMap::Albedo => &self.resources.atlas.texture,
                TextureMap::Normal => &self.resources.atlas_normal.texture,
                TextureMap::Specular => &self.resources.atlas_specular.texture,
            };
            atlas.write_tile(gpu, texture, layer, |level| anims.texels(i, state, level));
        }
    }

    /// Brings the cloud quads up to the scene (M19 task 5b): rebuilt when the camera enters
    /// another cloud column or the layer or map changes; dropped when the clouds are off,
    /// there is no cloud map or no `gbuffers_clouds`.
    fn update_clouds(&mut self, gpu: &GpuContext, scene: &aktis_scene::Scene) {
        use wgpu::util::DeviceExt;
        let map = self.resources.cloud_map.clone();
        let (Some(_), Some(map), true) = (&self.clouds, map, scene.clouds.enabled) else {
            self.cloud_mesh = GpuWorld::default();
            self.cloud_key = None;
            return;
        };
        let c = &scene.clouds;
        let eye = scene.camera.position.as_dvec3();
        let cell = f64::from(c.cell_size());
        let key = CloudKey {
            column: (
                ((eye.x - f64::from(c.offset_x)) / cell).floor() as i64,
                ((eye.z - f64::from(c.offset_z)) / cell).floor() as i64,
            ),
            clouds: c.clone(),
            map: map.size,
        };
        if self.cloud_key.as_ref() == Some(&key) {
            return;
        }
        let origin = eye.floor().as_ivec3();
        let vertices = crate::clouds::cloud_mesh(c, &map, self.cloud_mode, eye, origin);
        let mut mesh = GpuWorld {
            origin,
            ..GpuWorld::default()
        };
        let quads = vertices.len() / 4;
        if quads > 0 {
            let buffer = |label, contents: &[u8], usage| {
                gpu.device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some(label),
                        contents,
                        usage,
                    })
            };
            mesh.push_whole(
                0,
                buffer(
                    "cloud vertices",
                    bytemuck::cast_slice(&vertices),
                    wgpu::BufferUsages::VERTEX,
                ),
                quads as u32,
            );
            mesh.index = Some(buffer(
                "cloud indices",
                bytemuck::cast_slice(&quad_indices(quads as u32)),
                wgpu::BufferUsages::INDEX,
            ));
        }
        log::debug!("clouds: {quads} quads");
        self.cloud_mesh = mesh;
        self.cloud_key = Some(key);
    }

    /// The block columns round the camera for this frame's rain and snow (M19 task 5c,
    /// [`crate::weather::grid_columns`]); `None`: every column open, snowing when the
    /// camera's biome is cold.
    pub fn set_weather_columns(&mut self, columns: Option<Vec<crate::weather::WeatherColumn>>) {
        self.weather_columns = columns;
    }

    /// Builds this frame's rain and snow streaks (M19 task 5c): none without rain or
    /// `gbuffers_weather`.
    fn update_weather(&mut self, gpu: &GpuContext, input: &FrameInputs<'_>) {
        use wgpu::util::DeviceExt;
        let rain = input.scene.weather.rain();
        self.weather_mesh = GpuWorld::default();
        if self.weather.is_none() || rain <= 0.0 {
            return;
        }
        let eye = input.scene.camera.position.as_dvec3();
        let origin = eye.floor().as_ivec3();
        let open;
        let columns = match &self.weather_columns {
            Some(c) => c.as_slice(),
            None => {
                let snow = input
                    .biome
                    .as_ref()
                    .is_some_and(|b| b.temperature < crate::weather::SNOW_BELOW);
                open = crate::weather::open_columns(origin, snow, input.eye_light);
                open.as_slice()
            }
        };
        let mesh =
            crate::weather::weather_mesh(columns, eye, origin, rain, input.frame_time_counter);
        let buffer = |label, contents: &[u8], usage| {
            gpu.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(label),
                    contents,
                    usage,
                })
        };
        let mut gpu_mesh = GpuWorld {
            origin,
            ..GpuWorld::default()
        };
        let mut most = 0;
        for (pass, vertices) in [(0, &mesh.rain), (1, &mesh.snow)] {
            let quads = (vertices.len() / 4) as u32;
            if quads > 0 {
                let v = buffer(
                    "weather vertices",
                    bytemuck::cast_slice(vertices),
                    wgpu::BufferUsages::VERTEX,
                );
                gpu_mesh.push_whole(pass, v, quads);
                most = most.max(quads);
            }
        }
        if most > 0 {
            gpu_mesh.index = Some(buffer(
                "weather indices",
                bytemuck::cast_slice(&quad_indices(most)),
                wgpu::BufferUsages::INDEX,
            ));
        }
        self.weather_mesh = gpu_mesh;
    }

    /// Renders one frame.
    pub fn render(&mut self, gpu: &GpuContext, input: &FrameInputs<'_>) -> Result<(), RenderError> {
        self.update_clouds(gpu, input.scene);
        self.update_weather(gpu, input);
        let size = (input.resolution.0.max(1), input.resolution.1.max(1));
        if self.targets.as_ref().is_none_or(|t| t.size != size) {
            self.targets = Some(Targets::new(
                gpu,
                size,
                &self.used,
                &self.storage_buffers,
                &self.settings,
                self.dh_terrain.is_some() || self.dh_water.is_some(),
            ));
            // Screen-relative images follow the size; fixed ones are made once.
            let first = self.images.is_empty();
            for (i, spec) in self.image_specs.iter().enumerate() {
                let relative = matches!(spec.size, images::ImageSize::Relative(_));
                if first || relative {
                    let image =
                        GpuImage::new(gpu, spec, size, self.image_storage[i], self.image_twins[i]);
                    if first {
                        self.images.push(image);
                    } else {
                        self.images[i] = image;
                    }
                }
            }
            self.setup_pending = true;
        }
        // Images with `clear = true` start every frame at zero; without `CLEAR_TEXTURE`
        // they are made again (new textures are zeroed).
        let clear_texture = gpu
            .device
            .features()
            .contains(wgpu::Features::CLEAR_TEXTURE);
        if !clear_texture {
            for (i, spec) in self.image_specs.iter().enumerate() {
                if spec.clear {
                    self.images[i] =
                        GpuImage::new(gpu, spec, size, self.image_storage[i], self.image_twins[i]);
                }
            }
        }
        let run_setup = std::mem::take(&mut self.setup_pending);
        let mut base = frame(input);
        // The detail area's columns, camera-relative, for `dh_shadow`'s hole (M19 task 4).
        let (hole_min, hole_max) = match self.far_detail {
            Some((lo, hi)) => {
                let pos = input.scene.camera.position.as_dvec3();
                let rel = |v: glam::IVec3| (v.as_dvec3() - pos).as_vec3();
                (rel(lo).extend(1.0), rel(hi).extend(0.0))
            }
            None => (glam::Vec4::ZERO, glam::Vec4::ZERO),
        };
        base.set(crate::compile::HOLE_MIN, Value::Vec4(hole_min));
        base.set(crate::compile::HOLE_MAX, Value::Vec4(hole_max));
        for e in self.custom.evaluate(&mut base) {
            log::debug!("{e}");
        }
        let targets = self.targets.as_ref().expect("targets");
        let res = &self.resources;
        let mut flipped = [false; BUFFERS];
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        if clear_texture {
            for (spec, image) in self.image_specs.iter().zip(&self.images) {
                if spec.clear {
                    encoder.clear_texture(&image.texture, &Default::default());
                }
            }
        }
        let ctx = PassContext {
            gpu,
            targets,
            shadow: self.shadow.as_ref(),
            shadow_flipped: std::cell::Cell::new([false; SHADOW_COLORS]),
            weather_snow: std::cell::Cell::new(false),
            images: &self.images,
            res,
            base: &base,
            quad: &self.quad,
            quad_index: &self.quad_index,
            world: &self.world,
            groups: &self.groups,
            props: &self.props,
            far: &self.far,
        };
        // Setup (compute only, dispatched over 1 × 1), then begin.
        if run_setup {
            for p in &self.setup {
                ctx.dispatch(&mut encoder, p, &flipped, (1, 1));
            }
        }
        for p in &self.begin {
            ctx.run(&mut encoder, p, &mut flipped, &targets.output.1);
        }

        // 0. Shadow pass: solid and cutout terrain, depth → shadowtex1, translucent terrain,
        //    depth → shadowtex0 (as Iris; both sides of every face, no culling); then
        //    shadowcomp at the shadow map's size.
        if let Some(shadow) = &self.shadow {
            self.shadow_pass(gpu, &mut encoder, shadow, &base);
            for p in &self.shadowcomp {
                ctx.run_shadowcomp(&mut encoder, p, &flipped);
            }
        }

        // 1. Clears (both sides of every buffer that clears) and the depth buffer.
        let fog = match base.get("fogColor") {
            Some(Value::Vec3(c)) => [f64::from(c.x), f64::from(c.y), f64::from(c.z), 1.0],
            _ => [0.0, 0.0, 0.0, 1.0],
        };
        for (i, b) in targets.buffers.iter().enumerate() {
            let Some(b) = b else { continue };
            if !self.settings[i].clear {
                continue;
            }
            let mut c = self.settings[i].clear_color.unwrap_or(match i {
                0 => fog,
                1 => [1.0; 4],
                _ => [0.0; 4],
            });
            if !has_alpha(&self.settings[i].format) {
                c[3] = 1.0;
            }
            for view in &b.views {
                clear_pass(&mut encoder, view, c);
            }
        }
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("clear depth"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &targets.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        // 2. prepare
        for p in &self.prepare {
            ctx.run(&mut encoder, p, &mut flipped, &targets.output.1);
        }
        // 3. sky: disc, stars, sun, moon (camera-relative, no depth writes)
        let far = base.float("far").unwrap_or(128.0);
        let sky_color = match base.get("skyColor") {
            Some(Value::Vec3(c)) => *c,
            _ => glam::Vec3::ONE,
        };
        let sky = crate::sky::sky_mesh(
            far * 4.0,
            input.scene.sun.direction(),
            sky_color,
            crate::sky::star_brightness(base.float("sunAngle").unwrap_or(0.25)),
            input.scene.weather.rain(),
            crate::sky::moon_uv(input.scene.moon_phase()),
        );
        let parts: [(&Option<Program>, &[PackVertex], bool); 4] = [
            (&self.sky_basic, &sky.disc, true),
            (&self.stars, &sky.stars, true),
            (&self.sun, &sky.sun, res.sun.is_some()),
            (&self.moon, &sky.moon, res.moon.is_some()),
        ];
        for (program, vertices, draw) in parts {
            if let (Some(p), true, false) = (program, draw, vertices.is_empty()) {
                ctx.sky_pass(&mut encoder, p, vertices, &flipped);
            }
        }
        // 3b. far terrain (Distant Horizons, M8 task 8): its own depth buffer, copied to
        //     dhDepthTex1 (and dhDepthTex0 until the far water is drawn)
        if let Some(dh) = &targets.dh {
            clear_depth(&mut encoder, &dh.depth);
            if let Some(p) = &self.dh_terrain {
                ctx.far_pass(&mut encoder, p, 0, &flipped);
            }
            for i in [1, 0] {
                helper_draw(
                    &mut encoder,
                    gpu,
                    &self.depth_copy,
                    &dh.depth,
                    &dh.copies[i].1,
                );
            }
        }
        // 4. opaque terrain
        if let Some(p) = &self.terrain_solid {
            ctx.world_pass(&mut encoder, p, 0, &flipped);
        }
        if let Some(p) = &self.terrain_cutout {
            ctx.world_pass(&mut encoder, p, 1, &flipped);
        }
        // 4b. entities and props, then block entities (M19 task 5)
        for (program, group) in [
            (&self.entities, DrawGroup::Entities),
            (&self.block, DrawGroup::BlockEntities),
        ] {
            if let Some(p) = program {
                ctx.group_pass(&mut encoder, p, group, &flipped, false);
            }
        }
        // 5. depth before translucents: depthtex0 (so far) and depthtex1
        copy_depth(&mut encoder, gpu, &self.depth_copy, targets, &[0, 1]);
        // 6. deferred
        for p in &self.deferred {
            ctx.run(&mut encoder, p, &mut flipped, &targets.output.1);
        }
        // 7. far water (dh_water) → dhDepthTex0, then translucent terrain. The far water is
        //    tested against the detail area's opaque depth too (merged into the far depth in
        //    the far projection), so it never covers nearer detail terrain.
        if let (Some(dh), Some(p)) = (&targets.dh, &self.dh_water) {
            let near = base.float("near").unwrap_or(0.05);
            let far_plane = base.float("far").unwrap_or(128.0) * 4.0;
            let planes = [
                near,
                far_plane,
                base.float("dhNearPlane")
                    .unwrap_or(crate::uniforms::DH_NEAR),
                base.float("dhFarPlane").unwrap_or(1.0e4),
            ];
            self.dh_merge
                .draw(&mut encoder, gpu, &targets.depth, &dh.depth, planes);
            ctx.far_pass(&mut encoder, p, 2, &flipped);
            helper_draw(
                &mut encoder,
                gpu,
                &self.depth_copy,
                &dh.depth,
                &dh.copies[0].1,
            );
        }
        if let Some(p) = &self.water {
            ctx.world_pass(&mut encoder, p, 2, &flipped);
        }
        // 7b. blended entities and block entities, beacon beams (M19 task 5)
        for (program, group) in [
            (&self.entities_translucent, DrawGroup::EntitiesTranslucent),
            (&self.block_translucent, DrawGroup::BlockEntitiesTranslucent),
            (&self.beaconbeam, DrawGroup::Beams),
        ] {
            if let Some(p) = program {
                ctx.group_pass(&mut encoder, p, group, &flipped, false);
            }
        }
        // 7c. clouds (M19 task 5b)
        if let Some(p) = &self.clouds {
            let kind = DrawKind::Terrain {
                mesh_origin: self.cloud_mesh.origin,
            };
            let depth = &targets.depth;
            ctx.draw_world(&mut encoder, p, &self.cloud_mesh, 0, &flipped, depth, kind);
        }
        // 7d. rain, then snow (M19 task 5c)
        if let Some(p) = &self.weather {
            let kind = DrawKind::Terrain {
                mesh_origin: self.weather_mesh.origin,
            };
            for (pass, snow, tex) in [(0, false, &res.rain), (1, true, &res.snow)] {
                if tex.is_some() {
                    ctx.weather_snow.set(snow);
                    let (mesh, depth) = (&self.weather_mesh, &targets.depth);
                    ctx.draw_world(&mut encoder, p, mesh, pass, &flipped, depth, kind);
                }
            }
        }
        // 8. full depth: depthtex0 and depthtex2 (no hand)
        copy_depth(&mut encoder, gpu, &self.depth_copy, targets, &[0, 2]);
        // 9. composite
        for p in &self.composite {
            ctx.run(&mut encoder, p, &mut flipped, &targets.output.1);
        }
        // 10. final's compute programs, final → flip into the output
        for p in &self.final_computes {
            ctx.run(&mut encoder, p, &mut flipped, &targets.output.1);
        }
        let source = match &self.final_pass {
            Some(p) => {
                ctx.full_screen(&mut encoder, p, &mut flipped, &targets.final_target.1);
                &targets.final_target.1
            }
            None => {
                let b = targets.buffers[0].as_ref().expect("colortex0");
                &b.views[usize::from(flipped[0])]
            }
        };
        flip_into(&mut encoder, gpu, &self.flip, source, &targets.output.1);
        // 11. history: flipped buffers that aren't cleared copy alt → main
        for (i, b) in targets.buffers.iter().enumerate() {
            let Some(b) = b else { continue };
            if flipped[i] && !self.settings[i].clear {
                encoder.copy_texture_to_texture(
                    b.textures[1].as_image_copy(),
                    b.textures[0].as_image_copy(),
                    wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                );
            }
        }
        // Shadowcolor history: the shadow pass draws into the main side.
        if let Some(shadow) = &self.shadow {
            let sf = ctx.shadow_flipped.get();
            for (i, c) in shadow.colors.iter().enumerate() {
                if let Some(c) = c
                    && sf[i]
                    && !self.shadow_settings.colors[i].clear
                {
                    encoder.copy_texture_to_texture(
                        c.textures[1].as_image_copy(),
                        c.textures[0].as_image_copy(),
                        c.textures[0].size(),
                    );
                }
            }
        }
        gpu.queue.submit([encoder.finish()]);
        Ok(())
    }

    /// The shadow pass (frame step 0).
    fn shadow_pass(
        &self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        shadow: &ShadowTargets,
        base: &Uniforms,
    ) {
        for (i, c) in shadow.colors.iter().enumerate() {
            let (Some(c), settings) = (c, &self.shadow_settings.colors[i]) else {
                continue;
            };
            if settings.clear {
                let mut color = settings.clear_color.unwrap_or([1.0; 4]);
                if !has_alpha(&settings.format) {
                    color[3] = 1.0;
                }
                clear_pass(encoder, &c.views[0], color);
            }
        }
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("clear shadow depth"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &shadow.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let targets = self.targets.as_ref().expect("targets");
        let ctx = PassContext {
            gpu,
            targets,
            shadow: Some(shadow),
            shadow_flipped: std::cell::Cell::new([false; SHADOW_COLORS]),
            weather_snow: std::cell::Cell::new(false),
            images: &self.images,
            res: &self.resources,
            base,
            quad: &self.quad,
            quad_index: &self.quad_index,
            world: &self.world,
            groups: &self.groups,
            props: &self.props,
            far: &self.far,
        };
        if let Some(p) = &self.shadow_solid {
            ctx.shadow_world_pass(encoder, p, 0);
        }
        if let Some(p) = &self.shadow_cutout {
            ctx.shadow_world_pass(encoder, p, 1);
        }
        // Opaque and cutout entities and block entities (M19 task 5); blended ones and
        // beacon beams cast no shadow.
        for (program, group) in [
            (&self.shadow_entities, DrawGroup::Entities),
            (&self.shadow_block, DrawGroup::BlockEntities),
        ] {
            if let Some(p) = program {
                ctx.group_pass(encoder, p, group, &[false; BUFFERS], true);
            }
        }
        // Far land and water with `dh_shadow` (M19 task 4), after the detail terrain of
        // the same kind, so shadowtex1 holds the far land and shadowtex0 the far water too.
        if let Some(p) = &self.dh_shadow {
            ctx.shadow_draw(encoder, p, &self.far, 0);
        }
        helper_draw(
            encoder,
            gpu,
            &self.depth_copy,
            &shadow.depth,
            &shadow.copies[1].1,
        );
        if let Some(p) = &self.shadow_water {
            ctx.shadow_world_pass(encoder, p, 2);
        }
        if let Some(p) = &self.dh_shadow_water {
            ctx.shadow_draw(encoder, p, &self.far, 2);
        }
        helper_draw(
            encoder,
            gpu,
            &self.depth_copy,
            &shadow.depth,
            &shadow.copies[0].1,
        );
    }
}

/// `GREATER 0.1` → 0.1; `off` → none.
fn parse_alpha_test(v: &str) -> Option<f32> {
    let mut words = v.split_whitespace();
    match (words.next(), words.next()) {
        (Some(f), Some(r))
            if f.eq_ignore_ascii_case("GREATER") || f.eq_ignore_ascii_case("GEQUAL") =>
        {
            r.parse().ok()
        }
        _ => None,
    }
}

/// A `blend.<program>` value → blend state (`off`, or four GL factor names).
fn parse_blend(v: &str) -> Result<Option<wgpu::BlendState>, String> {
    let words: Vec<&str> = v.split_whitespace().collect();
    if words.first().is_some_and(|w| w.eq_ignore_ascii_case("off")) {
        return Ok(None);
    }
    let factor = |w: &str| -> Result<wgpu::BlendFactor, String> {
        use wgpu::BlendFactor as F;
        Ok(match w {
            "ZERO" => F::Zero,
            "ONE" => F::One,
            "SRC_COLOR" => F::Src,
            "ONE_MINUS_SRC_COLOR" => F::OneMinusSrc,
            "DST_COLOR" => F::Dst,
            "ONE_MINUS_DST_COLOR" => F::OneMinusDst,
            "SRC_ALPHA" => F::SrcAlpha,
            "ONE_MINUS_SRC_ALPHA" => F::OneMinusSrcAlpha,
            "DST_ALPHA" => F::DstAlpha,
            "ONE_MINUS_DST_ALPHA" => F::OneMinusDstAlpha,
            "SRC_ALPHA_SATURATE" => F::SrcAlphaSaturated,
            other => return Err(format!("unknown blend factor {other}")),
        })
    };
    let [s, d, sa, da] = words.as_slice() else {
        return Err(format!("blend needs 4 factors: {v}"));
    };
    let comp = |src, dst| wgpu::BlendComponent {
        src_factor: src,
        dst_factor: dst,
        operation: wgpu::BlendOperation::Add,
    };
    Ok(Some(wgpu::BlendState {
        color: comp(factor(s)?, factor(d)?),
        alpha: comp(factor(sa)?, factor(da)?),
    }))
}

/// `blend.<program>.<buffer>` lines: buffer index (shadowcolor index in the shadow pass)
/// → blend state. Unknown buffer names are logged and skipped.
fn buffer_blends(
    props: &crate::properties::ShaderProperties,
    program: &str,
    phase: Phase,
) -> Result<std::collections::BTreeMap<usize, Option<wgpu::BlendState>>, String> {
    let mut out = std::collections::BTreeMap::new();
    for (buffer, value) in props.with_prefix(&format!("blend.{program}.")) {
        let index = if phase == Phase::Shadow {
            shadow_color_index(buffer)
        } else {
            buffer_index(buffer)
        };
        match index {
            Some(i) => {
                out.insert(i, parse_blend(value)?);
            }
            None => log::warn!("blend.{program}.{buffer}: unknown buffer"),
        }
    }
    Ok(out)
}

/// Iris's default blending for translucent geometry.
const TRANSLUCENT_BLEND: wgpu::BlendState = wgpu::BlendState {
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

/// The game's blending for stars, sun and moon.
const ADDITIVE_BLEND: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::SrcAlpha,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::Zero,
        operation: wgpu::BlendOperation::Add,
    },
};

fn phase_of(role: &str) -> Phase {
    match role {
        "solid"
        | "cutout"
        | "water"
        | "dh_terrain"
        | "dh_water"
        | "entities"
        | "entities_translucent"
        | "block"
        | "block_translucent"
        | "beaconbeam"
        | "clouds"
        | "weather" => Phase::Gbuffers,
        "shadow_solid" | "shadow_cutout" | "shadow_water" | "dh_shadow" | "dh_shadow_water"
        | "shadow_entities" | "shadow_block" => Phase::Shadow,
        "sky" | "stars" | "sun" | "moon" => Phase::Sky,
        "shadowcomp" => Phase::ShadowComp,
        _ => Phase::FullScreen,
    }
}

/// Whether a phase's colour outputs are the shadowcolor buffers.
fn writes_shadow(phase: Phase) -> bool {
    matches!(phase, Phase::Shadow | Phase::ShadowComp)
}

/// The texture an image name binds: `colorimgN`, `shadowcolorimgN` or a custom image.
fn image_source(name: &str, specs: &[ImageSpec]) -> Option<ImageSource> {
    if let Some(i) = specs.iter().position(|s| s.name == name) {
        return Some(ImageSource::Custom(i));
    }
    if let Some(n) = name.strip_prefix("colorimg")
        && let Ok(i) = n.parse::<usize>()
        && i < BUFFERS
    {
        return Some(ImageSource::Buffer(i));
    }
    if let Some(n) = name.strip_prefix("shadowcolorimg")
        && let Ok(i) = n.parse::<usize>()
        && i < SHADOW_COLORS
    {
        return Some(ImageSource::ShadowColor(i));
    }
    None
}

/// A sampler's source, with custom images' sampler names first (custom textures are
/// matched per program in `build_program`).
fn sampled_source(name: &str, phase: Phase, watershadow: bool, specs: &[ImageSpec]) -> Source {
    match specs
        .iter()
        .position(|s| s.sampler.as_deref() == Some(name))
    {
        Some(i) => Source::Image(i),
        None => source_for(name, phase, watershadow),
    }
}

/// Which buffers, shadowcolors and custom images were created as storage images.
#[derive(Debug)]
struct Storage {
    buffers: [bool; BUFFERS],
    shadow_colors: [bool; SHADOW_COLORS],
    images: Vec<bool>,
}

/// What [`build_program`] needs besides the program.
struct BuildInput<'a> {
    formats: &'a Formats,
    watershadow: bool,
    customs: &'a CustomTextures,
    images: &'a [ImageSpec],
    storage: &'a Storage,
}

/// The texture a pack sampler binds to. `watershadow`: some program declares a
/// `watershadow` sampler (then `shadow` means shadowtex1, as in OptiFine and Iris).
fn source_for(name: &str, phase: Phase, watershadow: bool) -> Source {
    // Sky and shadow programs follow the gbuffers rules (sky: its texture is the sun or
    // moon; shadow: no colour or depth buffers to read).
    let gbuffers = !matches!(phase, Phase::FullScreen | Phase::ShadowComp);
    if phase == Phase::Shadow && (buffer_index(name).is_some() || name.starts_with("depthtex")) {
        return Source::Black;
    }
    match name {
        "gtexture" | "tex" | "texture" if phase == Phase::Sky => Source::SkyTexture,
        "gtexture" | "tex" | "texture" if gbuffers => Source::Atlas,
        "gtexture" | "tex" | "texture" => Source::Buffer(0),
        "normals" if gbuffers => Source::AtlasNormal,
        "specular" if gbuffers => Source::AtlasSpecular,
        "lightmap" => Source::Lightmap,
        "noisetex" => Source::Noise,
        "depthtex0" => Source::Depth(0),
        "depthtex1" => Source::Depth(1),
        "depthtex2" => Source::Depth(2),
        "dhDepthTex0" | "dhDepthTex" => Source::DhDepth(0),
        "dhDepthTex1" => Source::DhDepth(1),
        "shadowtex0" | "watershadow" => Source::ShadowTex(0),
        "shadowtex1" => Source::ShadowTex(1),
        "shadow" => Source::ShadowTex(usize::from(watershadow)),
        other if shadow_color_index(other).is_some() => {
            Source::ShadowColor(shadow_color_index(other).unwrap_or_default())
        }
        other => match buffer_index(other) {
            // Iris lets gbuffers programs sample colortex4 and up only.
            Some(i) if gbuffers && i < 4 => Source::Black,
            Some(i) => Source::Buffer(i),
            None => {
                log::warn!("sampler {other} has no texture in Aktis yet; binding black");
                Source::Black
            }
        },
    }
}

/// (fragment output location, colour buffer) a program writes.
fn output_buffers(p: &CompiledProgram) -> Vec<(u32, usize)> {
    p.layout
        .fragment_outputs
        .iter()
        .filter_map(|&loc| {
            let buffer = match &p.draw_buffers {
                Some(list) => *list.get(loc as usize)? as usize,
                None => loc as usize,
            };
            Some((loc, buffer))
        })
        .collect()
}

fn build_program(
    gpu: &GpuContext,
    props: &crate::properties::ShaderProperties,
    role: &'static str,
    mut p: CompiledProgram,
    input: &BuildInput<'_>,
) -> Result<Program, String> {
    let BuildInput {
        formats,
        watershadow,
        customs,
        images,
        storage,
    } = *input;
    let device = &gpu.device;
    let phase = phase_of(role);
    let compute = p.stage(Stage::Compute).is_some();
    let replay = match p.replay.take() {
        Some(r) => Some(Box::new(
            build_program(gpu, props, role, *r, input)
                .map_err(|e| format!("{e} (vertex replay)"))?,
        )),
        None => None,
    };
    // Format and dimension of a custom image's or custom texture's texture.
    let texture_of = |s: Source| -> Option<(wgpu::TextureFormat, wgpu::TextureDimension)> {
        match s {
            Source::Image(i) => Some((images[i].format, images[i].size.extent((1, 1)).0)),
            Source::Custom(i) => customs.0[i]
                .tex
                .as_ref()
                .map(|t| (t.texture.format(), t.texture.dimension())),
            _ => None,
        }
    };
    let name = p.name.clone();
    let err = |m: String| format!("{name}: {m}");
    let features = device.features();
    let filterable = |s: Source| match s {
        Source::Buffer(i) => formats.buffers[i].1,
        // Inside the shadow pass shadowcolor is the (filterable) stand-in.
        Source::ShadowColor(i) if phase != Phase::Shadow => formats.shadow_colors[i].1,
        Source::Depth(_) | Source::DhDepth(_) | Source::ShadowTex(_) => {
            features.contains(wgpu::Features::FLOAT32_FILTERABLE)
        }
        Source::Image(_) | Source::Custom(_) => matches!(
            texture_of(s).map(|(f, _)| f.sample_type(None, Some(features))),
            Some(Some(wgpu::TextureSampleType::Float { filterable: true }))
        ),
        _ => true,
    };

    // A custom texture replaces the sampler's usual source in its stage; the block atlas
    // by resource location binds the atlas (M19 task 3).
    let source_of = |t: &TextureSlot| match customs.find(role, &t.name, &t.ty) {
        Some(i) if customs.0[i].tex.is_none() => Source::Atlas,
        Some(i) => Source::Custom(i),
        None => match sampled_source(&t.name, phase, watershadow, images) {
            // `gbuffers_clouds` samples the cloud texture (M19 task 5b).
            Source::Atlas if role == "clouds" => Source::SkyTexture,
            // `gbuffers_weather` samples the rain or snow texture (M19 task 5c).
            Source::Atlas if role == "weather" => Source::SkyTexture,
            s => s,
        },
    };
    for t in &p.layout.textures {
        if t.is_image() {
            continue;
        }
        // Custom images and textures may be 1D, 3D or integer (M19 tasks 2, 3); other
        // sources are 2D.
        let free = matches!(source_of(t), Source::Image(_) | Source::Custom(_));
        if !free && !t.ty.starts_with("sampler2D") {
            return Err(err(format!("{} {} isn't supported yet", t.ty, t.name)));
        }
    }
    let kind_of = |t: &TextureSlot| match source_of(t) {
        Source::Custom(i) => customs.0[i].kind,
        source => SamplerKind::of(source, filterable(source)),
    };
    p.share_samplers(kind_of).map_err(|e| e.to_string())?;

    // Storage images: the texture each binds, with the declared format made the texture's.
    let mut image_slots = Vec::new();
    let mut image_entries = Vec::new();
    let image_bindings: Vec<(String, u32)> = p
        .layout
        .textures
        .iter()
        .filter(|t| t.is_image())
        .map(|t| (t.name.clone(), t.texture_binding))
        .collect();
    for (image_name, binding) in image_bindings {
        let source = image_source(&image_name, images)
            .ok_or_else(|| err(format!("image {image_name} has no texture")))?;
        let (format, stored) = match source {
            ImageSource::Buffer(i) => (formats.buffers[i].0, storage.buffers[i]),
            ImageSource::ShadowColor(i) => (formats.shadow_colors[i].0, storage.shadow_colors[i]),
            ImageSource::Custom(i) => (images[i].format, storage.images[i]),
        };
        if !stored {
            return Err(err(format!(
                "image {image_name}: {format:?} can't be a storage image on this GPU"
            )));
        }
        let info = p
            .image(binding)
            .ok_or_else(|| err(format!("image {image_name} isn't a storage image")))?;
        let storage_format = images::storage_format(format).ok_or_else(|| {
            err(format!(
                "image {image_name}: {format:?} has no image format"
            ))
        })?;
        if naga::Scalar::from(info.format).kind != naga::Scalar::from(storage_format).kind {
            return Err(err(format!(
                "image {image_name} is declared {:?} but its texture is {format:?}",
                info.format
            )));
        }
        p.set_image_format(binding, storage_format)
            .map_err(|e| e.to_string())?;
        let mut visibility = wgpu::ShaderStages::empty();
        for (stage, access) in p.image_stages(binding) {
            visibility |= match stage {
                Stage::Vertex if access.contains(naga::StorageAccess::STORE) => {
                    return Err(err(format!(
                        "the vertex stage writes image {image_name}; only fragment and \
                         compute stages may"
                    )));
                }
                Stage::Vertex => wgpu::ShaderStages::VERTEX,
                Stage::Fragment => wgpu::ShaderStages::FRAGMENT,
                Stage::Compute => wgpu::ShaderStages::COMPUTE,
                _ => wgpu::ShaderStages::empty(),
            };
        }
        let access = if info.access.contains(naga::StorageAccess::ATOMIC) {
            wgpu::StorageTextureAccess::Atomic
        } else if info
            .access
            .contains(naga::StorageAccess::LOAD | naga::StorageAccess::STORE)
        {
            wgpu::StorageTextureAccess::ReadWrite
        } else if info.access.contains(naga::StorageAccess::STORE) {
            wgpu::StorageTextureAccess::WriteOnly
        } else {
            wgpu::StorageTextureAccess::ReadOnly
        };
        let view_dimension = match info.dim {
            naga::ImageDimension::D1 => wgpu::TextureViewDimension::D1,
            naga::ImageDimension::D2 => wgpu::TextureViewDimension::D2,
            naga::ImageDimension::D3 => wgpu::TextureViewDimension::D3,
            naga::ImageDimension::Cube => {
                return Err(err(format!("cube image {image_name} isn't supported")));
            }
        };
        let texture_dim = match source {
            ImageSource::Custom(i) => match images[i].size.extent((1, 1)).0 {
                wgpu::TextureDimension::D1 => wgpu::TextureViewDimension::D1,
                wgpu::TextureDimension::D2 => wgpu::TextureViewDimension::D2,
                wgpu::TextureDimension::D3 => wgpu::TextureViewDimension::D3,
            },
            _ => wgpu::TextureViewDimension::D2,
        };
        if view_dimension != texture_dim {
            return Err(err(format!(
                "image {image_name} is declared {view_dimension:?} but its texture is \
                 {texture_dim:?}"
            )));
        }
        image_entries.push(wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::StorageTexture {
                access,
                format,
                view_dimension,
            },
            count: None,
        });
        image_slots.push(ImageSlot { binding, source });
    }

    // Bind group layout: uniforms at 0, then each texture, then the shared samplers.
    let mut entries = Vec::new();
    let vis = if compute {
        wgpu::ShaderStages::COMPUTE
    } else {
        wgpu::ShaderStages::VERTEX_FRAGMENT
    };
    if p.layout.uniform_block_size > 0 {
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: vis,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        });
    }
    let mut slots = Vec::new();
    let mut samplers: Vec<(u32, SamplerKind)> = Vec::new();
    for t in p.layout.textures.iter().filter(|t| !t.is_image()) {
        let source = source_of(t);
        let (sample_type, view_dimension) = match source {
            Source::Image(_) | Source::Custom(_) => {
                let info = p
                    .sampled(t.texture_binding)
                    .ok_or_else(|| err(format!("{} isn't a sampled texture", t.name)))?;
                let (format, dimension) =
                    texture_of(source).ok_or_else(|| err(format!("{} has no texture", t.name)))?;
                let sample_type = match (info.kind, format.sample_type(None, Some(features))) {
                    (
                        Some(naga::ScalarKind::Float),
                        Some(f @ wgpu::TextureSampleType::Float { .. }),
                    )
                    | (Some(naga::ScalarKind::Uint), Some(f @ wgpu::TextureSampleType::Uint))
                    | (Some(naga::ScalarKind::Sint), Some(f @ wgpu::TextureSampleType::Sint)) => f,
                    _ => {
                        return Err(err(format!(
                            "{} {} doesn't fit its texture's format {format:?}",
                            t.ty, t.name
                        )));
                    }
                };
                let dim = match (info.dim, info.arrayed, dimension) {
                    (naga::ImageDimension::D1, false, wgpu::TextureDimension::D1) => {
                        wgpu::TextureViewDimension::D1
                    }
                    (naga::ImageDimension::D2, false, wgpu::TextureDimension::D2) => {
                        wgpu::TextureViewDimension::D2
                    }
                    (naga::ImageDimension::D3, false, wgpu::TextureDimension::D3) => {
                        wgpu::TextureViewDimension::D3
                    }
                    _ => {
                        return Err(err(format!(
                            "{} {} doesn't fit its texture's dimension {dimension:?}",
                            t.ty, t.name
                        )));
                    }
                };
                (sample_type, dim)
            }
            _ => (
                wgpu::TextureSampleType::Float {
                    filterable: filterable(source),
                },
                wgpu::TextureViewDimension::D2,
            ),
        };
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: t.texture_binding,
            visibility: vis,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension,
                multisampled: false,
            },
            count: None,
        });
        if let Some(b) = t.sampler_binding
            && !samplers.iter().any(|(s, _)| *s == b)
        {
            samplers.push((b, kind_of(t)));
        }
        slots.push(Slot {
            texture_binding: t.texture_binding,
            source,
        });
    }
    for (binding, kind) in &samplers {
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: *binding,
            visibility: vis,
            ty: wgpu::BindingType::Sampler(kind.binding_type()),
            count: None,
        });
    }
    entries.extend(image_entries);
    if let Some(binding) = p.vertex_buffer {
        // The replay's vertices and its draw range (M24 task 3).
        entries.push(wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        });
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: binding + 1,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: wgpu::BufferSize::new(REPLAY_RANGE_BYTES),
            },
            count: None,
        });
    }
    // Over the device's limits wgpu would raise an uncaptured error (a panic by default):
    // skip the program instead. Metal allows 16 samplers per stage.
    let limits = device.limits();
    let (textures, max_textures) = (
        slots.len() as u32,
        limits.max_sampled_textures_per_shader_stage,
    );
    let (sampler_count, max_samplers) =
        (samplers.len() as u32, limits.max_samplers_per_shader_stage);
    if textures > max_textures || sampler_count > max_samplers {
        return Err(err(format!(
            "uses {textures} textures and {sampler_count} samplers; this GPU allows \
             {max_textures} textures and {max_samplers} samplers per stage"
        )));
    }
    let (image_count, max_images) = (
        image_slots.len() as u32,
        limits.max_storage_textures_per_shader_stage,
    );
    if image_count > max_images {
        return Err(err(format!(
            "uses {image_count} images; this GPU allows {max_images} per stage"
        )));
    }

    // Textures sampled and written as an image in this program.
    let mut conflicts = Vec::new();
    for slot in &image_slots {
        let written = p
            .image(slot.binding)
            .is_some_and(|i| i.access.contains(naga::StorageAccess::STORE));
        let sampled = slots.iter().any(|s| {
            matches!(
                (s.source, slot.source),
                (Source::Buffer(a), ImageSource::Buffer(b)) if a == b
            ) || matches!(
                (s.source, slot.source),
                (Source::ShadowColor(a), ImageSource::ShadowColor(b)) if a == b && phase != Phase::Shadow
            ) || matches!(
                (s.source, slot.source),
                (Source::Image(a), ImageSource::Custom(b)) if a == b
            )
        });
        if written && sampled && !conflicts.contains(&slot.source) {
            conflicts.push(slot.source);
        }
    }

    // Layout creation is checked too: a read-write image of a format this device can't
    // read-write fails here.
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(&name),
        entries: &entries,
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(&name),
        bind_group_layouts: &[Some(&bind_group_layout)],
        immediate_size: 0,
    });
    let module = |stage: Stage| {
        let s = p.stage(stage).expect("stage compiled");
        device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(&s.path),
            source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(s.module.clone())),
        })
    };
    // The shadow-compare filter (ADR 0017), for stages that do shadow compares (wgpu
    // rejects a constant the module doesn't have).
    let filter_key = SHADOW_FILTER_CONSTANT.to_string();
    let filter = [(
        filter_key.as_str(),
        f64::from(u8::from(formats.compare_filter)),
    )];
    let constants = |stage: Stage| -> &[(&str, f64)] {
        if p.stage(stage).is_some_and(|s| s.has_shadow_filter()) {
            &filter
        } else {
            &[]
        }
    };
    let options = |stage: Stage| wgpu::PipelineCompilationOptions {
        constants: constants(stage),
        ..Default::default()
    };

    let mut outputs = Vec::new();
    let pipeline = if compute {
        let cs = module(Stage::Compute);
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(&name),
            layout: Some(&pipeline_layout),
            module: &cs,
            entry_point: Some("main"),
            compilation_options: options(Stage::Compute),
            cache: None,
        });
        Pipeline::Compute(pipeline, p.work_groups(), p.workgroup_size())
    } else {
        // Vertex inputs from the pack vertex buffer.
        let mut attributes = Vec::new();
        for v in &p.layout.vertex_inputs {
            let float = matches!(v.ty.as_str(), "float" | "vec2" | "vec3" | "vec4");
            if !float {
                return Err(err(format!(
                    "vertex input {} is {}; only float inputs are supported",
                    v.name, v.ty
                )));
            }
            let attribute = if role.starts_with("dh_") {
                PackVertex::dh_attribute(v.location)
            } else {
                PackVertex::attribute(v.location)
            };
            let a = attribute.ok_or_else(|| {
                err(format!(
                    "vertex input {} (location {}) has no data",
                    v.name, v.location
                ))
            })?;
            attributes.push(a);
        }

        // Colour targets per output location: colour buffers, or shadowcolor buffers for
        // shadow and shadowcomp programs.
        let shadow_outputs = writes_shadow(phase);
        let target_format = |b: usize| {
            if shadow_outputs {
                formats.shadow_colors[b]
            } else {
                formats.buffers[b]
            }
        };
        let count = if shadow_outputs {
            SHADOW_COLORS
        } else {
            BUFFERS
        };
        outputs = output_buffers(&p)
            .into_iter()
            .filter(|(_, b)| {
                let ok = *b < count;
                if !ok {
                    log::warn!("{name}: draw buffer {b} doesn't exist");
                }
                ok
            })
            .collect();
        // A program can't render into a buffer it also binds as an image.
        for slot in &image_slots {
            let clash = outputs.iter().any(|&(_, b)| match slot.source {
                ImageSource::Buffer(i) => !shadow_outputs && i == b,
                ImageSource::ShadowColor(i) => shadow_outputs && i == b,
                ImageSource::Custom(_) => false,
            });
            if clash && role != "final" {
                return Err(err(format!(
                    "renders into a buffer it also binds as an image ({:?})",
                    slot.source
                )));
            }
        }
        let max_loc = outputs
            .iter()
            .map(|(l, _)| *l as usize + 1)
            .max()
            .unwrap_or(0);
        if max_loc > device.limits().max_color_attachments as usize {
            return Err(err(format!(
                "{max_loc} colour outputs; the device allows {}",
                device.limits().max_color_attachments
            )));
        }
        let blend = match props.get(&format!("blend.{name}")) {
            Some(v) => parse_blend(v).map_err(err)?,
            // Translucent geometry blends as in the game, in the shadow pass too.
            None if matches!(
                role,
                "water"
                    | "shadow_water"
                    | "dh_water"
                    | "dh_shadow_water"
                    | "entities_translucent"
                    | "block_translucent"
                    | "beaconbeam"
                    | "clouds"
                    | "weather"
            ) =>
            {
                Some(TRANSLUCENT_BLEND)
            }
            // The game draws stars, sun and moon additively.
            None if matches!(role, "stars" | "sun" | "moon") => Some(ADDITIVE_BLEND),
            None => None,
        };
        // `blend.<program>.<buffer>` overrides the program's blend for one buffer.
        let per_buffer = buffer_blends(props, &name, phase).map_err(err)?;
        let mut targets_state: Vec<Option<wgpu::ColorTargetState>> = vec![None; max_loc];
        for (loc, b) in &outputs {
            let (format, _, alpha) = target_format(*b);
            targets_state[*loc as usize] = Some(wgpu::ColorTargetState {
                format,
                blend: per_buffer.get(b).copied().unwrap_or(blend),
                // Formats without alpha keep it at 1 (GL reads them so).
                write_mask: if alpha {
                    wgpu::ColorWrites::ALL
                } else {
                    wgpu::ColorWrites::COLOR
                },
            });
        }
        if role == "final" {
            // The final pass writes location 0 to the screen.
            targets_state = vec![Some(wgpu::ColorTargetState {
                format: targets::OUTPUT_FORMAT,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })];
        }
        if targets_state.is_empty() && matches!(phase, Phase::FullScreen | Phase::ShadowComp) {
            return Err(err("writes no colour buffer".into()));
        }
        let (vs, fs) = (module(Stage::Vertex), module(Stage::Fragment));
        let gbuffers = !matches!(phase, Phase::FullScreen | Phase::ShadowComp);
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(&name),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &vs,
                entry_point: Some("main"),
                compilation_options: options(Stage::Vertex),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: PackVertex::SIZE,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &attributes,
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                // The patch flips y (ADR 0014), so the game's counter-clockwise fronts
                // arrive clockwise.
                front_face: wgpu::FrontFace::Cw,
                // The shadow pass draws both sides, as the game does (thin and one-sided
                // geometry still casts shadows).
                cull_mode: (phase == Phase::Gbuffers).then_some(wgpu::Face::Back),
                ..Default::default()
            },
            // The sky doesn't touch depth (it stays 1 where only sky is seen, as packs
            // expect).
            depth_stencil: gbuffers.then_some(wgpu::DepthStencilState {
                format: targets::DEPTH_FORMAT,
                depth_write_enabled: Some(matches!(phase, Phase::Gbuffers | Phase::Shadow)),
                depth_compare: Some(if phase == Phase::Sky {
                    wgpu::CompareFunction::Always
                } else {
                    wgpu::CompareFunction::LessEqual
                }),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &fs,
                entry_point: Some("main"),
                compilation_options: options(Stage::Fragment),
                targets: &targets_state,
            }),
            multiview_mask: None,
            cache: None,
        });
        Pipeline::Render(pipeline)
    };
    if let Some(e) = pollster::block_on(scope.pop()) {
        return Err(err(e.to_string()));
    }
    let uniform_buffer = (p.layout.uniform_block_size > 0).then(|| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(&name),
            size: u64::from(p.layout.uniform_block_size).next_multiple_of(16),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    });
    let render_stage = match role {
        "solid" | "shadow_solid" | "dh_terrain" | "dh_shadow" => 8,
        "cutout" | "shadow_cutout" => 10,
        "water" | "shadow_water" | "dh_water" | "dh_shadow_water" => 17,
        "entities" | "entities_translucent" | "shadow_entities" => 11,
        "block" | "block_translucent" | "beaconbeam" | "shadow_block" => 12,
        "clouds" => 20,
        "weather" => 21,
        "sky" => 1,
        "sun" => 4,
        "moon" => 5,
        "stars" => 6,
        _ => 0,
    };
    Ok(Program {
        name,
        role,
        render_stage,
        layout: p.layout,
        pipeline,
        bind_group_layout,
        uniform_buffer,
        slots,
        images: image_slots,
        conflicts,
        samplers,
        outputs,
        warned_missing: std::cell::Cell::new(false),
        group_uniforms: Default::default(),
        replay,
        vertex_buffer: p.vertex_buffer,
        ranges: Default::default(),
    })
}

/// Bytes of a replay's range block (`aktis_ReplayFirst`, `aktis_ReplayCount`, padding).
const REPLAY_RANGE_BYTES: u64 = 16;

/// Bytes between two draws' ranges in a replay's range buffer (the device's dynamic
/// uniform offset alignment).
fn replay_stride(gpu: &GpuContext) -> u64 {
    u64::from(gpu.device.limits().min_uniform_buffer_offset_alignment).max(REPLAY_RANGE_BYTES)
}

/// A helper pipeline drawing one full-screen triangle from one texture binding.
fn helper_pipeline(
    gpu: &GpuContext,
    label: &str,
    source: &str,
    format: wgpu::TextureFormat,
    depth_input: bool,
) -> (wgpu::RenderPipeline, wgpu::BindGroupLayout) {
    let device = &gpu.device;
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: if depth_input {
                    wgpu::TextureSampleType::Depth
                } else {
                    wgpu::TextureSampleType::Float { filterable: false }
                },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        }],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(format.into())],
        }),
        multiview_mask: None,
        cache: None,
    });
    (pipeline, layout)
}

fn clear_pass(encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, c: [f64; 4]) {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("clear buffer"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color {
                    r: c[0],
                    g: c[1],
                    b: c[2],
                    a: c[3],
                }),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
}

fn helper_draw(
    encoder: &mut wgpu::CommandEncoder,
    gpu: &GpuContext,
    helper: &(wgpu::RenderPipeline, wgpu::BindGroupLayout),
    input: &wgpu::TextureView,
    output: &wgpu::TextureView,
) {
    let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &helper.1,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(input),
        }],
    });
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("helper"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: output,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(&helper.0);
    pass.set_bind_group(0, &bind, &[]);
    pass.draw(0..3, 0..1);
}

/// Clears a depth buffer to 1.
fn clear_depth(encoder: &mut wgpu::CommandEncoder, depth: &wgpu::TextureView) {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("clear depth"),
        color_attachments: &[],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: depth,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
}

fn copy_depth(
    encoder: &mut wgpu::CommandEncoder,
    gpu: &GpuContext,
    helper: &(wgpu::RenderPipeline, wgpu::BindGroupLayout),
    targets: &Targets,
    which: &[usize],
) {
    for &i in which {
        helper_draw(
            encoder,
            gpu,
            helper,
            &targets.depth,
            &targets.depth_copies[i].1,
        );
    }
}

fn flip_into(
    encoder: &mut wgpu::CommandEncoder,
    gpu: &GpuContext,
    helper: &(wgpu::RenderPipeline, wgpu::BindGroupLayout),
    source: &wgpu::TextureView,
    output: &wgpu::TextureView,
) {
    helper_draw(encoder, gpu, helper, source, output);
}

/// What every pass needs.
struct PassContext<'a> {
    gpu: &'a GpuContext,
    targets: &'a Targets,
    shadow: Option<&'a ShadowTargets>,
    /// The current side of each shadowcolor (`shadowcomp` flips them; M19 task 2).
    shadow_flipped: std::cell::Cell<[bool; SHADOW_COLORS]>,
    /// `gbuffers_weather` is drawing snow, not rain (M19 task 5c).
    weather_snow: std::cell::Cell<bool>,
    /// Custom images.
    images: &'a [GpuImage],
    res: &'a Resources,
    base: &'a Uniforms,
    quad: &'a wgpu::Buffer,
    quad_index: &'a wgpu::Buffer,
    world: &'a GpuWorld,
    groups: &'a GpuGroups,
    props: &'a GpuGroups,
    far: &'a GpuWorld,
}

impl PassContext<'_> {
    /// Writes the program's uniform block for this draw.
    fn upload_uniforms(&self, p: &Program, kind: DrawKind) {
        let Some(buffer) = &p.uniform_buffer else {
            return;
        };
        let mut values = self.base.with_draw(kind);
        values.set("renderStage", Value::Int(p.render_stage));
        let block = write_block(&p.layout, &values);
        if !block.missing.is_empty() && !p.warned_missing.replace(true) {
            log::warn!("{}: no value for {:?} (left at 0)", p.name, block.missing);
        }
        self.gpu.queue.write_buffer(buffer, 0, &block.bytes);
    }

    /// Writes the uniform blocks of `p`'s entity or block-entity draws (M19 task 5), one
    /// buffer per draw with its `entityId` or `blockEntityId`; `None` per draw when the
    /// program has no uniform block.
    fn upload_group_uniforms(
        &self,
        p: &Program,
        kind: DrawKind,
        draws: &[(DrawGroup, i32)],
    ) -> Vec<Option<wgpu::Buffer>> {
        let Some(main) = &p.uniform_buffer else {
            return vec![None; draws.len()];
        };
        let mut pool = p.group_uniforms.borrow_mut();
        while pool.len() < draws.len() {
            pool.push(self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(&p.name),
                size: main.size(),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        let mut values = self.base.with_draw(kind);
        values.set("renderStage", Value::Int(p.render_stage));
        draws
            .iter()
            .zip(pool.iter())
            .map(|(&(group, id), buffer)| {
                let (entity, block_entity) = if group.is_entity() {
                    (id, -1)
                } else {
                    (-1, id)
                };
                values.set("entityId", Value::Int(entity));
                values.set("blockEntityId", Value::Int(block_entity));
                let block = write_block(&p.layout, &values);
                if !block.missing.is_empty() && !p.warned_missing.replace(true) {
                    log::warn!("{}: no value for {:?} (left at 0)", p.name, block.missing);
                }
                self.gpu.queue.write_buffer(buffer, 0, &block.bytes);
                Some(buffer.clone())
            })
            .collect()
    }

    /// The bind group of a pass: `writes[i]` = the side of buffer i the pass writes.
    fn bind_group(
        &self,
        p: &Program,
        flipped: &[bool; BUFFERS],
        writes: &[Option<usize>; BUFFERS],
    ) -> wgpu::BindGroup {
        self.bind_group_with(p, flipped, writes, p.uniform_buffer.as_ref(), &[])
    }

    /// [`Self::bind_group`] with `uniforms` as the uniform block.
    fn bind_group_with(
        &self,
        p: &Program,
        flipped: &[bool; BUFFERS],
        writes: &[Option<usize>; BUFFERS],
        uniforms: Option<&wgpu::Buffer>,
        extra: &[wgpu::BindGroupEntry<'_>],
    ) -> wgpu::BindGroup {
        let mut entries = Vec::new();
        if let Some(b) = uniforms {
            entries.push(wgpu::BindGroupEntry {
                binding: 0,
                resource: b.as_entire_binding(),
            });
        }
        let r = self.res;
        let sf = self.shadow_flipped.get();
        let conflict = |c: ImageSource| p.conflicts.contains(&c);
        for s in &p.slots {
            let view = match s.source {
                Source::Image(i) => match &self.images[i].twin {
                    Some((_, twin)) if conflict(ImageSource::Custom(i)) => twin,
                    _ => &self.images[i].view,
                },
                Source::Atlas => &r.atlas.view,
                Source::SkyTexture => match (p.role, &r.sun, &r.moon, &r.clouds) {
                    ("sun", Some(t), _, _) | ("moon", _, Some(t), _) => &t.view,
                    ("clouds", _, _, Some(t)) => &t.view,
                    ("weather", ..) => {
                        let t = if self.weather_snow.get() {
                            &r.snow
                        } else {
                            &r.rain
                        };
                        t.as_ref().map_or(&r.white.view, |t| &t.view)
                    }
                    _ => &r.white.view,
                },
                Source::AtlasNormal => &r.atlas_normal.view,
                Source::AtlasSpecular => &r.atlas_specular.view,
                Source::Lightmap => &r.lightmap.view,
                Source::Noise => &r.noise.view,
                Source::Custom(i) => match &r.custom.0[i].tex {
                    Some(t) => &t.view,
                    None => &r.atlas.view,
                },
                // Inside the shadow pass the shadow map is being drawn: stand-ins.
                Source::ShadowTex(i) => match self.shadow {
                    Some(s) if phase_of(p.role) != Phase::Shadow => &s.copies[i].1,
                    _ => &r.shadow_depth.view,
                },
                Source::ShadowColor(i) => match self.shadow.and_then(|s| s.colors[i].as_ref()) {
                    Some(c) if phase_of(p.role) != Phase::Shadow => {
                        let mut side = usize::from(sf[i]);
                        if conflict(ImageSource::ShadowColor(i)) {
                            side ^= 1;
                        }
                        &c.views[side.min(c.views.len() - 1)]
                    }
                    _ => &r.shadow_color.view,
                },
                Source::Black => &r.black.view,
                Source::Depth(i) => &self.targets.depth_copies[i].1,
                Source::DhDepth(i) => match &self.targets.dh {
                    Some(dh) if phase_of(p.role) != Phase::Shadow => &dh.copies[i].1,
                    _ => &r.shadow_depth.view,
                },
                Source::Buffer(i) => match &self.targets.buffers[i] {
                    Some(b) => {
                        let mut side = usize::from(flipped[i]);
                        // A gbuffers program can't read the texture it renders into (wgpu
                        // forbids it): it gets the other side.
                        if writes[i] == Some(side) || conflict(ImageSource::Buffer(i)) {
                            side ^= 1;
                        }
                        &b.views[side]
                    }
                    None => &r.black.view,
                },
            };
            entries.push(wgpu::BindGroupEntry {
                binding: s.texture_binding,
                resource: wgpu::BindingResource::TextureView(view),
            });
        }
        for slot in &p.images {
            let view = match slot.source {
                ImageSource::Buffer(i) => {
                    let b = self.targets.buffers[i].as_ref().expect("image buffer");
                    &b.views[usize::from(flipped[i])]
                }
                ImageSource::ShadowColor(i) => {
                    let c = self
                        .shadow
                        .and_then(|s| s.colors[i].as_ref())
                        .expect("image shadowcolor");
                    &c.views[usize::from(sf[i]).min(c.views.len() - 1)]
                }
                ImageSource::Custom(i) => &self.images[i].view,
            };
            entries.push(wgpu::BindGroupEntry {
                binding: slot.binding,
                resource: wgpu::BindingResource::TextureView(view),
            });
        }
        for (binding, kind) in &p.samplers {
            let sampler = match kind {
                SamplerKind::Atlas => &r.atlas_sampler,
                SamplerKind::NearestClamp => &r.nearest_clamp,
                SamplerKind::LinearClamp => &r.linear_clamp,
                SamplerKind::LinearRepeat => &r.linear_repeat,
                SamplerKind::NearestRepeat => &r.nearest_repeat,
            };
            entries.push(wgpu::BindGroupEntry {
                binding: *binding,
                resource: wgpu::BindingResource::Sampler(sampler),
            });
        }
        entries.extend_from_slice(extra);
        self.gpu
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(&p.name),
                layout: &p.bind_group_layout,
                entries: &entries,
            })
    }

    /// Copies each texture the program samples and writes as an image to the side (or
    /// twin) its samplers read, so they see the contents from before it runs.
    fn copy_conflicts(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        p: &Program,
        flipped: &[bool; BUFFERS],
    ) {
        let sf = self.shadow_flipped.get();
        for c in &p.conflicts {
            let (from, to) = match *c {
                ImageSource::Buffer(i) => {
                    let Some(b) = &self.targets.buffers[i] else {
                        continue;
                    };
                    let side = usize::from(flipped[i]);
                    (&b.textures[side], &b.textures[side ^ 1])
                }
                ImageSource::ShadowColor(i) => {
                    let Some(c) = self.shadow.and_then(|s| s.colors[i].as_ref()) else {
                        continue;
                    };
                    if c.textures.len() < 2 {
                        continue;
                    }
                    let side = usize::from(sf[i]);
                    (&c.textures[side], &c.textures[side ^ 1])
                }
                ImageSource::Custom(i) => {
                    let image = &self.images[i];
                    let Some((twin, _)) = &image.twin else {
                        continue;
                    };
                    (&image.texture, twin)
                }
            };
            encoder.copy_texture_to_texture(from.as_image_copy(), to.as_image_copy(), from.size());
        }
    }

    /// Runs a full-screen or compute program of a screen pass.
    fn run(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        p: &Program,
        flipped: &mut [bool; BUFFERS],
        screen: &wgpu::TextureView,
    ) {
        match &p.pipeline {
            Pipeline::Compute(..) => self.dispatch(encoder, p, flipped, self.targets.size),
            Pipeline::Render(_) => self.full_screen(encoder, p, flipped, screen),
        }
    }

    /// Dispatches a compute program over a target of `size` (its own compute pass, so
    /// later programs see its writes). Compute never flips buffers.
    fn dispatch(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        p: &Program,
        flipped: &[bool; BUFFERS],
        size: (u32, u32),
    ) {
        let Pipeline::Compute(pipeline, groups, local) = &p.pipeline else {
            return;
        };
        self.upload_uniforms(p, DrawKind::FullScreen);
        self.copy_conflicts(encoder, p, flipped);
        let bind = self.bind_group(p, flipped, &[None; BUFFERS]);
        let max = self
            .gpu
            .device
            .limits()
            .max_compute_workgroups_per_dimension;
        let g = groups.groups(size, *local);
        if g.iter().any(|&n| n > max) {
            log::warn!("{}: {g:?} work groups; clamped to {max}", p.name);
        }
        let mut cp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some(&p.name),
            timestamp_writes: None,
        });
        cp.set_pipeline(pipeline);
        cp.set_bind_group(0, &bind, &[]);
        cp.dispatch_workgroups(g[0].min(max), g[1].min(max), g[2].min(max));
    }

    /// Runs a `shadowcomp` program: compute over the shadow map's size, or a full-screen
    /// pass that reads the current shadowcolor side, writes the other and flips it.
    fn run_shadowcomp(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        p: &Program,
        flipped: &[bool; BUFFERS],
    ) {
        let Some(shadow) = self.shadow else { return };
        if let Pipeline::Compute(..) = p.pipeline {
            let r = shadow.resolution;
            self.dispatch(encoder, p, flipped, (r, r));
            return;
        }
        self.upload_uniforms(p, DrawKind::FullScreen);
        self.copy_conflicts(encoder, p, flipped);
        let bind = self.bind_group(p, flipped, &[None; BUFFERS]);
        let mut sf = self.shadow_flipped.get();
        let max = p
            .outputs
            .iter()
            .map(|(l, _)| *l as usize + 1)
            .max()
            .unwrap_or(0);
        let mut attachments = vec![None; max];
        for &(loc, b) in &p.outputs {
            if let Some(c) = &shadow.colors[b] {
                let side = usize::from(!sf[b]).min(c.views.len() - 1);
                attachments[loc as usize] = Some(wgpu::RenderPassColorAttachment {
                    view: &c.views[side],
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                });
            }
        }
        {
            let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(&p.name),
                color_attachments: &attachments,
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rp.set_pipeline(p.render_pipeline());
            rp.set_bind_group(0, &bind, &[]);
            rp.set_vertex_buffer(0, self.quad.slice(..));
            rp.set_index_buffer(self.quad_index.slice(..), wgpu::IndexFormat::Uint32);
            rp.draw_indexed(0..6, 0, 0..1);
        }
        for &(_, b) in &p.outputs {
            if shadow.colors[b]
                .as_ref()
                .is_some_and(|c| c.views.len() == 2)
            {
                sf[b] = !sf[b];
            }
        }
        self.shadow_flipped.set(sf);
    }

    /// Colour attachments for the program's outputs, writing side `side_of(buffer)`.
    fn attachments<'v>(
        &'v self,
        p: &Program,
        side_of: impl Fn(usize) -> usize,
    ) -> Vec<Option<wgpu::RenderPassColorAttachment<'v>>> {
        let max = p
            .outputs
            .iter()
            .map(|(l, _)| *l as usize + 1)
            .max()
            .unwrap_or(0);
        let mut out = vec![None; max];
        for &(loc, b) in &p.outputs {
            if let Some(buf) = &self.targets.buffers[b] {
                out[loc as usize] = Some(wgpu::RenderPassColorAttachment {
                    view: &buf.views[side_of(b)],
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                });
            }
        }
        out
    }

    /// Draws sky triangles (camera-relative) with a sky program.
    fn sky_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        p: &Program,
        vertices: &[PackVertex],
        flipped: &[bool; BUFFERS],
    ) {
        use wgpu::util::DeviceExt;
        self.upload_uniforms(p, DrawKind::Sky);
        self.copy_conflicts(encoder, p, flipped);
        let buffer = self
            .gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("sky vertices"),
                contents: bytemuck::cast_slice(vertices),
                usage: wgpu::BufferUsages::VERTEX,
            });
        let mut writes = [None; BUFFERS];
        for &(_, b) in &p.outputs {
            writes[b] = Some(usize::from(flipped[b]));
        }
        let bind = self.bind_group(p, flipped, &writes);
        let attachments = self.attachments(p, |b| usize::from(flipped[b]));
        let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(&p.name),
            color_attachments: &attachments,
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.targets.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        rp.set_pipeline(p.render_pipeline());
        rp.set_bind_group(0, &bind, &[]);
        rp.set_vertex_buffer(0, buffer.slice(..));
        rp.draw(0..vertices.len() as u32, 0..1);
    }

    /// Draws one pass of the world (`pass` 0 solid, 1 cutout, 2 translucent).
    fn world_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        p: &Program,
        pass: usize,
        flipped: &[bool; BUFFERS],
    ) {
        let kind = DrawKind::Terrain {
            mesh_origin: self.world.origin,
        };
        let world = self.world;
        self.draw_world(encoder, p, world, pass, flipped, &self.targets.depth, kind);
    }

    /// The world's and then the props' draws of `group` (M19 task 5): (layer, id, first
    /// quad, quads).
    fn group_draws(&self, group: DrawGroup) -> Vec<(&GpuGroups, i32, u32, u32)> {
        [self.groups, self.props]
            .into_iter()
            .flat_map(|g| {
                g.draws
                    .iter()
                    .filter(move |d| d.0 == group)
                    .map(move |&(_, id, first, quads)| (g, id, first, quads))
            })
            .collect()
    }

    /// Draws the entity or block-entity quads of `group` into the gbuffers, or with
    /// `shadow` into the shadow map, one draw per id with its own uniforms (M19 task 5).
    fn group_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        p: &Program,
        group: DrawGroup,
        flipped: &[bool; BUFFERS],
        shadow: bool,
    ) {
        let draws = self.group_draws(group);
        if draws.is_empty() {
            return;
        }
        let shadow_targets = match (shadow, self.shadow) {
            (true, None) => return,
            (true, s) => s,
            (false, _) => None,
        };
        // Every layer shares the world's mesh origin.
        let origin = draws[0].0.origin;
        let kind = if shadow {
            DrawKind::Shadow {
                mesh_origin: origin,
            }
        } else {
            DrawKind::Terrain {
                mesh_origin: origin,
            }
        };
        let ids: Vec<(DrawGroup, i32)> = draws.iter().map(|d| (group, d.1)).collect();
        let uniforms = self.upload_group_uniforms(p, kind, &ids);
        let flipped = if shadow { &[false; BUFFERS] } else { flipped };
        self.copy_conflicts(encoder, p, flipped);
        let mut writes = [None; BUFFERS];
        if !shadow {
            for &(_, b) in &p.outputs {
                writes[b] = Some(usize::from(flipped[b]));
            }
        }
        let binds: Vec<wgpu::BindGroup> = uniforms
            .iter()
            .map(|u| self.bind_group_with(p, flipped, &writes, u.as_ref(), &[]))
            .collect();
        let (attachments, depth) = match shadow_targets {
            Some(st) => {
                let max = p
                    .outputs
                    .iter()
                    .map(|(l, _)| *l as usize + 1)
                    .max()
                    .unwrap_or(0);
                let mut a = vec![None; max];
                for &(loc, b) in &p.outputs {
                    if let Some(c) = &st.colors[b] {
                        a[loc as usize] = Some(wgpu::RenderPassColorAttachment {
                            view: &c.views[0],
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Load,
                                store: wgpu::StoreOp::Store,
                            },
                        });
                    }
                }
                (a, &st.depth)
            }
            None => (
                self.attachments(p, |b| usize::from(flipped[b])),
                &self.targets.depth,
            ),
        };
        let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(&p.name),
            color_attachments: &attachments,
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        rp.set_pipeline(p.render_pipeline());
        for ((layer, _, first, quads), bind) in draws.iter().zip(&binds) {
            let (Some(vertices), Some(index)) = (&layer.vertices, &layer.index) else {
                continue;
            };
            rp.set_bind_group(0, bind, &[]);
            rp.set_vertex_buffer(0, vertices.slice(..));
            rp.set_index_buffer(index.slice(..), wgpu::IndexFormat::Uint32);
            rp.draw_indexed(0..quads * 6, (first * 4) as i32, 0..1);
        }
    }

    /// Draws far terrain with a Distant Horizons program into the far terrain's own depth
    /// buffer (`dh_terrain`: pass 0, `dh_water`: pass 2).
    fn far_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        p: &Program,
        pass: usize,
        flipped: &[bool; BUFFERS],
    ) {
        let Some(dh) = &self.targets.dh else { return };
        let kind = DrawKind::Distant {
            mesh_origin: self.far.origin,
        };
        self.draw_world(encoder, p, self.far, pass, flipped, &dh.depth, kind);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_world(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        p: &Program,
        world: &GpuWorld,
        pass: usize,
        flipped: &[bool; BUFFERS],
        depth: &wgpu::TextureView,
        kind: DrawKind,
    ) {
        let (Some(index), batches) = (&world.index, &world.passes[pass]) else {
            return;
        };
        if batches.is_empty() {
            return;
        }
        self.upload_uniforms(p, kind);
        self.copy_conflicts(encoder, p, flipped);
        // gbuffers write the side being read.
        let mut writes = [None; BUFFERS];
        for &(_, b) in &p.outputs {
            writes[b] = Some(usize::from(flipped[b]));
        }
        let bind = self.bind_group(p, flipped, &writes);
        let attachments = self.attachments(p, |b| usize::from(flipped[b]));
        let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(&p.name),
            color_attachments: &attachments,
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        rp.set_pipeline(p.render_pipeline());
        rp.set_bind_group(0, &bind, &[]);
        rp.set_index_buffer(index.slice(..), wgpu::IndexFormat::Uint32);
        let mut bound = usize::MAX;
        for &(b, first, quads) in &world.draws[pass] {
            if b != bound {
                rp.set_vertex_buffer(0, batches[b].buffer.slice(..));
                bound = b;
            }
            rp.draw_indexed(0..quads * 6, (first * 4) as i32, 0..1);
        }
    }

    /// Draws one terrain pass of the world into the shadow map with a shadow program.
    fn shadow_world_pass(&self, encoder: &mut wgpu::CommandEncoder, p: &Program, pass: usize) {
        self.shadow_draw(encoder, p, self.world, pass);
    }

    fn shadow_draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        p: &Program,
        world: &GpuWorld,
        pass: usize,
    ) {
        let Some(shadow) = self.shadow else { return };
        let (Some(index), batches) = (&world.index, &world.passes[pass]) else {
            return;
        };
        if batches.is_empty() {
            return;
        }
        let kind = DrawKind::Shadow {
            mesh_origin: world.origin,
        };
        if let Some(r) = &p.replay {
            self.replay(encoder, r, world, pass, kind);
        }
        self.upload_uniforms(p, kind);
        self.copy_conflicts(encoder, p, &[false; BUFFERS]);
        let bind = self.bind_group(p, &[false; BUFFERS], &[None; BUFFERS]);
        let max = p
            .outputs
            .iter()
            .map(|(l, _)| *l as usize + 1)
            .max()
            .unwrap_or(0);
        let mut attachments = vec![None; max];
        for &(loc, b) in &p.outputs {
            if let Some(c) = &shadow.colors[b] {
                attachments[loc as usize] = Some(wgpu::RenderPassColorAttachment {
                    view: &c.views[0],
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                });
            }
        }
        let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(&p.name),
            color_attachments: &attachments,
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &shadow.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        rp.set_pipeline(p.render_pipeline());
        rp.set_bind_group(0, &bind, &[]);
        rp.set_index_buffer(index.slice(..), wgpu::IndexFormat::Uint32);
        let mut bound = usize::MAX;
        for &(b, first, quads) in &world.draws[pass] {
            if b != bound {
                rp.set_vertex_buffer(0, batches[b].buffer.slice(..));
                bound = b;
            }
            rp.draw_indexed(0..quads * 6, (first * 4) as i32, 0..1);
        }
    }

    /// Runs a vertex replay (M24 task 3, ADR 0054) over the vertices of one terrain pass's
    /// draws: one dispatch per draw, its range picked by a dynamic offset into the replay's
    /// range buffer, one invocation per vertex.
    fn replay(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        r: &Program,
        world: &GpuWorld,
        pass: usize,
        kind: DrawKind,
    ) {
        let (Pipeline::Compute(pipeline, ..), Some(binding)) = (&r.pipeline, r.vertex_buffer)
        else {
            return;
        };
        let draws = &world.draws[pass];
        let batches = &world.passes[pass];
        if draws.is_empty() {
            return;
        }
        let gpu = self.gpu;
        let stride = replay_stride(gpu);
        let size = stride * draws.len() as u64;
        let mut ranges = r.ranges.borrow_mut();
        if ranges.as_ref().is_none_or(|b| b.size() < size) {
            *ranges = Some(gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("vertex replay ranges"),
                size: size.next_power_of_two(),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        let ranges = ranges.as_ref().expect("range buffer");
        let mut bytes = vec![0u8; size as usize];
        for (i, &(_, first, quads)) in draws.iter().enumerate() {
            let at = i * stride as usize;
            bytes[at..at + 4].copy_from_slice(&(first * 4).to_le_bytes());
            bytes[at + 4..at + 8].copy_from_slice(&(quads * 4).to_le_bytes());
        }
        gpu.queue.write_buffer(ranges, 0, &bytes);
        self.upload_uniforms(r, kind);
        let max = gpu.device.limits().max_compute_workgroups_per_dimension;
        let group = crate::compile::REPLAY_GROUP_SIZE;
        let mut cp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some(&r.name),
            timestamp_writes: None,
        });
        cp.set_pipeline(pipeline);
        let mut bound: Option<(usize, wgpu::BindGroup)> = None;
        for (i, &(b, _, quads)) in draws.iter().enumerate() {
            if bound.as_ref().is_none_or(|(at, _)| *at != b) {
                let extra = [
                    wgpu::BindGroupEntry {
                        binding,
                        resource: batches[b].buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: binding + 1,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: ranges,
                            offset: 0,
                            size: wgpu::BufferSize::new(REPLAY_RANGE_BYTES),
                        }),
                    },
                ];
                let bind = self.bind_group_with(
                    r,
                    &[false; BUFFERS],
                    &[None; BUFFERS],
                    r.uniform_buffer.as_ref(),
                    &extra,
                );
                bound = Some((b, bind));
            }
            let (_, bind) = bound.as_ref().expect("bind group");
            cp.set_bind_group(0, bind, &[(i as u64 * stride) as u32]);
            let groups = (quads * 4).div_ceil(group).min(max);
            cp.dispatch_workgroups(groups, 1, 1);
        }
    }

    /// A full-screen pass: reads the current side, writes the other, flips what it wrote.
    /// `screen` is the attachment for a program with no colour buffer outputs (final).
    fn full_screen(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        p: &Program,
        flipped: &mut [bool; BUFFERS],
        screen: &wgpu::TextureView,
    ) {
        self.upload_uniforms(p, DrawKind::FullScreen);
        self.copy_conflicts(encoder, p, flipped);
        let is_final = p.role == "final";
        let mut writes = [None; BUFFERS];
        if !is_final {
            for &(_, b) in &p.outputs {
                writes[b] = Some(usize::from(!flipped[b]));
            }
        }
        let bind = self.bind_group(p, flipped, &writes);
        let attachments = if is_final {
            // The final pass writes location 0 to the screen.
            vec![Some(wgpu::RenderPassColorAttachment {
                view: screen,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })]
        } else {
            self.attachments(p, |b| usize::from(!flipped[b]))
        };
        {
            let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(&p.name),
                color_attachments: &attachments,
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rp.set_pipeline(p.render_pipeline());
            rp.set_bind_group(0, &bind, &[]);
            rp.set_vertex_buffer(0, self.quad.slice(..));
            rp.set_index_buffer(self.quad_index.slice(..), wgpu::IndexFormat::Uint32);
            rp.draw_indexed(0..6, 0, 0..1);
        }
        if !is_final {
            for &(_, b) in &p.outputs {
                flipped[b] = !flipped[b];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alpha_tests_and_blends_parse() {
        assert_eq!(parse_alpha_test("GREATER 0.005"), Some(0.005));
        assert_eq!(parse_alpha_test("off"), None);
        assert_eq!(parse_blend("off").unwrap(), None);
        let b = parse_blend("SRC_ALPHA ONE ZERO ONE").unwrap().unwrap();
        assert_eq!(b.color.dst_factor, wgpu::BlendFactor::One);
        assert_eq!(b.alpha.src_factor, wgpu::BlendFactor::Zero);
        assert!(parse_blend("SRC_ALPHA ONE").is_err());
        assert!(parse_blend("SRC_ALPHA ONE BOGUS ONE").is_err());
    }

    #[test]
    fn per_buffer_blends_parse() {
        let props = crate::properties::ShaderProperties::parse(
            "blend.gbuffers_water=SRC_ALPHA ONE_MINUS_SRC_ALPHA ONE ONE_MINUS_SRC_ALPHA\n\
             blend.gbuffers_water.colortex4=off\n\
             blend.gbuffers_water.gaux2=ONE ONE ONE ONE\n\
             blend.gbuffers_water.nonsense=off\n\
             blend.shadow.shadowcolor1=off\n",
            &mut crate::cpp::Defines::default(),
        );
        let b = buffer_blends(&props, "gbuffers_water", Phase::Gbuffers).unwrap();
        assert_eq!(b.len(), 2, "{b:?}");
        assert_eq!(b[&4], None, "colortex4 off");
        let gaux2 = b[&5].expect("gaux2 = colortex5 blends");
        assert_eq!(gaux2.color.src_factor, wgpu::BlendFactor::One);
        let s = buffer_blends(&props, "shadow", Phase::Shadow).unwrap();
        assert_eq!(
            s.get(&1),
            Some(&None),
            "shadowcolor index in the shadow pass"
        );
        assert!(
            buffer_blends(&props, "gbuffers_terrain", Phase::Gbuffers)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn sampler_sources() {
        let src = |n: &str, p: Phase| source_for(n, p, false);
        assert_eq!(src("gtexture", Phase::Gbuffers), Source::Atlas);
        assert_eq!(src("gtexture", Phase::FullScreen), Source::Buffer(0));
        assert_eq!(src("colortex2", Phase::Gbuffers), Source::Black);
        assert_eq!(src("gaux1", Phase::Gbuffers), Source::Buffer(4));
        assert_eq!(src("depthtex1", Phase::FullScreen), Source::Depth(1));
        assert_eq!(src("mystery", Phase::FullScreen), Source::Black);
        // Shadow textures.
        assert_eq!(src("shadowtex0", Phase::FullScreen), Source::ShadowTex(0));
        assert_eq!(src("shadowtex1", Phase::Gbuffers), Source::ShadowTex(1));
        assert_eq!(src("shadow", Phase::FullScreen), Source::ShadowTex(0));
        assert_eq!(
            source_for("shadow", Phase::FullScreen, true),
            Source::ShadowTex(1),
            "with watershadow declared, shadow excludes translucents"
        );
        assert_eq!(src("watershadow", Phase::FullScreen), Source::ShadowTex(0));
        assert_eq!(
            src("shadowcolor", Phase::FullScreen),
            Source::ShadowColor(0)
        );
        assert_eq!(src("shadowcolor5", Phase::Gbuffers), Source::ShadowColor(5));
        // Shadow programs: the atlas, no colour or depth buffers.
        assert_eq!(src("gtexture", Phase::Shadow), Source::Atlas);
        assert_eq!(src("colortex4", Phase::Shadow), Source::Black);
        assert_eq!(src("depthtex0", Phase::Shadow), Source::Black);
        assert_eq!(src("noisetex", Phase::Shadow), Source::Noise);
    }
}
