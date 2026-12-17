//! The 3D viewport: decides each frame which engine renders (see [`Scheduler`]), renders it
//! at the panel's pixel size and shows its output texture in egui (registered with
//! egui-wgpu as a native texture).

use crate::strings::tr;
use aktis_render::path_overlay::PathOverlay;
use aktis_render::{
    EngineOutput, FrameClock, FrameInput, GpuContext, Progress, RenderEngine, RenderError,
};
use aktis_scene::Scene;
use eframe::egui_wgpu::{self, wgpu};

/// What an engine's image depends on.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameKey {
    /// The scene shown.
    pub scene: Scene,
    /// Pixel size.
    pub size: (u32, u32),
    /// Bumped whenever the engines' world changes.
    pub world_version: u64,
    /// The playhead's frame clock.
    pub clock: FrameClock,
    /// Motion blur snapshots for the active engine (empty: none).
    pub shutter: Vec<aktis_scene::Camera>,
    /// The preview's camera-path overlay (already set on the preview renderer).
    pub overlay: Option<PathOverlay>,
}

impl FrameKey {
    /// Equal apart from the scene's post settings ([`Scene::eq_except_post`]): a progressive
    /// engine's samples still fit, only the look changed (M15).
    pub fn eq_except_post(&self, other: &Self) -> bool {
        self.size == other.size
            && self.world_version == other.world_version
            && self.clock == other.clock
            && self.shutter == other.shutter
            && self.overlay == other.overlay
            && self.scene.eq_except_post(&other.scene)
    }
}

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
    /// A progressive active engine is paused: keep its image, add no samples.
    pub paused: bool,
    /// Samples a progressive engine renders once the view settles, until the full render is
    /// started ([`Viewport::start_full_render`]); `None`: always the full target.
    pub preview_spp: Option<u32>,
}

/// How the selected engine renders, as [`Scheduler::plan`] sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Each frame is finished (`progress` and `warm_up` are `None`).
    OneShot,
    /// Accumulates samples ([`RenderEngine::progress`]).
    Progressive(Progress),
    /// Real time, plus warm-up frames for a still view ([`RenderEngine::warm_up`]).
    WarmUp(Progress),
}

