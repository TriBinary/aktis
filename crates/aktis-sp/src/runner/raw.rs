//! Raw custom textures (M19 task 3): binary files described in `shaders.properties`:
//!
//! ```text
//! texture.<stage>.<name> = <path> <type> <internalFormat> <width> [height] [depth] <pixelFormat> <pixelType>
//!   type:        TEXTURE_1D (width), TEXTURE_2D / TEXTURE_RECTANGLE (width height), TEXTURE_3D (w h d)
//!   pixelFormat: RED RG RGB RGBA BGR BGRA, and RED_INTEGER … BGRA_INTEGER
//!   pixelType:   BYTE UNSIGNED_BYTE SHORT UNSIGNED_SHORT INT UNSIGNED_INT HALF_FLOAT FLOAT
//! ```
//!
//! The file's texels are tightly packed and uploaded in file order, as GL does (the runner
//! keeps GL's image layout, ADR 0014). They are converted on the CPU to the wgpu format
//! closest to the internal format (`images::image_format`), RGB data as RGBA. Iris
//! (LGPL-3.0) is the behavioural reference; no code copied.

use super::images::image_format;

/// A parsed raw-texture description.
#[derive(Debug, Clone, PartialEq)]
pub struct RawSpec {
    /// File below `shaders/` (or a resource location).
    pub path: String,
    /// 1D, 2D or 3D.
    pub dimension: wgpu::TextureDimension,
    /// Width, height, depth (1 for the dimensions the type doesn't have).
    pub size: [u32; 3],
    /// The texture's format.
    pub format: wgpu::TextureFormat,
    /// Channels in the file: 1–4.
    pub channels: usize,
    /// The file stores BGR(A) rather than RGB(A).
    pub bgr: bool,
    /// `_INTEGER` pixel format: values are taken as they are, not normalised.
    pub integer: bool,
    /// Component type in the file.
    pub component: Component,
}

/// A component type of a raw file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Component {
    /// `BYTE`.
    I8,
    /// `UNSIGNED_BYTE`.
    U8,
    /// `SHORT`.
    I16,
    /// `UNSIGNED_SHORT`.
    U16,
    /// `INT`.
    I32,
    /// `UNSIGNED_INT`.
    U32,
    /// `HALF_FLOAT`.
    F16,
    /// `FLOAT`.
    F32,
}

impl Component {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "BYTE" => Self::I8,
            "UNSIGNED_BYTE" => Self::U8,
            "SHORT" => Self::I16,
            "UNSIGNED_SHORT" => Self::U16,
            "INT" => Self::I32,
            "UNSIGNED_INT" => Self::U32,
            "HALF_FLOAT" => Self::F16,
            "FLOAT" => Self::F32,
            _ => return None,
        })
    }

    fn bytes(self) -> usize {
        match self {
            Self::I8 | Self::U8 => 1,
            Self::I16 | Self::U16 | Self::F16 => 2,
            Self::I32 | Self::U32 | Self::F32 => 4,
        }
    }

    /// The component at the start of `b`: (value as read, value normalised as GL does for
    /// a non-integer pixel format).
    fn read(self, b: &[u8]) -> (f64, f64) {
        match self {
            Self::I8 => {
                let v = f64::from(b[0] as i8);
                (v, (v / 127.0).max(-1.0))
            }
            Self::U8 => {
                let v = f64::from(b[0]);
                (v, v / 255.0)
            }
            Self::I16 => {
                let v = f64::from(i16::from_le_bytes([b[0], b[1]]));
                (v, (v / 32767.0).max(-1.0))
            }
            Self::U16 => {
                let v = f64::from(u16::from_le_bytes([b[0], b[1]]));
                (v, v / 65535.0)
            }
            Self::I32 => {
                let v = f64::from(i32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                (v, (v / 2147483647.0).max(-1.0))
            }
            Self::U32 => {
                let v = f64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                (v, v / 4294967295.0)
            }
            Self::F16 => {
                let v = f64::from(f16_to_f32(u16::from_le_bytes([b[0], b[1]])));
                (v, v)
            }
            Self::F32 => {
                let v = f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                (v, v)
            }
        }
    }
}

