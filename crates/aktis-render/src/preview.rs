//! Rasterized preview: draws a [`WorldMesh`] with the block texture array into an offscreen
//! texture. Simple flat lighting (per-face shade + sun diffuse), no shadows.
//!
//! GPU layout:
//! - One shared index buffer with the quad pattern ([`quad_indices`]).
//! - Per pass (opaque, cutout, translucent) the section meshes are packed into one or more
//!   vertex buffers ("batches", each at most [`MAX_BATCH_BYTES`]). Each section is one
//!   `draw_indexed` with `base_vertex` = its first vertex and one instance whose attribute is
//!   the section's offset from the mesh origin.
//! - Colour target `Rgba8UnormSrgb`, depth `Depth32Float` with reverse-Z (clear 0, `GreaterEqual`).

use aktis_assets::TextureArray;
use glam::Vec3;
use wgpu::util::DeviceExt;

use crate::mesh::{MeshData, Vertex, WorldMesh, quad_indices};
use crate::{EngineOutput, FrameInput, GpuContext, RenderEngine, RenderError};

/// Colour format of the preview's output texture.
pub const OUTPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// Format of [`EngineOutput::view`]: the same sRGB-encoded bytes read without decoding, as
/// egui expects for its textures.
pub const DISPLAY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Upper bound for one vertex buffer (also capped by the device's `max_buffer_size`).
pub const MAX_BATCH_BYTES: u64 = 128 << 20;
/// Near plane distance in blocks (the far plane is at infinity).
const NEAR: f32 = 0.05;
/// Sky colour (sRGB) behind the world.
const SKY_SRGB: [f64; 3] = [0.53, 0.72, 1.0];

/// Memory and draw counts of the uploaded world.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PreviewStats {
    /// Quads uploaded (all passes).
    pub quads: u64,
    /// Section draw calls per frame.
    pub draws: u64,
    /// Bytes of vertex, index, instance and texture data on the GPU.
    pub gpu_bytes: u64,
}

/// A vertex buffer and the section draws inside it.
struct Batch {
    vertices: wgpu::Buffer,
    /// (first vertex, quad count, instance index)
    draws: Vec<(u32, u32, u32)>,
}

/// Uploaded world geometry.
struct GpuWorld {
    origin: glam::IVec3,
    /// Batches per pass: opaque, cutout, translucent.
    passes: [Vec<Batch>; 3],
    instances: wgpu::Buffer,
    indices: wgpu::Buffer,
    stats: PreviewStats,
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
    bind_group_layout: wgpu::BindGroupLayout,
    bind_group: wgpu::BindGroup,
    frame_buffer: wgpu::Buffer,
    sampler: wgpu::Sampler,
    world: Option<GpuWorld>,
    texture_bytes: u64,
    target: Option<Target>,
    generations: u64,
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
}

