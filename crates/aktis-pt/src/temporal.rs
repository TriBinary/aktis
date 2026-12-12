//! Temporal denoising (M20 task 5, ADR 0045): blends each denoised animation frame with the
//! previous blended one, reprojected with the camera's motion, to calm the frame-to-frame
//! flicker OIDN leaves (it denoises each frame on its own). Behaviour:
//! `docs/subsystems/path-tracer.md` → "Temporal denoising".
//!
//! The pass (`shaders/temporal.wgsl`) runs on the GPU over images handed in from the CPU (the
//! denoiser's output and the frame's features), so it works with any caller that has them:
//! the render jobs feed it frame after frame and reset it at gaps.

use aktis_render::camera::CameraRig;
use aktis_render::{GpuContext, RenderError, readback};
use aktis_scene::Camera;
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;

/// Weight of the current frame in the blend (α); the history keeps the rest.
pub const ALPHA: f32 = 0.2;
/// Largest depth difference, as a share of the expected depth (plus 0.05 blocks), for the
/// history to count as the same surface.
pub const DEPTH_TOLERANCE: f32 = 0.05;
/// Least cosine between the current and the history normal.
pub const NORMAL_COSINE: f32 = 0.9;
/// Largest albedo difference per channel. Loose on purpose: at a few samples per pixel the
/// mean albedo of a textured pixel moves by a lot from frame to frame (0.1 rejected most of
/// a test floor's history); depth and normal catch new surfaces.
pub const ALBEDO_TOLERANCE: f32 = 0.3;

const WORKGROUP: u32 = 8;

/// One frame for [`TemporalDenoiser::blend`]: the images are per pixel, rows top to bottom.
#[derive(Debug, Clone, Copy)]
pub struct TemporalFrame<'a> {
    /// Image size in pixels.
    pub size: (u32, u32),
    /// The denoised colour (any linear RGBA; the jobs pass premultiplied radiance × 2^EV).
    pub color: &'a [[f32; 4]],
    /// Mean first-hit albedo ([`crate::Features::albedo`]).
    pub albedo: &'a [[f32; 3]],
    /// Mean first-hit normal ([`crate::Features::normal`]).
    pub normal: &'a [[f32; 3]],
    /// Mean first-hit depth ([`crate::PathTracer::read_depth`]; [`crate::passes::NO_DEPTH`]
    /// where nothing was hit).
    pub depth: &'a [f32],
    /// The camera the frame was traced with.
    pub camera: &'a Camera,
}

impl TemporalFrame<'_> {
    fn pixels(&self) -> usize {
        self.size.0 as usize * self.size.1 as usize
    }

    fn check(&self) -> Result<(), RenderError> {
        let n = self.pixels();
        if self.color.len() != n
            || self.albedo.len() != n
            || self.normal.len() != n
            || self.depth.len() != n
        {
            return Err(RenderError::MissingInput(
                "temporal denoising: an image of another size",
            ));
        }
        Ok(())
    }

    /// Two `vec4`s per pixel: (albedo, depth), (normal, 0).
    fn guide(&self) -> Vec<[f32; 4]> {
        self.albedo
            .iter()
            .zip(self.normal)
            .zip(self.depth)
            .flat_map(|((a, n), &d)| [[a[0], a[1], a[2], d], [n[0], n[1], n[2], 0.0]])
            .collect()
    }
}

/// Uniform block, matches `Temporal` in `temporal.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniform {
    size: [u32; 4],
    params: [f32; 4],
    inv_view_proj: [[f32; 4]; 4],
    eye: [f32; 4],
    prev_view_proj: [[f32; 4]; 4],
    prev_eye: [f32; 4],
    prev_forward: [f32; 4],
}

