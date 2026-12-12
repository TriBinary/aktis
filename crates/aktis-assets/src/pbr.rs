//! LabPBR 1.3 material maps: `<texture>_n.png` (normal, AO, height) and `<texture>_s.png`
//! (smoothness, F0/metal, porosity/SSS, emission), loaded into arrays aligned with the block
//! texture array's layers, plus decoders for their texels.
//!
//! Reference: the LabPBR Material Standard (shaderlabs.org wiki, v1.3). Values are stored
//! linearly (not sRGB).

use crate::animation::{AnimationMeta, TextureAnimations, TextureMap, Timeline};
use crate::texture::{Frame, Image, MipFilter, first_frame_of, read_animation, read_png};
use crate::{AssetStack, ResourceLocation};

/// `_n` texel for textures without a normal map: flat normal, no AO, no depth.
pub const DEFAULT_NORMAL: [u8; 4] = [128, 128, 255, 255];
/// `_s` texel for textures without a specular map: rough, F0 0 (plain diffuse), no porosity,
/// no emission (alpha 255 = ignored).
pub const DEFAULT_SPECULAR: [u8; 4] = [0, 0, 0, 255];

/// Normal and specular arrays, laid out like the albedo array (all layers back to back per
/// mip level).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PbrMaps {
    pub(crate) normal: Vec<Vec<u8>>,
    pub(crate) specular: Vec<Vec<u8>>,
    pub(crate) normal_layers: u32,
    pub(crate) specular_layers: u32,
}

/// An animated albedo's frame layout and play order, which maps without their own
/// `.mcmeta` follow.
#[derive(Debug, Clone)]
pub(crate) struct AlbedoAnimation {
    pub(crate) meta: AnimationMeta,
    pub(crate) timeline: Timeline,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

/// One albedo layer's source: its texture, the first animation frame it used and, when it
/// animates, its animation.
pub(crate) type LayerSource = Option<(ResourceLocation, Option<Frame>, Option<AlbedoAnimation>)>;

/// A map's animation: its whole image, play order and each frame's rectangle.
struct MapFrames {
    image: Image,
    timeline: Timeline,
    rects: Vec<(u32, Frame)>,
}

impl MapFrames {
    /// Adds the map's animation of `layer` to `anims`.
    fn push(self, anims: &mut TextureAnimations, layer: u32, map: TextureMap, filter: MipFilter) {
        let Self {
            image,
            timeline,
            rects,
        } = self;
        anims.push(layer, map, timeline, filter, |i| {
            rects
                .iter()
                .find(|r| r.0 == i)
                .and_then(|r| r.1.cut(&image))
        });
    }
}

impl PbrMaps {
    /// Loads the maps of every layer in `sources` (layer order) at `size` px, adding the
    /// animated ones to `anims`. `None` if no layer has either map.
    pub(crate) fn build(
        stack: &AssetStack,
        sources: &[LayerSource],
        size: u32,
        anims: &mut TextureAnimations,
    ) -> Option<Self> {
        let mut animated = Vec::new();
        let mut normal = Vec::with_capacity(sources.len());
        let mut specular = Vec::with_capacity(sources.len());
        let (mut normal_layers, mut specular_layers) = (0, 0);
        for (layer, source) in sources.iter().enumerate() {
            let load = |suffix| {
                source.as_ref().and_then(|(loc, frame, anim)| {
                    load_map(stack, loc, suffix, *frame, anim.as_ref())
                })
            };
            normal.push(match load("_n") {
                Some((img, frames)) => {
                    normal_layers += 1;
                    if let Some(f) = frames {
                        animated.push((layer as u32, TextureMap::Normal, f));
                    }
                    img.fit(size, normal_filter)
                }
                None => Image::solid(size, DEFAULT_NORMAL),
            });
            specular.push(match load("_s") {
                Some((img, frames)) => {
                    specular_layers += 1;
                    if let Some(f) = frames {
                        animated.push((layer as u32, TextureMap::Specular, f));
                    }
                    img.fit(size, specular_filter)
                }
                None => Image::solid(size, DEFAULT_SPECULAR),
            });
        }
        if normal_layers == 0 && specular_layers == 0 {
            return None;
        }
        for (layer, map, frames) in animated {
            let filter = match map {
                TextureMap::Normal => normal_filter,
                _ => specular_filter,
            };
            frames.push(anims, layer, map, filter);
        }
        log::info!(
            "LabPBR maps: {normal_layers} normal and {specular_layers} specular of {} layers",
            sources.len()
        );
        Some(Self {
            normal: mips(normal, normal_filter),
            specular: mips(specular, specular_filter),
            normal_layers,
            specular_layers,
        })
    }
}

/// Full mip chain of same-sized square layers.
fn mips(base: Vec<Image>, filter: MipFilter) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut level = base;
    loop {
        out.push(level.iter().flat_map(|i| i.rgba.iter().copied()).collect());
        if level.first().is_none_or(|i| i.width <= 1) {
            return out;
        }
        level = level.iter().map(|i| i.downsample_with(filter)).collect();
    }
}

