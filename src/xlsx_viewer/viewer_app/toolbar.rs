use std::time::Instant;

use eframe::egui::{self, accesskit::Action};
use rust_i18n::t;

use super::XlsxViewerApp;
use crate::document_viewer;
use crate::ui::{
    components::settings_ui::{paint_focus_outline, SettingsIcon, ToolButton},
    theme,
};

const MIN_ZOOM: f32 = 0.25;
const MAX_ZOOM: f32 = 4.0;
const ZOOM_STEP: f32 = 1.2;
const MIN_SLIDER_WIDTH: f32 = 48.0;

impl XlsxViewerApp {
    pub(super) fn set_zoom(&mut self, zoom: f32) {
        let zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.zoom_preview = None;
        if self.zoom == zoom && self.render_error.is_none() {
            return;
        }
        self.zoom = zoom;
        self.prefetch_disabled = false;
        self.texture = None;
        self.latest_render_key = None;
        self.render_error = None;
    }

    pub(super) fn handle_keyboard(&mut self, ctx: &egui::Context) {
        if ctx.text_edit_focused() {
            return;
        }
        let (zoom_in, zoom_out, reset) = ctx.input(|input| {
            let control = input.modifiers.ctrl || input.modifiers.command;
            (
                control
                    && (input.key_pressed(egui::Key::Plus) || input.key_pressed(egui::Key::Equals)),
                control && input.key_pressed(egui::Key::Minus),
                control && input.key_pressed(egui::Key::Num0),
            )
        });

        if zoom_in {
            self.set_zoom(self.zoom * ZOOM_STEP);
        } else if zoom_out {
            self.set_zoom(self.zoom * (1.0 / ZOOM_STEP));
        } else if reset {
            self.set_zoom(1.0);
        }
    }

    pub(super) fn show_toolbar(&mut self, root_ui: &mut egui::Ui) {
        document_viewer::toolbar(root_ui, "xlsx_toolbar", |ui| {
            let can_copy = !self.selection.ranges.is_empty();
            let (icon, tooltip) = if can_copy
                && self
                    .copy_feedback_until
                    .is_some_and(|until| Instant::now() < until)
            {
                (SettingsIcon::CheckCircle, t!("xlsxviewer.copy_done"))
            } else {
                (SettingsIcon::Copy, t!("xlsxviewer.copy_selection_hint"))
            };
            if ToolButton::new(icon, &tooltip)
                .enabled(can_copy)
                .show(ui)
                .clicked()
            {
                self.copy_selection_with_feedback(ui.ctx());
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let tooltip = if self.search_active {
                    t!("xlsxviewer.search_close")
                } else {
                    t!("xlsxviewer.search_hint")
                };
                let response = ToolButton::new(SettingsIcon::Search, &tooltip)
                    .selected(self.search_active)
                    .show(ui);
                if response.has_focus() && self.search_active {
                    paint_focus_outline(ui, response.rect.shrink(3.0), 4.0);
                }
                if response.clicked() {
                    self.toggle_search();
                }
                if let Some((until, error)) = &self.copy_error {
                    if Instant::now() < *until {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(error).color(ui.visuals().error_fg_color),
                            )
                            .truncate(),
                        )
                        .on_hover_text(error);
                    }
                }
            });
        });
    }

    pub(super) fn show_status_bar(&mut self, root_ui: &mut egui::Ui) {
        let (left, right) = if root_ui.available_width() < 170.0 {
            (6, 6)
        } else {
            (14, 10)
        };
        document_viewer::status_bar_with_margins(root_ui, "xlsx_status_bar", left, right, |ui| {
            let count = self.sheet_names.len();
            let sheets = if count == 1 {
                t!("xlsxviewer.sheet_count_one")
            } else {
                t!("xlsxviewer.sheet_count", count = count)
            };
            let details = format!("XLSX · {sheets}");
            let compact = format!("XLSX · {count}");

            // Reserve the percentage slot before handling input so its text cannot move the rail.
            let percent_width = ToolButton::text_button_width(percentage_label_width(ui));
            let (percent_id, percent_rect) =
                ui.allocate_space(egui::vec2(percent_width, ToolButton::ICON_BUTTON_WIDTH));
            let zoom_in = ToolButton::new(SettingsIcon::ZoomIn, &t!("xlsxviewer.zoom_in"))
                .enabled(self.zoom < MAX_ZOOM)
                .show(ui);
            let (label, slider_width) = footer_layout(ui, &details, &compact);
            let slider_zoom = if let Some(width) = slider_width {
                self.show_zoom_slider(ui, width)
            } else {
                self.zoom_preview = None;
                None
            };
            let zoom_out = ToolButton::new(SettingsIcon::ZoomOut, &t!("xlsxviewer.zoom_out"))
                .enabled(self.zoom > MIN_ZOOM)
                .show(ui);

            let percent = zoom_percent(self.zoom_preview.or(slider_zoom).unwrap_or(self.zoom));
            let mut percent_ui = ui.new_child(
                egui::UiBuilder::new()
                    .id(percent_id)
                    .max_rect(percent_rect)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
            );
            let reset =
                ToolButton::text(&percent, &t!("xlsxviewer.zoom_reset")).show(&mut percent_ui);
            if reset.clicked() {
                self.set_zoom(1.0);
            } else if zoom_in.clicked() {
                self.set_zoom(self.zoom * ZOOM_STEP);
            } else if zoom_out.clicked() {
                self.set_zoom(self.zoom * (1.0 / ZOOM_STEP));
            } else if let Some(zoom) = slider_zoom {
                self.set_zoom(zoom);
            }

            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let mut text =
                    egui::RichText::new(label).color(theme::settings_colors(ui.ctx()).secondary);
                if label == "XLSX" && label_width(ui, label) > ui.available_width() {
                    text = text.small();
                }
                ui.add(egui::Label::new(text).truncate().selectable(false))
                    .on_hover_text(&details);
            });
        });
    }

    fn show_zoom_slider(&mut self, ui: &mut egui::Ui, width: f32) -> Option<f32> {
        let mut percent = self.zoom_preview.unwrap_or(self.zoom) * 100.0;
        let slider = egui::Slider::new(&mut percent, MIN_ZOOM * 100.0..=MAX_ZOOM * 100.0)
            .logarithmic(true)
            .smart_aim(false);
        let response = document_viewer::zoom_slider_control(ui, slider, width);
        let dragging = response.is_pointer_button_down_on();
        if dragging {
            response.request_focus();
        }
        let has_focus = response.has_focus();
        let (setting_value, step_delta) = ui.input(|input| {
            let setting_value = input
                .accesskit_action_requests(response.id, Action::SetValue)
                .next()
                .is_some();
            let mut increase = input.num_accesskit_action_requests(response.id, Action::Increment);
            let mut decrease = input.num_accesskit_action_requests(response.id, Action::Decrement);
            if has_focus {
                increase += input.num_presses(egui::Key::ArrowRight);
                decrease += input.num_presses(egui::Key::ArrowLeft);
            }
            (setting_value, increase as i32 - decrease as i32)
        });
        let target = if step_delta != 0 && !dragging && !setting_value {
            stepped_zoom(self.zoom, step_delta)
        } else {
            snap_zoom(self.zoom, percent / 100.0)
        };
        let commit =
            !dragging && (response.drag_stopped() || response.changed() || step_delta != 0);
        self.zoom_preview = dragging.then_some(target);
        let accessible_zoom = if dragging || commit {
            target
        } else {
            self.zoom
        };
        let label = t!("pdfviewer.current_zoom");
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_label(label.as_ref());
            node.set_value(zoom_percent(accessible_zoom));
            node.set_numeric_value(f64::from(accessible_zoom * 100.0));
        });
        (commit && target != self.zoom).then_some(target)
    }
}

