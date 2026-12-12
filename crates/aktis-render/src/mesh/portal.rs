//! End portals and end gateways (M16 task 7). The game fills them with a starfield drawn in
//! screen space: the `end_sky` texture plus 15 (portal) or 16 (gateway) layers of the
//! `end_portal` stars, each scaled, turned, shifted and tinted its own colour, scrolling with
//! time and shifting with the camera. Aktis composes that picture once, still (time 0), for
//! one block as a stretch of the screen 1/16 wide, and packs it into the texture array
//! (ADR 0034). Every block shows the same picture, so it repeats block by block.
//!
//! End portals show it on a top face 12/16 up and a bottom face 6/16 up, as the game draws
//! them; gateways on all six faces, each hidden by an opaque neighbour. Both glow at 15
//! (their light level). The gateway's beam is left out.

use aktis_assets::RgbaImage;
use glam::{IVec3, Vec2, Vec3};

/// The tint of each star layer (the first also tints the sky), from the game's end portal
/// shader.
const COLORS: [[f32; 3]; 16] = [
    [0.022087, 0.098399, 0.110818],
    [0.011892, 0.095924, 0.089485],
    [0.027636, 0.101689, 0.100326],
    [0.046564, 0.109883, 0.114838],
    [0.064901, 0.117696, 0.097189],
    [0.063761, 0.086895, 0.123646],
    [0.084817, 0.111994, 0.166380],
    [0.097489, 0.154120, 0.091064],
    [0.106152, 0.131144, 0.195191],
    [0.097721, 0.110188, 0.187229],
    [0.133516, 0.138278, 0.148582],
    [0.070006, 0.243332, 0.235792],
    [0.196766, 0.142899, 0.214696],
    [0.047281, 0.315338, 0.321970],
    [0.204675, 0.390010, 0.302066],
    [0.080955, 0.314821, 0.661491],
];

/// Size of a composed picture (pixels per side).
pub(crate) const PICTURE_SIZE: u32 = 64;
/// Samples per pixel side when composing (the star texture is finer than the picture).
const SUPERSAMPLE: u32 = 4;
/// How much of the screen one block stands for (the game's starfield is screen sized).
const BLOCK_ON_SCREEN: f32 = 1.0 / 16.0;

/// End portal or end gateway.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PortalKind {
    Portal,
    Gateway,
}

impl PortalKind {
    /// The kind of a block, from its id.
    pub(crate) fn of(name: &str) -> Option<Self> {
        match name.strip_prefix("minecraft:").unwrap_or(name) {
            "end_portal" => Some(Self::Portal),
            "end_gateway" => Some(Self::Gateway),
            _ => None,
        }
    }

    /// Star layers in the picture.
    fn layers(self) -> usize {
        match self {
            Self::Portal => 15,
            Self::Gateway => 16,
        }
    }
}

/// The texel of `img` at `uv`, repeating, as 0..1 RGB as stored (the game adds the layers'
/// encoded values as they are).
fn sample(img: &RgbaImage, uv: Vec2) -> [f32; 3] {
    let (w, h) = (img.width.max(1), img.height.max(1));
    let x = ((uv.x.rem_euclid(1.0) * w as f32) as u32).min(w - 1);
    let y = ((uv.y.rem_euclid(1.0) * h as f32) as u32).min(h - 1);
    let i = ((y * w + x) * 4) as usize;
    match img.rgba.get(i..i + 3) {
        Some(p) => [p[0], p[1], p[2]].map(|c| f32::from(c) / 255.0),
        None => [0.0; 3],
    }
}

/// Where star layer `layer` (1-based) samples the star texture for screen point `p` (0..1):
/// scaled by `(4.5 − layer/4) × 2`, turned by `(layer² × 4321 + layer × 9) × 2` degrees,
/// shifted `17/layer` across (and not down: time 0), then halved about the middle.
fn layer_uv(layer: f32, p: Vec2) -> Vec2 {
    let scale = (4.5 - layer / 4.0) * 2.0;
    let angle = ((layer * layer * 4321.0 + layer * 9.0) * 2.0).to_radians();
    let q = Vec2::from_angle(angle).rotate(p * scale) + Vec2::new(17.0 / layer, 0.0);
    q * 0.5 + 0.25
}

/// The still starfield of `kind` for one block, from the `end_sky` and `end_portal`
/// textures.
pub(crate) fn compose(kind: PortalKind, sky: &RgbaImage, stars: &RgbaImage) -> RgbaImage {
    let n = PICTURE_SIZE;
    let mut out = RgbaImage::new(n, n);
    let k = (n * SUPERSAMPLE) as f32;
    for y in 0..n {
        for x in 0..n {
            let mut sum = Vec3::ZERO;
            for sy in 0..SUPERSAMPLE {
                for sx in 0..SUPERSAMPLE {
                    let p = Vec2::new(
                        ((x * SUPERSAMPLE + sx) as f32 + 0.5) / k,
                        ((y * SUPERSAMPLE + sy) as f32 + 0.5) / k,
                    ) * BLOCK_ON_SCREEN;
                    let mut c = Vec3::from(sample(sky, p)) * Vec3::from(COLORS[0]);
                    for (i, tint) in COLORS.iter().enumerate().take(kind.layers()) {
                        let s = sample(stars, layer_uv((i + 1) as f32, p));
                        c += Vec3::from(s) * Vec3::from(*tint);
                    }
                    sum += c.min(Vec3::ONE);
                }
            }
            let c = sum / (SUPERSAMPLE * SUPERSAMPLE) as f32;
            let i = ((y * n + x) * 4) as usize;
            out.rgba[i..i + 4].copy_from_slice(&[
                (c.x * 255.0).round() as u8,
                (c.y * 255.0).round() as u8,
                (c.z * 255.0).round() as u8,
                255,
            ]);
        }
    }
    out
}

