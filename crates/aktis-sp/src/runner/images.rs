//! Custom images (M19 task 2, ADR 0042): `image.<name>` lines in `shaders.properties`,
//! textures that programs read and write as storage images and sample under their
//! sampler name. Iris (LGPL-3.0) is the behavioural reference; no code copied.
//!
//! ```text
//! image.<name> = <sampler|none> <format> <internalFormat> <pixelType> <clear> <relative> <w> [h] [d]
//!   relative = true:  w, h scale the render size (2D)
//!   relative = false: w → 1D, w h → 2D, w h d → 3D
//! ```

use aktis_render::GpuContext;

/// Most custom images a pack may declare (Iris's limit).
pub const MAX_IMAGES: usize = 16;

/// The size of a custom image.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ImageSize {
    /// The render size scaled by these factors (2D).
    Relative([f32; 2]),
    /// A fixed width (1D).
    D1(u32),
    /// A fixed width and height (2D).
    D2(u32, u32),
    /// A fixed width, height and depth (3D).
    D3(u32, u32, u32),
}

impl ImageSize {
    /// Texture dimension and extent for a render size of `screen`.
    pub fn extent(self, screen: (u32, u32)) -> (wgpu::TextureDimension, wgpu::Extent3d) {
        use wgpu::TextureDimension as D;
        let e = |w: u32, h: u32, d: u32| wgpu::Extent3d {
            width: w.max(1),
            height: h.max(1),
            depth_or_array_layers: d.max(1),
        };
        match self {
            ImageSize::Relative([x, y]) => {
                let w = (screen.0 as f32 * x).ceil() as u32;
                let h = (screen.1 as f32 * y).ceil() as u32;
                (D::D2, e(w, h, 1))
            }
            ImageSize::D1(w) => (D::D1, e(w, 1, 1)),
            ImageSize::D2(w, h) => (D::D2, e(w, h, 1)),
            ImageSize::D3(w, h, d) => (D::D3, e(w, h, d)),
        }
    }
}

/// One `image.<name>` line.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageSpec {
    /// Image name in GLSL (`voxelimg`).
    pub name: String,
    /// Sampler name that reads it (`voxeltex`); `None` for `none`.
    pub sampler: Option<String>,
    /// The pack's internal format (`r8ui`).
    pub internal: String,
    /// wgpu format.
    pub format: wgpu::TextureFormat,
    /// Cleared to zero every frame.
    pub clear: bool,
    /// Size.
    pub size: ImageSize,
}

/// A pack internal format name (case ignored) → wgpu format. 16-bit normalised formats need
/// `TEXTURE_FORMAT_16BIT_NORM` (else `Rgba16Float` and friends); RGB formats become RGBA.
pub fn image_format(internal: &str, features: wgpu::Features) -> Option<wgpu::TextureFormat> {
    use wgpu::TextureFormat as F;
    let norm16 = features.contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM);
    Some(match internal.to_ascii_lowercase().as_str() {
        "r8" => F::R8Unorm,
        "rg8" => F::Rg8Unorm,
        "rgba8" | "rgb8" | "rgba" | "rgb" => F::Rgba8Unorm,
        "r8_snorm" => F::R8Snorm,
        "rg8_snorm" => F::Rg8Snorm,
        "rgba8_snorm" | "rgb8_snorm" => F::Rgba8Snorm,
        "r16" if norm16 => F::R16Unorm,
        "rg16" if norm16 => F::Rg16Unorm,
        "rgba16" | "rgb16" if norm16 => F::Rgba16Unorm,
        "r16_snorm" if norm16 => F::R16Snorm,
        "rg16_snorm" if norm16 => F::Rg16Snorm,
        "rgba16_snorm" | "rgb16_snorm" if norm16 => F::Rgba16Snorm,
        "r16" | "r16f" | "r16_snorm" => F::R16Float,
        "rg16" | "rg16f" | "rg16_snorm" => F::Rg16Float,
        "rgba16" | "rgb16" | "rgba16f" | "rgb16f" | "rgba16_snorm" | "rgb16_snorm" => {
            F::Rgba16Float
        }
        "r32f" => F::R32Float,
        "rg32f" => F::Rg32Float,
        "rgba32f" | "rgb32f" => F::Rgba32Float,
        "r8i" => F::R8Sint,
        "rg8i" => F::Rg8Sint,
        "rgba8i" | "rgb8i" => F::Rgba8Sint,
        "r8ui" => F::R8Uint,
        "rg8ui" => F::Rg8Uint,
        "rgba8ui" | "rgb8ui" => F::Rgba8Uint,
        "r16i" => F::R16Sint,
        "rg16i" => F::Rg16Sint,
        "rgba16i" | "rgb16i" => F::Rgba16Sint,
        "r16ui" => F::R16Uint,
        "rg16ui" => F::Rg16Uint,
        "rgba16ui" | "rgb16ui" => F::Rgba16Uint,
        "r32i" => F::R32Sint,
        "rg32i" => F::Rg32Sint,
        "rgba32i" | "rgb32i" => F::Rgba32Sint,
        "r32ui" => F::R32Uint,
        "rg32ui" => F::Rg32Uint,
        "rgba32ui" | "rgb32ui" => F::Rgba32Uint,
        "r11f_g11f_b10f" => F::Rg11b10Ufloat,
        "rgb10_a2" => F::Rgb10a2Unorm,
        "rgb10_a2ui" => F::Rgb10a2Uint,
        _ => return None,
    })
}

