//! Built-in uniforms of one frame, and the per-draw matrices.

use aktis_scene::{Camera, MIN_ORTHO_HEIGHT, Projection, Scene};
use aktis_world::Light;
use glam::{IVec2, IVec3, Mat3, Mat4, Vec3, Vec4};

use super::{Uniforms, Value};

/// Vanilla biome ids, alphabetical (the registry's order); `BIOME_<NAME>` constants in
/// custom uniform expressions and the `biome` uniform use these; the `biome` uniform is the
/// biome at the camera ([`CameraBiome`], M10).
pub const BIOMES: &[&str] = &[
    "badlands",
    "bamboo_jungle",
    "basalt_deltas",
    "beach",
    "birch_forest",
    "cherry_grove",
    "cold_ocean",
    "crimson_forest",
    "dark_forest",
    "deep_cold_ocean",
    "deep_dark",
    "deep_frozen_ocean",
    "deep_lukewarm_ocean",
    "deep_ocean",
    "desert",
    "dripstone_caves",
    "end_barrens",
    "end_highlands",
    "end_midlands",
    "eroded_badlands",
    "flower_forest",
    "forest",
    "frozen_ocean",
    "frozen_peaks",
    "frozen_river",
    "grove",
    "ice_spikes",
    "jagged_peaks",
    "jungle",
    "lukewarm_ocean",
    "lush_caves",
    "mangrove_swamp",
    "meadow",
    "mushroom_fields",
    "nether_wastes",
    "ocean",
    "old_growth_birch_forest",
    "old_growth_pine_taiga",
    "old_growth_spruce_taiga",
    "pale_garden",
    "plains",
    "river",
    "savanna",
    "savanna_plateau",
    "small_end_islands",
    "snowy_beach",
    "snowy_plains",
    "snowy_slopes",
    "snowy_taiga",
    "soul_sand_valley",
    "sparse_jungle",
    "stony_peaks",
    "stony_shore",
    "sunflower_plains",
    "swamp",
    "taiga",
    "the_end",
    "the_void",
    "warm_ocean",
    "warped_forest",
    "windswept_forest",
    "windswept_gravelly_hills",
    "windswept_hills",
    "windswept_savanna",
    "wooded_badlands",
];

/// Near plane (as the game's).
pub const NEAR: f32 = 0.05;

/// What a frame's uniforms are computed from.
#[derive(Debug, Clone)]
pub struct FrameInputs<'a> {
    /// Camera, sun, sky, fog.
    pub scene: &'a Scene,
    /// Image size in pixels.
    pub resolution: (u32, u32),
    /// Frames rendered so far (`frameCounter`; counts up during warm-up).
    pub frame_counter: u32,
    /// Seconds of animation (`frameTimeCounter`, wrapped at an hour as in the game); 0 for
    /// a still image.
    pub frame_time_counter: f32,
    /// Seconds per frame (`frameTime`, `frameTimeSmooth`): 1/60 for a still, 1/fps in an
    /// animation.
    pub frame_time: f32,
    /// The camera of the previous frame when this one directly follows it in an animation
    /// (`gbufferPrevious*`, `previousCameraPosition*`); `None` = previous is this frame (a
    /// still, or a jump), so TAA converges and motion blur sees no motion.
    pub previous_camera: Option<Camera>,
    /// View distance in blocks (`far`); the projection's far plane is 4 × this, as in the
    /// game.
    pub render_distance: f32,
    /// Saved light at the camera's block (`eyeBrightness`).
    pub eye_light: Light,
    /// Whether the camera is inside water (`isEyeInWater` = 1).
    pub eye_in_water: bool,
    /// Atlas size in pixels (`atlasSize`).
    pub atlas_size: (u32, u32),
    /// The pack's `shadowDistance` (half the shadow box), blocks.
    pub shadow_distance: f32,
    /// The pack's `shadowIntervalSize`: the shadow camera's centre moves in steps of this
    /// many blocks (Iris default 2; 0 = follows the camera exactly).
    pub shadow_interval: f32,
    /// Far terrain's radius in blocks (`dhRenderDistance`, M8 task 8); 0 without far terrain.
    pub far_distance: f32,
    /// The `far` uniform instead of `render_distance`, the projection unchanged (M8 task 8):
    /// with far terrain, the distance from the camera to the detail area's nearest edge, so
    /// packs that hide far terrain within `far` (it overlaps the game's loaded chunks) never
    /// hide far terrain that is really there. `None` keeps `render_distance`.
    pub far_uniform: Option<f32>,
    /// The biome at the camera (M10): `biome`, `temperature`, `rainfall`,
    /// `biome_precipitation`. `None` = plains.
    pub biome: Option<CameraBiome>,
}

/// The biome at the camera, for the biome uniforms (M10).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraBiome {
    /// Index into [`BIOMES`], −1 for a biome not in vanilla's list.
    pub id: i32,
    /// `temperature`.
    pub temperature: f32,
    /// `downfall` (`rainfall`).
    pub rainfall: f32,
    /// `biome_precipitation`: 0 none, 1 rain, 2 snow (temperature below 0.15).
    pub precipitation: i32,
}

impl CameraBiome {
    /// From a biome name (`minecraft:plains`) and its climate.
    pub fn new(name: &str, temperature: f32, rainfall: f32, has_precipitation: bool) -> Self {
        let id = name
            .strip_prefix("minecraft:")
            .and_then(|n| BIOMES.iter().position(|b| *b == n))
            .map_or(-1, |i| i as i32);
        let precipitation = match (has_precipitation, temperature < 0.15) {
            (false, _) => 0,
            (true, false) => 1,
            (true, true) => 2,
        };
        Self {
            id,
            temperature,
            rainfall,
            precipitation,
        }
    }

    /// Plains.
    pub fn plains() -> Self {
        Self::new("minecraft:plains", 0.8, 0.4, true)
    }
}