impl Kind {
    /// The kind of `engine` right now.
    pub fn of(engine: &dyn RenderEngine) -> Self {
        match (engine.progress(), engine.warm_up()) {
            (Some(p), _) => Self::Progressive(p),
            (None, Some(w)) => Self::WarmUp(w),
            (None, None) => Self::OneShot,
        }
    }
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
/// `interacting` covers playback too: a playing timeline counts as camera movement.
///
/// - Preview selected, or a one-shot engine: render only when the [`FrameKey`] changes.
/// - Progressive engine: while the user is moving the camera or the key changed since the
///   last frame, show the preview (cheap) and don't touch the accumulation. Once the key is
///   stable, reset the accumulation if it was made for another key, then add passes each
///   frame until [`Scheduler::preview_spp`] (the quick preview) or, once the full render
///   was started for this key ([`Scheduler::start_full`]), the target (ADR 0056). Any change
///   of the key apart from post settings ends the full render.
/// - Paused progressive engine: its image stays as it is and gets no samples; if the key
///   changed since that image (the camera moved), the preview is shown instead until the
///   engine is resumed.
/// - Real-time engine with a warm-up (shader packs): rendered and shown every frame while
///   the key changes (no preview stand-in); when the key changed, the warm-up is reset; a
///   still view keeps rendering until the warm-up is done. Pausing doesn't apply.
#[derive(Debug, Default)]
pub struct Scheduler {
    /// Key of the last frame (to detect changes between frames).
    last: Option<FrameKey>,
    /// Key of the preview's current image.
    preview: Option<FrameKey>,
    /// Key of the active engine's current image or accumulation.
    active: Option<FrameKey>,
    /// Samples a progressive engine stops at until the full render is started; `None`:
    /// always the full target.
    pub preview_spp: Option<u32>,
    /// The key the full render was started for.
    full: Option<FrameKey>,
}

impl Scheduler {
    /// Decides what to render for `key`. `interacting` is true while the user moves or turns
    /// the camera. `active` is `None` when the preview is selected, else the active engine's
    /// [`Kind`]. `paused` only affects progressive engines.
    pub fn plan(
        &mut self,
        key: &FrameKey,
        interacting: bool,
        active: Option<Kind>,
        paused: bool,
    ) -> Plan {
        // Post settings (tonemapper) don't count as a change for the selected engine: it
        // keeps its samples and redraws them (`RenderEngine::apply_post`). The preview
        // renders them like any change.
        let changing = interacting || !self.last.as_ref().is_some_and(|k| k.eq_except_post(key));
        self.last = Some(key.clone());
        if !self.full.as_ref().is_some_and(|k| k.eq_except_post(key)) {
            self.full = None;
        }
        let active = self.limited(active);
        let stale = |k: &Option<FrameKey>| !k.as_ref().is_some_and(|k| k.eq_except_post(key));
        let preview_stale = self.preview.as_ref() != Some(key);
        let plan = match active {
            None => Plan {
                render_preview: preview_stale,
                ..Plan::default()
            },
            Some(Kind::OneShot) => Plan {
                render_active: stale(&self.active),
                show_active: true,
                ..Plan::default()
            },
            Some(Kind::WarmUp(warm)) => {
                let reset = stale(&self.active);
                Plan {
                    reset_active: reset,
                    render_active: reset || !warm.is_done(),
                    show_active: true,
                    ..Plan::default()
                }
            }
            Some(Kind::Progressive(_)) if changing || (paused && stale(&self.active)) => Plan {
                render_preview: preview_stale,
                ..Plan::default()
            },
            Some(Kind::Progressive(_)) if paused => Plan {
                show_active: true,
                ..Plan::default()
            },
            Some(Kind::Progressive(progress)) => {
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
    /// render error or an engine switch). A full render in progress ends too.
    pub fn invalidate(&mut self) {
        *self = Self {
            preview_spp: self.preview_spp,
            ..Self::default()
        };
    }

    /// Starts the full render for the latest key: a progressive engine goes on to its target
    /// until the key changes.
    pub fn start_full(&mut self) {
        self.full = self.last.clone();
    }

    /// Whether the full render is on (for the latest key).
    pub fn is_full(&self) -> bool {
        self.full.is_some()
    }

    /// Samples a progressive engine may add up to for now: the preview's when the full
    /// render isn't on and it is below the target, else `None`.
    pub fn sample_limit(&self) -> Option<u32> {
        if self.full.is_some() {
            None
        } else {
            self.preview_spp.map(|n| n.max(1))
        }
    }

    /// `kind` as the scheduler sees it: a progressive engine's target lowered to the
    /// [`Self::sample_limit`].
    pub fn limited(&self, kind: Option<Kind>) -> Option<Kind> {
        match (kind, self.sample_limit()) {
            (Some(Kind::Progressive(p)), Some(limit)) => Some(Kind::Progressive(Progress {
                target: p.target.min(limit),
                ..p
            })),
            (kind, _) => kind,
        }
    }
}

/// Whether another frame is needed without new input: a running (not paused) progressive
/// engine is selected and either the preview is standing in for it (it should start once
/// input settles) or its accumulation isn't finished, or a real-time engine's warm-up isn't
/// done. `kind` is the active engine's [`Kind`] after this frame.
pub fn wants_redraw(plan: &Plan, kind: Option<Kind>, paused: bool) -> bool {
    match kind {
        Some(Kind::Progressive(p)) if !paused => !plan.show_active || !p.is_done(),
        Some(Kind::WarmUp(w)) => !w.is_done(),
        _ => false,
    }
}

/// The output texture as currently registered with egui.
#[derive(Debug, Clone, Copy)]
struct Registered {
    id: egui::TextureId,
    source: Source,
    generation: u64,
    filter: wgpu::FilterMode,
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
    /// The active engine's warm-up after this frame (real-time engines with a warm-up).
    pub warm_up: Option<Progress>,
    /// Request another frame even without input (accumulation still running).
    pub wants_redraw: bool,
    /// A progressive engine is on its full render (else it stops at the preview's samples).
    pub full: bool,
    /// The active engine was rendered this frame.
    pub rendered_active: bool,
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
    /// `smooth`: the image is drawn scaled (see [`display`]), so egui samples it linearly.
    pub fn render(
        &mut self,
        render_state: &egui_wgpu::RenderState,
        gpu: &GpuContext,
        engines: Engines<'_>,
        key: FrameKey,
        interacting: bool,
        smooth: bool,
    ) -> Result<Shown, RenderError> {
        let Engines {
            preview,
            mut active,
            paused,
            preview_spp,
        } = engines;
        self.scheduler.preview_spp = preview_spp;
        let plan = self
            .scheduler
            .plan(&key, interacting, active.as_deref().map(Kind::of), paused);
        let input = FrameInput {
            scene: &key.scene,
            resolution: key.size,
            clock: key.clock,
            shutter: &key.shutter,
        };
        let result = (|| {
            if plan.render_preview {
                preview.render(gpu, &input)?;
            }
            if let Some(engine) = active.as_deref_mut() {
                engine.set_sample_limit(self.scheduler.sample_limit());
                if plan.reset_active {
                    engine.reset();
                }
                if plan.render_active {
                    engine.render(gpu, &input)?;
                } else if plan.show_active {
                    engine.apply_post(gpu, &key.scene);
                }
            }
            Ok(())
        })();
        if let Err(e) = result {
            // Try again from scratch next time instead of showing a stale image as current.
            self.scheduler.invalidate();
            return Err(e);
        }

        let kind = active.as_deref().map(Kind::of);
        let (source, output) = match active.as_deref() {
            Some(engine) if plan.show_active => (Source::Active, engine.output()),
            _ => (Source::Preview, preview.output()),
        };
        Ok(Shown {
            texture: output.map(|out| self.show(render_state, source, out, smooth)),
            source,
            progress: match kind {
                Some(Kind::Progressive(p)) => Some(p),
                _ => None,
            },
            warm_up: match kind {
                Some(Kind::WarmUp(w)) => Some(w),
                _ => None,
            },
            wants_redraw: wants_redraw(&plan, self.scheduler.limited(kind), paused),
            full: self.scheduler.is_full() || self.scheduler.sample_limit().is_none(),
            rendered_active: plan.render_active,
        })
    }

    /// Shows `out`, an engine output drawn outside the scheduler (a render job's frame), and
    /// returns its egui texture. Call [`Self::invalidate`] when the scheduler takes over
    /// again.
    pub fn show_output(
        &mut self,
        render_state: &egui_wgpu::RenderState,
        out: EngineOutput,
        smooth: bool,
    ) -> egui::TextureId {
        self.show(render_state, Source::Active, out, smooth)
    }

    /// Forgets the current images, e.g. after switching engines.
    pub fn invalidate(&mut self) {
        self.scheduler.invalidate();
    }

    /// The Render button: a progressive engine goes on past the preview's samples to its
    /// target, until the view changes (ADR 0056).
    pub fn start_full_render(&mut self) {
        self.scheduler.start_full();
    }

    /// Whether a progressive engine's full render is on for the current view.
    pub fn is_full_render(&self) -> bool {
        self.scheduler.is_full()
    }

    fn show(
        &mut self,
        rs: &egui_wgpu::RenderState,
        source: Source,
        out: EngineOutput,
        smooth: bool,
    ) -> egui::TextureId {
        // Drawn at 1:1 pixel size nearest filtering is exact; scaled, linear looks right.
        let filter = if smooth {
            wgpu::FilterMode::Linear
        } else {
            wgpu::FilterMode::Nearest
        };
        let current = Registered {
            id: egui::TextureId::default(),
            source,
            generation: out.generation,
            filter,
        };
        match self.registered {
            Some(r)
                if r.source == source && r.generation == out.generation && r.filter == filter =>
            {
                r.id
            }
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

/// A composition guide drawn over the canvas frame (saved with the app).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Composition {
    /// No lines.
    #[default]
    Off,
    /// Lines at a third of the width and height.
    Thirds,
    /// Lines at the golden section (0.382 and 0.618).
    Golden,
    /// A cross through the centre.
    Centre,
}

impl Composition {
    /// Every guide, in menu order.
    pub const ALL: [Self; 4] = [Self::Off, Self::Thirds, Self::Golden, Self::Centre];

    /// Menu label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => tr().off,
            Self::Thirds => tr().rule_of_thirds,
            Self::Golden => tr().golden_ratio,
            Self::Centre => tr().centre_cross,
        }
    }

    /// Fractions of the frame's width (and height) where lines go.
    pub fn fractions(self) -> &'static [f32] {
        match self {
            Self::Off => &[],
            Self::Thirds => &[1.0 / 3.0, 2.0 / 3.0],
            Self::Golden => &[0.381_966, 0.618_034],
            Self::Centre => &[0.5],
        }
    }
}

/// What the viewport draws over the canvas frame (saved with the app).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Guides {
    /// Composition lines.
    pub composition: Composition,
    /// Video only: the action-safe (93 %) and title-safe (90 %) rectangles (EBU R 95).
    pub safe_areas: bool,
}

/// Action-safe and title-safe areas as fractions of the frame (EBU R 95).
pub const SAFE_AREAS: [f32; 2] = [0.93, 0.90];

/// The guide lines for `frame`: vertical then horizontal, each as two end points.
pub fn guide_lines(frame: egui::Rect, composition: Composition) -> Vec<[egui::Pos2; 2]> {
    let mut lines = Vec::new();
    for &f in composition.fractions() {
        let x = frame.left() + frame.width() * f;
        lines.push([egui::pos2(x, frame.top()), egui::pos2(x, frame.bottom())]);
    }
    for &f in composition.fractions() {
        let y = frame.top() + frame.height() * f;
        lines.push([egui::pos2(frame.left(), y), egui::pos2(frame.right(), y)]);
    }
    lines
}

/// `frame` shrunk about its centre to `fraction` of its size (a safe area).
pub fn safe_rect(frame: egui::Rect, fraction: f32) -> egui::Rect {
    egui::Rect::from_center_size(frame.center(), frame.size() * fraction)
}

/// Where an image of `size` pixels is drawn in the viewport `rect`, and whether it is
/// scaled (then egui should sample it smoothly). `fit`: the image has the output's size and
/// is fitted inside the viewport keeping its aspect ([`frame_guide`]); otherwise it fills
/// `rect` (it was rendered at the viewport's pixel size).
pub fn display(
    rect: egui::Rect,
    pixels_per_point: f32,
    size: (u32, u32),
    fit: bool,
) -> (egui::Rect, bool) {
    let shown = if fit {
        frame_guide(rect, size).unwrap_or(rect)
    } else {
        rect
    };
    let px = shown.size() * pixels_per_point;
    let scaled = (px.x - size.0 as f32).abs() > 0.5 || (px.y - size.1 as f32).abs() > 0.5;
    (shown, scaled)
}

/// The output frame inside the viewport `rect`: the largest centred rectangle with the
/// output's aspect. `None` when the aspects match within half a percent (no guide needed).
pub fn frame_guide(rect: egui::Rect, output: (u32, u32)) -> Option<egui::Rect> {
    if rect.width() <= 0.0 || rect.height() <= 0.0 || output.0 == 0 || output.1 == 0 {
        return None;
    }
    let aspect = output.0 as f32 / output.1 as f32;
    let view = rect.width() / rect.height();
    if (aspect / view - 1.0).abs() < 0.005 {
        return None;
    }
    let size = if aspect > view {
        egui::vec2(rect.width(), rect.width() / aspect)
    } else {
        egui::vec2(rect.height() * aspect, rect.height())
    };
    Some(egui::Rect::from_center_size(rect.center(), size))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guides_divide_the_frame() {
        let f = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(300.0, 150.0));
        assert!(guide_lines(f, Composition::Off).is_empty());
        let thirds = guide_lines(f, Composition::Thirds);
        assert_eq!(thirds.len(), 4);
        assert_eq!(thirds[0][0], egui::pos2(110.0, 20.0));
        assert_eq!(thirds[1][1], egui::pos2(210.0, 170.0));
        assert_eq!(thirds[2][0], egui::pos2(10.0, 70.0));
        let golden = guide_lines(f, Composition::Golden);
        assert!((golden[0][0].x - (10.0 + 300.0 * 0.381_966)).abs() < 1e-3);
        assert_eq!(guide_lines(f, Composition::Centre)[0][0].x, 160.0);
        let action = safe_rect(f, SAFE_AREAS[0]);
        assert_eq!(action.center(), f.center());
        assert!((action.width() - 279.0).abs() < 1e-3);
        assert!(
            safe_rect(f, SAFE_AREAS[1]).width() < action.width(),
            "title inside action"
        );
    }

