//! The scene's cloud layer for a pack's `gbuffers_clouds` (M19 task 5b): the boxes the
//! path tracer and the preview march through ([`aktis_render::sky::clouds::CloudLayer`]),
//! as quads. Aktis's own construction after the game's look: white, alpha 0.8, each face
//! shaded (top 1.0, bottom 0.7, east and west 0.9, north and south 0.8), the cloud map's
//! texel under each face as its texture coordinates.
//!
//! Each map row's boxes are merged into runs (split where the map repeats): one top and one
//! bottom quad per run, a side quad at each run end, and north and south sides only where
//! the neighbouring row is clear, merged along the run. Faces between boxes are left out.
//! `clouds=fast` draws one flat layer at the boxes' bottom instead, facing up and down.

use aktis_assets::CloudMap;
use aktis_render::sky::clouds::CloudLayer;
use aktis_scene::Clouds;
use glam::{IVec3, Vec2, Vec3};

use crate::geometry::{PackVertex, f16_bits};

/// How a pack wants clouds drawn (`clouds=` in `shaders.properties`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudMode {
    /// `clouds=off`: none.
    Off,
    /// `clouds=fast`: a flat layer.
    Fast,
    /// `clouds=fancy` or unset: boxes.
    Fancy,
}

impl CloudMode {
    /// The mode of a `clouds=` value (`None`: unset). Unknown values are fancy.
    pub fn parse(value: Option<&str>) -> Self {
        match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("off") => Self::Off,
            Some("fast") => Self::Fast,
            _ => Self::Fancy,
        }
    }
}

/// The game's vertex alpha for clouds.
pub const CLOUD_ALPHA: f32 = 0.8;