impl PreviewRenderer {
    /// Creates pipelines and an empty world (the sky is drawn until a world is uploaded).
    pub fn new(gpu: &GpuContext) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("aktis preview shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/preview.wgsl").into()),
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("aktis preview bind group layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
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
        let pipeline = |label: &str, fs: &str, blend: Option<wgpu::BlendState>, write: bool| {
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
                    cull_mode: Some(wgpu::Face::Back),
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
        let pipelines = [
            pipeline("aktis preview opaque", "fs_opaque", None, true),
            pipeline("aktis preview cutout", "fs_cutout", None, true),
            pipeline(
                "aktis preview translucent",
                "fs_translucent",
                Some(wgpu::BlendState::ALPHA_BLENDING),
                false,
            ),
        ];

        let frame_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("aktis preview frame uniform"),
            size: std::mem::size_of::<FrameUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("aktis preview sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        // 1×1 placeholder until a world's textures arrive.
        let placeholder = device.create_texture_with_data(
            &gpu.queue,
            &wgpu::TextureDescriptor {
                label: Some("aktis preview placeholder"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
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
            &[255, 0, 255, 255],
        );
        let bind_group = make_bind_group(
            device,
            &bind_group_layout,
            &frame_buffer,
            &array_view(&placeholder),
            &sampler,
        );
        Self {
            pipelines,
            bind_group_layout,
            bind_group,
            frame_buffer,
            sampler,
            world: None,
            texture_bytes: 0,
            target: None,
            generations: 0,
        }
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
        let limits = device.limits();
        if textures.layer_count() > limits.max_texture_array_layers {
            return Err(RenderError::DeviceLimit {
                what: "texture array layers",
                needed: u64::from(textures.layer_count()),
                available: u64::from(limits.max_texture_array_layers),
            });
        }
        if textures.size() > limits.max_texture_dimension_2d {
            return Err(RenderError::DeviceLimit {
                what: "texture size",
                needed: u64::from(textures.size()),
                available: u64::from(limits.max_texture_dimension_2d),
            });
        }

        // Textures: one write per mip level, all layers at once.
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("aktis block textures"),
            size: wgpu::Extent3d {
                width: textures.size(),
                height: textures.size(),
                depth_or_array_layers: textures.layer_count(),
            },
            mip_level_count: textures.mip_level_count(),
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut texture_bytes = 0;
        for level in 0..textures.mip_level_count() {
            let s = (textures.size() >> level).max(1);
            let data = textures.mip_data(level);
            texture_bytes += data.len() as u64;
            gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: level,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * s),
                    rows_per_image: Some(s),
                },
                wgpu::Extent3d {
                    width: s,
                    height: s,
                    depth_or_array_layers: textures.layer_count(),
                },
            );
        }
        self.bind_group = make_bind_group(
            device,
            &self.bind_group_layout,
            &self.frame_buffer,
            &array_view(&texture),
            &self.sampler,
        );
        self.texture_bytes = texture_bytes;

        // Instances: one offset per section, shared by all passes.
        let offsets: Vec<[f32; 3]> = mesh
            .sections
            .iter()
            .map(|s| (s.key * 16 - mesh.origin).as_vec3().to_array())
            .collect();
        let instances = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("aktis preview section offsets"),
            contents: bytemuck::cast_slice(if offsets.is_empty() {
                &[[0.0f32; 3]][..]
            } else {
                &offsets
            }),
            usage: wgpu::BufferUsages::VERTEX,
        });

        let cap = MAX_BATCH_BYTES.min(limits.max_buffer_size);
        let pass_data = |i: usize| -> Vec<(u32, &MeshData)> {
            mesh.sections
                .iter()
                .enumerate()
                .map(|(n, s)| {
                    let data = match i {
                        0 => &s.opaque,
                        1 => &s.cutout,
                        _ => &s.translucent,
                    };
                    (n as u32, data)
                })
                .filter(|(_, d)| !d.is_empty())
                .collect()
        };
        let mut stats = PreviewStats::default();
        let mut max_quads = 0u32;
        let passes: [Vec<Batch>; 3] = std::array::from_fn(|i| {
            let mut batches = Vec::new();
            let mut verts: Vec<Vertex> = Vec::new();
            let mut draws = Vec::new();
            let flush = |verts: &mut Vec<Vertex>,
                         draws: &mut Vec<(u32, u32, u32)>,
                         out: &mut Vec<Batch>| {
                if draws.is_empty() {
                    return;
                }
                out.push(Batch {
                    vertices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("aktis preview vertices"),
                        contents: bytemuck::cast_slice(verts),
                        usage: wgpu::BufferUsages::VERTEX,
                    }),
                    draws: std::mem::take(draws),
                });
                verts.clear();
            };
            for (instance, data) in pass_data(i) {
                let bytes = std::mem::size_of_val(data.vertices.as_slice()) as u64;
                if !verts.is_empty() && std::mem::size_of_val(verts.as_slice()) as u64 + bytes > cap
                {
                    flush(&mut verts, &mut draws, &mut batches);
                }
                let quads = data.quad_count() as u32;
                draws.push((verts.len() as u32, quads, instance));
                verts.extend_from_slice(&data.vertices);
                max_quads = max_quads.max(quads);
                stats.quads += u64::from(quads);
                stats.gpu_bytes += bytes;
            }
            flush(&mut verts, &mut draws, &mut batches);
            stats.draws += batches.iter().map(|b| b.draws.len() as u64).sum::<u64>();
            batches
        });
        let index_data = quad_indices(max_quads.max(1));
        let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("aktis preview quad indices"),
            contents: bytemuck::cast_slice(&index_data),
            usage: wgpu::BufferUsages::INDEX,
        });
        stats.gpu_bytes += texture_bytes
            + std::mem::size_of_val(index_data.as_slice()) as u64
            + std::mem::size_of_val(offsets.as_slice()) as u64;
        log::info!(
            "preview upload: {} quads in {} draws, {:.1} MiB on the GPU",
            stats.quads,
            stats.draws,
            stats.gpu_bytes as f64 / 1048576.0
        );
        self.world = Some(GpuWorld {
            origin: mesh.origin,
            passes,
            instances,
            indices,
            stats,
        });
        Ok(())
    }

    /// Drops the uploaded world (only the sky is drawn afterwards).
    pub fn clear_world(&mut self) {
        self.world = None;
    }

    /// Counts for the uploaded world; zero if none.
    pub fn stats(&self) -> PreviewStats {
        self.world.as_ref().map(|w| w.stats).unwrap_or_default()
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
}

