//! The chunk map's pictures (M18 task 1): a map tile ([`MapRegion`]) painted on the CPU
//! as sRGB pixels, one per column.
//!
//! | Layer | Pixel |
//! |---|---|
//! | [`MapLayer::Surface`] | The top block's far-terrain colour in its biome ([`LodPalette::color_in`]); under water the ground's colour behind the water's, more water the deeper it is (half at depth 0, at most 90 %). Dry columns are shaded like the game's maps: × 1.0 when higher than the column to the north, × 0.86 when level, × 0.71 when lower |
//! | [`MapLayer::Biomes`] | The column's biome as a flat colour ([`biome_color`]) |
//!
//! Columns without blocks (chunks that aren't saved or fully generated) are transparent.

use aktis_assets::{AssetStack, BiomeColors};
use aktis_world::lod::Column;
use aktis_world::map::MapRegion;
use aktis_world::{Biomes, BlockStates};
use glam::Vec3;

use crate::lod::{LinearRgb, LodPalette};
use crate::mesh::{BiomeTinting, MeshAssets};
use crate::tonemap::linear_to_srgb;

/// What the map shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MapLayer {
    /// Top blocks, shaded by height.
    #[default]
    Surface,
    /// One colour per biome.
    Biomes,
}

/// Texture size of the block models the map's colours come from: only texture means are
/// used, so small layers are enough.
pub const MAP_TEXTURE_SIZE: u32 = 16;

/// Builds the map's colours for every state in `states`: the far-terrain palette
/// ([`LodPalette::build_for`]) from block models with [`MAP_TEXTURE_SIZE`] textures, biome
/// tints from `colors` for the biomes in `biomes` (no blend).
pub fn map_palette(
    stack: &AssetStack,
    states: &BlockStates,
    biomes: &Biomes,
    colors: &BiomeColors,
) -> LodPalette {
    let mut assets = MeshAssets::build_capped(stack, states, MAP_TEXTURE_SIZE);
    assets.set_biomes(Some(BiomeTinting::new(colors, biomes, 0)));
    LodPalette::build_for(&assets, states)
}

/// Paints `tile` as `side × side` RGBA pixels (sRGB, straight alpha), row by row.
pub fn paint_tile(
    tile: &MapRegion,
    palette: &LodPalette,
    biomes: &Biomes,
    layer: MapLayer,
) -> Vec<u8> {
    let side = tile.side();
    let cols = tile.columns();
    let mut out = vec![0u8; side * side * 4];
    for z in 0..side {
        for x in 0..side {
            let c = cols[z * side + x];
            if c.is_empty() {
                continue;
            }
            let rgb = match layer {
                MapLayer::Surface => {
                    let north = if z > 0 { cols[(z - 1) * side + x] } else { c };
                    surface_srgb(c, north, palette)
                }
                MapLayer::Biomes => biome_color(biomes.name(c.biome)),
            };
            let i = (z * side + x) * 4;
            out[i..i + 3].copy_from_slice(&rgb);
            out[i + 3] = 255;
        }
    }
    out
}

/// A surface pixel: column `c` with `north` the column north of it (`c` itself on a tile's
/// first row).
fn surface_srgb(c: Column, north: Column, palette: &LodPalette) -> [u8; 3] {
    let top = Vec3::from(palette.color_in(c.state, c.biome));
    let rgb = if c.is_wet() {
        let ground = Vec3::from(palette.color_in(c.floor_state, c.biome));
        let depth = f32::from(c.top) - f32::from(c.floor);
        let water = (0.5 + 0.03 * depth).min(0.9);
        ground.lerp(top, water)
    } else {
        let shade = if north.is_empty() || c.top == north.top {
            0.86
        } else if c.top > north.top {
            1.0
        } else {
            0.71
        };
        top * shade
    };
    to_srgb(rgb.into())
}

fn to_srgb(c: LinearRgb) -> [u8; 3] {
    let s = linear_to_srgb(Vec3::from(c));
    [s.x, s.y, s.z].map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8)
}