/// The cloud quads for a camera at `eye` (world position), relative to `origin` (four
/// vertices per quad, counter-clockwise from the front); empty when the clouds are off.
pub fn cloud_mesh(
    clouds: &Clouds,
    map: &CloudMap,
    mode: CloudMode,
    eye: glam::DVec3,
    origin: IVec3,
) -> Vec<PackVertex> {
    let mut out = Vec::new();
    if mode == CloudMode::Off {
        return out;
    }
    let Some(layer) = CloudLayer::new(clouds, map.size, origin) else {
        return out;
    };
    let eye = (eye - origin.as_dvec3()).as_vec3();
    let eye2 = Vec2::new(eye.x, eye.z);
    let (w, h) = (i64::from(map.size.0), i64::from(map.size.1));
    let cell = layer.cell;
    let column = |v: f32, corner: f32| ((v - corner) / cell).floor() as i64;
    let reach = (layer.range / cell).ceil() as i64 + 1;
    let (cx, cz) = (column(eye.x, layer.corner.x), column(eye.z, layer.corner.y));
    let is_box = |x: i64, z: i64| layer.is_box(map, (x, z), eye2);
    let x_at = |x: i64| layer.corner.x + x as f32 * cell;
    let z_at = |z: i64| layer.corner.y + z as f32 * cell;
    let (bottom, top) = (layer.bottom, layer.bottom + layer.thickness);
    // Texture coordinates of texel (x, z), pulled in by 1/16 texel so nearest sampling
    // stays inside it: (u0, u1, v0, v1).
    let texels = |x0: i64, len: i64, z: i64| {
        let (tx, tz) = (x0.rem_euclid(w), z.rem_euclid(h));
        let e = 1.0 / 16.0;
        (
            (tx as f32 + e) / w as f32,
            ((tx + len) as f32 - e) / w as f32,
            (tz as f32 + e) / h as f32,
            ((tz + 1) as f32 - e) / h as f32,
        )
    };
    for z in cz - reach..=cz + reach {
        let mut x = cx - reach;
        while x <= cx + reach {
            if !is_box(x, z) {
                x += 1;
                continue;
            }
            // A run: boxes from x0 up to x1 (exclusive), not crossing a map repeat.
            let x0 = x;
            x += 1;
            while x <= cx + reach && is_box(x, z) && x.rem_euclid(w) != 0 {
                x += 1;
            }
            let x1 = x;
            let (u0, u1, v0, v1) = texels(x0, x1 - x0, z);
            let (wx, ex, nz, sz) = (x_at(x0), x_at(x1), z_at(z), z_at(z + 1));
            let span_x = Vec3::X * (ex - wx);
            let span_z = Vec3::Z * cell;
            if mode == CloudMode::Fast {
                let p = Vec3::new(wx, bottom, nz);
                face(
                    &mut out,
                    p,
                    span_z,
                    span_x,
                    [u0, v0],
                    [0.0, v1 - v0],
                    [u1 - u0, 0.0],
                    1.0,
                );
                face(
                    &mut out,
                    p,
                    span_x,
                    span_z,
                    [u0, v0],
                    [u1 - u0, 0.0],
                    [0.0, v1 - v0],
                    0.7,
                );
                continue;
            }
            let up = Vec3::Y * layer.thickness;
            // Top (+Y) and bottom (−Y).
            face(
                &mut out,
                Vec3::new(wx, top, nz),
                span_z,
                span_x,
                [u0, v0],
                [0.0, v1 - v0],
                [u1 - u0, 0.0],
                1.0,
            );
            face(
                &mut out,
                Vec3::new(wx, bottom, nz),
                span_x,
                span_z,
                [u0, v0],
                [u1 - u0, 0.0],
                [0.0, v1 - v0],
                0.7,
            );
            // West (−X) and east (+X) ends, where the next column has no box.
            if !is_box(x0 - 1, z) {
                let (a, b, c, d) = texels(x0, 1, z);
                face(
                    &mut out,
                    Vec3::new(wx, bottom, nz),
                    span_z,
                    up,
                    [a, c],
                    [0.0, d - c],
                    [b - a, 0.0],
                    0.9,
                );
            }
            if !is_box(x1, z) {
                let (a, b, c, d) = texels(x1 - 1, 1, z);
                face(
                    &mut out,
                    Vec3::new(ex, bottom, nz),
                    up,
                    span_z,
                    [a, c],
                    [b - a, 0.0],
                    [0.0, d - c],
                    0.9,
                );
            }
            // North (−Z) and south (+Z) sides where the neighbouring row is clear.
            for (dz, at, north) in [(-1, nz, true), (1, sz, false)] {
                let mut s = x0;
                while s < x1 {
                    if is_box(s, z + dz) {
                        s += 1;
                        continue;
                    }
                    let e0 = s;
                    while s < x1 && !is_box(s, z + dz) {
                        s += 1;
                    }
                    let (a, b, c, d) = texels(e0, s - e0, z);
                    let p = Vec3::new(x_at(e0), bottom, at);
                    let span = Vec3::X * (x_at(s) - x_at(e0));
                    if north {
                        face(
                            &mut out,
                            p,
                            up,
                            span,
                            [a, c],
                            [0.0, d - c],
                            [b - a, 0.0],
                            0.8,
                        );
                    } else {
                        face(
                            &mut out,
                            p,
                            span,
                            up,
                            [a, c],
                            [b - a, 0.0],
                            [0.0, d - c],
                            0.8,
                        );
                    }
                }
            }
        }
    }
    out
}