    #[test]
    fn display_fits_output_images_and_flags_scaling() {
        let r = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        // Output 1920×1080 in a 4:3 viewport at 2×: fitted to 800×450 points = 1600×900 px.
        let (shown, scaled) = display(r, 2.0, (1920, 1080), true);
        assert_eq!(shown.size(), egui::vec2(800.0, 450.0));
        assert!(scaled);
        // Exactly the viewport's pixels: 1:1.
        let (shown, scaled) = display(r, 2.0, (1600, 1200), true);
        assert_eq!(shown, r);
        assert!(!scaled);
        // Viewport size: fills the rect at 1:1, but a size clamped by the device is scaled.
        assert_eq!(display(r, 1.0, (800, 600), false), (r, false));
        assert!(display(r, 4.0, (2048, 2048), false).1);
    }

    #[test]
    fn frame_guide_fits_the_output_aspect() {
        let r = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(800.0, 600.0));
        // 16:9 in 4:3: full width, bars above and below.
        let g = frame_guide(r, (1920, 1080)).unwrap();
        assert_eq!(g.width(), 800.0);
        assert_eq!(g.height(), 450.0);
        assert_eq!(g.center(), r.center());
        // Portrait: full height, bars at the sides.
        let g = frame_guide(r, (1080, 1920)).unwrap();
        assert_eq!(g.height(), 600.0);
        assert!((g.width() - 337.5).abs() < 1e-3);
        // Same aspect (within half a percent): no guide.
        assert_eq!(frame_guide(r, (1600, 1200)), None);
        assert_eq!(frame_guide(r, (1602, 1200)), None);
        assert_eq!(frame_guide(egui::Rect::NOTHING, (1920, 1080)), None);
    }

