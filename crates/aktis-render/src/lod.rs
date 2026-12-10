//! Far terrain for the renderers (M8, ADR 0019): [`LodPalette`] (task 5), one colour per
//! block state for far columns, which have no texture; [`mesh_far`] (task 6), the columns as
//! boxes for the preview.

use aktis_assets::{BakedQuad, MISSING_LAYER, ResourceLocation, TextureArray};
use aktis_world::{AIR, BiomeId, BlockId, BlockStates};

use crate::mesh::assets::Entry;
use crate::mesh::{MeshAssets, TintKind};

mod mesh;
pub use mesh::{
    ChunkMask, FarMesh, FarTile, FarVertex, SURFACE_FLAG, Span, Spans, TILE_BLOCKS, TILE_CHUNKS,
    WALL_BOTTOM, WATER_ALPHA, Y_BIAS, mesh_far, spans, surface,
};

/// Linear RGB colour of a far column's block.
pub type LinearRgb = [f32; 3];

/// One linear RGB colour per block state, for far columns (M8 task 5).
///
/// | State | Colour |
/// |---|---|
/// | A model with up-facing quads | Mean of the topmost up-facing quads' textures (first weighted choice of each part), coverage-weighted (alpha), in linear space, × the tint on tinted quads |
/// | No up-facing quad, waterlogged (seagrass, kelp…) | The water colour |
/// | No up-facing quad otherwise (torches, walls of a sign…) | The same mean over all its quads |
/// | Water, lava (no model geometry) | Mean of the still texture × the fluid's tint (water: the biome's, plains blue in [`Self::color`]) |
/// | `snowy=true` (grass block, podzol, mycelium under a snow layer, which doesn't stop motion so the heightmap skips it) | The snow texture's mean, else [`LodPalette::SNOW`] |
/// | No model, no usable texture, or air | [`LodPalette::GREY`] |
///
/// Means use the texture array's full-size layers (the whole texture, not the quad's UV
/// rectangle) and skip the missing-texture layer.
///
/// Biomes (M10 task 4): the tinted share of each colour is kept apart, so
/// [`Self::color_in`] gives a state's colour in any biome of the grid's table, with the
/// biome's colours from the mesh assets ([`MeshAssets::biomes`]). Far columns aren't
/// blended; swamp grass is the mean of its two greens.
#[derive(Debug, Clone, PartialEq)]
pub struct LodPalette {
    colors: Vec<LinearRgb>,
    /// States holding water (water, waterlogged blocks): drawn as a translucent surface.
    water: Vec<bool>,
    /// Per state: untinted share, tinted share before the tint, and the tint's kind.
    split: Vec<(LinearRgb, LinearRgb, TintKind)>,
    /// Per biome: linear grass, foliage, dry foliage and water tints, and the sRGB water
    /// tint. Empty without biome colours.
    biomes: Vec<([LinearRgb; 4], [u8; 3])>,
    /// Per state: light level 0–15 (M22 task 6), as the detail mesh's glow: the state's
    /// level, lava's 15, or a model element's `light_emission`, whichever is brightest.
    light: Vec<u8>,
}

impl LodPalette {
    /// Neutral grey (sRGB 128) for states without a usable model or texture.
    pub const GREY: LinearRgb = [0.215_860_5; 3];

    /// Snow (the 26.3 snow texture's mean, about sRGB `#F9FEFE`) when the world uses no
    /// snow block, so the texture isn't loaded.
    pub const SNOW: LinearRgb = [0.947, 0.991, 0.991];

    /// The palette of every state in `assets` (indexed like the block-state table they were
    /// built from), with `states` naming them.
    pub fn build_for(assets: &MeshAssets, states: &BlockStates) -> Self {
        let mut palette = Self::build(assets);
        let snow = ResourceLocation::parse("block/snow")
            .ok()
            .map(|t| assets.textures().layer(&t))
            .filter(|&l| l != MISSING_LAYER)
            .and_then(|l| LayerMeans::new(assets.textures()).layer(l).mean())
            .unwrap_or(Self::SNOW);
        for (id, state) in states.iter() {
            if state.properties.get("snowy").map(String::as_str) == Some("true")
                && let Some(c) = palette.colors.get_mut(usize::from(id))
            {
                *c = snow;
                palette.split[usize::from(id)] = (snow, [0.0; 3], TintKind::Fixed([255; 3]));
            }
        }
        palette
    }