/// The naga storage format of a wgpu format, if it has one.
pub fn storage_format(format: wgpu::TextureFormat) -> Option<naga::StorageFormat> {
    use naga::StorageFormat as S;
    use wgpu::TextureFormat as F;
    Some(match format {
        F::R8Unorm => S::R8Unorm,
        F::R8Snorm => S::R8Snorm,
        F::R8Uint => S::R8Uint,
        F::R8Sint => S::R8Sint,
        F::R16Uint => S::R16Uint,
        F::R16Sint => S::R16Sint,
        F::R16Float => S::R16Float,
        F::R16Unorm => S::R16Unorm,
        F::R16Snorm => S::R16Snorm,
        F::Rg8Unorm => S::Rg8Unorm,
        F::Rg8Snorm => S::Rg8Snorm,
        F::Rg8Uint => S::Rg8Uint,
        F::Rg8Sint => S::Rg8Sint,
        F::R32Uint => S::R32Uint,
        F::R32Sint => S::R32Sint,
        F::R32Float => S::R32Float,
        F::Rg16Uint => S::Rg16Uint,
        F::Rg16Sint => S::Rg16Sint,
        F::Rg16Float => S::Rg16Float,
        F::Rg16Unorm => S::Rg16Unorm,
        F::Rg16Snorm => S::Rg16Snorm,
        F::Rgba8Unorm => S::Rgba8Unorm,
        F::Rgba8Snorm => S::Rgba8Snorm,
        F::Rgba8Uint => S::Rgba8Uint,
        F::Rgba8Sint => S::Rgba8Sint,
        F::Bgra8Unorm => S::Bgra8Unorm,
        F::Rgb10a2Uint => S::Rgb10a2Uint,
        F::Rgb10a2Unorm => S::Rgb10a2Unorm,
        F::Rg11b10Ufloat => S::Rg11b10Ufloat,
        F::Rg32Uint => S::Rg32Uint,
        F::Rg32Sint => S::Rg32Sint,
        F::Rg32Float => S::Rg32Float,
        F::Rgba16Uint => S::Rgba16Uint,
        F::Rgba16Sint => S::Rgba16Sint,
        F::Rgba16Float => S::Rgba16Float,
        F::Rgba16Unorm => S::Rgba16Unorm,
        F::Rgba16Snorm => S::Rgba16Snorm,
        F::Rgba32Uint => S::Rgba32Uint,
        F::Rgba32Sint => S::Rgba32Sint,
        F::Rgba32Float => S::Rgba32Float,
        _ => return None,
    })
}

/// Parses one `image.<name>` value.
pub fn parse_image(name: &str, value: &str, features: wgpu::Features) -> Result<ImageSpec, String> {
    let err = |m: &str| format!("image.{name}: {m}");
    let p: Vec<&str> = value.split_whitespace().collect();
    if p.len() < 7 {
        return Err(err("needs at least 7 values"));
    }
    let sampler = (!p[0].eq_ignore_ascii_case("none")).then(|| p[0].to_string());
    let internal = p[2].to_string();
    let format = image_format(&internal, features)
        .ok_or_else(|| err(&format!("unknown format {internal}")))?;
    let flag = |s: &str| s.eq_ignore_ascii_case("true");
    let clear = flag(p[4]);
    let float = |s: &str| {
        s.parse::<f32>()
            .map_err(|_| err(&format!("{s} isn't a number")))
    };
    let int = |s: &str| {
        s.parse::<u32>()
            .map_err(|_| err(&format!("{s} isn't a size")))
    };
    let size = if flag(p[5]) {
        if p.len() < 8 {
            return Err(err("a relative image needs two scales"));
        }
        ImageSize::Relative([float(p[6])?, float(p[7])?])
    } else {
        match &p[6..] {
            [w] => ImageSize::D1(int(w)?),
            [w, h] => ImageSize::D2(int(w)?, int(h)?),
            [w, h, d] => ImageSize::D3(int(w)?, int(h)?, int(d)?),
            _ => return Err(err("too many sizes")),
        }
    };
    Ok(ImageSpec {
        name: name.to_string(),
        sampler,
        internal,
        format,
        clear,
        size,
    })
}

