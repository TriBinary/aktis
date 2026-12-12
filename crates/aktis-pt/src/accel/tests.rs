//! Tests for the quad grid on handmade quads (no assets needed). Quads are labelled through
//! their texture layer, since the grid reorders them by pass.

use super::*;
use aktis_assets::Direction;
use aktis_render::mesh::{MeshStats, SectionMesh};
use glam::Quat;

/// Mesh origin used by every test: far from 0,0 and not section-aligned, to exercise offsets.
const ORIGIN: IVec3 = IVec3::new(1000, -64, -2003);

/// Pass of a test quad.
#[derive(Clone, Copy)]
enum Pass {
    Opaque,
    Cutout,
    Translucent,
}

/// A quad with corners relative to the mesh origin, CCW seen from the front.
struct TestQuad {
    corners: [Vec3; 4],
    label: u16,
    pass: Pass,
}

fn quad(corners: [Vec3; 4], label: u16) -> TestQuad {
    TestQuad {
        corners,
        label,
        pass: Pass::Opaque,
    }
}

/// Builds a `WorldMesh` the way the mesher lays it out: per section, section-local vertices.
fn mesh(quads: &[TestQuad]) -> WorldMesh {
    const UVS: [Vec2; 4] = [
        Vec2::new(0.0, 0.0),
        Vec2::new(0.0, 1.0),
        Vec2::new(1.0, 1.0),
        Vec2::new(1.0, 0.0),
    ];
    let mut sections: Vec<SectionMesh> = Vec::new();
    for q in quads {
        let world = ORIGIN.as_vec3() + q.corners[0];
        let key = (world / 16.0).floor().as_ivec3();
        let base = (key * 16).as_vec3();
        let idx = match sections.iter().position(|s| s.key == key) {
            Some(i) => i,
            None => {
                sections.push(SectionMesh {
                    key,
                    ..SectionMesh::default()
                });
                sections.len() - 1
            }
        };
        let s = &mut sections[idx];
        let data = match q.pass {
            Pass::Opaque => &mut s.opaque,
            Pass::Cutout => &mut s.cutout,
            Pass::Translucent => &mut s.translucent,
        };
        for (c, uv) in q.corners.iter().zip(UVS) {
            let local = ORIGIN.as_vec3() + *c - base;
            data.vertices.push(Vertex::new(
                local,
                uv,
                q.label,
                [255; 3],
                Direction::Up,
                true,
                0,
            ));
        }
    }
    WorldMesh {
        origin: ORIGIN,
        stats: MeshStats {
            quads: quads.len(),
            ..MeshStats::default()
        },
        sections,
        selection: None,
    }
}

/// The face of box `min..max` towards `d`, CCW seen from outside. Labelled `label`.
fn face(min: Vec3, max: Vec3, d: Direction, label: u16) -> TestQuad {
    let n = d.normal();
    let k = n.abs().max_position();
    let (u, v) = ((k + 1) % 3, (k + 2) % 3);
    let plane = if n[k] > 0.0 { max[k] } else { min[k] };
    let at = |a: f32, b: f32| {
        let mut p = Vec3::ZERO;
        p[k] = plane;
        p[u] = a;
        p[v] = b;
        p
    };
    let mut c = [
        at(min[u], min[v]),
        at(min[u], max[v]),
        at(max[u], max[v]),
        at(max[u], min[v]),
    ];
    if (c[1] - c[0]).cross(c[2] - c[0]).dot(n) < 0.0 {
        c.reverse();
    }
    quad(c, label)
}

/// Six faces of a box, labelled `base + direction index`.
fn cuboid(min: Vec3, max: Vec3, base: u16) -> Vec<TestQuad> {
    Direction::ALL
        .iter()
        .map(|&d| face(min, max, d, base + d as u16))
        .collect()
}

fn unit_cube(at: Vec3, base: u16) -> Vec<TestQuad> {
    cuboid(at, at + Vec3::ONE, base)
}

fn ray(origin: Vec3, dir: Vec3) -> Ray {
    Ray {
        origin,
        dir: dir.normalize(),
    }
}

