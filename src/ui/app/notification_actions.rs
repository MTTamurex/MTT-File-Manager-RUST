//! Action buttons on notification toasts (e.g. "View details" on a finished
//! cleanup) and their dispatch.

use crate::app::state::ImageViewerApp;
use crate::application::NotificationAction;
use eframe::egui;
use rust_i18n::t;

/// Extra toast height reserved for the action row.
pub(super) const ACTION_ROW_HEIGHT: f32 = 20.0;

fn label(action: NotificationAction) -> String {
    match action {
        NotificationAction::ShowCleanupDetails => t!("cleanup.details_button").to_string(),
    }
}

/// Draws the action as a link at the bottom-right of the toast. Returns true
/// when it was clicked.
pub(super) fn render_action(
    ui: &mut egui::Ui,
    toast_rect: egui::Rect,
    inner_pad: f32,
    action: NotificationAction,
    color: egui::Color32,
) -> bool {
    let galley =
        ui.painter()
            .layout_no_wrap(label(action), egui::FontId::proportional(13.0), color);
    let size = galley.size();
    let rect = egui::Rect::from_min_size(
        egui::pos2(
            toast_rect.max.x - inner_pad - size.x,
            toast_rect.max.y - inner_pad / 2.0 - size.y,
        ),
        size,
    );
    let response = ui.allocate_rect(rect, egui::Sense::click());
    ui.painter().galley(rect.min, galley, color);
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter()
            .hline(rect.x_range(), rect.max.y, egui::Stroke::new(1.0, color));
    }
    response.clicked()
}

pub(super) fn dispatch(app: &mut ImageViewerApp, action: NotificationAction) {
    match action {
        NotificationAction::ShowCleanupDetails => app.show_cleanup_details(),
    }
}
