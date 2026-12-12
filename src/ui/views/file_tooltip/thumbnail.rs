//! Thumbnail area of the card and the rule that decides whether it appears.

use eframe::egui;

/// Tallest thumbnail the card shows, in points.
const MAX_HEIGHT: f32 = 220.0;
const CORNER_RADIUS: u8 = 6;

/// Thumbnail for the card: none when the hovered item already draws its
/// thumbnail, otherwise whatever `lookup` finds among the thumbnails that are
/// already available.
///
/// `lookup` only runs when the thumbnail could be shown, so a redundant one is
/// never fetched, cloned or laid out for the card.
pub(crate) fn tooltip_thumbnail<T>(
    item_shows_thumbnail: bool,
    lookup: impl FnOnce() -> Option<T>,
) -> Option<T> {
    if item_shows_thumbnail {
        None
    } else {
        lookup()
    }
}

/// Draws `texture` centred, fitted inside the card width and [`MAX_HEIGHT`]
/// with its aspect ratio kept and never enlarged.
pub(super) fn render(ui: &mut egui::Ui, texture: &egui::TextureHandle) {
    let size = texture.size_vec2();
    if size.x <= 0.0 || size.y <= 0.0 {
        return;
    }
    let display = fit_size(size, egui::vec2(ui.available_width(), MAX_HEIGHT));
    ui.vertical_centered(|ui| {
        ui.add(
            egui::Image::new(texture)
                .fit_to_exact_size(display)
                .corner_radius(CORNER_RADIUS),
        );
    });
}

/// `size` scaled down (never up) to fit `bounds`, aspect ratio kept.
fn fit_size(size: egui::Vec2, bounds: egui::Vec2) -> egui::Vec2 {
    let scale = (bounds.x / size.x).min(bounds.y / size.y).min(1.0);
    size * scale
}

#[cfg(test)]
mod tests {
    use super::{fit_size, tooltip_thumbnail};
    use eframe::egui::vec2;

    #[test]
    fn thumbnail_shows_only_when_available_and_not_already_drawn() {
        assert_eq!(tooltip_thumbnail(false, || Some(1)), Some(1));
        assert_eq!(tooltip_thumbnail(true, || Some(1)), None);
        assert_eq!(tooltip_thumbnail(false, || None::<i32>), None);
    }

    #[test]
    fn drawn_thumbnail_is_never_looked_up() {
        let mut looked_up = false;
        let _ = tooltip_thumbnail(true, || {
            looked_up = true;
            Some(1)
        });
        assert!(!looked_up);
    }

    #[test]
    fn fit_keeps_aspect_ratio_and_never_enlarges() {
        assert_eq!(
            fit_size(vec2(512.0, 288.0), vec2(336.0, 220.0)),
            vec2(336.0, 189.0)
        );
        assert_eq!(
            fit_size(vec2(384.0, 512.0), vec2(336.0, 220.0)),
            vec2(165.0, 220.0)
        );
        assert_eq!(
            fit_size(vec2(64.0, 64.0), vec2(336.0, 220.0)),
            vec2(64.0, 64.0)
        );
    }
}
