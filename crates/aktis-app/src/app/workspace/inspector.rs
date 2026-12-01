//! The Inspector (M9 task 7, ADR 0022): the right panel's Camera, Light, Render and Post
//! tabs. In Video projects each animatable field has a ◆ in front of it: it adds or removes
//! the key at the playhead, turning the value's animation on first when it's off.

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
            (true, true) => "Remove the key at the playhead",
            (true, false) => "Add a key at the playhead",
            (false, _) => "Animate this value: adds a key at the playhead",
        };
        if icon(ui, Icon::Key(here), true)
            .on_hover_text(hover)
            .clicked()
        {
            self.clicked.push(p);
        }
    }
}

impl AktisApp {
    /// The right panel: tab bar, then the chosen tab.
    pub(in crate::app) fn inspector_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for tab in InspectorTab::ALL {
                ui.selectable_value(&mut self.inspector_tab, tab, tab.label());
            }
        });
        ui.separator();
        let job = self.job_active();
        egui::ScrollArea::vertical().show(ui, |ui| {
            if self.inspector_tab == InspectorTab::Render {
                ui.add_enabled_ui(!job, |ui| self.render_settings_ui(ui));
                if job {
                    ui.weak("Locked while the render job holds the engines.");
                }
                ui.separator();
                self.output_ui(ui);
            } else {
                self.scene_tab_ui(ui);
            }
        });
    }

    /// Camera, Light and Post: they edit the shown scene; changes go to keys or the base
    /// (`animate::route_edit`), and ◆ clicks to the timeline.
    fn scene_tab_ui(&mut self, ui: &mut egui::Ui) {
        let shown_before = self.shown_scene();
        let mut edit = shown_before.clone();
        let mut keys = Keys {
            video: self.mode == ProjectMode::Video,
            timeline: &self.timeline,
            playhead: self.playhead,
            clicked: Vec::new(),
        };
        match self.inspector_tab {
            InspectorTab::Camera => {
                let cam = &mut edit.camera;
                ui.horizontal(|ui| {
                    keys.button(ui, Property::CameraPosition);
                    ui.label(format!(
                        "Position {:.1}, {:.1}, {:.1}",
                        cam.position.x, cam.position.y, cam.position.z
                    ));
                });
                ui.horizontal(|ui| {
                    keys.button(ui, Property::CameraYaw);
                    keys.button(ui, Property::CameraPitch);
                    ui.label(format!("Yaw {:.1}°, pitch {:.1}°", cam.yaw, cam.pitch));
                });
                ui.horizontal(|ui| {
                    keys.button(ui, Property::CameraRoll);
                    ui.add(egui::Slider::new(&mut cam.roll, -180.0..=180.0).text("Roll (°)"))
                        .on_hover_text(
                            "Tilts the camera around its view direction; positive turns it \
                             clockwise. 0 = level. The fly camera keeps the roll.",
                        );
                });
                ui.horizontal(|ui| {
                    keys.button(ui, Property::CameraFovY);
                    ui.add(egui::Slider::new(&mut cam.fov_y, 30.0..=110.0).text("FOV"))
                        .on_hover_text("Vertical field of view: it stays when the canvas changes.");
                });
                ui.add(
                    egui::Slider::new(&mut self.fly.speed, 0.5..=500.0)
                        .logarithmic(true)
                        .text("Speed"),
                );
                ui.separator();
                ui.collapsing("Controls", |ui| {
                    ui.label("W A S D: move");
                    ui.label("Space / Shift: up / down");
                    ui.label("Ctrl: move faster");
                    ui.label("Right-drag: look around");
                    ui.label("Scroll: change speed");
                });
            }
            InspectorTab::Light => {
                ui.heading("Sun");
                ui.horizontal(|ui| {
                    keys.button(ui, Property::SunAltitude);
                    ui.add(
                        egui::Slider::new(&mut edit.sun.altitude, -10.0..=90.0).text("Altitude"),
                    );
                });
                ui.horizontal(|ui| {
                    keys.button(ui, Property::SunAzimuth);
                    ui.add(egui::Slider::new(&mut edit.sun.azimuth, 0.0..=360.0).text("Azimuth"));
                });
                ui.horizontal(|ui| {
                    keys.button(ui, Property::SunAngularDiameter);
                    ui.add(
                        egui::Slider::new(&mut edit.sun.angular_diameter, 0.0..=10.0)
                            .text("Size (°)"),
                    )
                    .on_hover_text(
                        "Apparent sun diameter: 0.53° is the real sun; larger = softer \
                         shadows. Path tracer only.",
                    );
                });
                ui.horizontal(|ui| {
                    keys.button(ui, Property::SkyTurbidity);
                    ui.add(egui::Slider::new(&mut edit.sky.turbidity, 1.7..=10.0).text("Haze"))
                        .on_hover_text(
                            "Atmospheric turbidity: 2 very clear, 3 clear, 6 hazy. Path tracer \
                             only.",
                        );
                });
                ui.separator();
                ui.heading("Fog");
                fog_ui(ui, &mut edit.fog, &mut |ui, p| keys.button(ui, p));
            }
            InspectorTab::Post => {
                ui.horizontal(|ui| {
                    keys.button(ui, Property::CameraExposure);
                    ui.add(
                        egui::Slider::new(&mut edit.camera.exposure, -6.0..=6.0)
                            .step_by(0.1)
                            .text("Exposure (EV)"),
                    )
                    .on_hover_text(
                        "Brightness in stops before tonemapping: +1 doubles it. The preview \
                         ignores it.",
                    );
                });
            }
            InspectorTab::Render => {}
        }
        let clicked = keys.clicked;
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
