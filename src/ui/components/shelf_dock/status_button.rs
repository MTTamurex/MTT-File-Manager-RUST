//! The status bar's shelf button toggles the dock, accepts drops and offers
//! commands for the entire shelf.

use super::ShelfAction;
use crate::app::shelf_state::ShelfScope;
use crate::ui::components::settings_ui::{paint_icon, SettingsIcon};
use crate::ui::theme;
use eframe::egui::{self, Rect, Sense};
use rust_i18n::t;

const ICON_SIZE: f32 = 14.0;
const PADDING_X: f32 = 9.0;
const GAP: f32 = 6.0;
const MAX_HEIGHT: f32 = 22.0;
const RADIUS: u8 = 4;
/// How far the drop zone reaches beyond each side of the button.
const DROP_MARGIN: f32 = 36.0;

/// What the status bar knows about the shelf.
#[derive(Clone, Copy)]
pub(crate) struct ShelfButton {
    pub count: usize,
    pub open: bool,
    /// Items are being dragged from somewhere other than the shelf.
    pub dragging_in: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShelfButtonAction {
    Toggle,
    Drop,
}

impl ShelfButton {
    pub(crate) fn context_menu(
        self,
        response: &egui::Response,
        has_destination: impl FnOnce() -> bool,
    ) -> Option<ShelfAction> {
        if self.dragging_in {
            return None;
        }
        super::menu::show(response, self.count, ShelfScope::All, has_destination)
    }
}

/// Draws the button centred in `slot`.
pub(crate) fn render(
    ui: &mut egui::Ui,
    slot: Rect,
    button: ShelfButton,
) -> (egui::Response, Option<ShelfButtonAction>) {
    let colors = theme::settings_colors(ui.ctx());
    // Icon and count share one colour: the accent, or the selection's text
    // colour on the highlighted button of an open dock.
    let content_color = if button.open && !button.dragging_in {
        theme::selection_text_color(ui.ctx())
    } else {
        colors.accent
    };
    let digits = ui.painter().layout_no_wrap(
        button.count.to_string(),
        egui::FontId::proportional(12.0),
        content_color,
    );
    let size = egui::vec2(
        PADDING_X + ICON_SIZE + GAP + digits.size().x + PADDING_X,
        MAX_HEIGHT.min(slot.height() - 2.0),
    );
    let rect = Rect::from_center_size(slot.center(), size);
    let label = if button.open {
        t!("shelf.hide", count = button.count)
    } else {
        t!("shelf.show", count = button.count)
    };
    let response = ui.interact(
        rect,
        egui::Id::new(super::menu::STATUS_BUTTON_ID),
        Sense::click(),
    );
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label.as_ref()));

    let drop_zone = Rect::from_min_max(
        egui::pos2(rect.left() - DROP_MARGIN, slot.top()),
        egui::pos2(rect.right() + DROP_MARGIN, slot.bottom()),
    );
    let drop_hovered = button.dragging_in
        && ui
            .input(|input| input.pointer.hover_pos())
            .is_some_and(|pointer| drop_zone.contains(pointer));

    if ui.is_rect_visible(drop_zone) {
        let painter = ui.painter();
        if button.dragging_in {
            // While dragging, the whole drop zone shows that it accepts items.
            let stroke = if drop_hovered {
                egui::Stroke::new(2.0, colors.accent)
            } else {
                egui::Stroke::new(1.0, colors.accent.gamma_multiply(0.5))
            };
            if drop_hovered {
                painter.rect_filled(drop_zone, RADIUS, colors.accent.gamma_multiply(0.15));
            }
            painter.rect_stroke(
                drop_zone.shrink(1.0),
                RADIUS,
                stroke,
                egui::StrokeKind::Inside,
            );
        } else if button.open {
            painter.rect_filled(rect, RADIUS, theme::selection_color(ui.ctx()));
        } else if response.hovered() {
            let hover = if ui.visuals().dark_mode {
                theme::color_dark_hover()
            } else {
                theme::color_hover()
            };
            painter.rect_filled(rect, RADIUS, hover);
        }
        let icon_center = egui::pos2(rect.left() + PADDING_X + ICON_SIZE / 2.0, rect.center().y);
        paint_icon(
            painter,
            SettingsIcon::Shelf,
            icon_center,
            ICON_SIZE,
            content_color,
        );
        let text_pos = egui::pos2(
            icon_center.x + ICON_SIZE / 2.0 + GAP,
            rect.center().y - digits.size().y / 2.0,
        );
        painter.galley(text_pos, digits, content_color);
    }

    if drop_hovered && ui.input(|input| input.pointer.primary_released()) {
        return (response, Some(ShelfButtonAction::Drop));
    }
    let response = if button.dragging_in {
        response
    } else {
        response.on_hover_text(label.as_ref())
    };
    let action = response.clicked().then_some(ShelfButtonAction::Toggle);
    (response, action)
}

#[cfg(test)]
mod tests;
