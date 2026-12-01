//! The side panels: Project (left) and the render, scene and output settings (right).

use aktis_scene::timeline::Property;

use super::*;

impl AktisApp {
    /// The Render panel's shader-pack section.
    pub(in crate::app) fn shader_pack_ui(&mut self, ui: &mut egui::Ui) {
        let key = self.instance_key();
        // List the instance's shaderpacks/ when the instance changed or after Rescan.
        if self
            .shader_packs_found
            .as_ref()
            .is_none_or(|(k, found)| k != &key || found.is_none() && !k.as_os_str().is_empty())
        {
            let found = (!key.as_os_str().is_empty())
                .then(|| aktis_sp::find_packs(&key.join("shaderpacks")));
            self.shader_packs_found = Some((key.clone(), found));
        }
        let status = self.session.shader_packs.status();
        let errors = self.session.shader_packs.errors().to_vec();
        let found = &mut self.shader_packs_found.as_mut().expect("listed").1;
        let choice: &mut ShaderPackChoice = self.shader_pack_choices.entry(key).or_default();
        let action = shader_pack::ui(
            ui,
            choice,
            found,
            self.shader_pack_override.as_ref().map(|(p, _)| p.as_path()),
            &status,
            &errors,
        );
        if action.reload {
            self.session.shader_packs.reload();
        }
    }
    pub(in crate::app) fn project_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Project");
        let shown_camera_position = self.shown_scene().camera.position;
        let loading = self.session.load.is_some();
        let shown = self
            .session
            .world
            .as_ref()
            .map(|w| (w.request.clone(), w.textures.layers));
        let shown = shown.as_ref().map(|(request, layers)| Shown {
            request,
            texture_layers: *layers,
        });
        let engines = self.engines_in_use();
        match self
            .project
            .ui(ui, loading, shown_camera_position, shown, &engines)
        {
            Some(PanelAction::Load(request)) => {
                self.world_override = None;
                self.start_load(request, true, None, None);
            }
            Some(PanelAction::Apply(request)) => {
                self.world_override = None;
                let from_panel = self.session.world.as_ref().is_none_or(|w| w.from_panel);
                let reuse = self
                    .session
                    .world
                    .as_ref()
                    .filter(|w| w.request.same_blocks(&request))
                    .map(|w| w.blocks.clone());
                let camera = Some(self.scene.camera.clone());
                self.start_load(request, from_panel, camera, reuse);
            }
            Some(PanelAction::Cancel) => {
                self.session.load = None;
                log::info!("load cancelled");
            }
            None => {}
        }