/// `dhNearPlane`: the near plane of Distant Horizons' projection, in blocks. Far terrain never
/// comes closer than the detail area's edge, so a chunk keeps the depth precise far away.
pub const DH_NEAR: f32 = 16.0;

/// `dhFarPlane` for far terrain out to `far_distance` blocks: past the far square's corners
/// (√2 × the radius) with room for the tallest terrain.
pub fn dh_far_plane(far_distance: f32) -> f32 {
    far_distance * 1.5 + 512.0
}

/// What a draw call renders, for the `gl_*` / Iris core matrices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawKind {
    /// Terrain whose vertices are relative to `mesh_origin` (pack vertices).
    Terrain {
        /// The mesh origin (world block position).
        mesh_origin: IVec3,
    },
    /// Geometry around the camera (sky dome, sun, moon): camera-relative positions.
    Sky,
    /// A full-screen pass: a quad from (0, 0) to (1, 1) (`ftransform()` maps it to the
    /// screen), texture coordinates 0..1.
    FullScreen,
    /// Far terrain (Distant Horizons programs): like [`DrawKind::Terrain`], projected with
    /// `dhProjection`.
    Distant {
        /// The mesh origin (world block position).
        mesh_origin: IVec3,
    },
    /// Terrain drawn into the shadow map: like [`DrawKind::Terrain`], seen through
    /// `shadowModelView` / `shadowProjection`.
    Shadow {
        /// The mesh origin (world block position).
        mesh_origin: IVec3,
    },
}

/// The shadow camera's centre relative to the camera: the middle of the
/// `interval`-sized grid cell holding the camera (computed in f64; zero for interval 0).
pub fn shadow_centre(camera: Vec3, interval: f32) -> Vec3 {
    if interval <= 0.0 {
        return Vec3::ZERO;
    }
    let c = camera.as_dvec3();
    let i = f64::from(interval);
    let cell = (c / i).floor() * i + glam::DVec3::splat(i / 2.0);
    (cell - c).as_vec3()
}

/// `sunAngle` from the sun's altitude and side of the sky, on the game's daily arc:
/// 0 sunrise (east, horizon), 0.25 noon, 0.5 sunset (west), 0.75 midnight.
pub fn sun_angle(direction: Vec3, altitude_deg: f32) -> f32 {
    let east = direction.x >= 0.0;
    let a = altitude_deg.clamp(-90.0, 90.0) / 360.0;
    let angle = match (altitude_deg >= 0.0, east) {
        (true, true) => a,
        (true, false) => 0.5 - a,
        (false, false) => 0.5 - a,
        (false, true) => 1.0 + a,
    };
    angle.rem_euclid(1.0)
}

/// `frameTimeCounter` wraps after this many seconds, as in the game.
pub const FRAME_TIME_WRAP: f32 = 3600.0;

/// Model-view (rotation only, roll included, as in the preview and the path tracer) and GL
/// projection of `cam` (far plane 4 × `far`, as in the game).
fn camera_matrices(cam: &Camera, aspect: f32, far: f32) -> (Mat4, Mat4) {
    let (forward, _, up) = cam.basis();
    let view = glam::camera::rh::view::look_to_mat4(Vec3::ZERO, forward, up);
    (view, gl_projection(cam, aspect, NEAR, far * 4.0))
}

/// GL projection of `cam` from `near` to `far` blocks, lens shift included. Orthographic
/// (M11) runs from the camera's plane instead of `near`, as in the preview and the path
/// tracer; the wide projections draw as perspective (`camera::raster_fov_y`).
fn gl_projection(cam: &Camera, aspect: f32, near: f32, far: f32) -> Mat4 {
    let base = match cam.projection {
        Projection::Orthographic => {
            let half = cam.ortho_height.max(MIN_ORTHO_HEIGHT) * 0.5;
            glam::camera::rh::proj::opengl::orthographic(
                -half * aspect,
                half * aspect,
                -half,
                half,
                0.0,
                far,
            )
        }
        // Wide projections (path tracer only) draw as the preview's perspective stand-in.
        _ => glam::camera::rh::proj::opengl::perspective(
            aktis_render::camera::raster_fov_y(cam).to_radians(),
            aspect,
            near,
            far,
        ),
    };
    lens_shift(cam, aspect) * base
}

/// The camera's lens shift as a clip-space shear (M11; identity without a shift), shared
/// with the preview and the path tracer.
fn lens_shift(cam: &Camera, aspect: f32) -> Mat4 {
    aktis_render::camera::shift_matrix(glam::Vec2::new(cam.shift_x, cam.shift_y), aspect)
}

