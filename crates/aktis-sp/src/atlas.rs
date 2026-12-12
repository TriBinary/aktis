//! The block texture atlas shader packs sample (`gtexture`, `normals`, `specular`).
//!
//! Packs do maths in atlas space (`atlasSize`, `mc_midTexCoord`, parallax within a tile), so
//! the engine gives them a 2D atlas like the game's instead of Aktis's texture array
//! (ADR 0015). Every array layer has the same size (ADR 0009), so the atlas is a grid of
//! equal tiles: layer `l` sits at column `l % columns`, row `l / columns`. Atlas mip `k` is
//! the same grid of each layer's mip `k`, so mips never mix neighbouring tiles. The normal
//! and specular atlases (LabPBR) use the same layout. Animated textures (M20 task 2) rewrite
//! their tile at every mip level when their frame changes ([`Atlas::write_tile`]).

use std::sync::Arc;

use aktis_assets::{TextureAnimations, TextureArray};
use aktis_render::GpuContext;
use glam::Vec2;

/// Errors building an atlas.
#[derive(Debug, thiserror::Error)]
pub enum AtlasError {
    /// The tiles don't fit in the largest texture the device allows.
    #[error("{layers} textures of {tile}×{tile} px don't fit in a {max}×{max} atlas")]
    TooLarge {
        /// Number of layers.
        layers: u32,
        /// Tile size in pixels.
        tile: u32,
        /// Largest atlas side allowed.
        max: u32,
    },
}

/// A 2D atlas built from a [`TextureArray`].
#[derive(Debug, Clone)]
pub struct Atlas {
    tile: u32,
    columns: u32,
    rows: u32,
    layers: u32,
    mips: Vec<Vec<u8>>,
    normal: Option<Vec<Vec<u8>>>,
    specular: Option<Vec<Vec<u8>>>,
    /// The textures have LabPBR maps (kept by [`Self::layout`]).
    maps: bool,
    /// The array's animated layers (M20 task 2).
    animations: Arc<TextureAnimations>,
}

/// The atlas on the GPU.
#[derive(Debug)]
pub struct AtlasTextures {
    /// Colour atlas (`Rgba8Unorm`, all mips): sampled raw, gamma-encoded as stored, like the
    /// game's GL textures (packs linearize themselves, e.g. `pow(albedo, 2.2)`).
    pub albedo: wgpu::Texture,
    /// LabPBR normal atlas (`Rgba8Unorm`), if the textures have maps.
    pub normal: Option<wgpu::Texture>,
    /// LabPBR specular atlas (`Rgba8Unorm`), if the textures have maps.
    pub specular: Option<wgpu::Texture>,
}

impl Atlas {
    /// Lays the array's layers out as a grid at most `max_side` pixels wide and tall
    /// (the device's `max_texture_dimension_2d`).
    pub fn from_array(array: &TextureArray, max_side: u32) -> Result<Self, AtlasError> {
        let layers = array.layer_count();
        let columns = (f64::from(layers).sqrt().ceil() as u32).max(1);
        let rows = layers.div_ceil(columns).max(1);
        Self::with_grid(array, columns, rows, max_side)
    }

    /// The atlas of `array`, a grown copy of the array `old` was built from
    /// ([`TextureArray::extended`], M22 task 2), on `old`'s grid, so every tile it has keeps
    /// its place and texture coordinates: `None` when the new layers don't fit its empty
    /// tiles or the tile size changed (build a new atlas and new geometry then).
    pub fn grown(array: &TextureArray, old: &Atlas, max_side: u32) -> Option<Self> {
        (array.size() == old.tile
            && array.layer_count() <= old.columns * old.rows
            && array.has_pbr() == old.maps)
            .then(|| Self::with_grid(array, old.columns, old.rows, max_side).ok())
            .flatten()
    }

    fn with_grid(
        array: &TextureArray,
        columns: u32,
        rows: u32,
        max_side: u32,
    ) -> Result<Self, AtlasError> {
        let tile = array.size();
        let layers = array.layer_count();
        if columns * tile > max_side || rows * tile > max_side {
            return Err(AtlasError::TooLarge {
                layers,
                tile,
                max: max_side,
            });
        }
        let levels = array.mip_level_count();
        let arrange = |data: &dyn Fn(u32) -> Vec<u8>| -> Vec<Vec<u8>> {
            (0..levels)
                .map(|level| grid(&data(level), tile >> level, layers, columns, rows))
                .collect()
        };
        let mips = arrange(&|l| array.mip_data(l).to_vec());
        let (normal, specular) = if array.has_pbr() {
            (
                Some(arrange(&|l| {
                    array.normal_mip_data(l).expect("pbr").to_vec()
                })),
                Some(arrange(&|l| {
                    array.specular_mip_data(l).expect("pbr").to_vec()
                })),
            )
        } else {
            (None, None)
        };
        Ok(Self {
            tile,
            columns,
            rows,
            layers,
            mips,
            maps: normal.is_some(),
            normal,
            specular,
            animations: array.animations().clone(),
        })
    }

    /// The layout alone (tile grid, no texels): enough for [`Self::uv`] and [`Self::size`],
    /// kept to build the prop layer's vertices after the texels are uploaded.
    pub fn layout(&self) -> Self {
        Self {
            mips: Vec::new(),
            normal: None,
            specular: None,
            animations: self.animations.clone(),
            ..*self
        }
    }

    /// Whether the textures have LabPBR maps (normal and specular atlases).
    pub fn has_maps(&self) -> bool {
        self.maps
    }

    /// The array's animated layers.
    pub fn animations(&self) -> &Arc<TextureAnimations> {
        &self.animations
    }

