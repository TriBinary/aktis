//! The docked panes of the Image workspace and Video › Animate (M21 task 7a, ADR 0048):
//! `egui_dock` arranges them from the mode's saved layout (`crate::layout`); this draws each
//! pane (the Window menu is in `menus.rs`).

use super::*;
use crate::layout::Pane;

/// Draws the panes for the dock: the app, and the mode the layout belongs to.
struct Panes<'a> {
    app: &'a mut AktisApp,
    mode: ProjectMode,
}

impl egui_dock::TabViewer for Panes<'_> {
    type Tab = Pane;

    fn id(&mut self, tab: &mut Pane) -> egui::Id {
        egui::Id::unique(("pane", *tab))
    }

    fn title(&mut self, tab: &mut Pane) -> egui::WidgetText {
        tab.title(self.mode).into()
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Pane) {
        let app = &mut *self.app;
        match (*tab, self.mode) {
            (Pane::Project, _) => {
                theme::side_frame().show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let job = app.job_active();
                        ui.add_enabled_ui(!job, |ui| app.project_ui(ui));
                    });
                });
            }
            (Pane::Views, ProjectMode::Image) => {
                theme::side_frame().show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        app.views_ui(ui);
                        theme::rule(ui);
                        app.variants_ui(ui);
                    });
                });
            }
            (Pane::Views, ProjectMode::Video) => {
                theme::side_frame().show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        app.camera_moves_ui(ui);
                    });
                });
            }
            (Pane::Inspector, _) => app.inspector_ui(ui),
            (Pane::Bottom, ProjectMode::Image) => {
                theme::bar_frame(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    app.filmstrip_ui(ui);
                });
            }
            (Pane::Bottom, ProjectMode::Video) => app.bottom_panel_ui(ui),
            (Pane::Viewport, ProjectMode::Image) => app.image_viewport_ui(ui),
            (Pane::Viewport, ProjectMode::Video) => app.view_area_ui(ui),
        }
    }

    fn is_closeable(&self, tab: &Pane) -> bool {
        tab.closable()
    }

    fn allowed_in_windows(&self, _tab: &mut Pane) -> bool {
        false
    }

    fn clear_background(&self, tab: &Pane) -> bool {
        *tab != Pane::Viewport
    }

    fn scroll_bars(&self, _tab: &Pane) -> [bool; 2] {
        [false, false]
    }
}

impl AktisApp {
    /// The panes of the current mode, docked in what's left of `ui`.
    pub(in crate::app) fn dock_ui(&mut self, ui: &mut egui::Ui) {
        let mode = self.mode;
        let mut state = self.layouts.take(mode);
        let style = theme::dock_style(ui.style());
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                egui_dock::DockArea::new(&mut state)
                    .id(egui::Id::unique(("dock", mode as u8)))
                    .style(style)
                    .show_add_buttons(false)
                    .show_leaf_close_all_buttons(false)
                    .show_leaf_collapse_buttons(false)
                    .show_inside(ui, &mut Panes { app: self, mode });
            });
        self.layouts.put(mode, state);
    }
}
