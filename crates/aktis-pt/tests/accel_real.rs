//! Opt-in test: build the quad grid for the area around spawn of a real save and trace a
//! low-resolution image of camera rays on the CPU. Needs `AKTIS_TEST_CLIENT_JAR` and
//! `AKTIS_TEST_WORLD`; skips otherwise. `AKTIS_TEST_RADIUS` sets the chunk radius (default 4).
//! Prints memory, build time and trace speed.

use std::time::Instant;

use aktis_assets::{AssetSource, AssetStack};
use aktis_pt::accel::{Faces, QuadGrid, Ray};
use aktis_render::camera::CameraRig;
use aktis_render::mesh::{MeshAssets, mesh_world};
use aktis_scene::Camera;
use aktis_world::{Dimension, Selection, World};
use glam::{Vec2, Vec3};

#[test]
fn builds_and_traces_real_world() {
    let (Ok(jar), Ok(save)) = (
        std::env::var("AKTIS_TEST_CLIENT_JAR"),
        std::env::var("AKTIS_TEST_WORLD"),
    ) else {
        eprintln!("AKTIS_TEST_CLIENT_JAR / AKTIS_TEST_WORLD not set; skipping");
        return;
    };
    let radius = std::env::var("AKTIS_TEST_RADIUS")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(4);

    let world = World::open(&save).unwrap();
    let spawn = world.info().spawn.unwrap_or_default();
    let sel = Selection::around(spawn, radius, -64, 319);
    let (grid, _) = world.load(Dimension::Overworld, &sel, |_, _| {}).unwrap();
    let mut stack = AssetStack::new();
    stack.push(AssetSource::ClientJar(jar.into())).unwrap();
    let assets = MeshAssets::build(&stack, grid.states());
    let mesh = mesh_world(&grid, &assets);

    let accel = QuadGrid::build(&mesh);
    let s = accel.stats();
    eprintln!(
        "radius {radius}: {} quads ({} degenerate, {} skewed) | bricks {}/{} filled, {} cells, \
         {} list entries ({:.2} per quad) | {:.1} MiB | build {:?}",
        s.quads,
        s.degenerate,
        s.skewed,
        s.filled_bricks,
        s.bricks,
        s.cells,
        s.list_entries,
        s.list_entries as f64 / s.quads.max(1) as f64,
        s.bytes as f64 / 1048576.0,
        s.build_time
    );

    // The app's overview camera: 40 blocks south-east of spawn and 30 up, looking at it.
    let target = spawn.as_vec3();
    let eye = target + Vec3::new(40.0, 30.0, 40.0);
    let dir = (target - eye).normalize();
    let camera = Camera {
        position: eye,
        yaw: (-dir.x).atan2(dir.z).to_degrees(),
        pitch: (-dir.y).asin().to_degrees(),
        ..Camera::default()
    };
    let (w, h) = (160, 90);
    let rig = CameraRig::new(&camera, mesh.origin, (w, h));
    let rays: Vec<Ray> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .map(|(x, y)| Ray {
            origin: rig.eye,
            dir: rig.ray_dir(Vec2::new(x as f32 + 0.5, y as f32 + 0.5)),
        })
        .collect();

    let t = Instant::now();
    let hits: Vec<_> = rays
        .iter()
        .map(|r| accel.trace(r, 0.0, f32::INFINITY, Faces::Front, |_, _| true))
        .collect();
    let elapsed = t.elapsed();
    let n = hits.iter().filter(|h| h.is_some()).count();
    eprintln!(
        "{w}×{h} primary rays: {n} hits, {:?} ({:.2} µs/ray, one thread)",
        elapsed,
        elapsed.as_secs_f64() * 1e6 / rays.len() as f64
    );

    // Spot-check a few rays against testing every quad.
    for i in (0..rays.len()).step_by(rays.len() / 12) {
        let brute =
            accel.trace_brute_force(&rays[i], 0.0, f32::INFINITY, Faces::Front, |_, _| true);
        assert_eq!(
            hits[i].map(|h| h.quad),
            brute.map(|h| h.quad),
            "ray {i} disagrees with brute force"
        );
    }

    // Every split quad (sloped fluids) adds one triangle.
    assert_eq!(s.quads + s.degenerate, mesh.stats.quads + s.skewed);
    assert!(
        n > rays.len() / 4,
        "the overview camera should mostly see terrain"
    );
}
