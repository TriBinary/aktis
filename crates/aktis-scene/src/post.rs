//! Post-processing settings (M15, `[post]`): what happens to the rendered radiance after
//! the path tracer has accumulated it. Changing them doesn't need new samples.

use glam::Vec3;
use serde::{Deserialize, Serialize};

/// Highest light-group strength the UI offers (M15 task 4).
pub const MAX_GROUP_STRENGTH: f32 = 8.0;

/// The curve that maps linear radiance (after exposure) to display values (M15 task 2).
/// Not animatable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tonemapper {
    /// Narkowicz's fit of the ACES filmic curve (the look before M15).
    #[default]
    Aces,
    /// Troy Sobotka's AgX: soft highlights that desaturate towards white.
    Agx,
    /// John Hable's filmic curve ("Uncharted 2").
    Hable,
    /// `x / (1 + x)` per channel.
    Reinhard,
    /// No curve: values above 1 clip.
    None,
}

impl Tonemapper {
    /// Every tonemapper, in menu order.
    pub const ALL: [Self; 5] = [
        Self::Aces,
        Self::Agx,
        Self::Hable,
        Self::Reinhard,
        Self::None,
    ];

    /// Menu label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Aces => "ACES",
            Self::Agx => "AgX",
            Self::Hable => "Hable",
            Self::Reinhard => "Reinhard",
            Self::None => "None",
        }
    }

    /// The code the shaders use (`tonemap.wgsl`).
    pub fn code(self) -> u32 {
        match self {
            Self::Aces => 0,
            Self::Agx => 1,
            Self::Hable => 2,
            Self::Reinhard => 3,
            Self::None => 4,
        }
    }
}

/// One light group's part of the mix (M15 task 4): its light × `strength` × `color`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LightGroup {
    /// Multiplier, 0 or more (animatable).
    pub strength: f32,
    /// Linear RGB tint, 0–1 (animatable).
    pub color: Vec3,
}

impl Default for LightGroup {
    fn default() -> Self {
        Self {
            strength: 1.0,
            color: Vec3::ONE,
        }
    }
}

impl LightGroup {
    /// What the group's light is multiplied by: strength (≥ 0) × colour (clamped to 0–1).
    pub fn weight(&self) -> Vec3 {
        self.strength.max(0.0) * self.color.clamp(Vec3::ZERO, Vec3::ONE)
    }
}

/// `[post.light_groups]` (M15 task 4): how the path tracer's sun, sky and block-light layers
/// are mixed into the image. Used only with the engine's Passes on.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LightGroups {
    /// Sunlight and moonlight, direct and bounced, and the sun and moon seen.
    pub sun: LightGroup,
    /// Sky light (also the stars and the night glow), direct and bounced, and the sky seen.
    pub sky: LightGroup,
    /// Light from glowing blocks, direct and bounced, and the glow seen.
    pub block: LightGroup,
}

impl LightGroups {
    /// The weights of sun, sky and block light, in that order (the shaders' layer order).
    pub fn weights(&self) -> [Vec3; 3] {
        [self.sun.weight(), self.sky.weight(), self.block.weight()]
    }

    /// Whether the mix leaves the image as rendered (every weight 1).
    pub fn is_identity(&self) -> bool {
        self.weights().iter().all(|w| *w == Vec3::ONE)
    }
}

/// `[post]`: settings applied to a finished image.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Post {
    /// The tonemapping curve.
    pub tonemapper: Tonemapper,
    /// The light-group mix.
    pub light_groups: LightGroups,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_distinct_and_names_round_trip() {
        let mut codes: Vec<u32> = Tonemapper::ALL.iter().map(|t| t.code()).collect();
        codes.dedup();
        assert_eq!(codes, [0, 1, 2, 3, 4]);
        for t in Tonemapper::ALL {
            let post = Post {
                tonemapper: t,
                ..Post::default()
            };
            let text = toml::to_string(&post).unwrap();
            let back: Post = toml::from_str(&text).unwrap();
            assert_eq!(back.tonemapper, t, "{text}");
        }
        let agx: Post = toml::from_str("tonemapper = \"agx\"").unwrap();
        assert_eq!(agx.tonemapper, Tonemapper::Agx);
        assert_eq!(toml::from_str::<Post>("").unwrap(), Post::default());
    }

    #[test]
    fn light_groups_round_trip_and_default_to_identity() {
        let mut post = Post::default();
        assert!(post.light_groups.is_identity());
        post.light_groups.sun.strength = 2.0;
        post.light_groups.block.color = Vec3::new(1.0, 0.5, 0.0);
        let text = toml::to_string(&post).unwrap();
        assert!(text.contains("[light_groups.sun]"), "{text}");
        let back: Post = toml::from_str(&text).unwrap();
        assert_eq!(back, post);
        assert!(!back.light_groups.is_identity());
        assert_eq!(
            back.light_groups.weights(),
            [Vec3::splat(2.0), Vec3::ONE, Vec3::new(1.0, 0.5, 0.0)]
        );
        // Out-of-range values are clamped in the weight, not in the file.
        let odd = LightGroup {
            strength: -1.0,
            color: Vec3::splat(2.0),
        };
        assert_eq!(odd.weight(), Vec3::ZERO);
        let partial: Post = toml::from_str("[light_groups.sky]\nstrength = 0.5").unwrap();
        assert_eq!(partial.light_groups.sky.color, Vec3::ONE);
        assert_eq!(partial.light_groups.sun, LightGroup::default());
    }
}