/// Loads `<albedo>_n` or `<albedo>_s`. The map's own `.png.mcmeta` picks its frame and
/// play order; without one, an animated albedo's frames are cut at the same relative
/// positions and play in the albedo's order. Missing maps give `None`; broken ones are
/// logged and give `None`. Also returns the map's animation when it has one.
fn load_map(
    stack: &AssetStack,
    albedo: &ResourceLocation,
    suffix: &str,
    albedo_frame: Option<Frame>,
    albedo_anim: Option<&AlbedoAnimation>,
) -> Option<(Image, Option<MapFrames>)> {
    let loc = ResourceLocation::parse(&format!("{}:{}{suffix}", albedo.namespace(), albedo.path()))
        .ok()?;
    if !stack.contains(&loc.asset_path("textures", "png")) {
        return None;
    }
    let img = match read_png(stack, &loc) {
        Ok(img) => img,
        Err(e) => {
            log::warn!("PBR map {loc}: {e}; ignored");
            return None;
        }
    };
    let (w, h) = (img.width, img.height);
    let (frame, frames) = match read_animation(stack, &loc) {
        Ok(Some(meta)) => match first_frame_of(&loc, &meta, w, h) {
            Ok(frame) => {
                let frames = Timeline::new(&meta, w, h, &loc.to_string()).map(|timeline| {
                    let rects = timeline
                        .indices()
                        .into_iter()
                        .filter_map(|i| Some((i, meta.rect(w, h, i)?)))
                        .collect();
                    (timeline, rects)
                });
                (Some(frame), frames)
            }
            Err(e) => {
                log::warn!("PBR map {loc}: {e}; ignored");
                return None;
            }
        },
        Ok(None) => {
            let frames = albedo_anim.map(|a| {
                let rects = a
                    .timeline
                    .indices()
                    .into_iter()
                    .filter_map(|i| Some((i, a.meta.rect(a.width, a.height, i)?.scaled_to(w))))
                    .collect();
                (a.timeline.clone(), rects)
            });
            (albedo_frame.map(|f| f.scaled_to(w)), frames)
        }
        Err(e) => {
            log::warn!("PBR map {loc}: {e}; ignored");
            return None;
        }
    };
    let first = match frame {
        None => img.clone(),
        Some(f) => match f.cut(&img) {
            Some(cut) => cut,
            None => {
                log::warn!("PBR map {loc}: the albedo's animation frame lies outside it; ignored");
                return None;
            }
        },
    };
    let frames = frames.map(|(timeline, rects)| MapFrames {
        image: img,
        timeline,
        rects,
    });
    Some((first, frames))
}