/// A half float's bits → f32.
fn f16_to_f32(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((h >> 10) & 0x1F);
    let frac = f32::from(h & 0x3FF);
    sign * match exp {
        0 => frac * 2f32.powi(-24),
        31 if frac == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        e => (1.0 + frac / 1024.0) * 2f32.powi(e - 15),
    }
}

/// Parses the value of a raw-texture line (it has more than one word).
pub fn parse(value: &str, features: wgpu::Features) -> Result<RawSpec, String> {
    let p: Vec<&str> = value.split_whitespace().collect();
    let (dimension, dims) = match p.get(1).copied() {
        Some("TEXTURE_1D") => (wgpu::TextureDimension::D1, 1),
        Some("TEXTURE_2D" | "TEXTURE_RECTANGLE") => (wgpu::TextureDimension::D2, 2),
        Some("TEXTURE_3D") => (wgpu::TextureDimension::D3, 3),
        other => {
            return Err(format!(
                "unknown texture type {}",
                other.unwrap_or("(none)")
            ));
        }
    };
    if p.len() != 3 + dims + 2 {
        return Err(format!("{} needs {} values", p[1], 3 + dims + 2));
    }
    let format = image_format(p[2], features)
        .ok_or_else(|| format!("unsupported internal format {}", p[2]))?;
    if matches!(
        format,
        wgpu::TextureFormat::Rg11b10Ufloat
            | wgpu::TextureFormat::Rgb10a2Unorm
            | wgpu::TextureFormat::Rgb10a2Uint
    ) {
        return Err(format!("packed internal format {} isn't supported", p[2]));
    }
    let mut size = [1u32; 3];
    for (i, s) in size.iter_mut().take(dims).enumerate() {
        *s = p[3 + i]
            .parse()
            .ok()
            .filter(|&n| n > 0)
            .ok_or_else(|| format!("{} isn't a size", p[3 + i]))?;
    }
    let pixel = p[3 + dims];
    let (base, integer) = match pixel.strip_suffix("_INTEGER") {
        Some(b) => (b, true),
        None => (pixel, false),
    };
    let (channels, bgr) = match base {
        "RED" => (1, false),
        "RG" => (2, false),
        "RGB" => (3, false),
        "RGBA" => (4, false),
        "BGR" => (3, true),
        "BGRA" => (4, true),
        _ => return Err(format!("unsupported pixel format {pixel}")),
    };
    let component = Component::parse(p[4 + dims])
        .ok_or_else(|| format!("unsupported pixel type {}", p[4 + dims]))?;
    Ok(RawSpec {
        path: p[0].trim_start_matches('/').to_string(),
        dimension,
        size,
        format,
        channels,
        bgr,
        integer,
        component,
    })
}

/// Bytes per texel of a format `decode` writes, with its channel count and kind.
fn layout(format: wgpu::TextureFormat) -> (usize, Kind, usize) {
    use wgpu::TextureFormat as F;
    let channels = match format {
        F::R8Unorm
        | F::R8Snorm
        | F::R8Uint
        | F::R8Sint
        | F::R16Unorm
        | F::R16Snorm
        | F::R16Float
        | F::R16Uint
        | F::R16Sint
        | F::R32Float
        | F::R32Uint
        | F::R32Sint => 1,
        F::Rg8Unorm
        | F::Rg8Snorm
        | F::Rg8Uint
        | F::Rg8Sint
        | F::Rg16Unorm
        | F::Rg16Snorm
        | F::Rg16Float
        | F::Rg16Uint
        | F::Rg16Sint
        | F::Rg32Float
        | F::Rg32Uint
        | F::Rg32Sint => 2,
        _ => 4,
    };
    let kind = match format {
        F::R8Unorm | F::Rg8Unorm | F::Rgba8Unorm => Kind::Unorm8,
        F::R8Snorm | F::Rg8Snorm | F::Rgba8Snorm => Kind::Snorm8,
        F::R16Unorm | F::Rg16Unorm | F::Rgba16Unorm => Kind::Unorm16,
        F::R16Snorm | F::Rg16Snorm | F::Rgba16Snorm => Kind::Snorm16,
        F::R16Float | F::Rg16Float | F::Rgba16Float => Kind::F16,
        F::R32Float | F::Rg32Float | F::Rgba32Float => Kind::F32,
        F::R8Uint | F::Rg8Uint | F::Rgba8Uint => Kind::U8,
        F::R16Uint | F::Rg16Uint | F::Rgba16Uint => Kind::U16,
        F::R32Uint | F::Rg32Uint | F::Rgba32Uint => Kind::U32,
        F::R8Sint | F::Rg8Sint | F::Rgba8Sint => Kind::I8,
        F::R16Sint | F::Rg16Sint | F::Rgba16Sint => Kind::I16,
        _ => Kind::I32,
    };
    (channels, kind, kind.bytes())
}

