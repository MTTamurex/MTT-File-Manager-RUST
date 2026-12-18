//! Text action in the accent colour with a trailing icon ("Calculate hash ›",
//! "Open full viewer ↗"), underlined while hovered.

use super::style::{self, BODY_SIZE};
use crate::ui::components::settings_ui::{paint_icon, SettingsIcon};
use eframe::egui;

const ICON_SIZE: f32 = 14.0;
const ICON_GAP: f32 = 5.0;

pub(crate) fn link(ui: &mut egui::Ui, text: &str, icon: Option<SettingsIcon>) -> egui::Response {
    let accent = style::colors(ui.ctx()).accent;
    let galley = ui.painter().layout_no_wrap(
        text.to_owned(),
        egui::FontId::proportional(BODY_SIZE),
        accent,
    );
    let icon_width = icon.map_or(0.0, |_| ICON_GAP + ICON_SIZE);
    let size = egui::vec2(
        galley.size().x + icon_width,
        galley.size().y.max(ICON_SIZE) + 4.0,
    );
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let text_pos = egui::pos2(rect.left(), rect.center().y - galley.size().y / 2.0);
        let text_width = galley.size().x;
        painter.galley(text_pos, galley, accent);
        if response.hovered() {
            let y = rect.center().y + BODY_SIZE / 2.0 + 1.0;
            painter.hline(rect.left()..=rect.left() + text_width, y, (1.0, accent));
        }
        if let Some(icon) = icon {
            let center = egui::pos2(rect.right() - ICON_SIZE / 2.0, rect.center().y);
            paint_icon(painter, icon, center, ICON_SIZE, accent);
        }
        if response.has_focus() {
            crate::ui::components::settings_ui::paint_focus_outline(ui, rect.expand(2.0), 4.0);
        }
    }
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), text));
    response
}
