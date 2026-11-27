//! The 3D viewport: decides each frame which engine renders (see [`Scheduler`]), renders it
//! at the panel's pixel size and shows its output texture in egui (registered with
//! egui-wgpu as a native texture).

use aktis_render::{EngineOutput, FrameInput, GpuContext, Progress, RenderEngine, RenderError};
use aktis_scene::Scene;
use eframe::egui_wgpu::{self, wgpu};

/// What an engine's image depends on: scene, pixel size and world version.
pub type FrameKey = (Scene, (u32, u32), u64);

/// Which engine's output is on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The rasterized preview.
    Preview,
    /// The selected engine (path tracer, shader packs).
    Active,
}

/// The engines the viewport can use this frame.
pub struct Engines<'a> {
    /// The rasterized preview; shown while the camera moves when the selected engine is
    /// progressive.
    pub preview: &'a mut dyn RenderEngine,
    /// The selected engine, or `None` when the preview itself is selected.
    pub active: Option<&'a mut dyn RenderEngine>,
}

/// What [`Scheduler::plan`] decided for one frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Plan {
    /// Render a new preview frame.
    pub render_preview: bool,
    /// Reset the active engine's accumulation before rendering it.
    pub reset_active: bool,
    /// Render the active engine (one frame, or one sample pass).
    pub render_active: bool,
    /// Show the active engine's output (else the preview's).
    pub show_active: bool,
}

/// Frame-to-frame decisions, without any GPU work (so they can be unit tested).
///
/// - Preview selected, or a one-shot engine: render only when the [`FrameKey`] changes.
/// - Progressive engine: while the user is moving the camera or the key changed since the
///   last frame, show the preview (cheap) and don't touch the accumulation. Once the key is
///   stable, reset the accumulation if it was made for another key, then add one pass per
///   frame until the target is reached.
#[derive(Debug, Default)]
pub struct Scheduler {
    /// Key of the last frame (to detect changes between frames).
    last: Option<FrameKey>,
    /// Key of the preview's current image.
    preview: Option<FrameKey>,
    /// Key of the active engine's current image or accumulation.
    active: Option<FrameKey>,
}

impl Scheduler {
    /// Decides what to render for `key`. `interacting` is true while the user moves or turns
    /// the camera. `active` is `None` when the preview is selected, else the active engine's
    /// [`RenderEngine::progress`] (`Some(None)` = one-shot engine).
    pub fn plan(
        &mut self,
        key: &FrameKey,
        interacting: bool,
        active: Option<Option<Progress>>,
    ) -> Plan {
        let changing = interacting || self.last.as_ref() != Some(key);
        self.last = Some(key.clone());
        let stale = |k: &Option<FrameKey>| k.as_ref() != Some(key);
        let plan = match active {
            None => Plan {
                render_preview: stale(&self.preview),
                ..Plan::default()
            },
            Some(None) => Plan {
                render_active: stale(&self.active),
                show_active: true,
                ..Plan::default()
            },
            Some(Some(_)) if changing => Plan {
                render_preview: stale(&self.preview),
                ..Plan::default()
            },
            Some(Some(progress)) => {
                let reset = stale(&self.active);
                Plan {
                    reset_active: reset,
                    render_active: reset || !progress.is_done(),
                    show_active: true,
                    ..Plan::default()
                }
            }
        };
        if plan.render_preview {
            self.preview = Some(key.clone());
        }
        if plan.render_active {
            self.active = Some(key.clone());
        }
        plan
    }

    /// Forgets which images are current, so the next frame renders again (e.g. after a
    /// render error or an engine switch).
    pub fn invalidate(&mut self) {
        *self = Self::default();
    }
}

/// Whether another frame is needed without new input: a progressive engine is selected and
/// either the preview is standing in for it (it should start once input settles) or its
/// accumulation isn't finished. `progress` is the active engine's progress after this frame.
pub fn wants_redraw(plan: &Plan, progress: Option<Option<Progress>>) -> bool {
    match progress {
        Some(Some(p)) => !plan.show_active || !p.is_done(),
        _ => false,
    }
}