/// One face of a portal block: its outward direction and corners (block units, top-left,
/// bottom-left, bottom-right, top-right seen from outside).
pub(crate) type PortalFace = (IVec3, [Vec3; 4]);

/// The faces `kind` shows: an end portal's top at 12/16 and bottom at 6/16 (seen from
/// below), a gateway's six sides. The direction says which neighbour may hide a face
/// (gateways only; `IVec3::ZERO` for faces inside the block).
pub(crate) fn faces(kind: PortalKind) -> Vec<PortalFace> {
    let v = Vec3::new;
    let flat = |y: f32, up: bool| -> [Vec3; 4] {
        if up {
            [
                v(0.0, y, 0.0),
                v(0.0, y, 1.0),
                v(1.0, y, 1.0),
                v(1.0, y, 0.0),
            ]
        } else {
            [
                v(0.0, y, 1.0),
                v(0.0, y, 0.0),
                v(1.0, y, 0.0),
                v(1.0, y, 1.0),
            ]
        }
    };
    match kind {
        PortalKind::Portal => vec![
            (IVec3::ZERO, flat(0.75, true)),
            (IVec3::ZERO, flat(0.375, false)),
        ],
        PortalKind::Gateway => vec![
            (IVec3::Y, flat(1.0, true)),
            (IVec3::NEG_Y, flat(0.0, false)),
            (
                IVec3::NEG_Z,
                [
                    v(1.0, 1.0, 0.0),
                    v(1.0, 0.0, 0.0),
                    v(0.0, 0.0, 0.0),
                    v(0.0, 1.0, 0.0),
                ],
            ),
            (
                IVec3::Z,
                [
                    v(0.0, 1.0, 1.0),
                    v(0.0, 0.0, 1.0),
                    v(1.0, 0.0, 1.0),
                    v(1.0, 1.0, 1.0),
                ],
            ),
            (
                IVec3::NEG_X,
                [
                    v(0.0, 1.0, 0.0),
                    v(0.0, 0.0, 0.0),
                    v(0.0, 0.0, 1.0),
                    v(0.0, 1.0, 1.0),
                ],
            ),
            (
                IVec3::X,
                [
                    v(1.0, 1.0, 1.0),
                    v(1.0, 0.0, 1.0),
                    v(1.0, 0.0, 0.0),
                    v(1.0, 1.0, 0.0),
                ],
            ),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, rgb: [u8; 3]) -> RgbaImage {
        let mut img = RgbaImage::new(w, h);
        for p in img.rgba.chunks_mut(4) {
            p.copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
        img
    }

    #[test]
    fn the_picture_adds_the_tinted_layers() {
        // White stars everywhere: every layer adds its full tint.
        let sky = solid(8, 8, [0, 0, 0]);
        let stars = solid(8, 8, [255, 255, 255]);
        for kind in [PortalKind::Portal, PortalKind::Gateway] {
            let img = compose(kind, &sky, &stars);
            assert_eq!((img.width, img.height), (PICTURE_SIZE, PICTURE_SIZE));
            let want: Vec3 = COLORS[..kind.layers()]
                .iter()
                .map(|c| Vec3::from(*c))
                .sum::<Vec3>()
                .min(Vec3::ONE);
            let got = Vec3::new(
                f32::from(img.rgba[0]),
                f32::from(img.rgba[1]),
                f32::from(img.rgba[2]),
            ) / 255.0;
            assert!(
                (got - want).abs().max_element() < 1.0 / 255.0,
                "{got} {want}"
            );
            assert!(img.rgba.chunks(4).all(|p| p[3] == 255), "opaque");
        }
        // No stars: only the sky, tinted by the first colour.
        let img = compose(
            PortalKind::Portal,
            &solid(8, 8, [255; 3]),
            &solid(8, 8, [0; 3]),
        );
        let want = (COLORS[0][2] * 255.0).round() as u8;
        assert_eq!(img.rgba[2], want);
    }

    #[test]
    fn layers_are_scaled_turned_and_shifted() {
        // Layer 1: scale 8.5, shift 17, then halved about the middle.
        let uv = layer_uv(1.0, Vec2::ZERO);
        assert!((uv - Vec2::new(17.0 * 0.5 + 0.25, 0.25)).length() < 1e-5);
        let a = layer_uv(1.0, Vec2::new(0.1, 0.0)) - uv;
        assert!((a.length() - 0.1 * 8.5 * 0.5).abs() < 1e-4, "scaled");
    }

    #[test]
    fn portals_show_two_faces_and_gateways_six() {
        let p = faces(PortalKind::Portal);
        assert_eq!(p.len(), 2);
        let normal = |c: &[Vec3; 4]| (c[1] - c[0]).cross(c[2] - c[0]).normalize();
        assert!((normal(&p[0].1) - Vec3::Y).length() < 1e-6 && p[0].1[0].y == 0.75);
        assert!((normal(&p[1].1) + Vec3::Y).length() < 1e-6 && p[1].1[0].y == 0.375);
        let g = faces(PortalKind::Gateway);
        assert_eq!(g.len(), 6);
        for (dir, c) in &g {
            assert!(
                (normal(c) - dir.as_vec3()).length() < 1e-6,
                "{dir} faces out"
            );
        }
    }
}