    /// The palette from the models alone (no snow rule; [`Self::build_for`] adds it).
    pub fn build(assets: &MeshAssets) -> Self {
        let textures = assets.textures();
        let mut means = LayerMeans::new(textures);
        let grey = (Self::GREY, [0.0; 3], TintKind::Fixed([255; 3]));
        let split: Vec<(LinearRgb, LinearRgb, TintKind)> = (0..assets.state_count())
            .map(|id| {
                let id = id as BlockId;
                if id == AIR {
                    return grey;
                }
                color_of(assets, assets.entry(id), &mut means).unwrap_or(grey)
            })
            .collect();
        let colors = split
            .iter()
            .map(|&(u, t, kind)| combine(u, t, kind.plains().map(srgb_to_linear)))
            .collect();
        let water = (0..assets.state_count())
            .map(|id| {
                assets
                    .entry(id as BlockId)
                    .fluid
                    .is_some_and(|f| f.kind == crate::mesh::fluid::FluidKind::Water)
            })
            .collect();
        let light = (0..assets.state_count())
            .map(|id| {
                let e = assets.entry(id as BlockId);
                let lava = e
                    .fluid
                    .is_some_and(|f| f.kind == crate::mesh::fluid::FluidKind::Lava);
                let model = e
                    .parts
                    .iter()
                    .flat_map(|p| &p.baked)
                    .flat_map(|m| &m.quads)
                    .map(|q| q.light_emission)
                    .max()
                    .unwrap_or(0);
                e.light.max(model).max(if lava { 15 } else { 0 })
            })
            .collect();
        let biomes = assets.biomes().map_or_else(Vec::new, |b| {
            (0..b.biome_count())
                .map(|i| {
                    let t = b.tints(i as BiomeId);
                    let lin = |c: [u8; 3]| c.map(srgb_to_linear);
                    let grass = match t.modifier {
                        aktis_assets::GrassModifier::Swamp => {
                            let (a, c) = (lin([0x4C, 0x76, 0x3C]), lin([0x6A, 0x70, 0x39]));
                            [0, 1, 2].map(|k| (a[k] + c[k]) / 2.0)
                        }
                        _ => lin(t.grass_at(0, 0)),
                    };
                    (
                        [grass, lin(t.foliage), lin(t.dry_foliage), lin(t.water)],
                        t.water,
                    )
                })
                .collect()
        });
        Self {
            colors,
            water,
            split,
            biomes,
            light,
        }
    }

    /// A palette from colours and water flags per state id (generated worlds, tests).
    pub fn from_colors(colors: Vec<LinearRgb>, water: Vec<bool>) -> Self {
        Self {
            colors,
            water,
            split: Vec::new(),
            biomes: Vec::new(),
            light: Vec::new(),
        }
    }

    /// Sets each state's light level (generated worlds, tests; [`Self::build`] reads them
    /// from the assets).
    pub fn with_light(mut self, light: Vec<u8>) -> Self {
        self.light = light;
        self
    }

    /// The light level 0–15 of state `id` (0 for ids it doesn't know).
    pub fn light(&self, id: BlockId) -> u8 {
        self.light.get(usize::from(id)).copied().unwrap_or(0)
    }

    /// The colour of block state `id` in biome `biome` (M10): its tinted share takes the
    /// biome's colour. Without biome colours, or for an unknown state or biome, it's
    /// [`Self::color`].
    pub fn color_in(&self, id: BlockId, biome: BiomeId) -> LinearRgb {
        let (Some(&(u, t, kind)), Some((tints, _))) = (
            self.split.get(usize::from(id)),
            self.biomes.get(usize::from(biome)),
        ) else {
            return self.color(id);
        };
        let tint = match kind {
            TintKind::Grass => tints[0],
            TintKind::Foliage => tints[1],
            TintKind::DryFoliage => tints[2],
            TintKind::Water => tints[3],
            TintKind::Fixed(_) => return self.color(id),
        };
        combine(u, t, tint)
    }

