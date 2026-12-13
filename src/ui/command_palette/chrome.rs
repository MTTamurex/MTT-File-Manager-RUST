use super::{keyboard::Keys, layout, selection};
use crate::app::command_palette::catalog::Command;
use crate::ui::{
    components::{
        keycaps::Keycaps,
        settings_ui::{self, SettingsIcon},
    },
    theme::{self, SettingsColors},
};
use eframe::egui;
use rust_i18n::t;

pub(super) fn header(
    ui: &mut egui::Ui,
    bounds: egui::Rect,
    details_hidden: bool,
    keys: &Keys,
) -> Option<egui::Response> {
    let colors = theme::settings_colors(ui.ctx());
    let mut ui = layout::region(
        ui,
        bounds.shrink2(egui::vec2(layout::PADDING, 0.0)),
        "header",
        egui::Layout::right_to_left(egui::Align::Center),
    );
    ui.spacing_mut().item_spacing.x = 8.0;
    Keycaps::new(&ui, ["Esc"], colors.secondary).show(&mut ui, &colors);
    let label = if details_hidden {
        t!("command_palette.show_details")
    } else {
        t!("command_palette.hide_details")
    };
    let toggle =
        settings_ui::icon_toggle_button(&mut ui, SettingsIcon::DualPanel, !details_hidden, &label);
    if toggle.has_focus() && !details_hidden {
        settings_ui::paint_focus_outline(&ui, toggle.rect.shrink(3.0), 3.0);
    }
    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
        let (icon, _) = ui.allocate_exact_size(egui::Vec2::splat(22.0), egui::Sense::hover());
        settings_ui::paint_icon(
            ui.painter(),
            SettingsIcon::Terminal,
            icon.center(),
            20.0,
            colors.accent,
        );
        ui.add(
            egui::Label::new(
                egui::RichText::new(t!("command_palette.title"))
                    .heading()
                    .strong()
                    .color(colors.text),
            )
            .truncate(),
        );
    });
    keys.activates(&toggle).then_some(toggle)
}

pub(super) fn footer(ui: &mut egui::Ui, bounds: egui::Rect, runnable: Option<Command>) -> bool {
    let colors = theme::settings_colors(ui.ctx());
    let mut ui = layout::region(
        ui,
        bounds.shrink2(egui::vec2(layout::PADDING, 0.0)),
        "footer",
        egui::Layout::right_to_left(egui::Align::Center),
    );
    ui.spacing_mut().item_spacing.x = 10.0;
    let action = run_button(&mut ui, &colors, runnable);
    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
        let navigate = t!("search.shortcut_navigate");
        let categories = t!("command_palette.categories_hint");
        let close = t!("search.shortcut_close");
        let font = egui::TextStyle::Body.resolve(ui.style());
        let arrows = Keycaps::new(ui, ["↑", "↓"], colors.secondary);
        let sideways = Keycaps::new(ui, ["←", "→"], colors.secondary);
        let esc = Keycaps::new(ui, ["Esc"], colors.secondary);
        let text_width = |text: &str| {
            ui.painter()
                .layout_no_wrap(text.to_owned(), font.clone(), colors.secondary)
                .size()
                .x
        };
        let show_labels = arrows.size.x
            + sideways.size.x
            + esc.size.x
            + text_width(&navigate)
            + text_width(&categories)
            + text_width(&close)
            + 36.0
            <= ui.available_width();
        ui.spacing_mut().item_spacing.x = 6.0;
        for (caps, label) in [(arrows, navigate), (sideways, categories), (esc, close)] {
            ui.horizontal(|ui| {
                let (rect, response) = ui.allocate_exact_size(caps.size, egui::Sense::hover());
                caps.paint(ui.painter(), rect.min, &colors);
                response.on_hover_text(label.as_ref());
                if show_labels {
                    ui.label(egui::RichText::new(label.as_ref()).color(colors.secondary));
                }
            });
        }
    });
    selection::activated(&action)
}

