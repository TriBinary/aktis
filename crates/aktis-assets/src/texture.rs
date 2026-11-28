//! Block textures packed into one CPU-side texture array (all layers the same size, with a
//! full mip chain), ready to upload as a 2D array texture.

use std::collections::{BTreeSet, HashMap};

use crate::pbr::PbrMaps;
use crate::{AssetError, AssetStack, BakedModel, ResourceLocation};

/// Layer used for missing or unreadable textures (a magenta/black checkerboard).
pub const MISSING_LAYER: u32 = 0;

/// Default largest layer size in pixels (see [`TextureArray::build_capped`]).
pub const DEFAULT_MAX_TEXTURE_SIZE: u32 = 128;
/// Smallest allowed layer-size cap (vanilla textures are 16 px).
pub const MIN_TEXTURE_SIZE_CAP: u32 = 16;
/// Largest allowed layer-size cap.
pub const MAX_TEXTURE_SIZE_CAP: u32 = 512;

/// Clamps a layer-size cap to [`MIN_TEXTURE_SIZE_CAP`]..=[`MAX_TEXTURE_SIZE_CAP`] and rounds
/// it down to a power of two.
pub fn clamp_texture_size_cap(cap: u32) -> u32 {
    let c = cap.clamp(MIN_TEXTURE_SIZE_CAP, MAX_TEXTURE_SIZE_CAP);
    1 << c.ilog2()
}

/// Bytes of one RGBA8 array of `layers` layers at `size` px with a full mip chain (an
/// estimate for the UI; exact for power-of-two sizes).
pub fn texture_array_bytes(layers: u32, size: u32) -> u64 {
    let mut bytes = 0u64;
    let mut s = u64::from(size.max(1));
    loop {
        bytes += s * s * 4 * u64::from(layers);
        if s == 1 {
            return bytes;
        }
        s /= 2;
    }
}

/// How a texture uses alpha; decides which render pass its quads go in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AlphaKind {
    /// Every pixel has alpha 255.
    Opaque,
    /// Only alpha 0 and 255: alpha-tested (leaves, flowers, glass).
    Cutout,
    /// Some alpha strictly between 0 and 255: needs blending (stained glass, ice, water).
    Translucent,
}

/// All block textures as layers of one RGBA8 (sRGB) 2D array texture.
#[derive(Debug, Clone)]
pub struct TextureArray {
    size: u32,
    /// Layer size the textures would need without the cap.
    natural_size: u32,
    /// Layers scaled down to fit the cap.
    downscaled: u32,
    mips: Vec<Vec<u8>>,
    alpha: Vec<AlphaKind>,
    index: HashMap<ResourceLocation, u32>,
    /// LabPBR maps aligned with the layers; `None` when no texture has one.
    pbr: Option<PbrMaps>,
}

impl TextureArray {
    /// Loads `textures` from `stack` (`assets/<ns>/textures/<path>.png`) into one array.
    ///
    /// - Layer 0 is the missing-texture checkerboard; unreadable textures map to it (logged).
    /// - Animated textures (`.png.mcmeta` with `animation`) contribute their first frame.
    /// - The layer size is the largest frame size, rounded up to a power of two, at most
    ///   [`DEFAULT_MAX_TEXTURE_SIZE`]; see [`Self::build_capped`].
    /// - Mips are box-filtered in linear space with alpha-weighted colour.
    /// - LabPBR maps (`<texture>_n.png`, `<texture>_s.png`) are loaded into two more arrays
    ///   with the same layers, if any texture has one (see [`Self::has_pbr`]).
    pub fn build(stack: &AssetStack, textures: impl IntoIterator<Item = ResourceLocation>) -> Self {
        Self::build_capped(stack, textures, DEFAULT_MAX_TEXTURE_SIZE)
    }

    /// Like [`Self::build`] with the layer size limited to `max_size` (clamped with
    /// [`clamp_texture_size_cap`]).
    ///
    /// Textures smaller than the layer size are scaled up nearest-neighbour so pixels stay
    /// crisp. Larger ones are first scaled nearest-neighbour to a power-of-two square, then
    /// halved with the mip filter until they fit, so a 512 px texture under a 128 px cap looks
    /// like its own mip 2.
    pub fn build_capped(
        stack: &AssetStack,
        textures: impl IntoIterator<Item = ResourceLocation>,
        max_size: u32,
    ) -> Self {
        let unique: BTreeSet<ResourceLocation> = textures.into_iter().collect();
        let mut images = vec![Image::missing()];
        let mut sources = vec![None];
        let mut index = HashMap::with_capacity(unique.len());
        for loc in unique {
            match load_first_frame(stack, &loc) {
                Ok((img, frame)) => {
                    index.insert(loc.clone(), images.len() as u32);
                    sources.push(Some((loc, frame)));
                    images.push(img);
                }
                Err(e) => {
                    log::warn!("texture {loc}: {e}; using the missing texture");
                    index.insert(loc, MISSING_LAYER);
                }
            }
        }
        let mut array = Self::from_images(images, index, clamp_texture_size_cap(max_size));
        array.pbr = PbrMaps::build(stack, &sources, array.size);
        array
    }

