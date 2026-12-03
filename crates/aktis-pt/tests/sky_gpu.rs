//! GPU tests for the M12 skies: the path tracer's sky against the CPU mirror
//! (`aktis_pt::sky::SkyModel`). Skip (pass) when no GPU adapter is available, e.g. on CI.

use aktis_pt::PathTracer;
use aktis_pt::color::display;
use aktis_pt::sky::SkyModel;
use aktis_render::camera::CameraRig;
use aktis_render::{FrameInput, GpuContext, RenderEngine, readback};
use aktis_scene::{Scene, SkyKind};
use glam::{IVec3, Vec2};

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
        label: Some("aktis pt sky test device"),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .ok()?;
    Some(GpuContext { device, queue })
}

/// `PASSES` passes of `scene` with no world (only the sky), as RGBA8.
fn sky_image(gpu: &GpuContext, pt: &mut PathTracer, scene: &Scene, size: (u32, u32)) -> Vec<u8> {
    pt.reset();
    for _ in 0..PASSES {
        pt.render(gpu, &FrameInput::still(scene, size)).unwrap();
    }
    readback::read_rgba8(gpu, pt.output_texture().unwrap()).unwrap()
}

/// Passes per test image: jittered rays average over the pixel.
const PASSES: u32 = 128;

/// Every pixel matches the CPU sky averaged over the pixel (4 × 4 directions).
fn assert_matches_cpu(rgba: &[u8], scene: &Scene, size: (u32, u32), tol: i32) {
    assert_matches_model(rgba, scene, &SkyModel::new(scene), size, tol);
}

/// Like [`assert_matches_cpu`] with the CPU sky `model`.
fn assert_matches_model(rgba: &[u8], scene: &Scene, model: &SkyModel, size: (u32, u32), tol: i32) {
    let rig = CameraRig::new(&scene.camera, IVec3::ZERO, size);
    for y in 0..size.1 {
        for x in 0..size.0 {
            let mut sum = glam::Vec3::ZERO;
            for j in 0..4 {
                for i in 0..4 {
                    let at = Vec2::new(
                        x as f32 + (i as f32 + 0.5) / 4.0,
                        y as f32 + (j as f32 + 0.5) / 4.0,
                    );
                    sum += model.radiance(rig.ray_dir(at));
                }
            }
            let dir = rig.ray_dir(Vec2::new(x as f32 + 0.5, y as f32 + 0.5));
            let want = display(sum / 16.0, scene.camera.exposure);
            let i = ((y * size.0 + x) * 4) as usize;
            let got = &rgba[i..i + 3];
            for c in 0..3 {
                assert!(
                    (i32::from(got[c]) - i32::from(want[c])).abs() <= tol,
                    "pixel {x},{y} ({dir}): {got:?} vs {want:?}"
                );
            }
        }
    }
}

#[test]
fn nishita_sky_matches_the_cpu_table() {
    let Some(gpu) = gpu() else { return };
    let mut pt = PathTracer::new(&gpu);
    let size = (24, 24);
    let mut scene = Scene::default();
    scene.sky.model = SkyKind::Nishita;
    scene.camera.fov_y = 60.0;
    // Noon, looking up and away from the sun.
    scene.sun.azimuth = 180.0;
    scene.sun.altitude = 60.0;
    scene.camera.yaw = 180.0; // north, the sun behind
    scene.camera.pitch = -40.0;
    let rgba = sky_image(&gpu, &mut pt, &scene, size);
    assert_matches_cpu(&rgba, &scene, size, 3);
    // Sunset, looking at the sun's side of the horizon (brighter exposure for the dim sky).
    scene.sun.azimuth = 270.0;
    scene.sun.altitude = 2.0;
    scene.sun.angular_diameter = 0.0; // no disk in the comparison
    scene.camera.yaw = 90.0; // west, towards the sun
    scene.camera.pitch = -15.0;
    scene.camera.exposure = 1.0;
    let rgba = sky_image(&gpu, &mut pt, &scene, size);
    assert_matches_cpu(&rgba, &scene, size, 3);
}

#[test]
fn preetham_sky_still_matches_the_cpu_formula() {
    let Some(gpu) = gpu() else { return };
    let mut pt = PathTracer::new(&gpu);
    let size = (24, 24);
    let mut scene = Scene::default();
    scene.camera.pitch = -30.0;
    scene.sun.angular_diameter = 0.0;
    scene.sky.intensity = 0.7;
    let rgba = sky_image(&gpu, &mut pt, &scene, size);
    assert_matches_cpu(&rgba, &scene, size, 2);
}

#[test]
fn gradient_and_solid_skies_match_the_cpu_map() {
    let Some(gpu) = gpu() else { return };
    let mut pt = PathTracer::new(&gpu);
    let size = (24, 24);
    let mut scene = Scene::default();
    scene.sky.model = SkyKind::Gradient;
    scene.sky.gradient = vec![
        aktis_scene::GradientStop {
            elevation: -10.0,
            color: glam::Vec3::new(0.6, 0.3, 0.1),
        },
        aktis_scene::GradientStop {
            elevation: 40.0,
            color: glam::Vec3::new(0.05, 0.15, 0.5),
        },
    ];
    scene.sun.angular_diameter = 0.0;
    scene.camera.fov_y = 70.0;
    scene.camera.pitch = -15.0;
    let rgba = sky_image(&gpu, &mut pt, &scene, size);
    assert_matches_cpu(&rgba, &scene, size, 3);
    scene.sky.model = SkyKind::Solid;
    scene.sky.color = glam::Vec3::new(0.3, 0.1, 0.4);
    let rgba = sky_image(&gpu, &mut pt, &scene, size);
    assert_matches_cpu(&rgba, &scene, size, 2);
}

#[test]
fn hdri_sky_matches_the_cpu_map_turned_and_mirrored() {
    let Some(gpu) = gpu() else { return };
    let mut pt = PathTracer::new(&gpu);
    let size = (24, 24);
    // A smooth handmade map: colour by direction, so turns and mirrors show.
    let (w, h) = (128u32, 64u32);
    let texels = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .map(|(x, y)| {
            let d = aktis_pt::sky::equirect_dir(
                (x as f32 + 0.5) / w as f32,
                (y as f32 + 0.5) / h as f32,
            );
            glam::Vec3::new(0.3 + 0.25 * d.x, 0.3 + 0.25 * d.y, 0.3 + 0.25 * d.z)
        })
        .collect();
    let map = std::sync::Arc::new(aktis_pt::sky::EnvMap::new((w, h), texels));
    pt.set_sky_image(Some(map.clone()));
    let mut cache = aktis_pt::sky::SkyCache::default();
    cache.set_image(Some(map));
    let mut scene = Scene::default();
    scene.sky.model = SkyKind::Hdri;
    scene.sun.angular_diameter = 0.0;
    scene.camera.fov_y = 70.0;
    scene.camera.yaw = 50.0;
    scene.camera.pitch = -20.0;
    scene.sky.map.yaw = 70.0;
    scene.sky.map.pitch = 15.0;
    scene.sky.map.roll = -10.0;
    for mirror in [false, true] {
        scene.sky.map.mirror = mirror;
        let rgba = sky_image(&gpu, &mut pt, &scene, size);
        let model = SkyModel::with_cache(&scene, &mut cache);
        assert_matches_model(&rgba, &scene, &model, size, 2);
    }
}