/// `_n` mip filter: averages the decoded normals and renormalizes them (so mips stay unit
/// length and don't flatten towards the texture's average slope too early); AO and height
/// are averaged.
pub(crate) fn normal_filter(t: &[[u8; 4]; 4]) -> [u8; 4] {
    let mut sum = [0.0f32; 3];
    for p in t {
        let n = decode_normal(*p).normal;
        for c in 0..3 {
            sum[c] += n[c];
        }
    }
    let len = (sum[0] * sum[0] + sum[1] * sum[1] + sum[2] * sum[2]).sqrt();
    let n = if len > 1e-6 {
        sum.map(|v| v / len)
    } else {
        [0.0, 0.0, 1.0]
    };
    let enc = |v: f32| ((v * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
    [enc(n[0]), enc(n[1]), avg(t, 2), avg(t, 3)]
}

/// `_s` mip filter. Smoothness is averaged. F0: if at least two texels are metals (≥ 230)
/// the most common metal code wins (codes can't be averaged); otherwise the dielectric F0s
/// are averaged. Porosity (0–64) and SSS (65–255) are averaged within whichever range at
/// least two texels use (SSS on a tie). Emission (255 = none) is averaged as 0–254 values.
pub(crate) fn specular_filter(t: &[[u8; 4]; 4]) -> [u8; 4] {
    let g: Vec<u8> = t.iter().map(|p| p[1]).collect();
    let metals: Vec<u8> = g.iter().copied().filter(|&v| v >= 230).collect();
    let f0 = if metals.len() >= 2 {
        // Most common metal code; the lowest on a tie (deterministic).
        let mut best = (0, 0u8);
        for &m in &metals {
            let count = metals.iter().filter(|&&x| x == m).count();
            if count > best.0 || (count == best.0 && m < best.1) {
                best = (count, m);
            }
        }
        best.1
    } else {
        mean(g.iter().copied().filter(|&v| v < 230))
    };

    let b: Vec<u8> = t.iter().map(|p| p[2]).collect();
    let sss_count = b.iter().filter(|&&v| v >= 65).count();
    let porosity_sss = if sss_count >= 2 {
        mean(b.iter().copied().filter(|&v| v >= 65))
    } else {
        mean(b.iter().copied().filter(|&v| v < 65))
    };

    let emission = mean(t.iter().map(|p| if p[3] == 255 { 0 } else { p[3] }));
    let emission = if emission == 0 { 255 } else { emission };
    [avg(t, 0), f0, porosity_sss, emission]
}

fn avg(t: &[[u8; 4]; 4], c: usize) -> u8 {
    mean(t.iter().map(|p| p[c]))
}

/// Rounded mean; 0 for no values.
fn mean(values: impl Iterator<Item = u8>) -> u8 {
    let (sum, n) = values.fold((0u32, 0u32), |(s, n), v| (s + u32::from(v), n + 1));
    (sum + n / 2).checked_div(n).map_or(0, |m| m as u8)
}

/// A decoded `_n` texel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LabPbrNormal {
    /// Unit tangent-space normal in the map's **DirectX** convention: +x = towards the
    /// texture's right (+u), +y = towards its bottom (+v), +z = out of the surface.
    pub normal: [f32; 3],
    /// Ambient occlusion: 1 = none, 0 = fully occluded.
    pub ao: f32,
    /// Height: 1 = surface (no depth), 0 = 25 % depth.
    pub height: f32,
}

/// Decodes a `_n` texel: x, y = channel / 255 × 2 − 1, z reconstructed as
/// `sqrt(1 − x² − y²)` (x, y rescaled to unit length if they exceed it).
pub fn decode_normal(texel: [u8; 4]) -> LabPbrNormal {
    let mut x = f32::from(texel[0]) / 255.0 * 2.0 - 1.0;
    let mut y = f32::from(texel[1]) / 255.0 * 2.0 - 1.0;
    let len2 = x * x + y * y;
    if len2 > 1.0 {
        let len = len2.sqrt();
        x /= len;
        y /= len;
    }
    let z = (1.0 - x * x - y * y).max(0.0).sqrt();
    LabPbrNormal {
        normal: [x, y, z],
        ao: f32::from(texel[2]) / 255.0,
        height: f32::from(texel[3]) / 255.0,
    }
}

/// The LabPBR hard-coded metals (`_s` green 230–237).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Metal {
    /// 230.
    Iron,
    /// 231.
    Gold,
    /// 232.
    Aluminum,
    /// 233.
    Chrome,
    /// 234.
    Copper,
    /// 235.
    Lead,
    /// 236.
    Platinum,
    /// 237.
    Silver,
}

impl Metal {
    /// All metals in code order (230 first).
    pub const ALL: [Metal; 8] = [
        Metal::Iron,
        Metal::Gold,
        Metal::Aluminum,
        Metal::Chrome,
        Metal::Copper,
        Metal::Lead,
        Metal::Platinum,
        Metal::Silver,
    ];

    /// Refractive index `n` and extinction `k` per RGB channel, as listed by LabPBR 1.3.
    pub fn n_k(self) -> ([f32; 3], [f32; 3]) {
        match self {
            Metal::Iron => ([2.9114, 2.9497, 2.5845], [3.0893, 2.9318, 2.7670]),
            Metal::Gold => ([0.18299, 0.42108, 1.3734], [3.4242, 2.3459, 1.7704]),
            Metal::Aluminum => ([1.3456, 0.96521, 0.61722], [7.4746, 6.3995, 5.3031]),
            Metal::Chrome => ([3.1071, 3.1812, 2.3230], [3.3314, 3.3291, 3.1350]),
            Metal::Copper => ([0.27105, 0.67693, 1.3164], [3.6092, 2.6248, 2.2921]),
            Metal::Lead => ([1.9100, 1.8300, 1.4400], [3.5100, 3.4000, 3.1800]),
            Metal::Platinum => ([2.3757, 2.0847, 1.8453], [4.2655, 3.7153, 3.1365]),
            Metal::Silver => ([0.15943, 0.14512, 0.13547], [3.9291, 3.1900, 2.3808]),
        }
    }

