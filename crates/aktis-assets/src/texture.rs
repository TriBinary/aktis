//! Block textures packed into one CPU-side texture array (all layers the same size, with a
//! full mip chain), ready to upload as a 2D array texture.

use std::collections::{BTreeSet, HashMap};

use std::sync::Arc;

use crate::animation::{AnimationMeta, TextureAnimations, TextureMap, TextureMeta, Timeline};
use crate::pbr::{AlbedoAnimation, PbrMaps};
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
    /// Animated layers (M20 task 2), shared with the engines that upload frames.
    animations: Arc<TextureAnimations>,
    /// Where each generated image went, by [`image_key`]: a grown array
    /// ([`Self::extended`], M22 task 2) reuses the rectangles of images it already holds.
    packed: HashMap<u64, PackedImage>,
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
        Self::build_with_images(stack, textures, &[], max_size).0
    }

    /// Like [`Self::build_capped`], also packing `images` made by Aktis (sign text, banner
    /// designs; M16, ADR 0034) into extra layers after the textures. Several images share a
    /// layer (shelf packing, a 2-texel transparent gutter around each image that has room
    /// for one); the layer size rises to fit the largest image, within the cap. An image too
    /// big for a layer is halved until it fits. Returns where each image landed, in
    /// `images`' order.
    pub fn build_with_images(
        stack: &AssetStack,
        textures: impl IntoIterator<Item = ResourceLocation>,
        images: &[RgbaImage],
        max_size: u32,
    ) -> (Self, Vec<PackedImage>) {
        let unique: BTreeSet<ResourceLocation> = textures.into_iter().collect();
        let mut layers = vec![Image::missing()];
        let mut sources = vec![None];
        let mut index = HashMap::with_capacity(unique.len());
        let mut animated = Vec::new();
        for loc in unique {
            match load_animated(stack, &loc) {
                Ok((img, frame, anim)) => {
                    let layer = layers.len() as u32;
                    index.insert(loc.clone(), layer);
                    let source_anim = anim.as_ref().map(|a| AlbedoAnimation {
                        meta: a.meta.clone(),
                        timeline: a.timeline.clone(),
                        width: a.image.width,
                        height: a.image.height,
                    });
                    sources.push(Some((loc, frame, source_anim)));
                    if let Some(a) = anim {
                        animated.push((layer, a));
                    }
                    layers.push(img);
                }
                Err(e) => {
                    log::warn!("texture {loc}: {e}; using the missing texture");
                    index.insert(loc, MISSING_LAYER);
                }
            }
        }
        let cap = clamp_texture_size_cap(max_size);
        let image_need = images
            .iter()
            .map(|i| i.width.max(i.height).next_power_of_two())
            .max()
            .unwrap_or(1);
        let mut packed = Vec::new();
        if !images.is_empty() {
            let texture_need = layers
                .iter()
                .map(|i| i.width.max(i.height))
                .max()
                .unwrap_or(1)
                .next_power_of_two();
            let size = texture_need.max(image_need).min(cap);
            let (pages, rects) = pack_images(images, size, layers.len() as u32);
            log::info!(
                "{} generated images packed into {} layers of {size} px",
                images.len(),
                pages.len()
            );
            for page in pages {
                layers.push(page);
                sources.push(None);
            }
            packed = rects;
        }
        let mut array = Self::from_images(layers, index, cap);
        if !images.is_empty() {
            array.natural_size = array.natural_size.max(image_need);
        }
        let mut anims = TextureAnimations::new(array.size);
        for (layer, a) in animated {
            let Animated {
                image,
                meta,
                timeline,
            } = a;
            anims.push(layer, TextureMap::Albedo, timeline, albedo_filter, |i| {
                meta.rect(image.width, image.height, i)?.cut(&image)
            });
        }
        array.pbr = PbrMaps::build(stack, &sources, array.size, &mut anims);
        if !anims.is_empty() {
            log::info!(
                "{} animated texture layers, {:.1} MiB of frames",
                anims.len(),
                anims.bytes() as f64 / 1048576.0
            );
        }
        array.animations = Arc::new(anims);
        array.packed = images
            .iter()
            .map(image_key)
            .zip(packed.iter().copied())
            .collect();
        (array, packed)
    }

    /// This array grown for `textures` and `images` (M22 task 2, chunk streaming): every
    /// layer it has keeps its place and pixels, missing textures are appended in name
    /// order, images it already holds keep their rectangles and new ones are packed into
    /// new layers. Geometry built against `self` stays right with the result. `None` when a
    /// fresh build would differ in more than added layers: bigger layers (under the cap of
    /// `max_size`) or LabPBR maps (`self` has some, or a new texture does).
    pub fn extended(
        &self,
        stack: &AssetStack,
        textures: impl IntoIterator<Item = ResourceLocation>,
        images: &[RgbaImage],
        max_size: u32,
    ) -> Option<(Self, Vec<PackedImage>)> {
        let cap = clamp_texture_size_cap(max_size);
        if self.pbr.is_some() || self.size > cap {
            return None;
        }
        let fresh: BTreeSet<ResourceLocation> = textures
            .into_iter()
            .filter(|l| !self.index.contains_key(l))
            .collect();
        let first = self.layer_count();
        let mut layers: Vec<Image> = Vec::new();
        let mut sources = vec![None; first as usize];
        let mut index = self.index.clone();
        let mut animated = Vec::new();
        for loc in fresh {
            match load_animated(stack, &loc) {
                Ok((img, frame, anim)) => {
                    let layer = first + layers.len() as u32;
                    index.insert(loc.clone(), layer);
                    let source_anim = anim.as_ref().map(|a| AlbedoAnimation {
                        meta: a.meta.clone(),
                        timeline: a.timeline.clone(),
                        width: a.image.width,
                        height: a.image.height,
                    });
                    sources.push(Some((loc, frame, source_anim)));
                    if let Some(a) = anim {
                        animated.push((layer, a));
                    }
                    layers.push(img);
                }
                Err(e) => {
                    log::warn!("texture {loc}: {e}; using the missing texture");
                    index.insert(loc, MISSING_LAYER);
                }
            }
        }
        let own = layers
            .iter()
            .map(|i| i.width.max(i.height))
            .max()
            .unwrap_or(1)
            .next_power_of_two();
        // Images it holds keep their place; new ones (each once) go to new layers.
        let mut packed = self.packed.clone();
        let mut new_images: Vec<RgbaImage> = Vec::new();
        let mut new_keys = Vec::new();
        for img in images {
            let key = image_key(img);
            if !packed.contains_key(&key) && !new_keys.contains(&key) {
                new_keys.push(key);
                new_images.push(img.clone());
            }
        }
        let image_need = new_images
            .iter()
            .map(|i| i.width.max(i.height).next_power_of_two())
            .max()
            .unwrap_or(1);
        // A fresh build would pick bigger layers.
        if own.max(image_need).min(cap) > self.size {
            return None;
        }
        if !new_images.is_empty() {
            let at = first + layers.len() as u32;
            let (pages, rects) = pack_images(&new_images, self.size, at);
            for page in pages {
                layers.push(page);
                sources.push(None);
            }
            packed.extend(new_keys.into_iter().zip(rects));
        }
        // New LabPBR maps would need maps for every layer: a fresh build instead.
        let mut scratch = TextureAnimations::new(self.size);
        if PbrMaps::build(stack, &sources, self.size, &mut scratch).is_some() {
            return None;
        }
        let added = layers.len();
        let (mips, alpha, downscaled) = layer_mips(layers, self.size);
        let mut grown = self.clone();
        for (level, data) in grown.mips.iter_mut().zip(mips) {
            level.extend(data);
        }
        grown.alpha.extend(alpha);
        grown.index = index;
        grown.downscaled += downscaled;
        grown.natural_size = self.natural_size.max(own).max(image_need);
        let mut anims = (*self.animations).clone();
        for (layer, a) in animated {
            let Animated {
                image,
                meta,
                timeline,
            } = a;
            anims.push(layer, TextureMap::Albedo, timeline, albedo_filter, |i| {
                meta.rect(image.width, image.height, i)?.cut(&image)
            });
        }
        grown.animations = Arc::new(anims);
        let rects = images.iter().map(|i| packed[&image_key(i)]).collect();
        grown.packed = packed;
        if added > 0 {
            log::info!(
                "texture array grown by {added} layers to {}",
                grown.layer_count()
            );
        }
        Some((grown, rects))
    }

    fn from_images(images: Vec<Image>, index: HashMap<ResourceLocation, u32>, cap: u32) -> Self {
        let natural_size = images
            .iter()
            .map(|i| i.width.max(i.height))
            .max()
            .unwrap_or(1)
            .next_power_of_two();
        let size = natural_size.min(cap);
        let (mips, alpha, downscaled) = layer_mips(images, size);
        if downscaled > 0 {
            log::info!(
                "{downscaled} textures scaled down to the {size} px layer size \
                 (largest needs {natural_size} px)"
            );
        }
        Self {
            size,
            natural_size,
            downscaled,
            mips,
            alpha,
            index,
            pbr: None,
            animations: Arc::default(),
            packed: HashMap::new(),
        }
    }

    /// The animated layers (`.mcmeta` `animation`; M20 task 2): each frame's mips, ready to
    /// write into a layer when its frame changes. The array itself holds the first frames.
    pub fn animations(&self) -> &Arc<TextureAnimations> {
        &self.animations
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

    /// Whether this array holds every layer of `old` in its place with the same pixels,
    /// alpha and names, at the same size, maybe with layers added after them
    /// ([`Self::extended`]): geometry built against `old` then draws right with this one
    /// uploaded (a moved selection keeps the engines' geometry, M22 tasks 1 and 2).
    /// LabPBR maps must match whole. Animations follow the layers, so they aren't compared.
    pub fn keeps_layers(&self, old: &Self) -> bool {
        let n = old.layer_count() as usize;
        self.size == old.size
            && self.alpha.len() >= n
            && self.alpha[..n] == old.alpha[..]
            && old.index.iter().all(|(k, v)| self.index.get(k) == Some(v))
            && self.pbr == old.pbr
            && self.mips.len() == old.mips.len()
            && self
                .mips
                .iter()
                .zip(&old.mips)
                .all(|(a, b)| a.len() >= b.len() && a[..b.len()] == b[..])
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

/// Transparent border around each packed image, in texels (keeps the first mip level from
/// mixing neighbours).
const PACK_GUTTER: u32 = 2;

/// An RGBA8 (sRGB, straight alpha) image: a texture read with [`read_image`], or one Aktis
/// makes (sign text, banner designs) for [`TextureArray::build_with_images`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaImage {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Pixels, rows top to bottom, 4 bytes each.
    pub rgba: Vec<u8>,
}

impl RgbaImage {
    /// A fully transparent image.
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            rgba: vec![0; (width * height * 4) as usize],
        }
    }

    /// The pixel at (`x`, `y`); transparent outside the image.
    pub fn pixel(&self, x: i64, y: i64) -> [u8; 4] {
        if x < 0 || y < 0 || x >= i64::from(self.width) || y >= i64::from(self.height) {
            return [0; 4];
        }
        let i = ((y as usize) * self.width as usize + x as usize) * 4;
        self.rgba[i..i + 4].try_into().expect("4 bytes")
    }

    /// Sets the pixel at (`x`, `y`); outside the image does nothing.
    pub fn set(&mut self, x: i64, y: i64, p: [u8; 4]) {
        if x < 0 || y < 0 || x >= i64::from(self.width) || y >= i64::from(self.height) {
            return;
        }
        let i = ((y as usize) * self.width as usize + x as usize) * 4;
        self.rgba[i..i + 4].copy_from_slice(&p);
    }

    /// Draws `p` over the pixel at (`x`, `y`) ("over" blending in sRGB, as the game's
    /// framebuffer does); outside the image does nothing.
    pub fn blend(&mut self, x: i64, y: i64, p: [u8; 4]) {
        let d = self.pixel(x, y);
        let (sa, da) = (f32::from(p[3]) / 255.0, f32::from(d[3]) / 255.0);
        let a = sa + da * (1.0 - sa);
        if a <= 0.0 {
            return;
        }
        let mut out = [0u8; 4];
        for c in 0..3 {
            let v = (f32::from(p[c]) * sa + f32::from(d[c]) * da * (1.0 - sa)) / a;
            out[c] = v.round().clamp(0.0, 255.0) as u8;
        }
        out[3] = (a * 255.0).round() as u8;
        self.set(x, y, out);
    }

    /// Half the size (rounded up), each pixel the alpha-weighted mean of up to 2×2 pixels in
    /// linear light.
    pub fn halved(&self) -> Self {
        let (w, h) = (
            self.width.div_ceil(2).max(1),
            self.height.div_ceil(2).max(1),
        );
        let mut out = Self::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let (x2, y2) = (i64::from(2 * x), i64::from(2 * y));
                let quad = [
                    self.pixel(x2, y2),
                    self.pixel(x2 + 1, y2),
                    self.pixel(x2, y2 + 1),
                    self.pixel(x2 + 1, y2 + 1),
                ];
                out.set(i64::from(x), i64::from(y), albedo_filter(&quad));
            }
        }
        out
    }
}