        if let Some(w) = &self.session.world {
            ui.separator();
            ui.heading("Loaded");
            egui::Grid::new("world_info").num_columns(2).show(ui, |ui| {
                ui.label("Name");
                ui.label(&w.name);
                ui.end_row();
                ui.label("Centre");
                let c = w.blocks.center;
                if w.request.center.is_none() || w.auto_centre {
                    ui.label(format!("{}, {} (follows the camera)", c.x, c.z)).on_hover_text(
                        "When the camera goes more than half the detail radius from the centre, \
                         a new detail area loads around it (not during playback or render jobs, \
                         or with a custom Centre)",
                    );
                } else {
                    ui.label(format!("{}, {}", c.x, c.z));
                }
                ui.end_row();
                ui.label("Detail radius");
                let radius = ui.label(format!("{} chunks", w.radius));
                if let Some(f) = &w.fitted {
                    radius.on_hover_text(format!(
                        "{} saved chunks; estimated peak {} of the {} memory budget",
                        f.chunks,
                        crate::budget::gb_label(f.estimate),
                        crate::budget::gb_label(f.budget)
                    ));
                }
                ui.end_row();
                ui.label("Quads");
                ui.label(match w.quads {
                    Some(q) => format!("{:.2} M", q as f64 / 1e6),
                    None => "—".to_owned(),
                });
                ui.end_row();
                ui.label("Preview");
                ui.label(match w.preview {
                    Some((draws, mib)) => format!("{mib:.0} MiB · {draws} draws"),
                    None => "not loaded".to_owned(),
                })
                .on_hover_text("GPU memory of the preview's geometry (far terrain included); only kept for the Preview and Path Tracer engines");
                ui.end_row();
                if let Some(far) = &w.pack_world.far {
                    ui.label("Far terrain");
                    ui.label(match w.far_quads {
                        Some(q) => format!(
                            "radius {} · {:.2} M columns · {:.2} M quads",
                            far.area().far_radius,
                            far.column_count() as f64 / 1e6,
                            q as f64 / 1e6
                        ),
                        None => format!(
                            "radius {} · {:.2} M columns",
                            far.area().far_radius,
                            far.column_count() as f64 / 1e6
                        ),
                    })
                    .on_hover_text("Drawn by the preview and the path tracer; shader packs don't draw it yet");
                    ui.end_row();
                }
                ui.label("Path tracer");
                ui.label(match (w.pt_mib, w.pt_failed) {
                    (Some(mib), _) => format!("{mib:.0} MiB"),
                    (None, true) => "unavailable".to_owned(),
                    (None, false) => "not loaded".to_owned(),
                })
                .on_hover_text("GPU memory of the path tracer's geometry; only kept while it is in use");
                ui.end_row();
                ui.label("Shader pack");
                ui.label(
                    match self
                        .session.shader_packs
                        .engine
                        .renderer()
                        .map(|r| r.world_gpu_bytes())
                        .filter(|&b| b > 0)
                    {
                        Some(b) => format!("{:.0} MiB", b as f64 / 1048576.0),
                        None => "not loaded".to_owned(),
                    },
                )
                .on_hover_text("GPU memory of the shader pack's geometry; only kept while it is in use");
                ui.end_row();
                ui.label("Packs");
                ui.label(match w.packs {
                    0 => "vanilla".to_owned(),
                    n => n.to_string(),
                });
                ui.end_row();
                ui.label("Textures");
                ui.label(w.textures.label());
                ui.end_row();
                ui.label("Load time");
                ui.label(if w.reused {
                    format!("{:.1} s (blocks reused)", w.load_seconds)
                } else {
                    format!("{:.1} s", w.load_seconds)
                });
                ui.end_row();
            });
            if let Some(m) = w.fitted.as_ref().and_then(Fitted::message) {
                ui.colored_label(ui.visuals().warn_fg_color, m);
            }
            for warning in &w.pack_warnings {
                ui.colored_label(ui.visuals().warn_fg_color, warning);
            }
            if !w.from_panel {
                ui.weak("From the command line");
            }
        }
    }

    /// The Inspector's Render tab: the engine's controls (the engine is chosen in the header),
    /// Save PNG, then the Viewport section and (Image projects in the old layout) nothing more.
    pub(in crate::app) fn render_settings_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading(match self.engine {
            EngineChoice::Preview => self.session.preview.name(),
            EngineChoice::PathTracer => self.session.path_tracer.name(),
            EngineChoice::ShaderPack => self.session.shader_packs.engine.name(),
        });
        if self.engine == EngineChoice::Preview {
            ui.weak("A quick rasterized view. Choose Path tracer or Shader pack in the header.");
        }
        let mut changed = false;
        if self.engine == EngineChoice::ShaderPack {
            self.shader_pack_ui(ui);
        }
        if self.engine == EngineChoice::PathTracer {
            let progress = self.session.path_tracer.progress();
            let has_maps = self.session.path_tracer.has_pbr_maps();
            let action = pt_panel::ui(
                ui,
                &mut self.session.path_tracer.settings,
                has_maps,
                &mut self.pt_paused,
                progress,
                &self.pt_clock,
            );
            changed |= action.invalidate;
            if action.restart {
                self.session.path_tracer.reset();
                ui.ctx().request_repaint();
            }
            if self.session.path_tracer.settings.view == PtView::Path {
                let before = self.denoise_settings;
                let action = denoising::ui(
                    ui,
                    &mut self.denoise_settings,
                    self.session.denoising.status(),
                    denoising::can_denoise_now(progress, self.pt_paused),
                );
                if action.now {
                    self.session
                        .denoising
                        .denoise_now(&self.session.gpu, &self.session.path_tracer);
                }
                if action.now || self.denoise_settings != before {
                    ui.ctx().request_repaint();
                }
            }
        }
        if changed {
            self.session.viewport.invalidate();
        }
        self.export_ui(ui);

        ui.separator();
        self.output_ui(ui);
    }
    /// The Viewport section: Preview scale and guides (a Video project's output settings are
    /// on Deliver).
    pub(in crate::app) fn output_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Viewport");
        let before = self.preview_scale;
        ui.horizontal(|ui| {
            ui.label("Preview scale");
            for scale in PreviewScale::ALL {
                ui.selectable_value(&mut self.preview_scale, scale, scale.label());
            }
        })
        .response
        .on_hover_text(
            "The viewport renders at this fraction of the canvas, shown scaled to fit: \
             smaller is faster. Renders and jobs always use the whole canvas.",
        );
        if self.preview_scale != before {
            self.session.viewport.invalidate();
        }
        ui.horizontal(|ui| {
            ui.label("Guides");
            egui::ComboBox::from_id_salt("guides")
                .selected_text(self.guides.composition.label())
                .show_ui(ui, |ui| {
                    for c in Composition::ALL {
                        ui.selectable_value(&mut self.guides.composition, c, c.label());
                    }
                });
            if self.mode == ProjectMode::Video {
                ui.checkbox(&mut self.guides.safe_areas, "Safe areas")
                    .on_hover_text("Action safe (93 %) and title safe (90 %)");
            }
        });
    }

    pub(in crate::app) fn export_ui(&mut self, ui: &mut egui::Ui) {
        let (output, samples) = match self.engine {
            EngineChoice::Preview => (self.session.preview.output(), None),
            EngineChoice::PathTracer => (
                self.session.path_tracer.output(),
                self.session.path_tracer.progress().map(|p| p.samples),
            ),
            EngineChoice::ShaderPack => (self.session.shader_packs.engine.output(), None),
        };
        // Shader packs: only once the still view has warmed up.
        let warming = self.engine == EngineChoice::ShaderPack
            && self
                .session
                .shader_packs
                .engine
                .warm_up()
                .is_some_and(|w| !w.is_done());
        let clicked = ui
            .add_enabled(output.is_some() && !warming, egui::Button::new("Save PNG…"))
            .on_hover_text(
                "Saves the image shown for the selected engine (path tracer: its current \
                 samples, denoised first when Denoise shows the denoised image; shader \
                 pack: once its warm-up frames are done) at the viewport's size: the canvas \
                 times the Preview scale (Viewport section).",
            )
            .clicked();
        if clicked && let Some(out) = output {
            // Save PNG saves what is shown: with "Denoised" selected, denoise first if needed.
            let exposure = self.shown_scene().camera.exposure;
            let denoised = self.engine == EngineChoice::PathTracer
                && self.session.denoising.prepare_export(
                    &self.session.gpu,
                    &mut self.session.path_tracer,
                    &self.denoise_settings,
                    exposure,
                );
            let world = self
                .session
                .world
                .as_ref()
                .map_or("aktis", |w| w.name.as_str());
            let name = match (self.engine, self.session.shader_packs.built_name()) {
                (EngineChoice::ShaderPack, Some(pack)) => shader_pack::image_name(world, &pack),
                _ => default_image_name(world, samples, denoised),
            };
            let picked = rfd::FileDialog::new()
                .set_title("Save image")
                .add_filter("PNG image", &["png"])
                .set_file_name(name)
                .save_file();
            if let Some(path) = picked {
                let path = with_png_extension(path);
                // The path overlay is for the screen only: render the preview without it.
                if self.engine == EngineChoice::Preview && self.session.preview.overlay().is_some()
                {
                    let overlay = self.session.preview.overlay().cloned();
                    self.session.preview.set_overlay(None);
                    let scene = self.shown_scene();
                    let rendered = self.session.preview.render(
                        &self.session.gpu,
                        &aktis_render::FrameInput {
                            scene: &scene,
                            resolution: out.size,
                            clock: playback::clock(&self.timeline, self.playhead),
                        },
                    );
                    self.session.preview.set_overlay(overlay);
                    // The next frame draws the overlay again.
                    self.session.viewport.invalidate();
                    if let Err(e) = rendered {
                        log::error!("export failed: {e}");
                    }
                }
                self.export_status = Some(
                    aktis_render::export::save_png(&self.session.gpu, &out.texture, &path)
                        .map(|()| path)
                        .map_err(|e| {
                            log::error!("export failed: {e}");
                            e.to_string()
                        }),
                );
            }
        }
        match &self.export_status {
            Some(Ok(path)) => {
                ui.weak(format!("Saved {}", path.display()));
            }
            Some(Err(e)) => {
                ui.colored_label(egui::Color32::from_rgb(255, 120, 120), e);
            }
            None => {}
        }
    }
}

