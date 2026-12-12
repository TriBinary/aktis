//! The shader-pack engine as a [`RenderEngine`] (M5 task 10): wraps a built
//! [`ShaderPackRenderer`] and fills in the per-frame inputs a pack needs beyond the scene
//! (frame counter, light and water at the camera, view distance).
//!
//! It is a real-time engine with a warm-up: every `render` draws a full frame, and
//! [`RenderEngine::warm_up`] counts the frames drawn since the last [`RenderEngine::reset`]
//! (the view changed), so the caller keeps rendering a still view until temporal effects
//! (TAA, accumulated clouds) have settled. `frameCounter` keeps counting across resets and
//! the history buffers are kept, as in the game.

use std::sync::Arc;

use aktis_render::{EngineOutput, FrameInput, GpuContext, Progress, RenderEngine, RenderError};
use aktis_scene::Camera;
use aktis_world::{BlockGrid, Light};

use crate::runner::ShaderPackRenderer;
use crate::uniforms::{CameraBiome, FrameInputs};

/// Frames rendered for a still view before it counts as finished (the M5 default).
pub const WARM_UP_FRAMES: u32 = 16;

/// The shader-pack engine.
#[derive(Debug)]
pub struct ShaderPackEngine {
    renderer: Option<ShaderPackRenderer>,
    /// The world's blocks, for the light, water and biome at the camera.
    grid: Option<Arc<BlockGrid>>,
    /// The biomes' climate (M10): the biome uniforms follow the camera's biome.
    biomes: Option<aktis_render::mesh::BiomeTinting>,
    /// View distance in blocks (`far`).
    render_distance: f32,
    /// `frameCounter`: every frame rendered by this renderer.
    frame_counter: u32,
    /// Frames rendered since the last reset.
    warm: u32,
    /// Frames a still view needs.
    warm_up_frames: u32,
    /// Bumped when the output texture may have been recreated.
    generation: u64,
    /// Size of the last frame.
    size: Option<(u32, u32)>,
    /// The last animation frame rendered and its camera: the next frame's "previous" when
    /// it follows directly (`FrameClock::follows`).
    last_frame: Option<(u32, Camera)>,
    /// Meshes the scene's props (M17 task 4, ADR 0037).
    prop_source: Option<aktis_render::mesh::PropSource>,
    /// The renderer's prop layer is out of date (new renderer, world or source).
    props_stale: bool,
}

impl Default for ShaderPackEngine {
    fn default() -> Self {
        Self {
            renderer: None,
            grid: None,
            biomes: None,
            render_distance: 128.0,
            frame_counter: 0,
            warm: 0,
            warm_up_frames: WARM_UP_FRAMES,
            generation: 0,
            size: None,
            last_frame: None,
            prop_source: None,
            props_stale: true,
        }
    }
}

impl ShaderPackEngine {
    /// Puts a built renderer in place (or removes it with `None`); the counters start over.
    pub fn set_renderer(&mut self, renderer: Option<ShaderPackRenderer>) {
        self.renderer = renderer;
        self.frame_counter = 0;
        self.warm = 0;
        self.size = None;
        self.last_frame = None;
        self.generation += 1;
        self.props_stale = true;
    }

    /// Takes the renderer out (e.g. to upload another world on a worker thread).
    pub fn take_renderer(&mut self) -> Option<ShaderPackRenderer> {
        self.size = None;
        self.generation += 1;
        self.props_stale = true;
        self.renderer.take()
    }

    /// The renderer, if one is in place.
    pub fn renderer(&self) -> Option<&ShaderPackRenderer> {
        self.renderer.as_ref()
    }

    /// The renderer to change in place (a live reload's chunk update, M22 task 5); call
    /// [`Self::set_world`] afterwards so frames warm up again.
    pub fn renderer_mut(&mut self) -> Option<&mut ShaderPackRenderer> {
        self.renderer.as_mut()
    }

    /// Whether a renderer is in place, so frames can be rendered.
    pub fn is_ready(&self) -> bool {
        self.renderer.is_some()
    }