    /// Reflectance at normal incidence, `((n − 1)² + k²) / ((n + 1)² + k²)` per channel.
    pub fn f0(self) -> [f32; 3] {
        let (n, k) = self.n_k();
        std::array::from_fn(|c| {
            let (n, k2) = (n[c], k[c] * k[c]);
            ((n - 1.0).powi(2) + k2) / ((n + 1.0).powi(2) + k2)
        })
    }
}

/// How a surface reflects at normal incidence (`_s` green).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reflectance {
    /// 0–229: a dielectric with this F0 (value / 255, at most ~0.9).
    Dielectric(f32),
    /// 230–237: a hard-coded metal.
    Metal(Metal),
    /// 238–255: a metal whose F0 is the albedo colour. LabPBR defines 255 this way; 238–254
    /// have no listed metal and are treated the same (as many shader packs do).
    AlbedoMetal,
}

/// A decoded `_s` texel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LabPbrSpecular {
    /// Perceptual smoothness, 0–1.
    pub smoothness: f32,
    /// Roughness `(1 − smoothness)²`.
    pub roughness: f32,
    /// F0 or metal.
    pub reflectance: Reflectance,
    /// Porosity 0–1 (blue 0–64).
    pub porosity: f32,
    /// Subsurface scattering 0–1 (blue 65–255).
    pub subsurface: f32,
    /// Emission 0–1 (alpha 0–254; 255 = none).
    pub emission: f32,
}

