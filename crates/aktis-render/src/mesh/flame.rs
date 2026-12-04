//! Flames over torches and candles (M16 task 7, decision 14). The game draws them as flame
//! particles that face the camera; a mesh doesn't know the camera, so each flame is two
//! crossed upright quads (seen from both sides) with the particle's sprite. They are models
//! per block state like [`super::special`]'s, so they emit at the block's light level.
//!
//! Where they sit: torches as the game spawns their particles (0.7 up the standing torch;
//! 0.92 up and 0.27 from the centre towards the wall on a wall torch); candles 1 px above
//! each wick of the 26.x candle models. Lit candle cakes too. Redstone torches give off dust,
//! not flames, and campfires already have their fire in their block models.

use std::collections::BTreeMap;

use aktis_assets::{BakedModel, BakedQuad, ResourceLocation};
use glam::{Vec2, Vec3};

/// Height (and width) of a torch's flame, block px.
pub(crate) const TORCH_FLAME: f32 = 2.0;
/// Height of a candle's flame (the game's small flame, half a torch's), block px.
pub(crate) const CANDLE_FLAME: f32 = 1.0;

/// Flame centres of 1–4 candles in one block (block px): 1 px above each wick of the
/// `template_candle`, `template_two_candles`… models.
const CANDLES: [&[[f32; 3]]; 4] = [
    &[[8.0, 8.0, 8.0]],
    &[[6.0, 7.0, 8.0], [10.0, 8.0, 7.0]],
    &[[8.0, 5.0, 10.0], [6.0, 7.0, 8.0], [9.0, 8.0, 7.0]],
    &[
        [7.0, 5.0, 9.0],
        [10.0, 7.0, 9.0],
        [6.0, 7.0, 6.0],
        [9.0, 8.0, 6.0],
    ],
];

/// The flames of a block state, or `None` when it has none (an unlit candle, any other
/// block).
pub(crate) fn flames(id: &str, props: &BTreeMap<String, String>) -> Option<BakedModel> {
    let lit = props.get("lit").is_some_and(|v| v == "true");
    let (sprite, size, centres): (&str, f32, Vec<[f32; 3]>) = match id {
        "torch" => ("flame", TORCH_FLAME, vec![[8.0, 11.2, 8.0]]),
        "soul_torch" => ("soul_fire_flame", TORCH_FLAME, vec![[8.0, 11.2, 8.0]]),
        "copper_torch" => ("copper_fire_flame", TORCH_FLAME, vec![[8.0, 11.2, 8.0]]),
        "wall_torch" | "soul_wall_torch" | "copper_wall_torch" => {
            let sprite = match id {
                "soul_wall_torch" => "soul_fire_flame",
                "copper_wall_torch" => "copper_fire_flame",
                _ => "flame",
            };
            // Towards the wall: the side the torch faces away from.
            let (dx, dz) = match props.get("facing").map_or("north", String::as_str) {
                "east" => (-1.0, 0.0),
                "west" => (1.0, 0.0),
                "south" => (0.0, -1.0),
                _ => (0.0, 1.0),
            };
            let r = 0.27 * 16.0;
            (
                sprite,
                TORCH_FLAME,
                vec![[8.0 + r * dx, 0.92 * 16.0, 8.0 + r * dz]],
            )
        }
        _ if lit && (id == "candle_cake" || id.ends_with("_candle_cake")) => {
            ("flame", CANDLE_FLAME, vec![[8.0, 16.0, 8.0]])
        }
        _ if lit && (id == "candle" || id.ends_with("_candle")) => {
            let n = props
                .get("candles")
                .and_then(|c| c.parse::<usize>().ok())
                .unwrap_or(1)
                .clamp(1, 4);
            ("flame", CANDLE_FLAME, CANDLES[n - 1].to_vec())
        }
        _ => return None,
    };
    let texture = ResourceLocation::parse(&format!("minecraft:particle/{sprite}"))
        .expect("valid texture location");
    let mut quads = Vec::new();
    for c in centres {
        sprite_quads(&mut quads, Vec3::from(c) / 16.0, size / 16.0, &texture);
    }
    Some(BakedModel {
        quads,
        ambient_occlusion: false,
    })
}