impl RenderEngine for PreviewRenderer {
    fn name(&self) -> &'static str {
        "Preview"
    }

    fn render(&mut self, gpu: &GpuContext, input: &FrameInput<'_>) -> Result<(), RenderError> {
        self.ensure_target(gpu, input.resolution);
        let target = self.target.as_ref().expect("target just created");

        let cam = &input.scene.camera;
        let origin = self.world.as_ref().map_or(glam::IVec3::ZERO, |w| w.origin);
        let eye = cam.position - origin.as_vec3();
        let aspect = target.size.0 as f32 / target.size.1 as f32;
        // wgpu NDC: depth 0..1, Y up (glam's `directx` convention).
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(
            cam.fov_y.to_radians(),
            aspect,
            NEAR,
        );
        let view = glam::camera::rh::view::look_to_mat4(eye, cam.forward(), Vec3::Y);
        let sun = input.scene.sun.direction();
        let frame = FrameUniform {
            view_proj: (proj * view).to_cols_array_2d(),
            sun: [sun.x, sun.y, sun.z, input.scene.sun.intensity.max(0.0)],
        };
        gpu.queue
            .write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(&frame));

        let sky =
            SKY_SRGB.map(|c| srgb_to_linear(c) * f64::from(input.scene.sky.intensity.max(0.0)));
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("aktis preview frame"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("aktis preview pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: sky[0],
                            g: sky[1],
                            b: sky[2],
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &target.depth_view,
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
            if let Some(world) = &self.world {
                pass.set_bind_group(0, &self.bind_group, &[]);
                pass.set_index_buffer(world.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.set_vertex_buffer(1, world.instances.slice(..));
                for (pipeline, batches) in self.pipelines.iter().zip(&world.passes) {
                    pass.set_pipeline(pipeline);
                    for batch in batches {
                        pass.set_vertex_buffer(0, batch.vertices.slice(..));
                        for &(first, quads, instance) in &batch.draws {
                            pass.draw_indexed(0..quads * 6, first as i32, instance..instance + 1);
                        }
                    }
                }
            }
        }
        gpu.queue.submit([encoder.finish()]);
        Ok(())
    }

    fn output(&self) -> Option<EngineOutput> {
        self.target.as_ref().map(|t| EngineOutput {
            view: t.display_view.clone(),
            size: t.size,
            generation: t.generation,
        })
    }
}

fn array_view(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        label: Some("aktis block texture array view"),
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    })
}

fn make_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    frame: &wgpu::Buffer,
    textures: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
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
