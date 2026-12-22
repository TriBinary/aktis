//! The Inspector (M9 task 7, ADR 0022): the right panel's Camera, Light, Props (M17),
//! Materials (M14), Render and Post tabs. In Video projects each animatable field has a ◆ in front of it: it adds or removes
//! the key at the playhead, turning the value's animation on first when it's off.

use aktis_scene::{
    ApertureShape, GradientStop, MapProjection, Projection, Sky, SkyKind, Sun, SunMode,
};

use crate::iso;
use crate::strings::{fill, tr};
use aktis_scene::timeline::Property;

use super::panels::fog_ui;
use super::*;
use crate::timeline_panel::{Icon, icon};

pub(super) mod props;

/// The Inspector's tabs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::app) enum InspectorTab {
    /// Camera position, roll, field of view, fly speed.
    #[default]
    Camera,
    /// Sun, sky and fog.
    Light,
    /// Players and armor stands placed by hand (M17 task 4).
    Props,
    /// Material overrides (M14).
    Materials,
    /// The engine's controls, Save PNG, the Viewport section.
    Render,
    /// Exposure.
    Post,
}

impl InspectorTab {
    const ALL: [Self; 6] = [
        Self::Camera,
        Self::Light,
        Self::Props,
        Self::Materials,
        Self::Render,
        Self::Post,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Camera => tr().camera,
            Self::Light => tr().light,
            Self::Props => tr().props,
            Self::Materials => tr().materials,
            Self::Render => tr().render,
            Self::Post => tr().post,
        }
    }
}

/// Draws ◆ buttons and remembers which were clicked.
struct Keys<'a> {
    /// Only Video projects animate.
    video: bool,
    timeline: &'a Timeline,
    playhead: f64,
    clicked: Vec<Property>,
}

impl Keys<'_> {
    fn button(&mut self, ui: &mut egui::Ui, p: Property) {
        if !self.video {
            return;
        }
        let on = self.timeline.track(p).is_some_and(|t| t.enabled);
        let here = on && animate::key_here(self.timeline, p, self.playhead).is_some();
        let hover = match (on, here) {
            (true, true) => tr().remove_key,
            (true, false) => tr().add_key,
            (false, _) => tr().animate,
        };
        if icon(ui, Icon::Key(here), true)
            .on_hover_text(hover)
            .clicked()
        {
            self.clicked.push(p);
        }
    }
}

impl Keys<'_> {
    /// Leaves the ◆ column empty, so a row without a key lines up with the rows that have one.
    fn spacer(&self, ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
        ui.horizontal(|ui| {
            if self.video {
                ui.allocate_exact_size(egui::vec2(KEY_SIZE, KEY_SIZE), egui::Sense::hover());
            }
            add(ui);
        });
    }
}

/// Reads the saved player of the world at `path`; problems are logged and read as none.
fn read_player(path: &std::path::Path) -> Option<aktis_world::Player> {
    match aktis_world::World::open(path).and_then(|w| w.player()) {
        Ok(p) => p,
        Err(e) => {
            log::warn!("can't read the player of {}: {e}", path.display());
            None
        }
    }
}

/// The Camera tab's "To player" button: the player saved in the loaded `world`, cached per
/// world `version` and read again on click (the game may have saved since). Disabled without
/// a player or when the player is in another dimension (only the overworld is loaded).
fn player_ui(
    ui: &mut egui::Ui,
    cache: &mut Option<(u64, Option<aktis_world::Player>)>,
    world: Option<&std::path::Path>,
    version: u64,
    video: bool,
) -> Option<aktis_world::Player> {
    let world = world?;
    if cache.as_ref().is_none_or(|(v, _)| *v != version) {
        *cache = Some((version, read_player(world)));
    }
    let saved = cache.as_ref().and_then(|(_, p)| p.as_ref());
    let overworld = aktis_world::Dimension::Overworld.id();
    let (enabled, hover) = match saved {
        None => (false, tr().no_saved_player),
        Some(p) if p.dimension != overworld => (false, tr().player_is_in_another_dimension),
        Some(_) => (true, ""),
    };
    let mut clicked = false;
    ui.horizontal(|ui| {
        if video {
            ui.allocate_exact_size(egui::vec2(KEY_SIZE, KEY_SIZE), egui::Sense::hover());
        }
        theme::row(ui, "", |ui| {
            clicked = ui
                .add_enabled(enabled, egui::Button::new(tr().to_player).small())
                .on_disabled_hover_text(hover)
                .clicked();
        });
    });
    if !clicked {
        return None;
    }
    let fresh = read_player(world);
    *cache = Some((version, fresh.clone()));
    fresh.filter(|p| p.dimension == overworld)
}

/// Side of a ◆ button (points), as `timeline_panel::icon` draws it.
const KEY_SIZE: f32 = 16.0;

impl AktisApp {
    /// The right panel: tab bar, then the chosen tab.
    pub(in crate::app) fn inspector_ui(&mut self, ui: &mut egui::Ui) {
        let tabs: Vec<(InspectorTab, &str)> =
            InspectorTab::ALL.iter().map(|t| (*t, t.label())).collect();
        theme::tabs(ui, &mut self.inspector_tab, &tabs);
        let job = self.job_active();
        // A row wider than the panel is clipped rather than widening it (and the viewport
        // shrinking) for good.
        theme::no_widen(ui, |ui| self.inspector_tab_ui(ui, job));
    }

