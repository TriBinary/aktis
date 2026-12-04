//! Map pictures in item frames (M16 task 8): a filled map's 128×128 colour bytes turned into
//! an image for the texture array (ADR 0034).
//!
//! Each byte is a base colour × 4 + a shade. Base colour 0 is "nothing drawn here" and stays
//! see-through; the others are the game's map colours (checked against the 26.3 client's
//! `MapColor` table), darkened by the shade: ×180, ×220, ×255 or ×135, over 255.

use aktis_assets::RgbaImage;
use aktis_world::{MAP_SIZE, MapPicture};

/// The base map colours (sRGB), by id; id 0 is transparent.
const BASE_COLORS: [u32; 62] = [
    0x000000, 0x7FB238, 0xF7E9A3, 0xC7C7C7, 0xFF0000, 0xA0A0FF, 0xA7A7A7, 0x007C00, 0xFFFFFF,
    0xA4A8B8, 0x976D4D, 0x707070, 0x4040FF, 0x8F7748, 0xFFFCF5, 0xD87F33, 0xB24CD8, 0x6699D8,
    0xE5E533, 0x7FCC19, 0xF27FA5, 0x4C4C4C, 0x999999, 0x4C7F99, 0x7F3FB2, 0x334CB2, 0x664C33,
    0x667F33, 0x993333, 0x191919, 0xFAEE4D, 0x5CDBD5, 0x4A80FF, 0x00D93A, 0x815631, 0x700200,
    0xD1B1A1, 0x9F5224, 0x95576C, 0x706C8A, 0xBA8524, 0x677535, 0xA04D4E, 0x392923, 0x876B62,
    0x575C5C, 0x7A4958, 0x4C3E5C, 0x4C3223, 0x4C522A, 0x8E3C2E, 0x251610, 0xBD3031, 0x943F61,
    0x5C191D, 0x167E86, 0x3A8E8C, 0x562C3E, 0x14B485, 0x646464, 0xD8AF93, 0x7FA796,
];

/// The shade multipliers (over 255), by the byte's low two bits.
const SHADES: [u32; 4] = [180, 220, 255, 135];

/// The RGBA of map colour byte `b`; transparent for base colour 0 and unknown ids.
pub(crate) fn map_color(b: u8) -> [u8; 4] {
    let (base, shade) = (usize::from(b >> 2), usize::from(b & 3));
    match BASE_COLORS.get(base) {
        Some(&rgb) if base != 0 => {
            let c = |s: u32| ((rgb >> s & 0xFF) * SHADES[shade] / 255) as u8;
            [c(16), c(8), c(0), 255]
        }
        _ => [0; 4],
    }
}

/// The picture of `map` as an image, row 0 at the top (the map's north).
pub(crate) fn map_image(map: &MapPicture) -> RgbaImage {
    let n = MAP_SIZE as u32;
    let mut img = RgbaImage::new(n, n);
    for (i, &b) in map.colors.iter().take(MAP_SIZE * MAP_SIZE).enumerate() {
        img.rgba[i * 4..i * 4 + 4].copy_from_slice(&map_color(b));
    }
    img
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_shaded_and_base_zero_is_clear() {
        // Red (28): 0x993333.
        assert_eq!(map_color(28 * 4 + 2), [0x99, 0x33, 0x33, 255]);
        assert_eq!(map_color(28 * 4), [108, 36, 36, 255], "× 180/255");
        assert_eq!(map_color(28 * 4 + 1), [132, 44, 44, 255], "× 220/255");
        assert_eq!(map_color(28 * 4 + 3), [81, 27, 27, 255], "× 135/255");
        assert_eq!(map_color(2)[3], 0, "base 0");
        assert_eq!(map_color(62 * 4)[3], 0, "unknown id");
        let mut colors = vec![0u8; MAP_SIZE * MAP_SIZE];
        colors[1] = 8 * 4 + 2;
        let img = map_image(&MapPicture { id: 0, colors });
        assert_eq!(img.pixel(1, 0), [255; 4]);
        assert_eq!(img.pixel(0, 0)[3], 0);
    }
}