fn label(grid: &QuadGrid, hit: Option<Hit>) -> Option<u16> {
    hit.map(|h| grid.quads()[h.quad as usize].texture_layer() as u16)
}

fn trace(grid: &QuadGrid, r: Ray, faces: Faces) -> Option<Hit> {
    grid.trace(&r, 0.0, f32::INFINITY, faces, |_, _| true)
}

#[test]
fn empty_mesh_hits_nothing() {
    let grid = QuadGrid::build(&WorldMesh::default());
    assert_eq!(grid.stats().quads, 0);
    assert!(trace(&grid, ray(Vec3::ZERO, Vec3::X), Faces::Both).is_none());
}

#[test]
fn single_cube_layout() {
    let grid = QuadGrid::build(&mesh(&unit_cube(Vec3::ZERO, 0)));
    let s = grid.stats();
    assert_eq!((s.quads, s.degenerate, s.skewed), (6, 0, 0));
    // Each face is in the cube's cell and the neighbour across it: 7 cells, 12 entries.
    assert_eq!((s.cells, s.list_entries), (7, 12));
    // Whole chunk columns plus a ring: x from chunk 61 (world 976), z from chunk −127
    // (world −2032); y from the quads' lowest cell.
    assert_eq!(grid.grid_min(), IVec3::new(976 - 1000, -1, -2032 + 2003));
    assert_eq!(grid.dims(), UVec3::new(6, 1, 6));
    assert!(s.filled_bricks >= 1 && s.bytes > 0);
}

#[test]
fn hits_each_face_of_a_cube_from_outside() {
    let grid = QuadGrid::build(&mesh(&unit_cube(Vec3::ZERO, 0)));
    let c = Vec3::splat(0.5);
    for d in Direction::ALL {
        let n = d.normal();
        let hit = trace(&grid, ray(c + n * 5.0, -n), Faces::Front).expect("hit");
        assert_eq!(label(&grid, Some(hit)), Some(d as u16), "{d:?}");
        assert!((hit.t - 4.5).abs() < 1e-5, "{d:?}: t {}", hit.t);
        assert!(hit.front);
        // The parallelogram coordinates point back to the hit position.
        let q = &grid.quads()[hit.quad as usize];
        let p = Vec3::from(q.origin)
            + Vec3::from(q.edge_a) * hit.ab.x
            + Vec3::from(q.edge_b) * hit.ab.y;
        assert!(p.abs_diff_eq(c + n * 0.5, 1e-4), "{d:?}: {p}");
        assert!(hit.uv.abs_diff_eq(Vec2::splat(0.5), 1e-4));
    }
}

#[test]
fn uv_follows_the_corners() {
    // Top face; hit near one corner and check the UV against the corner UVs.
    let grid = QuadGrid::build(&mesh(&[face(Vec3::ZERO, Vec3::ONE, Direction::Up, 1)]));
    let q = grid.quads()[0];
    let p = Vec3::from(q.origin) + Vec3::from(q.edge_a) * 0.25 + Vec3::from(q.edge_b) * 0.75;
    let hit = trace(&grid, ray(p + Vec3::Y * 3.0, Vec3::NEG_Y), Faces::Front).unwrap();
    assert!(hit.ab.abs_diff_eq(Vec2::new(0.25, 0.75), 1e-4));
    // uv(c1) = (0,1), along a → (1,1), along b → (0,0).
    assert!(
        hit.uv.abs_diff_eq(Vec2::new(0.25, 0.25), 1e-4),
        "{}",
        hit.uv
    );
}

#[test]
fn back_faces_only_when_asked() {
    let grid = QuadGrid::build(&mesh(&unit_cube(Vec3::ZERO, 0)));
    let r = ray(Vec3::splat(0.5), Vec3::Y);
    assert!(trace(&grid, r, Faces::Front).is_none());
    let hit = trace(&grid, r, Faces::Both).unwrap();
    assert_eq!(label(&grid, Some(hit)), Some(Direction::Up as u16));
    assert!(!hit.front && (hit.t - 0.5).abs() < 1e-5);
}