    /// The chosen tab, scrolling.
    fn inspector_tab_ui(&mut self, ui: &mut egui::Ui, job: bool) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(12, 4))
                    .show(ui, |ui| {
                        if self.inspector_tab == InspectorTab::Render {
                            if job {
                                ui.add_space(6.0);
                                ui.weak(tr().rendering);
                            }
                            ui.add_enabled_ui(!job, |ui| self.render_settings_ui(ui));
                            theme::rule(ui);
                            self.output_ui(ui);
                        } else {
                            self.scene_tab_ui(ui);
                        }
                    });
            });
    }

    /// Camera, Light and Post: they edit the shown scene; changes go to keys or the base
    /// (`animate::route_edit`), and ◆ clicks to the timeline.
    fn scene_tab_ui(&mut self, ui: &mut egui::Ui) {
        let shown_before = self.shown_scene();
        let mut edit = shown_before.clone();
        let passes = self.session.path_tracer.settings.passes;
        let mut lens_pick = false;
        // Sky image to choose: the HDRI (None) or a skybox face; or the skybox folder.
        let mut sky_pick: Option<Option<usize>> = None;
        let mut skybox_folder = false;
        let mut iso_pick = None;
        let mut diorama = false;
        let mut panorama_canvas = false;
        let mut prop_actions = Vec::new();
        let mut keys = Keys {
            video: self.mode == ProjectMode::Video,
            timeline: &self.timeline,
            playhead: self.playhead,
            clicked: Vec::new(),
        };
        match self.inspector_tab {
            InspectorTab::Camera => {
                let cam = &mut edit.camera;
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    keys.button(ui, Property::CameraPosition);
                    theme::row(ui, tr().position, |ui| {
                        ui.label(theme::num(format!(
                            "{:.1}  {:.1}  {:.1}",
                            cam.position.x, cam.position.y, cam.position.z
                        )));
                    });
                });
                ui.horizontal(|ui| {
                    keys.button(ui, Property::CameraYaw);
                    theme::row(ui, tr().yaw, |ui| {
                        ui.label(theme::num(format!("{:.1}°", cam.yaw)))
                    });
                });
                ui.horizontal(|ui| {
                    keys.button(ui, Property::CameraPitch);
                    theme::row(ui, tr().pitch, |ui| {
                        ui.label(theme::num(format!("{:.1}°", cam.pitch)))
                    });
                });
                ui.horizontal(|ui| {
                    keys.button(ui, Property::CameraRoll);
                    theme::row(ui, tr().roll, |ui| {
                        theme::slider(
                            ui,
                            egui::Slider::new(&mut cam.roll, -180.0..=180.0).suffix("°"),
                        )
                    });
                });
                keys.spacer(ui, |ui| {
                    theme::row(ui, tr().projection, |ui| {
                        egui::ComboBox::from_id_salt("projection")
                            .selected_text(projection_label(cam.projection))
                            .show_ui(ui, |ui| {
                                for p in Projection::ALL {
                                    ui.selectable_value(
                                        &mut cam.projection,
                                        p,
                                        projection_label(p),
                                    );
                                }
                            })
                            .response
                            .on_hover_text(tr().fisheye_panoramas_and_vr_not_in_shader_packs)
                    });
                });
                if !cam.projection.is_raster() && self.engine == EngineChoice::ShaderPack {
                    keys.spacer(ui, |ui| {
                        theme::row(ui, "", |ui| {
                            ui.weak(tr().shader_packs_show_this_as_perspective);
                        });
                    });
                }
                if let Some(ratio) = cam.projection.canvas_ratio() {
                    keys.spacer(ui, |ui| {
                        theme::row(ui, "", |ui| {
                            if self.canvas.has_ratio(ratio) {
                                ui.weak(fill(tr().canvas_set_to_1, &[("ratio", &ratio)]));
                            } else {
                                theme::warn(ui, fill(tr().canvas_isn_t_1, &[("ratio", &ratio)]));
                                if ui.small_button(tr().fix).clicked() {
                                    panorama_canvas = true;
                                }
                            }
                        });
                    });
                }
                if cam.projection.is_stereo() {
                    ui.horizontal(|ui| {
                        keys.button(ui, Property::CameraEyeSeparation);
                        theme::row(ui, tr().eye_gap, |ui| {
                            theme::slider(ui, egui::Slider::new(&mut cam.eye_separation, 0.0..=1.0))
                                .on_hover_text(tr().distance_between_the_eyes_in_blocks)
                        });
                    });
                }
                if cam.projection == Projection::Orthographic {
                    ui.horizontal(|ui| {
                        keys.button(ui, Property::CameraOrthoHeight);
                        theme::row(ui, tr().height, |ui| {
                            theme::slider(
                                ui,
                                egui::Slider::new(
                                    &mut cam.ortho_height,
                                    aktis_scene::MIN_ORTHO_HEIGHT..=iso::MAX_ORTHO_HEIGHT,
                                )
                                .logarithmic(true),
                            )
                            .on_hover_text(tr().view_height_in_blocks)
                        });
                    });
                } else if let Some(max) = fov_max(cam.projection) {
                    ui.horizontal(|ui| {
                        keys.button(ui, Property::CameraFovY);
                        theme::row(ui, tr().fov, |ui| {
                            theme::slider(
                                ui,
                                egui::Slider::new(&mut cam.fov_y, 30.0..=max).suffix("°"),
                            )
                        });
                    });
                }
                keys.spacer(ui, |ui| {
                    theme::row(ui, tr().isometric, |ui| {
                        for corner in iso::Corner::ALL {
                            if ui
                                .small_button(corner.label())
                                .on_hover_text(tr().orthographic_view_from_this_corner)
                                .clicked()
                            {
                                iso_pick = Some(corner);
                            }
                        }
                    });
                });
                keys.spacer(ui, |ui| {
                    theme::row(ui, "", |ui| {
                        let loaded = self.session.world.is_some();
                        if ui
                            .add_enabled(loaded, egui::Button::new(tr().diorama).small())
                            .on_hover_text(tr().isometric_clipped_no_sky)
                            .on_disabled_hover_text(tr().no_world)
                            .clicked()
                        {
                            diorama = true;
                        }
                    });
                });
                for (property, label, value) in [
                    (Property::CameraShiftX, tr().shift_x, &mut cam.shift_x),
                    (Property::CameraShiftY, tr().shift_y, &mut cam.shift_y),
                ] {
                    ui.horizontal(|ui| {
                        keys.button(ui, property);
                        theme::row(ui, label, |ui| {
                            theme::slider(ui, egui::Slider::new(value, -1.0..=1.0))
                                .on_hover_text(tr().moves_the_frame_in_image_heights)
                        });
                    });
                }
                let world = self
                    .session
                    .world
                    .as_ref()
                    .map(|w| w.request.world.as_path());
                let version = self.session.world_version;
                if let Some(player) = player_ui(ui, &mut self.player, world, version, keys.video) {
                    cam.position = player.eye().as_vec3();
                    cam.yaw = player.yaw;
                    cam.pitch = player.pitch.clamp(-89.9, 89.9);
                }
                keys.spacer(ui, |ui| {
                    theme::row(ui, tr().fly_speed, |ui| {
                        theme::slider(
                            ui,
                            egui::Slider::new(&mut self.fly.speed, 0.5..=500.0).logarithmic(true),
                        )
                    });
                });
                theme::rule(ui);
                theme::section(ui, tr().lens);
                let cam = &mut edit.camera;
                ui.horizontal(|ui| {
                    keys.button(ui, Property::CameraAperture);
                    theme::row(ui, tr().aperture, |ui| {
                        theme::slider(ui, egui::Slider::new(&mut cam.aperture, 0.0..=2.0))
                            .on_hover_text(tr().lens_radius_in_blocks_0_is)
                    });
                });
                ui.horizontal(|ui| {
                    keys.button(ui, Property::CameraFocusDistance);
                    theme::row(ui, tr().focus, |ui| {
                        theme::slider(
                            ui,
                            egui::Slider::new(
                                &mut cam.focus_distance,
                                aktis_scene::MIN_FOCUS_DISTANCE..=1024.0,
                            )
                            .logarithmic(true),
                        )
                        .on_hover_text(tr().distance_in_focus_in_blocks_path)
                    });
                });
                let has_world = self.session.world.is_some();
                if !has_world {
                    self.focus_pick = false;
                }
                keys.spacer(ui, |ui| {
                    let pick = theme::row(ui, "", |ui| {
                        ui.add_enabled(
                            has_world,
                            egui::Button::selectable(self.focus_pick, tr().pick),
                        )
                        .on_hover_text(tr().click_a_block_in_the_viewport_2)
                    });
                    if pick.inner.clicked() {
                        self.focus_pick = !self.focus_pick;
                        self.inspect_pick &= !self.focus_pick;
                    }
                });
                let cam = &mut edit.camera;
                keys.spacer(ui, |ui| {
                    theme::row(ui, tr().shape, |ui| {
                        egui::ComboBox::from_id_salt("aperture_shape")
                            .selected_text(shape_label(cam.aperture_shape))
                            .show_ui(ui, |ui| {
                                for s in ApertureShape::ALL {
                                    ui.selectable_value(&mut cam.aperture_shape, s, shape_label(s));
                                }
                            })
                            .response
                            .on_hover_text(tr().shape_of_the_blur_of_bright)
                    });
                });
                if cam.aperture_shape == ApertureShape::Mask {
                    keys.spacer(ui, |ui| {
                        theme::row(ui, tr().image, |ui| {
                            let name = std::path::Path::new(&cam.aperture_mask)
                                .file_name()
                                .map_or(tr().none.into(), |n| n.to_string_lossy().into_owned());
                            ui.label(name);
                            if ui.button(tr().choose_dots).clicked() {
                                lens_pick = true;
                            }
                        });
                    });
                }
                theme::rule(ui);
                ui.collapsing(egui::RichText::new(tr().controls).color(theme::DIM), |ui| {
                    for (key, what) in [
                        ("W A S D", tr().move_label),
                        (tr().space_shift, tr().up_down),
                        (tr().ctrl, tr().faster),
                        (tr().right_drag, tr().look),
                        (tr().scroll, tr().speed),
                    ] {
                        theme::row(ui, key, |ui| ui.label(what));
                    }
                });
            }
            InspectorTab::Light => {
                theme::section(ui, tr().sun);
                keys.spacer(ui, |ui| {
                    theme::row(ui, tr().position, |ui| {
                        theme::segmented(
                            ui,
                            &mut edit.sun.mode,
                            &[(SunMode::Manual, tr().manual), (SunMode::Time, tr().time)],
                        )
                    });
                });
                if edit.sun.mode == SunMode::Manual {
                    ui.horizontal(|ui| {
                        keys.button(ui, Property::SunAltitude);
                        theme::row(ui, tr().altitude, |ui| {
                            theme::slider(
                                ui,
                                egui::Slider::new(&mut edit.sun.altitude, -10.0..=90.0).suffix("°"),
                            )
                        });
                    });
                    ui.horizontal(|ui| {
                        keys.button(ui, Property::SunAzimuth);
                        theme::row(ui, tr().azimuth, |ui| {
                            theme::slider(
                                ui,
                                egui::Slider::new(&mut edit.sun.azimuth, 0.0..=360.0).suffix("°"),
                            )
                        });
                    });
                } else {
                    sun_time_ui(ui, &mut edit.sun, &mut keys);
                }
                ui.horizontal(|ui| {
                    keys.button(ui, Property::SunAngularDiameter);
                    theme::row(ui, tr().size, |ui| {
                        theme::slider(
                            ui,
                            egui::Slider::new(&mut edit.sun.angular_diameter, 0.0..=10.0)
                                .suffix("°"),
                        )
                        .on_hover_text(tr().n_0_53_deg_is_the_real)
                    });
                });
                ui.horizontal(|ui| {
                    keys.button(ui, Property::SunIntensity);
                    theme::row(ui, tr().intensity, |ui| {
                        theme::slider(ui, egui::Slider::new(&mut edit.sun.intensity, 0.0..=4.0))
                    });
                });
                ui.horizontal(|ui| {
                    keys.button(ui, Property::SunSeenIntensity);
                    theme::row(ui, tr().seen, |ui| {
                        theme::slider(
                            ui,
                            egui::Slider::new(&mut edit.sun.seen_intensity, 0.0..=4.0),
                        )
                        .on_hover_text(tr().how_bright_the_disc_looks_path)
                    });
                });
                keys.spacer(ui, |ui| {
                    theme::row(ui, tr().disc, |ui| {
                        ui.checkbox(&mut edit.sun.draw_disc, "")
                            .on_hover_text(tr().hidden_the_sun_still_lights_the)
                    });
                });
                theme::rule(ui);
                theme::section(ui, tr().sky);
                keys.spacer(ui, |ui| {
                    theme::row(ui, tr().model, |ui| {
                        egui::ComboBox::from_id_salt("sky_model")
                            .selected_text(sky_label(edit.sky.model))
                            .show_ui(ui, |ui| {
                                for k in SkyKind::ALL {
                                    ui.selectable_value(&mut edit.sky.model, k, sky_label(k));
                                }
                            })
                            .response
                    });
                });
                match edit.sky.model {
                    SkyKind::Preetham | SkyKind::Nishita => {
                        ui.horizontal(|ui| {
                            keys.button(ui, Property::SkyTurbidity);
                            theme::row(ui, tr().haze, |ui| {
                                theme::slider(
                                    ui,
                                    egui::Slider::new(&mut edit.sky.turbidity, 1.7..=10.0),
                                )
                                .on_hover_text(tr().n_2_clear_6_hazy)
                            });
                        });
                    }
                    SkyKind::Solid => keys.spacer(ui, |ui| {
                        theme::row(ui, tr().colour, |ui| {
                            let mut c = edit.sky.color.to_array();
                            if ui.color_edit_button_rgb(&mut c).changed() {
                                edit.sky.color = glam::Vec3::from(c);
                            }
                        });
                    }),
                    SkyKind::Gradient => gradient_ui(ui, &mut edit.sky.gradient, &keys),
                    SkyKind::Hdri | SkyKind::Skybox => {
                        let map = &mut edit.sky.map;
                        let file_row = |ui: &mut egui::Ui, label: &str, path: &str| {
                            let mut clicked = false;
                            keys.spacer(ui, |ui| {
                                theme::row(ui, label, |ui| {
                                    let name = std::path::Path::new(path)
                                        .file_name()
                                        .map_or(tr().none.into(), |n| {
                                            n.to_string_lossy().into_owned()
                                        });
                                    ui.label(name);
                                    clicked = ui.button(tr().choose_dots).clicked();
                                });
                            });
                            clicked
                        };
                        if edit.sky.model == SkyKind::Hdri {
                            if file_row(ui, tr().image, &map.path) {
                                sky_pick = Some(None);
                            }
                            keys.spacer(ui, |ui| {
                                theme::row(ui, tr().projection, |ui| {
                                    theme::segmented(
                                        ui,
                                        &mut map.projection,
                                        &[
                                            (MapProjection::Equirectangular, tr().panorama),
                                            (MapProjection::Angular, tr().probe),
                                        ],
                                    )
                                });
                            });
                        } else {
                            keys.spacer(ui, |ui| {
                                theme::row(ui, tr().folder, |ui| {
                                    if ui
                                        .button(tr().choose_dots)
                                        .on_hover_text(tr().px_nz_or_right_back_images)
                                        .clicked()
                                    {
                                        skybox_folder = true;
                                    }
                                });
                            });
                            for (i, label) in [
                                tr().east,
                                tr().west,
                                tr().up,
                                tr().down,
                                tr().south,
                                tr().north,
                            ]
                            .into_iter()
                            .enumerate()
                            {
                                if file_row(ui, label, &map.faces[i]) {
                                    sky_pick = Some(Some(i));
                                }
                            }
                        }
                        ui.horizontal(|ui| {
                            keys.button(ui, Property::SkyMapYaw);
                            theme::row(ui, tr().yaw, |ui| {
                                theme::slider(
                                    ui,
                                    egui::Slider::new(&mut map.yaw, 0.0..=360.0).suffix("°"),
                                )
                            });
                        });
                        keys.spacer(ui, |ui| {
                            theme::row(ui, tr().pitch, |ui| {
                                theme::slider(
                                    ui,
                                    egui::Slider::new(&mut map.pitch, -90.0..=90.0).suffix("°"),
                                )
                            });
                        });
                        keys.spacer(ui, |ui| {
                            theme::row(ui, tr().roll, |ui| {
                                theme::slider(
                                    ui,
                                    egui::Slider::new(&mut map.roll, -180.0..=180.0).suffix("°"),
                                )
                            });
                        });
                        keys.spacer(ui, |ui| {
                            theme::row(ui, tr().mirror, |ui| ui.checkbox(&mut map.mirror, ""));
                        });
                    }
                }
                ui.horizontal(|ui| {
                    keys.button(ui, Property::SkyIntensity);
                    theme::row(ui, tr().intensity, |ui| {
                        theme::slider(ui, egui::Slider::new(&mut edit.sky.intensity, 0.0..=4.0))
                    });
                });
                ui.horizontal(|ui| {
                    keys.button(ui, Property::SkySeenIntensity);
                    theme::row(ui, tr().seen, |ui| {
                        theme::slider(
                            ui,
                            egui::Slider::new(&mut edit.sky.seen_intensity, 0.0..=4.0),
                        )
                        .on_hover_text(tr().how_bright_the_sky_looks_behind)
                    });
                });
                keys.spacer(ui, |ui| {
                    theme::row(ui, tr().transparent, |ui| {
                        ui.checkbox(&mut edit.sky.transparent, "")
                            .on_hover_text(tr().no_sky_behind_the_world_it)
                    });
                });
                theme::rule(ui);
                theme::section(ui, tr().clouds);
                clouds_ui(ui, &mut edit.clouds, &mut keys);
                theme::rule(ui);
                theme::section(ui, tr().weather);
                ui.horizontal(|ui| {
                    keys.button(ui, Property::WeatherRain);
                    theme::row(ui, tr().rain, |ui| {
                        theme::slider(ui, egui::Slider::new(&mut edit.weather.rain, 0.0..=1.0))
                    });
                });
                ui.weak(tr().shader_packs_only);
                theme::rule(ui);
                theme::section(ui, tr().night);
                night_ui(ui, &mut edit, &mut keys);
                theme::rule(ui);
                theme::section(ui, tr().block_light);
                ui.horizontal(|ui| {
                    keys.button(ui, Property::BlockLightStrength);
                    theme::row(ui, tr().strength, |ui| {
                        theme::slider(
                            ui,
                            egui::Slider::new(&mut edit.block_light.strength, 0.0..=4.0),
                        )
                        .on_hover_text(tr().path_tracer_only_2)
                    });
                });
                theme::rule(ui);
                theme::section(ui, tr().clip);
                let loaded = self
                    .session
                    .world
                    .as_ref()
                    .map(|w| *w.blocks.grid.selection());
                clip_ui(ui, &mut edit.clip, loaded, &mut keys);
                theme::rule(ui);
                theme::section(ui, tr().fog);
                let key_width = if keys.video { KEY_SIZE } else { 0.0 };
                fog_ui(
                    ui,
                    &mut edit.fog,
                    &mut |ui, p| keys.button(ui, p),
                    key_width,
                );
                theme::rule(ui);
                theme::section(ui, tr().water);
                water_ui(ui, &mut edit.water, &mut keys);
            }
            InspectorTab::Post => {
                theme::section(ui, tr().exposure);
                ui.horizontal(|ui| {
                    keys.button(ui, Property::CameraExposure);
                    theme::row(ui, tr().ev, |ui| {
                        theme::slider(
                            ui,
                            egui::Slider::new(&mut edit.camera.exposure, -6.0..=6.0).step_by(0.1),
                        )
                        .on_hover_text(tr().stops_before_tonemapping_not_in_the)
                    });
                });
                theme::rule(ui);
                theme::section(ui, tr().tonemapping);
                keys.spacer(ui, |ui| {
                    theme::row(ui, tr().curve, |ui| {
                        egui::ComboBox::from_id_salt("tonemapper")
                            .selected_text(edit.post.tonemapper.label())
                            .show_ui(ui, |ui| {
                                for t in aktis_scene::Tonemapper::ALL {
                                    ui.selectable_value(&mut edit.post.tonemapper, t, t.label());
                                }
                            })
                            .response
                            .on_hover_text(tr().path_tracer_and_preview_sky)
                    });
                });
                if passes {
                    theme::rule(ui);
                    theme::section(ui, tr().light_groups);
                    light_groups_ui(ui, &mut edit.post.light_groups, &mut keys);
                }
            }
            InspectorTab::Props => {
                let has_world = self.session.world.is_some();
                let items = self
                    .session
                    .world
                    .as_ref()
                    .map(|w| Arc::clone(&w.items))
                    .unwrap_or_default();
                prop_actions = props::props_ui(
                    ui,
                    &mut edit,
                    &mut self.props_state,
                    &mut keys,
                    has_world,
                    &items,
                );
            }
            InspectorTab::Materials => {
                let world = self.session.world.as_ref();
                let mut blocks: Vec<&str> = world
                    .map(|w| {
                        w.blocks
                            .grid
                            .states()
                            .iter()
                            .map(|(_, s)| s.name.as_str())
                            .collect()
                    })
                    .unwrap_or_default();
                blocks.sort_unstable();
                blocks.dedup();
                blocks.retain(|b| !b.ends_with(":air"));
                let candidates = super::materials::Candidates {
                    blocks,
                    tags: world.map(|w| w.tags.ids()).unwrap_or_default(),
                };
                ui.add_space(4.0);
                ui.weak(tr().path_tracer_only);
                // Inspect (M21 task 5): the next click in the viewport shows a block.
                let has_world = world.is_some();
                if !has_world {
                    self.inspect_pick = false;
                }
                let pick = theme::row(ui, tr().block, |ui| {
                    ui.add_enabled(
                        has_world,
                        egui::Button::selectable(self.inspect_pick, tr().inspect),
                    )
                    .on_hover_text(tr().click_a_block_in_the_viewport)
                });
                if pick.inner.clicked() {
                    self.inspect_pick = !self.inspect_pick;
                    self.focus_pick &= !self.inspect_pick;
                }
                super::materials::materials_ui(
                    ui,
                    &mut edit.materials,
                    &mut self.materials_state,
                    &candidates,
                );
            }
            InspectorTab::Render => {}
        }
        let clicked = keys.clicked;
        if let Some(corner) = iso_pick {
            let grid = self.session.world.as_ref().map(|w| &*w.blocks.grid);
            let target = iso::target(grid, &edit.camera);
            edit.camera = iso::preset(&edit.camera, corner, target);
        }
        // Diorama (M21 task 6): view, clip box and background in one edit (one undo step).
        if diorama && let Some(world) = &self.session.world {
            let (w, h) = self.canvas.size();
            iso::diorama(
                &mut edit,
                *world.blocks.grid.selection(),
                w as f32 / h as f32,
            );
        }
        // Projection, shape and mask aren't keyed: they go to the base scene.
        if edit.camera.projection != shown_before.camera.projection {
            self.scene.camera.projection = edit.camera.projection;
            // A 360° projection needs a 2:1 canvas, stacked stereo 1:1 (answer 3).
            panorama_canvas = true;
        }
        if let Some(ratio) = edit.camera.projection.canvas_ratio()
            && panorama_canvas
            && !self.canvas.has_ratio(ratio)
        {
            self.canvas = self.canvas.with_ratio(ratio, self.mode);
            self.session.viewport.invalidate();
        }
        if edit.camera.aperture_shape != shown_before.camera.aperture_shape {
            self.scene.camera.aperture_shape = edit.camera.aperture_shape;
        }
        animate::route_unkeyed(&mut self.scene, &edit);
        animate::route_edit(
            &mut self.timeline,
            &mut self.scene,
            &shown_before,
            &edit,
            self.playhead,
        );
        // After the edit is routed, so the chosen file isn't overwritten by the edit's.
        self.apply_prop_actions(prop_actions);
        if lens_pick {
            self.choose_aperture_mask();
        }
        if let Some(face) = sky_pick {
            self.choose_sky_map(face);
        }
        if skybox_folder {
            self.choose_skybox_folder();
        }
        for p in clicked {
            let shown = self.shown_scene();
            if self.timeline.track(p).is_some_and(|t| t.enabled) {
                animate::toggle_key_here(&mut self.timeline, p, &shown, self.playhead);
            } else {
                animate::stopwatch_on(&mut self.timeline, p, &shown, self.playhead);
            }
        }
    }
}

