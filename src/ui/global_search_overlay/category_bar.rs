//! Quick file categories, always visible under the search field.

use super::filters::category_label;
use super::layout::{CATEGORY_HEIGHT, CONTROL_RADIUS};
use crate::app::global_search_state::{GlobalSearchCategory, GlobalSearchState};
use crate::ui::components::settings_ui::{self, SettingsIcon};
use crate::ui::theme;
use eframe::egui;

const ITEM_HEIGHT: f32 = 26.0;
const ICON_SIZE: f32 = 14.0;
const TEXT_SIZE: f32 = 13.0;

const CATEGORIES: [(GlobalSearchCategory, SettingsIcon); 8] = [
    (GlobalSearchCategory::All, SettingsIcon::Layers),
    (GlobalSearchCategory::Files, SettingsIcon::File),
    (GlobalSearchCategory::Folders, SettingsIcon::Folder),
    (GlobalSearchCategory::Images, SettingsIcon::Image),
    (GlobalSearchCategory::Videos, SettingsIcon::Video),
    (GlobalSearchCategory::Audio, SettingsIcon::Audio),
    (GlobalSearchCategory::Documents, SettingsIcon::Document),
    (
        GlobalSearchCategory::Applications,
        SettingsIcon::Application,
    ),
];

pub(super) fn render(ui: &mut egui::Ui, search: &mut GlobalSearchState) {
    ui.add_space((CATEGORY_HEIGHT - ITEM_HEIGHT) / 2.0 + 4.0);
    // Wraps onto a second line in narrow windows instead of clipping.
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
        for (category, icon) in CATEGORIES {
            let selected = search.category == category;
            if item(ui, icon, &category_label(category), selected).clicked() && !selected {
                search.category = category;
                search.clear_result_selection();
            }
        }
    });
    ui.add_space((CATEGORY_HEIGHT - ITEM_HEIGHT) / 2.0);
}

fn item(ui: &mut egui::Ui, icon: SettingsIcon, label: &str, selected: bool) -> egui::Response {
    let colors = theme::settings_colors(ui.ctx());
    let font = egui::FontId::proportional(TEXT_SIZE);
    let text_color = if selected { colors.accent } else { colors.text };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, text_color);
    let width = 8.0 + ICON_SIZE + 6.0 + galley.size().x + 10.0;
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, ITEM_HEIGHT), egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if ui.is_rect_visible(rect) {
        if selected {
            ui.painter()
                .rect_filled(rect, CONTROL_RADIUS, settings_ui::accent_tint(ui.ctx()));
        } else if response.hovered() {
            ui.painter()
                .rect_filled(rect, CONTROL_RADIUS, settings_ui::hover_fill(ui.ctx()));
        }
        let icon_color = if selected {
            colors.accent
        } else {
            colors.secondary
        };
        settings_ui::paint_icon(
            ui.painter(),
            icon,
            egui::pos2(rect.left() + 8.0 + ICON_SIZE / 2.0, rect.center().y),
            ICON_SIZE,
            icon_color,
        );
        let text_pos = egui::pos2(
            rect.left() + 8.0 + ICON_SIZE + 6.0,
            rect.center().y - galley.size().y / 2.0,
        );
        ui.painter().galley(text_pos, galley, text_color);
        if response.has_focus() {
            settings_ui::paint_focus_outline(ui, rect, CONTROL_RADIUS);
        }
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::RadioButton,
            ui.is_enabled(),
            selected,
            label,
        )
    });
    response
}
