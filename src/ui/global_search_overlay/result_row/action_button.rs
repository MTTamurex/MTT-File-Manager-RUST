use crate::ui::components::settings_ui::{self, SettingsIcon};
use crate::ui::theme;
use eframe::egui;

const ICON_SIZE: f32 = 18.0;

pub(super) fn render(
    ui: &egui::Ui,
    rect: egui::Rect,
    id: egui::Id,
    icon: SettingsIcon,
    label: &str,
    on_selection: bool,
    visible: bool,
) -> egui::Response {
    // egui hit-tests against the previous frame. Keep the click target
    // registered before hover reveals it, but skip hidden buttons in tab order.
    let sense = if visible {
        egui::Sense::click()
    } else {
        egui::Sense::CLICK
    };
    let response = ui.interact(rect, id, sense);
    if !visible {
        return response;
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
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_click_targets_action_on_an_unselected_row() {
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
        let frame = |events| {
            let mut clicked = (false, false);
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    let row_response =
                        ui.interact(row, ui.id().with("row"), egui::Sense::click_and_drag());
                    let button_response = render(
                        ui,
                        button,
                        ui.id().with("open"),
                        SettingsIcon::ExternalLink,
                        "Open",
                        false,
                        row_response.hovered() || ui.rect_contains_pointer(button),
                    );
                    clicked = (row_response.clicked(), button_response.clicked());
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

        assert_eq!(frame(vec![]), (false, false));
        assert_eq!(
            frame(vec![egui::Event::PointerMoved(pos), press(true)]),
            (false, false)
        );
        assert_eq!(frame(vec![press(false)]), (false, true));
    }
}
