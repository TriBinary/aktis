//! Colour buffers (`colortex0–15`, each with a main and an alt texture), their formats and
//! clear settings, and the depth buffer with its samplable copies.

use std::collections::BTreeMap;

use aktis_render::GpuContext;

/// Number of colour buffers packs can address.
pub const BUFFERS: usize = 16;

/// Legacy names of colortex0–7.
pub const LEGACY_NAMES: [&str; 8] = [
    "gcolor",
    "gdepth",
    "gnormal",
    "composite",
    "gaux1",
    "gaux2",
    "gaux3",
    "gaux4",
];

/// The colour buffer a sampler or directive name refers to (`colortex3`, `gnormal` → 2).
pub fn buffer_index(name: &str) -> Option<usize> {
    if let Some(i) = LEGACY_NAMES.iter().position(|n| *n == name) {
        return Some(i);
    }
    let n: usize = name.strip_prefix("colortex")?.parse().ok()?;
    (n < BUFFERS).then_some(n)
}

/// Whether a pack format has an alpha channel (`RGBA*`, `RGB10_A2`, `RGB5_A1`). Without
/// one, GL reads alpha as 1; Aktis's RGBA fallbacks then keep alpha at 1 (writes masked,
/// cleared to 1).
pub fn has_alpha(name: &str) -> bool {
    let n = name.trim();
    n.starts_with("RGBA") || n == "RGB10_A2" || n == "RGB5_A1"
}

/// A pack format name → the wgpu format used, given the device's features: (format,
/// filterable). Formats wgpu can't render to on this device fall back to `Rgba16Float`
/// (or `Rgba32Float` for 32-bit ones); unknown names to `Rgba8Unorm`.
pub fn pack_format(name: &str, features: wgpu::Features) -> (wgpu::TextureFormat, bool) {
    use wgpu::TextureFormat as F;
    let float32_filterable = features.contains(wgpu::Features::FLOAT32_FILTERABLE);
    let norm16 = features.contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM);
    let rg11b10 = features.contains(wgpu::Features::RG11B10UFLOAT_RENDERABLE);
    let format = match name.trim() {
        "RGBA" | "RGBA8" | "RGB8" | "RGB" => F::Rgba8Unorm,
        "RG8" | "RG" => F::Rg8Unorm,
        "R8" | "R" => F::R8Unorm,
        "RGBA16" | "RGB16" if norm16 => F::Rgba16Unorm,
        "RG16" if norm16 => F::Rg16Unorm,
        "R16" if norm16 => F::R16Unorm,
        "RGBA16" | "RGB16" | "RGBA16F" | "RGB16F" | "RGBA8_SNORM" | "RGBA16_SNORM" => {
            F::Rgba16Float
        }
        "RG16" | "RG16F" | "RG8_SNORM" | "RG16_SNORM" => F::Rg16Float,
        "R16" | "R16F" | "R8_SNORM" | "R16_SNORM" => F::R16Float,
        "RGBA32F" | "RGB32F" => F::Rgba32Float,
        "RG32F" => F::Rg32Float,
        "R32F" => F::R32Float,
        "R11F_G11F_B10F" if rg11b10 => F::Rg11b10Ufloat,
        "R11F_G11F_B10F" => F::Rgba16Float,
        "RGB10_A2" | "RGB9_E5" => F::Rgb10a2Unorm,
        "RGB5_A1" | "RGBA4" | "R3_G3_B2" | "RGBA2" => F::Rgba8Unorm,
        other => {
            log::warn!("unsupported buffer format {other}; using RGBA8");
            F::Rgba8Unorm
        }
    };
    let filterable = match format {
        F::Rgba32Float | F::Rg32Float | F::R32Float => float32_filterable,
        _ => true,
    };
    (format, filterable)
}

/// Format and clearing of one colour buffer.
#[derive(Debug, Clone, PartialEq)]
pub struct BufferSettings {
    /// Pack format name (`RGBA16F`).
    pub format: String,
    /// Cleared at the start of every frame (`colortexNClear`, default true).
    pub clear: bool,
    /// Clear colour (`colortexNClearColor`); `None` = Iris's default (colortex0: fog
    /// colour, colortex1: white, others: transparent black).
    pub clear_color: Option<[f64; 4]>,
}

impl Default for BufferSettings {
    fn default() -> Self {
        Self {
            format: "RGBA".into(),
            clear: true,
            clear_color: None,
        }
    }
}