/// Light › Clouds (M12 task 8): on/off and size (not keyed), height and offset (keyable,
/// so they drift).
fn clouds_ui(ui: &mut egui::Ui, clouds: &mut aktis_scene::Clouds, keys: &mut Keys<'_>) {
    keys.spacer(ui, |ui| {
        theme::row(ui, tr().clouds, |ui| {
            ui.checkbox(&mut clouds.enabled, "")
                .on_hover_text(tr().the_pack_s_clouds_png_as_boxes)
        });
    });
    if !clouds.enabled {
        return;
    }
    ui.horizontal(|ui| {
        keys.button(ui, Property::CloudHeight);
        theme::row(ui, tr().height, |ui| {
            theme::slider(ui, egui::Slider::new(&mut clouds.height, -64.0..=512.0))
        });
    });
    keys.spacer(ui, |ui| {
        theme::row(ui, tr().size, |ui| {
            theme::slider(
                ui,
                egui::Slider::new(&mut clouds.size, aktis_scene::MIN_CLOUD_SIZE..=48.0),
            )
            .on_hover_text(tr().blocks_per_texel_12_in_the)
        });
    });
    for (property, label, value) in [
        (Property::CloudOffsetX, tr().offset_x, &mut clouds.offset_x),
        (Property::CloudOffsetZ, tr().offset_z, &mut clouds.offset_z),
    ] {
        ui.horizontal(|ui| {
            keys.button(ui, property);
            theme::row(ui, label, |ui| {
                ui.add(
                    egui::DragValue::new(value)
                        .speed(0.5)
                        .suffix(tr().sp_blocks),
                )
            });
        });
    }
}

