//! Bottom bar of the PDF viewer: page count (or the page-loading state) on the
//! left; fit width, fit page and zoom controls on the right.

use eframe::egui::{self, RichText};
use rust_i18n::t;

use super::viewer_app::{DocumentStatus, PdfViewerApp, ZoomMode, MAX_ZOOM, MIN_ZOOM};
use crate::document_viewer;
use crate::ui::components::settings_ui::{SettingsIcon, ToolButton};
use crate::ui::theme;

impl PdfViewerApp {
    pub(super) fn show_status_bar(&mut self, root_ui: &mut egui::Ui) {
        document_viewer::status_bar(root_ui, "pdf_status_bar", |ui| {
            self.zoom_controls(ui);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                self.document_details(ui);
            });
        });
    }

    /// Laid out right to left: percentage, zoom in, slider, zoom out, fit page, fit width.
    fn zoom_controls(&mut self, ui: &mut egui::Ui) {
        let zoom = self.effective_zoom_pct / 100.0;
        document_viewer::zoom_percentage(ui, zoom);

        if ToolButton::new(SettingsIcon::ZoomIn, &t!("pdfviewer.zoom_in"))
            .enabled(zoom < MAX_ZOOM)
            .show(ui)
            .clicked()
        {
            self.zoom_in();
        }

        let mut slider_zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        let response = document_viewer::zoom_slider(ui, &mut slider_zoom, MIN_ZOOM, MAX_ZOOM);
        if response.changed() {
            self.preview_zoom(slider_zoom);
        }
        // Pages are re-rendered once the drag ends; meanwhile the current
        // textures are stretched to the new size.
        if response.drag_stopped() || (response.changed() && !response.dragged()) {
            self.on_view_changed();
        }

        if ToolButton::new(SettingsIcon::ZoomOut, &t!("pdfviewer.zoom_out"))
            .enabled(zoom > MIN_ZOOM)
            .show(ui)
            .clicked()
        {
            self.zoom_out();
        }

        ui.add_space(6.0);

        for (mode, icon, tooltip) in [
            (
                ZoomMode::FitPage,
                SettingsIcon::Fit,
                t!("pdfviewer.fit_page"),
            ),
            (
                ZoomMode::FitWidth,
                SettingsIcon::Transfer,
                t!("pdfviewer.fit_width"),
            ),
        ] {
            if ToolButton::new(icon, &tooltip)
                .selected(self.zoom_mode == mode)
                .show(ui)
                .clicked()
                && self.zoom_mode != mode
            {
                self.zoom_mode = mode;
                self.on_view_changed();
            }
        }
    }

    fn document_details(&self, ui: &mut egui::Ui) {
        let colors = theme::settings_colors(ui.ctx());
        if matches!(self.document_status, DocumentStatus::LoadingMetadata) {
            ui.spinner();
            ui.label(RichText::new(t!("pdfviewer.loading_pages")).color(colors.secondary));
            return;
        }
        let pages = if self.total_pages == 1 {
            t!("pdfviewer.page_count_one")
        } else {
            t!("pdfviewer.page_count", count = self.total_pages)
        };
        ui.add(
            egui::Label::new(RichText::new(format!("{pages} · PDF")).color(colors.secondary))
                .selectable(false)
                .truncate(),
        );
    }
}