    fn from_images(images: Vec<Image>, index: HashMap<ResourceLocation, u32>, cap: u32) -> Self {
        let natural_size = images
            .iter()
            .map(|i| i.width.max(i.height))
            .max()
            .unwrap_or(1)
            .next_power_of_two();
        let size = natural_size.min(cap);
        let alpha = images.iter().map(Image::alpha_kind).collect();
        let mut downscaled = 0;
        let base: Vec<Image> = images
            .into_iter()
            .map(|i| {
                let own = i.width.max(i.height).next_power_of_two();
                if own <= size {
                    return i.resize_nearest(size);
                }
                downscaled += 1;
                i.fit(size, albedo_filter)
            })
            .collect();
        if downscaled > 0 {
            log::info!(
                "{downscaled} textures scaled down to the {size} px layer size \
                 (largest needs {natural_size} px)"
            );
        }

        let mip_levels = size.ilog2() + 1;
        let mut mips = Vec::with_capacity(mip_levels as usize);
        let mut level = base;
        loop {
            mips.push(level.iter().flat_map(|i| i.rgba.iter().copied()).collect());
            if level[0].width == 1 {
                break;
            }
            level = level
                .iter()
                .map(|i| i.downsample_with(albedo_filter))
                .collect();
        }
        Self {
            size,
            natural_size,
            downscaled,
            mips,
            alpha,
            index,
            pbr: None,
        }
    }

    /// Whether any texture has a LabPBR map (then [`Self::normal_mip_data`] and
    /// [`Self::specular_mip_data`] are available).
    pub fn has_pbr(&self) -> bool {
        self.pbr.is_some()
    }

    /// LabPBR `_n` texels (linear RGBA8: normal X/Y, AO, height) of mip `level`, laid out
    /// like [`Self::mip_data`]; layers without a map hold [`crate::DEFAULT_NORMAL`].
    pub fn normal_mip_data(&self, level: u32) -> Option<&[u8]> {
        self.pbr
            .as_ref()
            .map(|p| p.normal[level as usize].as_slice())
    }

    /// LabPBR `_s` texels (linear RGBA8: smoothness, F0/metal, porosity/SSS, emission) of mip
    /// `level`; layers without a map hold [`crate::DEFAULT_SPECULAR`].
    pub fn specular_mip_data(&self, level: u32) -> Option<&[u8]> {
        self.pbr
            .as_ref()
            .map(|p| p.specular[level as usize].as_slice())
    }

    /// Layers that have a `_n` map and a `_s` map.
    pub fn pbr_layer_counts(&self) -> (u32, u32) {
        self.pbr
            .as_ref()
            .map_or((0, 0), |p| (p.normal_layers, p.specular_layers))
    }

    /// Layer size the largest texture would need without the cap (a power of two).
    pub fn natural_size(&self) -> u32 {
        self.natural_size
    }

    /// Number of layers that were scaled down to fit the cap.
    pub fn downscaled(&self) -> u32 {
        self.downscaled
    }

    /// Bytes of all mip levels, including the PBR maps.
    pub fn bytes(&self) -> u64 {
        let maps = self.pbr.as_ref().map_or(0, |p| {
            p.normal
                .iter()
                .chain(&p.specular)
                .map(|m| m.len() as u64)
                .sum()
        });
        self.mips.iter().map(|m| m.len() as u64).sum::<u64>() + maps
    }

    /// Edge length of mip level 0 in pixels (a power of two).
    pub fn size(&self) -> u32 {
        self.size
    }

    /// Number of layers, including the missing-texture layer.
    pub fn layer_count(&self) -> u32 {
        self.alpha.len() as u32
    }

    /// Number of mip levels (`log2(size) + 1`).
    pub fn mip_level_count(&self) -> u32 {
        self.mips.len() as u32
    }

    /// RGBA8 sRGB pixels of mip `level`: all layers back to back, each
    /// `(size >> level)²` pixels, rows top to bottom.
    pub fn mip_data(&self, level: u32) -> &[u8] {
        &self.mips[level as usize]
    }