/// One quad: corners `p`, `p + du`, `p + du + dv`, `p + dv` (normal `du × dv`), texture
/// `uv` at `p` moving by `duv`/`dvv` along `du`/`dv`, colour white × `shade`.
#[allow(clippy::too_many_arguments)]
fn face(
    out: &mut Vec<PackVertex>,
    p: Vec3,
    du: Vec3,
    dv: Vec3,
    uv: [f32; 2],
    duv: [f32; 2],
    dvv: [f32; 2],
    shade: f32,
) {
    let n = du.cross(dv).normalize_or_zero();
    let (uv, duv, dvv) = (Vec2::from(uv), Vec2::from(duv), Vec2::from(dvv));
    // `at_tangent` points along +u.
    let tangent = if duv.x.abs() > dvv.x.abs() {
        du * duv.x.signum()
    } else {
        dv * dvv.x.signum()
    }
    .normalize_or_zero();
    let unorm16 = |v: f32| (v.clamp(0.0, 1.0) * 65535.0).round() as u16;
    let snorm8 = |v: f32| (v.clamp(-1.0, 1.0) * 127.0).round() as i8;
    let c = (shade * 255.0).round() as u8;
    let a = (CLOUD_ALPHA * 255.0).round() as u8;
    let mid = uv + (duv + dvv) * 0.5;
    let corners = [
        (p, uv),
        (p + du, uv + duv),
        (p + du + dv, uv + duv + dvv),
        (p + dv, uv + dvv),
    ];
    out.extend(corners.map(|(pos, t)| PackVertex {
        position: pos.to_array(),
        color: [c, c, c, a],
        uv: [unorm16(t.x), unorm16(t.y)],
        lightmap: [f16_bits(0.0), f16_bits(240.0)],
        normal: [snorm8(n.x), snorm8(n.y), snorm8(n.z), 0],
        entity: PackVertex::NO_ENTITY,
        mid_uv: [unorm16(mid.x), unorm16(mid.y)],
        tangent: [snorm8(tangent.x), snorm8(tangent.y), snorm8(tangent.z), 127],
        mid_block: [0; 4],
    }));
}