/// A flame sprite `size` blocks square centred on `centre`: two upright planes crossed at
/// 45°, each a quad facing either way. Unshaded, like particles.
fn sprite_quads(quads: &mut Vec<BakedQuad>, centre: Vec3, size: f32, texture: &ResourceLocation) {
    let h = size / 2.0;
    let up = Vec3::Y * h;
    let d = std::f32::consts::FRAC_1_SQRT_2 * h;
    for right in [
        Vec3::new(d, 0.0, -d),
        Vec3::new(d, 0.0, d),
        Vec3::new(-d, 0.0, d),
        Vec3::new(-d, 0.0, -d),
    ] {
        // Top-left, bottom-left, bottom-right, top-right seen from the front.
        let positions = [
            centre - right + up,
            centre - right - up,
            centre + right - up,
            centre + right + up,
        ];
        let normal = right.cross(Vec3::Y).normalize();
        quads.push(BakedQuad {
            positions,
            uvs: [
                Vec2::new(0.0, 0.0),
                Vec2::new(0.0, 1.0),
                Vec2::new(1.0, 1.0),
                Vec2::new(1.0, 0.0),
            ],
            texture: Some(texture.clone()),
            force_translucent: false,
            tint_index: None,
            cull_face: None,
            normal,
            shade: None,
            light_emission: 0,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    fn centres(m: &BakedModel) -> Vec<Vec3> {
        m.quads
            .chunks(4)
            .map(|q| q[0].positions.iter().sum::<Vec3>() / 4.0)
            .collect()
    }

    #[test]
    fn torches_have_one_flame_with_their_sprite() {
        for (id, sprite) in [
            ("torch", "flame"),
            ("soul_torch", "soul_fire_flame"),
            ("copper_wall_torch", "copper_fire_flame"),
        ] {
            let m = flames(id, &props(&[])).unwrap();
            assert_eq!(m.quads.len(), 4, "{id}");
            let t = m.quads[0].texture.as_ref().unwrap().to_string();
            assert_eq!(t, format!("minecraft:particle/{sprite}"));
            assert!(m.quads.iter().all(|q| q.shade.is_none()));
        }
        let c = centres(&flames("torch", &props(&[])).unwrap())[0];
        assert!((c - Vec3::new(0.5, 0.7, 0.5)).length() < 1e-5);
        assert!(flames("redstone_torch", &props(&[])).is_none());
        assert!(flames("campfire", &props(&[("lit", "true")])).is_none());
    }

    #[test]
    fn wall_torch_flames_lean_out_from_the_wall() {
        // Facing east: the torch hangs on the block to the west and its tip is west of
        // the centre, where the game spawns the flame.
        let c = centres(&flames("wall_torch", &props(&[("facing", "east")])).unwrap())[0];
        assert!((c - Vec3::new(0.23, 0.92, 0.5)).length() < 1e-5, "{c}");
        let c = centres(&flames("wall_torch", &props(&[("facing", "north")])).unwrap())[0];
        assert!((c - Vec3::new(0.5, 0.92, 0.77)).length() < 1e-5, "{c}");
    }

    #[test]
    fn lit_candles_have_a_flame_per_candle() {
        assert!(flames("candle", &props(&[("lit", "false")])).is_none());
        for n in 1..=4 {
            let p = props(&[("lit", "true"), ("candles", &n.to_string())]);
            let m = flames("red_candle", &p).unwrap();
            assert_eq!(m.quads.len(), 4 * n);
        }
        let m = flames("candle_cake", &props(&[("lit", "true")])).unwrap();
        assert!((centres(&m)[0] - Vec3::new(0.5, 1.0, 0.5)).length() < 1e-5);
    }

    #[test]
    fn flame_quads_face_out_both_ways() {
        let m = flames("torch", &props(&[])).unwrap();
        let normals: Vec<Vec3> = m.quads.iter().map(|q| q.normal).collect();
        for n in &normals {
            assert!(n.y.abs() < 1e-6 && (n.length() - 1.0).abs() < 1e-5);
            assert!(
                normals.iter().any(|o| (*o + *n).length() < 1e-5),
                "a back face"
            );
        }
        for q in &m.quads {
            let p = q.positions;
            let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize();
            assert!(
                (n - q.normal).length() < 1e-5,
                "counter-clockwise from the front"
            );
        }
    }
}
