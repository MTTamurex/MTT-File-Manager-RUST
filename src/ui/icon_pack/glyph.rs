//! Pack icons painted in place of emoji and text glyphs.

use super::{style_in, textures::named_texture, IconId};
use crate::domain::icon_area::IconArea;
use eframe::egui;

const WHITE: [u8; 4] = [255, 255, 255, 255];

/// Paints `id` centred at `center`, `size` points wide, tinted with `tint`.
/// Returns false with the Windows pack or symbols switched off, so the caller
/// keeps its glyph.
pub(crate) fn paint_glyph(
    painter: &egui::Painter,
    id: IconId,
    center: egui::Pos2,
    size: f32,
    tint: egui::Color32,
) -> bool {
    paint_named(painter, IconArea::Symbols, id.name(), center, size, tint)
}

/// Paints the pack icon `name` as `area` draws it, like [`paint_glyph`].
pub(crate) fn paint_named(
    painter: &egui::Painter,
    area: IconArea,
    name: &str,
    center: egui::Pos2,
    size: f32,
    tint: egui::Color32,
) -> bool {
    let ctx = painter.ctx();
    let style = style_in(ctx, area);
    if !style.is_custom() {
        return false;
    }
    let px = (size * ctx.pixels_per_point()).round().max(1.0) as u32;
    let Some(texture) = named_texture(ctx, style, name, px, WHITE) else {
        return false;
    };
    painter.image(
        texture.id(),
        egui::Rect::from_center_size(center, egui::vec2(size, size)),
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        tint,
    );
    true
}
