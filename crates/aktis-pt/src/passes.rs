//! Render passes (M15 tasks 3–4, ADR 0031): with [`crate::PathTracerSettings::passes`] the
//! accumulation holds [`PASS_LAYERS`] `vec4<f32>` per pixel instead of one:
//!
//! | Layer | rgb | w |
//! |---|---|---|
//! | 0 beauty | radiance sum | sample count |
//! | 1 sun | sun and moon light sum | depth sum (samples that hit) |
//! | 2 sky | sky light sum | samples that hit |
//! | 3 block | block light sum | 0 |
//! | 4 emission | glow seen at the first hit (part of block) | 0 |
//!
//! Sun + sky + block = beauty (the same samples split by light source). [`Passes`] holds
//! their means on the CPU, [`mix`] is the display's light-group mix. [`Show`] picks what the
//! path view shows: the mixed image or one layer alone (M21 task 10).

use aktis_render::export::{ExrLayer, HdrImage};
use glam::Vec3;

use crate::Features;

/// One EXR layer of the passes: name, channel names, pixels.
pub type ExrPass = (&'static str, &'static [&'static str], HdrImage);

/// `layers` as [`ExrLayer`]s for [`aktis_render::export::write_exr`].
pub fn exr_refs(layers: &[ExrPass]) -> Vec<ExrLayer<'_>> {
    layers
        .iter()
        .map(|(name, channels, image)| ExrLayer {
            name,
            image,
            channels,
        })
        .collect()
}

/// Accumulation layers per pixel with passes on.
pub const PASS_LAYERS: u32 = 5;
/// Depth of a pixel none of whose samples hit anything (the sky), in blocks; Blender's
/// convention for an empty background.
pub const NO_DEPTH: f32 = 1e10;

/// The pass layers' means of the current accumulation, rows top to bottom; linear radiance
/// before exposure, premultiplied by the coverage like the beauty.
#[derive(Debug, Clone, PartialEq)]
pub struct Passes {
    /// Image size in pixels.
    pub size: (u32, u32),
    /// Sun and moon light (direct and bounced, and the sun or moon seen).
    pub sun: Vec<[f32; 3]>,
    /// Sky light (direct and bounced, and the sky seen).
    pub sky: Vec<[f32; 3]>,
    /// Glowing-block light (direct and bounced, and the glow seen).
    pub block: Vec<[f32; 3]>,
    /// The glow seen at the first hit (a part of `block`).
    pub emission: Vec<[f32; 3]>,
    /// Mean distance in blocks from the camera to the first scattering point, over the
    /// samples that hit; [`NO_DEPTH`] where none did.
    pub depth: Vec<f32>,
}

impl Passes {
    /// Means from the raw accumulation with [`PASS_LAYERS`] layers per pixel.
    pub fn from_sums(size: (u32, u32), sums: &[[f32; 4]]) -> Self {
        Self::from_sums_layers(size, sums, PASS_LAYERS)
    }

    /// Means from a raw accumulation of `layers` (≥ [`PASS_LAYERS`]) layers per pixel, the
    /// pass layers first (with adaptive sampling one more follows them).
    pub fn from_sums_layers(size: (u32, u32), sums: &[[f32; 4]], layers: u32) -> Self {
        let layers = layers.max(PASS_LAYERS) as usize;
        let pixels = sums.len() / layers;
        let mut p = Self {
            size,
            sun: Vec::with_capacity(pixels),
            sky: Vec::with_capacity(pixels),
            block: Vec::with_capacity(pixels),
            emission: Vec::with_capacity(pixels),
            depth: Vec::with_capacity(pixels),
        };
        for px in sums.chunks_exact(layers) {
            let n = px[0][3].max(1.0);
            let mean = |l: [f32; 4]| [l[0] / n, l[1] / n, l[2] / n];
            p.sun.push(mean(px[1]));
            p.sky.push(mean(px[2]));
            p.block.push(mean(px[3]));
            p.emission.push(mean(px[4]));
            p.depth.push(if px[2][3] > 0.0 {
                px[1][3] / px[2][3]
            } else {
                NO_DEPTH
            });
        }
        p
    }

    /// The light groups mixed: sun × `weights[0]` + sky × `weights[1]` + block ×
    /// `weights[2]` (the display's mix, [`mix`]).
    pub fn mixed(&self, weights: [Vec3; 3]) -> Vec<[f32; 3]> {
        (0..self.sun.len())
            .map(|i| mix([self.sun[i], self.sky[i], self.block[i]], weights))
            .collect()
    }

    /// The colour [`Show`] picks: the light groups mixed by `groups`, or one layer alone
    /// (the display's colour with that choice).
    pub fn shown(&self, show: Show, groups: [Vec3; 3]) -> Vec<[f32; 3]> {
        let w = show.weights(groups);
        (0..self.sun.len())
            .map(|i| {
                let layers = [self.sun[i], self.sky[i], self.block[i], self.emission[i]];
                let mut out = Vec3::ZERO;
                for (l, w) in layers.iter().zip(w) {
                    out += Vec3::from(*l) * w;
                }
                out.to_array()
            })
            .collect()
    }

    /// The EXR layers of the passes (`sun`, `sky`, `block`, `emission` as RGB × `scale`,
    /// `albedo` RGB, `normal` XYZ and `depth` Z from `features`), unmixed, for
    /// [`aktis_render::export::write_exr`] next to the beauty.
    pub fn exr_layers(&self, scale: f32, features: &Features) -> Vec<ExrPass> {
        let rgb = |v: &[[f32; 3]], s: f32| HdrImage {
            size: self.size,
            rgba: v
                .iter()
                .map(|c| [c[0] * s, c[1] * s, c[2] * s, 1.0])
                .collect(),
        };
        vec![
            ("sun", ExrLayer::RGB, rgb(&self.sun, scale)),
            ("sky", ExrLayer::RGB, rgb(&self.sky, scale)),
            ("block", ExrLayer::RGB, rgb(&self.block, scale)),
            ("emission", ExrLayer::RGB, rgb(&self.emission, scale)),
            ("albedo", ExrLayer::RGB, rgb(&features.albedo, 1.0)),
            ("normal", ExrLayer::XYZ, rgb(&features.normal, 1.0)),
            (
                "depth",
                ExrLayer::Z,
                HdrImage {
                    size: self.size,
                    rgba: self.depth.iter().map(|&d| [d, 0.0, 0.0, 1.0]).collect(),
                },
            ),
        ]
    }
}

/// What the path view shows with passes on (M21 task 10,
/// [`crate::PathTracerSettings::show`]): the image (light groups mixed) or one layer
/// alone, through the same exposure and tonemapper. Albedo and normal have their own
/// views ([`crate::PtView::AlbedoAov`], [`crate::PtView::NormalAov`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Show {
    /// The beauty, light groups mixed.
    #[default]
    Image,
    /// Layer 1, sun and moon light.
    Sun,
    /// Layer 2, sky light.
    Sky,
    /// Layer 3, block light.
    Block,
    /// Layer 4, emission seen at the first hit.
    Emission,
}

