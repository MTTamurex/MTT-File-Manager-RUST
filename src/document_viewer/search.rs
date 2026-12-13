use eframe::egui;
use rust_i18n::t;

use super::group_separator;
use crate::ui::components::settings_ui::{SettingsIcon, ToolButton};
use crate::ui::theme;

pub(crate) enum SearchAction {
    Search,
    Previous,
    Next,
    Close,
}

pub(crate) fn search_input(ui: &mut egui::Ui, query: &mut String) -> egui::Response {
    search_input_with_hint(ui, query, &t!("pdfviewer.search_placeholder"), 200.0)
}

pub(crate) fn search_input_with_hint(
    ui: &mut egui::Ui,
    query: &mut String,
    hint: &str,
    width: f32,
) -> egui::Response {
    ui.add(
        egui::TextEdit::singleline(query)
            .hint_text(hint)
            .desired_width(width),
    )
}

pub(crate) fn search_input_action(ui: &egui::Ui, input: &egui::Response) -> Option<SearchAction> {
    if (input.has_focus() || input.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        if ui.input(|i| i.modifiers.shift) {
            Some(SearchAction::Previous)
        } else {
            Some(SearchAction::Search)
        }
    } else {
        None
    }
}

pub(crate) fn search_status(
    ui: &mut egui::Ui,
    searching: bool,
    searched: bool,
    current: usize,
    total: usize,
) {
    let colors = theme::settings_colors(ui.ctx());
    let (text, color) = if searching {
        (t!("pdfviewer.search_searching"), colors.secondary)
    } else if total > 0 {
        (
            t!(
                "pdfviewer.search_result_count",
                current = current + 1,
                total = total
            ),
            colors.secondary,
        )
    } else if searched {
        (t!("pdfviewer.search_no_results"), colors.error)
    } else {
        return;
    };
    ui.add_space(6.0);
    ui.add(egui::Label::new(egui::RichText::new(text).color(color)).selectable(false));
    ui.add_space(6.0);
}

pub(crate) fn search_actions(ui: &mut egui::Ui, has_results: bool) -> Option<SearchAction> {
    let mut action = None;
    if ToolButton::new(SettingsIcon::Search, &t!("pdfviewer.search_button"))
        .show(ui)
        .clicked()
    {
        action = Some(SearchAction::Search);
    }
    group_separator(ui);
    if ToolButton::new(SettingsIcon::ChevronLeft, &t!("pdfviewer.search_prev"))
        .enabled(has_results)
        .show(ui)
        .clicked()
    {
        action = Some(SearchAction::Previous);
    }
    if ToolButton::new(SettingsIcon::ChevronRight, &t!("pdfviewer.search_next"))
        .enabled(has_results)
        .show(ui)
        .clicked()
    {
        action = Some(SearchAction::Next);
    }
    if ToolButton::new(SettingsIcon::Close, &t!("pdfviewer.search_close"))
        .show(ui)
        .clicked()
    {
        action = Some(SearchAction::Close);
    }
    action
}

pub(crate) fn search_actions_width(item_spacing: f32) -> f32 {
    4.0 * ToolButton::ICON_BUTTON_WIDTH + super::group_separator_width() + 5.0 * item_spacing
}