    /// The sRGB water tint of biome `biome` (plains water without biome colours).
    pub fn water_tint(&self, biome: BiomeId) -> [u8; 3] {
        self.biomes
            .get(usize::from(biome))
            .map_or(crate::mesh::WATER, |b| b.1)
    }

    /// The colour of block state `id` ([`Self::GREY`] for ids it doesn't know).
    pub fn color(&self, id: BlockId) -> LinearRgb {
        self.colors
            .get(usize::from(id))
            .copied()
            .unwrap_or(Self::GREY)
    }

    /// Whether state `id` holds water (water and waterlogged blocks).
    pub fn is_water(&self, id: BlockId) -> bool {
        self.water.get(usize::from(id)).copied().unwrap_or(false)
    }

    /// Number of states.
    pub fn len(&self) -> usize {
        self.colors.len()
    }

    /// Whether it has no states.
    pub fn is_empty(&self) -> bool {
        self.colors.is_empty()
    }
}

/// A coverage-weighted colour sum: Σ linear rgb × alpha, and Σ alpha.
#[derive(Debug, Clone, Copy, Default)]
struct Sum {
    rgb: [f64; 3],
    alpha: f64,
}

impl Sum {
    fn add(&mut self, other: Sum) {
        for (i, c) in self.rgb.iter_mut().enumerate() {
            *c += other.rgb[i];
        }
        self.alpha += other.alpha;
    }

    fn mean(&self) -> Option<LinearRgb> {
        (self.alpha > 0.0).then(|| self.rgb.map(|c| (c / self.alpha) as f32))
    }
}

/// Per-layer coverage-weighted sums, computed once per layer.
struct LayerMeans<'a> {
    textures: &'a TextureArray,
    sums: Vec<Option<Sum>>,
}

impl<'a> LayerMeans<'a> {
    fn new(textures: &'a TextureArray) -> Self {
        Self {
            textures,
            sums: vec![None; textures.layer_count() as usize],
        }
    }

    /// The layer's sum, normalised to one texel of full coverage per texel (so layers of any
    /// size weigh the same per unit of area).
    fn layer(&mut self, layer: u32) -> Sum {
        if let Some(s) = self.sums[layer as usize] {
            return s;
        }
        let size = self.textures.size() as usize;
        let n = size * size;
        let texels =
            &self.textures.mip_data(0)[layer as usize * n * 4..(layer as usize + 1) * n * 4];
        let mut sum = Sum::default();
        for px in texels.as_chunks::<4>().0 {
            let a = f64::from(px[3]) / 255.0;
            for (i, c) in sum.rgb.iter_mut().enumerate() {
                *c += f64::from(srgb_to_linear(px[i])) * a;
            }
            sum.alpha += a;
        }
        let scale = 1.0 / n as f64;
        sum.rgb = sum.rgb.map(|c| c * scale);
        sum.alpha *= scale;
        self.sums[layer as usize] = Some(sum);
        sum
    }

    /// A quad's sum (its texture's), `None` without a usable texture.
    fn quad(&mut self, q: &BakedQuad) -> Option<Sum> {
        let layer = self.textures.layer(q.texture.as_ref()?);
        (layer != MISSING_LAYER).then(|| self.layer(layer))
    }
}

/// `untinted + tinted × tint`, per channel.
fn combine(untinted: LinearRgb, tinted: LinearRgb, tint: LinearRgb) -> LinearRgb {
    [0, 1, 2].map(|k| untinted[k] + tinted[k] * tint[k])
}

