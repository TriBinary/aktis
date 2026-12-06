//! The block texture array on the GPU, shared by every engine: upload, a placeholder for when
//! no world is loaded, the sampler (nearest texels, linear between mips, repeat), and
//! animated textures (M20 task 2): [`TextureAnimator`] finds the layers whose frame changed
//! and [`write_layer`] rewrites one layer's mips.

use std::sync::Arc;

use aktis_assets::{FrameState, TextureAnimations, TextureArray, TextureMap};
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

/// Tracks which frame each animated layer shows (M20 task 2). Starts at tick 0, the frames
/// the uploaded array already holds, so nothing is written until the clock moves on.
#[derive(Debug, Clone, Default)]
pub struct TextureAnimator {
    anims: Arc<TextureAnimations>,
    shown: Vec<FrameState>,
    tick: u64,
}

impl TextureAnimator {
    /// An animator for the array whose animations are `anims`.
    pub fn new(anims: Arc<TextureAnimations>) -> Self {
        let shown = (0..anims.len()).map(|i| anims.state(i, 0)).collect();
        Self {
            anims,
            shown,
            tick: 0,
        }
    }

    /// The animations.
    pub fn animations(&self) -> &TextureAnimations {
        &self.anims
    }

    /// Moves to `time` seconds (see [`aktis_assets::tick_at`]) and returns the animations
    /// whose frame changed, with their new state. Only animations whose map `wanted` accepts
    /// are tracked (an engine that ignores LabPBR maps skips them).
    pub fn advance(
        &mut self,
        time: f64,
        wanted: impl Fn(TextureMap) -> bool,
    ) -> Vec<(usize, FrameState)> {
        let tick = aktis_assets::tick_at(time);
        if tick == self.tick || self.anims.is_empty() {
            return Vec::new();
        }
        self.tick = tick;
        let mut changed = Vec::new();
        for (i, shown) in self.shown.iter_mut().enumerate() {
            if !wanted(self.anims.target(i).1) {
                continue;
            }
            let state = self.anims.state(i, tick);
            if state != *shown {
                *shown = state;
                changed.push((i, state));
            }
        }
        changed
    }

    /// Writes the frames that changed by `time` into the arrays: `albedo`, and `normal` and
    /// `specular` when given (an engine without them passes `None`, and their animations are
    /// skipped). Returns whether anything was written.
    pub fn update(
        &mut self,
        gpu: &GpuContext,
        time: f64,
        albedo: &wgpu::Texture,
        normal: Option<&wgpu::Texture>,
        specular: Option<&wgpu::Texture>,
    ) -> bool {
        let target = |map| match map {
            TextureMap::Albedo => Some(albedo),
            TextureMap::Normal => normal,
            TextureMap::Specular => specular,
        };
        let changed = self.advance(time, |m| target(m).is_some());
        for &(i, state) in &changed {
            let (layer, map) = self.anims.target(i);
            if let Some(texture) = target(map) {
                write_layer(gpu, texture, layer, self.anims.size(), |level| {
                    self.anims.texels(i, state, level)
                });
            }
        }
        !changed.is_empty()
    }
}

/// Writes one layer of an array texture whose layers are `size` px, all its mip levels,
/// from `data(level)` (`(size >> level)²` RGBA8 texels).
pub fn write_layer<'a>(
    gpu: &GpuContext,
    texture: &wgpu::Texture,
    layer: u32,
    size: u32,
    data: impl Fn(u32) -> std::borrow::Cow<'a, [u8]>,
) {
    for level in 0..texture.mip_level_count() {
        let s = (size >> level).max(1);
        let texels = data(level);
        if texels.len() < (4 * s * s) as usize {
            continue;
        }
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: level,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            &texels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * s),
                rows_per_image: Some(s),
            },
            wgpu::Extent3d {
                width: s,
                height: s,
                depth_or_array_layers: 1,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aktis_assets::{AssetSource, AssetStack, ResourceLocation};

    /// A handmade pack with a 3-frame strip (`frametime` 2) and a still texture.
    fn array() -> (TextureArray, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("aktis-anim-{}", std::process::id()));
        let dir = root.join("assets/minecraft/textures/block");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(root.join("pack.mcmeta"), r#"{"pack":{"description":""}}"#).unwrap();
        image::RgbaImage::from_fn(16, 48, |_, y| {
            image::Rgba([(y / 16) as u8 * 100, 0, 0, 255])
        })
        .save(dir.join("glow.png"))
        .unwrap();
        std::fs::write(
            dir.join("glow.png.mcmeta"),
            r#"{"animation":{"frametime":2}}"#,
        )
        .unwrap();
        image::RgbaImage::from_pixel(16, 16, image::Rgba([1, 2, 3, 255]))
            .save(dir.join("still.png"))
            .unwrap();
        let mut stack = AssetStack::new();
        stack.push(AssetSource::ResourcePack(root.clone())).unwrap();
        let locs = ["block/glow", "block/still"].map(|s| ResourceLocation::parse(s).unwrap());
        (TextureArray::build(&stack, locs), root)
    }

    #[test]
    fn the_animator_reports_only_changed_frames() {
        let (array, root) = array();
        let mut a = TextureAnimator::new(array.animations().clone());
        assert_eq!(a.animations().len(), 1, "only the strip animates");
        let all = |_| true;
        // Tick 0 is what the upload holds; 0.05 s is tick 1, still frame 0.
        assert!(a.advance(0.0, all).is_empty());
        assert!(a.advance(0.05, all).is_empty());
        // Tick 2: frame 1.
        let changed = a.advance(0.1, all);
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].1.frame, 1);
        // Same tick again: nothing; back to the start: frame 0 again.
        assert!(a.advance(0.1, all).is_empty());
        assert_eq!(a.advance(0.0, all)[0].1.frame, 0);
        // An engine that wants no albedo sees nothing.
        assert!(a.advance(0.1, |m| m != TextureMap::Albedo).is_empty());
        // No animations: never anything.
        assert!(TextureAnimator::default().advance(5.0, all).is_empty());
        let _ = std::fs::remove_dir_all(root);
    }
}