/// The light-group mix (M15 task 4): strength and colour of the sun, sky and block light,
/// each keyable. Shown with the path tracer's Passes on.
fn light_groups_ui(ui: &mut egui::Ui, groups: &mut aktis_scene::LightGroups, keys: &mut Keys) {
    let rows = [
        (tr().sun, Property::PostSunStrength, Property::PostSunColor),
        (tr().sky, Property::PostSkyStrength, Property::PostSkyColor),
        (
            tr().block_light,
            Property::PostBlockStrength,
            Property::PostBlockColor,
        ),
    ];
    for (i, (label, strength, color)) in rows.into_iter().enumerate() {
        let group = match i {
            0 => &mut groups.sun,
            1 => &mut groups.sky,
            _ => &mut groups.block,
        };
        ui.horizontal(|ui| {
            keys.button(ui, strength);
            theme::row(ui, label, |ui| {
                theme::slider(
                    ui,
                    egui::Slider::new(&mut group.strength, 0.0..=aktis_scene::MAX_GROUP_STRENGTH),
                )
            });
        });
        ui.horizontal(|ui| {
            keys.button(ui, color);
            theme::row(ui, tr().colour, |ui| {
                let mut c = group.color.to_array();
                let r = ui.color_edit_button_rgb(&mut c);
                if r.changed() {
                    group.color = glam::Vec3::from(c);
                }
                r
            });
        });
    }
}

