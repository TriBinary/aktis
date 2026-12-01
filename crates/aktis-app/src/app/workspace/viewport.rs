//! The viewport: engines drawn at the canvas times the Preview scale, overlays, frame guide,
//! composition guides and safe areas, Key camera.

use super::*;

impl AktisApp {
    /// The viewport while a job holds the engines: its frame, fitted, and its progress. The
    /// camera can't be flown.
    pub(in crate::app) fn job_viewport_ui(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        ui.allocate_rect(rect, egui::Sense::hover());
        let Some(job) = &self.session.job else { return };
        let engines = JobEngines {
            preview: &mut self.session.preview,
            pt: &mut self.session.path_tracer,
            sp: &mut self.session.shader_packs.engine,
        };
        if let Some(out) = engines.output(job.spec().engine) {
            let size = out.size;
            let (image_rect, smooth) =
                crate::viewport::display(rect, ui.ctx().pixels_per_point(), size, true);
            let id = self
                .session
                .viewport
                .show_output(&self.session.render_state, out, smooth);
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            ui.painter().image(id, image_rect, uv, egui::Color32::WHITE);
            paint_frame_guide(ui.painter(), rect, size);
        }
        let mut text = format!(
            "Render job · {} · frame {} / {}",
            job.status().label(),
            (job.done() + 1).min(job.total()),
            job.total()
        );
        if let Some(p) = self
            .session
            .path_tracer
            .progress()
            .filter(|_| job.spec().engine == EngineChoice::PathTracer)
        {
            text.push_str(&format!(" · {} / {} spp", p.samples, p.target));
        }
        overlay_text(
            &ui.painter_at(rect),
            rect.left_top() + egui::vec2(8.0, 8.0),
            egui::Align2::LEFT_TOP,
            &text,
            egui::Color32::WHITE,
        );
    }
    pub(in crate::app) fn viewport_ui(&mut self, ui: &mut egui::Ui) {
        if self.engines_busy() {
            return self.job_viewport_ui(ui);
        }
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        let ctx = ui.ctx().clone();

        // Input → camera.
        let (keys, raw_dt, scroll) = ui.input(|i| {
            (
                MoveKeys::from_input(i),
                i.unstable_dt,
                i.smooth_scroll_delta.y,
            )
        });
        let dt = raw_dt.min(0.1);
        let keys = if ctx.egui_wants_keyboard_input() {
            MoveKeys::default()
        } else {
            keys
        };
        let looking = self.mouse_look(&ctx, &response);
        if response.hovered() && scroll != 0.0 {
            self.fly.scroll(scroll);
        }
        let moving = keys.any();
        if moving {
            self.fly_camera(|fly, camera| fly.step(camera, keys, dt));
        }
        // Playback counts as camera movement (the path tracer waits behind the preview).
        let active = moving || looking || self.playback.is_playing();
        self.frame_rate.update(active, dt);
        if active {
            ctx.request_repaint();
        }

        // Render and show.
        let max_dim = self.session.gpu.device.limits().max_texture_dimension_2d;
        let size = self.canvas.preview_size(self.preview_scale, max_dim);
        let (image_rect, smooth) =
            crate::viewport::display(rect, ctx.pixels_per_point(), size, true);
        let shown_scene = self.shown_scene();
        let exposure = shown_scene.camera.exposure;
        let overlay = self.path_overlay();
        self.session.preview.set_overlay(overlay.clone());
        let engines = Engines {
            preview: &mut self.session.preview,
            active: match self.engine {
                EngineChoice::Preview => None,
                EngineChoice::PathTracer => {
                    Some(&mut self.session.path_tracer as &mut dyn RenderEngine)
                }
                // The preview stands in until the pack is built.
                EngineChoice::ShaderPack if self.session.shader_packs.engine.is_ready() => {
                    Some(&mut self.session.shader_packs.engine as &mut dyn RenderEngine)
                }
                EngineChoice::ShaderPack => None,
            },
            paused: self.pt_paused,
        };
        let mut shown_source = Source::Preview;
        let mut shown_progress = None;
        let mut shown_warm_up = None;
        let key = FrameKey {
            scene: shown_scene,
            size,
            world_version: self.session.world_version,
            clock: playback::clock(&self.timeline, self.playhead),
            overlay,
        };
        match self.session.viewport.render(
            &self.session.render_state,
            &self.session.gpu,
            engines,
            key,
            active,
            smooth,
        ) {
            Ok(shown) => {
                shown_source = shown.source;
                shown_progress = shown.progress;
                shown_warm_up = shown.warm_up;
                if self.engine == EngineChoice::PathTracer {
                    self.pt_clock
                        .update(shown.progress, std::time::Duration::from_secs_f32(raw_dt));
                }
                if let Some(id) = shown.texture {
                    let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                    ui.painter().image(id, image_rect, uv, egui::Color32::WHITE);
                    paint_frame_guide(ui.painter(), rect, size);
                    paint_guides(
                        ui.painter(),
                        image_rect,
                        self.guides,
                        self.mode == ProjectMode::Video,
                    );
                }
                if shown.wants_redraw {
                    ctx.request_repaint();
                }
                let denoise_active = self.engine == EngineChoice::PathTracer
                    && self.session.path_tracer.settings.view == PtView::Path;
                if self.session.denoising.frame(
                    &self.session.gpu,
                    &mut self.session.path_tracer,
                    &self.denoise_settings,
                    exposure,
                    denoise_active,
                ) {
                    ctx.request_repaint_after(std::time::Duration::from_millis(30));
                }
            }
            Err(e) => {
                log::error!("render failed: {e}");
                self.error = Some(format!("Render failed: {e}"));
            }
        }

        // Overlays.
        let painter = ui.painter_at(rect);
        overlay_text(
            &painter,
            rect.left_top() + egui::vec2(8.0, 8.0),
            egui::Align2::LEFT_TOP,
            &format!(
                "{}  ·  {}  ·  speed {:.1} blocks/s",
                self.frame_rate.label(),
                match (shown_source, shown_progress) {
                    (Source::Active, _) if self.engine == EngineChoice::ShaderPack => {
                        let mut s = format!(
                            "{} · {}",
                            self.session.shader_packs.engine.name(),
                            self.session.shader_packs.built_name().unwrap_or_default()
                        );
                        if let Some(w) = shown_warm_up.filter(|w| !w.is_done()) {
                            s.push_str(&format!(" · warming up {} / {}", w.samples, w.target));
                        }
                        s
                    }
                    (Source::Active, Some(p)) if p.target > 1 => format!(
                        "{} {} / {} spp{}{}",
                        self.session.path_tracer.name(),
                        p.samples,
                        p.target,
                        if self.pt_paused { " (paused)" } else { "" },
                        if self.session.path_tracer.showing_denoised() {
                            " · denoised"
                        } else {
                            ""
                        }
                    ),
                    (Source::Active, _) => self.session.path_tracer.name().to_owned(),
                    (Source::Preview, _) => self.session.preview.name().to_owned(),
                },
                self.fly.speed
            ),
            egui::Color32::WHITE,
        );
        let message = if let Some(e) = &self.error {
            Some((e.clone(), egui::Color32::from_rgb(255, 120, 120)))
        } else if let Some(pending) = &self.session.load {
            let text = match pending.task.stage() {
                LoadStage::Chunks(done, total) => format!("Loading chunks {done} / {total}…"),
                LoadStage::FarTerrain(done, total) => {
                    format!("Loading far terrain {done} / {total}…")
                }
                LoadStage::Assets => "Loading block models and textures…".to_owned(),
                LoadStage::Meshing => "Building meshes…".to_owned(),
                LoadStage::Grid => "Preparing the path tracer…".to_owned(),
            };
            Some((text, egui::Color32::WHITE))
        } else if self.session.mesh_task.is_some() {
            Some((
                "Building the world's geometry for this engine…".to_owned(),
                egui::Color32::WHITE,
            ))
        } else if self.engine == EngineChoice::ShaderPack
            && !self.session.shader_packs.engine.is_ready()
        {
            match self.session.shader_packs.status() {
                shader_pack::Status::Working(..) | shader_pack::Status::Ready { .. } => {
                    let name = self
                        .chosen_shader_pack()
                        .map(|p| crate::packs::pack_name(&p))
                        .unwrap_or_default();
                    Some((format!("Preparing {name}…"), egui::Color32::WHITE))
                }
                shader_pack::Status::NoPack => Some((
                    "Choose a shader pack on the Inspector's Render tab.".to_owned(),
                    egui::Color32::WHITE,
                )),
                shader_pack::Status::Failed(_) => Some((
                    "The shader pack couldn't be built; see the Inspector's Render tab.".to_owned(),
                    egui::Color32::from_rgb(255, 120, 120),
                )),
            }
        } else if self.session.world.is_none() {
            Some((
                "Choose a Minecraft instance and a world in the Project panel, then press Load."
                    .to_owned(),
                egui::Color32::WHITE,
            ))
        } else {
            None
        };
        if let Some((text, color)) = message {
            overlay_text(
                &painter,
                rect.center(),
                egui::Align2::CENTER_CENTER,
                &text,
                color,
            );
        }
        self.key_camera_ui(ui, rect);
    }
    /// "Camera not keyed" with a Key camera button, while the fly camera has moved values
    /// the timeline animates.
    pub(in crate::app) fn key_camera_ui(&mut self, ui: &mut egui::Ui, viewport: egui::Rect) {
        if self.camera_override.is_empty() {
            return;
        }
        let area = egui::Rect::from_center_size(
            viewport.center_top() + egui::vec2(0.0, 52.0),
            egui::vec2(300.0, 34.0),
        );
        let mut clicked = false;
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(area)
                .layout(egui::Layout::top_down(egui::Align::Center)),
            |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Camera not keyed");
                        clicked = ui
                            .button("Key camera")
                            .on_hover_text(
                                "Sets keys for the camera's position, yaw and pitch at the \
                                 playhead (position only with Look at). Moving the playhead \
                                 puts the camera back on the timeline instead.",
                            )
                            .clicked();
                    });
                });
            },
        );
        if clicked {
            let camera = self.shown_scene().camera;
            animate::key_camera(
                &mut self.timeline,
                &mut self.camera_override,
                &camera,
                self.playhead,
            );
        }
    }
}