#[test]
fn front_only_passes_through_a_back_face_to_the_next_quad() {
    // A single floor quad facing down; a ray going down passes through its back to a cube.
    let mut quads = vec![face(
        Vec3::new(-2.0, 3.0, -2.0),
        Vec3::new(3.0, 3.0, 3.0),
        Direction::Down,
        50,
    )];
    quads.extend(unit_cube(Vec3::ZERO, 0));
    let grid = QuadGrid::build(&mesh(&quads));
    let r = ray(Vec3::new(0.5, 6.0, 0.5), Vec3::NEG_Y);
    assert_eq!(label(&grid, trace(&grid, r, Faces::Both)), Some(50));
    assert_eq!(
        label(&grid, trace(&grid, r, Faces::Front)),
        Some(Direction::Up as u16)
    );
}

#[test]
fn slab_is_hit_only_below_its_top() {
    let grid = QuadGrid::build(&mesh(&cuboid(Vec3::ZERO, Vec3::new(1.0, 0.5, 1.0), 0)));
    let over = ray(Vec3::new(-3.0, 0.75, 0.5), Vec3::X);
    assert!(trace(&grid, over, Faces::Both).is_none());
    let side = trace(
        &grid,
        ray(Vec3::new(-3.0, 0.25, 0.5), Vec3::X),
        Faces::Front,
    )
    .unwrap();
    assert_eq!(label(&grid, Some(side)), Some(Direction::West as u16));
    assert!((side.t - 3.0).abs() < 1e-5);
    let top = trace(
        &grid,
        ray(Vec3::new(0.5, 4.0, 0.5), Vec3::NEG_Y),
        Faces::Front,
    )
    .unwrap();
    assert!((top.t - 3.5).abs() < 1e-5);
}

#[test]
fn rotated_cross_plane() {
    // A plant-style diagonal plane through the block, x = z.
    let c = [
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 1.0),
        Vec3::new(1.0, 1.0, 1.0),
    ];
    let grid = QuadGrid::build(&mesh(&[quad(c, 7)]));
    assert_eq!(grid.stats().skewed, 0);
    let hit = trace(&grid, ray(Vec3::new(0.25, 0.5, -2.0), Vec3::Z), Faces::Both).unwrap();
    assert!((hit.t - 2.25).abs() < 1e-3, "t {}", hit.t);
    // Rays from both sides hit it; one of them sees the front.
    let other = trace(&grid, ray(Vec3::new(-3.0, 0.5, 0.75), Vec3::X), Faces::Both).unwrap();
    assert!((other.t - 3.75).abs() < 1e-3, "t {}", other.t);
    assert_ne!(hit.front, other.front);
    // Beside the plane (outside its 0..1 extent) nothing is hit.
    assert!(trace(&grid, ray(Vec3::new(1.5, 0.5, -2.0), Vec3::Z), Faces::Both).is_none());
}

#[test]
fn coplanar_overlay_wins_unless_rejected() {
    // Grass block side: the base face (opaque) and an overlay with the same corners (cutout).
    // The overlay is listed first in the section but the cutout pass comes later.
    let mut overlay = face(Vec3::ZERO, Vec3::ONE, Direction::North, 2);
    overlay.pass = Pass::Cutout;
    let base = face(Vec3::ZERO, Vec3::ONE, Direction::North, 1);
    let grid = QuadGrid::build(&mesh(&[overlay, base]));
    let r = ray(Vec3::new(0.5, 0.5, -4.0), Vec3::Z);
    assert_eq!(label(&grid, trace(&grid, r, Faces::Front)), Some(2));
    // Alpha test rejects the overlay here: the base shows through.
    let hit = grid.trace(&r, 0.0, f32::INFINITY, Faces::Front, |q, _| {
        grid.quads()[q as usize].texture_layer() != 2
    });
    assert_eq!(label(&grid, hit), Some(1));
}

