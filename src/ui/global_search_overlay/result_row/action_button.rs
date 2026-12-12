use crate::ui::components::settings_ui::{self, SettingsIcon};
use crate::ui::theme;
use eframe::egui;

const ICON_SIZE: f32 = 18.0;

pub(super) fn result_id(row_id: egui::Id, path: &str, is_dir: bool) -> egui::Id {
    // Search updates can replace the item at this row index mid-click.
    row_id.with((path, is_dir))
}

pub(super) fn render(
    ui: &egui::Ui,
    rect: egui::Rect,
    id: egui::Id,
    icon: SettingsIcon,
    label: &str,
    on_selection: bool,
    visible: bool,
) -> bool {
    // egui hit-tests against the previous frame. Keep the click target
    // registered before hover reveals it, but skip hidden buttons in tab order.
    let sense = if visible {
        egui::Sense::click()
    } else {
        egui::Sense::CLICK
    };
    let response = ui.interact(rect, id, sense);
    // The list may scroll between press and release. Check the current
    // clipped rectangle for pointer clicks and keep keyboard activation.
    let clicked = response.clicked()
        && (!response.clicked_by(egui::PointerButton::Primary) || ui.rect_contains_pointer(rect));
    if !visible {
        return clicked;
    }

    let response = response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(label);
    let colors = theme::settings_colors(ui.ctx());
    let active = response.hovered() || response.has_focus();
    if active {
        ui.painter().rect_filled(rect, 5.0, colors.control_hover);
    }
    let color = if active {
        colors.accent
    } else if on_selection {
        theme::selection_text_color(ui.ctx())
    } else {
        colors.secondary
    };
    settings_ui::paint_icon(ui.painter(), icon, rect.center(), ICON_SIZE, color);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_click_targets_action_on_an_unselected_row() {
        assert!(click_action(SettingsIcon::ExternalLink, "file.txt", 0.0));
        assert!(click_action(SettingsIcon::Folder, "file.txt", 0.0));
    }

    #[test]
    fn click_is_cancelled_if_the_row_changes_results() {
        assert!(!click_action(SettingsIcon::ExternalLink, "other.txt", 0.0));
    }

    #[test]
    fn click_is_cancelled_if_the_button_scrolls_away_on_release() {
        assert!(!click_action(SettingsIcon::Folder, "file.txt", 30.0));
    }

    fn click_action(icon: SettingsIcon, release_path: &str, release_scroll: f32) -> bool {
        let ctx = egui::Context::default();
        let mut fonts = egui::FontDefinitions::default();
        fonts.families.insert(
            egui::FontFamily::Name("icons".into()),
            fonts.families[&egui::FontFamily::Proportional].clone(),
        );
        ctx.set_fonts(fonts);

        let row = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(200.0, 30.0));
        let button = egui::Rect::from_min_size(egui::pos2(174.0, 12.0), egui::Vec2::splat(26.0));
        let pos = button.center();
        let frame = |events, path: &str, scroll: f32| {
            let offset = egui::vec2(0.0, -scroll);
            let row = row.translate(offset);
            let button = button.translate(offset);
            let mut clicked = (false, false);
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    let row_response =
                        ui.interact(row, ui.id().with("row"), egui::Sense::click_and_drag());
                    let action_clicked = render(
                        ui,
                        button,
                        result_id(row_response.id, path, false).with("action"),
                        icon,
                        "Open",
                        false,
                        row_response.hovered() || ui.rect_contains_pointer(button),
                    );
                    clicked = (row_response.clicked(), action_clicked);
                },
            );
            clicked
        };
        let press = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };

        assert_eq!(frame(vec![], "file.txt", 0.0), (false, false));
        assert_eq!(
            frame(
                vec![egui::Event::PointerMoved(pos), press(true)],
                "file.txt",
                0.0,
            ),
            (false, false)
        );
        let (row_clicked, action_clicked) = frame(vec![press(false)], release_path, release_scroll);
        assert!(!row_clicked);
        action_clicked
    }
}
