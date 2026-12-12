//! The preview's sky background (M12): the scene's sky drawn behind the world as a
//! full-screen triangle (`shaders/sky_background.wgsl`) that samples a world
//! equirectangular map baked on the CPU from [`SkyModel`]. The Preetham sky isn't drawn
//! this way: the preview keeps its flat clear colour for it, as before M12. The cloud
//! layer (task 8) is drawn in the same pass, over the sky (also over the flat colour), as
//! flat-shaded boxes behind the world.

use std::sync::Arc;

use aktis_assets::CloudMap;
use aktis_scene::{Scene, SkyKind};
use glam::{IVec3, Mat4, Vec3};

use super::clouds::{CLOUD_ALPHA, CloudLayer};
use super::{SkyCache, SkyModel, bake_equirect, upload_rgb};
use crate::GpuContext;

/// Size of the baked background map.
pub const BACKGROUND_SIZE: (u32, u32) = (256, 128);

/// The background's shader: the shared tonemappers ([`crate::tonemap::TONEMAP_WGSL`])
/// followed by `sky_background.wgsl`.
pub(crate) fn background_source() -> String {
    format!(
        "{}\n{}",
        crate::tonemap::TONEMAP_WGSL,
        include_str!("../../shaders/sky_background.wgsl")
    )
}

/// Uniform block, matches `Background` in `sky_background.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BackgroundUniform {
    inv_view_proj: [[f32; 4]; 4],
    params: [f32; 4],
    eye: [f32; 4],
    flat: [f32; 4],
    sun: [f32; 4],
    clouds: [f32; 4],
    cloud_grid: [f32; 4],
}

/// What the baked map shows: everything the sky's radiance depends on.
#[derive(Debug, Clone, PartialEq)]
struct Key {
    kind: SkyKind,
    sun: Vec3,
    turbidity: f32,
    intensity: f32,
    seen: f32,
    /// The sky map's id (solid, gradient and image skies).
    map: Option<u64>,
    /// World → map frame (image skies).
    rotation: [f32; 9],
    /// The night glow (M12 task 10).
    glow: Vec3,
}

/// Pipeline, uniform and the baked map.
pub(crate) struct SkyBackground {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
    cache: SkyCache,
    /// The baked map and what it shows.
    baked: Option<(wgpu::TextureView, Key)>,
    /// Bound for the flat Preetham colour (the map isn't read then).
    no_map: wgpu::TextureView,
    /// The cloud map, its texture (`R8Unorm`; 1×1 clear without one) and generation.
    clouds: (Option<Arc<CloudMap>>, wgpu::TextureView, u64),
    /// The bind group and (map key, cloud generation) it binds.
    bind_group: Option<(wgpu::BindGroup, Option<Key>, u64)>,
}

