use betteroffice_xlsx::{MAX_COLS, MAX_ROWS};
use eframe::egui::{self, pos2, vec2, Rect};
use xlsx_model::addr::col_to_letters;

use super::RenderedTexture;

#[cfg(test)]
mod tests;

pub(super) fn sheet_body(ui: &mut egui::Ui) -> egui::Ui {
    let mut rect = ui.available_rect_before_wrap();
    rect.min = (rect.min + vec2(56.0, 23.0)).min(rect.max);
    let mut body = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    body.shrink_clip_rect(rect);
    body
}

pub(super) fn paint(
    ui: &egui::Ui,
    origin: egui::Pos2,
    texture: &RenderedTexture,
    view: betteroffice_xlsx::Viewport,
) {
    let Some(tile) = texture.tiles.first() else {
        return;
    };
    let grid = &texture.geometry;
    let scale = texture.key.zoom / ui.ctx().pixels_per_point();
    let outer = ui.available_rect_before_wrap();
    let fill = ui.visuals().widgets.inactive.weak_bg_fill;
    ui.painter()
        .rect_filled(Rect::from_min_max(outer.min, origin), 0.0, fill);

    for columns in [true, false] {
        let (extent, frozen, scroll, limit) = if columns {
            (view.width, tile.frozen_width, view.x, MAX_COLS)
        } else {
            (view.height, tile.frozen_height, view.y, MAX_ROWS)
        };
        let strip = |a: f32, b: f32| {
            if columns {
                Rect::from_min_max(
                    pos2(origin.x + a, outer.top()),
                    pos2(origin.x + b, origin.y),
                )
            } else {
                Rect::from_min_max(
                    pos2(outer.left(), origin.y + a),
                    pos2(origin.x, origin.y + b),
                )
            }
        };
        let edge = |i| {
            if columns {
                grid.col_x(i)
            } else {
                grid.row_y(i)
            }
        };
        let index = |p| {
            if columns {
                grid.col_at_x(p)
            } else {
                grid.row_at_y(p)
            }
        };
        for (start, end, offset) in [(0.0, frozen, 0.0), (frozen, extent, scroll)] {
            if end <= start {
                continue;
            }
            let pane = strip(start * scale, end * scale).intersect(outer);
            let painter = ui.painter().with_clip_rect(pane);
            painter.rect_filled(pane, 0.0, fill);
            let last = index(end + offset).min(limit - 1);
            for i in index(start + offset)..=last {
                let a = (edge(i) - offset) * scale;
                let b = (edge(i + 1) - offset) * scale;
                if b <= a {
                    continue;
                }
                let cell = strip(a, b);
                painter.rect_stroke(
                    cell,
                    0.0,
                    ui.visuals().widgets.noninteractive.bg_stroke,
                    egui::StrokeKind::Inside,
                );
                let label = if columns {
                    col_to_letters(i)
                } else {
                    (i + 1).to_string()
                };
                let font = egui::FontId::proportional(12.0_f32.min(cell.height()));
                painter.with_clip_rect(cell).text(
                    cell.center(),
                    egui::Align2::CENTER_CENTER,
                    label,
                    font,
                    ui.visuals().text_color(),
                );
            }
        }
    }
}
