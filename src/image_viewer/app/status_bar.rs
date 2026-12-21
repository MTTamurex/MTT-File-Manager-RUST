//! Bottom bar: image size, format and the latest status message on the left;
//! fit, actual size and zoom controls on the right.

use crate::ui::components::settings_ui::{SettingsIcon, ToolButton};
use crate::ui::theme;
use eframe::egui::{self, RichText};
use rust_i18n::t;
use std::path::Path;

use super::{MAX_ZOOM_FACTOR, MIN_ZOOM_FACTOR};

/// Zoom change of one zoom-in/zoom-out step (button or click on the image).
pub(super) const ZOOM_STEP: f32 = 1.25;
const SLIDER_MIN_WIDTH: f32 = 80.0;
const SLIDER_MAX_WIDTH: f32 = 140.0;

impl super::DedicatedImageViewerApp {
    pub(super) fn render_status_bar(&mut self, root_ui: &mut egui::Ui) {
        let colors = theme::settings_colors(root_ui.ctx());
        let frame = egui::Frame::new()
            .fill(theme::effects::bar(root_ui.ctx(), colors.sidebar))
            .inner_margin(egui::Margin {
                left: 14,
                right: 10,
                top: 2,
                bottom: 2,
            });
        egui::Panel::bottom("image_viewer_status_bar")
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
                            self.image_details(ui);
                        });
                    });
                });
            });
    }

    /// Laid out right to left: percentage, zoom in, slider, zoom out, 1:1, fit.
    fn zoom_controls(&mut self, ui: &mut egui::Ui) {
        let colors = theme::settings_colors(ui.ctx());
        let enabled = self.has_current_texture();

        let percent = format!("{:.0}%", self.zoom_percent_display.round());
        let font = egui::TextStyle::Body.resolve(ui.style());
        let widest = ui
            .painter()
            .layout_no_wrap("8888%".to_owned(), font.clone(), colors.text)
            .size()
            .x;
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(widest, ui.available_height().max(24.0)),
            egui::Sense::hover(),
        );
        ui.painter().text(
            rect.right_center(),
            egui::Align2::RIGHT_CENTER,
            percent,
            font,
            colors.text,
        );
        ui.add_space(4.0);

        if ToolButton::new(SettingsIcon::ZoomIn, &t!("imageviewer.zoom_in"))
            .enabled(enabled && self.zoom_factor < MAX_ZOOM_FACTOR)
            .show(ui)
            .clicked()
        {
            self.zoom_by(ZOOM_STEP);
        }

        let slider_width = (ui.available_width() * 0.15).clamp(SLIDER_MIN_WIDTH, SLIDER_MAX_WIDTH);
        ui.spacing_mut().slider_width = slider_width;
        let mut slider_zoom = self.zoom_factor;
        let slider = egui::Slider::new(&mut slider_zoom, MIN_ZOOM_FACTOR..=MAX_ZOOM_FACTOR)
            .show_value(false)
            .trailing_fill(true);
        if ui
            .add_enabled(enabled, slider)
            .on_hover_text(t!("imageviewer.current_zoom"))
            .changed()
        {
            self.zoom_factor = slider_zoom.clamp(MIN_ZOOM_FACTOR, MAX_ZOOM_FACTOR);
        }

        if ToolButton::new(SettingsIcon::ZoomOut, &t!("imageviewer.zoom_out"))
            .enabled(enabled && self.zoom_factor > MIN_ZOOM_FACTOR)
            .show(ui)
            .clicked()
        {
            self.zoom_by(1.0 / ZOOM_STEP);
        }

        ui.add_space(6.0);

        if ToolButton::text("1:1", &t!("imageviewer.actual_size"))
            .enabled(enabled)
            .show(ui)
            .clicked()
        {
            self.show_actual_size();
        }
        if ToolButton::new(SettingsIcon::Fit, &t!("imageviewer.fit_window"))
            .enabled(enabled)
            .selected(enabled && self.is_fit_to_window())
            .show(ui)
            .clicked()
        {
            self.fit_to_window();
        }
    }

    fn image_details(&self, ui: &mut egui::Ui) {
        let colors = theme::settings_colors(ui.ctx());
        ui.spacing_mut().item_spacing.x = 6.0;
        let details = image_details_text(
            self.image_resolution,
            self.current_path().map(|path| path.as_path()),
        );
        let has_details = !details.is_empty();
        if has_details {
            ui.add(
                egui::Label::new(RichText::new(details).color(colors.secondary))
                    .selectable(false)
                    .truncate(),
            );
        }
        if let Some(status) = &self.status_message {
            if has_details {
                ui.label(RichText::new("·").color(colors.secondary));
            }
            let color = if status.is_error {
                colors.error
            } else {
                colors.success
            };
            ui.add(egui::Label::new(RichText::new(&status.text).color(color)).truncate())
                .on_hover_text(&status.text);
        }
    }

    pub(super) fn zoom_by(&mut self, factor: f32) {
        self.zoom_factor = (self.zoom_factor * factor).clamp(MIN_ZOOM_FACTOR, MAX_ZOOM_FACTOR);
    }

    /// The zoom factor is relative to the fit-to-window scale, so 1.0 keeps
    /// the image fitted as the window is resized.
    fn fit_to_window(&mut self) {
        self.zoom_factor = 1.0;
    }

    fn is_fit_to_window(&self) -> bool {
        (self.zoom_factor - 1.0).abs() < f32::EPSILON
    }

    /// One texture pixel per screen pixel, within the existing zoom limits.
    fn show_actual_size(&mut self) {
        if self.fit_scale > 0.0 {
            self.zoom_factor = (1.0 / self.fit_scale).clamp(MIN_ZOOM_FACTOR, MAX_ZOOM_FACTOR);
        }
    }
}

/// "3456 × 2592 · JPEG", leaving out whatever is unknown.
fn image_details_text(resolution: Option<(u32, u32)>, path: Option<&Path>) -> String {
    let dimensions =
        resolution.map(|(w, h)| t!("imageviewer.dimensions", w = w, h = h).to_string());
    let format = path.and_then(format_name);
    match (dimensions, format) {
        (Some(dimensions), Some(format)) => format!("{dimensions} · {format}"),
        (Some(text), None) | (None, Some(text)) => text,
        (None, None) => String::new(),
    }
}

/// Format named by the file extension; no file is read.
fn format_name(path: &Path) -> Option<String> {
    let extension = path.extension()?.to_str()?.to_ascii_uppercase();
    let name = match extension.as_str() {
        "JPG" | "JPE" | "JFIF" => "JPEG".to_owned(),
        "TIF" => "TIFF".to_owned(),
        _ => extension,
    };
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_comes_from_the_extension() {
        assert_eq!(format_name(Path::new("photo.jpg")).as_deref(), Some("JPEG"));
        assert_eq!(format_name(Path::new("scan.tif")).as_deref(), Some("TIFF"));
        assert_eq!(format_name(Path::new("icon.png")).as_deref(), Some("PNG"));
        assert_eq!(format_name(Path::new("no_extension")), None);
    }

    #[test]
    fn details_skip_unknown_parts_without_stray_separators() {
        let path = Path::new("image.webp");
        assert_eq!(image_details_text(None, Some(path)), "WEBP");
        assert_eq!(image_details_text(None, None), "");
        let both = image_details_text(Some((640, 480)), Some(path));
        assert!(both.starts_with("640") && both.ends_with(" · WEBP"));
    }
}