/// Buffer settings from the `const` directives of every program (later ones win).
/// `gdepth_declared`: some program has a `gdepth` sampler (Iris then makes colortex1
/// RGBA32F if it would be plain RGBA).
pub fn buffer_settings<'a>(
    consts: impl IntoIterator<Item = &'a (String, String)>,
    gdepth_declared: bool,
) -> [BufferSettings; BUFFERS] {
    let mut out: [BufferSettings; BUFFERS] = Default::default();
    let mut values: BTreeMap<&str, &str> = BTreeMap::new();
    for (k, v) in consts {
        values.insert(k, v);
    }
    if gdepth_declared {
        out[1].format = "RGBA32F".into();
    }
    for (i, s) in out.iter_mut().enumerate() {
        let mut names = vec![format!("colortex{i}")];
        if i < LEGACY_NAMES.len() {
            names.insert(0, LEGACY_NAMES[i].to_string());
        }
        for name in &names {
            if let Some(f) = values.get(format!("{name}Format").as_str()) {
                s.format = f.to_string();
            }
            if let Some(c) = values.get(format!("{name}Clear").as_str()) {
                s.clear = c.trim() != "false";
            }
            if let Some(c) = values.get(format!("{name}ClearColor").as_str()) {
                s.clear_color = parse_vec4(c);
            }
        }
    }
    out
}

/// `vec4(a, b, c, d)` or `vec4(a)` → four numbers.
pub(super) fn parse_vec4(s: &str) -> Option<[f64; 4]> {
    let inner = s
        .trim()
        .strip_prefix("vec4")?
        .trim()
        .strip_prefix('(')?
        .strip_suffix(')')?;
    let parts: Vec<f64> = inner
        .split(',')
        .map(|p| p.trim().trim_end_matches(['f', 'F']).parse().ok())
        .collect::<Option<_>>()?;
    match parts.as_slice() {
        [v] => Some([*v; 4]),
        [a, b, c, d] => Some([*a, *b, *c, *d]),
        _ => None,
    }
}

/// One colour buffer on the GPU.
#[derive(Debug)]
pub struct ColorBuffer {
    /// wgpu format.
    pub format: wgpu::TextureFormat,
    /// Whether samplers may filter it.
    pub filterable: bool,
    /// Main and alt textures.
    pub textures: [wgpu::Texture; 2],
    /// Views of `textures`.
    pub views: [wgpu::TextureView; 2],
    /// Created with `STORAGE_BINDING` (bound as `colorimgN`, M19 task 2).
    pub storage: bool,
}

/// Every render target of one image size.
#[derive(Debug)]
pub struct Targets {
    /// Image size.
    pub size: (u32, u32),
    /// The buffers some program uses.
    pub buffers: [Option<ColorBuffer>; BUFFERS],
    /// The depth buffer (`Depth32Float`).
    pub depth: wgpu::TextureView,
    /// Samplable copies: depthtex0, depthtex1, depthtex2 (`R32Float`).
    pub depth_copies: [(wgpu::Texture, wgpu::TextureView); 3],
    /// Far terrain's depth buffer and its samplable copies, when the pack draws far terrain
    /// (M8 task 8).
    pub dh: Option<DhTargets>,
    /// The final pass's output (`Rgba8Unorm`, bottom-up as in GL).
    pub final_target: (wgpu::Texture, wgpu::TextureView),
    /// The image shown and exported (`Rgba8Unorm`, top-down).
    pub output: (wgpu::Texture, wgpu::TextureView),
}

/// Far terrain's depth targets (Distant Horizons programs).
#[derive(Debug)]
pub struct DhTargets {
    /// The depth buffer `dh_terrain` and `dh_water` draw into (`Depth32Float`).
    pub depth: wgpu::TextureView,
    /// Samplable copies: dhDepthTex0 (with water), dhDepthTex1 (before water), `R32Float`.
    pub copies: [(wgpu::Texture, wgpu::TextureView); 2],
}

/// Depth buffer format.
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Format of the samplable depth copies.
pub const DEPTH_COPY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
/// Format of the final image.
pub const OUTPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