/// Light › Water (M13): waves, colour, clarity, murk and the water plane. Modes and
/// switches aren't keyed; the values are.
fn water_ui(ui: &mut egui::Ui, water: &mut aktis_scene::Water, keys: &mut Keys<'_>) {
    use aktis_scene::{WaterColorMode, WaveMode};
    keys.spacer(ui, |ui| {
        theme::row(ui, tr().waves, |ui| {
            theme::segmented(
                ui,
                &mut water.waves,
                &[
                    (WaveMode::Noise, tr().noise),
                    (WaveMode::Tiled, tr().tiled),
                    (WaveMode::Still, tr().still),
                ],
            )
        });
    });
    if water.waves != WaveMode::Still {
        ui.horizontal(|ui| {
            keys.button(ui, Property::WaterWaveHeight);
            theme::row(ui, tr().height, |ui| {
                theme::slider(
                    ui,
                    egui::Slider::new(&mut water.wave_height, 0.0..=0.5).suffix(tr().sp_blocks),
                )
            });
        });
        ui.horizontal(|ui| {
            keys.button(ui, Property::WaterWaveFrequency);
            theme::row(ui, tr().frequency, |ui| {
                theme::slider(
                    ui,
                    egui::Slider::new(&mut water.wave_frequency, 0.05..=2.0).logarithmic(true),
                )
                .on_hover_text(tr().waves_per_block)
            });
        });
    }
    keys.spacer(ui, |ui| {
        theme::row(ui, tr().colour, |ui| {
            theme::segmented(
                ui,
                &mut water.color_mode,
                &[
                    (WaterColorMode::Biome, tr().biome),
                    (WaterColorMode::Custom, tr().custom),
                ],
            )
        });
    });
    if water.color_mode == WaterColorMode::Custom {
        ui.horizontal(|ui| {
            keys.button(ui, Property::WaterColor);
            theme::row(ui, tr().custom, |ui| {
                let mut c = water.color.to_array();
                let r = ui.color_edit_button_rgb(&mut c);
                if r.changed() {
                    water.color = glam::Vec3::from(c);
                }
                r
            });
        });
    }
    ui.horizontal(|ui| {
        keys.button(ui, Property::WaterClarity);
        theme::row(ui, tr().clarity, |ui| {
            theme::slider(
                ui,
                egui::Slider::new(&mut water.clarity, 0.5..=64.0)
                    .logarithmic(true)
                    .suffix(tr().sp_blocks),
            )
            .on_hover_text(tr().depth_that_takes_on_the_water)
        });
    });
    ui.horizontal(|ui| {
        keys.button(ui, Property::WaterMurk);
        theme::row(ui, tr().murk, |ui| {
            theme::slider(
                ui,
                egui::Slider::new(&mut water.murk, 0.0..=0.5)
                    .logarithmic(true)
                    .smallest_positive(0.001),
            )
            .on_hover_text(tr().scattering_per_block_path_tracer_only)
        });
    });
    keys.spacer(ui, |ui| {
        theme::row(ui, tr().plane, |ui| {
            ui.checkbox(&mut water.plane.enabled, "")
                .on_hover_text(tr().endless_water_to_the_horizon)
        });
    });
    if water.plane.enabled {
        ui.horizontal(|ui| {
            keys.button(ui, Property::WaterPlaneHeight);
            theme::row(ui, tr().level, |ui| {
                ui.add(
                    egui::DragValue::new(&mut water.plane.height)
                        .range(-64.0..=320.0)
                        .speed(0.5),
                )
                .on_hover_text("Top water block; 62 = sea level")
            });
        });
        keys.spacer(ui, |ui| {
            theme::row(ui, tr().outside, |ui| {
                ui.checkbox(&mut water.plane.outside_only, "")
                    .on_hover_text(tr().only_where_no_terrain_is_loaded)
            });
        });
    }
}