fn run_button(
    ui: &mut egui::Ui,
    colors: &SettingsColors,
    command: Option<Command>,
) -> egui::Response {
    const PADDING: f32 = 10.0;
    const GAP: f32 = 6.0;
    const ICON_SIZE: f32 = 16.0;
    let label = t!("command_palette.run");
    let font = egui::TextStyle::Button.resolve(ui.style());
    let enabled = command.is_some();
    let color = if enabled {
        theme::accent_text_color(ui.ctx())
    } else {
        colors.secondary
    };
    let name = ui.painter().layout_no_wrap(label.to_string(), font, color);
    let full_width = ICON_SIZE + GAP + name.size().x;
    let compact = full_width + 2.0 * PADDING > ui.available_width() * 0.58;
    let content_width = if compact { ICON_SIZE } else { full_width };
    let width = content_width + 2.0 * PADDING;
    let height = (ICON_SIZE.max(name.size().y) + 10.0).max(30.0);
    let id = ui.make_persistent_id(("run_command", command));
    let (rect, response) = ui
        .add_enabled_ui(enabled, |ui| {
            let (_, rect) = ui.allocate_space(egui::vec2(width, height));
            (rect, ui.interact(rect, id, egui::Sense::click()))
        })
        .inner;
    let mut response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if compact {
        response = response
            .on_hover_text(label.as_ref())
            .on_disabled_hover_text(label.as_ref());
    }
    let fill = if !enabled {
        colors.control
    } else {
        colors.accent
    };
    ui.painter().rect_filled(rect, 6.0, fill);
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.shrink(2.0),
            4.0,
            egui::Stroke::new(1.0, color),
            egui::StrokeKind::Inside,
        );
    }
    let center = rect.center();
    let left = center.x - content_width / 2.0;
    paint_return_arrow(
        ui.painter(),
        egui::pos2(left + ICON_SIZE / 2.0, center.y),
        color,
    );
    if !compact {
        let pos = egui::pos2(left + ICON_SIZE + GAP, center.y - name.size().y / 2.0);
        ui.painter().galley(pos, name, color);
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label.as_ref())
    });
    response
}

fn paint_return_arrow(painter: &egui::Painter, center: egui::Pos2, color: egui::Color32) {
    let tip = center + egui::vec2(-6.0, 2.0);
    let corner = center + egui::vec2(6.0, 2.0);
    let stroke = egui::Stroke::new(1.5, color);
    painter.add(egui::Shape::line(
        vec![corner - egui::vec2(0.0, 7.0), corner, tip],
        stroke,
    ));
    painter.add(egui::Shape::line(
        vec![tip + egui::vec2(3.5, -3.5), tip, tip + egui::vec2(3.5, 3.5)],
        stroke,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::command_palette::description_tests::{raw_input, text_bounds};

    #[test]
    fn run_uses_the_return_symbol_without_a_hover_outline_or_duplicate_label() {
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| {
            style.interaction.tooltip_delay = 0.0;
            style.interaction.show_tooltips_only_when_still = false;
        });
        let render = |events| {
            let mut input = raw_input(egui::vec2(640.0, 240.0));
            input.events = events;
            let mut response = None;
            let output = ctx.run_ui(input, |ui| {
                let colors = theme::settings_colors(ui.ctx());
                response = Some(run_button(ui, &colors, Some(Command::NewTab)));
            });
            (response.unwrap(), output)
        };
        let (button, _) = render(vec![]);
        render(vec![egui::Event::PointerMoved(button.rect.center())]);
        let (hovered, output) = render(vec![]);
        assert!(hovered.hovered());
        assert!(!hovered.has_focus());
        assert!(!output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Rect(rect)
                if hovered.rect.contains_rect(rect.rect) && !rect.stroke.is_empty())
        }));
        let label = t!("command_palette.run");
        let (text, _) = text_bounds(&output, &label).unwrap();
        let arrow_paths = output.shapes.iter().filter(|shape| {
            matches!(&shape.shape, egui::Shape::Path(path) if path.points.iter().all(|point| {
                hovered.rect.contains(*point) && point.x < text.left()
            }))
        });
        assert_eq!(arrow_paths.count(), 2);
        assert!(text_bounds(&output, "Enter").is_none());
        assert_eq!(
            output.shapes.iter().filter(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == label.as_ref())
            }).count(),
            1
        );
    }
}