    fn key(x: f32) -> FrameKey {
        let mut scene = Scene::default();
        scene.camera.position.x = x;
        FrameKey {
            scene,
            size: (64, 48),
            world_version: 1,
            clock: FrameClock::animation(0, 30),
            overlay: None,
            shutter: Vec::new(),
        }
    }

    #[test]
    fn playback_shows_the_preview_until_it_stops() {
        let mut s = Scheduler::default();
        s.plan(&key(0.0), false, progress(0), false);
        s.plan(&key(0.0), false, progress(0), false);
        // Playing: each frame has a new clock (and maybe the same camera); the path tracer
        // waits behind the preview, its accumulation untouched.
        for frame in 1..4 {
            let k = FrameKey {
                clock: FrameClock::animation(frame, 30),
                ..key(0.0)
            };
            let p = s.plan(&k, true, progress(2), false);
            assert!(p.render_preview && !p.render_active && !p.reset_active && !p.show_active);
        }
        // Stopped on the last frame played: the key is stable, so the engine resets for
        // that frame at once.
        let k = FrameKey {
            clock: FrameClock::animation(3, 30),
            ..key(0.0)
        };
        let p = s.plan(&k, false, progress(2), false);
        assert!(p.reset_active && p.render_active && p.show_active);
    }

    #[test]
    fn a_new_frame_or_overlay_renders_the_preview_again() {
        let mut s = Scheduler::default();
        assert!(s.plan(&key(0.0), false, None, false).render_preview);
        let k = FrameKey {
            clock: FrameClock::animation(1, 30),
            ..key(0.0)
        };
        assert!(s.plan(&k, false, None, false).render_preview, "scrubbed");
        let k = FrameKey {
            overlay: Some(PathOverlay::default()),
            ..k
        };
        assert!(s.plan(&k, false, None, false).render_preview, "overlay");
        assert!(!s.plan(&k, false, None, false).render_preview);
    }

