use eframe::egui::{self, RichText};
use rust_i18n::t;

use super::{DocxViewerApp, ZoomMode};
use crate::document_viewer::{self, MAX_ZOOM, MIN_ZOOM, ZOOM_STEP};
use crate::ui::components::settings_ui::{SettingsIcon, ToolButton};
use crate::ui::theme;

impl DocxViewerApp {
    pub(super) fn show_status_bar(&mut self, root_ui: &mut egui::Ui) {
        document_viewer::status_bar(root_ui, "docx_status_bar", |ui| {
            self.zoom_controls(ui);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let colors = theme::settings_colors(ui.ctx());
                let pages = if self.page_sizes.len() == 1 {
                    t!("pdfviewer.page_count_one")
                } else {
                    t!("pdfviewer.page_count", count = self.page_sizes.len())
                };
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("{pages} · DOCX")).color(colors.secondary),
                    )
                    .selectable(false)
                    .truncate(),
                );
                if self.skipped_images > 0 {
                    let warning = t!("docxviewer.skipped_images", count = self.skipped_images);
                    ui.add(
                        egui::Label::new(RichText::new(&*warning).color(egui::Color32::YELLOW))
                            .selectable(false)
                            .truncate(),
                    )
                    .on_hover_text(warning);
                }
            });
        });
    }

    fn zoom_controls(&mut self, ui: &mut egui::Ui) {
        let zoom = self.effective_zoom;
        document_viewer::zoom_percentage(ui, zoom);
        if ToolButton::new(SettingsIcon::ZoomIn, &t!("docxviewer.zoom_in"))
            .enabled(zoom < MAX_ZOOM)
            .show(ui)
            .clicked()
        {
            self.change_zoom(ZOOM_STEP);
        }

        let mut slider_zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        if document_viewer::zoom_slider(ui, &mut slider_zoom, MIN_ZOOM, MAX_ZOOM).changed() {
            self.set_custom_zoom(slider_zoom);
        }

        if ToolButton::new(SettingsIcon::ZoomOut, &t!("docxviewer.zoom_out"))
            .enabled(zoom > MIN_ZOOM)
            .show(ui)
            .clicked()
        {
            self.change_zoom(1.0 / ZOOM_STEP);
        }

        ui.add_space(6.0);
        for (mode, icon, tooltip) in [
            (
                ZoomMode::FitPage,
                SettingsIcon::Fit,
                t!("docxviewer.fit_page"),
            ),
            (
                ZoomMode::FitWidth,
                SettingsIcon::Transfer,
                t!("docxviewer.fit_width"),
            ),
        ] {
            if ToolButton::new(icon, &tooltip)
                .selected(self.zoom_mode == mode)
                .show(ui)
                .clicked()
                && self.zoom_mode != mode
            {
                self.set_zoom_mode(mode);
            }
        }
    }

    pub(super) fn change_zoom(&mut self, multiplier: f32) {
        let zoom = if self.zoom_mode == ZoomMode::Custom {
            self.zoom
        } else {
            self.effective_zoom
        };
        self.set_custom_zoom(zoom * multiplier);
    }

    pub(super) fn set_custom_zoom(&mut self, zoom: f32) {
        self.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.set_zoom_mode(ZoomMode::Custom);
    }

    pub(super) fn set_zoom_mode(&mut self, mode: ZoomMode) {
        self.zoom_mode = mode;
        self.page_rows = None;
    }
}
