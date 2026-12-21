use eframe::egui;

/// Combo box button for selectors that manage their own popup layout.
pub(crate) fn combo_button(
    ui: &mut egui::Ui,
    id: egui::Id,
    label: &str,
    open: bool,
    min_width: f32,
) -> egui::Response {
    let padding = ui.spacing().button_padding;
    let icon_size = ui.spacing().icon_width;
    let wrap_mode = ui.wrap_mode();
    let wrap_width = if wrap_mode == egui::TextWrapMode::Extend {
        f32::INFINITY
    } else {
        (ui.available_width() - 2.0 * padding.x - ui.spacing().icon_spacing - icon_size).max(0.0)
    };
    let galley = egui::WidgetText::from(label).into_galley(
        ui,
        Some(wrap_mode),
        wrap_width,
        egui::TextStyle::Button,
    );
    let size = egui::vec2(
        (galley.size().x + ui.spacing().icon_spacing + icon_size + 2.0 * padding.x).max(min_width),
        (galley.size().y.max(icon_size) + 2.0 * padding.y).max(ui.spacing().interact_size.y),
    );
    let (_, rect) = ui.allocate_space(size);
    let response = ui.interact(rect, id, egui::Sense::click());
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::new(egui::WidgetType::ComboBox);
        info.enabled = ui.is_enabled();
        info.current_text_value = Some(label.to_owned());
        info
    });
    if ui.is_rect_visible(rect) {
        let visuals = if open {
            &ui.visuals().widgets.open
        } else {
            ui.style().interact(&response)
        };
        ui.painter().rect(
            rect.expand(visuals.expansion),
            visuals.corner_radius,
            visuals.weak_bg_fill,
            visuals.bg_stroke,
            egui::StrokeKind::Inside,
        );
        let text_pos = egui::pos2(
            rect.left() + padding.x,
            rect.center().y - galley.size().y / 2.0,
        );
        ui.painter().galley(text_pos, galley, visuals.text_color());
        let icon = egui::Rect::from_center_size(
            egui::pos2(rect.right() - padding.x - icon_size / 2.0, rect.center().y),
            egui::vec2(icon_size * 0.7, icon_size * 0.45),
        );
        ui.painter().add(egui::Shape::convex_polygon(
            vec![icon.left_top(), icon.right_top(), icon.center_bottom()],
            visuals.fg_stroke.color,
            egui::Stroke::NONE,
        ));
    }
    response
}