    /// Layer of a texture; [`MISSING_LAYER`] if it wasn't requested or failed to load.
    pub fn layer(&self, texture: &ResourceLocation) -> u32 {
        self.index.get(texture).copied().unwrap_or(MISSING_LAYER)
    }

    /// Alpha usage of a layer (from the original pixels, before scaling).
    pub fn alpha(&self, layer: u32) -> AlphaKind {
        self.alpha
            .get(layer as usize)
            .copied()
            .unwrap_or(AlphaKind::Opaque)
    }
}

/// Every texture referenced by `models` (deduplicated), for [`TextureArray::build`].
pub fn referenced_textures<'a>(
    models: impl IntoIterator<Item = &'a BakedModel>,
) -> BTreeSet<ResourceLocation> {
    models
        .into_iter()
        .flat_map(|m| m.quads.iter().filter_map(|q| q.texture.clone()))
        .collect()
}

/// An RGBA8 image.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Image {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgba: Vec<u8>,
}

/// A 2×2 mip filter: four texels (top-left, top-right, bottom-left, bottom-right) → one.
pub(crate) type MipFilter = fn(&[[u8; 4]; 4]) -> [u8; 4];

/// Albedo filter: box filter in linear light, colours weighted by alpha (so transparent
/// pixels don't darken edges), alpha averaged.
fn albedo_filter(t: &[[u8; 4]; 4]) -> [u8; 4] {
    let lut = srgb_to_linear_lut();
    let mut sum = [0.0f32; 3];
    let mut alpha = 0.0f32;
    for p in t {
        let a = f32::from(p[3]) / 255.0;
        for c in 0..3 {
            sum[c] += lut[usize::from(p[c])] * a;
        }
        alpha += a;
    }
    let mut out = [0u8; 4];
    for c in 0..3 {
        out[c] = linear_to_srgb(if alpha > 0.0 { sum[c] / alpha } else { 0.0 });
    }
    out[3] = (alpha / 4.0 * 255.0).round() as u8;
    out
}

impl Image {
    /// 16×16 magenta/black checkerboard (8×8 squares), Aktis' own missing texture.
    fn missing() -> Self {
        let mut rgba = Vec::with_capacity(16 * 16 * 4);
        for y in 0..16 {
            for x in 0..16 {
                let on = (x / 8 + y / 8) % 2 == 0;
                rgba.extend_from_slice(if on {
                    &[255, 0, 255, 255]
                } else {
                    &[0, 0, 0, 255]
                });
            }
        }
        Self {
            width: 16,
            height: 16,
            rgba,
        }
    }

    fn alpha_kind(&self) -> AlphaKind {
        let mut kind = AlphaKind::Opaque;
        for a in self.rgba.iter().skip(3).step_by(4) {
            match a {
                255 => {}
                0 => kind = AlphaKind::Cutout,
                _ => return AlphaKind::Translucent,
            }
        }
        kind
    }

    /// An image of one colour.
    pub(crate) fn solid(size: u32, texel: [u8; 4]) -> Self {
        Self {
            width: size,
            height: size,
            rgba: texel.repeat((size * size) as usize),
        }
    }

    /// Scales to a `size`×`size` layer: up nearest-neighbour, or (if bigger) nearest to a
    /// power-of-two square and then halved with `filter` until it fits.
    pub(crate) fn fit(self, size: u32, filter: MipFilter) -> Self {
        let own = self.width.max(self.height).next_power_of_two();
        if own <= size {
            return self.resize_nearest(size);
        }
        let mut i = self.resize_nearest(own);
        while i.width > size {
            i = i.downsample_with(filter);
        }
        i
    }

    /// Nearest-neighbour scale to `size`×`size`.
    pub(crate) fn resize_nearest(self, size: u32) -> Self {
        if self.width == size && self.height == size {
            return self;
        }
        let mut rgba = Vec::with_capacity((size * size * 4) as usize);
        for y in 0..size {
            let sy = (u64::from(y) * u64::from(self.height) / u64::from(size)) as u32;
            for x in 0..size {
                let sx = (u64::from(x) * u64::from(self.width) / u64::from(size)) as u32;
                let i = ((sy * self.width + sx) * 4) as usize;
                rgba.extend_from_slice(&self.rgba[i..i + 4]);
            }
        }
        Self {
            width: size,
            height: size,
            rgba,
        }
    }