/// An `R8Unorm` texture of `map`'s cells.
fn cloud_view(gpu: &GpuContext, map: &CloudMap) -> wgpu::TextureView {
    use wgpu::util::DeviceExt;
    gpu.device
        .create_texture_with_data(
            &gpu.queue,
            &wgpu::TextureDescriptor {
                label: Some("aktis sky background clouds"),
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
        )
        .create_view(&wgpu::TextureViewDescriptor::default())
}

impl SkyBackground {
    pub(crate) fn new(
        gpu: &GpuContext,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
    ) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("aktis sky background shader"),
            source: wgpu::ShaderSource::Wgsl(background_source().into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("aktis sky background layout"),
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
                        view_dimension: wgpu::TextureViewDimension::D2,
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
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("aktis sky background pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("aktis sky background"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth_format,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("aktis sky background uniform"),
            size: std::mem::size_of::<BackgroundUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Repeat round the horizon (the map's left and right edges meet), clamp at the poles.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("aktis sky background sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let (_texture, no_map) =
            upload_rgb(gpu, "aktis sky background (no map)", (1, 1), &[Vec3::ZERO]);
        Self {
            pipeline,
            layout,
            uniform,
            sampler,
            cache: SkyCache::default(),
            baked: None,
            no_map,
            clouds: (None, cloud_view(gpu, &CloudMap::default()), 0),
            bind_group: None,
        }
    }

    /// Sets the cloud map (see the path tracer's `set_cloud_map`); without one the preview
    /// draws no clouds.
    pub(crate) fn set_clouds(&mut self, gpu: &GpuContext, map: Option<Arc<CloudMap>>) {
        let view = cloud_view(gpu, map.as_deref().unwrap_or(&CloudMap::default()));
        self.clouds = (map, view, self.clouds.2 + 1);
    }

    /// Bakes the map if the sky changed and writes the uniform; returns whether the
    /// background should be drawn: for every sky but Preetham (which the preview shows as
    /// its flat clear colour `flat`), and for any sky when the clouds are on. `eye`: the
    /// camera's mesh-relative position; `origin`: the mesh origin.
    pub(crate) fn prepare(
        &mut self,
        gpu: &GpuContext,
        scene: &Scene,
        view_proj: Mat4,
        eye: Vec3,
        origin: IVec3,
        flat: [f32; 3],
    ) -> bool {
        let layer = self
            .clouds
            .0
            .as_ref()
            .and_then(|map| CloudLayer::new(&scene.clouds, map.size, origin));
        let model = (scene.sky.model != SkyKind::Preetham)
            .then(|| SkyModel::with_cache(scene, &mut self.cache))
            // An image sky still loading shows as Preetham: the flat colour.
            .filter(|m| m.kind != SkyKind::Preetham);
        if model.is_none() && layer.is_none() {
            return false;
        }
        let key = model.as_ref().map(|model| Key {
            map: model.env.as_ref().map(|m| m.id),
            rotation: model.rotation.to_cols_array(),
            kind: model.kind,
            sun: scene.sun.direction(),
            turbidity: scene.sky.turbidity,
            intensity: scene.sky.intensity,
            seen: scene.sky.seen_intensity,
            glow: model.night_glow,
        });
        if let (Some(model), Some(key)) = (&model, &key)
            && self.baked.as_ref().is_none_or(|(_, k)| k != key)
        {
            let texels: Vec<Vec3> = bake_equirect(model, BACKGROUND_SIZE)
                .into_iter()
                .map(|l| l * model.sky_seen)
                .collect();
            let (_texture, view) =
                upload_rgb(gpu, "aktis sky background map", BACKGROUND_SIZE, &texels);
            self.baked = Some((view, key.clone()));
        }
        let bound = (key.clone(), self.clouds.2);
        if self
            .bind_group
            .as_ref()
            .is_none_or(|(_, k, c)| (k.clone(), *c) != bound)
        {
            let map = match (&key, &self.baked) {
                (Some(_), Some((view, _))) => view,
                _ => &self.no_map,
            };
            let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("aktis sky background"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(map),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&self.clouds.1),
                    },
                ],
            });
            self.bind_group = Some((bind_group, bound.0, bound.1));
        }
        let sun = scene.sun.direction();
        let uniform = BackgroundUniform {
            inv_view_proj: view_proj.inverse().to_cols_array_2d(),
            params: [
                scene.camera.exposure.exp2(),
                scene.post.tonemapper.code() as f32,
                0.0,
                0.0,
            ],
            eye: eye
                .extend(if model.is_some() { 0.0 } else { 1.0 })
                .to_array(),
            flat: [flat[0], flat[1], flat[2], 0.0],
            sun: sun.extend(scene.sun.intensity.max(0.0)).to_array(),
            clouds: layer.map_or([0.0; 4], |c| [c.bottom, c.thickness, c.cell, 1.0]),
            cloud_grid: layer.map_or([0.0; 4], |c| [c.corner.x, c.corner.y, c.range, CLOUD_ALPHA]),
        };
        gpu.queue
            .write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        true
    }

    /// Sets the image sky's map (see [`super::SkyCache::set_image`]).
    pub(crate) fn set_image(&mut self, map: Option<std::sync::Arc<super::EnvMap>>) {
        self.cache.set_image(map);
    }

    /// Draws the background (after [`Self::prepare`] returned true).
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if let Some((bind_group, _, _)) = &self.bind_group {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}