/// The cutaway box (M18 task 3): on, its two corners and Fit (the loaded area).
fn clip_ui(
    ui: &mut egui::Ui,
    clip: &mut aktis_scene::Clip,
    loaded: Option<aktis_world::Selection>,
    keys: &mut Keys<'_>,
) {
    keys.spacer(ui, |ui| {
        theme::row(ui, tr().on, |ui| {
            let r = ui.checkbox(&mut clip.enabled, "");
            if r.changed()
                && clip.enabled
                && clip.min == clip.max
                && let Some(s) = loaded
            {
                fit_clip(clip, s);
            }
            r
        });
    });
    if !clip.enabled {
        return;
    }
    for (property, name) in [(Property::ClipMin, tr().min), (Property::ClipMax, tr().max)] {
        let corner = if property == Property::ClipMin {
            &mut clip.min
        } else {
            &mut clip.max
        };
        ui.horizontal(|ui| {
            keys.button(ui, property);
            theme::row(ui, name, |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for v in [&mut corner.x, &mut corner.y, &mut corner.z] {
                    ui.add(egui::DragValue::new(v).speed(0.25).fixed_decimals(0));
                }
            });
        });
    }
    if let Some(s) = loaded {
        keys.spacer(ui, |ui| {
            theme::row(ui, "", |ui| {
                if ui
                    .small_button(tr().fit)
                    .on_hover_text(tr().the_loaded_area)
                    .clicked()
                {
                    fit_clip(clip, s);
                }
            });
        });
    }
}

/// Sets the clip box to the loaded area.
fn fit_clip(clip: &mut aktis_scene::Clip, s: aktis_world::Selection) {
    clip.min = s.min.as_vec3();
    clip.max = s.max.as_vec3();
}

/// Names of the moon phases, 0–7 (Minecraft's numbering, as `aktis_scene::Night::phase`).
fn moon_phase_names() -> [&'static str; 8] {
    [
        tr().full,
        tr().waning_gibbous,
        tr().last_quarter,
        tr().waning_crescent,
        tr().new,
        tr().waxing_crescent,
        tr().first_quarter,
        tr().waxing_gibbous,
    ]
}

/// Light › Night (M12 task 10): moon brightness, its phase (set, or from the date with a
/// sun from time) and the stars. Path tracer only, not keyable.
fn night_ui(ui: &mut egui::Ui, scene: &mut Scene, keys: &mut Keys<'_>) {
    keys.spacer(ui, |ui| {
        theme::row(ui, tr().moon, |ui| {
            theme::slider(ui, egui::Slider::new(&mut scene.night.moon, 0.0..=4.0))
                .on_hover_text(tr().lights_the_scene_once_the_sun)
        });
    });
    if scene.sun.mode == SunMode::Manual {
        keys.spacer(ui, |ui| {
            theme::row(ui, tr().phase, |ui| {
                theme::slider(
                    ui,
                    egui::Slider::new(&mut scene.night.phase, 0..=7).custom_formatter(|v, _| {
                        moon_phase_names()[(v as usize).min(7)].to_owned()
                    }),
                )
            });
        });
    } else {
        let phase = moon_phase_names()[usize::from(scene.moon_phase())];
        keys.spacer(ui, |ui| {
            theme::row(ui, tr().phase, |ui| ui.label(theme::num(phase)));
        });
    }
    keys.spacer(ui, |ui| {
        theme::row(ui, tr().stars, |ui| {
            theme::slider(ui, egui::Slider::new(&mut scene.night.stars, 0.0..=4.0))
        });
    });
}