    /// The world's blocks (light and water at the camera) and its view distance in blocks
    /// (`far`: the selection's radius in blocks). Without a grid the camera gets full sky
    /// light and is never in water.
    pub fn set_world(&mut self, grid: Option<Arc<BlockGrid>>, render_distance: f32) {
        self.grid = grid;
        self.render_distance = render_distance.max(16.0);
        self.warm = 0;
        self.props_stale = true;
    }

    /// Brings the renderer's prop layer up to `props`: meshed by the prop source, turned
    /// into pack vertices as entities (`mc_Entity` −1, `entityId` from the pack's
    /// `entity.properties`) with the world's light.
    fn prepare_props(&mut self, gpu: &GpuContext, props: &[aktis_scene::Prop]) {
        let (Some(source), Some(renderer), Some(grid)) =
            (&mut self.prop_source, &mut self.renderer, &self.grid)
        else {
            return;
        };
        if self.props_stale {
            source.invalidate();
            self.props_stale = false;
        }
        let Some(meshes) = source.update(props) else {
            return;
        };
        let Some(atlas) = renderer.atlas_layout() else {
            return;
        };
        let ids = crate::block_ids::BlockIdMap::default();
        let builder =
            crate::geometry::SectionBuilder::new(grid, atlas, &ids, renderer.entity_ids());
        let sections: Vec<_> = meshes
            .props
            .iter()
            .flat_map(|m| m.sections.iter().map(|s| builder.section(s, m.origin)))
            .collect();
        drop(builder);
        renderer.set_props(gpu, meshes.origin, &sections);
    }

    /// Horizontal distance from `p` to the nearest edge of the detail area (the world's
    /// selection), 0 outside it; `None` without a world.
    fn distance_to_detail_edge(&self, p: glam::Vec3) -> Option<f32> {
        let sel = self.grid.as_ref()?.selection();
        let (lo, hi) = (sel.min.as_vec3(), sel.max.as_vec3() + glam::Vec3::ONE);
        let d = (p.x - lo.x).min(hi.x - p.x).min(p.z - lo.z).min(hi.z - p.z);
        Some(d.max(0.0))
    }

    /// Sets the biomes' climate, by the grid's biome ids ([`aktis_render::mesh::MeshAssets::biomes`]);
    /// `None` keeps the biome uniforms at plains.
    pub fn set_biomes(&mut self, biomes: Option<aktis_render::mesh::BiomeTinting>) {
        self.biomes = biomes;
    }

    /// The biome at `eye` for the uniforms: `None` (plains) without biome data there.
    fn camera_biome(&self, eye: glam::IVec3) -> Option<CameraBiome> {
        let grid = self.grid.as_ref()?;
        let tinting = self.biomes.as_ref()?;
        let id = grid.biome(eye)?;
        let t = tinting.tints(id);
        Some(CameraBiome::new(
            grid.biome_map().biomes().name(id),
            t.temperature,
            t.downfall,
            t.precipitation,
        ))
    }

    /// The block columns round the camera for rain and snow (M19 task 5c): `None` without
    /// rain or a world. A column snows where its biome is colder than
    /// [`crate::weather::SNOW_BELOW`]; without biome data there, the camera's biome decides.
    fn weather_columns(
        &self,
        scene: &aktis_scene::Scene,
        camera: Option<&CameraBiome>,
    ) -> Option<Vec<crate::weather::WeatherColumn>> {
        let grid = self.grid.as_ref().filter(|_| scene.weather.rain() > 0.0)?;
        let cold = |t: f32| t < crate::weather::SNOW_BELOW;
        let fallback = camera.is_some_and(|b| cold(b.temperature));
        let eye = scene.camera.position.floor().as_ivec3();
        Some(crate::weather::grid_columns(grid, eye, |p| {
            match (&self.biomes, grid.biome(p)) {
                (Some(t), Some(id)) => cold(t.tints(id).temperature),
                _ => fallback,
            }
        }))
    }

    /// Changes how many frames a still view needs (at least 1).
    pub fn set_warm_up_frames(&mut self, frames: u32) {
        self.warm_up_frames = frames.max(1);
    }
}

