//! The dock's header, as low as the status bar: title and count on the
//! left, and the destination with the shelf's actions as icon buttons on
//! the right. The status bar's shelf button shows and hides the dock.

use super::controls::{destination_label, hint, icon_button};
use super::{paint_text, ShelfAction};
use crate::app::shelf_state::ShelfTransferKind;
use crate::app::ImageViewerApp;
use crate::ui::components::settings_ui::{paint_icon, SettingsIcon};
use crate::ui::theme::{self, SettingsColors};
use eframe::egui::{self, Rect, Sense};
use rust_i18n::t;

const PADDING_X: f32 = 12.0;
pub(super) const ICON_SIZE: f32 = 14.0;
pub(super) const FONT_SIZE: f32 = 12.5;
/// Space above and below the action buttons.
const BUTTON_INSET: f32 = 3.0;
pub(super) const RADIUS: u8 = 4;
/// Widest the destination may grow, as a share of the header.
const DESTINATION_SHARE: f32 = 0.3;

/// The status bar's height, so the header takes no more room than it.
fn height(ui: &egui::Ui) -> f32 {
    crate::ui::fonts::layout::row_height(ui, 24.0, 14.0, 4.0)
}

pub(super) fn render(
    app: &mut ImageViewerApp,
    ui: &mut egui::Ui,
    dragging_in: bool,
    drop_hovered: bool,
) -> Option<ShelfAction> {
    let colors = theme::settings_colors(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height(ui)),
        Sense::click_and_drag(),
    );
    let count = app.shelf.len();
    let selected = app.shelf.selected_count();
    let title_end = paint_title(ui, rect, count, selected, &colors);

    // Right-hand controls, laid out from the right edge inwards.
    let controls = Rect::from_min_max(
        egui::pos2(title_end + 16.0, rect.top()),
        egui::pos2(rect.right() - PADDING_X, rect.bottom()),
    );
    let destination = app.shelf_destination();
    let can_transfer = count > 0 && destination.is_some();
    let button = rect.height() - 2.0 * BUTTON_INSET;
    let mut action = None;
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(controls)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let unavailable = if count == 0 {
                t!("shelf.copy_unavailable_empty")
            } else {
                t!("shelf.copy_unavailable_destination")
            };
            let destination_text = destination.as_ref().map(|path| path.display().to_string());
            // With a selection, the buttons act on the selected items only.
            let transfer_tooltip = |all: &str, some: &str| match &destination_text {
                Some(path) if can_transfer && selected > 0 => {
                    t!(some, count = selected, path = path.as_str()).into_owned()
                }
                Some(path) if can_transfer => t!(all, path = path.as_str()).into_owned(),
                _ => unavailable.clone().into_owned(),
            };
            let clear_tooltip = if selected > 0 {
                t!("shelf.remove_selected", count = selected)
            } else {
                t!("shelf.clear_tooltip")
            };
            if icon_button(
                ui,
                SettingsIcon::Eraser,
                &clear_tooltip,
                count > 0,
                false,
                button,
                &colors,
            )
            .clicked()
            {
                action = Some(ShelfAction::RemoveTargets);
            }
            if icon_button(
                ui,
                SettingsIcon::Transfer,
                &transfer_tooltip("shelf.move_tooltip", "shelf.move_selected_tooltip"),
                can_transfer,
                false,
                button,
                &colors,
            )
            .clicked()
            {
                action = Some(ShelfAction::Transfer(ShelfTransferKind::Move));
            }
            if icon_button(
                ui,
                SettingsIcon::Clipboard,
                &transfer_tooltip("shelf.copy_tooltip", "shelf.copy_selected_tooltip"),
                can_transfer,
                true,
                button,
                &colors,
            )
            .clicked()
            {
                action = Some(ShelfAction::Transfer(ShelfTransferKind::Copy));
            }
            if dragging_in {
                hint(ui, &t!("shelf.drop_here"), drop_hovered, &colors);
            } else if let Some(path) = &destination {
                let max_width = (rect.width() * DESTINATION_SHARE).min(ui.available_width());
                destination_label(ui, path, max_width, &colors);
            }
        },
    );

    response.context_menu(|ui| {
        if let Some(chosen) = menu_items(ui, count, can_transfer) {
            action = Some(chosen);
            ui.close();
        }
    });
    // Dragging the header takes the selection, or every item, along.
    if !dragging_in && count > 0 && response.drag_started_by(egui::PointerButton::Primary) {
        let paths = app.shelf.targets();
        let primary_is_dir = paths.len() == 1
            && app
                .shelf
                .items()
                .iter()
                .any(|item| item.path == paths[0] && item.is_dir);
        action = Some(ShelfAction::BeginDrag {
            paths,
            primary_is_dir,
        });
    }
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        egui::Stroke::new(1.0, colors.card_border),
    );
    action
}

/// Shelf icon, title and item count, which reads `selected/total` while
/// some items are selected. Returns where they end.
fn paint_title(
    ui: &egui::Ui,
    rect: Rect,
    count: usize,
    selected: usize,
    colors: &SettingsColors,
) -> f32 {
    let center_y = rect.center().y;
    let mut x = rect.left() + PADDING_X;
    paint_icon(
        ui.painter(),
        SettingsIcon::Shelf,
        egui::pos2(x + ICON_SIZE / 2.0, center_y),
        ICON_SIZE,
        colors.accent,
    );
    x += ICON_SIZE + 7.0;
    let title = ui.painter().layout_no_wrap(
        t!("shelf.title").into_owned(),
        egui::FontId::proportional(FONT_SIZE),
        colors.text,
    );
    let title_width = title.size().x;
    paint_text(
        ui,
        Rect::from_min_max(
            egui::pos2(x, rect.top()),
            egui::pos2(x + title_width, rect.bottom()),
        ),
        title,
    );
    x += title_width + 7.0;

    // The count in the accent colour, with no background.
    let digits = ui.painter().layout_no_wrap(
        if selected > 0 {
            format!("{selected}/{count}")
        } else {
            count.to_string()
        },
        egui::FontId::proportional(FONT_SIZE),
        colors.accent,
    );
    let right = x + digits.size().x;
    paint_text(
        ui,
        Rect::from_min_max(egui::pos2(x, rect.top()), egui::pos2(right, rect.bottom())),
        digits,
    );
    right
}

/// The header's context menu: the same actions as its buttons, by name.
fn menu_items(ui: &mut egui::Ui, count: usize, can_transfer: bool) -> Option<ShelfAction> {
    let mut action = None;
    for (kind, label) in [
        (ShelfTransferKind::Copy, t!("shelf.copy_here")),
        (ShelfTransferKind::Move, t!("shelf.move_here")),
    ] {
        if ui
            .add_enabled(can_transfer, egui::Button::new(label))
            .clicked()
        {
            action = Some(ShelfAction::Transfer(kind));
        }
    }
    ui.separator();
    if ui
        .add_enabled(count > 0, egui::Button::new(t!("shelf.clear")))
        .clicked()
    {
        action = Some(ShelfAction::Clear);
    }
    action
}