/// A flat colour for biome `name` on the Biomes layer: oceans blue (deeper and colder
/// darker or paler), rivers light blue, beaches and deserts sand, badlands orange, snowy
/// and frozen biomes near white, swamps olive, jungles bright green, the nether's red, the
/// end's purple; any other biome a hue from a hash of its name, so each keeps its colour.
pub fn biome_color(name: &str) -> [u8; 3] {
    let path = name.rsplit(':').next().unwrap_or(name);
    let has = |k: &str| path.contains(k);
    if has("ocean") {
        return match (has("deep"), has("frozen") || has("cold")) {
            (true, true) => [0x30, 0x48, 0x90],
            (true, false) => [0x1c, 0x2c, 0x78],
            (false, true) => [0x50, 0x70, 0xc0],
            (false, false) => [0x2c, 0x48, 0xb0],
        };
    }
    let fixed = [
        ("frozen_river", [0xa0, 0xb8, 0xe8]),
        ("river", [0x48, 0x78, 0xe0]),
        ("beach", [0xe0, 0xd8, 0x98]),
        ("desert", [0xe8, 0xd0, 0x80]),
        ("badlands", [0xd0, 0x70, 0x30]),
        ("snowy", [0xe8, 0xf0, 0xf4]),
        ("frozen", [0xd0, 0xe4, 0xf0]),
        ("ice", [0xc8, 0xe0, 0xf8]),
        ("swamp", [0x58, 0x68, 0x30]),
        ("jungle", [0x38, 0xb0, 0x20]),
        ("nether", [0x90, 0x28, 0x20]),
        ("basalt", [0x50, 0x48, 0x50]),
        ("crimson", [0xa0, 0x18, 0x28]),
        ("warped", [0x18, 0x90, 0x88]),
        ("soul", [0x60, 0x48, 0x38]),
        ("end", [0xb0, 0x90, 0xc8]),
        ("the_void", [0x10, 0x10, 0x14]),
    ];
    if let Some((_, c)) = fixed.iter().find(|(k, _)| has(k)) {
        return *c;
    }
    // FNV-1a of the whole name → a hue; fixed saturation and lightness.
    let hash = name.bytes().fold(0x811c_9dc5u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    hsl((hash % 360) as f32, 0.55, 0.5)
}

/// sRGB from hue (degrees), saturation and lightness (0–1).
fn hsl(h: f32, s: f32, l: f32) -> [u8; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    [r, g, b].map(|v| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aktis_world::{BlockState, PLAINS};

    /// States: 0 air, 1 grass (green), 2 water (blue), 3 sand (yellow).
    fn palette() -> (BlockStates, LodPalette) {
        let mut states = BlockStates::default();
        for n in ["minecraft:grass_block", "minecraft:water", "minecraft:sand"] {
            states.intern(BlockState::new(n)).unwrap();
        }
        let palette = LodPalette::from_colors(
            vec![[0.0; 3], [0.0, 0.5, 0.0], [0.0, 0.0, 1.0], [1.0, 1.0, 0.0]],
            vec![false, false, true, false],
        );
        (states, palette)
    }

    fn col(top: i16, state: u16, floor: i16, floor_state: u16) -> Column {
        Column {
            top,
            state,
            floor,
            floor_state,
            biome: PLAINS,
        }
    }

    #[test]
    fn tiles_paint_height_shading_water_and_gaps() {
        let (_, palette) = palette();
        let mut biomes = Biomes::default();
        let ocean = biomes.intern("minecraft:deep_ocean");
        let mut tile = MapRegion::empty((0, 0), 4);
        // Chunk (0, 0): grass at 64; (0, 1) grass at 70 (higher than north); (0, 2) at 60;
        // (0, 3) level at 60; (1, 0) water 10 deep over sand; (2, 0) water at depth 0.
        tile.set_chunk(0, 0, &[col(64, 1, 64, 0)]);
        tile.set_chunk(0, 1, &[col(70, 1, 70, 0)]);
        tile.set_chunk(0, 2, &[col(60, 1, 60, 0)]);
        tile.set_chunk(0, 3, &[col(60, 1, 60, 0)]);
        tile.set_chunk(
            1,
            0,
            &[Column {
                biome: ocean,
                ..col(62, 2, 52, 3)
            }],
        );
        tile.set_chunk(2, 0, &[col(62, 2, 61, 3)]);
        let px = paint_tile(&tile, &palette, &biomes, MapLayer::Surface);
        assert_eq!(px.len(), 32 * 32 * 4);
        let at = |x: usize, z: usize| {
            let i = (z * 32 + x) * 4;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        let green = |s: f32| to_srgb([0.0, 0.5 * s, 0.0]);
        assert_eq!(at(0, 0)[..3], green(0.86), "first row: level");
        assert_eq!(at(0, 1)[..3], green(1.0), "higher than north");
        assert_eq!(at(0, 2)[..3], green(0.71), "lower than north");
        assert_eq!(at(0, 3)[..3], green(0.86), "level with north");
        // Deep water: 80 % water; shallow: 53 %.
        assert_eq!(at(1, 0)[..3], to_srgb([0.2, 0.2, 0.8]));
        assert_eq!(at(2, 0)[..3], to_srgb([0.47, 0.47, 0.53]));
        assert_eq!(at(5, 5), [0; 4], "no chunk: transparent");
        assert_eq!(at(0, 0)[3], 255);

        let px = paint_tile(&tile, &palette, &biomes, MapLayer::Biomes);
        assert_eq!(px[4..7], biome_color("minecraft:deep_ocean"));
        assert_eq!(px[0..3], biome_color("minecraft:plains"));
    }

    #[test]
    fn biome_colours_are_stable_and_grouped() {
        assert_eq!(biome_color("minecraft:ocean"), [0x2c, 0x48, 0xb0]);
        assert_eq!(
            biome_color("minecraft:deep_frozen_ocean"),
            [0x30, 0x48, 0x90]
        );
        assert_eq!(biome_color("minecraft:frozen_river"), [0xa0, 0xb8, 0xe8]);
        assert_eq!(biome_color("minecraft:river"), [0x48, 0x78, 0xe0]);
        assert_eq!(biome_color("minecraft:snowy_beach"), [0xe0, 0xd8, 0x98]);
        assert_eq!(
            biome_color("minecraft:forest"),
            biome_color("minecraft:forest")
        );
        assert_ne!(
            biome_color("minecraft:forest"),
            biome_color("minecraft:plains")
        );
        assert_eq!(hsl(0.0, 1.0, 0.5), [255, 0, 0]);
        assert_eq!(hsl(120.0, 1.0, 0.5), [0, 255, 0]);
    }
}
