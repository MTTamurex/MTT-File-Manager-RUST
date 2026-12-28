//! Bar above the results: how many there are, their order and row density.

use crate::app::global_search_state::{GlobalSearchSortMode, GlobalSearchState, RegexSearchError};
use crate::app::state::ImageViewerApp;
use crate::ui::components::settings_ui::{self, SettingsIcon};
use crate::ui::theme;
use eframe::egui::{self, RichText};
use rust_i18n::t;

const PADDING_X: f32 = 12.0;
const COUNT_SIZE: f32 = 12.5;
const SORT_MODES: [GlobalSearchSortMode; 3] = [
    GlobalSearchSortMode::Relevance,
    GlobalSearchSortMode::ModifiedDate,
    GlobalSearchSortMode::Name,
];

pub(super) fn sort_label(mode: GlobalSearchSortMode) -> String {
    match mode {
        GlobalSearchSortMode::Relevance => t!("search.sort_relevance"),
        GlobalSearchSortMode::ModifiedDate => t!("search.sort_modified_date"),
        GlobalSearchSortMode::Name => t!("search.sort_name"),
    }
    .into_owned()
}

/// Shown results, and of how many when the engine reports a total.
fn count_text(search: &GlobalSearchState, shown: usize) -> Option<String> {
    if search.query.is_empty() || (shown == 0 && search.results.is_empty()) {
        return None;
    }
    Some(if search.everything_view.is_active() {
        // Everything's count is the whole list: no "of" total to add.
        t!("search.results_count_partial", shown = shown).into_owned()
    } else if search.refreshing_everything_results() {
        t!("search.searching").into_owned()
    } else if search.regex_error == Some(RegexSearchError::TimedOut) {
        t!("search.regex_timed_out").into_owned()
    } else if let Some(total) = search.total_matches.filter(|&total| total >= shown as u64) {
        t!("search.results_count", shown = shown, total = total).into_owned()
    } else {
        t!("search.results_count_partial", shown = shown).into_owned()
    })
}

pub(super) fn render(
    ui: &mut egui::Ui,
    app: &mut ImageViewerApp,
    rect: egui::Rect,
    shown: usize,
) -> bool {
    let colors = theme::settings_colors(ui.ctx());
    let mut bar = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(egui::vec2(PADDING_X, 0.0)))
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    let ui = &mut bar;
    ui.spacing_mut().item_spacing.x = 4.0;
    let search = &mut app.global_search;
    let mut view_changed = false;

    for (compact, icon, label) in [
        (true, SettingsIcon::Table, t!("search.density_compact")),
        (false, SettingsIcon::List, t!("search.density_comfortable")),
    ] {
        let selected = search.view.compact_rows == compact;
        if settings_ui::icon_toggle_button(ui, icon, selected, &label).clicked() && !selected {
            search.view.compact_rows = compact;
            view_changed = true;
        }
    }
    ui.add_space(6.0);

    // Relevance keeps the engine's order, which has no reverse.
    let fixed = search.sort_mode == GlobalSearchSortMode::Relevance;
    let direction_label = if fixed {
        t!("search.sort_direction_fixed")
    } else if search.sort_descending {
        t!("search.sort_descending")
    } else {
        t!("search.sort_ascending")
    };
    let direction = ui
        .add_enabled_ui(!fixed, |ui| {
            direction_button(ui, search.sort_descending, &direction_label)
        })
        .inner
        .on_disabled_hover_text(direction_label.as_ref());
    if direction.clicked() {
        search.sort_descending = !search.sort_descending;
        search.clear_result_selection();
    }

    let font = egui::TextStyle::Button.resolve(ui.style());
    let widest = SORT_MODES
        .iter()
        .map(|mode| {
            ui.painter()
                .layout_no_wrap(sort_label(*mode), font.clone(), egui::Color32::WHITE)
                .size()
                .x
        })
        .fold(0.0, f32::max);
    let original = search.sort_mode;
    egui::ComboBox::from_id_salt("global_search_sort_mode")
        .popup_style(theme::stable_menu_rows.into())
        .width(widest + 2.0 * ui.spacing().button_padding.x + ui.spacing().icon_width + 4.0)
        .selected_text(sort_label(original))
        .show_ui(ui, |ui| {
            for mode in SORT_MODES {
                ui.selectable_value(&mut search.sort_mode, mode, sort_label(mode));
            }
        })
        .response
        .on_hover_text(t!("search.sort_by_tooltip"));
    if search.sort_mode != original {
        search.clear_result_selection();
    }

    if let Some(count) = count_text(search, shown) {
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add(
                egui::Label::new(RichText::new(count).size(COUNT_SIZE).color(colors.text))
                    .truncate(),
            );
        });
    }
    if view_changed {
        app.save_preferences_async();
    }
    view_changed
}

/// An arrow pointing up for ascending order and down for descending order.
fn direction_button(ui: &mut egui::Ui, descending: bool, label: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(26.0), egui::Sense::click());
    let response = response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(label);
    if ui.is_rect_visible(rect) {
        let colors = theme::settings_colors(ui.ctx());
        let active = ui.is_enabled() && (response.hovered() || response.has_focus());
        if active {
            ui.painter().rect_filled(rect, 6.0, colors.control_hover);
        }
        let color = if !ui.is_enabled() {
            ui.visuals().widgets.noninteractive.fg_stroke.color
        } else if active {
            colors.accent
        } else {
            colors.text
        };
        let stroke = egui::Stroke::new(1.5, color);
        let (tip, tail) = if descending {
            (
                rect.center() + egui::vec2(0.0, 6.0),
                rect.center() - egui::vec2(0.0, 6.0),
            )
        } else {
            (
                rect.center() - egui::vec2(0.0, 6.0),
                rect.center() + egui::vec2(0.0, 6.0),
            )
        };
        let back = if descending { -4.0 } else { 4.0 };
        ui.painter().line_segment([tail, tip], stroke);
        ui.painter()
            .line_segment([tip, tip + egui::vec2(-4.0, back)], stroke);
        ui.painter()
            .line_segment([tip, tip + egui::vec2(4.0, back)], stroke);
        if response.has_focus() {
            settings_ui::paint_focus_outline(ui, rect, 6.0);
        }
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    response
}
