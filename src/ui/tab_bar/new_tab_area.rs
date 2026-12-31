use super::TabBarAction;
use crate::infrastructure::windows::window_subclass::{
    clear_caption_drag_region, is_native_caption_drag_enabled, set_caption_drag_region_px,
};
use eframe::egui::{self, Color32, CornerRadius, Stroke, Vec2};

#[allow(clippy::too_many_arguments)]
pub(super) fn render_new_tab_and_drag_area(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    tab_height: f32,
    window_controls_width: f32,
    inactive_bg: Color32,
    hover_bg: Color32,
    text_color: Color32,
    tab_reorder_active: bool,
) -> TabBarAction {
    let new_tab_btn_width = super::strip::NEW_TAB_WIDTH;
    let (new_tab_rect, new_tab_response) = ui.allocate_exact_size(
        Vec2::new(new_tab_btn_width, tab_height),
        egui::Sense::click(),
    );

    let new_tab_clicked = new_tab_response.clicked();
    let (find_rect, find) = ui.allocate_exact_size(new_tab_rect.size(), egui::Sense::click());
    if find.hovered() {
        ui.painter()
            .rect_filled(find_rect.shrink(4.0), 4.0, hover_bg);
    }
    use crate::ui::components::settings_ui::{paint_icon, SettingsIcon};
    paint_icon(
        ui.painter(),
        SettingsIcon::Search,
        find_rect.center(),
        15.0,
        text_color,
    );
    let find_clicked = find.on_hover_text(rust_i18n::t!("tabs.find")).clicked();

    let remaining_width = ui.available_width() - window_controls_width;
    if remaining_width > 0.0 {
        let (drag_rect, _) =
            ui.allocate_exact_size(Vec2::new(remaining_width, tab_height), egui::Sense::hover());
        ui.painter().rect_filled(drag_rect, 0.0, inactive_bg);
        caption_drag(ui, ctx, drag_rect, tab_reorder_active);
    } else {
        clear_caption_drag_region();
    }

    // Keep "+" as a button, not as another tab.
    // Draw hover only to avoid visual seam with rounded tabs.
    if new_tab_response.hovered() {
        ui.painter().rect_filled(
            new_tab_rect.shrink2(Vec2::splat(4.0)),
            CornerRadius::same(4),
            hover_bg,
        );
    }

    let plus_center = new_tab_rect.center();
    let plus_size = 10.0;
    let plus_stroke = Stroke::new(1.0, text_color);
    ui.painter().line_segment(
        [
            plus_center + Vec2::new(-plus_size / 2.0, 0.0),
            plus_center + Vec2::new(plus_size / 2.0, 0.0),
        ],
        plus_stroke,
    );
    ui.painter().line_segment(
        [
            plus_center + Vec2::new(0.0, -plus_size / 2.0),
            plus_center + Vec2::new(0.0, plus_size / 2.0),
        ],
        plus_stroke,
    );

    if new_tab_clicked {
        TabBarAction::NewTab
    } else if find_clicked {
        TabBarAction::FindTab
    } else {
        TabBarAction::None
    }
}

/// Only the unoccupied portion of the caption may bypass egui hit testing.
pub(super) fn caption_drag(ui: &egui::Ui, ctx: &egui::Context, rect: egui::Rect, blocked: bool) {
    if blocked
        || !ui.is_enabled()
        || !rect.is_positive()
        || egui::Popup::is_any_open(ctx)
        || ctx
            .data(|d| d.get_temp::<usize>(egui::Id::new("tab_reorder_drag")))
            .is_some()
    {
        clear_caption_drag_region();
        return;
    }
    if is_native_caption_drag_enabled() {
        let ppp = ctx.pixels_per_point();
        set_caption_drag_region_px(
            (rect.min.x * ppp).round() as i32,
            (rect.min.y * ppp).round() as i32,
            (rect.width() * ppp).round() as i32,
            (rect.height() * ppp).round() as i32,
        );
    } else {
        let response = ui.interact(rect, ui.id().with("caption"), egui::Sense::click_and_drag());
        if response.double_clicked() {
            let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        } else if response.drag_started() || response.dragged() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
    }
}