/// The Fog section: height fog settings (`scene.fog`). Changing them restarts the path
/// tracer like any scene change.
/// The Fog controls. `key` draws a property's ◆ in front of its row (Video projects).
pub(in crate::app) fn fog_ui(
    ui: &mut egui::Ui,
    fog: &mut aktis_scene::Fog,
    key: &mut dyn FnMut(&mut egui::Ui, Property),
) {
    ui.horizontal(|ui| {
        key(ui, Property::FogDensity);
        ui.add(
            egui::Slider::new(&mut fog.density, 0.0..=0.5)
                .logarithmic(true)
                .smallest_positive(0.001)
                .text("Density"),
        )
    })
    .inner
    .on_hover_text(
        "How thick the fog is at the base height (extinction per block); 0 = no fog. The \
         path tracer scatters light in it (haze, light shafts); the preview fades to it.",
    );
    ui.add_enabled_ui(fog.density > 0.0, |ui| {
        ui.horizontal(|ui| {
            key(ui, Property::FogHeightFalloff);
            ui.add(
                egui::Slider::new(&mut fog.height_falloff, 0.01..=1.0)
                    .logarithmic(true)
                    .text("Height falloff"),
            )
        })
        .inner
        .on_hover_text("How fast the fog thins out going up: 0.1 = to 1/e every 10 blocks.");
        ui.horizontal(|ui| {
            key(ui, Property::FogBaseHeight);
            ui.add(egui::Slider::new(&mut fog.base_height, -64.0..=320.0).text("Base height"))
        })
        .inner
        .on_hover_text("World height (y) where the density applies; thicker below, thinner above.");
        ui.horizontal(|ui| {
            key(ui, Property::FogColor);
            let mut c = fog.color.to_array();
            if ui.color_edit_button_rgb(&mut c).changed() {
                fog.color = Vec3::from(c);
            }
            ui.label("Colour");
        })
        .response
        .on_hover_text(
            "Share of light the fog scatters per colour (the rest it absorbs): white = bright \
             haze, dark = smoke.",
        );
        ui.horizontal(|ui| {
            key(ui, Property::FogAnisotropy);
            ui.add(egui::Slider::new(&mut fog.anisotropy, -0.9..=0.9).text("Forward scattering"))
        })
        .inner
        .on_hover_text(
            "Henyey–Greenstein g: above 0 the fog glows around the sun and shows shafts \
                 towards it; 0 scatters evenly. Path tracer only.",
        );
    });
}