/// Light › Sun with Position › Time: place, date and the keyable time, then the position
/// they give (read only).
fn sun_time_ui(ui: &mut egui::Ui, sun: &mut Sun, keys: &mut Keys<'_>) {
    keys.spacer(ui, |ui| {
        theme::row(ui, tr().latitude, |ui| {
            theme::slider(
                ui,
                egui::Slider::new(&mut sun.latitude, -90.0..=90.0).suffix("°"),
            )
            .on_hover_text(tr().north_positive)
        });
    });
    keys.spacer(ui, |ui| {
        theme::row(ui, tr().longitude, |ui| {
            theme::slider(
                ui,
                egui::Slider::new(&mut sun.longitude, -180.0..=180.0).suffix("°"),
            )
            .on_hover_text(tr().east_positive_sets_the_time_zone)
        });
    });
    keys.spacer(ui, |ui| {
        theme::row(ui, tr().date, |ui| {
            let (mut y, mut m, mut d) = aktis_scene::solar::parse_date(&sun.date)
                .or_else(|| aktis_scene::solar::parse_date(aktis_scene::DEFAULT_DATE))
                .expect("the default date parses");
            let mut changed = ui
                .add(egui::DragValue::new(&mut y).range(1..=9999).speed(0.2))
                .changed();
            changed |= ui
                .add(egui::DragValue::new(&mut m).range(1..=12).speed(0.1))
                .changed();
            let last = aktis_scene::solar::days_in_month(y, m);
            changed |= ui
                .add(egui::DragValue::new(&mut d).range(1..=last).speed(0.2))
                .changed();
            if changed {
                sun.date = format!("{y:04}-{m:02}-{:02}", d.min(last));
            }
        });
    });
    ui.horizontal(|ui| {
        keys.button(ui, Property::SunTime);
        theme::row(ui, tr().time, |ui| {
            theme::slider(
                ui,
                egui::Slider::new(&mut sun.time, 0.0..=24.0)
                    .custom_formatter(|h, _| {
                        let minutes = (h * 60.0).round() as i64;
                        format!("{:02}:{:02}", minutes / 60, minutes % 60)
                    })
                    .custom_parser(|text| {
                        let (h, m) = text.split_once(':').unwrap_or((text, "0"));
                        Some(h.trim().parse::<f64>().ok()? + m.trim().parse::<f64>().ok()? / 60.0)
                    }),
            )
        });
    });
    let (azimuth, altitude) = sun.position();
    keys.spacer(ui, |ui| {
        theme::row(ui, tr().altitude, |ui| {
            ui.label(theme::num(format!("{altitude:.1}°")))
        });
    });
    keys.spacer(ui, |ui| {
        theme::row(ui, tr().azimuth, |ui| {
            ui.label(theme::num(format!("{azimuth:.1}°")))
        });
    });
}

/// The Sky › Model menu's name for a sky model.
fn sky_label(kind: SkyKind) -> &'static str {
    match kind {
        SkyKind::Nishita => tr().physical,
        SkyKind::Preetham => tr().preetham,
        SkyKind::Solid => tr().colour,
        SkyKind::Gradient => tr().gradient,
        SkyKind::Hdri => tr().hdri,
        SkyKind::Skybox => tr().skybox,
    }
}

/// The gradient sky's editor: a strip from straight down (left) to straight up (right),
/// then one row per stop (elevation, colour, remove) and an Add button.
fn gradient_ui(ui: &mut egui::Ui, gradient: &mut Vec<GradientStop>, keys: &Keys<'_>) {
    // Rows keep the stored order (sorting mid-drag would swap rows under the pointer);
    // the strip shows the cleaned-up stops the renderer uses.
    let mut stops = std::mem::take(gradient);
    if stops.len() < aktis_scene::MIN_GRADIENT_STOPS {
        stops = Sky::default().gradient;
    }
    stops.truncate(aktis_scene::MAX_GRADIENT_STOPS);
    let shown = Sky {
        gradient: stops.clone(),
        ..Sky::default()
    }
    .gradient_stops();
    keys.spacer(ui, |ui| {
        theme::row(ui, tr().gradient, |ui| {
            let width = ui.available_width().max(40.0);
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(width, 14.0), egui::Sense::hover());
            let mut mesh = egui::Mesh::default();
            const STEPS: usize = 48;
            for i in 0..=STEPS {
                let f = i as f32 / STEPS as f32;
                let c = aktis_render::sky::env::gradient_color(&shown, f * 180.0 - 90.0);
                let color = egui::Color32::from(egui::Rgba::from_rgb(c.x, c.y, c.z));
                let x = rect.left() + f * rect.width();
                mesh.colored_vertex(egui::pos2(x, rect.top()), color);
                mesh.colored_vertex(egui::pos2(x, rect.bottom()), color);
                if i > 0 {
                    let k = (2 * i) as u32;
                    mesh.add_triangle(k - 2, k - 1, k);
                    mesh.add_triangle(k - 1, k, k + 1);
                }
            }
            ui.painter().add(mesh);
            ui.painter().rect_stroke(
                rect,
                2.0,
                egui::Stroke::new(1.0, theme::LINE),
                egui::StrokeKind::Inside,
            );
            response.on_hover_text(tr().down_to_up)
        });
    });
    let mut remove = None;
    let can_remove = stops.len() > aktis_scene::MIN_GRADIENT_STOPS;
    for (i, stop) in stops.iter_mut().enumerate() {
        keys.spacer(ui, |ui| {
            theme::row(ui, &fill(tr().stop_n, &[("i", &(i + 1))]), |ui| {
                ui.add(
                    egui::DragValue::new(&mut stop.elevation)
                        .range(-90.0..=90.0)
                        .speed(0.5)
                        .suffix("°"),
                );
                let mut c = stop.color.to_array();
                if ui.color_edit_button_rgb(&mut c).changed() {
                    stop.color = glam::Vec3::from(c);
                }
                if ui
                    .add_enabled(can_remove, egui::Button::new("−"))
                    .on_hover_text(tr().remove)
                    .clicked()
                {
                    remove = Some(i);
                }
            });
        });
    }
    if let Some(i) = remove {
        stops.remove(i);
    }
    if stops.len() < aktis_scene::MAX_GRADIENT_STOPS {
        keys.spacer(ui, |ui| {
            theme::row(ui, "", |ui| {
                if ui.button(tr().add_stop).clicked() {
                    // Halfway into the widest gap, coloured as the sky is there.
                    let (a, b) = shown
                        .windows(2)
                        .map(|w| (w[0].elevation, w[1].elevation))
                        .max_by(|x, y| (x.1 - x.0).total_cmp(&(y.1 - y.0)))
                        .unwrap_or((0.0, 90.0));
                    let elevation = (a + b) / 2.0;
                    let color = aktis_render::sky::env::gradient_color(&shown, elevation);
                    stops.push(GradientStop { elevation, color });
                }
            });
        });
    }
    *gradient = stops;
}

