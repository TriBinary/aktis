//! Video › Deliver (M9 task 7, ADR 0022): output presets and settings, the destination
//! (default `<project>/exports/`), ffmpeg, what a render covers, the frame at the playhead
//! and the project's render queue.

use super::*;
use crate::output::output_presets;
use crate::strings::{fill, tr};

impl AktisApp {
    /// The Deliver page.
    pub(in crate::app) fn deliver_ui(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("deliver_queue")
            .resizable(true)
            .default_size(260.0)
            .min_size(120.0)
            .frame(theme::bar_frame(egui::Margin::symmetric(12, 8)))
            .show(ui, |ui| self.queue_ui(ui));
        egui::Panel::bottom("deliver_transport")
            .resizable(false)
            .show(ui, |ui| self.transport_ui(ui));
        egui::Panel::left("deliver_output")
            .default_size(300.0)
            .frame(theme::side_frame())
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let job = self.job_active();
                    ui.add_enabled_ui(!job, |ui| self.output_settings_ui(ui));
                });
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| self.viewport_ui(ui));
    }

    /// Presets, format details and ffmpeg, destination, what a render covers.
    fn output_settings_ui(&mut self, ui: &mut egui::Ui) {
        theme::section(ui, tr().output);
        for p in output_presets() {
            let why =
                crate::ffmpeg::unavailable(&self.ffmpeg, p.format, self.scene.sky.transparent);
            let r = ui
                .add_enabled(
                    why.is_none(),
                    egui::Button::selectable(p.matches(&self.output), p.label),
                )
                .on_hover_text(p.hint)
                .on_disabled_hover_text(why.unwrap_or_default());
            if r.clicked() {
                self.output.format = p.format;
                self.output.quality = p.quality;
            }
        }
        if !output_presets().iter().any(|p| p.matches(&self.output)) {
            ui.add_enabled(false, egui::Button::selectable(true, tr().custom));
        }
        ui.add_space(6.0);
        self.format_ui(ui);

        theme::rule(ui);
        theme::section(ui, tr().destination);
        let root = self
            .project_path
            .as_deref()
            .and_then(project_dir::root_of)
            .map(Path::to_owned);
        let name = self.job_name();
        let format = self.output.format;
        match crate::output::destination(
            self.output.path.as_deref(),
            root.as_deref(),
            &name,
            format,
        ) {
            Some(dest) => {
                ui.label(dest.display().to_string());
            }
            None => {
                ui.weak(tr().save_the_project_or_choose_a);
            }
        }
        ui.horizontal(|ui| {
            if ui.button(tr().choose).clicked() {
                self.choose_destination(&name);
            }
            if self.output.path.is_some()
                && root.is_some()
                && ui
                    .button(tr().default)
                    .on_hover_text(tr().exports_in_the_project)
                    .clicked()
            {
                self.output.path = None;
            }
        });

        theme::rule(ui);
        theme::section(ui, tr().render);
        let frames = self.timeline.frame_range();
        let (w, h) = self.canvas.size();
        theme::row(ui, tr().frames, |ui| {
            ui.label(theme::num(format!(
                "{}–{} ({})",
                frames.start,
                frames.end.saturating_sub(1),
                frames.len()
            )))
        });
        theme::row(ui, tr().rate, |ui| {
            ui.label(theme::num(fill(tr().fps, &[("fps", &self.timeline.fps)])))
        });
        theme::row(ui, tr().size, |ui| {
            ui.label(theme::num(format!("{w} × {h}")))
        });
        theme::row(ui, tr().engine, |ui| {
            ui.label(match self.engine {
                EngineChoice::Preview => tr().preview.to_owned(),
                EngineChoice::PathTracer => fill(
                    tr().path_tracer_spp,
                    &[("target_spp", &self.session.path_tracer.settings.target_spp)],
                ),
                EngineChoice::ShaderPack => tr().shader_pack.to_owned(),
            })
        });
    }

    /// Asks where animation jobs write: a video file, or a folder for a PNG sequence.
    fn choose_destination(&mut self, name: &str) {
        let format = self.output.format;
        let start = self
            .output
            .path
            .as_deref()
            .and_then(|p| if p.is_dir() { Some(p) } else { p.parent() })
            .map(Path::to_owned)
            .or_else(|| self.project_dir_parent());
        let mut dialog = rfd::FileDialog::new();
        if let Some(dir) = start {
            dialog = dialog.set_directory(dir);
        }
        let picked = if format.is_video() {
            let ext = format.extension();
            dialog
                .set_title(tr().save_video)
                .add_filter(format.label(), &[ext])
                .set_file_name(format!("{name}.{ext}"))
                .save_file()
                .map(|p| with_extension(p, ext))
        } else {
            dialog.set_title(tr().folder_for_the_frames).pick_folder()
        };
        if let Some(path) = picked {
            self.output.path = Some(path);
        }
    }
}
