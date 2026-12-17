//! The path tracer's settings in the Render panel: view, samples, bounces, PBR
//! materials, progress and Pause / Continue / Restart, plus the saved form of the settings and a clock that
//! measures render time.

use crate::strings::{fill, tr};
use crate::theme;
use std::time::Duration;

use aktis_pt::passes::Show;
use aktis_pt::{LightMode, PathTracerSettings, PtView, SunMode};
use aktis_render::Progress;
use serde::{Deserialize, Serialize};

/// Allowed samples-per-pixel targets.
pub const SPP_RANGE: (u32, u32) = (1, 1 << 20);
/// Allowed bounce counts.
pub const BOUNCE_RANGE: (u32, u32) = (0, 32);
/// Samples the viewport renders after the camera stops, until Render (ADR 0056).
pub const DEFAULT_PREVIEW_SPP: u32 = 16;

/// The view, as saved (aktis-pt doesn't depend on serde).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
enum SavedView {
    #[default]
    Path,
    Albedo,
    NormalMap,
    SpecularMap,
    AlbedoAov,
    NormalAov,
}

/// [`LightMode`] as saved: `none`, `one`, `block`, `all`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SavedLightMode {
    /// [`LightMode::None`].
    None,
    /// [`LightMode::One`].
    #[default]
    One,
    /// [`LightMode::OneBlock`].
    Block,
    /// [`LightMode::All`].
    All,
}

/// [`SunMode`] as saved: `fast`, `importance`, `high`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SavedSunMode {
    /// [`SunMode::Fast`].
    #[default]
    Fast,
    /// [`SunMode::Importance`].
    Importance,
    /// [`SunMode::HighQuality`].
    High,
}

/// The path tracer's light and sun sampling (M14 tasks 5–6) and render passes (M15 task 3),
/// as saved in the project's `[engine]` (and between runs) and as a job renders with.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lighting {
    /// How glowing blocks are sampled.
    pub lights: SavedLightMode,
    /// Light-grid cell size in blocks.
    pub light_cell: u32,
    /// How the sun and moon are sampled.
    pub sun: SavedSunMode,
    /// Transmissivity cap of tinted glass.
    pub tint_cap: f32,
    /// Render passes and light groups ([`PathTracerSettings::passes`]).
    pub passes: bool,
    /// Adaptive sampling ([`PathTracerSettings::adaptive`], M15 task 7).
    pub adaptive: bool,
    /// Its noise threshold ([`PathTracerSettings::noise`]).
    pub noise: f32,
}

impl Default for Lighting {
    fn default() -> Self {
        Self::of(&PathTracerSettings::default())
    }
}

impl Lighting {
    /// The lighting part of `s`.
    pub fn of(s: &PathTracerSettings) -> Self {
        Self {
            lights: match s.light_mode {
                LightMode::None => SavedLightMode::None,
                LightMode::One => SavedLightMode::One,
                LightMode::OneBlock => SavedLightMode::Block,
                LightMode::All => SavedLightMode::All,
            },
            light_cell: s.light_cell,
            sun: match s.sun_mode {
                SunMode::Fast => SavedSunMode::Fast,
                SunMode::Importance => SavedSunMode::Importance,
                SunMode::HighQuality => SavedSunMode::High,
            },
            tint_cap: s.transmissivity_cap,
            passes: s.passes,
            adaptive: s.adaptive,
            noise: s.noise,
        }
    }

    /// Sets the lighting part of `s`, with out-of-range values clamped.
    pub fn apply(&self, s: &mut PathTracerSettings) {
        s.light_mode = match self.lights {
            SavedLightMode::None => LightMode::None,
            SavedLightMode::One => LightMode::One,
            SavedLightMode::Block => LightMode::OneBlock,
            SavedLightMode::All => LightMode::All,
        };
        s.light_cell = self.light_cell.clamp(
            *aktis_pt::LIGHT_CELL_RANGE.start(),
            *aktis_pt::LIGHT_CELL_RANGE.end(),
        );
        s.sun_mode = match self.sun {
            SavedSunMode::Fast => SunMode::Fast,
            SavedSunMode::Importance => SunMode::Importance,
            SavedSunMode::High => SunMode::HighQuality,
        };
        s.transmissivity_cap = if self.tint_cap.is_finite() {
            self.tint_cap.clamp(1.0, aktis_pt::MAX_TRANSMISSIVITY_CAP)
        } else {
            1.0
        };
        s.passes = self.passes;
        s.adaptive = self.adaptive;
        let noise = &aktis_pt::adaptive::NOISE_RANGE;
        s.noise = if self.noise.is_finite() {
            self.noise.clamp(*noise.start(), *noise.end())
        } else {
            aktis_pt::adaptive::DEFAULT_NOISE
        };
    }
}

