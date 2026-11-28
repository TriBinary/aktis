//! The path tracer's settings in the Render panel: view, exposure, samples, bounces, PBR
//! materials, progress and Pause / Continue / Restart, plus the saved form of the settings and a clock that
//! measures render time.

use std::time::Duration;

use aktis_pt::{PathTracerSettings, PtView};
use aktis_render::Progress;
use serde::{Deserialize, Serialize};

/// Allowed samples-per-pixel targets.
pub const SPP_RANGE: (u32, u32) = (1, 1 << 20);
/// Allowed bounce counts.
pub const BOUNCE_RANGE: (u32, u32) = (0, 32);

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

/// Path-tracer settings as kept between runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedPtSettings {
    view: SavedView,
    target_spp: u32,
    max_bounces: u32,
    pbr: bool,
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
        }
    }

    /// Engine settings, with out-of-range values (hand-edited or old files) clamped.
    pub fn to_settings(&self) -> PathTracerSettings {
        PathTracerSettings {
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
            // Not a user setting: always sample glowing blocks as lights.
            ..PathTracerSettings::default()
        }
    }
}

/// Render time of the current accumulation: the sum of frame times of frames that added a
/// sample, so time spent paused, idle or showing the preview doesn't count.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ProgressClock {
    elapsed: Duration,
    samples: u32,
}

impl ProgressClock {
    /// Records one frame that took `dt`, after which the engine reports `progress`.
    pub fn update(&mut self, progress: Option<Progress>, dt: Duration) {
        let Some(p) = progress else { return };
        if p.samples < self.samples || (p.samples == 1 && self.samples != 1) {
            // Reset: a new accumulation started (its first pass is this frame, if any).
            self.elapsed = Duration::ZERO;
        }
        if p.samples > self.samples || (p.samples == 1 && self.samples != 1) {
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

/// Progress text, e.g. "37 / 256 spp · 4.2 s · 113 ms/spp".
pub fn progress_text(progress: Progress, clock: &ProgressClock) -> String {
    let mut s = format!("{} / {} spp", progress.samples, progress.target);
    if progress.samples > 0 {
        s += &format!(" · {:.1} s", clock.elapsed().as_secs_f32());
        if let Some(per) = clock.per_sample() {
            s += &format!(" · {:.0} ms/spp", per.as_secs_f64() * 1000.0);
        }
    }
    s
}

/// What the panel asks the app to do after this frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PanelAction {
    /// Settings that change the image (view, bounces, PBR) changed: start over for the current
    /// view (the app invalidates the viewport).
    pub invalidate: bool,
    /// Restart the accumulation now (reset the engine).
    pub restart: bool,
}

/// Label of a view in the UI.
pub fn view_label(view: PtView) -> &'static str {
    match view {
        PtView::Path => "Path traced",
        PtView::Albedo => "Albedo (debug)",
        PtView::NormalMap => "Normal map (debug)",
        PtView::SpecularMap => "Specular map (debug)",
        PtView::AlbedoAov => "Albedo AOV (denoiser)",
        PtView::NormalAov => "Normal AOV (denoiser)",
    }
}

/// Hover text of the PBR checkbox: what it does, or why it is disabled.
pub fn pbr_hover_text(has_maps: bool) -> &'static str {
    if has_maps {
        "Use the packs' LabPBR maps in the path-traced view: normal maps, specular \
         reflections, metals and emission. Off renders the vanilla way (diffuse only). \
         Switching starts over; no reload needed."
    } else {
        "The loaded packs have no LabPBR maps (`_n` / `_s` textures), so there is nothing \
         to switch."
    }
}

