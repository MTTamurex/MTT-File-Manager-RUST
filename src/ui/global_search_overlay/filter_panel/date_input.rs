//! Masked date field in the order of the date format preference.

use super::super::date_filter::{
    format_date_input, formatted_date_cursor_index, reformat_date_input,
};
use super::super::layout::{CONTROL_HEIGHT, CONTROL_RADIUS};
use crate::domain::date_format::DateFormat;
use crate::ui::theme;
use eframe::egui;

/// Returns true when the text changed.
pub(super) fn render(ui: &mut egui::Ui, text: &mut String, order: &mut DateFormat) -> bool {
    reformat_date_input(text, order, crate::domain::date_format::date_format());
    let colors = theme::settings_colors(ui.ctx());
    let hint = order.hint();
    let mut changed = false;
    egui::Frame::NONE
        .fill(theme::input_bg_color(ui.ctx()))
        .inner_margin(egui::Margin::symmetric(8, 0))
        .stroke(egui::Stroke::new(1.0, colors.card_border))
        .corner_radius(CONTROL_RADIUS)
        .show(ui, |ui| {
            let response = ui.add_sized(
                [ui.available_width(), CONTROL_HEIGHT - 2.0],
                egui::TextEdit::singleline(text)
                    .hint_text(egui::RichText::new(hint).color(colors.secondary))
                    .text_color(colors.text)
                    .vertical_align(egui::Align::Center)
                    .margin(egui::Vec2::ZERO)
                    .frame(egui::Frame::NONE),
            );
            super::super::keyboard::track_filter_focus(&response);
            if !response.changed() {
                return;
            }
            let edit_state = egui::TextEdit::load_state(ui.ctx(), response.id);
            let cursor_range = edit_state
                .as_ref()
                .and_then(|state| state.cursor.char_range());
            let primary = cursor_range
                .map(|range| formatted_date_cursor_index(text, range.primary.index.0, *order));
            let secondary = cursor_range
                .map(|range| formatted_date_cursor_index(text, range.secondary.index.0, *order));
            *text = format_date_input(text, *order);
            if let (Some(mut state), Some(primary), Some(secondary)) =
                (edit_state, primary, secondary)
            {
                state.cursor.set_char_range(Some(egui::text::CCursorRange {
                    primary: egui::text::CCursor::new(primary),
                    secondary: egui::text::CCursor::new(secondary),
                    h_pos: None,
                }));
                state.store(ui.ctx(), response.id);
            }
            changed = true;
        });
    changed
}
