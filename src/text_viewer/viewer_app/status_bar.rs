//! Bottom bar of the text viewer: line count, file size and encoding on the
//! left; font size controls on the right.

use eframe::egui::{self, RichText};
use rust_i18n::t;

use super::{TextViewerApp, MAX_FONT_SIZE, MIN_FONT_SIZE};
use crate::ui::components::settings_ui::{SettingsIcon, ToolButton};
use crate::ui::theme;

const SLIDER_MIN_WIDTH: f32 = 80.0;
const SLIDER_MAX_WIDTH: f32 = 140.0;

impl TextViewerApp {
    pub(super) fn show_status_bar(&mut self, root_ui: &mut egui::Ui) {
        let colors = theme::settings_colors(root_ui.ctx());
        let frame = egui::Frame::new()
            .fill(theme::effects::bar(root_ui.ctx(), colors.sidebar))
            .inner_margin(egui::Margin {
                left: 14,
                right: 10,
                top: 2,
                bottom: 2,
            });
        egui::Panel::bottom("text_status_bar")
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
                        self.font_size_controls(ui);
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            self.file_details(ui);
                        });
                    });
                });
            });
    }

    /// Laid out right to left: size, increase, slider, decrease.
    fn font_size_controls(&mut self, ui: &mut egui::Ui) {
        let colors = theme::settings_colors(ui.ctx());
        let font = egui::TextStyle::Body.resolve(ui.style());
        // Sized for the widest value so the controls never shift.
        let widest = ui
            .painter()
            .layout_no_wrap(font_size_text(MAX_FONT_SIZE), font.clone(), colors.text)
            .size()
            .x;
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(widest, ui.available_height().max(24.0)),
            egui::Sense::hover(),
        );
        ui.painter().text(
            rect.right_center(),
            egui::Align2::RIGHT_CENTER,
            font_size_text(self.font_size),
            font,
            colors.text,
        );
        ui.add_space(4.0);

        if ToolButton::new(SettingsIcon::ZoomIn, &t!("textviewer.font_increase"))
            .enabled(self.font_size < MAX_FONT_SIZE)
            .show(ui)
            .clicked()
        {
            self.font_size = (self.font_size + 1.0).min(MAX_FONT_SIZE);
        }

        let slider_width = (ui.available_width() * 0.15).clamp(SLIDER_MIN_WIDTH, SLIDER_MAX_WIDTH);
        ui.spacing_mut().slider_width = slider_width;
        ui.add(
            egui::Slider::new(&mut self.font_size, MIN_FONT_SIZE..=MAX_FONT_SIZE)
                .step_by(1.0)
                .show_value(false)
                .trailing_fill(true),
        )
        .on_hover_text(t!("textviewer.font_size"));

        if ToolButton::new(SettingsIcon::ZoomOut, &t!("textviewer.font_decrease"))
            .enabled(self.font_size > MIN_FONT_SIZE)
            .show(ui)
            .clicked()
        {
            self.font_size = (self.font_size - 1.0).max(MIN_FONT_SIZE);
        }
    }

    fn file_details(&self, ui: &mut egui::Ui) {
        let colors = theme::settings_colors(ui.ctx());
        let lines = t!(
            "textviewer.line_count",
            count = self.total_lines.to_string()
        );
        let details = format!(
            "{lines} · {} · {}",
            format_file_size(self.file_size_bytes),
            self.encoding_label
        );
        ui.add(
            egui::Label::new(RichText::new(details).color(colors.secondary))
                .selectable(false)
                .truncate(),
        );
    }
}

fn font_size_text(size: f32) -> String {
    format!("{size:.0} px")
}

fn format_file_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}