    /// Halves a square power-of-two image with a 2×2 `filter`.
    pub(crate) fn downsample_with(&self, filter: MipFilter) -> Self {
        let half = self.width / 2;
        let mut rgba = Vec::with_capacity((half * half * 4) as usize);
        let texel = |x: u32, y: u32| -> [u8; 4] {
            let i = ((y * self.width + x) * 4) as usize;
            self.rgba[i..i + 4].try_into().expect("4 bytes")
        };
        for y in 0..half {
            for x in 0..half {
                let (x2, y2) = (2 * x, 2 * y);
                let quad = [
                    texel(x2, y2),
                    texel(x2 + 1, y2),
                    texel(x2, y2 + 1),
                    texel(x2 + 1, y2 + 1),
                ];
                rgba.extend_from_slice(&filter(&quad));
            }
        }
        Self {
            width: half,
            height: half,
            rgba,
        }
    }
}

fn srgb_to_linear_lut() -> &'static [f32; 256] {
    static LUT: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    LUT.get_or_init(|| {
        std::array::from_fn(|i| {
            let c = i as f32 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        })
    })
}

fn linear_to_srgb(l: f32) -> u8 {
    let l = l.clamp(0.0, 1.0);
    let c = if l <= 0.003_130_8 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    };
    (c * 255.0).round() as u8
}

/// Where the first animation frame sits in a texture image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Frame {
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) w: u32,
    pub(crate) h: u32,
    /// Width of the whole image the rectangle refers to.
    pub(crate) image_w: u32,
}

impl Frame {
    /// The same frame in an image `image_w` pixels wide (a map with another resolution).
    pub(crate) fn scaled_to(&self, image_w: u32) -> Self {
        let s = |v: u32| (u64::from(v) * u64::from(image_w) / u64::from(self.image_w)) as u32;
        Self {
            x: s(self.x),
            y: s(self.y),
            w: s(self.w),
            h: s(self.h),
            image_w,
        }
    }

    /// Cuts the frame out of `img`; `None` if it lies outside.
    pub(crate) fn cut(&self, img: Image) -> Option<Image> {
        if self.w == 0 || self.h == 0 || self.x + self.w > img.width || self.y + self.h > img.height
        {
            return None;
        }
        if (self.w, self.h) == (img.width, img.height) {
            return Some(img);
        }
        let mut rgba = Vec::with_capacity((self.w * self.h * 4) as usize);
        for y in self.y..self.y + self.h {
            let start = ((y * img.width + self.x) * 4) as usize;
            rgba.extend_from_slice(&img.rgba[start..start + (self.w * 4) as usize]);
        }
        Some(Image {
            width: self.w,
            height: self.h,
            rgba,
        })
    }
}

/// Decodes `assets/<ns>/textures/<path>.png`.
pub(crate) fn read_png(stack: &AssetStack, loc: &ResourceLocation) -> Result<Image, AssetError> {
    let png = stack.read_asset(loc, "textures", "png")?;
    let decoded = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
        .map_err(|e| AssetError::Image(loc.to_string(), e))?
        .into_rgba8();
    let (width, height) = decoded.dimensions();
    Ok(Image {
        width,
        height,
        rgba: decoded.into_raw(),
    })
}

/// The first animation frame of a `width`×`height` texture, from its `.png.mcmeta`; `None`
/// if it has no `.mcmeta` or no `animation`. An error if the frame lies outside the image.
pub(crate) fn read_frame(
    stack: &AssetStack,
    loc: &ResourceLocation,
    width: u32,
    height: u32,
) -> Result<Option<Frame>, AssetError> {
    let meta_path = format!("{}.mcmeta", loc.asset_path("textures", "png"));
    if !stack.contains(&meta_path) {
        return Ok(None);
    }
    let bytes = stack.read(&meta_path)?;
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    let meta: TextureMeta =
        serde_json::from_slice(bytes).map_err(|e| AssetError::Json(meta_path.into(), e))?;
    let Some(anim) = meta.animation else {
        return Ok(None);
    };
    first_frame(width, height, &anim)
        .map(Some)
        .ok_or_else(|| AssetError::InvalidAsset {
            name: loc.to_string(),
            reason: "animation frame outside the image".into(),
        })
}

/// Decodes a texture and cuts out its first animation frame if it has a `.mcmeta`; also
/// returns that frame's rectangle (for the PBR maps).
pub(crate) fn load_first_frame(
    stack: &AssetStack,
    loc: &ResourceLocation,
) -> Result<(Image, Option<Frame>), AssetError> {
    let img = read_png(stack, loc)?;
    match read_frame(stack, loc, img.width, img.height)? {
        Some(frame) => {
            let cut = frame.cut(img).ok_or_else(|| AssetError::InvalidAsset {
                name: loc.to_string(),
                reason: "animation frame outside the image".into(),
            })?;
            Ok((cut, Some(frame)))
        }
        None => Ok((img, None)),
    }
}

