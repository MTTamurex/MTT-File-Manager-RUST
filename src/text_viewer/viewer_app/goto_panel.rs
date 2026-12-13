//! Floating go-to-line panel, opened below its toolbar button. It overlays the
//! text, so opening or closing it never moves the lines.

use eframe::egui;
use rust_i18n::t;

use super::TextViewerApp;
use crate::ui::components::settings_ui::{paint_icon, SettingsIcon, ToolButton};
use crate::ui::theme;

const PANEL_MARGIN: f32 = 10.0;
/// Content width; the frame adds its margin around it.
const PANEL_WIDTH: f32 = 236.0;
const GO_BUTTON_WIDTH: f32 = 56.0;
const TITLE_ICON_SIZE: f32 = 16.0;

impl TextViewerApp {
    pub(super) fn show_goto_panel(
        &mut self,
        ctx: &egui::Context,
        reading_area: egui::Rect,
        button: egui::Rect,
    ) {
        if !self.goto_open {
            return;
        }
        let frame = super::toolbar::floating_panel_frame(ctx);
        egui::Area::new(egui::Id::new("text_goto_panel"))
            .fixed_pos(egui::pos2(button.left(), reading_area.top() + PANEL_MARGIN))
            .constrain_to(reading_area.shrink(PANEL_MARGIN))
            .show(ctx, |ui| {
                frame.show(ui, |ui| {
                    ui.set_width(PANEL_WIDTH);
                    ui.spacing_mut().item_spacing = egui::vec2(4.0, 6.0);
                    self.goto_header(ui);
                    self.goto_input_row(ui);
                    let colors = theme::settings_colors(ui.ctx());
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(t!(
                                "textviewer.goto_range",
                                max = self.total_lines.to_string()
                            ))
                            .small()
                            .color(colors.secondary),
                        )
                        .selectable(false),
                    );
                });
            });
    }

    fn goto_header(&mut self, ui: &mut egui::Ui) {
        let colors = theme::settings_colors(ui.ctx());
        ui.horizontal(|ui| {
            let (icon_rect, _) = ui.allocate_exact_size(
                egui::Vec2::splat(TITLE_ICON_SIZE + 4.0),
                egui::Sense::hover(),
            );
            paint_icon(
                ui.painter(),
                SettingsIcon::ListOrdered,
                icon_rect.center(),
                TITLE_ICON_SIZE,
                colors.secondary,
            );
            ui.add(
                egui::Label::new(egui::RichText::new(t!("textviewer.goto_title")).strong())
                    .selectable(false),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ToolButton::new(SettingsIcon::Close, &t!("textviewer.goto_close"))
                    .show(ui)
                    .clicked()
                {
                    self.goto_open = false;
                }
            });
        });
    }

    fn goto_input_row(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let input_width = ui.available_width() - GO_BUTTON_WIDTH - ui.spacing().item_spacing.x;
            let response =
                ui.add(egui::TextEdit::singleline(&mut self.goto_input).desired_width(input_width));

            if self.goto_focus_request {
                response.request_focus();
                self.goto_focus_request = false;
            }

            let go = ui
                .add(
                    egui::Button::new(t!("textviewer.goto_button").to_string())
                        .min_size(egui::vec2(GO_BUTTON_WIDTH, response.rect.height())),
                )
                .clicked()
                || (response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)));
            if go {
                if let Ok(line_number) = self.goto_input.trim().parse::<usize>() {
                    if (1..=self.total_lines).contains(&line_number) {
                        self.scroll_to_line = Some(line_number - 1);
                    }
                }
                self.goto_open = false;
            }
        });
    }
}
