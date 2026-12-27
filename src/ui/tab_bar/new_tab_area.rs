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
    let tab_reorder_dragging = ctx
        .data(|data| data.get_temp::<usize>(egui::Id::new("tab_reorder_drag")))
        .is_some();
    let popup_open = egui::Popup::is_any_open(ctx);
    if remaining_width > 0.0 {
        let native_caption_drag = is_native_caption_drag_enabled();
        let sense = if native_caption_drag {
            egui::Sense::hover()
        } else {
            egui::Sense::click_and_drag()
        };
        let (drag_rect, drag_response) =
            ui.allocate_exact_size(Vec2::new(remaining_width, tab_height), sense);

        ui.painter().rect_filled(drag_rect, 0.0, inactive_bg);

        // Native caption clicks bypass egui. Keep this strip in the client area
        // while a popup is open so clicking it can dismiss the popup normally.
        if tab_reorder_active || tab_reorder_dragging || popup_open {
            clear_caption_drag_region();
        } else {
            let ppp = ctx.pixels_per_point();
            set_caption_drag_region_px(
                (drag_rect.min.x * ppp).round() as i32,
                (drag_rect.min.y * ppp).round() as i32,
                (drag_rect.width() * ppp).round() as i32,
                (drag_rect.height() * ppp).round() as i32,
            );
        }

        // Fallback path for environments where native caption drag is disabled.
        if !tab_reorder_active
            && !tab_reorder_dragging
            && !popup_open
            && !native_caption_drag
            && (drag_response.drag_started() || drag_response.dragged())
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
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
