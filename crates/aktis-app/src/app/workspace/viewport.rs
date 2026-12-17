//! The viewport: engines drawn at the canvas times the Preview scale, overlays, frame guide,
//! composition guides and safe areas, Key camera.

use super::*;
use crate::strings::{fill, tr};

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
        let transparent = job.spec().scene.sky.transparent;
        if let Some(overview) = job.overview() {
            // A tiled render (M15 task 9): the whole image, the tiles done so far, and the
            // tile being rendered live on top.
            let size = overview.image;
            let (image_rect, smooth) =
                crate::viewport::display(rect, ui.ctx().pixels_per_point(), size, true);
            if transparent {
                paint_checkerboard(ui.painter(), image_rect);
            }
            if self.job_overview.as_ref().map(|(v, _)| *v) != Some(overview.version) {
                let picture = egui::ColorImage::from_rgba_unmultiplied(
                    [overview.size.0 as usize, overview.size.1 as usize],
                    &overview.rgba,
                );
                let options = egui::TextureOptions::LINEAR;
                match &mut self.job_overview {
                    Some((v, handle)) => {
                        handle.set(picture, options);
                        *v = overview.version;
                    }
                    None => {
                        let handle = ui.ctx().load_texture("aktis tiles", picture, options);
                        self.job_overview = Some((overview.version, handle));
                    }
                }
            }
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            if let Some((_, handle)) = &self.job_overview {
                ui.painter()
                    .image(handle.id(), image_rect, uv, egui::Color32::WHITE);
            }
            if let (Some(tile), Some(out)) = (job.current_tile(), engines.output(job.spec().engine))
            {
                // The live tile's core, where it sits in the image.
                let at = |x: u32, y: u32| {
                    image_rect.min
                        + egui::vec2(
                            x as f32 / size.0 as f32 * image_rect.width(),
                            y as f32 / size.1 as f32 * image_rect.height(),
                        )
                };
                let (c, r) = (tile.core, tile.render);
                let dest =
                    egui::Rect::from_min_max(at(c.x, c.y), at(c.x + c.width, c.y + c.height));
                let local = |v: u32, from: u32, n: u32| (v - from) as f32 / n as f32;
                let tile_uv = egui::Rect::from_min_max(
                    egui::pos2(local(c.x, r.x, r.width), local(c.y, r.y, r.height)),
                    egui::pos2(
                        local(c.x + c.width, r.x, r.width),
                        local(c.y + c.height, r.y, r.height),
                    ),
                );
                let id = self
                    .session
                    .viewport
                    .show_output(&self.session.render_state, out, smooth);
                ui.painter().image(id, dest, tile_uv, egui::Color32::WHITE);
                ui.painter().rect_stroke(
                    dest,
                    0.0,
                    egui::Stroke::new(1.0, theme::LINE_STRONG),
                    egui::StrokeKind::Outside,
                );
            }
            paint_frame_guide(ui.painter(), rect, size);
        } else if let Some(out) = engines.output(job.spec().engine) {
            let size = out.size;
            let (image_rect, smooth) =
                crate::viewport::display(rect, ui.ctx().pixels_per_point(), size, true);
            if transparent {
                paint_checkerboard(ui.painter(), image_rect);
            }
            let id = self
                .session
                .viewport
                .show_output(&self.session.render_state, out, smooth);
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            ui.painter().image(id, image_rect, uv, egui::Color32::WHITE);
            paint_frame_guide(ui.painter(), rect, size);
        }
        let mut text = fill(
            tr().render_job_frame,
            &[
                ("status", &job.status().label()),
                ("frame", &((job.done() + 1).min(job.total()))),
                ("total", &job.total()),
            ],
        );
        if let Some(p) = self
            .session
            .path_tracer
            .progress()
            .filter(|_| job.spec().engine == EngineChoice::PathTracer)
        {
            if let Some((tile, count)) = job.tile_progress() {
                text.push_str(&fill(tr().sp_tile, &[("tile", &tile), ("count", &count)]));
            }
            text.push_str(&fill(
                tr().sp_spp_3,
                &[("samples", &p.samples), ("target", &p.target)],
            ));
            if let Some(c) = p.converged {
                text.push_str(&format!(" · {}", crate::pt_panel::done_text(c)));
            }
        }
        overlay_text(
            &ui.painter_at(rect),
            rect.left_top() + egui::vec2(8.0, 8.0),
            egui::Align2::LEFT_TOP,
            &text,
            egui::Color32::WHITE,
        );
    }
    /// The middle of the workspace: the viewport or the chunk map (M18), with the Viewport |
    /// Map switch in its top-right corner. A job's frame always shows the viewport.
    pub(in crate::app) fn view_area_ui(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        let busy = self.engines_busy();
        // A structure has no map (M18 task 4).
        let structure = self.project.settings.structure.is_some();
        if structure {
            self.view_area = ViewArea::Viewport;
        }
        if self.view_area == ViewArea::Map && !busy {
            self.map_ui(ui);
        } else {
            self.viewport_ui(ui);
        }
        if busy || structure {
            return;
        }
        let strip = egui::Rect::from_min_max(
            rect.left_top() + egui::vec2(8.0, 8.0),
            rect.right_top() + egui::vec2(-8.0, 36.0),
        );
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(strip)
                .layout(egui::Layout::right_to_left(egui::Align::Min)),
            |ui| {
                theme::segmented(
                    ui,
                    &mut self.view_area,
                    &[
                        (ViewArea::Viewport, tr().viewport),
                        (ViewArea::Map, tr().map),
                    ],
                );
                if self.view_area == ViewArea::Map {
                    ui.add_space(8.0);
                    // Radius | Chunks: a chunk set starts as the radius square and ends with
                    // Radius (or Clear in the Project panel), M18 task 2.
                    let sel = &mut self.project.settings.selection;
                    let mut chunks = sel.chunks.is_some();
                    let changed = theme::segmented(
                        ui,
                        &mut chunks,
                        &[(false, tr().radius), (true, tr().chunks)],
                    );
                    if changed {
                        let spawn = self.map.spawn().unwrap_or_default();
                        sel.chunks = chunks.then(|| {
                            aktis_world::ChunkSet::square(sel.center_chunk(spawn), sel.radius)
                        });
                    }
                    ui.add_space(8.0);
                    theme::segmented(
                        ui,
                        &mut self.map.layer,
                        &[
                            (aktis_render::map::MapLayer::Surface, tr().surface),
                            (aktis_render::map::MapLayer::Biomes, tr().biomes),
                        ],
                    );
                }
            },
        );
    }

    /// The chunk map of the Project panel's save, with its area outlined.
    fn map_ui(&mut self, ui: &mut egui::Ui) {
        let settings = &self.project.settings;
        let request = settings.request(self.project.instances());
        let source = request.as_ref().map(|r| crate::map_view::MapSource {
            world: r.world.clone(),
            jar: r.jar.clone(),
            packs: r.packs.clone(),
            mods: r.mods.clone(),
        });
        let camera = self.shown_scene().camera;
        let camera = (camera.position, camera.forward());
        self.map
            .ui(ui, source, &mut self.project.settings.selection, camera);
    }

    pub(in crate::app) fn viewport_ui(&mut self, ui: &mut egui::Ui) {
        self.sync_aperture_mask();
        self.sync_sky_map();
        if self.engines_busy() {
            return self.job_viewport_ui(ui);
        }
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        let ctx = ui.ctx().clone();

        // The image's place in the viewport (input needs it for the cursor).
        let max_dim = self.session.gpu.device.limits().max_texture_dimension_2d;
        let size = self.canvas.preview_size(self.preview_scale, max_dim);
        let (image_rect, smooth) =
            crate::viewport::display(rect, ctx.pixels_per_point(), size, true);

        // Input → camera. An orthographic camera gets map controls (`fly.rs`).
        let (keys, raw_dt, scroll, hover, view_key) = ui.input(|i| {
            (
                MoveKeys::from_input(i),
                i.unstable_dt,
                i.smooth_scroll_delta.y,
                i.pointer.hover_pos(),
                ViewKey::from_input(i),
            )
        });
        let dt = raw_dt.min(0.1);
        let typing = ctx.egui_wants_keyboard_input();
        let keys = if typing { MoveKeys::default() } else { keys };
        let camera = self.shown_scene().camera;
        let ortho = camera.projection == Projection::Orthographic;
        let looking = self.mouse_look(&ctx, &response, ortho);
        if response.hovered() && scroll != 0.0 {
            let zoom_keyed = self
                .timeline
                .track(Property::CameraOrthoHeight)
                .is_some_and(|t| t.enabled);
            match hover {
                Some(cursor) if ortho && !zoom_keyed => {
                    let window = image_window(cursor, image_rect, size, &camera);
                    self.fly_camera(|_, c| FlyCamera::zoom_ortho(c, scroll, window));
                }
                _ => self.fly.scroll(scroll),
            }
        }
        let panning = ortho && response.dragged_by(egui::PointerButton::Middle);
        if panning {
            let delta = response.drag_delta();
            let height = image_rect.height();
            self.fly_camera(|_, c| FlyCamera::pan_ortho(c, delta, height));
        }
        let moving = keys.any();
        if moving {
            self.fly_camera(|fly, camera| {
                if camera.projection == Projection::Orthographic {
                    FlyCamera::step_ortho(camera, keys, dt);
                } else {
                    fly.step(camera, keys, dt);
                }
            });
        }
        if let Some(view_key) = view_key.filter(|_| !typing) {
            self.view_key(view_key, size);
        }
        // Playback counts as camera movement (the path tracer waits behind the preview).
        let active = moving || looking || panning || self.playback.is_playing();
        self.frame_rate.update(active, dt);
        if active {
            ctx.request_repaint();
        }

        // Render and show.
        let shown_scene = self.shown_scene();
        let look = Look::of(&shown_scene);
        let transparent = shown_scene.sky.transparent;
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
            preview_spp: Some(self.pt_preview_spp),
        };
        let mut shown_source = Source::Preview;
        let mut shown_progress = None;
        let mut shown_full = true;
        let mut shown_warm_up = None;
        let key = FrameKey {
            scene: shown_scene,
            size,
            world_version: self.session.world_version,
            clock: playback::clock(&self.timeline, self.playhead),
            overlay,
            // Motion blur shows in the viewport as it will render: Video, path tracer.
            shutter: if self.mode == ProjectMode::Video && self.engine == EngineChoice::PathTracer {
                let frame = self.timeline.frame_at(self.playhead);
                playback::shutter(
                    &self.timeline,
                    &self.scene,
                    frame,
                    self.output.shutter_angle,
                )
            } else {
                Vec::new()
            },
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
                shown_full = shown.full;
                if self.engine == EngineChoice::PathTracer {
                    self.pt_clock.update(
                        shown.progress,
                        shown.rendered_active,
                        std::time::Duration::from_secs_f32(raw_dt),
                    );
                }
                if let Some(id) = shown.texture {
                    let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                    if transparent {
                        paint_checkerboard(ui.painter(), image_rect);
                    }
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
                    look,
                    denoise_active,
                ) {
                    ctx.request_repaint_after(std::time::Duration::from_millis(30));
                }
            }
            Err(e) => {
                log::error!("render failed: {e}");
                self.error = Some(fill(tr().render_failed, &[("e", &e)]));
            }
        }

        self.focus_pick_ui(ui, &response, image_rect, size);
        self.inspect_pick_ui(ui, &response, image_rect, size);
        self.prop_place_ui(ui, &response, image_rect, size);
        self.gizmo_ui(ui, &response, image_rect, size);

        // Overlays.
        let painter = ui.painter_at(rect);
        overlay_text(
            &painter,
            rect.left_top() + egui::vec2(8.0, 8.0),
            egui::Align2::LEFT_TOP,
            &format!(
                "{} · {} · {:.1} b/s",
                self.frame_rate.label(),
                match (shown_source, shown_progress) {
                    (Source::Active, _) if self.engine == EngineChoice::ShaderPack => {
                        let mut s = format!(
                            "{} · {}",
                            self.session.shader_packs.engine.name(),
                            self.session.shader_packs.built_name().unwrap_or_default()
                        );
                        if let Some(w) = shown_warm_up.filter(|w| !w.is_done()) {
                            s.push_str(&fill(
                                tr().sp_warm_up,
                                &[("samples", &w.samples), ("target", &w.target)],
                            ));
                        }
                        s
                    }
                    (Source::Active, Some(p)) if p.target > 1 => fill(
                        tr().engine_samples_spp,
                        &[
                            (
                                "engine",
                                &if shown_full || self.pt_preview_spp >= p.target {
                                    self.session.path_tracer.name().to_owned()
                                } else {
                                    format!(
                                        "{} · {}",
                                        self.session.path_tracer.name(),
                                        tr().preview
                                    )
                                },
                            ),
                            ("samples", &p.samples),
                            (
                                "target",
                                &if shown_full {
                                    p.target
                                } else {
                                    p.target.min(self.pt_preview_spp)
                                },
                            ),
                            (
                                "done",
                                &(p.converged
                                    .map(|c| format!(" · {}", crate::pt_panel::done_text(c)))
                                    .unwrap_or_default())
                            ),
                            (
                                "paused",
                                &(if self.pt_paused { tr().sp_paused } else { "" })
                            ),
                            (
                                "denoised",
                                &(if self.session.path_tracer.showing_denoised() {
                                    tr().sp_denoised
                                } else {
                                    ""
                                })
                            )
                        ]
                    ),
                    (Source::Active, _) => self.session.path_tracer.name().to_owned(),
                    (Source::Preview, _) => self.session.preview.name().to_owned(),
                },
                if ortho {
                    FlyCamera::ortho_speed(&camera)
                } else {
                    self.fly.speed
                }
            ),
            egui::Color32::WHITE,
        );
        let message = if let Some(e) = &self.error {
            Some((e.clone(), theme::ERROR))
        } else if let Some(pending) = &self.session.load {
            let text = match pending.task.stage() {
                LoadStage::Chunks(done, total) => {
                    fill(tr().chunks_3, &[("done", &done), ("total", &total)])
                }
                LoadStage::FarTerrain(done, total) => {
                    fill(tr().far_terrain, &[("done", &done), ("total", &total)])
                }
                LoadStage::Assets => tr().models_and_textures.to_owned(),
                LoadStage::Meshing => tr().meshing.to_owned(),
                LoadStage::Grid => tr().path_tracer.to_owned(),
            };
            Some((text, theme::INK))
        } else if self.session.mesh_task.is_some() {
            Some((tr().building_geometry.to_owned(), theme::INK))
        } else if self.engine == EngineChoice::ShaderPack
            && !self.session.shader_packs.engine.is_ready()
        {
            match self.session.shader_packs.status() {
                shader_pack::Status::Working(..) | shader_pack::Status::Ready { .. } => {
                    let name = self
                        .chosen_shader_pack()
                        .map(|p| crate::packs::pack_name(&p))
                        .unwrap_or_default();
                    Some((fill(tr().preparing_2, &[("name", &name)]), theme::INK))
                }
                shader_pack::Status::NoPack => Some((tr().no_shader_pack.to_owned(), theme::DIM)),
                shader_pack::Status::Failed(_) => {
                    Some((tr().shader_pack_failed_see_render.to_owned(), theme::ERROR))
                }
            }
        } else if self.session.world.is_none() {
            Some((tr().no_world.to_owned(), theme::DIM))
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
        self.view_tools_ui(ui, rect, size);
        self.inspected_ui(ui, rect);
    }

    /// The viewport's top-right corner, under the Viewport / Map switch: the Frame button
    /// (as F) once a world is loaded, and for an orthographic camera a compass pointing
    /// north on the image.
    fn view_tools_ui(&mut self, ui: &mut egui::Ui, viewport: egui::Rect, size: (u32, u32)) {
        let camera = self.shown_scene().camera;
        // Under the Viewport / Map switch.
        let corner = viewport.right_top() + egui::vec2(-8.0, 44.0);
        let mut below = corner.y;
        if self.session.world.is_some() {
            let area = egui::Rect::from_min_max(
                corner - egui::vec2(120.0, 0.0),
                corner + egui::vec2(0.0, 28.0),
            );
            let mut clicked = false;
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(area)
                    .layout(egui::Layout::right_to_left(egui::Align::TOP)),
                |ui| {
                    clicked = ui
                        .small_button(tr().frame_view)
                        .on_hover_text(tr().frame_the_loaded_area_f)
                        .clicked();
                },
            );
            if clicked {
                self.view_key(ViewKey::Frame, size);
            }
            below += 32.0;
        }
        if camera.projection == Projection::Orthographic {
            let centre = egui::pos2(corner.x - 36.0, below + 30.0);
            paint_compass(&ui.painter_at(viewport), centre, &camera);
        }
    }
    /// Click to focus (M11 task 2): while the Camera tab's Pick is on, a click on the image
    /// sets the focus distance from the block under it (keyed when its stopwatch is on);
    /// Esc cancels, and a click on the sky changes nothing.
    fn focus_pick_ui(
        &mut self,
        ui: &mut egui::Ui,
        response: &egui::Response,
        image_rect: egui::Rect,
        size: (u32, u32),
    ) {
        if !self.focus_pick {
            return;
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.focus_pick = false;
            return;
        }
        let over_image = response.hover_pos().is_some_and(|p| image_rect.contains(p));
        if over_image {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        overlay_text(
            &ui.painter_at(response.rect),
            response.rect.center_bottom() - egui::vec2(0.0, 12.0),
            egui::Align2::CENTER_BOTTOM,
            tr().click_to_focus,
            egui::Color32::WHITE,
        );
        let Some(pos) = response
            .clicked()
            .then(|| response.interact_pointer_pos())
            .flatten()
            .filter(|p| image_rect.contains(*p))
        else {
            return;
        };
        let Some(w) = &self.session.world else {
            return;
        };
        let rel = (pos - image_rect.min) / image_rect.size();
        let pixel = glam::Vec2::new(rel.x * size.0 as f32, rel.y * size.1 as f32);
        let before = self.shown_scene();
        let Some(d) = crate::focus::pick_focus(&w.blocks.grid, &before.camera, size, pixel) else {
            return;
        };
        let mut after = before.clone();
        after.camera.focus_distance = d;
        animate::route_edit(
            &mut self.timeline,
            &mut self.scene,
            &before,
            &after,
            self.playhead,
        );
        self.focus_pick = false;
    }
    /// Inspect (M21 task 5): while Materials › Inspect is on, a click on the image shows the
    /// block under it; Esc cancels, a click on the sky keeps picking.
    fn inspect_pick_ui(
        &mut self,
        ui: &mut egui::Ui,
        response: &egui::Response,
        image_rect: egui::Rect,
        size: (u32, u32),
    ) {
        if !self.inspect_pick {
            return;
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.inspect_pick = false;
            return;
        }
        if response.hover_pos().is_some_and(|p| image_rect.contains(p)) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        overlay_text(
            &ui.painter_at(response.rect),
            response.rect.center_bottom() - egui::vec2(0.0, 12.0),
            egui::Align2::CENTER_BOTTOM,
            tr().click_a_block,
            egui::Color32::WHITE,
        );
        let Some(pos) = response
            .clicked()
            .then(|| response.interact_pointer_pos())
            .flatten()
            .filter(|p| image_rect.contains(*p))
        else {
            return;
        };
        let Some(w) = &self.session.world else {
            return;
        };
        let rel = (pos - image_rect.min) / image_rect.size();
        let pixel = glam::Vec2::new(rel.x * size.0 as f32, rel.y * size.1 as f32);
        let camera = self.shown_scene().camera;
        if let Some(block) = crate::inspect::pick_block(&w.blocks.grid, &camera, size, pixel) {
            self.inspected = Some(crate::inspect::info(&w.blocks.grid, block));
            self.inspect_pick = false;
        }
    }

    /// The inspected block's card (bottom left of the viewport): id, position, properties,
    /// biome and material, with Edit material and Close.
    fn inspected_ui(&mut self, ui: &mut egui::Ui, viewport: egui::Rect) {
        let Some(info) = self.inspected.clone() else {
            return;
        };
        let tags = self.session.world.as_ref().map(|w| Arc::clone(&w.tags));
        let shown = self.shown_scene();
        let material = tags
            .as_deref()
            .and_then(|t| crate::inspect::override_for(&info.name, &shown.materials, t));
        let area = egui::Rect::from_min_size(
            viewport.left_bottom() + egui::vec2(12.0, -200.0),
            egui::vec2(280.0, 188.0),
        );
        let (mut edit_material, mut close) = (false, false);
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(area)
                .layout(egui::Layout::bottom_up(egui::Align::Min)),
            |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_max_width(260.0);
                    ui.horizontal(|ui| {
                        ui.label(theme::strong(&info.name));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            close = ui.small_button("✕").on_hover_text(tr().close).clicked();
                        });
                    });
                    let p = info.position;
                    ui.label(theme::num(format!("{}, {}, {}", p.x, p.y, p.z)).color(theme::DIM));
                    for (k, v) in &info.properties {
                        theme::row(ui, k, |ui| ui.label(theme::num(v)));
                    }
                    theme::row(ui, tr().biome, |ui| {
                        ui.label(
                            info.biome
                                .as_deref()
                                .map_or(tr().none.to_owned(), crate::map_view::biome_label),
                        )
                    });
                    theme::row(ui, tr().material, |ui| {
                        ui.label(material.map_or(tr().none.to_owned(), |i| {
                            shown.materials[i].target.to_string()
                        }))
                    });
                    edit_material = ui
                        .add_enabled(tags.is_some(), egui::Button::new(tr().edit_material))
                        .clicked();
                });
            },
        );
        if close {
            self.inspected = None;
        }
        if edit_material && let Some(tags) = tags {
            let mut after = shown.clone();
            let Some(i) = crate::inspect::edit_target(&info.name, &mut after.materials, &tags)
            else {
                self.project_notes
                    .push((false, tr().material_overrides_are_full.to_owned()));
                return;
            };
            if after.materials != shown.materials {
                animate::route_edit(
                    &mut self.timeline,
                    &mut self.scene,
                    &shown,
                    &after,
                    self.playhead,
                );
            }
            self.inspector_tab = super::InspectorTab::Materials;
            self.materials_state.select(i);
        }
    }

    /// Props › Place (M17 task 4): while on, a click on the image stands the prop on top of
    /// the block under it (keyed when its position track is on); Esc cancels, the sky
    /// changes nothing.
    fn prop_place_ui(
        &mut self,
        ui: &mut egui::Ui,
        response: &egui::Response,
        image_rect: egui::Rect,
        size: (u32, u32),
    ) {
        let Some(name) = self.props_state.place.clone() else {
            return;
        };
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.props_state.place = None;
            return;
        }
        if response.hover_pos().is_some_and(|p| image_rect.contains(p)) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        overlay_text(
            &ui.painter_at(response.rect),
            response.rect.center_bottom() - egui::vec2(0.0, 12.0),
            egui::Align2::CENTER_BOTTOM,
            &fill(tr().click_to_place, &[("name", &name)]),
            egui::Color32::WHITE,
        );
        let Some(pos) = response
            .clicked()
            .then(|| response.interact_pointer_pos())
            .flatten()
            .filter(|p| image_rect.contains(*p))
        else {
            return;
        };
        let Some(w) = &self.session.world else {
            return;
        };
        let rel = (pos - image_rect.min) / image_rect.size();
        let pixel = glam::Vec2::new(rel.x * size.0 as f32, rel.y * size.1 as f32);
        let before = self.shown_scene();
        let Some(at) = crate::focus::pick_place(&w.blocks.grid, &before.camera, size, pixel) else {
            return;
        };
        let mut after = before.clone();
        let Some(p) = after.props.iter_mut().find(|p| p.name == name) else {
            self.props_state.place = None;
            return;
        };
        p.position = at;
        animate::route_edit(
            &mut self.timeline,
            &mut self.scene,
            &before,
            &after,
            self.playhead,
        );
        self.props_state.place = None;
    }
    /// The move gizmo (M20 task 6): while the Props tab is open, three axis arrows and a yaw
    /// ring on the selected prop (perspective and orthographic only). A drag moves or turns
    /// it, snapped (Shift: coarser), keyed when its track's stopwatch is on; the whole drag
    /// is one undo step.
    fn gizmo_ui(
        &mut self,
        ui: &mut egui::Ui,
        response: &egui::Response,
        image_rect: egui::Rect,
        size: (u32, u32),
    ) {
        use crate::gizmo::{self, Handle};
        if self.inspector_tab != super::InspectorTab::Props
            || self.focus_pick
            || self.inspect_pick
            || self.props_state.place.is_some()
        {
            self.props_state.drag = None;
            return;
        }
        let shown = self.shown_scene();
        let Some(name) = self.props_state.selected.clone() else {
            return;
        };
        let Some(prop) = shown.props.iter().find(|p| p.name == name) else {
            return;
        };
        let Some(rig) = gizmo::rig(&shown.camera, size) else {
            return;
        };
        let Some(shape) = gizmo::shape(&rig, prop.position) else {
            return;
        };
        let scale = egui::vec2(
            image_rect.width() / size.0 as f32,
            image_rect.height() / size.1 as f32,
        );
        let to_screen = |p: glam::Vec2| image_rect.min + egui::vec2(p.x, p.y) * scale;
        let to_pixel = |p: egui::Pos2| {
            let rel = (p - image_rect.min) / scale;
            glam::Vec2::new(rel.x, rel.y)
        };
        let reach = 6.0 / scale.x.max(1e-3);

        // Drag.
        if response.drag_started_by(egui::PointerButton::Primary)
            && let Some(origin) = ui.input(|i| i.pointer.press_origin())
            && let Some(handle) = gizmo::hit(&shape, to_pixel(origin), reach)
        {
            self.props_state.drag = gizmo::Drag::start(
                &rig,
                &name,
                handle,
                prop.position,
                prop.yaw,
                to_pixel(origin),
            );
        }
        if let Some(drag) = self.props_state.drag.clone() {
            if !response.dragged_by(egui::PointerButton::Primary) || drag.prop != name {
                self.props_state.drag = None;
            } else if let Some(pos) = response.interact_pointer_pos() {
                let coarse = ui.input(|i| i.modifiers.shift);
                if let Some((position, yaw)) = drag.update(&rig, to_pixel(pos), coarse) {
                    let mut after = shown.clone();
                    if let Some(p) = after.props.iter_mut().find(|p| p.name == name)
                        && (p.position != position || p.yaw != yaw)
                    {
                        p.position = position;
                        p.yaw = yaw;
                        animate::route_edit(
                            &mut self.timeline,
                            &mut self.scene,
                            &shown,
                            &after,
                            self.playhead,
                        );
                    }
                }
            }
        }

        // Paint.
        let active = self
            .props_state
            .drag
            .as_ref()
            .map(|d| d.handle)
            .or_else(|| {
                response
                    .hover_pos()
                    .and_then(|p| gizmo::hit(&shape, to_pixel(p), reach))
            });
        let painter = ui.painter_at(image_rect);
        let width = |h: Handle| if active == Some(h) { 3.0 } else { 2.0 };
        let ring: Vec<egui::Pos2> = shape.ring.iter().map(|p| to_screen(*p)).collect();
        painter.add(egui::Shape::line(
            ring,
            egui::Stroke::new(width(Handle::Yaw), theme::WARN),
        ));
        let origin = to_screen(shape.origin);
        for (i, tip) in shape.tips.iter().enumerate() {
            let Some(tip) = tip else { continue };
            let color = if active == Some(Handle::Axis(i)) {
                theme::INK
            } else {
                theme::AXES[i]
            };
            let tip = to_screen(*tip);
            painter.line_segment(
                [origin, tip],
                egui::Stroke::new(width(Handle::Axis(i)), color),
            );
            painter.circle_filled(tip, 4.0, color);
        }
        painter.circle_filled(origin, 3.0, theme::INK);
        if active.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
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
                        ui.label(tr().camera_not_keyed);
                        clicked = ui
                            .add(theme::primary(tr().key_camera))
                            .on_hover_text(tr().keys_at_the_playhead)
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

/// A checkerboard behind an image with a transparent background (M12), in screen-sized
/// squares of the theme's field colours.
pub(in crate::app) fn paint_checkerboard(painter: &egui::Painter, rect: egui::Rect) {
    const CELL: f32 = 10.0;
    painter.rect_filled(rect, 0.0, theme::FIELD);
    let mut mesh = egui::Mesh::default();
    let (cols, rows) = (
        (rect.width() / CELL).ceil() as u32,
        (rect.height() / CELL).ceil() as u32,
    );
    for row in 0..rows {
        for col in (row % 2..cols).step_by(2) {
            let min = rect.min + egui::vec2(col as f32 * CELL, row as f32 * CELL);
            let cell = egui::Rect::from_min_size(min, egui::vec2(CELL, CELL)).intersect(rect);
            mesh.add_colored_rect(cell, theme::RAISED);
        }
    }
    painter.add(mesh);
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
    let galley = painter.layout_no_wrap(text.to_owned(), egui::FontId::monospace(12.0), color);
    let rect = anchor.anchor_size(pos, galley.size());
    painter.rect_filled(
        rect.expand2(egui::vec2(7.0, 4.0)),
        0.0,
        theme::BG.gamma_multiply(0.75),
    );
    painter.galley(rect.min, galley, color);
}

/// A compass at `centre`: a needle pointing where north (−Z) lies on `camera`'s image, red
/// end north. Looking straight north (north into the image) it shows only the letter.
fn paint_compass(painter: &egui::Painter, centre: egui::Pos2, camera: &Camera) {
    const RADIUS: f32 = 18.0;
    painter.circle(
        centre,
        RADIUS,
        theme::BG.gamma_multiply(0.75),
        egui::Stroke::new(1.0, theme::LINE_STRONG),
    );
    let (_, right, up) = camera.basis();
    // North on the image, y down.
    let north = egui::vec2(glam::Vec3::NEG_Z.dot(right), -glam::Vec3::NEG_Z.dot(up));
    let length = north.length();
    if length > 0.05 {
        let tip = north / length * (RADIUS - 5.0);
        let side = egui::vec2(-tip.y, tip.x) * 0.25;
        painter.add(egui::Shape::convex_polygon(
            vec![centre + tip, centre + side, centre - side],
            theme::ERROR,
            egui::Stroke::NONE,
        ));
        painter.add(egui::Shape::convex_polygon(
            vec![centre - tip, centre - side, centre + side],
            theme::DIM,
            egui::Stroke::NONE,
        ));
    }
    let label = if length > 0.05 {
        centre + north / length * (RADIUS + 9.0)
    } else {
        centre
    };
    painter.text(
        label,
        egui::Align2::CENTER_CENTER,
        tr().compass_north,
        egui::FontId::proportional(11.0),
        theme::INK,
    );
}
