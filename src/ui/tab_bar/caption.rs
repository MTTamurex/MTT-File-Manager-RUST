//! The navigation row owns the caption while the main tabs are docked.
use super::{new_tab_area, strip::WINDOW_BUTTON_WIDTH, window_controls, TabBarAction};
use eframe::egui::{self, Rect};

struct Caption {
    navigation: Rect,
    drag: Rect,
    controls: Rect,
}

impl Caption {
    fn new(row: Rect) -> Self {
        let button = (row.width() * 0.075).clamp(30.0, WINDOW_BUTTON_WIDTH);
        let drag_width = (row.width() * 0.065).clamp(24.0, 84.0);
        let (left, controls) = row.split_left_right_at_x(row.right() - button * 3.0);
        let (navigation, drag) = left.split_left_right_at_x(left.right() - drag_width);
        Self {
            navigation,
            drag,
            controls,
        }
    }
}

pub(crate) fn navigation_caption(
    ui: &mut egui::Ui,
    drag_blocked: bool,
) -> (TabBarAction, egui::Ui) {
    let row = ui.max_rect().expand2(egui::vec2(8.0, 7.0));
    let caption = Caption::new(row);
    let mut action = TabBarAction::None;
    let mut controls = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("caption_controls")
            .max_rect(caption.controls)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    controls.shrink_clip_rect(caption.controls);
    window_controls::render_window_controls(
        &mut controls,
        caption.controls.width() / 3.0,
        row.height(),
        egui::Color32::TRANSPARENT,
        &mut action,
    );
    new_tab_area::caption_drag(ui, ui.ctx(), caption.drag, drag_blocked);
    let mut navigation = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("navigation_fields")
            .max_rect(caption.navigation.intersect(ui.max_rect())),
    );
    navigation.shrink_clip_rect(caption.navigation);
    // Keep the text fields centred on the caption even when the navigation
    // buttons have collapsed to a smaller overflow menu.
    navigation.spacing_mut().interact_size.y = navigation.max_rect().height();
    (action, navigation)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_and_window_buttons_never_intersect_the_drag_strip() {
        for width in [400.0, 640.0, 800.0, 1440.0, 3840.0] {
            let row = Rect::from_min_size(egui::pos2(8.0, 0.0), egui::vec2(width, 46.0));
            let c = Caption::new(row);
            assert_eq!(c.controls.right(), row.right());
            assert_eq!(c.navigation.right(), c.drag.left());
            assert_eq!(c.drag.right(), c.controls.left());
            assert!(c.drag.width() >= 24.0 && c.navigation.width() >= 240.0);
            assert!(c.navigation.width() > c.controls.width());
        }
    }
}
