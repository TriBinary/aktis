//! Camera-path overlay drawn by the preview (M7 task 6): the evaluated camera path as a
//! 1-pixel line strip and a square dot at each position key, depth-tested against the
//! world and drawn after it. Never part of the path tracer's or the shader packs' images.
//! Design: `docs/subsystems/animation.md` → "Path overlay".

use glam::{IVec3, Vec3};
use wgpu::util::DeviceExt;

use crate::GpuContext;

/// Dot size in pixels.
pub const DOT_PIXELS: f32 = 7.0;
/// Linear colour of the line and of key dots (a warm yellow, like the timeline's keys).
pub const LINE_COLOR: [f32; 3] = [1.0, 0.65, 0.05];
/// Linear colour of the highlighted key (the playhead's blue).
pub const HIGHLIGHT_COLOR: [f32; 3] = [0.1, 0.35, 1.0];

/// What the overlay shows, in world coordinates (blocks).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PathOverlay {
    /// The path, one point per frame, drawn as a line strip (fewer than 2 = no line).
    pub points: Vec<Vec3>,
    /// Position keys, drawn as dots.
    pub keys: Vec<Vec3>,
    /// Index into `keys` drawn in [`HIGHLIGHT_COLOR`] (the key at the playhead).
    pub highlight: Option<usize>,
}

/// Uniform block, matches `Overlay` in `path_overlay.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct OverlayUniform {
    view_proj: [[f32; 4]; 4],
    viewport: [f32; 4],
    line_color: [f32; 4],
}

/// Dot instance, matches the `vs_dot` inputs.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct DotInstance {
    pos: [f32; 3],
    color: [f32; 4],
}

/// Uploaded overlay geometry.
struct Uploaded {
    /// What was uploaded, and relative to which mesh origin.
    source: PathOverlay,
    origin: IVec3,
    line: Option<(wgpu::Buffer, u32)>,
    dots: Option<(wgpu::Buffer, u32)>,
}

/// Pipelines and buffers for the overlay.
pub(crate) struct OverlayRenderer {
    line_pipeline: wgpu::RenderPipeline,
    dot_pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    /// The overlay to draw, as set by the app.
    wanted: Option<PathOverlay>,
    uploaded: Option<Uploaded>,
}

impl OverlayRenderer {
    pub(crate) fn new(
        gpu: &GpuContext,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
    ) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("aktis path overlay shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/path_overlay.wgsl").into()),
        });
        let layout_entries = [wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }];
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("aktis path overlay bind group layout"),
            entries: &layout_entries,
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("aktis path overlay pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("aktis path overlay uniform"),
            size: std::mem::size_of::<OverlayUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("aktis path overlay bind group"),
            layout: &bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });

        let line_attrs = wgpu::vertex_attr_array![0 => Float32x3];
        let dot_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4];
        let pipeline = |label: &str,
                        vs: &str,
                        fs: &str,
                        topology: wgpu::PrimitiveTopology,
                        buffer: wgpu::VertexBufferLayout<'_>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: &[Some(buffer)],
                },
                primitive: wgpu::PrimitiveState {
                    topology,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: depth_format,
                    depth_write_enabled: Some(false),
                    // Reverse-Z, like the preview: hidden where a block is in front.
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
                        format: color_format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let line_pipeline = pipeline(
            "aktis path overlay line",
            "vs_line",
            "fs_line",
            wgpu::PrimitiveTopology::LineStrip,
            wgpu::VertexBufferLayout {
                array_stride: 12,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &line_attrs,
            },
        );
        let dot_pipeline = pipeline(
            "aktis path overlay dots",
            "vs_dot",
            "fs_dot",
            wgpu::PrimitiveTopology::TriangleList,
            wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<DotInstance>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &dot_attrs,
            },
        );
        Self {
            line_pipeline,
            dot_pipeline,
            uniform,
            bind_group,
            wanted: None,
            uploaded: None,
        }
    }

    pub(crate) fn set(&mut self, overlay: Option<PathOverlay>) {
        self.wanted = overlay;
    }

    pub(crate) fn get(&self) -> Option<&PathOverlay> {
        self.wanted.as_ref()
    }

    /// Uploads the wanted overlay if it (or the mesh origin) changed and writes the uniform.
    /// Returns whether there is anything to draw.
    pub(crate) fn prepare(
        &mut self,
        gpu: &GpuContext,
        origin: IVec3,
        view_proj: glam::Mat4,
        size: (u32, u32),
    ) -> bool {
        let Some(wanted) = &self.wanted else {
            self.uploaded = None;
            return false;
        };
        let current = self
            .uploaded
            .as_ref()
            .is_some_and(|u| u.origin == origin && u.source == *wanted);
        if !current {
            let local = |p: Vec3| (p - origin.as_vec3()).to_array();
            let line = (wanted.points.len() >= 2).then(|| {
                let points: Vec<[f32; 3]> = wanted.points.iter().map(|&p| local(p)).collect();
                let buffer = gpu
                    .device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("aktis path overlay line"),
                        contents: bytemuck::cast_slice(&points),
                        usage: wgpu::BufferUsages::VERTEX,
                    });
                (buffer, points.len() as u32)
            });
            let dots = (!wanted.keys.is_empty()).then(|| {
                let dots: Vec<DotInstance> = wanted
                    .keys
                    .iter()
                    .enumerate()
                    .map(|(i, &p)| {
                        let c = if wanted.highlight == Some(i) {
                            HIGHLIGHT_COLOR
                        } else {
                            LINE_COLOR
                        };
                        DotInstance {
                            pos: local(p),
                            color: [c[0], c[1], c[2], 1.0],
                        }
                    })
                    .collect();
                let buffer = gpu
                    .device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("aktis path overlay dots"),
                        contents: bytemuck::cast_slice(&dots),
                        usage: wgpu::BufferUsages::VERTEX,
                    });
                (buffer, dots.len() as u32)
            });
            self.uploaded = Some(Uploaded {
                source: wanted.clone(),
                origin,
                line,
                dots,
            });
        }
        let uniform = OverlayUniform {
            view_proj: view_proj.to_cols_array_2d(),
            viewport: [size.0 as f32, size.1 as f32, DOT_PIXELS, 0.0],
            line_color: [LINE_COLOR[0], LINE_COLOR[1], LINE_COLOR[2], 1.0],
        };
        gpu.queue
            .write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        let up = self.uploaded.as_ref().expect("just uploaded");
        up.line.is_some() || up.dots.is_some()
    }

    /// Records the draws (after [`Self::prepare`] returned true).
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let Some(up) = &self.uploaded else { return };
        pass.set_bind_group(0, &self.bind_group, &[]);
        if let Some((buffer, count)) = &up.line {
            pass.set_pipeline(&self.line_pipeline);
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..*count, 0..1);
        }
        if let Some((buffer, count)) = &up.dots {
            pass.set_pipeline(&self.dot_pipeline);
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..6, 0..*count);
        }
    }
}
