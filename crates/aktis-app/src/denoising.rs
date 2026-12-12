//! The path tracer's denoiser in the app (ADR 0011): saved settings, the per-frame logic
//! that sends finished images to the [`Denoiser`] worker and shows its results, the
//! blocking "denoise before saving" step, and the Denoise controls in the Render panel.
//!
//! Only builds with the `denoise` feature show the controls ([`denoise::AVAILABLE`]).

use crate::strings::{fill, tr};
use crate::theme;
use std::time::Duration;

use aktis_pt::denoise::{self, DenoisedImage, Denoiser, Stamp};
use aktis_pt::{PathTracer, PtView};
use aktis_render::tonemap::Look;
use aktis_render::{GpuContext, Progress, RenderEngine};
use serde::{Deserialize, Serialize};

/// Denoise settings, kept between runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DenoiseSettings {
    /// Use the denoiser at all.
    pub enabled: bool,
    /// Denoise automatically when the path tracer reaches its sample target.
    pub auto: bool,
    /// Show the denoised image when there is one (else the raw samples).
    pub show_denoised: bool,
    /// Blend each denoised frame of an animation render with the previous one (M20 task 5,
    /// ADR 0045; Video projects).
    pub temporal: bool,
}

impl Default for DenoiseSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            auto: true,
            show_denoised: true,
            temporal: false,
        }
    }
}

/// State of the denoiser, for the panel.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum DenoiseStatus {
    /// Nothing denoised for the current image.
    #[default]
    Idle,
    /// An image is being denoised.
    Running,
    /// The current image is denoised; OIDN took this long.
    Done(Duration),
    /// The last attempt failed.
    Failed(String),
}

/// Whether to send the current image to the denoiser automatically: denoising and "auto" are
/// on, the path view's image has reached its target, and that image (`stamp`) wasn't sent
/// already (`tried`: the last image sent, whether it is still running, done or failed; so a
/// failure isn't retried every frame).
pub fn wants_auto(
    settings: &DenoiseSettings,
    progress: Option<Progress>,
    stamp: Stamp,
    tried: Option<Stamp>,
) -> bool {
    settings.enabled
        && settings.auto
        && progress.is_some_and(|p| p.samples > 0 && p.is_done())
        && tried != Some(stamp)
}

/// Whether "Denoise now" may run: there are samples and the image won't change under it
/// (finished or paused).
pub fn can_denoise_now(progress: Option<Progress>, paused: bool) -> bool {
    progress.is_some_and(|p| p.samples > 0 && (p.is_done() || paused))
}

/// The denoiser's state in the app.
#[derive(Debug, Default)]
pub struct Denoising {
    /// Started with the first image (only in builds with OIDN).
    worker: Option<Denoiser>,
    /// The image sent to the worker and not back yet.
    pending: Option<Stamp>,
    /// The last image sent (running, done or failed).
    tried: Option<Stamp>,
    /// The newest denoised image (may belong to an older accumulation).
    latest: Option<DenoisedImage>,
    status: DenoiseStatus,
}

impl Denoising {
    /// Status for the panel.
    pub fn status(&self) -> &DenoiseStatus {
        &self.status
    }

    /// Whether a denoised image of `pt`'s current accumulation exists.
    fn have_current(&self, pt: &PathTracer) -> bool {
        self.latest.as_ref().is_some_and(|d| d.stamp == pt.stamp())
    }

    /// Reads the path tracer's image back and queues it.
    fn submit(&mut self, gpu: &GpuContext, pt: &PathTracer) {
        match pt.denoise_input(gpu) {
            Ok(Some(input)) => {
                self.pending = Some(input.stamp);
                self.tried = Some(input.stamp);
                self.status = DenoiseStatus::Running;
                self.worker.get_or_insert_with(Denoiser::new).submit(input);
            }
            Ok(None) => {}
            Err(e) => self.fail(format!("reading the image back failed: {e}")),
        }
    }

    fn fail(&mut self, message: String) {
        log::warn!("denoising: {message}");
        self.pending = None;
        self.status = DenoiseStatus::Failed(message);
    }