/// The Projection menu's name for a projection.
fn projection_label(projection: Projection) -> &'static str {
    match projection {
        Projection::Perspective => tr().perspective,
        Projection::Orthographic => tr().orthographic,
        Projection::Fisheye => tr().fisheye,
        Projection::Stereographic => tr().stereographic,
        Projection::Equirectangular => "360°",
        Projection::PanoramicSlot => tr().panoramic,
        Projection::OdsLeft => tr().vr_left,
        Projection::OdsRight => tr().vr_right,
        Projection::OdsStacked => tr().vr_both,
    }
}

/// The FOV slider's top for a projection; `None` when it has no field of view
/// (orthographic, 360°).
fn fov_max(projection: Projection) -> Option<f32> {
    match projection {
        Projection::Perspective => Some(110.0),
        Projection::Fisheye => Some(360.0),
        Projection::Stereographic => Some(300.0),
        Projection::PanoramicSlot => Some(150.0),
        Projection::Orthographic
        | Projection::Equirectangular
        | Projection::OdsLeft
        | Projection::OdsRight
        | Projection::OdsStacked => None,
    }
}

/// The Shape menu's name for an aperture shape.
fn shape_label(shape: ApertureShape) -> &'static str {
    match shape {
        ApertureShape::Circle => tr().circle,
        ApertureShape::Hexagon => tr().hexagon,
        ApertureShape::Pentagon => tr().pentagon,
        ApertureShape::Star => tr().star,
        ApertureShape::Gaussian => tr().soft,
        ApertureShape::Mask => tr().image,
    }
}

impl AktisApp {
    /// Image › Choose…: copies a PNG into the project's `lens/` folder (saving an untitled
    /// project first) and makes it the aperture mask.
    fn choose_aperture_mask(&mut self) {
        let Some(picked) = rfd::FileDialog::new()
            .set_title(tr().aperture_image)
            .add_filter(tr().png_image, &["png"])
            .pick_file()
        else {
            return;
        };
        if self.project_root().is_none() && !self.save_project() {
            return;
        }
        let Some(root) = self.project_root() else {
            return;
        };
        match crate::lens::import(&root, &picked) {
            Ok(rel) => self.scene.camera.aperture_mask = rel,
            Err(e) => self.project_notes = vec![(true, fill(tr().aperture_image_2, &[("e", &e)]))],
        }
    }

    /// Keeps the path tracer's aperture mask in step with the shown camera's
    /// `aperture_mask` (read again when the path or the project folder changes).
    pub(in crate::app) fn sync_aperture_mask(&mut self) {
        let wanted = crate::lens::resolve(
            &self.shown_scene().camera.aperture_mask,
            self.project_root().as_deref(),
        );
        if wanted == self.aperture_mask_loaded {
            return;
        }
        let mask = wanted.as_deref().and_then(|p| match crate::lens::load(p) {
            Ok(m) => Some(m),
            Err(e) => {
                log::warn!("aperture image: {e}");
                self.project_notes = vec![(true, fill(tr().aperture_image_2, &[("e", &e)]))];
                None
            }
        });
        self.session.path_tracer.set_aperture_mask(mask);
        self.aperture_mask_loaded = wanted;
    }

    /// Skybox › Folder › Choose…: finds the six faces in a folder, copies them into the
    /// project's `sky/` folder (saving an untitled project first) and sets them.
    fn choose_skybox_folder(&mut self) {
        let Some(folder) = rfd::FileDialog::new()
            .set_title(tr().skybox_folder)
            .pick_folder()
        else {
            return;
        };
        let faces = match crate::sky_map::find_faces(&folder) {
            Ok(f) => f,
            Err(e) => {
                self.project_notes = vec![(true, fill(tr().skybox_2, &[("e", &e)]))];
                return;
            }
        };
        if self.project_root().is_none() && !self.save_project() {
            return;
        }
        let Some(root) = self.project_root() else {
            return;
        };
        let mut imported = Vec::with_capacity(6);
        for face in &faces {
            match crate::sky_map::import(&root, face) {
                Ok(rel) => imported.push(rel),
                Err(e) => {
                    self.project_notes = vec![(true, fill(tr().skybox_2, &[("e", &e)]))];
                    return;
                }
            }
        }
        self.scene.sky.map.faces = imported.try_into().expect("six faces");
    }

    /// Sky › Image (or a skybox face) › Choose…: copies an HDR, EXR or PNG into the
    /// project's `sky/` folder (saving an untitled project first) and sets it as the image
    /// sky (`face` = `None`) or as skybox face `face`.
    fn choose_sky_map(&mut self, face: Option<usize>) {
        let Some(picked) = rfd::FileDialog::new()
            .set_title(tr().sky_image)
            .add_filter(tr().hdr_exr_or_png, &crate::sky_map::EXTENSIONS)
            .pick_file()
        else {
            return;
        };
        if self.project_root().is_none() && !self.save_project() {
            return;
        }
        let Some(root) = self.project_root() else {
            return;
        };
        match (crate::sky_map::import(&root, &picked), face) {
            (Ok(rel), Some(i)) => self.scene.sky.map.faces[i] = rel,
            (Ok(rel), None) => self.scene.sky.map.path = rel,
            (Err(e), _) => self.project_notes = vec![(true, fill(tr().sky_image_2, &[("e", &e)]))],
        }
    }

    /// Keeps the engines' image sky in step with the shown scene's `sky.map` (read again
    /// when the file, its projection or the project folder changes; only for an image sky).
    pub(in crate::app) fn sync_sky_map(&mut self) {
        let scene = self.shown_scene();
        let root = self.project_root();
        let resolve = |p: &str| crate::sky_map::resolve(p, root.as_deref());
        let wanted = match scene.sky.model {
            SkyKind::Hdri => {
                resolve(&scene.sky.map.path).map(|p| (vec![p], scene.sky.map.projection))
            }
            SkyKind::Skybox => scene
                .sky
                .map
                .faces
                .iter()
                .map(|f| resolve(f))
                .collect::<Option<Vec<_>>>()
                .map(|faces| (faces, MapProjection::Equirectangular)),
            // Keep a loaded map while another sky is chosen, so switching back is instant.
            _ => return,
        };
        if wanted == self.sky_map_loaded {
            return;
        }
        let map = wanted.as_ref().and_then(|(paths, projection)| {
            let loaded = if paths.len() == 6 {
                crate::sky_map::load_skybox(paths)
            } else {
                crate::sky_map::load(&paths[0], *projection)
            };
            match loaded {
                Ok(m) => Some(m),
                Err(e) => {
                    log::warn!("sky image: {e}");
                    self.project_notes = vec![(true, fill(tr().sky_image_2, &[("e", &e)]))];
                    None
                }
            }
        });
        self.session.path_tracer.set_sky_image(map.clone());
        self.session.preview.set_sky_image(map);
        self.sky_map_loaded = wanted;
    }
}