#[test]
fn passes_order_ties_like_the_preview() {
    let mut cut = face(Vec3::ZERO, Vec3::ONE, Direction::Up, 2);
    cut.pass = Pass::Cutout;
    let mut tr = face(Vec3::ZERO, Vec3::ONE, Direction::Up, 3);
    tr.pass = Pass::Translucent;
    let op = face(Vec3::ZERO, Vec3::ONE, Direction::Up, 1);
    let grid = QuadGrid::build(&mesh(&[tr, cut, op]));
    let labels: Vec<u32> = grid.quads().iter().map(|q| q.texture_layer()).collect();
    assert_eq!(labels, [1, 2, 3]);
    let passes: Vec<u32> = grid.quads().iter().map(|q| q.pass()).collect();
    assert_eq!(passes, [PASS_OPAQUE, PASS_CUTOUT, PASS_TRANSLUCENT]);
    let r = ray(Vec3::new(0.5, 3.0, 0.5), Vec3::NEG_Y);
    assert_eq!(label(&grid, trace(&grid, r, Faces::Front)), Some(3));
}

#[test]
fn ray_along_a_shared_edge_hits_a_face() {
    // Two cubes side by side; a vertical ray exactly on their shared top edge.
    let mut quads = unit_cube(Vec3::ZERO, 0);
    quads.extend(unit_cube(Vec3::X, 10));
    let grid = QuadGrid::build(&mesh(&quads));
    let hit = trace(
        &grid,
        ray(Vec3::new(1.0, 5.0, 0.5), Vec3::NEG_Y),
        Faces::Front,
    )
    .unwrap();
    assert!((hit.t - 4.0).abs() < 1e-5);
    let l = label(&grid, Some(hit)).unwrap();
    assert!(l == Direction::Up as u16 || l == 10 + Direction::Up as u16);
    // A horizontal ray along the plane of the top faces hits nothing (parallel).
    assert!(trace(&grid, ray(Vec3::new(-3.0, 1.0, 0.5), Vec3::X), Faces::Front).is_none());
    // Along a cell border between the cubes' columns, a little lower: the west face.
    let hit = trace(
        &grid,
        ray(Vec3::new(-3.0, 0.5, 1.0 - 1e-3), Vec3::X),
        Faces::Front,
    );
    assert_eq!(label(&grid, hit), Some(Direction::West as u16));
}

#[test]
fn far_away_rays_and_empty_bricks() {
    let mut quads = unit_cube(Vec3::ZERO, 0);
    quads.extend(unit_cube(Vec3::new(40.0, 30.0, 50.0), 10));
    let grid = QuadGrid::build(&mesh(&quads));
    assert!(grid.stats().bricks > grid.stats().filled_bricks);
    // From high above.
    let hit = trace(
        &grid,
        ray(Vec3::new(0.5, 1000.0, 0.5), Vec3::NEG_Y),
        Faces::Front,
    );
    assert!((hit.unwrap().t - 999.0).abs() < 1e-3);
    // From far to the west, along +X.
    let hit = trace(
        &grid,
        ray(Vec3::new(-5000.0, 0.5, 0.5), Vec3::X),
        Faces::Front,
    );
    assert!((hit.unwrap().t - 5000.0).abs() < 1e-2);
    // Diagonally from the first cube to the second, crossing empty bricks.
    let from = Vec3::splat(2.0);
    let to = Vec3::new(40.5, 30.5, 50.5);
    let hit = trace(&grid, ray(from, to - from), Faces::Front).unwrap();
    assert!(label(&grid, Some(hit)).unwrap() >= 10);
    // Pointing away from everything.
    assert!(trace(&grid, ray(from, Vec3::new(-1.0, 2.0, -1.0)), Faces::Both).is_none());
}

#[test]
fn distance_limits() {
    let grid = QuadGrid::build(&mesh(&unit_cube(Vec3::ZERO, 0)));
    let r = ray(Vec3::new(0.5, 5.0, 0.5), Vec3::NEG_Y);
    assert!(grid.trace(&r, 0.0, 3.9, Faces::Both, |_, _| true).is_none());
    assert!(grid.trace(&r, 0.0, 4.1, Faces::Both, |_, _| true).is_some());
    // Skip the top face with t_min: the bottom face's back is next.
    let hit = grid.trace(&r, 4.1, f32::INFINITY, Faces::Both, |_, _| true);
    assert_eq!(label(&grid, hit), Some(Direction::Down as u16));
}