    /// Takes a finished result from the worker, if any.
    fn receive(&mut self, result: Result<DenoisedImage, denoise::DenoiseError>) {
        match result {
            Ok(image) => {
                if self.pending == Some(image.stamp) {
                    self.pending = None;
                }
                log::info!(
                    "denoised {}×{} ({} spp) in {:.0} ms",
                    image.size.0,
                    image.size.1,
                    image.stamp.samples,
                    image.elapsed.as_secs_f64() * 1e3
                );
                self.latest = Some(image);
            }
            Err(e) => self.fail(e.to_string()),
        }
    }

    /// Once per frame, after the viewport rendered. `active`: the path tracer is selected and
    /// in the path view. Collects finished results, starts automatic jobs, and makes the
    /// output show the denoised or the raw image as the settings say. Returns whether to
    /// repaint soon (a job is running).
    pub fn frame(
        &mut self,
        gpu: &GpuContext,
        pt: &mut PathTracer,
        settings: &DenoiseSettings,
        look: Look,
        active: bool,
    ) -> bool {
        if !denoise::AVAILABLE {
            return false;
        }
        while let Some(result) = self.worker.as_ref().and_then(Denoiser::try_recv) {
            self.receive(result);
        }
        if !active || !settings.enabled {
            if pt.showing_denoised() {
                pt.show_raw(gpu, look);
            }
            self.status = DenoiseStatus::Idle;
            return false;
        }
        if wants_auto(settings, pt.progress(), pt.stamp(), self.tried) {
            self.submit(gpu, pt);
        }
        self.sync_output(gpu, pt, settings, look);
        if self.pending.is_some() {
            return true;
        }
        if !matches!(self.status, DenoiseStatus::Failed(_)) {
            self.status = match &self.latest {
                Some(d) if d.stamp == pt.stamp() => DenoiseStatus::Done(d.elapsed),
                _ => DenoiseStatus::Idle,
            };
        }
        false
    }

    /// Shows the denoised image if the settings want it and it is current, else the raw one.
    fn sync_output(
        &mut self,
        gpu: &GpuContext,
        pt: &mut PathTracer,
        settings: &DenoiseSettings,
        look: Look,
    ) {
        let want = settings.show_denoised && self.have_current(pt);
        if want && !pt.showing_denoised() {
            let image = self.latest.as_ref().expect("have_current");
            if let Err(e) = pt.show_denoised(gpu, image, look) {
                self.fail(format!("showing the denoised image failed: {e}"));
            }
        } else if !want && pt.showing_denoised() {
            pt.show_raw(gpu, look);
        }
    }

    /// "Denoise now": queues the current image.
    pub fn denoise_now(&mut self, gpu: &GpuContext, pt: &PathTracer) {
        if denoise::AVAILABLE {
            self.status = DenoiseStatus::Idle;
            self.submit(gpu, pt);
        }
    }

    /// Before "Save PNG…": if the denoised image should be shown but isn't ready, denoises
    /// now and waits for it (a fraction of a second), then shows it. Returns whether the
    /// output now shows a denoised image.
    pub fn prepare_export(
        &mut self,
        gpu: &GpuContext,
        pt: &mut PathTracer,
        settings: &DenoiseSettings,
        look: Look,
    ) -> bool {
        let wanted = denoise::AVAILABLE
            && settings.enabled
            && settings.show_denoised
            && pt.settings.view == PtView::Path
            && pt.stamp().samples > 0;
        if !wanted {
            return false;
        }
        if !self.have_current(pt) {
            if self.pending != Some(pt.stamp()) {
                self.submit(gpu, pt);
            }
            while self.pending == Some(pt.stamp()) {
                let worker = self.worker.as_ref().expect("submit starts it");
                match worker.recv_timeout(Duration::from_secs(120)) {
                    Some(result) => self.receive(result),
                    None => {
                        self.fail("the denoiser didn't answer within 2 minutes".into());
                        break;
                    }
                }
            }
        }
        self.sync_output(gpu, pt, settings, look);
        pt.showing_denoised()
    }
}

/// What the Denoise controls ask for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DenoiseAction {
    /// "Denoise now" was clicked.
    pub now: bool,
}

