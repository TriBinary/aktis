//! Textures the engine provides besides the render targets: the atlas, the lightmap,
//! `noisetex`, shadow-map stand-ins, defaults; and the samplers.

use aktis_render::GpuContext;

use super::custom::CustomTextures;
use crate::atlas::AtlasTextures;

/// A 2D texture with its view.
#[derive(Debug)]
pub struct Tex {
    /// The texture.
    pub texture: wgpu::Texture,
    /// A default view.
    pub view: wgpu::TextureView,
}

/// Creates a 2D texture from RGBA8 (or other 4-byte) texels, one mip.
pub fn texture_from_texels(
    gpu: &GpuContext,
    label: &str,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    texels: &[u8],
) -> Tex {
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    gpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        texels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * size.0),
            rows_per_image: Some(size.1),
        },
        wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
    );
    let view = texture.create_view(&Default::default());
    Tex { texture, view }
}

/// Creates a 1D, 2D or 3D texture from tightly packed texels (`bpp` bytes each), one mip.
pub fn texture_with(
    gpu: &GpuContext,
    label: &str,
    format: wgpu::TextureFormat,
    dimension: wgpu::TextureDimension,
    size: [u32; 3],
    texels: &[u8],
    bpp: usize,
) -> Tex {
    let extent = wgpu::Extent3d {
        width: size[0],
        height: size[1],
        depth_or_array_layers: size[2],
    };
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    gpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        texels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(bpp as u32 * size[0]),
            rows_per_image: Some(size[1]),
        },
        extent,
    );
    let view = texture.create_view(&Default::default());
    Tex { texture, view }
}

/// The game's lightmap for a clear day, 16 × 16 (x = block light, y = sky light): what
/// `lightmap` samples at `(lmcoord · 256 − 8) / 16`. Block light is warm, sky light white,
/// both on the game's brightness curve (level / (4 − 3 · level) with gamma).
pub fn lightmap_texels() -> Vec<u8> {
    let curve = |level: f32| {
        let l = level / 15.0;
        let b = l / (4.0 - 3.0 * l);
        // The game's "gamma" option at its default (50 %).
        let lifted = 1.0 - (1.0 - b).powi(4);
        0.5 * b + 0.5 * lifted
    };
    let mut out = Vec::with_capacity(16 * 16 * 4);
    for sky in 0..16 {
        for block in 0..16 {
            let s = curve(sky as f32);
            let b = curve(block as f32);
            let rgb = [s.max(b), s.max(b * (0.6 + 0.4 * b)), s.max(b * b * 0.75)];
            let ambient = 0.04;
            for c in rgb {
                out.push(((c * (1.0 - ambient) + ambient).clamp(0.0, 1.0) * 255.0).round() as u8);
            }
            out.push(255);
        }
    }
    out
}

/// OptiFine's built-in `noisetex` stand-in when a pack has no `texture.noise`: random RGBA,
/// `size × size`, the same every run.
pub fn noise_texels(size: u32) -> Vec<u8> {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    (0..size * size * 4)
        .map(|_| {
            // xorshift64*
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            (state.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 56) as u8
        })
        .collect()
}

/// Every non-target texture a pass may bind.
#[derive(Debug)]
pub struct Resources {
    /// Block atlas (colour) or a 1×1 magenta stand-in before a world is loaded.
    pub atlas: Tex,
    /// LabPBR normal atlas, or the flat default.
    pub atlas_normal: Tex,
    /// LabPBR specular atlas, or the default.
    pub atlas_specular: Tex,
    /// Atlas size in pixels.
    pub atlas_size: (u32, u32),
    /// The lightmap.
    pub lightmap: Tex,
    /// The built-in `noisetex` (a pack's `texture.noise` is a custom texture).
    pub noise: Tex,
    /// The pack's custom textures.
    pub(super) custom: CustomTextures,
    /// Shadow-map stand-in: depth 1 everywhere (nothing shadowed).
    pub shadow_depth: Tex,
    /// Shadow-colour stand-in: white.
    pub shadow_color: Tex,
    /// Opaque white 1×1.
    pub white: Tex,
    /// Transparent black 1×1.
    pub black: Tex,
    /// The sun texture, once given.
    pub sun: Option<Tex>,
    /// The moon texture, once given.
    pub moon: Option<Tex>,
    /// The full moon's rectangle in `moon`.
    pub moon_uv: [glam::Vec2; 2],
    /// The cloud texture (white, the cloud map as alpha), once given (M19 task 5b).
    pub clouds: Option<Tex>,
    /// The cloud map it was made from (meshed for `gbuffers_clouds`).
    pub cloud_map: Option<std::sync::Arc<aktis_assets::CloudMap>>,
    /// The rain and snow textures, once given (M19 task 5c).
    pub rain: Option<Tex>,
    /// The snow texture.
    pub snow: Option<Tex>,
    /// Linear filtering, clamped (colour buffers, lightmap).
    pub linear_clamp: wgpu::Sampler,
    /// Nearest, clamped (depth, unfilterable formats).
    pub nearest_clamp: wgpu::Sampler,
    /// Linear, repeating (`noisetex`, blurred custom textures).
    pub linear_repeat: wgpu::Sampler,
    /// Nearest, repeating (custom textures without `blur`).
    pub nearest_repeat: wgpu::Sampler,
    /// The atlas: nearest texels, linear between mips, repeating (as the game).
    pub atlas_sampler: wgpu::Sampler,
}

