use crate::ui::components::settings_ui::{
    interaction::{prepare_dismissal, Control},
    SettingsIcon,
};
use crate::ui::svg_icons::SvgIconManager;
use crate::ui::theme;
use eframe::egui::{self, Color32, RichText};
use rust_i18n::t;

const TITLE_BAR_HEIGHT: f32 = 48.0;

/// Reserve the close button first so it stays usable in a narrow window.
pub(super) fn render_settings_title_bar(
    ui: &mut egui::Ui,
    icons: &mut SvgIconManager,
    dark_mode: bool,
    keep_open: &mut bool,
) {
    let (header_rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), TITLE_BAR_HEIGHT),
        egui::Sense::hover(),
    );
    if !header_rect.is_positive() || !ui.is_rect_visible(header_rect) {
        return;
    }

    let close_x = (header_rect.right() - 28.0).max(header_rect.center().x);
    let close_rect = egui::Rect::from_center_size(
        egui::pos2(close_x, header_rect.center().y),
        egui::vec2(header_rect.width().min(32.0), 28.0),
    );
    if close_button(ui, close_rect) {
        *keep_open = false;
        prepare_dismissal(ui.ctx());
    }

    let title_right = close_rect.left() - 8.0;
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(header_rect.left() + 26.0, header_rect.center().y),
        egui::Vec2::splat(20.0),
    );
    if icon_rect.right() > title_right {
        return;
    }
    let icon_color = if dark_mode {
        [220, 220, 220, 255]
    } else {
        [60, 60, 60, 255]
    };
    if let Some(texture) = icons.get_icon(ui.ctx(), "settings", 40, icon_color) {
        ui.painter().image(
            texture.id(),
            icon_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }

    let title_rect = egui::Rect::from_x_y_ranges(
        icon_rect.right() + 10.0..=title_right,
        header_rect.y_range(),
    );
    if !title_rect.is_positive() {
        return;
    }
    let text_color = theme::text_color(ui.ctx());
    let title_galley = egui::WidgetText::from(
        RichText::new(t!("settings.window_title").to_string())
            .size(15.0)
            .strong()
            .color(text_color),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        title_rect.width(),
        egui::FontId::proportional(15.0),
    );
    let title_pos = egui::pos2(
        title_rect.min.x,
        header_rect.center().y - 0.5 * title_galley.size().y,
    );
    ui.painter_at(title_rect)
        .galley(title_pos, title_galley, text_color);
}

fn close_button(ui: &mut egui::Ui, rect: egui::Rect) -> bool {
    let response = ui.place(rect, |ui: &mut egui::Ui| {
        ui.shrink_clip_rect(rect);
        if !ui.clip_rect().contains(rect.center())
            || !ui.memory(|memory| memory.allows_interaction(ui.layer_id()))
        {
            ui.disable();
        }
        let (rect, response) = Control::Close.allocate(ui, rect.size());
        SettingsIcon::Close.show_button(ui, rect, response, &t!("settings.close"))
    });
    if !response.clicked() {
        return false;
    }
    // File shortcuts check egui's focus before the next frame is drawn.
    response.surrender_focus();
    true
}

#[cfg(test)]
mod tests;