/// The built-in uniforms of a frame.
pub fn frame(input: &FrameInputs<'_>) -> Uniforms {
    let mut u = Uniforms::default();
    let cam = &input.scene.camera;
    let (w, h) = (input.resolution.0.max(1), input.resolution.1.max(1));
    let aspect = w as f32 / h as f32;
    let forward = cam.forward();
    let far = input.render_distance.max(16.0);
    let (view, proj) = camera_matrices(cam, aspect, far);
    let prev_cam = input.previous_camera.as_ref().unwrap_or(cam);
    let (prev_view, prev_proj) = camera_matrices(prev_cam, aspect, far);
    let mat = |m: Mat4| Value::Mat4(m);
    u.set("gbufferModelView", mat(view));
    u.set("gbufferModelViewInverse", mat(view.inverse()));
    u.set("gbufferProjection", mat(proj));
    u.set("gbufferProjectionInverse", mat(proj.inverse()));
    // The previous frame's camera in an animation; this frame's for a still (TAA converges,
    // no motion blur).
    u.set("gbufferPreviousModelView", mat(prev_view));
    u.set("gbufferPreviousProjection", mat(prev_proj));
    let pos = cam.position;
    let prev = prev_cam.position;
    u.set("cameraPosition", Value::Vec3(pos));
    u.set("previousCameraPosition", Value::Vec3(prev));
    u.set("cameraPositionInt", Value::IVec3(pos.floor().as_ivec3()));
    u.set("cameraPositionFract", Value::Vec3(pos - pos.floor()));
    // The clip box (M18 task 3), camera-relative like the patcher's clip position (in f64
    // so far-out worlds stay exact); zero when off.
    let (clip_min, clip_max) = match input.scene.clip.space() {
        Some((lo, hi)) => {
            let rel = |v: Vec3| (v.as_dvec3() - pos.as_dvec3()).as_vec3();
            (rel(lo).extend(1.0), rel(hi).extend(0.0))
        }
        None => (glam::Vec4::ZERO, glam::Vec4::ZERO),
    };
    u.set(crate::compile::CLIP_MIN, Value::Vec4(clip_min));
    u.set(crate::compile::CLIP_MAX, Value::Vec4(clip_max));
    u.set(
        "previousCameraPositionInt",
        Value::IVec3(prev.floor().as_ivec3()),
    );
    u.set(
        "previousCameraPositionFract",
        Value::Vec3(prev - prev.floor()),
    );
    u.set("eyeAltitude", Value::Float(pos.y));
    u.set("relativeEyePosition", Value::Vec3(Vec3::ZERO));
    u.set("eyePosition", Value::Vec3(pos));
    u.set("playerLookVector", Value::Vec3(forward));
    u.set("playerBodyVector", Value::Vec3(forward));
    u.set("near", Value::Float(NEAR));
    u.set(
        "far",
        Value::Float(input.far_uniform.map_or(far, |f| f.clamp(16.0, far))),
    );
    // Distant Horizons (M8 task 8): the far terrain's own projection, same field of view.
    let far_distance = input.far_distance.max(0.0);
    let dh_far = dh_far_plane(far_distance);
    let dh_proj = |c: &Camera| gl_projection(c, aspect, DH_NEAR, dh_far);
    u.set("dhNearPlane", Value::Float(DH_NEAR));
    u.set("dhFarPlane", Value::Float(dh_far));
    u.set("dhRenderDistance", Value::Int(far_distance.round() as i32));
    u.set("dhProjection", mat(dh_proj(cam)));
    u.set("dhProjectionInverse", mat(dh_proj(cam).inverse()));
    u.set("dhPreviousProjection", mat(dh_proj(prev_cam)));
    u.set("viewWidth", Value::Float(w as f32));
    u.set("viewHeight", Value::Float(h as f32));
    u.set("aspectRatio", Value::Float(aspect));

    // Sun, moon, time.
    let sun = &input.scene.sun;
    let sun_dir = sun.direction();
    let angle = sun_angle(sun_dir, sun.position().1);
    let day = angle < 0.5;
    let to_view = |d: Vec3| (view * Vec4::from((d * 100.0, 0.0))).truncate();
    u.set("sunAngle", Value::Float(angle));
    u.set(
        "shadowAngle",
        Value::Float(if day { angle } else { angle - 0.5 }),
    );
    u.set("sunPosition", Value::Vec3(to_view(sun_dir)));
    u.set("moonPosition", Value::Vec3(to_view(-sun_dir)));
    u.set("upPosition", Value::Vec3(to_view(Vec3::Y)));
    let light_dir = if day { sun_dir } else { -sun_dir };
    u.set("shadowLightPosition", Value::Vec3(to_view(light_dir)));
    u.set(
        "worldTime",
        Value::Int(((angle * 24000.0).round() as i32).rem_euclid(24000)),
    );
    u.set("worldDay", Value::Int(0));
    u.set("moonPhase", Value::Int(i32::from(input.scene.moon_phase())));

    // Shadow camera (as Iris, re-implemented): 100 blocks towards the light from a centre
    // near the player, looking back along the light, an ortho box of ±shadowDistance. The
    // centre is snapped to a grid of `shadowIntervalSize` blocks so the shadow map's texels
    // stay put while the camera moves within a cell. Positions are camera-relative.
    let up = if light_dir.cross(Vec3::Z).length_squared() > 1e-6 {
        Vec3::Z
    } else {
        Vec3::X
    };
    let centre = shadow_centre(pos, input.shadow_interval);
    let shadow_view =
        glam::camera::rh::view::look_to_mat4(centre + light_dir * 100.0, -light_dir, up);
    let d = input.shadow_distance.max(1.0);
    let shadow_proj = glam::camera::rh::proj::opengl::orthographic(-d, d, -d, d, 0.05, 256.0);
    u.set("shadowModelView", mat(shadow_view));
    u.set("shadowModelViewInverse", mat(shadow_view.inverse()));
    u.set("shadowProjection", mat(shadow_proj));
    u.set("shadowProjectionInverse", mat(shadow_proj.inverse()));

    // Chunks never fade in (Iris's `mc_chunkFade`, M24 task 2): every chunk is drawn in
    // full.
    u.set("mc_chunkFade", Value::Float(1.0));

    // Frame and time.
    u.set(
        "frameCounter",
        Value::Int((input.frame_counter % 720_720) as i32),
    );
    u.set("frameTime", Value::Float(input.frame_time));
    u.set(
        "frameTimeCounter",
        Value::Float(input.frame_time_counter.rem_euclid(FRAME_TIME_WRAP)),
    );
    u.set("frameTimeSmooth", Value::Float(input.frame_time));

    // Player and world state for a still image.
    let light = input.eye_light;
    let eye = IVec2::new(i32::from(light.block) * 16, i32::from(light.sky) * 16);
    u.set("eyeBrightness", Value::IVec2(eye));
    u.set("eyeBrightnessSmooth", Value::IVec2(eye));
    u.set("isEyeInWater", Value::Int(i32::from(input.eye_in_water)));
    // Weather (M19 task 5c): `wetness` follows the rain at once (a still image has no
    // build-up); no thunder.
    let rain = input.scene.weather.rain();
    u.set("rainStrength", Value::Float(rain));
    u.set("wetness", Value::Float(rain));
    for zero in [
        "thunderStrength",
        "nightVision",
        "blindness",
        "darknessFactor",
        "darknessLightFactor",
        "playerMood",
        "endFlashIntensity",
    ] {
        u.set(zero, Value::Float(0.0));
    }
    u.set("lightningBoltPosition", Value::Vec4(Vec4::ZERO));
    u.set("endFlashPosition", Value::Vec3(Vec3::ZERO));
    u.set("screenBrightness", Value::Float(0.5));
    u.set("heldItemId", Value::Int(-1));
    u.set("heldItemId2", Value::Int(-1));
    u.set("heldBlockLightValue", Value::Int(0));
    u.set("heldBlockLightValue2", Value::Int(0));
    u.set("isRightHanded", Value::Int(1));
    u.set("hideGUI", Value::Int(1));
    u.set("entityId", Value::Int(-1));
    u.set("blockEntityId", Value::Int(-1));
    u.set("currentRenderedItemId", Value::Int(-1));
    u.set("entityColor", Value::Vec4(Vec4::ZERO));
    u.set("renderStage", Value::Int(0));
    u.set("bedrockLevel", Value::Int(-64));
    u.set("heightLimit", Value::Int(384));
    u.set("logicalHeightLimit", Value::Int(384));
    u.set("cloudHeight", Value::Float(192.0));
    u.set("alphaTestRef", Value::Float(0.1));
    u.set(
        "atlasSize",
        Value::IVec2(IVec2::new(
            input.atlas_size.0 as i32,
            input.atlas_size.1 as i32,
        )),
    );
    u.set(
        "terrainTextureSize",
        Value::IVec2(IVec2::new(
            input.atlas_size.0 as i32,
            input.atlas_size.1 as i32,
        )),
    );
    u.set("terrainIconSize", Value::Int(16));
    let biome = input.biome.unwrap_or_else(CameraBiome::plains);
    u.set("biome", Value::Int(biome.id));
    u.set("biome_category", Value::Int(0));
    u.set("biome_precipitation", Value::Int(biome.precipitation));
    u.set("temperature", Value::Float(biome.temperature));
    u.set("rainfall", Value::Float(biome.rainfall));
    // Sky and fog colours: the game's plains daytime sky, scaled by daylight.
    let daylight = (angle * std::f32::consts::TAU).sin().clamp(0.0, 1.0);
    let sky = rain_sky(Vec3::new(0.47, 0.65, 1.0) * (0.1 + 0.9 * daylight), rain);
    u.set("skyColor", Value::Vec3(sky));
    let fog = rain_fog(fog_color(angle, input.render_distance, sky), rain);
    u.set("fogColor", Value::Vec3(fog));
    u.set("fogStart", Value::Float(far * 0.9));
    u.set("fogEnd", Value::Float(far));
    u.set("fogDensity", Value::Float(input.scene.fog.density));
    // Legacy fog state (gl_Fog.*), from the same values.
    u.set("gl_Fog.color", Value::Vec4(fog.extend(1.0)));
    u.set("gl_Fog.density", Value::Float(input.scene.fog.density));
    u.set("gl_Fog.start", Value::Float(far * 0.9));
    u.set("gl_Fog.end", Value::Float(far));
    u.set("gl_Fog.scale", Value::Float(1.0 / (far * 0.1)));
    u.set("heavyFog", Value::Bool(false));
    // Iris's player state: nothing of it applies to a still image.
    for flag in [
        "is_sneaking",
        "is_sprinting",
        "is_hurt",
        "is_invisible",
        "is_burning",
        "is_on_ground",
        "isElytraFlying",
        "isSpectator",
    ] {
        u.set(flag, Value::Int(0));
    }
    u.set("velocity", Value::Float(0.0));
    u.set("fogMode", Value::Int(9729)); // GL_LINEAR
    u.set("fogShape", Value::Int(1)); // cylinder
    u.set("centerDepthSmooth", Value::Float(1.0));
    u
}

