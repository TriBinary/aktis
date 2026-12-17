//! The side panels: Project (left) and the render, scene and output settings (right).

use crate::strings::{fill, tr};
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
        let options = self.chosen_shader_pack().map(|p| shader_pack::OptionsRow {
            changed: self
                .session
                .shader_packs
                .built_pack(&p)
                .map(|(pack, _)| {
                    let values = self.shader_options.get(&crate::packs::pack_name(&p));
                    values.map_or(0, |v| pack.options().clean(v).len())
                })
                .unwrap_or(0),
            open: self.pack_options.open,
        });
        let found = &mut self.shader_packs_found.as_mut().expect("listed").1;
        let choice: &mut ShaderPackChoice = self.shader_pack_choices.entry(key).or_default();
        let action = shader_pack::ui(
            ui,
            choice,
            found,
            self.shader_pack_override.as_ref().map(|(p, _)| p.as_path()),
            options,
            &status,
            &errors,
        );
        if action.reload {
            self.session.shader_packs.reload();
        }
        if action.toggle_options {
            self.pack_options.open = !self.pack_options.open;
        }
    }
    /// The pack options panel (M19 task 1), right of the Inspector's left edge, while it's
    /// open and the Shader Pack engine shows a pack.
    pub(in crate::app) fn pack_options_panel(&mut self, ui: &mut egui::Ui) {
        if !self.pack_options.open || self.engine != EngineChoice::ShaderPack {
            return;
        }
        let Some(path) = self.chosen_shader_pack() else {
            return;
        };
        let key = crate::packs::pack_name(&path);
        let busy = self.job_active();
        egui::Panel::right("pack_options")
            .default_size(theme::INSPECTOR_WIDTH)
            .frame(theme::side_frame())
            .show(ui, |ui| {
                let Some((pack, menu)) = self.session.shader_packs.built_pack(&path) else {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.weak(tr().building);
                    });
                    return;
                };
                let mut values = self.shader_options.get(&key).cloned().unwrap_or_default();
                let action = ui
                    .add_enabled_ui(!busy, |ui| {
                        crate::pack_options::ui(ui, pack, menu, &mut values, &mut self.pack_options)
                    })
                    .inner;
                if action.changed {
                    self.shader_options.insert(key.clone(), values);
                    self.shader_options_edited = Some(Instant::now());
                }
                if action.close {
                    self.pack_options.open = false;
                }
            });
    }
    /// The left panel's world section and, once loaded, its details.
    pub(in crate::app) fn project_ui(&mut self, ui: &mut egui::Ui) {
        let shown_camera_position = self.shown_scene().camera.position;
        let loading = self.session.load.is_some();
        let shown = self.session.world.as_ref().map(|w| {
            (
                w.request.clone(),
                w.textures.layers,
                w.blocks.structure.clone(),
            )
        });
        let shown = shown.as_ref().map(|(request, layers, structure)| Shown {
            request,
            texture_layers: *layers,
            structure: structure.as_ref(),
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
            theme::rule(ui);
            ui.collapsing(egui::RichText::new(tr().loaded).color(theme::DIM), |ui| {
                let info = |ui: &mut egui::Ui, label: &str, value: String| {
                    theme::row(ui, label, |ui| ui.label(value)).inner
                };
                info(ui, tr().name, w.name.clone());
                let c = w.blocks.center;
                if let Some(s) = &w.blocks.structure {
                    info(
                        ui,
                        tr().size,
                        format!("{} × {} × {}", s.size.x, s.size.y, s.size.z),
                    );
                } else if w.request.chunks.is_none()
                    && (w.request.center.is_none() || w.auto_centre)
                {
                    info(
                        ui,
                        tr().centre,
                        fill(tr().follows, &[("x", &c.x), ("z", &c.z)]),
                    )
                    .on_hover_text(tr().reloads_around_the_camera_when_it);
                } else {
                    info(ui, tr().centre, format!("{}, {}", c.x, c.z));
                }
                let radius = match &w.request.chunks {
                    Some(set) => info(ui, tr().chunks, format!("{}", set.len())),
                    None => info(
                        ui,
                        tr().radius,
                        fill(tr().chunks_2, &[("radius", &w.radius)]),
                    ),
                };
                if let Some(f) = &w.fitted {
                    radius.on_hover_text(fill(
                        tr().chunks_peak_of,
                        &[
                            ("chunks", &f.chunks),
                            ("peak", &(crate::budget::gb_label(f.estimate))),
                            ("budget", &(crate::budget::gb_label(f.budget))),
                        ],
                    ));
                }
                info(
                    ui,
                    tr().quads,
                    match w.quads {
                        Some(q) => format!("{:.2} M", q as f64 / 1e6),
                        None => "—".to_owned(),
                    },
                );
                info(
                    ui,
                    tr().preview,
                    match w.preview {
                        Some((draws, mib)) => fill(
                            tr().mib_draws,
                            &[("mib", &format!("{:.0}", mib)), ("draws", &draws)],
                        ),
                        None => "—".to_owned(),
                    },
                );
                if let Some(far) = &w.pack_world.far {
                    info(
                        ui,
                        tr().far,
                        match w.far_quads {
                            Some(q) => fill(
                                tr().m_quads,
                                &[
                                    ("far", &far.area().far_radius),
                                    ("millions", &format!("{:.2}", q as f64 / 1e6)),
                                ],
                            ),
                            None => format!("{}", far.area().far_radius),
                        },
                    )
                    .on_hover_text(fill(
                        tr().m_columns_not_drawn_by_shader,
                        &[(
                            "millions",
                            &format!("{:.2}", far.column_count() as f64 / 1e6),
                        )],
                    ));
                }
                info(
                    ui,
                    tr().path_tracer,
                    match (w.pt_mib, w.pt_failed) {
                        (Some(mib), _) => fill(tr().mib_2, &[("mib", &format!("{:.0}", mib))]),
                        (None, true) => "unavailable".to_owned(),
                        (None, false) => "—".to_owned(),
                    },
                );
                info(
                    ui,
                    tr().shader_pack,
                    match self
                        .session
                        .shader_packs
                        .engine
                        .renderer()
                        .map(|r| r.world_gpu_bytes())
                        .filter(|&b| b > 0)
                    {
                        Some(b) => fill(
                            tr().mib_n,
                            &[("mib", &format!("{:.0}", b as f64 / 1048576.0))],
                        ),
                        None => "—".to_owned(),
                    },
                );
                info(
                    ui,
                    tr().packs,
                    match w.packs {
                        0 => "vanilla".to_owned(),
                        n => n.to_string(),
                    },
                );
                if !w.mods.is_empty() {
                    info(ui, tr().mods, w.mods.len().to_string()).on_hover_text(mod_names(&w.mods));
                }
                info(ui, tr().textures, w.textures.label());
                let unknown = w.pack_world.assets.unknown_blocks();
                if !unknown.is_empty() {
                    let shown = match w.pack_world.assets.unknown_mode() {
                        aktis_render::mesh::UnknownBlocks::Mark => "marked",
                        aktis_render::mesh::UnknownBlocks::Hide => "hidden",
                    };
                    info(ui, tr().unknown, format!("{} · {shown}", unknown.len()))
                        .on_hover_text(unknown.join("\n"));
                }
                info(
                    ui,
                    tr().load_time,
                    if w.reused {
                        fill(
                            tr().s_reused,
                            &[("load_seconds", &format!("{:.1}", w.load_seconds))],
                        )
                    } else {
                        format!("{:.1} s", w.load_seconds)
                    },
                );
            });
            if let Some(m) = w.fitted.as_ref().and_then(Fitted::message) {
                theme::warn(ui, m);
            }
            for warning in &w.pack_warnings {
                theme::warn(ui, warning);
            }
            if !w.from_panel {
                ui.weak(tr().from_command_line);
            }
        }
    }

    /// The Inspector's Render tab: the engine's controls (the engine is chosen in the header),
    /// Save PNG… (the Viewport section follows it on the tab).
    pub(in crate::app) fn render_settings_ui(&mut self, ui: &mut egui::Ui) {
        theme::section(
            ui,
            match self.engine {
                EngineChoice::Preview => self.session.preview.name(),
                EngineChoice::PathTracer => self.session.path_tracer.name(),
                EngineChoice::ShaderPack => self.session.shader_packs.engine.name(),
            },
        );
        let mut changed = false;
        if self.engine == EngineChoice::ShaderPack {
            self.shader_pack_ui(ui);
        }
        if self.engine == EngineChoice::PathTracer {
            let progress = self.session.path_tracer.progress();
            let has_maps = self.session.path_tracer.has_pbr_maps();
            let spp_before = self.session.path_tracer.settings.target_spp;
            let mut preview = pt_panel::Preview {
                spp: self.pt_preview_spp,
                full: self.session.viewport.is_full_render(),
            };
            let action = pt_panel::ui(
                ui,
                &mut self.session.path_tracer.settings,
                has_maps,
                &mut self.pt_paused,
                &mut preview,
                progress,
                &self.pt_clock,
            );
            self.pt_preview_spp = preview.spp;
            changed |= action.invalidate;
            if action.render {
                self.session.viewport.start_full_render();
                ui.ctx().request_repaint();
            }
            // Samples auto-key while `engine.spp` is animated (M20 task 3).
            let spp = self.session.path_tracer.settings.target_spp;
            if spp != spp_before
                && self.mode == ProjectMode::Video
                && self
                    .timeline
                    .track(Property::EngineSpp)
                    .is_some_and(|t| t.enabled)
            {
                animate::set_key(
                    &mut self.timeline,
                    Property::EngineSpp,
                    self.playhead,
                    aktis_scene::timeline::Value::Scalar(spp as f32),
                );
            }
            if self.mode == ProjectMode::Video {
                theme::row(ui, tr().shutter, |ui| {
                    theme::slider(
                        ui,
                        egui::Slider::new(&mut self.output.shutter_angle, 0..=360).suffix("°"),
                    )
                    .on_hover_text(tr().motion_blur_180_deg_is_like)
                });
            } else {
                theme::row(ui, tr().snapshots, |ui| {
                    ui.add(
                        egui::DragValue::new(&mut self.snapshot_every)
                            .range(0..=pt_panel::SPP_RANGE.1)
                            .suffix(tr().sp_spp_2),
                    )
                    .on_hover_text(tr().saves_a_png_every_n_samples)
                });
            }
            if self.session.path_tracer.settings.passes {
                theme::row(ui, tr().pass_pngs, |ui| {
                    theme::segmented(
                        ui,
                        &mut self.pass_pngs,
                        &[(true, tr().on), (false, tr().off)],
                    )
                });
            }
            theme::row(ui, tr().dump_every, |ui| {
                ui.add(
                    egui::DragValue::new(&mut self.dump_every)
                        .range(0..=crate::dumps::MAX_EVERY_MINUTES)
                        .suffix(tr().sp_min),
                )
                .on_hover_text(tr().saves_the_render_to_continue_later)
            });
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
                    self.mode == ProjectMode::Video,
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
    }
    /// The Viewport section: Preview scale and guides (a Video project's output settings are
    /// on Deliver).
    pub(in crate::app) fn output_ui(&mut self, ui: &mut egui::Ui) {
        theme::section(ui, tr().viewport);
        let options: Vec<(PreviewScale, &str)> =
            PreviewScale::ALL.iter().map(|s| (*s, s.label())).collect();
        let changed = theme::row(ui, tr().scale, |ui| {
            theme::segmented(ui, &mut self.preview_scale, &options)
        })
        .inner;
        if changed {
            self.session.viewport.invalidate();
        }
        theme::row(ui, tr().guides, |ui| {
            egui::ComboBox::from_id_salt("guides")
                .selected_text(self.guides.composition.label())
                .show_ui(ui, |ui| {
                    for c in Composition::ALL {
                        ui.selectable_value(&mut self.guides.composition, c, c.label());
                    }
                });
        });
        if self.mode == ProjectMode::Video {
            theme::row(ui, "", |ui| {
                ui.checkbox(&mut self.guides.safe_areas, tr().safe_areas)
            });
        }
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
            .add_enabled(
                output.is_some() && !warming,
                egui::Button::new(tr().save_png),
            )
            .on_hover_text(tr().the_image_shown_at_the_viewport)
            .clicked();
        if clicked && let Some(out) = output {
            // Save PNG saves what is shown: with "Denoised" selected, denoise first if needed.
            let look = Look::of(&self.shown_scene());
            let denoised = self.engine == EngineChoice::PathTracer
                && self.session.denoising.prepare_export(
                    &self.session.gpu,
                    &mut self.session.path_tracer,
                    &self.denoise_settings,
                    look,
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
                .set_title(tr().save_image)
                .add_filter(tr().png_image, &["png"])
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
                            shutter: &[],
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
                ui.weak(fill(tr().saved, &[("path", &path.display())]));
            }
            Some(Err(e)) => {
                theme::error(ui, e);
            }
            None => {}
        }
    }
}

/// The Fog controls (`scene.fog`). `key` draws a property's ◆ in front of its row (Video
/// projects).
pub(in crate::app) fn fog_ui(
    ui: &mut egui::Ui,
    fog: &mut aktis_scene::Fog,
    key: &mut dyn FnMut(&mut egui::Ui, Property),
    key_width: f32,
) {
    ui.horizontal(|ui| {
        key(ui, Property::FogDensity);
        theme::row(ui, tr().density, |ui| {
            theme::slider(
                ui,
                egui::Slider::new(&mut fog.density, 0.0..=0.5)
                    .logarithmic(true)
                    .smallest_positive(0.001),
            )
            .on_hover_text("Per block at the base height. 0 = off")
        });
    });
    ui.add_enabled_ui(fog.density > 0.0, |ui| {
        ui.horizontal(|ui| {
            key(ui, Property::FogHeightFalloff);
            theme::row(ui, tr().falloff, |ui| {
                theme::slider(
                    ui,
                    egui::Slider::new(&mut fog.height_falloff, 0.01..=1.0).logarithmic(true),
                )
                .on_hover_text("0.1 = thins to 1/e every 10 blocks")
            });
        });
        ui.horizontal(|ui| {
            key(ui, Property::FogBaseHeight);
            theme::row(ui, tr().base_height, |ui| {
                theme::slider(ui, egui::Slider::new(&mut fog.base_height, -64.0..=320.0))
            });
        });
    });
    fog_layers_ui(ui, &mut fog.layers, key_width);
    ui.add_enabled_ui(fog.density > 0.0 || !fog.layers.is_empty(), |ui| {
        ui.horizontal(|ui| {
            key(ui, Property::FogColor);
            theme::row(ui, tr().colour, |ui| {
                let mut c = fog.color.to_array();
                if ui.color_edit_button_rgb(&mut c).changed() {
                    fog.color = Vec3::from(c);
                }
            });
        });
        ui.horizontal(|ui| {
            key(ui, Property::FogAnisotropy);
            theme::row(ui, tr().forward, |ui| {
                theme::slider(ui, egui::Slider::new(&mut fog.anisotropy, -0.9..=0.9))
                    .on_hover_text(tr().glow_around_the_sun_path_tracer)
            });
        });
    });
}

/// Rows for the fog layers (M12 task 9): height, thickness and density per layer, with
/// remove and add buttons. Not keyed: layers are not animated. `key_width` is the width of
/// the ◆ column the keyed rows start with (0 when there is none), left empty here.
fn fog_layers_ui(ui: &mut egui::Ui, layers: &mut Vec<aktis_scene::FogLayer>, key_width: f32) {
    let gap = |ui: &mut egui::Ui| {
        if key_width > 0.0 {
            ui.allocate_exact_size(egui::vec2(key_width, key_width), egui::Sense::hover());
        }
    };
    layers.truncate(aktis_scene::MAX_FOG_LAYERS);
    let mut remove = None;
    for (i, layer) in layers.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            gap(ui);
            theme::row(ui, &fill(tr().layer_n, &[("i", &(i + 1))]), |ui| {
                ui.add(
                    egui::DragValue::new(&mut layer.height)
                        .range(-64.0..=320.0)
                        .speed(0.5),
                )
                .on_hover_text(tr().height);
                ui.add(
                    egui::DragValue::new(&mut layer.thickness)
                        .range(aktis_scene::MIN_FOG_LAYER_THICKNESS..=64.0)
                        .speed(0.1),
                )
                .on_hover_text(tr().thickness);
                ui.add(
                    egui::DragValue::new(&mut layer.density)
                        .range(0.0..=1.0)
                        .speed(0.001)
                        .max_decimals(3),
                )
                .on_hover_text(tr().density);
                if ui.button("−").on_hover_text(tr().remove).clicked() {
                    remove = Some(i);
                }
            });
        });
    }
    if let Some(i) = remove {
        layers.remove(i);
    }
    if layers.len() < aktis_scene::MAX_FOG_LAYERS {
        ui.horizontal(|ui| {
            gap(ui);
            theme::row(ui, "", |ui| {
                if ui.button(tr().add_layer).clicked() {
                    layers.push(aktis_scene::FogLayer::default());
                }
            });
        });
    }
}

/// The first 20 mod jars' file names, one per line, then "…" for the rest.
fn mod_names(mods: &[std::path::PathBuf]) -> String {
    let mut names: Vec<String> = mods
        .iter()
        .take(20)
        .map(|p| {
            p.file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
        })
        .collect();
    if mods.len() > 20 {
        names.push("…".to_owned());
    }
    names.join("\n")
}