/// Every `image.<name>` line of the pack (at most [`MAX_IMAGES`]) and the errors of lines
/// that didn't parse.
pub fn parse_images(
    props: &crate::properties::ShaderProperties,
    features: wgpu::Features,
) -> (Vec<ImageSpec>, Vec<String>) {
    let mut specs = Vec::new();
    let mut errors = Vec::new();
    for (name, value) in props.with_prefix("image.") {
        if specs.len() == MAX_IMAGES {
            errors.push(format!("image.{name}: more than {MAX_IMAGES} images"));
            continue;
        }
        match parse_image(name, value, features) {
            Ok(s) => specs.push(s),
            Err(e) => errors.push(e),
        }
    }
    (specs, errors)
}

/// Whether textures of `format` can be storage images on this device: creates a 1 × 1
/// one inside an error scope (with `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES` the adapter
/// decides, so the guaranteed list isn't enough).
pub fn storage_supported(gpu: &GpuContext, format: wgpu::TextureFormat) -> bool {
    let device = &gpu.device;
    let guaranteed = format
        .guaranteed_format_features(device.features())
        .allowed_usages
        .contains(wgpu::TextureUsages::STORAGE_BINDING);
    if guaranteed {
        return true;
    }
    if !device
        .features()
        .contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES)
    {
        return false;
    }
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let _probe = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("storage probe"),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::STORAGE_BINDING,
        view_formats: &[],
    });
    pollster::block_on(scope.pop()).is_none()
}

/// A custom image on the GPU.
#[derive(Debug)]
pub struct GpuImage {
    /// The texture.
    pub texture: wgpu::Texture,
    /// Its view.
    pub view: wgpu::TextureView,
    /// A copy sampled by programs that also write the image (refreshed before them).
    pub twin: Option<(wgpu::Texture, wgpu::TextureView)>,
}

impl GpuImage {
    /// Creates `spec`'s texture for a render size of `screen` (zeroed). `storage`: some
    /// program binds it as an image (and the format allows it).
    pub fn new(
        gpu: &GpuContext,
        spec: &ImageSpec,
        screen: (u32, u32),
        storage: bool,
        twin: bool,
    ) -> Self {
        let (dimension, size) = spec.size.extent(screen);
        let mut usage = wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST;
        if storage {
            usage |= wgpu::TextureUsages::STORAGE_BINDING;
        }
        let make = |label: &str, usage| {
            let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension,
                format: spec.format,
                usage,
                view_formats: &[],
            });
            let v = t.create_view(&Default::default());
            (t, v)
        };
        let (texture, view) = make(&spec.name, usage);
        let twin = twin.then(|| {
            make(
                &format!("{} copy", spec.name),
                wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            )
        });
        Self {
            texture,
            view,
            twin,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_lines_parse() {
        let f = wgpu::Features::empty();
        let s = parse_image(
            "voxelimg",
            "voxeltex red_integer r8ui unsigned_int true false 128 64 128",
            f,
        )
        .unwrap();
        assert_eq!(s.sampler.as_deref(), Some("voxeltex"));
        assert_eq!(s.format, wgpu::TextureFormat::R8Uint);
        assert!(s.clear);
        assert_eq!(s.size, ImageSize::D3(128, 64, 128));
        let r = parse_image("half", "none rgba rgba16f half_float false true 0.5 0.5", f).unwrap();
        assert_eq!(r.sampler, None);
        assert_eq!(r.size, ImageSize::Relative([0.5, 0.5]));
        let (dim, e) = r.size.extent((101, 50));
        assert_eq!(dim, wgpu::TextureDimension::D2);
        assert_eq!((e.width, e.height, e.depth_or_array_layers), (51, 25, 1));
        let line = parse_image("l", "none red r32f float false false 64", f).unwrap();
        assert_eq!(line.size.extent((9, 9)).0, wgpu::TextureDimension::D1);
        assert!(parse_image("x", "none rgba what float false false 4 4", f).is_err());
        assert!(parse_image("x", "none rgba rgba8 float false true 0.5", f).is_err());
    }

    #[test]
    fn formats_map() {
        use wgpu::TextureFormat as F;
        let none = wgpu::Features::empty();
        assert_eq!(image_format("RGBA16", none), Some(F::Rgba16Float));
        assert_eq!(
            image_format("rgba16", wgpu::Features::TEXTURE_FORMAT_16BIT_NORM),
            Some(F::Rgba16Unorm)
        );
        assert_eq!(image_format("R32UI", none), Some(F::R32Uint));
        assert_eq!(
            storage_format(F::Rgba16Float),
            Some(naga::StorageFormat::Rgba16Float)
        );
        assert_eq!(storage_format(F::Depth32Float), None);
    }
}