/// Draws the Denoise controls (only in builds with OIDN). `can_now`: see
/// [`can_denoise_now`]; `video`: show Temporal (Video projects).
pub fn ui(
    ui: &mut egui::Ui,
    settings: &mut DenoiseSettings,
    status: &DenoiseStatus,
    can_now: bool,
    video: bool,
) -> DenoiseAction {
    let mut action = DenoiseAction::default();
    if !denoise::AVAILABLE {
        return action;
    }
    theme::rule(ui);
    theme::section(ui, tr().denoise);
    theme::row(ui, "", |ui| {
        ui.checkbox(&mut settings.enabled, tr().on)
            .on_hover_text(tr().intel_open_image_denoise_on_the);
    });
    ui.add_enabled_ui(settings.enabled, |ui| {
        theme::row(ui, "", |ui| {
            ui.checkbox(&mut settings.auto, tr().when_finished)
        });
        if video {
            theme::row(ui, "", |ui| {
                ui.checkbox(&mut settings.temporal, tr().temporal)
                    .on_hover_text(tr().blends_each_rendered_frame_with_the);
            });
        }
        theme::row(ui, tr().show, |ui| {
            theme::segmented(
                ui,
                &mut settings.show_denoised,
                &[(true, tr().denoised), (false, tr().raw)],
            )
        });
        theme::row(ui, "", |ui| {
            action.now = ui
                .add_enabled(can_now, egui::Button::new(tr().denoise_now))
                .on_disabled_hover_text(tr().when_finished_or_paused)
                .clicked();
            match status {
                DenoiseStatus::Idle => {}
                DenoiseStatus::Running => {
                    ui.spinner();
                }
                DenoiseStatus::Done(t) => {
                    ui.label(
                        theme::num(fill(
                            tr().ms_n,
                            &[("ms", &format!("{:.0}", t.as_secs_f64() * 1e3))],
                        ))
                        .color(theme::DIM),
                    );
                }
                DenoiseStatus::Failed(_) => {}
            }
        });
        if let DenoiseStatus::Failed(e) = status {
            theme::error(ui, fill(tr().denoise_failed, &[("e", &e)]));
        }
    });
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progress(samples: u32, target: u32) -> Option<Progress> {
        Some(Progress {
            samples,
            target,
            converged: None,
        })
    }

    fn stamp(accumulation: u64, samples: u32) -> Stamp {
        Stamp {
            accumulation,
            samples,
            mix: 0,
        }
    }

    #[test]
    fn settings_default_on_and_old_files_load() {
        let d = DenoiseSettings::default();
        assert!(d.enabled && d.auto && d.show_denoised && !d.temporal);
        let old: DenoiseSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(old, d);
        let partial: DenoiseSettings = serde_json::from_str(r#"{"auto": false}"#).unwrap();
        assert_eq!(partial, DenoiseSettings { auto: false, ..d });
        let json = serde_json::to_string(&partial).unwrap();
        assert_eq!(
            serde_json::from_str::<DenoiseSettings>(&json).unwrap(),
            partial
        );
    }

    #[test]
    fn auto_denoise_runs_once_per_finished_image() {
        let on = DenoiseSettings::default();
        let s = stamp(3, 8);
        assert!(wants_auto(&on, progress(8, 8), s, None));
        // Not before the target, not for an empty image.
        assert!(!wants_auto(&on, progress(7, 8), stamp(3, 7), None));
        assert!(!wants_auto(&on, progress(0, 8), stamp(3, 0), None));
        assert!(!wants_auto(&on, None, s, None));
        // Not again once sent (running, done or failed)…
        assert!(!wants_auto(&on, progress(8, 8), s, Some(s)));
        // …but again for a new image (Continue, or a new accumulation).
        assert!(wants_auto(&on, progress(16, 16), stamp(3, 16), Some(s)));
        assert!(wants_auto(&on, progress(8, 8), stamp(4, 8), Some(s)));
        // Switched off.
        let manual = DenoiseSettings { auto: false, ..on };
        assert!(!wants_auto(&manual, progress(8, 8), s, None));
        let off = DenoiseSettings {
            enabled: false,
            ..on
        };
        assert!(!wants_auto(&off, progress(8, 8), s, None));
    }

    #[test]
    fn denoise_now_needs_a_still_image() {
        assert!(can_denoise_now(progress(8, 8), false));
        assert!(can_denoise_now(progress(3, 8), true));
        assert!(!can_denoise_now(progress(3, 8), false));
        assert!(!can_denoise_now(progress(0, 8), true));
        assert!(!can_denoise_now(None, true));
    }
}
