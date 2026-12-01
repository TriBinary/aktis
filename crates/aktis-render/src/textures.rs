//! The block texture array on the GPU, shared by every engine: upload, a placeholder for when
//! no world is loaded, and the sampler (nearest texels, linear between mips, repeat).

use aktis_assets::TextureArray;
use wgpu::util::DeviceExt;

use crate::{GpuContext, RenderError};

/// Format of the block texture array (texels are sRGB-encoded, sampling returns linear).
pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// A block texture array on the GPU.
#[derive(Debug, Clone)]
pub struct GpuTextures {
    /// The texture (`TEXTURE_BINDING | COPY_DST`).
    pub texture: wgpu::Texture,
    /// `D2Array` view of all layers and mips.
    pub view: wgpu::TextureView,
    /// Bytes uploaded (all mips).
    pub bytes: u64,
}

/// Format of the LabPBR map arrays (linear data, not colour).
pub const MAP_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Uploads `textures` with all mip levels. Fails with [`RenderError::DeviceLimit`] if it has
/// more layers, or a larger size, than the device allows.
pub fn upload(gpu: &GpuContext, textures: &TextureArray) -> Result<GpuTextures, RenderError> {
    upload_levels(gpu, "aktis block textures", FORMAT, textures, |l| {
        textures.mip_data(l)
    })
}

/// The LabPBR normal (`_n`) and specular (`_s`) arrays of `textures`, if it has any maps
/// ([`TextureArray::has_pbr`]): same layers, size and mips as the albedo array, in
/// [`MAP_FORMAT`].
pub fn upload_pbr(
    gpu: &GpuContext,
    textures: &TextureArray,
) -> Result<Option<(GpuTextures, GpuTextures)>, RenderError> {
    if !textures.has_pbr() {
        return Ok(None);
    }
    let normal = upload_levels(gpu, "aktis normal maps", MAP_FORMAT, textures, |l| {
        textures.normal_mip_data(l).expect("has_pbr")
    })?;
    let specular = upload_levels(gpu, "aktis specular maps", MAP_FORMAT, textures, |l| {
        textures.specular_mip_data(l).expect("has_pbr")
    })?;
    Ok(Some((normal, specular)))
}

/// Creates an array shaped like `textures` (layers, size, mips) and writes `data(level)` into
/// each mip level.
fn upload_levels<'a>(
    gpu: &GpuContext,
    label: &str,
    format: wgpu::TextureFormat,
    textures: &'a TextureArray,
    data: impl Fn(u32) -> &'a [u8],
) -> Result<GpuTextures, RenderError> {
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

    // One write per mip level, all layers at once.
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: textures.size(),
            height: textures.size(),
            depth_or_array_layers: textures.layer_count(),
        },
        mip_level_count: textures.mip_level_count(),
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let mut bytes = 0;
    for level in 0..textures.mip_level_count() {
        let s = (textures.size() >> level).max(1);
        let data = data(level);
        bytes += data.len() as u64;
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
    Ok(GpuTextures {
        view: array_view(&texture),
        texture,
        bytes,
    })
}

/// A 1×1, one-layer map array holding `texel` ([`MAP_FORMAT`]), bound when a world has no
/// LabPBR maps (shaders then use the defaults without sampling it).
pub fn default_map(gpu: &GpuContext, texel: [u8; 4]) -> GpuTextures {
    solid(gpu, "aktis default map", MAP_FORMAT, texel)
}

/// A 1×1 magenta array, bound until a world's textures arrive.
pub fn placeholder(gpu: &GpuContext) -> GpuTextures {
    solid(
        gpu,
        "aktis placeholder textures",
        FORMAT,
        [255, 0, 255, 255],
    )
}

fn solid(
    gpu: &GpuContext,
    label: &str,
    format: wgpu::TextureFormat,
    texel: [u8; 4],
) -> GpuTextures {
    let texture = gpu.device.create_texture_with_data(
        &gpu.queue,
        &wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &texel,
    );
    GpuTextures {
        view: array_view(&texture),
        texture,
        bytes: 0,
    }
}

/// Sampler for block textures: nearest texels (crisp pixels), linear between mips, repeat.
pub fn sampler(device: &wgpu::Device) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("aktis block sampler"),
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        mag_filter: wgpu::FilterMode::Nearest,
        min_filter: wgpu::FilterMode::Nearest,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        ..Default::default()
    })
}

fn array_view(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        label: Some("aktis block texture array view"),
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    })
}