/// Adds the per-draw matrices of `kind` (legacy `gl_*` and Iris core names).
pub(crate) fn draw_matrices(u: &mut Uniforms, kind: DrawKind) {
    let get = |name: &str| match u.get(name) {
        Some(Value::Mat4(m)) => *m,
        _ => Mat4::IDENTITY,
    };
    let view = get("gbufferModelView");
    let proj = get("gbufferProjection");
    let camera = match u.get("cameraPosition") {
        Some(Value::Vec3(v)) => *v,
        _ => Vec3::ZERO,
    };
    let (model_view, projection, chunk_offset) = match kind {
        DrawKind::Terrain { mesh_origin } => {
            // Vertices are relative to the mesh origin; `gl_Vertex` adds `chunkOffset`
            // (patcher) to make them camera-relative, as in Iris, so the model-view is the
            // camera rotation alone. The difference is taken in f64 to stay exact.
            let offset = (mesh_origin.as_dvec3() - camera.as_dvec3()).as_vec3();
            (view, proj, offset)
        }
        DrawKind::Distant { mesh_origin } => {
            let offset = (mesh_origin.as_dvec3() - camera.as_dvec3()).as_vec3();
            (view, get("dhProjection"), offset)
        }
        DrawKind::Shadow { mesh_origin } => {
            let offset = (mesh_origin.as_dvec3() - camera.as_dvec3()).as_vec3();
            (get("shadowModelView"), get("shadowProjection"), offset)
        }
        DrawKind::Sky => (view, proj, Vec3::ZERO),
        DrawKind::FullScreen => (
            Mat4::IDENTITY,
            glam::camera::rh::proj::opengl::orthographic(0.0, 1.0, 0.0, 1.0, -1.0, 1.0),
            Vec3::ZERO,
        ),
    };
    let normal = Mat3::from_mat4(model_view).inverse().transpose();
    // Texture matrix 1 maps lightmap coordinates (0..240) to texel centres: (v + 8) / 256.
    let lightmap =
        Mat4::from_scale(Vec3::splat(1.0 / 256.0)) * Mat4::from_translation(Vec3::splat(8.0));
    let mut textures = vec![Mat4::IDENTITY; 8];
    textures[1] = lightmap;
    textures[2] = lightmap;
    u.set("gl_ModelViewMatrix", Value::Mat4(model_view));
    u.set(
        "gl_ModelViewMatrixInverse",
        Value::Mat4(model_view.inverse()),
    );
    u.set("gl_ProjectionMatrix", Value::Mat4(projection));
    u.set(
        "gl_ProjectionMatrixInverse",
        Value::Mat4(projection.inverse()),
    );
    u.set(
        "gl_ModelViewProjectionMatrix",
        Value::Mat4(projection * model_view),
    );
    u.set("gl_NormalMatrix", Value::Mat3(normal));
    u.set("gl_TextureMatrix", Value::Mat4Array(textures));
    // Iris core-profile names.
    u.set("modelViewMatrix", Value::Mat4(model_view));
    u.set("modelViewMatrixInverse", Value::Mat4(model_view.inverse()));
    u.set("projectionMatrix", Value::Mat4(projection));
    u.set("projectionMatrixInverse", Value::Mat4(projection.inverse()));
    u.set("normalMatrix", Value::Mat3(normal));
    u.set("textureMatrix", Value::Mat4(Mat4::IDENTITY));
    u.set("chunkOffset", Value::Vec3(chunk_offset));
}