#[test]
fn quad_packing_round_trips() {
    for v in [Vec2::ZERO, Vec2::ONE, Vec2::new(0.25, 0.8)] {
        assert!(unpack_unorm16x2(pack_unorm16x2(v)).abs_diff_eq(v, 1e-4));
    }
    for v in [Vec2::NEG_ONE, Vec2::ONE, Vec2::new(-0.5, 0.125)] {
        assert!(unpack_snorm16x2(pack_snorm16x2(v)).abs_diff_eq(v, 1e-4));
    }
    assert_eq!(std::mem::size_of::<Quad>(), 56);
}

#[test]
fn degenerate_quads_are_dropped() {
    let p = Vec3::splat(2.0);
    let grid = QuadGrid::build(&mesh(&[quad([p, p, p + Vec3::X, p + Vec3::X], 1)]));
    assert_eq!((grid.stats().quads, grid.stats().degenerate), (0, 1));
}

/// Small deterministic generator (no extra dependency).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
    fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.next()
    }
    fn vec(&mut self, a: f32, b: f32) -> Vec3 {
        Vec3::new(self.range(a, b), self.range(a, b), self.range(a, b))
    }
}

/// Whether a hit lies within `slack` of its quad's edge (where cell assignment and the
/// brute-force search may legitimately disagree, see `cell_range`).
fn near_edge(h: &Hit, slack: f32) -> bool {
    h.ab.min_element() < slack || h.ab.max_element() > 1.0 - slack
}

#[test]
fn matches_brute_force_on_random_scenes() {
    let mut rng = Lcg(0x5eed);
    let mut quads = Vec::new();
    // Block-aligned cubes and slabs, like terrain.
    for i in 0..500u16 {
        let at = (rng.vec(0.0, 24.0)).floor();
        let h = if i % 3 == 0 { 0.5 } else { 1.0 };
        quads.extend(cuboid(at, at + Vec3::new(1.0, h, 1.0), i * 8));
    }
    // Arbitrary parallelograms up to 3 blocks, some in the cutout pass.
    for i in 0..200u16 {
        let o = rng.vec(-2.0, 26.0);
        let a = rng.vec(-1.0, 1.0).normalize() * rng.range(0.3, 3.0);
        let b = a.any_orthonormal_vector() * rng.range(0.3, 3.0);
        let b = Quat::from_axis_angle(a.normalize(), rng.range(-0.5, 0.5)) * b;
        let mut q = quad([o + b, o, o + a, o + a + b], 10_000 + i);
        if i % 2 == 0 {
            q.pass = Pass::Cutout;
        }
        quads.push(q);
    }
    let grid = QuadGrid::build(&mesh(&quads));
    // "Alpha test": cutout quads have a hole where u < 0.3.
    let accept =
        |q: u32, uv: Vec2| grid.quads()[q as usize].texture_layer() < 10_000 || uv.x >= 0.3;

    let (mut hits, mut tolerated) = (0, 0);
    for i in 0..3000 {
        let (origin, mut dir) = if i % 4 == 0 {
            // From outside the grid, aimed into the scene.
            let o = rng.vec(-60.0, 100.0);
            (o, rng.vec(0.0, 24.0) - o)
        } else {
            (rng.vec(0.0, 24.0), rng.vec(-1.0, 1.0))
        };
        if i % 10 == 0 {
            // Axis-aligned rays.
            let k = i % 3;
            dir = Vec3::ZERO;
            dir[k] = if i % 20 == 0 { 1.0 } else { -1.0 };
        }
        if dir.length_squared() < 1e-6 {
            continue;
        }
        let r = ray(origin, dir);
        let faces = if i % 2 == 0 {
            Faces::Both
        } else {
            Faces::Front
        };
        let got = grid.trace(&r, 0.0, f32::INFINITY, faces, accept);
        let want = grid.trace_brute_force(&r, 0.0, f32::INFINITY, faces, accept);
        match (got, want) {
            (Some(g), Some(w)) if g.quad == w.quad => {
                assert!((g.t - w.t).abs() < 1e-4);
                hits += 1;
            }
            (None, None) => {}
            (g, w) => {
                let edge = g.iter().chain(w.iter()).any(|h| near_edge(h, 1e-3));
                let tie = matches!((g, w), (Some(g), Some(w)) if (g.t - w.t).abs() < 1e-3);
                assert!(edge || tie, "ray {i} {r:?}: grid {g:?}, brute force {w:?}");
                tolerated += 1;
            }
        }
    }
    assert!(
        hits > 1000,
        "only {hits} hits; the test scene is too sparse"
    );
    assert!(tolerated <= 5, "{tolerated} edge/tie disagreements");
}