    /// Writes one layer's tile into an atlas texture laid out like this one, every mip
    /// level, from `data(level)` (`(tile >> level)²` RGBA8 texels).
    pub fn write_tile<'a>(
        &self,
        gpu: &GpuContext,
        texture: &wgpu::Texture,
        layer: u32,
        data: impl Fn(u32) -> std::borrow::Cow<'a, [u8]>,
    ) {
        let (x, y) = self.tile_origin(layer);
        let levels = texture.mip_level_count().min(self.tile.ilog2() + 1);
        for level in 0..levels {
            let s = self.tile >> level;
            let texels = data(level);
            if texels.len() < (4 * s * s) as usize {
                continue;
            }
            gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: level,
                    origin: wgpu::Origin3d {
                        x: x >> level,
                        y: y >> level,
                        z: 0,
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

    /// Atlas size in pixels (the `atlasSize` uniform).
    pub fn size(&self) -> (u32, u32) {
        (self.columns * self.tile, self.rows * self.tile)
    }

    /// Tile (layer) size in pixels.
    pub fn tile_size(&self) -> u32 {
        self.tile
    }

    /// Number of tiles in use (= array layers).
    pub fn layer_count(&self) -> u32 {
        self.layers
    }

    /// Mip levels (down to 1×1 per tile).
    pub fn mip_level_count(&self) -> u32 {
        self.mips.len() as u32
    }

    /// RGBA8 sRGB pixels of mip `level`, rows top to bottom.
    pub fn mip_data(&self, level: u32) -> &[u8] {
        &self.mips[level as usize]
    }

    /// LabPBR normal texels of mip `level`, if the textures have maps.
    pub fn normal_mip_data(&self, level: u32) -> Option<&[u8]> {
        self.normal.as_ref().map(|m| m[level as usize].as_slice())
    }

    /// LabPBR specular texels of mip `level`, if the textures have maps.
    pub fn specular_mip_data(&self, level: u32) -> Option<&[u8]> {
        self.specular.as_ref().map(|m| m[level as usize].as_slice())
    }

    /// Top-left pixel of a layer's tile.
    pub fn tile_origin(&self, layer: u32) -> (u32, u32) {
        (
            (layer % self.columns) * self.tile,
            (layer / self.columns) * self.tile,
        )
    }

    /// Atlas texture coordinates (0..1) of a point `uv` (0..1) within a layer.
    pub fn uv(&self, layer: u32, uv: Vec2) -> Vec2 {
        let (x, y) = self.tile_origin(layer);
        let (w, h) = self.size();
        Vec2::new(
            (x as f32 + uv.x * self.tile as f32) / w as f32,
            (y as f32 + uv.y * self.tile as f32) / h as f32,
        )
    }

    /// Uploads the atlases with all mips.
    pub fn upload(&self, gpu: &GpuContext) -> AtlasTextures {
        let make = |label: &str, format: wgpu::TextureFormat, mips: &[Vec<u8>]| {
            let (w, h) = self.size();
            let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: mips.len() as u32,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            for (level, data) in mips.iter().enumerate() {
                let (lw, lh) = (w >> level, h >> level);
                gpu.queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &texture,
                        mip_level: level as u32,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    data,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(4 * lw),
                        rows_per_image: Some(lh),
                    },
                    wgpu::Extent3d {
                        width: lw,
                        height: lh,
                        depth_or_array_layers: 1,
                    },
                );
            }
            texture
        };
        AtlasTextures {
            albedo: make(
                "aktis shader-pack atlas",
                wgpu::TextureFormat::Rgba8Unorm,
                &self.mips,
            ),
            normal: self.normal.as_ref().map(|m| {
                make(
                    "aktis shader-pack normal atlas",
                    aktis_render::textures::MAP_FORMAT,
                    m,
                )
            }),
            specular: self.specular.as_ref().map(|m| {
                make(
                    "aktis shader-pack specular atlas",
                    aktis_render::textures::MAP_FORMAT,
                    m,
                )
            }),
        }
    }
}

/// Copies `layers` square layers of `size` px (back to back in `src`) into a grid image.
fn grid(src: &[u8], size: u32, layers: u32, columns: u32, rows: u32) -> Vec<u8> {
    let size = size.max(1) as usize;
    let width = columns as usize * size;
    let mut out = vec![0u8; width * rows as usize * size * 4];
    for layer in 0..layers as usize {
        let (cx, cy) = (layer % columns as usize, layer / columns as usize);
        for row in 0..size {
            let s = (layer * size * size + row * size) * 4;
            let d = ((cy * size + row) * width + cx * size) * 4;
            out[d..d + size * 4].copy_from_slice(&src[s..s + size * 4]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_places_layers_row_by_row() {
        // 5 layers of 2×2, each filled with its index: 3 columns × 2 rows.
        let src: Vec<u8> = (0..5u8).flat_map(|l| [l; 16]).collect();
        let out = grid(&src, 2, 5, 3, 2);
        assert_eq!(out.len(), 6 * 4 * 4);
        let px = |x: usize, y: usize| out[(y * 6 + x) * 4];
        assert_eq!(px(0, 0), 0);
        assert_eq!(px(3, 1), 1);
        assert_eq!(px(5, 0), 2);
        assert_eq!(px(1, 2), 3);
        assert_eq!(px(2, 3), 4);
        // The unused sixth tile stays transparent black.
        assert_eq!(&out[(2 * 6 + 4) * 4..(2 * 6 + 4) * 4 + 4], &[0, 0, 0, 0]);
    }
}