/// A state's colour split into its untinted share, its tinted share before the tint, and
/// the tint's kind (`None` without a usable model or texture).
fn color_of(
    assets: &MeshAssets,
    entry: &Entry,
    means: &mut LayerMeans<'_>,
) -> Option<(LinearRgb, LinearRgb, TintKind)> {
    let quads: Vec<&BakedQuad> = entry
        .parts
        .iter()
        .filter_map(|p| p.baked.first())
        .flat_map(|m| m.quads.iter())
        .collect();
    let fluid = |means: &mut LayerMeans<'_>| {
        let kind = entry.fluid?.kind;
        let layer = u32::from(assets.fluid_layers(kind)[0]);
        if layer == u32::from(u16::MAX) || layer == MISSING_LAYER {
            return None;
        }
        let mean = means.layer(layer).mean()?;
        Some(match kind {
            crate::mesh::fluid::FluidKind::Water => ([0.0; 3], mean, TintKind::Water),
            crate::mesh::fluid::FluidKind::Lava => (mean, [0.0; 3], TintKind::Fixed([255; 3])),
        })
    };
    let up: Vec<&BakedQuad> = quads.iter().copied().filter(|q| q.normal.y > 0.5).collect();
    let chosen: Vec<&BakedQuad> = if up.is_empty() {
        if entry.fluid.is_some() {
            return fluid(means);
        }
        quads
    } else {
        // The topmost up-facing quads (a carpet on a block shows the carpet).
        let height = |q: &BakedQuad| q.positions.iter().map(|p| p.y).sum::<f32>() / 4.0;
        let top = up.iter().map(|q| height(q)).fold(f32::MIN, f32::max);
        up.into_iter().filter(|q| height(q) > top - 1e-3).collect()
    };
    if chosen.is_empty() {
        return fluid(means);
    }
    let (mut plain, mut tinted) = (Sum::default(), Sum::default());
    for q in chosen {
        if let Some(s) = means.quad(q) {
            match q.tint_index {
                Some(_) => tinted.add(s),
                None => plain.add(s),
            }
        }
    }
    let alpha = plain.alpha + tinted.alpha;
    if alpha <= 0.0 {
        return fluid(means);
    }
    let share = |s: &Sum| s.rgb.map(|c| (c / alpha) as f32);
    Some((share(&plain), share(&tinted), entry.tint_kind))
}