/// The output texture as currently registered with egui.
#[derive(Debug, Clone, Copy)]
struct Registered {
    id: egui::TextureId,
    source: Source,
    generation: u64,
}

/// Result of [`Viewport::render`].
#[derive(Debug, Clone, Copy)]
pub struct Shown {
    /// Texture to draw, if the engine has an output.
    pub texture: Option<egui::TextureId>,
    /// Whose output it is.
    pub source: Source,
    /// The active engine's progress after this frame (progressive engines only).
    pub progress: Option<Progress>,
    /// Request another frame even without input (accumulation still running).
    pub wants_redraw: bool,
}

/// Viewport state: scheduling and the egui texture showing the current output.
#[derive(Debug, Default)]
pub struct Viewport {
    scheduler: Scheduler,
    registered: Option<Registered>,
}

impl Viewport {
    /// Renders whatever the [`Scheduler`] decides for `key` (scene, pixel size, world
    /// version; the version must change whenever the engines' world changes) and makes sure
    /// egui shows the chosen output. `interacting` is true while the camera is being moved.
    pub fn render(
        &mut self,
        render_state: &egui_wgpu::RenderState,
        gpu: &GpuContext,
        engines: Engines<'_>,
        key: FrameKey,
        interacting: bool,
    ) -> Result<Shown, RenderError> {
        let Engines {
            preview,
            mut active,
        } = engines;
        let plan = self.scheduler.plan(
            &key,
            interacting,
            active.as_ref().map(|engine| engine.progress()),
        );
        let input = FrameInput {
            scene: &key.0,
            resolution: key.1,
        };
        let result = (|| {
            if plan.render_preview {
                preview.render(gpu, &input)?;
            }
            if let Some(engine) = active.as_deref_mut() {
                if plan.reset_active {
                    engine.reset();
                }
                if plan.render_active {
                    engine.render(gpu, &input)?;
                }
            }
            Ok(())
        })();
        if let Err(e) = result {
            // Try again from scratch next time instead of showing a stale image as current.
            self.scheduler.invalidate();
            return Err(e);
        }

        let progress = active.as_ref().map(|engine| engine.progress());
        let (source, output) = match active.as_deref() {
            Some(engine) if plan.show_active => (Source::Active, engine.output()),
            _ => (Source::Preview, preview.output()),
        };
        Ok(Shown {
            texture: output.map(|out| self.show(render_state, source, out)),
            source,
            progress: progress.flatten(),
            wants_redraw: wants_redraw(&plan, progress),
        })
    }

    /// Forgets the current images, e.g. after switching engines.
    pub fn invalidate(&mut self) {
        self.scheduler.invalidate();
    }