    #[test]
    fn a_post_change_keeps_the_accumulation_but_renders_the_preview() {
        let mut s = Scheduler::default();
        s.plan(&key(0.0), false, progress(0), false);
        let p = s.plan(&key(0.0), false, progress(0), false);
        assert!(p.render_active && p.reset_active);
        let mut agx = key(0.0);
        agx.scene.post.tonemapper = aktis_scene::Tonemapper::Agx;
        // Progressive engine: no reset, no preview stand-in; it keeps adding samples.
        let p = s.plan(&agx, false, progress(2), false);
        assert!(p.show_active && p.render_active && !p.reset_active, "{p:?}");
        let p = s.plan(&agx, false, progress(4), false);
        assert!(
            p.show_active && !p.render_active,
            "done: only shown (apply_post)"
        );
        // Preview selected: the new look is rendered.
        let mut s = Scheduler::default();
        assert!(s.plan(&key(0.0), false, None, false).render_preview);
        assert!(s.plan(&agx, false, None, false).render_preview);
    }

    fn progress(samples: u32) -> Option<Kind> {
        Some(Kind::Progressive(Progress {
            samples,
            target: 4,
            converged: None,
        }))
    }

    fn warm(frames: u32) -> Option<Kind> {
        Some(Kind::WarmUp(Progress {
            samples: frames,
            target: 3,
            converged: None,
        }))
    }

