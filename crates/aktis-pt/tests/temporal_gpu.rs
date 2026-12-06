//! GPU tests for temporal denoising (M20 task 5): the blend, the rejection and the
//! reprojection of `aktis_pt::temporal`. Skip (pass) when no GPU adapter is available, e.g.
//! on CI.

use aktis_pt::passes::NO_DEPTH;
use aktis_pt::temporal::{ALPHA, TemporalDenoiser, TemporalFrame};
use aktis_render::GpuContext;
use aktis_scene::{Camera, Projection};
use glam::Vec3;

fn gpu() -> Option<GpuContext> {
    let instance = wgpu::Instance::default();
    let adapter =
        match pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
        {
            Ok(a) => a,
            Err(e) => {
                eprintln!("no GPU adapter ({e}); skipping");
                return None;
            }
        };
    // Software adapters count as "no GPU" (see pt_gpu.rs).
    if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
        eprintln!("software adapter ({}); skipping", adapter.get_info().name);
        return None;
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("aktis temporal test device"),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .ok()?;
    Some(GpuContext { device, queue })
}

const SIZE: (u32, u32) = (32, 16);
const PIXELS: usize = (SIZE.0 * SIZE.1) as usize;

/// A wall square to the view at `depth`: one albedo, the normal facing the camera.
struct Wall {
    albedo: Vec<[f32; 3]>,
    normal: Vec<[f32; 3]>,
    depth: Vec<f32>,
}

fn wall(depth: f32) -> Wall {
    Wall {
        albedo: vec![[0.5, 0.4, 0.3]; PIXELS],
        normal: vec![[0.0, 0.0, -1.0]; PIXELS],
        depth: vec![depth; PIXELS],
    }
}

fn blend(
    gpu: &GpuContext,
    t: &mut TemporalDenoiser,
    w: &Wall,
    color: &[[f32; 4]],
    camera: &Camera,
) -> Vec<[f32; 4]> {
    t.blend(
        gpu,
        &TemporalFrame {
            size: SIZE,
            color,
            albedo: &w.albedo,
            normal: &w.normal,
            depth: &w.depth,
            camera,
        },
    )
    .unwrap()
}

fn grey(v: f32) -> [f32; 4] {
    [v, v, v, 1.0]
}

fn close(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4)
}

/// A camera looking south (+z) at a wall 10 blocks away.
fn camera() -> Camera {
    Camera {
        position: Vec3::new(0.5, 64.0, 0.5),
        ..Camera::default()
    }
}

#[test]
fn a_still_camera_blends_with_the_clamped_history() {
    let Some(gpu) = gpu() else { return };
    let mut t = TemporalDenoiser::new(&gpu);
    let cam = camera();
    let w = wall(10.0);
    // The first frame passes unchanged.
    let first = vec![grey(0.5); PIXELS];
    assert_eq!(blend(&gpu, &mut t, &w, &first, &cam), first);
    assert!(t.has_history());
    // A checkerboard of 0 and 1: every 3 × 3 neighbourhood spans 0–1, so the history (0.5)
    // isn't clamped and each pixel is 0.8 × 0.5 + 0.2 × itself.
    let checker: Vec<[f32; 4]> = (0..PIXELS)
        .map(|i| {
            let (x, y) = (i as u32 % SIZE.0, i as u32 / SIZE.0);
            grey(((x + y) % 2) as f32)
        })
        .collect();
    let out = blend(&gpu, &mut t, &w, &checker, &cam);
    for (o, c) in out.iter().zip(&checker) {
        let want = grey((1.0 - ALPHA) * 0.5 + ALPHA * c[0]);
        assert!(close(*o, want), "{o:?} vs {want:?}");
    }
    // A flat frame clamps the history to itself: no ghosting of the checkerboard.
    let flat = vec![grey(0.2); PIXELS];
    let out = blend(&gpu, &mut t, &w, &flat, &cam);
    assert!(out.iter().all(|o| close(*o, grey(0.2))));
}

#[test]
fn another_surface_or_a_reset_rejects_the_history() {
    let Some(gpu) = gpu() else { return };
    let mut t = TemporalDenoiser::new(&gpu);
    let cam = camera();
    let w = wall(10.0);
    let checker: Vec<[f32; 4]> = (0..PIXELS).map(|i| grey((i % 2) as f32)).collect();
    blend(&gpu, &mut t, &w, &vec![grey(0.5); PIXELS], &cam);
    // Another albedo, normal, depth or the sky: the current colour comes back.
    let mut other = wall(10.0);
    other.albedo = vec![[0.9, 0.4, 0.3]; PIXELS];
    assert_eq!(blend(&gpu, &mut t, &other, &checker, &cam), checker);
    let mut turned = wall(10.0);
    turned.normal = vec![[0.0, 1.0, 0.0]; PIXELS];
    assert_eq!(blend(&gpu, &mut t, &turned, &checker, &cam), checker);
    assert_eq!(blend(&gpu, &mut t, &wall(12.0), &checker, &cam), checker);
    assert_eq!(
        blend(&gpu, &mut t, &wall(NO_DEPTH), &checker, &cam),
        checker
    );
    t.reset();
    assert!(!t.has_history());
    assert_eq!(blend(&gpu, &mut t, &w, &checker, &cam), checker);
}

#[test]
fn a_moving_camera_reprojects_the_history() {
    let Some(gpu) = gpu() else { return };
    let mut t = TemporalDenoiser::new(&gpu);
    // Orthographic, 8 blocks for 16 rows: half a block per pixel.
    let mut cam = Camera {
        projection: Projection::Orthographic,
        ortho_height: 8.0,
        ..camera()
    };
    let w = wall(10.0);
    // Column x of the wall shows the value x (+ the camera's offset in pixels).
    let ramp = |shift: f32| -> Vec<[f32; 4]> {
        (0..PIXELS)
            .map(|i| grey((i as u32 % SIZE.0) as f32 + shift))
            .collect()
    };
    blend(&gpu, &mut t, &w, &ramp(0.0), &cam);
    // Two pixels to the right: column x now shows what column x + 2 showed, which the
    // reprojected history holds too, so the blend is the current frame. Without
    // reprojection it would lag behind (0.8 × (x + 1) + 0.2 × (x + 2)).
    cam.position += cam.right() * 1.0;
    let now = ramp(2.0);
    let out = blend(&gpu, &mut t, &w, &now, &cam);
    for (i, (o, c)) in out.iter().zip(&now).enumerate() {
        assert!(close(*o, *c), "pixel {i}: {o:?} vs {c:?}");
    }

    // Perspective, a turn: the sky behind each pixel moves with the turn.
    let mut t = TemporalDenoiser::new(&gpu);
    let mut cam = camera();
    let sky = wall(NO_DEPTH);
    blend(&gpu, &mut t, &sky, &ramp(0.0), &cam);
    cam.yaw += 5.0;
    let out = blend(&gpu, &mut t, &sky, &ramp(0.0), &cam);
    // The history comes from other columns (clamped to the neighbourhood): not the plain
    // current frame, yet within one column of it.
    assert_ne!(out, ramp(0.0));
    for (o, c) in out.iter().zip(&ramp(0.0)) {
        assert!((o[0] - c[0]).abs() <= 1.0 + 1e-4);
    }
}