/// Path-tracer settings as kept between runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedPtSettings {
    view: SavedView,
    target_spp: u32,
    max_bounces: u32,
    pbr: bool,
    /// The viewport's preview samples (ADR 0056).
    preview_spp: u32,
    #[serde(flatten)]
    lighting: Lighting,
}

impl Default for SavedPtSettings {
    fn default() -> Self {
        Self::from_settings(&PathTracerSettings::default())
    }
}

impl SavedPtSettings {
    /// Saved form of `s`.
    pub fn from_settings(s: &PathTracerSettings) -> Self {
        Self {
            view: match s.view {
                PtView::Path => SavedView::Path,
                PtView::Albedo => SavedView::Albedo,
                PtView::NormalMap => SavedView::NormalMap,
                PtView::SpecularMap => SavedView::SpecularMap,
                PtView::AlbedoAov => SavedView::AlbedoAov,
                PtView::NormalAov => SavedView::NormalAov,
            },
            target_spp: s.target_spp,
            max_bounces: s.max_bounces,
            pbr: s.pbr,
            preview_spp: DEFAULT_PREVIEW_SPP,
            lighting: Lighting::of(s),
        }
    }

    /// The same with the viewport's preview samples.
    pub fn with_preview_spp(self, preview_spp: u32) -> Self {
        Self {
            preview_spp,
            ..self
        }
    }

    /// The viewport's preview samples, clamped like the target.
    pub fn preview_spp(&self) -> u32 {
        self.preview_spp.clamp(SPP_RANGE.0, SPP_RANGE.1)
    }

    /// Engine settings, with out-of-range values (hand-edited or old files) clamped.
    pub fn to_settings(&self) -> PathTracerSettings {
        let mut s = PathTracerSettings {
            view: match self.view {
                SavedView::Path => PtView::Path,
                SavedView::Albedo => PtView::Albedo,
                SavedView::NormalMap => PtView::NormalMap,
                SavedView::SpecularMap => PtView::SpecularMap,
                SavedView::AlbedoAov => PtView::AlbedoAov,
                SavedView::NormalAov => PtView::NormalAov,
            },
            target_spp: self.target_spp.clamp(SPP_RANGE.0, SPP_RANGE.1),
            max_bounces: self.max_bounces.clamp(BOUNCE_RANGE.0, BOUNCE_RANGE.1),
            pbr: self.pbr,
            ..PathTracerSettings::default()
        };
        self.lighting.apply(&mut s);
        s
    }
}

/// Render time of the current accumulation: the sum of frame times of frames that traced
/// (a pass may span several frames under the viewport's budget), so time spent paused, idle
/// or showing the preview doesn't count.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ProgressClock {
    elapsed: Duration,
    samples: u32,
}

impl ProgressClock {
    /// Records one frame that took `dt`, after which the engine reports `progress`.
    /// `traced`: the engine was rendered this frame (it may not have finished a pass yet).
    pub fn update(&mut self, progress: Option<Progress>, traced: bool, dt: Duration) {
        let Some(p) = progress else { return };
        if p.samples < self.samples || (p.samples == 1 && self.samples != 1) {
            // Reset: a new accumulation started (its first pass is this frame, if any).
            self.elapsed = Duration::ZERO;
        }
        if traced || p.samples > self.samples || (p.samples == 1 && self.samples != 1) {
            self.elapsed += dt;
        }
        self.samples = p.samples;
    }

    /// Time spent on the current accumulation.
    pub fn elapsed(&self) -> Duration {
        self.elapsed
    }

