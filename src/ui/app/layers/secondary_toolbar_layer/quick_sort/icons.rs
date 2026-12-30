//! Compact command-bar symbols for the four built-in file criteria.
use crate::domain::{file_entry::SortMode, icon_area::IconArea, icon_pack::IconWeight};
use crate::ui::{
    components::settings_ui::{self, SettingsIcon},
    icon_pack, theme,
};
use eframe::egui::{self, vec2, Painter, Pos2, Rect, Stroke};
use rust_i18n::t;
use std::borrow::Cow;

// The same hit target accommodates the symbol and the active direction arrow.
pub(super) const WIDTH: f32 = 36.0;

pub(super) struct Icon {
    action: Cow<'static, str>,
    paint: fn(&Painter, Pos2, Stroke),
}

impl Icon {
    pub(super) fn for_mode(mode: SortMode) -> Option<Self> {
        Some(match mode {
            SortMode::Name => Self {
                action: t!("command_palette.sort_name"),
                paint: alphabet,
            },
            SortMode::Date => Self {
                action: t!("command_palette.sort_date"),
                paint: calendar,
            },
            SortMode::Size => Self {
                action: t!("command_palette.sort_size"),
                paint: bars,
            },
            SortMode::Type => Self {
                action: t!("command_palette.sort_type"),
                paint: shapes,
            },
            _ => return None,
        })
    }

    pub(super) fn show(self, ui: &mut egui::Ui, descending: Option<bool>) -> egui::Response {
        let selected = descending.is_some();
        let (rect, response) =
            ui.allocate_exact_size(vec2(WIDTH, super::HEIGHT), egui::Sense::click());
        if ui.is_rect_visible(rect) {
            let visuals = ui.style().interact_selectable(&response, selected);
            if selected || response.hovered() || response.has_focus() {
                ui.painter().rect_filled(rect, 4.0, visuals.bg_fill);
            }
            if response.has_focus() {
                settings_ui::paint_focus_outline(ui, rect, 4.0);
            }
            let color = if selected {
                ui.visuals().selection.stroke.color
            } else {
                theme::text_color(ui.ctx())
            };
            let weight = match icon_pack::style_in(ui.ctx(), IconArea::Buttons).weight {
                IconWeight::Thin => 1.0,
                IconWeight::Medium => 1.35,
                IconWeight::Regular => 1.6,
            };
            let stroke = Stroke::new(weight, color);
            let mut center = rect.center();
            if let Some(down) = descending {
                center.x -= 5.0;
                let mid = rect.center() + vec2(9.0, 0.0);
                let dy = if down { 1.0 } else { -1.0 };
                let tip = mid + vec2(0.0, dy * 5.0);
                ui.painter()
                    .line_segment([mid - vec2(0.0, dy * 5.0), tip], stroke);
                for dx in [-3.0, 3.0] {
                    ui.painter()
                        .line_segment([tip, tip + vec2(dx, -dy * 3.0)], stroke);
                }
            }
            (self.paint)(ui.painter(), center, stroke);
        }
        let mut label = self.action;
        if let Some(down) = descending {
            let direction = if down {
                t!("grouping.descending")
            } else {
                t!("grouping.ascending")
            };
            label = format!("{label} ({direction})").into();
        }
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::Button,
                ui.is_enabled(),
                selected,
                label.as_ref(),
            )
        });
        if !ui.is_enabled() {
            return response.on_disabled_hover_text(format!(
                "{label} {}",
                t!("secondary_toolbar.disabled_suffix")
            ));
        }
        if selected {
            label = format!("{label}\n{}", t!("secondary_toolbar.reverse_order")).into();
        }
        response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(label)
    }
}

fn alphabet(painter: &Painter, center: Pos2, stroke: Stroke) {
    let p = |x, y| center + vec2(x, y);
    painter.add(egui::Shape::line(
        vec![p(-8.0, 1.0), p(-4.5, -7.5), p(-1.0, 1.0)],
        stroke,
    ));
    painter.line_segment([p(-7.0, -1.5), p(-2.0, -1.5)], stroke);
    painter.add(egui::Shape::line(
        vec![p(1.0, -1.0), p(7.5, -1.0), p(1.0, 7.5), p(7.5, 7.5)],
        stroke,
    ));
}

fn calendar(painter: &Painter, center: Pos2, stroke: Stroke) {
    settings_ui::paint_icon(painter, SettingsIcon::Calendar, center, 18.0, stroke.color);
}

fn bars(painter: &Painter, center: Pos2, stroke: Stroke) {
    for (x, height) in [(-6.0, 5.0), (0.0, 10.0), (6.0, 15.0)] {
        let rect = Rect::from_center_size(
            center + vec2(x, 7.5 - height * 0.5),
            vec2(stroke.width + 2.0, height),
        );
        painter.rect_filled(rect, 1.0, stroke.color);
    }
}

fn shapes(painter: &Painter, center: Pos2, stroke: Stroke) {
    let p = |x, y| center + vec2(x, y);
    painter.add(egui::Shape::closed_line(
        vec![p(0.0, -8.0), p(3.5, -2.0), p(-3.5, -2.0)],
        stroke,
    ));
    painter.circle_stroke(p(4.5, 4.0), 3.2, stroke);
    painter.rect_stroke(
        Rect::from_center_size(p(-4.5, 4.0), vec2(6.0, 6.0)),
        1.0,
        stroke,
        egui::StrokeKind::Middle,
    );
}
