//! A state shown in place of content: a tinted icon tile beside a title and a
//! one-line explanation (empty lists, work in progress, errors).

use super::style::{ICON_TILE_RADIUS, ICON_TILE_SIZE, ROW_DESCRIPTION_SIZE, ROW_TITLE_SIZE};
use super::{paint_icon, SettingsIcon};
use crate::ui::theme;
use eframe::egui;

const ICON_SIZE: f32 = 20.0;
const GAP: f32 = 12.0;
const MAX_TEXT_WIDTH: f32 = 360.0;

/// The meaning of a status, which picks its icon color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Accent,
    Muted,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusVisual {
    Icon(SettingsIcon),
    /// Work in progress.
    Spinner,
}

/// Paints the status centred horizontally in the available width.
pub fn status_message(
    ui: &mut egui::Ui,
    visual: StatusVisual,
    tone: Tone,
    title: &str,
    body: &str,
) -> egui::Response {
    let colors = theme::settings_colors(ui.ctx());
    let tint = match tone {
        Tone::Accent => colors.accent,
        Tone::Muted => colors.secondary,
        Tone::Success => colors.success,
        Tone::Warning => colors.warning,
        Tone::Error => colors.error,
    };
    let text_width = (ui.available_width() - ICON_TILE_SIZE - GAP).clamp(1.0, MAX_TEXT_WIDTH);
    let title_galley = ui.painter().layout(
        title.to_owned(),
        egui::FontId::proportional(ROW_TITLE_SIZE),
        colors.text,
        text_width,
    );
    let body_galley = ui.painter().layout(
        body.to_owned(),
        egui::FontId::proportional(ROW_DESCRIPTION_SIZE),
        colors.secondary,
        text_width,
    );
    let text_height = title_galley.size().y + 2.0 + body_galley.size().y;
    let content = egui::vec2(
        ICON_TILE_SIZE + GAP + title_galley.size().x.max(body_galley.size().x),
        text_height.max(ICON_TILE_SIZE),
    );
    let (row, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), content.y),
        egui::Sense::hover(),
    );
    if ui.is_rect_visible(row) {
        let left = row.center().x - content.x / 2.0;
        let tile = egui::Rect::from_min_size(
            egui::pos2(left, row.center().y - ICON_TILE_SIZE / 2.0),
            egui::Vec2::splat(ICON_TILE_SIZE),
        );
        ui.painter()
            .rect_filled(tile, ICON_TILE_RADIUS, colors.icon_tile);
        match visual {
            StatusVisual::Icon(icon) => {
                paint_icon(ui.painter(), icon, tile.center(), ICON_SIZE, tint);
            }
            StatusVisual::Spinner => {
                egui::Spinner::new().size(ICON_SIZE).color(tint).paint_at(
                    ui,
                    egui::Rect::from_center_size(tile.center(), egui::Vec2::splat(ICON_SIZE)),
                );
            }
        }
        let text_left = tile.right() + GAP;
        let text_top = row.center().y - text_height / 2.0;
        let body_top = text_top + title_galley.size().y + 2.0;
        ui.painter()
            .galley(egui::pos2(text_left, text_top), title_galley, colors.text);
        ui.painter().galley(
            egui::pos2(text_left, body_top),
            body_galley,
            colors.secondary,
        );
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Label,
            ui.is_enabled(),
            format!("{title}. {body}"),
        )
    });
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_and_body_are_painted_in_the_type_scale() {
        let ctx = crate::ui::components::settings_ui::context_with_icon_font();
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            status_message(
                ui,
                StatusVisual::Icon(SettingsIcon::Search),
                Tone::Muted,
                "Title",
                "Body",
            );
        });
        let sizes: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some((
                    text.galley.job.text.clone(),
                    text.galley.job.sections[0].format.font_id.size,
                )),
                _ => None,
            })
            .collect();
        assert!(sizes.contains(&("Title".to_owned(), ROW_TITLE_SIZE)));
        assert!(sizes.contains(&("Body".to_owned(), ROW_DESCRIPTION_SIZE)));
    }
}