    /// Average time per sample pass, once there is one.
    pub fn per_sample(&self) -> Option<Duration> {
        (self.samples > 0).then(|| self.elapsed / self.samples)
    }
}

/// Progress text, e.g. "37 / 256 spp · 4.2 s · 113 ms/spp" (with adaptive sampling
/// "· 62 % done" after the samples).
pub fn progress_text(progress: Progress, clock: &ProgressClock) -> String {
    let mut s = fill(
        tr().spp,
        &[("samples", &progress.samples), ("target", &progress.target)],
    );
    if let Some(c) = progress.converged {
        s += &format!(" · {}", done_text(c));
    }
    if progress.samples > 0 {
        s += &format!(" · {:.1} s", clock.elapsed().as_secs_f32());
        if let Some(per) = clock.per_sample() {
            s += &fill(
                tr().sp_ms_spp,
                &[("ms", &format!("{:.0}", per.as_secs_f64() * 1000.0))],
            );
        }
    }
    s
}

/// Adaptive sampling's share of pixels done: "62 % done" (rounded down, so 100 % means
/// all).
pub fn done_text(c: aktis_render::Converged) -> String {
    let percent = (u64::from(c.done) * 100)
        .checked_div(u64::from(c.pixels))
        .unwrap_or(100);
    fill(tr().done_2, &[("percent", &percent)])
}

/// What the panel asks the app to do after this frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PanelAction {
    /// Settings that change the image (view, bounces, PBR) changed: start over for the current
    /// view (the app invalidates the viewport).
    pub invalidate: bool,
    /// Restart the accumulation now (reset the engine).
    pub restart: bool,
    /// Start the full render (the viewport goes on past the preview's samples).
    pub render: bool,
}

/// Label of a view in the UI.
pub fn view_label(view: PtView) -> &'static str {
    match view {
        PtView::Path => tr().path_traced,
        PtView::Albedo => tr().albedo_debug,
        PtView::NormalMap => tr().normal_map_debug,
        PtView::SpecularMap => tr().specular_map_debug,
        PtView::AlbedoAov => tr().albedo_aov_denoiser,
        PtView::NormalAov => tr().normal_aov_denoiser,
    }
}

/// The label of a [`Show`] choice (M21 task 10).
pub fn show_label(show: Show) -> &'static str {
    match show {
        Show::Image => tr().image,
        Show::Sun => tr().sun,
        Show::Sky => tr().sky,
        Show::Block => tr().block_light,
        Show::Emission => tr().emission,
    }
}

/// Hover text of the PBR checkbox: what it does, or why it is disabled.
pub fn pbr_hover_text(has_maps: bool) -> &'static str {
    if has_maps {
        tr().labpbr_normals_reflections_metals_and_emission
    } else {
        tr().no_labpbr_maps_in_the_loaded
    }
}

/// The viewport's render mode for the panel (ADR 0056).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preview {
    /// Samples rendered after the camera stops (edited here).
    pub spp: u32,
    /// The full render is on.
    pub full: bool,
}

