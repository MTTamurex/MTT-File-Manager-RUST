//! Card header: item icon on a tile, wrapped name, then "type · size".

use super::HoverCard;
use crate::ui::components::settings_ui::paint_icon;
use crate::ui::theme;
use eframe::egui::{self, RichText};

const TILE_SIZE: f32 = 34.0;
const TILE_RADIUS: f32 = 8.0;
const ICON_SIZE: f32 = 24.0;
const GLYPH_SIZE: f32 = 20.0;
const NAME_SIZE: f32 = 13.5;
const SUBTITLE_SIZE: f32 = 12.0;
/// Names longer than this many characters are shortened in the middle so
/// the extension stays visible.
const MAX_NAME_CHARS: usize = 120;

pub(super) fn render(ui: &mut egui::Ui, card: &HoverCard) {
    let colors = theme::settings_colors(ui.ctx());
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        icon_tile(ui, card);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let name = shorten_middle(&card.name, MAX_NAME_CHARS);
            ui.add(
                egui::Label::new(
                    RichText::new(name.as_ref())
                        .size(NAME_SIZE)
                        .strong()
                        .color(colors.text),
                )
                .wrap(),
            );
            ui.add(
                egui::Label::new(
                    RichText::new(subtitle(&card.kind, card.size.as_deref()))
                        .size(SUBTITLE_SIZE)
                        .color(colors.secondary),
                )
                .wrap(),
            );
        });
    });
}

fn icon_tile(ui: &mut egui::Ui, card: &HoverCard) {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(TILE_SIZE), egui::Sense::hover());
    let colors = theme::settings_colors(ui.ctx());
    ui.painter()
        .rect_filled(rect, TILE_RADIUS, colors.icon_tile);
    match card.icon {
        Some(texture) => {
            let size = texture.size_vec2();
            let scale = ICON_SIZE / size.x.max(size.y).max(1.0);
            let icon_rect = crate::ui::views::common::snap_rect_to_physical_pixels(
                ui.ctx(),
                egui::Rect::from_center_size(rect.center(), size * scale),
            );
            ui.painter().image(
                texture.id(),
                icon_rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }
        None => paint_icon(
            ui.painter(),
            card.fallback_icon,
            rect.center(),
            GLYPH_SIZE,
            colors.icon,
        ),
    }
}

/// "type · size", or whichever of the two is known.
fn subtitle(kind: &str, size: Option<&str>) -> String {
    match (kind.is_empty(), size) {
        (false, Some(size)) => format!("{kind} · {size}"),
        (true, Some(size)) => size.to_string(),
        (_, None) => kind.to_string(),
    }
}

/// Keeps the start and the end (with the extension) of over-long text.
pub(super) fn shorten_middle(text: &str, max_chars: usize) -> std::borrow::Cow<'_, str> {
    let count = text.chars().count();
    if count <= max_chars || max_chars < 3 {
        return std::borrow::Cow::Borrowed(text);
    }
    let tail = max_chars / 3;
    let head = max_chars - tail - 1;
    let start: String = text.chars().take(head).collect();
    let end: String = text.chars().skip(count - tail).collect();
    std::borrow::Cow::Owned(format!("{start}…{end}"))
}

#[cfg(test)]
mod tests {
    use super::{shorten_middle, subtitle};

    #[test]
    fn subtitle_skips_missing_parts_without_stray_separators() {
        assert_eq!(subtitle("PDF File", Some("2.48 MB")), "PDF File · 2.48 MB");
        assert_eq!(subtitle("File folder", None), "File folder");
        assert_eq!(subtitle("", Some("1 KB")), "1 KB");
    }

    #[test]
    fn long_names_keep_their_extension() {
        let name = format!("{}.mkv", "a".repeat(200));
        let short = shorten_middle(&name, 120);
        assert_eq!(short.chars().count(), 120);
        assert!(short.ends_with(".mkv"));
        assert!(short.contains('…'));
        assert_eq!(shorten_middle("file.txt", 120), "file.txt");
    }
}