    #[test]
    fn preview_renders_only_when_the_key_changes() {
        let mut s = Scheduler::default();
        let p = s.plan(&key(0.0), false, None, false);
        assert!(p.render_preview && !p.show_active);
        assert!(!s.plan(&key(0.0), false, None, false).render_preview);
        // Interacting alone doesn't re-render an unchanged preview.
        assert!(!s.plan(&key(0.0), true, None, false).render_preview);
        assert!(s.plan(&key(1.0), true, None, false).render_preview);
        assert!(!wants_redraw(&p, None, false));
    }

    #[test]
    fn one_shot_engine_behaves_like_the_preview() {
        let mut s = Scheduler::default();
        let p = s.plan(&key(0.0), false, Some(Kind::OneShot), false);
        assert_eq!(
            p,
            Plan {
                render_active: true,
                show_active: true,
                ..Plan::default()
            }
        );
        // No preview stand-in while moving: one-shot engines are fast enough to show.
        let p = s.plan(&key(1.0), true, Some(Kind::OneShot), false);
        assert!(p.render_active && p.show_active && !p.render_preview);
        assert!(
            !s.plan(&key(1.0), false, Some(Kind::OneShot), false)
                .render_active
        );
        assert!(!wants_redraw(&p, Some(Kind::OneShot), false));
    }