    fn show(
        &mut self,
        rs: &egui_wgpu::RenderState,
        source: Source,
        out: EngineOutput,
    ) -> egui::TextureId {
        // The output is drawn at 1:1 pixel size, so nearest filtering is exact.
        let filter = wgpu::FilterMode::Nearest;
        let current = Registered {
            id: egui::TextureId::default(),
            source,
            generation: out.generation,
        };
        match self.registered {
            Some(r) if r.source == source && r.generation == out.generation => r.id,
            Some(r) => {
                rs.renderer
                    .write()
                    .update_egui_texture_from_wgpu_texture(&rs.device, &out.view, filter, r.id);
                self.registered = Some(Registered {
                    id: r.id,
                    ..current
                });
                r.id
            }
            None => {
                let id = rs
                    .renderer
                    .write()
                    .register_native_texture(&rs.device, &out.view, filter);
                self.registered = Some(Registered { id, ..current });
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

    fn key(x: f32) -> FrameKey {
        let mut scene = Scene::default();
        scene.camera.position.x = x;
        (scene, (64, 48), 1)
    }

    fn progress(samples: u32) -> Option<Option<Progress>> {
        Some(Some(Progress { samples, target: 4 }))
    }

    #[test]
    fn pixel_size_scales_and_clamps() {
        let r = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(640.5, 0.0));
        assert_eq!(pixel_size(r, 2.0, 8192), (1281, 1));
        assert_eq!(pixel_size(r, 100.0, 8192), (8192, 1));
    }

    #[test]
    fn preview_renders_only_when_the_key_changes() {
        let mut s = Scheduler::default();
        let p = s.plan(&key(0.0), false, None);
        assert!(p.render_preview && !p.show_active);
        assert!(!s.plan(&key(0.0), false, None).render_preview);
        // Interacting alone doesn't re-render an unchanged preview.
        assert!(!s.plan(&key(0.0), true, None).render_preview);
        assert!(s.plan(&key(1.0), true, None).render_preview);
        assert!(!wants_redraw(&p, None));
    }

    #[test]
    fn one_shot_engine_behaves_like_the_preview() {
        let mut s = Scheduler::default();
        let p = s.plan(&key(0.0), false, Some(None));
        assert_eq!(
            p,
            Plan {
                render_active: true,
                show_active: true,
                ..Plan::default()
            }
        );
        // No preview stand-in while moving: one-shot engines are fast enough to show.
        let p = s.plan(&key(1.0), true, Some(None));
        assert!(p.render_active && p.show_active && !p.render_preview);
        assert!(!s.plan(&key(1.0), false, Some(None)).render_active);
        assert!(!wants_redraw(&p, Some(None)));
    }

    #[test]
    fn progressive_engine_waits_for_stable_input_then_accumulates() {
        let mut s = Scheduler::default();
        // First frame: the key is new, so the preview stands in and asks for another frame.
        let p = s.plan(&key(0.0), false, progress(0));
        assert!(p.render_preview && !p.show_active && !p.render_active);
        assert!(wants_redraw(&p, progress(0)));
        // Stable: reset and the first pass.
        let p = s.plan(&key(0.0), false, progress(0));
        assert!(p.reset_active && p.render_active && p.show_active && !p.render_preview);
        assert!(wants_redraw(&p, progress(1)));
        // More passes without reset until the target.
        for n in 1..4 {
            let p = s.plan(&key(0.0), false, progress(n));
            assert!(p.render_active && !p.reset_active && p.show_active);
        }
        let p = s.plan(&key(0.0), false, progress(4));
        assert!(!p.render_active && p.show_active);
        assert!(!wants_redraw(&p, progress(4)));
    }

    #[test]
    fn moving_shows_the_preview_and_restarts_afterwards() {
        let mut s = Scheduler::default();
        s.plan(&key(0.0), false, progress(0));
        s.plan(&key(0.0), false, progress(0));
        // Camera moves: preview only, accumulation untouched.
        for x in [1.0, 2.0, 3.0] {
            let p = s.plan(&key(x), true, progress(2));
            assert!(p.render_preview && !p.render_active && !p.reset_active && !p.show_active);
        }
        // Released on the last frame: the key changed once more, so preview again…
        let p = s.plan(&key(3.5), false, progress(2));
        assert!(p.render_preview && !p.show_active);
        // …then the engine resets for the new view.
        let p = s.plan(&key(3.5), false, progress(2));
        assert!(p.reset_active && p.render_active && p.show_active);
    }

    #[test]
    fn holding_still_while_interacting_keeps_the_preview() {
        // Right button held without moving the mouse: still the preview, rendered once.
        let mut s = Scheduler::default();
        assert!(s.plan(&key(0.0), true, progress(0)).render_preview);
        let p = s.plan(&key(0.0), true, progress(0));
        assert!(!p.render_preview && !p.show_active && !p.render_active);
    }

    #[test]
    fn returning_to_the_same_view_keeps_the_accumulation() {
        let mut s = Scheduler::default();
        s.plan(&key(0.0), false, progress(0));
        s.plan(&key(0.0), false, progress(0));
        // A brief interaction that ends where it started (e.g. a click without drag).
        s.plan(&key(0.0), true, progress(3));
        let p = s.plan(&key(0.0), false, progress(3));
        assert!(!p.reset_active && p.render_active && p.show_active);
    }

    #[test]
    fn invalidate_renders_again() {
        let mut s = Scheduler::default();
        s.plan(&key(0.0), false, None);
        s.invalidate();
        assert!(s.plan(&key(0.0), false, None).render_preview);
    }
}
