//! Shared controls for the Sort by and Group by dropdowns.
use super::column_options;
use crate::app::ImageViewerApp;
use crate::domain::file_entry::SortMode;
use crate::domain::list_columns::{ColumnId, ColumnLayout};
use eframe::egui;
use rust_i18n::t;

#[derive(Debug, PartialEq)]
pub(super) enum Action<T> {
    Select(T),
    Remove(ColumnId),
}

pub(super) fn remove(app: &mut ImageViewerApp, id: ColumnId) {
    app.quick_sort_dirty |= column_options::quick_sort::remove_criterion(
        SortMode::Column(id),
        column_options::scope(app),
        &mut app.columns.preferences,
        &app.columns.catalog,
        &mut app.quick_sort.buttons,
    );
    app.save_preferences();
    app.ui_ctx.request_repaint();
}

pub(super) fn combo_box(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    layout: &ColumnLayout,
) -> egui::ComboBox {
    // Match the minimum control height to the dropdown so it stays centered.
    let height =
        ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y;
    ui.spacing_mut().interact_size.y = height.max(ui.spacing().icon_width);
    // egui reuses the last popup height as the next scroll area's limit.
    // A menu first opened with five rows would otherwise clip the sixth.
    let extra = column_options::additional_columns(layout).count();
    egui::ComboBox::from_id_salt((id, extra, height.to_bits()))
        .popup_style(super::menu_popup_style.into())
        .height(super::criteria_menu_height(ui))
}

pub(super) fn rows<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    current: T,
    choices: Vec<(T, String)>,
    column: impl Fn(T) -> Option<ColumnId>,
) -> Option<Action<T>> {
    let mut picked = None;
    for (mode, label) in choices {
        if let Some(id) = column(mode) {
            let (choice, remove) = ui
                .push_id(id, |ui| {
                    extra_row(ui, &label, |ui, size| {
                        // The conventional dropdown can expand for long labels.
                        ui.add(egui::Button::selectable(current == mode, &label).min_size(size))
                    })
                })
                .inner;
            if remove.clicked() {
                ui.close();
                picked = Some(Action::Remove(id));
            } else if choice.clicked() {
                picked = Some(Action::Select(mode));
            }
        } else if ui.selectable_label(current == mode, label).clicked() {
            picked = Some(Action::Select(mode));
        }
    }
    picked
}

pub(super) fn extra_row(
    ui: &mut egui::Ui,
    label: &str,
    render_choice: impl FnOnce(&mut egui::Ui, egui::Vec2) -> egui::Response,
) -> (egui::Response, egui::Response) {
    let side = ui.spacing().interact_size.y;
    let size = egui::vec2(ui.available_width(), side);
    let layout = egui::Layout::left_to_right(egui::Align::Center).with_main_align(egui::Align::Min);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let width = (ui.available_width() - side - ui.spacing().item_spacing.x).max(0.0);
        let choice = render_choice(ui, egui::vec2(width, side));
        ui.spacing_mut().button_padding.x = 0.0;
        let remove = ui.add_sized(
            egui::Vec2::splat(side),
            egui::Button::new("×").frame_when_inactive(false),
        );
        let hint = t!("secondary_toolbar.remove_criterion", name = label);
        remove.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), hint.as_ref())
        });
        (choice, remove.on_hover_text(hint))
    })
    .inner
}
