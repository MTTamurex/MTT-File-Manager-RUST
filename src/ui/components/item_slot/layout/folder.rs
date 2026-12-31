use super::{aspect_fit_rect, GridLayout};
use crate::domain::folder_appearance::FolderPreviewStyle;
use eframe::egui::{self, emath::GuiRounding, Rect, Vec2};

impl GridLayout {
    pub fn folder(self, rect: Rect, special: bool) -> (Rect, Rect) {
        if self.is_gallery() {
            return self.gallery_rects(rect);
        }
        let width = self
            .options
            .layout
            .folder_width(self.thumbnail_size)
            .min(rect.width());
        if special {
            // Native shell icons are square, unlike composed covers.
            let side = width.min(self.file_preview_size.y);
            self.position(rect, Vec2::splat(side), 4.0)
        } else {
            let height = (width * 0.85).min(self.file_preview_size.y);
            self.position(rect, egui::vec2(width, height), 6.0)
        }
    }

    /// Shared by the painter and drag hit testing. Rounding the two edges
    /// separately can make neighbouring folders differ by one pixel.
    pub(crate) fn folder_artwork_rect(
        self,
        [w, h]: [usize; 2],
        slot: Rect,
        ppp: f32,
        has_media: bool,
    ) -> Rect {
        let fitted = aspect_fit_rect(egui::vec2(w as f32, h as f32), slot);
        let size = fitted.size().round_ui().round_to_pixels(ppp);
        let mut origin = (slot.center() - size * 0.5).round_to_pixels(ppp);
        if has_media && self.options.folder_style == FolderPreviewStyle::Open {
            // Lower the entire open folder by two physical pixels at any DPI.
            origin.y += 2.0 / ppp;
        }
        Rect::from_min_size(origin, size)
    }
}