#[test]
fn non_parallelogram_quads_become_the_previews_two_triangles() {
    // A sloped top like a fluid surface: corners 0..3 CCW from above at heights that don't
    // lie in one plane (c0 + c2 − c1 is at 0.5, c3 at 0.3).
    let h = [0.9, 0.5, 0.1, 0.3];
    let c = [
        Vec3::new(4.0, h[0], 4.0),
        Vec3::new(4.0, h[1], 5.0),
        Vec3::new(5.0, h[2], 5.0),
        Vec3::new(5.0, h[3], 4.0),
    ];
    let grid = QuadGrid::build(&mesh(&[quad(c, 7)]));
    let s = grid.stats();
    assert_eq!((s.quads, s.skewed, s.degenerate), (2, 1, 0));
    assert!(
        grid.quads()
            .iter()
            .all(|q| q.is_triangle() && q.pass() == PASS_OPAQUE)
    );
    // Both triangles face up, like the quad.
    assert!(grid.quads().iter().all(|q| q.normal().y > 0.0));

    // Expected surface: the preview's triangles 0-1-2 and 0-2-3, solved independently, with
    // the mesh's fixed-point corner heights (1/1024 block).
    let c = c.map(|p| Vec3::new(p.x, (p.y * 1024.0).round() / 1024.0, p.z));
    let tri_height = |x: f32, z: f32| -> f32 {
        let p = Vec2::new(x, z);
        for t in [[0, 1, 2], [0, 2, 3]] {
            let [a, b, cc] = t.map(|i| Vec2::new(c[i].x, c[i].z));
            let d = (b - a).perp_dot(cc - a);
            let w1 = (p - a).perp_dot(cc - a) / d;
            let w2 = (b - a).perp_dot(p - a) / d;
            let w0 = 1.0 - w1 - w2;
            if w0 >= -1e-6 && w1 >= -1e-6 && w2 >= -1e-6 {
                return w0 * c[t[0]].y + w1 * c[t[1]].y + w2 * c[t[2]].y;
            }
        }
        panic!("({x}, {z}) is outside the quad");
    };
    let n = 9;
    for i in 0..n {
        for j in 0..n {
            let (x, z) = (
                4.05 + 0.9 * i as f32 / (n - 1) as f32,
                4.05 + 0.9 * j as f32 / (n - 1) as f32,
            );
            let hit = trace(&grid, ray(Vec3::new(x, 3.0, z), Vec3::NEG_Y), Faces::Front)
                .unwrap_or_else(|| panic!("no hit at ({x}, {z})"));
            let y = 3.0 - hit.t;
            assert!(
                (y - tri_height(x, z)).abs() < 1e-4,
                "({x}, {z}): {y} vs {}",
                tri_height(x, z)
            );
            assert_eq!(label(&grid, Some(hit)), Some(7));
            // UV: the corners' UVs (0,0) (0,1) (1,1) (1,0) interpolated in the same triangle,
            // which for this layout is (x − 4, z − 4).
            let uv = grid.quads()[hit.quad as usize].uv(hit.ab);
            assert!(
                (uv - Vec2::new(x - 4.0, z - 4.0)).abs().max_element() < 1e-3,
                "{uv}"
            );
        }
    }
    // Outside the quad's footprint nothing is hit (the triangles don't spill over).
    assert!(
        trace(
            &grid,
            ray(Vec3::new(5.3, 3.0, 4.5), Vec3::NEG_Y),
            Faces::Both
        )
        .is_none()
    );
}