impl Targets {
    /// Creates the targets for `used` buffers at `size`; `storage[i]`: buffer i is bound
    /// as an image (`colorimgN`).
    pub fn new(
        gpu: &GpuContext,
        size: (u32, u32),
        used: &[bool; BUFFERS],
        storage: &[bool; BUFFERS],
        settings: &[BufferSettings; BUFFERS],
        dh: bool,
    ) -> Self {
        let device = &gpu.device;
        let features = device.features();
        let texture = |label: &str, format: wgpu::TextureFormat, usage: wgpu::TextureUsages| {
            let t = device.create_texture(&wgpu::TextureDescriptor {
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
                usage,
                view_formats: &[],
            });
            let v = t.create_view(&Default::default());
            (t, v)
        };
        let rt = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST;
        let buffers = std::array::from_fn(|i| {
            used[i].then(|| {
                let (format, filterable) = pack_format(&settings[i].format, features);
                let usage = if storage[i] {
                    rt | wgpu::TextureUsages::STORAGE_BINDING
                } else {
                    rt
                };
                let (a, av) = texture(&format!("colortex{i} main"), format, usage);
                let (b, bv) = texture(&format!("colortex{i} alt"), format, usage);
                ColorBuffer {
                    format,
                    filterable,
                    textures: [a, b],
                    views: [av, bv],
                    storage: storage[i],
                }
            })
        });
        let (_, depth) = texture(
            "shader-pack depth",
            DEPTH_FORMAT,
            rt - wgpu::TextureUsages::COPY_DST,
        );
        let depth_copies =
            std::array::from_fn(|i| texture(&format!("depthtex{i}"), DEPTH_COPY_FORMAT, rt));
        let dh = dh.then(|| DhTargets {
            depth: texture(
                "shader-pack far depth",
                DEPTH_FORMAT,
                rt - wgpu::TextureUsages::COPY_DST,
            )
            .1,
            copies: std::array::from_fn(|i| {
                texture(&format!("dhDepthTex{i}"), DEPTH_COPY_FORMAT, rt)
            }),
        });
        Self {
            size,
            buffers,
            depth,
            depth_copies,
            dh,
            final_target: texture("shader-pack final", OUTPUT_FORMAT, rt),
            output: texture("shader-pack output", OUTPUT_FORMAT, rt),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alpha_channels() {
        assert!(has_alpha("RGBA16F") && has_alpha("RGBA") && has_alpha("RGB10_A2"));
        assert!(
            !has_alpha("R11F_G11F_B10F")
                && !has_alpha("RGB8")
                && !has_alpha("R32F")
                && !has_alpha("RG16")
        );
    }

    #[test]
    fn buffer_names() {
        assert_eq!(buffer_index("colortex0"), Some(0));
        assert_eq!(buffer_index("colortex15"), Some(15));
        assert_eq!(buffer_index("colortex16"), None);
        assert_eq!(buffer_index("gaux2"), Some(5));
        assert_eq!(buffer_index("gdepth"), Some(1));
        assert_eq!(buffer_index("depthtex0"), None);
    }

    #[test]
    fn formats_with_and_without_features() {
        use wgpu::TextureFormat as F;
        let none = wgpu::Features::empty();
        assert_eq!(pack_format("RGBA16F", none), (F::Rgba16Float, true));
        assert_eq!(pack_format("R11F_G11F_B10F", none), (F::Rgba16Float, true));
        assert_eq!(
            pack_format("R11F_G11F_B10F", wgpu::Features::RG11B10UFLOAT_RENDERABLE),
            (F::Rg11b10Ufloat, true)
        );
        assert_eq!(pack_format("RGBA16", none), (F::Rgba16Float, true));
        assert_eq!(pack_format("R32F", none), (F::R32Float, false));
        assert_eq!(
            pack_format("R32F", wgpu::Features::FLOAT32_FILTERABLE),
            (F::R32Float, true)
        );
        assert_eq!(pack_format("NONSENSE", none), (F::Rgba8Unorm, true));
    }

    #[test]
    fn settings_from_consts() {
        let consts = vec![
            ("colortex0Format".to_string(), "R11F_G11F_B10F".to_string()),
            ("gaux1Format".to_string(), "RGBA16".to_string()),
            ("colortex2Clear".to_string(), "false".to_string()),
            (
                "colortex3ClearColor".to_string(),
                "vec4(0.0, 0.5, 1.0, 1.0)".to_string(),
            ),
            ("colortex6ClearColor".to_string(), "vec4(1.0)".to_string()),
        ];
        let s = buffer_settings(&consts, true);
        assert_eq!(s[0].format, "R11F_G11F_B10F");
        assert_eq!(s[1].format, "RGBA32F", "gdepth declared");
        assert_eq!(s[4].format, "RGBA16");
        assert!(!s[2].clear && s[3].clear);
        assert_eq!(s[3].clear_color, Some([0.0, 0.5, 1.0, 1.0]));
        assert_eq!(s[6].clear_color, Some([1.0; 4]));
        assert_eq!(s[9], BufferSettings::default());
        let plain = buffer_settings(&[], false);
        assert_eq!(plain[1].format, "RGBA");
    }
}