/// Draws the path tracer's settings and controls. `has_maps`: the loaded world has LabPBR
/// maps. `progress` is the engine's current progress (if it has rendered).
pub fn ui(
    ui: &mut egui::Ui,
    settings: &mut PathTracerSettings,
    has_maps: bool,
    paused: &mut bool,
    preview: &mut Preview,
    progress: Option<Progress>,
    clock: &ProgressClock,
) -> PanelAction {
    let mut action = PanelAction::default();
    let before = settings.clone();

    theme::row(ui, tr().view_2, |ui| {
        egui::ComboBox::from_id_salt("pt_view")
            .selected_text(view_label(settings.view))
            .show_ui(ui, |ui| {
                for v in [
                    PtView::Path,
                    PtView::Albedo,
                    PtView::NormalMap,
                    PtView::SpecularMap,
                    PtView::AlbedoAov,
                    PtView::NormalAov,
                ] {
                    ui.selectable_value(&mut settings.view, v, view_label(v));
                }
            })
            .response
            .on_hover_text(tr().maps_and_aovs_show_the_first);
    });
    let path = settings.view == PtView::Path;
    theme::row(ui, tr().samples, |ui| {
        ui.add_enabled_ui(settings.view.is_progressive(), |ui| {
            theme::slider(
                ui,
                egui::Slider::new(&mut settings.target_spp, SPP_RANGE.0..=4096)
                    .logarithmic(true)
                    .clamping(egui::SliderClamping::Never),
            )
            .on_hover_text(tr().per_pixel)
        });
    });
    theme::row(ui, tr().preview, |ui| {
        ui.add_enabled(
            settings.view.is_progressive(),
            egui::DragValue::new(&mut preview.spp)
                .range(SPP_RANGE.0..=SPP_RANGE.1)
                .suffix(tr().sp_spp_2),
        )
        .on_hover_text(tr().samples_after_the_camera_stops)
    });
    theme::row(ui, tr().bounces, |ui| {
        ui.add_enabled_ui(path, |ui| {
            theme::slider(
                ui,
                egui::Slider::new(&mut settings.max_bounces, BOUNCE_RANGE.0..=16)
                    .clamping(egui::SliderClamping::Never),
            )
            .on_hover_text("0 = direct light only")
        });
    });
    let mut pbr = settings.pbr && has_maps;
    let response = theme::row(ui, "", |ui| {
        ui.add_enabled(has_maps, egui::Checkbox::new(&mut pbr, tr().pbr_materials))
    })
    .inner;
    if has_maps {
        response.on_hover_text(pbr_hover_text(true));
        settings.pbr = pbr;
    } else {
        response.on_disabled_hover_text(pbr_hover_text(false));
    }
    lighting_ui(ui, settings, path);
    settings.target_spp = settings.target_spp.clamp(SPP_RANGE.0, SPP_RANGE.1);
    settings.max_bounces = settings.max_bounces.clamp(BOUNCE_RANGE.0, BOUNCE_RANGE.1);

    if let Some(full) = progress.filter(|_| settings.view.is_progressive()) {
        // Before Render the image stops at the preview's samples.
        let previewing = !preview.full && preview.spp < full.target;
        let p = if previewing {
            Progress {
                target: preview.spp,
                ..full
            }
        } else {
            full
        };
        let fraction = match p.converged {
            Some(c) => c.fraction().max(p.samples as f32 / p.target.max(1) as f32),
            None => p.samples as f32 / p.target.max(1) as f32,
        };
        let mut text = if previewing {
            fill(
                tr().preview_spp_text,
                &[("samples", &p.samples), ("target", &p.target)],
            )
        } else {
            progress_text(p, clock)
        };
        if *paused {
            text += tr().sp_paused_2;
        }
        ui.add_space(4.0);
        ui.add(
            egui::ProgressBar::new(fraction.min(1.0))
                .desired_height(4.0)
                .fill(theme::INK)
                .corner_radius(0.0),
        );
        ui.label(theme::num(text).color(theme::DIM));
        if previewing
            && ui
                .add(theme::primary(tr().render))
                .on_hover_text(tr().render_to_the_full_samples)
                .clicked()
        {
            action.render = true;
            *paused = false;
        }
        ui.horizontal(|ui| {
            let label = if *paused { tr().resume } else { tr().pause };
            if ui
                .add_enabled(!p.is_done(), egui::Button::new(label))
                .clicked()
            {
                *paused = !*paused;
            }
            if ui.button(tr().restart).clicked() {
                action.restart = true;
                *paused = false;
            }
            if ui
                .add_enabled(!previewing && p.is_done(), egui::Button::new("×2"))
                .on_hover_text(tr().double_the_samples)
                .clicked()
            {
                settings.target_spp = (settings.target_spp.saturating_mul(2)).min(SPP_RANGE.1);
            }
        });
    }

    action.invalidate = settings.view != before.view
        || settings.max_bounces != before.max_bounces
        || settings.pbr != before.pbr
        || Lighting::of(settings) != Lighting::of(&before);
    action
}