#[test]
fn triangle_bounds_and_intersection() {
    let mut q = Quad {
        origin: [0.0; 3],
        edge_a: [1.0, 0.0, 0.0],
        edge_b: [0.0, 0.0, 1.0],
        uv_origin: 0,
        uv_a: 0,
        uv_b: 0,
        layer: TRIANGLE_BIT | PASS_CUTOUT << PASS_SHIFT,
        color: 0,
    };
    assert!(q.is_triangle());
    assert_eq!(q.pass(), PASS_CUTOUT);
    assert_eq!(q.bounds(), (Vec3::ZERO, Vec3::new(1.0, 0.0, 1.0)));
    let down =
        |q: &Quad, x: f32, z: f32| q.intersect(Vec3::new(x, 1.0, z), Vec3::NEG_Y, Faces::Both);
    assert!(down(&q, 0.2, 0.2).is_some());
    assert!(down(&q, 0.49, 0.49).is_some());
    assert!(down(&q, 0.6, 0.6).is_none(), "beyond alpha + beta = 1");
    q.layer &= !TRIANGLE_BIT;
    assert!(down(&q, 0.6, 0.6).is_some(), "the parallelogram covers it");
}

/// A live reload (M22 task 5): patching the changed chunks gives the same hits as building
/// the grid again, also when the pools must grow.
#[test]
fn updating_chunks_traces_like_a_fresh_build() {
    let mut rng = Lcg(0xc4a7);
    let scene = |rng: &mut Lcg, n: u16, base: u16, span: f32| {
        let mut quads = Vec::new();
        for i in 0..n {
            let at = rng.vec(0.0, span).floor();
            quads.extend(cuboid(at, at + Vec3::ONE, base + i * 8));
        }
        quads
    };
    let sorted = |mut m: WorldMesh| {
        m.sections
            .sort_by_key(|s| aktis_render::mesh::section_order(s.key));
        m
    };
    // Cubes over 40 × 40 blocks (several chunks), then a denser patch in one chunk.
    let before = scene(&mut rng, 400, 0, 40.0);
    let mut grid = QuadGrid::build(&sorted(mesh(&before)));
    let chunk_of = |p: Vec3| {
        let w = ORIGIN.as_vec3() + p;
        IVec2::new((w.x / 16.0).floor() as i32, (w.z / 16.0).floor() as i32)
    };
    let target = chunk_of(Vec3::new(12.0, 0.0, 10.0));
    let mut after: Vec<TestQuad> = before
        .into_iter()
        .filter(|q| chunk_of(q.corners[0]) != target)
        .collect();
    let extra = scene(&mut rng, 300, 4000, 16.0);
    after.extend(
        extra
            .into_iter()
            .filter(|q| chunk_of(q.corners[0]) == target),
    );
    let new_mesh = sorted(mesh(&after));
    let changed: std::collections::HashSet<IVec2> = [target].into();
    grid.update(&new_mesh, &changed).unwrap();
    let fresh = QuadGrid::build(&new_mesh);
    assert_eq!(grid.stats().quads, fresh.stats().quads);
    assert!(
        grid.quads().len() > fresh.quads().len(),
        "the quad pool grew"
    );
    for i in 0..4000 {
        let origin = rng.vec(-4.0, 44.0);
        let dir = rng.vec(-1.0, 1.0);
        if dir.length_squared() < 1e-6 {
            continue;
        }
        let r = ray(origin, dir);
        let a = grid.trace(&r, 0.0, f32::INFINITY, Faces::Both, |_, _| true);
        let b = fresh.trace(&r, 0.0, f32::INFINITY, Faces::Both, |_, _| true);
        assert_eq!(
            a.map(|h| (label(&grid, Some(h)), h.t.to_bits())),
            b.map(|h| (label(&fresh, Some(h)), h.t.to_bits())),
            "ray {i}"
        );
    }
    // A chunk outside the grid can't be patched when it has quads; without, it's skipped.
    let far: std::collections::HashSet<IVec2> = [IVec2::new(500, 500)].into();
    assert_eq!(grid.update(&new_mesh, &far), Ok(()));
    let out = Vec3::new(500.0 * 16.0, 0.0, 500.0 * 16.0) - ORIGIN.as_vec3() + 1.0;
    let mut quads = after;
    quads.extend(unit_cube(out, 9000));
    assert_eq!(
        grid.update(&sorted(mesh(&quads)), &far),
        Err(UpdateError::Outside(IVec2::new(500, 500)))
    );
}

