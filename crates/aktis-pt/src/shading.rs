//! Normal mapping: the tangent frame of a quad and the shading normal from a LabPBR `_n`
//! texel. CPU mirror of `tangent_frame` / `shading_normal` in `shaders/trace.wgsl` (keep them
//! in step); the tests pin the conventions.

use glam::{Vec2, Vec3};

use crate::accel::Quad;

/// Smallest `dot(shading normal, towards viewer)` allowed: a normal map can't tilt the
/// shading normal away from the viewer (that would light the surface from behind).
pub const MIN_VIEW_COS: f32 = 0.01;

/// Directions on a quad's surface, all unit length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TangentFrame {
    /// Direction of increasing texture u (the map's +x).
    pub t: Vec3,
    /// Direction of increasing texture v, i.e. down the texture (the map's +y, DirectX).
    pub b: Vec3,
    /// Front normal, `normalize(edge_a × edge_b)`.
    pub n: Vec3,
}

/// The tangent frame of a parallelogram with edges `edge_a`, `edge_b` whose texture
/// coordinates change by `uv_a`, `uv_b` along them.
///
/// Solves `edge_a = T·uv_a.x + B·uv_a.y`, `edge_b = T·uv_b.x + B·uv_b.y` for the
/// (unnormalized) derivatives `T = ∂P/∂u`, `B = ∂P/∂v`, then makes T orthogonal to N and B
/// orthogonal to both, keeping B's side (mirrored UVs keep their handedness). Degenerate
/// UVs give an arbitrary frame around N.
pub fn tangent_frame(edge_a: Vec3, edge_b: Vec3, uv_a: Vec2, uv_b: Vec2) -> TangentFrame {
    let n = edge_a.cross(edge_b).normalize_or_zero();
    let det = uv_a.x * uv_b.y - uv_b.x * uv_a.y;
    if det.abs() < 1e-12 || n == Vec3::ZERO {
        let (t, b) = n.any_orthonormal_pair();
        return TangentFrame { t, b, n };
    }
    let dp_du = (edge_a * uv_b.y - edge_b * uv_a.y) / det;
    let dp_dv = (edge_b * uv_a.x - edge_a * uv_b.x) / det;
    let t = (dp_du - n * n.dot(dp_du)).normalize_or_zero();
    let side = n.cross(t);
    let b = if side.dot(dp_dv) >= 0.0 { side } else { -side };
    TangentFrame { t, b, n }
}

impl Quad {
    /// This quad's [`TangentFrame`].
    pub fn tangent_frame(&self) -> TangentFrame {
        let uv_a = self.uv(Vec2::X) - self.uv(Vec2::ZERO);
        let uv_b = self.uv(Vec2::Y) - self.uv(Vec2::ZERO);
        tangent_frame(Vec3::from(self.edge_a), Vec3::from(self.edge_b), uv_a, uv_b)
    }
}