/// The uniform for blending a frame seen through `camera` with a history seen through
/// `prev`, both at `size`; `None` when there's no history to use (a projection other than
/// perspective or orthographic on either side). Positions are relative to the current eye's
/// block, so the matrices keep their precision far from the world's origin.
fn uniform(camera: &Camera, prev: Option<&Camera>, size: (u32, u32)) -> Uniform {
    let raster = |c: &Camera| c.projection.is_raster();
    let origin = camera.position.floor().as_ivec3();
    let rig = CameraRig::new(camera, origin, size);
    let history = prev.filter(|p| raster(p) && raster(camera));
    let (prev_vp, prev_eye, prev_forward) = match history {
        Some(p) => {
            let r = CameraRig::new(p, origin, size);
            (
                r.view_proj(),
                r.eye.extend(f32::from(u8::from(r.ortho_height.is_some()))),
                r.forward,
            )
        }
        None => (Mat4::IDENTITY, Vec3::ZERO.extend(0.0), Vec3::Z),
    };
    Uniform {
        size: [
            size.0,
            size.1,
            u32::from(history.is_some()),
            u32::from(rig.ortho_height.is_some()),
        ],
        params: [ALPHA, DEPTH_TOLERANCE, NORMAL_COSINE, ALBEDO_TOLERANCE],
        inv_view_proj: rig.view_proj().inverse().to_cols_array_2d(),
        eye: rig.eye.extend(0.0).to_array(),
        prev_view_proj: prev_vp.to_cols_array_2d(),
        prev_eye: prev_eye.to_array(),
        prev_forward: prev_forward.extend(0.0).to_array(),
    }
}

/// The last blended frame, kept on the GPU.
struct History {
    size: (u32, u32),
    camera: Camera,
    color: wgpu::Buffer,
    guide: wgpu::Buffer,
}

/// Blends frames one after the other with the last blended frame (see the module docs).
pub struct TemporalDenoiser {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    history: Option<History>,
}