/// A moved selection (M22 task 1): the grid's box follows it, the chunks in both keep
/// their ranges, and the result traces like a fresh build of the moved mesh.
#[test]
fn a_moved_selection_traces_like_a_fresh_build() {
    let mut rng = Lcg(0x5e1ec7);
    // World chunk columns 62..=66 along x, -126..=-124 along z (5 × 3, blocks of whole
    // chunks), moved two chunks east.
    let sel = |cx: i32| {
        aktis_world::Selection::new(
            IVec3::new(cx * 16, ORIGIN.y, -126 * 16),
            IVec3::new(cx * 16 + 5 * 16 - 1, ORIGIN.y + 47, -123 * 16 - 1),
        )
    };
    let (a, b) = (sel(62), sel(64));
    let cubes: Vec<Vec3> = (0..900)
        .map(|_| {
            let w = rng.vec(0.0, 1.0) * Vec3::new(7.0 * 16.0, 40.0, 3.0 * 16.0);
            (Vec3::new(62.0 * 16.0, ORIGIN.y as f32, -126.0 * 16.0) + w).floor() - ORIGIN.as_vec3()
        })
        .collect();
    let world_of = |p: Vec3| (ORIGIN.as_vec3() + p).as_ivec3();
    let mesh_in = |s: aktis_world::Selection| {
        let quads: Vec<TestQuad> = cubes
            .iter()
            .enumerate()
            .filter(|(_, c)| s.contains(world_of(**c)))
            .flat_map(|(i, &c)| cuboid(c, c + Vec3::ONE, (i * 8) as u16))
            .collect();
        let mut m = mesh(&quads);
        m.sections
            .sort_by_key(|s| aktis_render::mesh::section_order(s.key));
        m.selection = Some(s);
        m
    };
    let mut grid = QuadGrid::build(&mesh_in(a));
    let moved = mesh_in(b);
    // Leaving columns 62, 63 and entering 67, 68, with the ring round them.
    let changed: std::collections::HashSet<IVec2> = (61..=69)
        .filter(|x| !(64..=66).contains(x) || *x == 64 || *x == 66)
        .flat_map(|x| (-127..=-123).map(move |z| IVec2::new(x, z)))
        .collect();
    grid.update(&moved, &changed).unwrap();
    let fresh = QuadGrid::build(&moved);
    assert_eq!(grid.grid_min(), fresh.grid_min());
    assert_eq!(grid.dims(), fresh.dims());
    assert_eq!(grid.stats().quads, fresh.stats().quads);
    for i in 0..4000 {
        let origin = Vec3::new(64.0 * 16.0 - 8.0, ORIGIN.y as f32 - 4.0, -127.0 * 16.0)
            + rng.vec(0.0, 1.0) * Vec3::new(5.0 * 16.0 + 16.0, 56.0, 4.0 * 16.0)
            - ORIGIN.as_vec3();
        let dir = rng.vec(-1.0, 1.0);
        if dir.length_squared() < 1e-6 {
            continue;
        }
        let r = ray(origin, dir);
        let a = grid.trace(&r, 0.0, f32::INFINITY, Faces::Both, |_, _| true);
        let b = fresh.trace(&r, 0.0, f32::INFINITY, Faces::Both, |_, _| true);
        assert_eq!(
            a.map(|h| (label(&grid, Some(h)), h.t.to_bits())),
            b.map(|h| (label(&fresh, Some(h)), h.t.to_bits())),
            "ray {i}"
        );
    }
}