/// The cloud texture for `gtexture`: white, opaque where the map has cloud (the game's
/// `clouds.png` is white with an alpha mask). RGBA8 texels.
pub fn cloud_texels(map: &CloudMap) -> Vec<u8> {
    map.cells.iter().flat_map(|&a| [255, 255, 255, a]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 4 × 2 map: row 0 `.##.`, row 1 `.#..`.
    fn map() -> CloudMap {
        CloudMap {
            size: (4, 2),
            cells: vec![0, 255, 255, 0, 0, 255, 0, 0],
        }
    }

    fn on() -> Clouds {
        Clouds {
            enabled: true,
            height: 100.0,
            size: 12.0,
            offset_x: 0.0,
            offset_z: 0.0,
        }
    }

    fn quads(v: &[PackVertex]) -> Vec<[Vec3; 4]> {
        v.chunks(4)
            .map(|q| std::array::from_fn(|i| Vec3::from(q[i].position)))
            .collect()
    }

    fn normal(q: &[Vec3; 4]) -> Vec3 {
        (q[1] - q[0]).cross(q[2] - q[0]).normalize()
    }

    #[test]
    fn modes_parse() {
        assert_eq!(CloudMode::parse(None), CloudMode::Fancy);
        assert_eq!(CloudMode::parse(Some(" OFF ")), CloudMode::Off);
        assert_eq!(CloudMode::parse(Some("fast")), CloudMode::Fast);
        assert_eq!(CloudMode::parse(Some("fancy")), CloudMode::Fancy);
    }

    #[test]
    fn off_draws_nothing() {
        let eye = glam::DVec3::new(0.0, 64.0, 0.0);
        assert!(cloud_mesh(&on(), &map(), CloudMode::Off, eye, IVec3::ZERO).is_empty());
        let mut off = on();
        off.enabled = false;
        assert!(cloud_mesh(&off, &map(), CloudMode::Fancy, eye, IVec3::ZERO).is_empty());
    }

    #[test]
    fn fancy_boxes_leave_out_inner_faces() {
        // The map repeats every 48 × 24 blocks; look at the repeat x 0..48, z 0..24 (the
        // eye in its middle, so it lies well within range).
        let eye = glam::DVec3::new(24.0, 64.0, 12.0);
        let v = cloud_mesh(&on(), &map(), CloudMode::Fancy, eye, IVec3::ZERO);
        let q: Vec<[Vec3; 4]> = quads(&v)
            .into_iter()
            .filter(|q| {
                let m = (q[0] + q[2]) / 2.0;
                (0.0..48.0).contains(&m.x) && (0.0..24.0).contains(&m.z)
            })
            .collect();
        let count = |n: Vec3| q.iter().filter(|q| normal(q).abs_diff_eq(n, 1e-4)).count();
        // Row 0's run (x 12..36) and row 1's box (x 12..24): one top and bottom each.
        assert_eq!(count(Vec3::Y), 2);
        assert_eq!(count(-Vec3::Y), 2);
        // Run ends: west and east of both runs.
        assert_eq!(count(-Vec3::X), 2);
        assert_eq!(count(Vec3::X), 2);
        // North of row 0 (row −1 = row 1 repeated: x 12..24 is cloud, so only x 24..36),
        // north of row 1 is row 0 (cloud above x 12..24): none.
        assert_eq!(count(-Vec3::Z), 1);
        // South of row 0 over x 24..36 (row 1 clear there), south of row 1 (row 2 = row
        // 0, cloud at x 12..24): none.
        assert_eq!(count(Vec3::Z), 1);
        // The top of row 0's run spans 24 blocks at y 104 (100 + 12 / 3).
        let top = q
            .iter()
            .find(|q| normal(q).abs_diff_eq(Vec3::Y, 1e-4) && q[0].z < 12.0)
            .unwrap();
        let xs: Vec<f32> = top.iter().map(|p| p.x).collect();
        assert_eq!(xs.iter().cloned().fold(f32::MAX, f32::min), 12.0);
        assert_eq!(xs.iter().cloned().fold(f32::MIN, f32::max), 36.0);
        assert!(top.iter().all(|p| p.y == 104.0));
    }

    #[test]
    fn faces_carry_the_game_shading_and_texels() {
        let eye = glam::DVec3::new(24.0, 64.0, 12.0);
        let v = cloud_mesh(&on(), &map(), CloudMode::Fancy, eye, IVec3::ZERO);
        for q in v.chunks(4) {
            let p: [Vec3; 4] = std::array::from_fn(|i| Vec3::from(q[i].position));
            let n = normal(&p);
            let shade = if n.y > 0.5 {
                255
            } else if n.y < -0.5 {
                179
            } else if n.x.abs() > 0.5 {
                230
            } else {
                204
            };
            assert!(
                q.iter().all(|v| v.color == [shade, shade, shade, 204]),
                "{n}"
            );
            // The texture's alpha under every face is cloud.
            let m = map();
            for v in q {
                let tx = (f32::from(v.uv[0]) / 65535.0 * 4.0) as i64;
                let tz = (f32::from(v.uv[1]) / 65535.0 * 2.0) as i64;
                assert!(m.is_cloud(tx.min(3), tz.min(1)), "{:?}", v.uv);
            }
        }
    }

    #[test]
    fn fast_is_one_layer_facing_both_ways() {
        let eye = glam::DVec3::new(24.0, 64.0, 12.0);
        let v = cloud_mesh(&on(), &map(), CloudMode::Fast, eye, IVec3::ZERO);
        let q = quads(&v);
        assert!(!q.is_empty());
        assert!(q.iter().flatten().all(|p| p.y == 100.0));
        let up = q.iter().filter(|q| normal(q).y > 0.5).count();
        assert_eq!(up * 2, q.len());
    }

    #[test]
    fn positions_are_relative_to_the_origin() {
        let eye = glam::DVec3::new(24.0, 64.0, 12.0);
        let a = cloud_mesh(&on(), &map(), CloudMode::Fancy, eye, IVec3::ZERO);
        let b = cloud_mesh(
            &on(),
            &map(),
            CloudMode::Fancy,
            eye,
            IVec3::new(16, 64, -32),
        );
        assert_eq!(a.len(), b.len());
        let pa = Vec3::from(a[0].position);
        let pb = Vec3::from(b[0].position);
        assert!((pa - pb - Vec3::new(16.0, 64.0, -32.0)).length() < 1e-3);
    }

    #[test]
    fn texels_are_white_with_the_map_as_alpha() {
        assert_eq!(
            &cloud_texels(&map())[..8],
            &[255, 255, 255, 0, 255, 255, 255, 255]
        );
    }
}