impl Resources {
    /// Creates the stand-ins and takes the pack's custom textures.
    pub(super) fn new(gpu: &GpuContext, custom: CustomTextures) -> Self {
        use wgpu::TextureFormat as F;
        let rgba = F::Rgba8Unorm;
        let one = |label: &str, format: F, texel: [u8; 4]| {
            texture_from_texels(gpu, label, format, (1, 1), &texel)
        };
        let sampler = |label: &str,
                       filter: wgpu::FilterMode,
                       mip: wgpu::MipmapFilterMode,
                       address: wgpu::AddressMode| {
            gpu.device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some(label),
                address_mode_u: address,
                address_mode_v: address,
                address_mode_w: address,
                mag_filter: filter,
                min_filter: filter,
                mipmap_filter: mip,
                ..Default::default()
            })
        };
        Self {
            atlas: one("atlas placeholder", rgba, [255, 0, 255, 255]),
            atlas_normal: one("default normal", rgba, aktis_assets::DEFAULT_NORMAL),
            atlas_specular: one("default specular", rgba, aktis_assets::DEFAULT_SPECULAR),
            atlas_size: (1, 1),
            lightmap: texture_from_texels(gpu, "lightmap", rgba, (16, 16), &lightmap_texels()),
            noise: texture_from_texels(gpu, "noisetex", rgba, (256, 256), &noise_texels(256)),
            custom,
            shadow_depth: one("shadowtex stand-in", F::R32Float, 1.0f32.to_le_bytes()),
            shadow_color: one("shadowcolor stand-in", rgba, [255; 4]),
            white: one("white", rgba, [255; 4]),
            sun: None,
            moon: None,
            moon_uv: [glam::Vec2::ZERO, glam::Vec2::ONE],
            clouds: None,
            cloud_map: None,
            rain: None,
            snow: None,
            black: one("black", rgba, [0; 4]),
            linear_clamp: sampler(
                "linear clamp",
                wgpu::FilterMode::Linear,
                wgpu::MipmapFilterMode::Nearest,
                wgpu::AddressMode::ClampToEdge,
            ),
            nearest_clamp: sampler(
                "nearest clamp",
                wgpu::FilterMode::Nearest,
                wgpu::MipmapFilterMode::Nearest,
                wgpu::AddressMode::ClampToEdge,
            ),
            linear_repeat: sampler(
                "linear repeat",
                wgpu::FilterMode::Linear,
                wgpu::MipmapFilterMode::Nearest,
                wgpu::AddressMode::Repeat,
            ),
            nearest_repeat: sampler(
                "nearest repeat",
                wgpu::FilterMode::Nearest,
                wgpu::MipmapFilterMode::Nearest,
                wgpu::AddressMode::Repeat,
            ),
            atlas_sampler: sampler(
                "atlas",
                wgpu::FilterMode::Nearest,
                wgpu::MipmapFilterMode::Linear,
                wgpu::AddressMode::Repeat,
            ),
        }
    }

    /// Takes the sun and moon textures (raw RGBA8, sampled like the game's textures).
    pub fn set_celestial(&mut self, gpu: &GpuContext, t: &crate::sky::CelestialTextures) {
        let tex = |label: &str, img: &crate::sky::Image| {
            texture_from_texels(
                gpu,
                label,
                wgpu::TextureFormat::Rgba8Unorm,
                (img.1, img.2),
                &img.0,
            )
        };
        self.sun = t.sun.as_ref().map(|i| tex("sun", i));
        self.moon = t.moon.as_ref().map(|i| tex("moon", i));
        self.moon_uv = t.moon_uv;
        self.rain = t.rain.as_ref().map(|i| tex("rain", i));
        self.snow = t.snow.as_ref().map(|i| tex("snow", i));
        self.cloud_map = t.clouds.clone();
        self.clouds = t.clouds.as_ref().map(|m| {
            texture_from_texels(
                gpu,
                "clouds",
                wgpu::TextureFormat::Rgba8Unorm,
                m.size,
                &crate::clouds::cloud_texels(m),
            )
        });
    }

    /// Takes a world's atlas.
    pub fn set_atlas(&mut self, atlas: AtlasTextures, size: (u32, u32)) {
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        self.atlas = Tex {
            view: view(&atlas.albedo),
            texture: atlas.albedo,
        };
        if let Some(n) = atlas.normal {
            self.atlas_normal = Tex {
                view: view(&n),
                texture: n,
            };
        }
        if let Some(s) = atlas.specular {
            self.atlas_specular = Tex {
                view: view(&s),
                texture: s,
            };
        }
        self.atlas_size = size;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lightmap_is_dark_to_bright() {
        let t = lightmap_texels();
        assert_eq!(t.len(), 16 * 16 * 4);
        let at = |block: usize, sky: usize| &t[(sky * 16 + block) * 4..(sky * 16 + block) * 4 + 4];
        assert!(at(0, 0)[0] < 20, "no light is nearly black");
        assert_eq!(at(0, 15)[..3], [255, 255, 255], "full sky is white");
        let torch = at(15, 0);
        assert!(torch[0] > torch[2], "block light is warm");
        assert!(at(0, 8)[0] > at(0, 4)[0]);
    }

    #[test]
    fn noise_is_repeatable_and_spread() {
        let a = noise_texels(16);
        assert_eq!(a, noise_texels(16));
        let mean = a.iter().map(|&b| f64::from(b)).sum::<f64>() / a.len() as f64;
        assert!((mean - 127.5).abs() < 20.0, "{mean}");
    }
}