impl RenderEngine for ShaderPackEngine {
    fn name(&self) -> &'static str {
        "Shader Pack"
    }

    fn render(&mut self, gpu: &GpuContext, input: &FrameInput<'_>) -> Result<(), RenderError> {
        self.prepare_props(gpu, &input.scene.props);
        let edge = self.distance_to_detail_edge(input.scene.camera.position);
        let biome = self.camera_biome(input.scene.camera.position.floor().as_ivec3());
        let weather = self.weather_columns(input.scene, biome.as_ref());
        let Some(renderer) = self.renderer.as_mut() else {
            return Err(RenderError::MissingInput("no shader pack built"));
        };
        let eye = input.scene.camera.position.floor().as_ivec3();
        let (eye_light, eye_in_water) = match &self.grid {
            Some(g) => (g.light(eye), g.state(eye).name == "minecraft:water"),
            None => (Light::FALLBACK, false),
        };
        renderer.set_weather_columns(weather);
        renderer.animate_textures(gpu, input.clock.time);
        // Consecutive animation frames see the last frame's camera as "previous" (TAA and
        // motion blur as in the game at that fps); stills and jumps see this frame's.
        let previous_camera = match &self.last_frame {
            Some((frame, camera)) if input.clock.follows(Some(*frame)) => Some(camera.clone()),
            _ => None,
        };
        renderer.render(
            gpu,
            &FrameInputs {
                scene: input.scene,
                resolution: input.resolution,
                frame_counter: self.frame_counter,
                frame_time_counter: input
                    .clock
                    .time
                    .rem_euclid(f64::from(crate::uniforms::FRAME_TIME_WRAP))
                    as f32,
                frame_time: input.clock.delta,
                previous_camera,
                render_distance: self.render_distance,
                eye_light,
                eye_in_water,
                atlas_size: renderer.atlas_size(),
                shadow_distance: renderer.shadow_distance(),
                shadow_interval: renderer.shadow_interval(),
                far_distance: renderer.far_distance(),
                far_uniform: edge.filter(|_| renderer.far_distance() > 0.0),
                biome,
            },
        )?;
        if self.size != Some(input.resolution) {
            self.size = Some(input.resolution);
            self.generation += 1;
        }
        self.frame_counter = self.frame_counter.wrapping_add(1);
        self.warm = self.warm.saturating_add(1);
        self.last_frame = input
            .clock
            .frame
            .map(|frame| (frame, input.scene.camera.clone()));
        Ok(())
    }

    fn output(&self) -> Option<EngineOutput> {
        let r = self.renderer.as_ref()?;
        let (texture, view) = (r.output()?, r.output_view()?);
        Some(EngineOutput {
            view: view.clone(),
            texture: texture.clone(),
            size: (texture.width(), texture.height()),
            generation: self.generation,
        })
    }

    fn reset(&mut self) {
        self.warm = 0;
    }

    fn set_prop_source(&mut self, source: Option<aktis_render::mesh::PropSource>) {
        self.prop_source = source;
        self.props_stale = true;
    }

    fn warm_up(&self) -> Option<Progress> {
        Some(Progress {
            samples: self.warm.min(self.warm_up_frames),
            target: self.warm_up_frames,
            converged: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warm_up_counts_from_reset() {
        let mut e = ShaderPackEngine::default();
        assert_eq!(e.warm_up().unwrap().target, WARM_UP_FRAMES);
        e.warm = 20;
        let p = e.warm_up().unwrap();
        assert!(p.is_done() && p.samples == WARM_UP_FRAMES);
        e.reset();
        assert_eq!(e.warm_up().unwrap().samples, 0);
        e.set_warm_up_frames(0);
        assert_eq!(e.warm_up().unwrap().target, 1);
    }

    #[test]
    fn can_be_built_on_a_worker_thread() {
        fn send<T: Send + 'static>() {}
        send::<ShaderPackRenderer>();
        send::<crate::ShaderPack>();
        send::<ShaderPackEngine>();
    }

    #[test]
    fn rendering_needs_a_renderer() {
        let e = ShaderPackEngine::default();
        assert!(!e.is_ready());
        assert!(e.output().is_none());
        assert!(e.progress().is_none(), "not a progressive engine");
    }
}
