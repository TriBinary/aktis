//! The Inspector (M9 task 7, ADR 0022): the right panel's Camera, Light, Render and Post
//! tabs. In Video projects each animatable field has a ◆ in front of it: it adds or removes
//! the key at the playhead, turning the value's animation on first when it's off.

use aktis_scene::{ApertureShape, Projection};

use crate::iso;
use aktis_scene::timeline::Property;

use super::panels::fog_ui;
use super::*;
use crate::timeline_panel::{Icon, icon};

/// The Inspector's tabs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::app) enum InspectorTab {
    /// Camera position, roll, field of view, fly speed.
    #[default]
    Camera,
    /// Sun, sky and fog.
    Light,
    /// The engine's controls, Save PNG, the Viewport section.
    Render,
    /// Exposure.
    Post,
}

impl InspectorTab {
    const ALL: [Self; 4] = [Self::Camera, Self::Light, Self::Render, Self::Post];

    fn label(self) -> &'static str {
        match self {
            Self::Camera => "Camera",
            Self::Light => "Light",
            Self::Render => "Render",
            Self::Post => "Post",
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
            (true, true) => "Remove key",
            (true, false) => "Add key",
            (false, _) => "Animate",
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
        None => (false, "No saved player"),
        Some(p) if p.dimension != overworld => (false, "Player is in another dimension"),
        Some(_) => (true, ""),
    };
    let mut clicked = false;
    ui.horizontal(|ui| {
        if video {
            ui.allocate_exact_size(egui::vec2(KEY_SIZE, KEY_SIZE), egui::Sense::hover());
        }
        theme::row(ui, "", |ui| {
            clicked = ui
                .add_enabled(enabled, egui::Button::new("To player").small())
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
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(12, 4))
                    .show(ui, |ui| {
                        if self.inspector_tab == InspectorTab::Render {
                            if job {
                                ui.add_space(6.0);
                                ui.weak("Rendering");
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
        let mut lens_pick = false;
        let mut iso_pick = None;
        let mut panorama_canvas = false;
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
                    theme::row(ui, "Position", |ui| {
                        ui.label(theme::num(format!(
                            "{:.1}  {:.1}  {:.1}",
                            cam.position.x, cam.position.y, cam.position.z
                        )));
                    });
                });
                ui.horizontal(|ui| {
                    keys.button(ui, Property::CameraYaw);
                    theme::row(ui, "Yaw", |ui| {
                        ui.label(theme::num(format!("{:.1}°", cam.yaw)))
                    });
                });
                ui.horizontal(|ui| {
                    keys.button(ui, Property::CameraPitch);
                    theme::row(ui, "Pitch", |ui| {
                        ui.label(theme::num(format!("{:.1}°", cam.pitch)))
                    });
                });
                ui.horizontal(|ui| {
                    keys.button(ui, Property::CameraRoll);
                    theme::row(ui, "Roll", |ui| {
                        theme::slider(
                            ui,
                            egui::Slider::new(&mut cam.roll, -180.0..=180.0).suffix("°"),
                        )
                    });
                });
                keys.spacer(ui, |ui| {
                    theme::row(ui, "Projection", |ui| {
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
                            .on_hover_text("Fisheye, panoramas and VR: path tracer only")
                    });
                });
                if let Some(ratio) = cam.projection.canvas_ratio() {
                    keys.spacer(ui, |ui| {
                        theme::row(ui, "", |ui| {
                            if self.canvas.has_ratio(ratio) {
                                ui.weak(format!("Canvas set to {ratio}:1"));
                            } else {
                                theme::warn(ui, format!("Canvas isn't {ratio}:1"));
                                if ui.small_button("Fix").clicked() {
                                    panorama_canvas = true;
                                }
                            }
                        });
                    });
                }
                if cam.projection.is_stereo() {
                    ui.horizontal(|ui| {
                        keys.button(ui, Property::CameraEyeSeparation);
                        theme::row(ui, "Eye gap", |ui| {
                            theme::slider(ui, egui::Slider::new(&mut cam.eye_separation, 0.0..=1.0))
                                .on_hover_text("Distance between the eyes in blocks")
                        });
                    });
                }
                if cam.projection == Projection::Orthographic {
                    ui.horizontal(|ui| {
                        keys.button(ui, Property::CameraOrthoHeight);
                        theme::row(ui, "Height", |ui| {
                            theme::slider(
                                ui,
                                egui::Slider::new(
                                    &mut cam.ortho_height,
                                    aktis_scene::MIN_ORTHO_HEIGHT..=1024.0,
                                )
                                .logarithmic(true),
                            )
                            .on_hover_text("View height in blocks")
                        });
                    });
                } else if let Some(max) = fov_max(cam.projection) {
                    ui.horizontal(|ui| {
                        keys.button(ui, Property::CameraFovY);
                        theme::row(ui, "FOV", |ui| {
                            theme::slider(
                                ui,
                                egui::Slider::new(&mut cam.fov_y, 30.0..=max).suffix("°"),
                            )
                        });
                    });
                }
                keys.spacer(ui, |ui| {
                    theme::row(ui, "Isometric", |ui| {
                        for corner in iso::Corner::ALL {
                            if ui
                                .small_button(corner.label())
                                .on_hover_text("Orthographic view from this corner")
                                .clicked()
                            {
                                iso_pick = Some(corner);
                            }
                        }
                    });
                });
                for (property, label, value) in [
                    (Property::CameraShiftX, "Shift X", &mut cam.shift_x),
                    (Property::CameraShiftY, "Shift Y", &mut cam.shift_y),
                ] {
                    ui.horizontal(|ui| {
                        keys.button(ui, property);
                        theme::row(ui, label, |ui| {
                            theme::slider(ui, egui::Slider::new(value, -1.0..=1.0)).on_hover_text(
                                "Moves the frame in image heights; lines stay straight",
                            )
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
                    theme::row(ui, "Fly speed", |ui| {
                        theme::slider(
                            ui,
                            egui::Slider::new(&mut self.fly.speed, 0.5..=500.0).logarithmic(true),
                        )
                    });
                });
                theme::rule(ui);
                theme::section(ui, "Lens");
                let cam = &mut edit.camera;
                ui.horizontal(|ui| {
                    keys.button(ui, Property::CameraAperture);
                    theme::row(ui, "Aperture", |ui| {
                        theme::slider(ui, egui::Slider::new(&mut cam.aperture, 0.0..=2.0))
                            .on_hover_text(
                                "Lens radius in blocks; 0 is all sharp. Path tracer only",
                            )
                    });
                });
                ui.horizontal(|ui| {
                    keys.button(ui, Property::CameraFocusDistance);
                    theme::row(ui, "Focus", |ui| {
                        theme::slider(
                            ui,
                            egui::Slider::new(
                                &mut cam.focus_distance,
                                aktis_scene::MIN_FOCUS_DISTANCE..=1024.0,
                            )
                            .logarithmic(true),
                        )
                        .on_hover_text("Distance in focus, in blocks. Path tracer only")
                    });
                });
                let has_world = self.session.world.is_some();
                if !has_world {
                    self.focus_pick = false;
                }
                keys.spacer(ui, |ui| {
                    let pick = theme::row(ui, "", |ui| {
                        ui.add_enabled(has_world, egui::Button::selectable(self.focus_pick, "Pick"))
                            .on_hover_text("Click a block in the viewport to focus on it")
                    });
                    if pick.inner.clicked() {
                        self.focus_pick = !self.focus_pick;
                    }
                });
                let cam = &mut edit.camera;
                keys.spacer(ui, |ui| {
                    theme::row(ui, "Shape", |ui| {
                        egui::ComboBox::from_id_salt("aperture_shape")
                            .selected_text(shape_label(cam.aperture_shape))
                            .show_ui(ui, |ui| {
                                for s in ApertureShape::ALL {
                                    ui.selectable_value(&mut cam.aperture_shape, s, shape_label(s));
                                }
                            })
                            .response
                            .on_hover_text("Shape of the blur of bright points. Path tracer only")
                    });
                });
                if cam.aperture_shape == ApertureShape::Mask {
                    keys.spacer(ui, |ui| {
                        theme::row(ui, "Image", |ui| {
                            let name = std::path::Path::new(&cam.aperture_mask)
                                .file_name()
                                .map_or("None".into(), |n| n.to_string_lossy().into_owned());
                            ui.label(name);
                            if ui.button("Choose…").clicked() {
                                lens_pick = true;
                            }
                        });
                    });
                }
                theme::rule(ui);
                ui.collapsing(egui::RichText::new("Controls").color(theme::DIM), |ui| {
                    for (key, what) in [
                        ("W A S D", "Move"),
                        ("Space / Shift", "Up / down"),
                        ("Ctrl", "Faster"),
                        ("Right-drag", "Look"),
                        ("Scroll", "Speed"),
                    ] {
                        theme::row(ui, key, |ui| ui.label(what));
                    }
                });
            }
            InspectorTab::Light => {
                theme::section(ui, "Sun");
                ui.horizontal(|ui| {
                    keys.button(ui, Property::SunAltitude);
                    theme::row(ui, "Altitude", |ui| {
                        theme::slider(
                            ui,
                            egui::Slider::new(&mut edit.sun.altitude, -10.0..=90.0).suffix("°"),
                        )
                    });
                });
                ui.horizontal(|ui| {
                    keys.button(ui, Property::SunAzimuth);
                    theme::row(ui, "Azimuth", |ui| {
                        theme::slider(
                            ui,
                            egui::Slider::new(&mut edit.sun.azimuth, 0.0..=360.0).suffix("°"),
                        )
                    });
                });
                ui.horizontal(|ui| {
                    keys.button(ui, Property::SunAngularDiameter);
                    theme::row(ui, "Size", |ui| {
                        theme::slider(
                            ui,
                            egui::Slider::new(&mut edit.sun.angular_diameter, 0.0..=10.0)
                                .suffix("°"),
                        )
                        .on_hover_text("0.53° is the real sun. Path tracer only")
                    });
                });
                ui.horizontal(|ui| {
                    keys.button(ui, Property::SkyTurbidity);
                    theme::row(ui, "Haze", |ui| {
                        theme::slider(ui, egui::Slider::new(&mut edit.sky.turbidity, 1.7..=10.0))
                            .on_hover_text("2 clear, 6 hazy. Path tracer only")
                    });
                });
                theme::rule(ui);
                theme::section(ui, "Fog");
                fog_ui(ui, &mut edit.fog, &mut |ui, p| keys.button(ui, p));
            }
            InspectorTab::Post => {
                theme::section(ui, "Exposure");
                ui.horizontal(|ui| {
                    keys.button(ui, Property::CameraExposure);
                    theme::row(ui, "EV", |ui| {
                        theme::slider(
                            ui,
                            egui::Slider::new(&mut edit.camera.exposure, -6.0..=6.0).step_by(0.1),
                        )
                        .on_hover_text("Stops before tonemapping. Not in the preview")
                    });
                });
            }
            InspectorTab::Render => {}
        }
        let clicked = keys.clicked;
        if let Some(corner) = iso_pick {
            let grid = self.session.world.as_ref().map(|w| &*w.blocks.grid);
            let target = iso::target(grid, &edit.camera);
            edit.camera = iso::preset(&edit.camera, corner, target);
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
        if lens_pick {
            self.choose_aperture_mask();
        }
        animate::route_edit(
            &mut self.timeline,
            &mut self.scene,
            &shown_before,
            &edit,
            self.playhead,
        );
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

/// The Projection menu's name for a projection.
fn projection_label(projection: Projection) -> &'static str {
    match projection {
        Projection::Perspective => "Perspective",
        Projection::Orthographic => "Orthographic",
        Projection::Fisheye => "Fisheye",
        Projection::Stereographic => "Stereographic",
        Projection::Equirectangular => "360°",
        Projection::PanoramicSlot => "Panoramic",
        Projection::OdsLeft => "VR left",
        Projection::OdsRight => "VR right",
        Projection::OdsStacked => "VR both",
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
        ApertureShape::Circle => "Circle",
        ApertureShape::Hexagon => "Hexagon",
        ApertureShape::Pentagon => "Pentagon",
        ApertureShape::Star => "Star",
        ApertureShape::Gaussian => "Soft",
        ApertureShape::Mask => "Image",
    }
}

impl AktisApp {
    /// Image › Choose…: copies a PNG into the project's `lens/` folder (saving an untitled
    /// project first) and makes it the aperture mask.
    fn choose_aperture_mask(&mut self) {
        let Some(picked) = rfd::FileDialog::new()
            .set_title("Aperture image")
            .add_filter("PNG image", &["png"])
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
            Err(e) => self.project_notes = vec![(true, format!("Aperture image: {e}"))],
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
                self.project_notes = vec![(true, format!("Aperture image: {e}"))];
                None
            }
        });
        self.session.path_tracer.set_aperture_mask(mask);
        self.aperture_mask_loaded = wanted;
    }
}