/// Draws the path tracer's settings and controls. `has_maps`: the loaded world has LabPBR
/// maps. `progress` is the engine's current progress (if it has rendered).
pub fn ui(
    ui: &mut egui::Ui,
    settings: &mut PathTracerSettings,
    has_maps: bool,
    exposure: &mut f32,
    paused: &mut bool,
    progress: Option<Progress>,
    clock: &ProgressClock,
) -> PanelAction {
    let mut action = PanelAction::default();
    let before = settings.clone();

    egui::ComboBox::from_label("View")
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
        .on_hover_text(
            "Normal map and Specular map show the LabPBR texels of the first surface as \
             stored (normal x, y, AO / smoothness, F0 or metal, porosity or SSS); surfaces \
             without maps show the defaults. Albedo AOV and Normal AOV show what the \
             denoiser gets: the first surface's colour and its normal (x, y, z as RGB).",
        );
    ui.add(
        egui::Slider::new(exposure, -6.0..=6.0)
            .step_by(0.1)
            .text("Exposure (EV)"),
    );
    let path = settings.view == PtView::Path;
    ui.add_enabled(
        settings.view.is_progressive(),
        egui::Slider::new(&mut settings.target_spp, SPP_RANGE.0..=4096)
            .logarithmic(true)
            .clamping(egui::SliderClamping::Never)
            .text("Samples"),
    )
    .on_hover_text("Samples per pixel before the image counts as finished. Raising it continues the current image.");
    ui.add_enabled(
        path,
        egui::Slider::new(&mut settings.max_bounces, BOUNCE_RANGE.0..=16)
            .clamping(egui::SliderClamping::Never)
            .text("Bounces"),
    )
    .on_hover_text(
        "Diffuse bounces after the first hit (0 = direct light only). Changing it starts over.",
    );
    let mut pbr = settings.pbr && has_maps;
    let response = ui.add_enabled(has_maps, egui::Checkbox::new(&mut pbr, "PBR materials"));
    if has_maps {
        response.on_hover_text(pbr_hover_text(true));
        settings.pbr = pbr;
    } else {
        response.on_disabled_hover_text(pbr_hover_text(false));
    }
    settings.target_spp = settings.target_spp.clamp(SPP_RANGE.0, SPP_RANGE.1);
    settings.max_bounces = settings.max_bounces.clamp(BOUNCE_RANGE.0, BOUNCE_RANGE.1);

    if let Some(p) = progress.filter(|_| settings.view.is_progressive()) {
        let fraction = p.samples as f32 / p.target.max(1) as f32;
        let mut text = progress_text(p, clock);
        if *paused {
            text += " · paused";
        }
        ui.add(egui::ProgressBar::new(fraction.min(1.0)).text(text));
        ui.horizontal(|ui| {
            let label = if *paused { "Resume" } else { "Pause" };
            if ui
                .add_enabled(!p.is_done(), egui::Button::new(label))
                .clicked()
            {
                *paused = !*paused;
            }
            if ui
                .button("Restart")
                .on_hover_text("Discard the samples and start again")
                .clicked()
            {
                action.restart = true;
                *paused = false;
            }
            if ui
                .add_enabled(p.is_done(), egui::Button::new("Continue ×2"))
                .on_hover_text("Double the sample target and keep refining this image")
                .clicked()
            {
                settings.target_spp = (settings.target_spp.saturating_mul(2)).min(SPP_RANGE.1);
            }
        });
    }

    action.invalidate = settings.view != before.view
        || settings.max_bounces != before.max_bounces
        || settings.pbr != before.pbr;
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progress(samples: u32) -> Option<Progress> {
        Some(Progress { samples, target: 8 })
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
        };
        let c = wild.to_settings();
        assert_eq!((c.target_spp, c.max_bounces), (1, BOUNCE_RANGE.1));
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
        assert!(pbr_hover_text(true).contains("no reload"));
        assert!(pbr_hover_text(false).contains("no LabPBR maps"));
    }

    #[test]
    fn clock_counts_only_frames_that_add_samples() {
        let ms = Duration::from_millis;
        let mut c = ProgressClock::default();
        c.update(progress(1), ms(10));
        c.update(progress(2), ms(10));
        // Paused / finished / preview: no new samples, no time.
        c.update(progress(2), ms(500));
        c.update(progress(3), ms(10));
        assert_eq!(c.elapsed(), ms(30));
        assert_eq!(c.per_sample(), Some(ms(10)));
        // Engine reset (camera moved): starts over with this frame's first pass.
        c.update(progress(1), ms(7));
        assert_eq!(c.elapsed(), ms(7));
        // Reset to zero without a pass yet.
        c.update(progress(0), ms(5));
        assert_eq!((c.elapsed(), c.per_sample()), (Duration::ZERO, None));
        c.update(progress(1), ms(4));
        assert_eq!(c.elapsed(), ms(4));
        // No progress (preview selected): unchanged.
        c.update(None, ms(100));
        assert_eq!(c.elapsed(), ms(4));
    }

    #[test]
    fn progress_text_shows_samples_time_and_speed() {
        let mut c = ProgressClock::default();
        let p = Progress {
            samples: 0,
            target: 256,
        };
        assert_eq!(progress_text(p, &c), "0 / 256 spp");
        c.update(
            Some(Progress {
                samples: 1,
                target: 256,
            }),
            Duration::from_millis(1500),
        );
        let p = Progress {
            samples: 1,
            target: 256,
        };
        assert_eq!(progress_text(p, &c), "1 / 256 spp · 1.5 s · 1500 ms/spp");
    }
}