impl From<Image> for RgbaImage {
    fn from(i: Image) -> Self {
        Self {
            width: i.width,
            height: i.height,
            rgba: i.rgba,
        }
    }
}

/// Decodes a whole texture image, `assets/<ns>/textures/<path>.png` (no animation frame
/// cut out): font pages, banner patterns.
pub fn read_image(stack: &AssetStack, loc: &ResourceLocation) -> Result<RgbaImage, AssetError> {
    read_png(stack, loc).map(RgbaImage::from)
}

/// `images` at `size` px layers with their mip chains (each level's layers back to back),
/// alpha kinds and how many were scaled down.
fn layer_mips(images: Vec<Image>, size: u32) -> (Vec<Vec<u8>>, Vec<AlphaKind>, u32) {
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
    let mip_levels = size.ilog2() + 1;
    let mut mips = Vec::with_capacity(mip_levels as usize);
    if base.is_empty() {
        mips.resize(mip_levels as usize, Vec::new());
        return (mips, alpha, downscaled);
    }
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
    (mips, alpha, downscaled)
}

/// A generated image's key for [`TextureArray::extended`]: its size and pixels, hashed.
fn image_key(img: &RgbaImage) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (img.width, img.height, &img.rgba).hash(&mut h);
    h.finish()
}

/// Where a packed image landed in the array.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PackedImage {
    /// Its layer.
    pub layer: u32,
    /// Its rectangle in the layer's UVs: `u0, v0, u1, v1` (v down).
    pub uv: [f32; 4],
}

