use super::*;

fn scene(altitude: f32, turbidity: f32) -> Scene {
    let mut s = Scene::default();
    s.sun.altitude = altitude;
    s.sun.azimuth = 90.0;
    s.sky.turbidity = turbidity;
    s
}

fn nishita(altitude: f32, turbidity: f32) -> Scene {
    let mut s = scene(altitude, turbidity);
    s.sky.model = SkyKind::Nishita;
    s
}

fn luminance(c: Vec3) -> f32 {
    c.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

fn blueness(c: Vec3) -> f32 {
    c.z / c.x.max(1e-9)
}

#[test]
fn clear_day_sky_is_blue_and_bright_near_the_sun() {
    let m = SkyModel::new(&scene(45.0, 3.0));
    let zenith = m.radiance(Vec3::Y);
    assert!(zenith.z > zenith.x * 1.3, "zenith should be blue: {zenith}");
    // Circumsolar region much brighter than the sky opposite the sun at the same height.
    let toward = m.radiance((m.sun_dir + Vec3::new(0.0, 0.0, 0.05)).normalize());
    let away = m.radiance(Vec3::new(-m.sun_dir.x, m.sun_dir.y, -m.sun_dir.z));
    assert!(
        luminance(toward) > 3.0 * luminance(away),
        "{toward} vs {away}"
    );
    // Sky luminance is a plausible fraction of sunlight (radiance ~0.05–0.5 here).
    assert!((0.03..0.6).contains(&luminance(zenith)), "{zenith}");
}

#[test]
fn horizon_is_brighter_and_whiter_than_the_sky_above_it() {
    // Opposite the sun: the horizon glows brighter and whiter than the sky 45° up.
    let m = SkyModel::new(&scene(60.0, 3.0));
    let mid = m.radiance(Vec3::new(-1.0, 1.0, 0.0).normalize());
    let horizon = m.radiance(Vec3::new(-1.0, 0.02, 0.0).normalize());
    assert!(luminance(horizon) > luminance(mid), "{horizon} vs {mid}");
    assert!(blueness(horizon) < blueness(mid));
}

#[test]
fn below_the_horizon_directions_use_the_horizon_colour() {
    for s in [scene(30.0, 3.0), nishita(30.0, 3.0)] {
        let m = SkyModel::new(&s);
        let down = m.radiance(Vec3::new(0.3, -0.9, 0.1).normalize());
        let horizon = m.radiance(Vec3::new(0.3, 0.0, 0.1).normalize());
        assert!(down.is_finite());
        assert!(
            (down - horizon).abs().max_element() < 1e-5,
            "{:?}: {down} vs {horizon}",
            s.sky.model
        );
        assert!(m.radiance(Vec3::NEG_Y).is_finite());
    }
}

#[test]
fn night_is_dark_and_twilight_fades() {
    let mut moonless = scene(-10.0, 3.0);
    moonless.night.moon = 0.0;
    assert_eq!(SkyModel::new(&moonless).radiance(Vec3::Y), Vec3::ZERO);
    let night = SkyModel::new(&scene(-10.0, 3.0));
    assert_eq!(
        night.radiance(Vec3::Y),
        moon::NIGHT_GLOW,
        "only the night glow"
    );
    assert_eq!(night.sun_irradiance, Vec3::ZERO);
    let dusk = SkyModel::new(&scene(-3.0, 3.0));
    let day = SkyModel::new(&scene(0.0, 3.0));
    let (d, s) = (
        luminance(dusk.radiance(Vec3::Y)),
        luminance(day.radiance(Vec3::Y)),
    );
    assert!(d > 0.0 && d < s, "dusk {d}, sunset {s}");
    assert_eq!(dusk.sun_irradiance, Vec3::ZERO);
}

#[test]
fn low_sun_is_dimmer_and_redder() {
    for kind in [SkyKind::Preetham, SkyKind::Nishita] {
        let at = |altitude| {
            let mut s = scene(altitude, 3.0);
            s.sky.model = kind;
            SkyModel::new(&s).sun_irradiance
        };
        let (high, low) = (at(70.0), at(5.0));
        assert!(luminance(low) < 0.5 * luminance(high), "{low} vs {high}");
        assert!(
            low.x / low.z > high.x / high.z,
            "{kind:?}: low sun should be redder"
        );
        // Overhead clear-day sun is about the reference irradiance π (green channel).
        let zenith = at(90.0);
        assert!(
            (zenith.y - SUN_IRRADIANCE).abs() < 0.05,
            "{kind:?}: {zenith}"
        );
    }
}

#[test]
fn haze_dims_the_sun_and_greys_the_sky() {
    for kind in [SkyKind::Preetham, SkyKind::Nishita] {
        let at = |turbidity| {
            let mut s = scene(45.0, turbidity);
            s.sky.model = kind;
            SkyModel::new(&s)
        };
        let (clear, hazy) = (at(2.5), at(8.0));
        assert!(luminance(hazy.sun_irradiance) < luminance(clear.sun_irradiance));
        let sat = |c: Vec3| (c.max_element() - c.min_element()) / c.max_element();
        assert!(
            sat(hazy.radiance(Vec3::Y)) < sat(clear.radiance(Vec3::Y)),
            "{kind:?}"
        );
        // Out-of-range turbidity is clamped, not exploded.
        assert!(at(100.0).radiance(Vec3::Y).is_finite());
    }
}

#[test]
fn sun_disk_carries_the_sun_irradiance() {
    let m = SkyModel::new(&scene(45.0, 3.0));
    let omega = 2.0 * std::f32::consts::PI * (1.0 - m.sun_cos_radius);
    assert!((m.sun_disk_radiance() * omega - m.sun_irradiance).length() < 1e-3);
    let mut point = scene(45.0, 3.0);
    point.sun.angular_diameter = 0.0;
    assert_eq!(SkyModel::new(&point).sun_disk_radiance(), Vec3::ZERO);
}

#[test]
fn horizontal_sky_irradiance_is_a_fraction_of_sunlight() {
    for s in [scene(45.0, 3.0), nishita(45.0, 3.0)] {
        let m = SkyModel::new(&s);
        let sky = luminance(m.irradiance(Vec3::Y, 32));
        let sun = luminance(m.sun_irradiance) * m.sun_dir.y;
        // Clear day: diffuse sky light is a fraction of direct sunlight on the ground.
        // Measured skies give ~15–25 %; Preetham's zenith luminance is on the bright side
        // (~45 % here).
        assert!(
            sky > 0.05 * sun && sky < 0.6 * sun,
            "{:?}: sky {sky}, sun {sun}",
            s.sky.model
        );
    }
}

#[test]
fn sky_intensity_scales_the_sky_only() {
    for mut s in [scene(30.0, 3.0), nishita(30.0, 3.0)] {
        let base = SkyModel::new(&s);
        s.sky.intensity = 0.5;
        let half = SkyModel::new(&s);
        let d = Vec3::new(0.2, 0.7, 0.3).normalize();
        assert!((half.radiance(d) * 2.0 - base.radiance(d)).length() < 1e-5);
        assert_eq!(half.sun_irradiance, base.sun_irradiance);
    }
}

// Nishita (M12 task 1): the roadmap's checks.

#[test]
fn nishita_zenith_is_bluer_than_the_horizon_at_noon() {
    let m = SkyModel::new(&nishita(60.0, 3.0));
    let zenith = m.radiance(Vec3::Y);
    // Opposite the sun, so the Mie glow around it doesn't count.
    let horizon = m.radiance(Vec3::new(-1.0, 0.01, 0.0).normalize());
    assert!(zenith.z > zenith.x * 1.5, "blue zenith: {zenith}");
    assert!(
        blueness(zenith) > blueness(horizon),
        "{zenith} vs {horizon}"
    );
    assert!((0.03..1.0).contains(&luminance(zenith)), "{zenith}");
}

#[test]
fn nishita_horizon_reddens_at_sunset() {
    let noon = SkyModel::new(&nishita(60.0, 3.0));
    let sunset = SkyModel::new(&nishita(1.0, 3.0));
    // Towards the sun (east, azimuth 90 = +x), just above the horizon.
    let east = Vec3::new(1.0, 0.03, 0.05).normalize();
    let (a, b) = (noon.radiance(east), sunset.radiance(east));
    assert!(b.x > b.z, "sunset horizon should be red-orange: {b}");
    assert!(
        b.x / b.z > 2.0 * (a.x / a.z),
        "redder than at noon: {b} vs {a}"
    );
    // Twilight keeps the zenith blue (ozone), unlike the horizon below the sun.
    let z = sunset.radiance(Vec3::Y);
    assert!(z.z > z.x, "twilight zenith stays blue: {z}");
}

#[test]
fn nishita_is_dark_at_minus_ten_degrees() {
    let noon = luminance(SkyModel::new(&nishita(60.0, 3.0)).radiance(Vec3::Y));
    let mut moonless = nishita(-10.0, 3.0);
    moonless.night.moon = 0.0; // no night glow
    let night = SkyModel::new(&moonless);
    // Nautical twilight: the zenith and the sky away from the sun are dark; a faint glow
    // stays on the horizon below the sun.
    for (d, most) in [
        (Vec3::Y, 1e-3),
        (Vec3::NEG_X, 1e-3),
        (Vec3::new(1.0, 0.05, 0.0).normalize(), 5e-3),
    ] {
        let l = luminance(night.radiance(d));
        assert!(l < most * noon, "{d}: {l} vs noon {noon}");
    }
    assert_eq!(night.sun_irradiance, Vec3::ZERO);
    // Civil twilight (−3°) still has a visible glow.
    let dusk = luminance(SkyModel::new(&nishita(-3.0, 3.0)).radiance(Vec3::Y));
    assert!(dusk > 1e-4 * noon && dusk < 0.2 * noon, "{dusk} vs {noon}");
}

#[test]
fn nishita_table_matches_the_direct_integral() {
    // Texel centres hold exactly the integrated value; the lookup lands on them.
    let lut = NishitaLut::bake(3.0, 30.0);
    let sun = Vec3::new(30f32.to_radians().cos(), 30f32.to_radians().sin(), 0.0);
    let col = 100usize;
    let s = col as f32 / (nishita::LUT_WIDTH - 1) as f32;
    let elevation = s * s * std::f32::consts::FRAC_PI_2;
    let dir = Vec3::new(elevation.cos(), elevation.sin(), 0.0);
    let (x, y) = nishita::lut_coords(dir, sun);
    assert!((x - col as f32).abs() < 1e-2 && y.abs() < 1e-3, "{x} {y}");
    let a = lut.radiance(dir, sun);
    assert!((a - lut.texels[col]).length() < 1e-2 * lut.texels[col].length() + 1e-6);
}

#[test]
fn nishita_cache_bakes_once_per_sun() {
    let mut cache = NishitaCache::default();
    let a = cache.get(3.0, 20.0);
    let b = cache.get(3.0, 20.0);
    assert!(Arc::ptr_eq(&a, &b));
    let c = cache.get(3.0, 21.0);
    assert!(!Arc::ptr_eq(&a, &c));
    assert_eq!(c.altitude, 21.0);
}

#[test]
fn half_floats() {
    assert_eq!(f16_bits(0.0), 0);
    assert_eq!(f16_bits(1.0), 0x3c00);
    assert_eq!(f16_bits(-2.0), 0xc000);
    assert_eq!(f16_bits(65504.0), 0x7bff);
    assert_eq!(f16_bits(1e9), 0x7bff, "clamped, not infinite");
    assert_eq!(f16_bits(0.5), 0x3800);
    assert_eq!(f16_bits(6.103_515_6e-5), 0x0400, "smallest normal");
    assert_eq!(f16_bits(5.960_464_5e-8), 0x0001, "smallest subnormal");
    assert_eq!(f16_bits(1.0 + 1.0 / 2048.0), 0x3c00, "ties to even");
    assert_eq!(f16_bits(f32::NAN), 0);
}

#[test]
fn equirect_mapping_round_trips_and_faces_north_in_the_middle() {
    let close = |a: Vec3, b: Vec3| (a - b).length() < 1e-5;
    assert!(close(equirect_dir(0.5, 0.5), Vec3::NEG_Z), "centre = north");
    assert!(
        close(equirect_dir(0.75, 0.5), Vec3::X),
        "right of centre = east"
    );
    assert!(close(equirect_dir(0.25, 0.5), Vec3::NEG_X), "west");
    assert!(close(equirect_dir(0.3, 0.0), Vec3::Y), "top = up");
    for (u, v) in [(0.1, 0.2), (0.6, 0.7), (0.9, 0.45)] {
        let (a, b) = equirect_uv(equirect_dir(u, v));
        assert!(
            (a - u).abs() < 1e-5 && (b - v).abs() < 1e-5,
            "{u} {v} → {a} {b}"
        );
    }
}

#[test]
fn seen_multipliers_scale_only_what_the_camera_sees() {
    let mut s = scene(30.0, 3.0);
    s.sky.seen_intensity = 2.0;
    s.sun.seen_intensity = 4.0;
    let m = SkyModel::new(&s);
    let base = SkyModel::new(&scene(30.0, 3.0));
    let d = Vec3::new(0.1, 0.8, 0.2).normalize();
    assert_eq!(m.radiance(d), base.radiance(d), "lighting unchanged");
    assert!((m.seen_radiance(d) - base.radiance(d) * 2.0).length() < 1e-5);
    assert_eq!(m.sun_irradiance, base.sun_irradiance);
    assert!((m.seen_sun_disk_radiance() - base.sun_disk_radiance() * 4.0).length() < 1e-2);
    s.sun.draw_disc = false;
    let hidden = SkyModel::new(&s);
    assert_eq!(hidden.seen_sun_disk_radiance(), Vec3::ZERO);
    assert_eq!(
        hidden.sun_irradiance, base.sun_irradiance,
        "a hidden disc still lights"
    );
}

// Solid and gradient skies (M12 task 4).

fn stop(elevation: f32, c: f32) -> GradientStop {
    GradientStop {
        elevation,
        color: Vec3::splat(c),
    }
}

#[test]
fn gradient_lookup_is_linear_between_stops_and_flat_outside() {
    let stops = [stop(-30.0, 0.0), stop(0.0, 1.0), stop(60.0, 4.0)];
    let at = |e| env::gradient_color(&stops, e).x;
    assert_eq!(at(-90.0), 0.0, "below the first stop");
    assert_eq!(at(-30.0), 0.0);
    assert!((at(-15.0) - 0.5).abs() < 1e-6);
    assert_eq!(at(0.0), 1.0);
    assert!((at(30.0) - 2.5).abs() < 1e-6);
    assert_eq!(at(90.0), 4.0, "above the last stop");
    // Two stops at one elevation: a hard edge, no division by zero.
    let edge = [stop(0.0, 0.0), stop(0.0, 1.0), stop(10.0, 1.0)];
    assert_eq!(env::gradient_color(&edge, -1.0).x, 0.0);
    assert_eq!(env::gradient_color(&edge, 1.0).x, 1.0);
    assert!(env::gradient_color(&edge, 0.0).is_finite());
}

#[test]
fn gradient_and_solid_skies_sample_their_colours() {
    let mut s = scene(30.0, 3.0);
    s.sky.model = SkyKind::Gradient;
    s.sky.gradient = vec![stop(0.0, 1.0), stop(90.0, 3.0)];
    s.sky.intensity = 0.5;
    let m = SkyModel::new(&s);
    for e in [5.0f32, 30.0, 45.0, 80.0] {
        let d = Vec3::new(e.to_radians().cos(), e.to_radians().sin(), 0.0);
        let want = (1.0 + 2.0 * e / 90.0) * 0.5;
        assert!(
            (m.radiance(d).x - want).abs() < 0.01,
            "{e}°: {}",
            m.radiance(d)
        );
    }
    assert!(
        (m.radiance(Vec3::NEG_Y).x - 0.5).abs() < 1e-5,
        "below the horizon"
    );
    // Haze doesn't touch a gradient; the sun keeps lighting.
    assert!(m.sun_irradiance.y > 0.0);
    s.sky.model = SkyKind::Solid;
    s.sky.color = Vec3::new(0.2, 0.4, 0.8);
    let m = SkyModel::new(&s);
    for d in [Vec3::Y, Vec3::NEG_Y, Vec3::new(0.3, 0.1, -0.9).normalize()] {
        assert!((m.radiance(d) - s.sky.color * 0.5).length() < 1e-6);
    }
}

#[test]
fn sky_cache_reuses_a_map_until_its_colours_change() {
    let mut cache = SkyCache::default();
    let mut s = scene(30.0, 3.0);
    s.sky.model = SkyKind::Gradient;
    let a = SkyModel::with_cache(&s, &mut cache).env.unwrap();
    s.sun.altitude = 50.0;
    let b = SkyModel::with_cache(&s, &mut cache).env.unwrap();
    assert_eq!(a.id, b.id, "the sun doesn't rebuild a gradient");
    s.sky.gradient[0].color = Vec3::ZERO;
    let c = SkyModel::with_cache(&s, &mut cache).env.unwrap();
    assert_ne!(a.id, c.id);
    s.sky.model = SkyKind::Nishita;
    assert!(SkyModel::with_cache(&s, &mut cache).env.is_none());
}

#[test]
fn sky_maps_sample_bilinearly_and_wrap_round_the_horizon() {
    // 4 × 2 map: columns 0..3 = 0, 1, 2, 3.
    let texels = (0..8).map(|i| Vec3::splat((i % 4) as f32)).collect();
    let map = EnvMap::new((4, 2), texels);
    let at = |u: f32| map.sample(equirect_dir(u, 0.5)).x;
    assert!((at(0.125) - 0.0).abs() < 1e-4, "texel centre");
    assert!((at(0.25) - 0.5).abs() < 1e-4, "between columns 0 and 1");
    assert!((at(0.875) - 3.0).abs() < 1e-4, "last texel centre");
    assert!((at(0.999) - 1.5).abs() < 0.05, "wraps towards column 0");
    assert!(
        (at(0.0) - 1.5).abs() < 1e-3,
        "the seam blends columns 3 and 0"
    );
    let small = map.resized((2, 1));
    assert_eq!(small.size, (2, 1));
    assert!(small.texels.iter().all(|c| c.is_finite()));
}

// Image skies (M12 task 2).

/// A map-frame equirectangular map, black but for a bright patch round `dir`.
fn spot_map(size: (u32, u32), dir: Vec3, cos: f32, value: f32) -> EnvMap {
    let texels = (0..size.1)
        .flat_map(|y| (0..size.0).map(move |x| (x, y)))
        .map(|(x, y)| {
            let d = equirect_dir(
                (x as f32 + 0.5) / size.0 as f32,
                (y as f32 + 0.5) / size.1 as f32,
            );
            Vec3::splat(if d.dot(dir) > cos { value } else { 0.01 })
        })
        .collect();
    EnvMap::new(size, texels)
}

#[test]
fn map_rotation_turns_yaw_clockwise_pitches_and_mirrors() {
    let mut map = aktis_scene::SkyMap::default();
    let r = |m: &aktis_scene::SkyMap, world: Vec3| env::map_rotation(m) * world;
    assert!(
        (r(&map, Vec3::NEG_Z) - Vec3::NEG_Z).length() < 1e-6,
        "identity"
    );
    // Yaw 90: the map's centre (north in its frame) now looks east.
    map.yaw = 90.0;
    assert!((r(&map, Vec3::X) - Vec3::NEG_Z).length() < 1e-5);
    // Pitch 30: the centre tilts up.
    map.yaw = 0.0;
    map.pitch = 30.0;
    let up = Vec3::new(0.0, 30f32.to_radians().sin(), -30f32.to_radians().cos());
    assert!((r(&map, up) - Vec3::NEG_Z).length() < 1e-5);
    // Roll 90 (clockwise as seen looking at the centre): the map's up goes east.
    map.pitch = 0.0;
    map.roll = 90.0;
    assert!(
        (r(&map, Vec3::X) - Vec3::Y).length() < 1e-5,
        "{}",
        r(&map, Vec3::X)
    );
    // Mirror: east and west swap, north stays.
    map.roll = 0.0;
    map.mirror = true;
    assert!((r(&map, Vec3::X) - Vec3::NEG_X).length() < 1e-6);
    assert!((r(&map, Vec3::NEG_Z) - Vec3::NEG_Z).length() < 1e-6);
    // Orthogonal: the transpose maps back.
    map.yaw = 37.0;
    map.pitch = -12.0;
    map.roll = 5.0;
    let m = env::map_rotation(&map);
    assert!((m.transpose() * m - glam::Mat3::IDENTITY).abs_diff_eq(glam::Mat3::ZERO, 1e-5));
}

#[test]
fn angular_maps_put_north_in_the_centre_and_south_on_the_rim() {
    let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4;
    assert!(near(env::angular_uv(Vec3::NEG_Z), (0.5, 0.5)));
    assert!(
        near(env::angular_uv(Vec3::X), (0.75, 0.5)),
        "east halfway right"
    );
    assert!(near(env::angular_uv(Vec3::Y), (0.5, 0.25)), "up halfway up");
    let south = Vec3::new(1e-4, 0.0, 1.0).normalize();
    assert!(
        near(env::angular_uv(south), (1.0, 0.5)),
        "{:?}",
        env::angular_uv(south)
    );
    // A disc image with a red east and a blue up converts to the right places.
    let n = 64u32;
    let texels = (0..n * n)
        .map(|i| {
            let (u, v) = ((i % n) as f32 / n as f32, (i / n) as f32 / n as f32);
            Vec3::new(f32::from(u > 0.7), 0.0, f32::from(v < 0.3))
        })
        .collect();
    let map = env::from_texels((n, n), texels, aktis_scene::MapProjection::Angular).unwrap();
    assert_eq!(map.size, (2 * n, n));
    assert!(map.sample(Vec3::X).x > 0.9 && map.sample(Vec3::NEG_X).x < 0.1);
    assert!(map.sample(Vec3::Y).z > 0.9 && map.sample(Vec3::NEG_Y).z < 0.1);
}

#[test]
fn image_sky_samples_the_map_turned_by_the_rotation() {
    let mut cache = SkyCache::default();
    let mut s = scene(30.0, 3.0);
    s.sky.model = SkyKind::Hdri;
    // No image yet: the Preetham sky.
    let m = SkyModel::with_cache(&s, &mut cache);
    assert_eq!(m.kind, SkyKind::Preetham);
    let map = Arc::new(spot_map((64, 32), Vec3::NEG_Z, 0.95, 50.0));
    cache.set_image(Some(map.clone()));
    let m = SkyModel::with_cache(&s, &mut cache);
    assert_eq!(m.kind, SkyKind::Hdri);
    assert!(m.cdf.is_some());
    assert!(m.radiance(Vec3::NEG_Z).x > 40.0 && m.radiance(Vec3::X).x < 0.1);
    s.sky.map.yaw = 90.0;
    let m = SkyModel::with_cache(&s, &mut cache);
    assert!(m.radiance(Vec3::X).x > 40.0, "the spot turned east");
    assert!(m.sun_irradiance.y > 0.0, "the sun still lights");
    // Setting the same map again keeps its table.
    let cdf = m.cdf.clone().unwrap();
    cache.set_image(Some(map));
    assert!(Arc::ptr_eq(
        &cdf,
        &SkyModel::with_cache(&s, &mut cache).cdf.unwrap()
    ));
}

#[test]
fn cdf_follows_the_brightness_and_its_density_integrates_to_one() {
    let spot = Vec3::new(0.3, 0.5, -0.8).normalize();
    let map = spot_map((128, 64), spot, 0.98, 200.0);
    let cdf = EnvCdf::build(&map).unwrap();
    assert_eq!(cdf.size, (128, 64));
    // ∫ pdf dω = 1: average pdf × 4π over a uniform grid of directions.
    let n = 400;
    let mut sum = 0.0f64;
    for i in 0..n {
        for j in 0..n {
            let z = 1.0 - 2.0 * (i as f32 + 0.5) / n as f32;
            let phi = std::f32::consts::TAU * (j as f32 + 0.5) / n as f32;
            let r = (1.0 - z * z).sqrt();
            sum += f64::from(cdf.pdf(Vec3::new(r * phi.cos(), z, r * phi.sin())));
        }
    }
    let integral = sum / f64::from(n * n) * 4.0 * std::f64::consts::PI;
    assert!((integral - 1.0).abs() < 0.02, "∫ pdf = {integral}");
    // Samples land on the spot almost every time, and report the density pdf() gives.
    let mut rng = 0x1234_5678u32;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 17;
        rng ^= rng << 5;
        (rng >> 8) as f32 / (1u32 << 24) as f32
    };
    let mut on_spot = 0;
    for _ in 0..2000 {
        let (d, pdf) = cdf.sample([next(), next(), next(), next()]);
        assert!((d.length() - 1.0).abs() < 1e-4);
        let want = cdf.pdf(d);
        assert!((pdf - want).abs() <= want * 1e-3 + 1e-6, "{pdf} vs {want}");
        if d.dot(spot) > 0.97 {
            on_spot += 1;
        }
    }
    assert!(on_spot > 1800, "{on_spot} of 2000 on the spot");
    // Big maps are sampled on a smaller grid; a black map has no table.
    let big = spot_map((1024, 512), spot, 0.98, 1.0);
    assert_eq!(
        EnvCdf::build(&big).unwrap().size,
        (env::CDF_MAX_WIDTH, env::CDF_MAX_WIDTH / 2)
    );
    assert!(EnvCdf::build(&EnvMap::solid(Vec3::ZERO)).is_none());
}