/// The shading normal for a hit.
///
/// - `map`: decoded tangent-space normal ([`aktis_assets::decode_normal`]).
/// - `geometric`: the unit face normal on the side the ray came from.
/// - `to_viewer`: unit direction back along the ray.
///
/// The map normal is placed in the frame (x → T, y → B, z → N). On the back of a quad the
/// result is mirrored through the surface, so bumps keep their direction along the surface.
/// If it then faces away from the viewer it is pushed towards `to_viewer` until
/// `dot(normal, to_viewer)` ≥ [`MIN_VIEW_COS`].
pub fn shading_normal(frame: &TangentFrame, map: Vec3, geometric: Vec3, to_viewer: Vec3) -> Vec3 {
    let mut s = (frame.t * map.x + frame.b * map.y + frame.n * map.z).normalize_or_zero();
    if s == Vec3::ZERO {
        return geometric;
    }
    if geometric.dot(frame.n) < 0.0 {
        s -= frame.n * (2.0 * s.dot(frame.n));
    }
    let facing = s.dot(to_viewer);
    if facing < MIN_VIEW_COS {
        s = (s + to_viewer * (MIN_VIEW_COS - facing)).normalize();
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-4
    }

    /// A block's top face with default UVs (u along +x, v along +z): edge_a = +z,
    /// edge_b = +x, so edge_a × edge_b points up.
    fn top_face() -> (Vec3, Vec3, Vec2, Vec2) {
        (Vec3::Z, Vec3::X, Vec2::new(0.0, 1.0), Vec2::new(1.0, 0.0))
    }

    #[test]
    fn frame_follows_the_uvs() {
        let (a, b, ua, ub) = top_face();
        let f = tangent_frame(a, b, ua, ub);
        assert!(close(f.n, Vec3::Y));
        assert!(close(f.t, Vec3::X), "{f:?}");
        assert!(close(f.b, Vec3::Z), "{f:?}");
    }

    #[test]
    fn rotated_uvs_rotate_the_frame() {
        // Face rotation 90°: u now runs along +z, v along −x.
        let f = tangent_frame(Vec3::Z, Vec3::X, Vec2::new(1.0, 0.0), Vec2::new(0.0, -1.0));
        assert!(close(f.t, Vec3::Z), "{f:?}");
        assert!(close(f.b, -Vec3::X), "{f:?}");
        assert!(close(f.n, Vec3::Y));
    }

    #[test]
    fn mirrored_uvs_flip_only_the_bitangent() {
        // Mirror v: v runs along −z.
        let f = tangent_frame(Vec3::Z, Vec3::X, Vec2::new(0.0, -1.0), Vec2::new(1.0, 0.0));
        assert!(close(f.t, Vec3::X), "{f:?}");
        assert!(close(f.b, -Vec3::Z), "{f:?}");
        // Mirror u: u runs along −x.
        let f = tangent_frame(Vec3::Z, Vec3::X, Vec2::new(0.0, 1.0), Vec2::new(-1.0, 0.0));
        assert!(close(f.t, -Vec3::X), "{f:?}");
        assert!(close(f.b, Vec3::Z), "{f:?}");
    }

    #[test]
    fn partial_and_scaled_uvs_give_unit_vectors() {
        // A slab side: 1 block wide, half a block tall, UVs covering half the texture height.
        let f = tangent_frame(
            Vec3::new(0.0, 0.5, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec2::new(0.0, -0.5),
            Vec2::new(1.0, 0.0),
        );
        assert!(close(f.t, Vec3::X) && close(f.b, -Vec3::Y), "{f:?}");
        assert!((f.t.length() - 1.0).abs() < 1e-5 && (f.b.length() - 1.0).abs() < 1e-5);
        // Degenerate UVs: still an orthonormal frame around N.
        let f = tangent_frame(Vec3::Z, Vec3::X, Vec2::ZERO, Vec2::ZERO);
        assert!(close(f.n, Vec3::Y) && f.t.dot(f.n).abs() < 1e-5 && f.b.dot(f.t).abs() < 1e-5);
    }

    #[test]
    fn flat_map_gives_the_geometric_normal() {
        let (a, b, ua, ub) = top_face();
        let f = tangent_frame(a, b, ua, ub);
        let flat = Vec3::Z;
        assert!(close(shading_normal(&f, flat, Vec3::Y, Vec3::Y), Vec3::Y));
        // From below (back face): the geometric normal points down, so does the result.
        assert!(close(
            shading_normal(&f, flat, -Vec3::Y, -Vec3::Y),
            -Vec3::Y
        ));
    }

    #[test]
    fn map_x_tilts_towards_u_and_y_towards_v() {
        let (a, b, ua, ub) = top_face();
        let f = tangent_frame(a, b, ua, ub);
        let s = (2.0f32).sqrt() / 2.0;
        // +x (red > 128) tilts towards +u = +x.
        let n = shading_normal(&f, Vec3::new(s, 0.0, s), Vec3::Y, Vec3::Y);
        assert!(close(n, Vec3::new(s, s, 0.0)), "{n:?}");
        // +y (green > 128, DirectX "down") tilts towards +v = +z.
        let n = shading_normal(&f, Vec3::new(0.0, s, s), Vec3::Y, Vec3::Y);
        assert!(close(n, Vec3::new(0.0, s, s)), "{n:?}");
        // Back face: mirrored through the surface, the tilt along it stays.
        let n = shading_normal(&f, Vec3::new(s, 0.0, s), -Vec3::Y, -Vec3::Y);
        assert!(close(n, Vec3::new(s, -s, 0.0)), "{n:?}");
    }

    #[test]
    fn normals_facing_away_from_the_viewer_are_pulled_back() {
        let (a, b, ua, ub) = top_face();
        let f = tangent_frame(a, b, ua, ub);
        // Strong tilt towards +x, viewer low on the −x side.
        let tilted = Vec3::new(0.95, 0.0, (1.0f32 - 0.95 * 0.95).sqrt());
        let viewer = Vec3::new(-0.98, 0.2, 0.0).normalize();
        let n = shading_normal(&f, tilted, Vec3::Y, viewer);
        assert!(n.dot(viewer) >= MIN_VIEW_COS - 1e-4, "{n:?}");
        assert!((n.length() - 1.0).abs() < 1e-5);
        // A normal already facing the viewer is unchanged.
        let ok = shading_normal(&f, tilted, Vec3::Y, Vec3::Y);
        assert!(close(
            ok,
            (Vec3::X * tilted.x + Vec3::Y * tilted.z).normalize()
        ));
    }
}