    #[test]
    fn progressive_engine_waits_for_stable_input_then_accumulates() {
        let mut s = Scheduler::default();
        // First frame: the key is new, so the preview stands in and asks for another frame.
        let p = s.plan(&key(0.0), false, progress(0), false);
        assert!(p.render_preview && !p.show_active && !p.render_active);
        assert!(wants_redraw(&p, progress(0), false));
        // Stable: reset and the first pass.
        let p = s.plan(&key(0.0), false, progress(0), false);
        assert!(p.reset_active && p.render_active && p.show_active && !p.render_preview);
        assert!(wants_redraw(&p, progress(1), false));
        // More passes without reset until the target.
        for n in 1..4 {
            let p = s.plan(&key(0.0), false, progress(n), false);
            assert!(p.render_active && !p.reset_active && p.show_active);
        }
        let p = s.plan(&key(0.0), false, progress(4), false);
        assert!(!p.render_active && p.show_active);
        assert!(!wants_redraw(&p, progress(4), false));
    }

    #[test]
    fn moving_shows_the_preview_and_restarts_afterwards() {
        let mut s = Scheduler::default();
        s.plan(&key(0.0), false, progress(0), false);
        s.plan(&key(0.0), false, progress(0), false);
        // Camera moves: preview only, accumulation untouched.
        for x in [1.0, 2.0, 3.0] {
            let p = s.plan(&key(x), true, progress(2), false);
            assert!(p.render_preview && !p.render_active && !p.reset_active && !p.show_active);
        }
        // Released on the last frame: the key changed once more, so preview again…
        let p = s.plan(&key(3.5), false, progress(2), false);
        assert!(p.render_preview && !p.show_active);
        // …then the engine resets for the new view.
        let p = s.plan(&key(3.5), false, progress(2), false);
        assert!(p.reset_active && p.render_active && p.show_active);
    }

    #[test]
    fn holding_still_while_interacting_keeps_the_preview() {
        // Right button held without moving the mouse: still the preview, rendered once.
        let mut s = Scheduler::default();
        assert!(s.plan(&key(0.0), true, progress(0), false).render_preview);
        let p = s.plan(&key(0.0), true, progress(0), false);
        assert!(!p.render_preview && !p.show_active && !p.render_active);
    }

    #[test]
    fn returning_to_the_same_view_keeps_the_accumulation() {
        let mut s = Scheduler::default();
        s.plan(&key(0.0), false, progress(0), false);
        s.plan(&key(0.0), false, progress(0), false);
        // A brief interaction that ends where it started (e.g. a click without drag).
        s.plan(&key(0.0), true, progress(3), false);
        let p = s.plan(&key(0.0), false, progress(3), false);
        assert!(!p.reset_active && p.render_active && p.show_active);
    }

    #[test]
    fn warm_up_engine_renders_live_then_settles() {
        let mut s = Scheduler::default();
        // New view: reset and render, shown at once (no preview stand-in).
        let p = s.plan(&key(0.0), false, warm(0), false);
        assert!(p.reset_active && p.render_active && p.show_active && !p.render_preview);
        assert!(wants_redraw(&p, warm(1), false));
        // Moving: a frame per change, each resetting the warm-up, still no preview.
        for x in [1.0, 2.0] {
            let p = s.plan(&key(x), true, warm(1), false);
            assert!(p.reset_active && p.render_active && p.show_active && !p.render_preview);
        }
        // Still: keeps rendering without resets until the warm-up is done, then idles.
        for n in 1..3 {
            let p = s.plan(&key(2.0), false, warm(n), false);
            assert!(p.render_active && !p.reset_active && p.show_active);
        }
        let p = s.plan(&key(2.0), false, warm(3), false);
        assert!(!p.render_active && p.show_active);
        assert!(!wants_redraw(&p, warm(3), false));
        // Pausing (a path-tracer control) doesn't stop it.
        let p = s.plan(&key(3.0), false, warm(3), true);
        assert!(p.reset_active && p.render_active && p.show_active);
    }

    #[test]
    fn engine_kind_follows_the_trait() {
        let pack = aktis_sp::ShaderPackEngine::default();
        assert_eq!(
            Kind::of(&pack),
            Kind::WarmUp(Progress {
                samples: 0,
                target: aktis_sp::engine::WARM_UP_FRAMES,
                converged: None,
            })
        );
    }

