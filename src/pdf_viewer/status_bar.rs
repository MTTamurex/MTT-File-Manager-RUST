//! Bottom bar of the PDF viewer: page count (or the page-loading state) on the
//! left; fit width, fit page and zoom controls on the right.

use eframe::egui::{self, RichText};
use rust_i18n::t;

use super::viewer_app::{DocumentStatus, PdfViewerApp, ZoomMode, MAX_ZOOM, MIN_ZOOM};
use crate::ui::components::settings_ui::{SettingsIcon, ToolButton};
use crate::ui::theme;

const SLIDER_MIN_WIDTH: f32 = 80.0;
const SLIDER_MAX_WIDTH: f32 = 140.0;

impl PdfViewerApp {
    pub(super) fn show_status_bar(&mut self, root_ui: &mut egui::Ui) {
        let colors = theme::settings_colors(root_ui.ctx());
        let frame = egui::Frame::new()
            .fill(colors.sidebar)
            .inner_margin(egui::Margin {
                left: 14,
                right: 10,
                top: 2,
                bottom: 2,
            });
        egui::Panel::bottom("pdf_status_bar")
            .frame(frame)
            .show(root_ui, |ui| {
                let rect = ui.max_rect();
                ui.painter().hline(
                    rect.x_range(),
                    rect.top() - 2.0,
                    egui::Stroke::new(1.0, colors.card_border),
                );
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        self.zoom_controls(ui);
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            self.document_details(ui);
                        });
                    });
                });
            });
    }

    /// Laid out right to left: percentage, zoom in, slider, zoom out, fit page, fit width.
    fn zoom_controls(&mut self, ui: &mut egui::Ui) {
        let colors = theme::settings_colors(ui.ctx());
        let zoom = self.effective_zoom_pct / 100.0;

        let font = egui::TextStyle::Body.resolve(ui.style());
        let widest = ui
            .painter()
            .layout_no_wrap("888%".to_owned(), font.clone(), colors.text)
            .size()
            .x;
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(widest, ui.available_height().max(24.0)),
            egui::Sense::hover(),
        );
        ui.painter().text(
            rect.right_center(),
            egui::Align2::RIGHT_CENTER,
            format!("{:.0}%", self.effective_zoom_pct.round()),
            font,
            colors.text,
        );
        ui.add_space(4.0);

        if ToolButton::new(SettingsIcon::ZoomIn, &t!("pdfviewer.zoom_in"))
            .enabled(zoom < MAX_ZOOM)
            .show(ui)
            .clicked()
        {
            self.zoom_in();
        }

        let slider_width = (ui.available_width() * 0.15).clamp(SLIDER_MIN_WIDTH, SLIDER_MAX_WIDTH);
        ui.spacing_mut().slider_width = slider_width;
        let mut slider_zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        let slider = egui::Slider::new(&mut slider_zoom, MIN_ZOOM..=MAX_ZOOM)
            .logarithmic(true)
            .show_value(false)
            .trailing_fill(true);
        let response = ui.add(slider).on_hover_text(t!("pdfviewer.current_zoom"));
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
