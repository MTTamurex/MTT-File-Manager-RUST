//! Tag area of the card: one chip per tag, wrapping onto further lines.

use crate::domain::file_tag::FileTag;
use crate::ui::theme;
use eframe::egui::{self, RichText};
use rustc_hash::FxHashMap;

const CHIP_HEIGHT: f32 = 22.0;
const CHIP_RADIUS: u8 = 6;
const CHIP_PADDING_X: i8 = 7;
const TAG_ICON_SIZE: f32 = 11.0;
const TEXT_SIZE: f32 = 12.0;
const CHIP_SPACING: f32 = 6.0;
/// Space between the tag icon and the tag name.
const ICON_GAP: f32 = 5.0;

/// Known tags among `tag_ids`, in assignment order.
pub(crate) fn resolve<'a>(
    tag_ids: &[i64],
    tag_definitions: &'a FxHashMap<i64, FileTag>,
) -> Vec<&'a FileTag> {
    tag_ids
        .iter()
        .filter_map(|id| tag_definitions.get(id))
        .collect()
}

pub(super) fn render(ui: &mut egui::Ui, tags: &[&FileTag]) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(CHIP_SPACING, CHIP_SPACING);
        for tag in tags {
            chip(ui, tag);
        }
    });
}

/// Informational chip: tag icon in the tag's colour on a faint tint of it.
///
/// The chip is measured before it is placed, so the wrapping row can move it
/// to the next line; a name wider than the whole row is cut with "…".
fn chip(ui: &mut egui::Ui, tag: &FileTag) {
    let color = tag.color.to_color32();
    let text_color = theme::settings_colors(ui.ctx()).text;
    let padding = f32::from(CHIP_PADDING_X);
    // In a wrapping layout this is the full row width, not what is left of it.
    let max_text_width =
        (ui.available_size().x - padding * 2.0 - TAG_ICON_SIZE - ICON_GAP).max(0.0);
    let galley = egui::WidgetText::from(RichText::new(tag.name.as_str()).size(TEXT_SIZE))
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            max_text_width,
            egui::TextStyle::Body,
        );
    let size = egui::vec2(
        padding * 2.0 + TAG_ICON_SIZE + ICON_GAP + galley.size().x,
        CHIP_HEIGHT,
    );
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, tag.name.as_str())
    });
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    painter.rect(
        rect,
        CHIP_RADIUS,
        color.gamma_multiply(0.18),
        egui::Stroke::new(1.0, color.gamma_multiply(0.35)),
        egui::StrokeKind::Inside,
    );
    let icon_center = egui::pos2(rect.left() + padding + TAG_ICON_SIZE / 2.0, rect.center().y);
    crate::ui::tag_icon::paint_filled(painter, icon_center, TAG_ICON_SIZE, color);
    let text_pos = egui::pos2(
        rect.left() + padding + TAG_ICON_SIZE + ICON_GAP,
        rect.center().y - galley.size().y / 2.0,
    );
    painter.galley(text_pos, galley, text_color);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::file_tag::TagColor;

    fn tag(name: &str) -> FileTag {
        FileTag {
            id: 1,
            name: name.into(),
            color: TagColor::Green,
            position: 0,
            parent_id: None,
        }
    }

    /// Size of the tag area drawn in a `width`-wide card column.
    fn measure(tags: &[&FileTag], width: f32) -> egui::Vec2 {
        let ctx = crate::ui::components::settings_ui::context_with_icon_font();
        let mut size = egui::Vec2::ZERO;
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            size = ui
                .scope(|ui| {
                    ui.set_width(width);
                    render(ui, tags);
                })
                .response
                .rect
                .size();
        });
        size
    }

    #[test]
    fn many_chips_wrap_inside_the_card() {
        let one = tag("Music Videos");
        let single = measure(&[&one], 276.0);
        let many = measure(&[&one, &one, &one, &one, &one], 276.0);
        assert!(many.x <= 276.0 + 0.5, "{many:?}");
        assert!(many.y > single.y + CHIP_HEIGHT, "{many:?} vs {single:?}");
    }

    #[test]
    fn a_name_wider_than_the_card_stays_inside_it() {
        let long = tag(&"Very long tag name ".repeat(10));
        let size = measure(&[&long], 276.0);
        assert!(size.x <= 276.0 + 0.5, "{size:?}");
        assert!(size.y <= CHIP_HEIGHT + 0.5, "{size:?}");
    }
}