    #[test]
    fn invalidate_renders_again() {
        let mut s = Scheduler::default();
        s.plan(&key(0.0), false, None, false);
        s.invalidate();
        assert!(s.plan(&key(0.0), false, None, false).render_preview);
    }

    #[test]
    fn paused_engine_keeps_its_image_and_adds_nothing() {
        let mut s = Scheduler::default();
        s.plan(&key(0.0), false, progress(0), false);
        s.plan(&key(0.0), false, progress(0), false);
        // Paused mid-way: shown, not rendered, no redraw requests.
        let p = s.plan(&key(0.0), false, progress(2), true);
        assert_eq!(
            p,
            Plan {
                show_active: true,
                ..Plan::default()
            }
        );
        assert!(!wants_redraw(&p, progress(2), true));
        // Resumed: continues without a reset.
        let p = s.plan(&key(0.0), false, progress(2), false);
        assert!(p.render_active && !p.reset_active && p.show_active);
    }

    #[test]
    fn preview_stops_at_its_samples_until_the_full_render() {
        let mut s = Scheduler {
            preview_spp: Some(2),
            ..Scheduler::default()
        };
        s.plan(&key(0.0), false, progress(0), false);
        assert_eq!(s.sample_limit(), Some(2));
        let p = s.plan(&key(0.0), false, progress(0), false);
        assert!(p.reset_active && p.render_active);
        s.plan(&key(0.0), false, progress(1), false);
        // At the preview's samples: shown, idle.
        let p = s.plan(&key(0.0), false, progress(2), false);
        assert!(p.show_active && !p.render_active);
        assert!(!wants_redraw(&p, s.limited(progress(2)), false));
        // Render: no limit, goes on (no reset) to the target.
        s.start_full();
        assert!(s.is_full() && s.sample_limit().is_none());
        let p = s.plan(&key(0.0), false, progress(2), false);
        assert!(p.render_active && !p.reset_active);
        assert!(wants_redraw(&p, s.limited(progress(3)), false));
        // A post change keeps it.
        let mut agx = key(0.0);
        agx.scene.post.tonemapper = aktis_scene::Tonemapper::Agx;
        s.plan(&agx, false, progress(3), false);
        assert!(s.is_full());
        // Moving ends it: back to the preview's samples for the new view.
        s.plan(&key(1.0), true, progress(3), false);
        assert!(!s.is_full());
        assert_eq!(s.sample_limit(), Some(2));
        // Invalidating (a settings change) ends it too, and keeps the preview's samples.
        s.start_full();
        s.invalidate();
        assert!(!s.is_full());
        assert_eq!(s.preview_spp, Some(2));
    }

    #[test]
    fn full_render_started_while_paused_on_a_moved_view_renders_it() {
        let mut s = Scheduler {
            preview_spp: Some(2),
            ..Scheduler::default()
        };
        s.plan(&key(0.0), false, progress(0), false);
        s.plan(&key(0.0), false, progress(0), false);
        s.plan(&key(1.0), true, progress(2), true);
        s.plan(&key(1.0), false, progress(2), true);
        // Render (which also resumes): reset for the new view and go on to the target.
        s.start_full();
        let p = s.plan(&key(1.0), false, progress(2), false);
        assert!(p.reset_active && p.render_active && p.show_active);
        assert!(s.is_full());
    }

    #[test]
    fn paused_engine_with_a_moved_camera_shows_the_preview() {
        let mut s = Scheduler::default();
        s.plan(&key(0.0), false, progress(0), false);
        s.plan(&key(0.0), false, progress(0), false);
        s.plan(&key(1.0), true, progress(2), true);
        // Stable again but still paused: the old image belongs to another view.
        let p = s.plan(&key(1.0), false, progress(2), true);
        assert!(!p.show_active && !p.render_active && !p.reset_active);
        assert!(!wants_redraw(&p, progress(2), true));
        // Resumed: reset and render the new view.
        let p = s.plan(&key(1.0), false, progress(2), false);
        assert!(p.reset_active && p.render_active && p.show_active);
    }
}
