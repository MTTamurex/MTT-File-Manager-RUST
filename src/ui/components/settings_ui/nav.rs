//! Navigation entries of the settings sidebar.

use super::icon::{paint_icon, SettingsIcon};
use super::interaction::Control;
use super::style::{NAV_ICON_SIZE, NAV_TEXT_SIZE, SPACE_MD};
use super::{accent_tint, hover_fill, paint_focus_outline};
use crate::ui::theme;
use eframe::egui::{self, Pos2, Rect, RichText, Vec2, WidgetInfo, WidgetType};

const NAV_ITEM_HEIGHT: f32 = 36.0;
const NAV_ITEM_RADIUS: f32 = 8.0;

/// Sidebar entry with an icon, rounded hover/selection and an accent indicator.
/// Returns true when clicked.
pub fn nav_item(ui: &mut egui::Ui, icon: SettingsIcon, label: &str, selected: bool) -> bool {
    let size = Vec2::new(ui.available_width(), NAV_ITEM_HEIGHT);
    let (rect, response) = Control::SidebarItem.allocate(ui, size);
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);

    if ui.is_rect_visible(rect) {
        let colors = theme::settings_colors(ui.ctx());
        let painter = ui.painter();
        if selected {
            painter.rect_filled(rect, NAV_ITEM_RADIUS, accent_tint(ui.ctx()));
            let indicator = Rect::from_min_size(
                Pos2::new(rect.min.x, rect.center().y - 8.0),
                Vec2::new(3.0, 16.0),
            );
            painter.rect_filled(indicator, 1.5, colors.accent);
        } else if response.hovered() || response.has_focus() {
            painter.rect_filled(rect, NAV_ITEM_RADIUS, hover_fill(ui.ctx()));
        }
        let icon_center = Pos2::new(rect.min.x + SPACE_MD + NAV_ICON_SIZE / 2.0, rect.center().y);
        let icon_color = if selected {
            colors.accent
        } else {
            colors.secondary
        };
        paint_icon(painter, icon, icon_center, NAV_ICON_SIZE, icon_color);

        let mut text = RichText::new(label).size(NAV_TEXT_SIZE).color(colors.text);
        if selected {
            text = text.strong();
        }
        let text_left = rect.min.x + SPACE_MD + NAV_ICON_SIZE + SPACE_MD;
        let galley = egui::WidgetText::from(text).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            rect.max.x - text_left - SPACE_MD,
            egui::FontId::proportional(NAV_TEXT_SIZE),
        );
        let text_pos = Pos2::new(text_left, rect.center().y - 0.5 * galley.size().y);
        ui.painter().galley(text_pos, galley, colors.text);
        if response.has_focus() {
            paint_focus_outline(ui, rect, NAV_ITEM_RADIUS);
        }
    }

    response.widget_info(|| {
        WidgetInfo::selected(WidgetType::Button, response.enabled(), selected, label)
    });
    response.clicked()
}
