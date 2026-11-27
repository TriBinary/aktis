//! The 3D viewport: renders the active engine at the panel's pixel size and shows its output
//! texture in egui (registered with egui-wgpu as a native texture).

use aktis_render::{EngineOutput, FrameInput, GpuContext, RenderEngine};
use aktis_scene::Scene;
use eframe::egui_wgpu::{self, wgpu};

/// The output texture as currently registered with egui.
#[derive(Debug, Clone, Copy)]
struct Registered {
    id: egui::TextureId,
    generation: u64,
}

/// Viewport state: what was rendered last and the egui texture showing it.
#[derive(Debug, Default)]
pub struct Viewport {
    registered: Option<Registered>,
    /// Scene, size and world version of the last rendered frame (skip identical frames).
    last: Option<(Scene, (u32, u32), u64)>,
}

impl Viewport {
    /// Renders `engine` for `scene` at `size` pixels unless the previous frame had the same
    /// inputs, then makes sure egui shows the latest output. `world_version` must change
    /// whenever the engine's world changes. Returns the texture to draw, if any.
    pub fn render(
        &mut self,
        render_state: &egui_wgpu::RenderState,
        gpu: &GpuContext,
        engine: &mut dyn RenderEngine,
        scene: &Scene,
        size: (u32, u32),
        world_version: u64,
    ) -> Result<Option<egui::TextureId>, aktis_render::RenderError> {
        let key = (scene.clone(), size, world_version);
        if self.last.as_ref() != Some(&key) {
            engine.render(
                gpu,
                &FrameInput {
                    scene,
                    resolution: size,
                },
            )?;
            self.last = Some(key);
        }
        Ok(engine.output().map(|out| self.show(render_state, out)))
    }

    fn show(&mut self, rs: &egui_wgpu::RenderState, out: EngineOutput) -> egui::TextureId {
        // The output is drawn at 1:1 pixel size, so nearest filtering is exact.
        let filter = wgpu::FilterMode::Nearest;
        match self.registered {
            Some(r) if r.generation == out.generation => r.id,
            Some(r) => {
                rs.renderer
                    .write()
                    .update_egui_texture_from_wgpu_texture(&rs.device, &out.view, filter, r.id);
                self.registered = Some(Registered {
                    id: r.id,
                    generation: out.generation,
                });
                r.id
            }
            None => {
                let id = rs
                    .renderer
                    .write()
                    .register_native_texture(&rs.device, &out.view, filter);
                self.registered = Some(Registered {
                    id,
                    generation: out.generation,
                });
                id
            }
        }
    }
}

/// Pixel size for a viewport `rect`, clamped to what the device can create.
pub fn pixel_size(rect: egui::Rect, pixels_per_point: f32, max_dimension: u32) -> (u32, u32) {
    let px = |v: f32| ((v * pixels_per_point).round() as u32).clamp(1, max_dimension);
    (px(rect.width()), px(rect.height()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_size_scales_and_clamps() {
        let r = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(640.5, 0.0));
        assert_eq!(pixel_size(r, 2.0, 8192), (1281, 1));
        assert_eq!(pixel_size(r, 100.0, 8192), (8192, 1));
    }
}