/// Lights, light-grid cell, sun sampling and tint cap (M14 tasks 2, 5, 6), Passes (M15).
fn lighting_ui(ui: &mut egui::Ui, settings: &mut PathTracerSettings, path: bool) {
    ui.add_enabled_ui(path, |ui| {
        theme::row(ui, tr().lights, |ui| {
            theme::segmented(
                ui,
                &mut settings.light_mode,
                &[
                    (LightMode::None, tr().none),
                    (LightMode::One, tr().one),
                    (LightMode::OneBlock, tr().block),
                    (LightMode::All, tr().all),
                ],
            )
        });
        let cells = *aktis_pt::LIGHT_CELL_RANGE.start()..=*aktis_pt::LIGHT_CELL_RANGE.end();
        theme::row(ui, tr().light_cell, |ui| {
            ui.add_enabled_ui(settings.light_mode != LightMode::None, |ui| {
                theme::slider(
                    ui,
                    egui::Slider::new(&mut settings.light_cell, cells).suffix(tr().sp_blocks),
                )
                .on_hover_text(tr().nearby_lights_are_picked_more_often)
            });
        });
        theme::row(ui, tr().sun, |ui| {
            theme::segmented(
                ui,
                &mut settings.sun_mode,
                &[
                    (SunMode::Fast, tr().fast),
                    (SunMode::Importance, tr().importance),
                    (SunMode::HighQuality, tr().high),
                ],
            )
        });
        theme::row(ui, tr().tint_cap, |ui| {
            theme::slider(
                ui,
                egui::Slider::new(
                    &mut settings.transmissivity_cap,
                    1.0..=aktis_pt::MAX_TRANSMISSIVITY_CAP,
                ),
            )
            .on_hover_text(tr().light_through_tinted_glass_above_1)
        });
        theme::row(ui, tr().passes, |ui| {
            theme::segmented(
                ui,
                &mut settings.passes,
                &[(true, tr().on), (false, tr().off)],
            )
        });
        if settings.passes {
            theme::row(ui, tr().show, |ui| {
                egui::ComboBox::from_id_salt("pt_show")
                    .selected_text(show_label(settings.show))
                    .show_ui(ui, |ui| {
                        for show in Show::ALL {
                            ui.selectable_value(&mut settings.show, show, show_label(show));
                        }
                    })
            });
        }
        theme::row(ui, tr().adaptive, |ui| {
            theme::segmented(
                ui,
                &mut settings.adaptive,
                &[(true, tr().on), (false, tr().off)],
            )
        });
        if settings.adaptive {
            theme::row(ui, tr().noise, |ui| {
                theme::slider(
                    ui,
                    egui::Slider::new(&mut settings.noise, aktis_pt::adaptive::NOISE_RANGE)
                        .logarithmic(true)
                        .fixed_decimals(3),
                )
                .on_hover_text(tr().pixels_stop_at_this_noise_spp)
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progress(samples: u32) -> Option<Progress> {
        Some(Progress {
            samples,
            target: 8,
            converged: None,
        })
    }

    #[test]
    fn saved_settings_round_trip_and_clamp() {
        let s = PathTracerSettings {
            view: PtView::Albedo,
            target_spp: 64,
            max_bounces: 3,
            pbr: false,
            ..PathTracerSettings::default()
        };
        assert_eq!(SavedPtSettings::from_settings(&s).to_settings(), s);
        for view in [
            PtView::Path,
            PtView::NormalMap,
            PtView::SpecularMap,
            PtView::AlbedoAov,
            PtView::NormalAov,
        ] {
            let s = PathTracerSettings { view, ..s.clone() };
            assert_eq!(SavedPtSettings::from_settings(&s).to_settings(), s);
        }
        assert_eq!(
            SavedPtSettings::default().to_settings(),
            PathTracerSettings::default()
        );
        let wild = SavedPtSettings {
            view: SavedView::Path,
            target_spp: 0,
            max_bounces: 1000,
            pbr: true,
            preview_spp: 0,
            lighting: Lighting {
                light_cell: 1,
                tint_cap: f32::NAN,
                adaptive: true,
                noise: 5.0,
                ..Lighting::default()
            },
        };
        let c = wild.to_settings();
        assert_eq!((c.target_spp, c.max_bounces), (1, BOUNCE_RANGE.1));
        assert_eq!(wild.preview_spp(), 1);
        assert_eq!((c.light_cell, c.transmissivity_cap), (2, 1.0));
        assert!(c.adaptive);
        assert_eq!(c.noise, *aktis_pt::adaptive::NOISE_RANGE.end());
        for (light_mode, sun_mode) in LightMode::ALL
            .into_iter()
            .zip(SunMode::ALL.into_iter().cycle())
        {
            let s = PathTracerSettings {
                light_mode,
                sun_mode,
                light_cell: 12,
                transmissivity_cap: 2.5,
                ..PathTracerSettings::default()
            };
            assert_eq!(SavedPtSettings::from_settings(&s).to_settings(), s);
        }
    }

    #[test]
    fn saved_settings_parse_with_missing_fields() {
        let s: SavedPtSettings = serde_json::from_str(r#"{"target_spp": 32}"#).unwrap();
        assert_eq!(s.to_settings().target_spp, 32);
        assert_eq!(
            s.to_settings().max_bounces,
            PathTracerSettings::default().max_bounces
        );
        // Files saved before the PBR setting existed: PBR on.
        assert!(s.to_settings().pbr);
        let off: SavedPtSettings = serde_json::from_str(r#"{"pbr": false}"#).unwrap();
        assert!(!off.to_settings().pbr);
    }

    #[test]
    fn pbr_hover_text_explains_a_disabled_checkbox() {
        assert!(pbr_hover_text(true).contains("LabPBR"));
        assert!(pbr_hover_text(false).contains("No LabPBR maps"));
    }

    #[test]
    fn clock_counts_only_frames_that_add_samples() {
        let ms = Duration::from_millis;
        let mut c = ProgressClock::default();
        c.update(progress(1), false, ms(10));
        c.update(progress(2), false, ms(10));
        // Paused / finished / preview: no new samples, no time.
        c.update(progress(2), false, ms(500));
        c.update(progress(3), false, ms(10));
        assert_eq!(c.elapsed(), ms(30));
        assert_eq!(c.per_sample(), Some(ms(10)));
        // Engine reset (camera moved): starts over with this frame's first pass.
        c.update(progress(1), false, ms(7));
        assert_eq!(c.elapsed(), ms(7));
        // Reset to zero without a pass yet.
        c.update(progress(0), false, ms(5));
        assert_eq!((c.elapsed(), c.per_sample()), (Duration::ZERO, None));
        c.update(progress(1), false, ms(4));
        assert_eq!(c.elapsed(), ms(4));
        // No progress (preview selected): unchanged.
        c.update(None, false, ms(100));
        assert_eq!(c.elapsed(), ms(4)); // A pass spread over frames (ADR 0056): every frame that traced counts.
        c.update(progress(1), true, ms(6));
        c.update(progress(2), true, ms(6));
        assert_eq!(c.elapsed(), ms(16));
    }

    #[test]
    fn saved_preview_samples_default_and_clamp() {
        let s = SavedPtSettings::default();
        assert_eq!(s.preview_spp(), DEFAULT_PREVIEW_SPP);
        assert_eq!(s.clone().with_preview_spp(0).preview_spp(), 1);
        // Saved and read back (`app.ron`), like the other settings.
        let saved = ron::to_string(&s.clone().with_preview_spp(4)).unwrap();
        let back: SavedPtSettings = ron::from_str(&saved).unwrap();
        assert_eq!(back.preview_spp(), 4);
    }

    #[test]
    fn progress_text_shows_samples_time_and_speed() {
        let mut c = ProgressClock::default();
        let p = Progress {
            samples: 0,
            target: 256,
            converged: None,
        };
        assert_eq!(progress_text(p, &c), "0 / 256 spp");
        c.update(
            Some(Progress {
                samples: 1,
                target: 256,
                converged: None,
            }),
            false,
            Duration::from_millis(1500),
        );
        let p = Progress {
            samples: 1,
            target: 256,
            converged: None,
        };
        assert_eq!(progress_text(p, &c), "1 / 256 spp · 1.5 s · 1500 ms/spp");
        let adaptive = Progress {
            converged: Some(aktis_render::Converged {
                done: 199,
                pixels: 200,
            }),
            ..p
        };
        assert_eq!(
            progress_text(adaptive, &c),
            "1 / 256 spp · 99 % done · 1.5 s · 1500 ms/spp"
        );
    }
}