#[test]
fn loads_hdr_exr_and_png_skies() {
    let dir = std::env::temp_dir().join(format!("aktis-sky-maps-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (w, h) = (16u32, 8u32);
    let px = |x: u32, y: u32| [x as f32 * 10.0, y as f32 * 0.5, 1.0 + (x + y) as f32];
    // Radiance HDR (handmade with the image crate's encoder).
    let hdr = dir.join("t.hdr");
    let pixels: Vec<image::Rgb<f32>> = (0..h)
        .flat_map(|y| (0..w).map(move |x| image::Rgb(px(x, y))))
        .collect();
    image::codecs::hdr::HdrEncoder::new(std::fs::File::create(&hdr).unwrap())
        .encode(&pixels, w as usize, h as usize)
        .unwrap();
    let map = env::load_map(&hdr, aktis_scene::MapProjection::Equirectangular).unwrap();
    assert_eq!(map.size, (w, h));
    let got = map.texels[(3 * w + 5) as usize];
    let want = Vec3::from(px(5, 3));
    assert!(
        (got - want).length() < want.length() * 0.02,
        "{got} vs {want}"
    );
    // OpenEXR (32-bit float RGB).
    let exr = dir.join("t.exr");
    let img = image::Rgb32FImage::from_fn(w, h, |x, y| image::Rgb(px(x, y)));
    image::DynamicImage::ImageRgb32F(img).save(&exr).unwrap();
    let map = env::load_map(&exr, aktis_scene::MapProjection::Equirectangular).unwrap();
    assert!((map.texels[(3 * w + 5) as usize] - want).length() < 1e-3);
    // PNG: sRGB decoded to linear.
    let png = dir.join("t.png");
    image::RgbImage::from_pixel(w, h, image::Rgb([188, 188, 188]))
        .save(&png)
        .unwrap();
    let map = env::load_map(&png, aktis_scene::MapProjection::Equirectangular).unwrap();
    assert!((map.texels[0].x - 0.5).abs() < 0.01, "{}", map.texels[0]);
    // Errors name the file.
    let err = env::load_map(&dir.join("missing.hdr"), Default::default()).unwrap_err();
    assert!(err.to_string().contains("missing.hdr"));
    std::fs::write(dir.join("bad.hdr"), b"not an image").unwrap();
    assert!(env::load_map(&dir.join("bad.hdr"), Default::default()).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

// Skyboxes (M12 task 3).

#[test]
fn skybox_faces_land_where_they_face_and_keep_their_orientation() {
    // Face i: brightness i + 1 (in red), with a green marker in its top-right quarter.
    let n = 16u32;
    let faces: [EnvMap; 6] = std::array::from_fn(|i| {
        let texels = (0..n * n)
            .map(|k| {
                let (x, y) = (k % n, k / n);
                let marker = x >= n / 2 && y < n / 2;
                Vec3::new((i + 1) as f32, f32::from(marker), 0.0)
            })
            .collect();
        EnvMap::new((n, n), texels)
    });
    let map = env::from_faces(&faces).unwrap();
    assert_eq!(map.size, (4 * n, 2 * n));
    let face_of = |d: Vec3| map.sample(d.normalize()).x.round() as usize - 1;
    for (i, d) in [
        Vec3::X,
        Vec3::NEG_X,
        Vec3::Y,
        Vec3::NEG_Y,
        Vec3::Z,
        Vec3::NEG_Z,
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(face_of(d), i, "face {i} at {d}");
    }
    let marked = |d: Vec3| map.sample(d.normalize()).y > 0.5;
    // Side faces, seen from inside: up is up, right is to the viewer's right.
    // North (−z): right = east. East (+x): right = south. South: right = west. West: north.
    assert!(marked(Vec3::new(0.5, 0.5, -1.0)) && !marked(Vec3::new(-0.5, 0.5, -1.0)));
    assert!(marked(Vec3::new(1.0, 0.5, 0.5)) && !marked(Vec3::new(1.0, -0.5, 0.5)));
    assert!(marked(Vec3::new(-0.5, 0.5, 1.0)));
    assert!(marked(Vec3::new(-1.0, 0.5, -0.5)));
    // Up continues the north face: its top is south, right east. Down: top north, right east.
    assert!(marked(Vec3::new(0.5, 1.0, 0.5)) && !marked(Vec3::new(0.5, 1.0, -0.5)));
    assert!(marked(Vec3::new(0.5, -1.0, -0.5)) && !marked(Vec3::new(0.5, -1.0, 0.5)));
    // Faces must be square and equal.
    let mut bad = faces.clone();
    bad[3] = EnvMap::new((n, n / 2), vec![Vec3::ZERO; (n * n / 2) as usize]);
    assert!(env::from_faces(&bad).is_err());
}

#[test]
fn skybox_uv_covers_each_face_edge_to_edge() {
    // Face corners meet: the cube's corner direction lands on a face corner.
    let (face, u, v) = env::skybox_uv(Vec3::new(1.0, 1.0, -1.0).normalize());
    assert!([0, 2, 5].contains(&face));
    assert!((u - 0.0).abs() < 1e-4 || (u - 1.0).abs() < 1e-4, "{u}");
    assert!((v - 0.0).abs() < 1e-4 || (v - 1.0).abs() < 1e-4, "{v}");
    let (face, u, v) = env::skybox_uv(Vec3::NEG_Z);
    assert_eq!((face, u, v), (5, 0.5, 0.5));
}

#[test]
fn the_moon_takes_the_light_at_night() {
    let full_moon = SUN_IRRADIANCE * moon::MOON_RATIO;
    // By day the sun is the light and there is no moon, glow or stars.
    let day = SkyModel::new(&scene(30.0, 3.0));
    assert_eq!(day.light_dir, day.sun_dir);
    assert_eq!(day.light_irradiance, day.sun_irradiance);
    assert!(day.moon.is_none() && day.stars == 0.0 && day.night_glow == Vec3::ZERO);
    // Deep night: the moon, opposite the sun, at 1/400 of the sun (full moon).
    let night = SkyModel::new(&scene(-30.0, 3.0));
    assert!((night.light_dir + night.sun_dir).length() < 1e-6);
    assert!(night.light_dir.y > 0.49, "the moon is up");
    assert!((night.light_irradiance - Vec3::splat(full_moon)).length() < 1e-7);
    assert_eq!(night.stars, 1.0);
    let view = night.moon.unwrap();
    assert_eq!(view.phase, 0);
    let omega = 2.0 * std::f32::consts::PI * (1.0 - night.sun_cos_radius);
    assert!((view.seen_radiance.x * omega - full_moon).abs() < 1e-6);
    assert!(
        (night.light_disk_radiance() * omega - night.light_irradiance).length() < 1e-6,
        "the uniform disk carries the light"
    );
    // At sunset the moon has the light but not yet any strength; it fades in by −6°.
    let sunset = SkyModel::new(&scene(0.0, 3.0));
    assert!(sunset.moon.is_some() && sunset.light_irradiance == Vec3::ZERO);
    let civil = SkyModel::new(&scene(-3.0, 3.0));
    assert!((civil.light_irradiance.x - 0.5 * full_moon).abs() < 1e-7);
    assert_eq!(civil.stars, 0.0, "stars wait for −6°");
    let nautical = SkyModel::new(&scene(-9.0, 3.0));
    assert!((nautical.stars - 0.5).abs() < 1e-6);
}

#[test]
fn moon_phase_and_settings_scale_the_moonlight() {
    let full = SkyModel::new(&scene(-30.0, 3.0)).light_irradiance.x;
    let mut s = scene(-30.0, 3.0);
    s.night.phase = 2;
    let quarter = SkyModel::new(&s);
    assert!((quarter.light_irradiance.x - 0.5 * full).abs() < 1e-7);
    assert_eq!(quarter.moon.unwrap().phase, 2);
    s.night.phase = 4;
    assert!(
        SkyModel::new(&s).light_irradiance.x < 1e-9,
        "new moon: dark"
    );
    let seen = SkyModel::new(&s).moon.unwrap().seen_radiance;
    assert!(
        seen.x > 0.0,
        "the texture shows the phase, the seen radiance doesn't"
    );
    s.night = aktis_scene::Night {
        moon: 2.0,
        stars: 3.0,
        phase: 0,
    };
    s.sun.intensity = 0.5;
    let m = SkyModel::new(&s);
    assert!((m.light_irradiance.x - full).abs() < 1e-7, "× 2 × 0.5");
    assert_eq!(m.stars, 3.0);
    assert_eq!(m.night_glow, moon::NIGHT_GLOW * 2.0);
    s.sun.draw_disc = false;
    assert_eq!(SkyModel::new(&s).moon.unwrap().seen_radiance, Vec3::ZERO);
    // Colour and image skies keep their own look: no glow, no stars; the moon still lights.
    s.sky.model = SkyKind::Solid;
    let solid = SkyModel::new(&s);
    assert!(solid.stars == 0.0 && solid.night_glow == Vec3::ZERO);
    assert!(solid.light_irradiance.x > 0.0);
    // Nishita gets the glow too.
    let n = SkyModel::new(&nishita(-30.0, 3.0));
    assert_eq!(n.night_glow, moon::NIGHT_GLOW);
}