impl Show {
    /// Every choice, image first.
    pub const ALL: [Show; 5] = [
        Show::Image,
        Show::Sun,
        Show::Sky,
        Show::Block,
        Show::Emission,
    ];

    /// The four light passes, in layer order.
    pub const PASSES: [Show; 4] = [Show::Sun, Show::Sky, Show::Block, Show::Emission];

    /// The layer's EXR name (`"sun"`…; `"image"` for the image), also used in pass PNG
    /// file names.
    pub fn name(self) -> &'static str {
        match self {
            Show::Image => "image",
            Show::Sun => "sun",
            Show::Sky => "sky",
            Show::Block => "block",
            Show::Emission => "emission",
        }
    }

    /// The weights of the sun, sky, block and emission layers: `groups` and 0 for the
    /// image, else 1 on the chosen layer.
    pub fn weights(self, groups: [Vec3; 3]) -> [Vec3; 4] {
        let one = |i: usize| {
            let mut w = [Vec3::ZERO; 4];
            w[i] = Vec3::ONE;
            w
        };
        match self {
            Show::Image => [groups[0], groups[1], groups[2], Vec3::ZERO],
            Show::Sun => one(0),
            Show::Sky => one(1),
            Show::Block => one(2),
            Show::Emission => one(3),
        }
    }
}

/// One pixel's light groups (sun, sky, block) weighted and summed: the light-group mix.
pub fn mix(groups: [[f32; 3]; 3], weights: [Vec3; 3]) -> [f32; 3] {
    let mut out = Vec3::ZERO;
    for (g, w) in groups.iter().zip(weights) {
        out += Vec3::from(*g) * w;
    }
    out.to_array()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn means_depth_and_mix_from_sums() {
        // One pixel, 4 samples, 2 of which hit at depths 3 and 5.
        let sums = [
            [8.0, 4.0, 4.0, 4.0],
            [4.0, 0.0, 0.0, 8.0],
            [2.0, 2.0, 2.0, 2.0],
            [2.0, 2.0, 2.0, 0.0],
            [1.0, 1.0, 1.0, 0.0],
            // A second pixel that saw only sky.
            [4.0, 4.0, 4.0, 2.0],
            [0.0; 4],
            [4.0, 4.0, 4.0, 0.0],
            [0.0; 4],
            [0.0; 4],
        ];
        let p = Passes::from_sums((2, 1), &sums);
        assert_eq!(p.sun[0], [1.0, 0.0, 0.0]);
        assert_eq!(p.sky[0], [0.5, 0.5, 0.5]);
        assert_eq!(p.block[0], [0.5, 0.5, 0.5]);
        assert_eq!(p.emission[0], [0.25, 0.25, 0.25]);
        assert_eq!(p.depth, [4.0, NO_DEPTH]);
        // All weights 1: the groups add up to the beauty mean.
        assert_eq!(p.mixed([Vec3::ONE; 3]), [[2.0, 1.0, 1.0], [2.0, 2.0, 2.0]]);
        let w = [Vec3::ZERO, Vec3::new(2.0, 1.0, 0.0), Vec3::ONE];
        assert_eq!(p.mixed(w)[0], [1.5, 1.0, 0.5]);
        // Show: the image is the mix; a pass is its layer alone, whatever the groups.
        assert_eq!(p.shown(Show::Image, w), p.mixed(w));
        assert_eq!(p.shown(Show::Sun, w), p.sun);
        assert_eq!(p.shown(Show::Sky, w), p.sky);
        assert_eq!(p.shown(Show::Block, w), p.block);
        assert_eq!(p.shown(Show::Emission, w), p.emission);
    }
}
