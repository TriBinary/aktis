//! Wide projections in the preview: the preview draws six square 90° views round the eye
//! ([`CameraRig::cube_face`]) into a six-layer texture, then a full-screen pass looks each
//! output pixel's direction up in them ([`crate::camera::cube_lookup`], mirrored by
//! `cube_remap.wgsl`). The VR projections show without their eye offset.

use crate::camera::{CameraRig, cube_tan_half};
use crate::{GpuContext, RenderError};
use aktis_scene::Projection;
use wgpu::util::DeviceExt;

/// Smallest and largest side of a cube face, in pixels.
const SIDE_RANGE: (u32, u32) = (64, 2048);

/// Side of the cube faces for an output of `size` pixels: half its longer side (a 90° face
/// then has about the output's detail), within 64–2048 and `max_dim`.
pub fn cube_side(size: (u32, u32), max_dim: u32) -> u32 {
    (size.0.max(size.1) / 2).clamp(SIDE_RANGE.0, SIDE_RANGE.1.min(max_dim.max(SIDE_RANGE.0)))
}

/// Uniform block, matches `Remap` in `cube_remap.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct RemapUniform {
    params: [f32; 4],
    size: [f32; 4],
}

/// The six face textures of one side.
pub struct Faces {
    /// Side in pixels.
    pub side: u32,
    /// One render-target view per face, in [`crate::camera::CUBE_FACES`] order.
    pub layers: Vec<wgpu::TextureView>,
    /// Depth for drawing one face.
    pub depth: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
}

/// The cube's textures and the remap pass.
pub struct CubeView {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
    faces: Option<Faces>,
}

impl CubeView {
    /// Creates the remap pipeline writing `color` with no depth.
    pub fn new(gpu: &GpuContext, color: wgpu::TextureFormat) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("aktis cube remap shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/cube_remap.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("aktis cube remap layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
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
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("aktis cube remap pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("aktis cube remap"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("aktis cube remap uniform"),
            contents: bytemuck::bytes_of(&RemapUniform {
                params: [0.0; 4],
                size: [0.0; 4],
            }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("aktis cube remap sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            pipeline,
            layout,
            uniform,
            sampler,
            faces: None,
        }
    }

    /// The face textures, `side` pixels wide, in `color` with `depth` (made on first use and
    /// when the side changes).
    pub fn faces(
        &mut self,
        gpu: &GpuContext,
        side: u32,
        color: wgpu::TextureFormat,
        depth: wgpu::TextureFormat,
    ) -> &Faces {
        if self.faces.as_ref().is_none_or(|f| f.side != side) {
            self.faces = Some(self.make_faces(gpu, side, color, depth));
        }
        self.faces.as_ref().expect("just made")
    }

    fn make_faces(
        &self,
        gpu: &GpuContext,
        side: u32,
        color: wgpu::TextureFormat,
        depth: wgpu::TextureFormat,
    ) -> Faces {
        let device = &gpu.device;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("aktis cube faces"),
            size: wgpu::Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: 6,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: color,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let layers = (0..6)
            .map(|layer| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    label: Some("aktis cube face"),
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: layer,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let array = texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("aktis cube faces view"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let depth = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("aktis cube face depth"),
                size: wgpu::Extent3d {
                    width: side,
                    height: side,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: depth,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("aktis cube remap bind group"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&array),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        Faces {
            side,
            layers,
            depth,
            bind_group,
        }
    }

    /// Draws `rig`'s wide projection into `target` from the faces drawn last; `transparent`
    /// leaves what the image doesn't show (a fisheye's corners) at alpha 0.
    pub fn remap(
        &self,
        gpu: &GpuContext,
        rig: &CameraRig,
        transparent: bool,
        target: &wgpu::TextureView,
    ) -> Result<(), RenderError> {
        let Some(faces) = &self.faces else {
            return Ok(());
        };
        let uniform = RemapUniform {
            params: [
                projection_kind(rig.projection),
                rig.fov,
                rig.aspect,
                f32::from(u8::from(transparent)),
            ],
            size: [
                rig.size.0 as f32,
                rig.size.1 as f32,
                cube_tan_half(faces.side),
                rig.slot_tan_half(),
            ],
        };
        gpu.queue
            .write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("aktis cube remap"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("aktis cube remap pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &faces.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        gpu.queue.submit([encoder.finish()]);
        Ok(())
    }
}

/// The remap shader's number for a projection (the path tracer's numbering).
fn projection_kind(projection: Projection) -> f32 {
    match projection {
        Projection::Perspective => 0.0,
        Projection::Orthographic => 1.0,
        Projection::Fisheye => 2.0,
        Projection::Stereographic => 3.0,
        Projection::Equirectangular => 4.0,
        Projection::PanoramicSlot => 5.0,
        Projection::OdsLeft => 6.0,
        Projection::OdsRight => 7.0,
        Projection::OdsStacked => 8.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn face_side_follows_the_output_within_limits() {
        assert_eq!(cube_side((1600, 900), 8192), 800);
        assert_eq!(cube_side((40, 30), 8192), 64);
        assert_eq!(cube_side((10_000, 5_000), 8192), 2048);
        assert_eq!(cube_side((10_000, 5_000), 1024), 1024);
    }
}