/// Frame `frames[0]` (or 0). Frames run left to right, then top to bottom; the frame size
/// defaults to a square of the image's smaller side.
fn first_frame(width: u32, height: u32, anim: &Animation) -> Option<Frame> {
    let side = width.min(height);
    let fw = anim.width.unwrap_or(side);
    let fh = anim.height.unwrap_or(side);
    if fw == 0 || fh == 0 || fw > width || fh > height {
        return None;
    }
    let index = match anim.frames.first() {
        Some(FrameRef::Index(i)) | Some(FrameRef::Timed { index: i }) => *i,
        None => 0,
    };
    let cols = width / fw;
    let (x, y) = ((index % cols) * fw, (index / cols) * fh);
    if y + fh > height {
        return None;
    }
    Some(Frame {
        x,
        y,
        w: fw,
        h: fh,
        image_w: width,
    })
}

#[derive(serde::Deserialize)]
struct TextureMeta {
    animation: Option<Animation>,
}

#[derive(serde::Deserialize)]
struct Animation {
    #[serde(default)]
    frames: Vec<FrameRef>,
    width: Option<u32>,
    height: Option<u32>,
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum FrameRef {
    Index(u32),
    Timed { index: u32 },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AssetSource;
    use std::path::PathBuf;

    struct Pack(PathBuf);

    impl Pack {
        fn new(tag: &str) -> Self {
            use std::sync::atomic::{AtomicU32, Ordering};
            static N: AtomicU32 = AtomicU32::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let root =
                std::env::temp_dir().join(format!("aktis-tex-{tag}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            std::fs::write(root.join("pack.mcmeta"), r#"{"pack":{"description":""}}"#).unwrap();
            Self(root)
        }

        fn path(&self, name: &str, ext: &str) -> PathBuf {
            let p = self
                .0
                .join(format!("assets/minecraft/textures/{name}.{ext}"));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            p
        }

        /// Writes a PNG whose pixel (x, y) is `f(x, y)`.
        fn png(&self, name: &str, w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) {
            let img = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba(f(x, y)));
            img.save(self.path(name, "png")).unwrap();
        }

        fn file(&self, name: &str, ext: &str, data: &str) {
            std::fs::write(self.path(name, ext), data).unwrap();
        }

        fn stack(&self) -> AssetStack {
            let mut s = AssetStack::new();
            s.push(AssetSource::ResourcePack(self.0.clone())).unwrap();
            s
        }
    }

    impl Drop for Pack {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn loc(s: &str) -> ResourceLocation {
        ResourceLocation::parse(s).unwrap()
    }

    /// Pixel (x, y) of `layer` at mip `level`.
    fn pixel(a: &TextureArray, level: u32, layer: u32, x: u32, y: u32) -> [u8; 4] {
        let s = a.size() >> level;
        let i = ((layer * s * s + y * s + x) * 4) as usize;
        a.mip_data(level)[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn layers_index_and_alpha_kinds() {
        let pack = Pack::new("basic");
        pack.png("block/red", 16, 16, |_, _| [255, 0, 0, 255]);
        pack.png("block/leaves", 16, 16, |x, _| {
            [0, 255, 0, if x < 8 { 0 } else { 255 }]
        });
        pack.png("block/glass", 16, 16, |_, _| [0, 0, 255, 128]);
        let stack = pack.stack();
        let tex = [
            "block/red",
            "block/leaves",
            "block/glass",
            "block/red",
            "block/nope",
        ]
        .map(loc);
        let a = TextureArray::build(&stack, tex);

        assert_eq!(a.size(), 16);
        assert_eq!(a.layer_count(), 4); // missing + 3 unique
        assert_eq!(a.mip_level_count(), 5); // 16, 8, 4, 2, 1
        let red = a.layer(&loc("block/red"));
        assert_ne!(red, MISSING_LAYER);
        assert_eq!(pixel(&a, 0, red, 3, 3), [255, 0, 0, 255]);
        assert_eq!(a.alpha(red), AlphaKind::Opaque);
        assert_eq!(a.alpha(a.layer(&loc("block/leaves"))), AlphaKind::Cutout);
        assert_eq!(
            a.alpha(a.layer(&loc("block/glass"))),
            AlphaKind::Translucent
        );
        assert_eq!(a.layer(&loc("block/nope")), MISSING_LAYER);
        assert_eq!(a.layer(&loc("block/never_requested")), MISSING_LAYER);
        assert_eq!(pixel(&a, 0, MISSING_LAYER, 0, 0), [255, 0, 255, 255]);
        assert_eq!(pixel(&a, 0, MISSING_LAYER, 8, 0), [0, 0, 0, 255]);
        for level in 0..a.mip_level_count() {
            let s = (16 >> level) as usize;
            assert_eq!(a.mip_data(level).len(), 4 * s * s * 4);
        }
    }

    #[test]
    fn mixed_sizes_scale_up_nearest() {
        let pack = Pack::new("sizes");
        // 16×16 split left/right, plus one 32×32 (sets the layer size).
        pack.png("block/small", 16, 16, |x, _| {
            if x < 8 {
                [255, 255, 255, 255]
            } else {
                [0, 0, 0, 255]
            }
        });
        pack.png("block/big", 32, 32, |_, _| [10, 20, 30, 255]);
        let stack = pack.stack();
        let a = TextureArray::build(&stack, ["block/small", "block/big"].map(loc));
        assert_eq!(a.size(), 32);
        let small = a.layer(&loc("block/small"));
        // Source column 7 → target columns 14 and 15; column 8 → 16, 17.
        assert_eq!(pixel(&a, 0, small, 15, 0), [255, 255, 255, 255]);
        assert_eq!(pixel(&a, 0, small, 16, 31), [0, 0, 0, 255]);
        // Missing checker is scaled too: 16 px squares at 32.
        assert_eq!(pixel(&a, 0, MISSING_LAYER, 15, 15), [255, 0, 255, 255]);
        assert_eq!(pixel(&a, 0, MISSING_LAYER, 16, 15), [0, 0, 0, 255]);
    }

    #[test]
    fn animated_texture_uses_first_frame() {
        let pack = Pack::new("anim");
        // 16×48 strip: frame 0 red, 1 green, 2 blue.
        let strip = |_: u32, y: u32| match y / 16 {
            0 => [255, 0, 0, 255],
            1 => [0, 255, 0, 255],
            _ => [0, 0, 255, 255],
        };
        pack.png("block/plain_anim", 16, 48, strip);
        pack.file(
            "block/plain_anim",
            "png.mcmeta",
            r#"{"animation":{"frametime":2}}"#,
        );
        pack.png("block/ordered", 16, 48, strip);
        pack.file(
            "block/ordered",
            "png.mcmeta",
            r#"{"animation":{"frames":[{"index":2,"time":5},0,1]}}"#,
        );
        pack.png("block/meta_only", 16, 16, |_, _| [1, 2, 3, 255]);
        pack.file(
            "block/meta_only",
            "png.mcmeta",
            r#"{"texture":{"blur":false}}"#,
        );
        pack.png("block/bad_frame", 16, 32, strip);
        pack.file(
            "block/bad_frame",
            "png.mcmeta",
            r#"{"animation":{"frames":[5]}}"#,
        );
        let stack = pack.stack();
        let a = TextureArray::build(
            &stack,
            [
                "block/plain_anim",
                "block/ordered",
                "block/meta_only",
                "block/bad_frame",
            ]
            .map(loc),
        );
        assert_eq!(a.size(), 16);
        assert_eq!(
            pixel(&a, 0, a.layer(&loc("block/plain_anim")), 0, 15),
            [255, 0, 0, 255]
        );
        assert_eq!(
            pixel(&a, 0, a.layer(&loc("block/ordered")), 0, 0),
            [0, 0, 255, 255]
        );
        assert_eq!(
            pixel(&a, 0, a.layer(&loc("block/meta_only")), 5, 5),
            [1, 2, 3, 255]
        );
        assert_eq!(a.layer(&loc("block/bad_frame")), MISSING_LAYER);
    }

    #[test]
    fn mips_average_in_linear_light_and_ignore_transparent_colour() {
        let pack = Pack::new("mips");
        // Black/white checker of single pixels → mid grey in linear light (sRGB 188).
        pack.png("block/checker", 2, 2, |x, y| {
            if (x + y) % 2 == 0 {
                [255, 255, 255, 255]
            } else {
                [0, 0, 0, 255]
            }
        });
        // Half transparent black, half opaque red: the mip stays pure red with alpha 128.
        pack.png("block/edge", 2, 2, |x, _| {
            if x == 0 {
                [0, 0, 0, 0]
            } else {
                [255, 0, 0, 255]
            }
        });
        let stack = pack.stack();
        let a = TextureArray::build(&stack, ["block/checker", "block/edge"].map(loc));
        assert_eq!(a.size(), 16); // the 16 px missing texture sets the minimum
        let last = a.mip_level_count() - 1;
        let grey = pixel(&a, last, a.layer(&loc("block/checker")), 0, 0);
        assert!(
            (186..=190).contains(&grey[0]) && grey[0] == grey[1],
            "{grey:?}"
        );
        let edge = pixel(&a, last, a.layer(&loc("block/edge")), 0, 0);
        assert_eq!(&edge[..3], &[255, 0, 0]);
        assert!((127..=128).contains(&edge[3]), "{edge:?}");
    }

    #[test]
    fn non_png_data_falls_back_to_missing() {
        let pack = Pack::new("corrupt");
        pack.file("block/broken", "png", "not a png");
        let stack = pack.stack();
        let a = TextureArray::build(&stack, [loc("block/broken")]);
        assert_eq!(a.layer(&loc("block/broken")), MISSING_LAYER);
        assert_eq!(a.layer_count(), 1);
    }

    #[test]
    fn cap_scales_big_textures_down_with_the_mip_filter() {
        let pack = Pack::new("cap");
        // 512 px: left half red, right half transparent; 1 px green/black stripes below.
        pack.png("block/big", 512, 512, |x, y| {
            if y < 256 {
                if x < 256 {
                    [255, 0, 0, 255]
                } else {
                    [0, 0, 0, 0]
                }
            } else if x % 2 == 0 {
                [0, 255, 0, 255]
            } else {
                [0, 0, 0, 255]
            }
        });
        pack.png("block/small", 16, 16, |x, _| {
            if x < 8 {
                [0, 0, 255, 255]
            } else {
                [255, 255, 255, 255]
            }
        });
        let stack = pack.stack();
        let a = TextureArray::build_capped(&stack, ["block/big", "block/small"].map(loc), 128);
        assert_eq!(a.size(), 128);
        assert_eq!(a.natural_size(), 512);
        assert_eq!(a.downscaled(), 1);
        assert_eq!(a.mip_level_count(), 8); // 128 … 1
        assert_eq!(a.bytes(), texture_array_bytes(3, 128));

        let big = a.layer(&loc("block/big"));
        // Opaque red stays red; transparent stays transparent (colour weighted by alpha).
        assert_eq!(pixel(&a, 0, big, 10, 10), [255, 0, 0, 255]);
        assert_eq!(pixel(&a, 0, big, 100, 10)[3], 0);
        // The stripes average to linear 50 % green: sRGB 188.
        assert_eq!(pixel(&a, 0, big, 10, 100), [0, 188, 0, 255]);
        // Alpha kind comes from the original pixels.
        assert_eq!(a.alpha(big), AlphaKind::Cutout);
        // Small textures are still scaled up nearest-neighbour.
        let small = a.layer(&loc("block/small"));
        assert_eq!(pixel(&a, 0, small, 63, 0), [0, 0, 255, 255]);
        assert_eq!(pixel(&a, 0, small, 64, 0), [255, 255, 255, 255]);

        // Same input, cap above the natural size: no scaling down.
        let full = TextureArray::build_capped(&stack, ["block/big"].map(loc), 512);
        assert_eq!((full.size(), full.downscaled()), (512, 0));
        // Mip 2 of the uncapped array equals level 0 of the capped one.
        let b = full.layer(&loc("block/big"));
        for (x, y) in [(10, 10), (10, 100), (127, 127), (64, 64)] {
            assert_eq!(
                pixel(&full, 2, b, x, y),
                pixel(&a, 0, big, x, y),
                "({x}, {y})"
            );
        }
    }

    #[test]
    fn cap_values_are_clamped_to_powers_of_two() {
        assert_eq!(clamp_texture_size_cap(0), 16);
        assert_eq!(clamp_texture_size_cap(100), 64);
        assert_eq!(clamp_texture_size_cap(128), 128);
        assert_eq!(clamp_texture_size_cap(4096), 512);
        // 1 250 layers at 128 px ≈ 109 MiB, at 256 px ≈ 437 MiB.
        assert_eq!(texture_array_bytes(1250, 128) / (1 << 20), 104);
        assert_eq!(texture_array_bytes(1, 1), 4);
        assert_eq!(texture_array_bytes(1, 2), 20);
    }

    #[test]
    fn pbr_maps_follow_their_albedo_layers() {
        let pack = Pack::new("pbr");
        pack.png("block/plain", 16, 16, |_, _| [200, 200, 200, 255]);
        pack.png("block/shiny", 16, 16, |_, _| [255, 215, 0, 255]);
        // Normal map at twice the albedo resolution: tilted right everywhere.
        pack.png("block/shiny_n", 32, 32, |_, _| [200, 128, 180, 255]);
        pack.png("block/shiny_s", 16, 16, |x, _| {
            if x < 8 {
                [255, 231, 0, 255]
            } else {
                [0, 10, 0, 100]
            }
        });
        // Specular map only.
        pack.png("block/glow", 16, 16, |_, _| [255, 255, 255, 255]);
        pack.png("block/glow_s", 16, 16, |_, _| [0, 0, 0, 254]);
        let stack = pack.stack();
        let a = TextureArray::build(
            &stack,
            ["block/plain", "block/shiny", "block/glow"].map(loc),
        );
        assert!(a.has_pbr());
        assert_eq!(a.pbr_layer_counts(), (1, 2));
        assert_eq!(a.size(), 16); // maps never raise the layer size
        let px = |data: &[u8], level: u32, layer: u32, x: u32, y: u32| -> [u8; 4] {
            let s = a.size() >> level;
            let i = ((layer * s * s + y * s + x) * 4) as usize;
            data[i..i + 4].try_into().unwrap()
        };
        let (plain, shiny, glow) = (
            a.layer(&loc("block/plain")),
            a.layer(&loc("block/shiny")),
            a.layer(&loc("block/glow")),
        );
        let n0 = a.normal_mip_data(0).unwrap();
        let s0 = a.specular_mip_data(0).unwrap();
        assert_eq!(n0.len(), a.mip_data(0).len());
        // Missing maps (and the missing-texture layer) get the defaults.
        for layer in [MISSING_LAYER, plain, glow] {
            assert_eq!(px(n0, 0, layer, 3, 3), crate::DEFAULT_NORMAL);
        }
        assert_eq!(px(s0, 0, plain, 3, 3), crate::DEFAULT_SPECULAR);
        // The 32 px normal map is halved with the normal filter to the 16 px layer.
        assert_eq!(px(n0, 0, shiny, 5, 5), [200, 128, 180, 255]);
        assert_eq!(px(s0, 0, shiny, 2, 0), [255, 231, 0, 255]);
        assert_eq!(px(s0, 0, shiny, 12, 0), [0, 10, 0, 100]);
        assert_eq!(px(s0, 0, glow, 0, 0), [0, 0, 0, 254]);
        // Last mip: the specular filter keeps metal codes valid (2 gold of 4 texels).
        let last = a.mip_level_count() - 1;
        let s_last = a.specular_mip_data(last).unwrap();
        assert_eq!(px(s_last, last, shiny, 0, 0)[1], 231);
        assert_eq!(
            a.bytes(),
            3 * texture_array_bytes(a.layer_count(), a.size())
        );
    }

    #[test]
    fn pbr_maps_use_the_albedo_animation_frame() {
        let pack = Pack::new("pbranim");
        // Two 16×16 frames stacked vertically; frames: [1] picks the bottom one.
        pack.png("block/anim", 16, 32, |_, y| {
            if y < 16 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            }
        });
        pack.file(
            "block/anim",
            "png.mcmeta",
            r#"{"animation": {"frames": [1]}}"#,
        );
        // The normal map has no .mcmeta: cut at the albedo's frame (scaled to 32×64).
        pack.png("block/anim_n", 32, 64, |_, y| {
            if y < 32 {
                [0, 128, 255, 255]
            } else {
                [255, 128, 255, 255]
            }
        });
        // The specular map has its own .mcmeta (frame 0).
        pack.png("block/anim_s", 16, 32, |_, y| {
            if y < 16 {
                [10, 0, 0, 255]
            } else {
                [20, 0, 0, 255]
            }
        });
        pack.file("block/anim_s", "png.mcmeta", r#"{"animation": {}}"#);
        let stack = pack.stack();
        let a = TextureArray::build(&stack, [loc("block/anim")]);
        let layer = a.layer(&loc("block/anim"));
        let at = |data: &[u8]| -> [u8; 4] {
            let i = (layer * 16 * 16 * 4) as usize;
            data[i..i + 4].try_into().unwrap()
        };
        assert_eq!(at(a.mip_data(0)), [0, 0, 255, 255]);
        assert_eq!(at(a.normal_mip_data(0).unwrap()), [255, 128, 255, 255]);
        assert_eq!(at(a.specular_mip_data(0).unwrap()), [10, 0, 0, 255]);
    }

    #[test]
    fn no_maps_means_no_pbr_arrays() {
        let pack = Pack::new("nopbr");
        pack.png("block/plain", 16, 16, |_, _| [1, 2, 3, 255]);
        // A broken map is ignored, not fatal.
        pack.file("block/plain_n", "png", "not a png");
        let a = TextureArray::build(&pack.stack(), [loc("block/plain")]);
        assert!(!a.has_pbr());
        assert_eq!(a.normal_mip_data(0), None);
        assert_eq!(a.pbr_layer_counts(), (0, 0));
        assert_eq!(a.bytes(), texture_array_bytes(2, 16));
    }
}