fn footer_layout<'a>(ui: &egui::Ui, details: &'a str, compact: &'a str) -> (&'a str, Option<f32>) {
    let available =
        ui.available_width() - ToolButton::ICON_BUTTON_WIDTH - ui.spacing().item_spacing.x;
    let slider_space = available - ui.spacing().item_spacing.x;
    let preferred = (slider_space * 0.32).clamp(MIN_SLIDER_WIDTH, 140.0);
    for label in [details, compact] {
        let width = preferred.min(slider_space - label_width(ui, label));
        if width >= MIN_SLIDER_WIDTH {
            return (label, Some(width));
        }
    }
    for label in [details, compact] {
        if label_width(ui, label) <= available {
            return (label, None);
        }
    }
    ("XLSX", None)
}

fn percentage_label_width(ui: &egui::Ui) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    ui.fonts_mut(|fonts| {
        let widest_digit = ('0'..='9')
            .map(|digit| fonts.glyph_width(&font, digit))
            .fold(0.0, f32::max);
        (3.0 * widest_digit + fonts.glyph_width(&font, '%')).ceil()
    })
}

fn zoom_percent(zoom: f32) -> String {
    format!("{:.0}%", zoom * 100.0)
}

fn label_width(ui: &egui::Ui, label: &str) -> f32 {
    ui.painter()
        .layout_no_wrap(
            label.to_owned(),
            egui::TextStyle::Body.resolve(ui.style()),
            egui::Color32::PLACEHOLDER,
        )
        .size()
        .x
        .ceil()
}

pub(super) fn snap_zoom(zoom: f32, target: f32) -> f32 {
    if target <= MIN_ZOOM || target >= MAX_ZOOM {
        return target.clamp(MIN_ZOOM, MAX_ZOOM);
    }
    let steps = (target / zoom).log(ZOOM_STEP).round() as i32;
    stepped_zoom(zoom, steps)
}

pub(super) fn stepped_zoom(zoom: f32, steps: i32) -> f32 {
    (zoom * ZOOM_STEP.powi(steps)).clamp(MIN_ZOOM, MAX_ZOOM)
}
