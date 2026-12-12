//! The 16 dye colours and the colours the game derives from them (M16): banner layers and
//! sign text.
//!
//! The values are the publicly documented Java Edition dye colours (minecraft.wiki "Dye"):
//! the texture colour tints banner patterns, the text colour colours sign text.

/// One of the 16 dye colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum DyeColor {
    /// `white`.
    White,
    /// `orange`.
    Orange,
    /// `magenta`.
    Magenta,
    /// `light_blue`.
    LightBlue,
    /// `yellow`.
    Yellow,
    /// `lime`.
    Lime,
    /// `pink`.
    Pink,
    /// `gray`.
    Gray,
    /// `light_gray`.
    LightGray,
    /// `cyan`.
    Cyan,
    /// `purple`.
    Purple,
    /// `blue`.
    Blue,
    /// `brown`.
    Brown,
    /// `green`.
    Green,
    /// `red`.
    Red,
    /// `black` (the default sign text colour).
    #[default]
    Black,
}

impl DyeColor {
    /// All 16 colours in the game's id order (white 0 … black 15).
    pub const ALL: [Self; 16] = [
        Self::White,
        Self::Orange,
        Self::Magenta,
        Self::LightBlue,
        Self::Yellow,
        Self::Lime,
        Self::Pink,
        Self::Gray,
        Self::LightGray,
        Self::Cyan,
        Self::Purple,
        Self::Blue,
        Self::Brown,
        Self::Green,
        Self::Red,
        Self::Black,
    ];

    /// The colour's id name, e.g. `light_blue`.
    pub fn name(self) -> &'static str {
        match self {
            Self::White => "white",
            Self::Orange => "orange",
            Self::Magenta => "magenta",
            Self::LightBlue => "light_blue",
            Self::Yellow => "yellow",
            Self::Lime => "lime",
            Self::Pink => "pink",
            Self::Gray => "gray",
            Self::LightGray => "light_gray",
            Self::Cyan => "cyan",
            Self::Purple => "purple",
            Self::Blue => "blue",
            Self::Brown => "brown",
            Self::Green => "green",
            Self::Red => "red",
            Self::Black => "black",
        }
    }

    /// The colour named `name` (`light_blue`; a `minecraft:` prefix is allowed).
    pub fn from_name(name: &str) -> Option<Self> {
        let name = name.strip_prefix("minecraft:").unwrap_or(name);
        Self::ALL.into_iter().find(|c| c.name() == name)
    }

    /// The colour with the game's numeric id (0 white … 15 black), as in old NBT.
    pub fn from_id(id: i64) -> Option<Self> {
        usize::try_from(id)
            .ok()
            .and_then(|i| Self::ALL.get(i))
            .copied()
    }

    /// The colour a block id starts with, e.g. `minecraft:light_blue_wall_banner` →
    /// light blue. Longest name first, so `light_gray_…` isn't read as gray.
    pub fn prefix_of(block: &str) -> Option<Self> {
        let name = block.split(':').next_back().unwrap_or(block);
        let mut best: Option<Self> = None;
        for c in Self::ALL {
            let n = c.name();
            if name.starts_with(n)
                && name[n.len()..].starts_with('_')
                && best.is_none_or(|b| b.name().len() < n.len())
            {
                best = Some(c);
            }
        }
        best
    }

    /// The colour that tints banner patterns and dyed models (sRGB).
    pub fn texture_rgb(self) -> [u8; 3] {
        rgb(match self {
            Self::White => 0xF9FFFE,
            Self::Orange => 0xF9801D,
            Self::Magenta => 0xC74EBD,
            Self::LightBlue => 0x3AB3DA,
            Self::Yellow => 0xFED83D,
            Self::Lime => 0x80C71F,
            Self::Pink => 0xF38BAA,
            Self::Gray => 0x474F52,
            Self::LightGray => 0x9D9D97,
            Self::Cyan => 0x169C9C,
            Self::Purple => 0x8932B8,
            Self::Blue => 0x3C44AA,
            Self::Brown => 0x835432,
            Self::Green => 0x5E7C16,
            Self::Red => 0xB02E26,
            Self::Black => 0x1D1D21,
        })
    }

    /// The colour of sign text dyed with this colour (sRGB). Text that doesn't glow is
    /// drawn darker; see `docs/subsystems/render-core.md` → "Sign text".
    pub fn text_rgb(self) -> [u8; 3] {
        rgb(match self {
            Self::White => 0xFFFFFF,
            Self::Orange => 0xFF681F,
            Self::Magenta => 0xFF00FF,
            Self::LightBlue => 0x9AC0CD,
            Self::Yellow => 0xFFFF00,
            Self::Lime => 0xBFFF00,
            Self::Pink => 0xFF69B4,
            Self::Gray => 0x808080,
            Self::LightGray => 0xD3D3D3,
            Self::Cyan => 0x00FFFF,
            Self::Purple => 0xA020F0,
            Self::Blue => 0x0000FF,
            Self::Brown => 0x8B4513,
            Self::Green => 0x00FF00,
            Self::Red => 0xFF0000,
            Self::Black => 0x000000,
        })
    }
}

fn rgb(c: u32) -> [u8; 3] {
    [(c >> 16) as u8, (c >> 8) as u8, c as u8]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_and_ids_follow_the_game() {
        for (i, c) in DyeColor::ALL.into_iter().enumerate() {
            assert_eq!(DyeColor::from_name(c.name()), Some(c));
            assert_eq!(DyeColor::from_id(i as i64), Some(c));
        }
        assert_eq!(
            DyeColor::from_name("minecraft:light_blue"),
            Some(DyeColor::LightBlue)
        );
        assert_eq!(DyeColor::from_name("teal"), None);
        assert_eq!(DyeColor::from_id(16), None);
    }

    #[test]
    fn prefix_prefers_the_longest_name() {
        assert_eq!(
            DyeColor::prefix_of("minecraft:light_gray_wall_banner"),
            Some(DyeColor::LightGray)
        );
        assert_eq!(
            DyeColor::prefix_of("minecraft:gray_banner"),
            Some(DyeColor::Gray)
        );
        assert_eq!(DyeColor::prefix_of("minecraft:oak_sign"), None);
        assert_eq!(DyeColor::prefix_of("minecraft:redstone"), None);
    }

    #[test]
    fn colours_are_the_documented_values() {
        assert_eq!(DyeColor::Red.texture_rgb(), [0xB0, 0x2E, 0x26]);
        assert_eq!(DyeColor::Lime.text_rgb(), [0xBF, 0xFF, 0x00]);
    }
}