impl TemporalDenoiser {
    /// Builds the pass.
    pub fn new(gpu: &GpuContext) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("aktis temporal denoise shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/temporal.wgsl").into()),
        });
        let storage = |binding: u32, read_only: bool| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("aktis temporal denoise layout"),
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
                storage(1, true),
                storage(2, true),
                storage(3, true),
                storage(4, true),
                storage(5, false),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("aktis temporal denoise pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("aktis temporal denoise pipeline"),
            layout: Some(&pipeline_layout),
            module: &shader,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self {
            pipeline,
            layout,
            history: None,
        }
    }

    /// Forgets the history: the next frame passes unchanged (a gap in the frames, a new
    /// job).
    pub fn reset(&mut self) {
        self.history = None;
    }

    /// Whether a history is kept.
    pub fn has_history(&self) -> bool {
        self.history.is_some()
    }

    /// Blends `frame` with the history and returns the result, which becomes the history.
    /// Without a history, of another size, or with a projection other than perspective or
    /// orthographic, the frame's colour comes back unchanged. Blocks until the GPU is done.
    pub fn blend(
        &mut self,
        gpu: &GpuContext,
        frame: &TemporalFrame<'_>,
    ) -> Result<Vec<[f32; 4]>, RenderError> {
        frame.check()?;
        let size = (frame.size.0.max(1), frame.size.1.max(1));
        let prev = self.history.as_ref().filter(|h| h.size == size);
        let u = uniform(frame.camera, prev.map(|h| &h.camera), size);
        let device = &gpu.device;
        let init = |label: &str, contents: &[u8], usage: wgpu::BufferUsages| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage,
            })
        };
        let storage = wgpu::BufferUsages::STORAGE;
        let uniform_buffer = init(
            "aktis temporal uniform",
            bytemuck::bytes_of(&u),
            wgpu::BufferUsages::UNIFORM,
        );
        let current = init(
            "aktis temporal current",
            bytemuck::cast_slice(frame.color),
            storage,
        );
        let guide = init(
            "aktis temporal guide",
            bytemuck::cast_slice(&frame.guide()),
            storage,
        );
        let blended = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("aktis temporal blended"),
            size: (frame.pixels() * 16) as u64,
            usage: storage | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        // Without a history the shader reads none: bind the current images in its place.
        let (history, history_guide) = match prev {
            Some(h) => (&h.color, &h.guide),
            None => (&current, &guide),
        };
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("aktis temporal bind group"),
            layout: &self.layout,
            entries: &[
                (0, &uniform_buffer),
                (1, &current),
                (2, &guide),
                (3, history),
                (4, history_guide),
                (5, &blended),
            ]
            .map(|(binding, buffer)| wgpu::BindGroupEntry {
                binding,
                resource: buffer.as_entire_binding(),
            }),
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("aktis temporal denoise"),
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("aktis temporal denoise"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.dispatch_workgroups(size.0.div_ceil(WORKGROUP), size.1.div_ceil(WORKGROUP), 1);
        }
        gpu.queue.submit([encoder.finish()]);
        let out: Vec<[f32; 4]> =
            bytemuck::cast_slice(&readback::read_buffer(gpu, &blended)?).to_vec();
        self.history = Some(History {
            size,
            camera: frame.camera.clone(),
            color: blended,
            guide,
        });
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aktis_scene::Projection;

    fn camera() -> Camera {
        Camera {
            position: Vec3::new(10_000.5, 70.0, -20_000.5),
            ..Camera::default()
        }
    }

    #[test]
    fn a_history_needs_raster_projections_on_both_sides() {
        let c = camera();
        assert_eq!(uniform(&c, None, (8, 8)).size[2], 0);
        assert_eq!(uniform(&c, Some(&c), (8, 8)).size[2], 1);
        let mut fish = c.clone();
        fish.projection = Projection::Fisheye;
        assert_eq!(uniform(&c, Some(&fish), (8, 8)).size[2], 0);
        assert_eq!(uniform(&fish, Some(&c), (8, 8)).size[2], 0);
        let mut ortho = c.clone();
        ortho.projection = Projection::Orthographic;
        let u = uniform(&ortho, Some(&c), (8, 8));
        assert_eq!((u.size[2], u.size[3], u.prev_eye[3]), (1, 1, 0.0));
    }

    #[test]
    fn positions_are_near_the_eye_and_a_still_camera_maps_pixels_to_themselves() {
        let c = camera();
        let u = uniform(&c, Some(&c), (64, 32));
        assert!(Vec3::from_slice(&u.eye[..3]).length() < 2.0);
        // A point unprojected from the current clip space and projected with the previous
        // (same) camera lands where it started.
        let inv = Mat4::from_cols_array_2d(&u.inv_view_proj);
        let prev = Mat4::from_cols_array_2d(&u.prev_view_proj);
        let p = inv * glam::Vec4::new(0.3, -0.4, 0.25, 1.0);
        let back = prev * (p / p.w);
        assert!((back.truncate() / back.w - Vec3::new(0.3, -0.4, 0.25)).length() < 1e-4);
    }

    #[test]
    fn the_uniform_matches_the_shader_layout() {
        // 16-byte aligned, and the size of `Temporal` in temporal.wgsl: two vec4s, a
        // mat4, a vec4, a mat4, two vec4s.
        assert_eq!(std::mem::size_of::<Uniform>(), 16 * (2 + 4 + 1 + 4 + 2));
    }

    #[test]
    fn the_guide_packs_albedo_depth_and_normal() {
        let c = camera();
        let f = TemporalFrame {
            size: (1, 1),
            color: &[[0.0; 4]],
            albedo: &[[0.1, 0.2, 0.3]],
            normal: &[[0.0, 1.0, 0.0]],
            depth: &[7.0],
            camera: &c,
        };
        assert_eq!(f.guide(), [[0.1, 0.2, 0.3, 7.0], [0.0, 1.0, 0.0, 0.0]]);
        let bad = TemporalFrame { depth: &[], ..f };
        assert!(bad.check().is_err());
    }
}