/// The game's fog colour (what Iris passes as `fogColor` and clears colortex0 to): the
/// plains fog colour (`#C0D8FF`) at the game's day-time brightness, moved towards the sky
/// colour more at short render distances, as the game's fog renderer does (re-implemented;
/// the sunset tint towards the sun is left out). `sun_angle`: `sunAngle`; `render_distance`:
/// blocks; `sky`: `skyColor`.
pub fn fog_color(sun_angle: f32, render_distance: f32, sky: Vec3) -> Vec3 {
    let b = ((sun_angle * std::f32::consts::TAU).sin() * 2.0 + 0.5).clamp(0.0, 1.0);
    let biome = Vec3::new(192.0, 216.0, 255.0) / 255.0;
    let fog = biome * Vec3::new(b * 0.94 + 0.06, b * 0.94 + 0.06, b * 0.91 + 0.09);
    let chunks = (render_distance / 16.0).clamp(2.0, 32.0);
    let towards_sky = 1.0 - (0.25 + 0.75 * chunks / 32.0).powf(0.25);
    fog + (sky - fog) * towards_sky
}

/// The game's rainy sky (re-implemented): the sky colour moved 75 % of the way, at full
/// rain, towards its own grey (luma × 0.6). `rain`: `rainStrength`.
pub fn rain_sky(sky: Vec3, rain: f32) -> Vec3 {
    let grey = Vec3::splat(sky.dot(Vec3::new(0.3, 0.59, 0.11)) * 0.6);
    sky.lerp(grey, rain * 0.75)
}