/// sRGB 8-bit → linear (exact formula).
pub fn srgb_to_linear(c: u8) -> f32 {
    let c = f32::from(c) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aktis_assets::{AssetSource, AssetStack};
    use aktis_world::BlockState;
    use std::path::PathBuf;

    /// A handmade resource pack in a temp folder, removed on drop.
    struct Pack(PathBuf);

    impl Drop for Pack {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl Pack {
        fn write(&self, rel: &str, text: &str) {
            let path = self.0.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }

        fn png(&self, name: &str, px: impl Fn(u32, u32) -> [u8; 4]) {
            let path = self
                .0
                .join(format!("assets/minecraft/textures/block/{name}.png"));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            image::RgbaImage::from_fn(16, 16, |x, y| image::Rgba(px(x, y)))
                .save(path)
                .unwrap();
        }

        /// A block with one variant and model JSON `model`.
        fn block(&self, name: &str, model: &str) {
            self.write(&format!("assets/minecraft/models/block/{name}.json"), model);
            self.write(
                &format!("assets/minecraft/blockstates/{name}.json"),
                &format!(r#"{{"variants": {{"": {{"model": "block/{name}"}}}}}}"#),
            );
        }
    }

    /// A full cube with `up` on top and `side` elsewhere; the top tinted if `tinted`.
    fn cube(up: &str, side: &str, tinted: bool) -> String {
        let tint = if tinted { r#", "tintindex": 0"# } else { "" };
        format!(
            r##"{{"textures": {{"up": "block/{up}", "side": "block/{side}"}}, "elements": [{{"from": [0,0,0], "to": [16,16,16], "faces": {{
                "up": {{"texture": "#up"{tint}}}, "down": {{"texture": "#side"}},
                "north": {{"texture": "#side"}}, "south": {{"texture": "#side"}},
                "west": {{"texture": "#side"}}, "east": {{"texture": "#side"}}}}}}]}}"##
        )
    }

    fn pack() -> Pack {
        // A folder per call: tests run in parallel and each drop removes its folder.
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("aktis-lod-palette-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let p = Pack(root);
        p.write("pack.mcmeta", r#"{"pack":{"description":""}}"#);
        p.png("red", |_, _| [255, 0, 0, 255]);
        p.png("green", |_, _| [0, 255, 0, 255]);
        p.png("blue", |_, _| [0, 0, 255, 255]);
        p.png("white", |_, _| [255; 4]);
        // Half black, half white: the linear mean is 0.5, not sRGB 128.
        p.png(
            "halves",
            |x, _| if x < 8 { [0, 0, 0, 255] } else { [255; 4] },
        );
        // Three quarters transparent, the rest sRGB 128 grey: coverage-weighted = the grey.
        p.png("sparse", |x, y| {
            if x < 8 && y < 8 {
                [128, 128, 128, 255]
            } else {
                [0, 0, 0, 0]
            }
        });
        p.png("water_still", |_, _| [255, 255, 255, 180]);
        p.png("snow", |_, _| [250, 250, 250, 255]);
        p.block("snow_block", &cube("snow", "snow", false));
        p.write(
            "assets/minecraft/blockstates/podzol.json",
            r#"{"variants": {"snowy=false": {"model": "block/red_top"}, "snowy=true": {"model": "block/red_top"}}}"#,
        );
        p.block("red_top", &cube("red", "green", false));
        p.block("halves", &cube("halves", "green", false));
        p.block("sparse", &cube("sparse", "green", false));
        p.block("grass_block", &cube("white", "green", true));
        // A low blue base with a smaller red element on top: the topmost face counts.
        p.block(
            "stepped",
            r##"{"textures": {"b": "block/blue", "r": "block/red"}, "elements": [
                {"from": [0,0,0], "to": [16,8,16], "faces": {"up": {"texture": "#b"}, "north": {"texture": "#b"}}},
                {"from": [4,8,4], "to": [12,12,12], "faces": {"up": {"texture": "#r"}}}]}"##,
        );
        // Only a north face (no up face): the mean of all faces.
        p.block(
            "plaque",
            r##"{"textures": {"g": "block/green"}, "elements": [
                {"from": [0,0,15], "to": [16,16,16], "faces": {"north": {"texture": "#g"}}}]}"##,
        );
        // Always waterlogged, crossed planes only.
        p.block(
            "seagrass",
            r##"{"textures": {"g": "block/green"}, "elements": [
                {"from": [0,0,8], "to": [16,16,8], "faces": {"north": {"texture": "#g"}}}]}"##,
        );
        p.block(
            "water",
            r#"{"textures": {"particle": "block/water_still"}}"#,
        );
        p.block(
            "ghost",
            r#"{"textures": {"particle": "block/missing_thing"}}"#,
        );
        p
    }

    fn near(a: LinearRgb, b: LinearRgb) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 2e-3)
    }

    #[test]
    fn colours_follow_the_up_faces_in_linear_space() {
        let p = pack();
        let mut stack = AssetStack::new();
        stack.push(AssetSource::ResourcePack(p.0.clone())).unwrap();
        let mut states = BlockStates::default();
        let names = [
            "red_top",
            "halves",
            "sparse",
            "grass_block",
            "stepped",
            "plaque",
            "seagrass",
            "water",
            "ghost",
            "no_such_block",
            "snow_block",
        ];
        let ids: Vec<BlockId> = names
            .iter()
            .map(|n| {
                let state = BlockState::new(format!("minecraft:{n}"));
                let state = if *n == "water" {
                    state.with("level", "0")
                } else {
                    state
                };
                states.intern(state).unwrap()
            })
            .collect();
        let snowy = states
            .intern(BlockState::new("minecraft:podzol").with("snowy", "true"))
            .unwrap();
        let bare = states
            .intern(BlockState::new("minecraft:podzol").with("snowy", "false"))
            .unwrap();
        let assets = MeshAssets::build(&stack, &states);
        let palette = LodPalette::build_for(&assets, &states);
        assert_eq!(palette.len(), states.len());
        let id_of = |n: &str| ids[names.iter().position(|x| *x == n).unwrap()];
        assert!(palette.is_water(id_of("water")) && palette.is_water(id_of("seagrass")));
        assert!(!palette.is_water(id_of("red_top")) && !palette.is_water(AIR));
        let c = |n: &str| palette.color(ids[names.iter().position(|x| *x == n).unwrap()]);
        let grey = srgb_to_linear(128);
        let water: LinearRgb = crate::mesh::WATER.map(srgb_to_linear);
        let grass: LinearRgb = crate::mesh::GRASS.map(srgb_to_linear);
        for (name, want) in [
            ("red_top", [1.0, 0.0, 0.0]),
            ("halves", [0.5, 0.5, 0.5]),
            ("sparse", [grey; 3]),
            ("grass_block", grass),
            ("stepped", [1.0, 0.0, 0.0]),
            ("plaque", [0.0, 1.0, 0.0]),
            ("seagrass", water),
            ("water", water),
            ("ghost", LodPalette::GREY),
            ("no_such_block", LodPalette::GREY),
            ("snow_block", [srgb_to_linear(250); 3]),
        ] {
            assert!(near(c(name), want), "{name}: {:?} vs {want:?}", c(name));
        }
        assert!(near(palette.color(bare), [1.0, 0.0, 0.0]));
        assert!(
            near(palette.color(snowy), [srgb_to_linear(250); 3]),
            "snowy uses the snow texture: {:?}",
            palette.color(snowy)
        );
        // Without a snow texture in the array: the constant.
        let mut no_snow = BlockStates::default();
        let only = no_snow
            .intern(BlockState::new("minecraft:podzol").with("snowy", "true"))
            .unwrap();
        let assets = MeshAssets::build(&stack, &no_snow);
        assert_eq!(
            LodPalette::build_for(&assets, &no_snow).color(only),
            LodPalette::SNOW
        );
        assert_eq!(palette.color(AIR), LodPalette::GREY);
        assert_eq!(palette.color(9999), LodPalette::GREY);
        assert!((LodPalette::GREY[0] - grey).abs() < 1e-6);
    }

    #[test]
    fn colours_take_each_columns_biome() {
        use aktis_assets::{BiomeColors, BiomeInfo};
        let p = pack();
        let mut stack = AssetStack::new();
        stack.push(AssetSource::ResourcePack(p.0.clone())).unwrap();
        let mut states = BlockStates::default();
        let grass = states
            .intern(BlockState::new("minecraft:grass_block"))
            .unwrap();
        let water = states.intern(BlockState::new("minecraft:water")).unwrap();
        let red = states.intern(BlockState::new("minecraft:red_top")).unwrap();
        let mut biomes = aktis_world::Biomes::default();
        let a = biomes.intern("minecraft:a");
        let mut colors = BiomeColors::default();
        colors.insert(
            "minecraft:a",
            BiomeInfo {
                grass: Some([255, 0, 0]),
                water: [0, 0, 255],
                ..BiomeInfo::PLAINS
            },
        );
        let mut assets = MeshAssets::build(&stack, &states);
        // Without biome colours every biome looks like plains.
        let plain = LodPalette::build_for(&assets, &states);
        assert_eq!(plain.color_in(grass, a), plain.color(grass));
        assert_eq!(plain.water_tint(a), crate::mesh::WATER);
        assets.set_biomes(Some(crate::mesh::BiomeTinting::new(&colors, &biomes, 2)));
        let palette = LodPalette::build_for(&assets, &states);
        // The white tinted top takes the biome's grass; untinted blocks don't change.
        assert!(near(palette.color_in(grass, a), [1.0, 0.0, 0.0]));
        assert!(near(
            palette.color_in(grass, aktis_world::PLAINS),
            palette.color(grass)
        ));
        assert!(near(
            palette.color(grass),
            crate::mesh::GRASS.map(srgb_to_linear)
        ));
        assert_eq!(palette.color_in(red, a), palette.color(red));
        // Water: the still texture (white) × the biome's water colour.
        assert!(near(palette.color_in(water, a), [0.0, 0.0, 1.0]));
        assert_eq!(palette.water_tint(a), [0, 0, 255]);
    }

    #[test]
    fn srgb_conversion() {
        assert_eq!(srgb_to_linear(0), 0.0);
        assert_eq!(srgb_to_linear(255), 1.0);
        assert!((srgb_to_linear(128) - 0.215_860_5).abs() < 1e-6);
        assert!((srgb_to_linear(10) - 10.0 / 255.0 / 12.92).abs() < 1e-7);
    }
}
