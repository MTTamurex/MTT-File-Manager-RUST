//! Pack icons painted in place of emoji and text glyphs.

use super::{style_in, textures::named_texture, IconId};
use crate::domain::icon_area::IconArea;
use crate::domain::icon_pack::IconWeight;
use eframe::egui;

const WHITE: [u8; 4] = [255, 255, 255, 255];

/// Small white status symbols need full-weight strokes on the blue disc.
pub(crate) fn paint_badge_glyph(
    painter: &egui::Painter,
    id: IconId,
    center: egui::Pos2,
    radius: f32,
    fallback: &str,
) {
    let ctx = painter.ctx();
    let mut style = style_in(ctx, IconArea::Symbols);
    let size = radius * 1.5;
    if style.is_custom() {
        style.weight = IconWeight::Regular;
        let ppp = ctx.pixels_per_point();
        let px = (size * ppp).round().max(1.0);
        if let Some(texture) = named_texture(ctx, style, id.name(), px as u32, WHITE) {
            let min = (center.to_vec2() * ppp - egui::Vec2::splat(px * 0.5)).round() / ppp;
            let rect = egui::Rect::from_min_size(min.to_pos2(), egui::Vec2::splat(px / ppp));
            let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
            // A second pass reinforces subpixel strokes and translucent duotone paths.
            for _ in 0..2 {
                painter.image(texture.id(), rect, uv, egui::Color32::WHITE);
            }
            return;
        }
    }
    painter.text(
        center,
        egui::Align2::CENTER_CENTER,
        fallback,
        egui::FontId::proportional(size),
        egui::Color32::WHITE,
    );
}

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