/// Draws `text` on a dark translucent box anchored at `pos`.
/// Darkens the viewport outside the output frame and outlines it (screen only; never in
/// saved images).
/// Composition lines and (Video) safe areas over the canvas `frame`.
pub(in crate::app) fn paint_guides(
    painter: &egui::Painter,
    frame: egui::Rect,
    guides: Guides,
    video: bool,
) {
    let line = egui::Stroke::new(1.0, egui::Color32::from_white_alpha(110));
    for [a, b] in crate::viewport::guide_lines(frame, guides.composition) {
        painter.line_segment([a, b], line);
    }
    if video && guides.safe_areas {
        let safe = egui::Stroke::new(
            1.0,
            egui::Color32::from_rgba_unmultiplied(255, 220, 120, 120),
        );
        for fraction in crate::viewport::SAFE_AREAS {
            painter.rect_stroke(
                crate::viewport::safe_rect(frame, fraction),
                0.0,
                safe,
                egui::StrokeKind::Inside,
            );
        }
    }
}

pub(in crate::app) fn paint_frame_guide(
    painter: &egui::Painter,
    rect: egui::Rect,
    output: (u32, u32),
) {
    let Some(frame) = frame_guide(rect, output) else {
        return;
    };
    let shade = egui::Color32::from_black_alpha(140);
    for bar in [
        egui::Rect::from_min_max(rect.min, egui::pos2(rect.max.x, frame.min.y)),
        egui::Rect::from_min_max(egui::pos2(rect.min.x, frame.max.y), rect.max),
        egui::Rect::from_min_max(
            egui::pos2(rect.min.x, frame.min.y),
            egui::pos2(frame.min.x, frame.max.y),
        ),
        egui::Rect::from_min_max(
            egui::pos2(frame.max.x, frame.min.y),
            egui::pos2(rect.max.x, frame.max.y),
        ),
    ] {
        if bar.width() > 0.0 && bar.height() > 0.0 {
            painter.rect_filled(bar, 0.0, shade);
        }
    }
    painter.rect_stroke(
        frame,
        0.0,
        egui::Stroke::new(1.0, egui::Color32::from_white_alpha(90)),
        egui::StrokeKind::Inside,
    );
}

pub(in crate::app) fn overlay_text(
    painter: &egui::Painter,
    pos: egui::Pos2,
    anchor: egui::Align2,
    text: &str,
    color: egui::Color32,
) {
    let galley = painter.layout_no_wrap(text.to_owned(), egui::FontId::proportional(14.0), color);
    let rect = anchor.anchor_size(pos, galley.size());
    painter.rect_filled(rect.expand(4.0), 4.0, egui::Color32::from_black_alpha(160));
    painter.galley(rect.min, galley, color);
}