/// Shelf-packs `images` into `size`×`size` layers numbered from `first_layer`.
fn pack_images(
    images: &[RgbaImage],
    size: u32,
    first_layer: u32,
) -> (Vec<Image>, Vec<PackedImage>) {
    let g = PACK_GUTTER;
    // Halve images that don't fit a layer.
    let fitted: Vec<std::borrow::Cow<'_, RgbaImage>> = images
        .iter()
        .map(|img| {
            let mut img = std::borrow::Cow::Borrowed(img);
            while img.width > size || img.height > size {
                if img.width <= 1 && img.height <= 1 {
                    break;
                }
                img = std::borrow::Cow::Owned(img.halved());
            }
            img
        })
        .collect();
    let mut order: Vec<usize> = (0..images.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse((fitted[i].height, fitted[i].width)));
    let mut pages: Vec<Image> = Vec::new();
    let mut rects = vec![
        PackedImage {
            layer: 0,
            uv: [0.0; 4]
        };
        images.len()
    ];
    let (mut x, mut y, mut shelf) = (size, 0u32, 0u32);
    for i in order {
        let img = &fitted[i];
        // An image filling the layer (a 64 px banner in a 64 px layer) goes without gutter.
        let g = if img.width + 2 * g <= size && img.height + 2 * g <= size {
            g
        } else {
            0
        };
        let (cw, ch) = (img.width + 2 * g, img.height + 2 * g);
        if x + cw > size {
            // Next shelf, or a new layer.
            y += shelf;
            x = 0;
            shelf = 0;
        }
        if pages.is_empty() || y + ch > size {
            pages.push(Image::solid(size, [0; 4]));
            x = 0;
            y = 0;
            shelf = 0;
        }
        let page = pages.last_mut().expect("a page");
        for py in 0..img.height {
            for px in 0..img.width {
                let (tx, ty) = (x + g + px, y + g + py);
                let s = img.pixel(i64::from(px), i64::from(py));
                let d = ((ty * size + tx) * 4) as usize;
                page.rgba[d..d + 4].copy_from_slice(&s);
            }
        }
        let f = size as f32;
        rects[i] = PackedImage {
            layer: first_layer + pages.len() as u32 - 1,
            uv: [
                (x + g) as f32 / f,
                (y + g) as f32 / f,
                (x + g + img.width) as f32 / f,
                (y + g + img.height) as f32 / f,
            ],
        };
        x += cw;
        shelf = shelf.max(ch);
    }
    (pages, rects)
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
    pub(crate) fn cut(&self, img: &Image) -> Option<Image> {
        if self.w == 0 || self.h == 0 || self.x + self.w > img.width || self.y + self.h > img.height
        {
            return None;
        }
        if (self.w, self.h) == (img.width, img.height) {
            return Some(img.clone());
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

/// The `animation` section of a texture's `.png.mcmeta`; `None` without one.
pub(crate) fn read_animation(
    stack: &AssetStack,
    loc: &ResourceLocation,
) -> Result<Option<AnimationMeta>, AssetError> {
    let meta_path = format!("{}.mcmeta", loc.asset_path("textures", "png"));
    if !stack.contains(&meta_path) {
        return Ok(None);
    }
    let bytes = stack.read(&meta_path)?;
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    let meta: TextureMeta =
        serde_json::from_slice(bytes).map_err(|e| AssetError::Json(meta_path.into(), e))?;
    Ok(meta.animation)
}

/// The first animation frame of a `width`×`height` texture with animation `anim`. An error
/// if the frame lies outside the image.
pub(crate) fn first_frame_of(
    loc: &ResourceLocation,
    anim: &AnimationMeta,
    width: u32,
    height: u32,
) -> Result<Frame, AssetError> {
    anim.rect(width, height, anim.first_index())
        .ok_or_else(|| AssetError::InvalidAsset {
            name: loc.to_string(),
            reason: "animation frame outside the image".into(),
        })
}

/// An animated texture's whole image and play order, kept to cut its other frames.
pub(crate) struct Animated {
    pub(crate) image: Image,
    pub(crate) meta: AnimationMeta,
    pub(crate) timeline: Timeline,
}

/// Decodes a texture and cuts out its first animation frame if it has a `.mcmeta`; also
/// returns that frame's rectangle (for the PBR maps) and, when the frame changes over time,
/// the whole image and play order.
pub(crate) fn load_animated(
    stack: &AssetStack,
    loc: &ResourceLocation,
) -> Result<(Image, Option<Frame>, Option<Animated>), AssetError> {
    let img = read_png(stack, loc)?;
    let Some(meta) = read_animation(stack, loc)? else {
        return Ok((img, None, None));
    };
    let frame = first_frame_of(loc, &meta, img.width, img.height)?;
    let timeline = Timeline::new(&meta, img.width, img.height, &loc.to_string());
    let cut = frame.cut(&img).ok_or_else(|| AssetError::InvalidAsset {
        name: loc.to_string(),
        reason: "animation frame outside the image".into(),
    })?;
    let animated = timeline.map(|timeline| Animated {
        image: img,
        meta,
        timeline,
    });
    Ok((cut, Some(frame), animated))
}

/// Decodes a texture and cuts out its first animation frame if it has a `.mcmeta`; also
/// returns that frame's rectangle.
pub(crate) fn load_first_frame(
    stack: &AssetStack,
    loc: &ResourceLocation,
) -> Result<(Image, Option<Frame>), AssetError> {
    load_animated(stack, loc).map(|(img, frame, _)| (img, frame))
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

    fn solid_image(w: u32, h: u32, p: [u8; 4]) -> RgbaImage {
        let mut img = RgbaImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                img.set(i64::from(x), i64::from(y), p);
            }
        }
        img
    }

    #[test]
    fn generated_images_share_layers_and_raise_the_size() {
        let pack = Pack::new("packed");
        pack.png("block/red", 16, 16, |_, _| [255, 0, 0, 255]);
        let stack = pack.stack();
        let images = [
            solid_image(94, 42, [10, 20, 30, 255]),
            solid_image(94, 42, [40, 50, 60, 255]),
            solid_image(8, 8, [70, 80, 90, 255]),
        ];
        let (a, rects) = TextureArray::build_with_images(&stack, [loc("block/red")], &images, 128);
        // The 94 px images need 128 px layers; the block texture is scaled up to them.
        assert_eq!(a.size(), 128);
        assert_eq!(a.natural_size(), 128);
        assert_eq!(a.layer_count(), 3); // missing, red, one page
        assert_eq!(
            pixel(&a, 0, a.layer(&loc("block/red")), 100, 100),
            [255, 0, 0, 255]
        );
        for (img, r) in images.iter().zip(&rects) {
            assert_eq!(r.layer, 2);
            let (x, y) = ((r.uv[0] * 128.0) as u32, (r.uv[1] * 128.0) as u32);
            assert_eq!(((r.uv[2] - r.uv[0]) * 128.0).round() as u32, img.width);
            assert_eq!(((r.uv[3] - r.uv[1]) * 128.0).round() as u32, img.height);
            assert_eq!(pixel(&a, 0, 2, x, y), img.pixel(0, 0));
            assert_eq!(
                pixel(&a, 0, 2, x + img.width - 1, y + img.height - 1),
                img.pixel(0, 0)
            );
            // The gutter stays transparent.
            assert_eq!(pixel(&a, 0, 2, x - 1, y)[3], 0);
        }
        // Rectangles don't overlap.
        for (i, a) in rects.iter().enumerate() {
            for b in &rects[i + 1..] {
                let apart = a.uv[2] <= b.uv[0]
                    || b.uv[2] <= a.uv[0]
                    || a.uv[3] <= b.uv[1]
                    || b.uv[3] <= a.uv[1];
                assert!(apart, "{a:?} overlaps {b:?}");
            }
        }
        assert_eq!(a.alpha(2), AlphaKind::Cutout);
    }

    #[test]
    fn generated_images_fill_more_layers_and_shrink_under_the_cap() {
        let pack = Pack::new("packed-cap");
        pack.png("block/red", 16, 16, |_, _| [255, 0, 0, 255]);
        let stack = pack.stack();
        // Four 60×60 images: one per 64 px layer.
        let images: Vec<_> = (0..4)
            .map(|i| solid_image(60, 60, [i, 0, 0, 255]))
            .collect();
        let (a, rects) = TextureArray::build_with_images(&stack, [loc("block/red")], &images, 128);
        assert_eq!(a.size(), 64);
        assert_eq!(
            rects.iter().map(|r| r.layer).collect::<Vec<_>>(),
            [2, 3, 4, 5]
        );
        // A 64 px image fills a 64 px layer without gutter.
        let (a, rects) = TextureArray::build_with_images(
            &stack,
            [loc("block/red")],
            &[solid_image(64, 64, [9, 9, 9, 255])],
            128,
        );
        assert_eq!(a.size(), 64);
        assert_eq!(rects[0].uv, [0.0, 0.0, 1.0, 1.0]);
        // Under a 32 px cap a 94 px image is halved twice (24 × 11).
        let (a, rects) = TextureArray::build_with_images(
            &stack,
            [loc("block/red")],
            &[solid_image(94, 42, [1, 2, 3, 255])],
            32,
        );
        assert_eq!(a.size(), 32);
        assert_eq!(a.natural_size(), 128);
        let w = ((rects[0].uv[2] - rects[0].uv[0]) * 32.0).round() as u32;
        let h = ((rects[0].uv[3] - rects[0].uv[1]) * 32.0).round() as u32;
        assert_eq!((w, h), (24, 11));
    }

    #[test]
    fn keeps_layers_compares_names_and_pixels() {
        let pack = Pack::new("same-layers");
        pack.png("block/red", 16, 16, |_, _| [255, 0, 0, 255]);
        pack.png("block/blue", 16, 16, |_, _| [0, 0, 255, 255]);
        let stack = pack.stack();
        let red = |c: [u8; 4]| {
            let images = [solid_image(8, 8, c)];
            TextureArray::build_with_images(&stack, [loc("block/red")], &images, 128).0
        };
        let a = red([1, 2, 3, 255]);
        assert!(a.keeps_layers(&red([1, 2, 3, 255])));
        // Other generated pixels (sign text, say) differ.
        assert!(!a.keeps_layers(&red([9, 2, 3, 255])));
        // Another texture sorted before the image page shifts it.
        let both = TextureArray::build_with_images(
            &stack,
            [loc("block/red"), loc("block/blue")],
            &[solid_image(8, 8, [1, 2, 3, 255])],
            128,
        )
        .0;
        assert!(!both.keeps_layers(&a));
    }

    #[test]
    fn an_extended_array_keeps_its_layers_and_appends() {
        let pack = Pack::new("extend");
        pack.png("block/red", 16, 16, |_, _| [255, 0, 0, 255]);
        pack.png("block/blue", 16, 16, |_, _| [0, 0, 255, 255]);
        pack.png("block/big", 32, 32, |_, _| [0, 255, 0, 255]);
        let stack = pack.stack();
        let sign = solid_image(8, 8, [1, 2, 3, 255]);
        let (a, rects) = TextureArray::build_with_images(
            &stack,
            [loc("block/red")],
            std::slice::from_ref(&sign),
            128,
        );
        let banner = solid_image(8, 8, [4, 5, 6, 255]);
        let (b, moved) = a
            .extended(
                &stack,
                [loc("block/red"), loc("block/blue")],
                &[banner.clone(), sign.clone()],
                128,
            )
            .unwrap();
        assert!(b.keeps_layers(&a));
        assert_eq!(b.layer(&loc("block/blue")), a.layer_count());
        // The sign keeps its place; the banner goes to a new page after blue.
        assert_eq!(moved[1], rects[0]);
        assert_eq!(moved[0].layer, a.layer_count() + 1);
        assert_eq!(b.layer_count(), a.layer_count() + 2);
        // Nothing new: the same layers.
        let (c, again) = b
            .extended(&stack, [loc("block/blue")], &[sign], 128)
            .unwrap();
        assert_eq!(c.layer_count(), b.layer_count());
        assert_eq!(again[0], rects[0]);
        // A bigger texture would make bigger layers: a fresh build instead.
        assert!(a.extended(&stack, [loc("block/big")], &[], 128).is_none());
    }

    #[test]
    fn rgba_image_blends_and_halves() {
        let mut img = RgbaImage::new(3, 1);
        img.set(0, 0, [255, 0, 0, 255]);
        img.blend(0, 0, [0, 0, 255, 128]);
        let p = img.pixel(0, 0);
        assert_eq!(p[3], 255);
        assert!(
            p[0] > 120 && p[0] < 135 && p[2] > 120 && p[2] < 135,
            "{p:?}"
        );
        img.blend(1, 0, [0, 255, 0, 255]);
        assert_eq!(img.pixel(1, 0), [0, 255, 0, 255]);
        assert_eq!(img.pixel(-1, 0), [0; 4]);
        let half = img.halved();
        assert_eq!((half.width, half.height), (2, 1));
        assert_eq!(half.pixel(1, 0), [0; 4]); // the transparent third column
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

    #[test]
    fn animated_layers_carry_every_frame() {
        let pack = Pack::new("frames");
        // Three 16 px frames: red, green, blue; frametime 2.
        let strip = |_: u32, y: u32| match y / 16 {
            0 => [255, 0, 0, 255],
            1 => [0, 255, 0, 255],
            _ => [0, 0, 255, 255],
        };
        pack.png("block/glow", 16, 48, strip);
        pack.file(
            "block/glow",
            "png.mcmeta",
            r#"{"animation":{"frametime":2}}"#,
        );
        // A larger texture raises the layer to 32 px: frames are scaled like layers.
        pack.png("block/big", 32, 32, |_, _| [9, 9, 9, 255]);
        // Its normal map follows the albedo's order; its specular map has its own.
        pack.png("block/glow_n", 16, 48, |_, y| {
            [(y / 16) as u8 * 100, 128, 255, 255]
        });
        pack.png("block/glow_s", 16, 32, |_, y| {
            [(y / 16) as u8 * 50, 0, 0, 255]
        });
        pack.file(
            "block/glow_s",
            "png.mcmeta",
            r#"{"animation":{"frames":[{"index":1,"time":5},0]}}"#,
        );
        // A still texture with a one-frame animation doesn't animate.
        pack.png("block/still", 16, 32, strip);
        pack.file(
            "block/still",
            "png.mcmeta",
            r#"{"animation":{"frames":[1]}}"#,
        );
        let stack = pack.stack();
        let a = TextureArray::build(&stack, ["block/glow", "block/big", "block/still"].map(loc));
        let anims = a.animations();
        let glow = a.layer(&loc("block/glow"));
        assert_eq!(anims.size(), 32);
        let targets: Vec<_> = (0..anims.len()).map(|i| anims.target(i)).collect();
        assert_eq!(
            targets,
            [
                (glow, TextureMap::Albedo),
                (glow, TextureMap::Normal),
                (glow, TextureMap::Specular)
            ]
        );
        let first = |i: usize, tick: u64, level: u32| -> [u8; 4] {
            anims.texels(i, anims.state(i, tick), level)[..4]
                .try_into()
                .unwrap()
        };
        // Tick 0 is what the array holds.
        assert_eq!(first(0, 0, 0), pixel(&a, 0, glow, 0, 0));
        assert_eq!(first(0, 2, 0), [0, 255, 0, 255]);
        assert_eq!(first(0, 5, 0), [0, 0, 255, 255]);
        assert_eq!(first(0, 6, 0), [255, 0, 0, 255], "loops");
        // Every mip level is there, 32 px down to 1.
        assert_eq!(anims.texels(0, anims.state(0, 2), 0).len(), 32 * 32 * 4);
        assert_eq!(anims.texels(0, anims.state(0, 2), 5).len(), 4);
        assert_eq!(first(0, 2, 5), [0, 255, 0, 255]);
        // Normal: the albedo's timing; specular: its own (frame 1 for 5 ticks, then 0).
        assert_eq!(first(1, 2, 0)[0], 100);
        assert_eq!(first(2, 4, 0)[0], 50);
        assert_eq!(first(2, 5, 0)[0], 0);
        assert!(anims.bytes() > 0);
    }
}