/// Decodes a `_s` texel following LabPBR 1.3.
pub fn decode_specular(texel: [u8; 4]) -> LabPbrSpecular {
    let [r, g, b, a] = texel;
    let smoothness = f32::from(r) / 255.0;
    let reflectance = match g {
        0..=229 => Reflectance::Dielectric(f32::from(g) / 255.0),
        230..=237 => Reflectance::Metal(Metal::ALL[usize::from(g - 230)]),
        _ => Reflectance::AlbedoMetal,
    };
    let (porosity, subsurface) = if b <= 64 {
        (f32::from(b) / 64.0, 0.0)
    } else {
        (0.0, f32::from(b - 65) / 190.0)
    };
    LabPbrSpecular {
        smoothness,
        roughness: (1.0 - smoothness).powi(2),
        reflectance,
        porosity,
        subsurface,
        emission: if a == 255 { 0.0 } else { f32::from(a) / 254.0 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn normals_decode_in_directx_convention() {
        let flat = decode_normal(DEFAULT_NORMAL);
        assert!(flat.normal[0].abs() < 0.01 && flat.normal[1].abs() < 0.01);
        assert!(close(flat.normal[2], 1.0));
        assert_eq!((flat.ao, flat.height), (1.0, 1.0));
        // Red 255 = towards +u (right); green 255 = towards +v (down in the image).
        let right = decode_normal([255, 128, 0, 0]);
        assert!(close(right.normal[0], 1.0) && right.normal[2] < 0.1);
        let down = decode_normal([128, 255, 0, 0]);
        assert!(close(down.normal[1], 1.0));
        assert_eq!((down.ao, down.height), (0.0, 0.0));
        // x and y beyond the unit circle are rescaled; the result is unit length.
        let corner = decode_normal([255, 255, 255, 255]).normal;
        let len = corner.iter().map(|v| v * v).sum::<f32>().sqrt();
        assert!(close(len, 1.0) && close(corner[0], corner[1]));
    }

    #[test]
    fn specular_decodes_labpbr_ranges() {
        let s = decode_specular([255, 10, 0, 255]);
        assert_eq!((s.smoothness, s.roughness), (1.0, 0.0));
        assert_eq!(s.reflectance, Reflectance::Dielectric(10.0 / 255.0));
        assert_eq!(s.emission, 0.0); // 255 = ignored
        let rough = decode_specular(DEFAULT_SPECULAR);
        assert_eq!(rough.roughness, 1.0);
        assert_eq!(rough.reflectance, Reflectance::Dielectric(0.0));
        let half = decode_specular([128, 229, 64, 254]);
        assert!(close(half.roughness, (1.0 - 128.0 / 255.0f32).powi(2)));
        assert!(close(
            match half.reflectance {
                Reflectance::Dielectric(f) => f,
                _ => -1.0,
            },
            0.898
        ));
        assert_eq!(
            (half.porosity, half.subsurface, half.emission),
            (1.0, 0.0, 1.0)
        );
        let sss = decode_specular([0, 0, 255, 0]);
        assert_eq!(
            (sss.porosity, sss.subsurface, sss.emission),
            (0.0, 1.0, 0.0)
        );
        assert_eq!(decode_specular([0, 0, 65, 0]).subsurface, 0.0);
        // Metals: 230–237 table, 238–255 albedo.
        assert_eq!(
            decode_specular([0, 230, 0, 0]).reflectance,
            Reflectance::Metal(Metal::Iron)
        );
        assert_eq!(
            decode_specular([0, 237, 0, 0]).reflectance,
            Reflectance::Metal(Metal::Silver)
        );
        for g in [238, 254, 255] {
            assert_eq!(
                decode_specular([0, g, 0, 0]).reflectance,
                Reflectance::AlbedoMetal
            );
        }
    }

    #[test]
    fn metal_f0_is_plausible() {
        let gold = Metal::Gold.f0();
        // Gold: red/green high, blue low.
        assert!(gold[0] > 0.9 && gold[1] > 0.6 && gold[2] < 0.5, "{gold:?}");
        let silver = Metal::Silver.f0();
        assert!(silver.iter().all(|&v| v > 0.9), "{silver:?}");
        for m in Metal::ALL {
            assert!(m.f0().iter().all(|&v| (0.0..=1.0).contains(&v)), "{m:?}");
        }
    }

    #[test]
    fn normal_mips_renormalize() {
        // Two texels tilted right, two tilted left: the average points straight out.
        let t = [
            [220, 128, 100, 200],
            [35, 128, 200, 100],
            [220, 128, 100, 200],
            [35, 128, 200, 100],
        ];
        let out = normal_filter(&t);
        let n = decode_normal(out).normal;
        assert!(n[0].abs() < 0.01 && close(n[2], 1.0), "{n:?}");
        assert_eq!((out[2], out[3]), (150, 150));
        // Same tilt everywhere stays the same tilt (not flattened by averaging xy only).
        let tilted = [200, 128, 255, 255];
        let out = normal_filter(&[tilted; 4]);
        assert!((i32::from(out[0]) - 200).abs() <= 1);
        // Flat stays flat.
        assert_eq!(normal_filter(&[DEFAULT_NORMAL; 4]), DEFAULT_NORMAL);
    }

    #[test]
    fn specular_mips_keep_codes_valid() {
        // Metals aren't averaged with dielectrics: two gold texels keep gold.
        let out = specular_filter(&[
            [200, 231, 0, 255],
            [100, 231, 0, 255],
            [0, 10, 0, 255],
            [0, 30, 0, 255],
        ]);
        assert_eq!(out[1], 231);
        assert_eq!(out[0], 75);
        // One metal texel: the dielectrics are averaged.
        let out = specular_filter(&[
            [0, 255, 0, 255],
            [0, 10, 0, 255],
            [0, 20, 0, 255],
            [0, 30, 0, 255],
        ]);
        assert_eq!(out[1], 20);
        // Most common metal wins.
        let out = specular_filter(&[
            [0, 230, 0, 255],
            [0, 234, 0, 255],
            [0, 234, 0, 255],
            [0, 10, 0, 255],
        ]);
        assert_eq!(out[1], 234);
        // Porosity vs SSS: the range with ≥ 2 texels.
        let out = specular_filter(&[
            [0, 0, 10, 255],
            [0, 0, 30, 255],
            [0, 0, 100, 255],
            [0, 0, 200, 255],
        ]);
        assert_eq!(out[2], 150);
        let out = specular_filter(&[
            [0, 0, 10, 255],
            [0, 0, 30, 255],
            [0, 0, 20, 255],
            [0, 0, 200, 255],
        ]);
        assert_eq!(out[2], 20);
        // Emission: 255 counts as 0; all-255 stays 255 (none).
        let out = specular_filter(&[
            [0, 0, 0, 254],
            [0, 0, 0, 255],
            [0, 0, 0, 255],
            [0, 0, 0, 254],
        ]);
        assert_eq!(out[3], 127);
        assert_eq!(specular_filter(&[DEFAULT_SPECULAR; 4]), DEFAULT_SPECULAR);
    }
}