#[derive(Debug, Clone, Copy)]
enum Kind {
    Unorm8,
    Snorm8,
    Unorm16,
    Snorm16,
    F16,
    F32,
    U8,
    U16,
    U32,
    I8,
    I16,
    I32,
}

impl Kind {
    fn bytes(self) -> usize {
        match self {
            Self::Unorm8 | Self::Snorm8 | Self::U8 | Self::I8 => 1,
            Self::Unorm16 | Self::Snorm16 | Self::F16 | Self::U16 | Self::I16 => 2,
            Self::F32 | Self::U32 | Self::I32 => 4,
        }
    }

    fn integer(self) -> bool {
        matches!(
            self,
            Self::U8 | Self::U16 | Self::U32 | Self::I8 | Self::I16 | Self::I32
        )
    }

    fn write(self, v: f64, out: &mut Vec<u8>) {
        match self {
            Self::Unorm8 => out.push((v.clamp(0.0, 1.0) * 255.0).round() as u8),
            Self::Snorm8 => out.push((v.clamp(-1.0, 1.0) * 127.0).round() as i8 as u8),
            Self::Unorm16 => {
                out.extend_from_slice(
                    &((v.clamp(0.0, 1.0) * 65535.0).round() as u16).to_le_bytes(),
                );
            }
            Self::Snorm16 => {
                out.extend_from_slice(
                    &((v.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes(),
                );
            }
            Self::F16 => out.extend_from_slice(&crate::geometry::f16_bits(v as f32).to_le_bytes()),
            Self::F32 => out.extend_from_slice(&(v as f32).to_le_bytes()),
            Self::U8 => out.push(v.clamp(0.0, 255.0) as u8),
            Self::U16 => out.extend_from_slice(&(v.clamp(0.0, 65535.0) as u16).to_le_bytes()),
            Self::U32 => out.extend_from_slice(&(v.clamp(0.0, 4294967295.0) as u32).to_le_bytes()),
            Self::I8 => out.push(v.clamp(-128.0, 127.0) as i8 as u8),
            Self::I16 => out.extend_from_slice(&(v.clamp(-32768.0, 32767.0) as i16).to_le_bytes()),
            Self::I32 => {
                out.extend_from_slice(&(v.clamp(-2147483648.0, 2147483647.0) as i32).to_le_bytes());
            }
        }
    }
}

/// The texels of a raw file in `spec.format`, and the bytes per texel. A file shorter than
/// the size is an error; a longer one is cut (logged by the caller).
pub fn decode(spec: &RawSpec, data: &[u8]) -> Result<(Vec<u8>, usize, bool), String> {
    let texels = spec.size.iter().map(|&n| n as usize).product::<usize>();
    let stride = spec.channels * spec.component.bytes();
    let needed = texels * stride;
    if data.len() < needed {
        return Err(format!("{} bytes; the size needs {needed}", data.len()));
    }
    let (out_channels, kind, bytes) = layout(spec.format);
    if kind.integer() != spec.integer && matches!(spec.component, Component::F16 | Component::F32) {
        return Err("float data for an integer format".into());
    }
    let mut out = Vec::with_capacity(texels * out_channels * bytes);
    let comp = spec.component.bytes();
    for t in 0..texels {
        let texel = &data[t * stride..(t + 1) * stride];
        let mut values = [0.0, 0.0, 0.0, 1.0];
        for (c, v) in values.iter_mut().take(spec.channels).enumerate() {
            let (raw, norm) = spec.component.read(&texel[c * comp..]);
            // Integer textures take the numbers as they are; normalised ones scale
            // integer data unless the pixel format says `_INTEGER`.
            *v = if kind.integer() || spec.integer {
                raw
            } else {
                norm
            };
        }
        if spec.bgr {
            values.swap(0, 2);
        }
        for v in values.iter().take(out_channels) {
            kind.write(*v, &mut out);
        }
    }
    Ok((out, out_channels * bytes, data.len() > needed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_parse() {
        let f = wgpu::Features::empty();
        let s = parse("/lut.dat TEXTURE_3D RGB8 32 16 8 RGB UNSIGNED_BYTE", f).unwrap();
        assert_eq!(s.path, "lut.dat");
        assert_eq!(s.dimension, wgpu::TextureDimension::D3);
        assert_eq!(s.size, [32, 16, 8]);
        assert_eq!(s.format, wgpu::TextureFormat::Rgba8Unorm);
        assert_eq!((s.channels, s.bgr, s.integer), (3, false, false));
        let r = parse("a.bin TEXTURE_1D R32F 4 RED FLOAT", f).unwrap();
        assert_eq!((r.size, r.component), ([4, 1, 1], Component::F32));
        let i = parse(
            "i.bin TEXTURE_RECTANGLE R8UI 2 2 RED_INTEGER UNSIGNED_BYTE",
            f,
        )
        .unwrap();
        assert!(i.integer && i.dimension == wgpu::TextureDimension::D2);
        assert!(
            parse("a.bin TEXTURE_2D RGBA8 4 RGBA UNSIGNED_BYTE", f).is_err(),
            "one size"
        );
        assert!(parse("a.bin TEXTURE_CUBE RGBA8 4 4 RGBA UNSIGNED_BYTE", f).is_err());
        assert!(parse("a.bin TEXTURE_2D R11F_G11F_B10F 4 4 RGB FLOAT", f).is_err());
        assert!(parse("a.bin TEXTURE_2D RGBA8 4 4 RGBA UNSIGNED_INT_8_8_8_8", f).is_err());
    }

    #[test]
    fn texels_convert() {
        let f = wgpu::Features::empty();
        // BGR bytes → RGBA8 with alpha 255.
        let s = parse("x TEXTURE_2D RGB8 2 1 BGR UNSIGNED_BYTE", f).unwrap();
        let (t, bpp, long) = decode(&s, &[1, 2, 3, 4, 5, 6, 99]).unwrap();
        assert_eq!((t, bpp, long), (vec![3, 2, 1, 255, 6, 5, 4, 255], 4, true));
        // Floats → R16F.
        let s = parse("x TEXTURE_1D R16F 2 RED FLOAT", f).unwrap();
        let data: Vec<u8> = [0.5f32, 2.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        let (t, ..) = decode(&s, &data).unwrap();
        assert_eq!(t, [0x00, 0x38, 0x00, 0x40]);
        // Unsigned shorts → RGBA8 normalised; RG data fills B 0, A 1.
        let s = parse("x TEXTURE_1D RGBA8 1 RG UNSIGNED_SHORT", f).unwrap();
        let (t, ..) = decode(&s, &[0xFF, 0xFF, 0x00, 0x80]).unwrap();
        assert_eq!(t, [255, 128, 0, 255]);
        // Integers stay integers.
        let s = parse("x TEXTURE_1D R32UI 2 RED_INTEGER UNSIGNED_BYTE", f).unwrap();
        let (t, ..) = decode(&s, &[7, 200]).unwrap();
        assert_eq!(t, [7, 0, 0, 0, 200, 0, 0, 0]);
        // Half floats read back.
        assert_eq!(f16_to_f32(0x3C00), 1.0);
        assert_eq!(f16_to_f32(0xC000), -2.0);
        // Too short.
        let s = parse("x TEXTURE_2D RGBA8 2 2 RGBA UNSIGNED_BYTE", f).unwrap();
        assert!(decode(&s, &[0; 15]).is_err());
    }
}