/// The game's rainy fog (re-implemented): red and green darkened by half, blue by 40 %, at
/// full rain. `rain`: `rainStrength`.
pub fn rain_fog(fog: Vec3, rain: f32) -> Vec3 {
    fog * Vec3::new(1.0 - rain * 0.5, 1.0 - rain * 0.5, 1.0 - rain * 0.4)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec4Swizzles;

    #[test]
    fn rain_darkens_the_sky_and_fog() {
        let sky = Vec3::new(0.47, 0.65, 1.0);
        assert_eq!(rain_sky(sky, 0.0), sky);
        let grey = 0.6 * (0.47 * 0.3 + 0.65 * 0.59 + 0.11);
        let wet = rain_sky(sky, 1.0);
        assert!(close(wet, sky * 0.25 + Vec3::splat(grey) * 0.75), "{wet}");
        assert!(wet.max_element() < sky.max_element(), "darker");
        let fog = Vec3::ONE;
        assert_eq!(rain_fog(fog, 0.0), fog);
        assert!(close(rain_fog(fog, 1.0), Vec3::new(0.5, 0.5, 0.6)));
    }

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-4
    }

    #[test]
    fn sun_angle_follows_the_daily_arc() {
        let east = Vec3::X;
        let west = -Vec3::X;
        assert!(
            (sun_angle(east, 30.0) - 30.0 / 360.0).abs() < 1e-6,
            "morning"
        );
        assert!(
            (sun_angle(west, 30.0) - (0.5 - 30.0 / 360.0)).abs() < 1e-6,
            "afternoon"
        );
        assert!((sun_angle(east, 90.0) - 0.25).abs() < 1e-6);
        assert!((sun_angle(west, 90.0) - 0.25).abs() < 1e-6);
        assert!(
            (sun_angle(west, -10.0) - (0.5 + 10.0 / 360.0)).abs() < 1e-6,
            "evening"
        );
        assert!(
            (sun_angle(east, -10.0) - (1.0 - 10.0 / 360.0)).abs() < 1e-6,
            "before dawn"
        );
        assert!((sun_angle(west, -90.0) - 0.75).abs() < 1e-6, "midnight");
    }

    #[test]
    fn fog_colour_follows_the_game() {
        let sky = Vec3::new(0.47, 0.65, 1.0);
        // Noon, 32 chunks: the plains fog colour itself.
        let far = fog_color(0.25, 512.0, sky);
        assert!(
            (far - Vec3::new(0.753, 0.847, 1.0)).abs().max_element() < 0.005,
            "{far}"
        );
        // 4 chunks: about a quarter of the way to the sky colour.
        let near = fog_color(0.25, 64.0, sky);
        let t = (near.x - far.x) / (sky.x - far.x);
        assert!((t - 0.234).abs() < 0.01, "{near} ({t})");
        // Midnight: dark, bluish.
        let night = fog_color(0.75, 512.0, sky * 0.1);
        assert!(night.max_element() < 0.1 && night.z > night.x, "{night}");
    }

    #[test]
    fn shadow_centre_steps_with_the_interval() {
        // Camera at x 10.3 in 2-block cells: cell 10..12, centre 11 → +0.7.
        let c = shadow_centre(Vec3::new(10.3, -3.5, 0.0), 2.0);
        assert!(close(c, Vec3::new(0.7, 0.5, 1.0)), "{c}");
        // Moving within the cell keeps the world-space centre.
        let a = Vec3::new(10.3, 64.2, -5.9);
        let b = Vec3::new(11.9, 65.9, -4.1);
        assert!(close(a + shadow_centre(a, 2.0), b + shadow_centre(b, 2.0)));
        assert_eq!(shadow_centre(a, 0.0), Vec3::ZERO);
    }

    #[test]
    fn shadow_draws_look_along_the_light() {
        let mut scene = Scene::default();
        scene.camera.position = Vec3::new(100.3, 70.0, -20.6);
        scene.sun.altitude = 50.0;
        scene.sun.azimuth = 30.0;
        let mut input = inputs(&scene);
        input.shadow_distance = 64.0;
        input.shadow_interval = 2.0;
        let u = frame(&input);
        let origin = IVec3::new(96, 64, -32);
        let t = u.with_draw(DrawKind::Shadow {
            mesh_origin: origin,
        });
        let mvp = match t.get("gl_ModelViewProjectionMatrix") {
            Some(Value::Mat4(m)) => *m,
            _ => panic!(),
        };
        let offset = match t.get("chunkOffset") {
            Some(Value::Vec3(v)) => *v,
            _ => panic!(),
        };
        // A world point at the snapped centre lands in the middle of the shadow map.
        let world_centre = scene.camera.position + shadow_centre(scene.camera.position, 2.0);
        let vertex = world_centre - origin.as_vec3(); // mesh-relative
        let clip = mvp * Vec4::from((vertex + offset, 1.0));
        assert!(clip.xy().length() < 1e-3, "{clip}");
        // Points further towards the light are nearer (smaller GL depth); 64 blocks to the
        // side is the edge of the map.
        let light = scene.sun.direction();
        let towards = mvp * Vec4::from((vertex + offset + light * 10.0, 1.0));
        assert!(towards.z < clip.z);
        let side = light.cross(Vec3::Y).normalize();
        let edge = mvp * Vec4::from((vertex + offset + side * 64.0, 1.0));
        assert!((edge.xy().length() - 1.0).abs() < 1e-3, "{edge}");
        // The same matrices as the uniforms packs read.
        assert_eq!(t.get("gl_ModelViewMatrix"), u.get("shadowModelView"));
        assert_eq!(t.get("gl_ProjectionMatrix"), u.get("shadowProjection"));
    }

    fn inputs(scene: &Scene) -> FrameInputs<'_> {
        FrameInputs {
            scene,
            resolution: (1280, 720),
            frame_counter: 3,
            frame_time_counter: 0.0,
            frame_time: 1.0 / 60.0,
            previous_camera: None,
            render_distance: 128.0,
            eye_light: Light { block: 2, sky: 15 },
            eye_in_water: false,
            atlas_size: (896, 832),
            shadow_distance: 160.0,
            shadow_interval: 2.0,
            far_distance: 0.0,
            far_uniform: None,
            biome: None,
        }
    }

    fn m4(u: &Uniforms, name: &str) -> Mat4 {
        match u.get(name) {
            Some(Value::Mat4(m)) => *m,
            other => panic!("{name}: {other:?}"),
        }
    }

    #[test]
    fn biome_uniforms_follow_the_camera_biome() {
        let scene = Scene::default();
        let int = |u: &Uniforms, n: &str| match u.get(n) {
            Some(Value::Int(i)) => *i,
            other => panic!("{n}: {other:?}"),
        };
        let float = |u: &Uniforms, n: &str| match u.get(n) {
            Some(Value::Float(f)) => *f,
            other => panic!("{n}: {other:?}"),
        };
        let plains = frame(&inputs(&scene));
        let plains_id = BIOMES.iter().position(|b| *b == "plains").unwrap() as i32;
        assert_eq!(int(&plains, "biome"), plains_id);
        assert_eq!(float(&plains, "temperature"), 0.8);
        let mut i = inputs(&scene);
        i.biome = Some(CameraBiome::new("minecraft:snowy_plains", 0.0, 0.5, true));
        let snowy = frame(&i);
        let snowy_id = BIOMES.iter().position(|b| *b == "snowy_plains").unwrap() as i32;
        assert_eq!(int(&snowy, "biome"), snowy_id);
        assert_eq!(int(&snowy, "biome_precipitation"), 2);
        assert_eq!(float(&snowy, "rainfall"), 0.5);
        assert_eq!(
            CameraBiome::new("minecraft:desert", 2.0, 0.0, false).precipitation,
            0
        );
        assert_eq!(CameraBiome::new("mod:glade", 0.7, 0.8, true).id, -1);
    }

    #[test]
    fn camera_roll_rotates_the_model_view() {
        let mut scene = Scene::default();
        scene.camera.yaw = 0.0; // looking +z
        scene.camera.pitch = 0.0;
        scene.camera.roll = 90.0;
        let u = frame(&inputs(&scene));
        let view = m4(&u, "gbufferModelView");
        // Rolled 90° clockwise: the camera's top points to world −x (its right at roll 0),
        // so world up lands on view −x and world −x on view up. Forward is unchanged.
        assert!(close(
            (view * Vec4::new(0.0, 1.0, 0.0, 0.0)).xyz(),
            -Vec3::X
        ));
        assert!(close(
            (view * Vec4::new(-1.0, 0.0, 0.0, 0.0)).xyz(),
            Vec3::Y
        ));
        assert!(close(
            (view * Vec4::new(0.0, 0.0, 1.0, 0.0)).xyz(),
            -Vec3::Z
        ));
        assert!(
            m4(&u, "gbufferModelViewInverse").abs_diff_eq(view.inverse(), 1e-5),
            "inverse follows"
        );
        // upPosition is world up in view space (100 blocks long), so it follows the roll.
        match u.get("upPosition") {
            Some(Value::Vec3(v)) => assert!(close(*v / 100.0, -Vec3::X), "{v}"),
            other => panic!("upPosition: {other:?}"),
        }
    }

    #[test]
    fn previous_camera_and_frame_time() {
        let mut scene = Scene::default();
        scene.camera.position = Vec3::new(10.5, 70.0, 20.0);
        let mut input = inputs(&scene);
        input.frame_time = 1.0 / 24.0;
        input.frame_time_counter = 3700.0;
        let u = frame(&input);
        assert_eq!(u.float("frameTime"), Some(1.0 / 24.0));
        assert_eq!(u.float("frameTimeSmooth"), Some(1.0 / 24.0));
        assert_eq!(u.float("frameTimeCounter"), Some(100.0), "wraps at an hour");
        // No previous camera: previous = current.
        assert_eq!(
            m4(&u, "gbufferPreviousModelView"),
            m4(&u, "gbufferModelView")
        );
        assert_eq!(
            u.get("previousCameraPosition"),
            Some(&Value::Vec3(scene.camera.position))
        );
        // With one: its rotation, projection and position.
        let mut prev = scene.camera.clone();
        prev.position = Vec3::new(-3.25, 64.0, 1.0);
        prev.yaw += 90.0;
        prev.fov_y = 50.0;
        input.previous_camera = Some(prev.clone());
        let u = frame(&input);
        let pv = m4(&u, "gbufferPreviousModelView");
        assert!(!pv.abs_diff_eq(m4(&u, "gbufferModelView"), 1e-3));
        let (f, _, _) = prev.basis();
        assert!(close((pv * f.extend(0.0)).xyz(), -Vec3::Z), "looks down -z");
        assert_ne!(
            m4(&u, "gbufferPreviousProjection"),
            m4(&u, "gbufferProjection")
        );
        assert_eq!(
            u.get("previousCameraPosition"),
            Some(&Value::Vec3(prev.position))
        );
        assert_eq!(
            u.get("previousCameraPositionInt"),
            Some(&Value::IVec3(IVec3::new(-4, 64, 1)))
        );
        assert_eq!(
            u.get("previousCameraPositionFract"),
            Some(&Value::Vec3(Vec3::new(0.75, 0.0, 0.0)))
        );
        assert_eq!(
            u.get("cameraPosition"),
            Some(&Value::Vec3(scene.camera.position))
        );
    }

    #[test]
    fn lens_shift_matches_the_shared_camera() {
        let mut scene = Scene::default();
        scene.camera.position = Vec3::new(10.5, 70.0, 20.0);
        scene.camera.yaw = 40.0;
        scene.camera.shift_x = 0.2;
        scene.camera.shift_y = 0.4;
        let input = inputs(&scene);
        let u = frame(&input);
        let rig = aktis_render::camera::CameraRig::new(&scene.camera, IVec3::ZERO, (1280, 720));
        let pvm = m4(&u, "gbufferProjection") * m4(&u, "gbufferModelView");
        for p in [Vec3::new(30.0, 75.0, 40.0), Vec3::new(5.0, 60.0, 50.0)] {
            let clip = pvm * (p - scene.camera.position).extend(1.0);
            let ndc = clip.xy() / clip.w;
            let px = glam::Vec2::new((ndc.x + 1.0) * 640.0, (1.0 - ndc.y) * 360.0);
            let want = rig.project(p).expect("in front");
            assert!(px.abs_diff_eq(want, 0.05), "{px} vs {want}");
        }
        // The far terrain's projection shifts the same way.
        let dh = m4(&u, "dhProjection") * m4(&u, "gbufferModelView");
        let clip = dh * (Vec3::new(30.0, 75.0, 40.0) - scene.camera.position).extend(1.0);
        let gb = pvm * (Vec3::new(30.0, 75.0, 40.0) - scene.camera.position).extend(1.0);
        assert!((clip.xy() / clip.w).abs_diff_eq(gb.xy() / gb.w, 1e-4));
    }

    #[test]
    fn orthographic_matches_the_shared_camera() {
        let mut scene = Scene::default();
        scene.camera.position = Vec3::new(10.5, 70.0, 20.0);
        scene.camera.projection = Projection::Orthographic;
        scene.camera.ortho_height = 24.0;
        scene.camera.yaw = 45.0;
        scene.camera.pitch = 35.26;
        scene.camera.shift_y = 0.1;
        let u = frame(&inputs(&scene));
        let rig = aktis_render::camera::CameraRig::new(&scene.camera, IVec3::ZERO, (1280, 720));
        let pvm = m4(&u, "gbufferProjection") * m4(&u, "gbufferModelView");
        let ahead = scene.camera.position + rig.forward * 50.0;
        for p in [
            ahead + Vec3::new(3.0, 4.0, -2.0),
            ahead + Vec3::new(-6.0, -5.0, 1.0),
        ] {
            let clip = pvm * (p - scene.camera.position).extend(1.0);
            assert!((clip.w - 1.0).abs() < 1e-6, "parallel");
            let px = glam::Vec2::new((clip.x + 1.0) * 640.0, (1.0 - clip.y) * 360.0);
            let want = rig.project(p).expect("in front");
            assert!(px.abs_diff_eq(want, 0.05), "{px} vs {want}");
        }
        // Depth −1 on the camera's plane; the far terrain's projection draws the same image.
        let proj = m4(&u, "gbufferProjection");
        assert!(((proj * Vec4::new(0.0, 0.0, 0.0, 1.0)).z + 1.0).abs() < 1e-5);
        let dh = m4(&u, "dhProjection") * Vec4::new(-5.0, 0.0, -300.0, 1.0);
        let gb = proj * Vec4::new(-5.0, 0.0, -300.0, 1.0);
        assert!(dh.xy().abs_diff_eq(gb.xy(), 1e-5));
    }

    #[test]
    fn camera_matrices_follow_gl_conventions() {
        let mut scene = Scene::default();
        scene.camera.position = Vec3::new(10.5, 70.0, 20.0);
        scene.camera.yaw = 0.0; // looking +z
        scene.camera.pitch = 0.0;
        scene.camera.fov_y = 90.0;
        scene.sun.azimuth = 90.0; // east, on the horizon
        scene.sun.altitude = 0.0;
        let u = frame(&inputs(&scene));
        let view = m4(&u, "gbufferModelView");
        // The view looks down −z; world +x is to the camera's left when facing +z.
        assert!(close(
            (view * Vec4::new(0.0, 0.0, 1.0, 0.0)).xyz(),
            -Vec3::Z
        ));
        assert!(close(
            (view * Vec4::new(1.0, 0.0, 0.0, 0.0)).xyz(),
            -Vec3::X
        ));
        assert!(
            close((view * Vec4::new(0.0, 0.0, 0.0, 1.0)).xyz(), Vec3::ZERO),
            "rotation only"
        );
        // GL projection: depth −1 at the near plane, 1 at 4 × far.
        let proj = m4(&u, "gbufferProjection");
        let near = proj * Vec4::new(0.0, 0.0, -NEAR, 1.0);
        assert!((near.z / near.w + 1.0).abs() < 1e-4);
        let far = proj * Vec4::new(0.0, 0.0, -512.0, 1.0);
        assert!((far.z / far.w - 1.0).abs() < 1e-3);
        // 90° fov: a point 45° up hits the top edge.
        let top = proj * Vec4::new(0.0, 10.0, -10.0, 1.0);
        assert!((top.y / top.w - 1.0).abs() < 1e-4);
        let inv = m4(&u, "gbufferProjectionInverse");
        assert!((inv * proj).abs_diff_eq(Mat4::IDENTITY, 1e-4));
        assert_eq!(u.float("far"), Some(128.0));
        assert_eq!(u.float("aspectRatio"), Some(1280.0 / 720.0));
        assert_eq!(
            u.get("cameraPositionFract"),
            Some(&Value::Vec3(Vec3::new(0.5, 0.0, 0.0)))
        );
        // Sun east on the horizon: sunrise, worldTime 0; 100 blocks to the camera's left.
        assert_eq!(u.float("sunAngle"), Some(0.0));
        assert_eq!(u.get("worldTime"), Some(&Value::Int(0)));
        match u.get("sunPosition") {
            Some(Value::Vec3(v)) => assert!(close(*v, Vec3::new(-100.0, 0.0, 0.0)), "{v}"),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            u.get("eyeBrightnessSmooth"),
            Some(&Value::IVec2(IVec2::new(32, 240)))
        );
        assert_eq!(u.get("frameCounter"), Some(&Value::Int(3)));
    }

    #[test]
    fn noon_and_night() {
        let mut scene = Scene::default();
        scene.sun.altitude = 90.0;
        let u = frame(&inputs(&scene));
        assert_eq!(u.get("worldTime"), Some(&Value::Int(6000)));
        scene.sun.azimuth = 270.0; // west, below the horizon
        scene.sun.altitude = -45.0;
        let u = frame(&inputs(&scene));
        assert!((u.float("sunAngle").unwrap() - 0.625).abs() < 1e-6);
        assert!((u.float("shadowAngle").unwrap() - 0.125).abs() < 1e-6);
        // At night the shadow light is the moon (opposite the sun).
        assert_eq!(u.get("shadowLightPosition"), u.get("moonPosition"));
        // The moon phase follows the scene (M12 task 10).
        assert_eq!(u.get("moonPhase"), Some(&Value::Int(0)));
        scene.night.phase = 5;
        assert_eq!(
            frame(&inputs(&scene)).get("moonPhase"),
            Some(&Value::Int(5))
        );
    }

    #[test]
    fn draw_matrices_place_terrain_and_full_screen_quads() {
        let mut scene = Scene::default();
        scene.camera.position = Vec3::new(100.25, 64.0, -30.5);
        let u = frame(&inputs(&scene));
        let origin = IVec3::new(96, -64, -48);
        let t = u.with_draw(DrawKind::Terrain {
            mesh_origin: origin,
        });
        // gl_Vertex = vertex + chunkOffset is camera-relative; the model-view is the view.
        let offset = match t.get("chunkOffset") {
            Some(Value::Vec3(v)) => *v,
            other => panic!("{other:?}"),
        };
        let vertex = Vec3::new(5.0, 130.0, 20.0); // world (101, 66, -28)
        let world = origin.as_vec3() + vertex;
        assert!(close(vertex + offset, world - scene.camera.position));
        let mvp = m4(&t, "gl_ModelViewProjectionMatrix");
        let direct = m4(&u, "gbufferProjection") * m4(&u, "gbufferModelView");
        let a = mvp * (vertex + offset).extend(1.0);
        let b = direct * (world - scene.camera.position).extend(1.0);
        assert!((a - b).length() < 1e-3);
        assert_eq!(m4(&t, "gl_ModelViewMatrix"), m4(&u, "gbufferModelView"));
        // Lightmap texture matrix: 240 → (240 + 8) / 256.
        let Some(Value::Mat4Array(tex)) = t.get("gl_TextureMatrix") else {
            panic!()
        };
        let lm = tex[1] * Vec4::new(240.0, 0.0, 0.0, 1.0);
        assert!((lm.x - 248.0 / 256.0).abs() < 1e-6 && (lm.y - 8.0 / 256.0).abs() < 1e-6);
        assert_eq!(tex[0], Mat4::IDENTITY);
        // Full screen: (0, 0) and (1, 1) are the corners of clip space.
        let f = u.with_draw(DrawKind::FullScreen);
        let mvp = m4(&f, "gl_ModelViewProjectionMatrix");
        assert!(close(
            (mvp * Vec4::new(0.0, 0.0, 0.0, 1.0)).xyz(),
            Vec3::new(-1.0, -1.0, 0.0)
        ));
        assert!(close(
            (mvp * Vec4::new(1.0, 1.0, 0.0, 1.0)).xyz(),
            Vec3::new(1.0, 1.0, 0.0)
        ));
    }
}
