use crate::domain::grid_preferences::{GridPreferences, ThumbnailLayout};
use eframe::egui::{self, emath::GuiRounding, Rect, Vec2};

pub(crate) const NAME_FONT: f32 = 11.0;

/// One set of dimensions for keyboard navigation, virtualization, painting and dragging.
#[derive(Clone, Copy)]
pub(crate) struct GridLayout {
    pub options: GridPreferences,
    pub thumbnail_size: f32,
    pub item_size: Vec2,
    pub padding: f32,
    pub size_font: f32,
    file_preview_size: Vec2,
    name_height: f32,
    size_height: f32,
}

impl GridLayout {
    pub fn new(ui: &egui::Ui, zoom: f32, options: GridPreferences, computer: bool) -> Self {
        let zoom = zoom.max(crate::ui::theme::THUMBNAIL_MIN);
        let options = if computer {
            GridPreferences::default()
        } else {
            options
        };
        let name_height = crate::ui::fonts::layout::row_height(ui, 20.0, NAME_FONT, 4.0);
        let size_font = if ui.visuals().dark_mode {
            10.0
        } else {
            NAME_FONT
        };
        // Reserve the same space for every item, including while a size is pending.
        let size_height = if options.has_size_row() {
            crate::ui::fonts::layout::row_height(ui, 16.0, size_font, 3.0)
        } else {
            0.0
        };
        let preview = egui::vec2(zoom, options.layout.preview_area_height(zoom));
        let item_size = if computer {
            super::drive_card_size(ui, zoom)
        } else {
            egui::vec2(zoom, preview.y + name_height + size_height)
        };
        Self {
            options,
            thumbnail_size: zoom,
            item_size,
            padding: options.layout.spacing(),
            size_font,
            file_preview_size: preview - Vec2::splat(options.layout.file_margin()),
            name_height,
            size_height,
        }
    }

    pub fn columns(self, available: f32) -> usize {
        ((available - self.padding) / (self.item_size.x + self.padding))
            .floor()
            .max(1.0) as usize
    }

    pub fn is_gallery(self) -> bool {
        self.options.layout == ThumbnailLayout::Gallery
    }

    fn inset(self) -> f32 {
        match self.options.layout {
            ThumbnailLayout::Normal | ThumbnailLayout::Gallery | ThumbnailLayout::Square => 3.0,
            ThumbnailLayout::Compact => 2.0,
        }
    }

    pub fn content_rect(self, card: Rect) -> Rect {
        if self.is_gallery() {
            card
        } else {
            card.shrink(self.inset())
        }
    }

    pub fn size_rect(self, name: Rect) -> Rect {
        Rect::from_min_size(
            name.left_bottom(),
            egui::vec2(name.width(), self.size_height),
        )
    }

    /// Keep the original zoom reference independent of the gap between images.
    pub fn gallery_target_height(self) -> f32 {
        self.thumbnail_size - 2.0 * self.inset()
    }

    /// Gallery images fill the card width. Only the captions need extra space.
    pub fn gallery_trim(self) -> Vec2 {
        egui::vec2(0.0, self.padding + self.name_height + self.size_height)
    }

    fn gallery_rects(self, rect: Rect) -> (Rect, Rect) {
        let mut image = rect;
        image.max.y -= self.gallery_trim().y;
        let inset = self.inset().min(rect.width() * 0.5);
        let mut name = rect.shrink2(egui::vec2(inset, 0.0));
        name.min.y = image.bottom() + self.padding;
        name.max.y -= self.size_height;
        (image, name)
    }

    pub fn file(self, rect: Rect) -> (Rect, Rect) {
        if self.is_gallery() {
            return self.gallery_rects(rect);
        }
        let width = self.file_preview_size.x.min(rect.width()).max(1.0);
        let height = self.file_preview_size.y.min(width);
        self.position(rect, egui::vec2(width, height), 4.0)
    }

    /// Visible bounds for painting and dragging, and normalized texture coordinates.
    pub fn file_thumbnail(self, texture: Vec2, slot: Rect) -> (Rect, Rect) {
        let uv = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
        if self.options.layout == ThumbnailLayout::Square && texture.min_elem() > 0.0 {
            // Sample the central square of the cached texture at draw time.
            let visible = Vec2::splat(texture.min_elem()) / texture;
            (slot, Rect::from_center_size(uv.center(), visible))
        } else {
            (aspect_fit_rect(texture, slot), uv)
        }
    }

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

    fn position(self, rect: Rect, visual: Vec2, gap: f32) -> (Rect, Rect) {
        // The original grid centers the preview with an 18pt caption and draws
        // the name in a 20pt row. Keep the same baseline at normal density.
        let free = rect.height() - self.size_height - (self.name_height - 2.0) - visual.y;
        let top = rect.top()
            + (free * 0.5).max(if self.options.layout == ThumbnailLayout::Normal {
                2.0
            } else {
                0.0
            });
        let thumb = Rect::from_min_size(egui::pos2(rect.center().x - visual.x * 0.5, top), visual);
        let last_name_y = rect.bottom() + self.inset() - self.size_height - self.name_height;
        let name = Rect::from_min_size(
            egui::pos2(rect.left(), (thumb.bottom() + gap).min(last_name_y)),
            egui::vec2(rect.width(), self.name_height),
        );
        (thumb, name)
    }

    pub fn hover_scale(self, progress: f32, selected: bool, card: Rect) -> f32 {
        if self.is_gallery() {
            // Neighbouring hover animations can overlap in time. Each gets half the gap.
            let side = (card.size() - self.gallery_trim()).max_elem().max(1.0);
            return 1.0 + progress * (self.padding / side).min(0.04);
        }
        // Denser cells leave less space between the image and the selection stroke.
        let zoom = egui::lerp(1.0..=1.04, progress);
        let available = self.thumbnail_size - if selected { 4.0 } else { 2.0 };
        zoom.min(available / self.file_preview_size.x)
    }
}

pub(crate) fn aspect_fit_rect(texture: Vec2, container: Rect) -> Rect {
    if texture.x <= 0.0 || texture.y <= 0.0 || !container.is_positive() {
        return container;
    }
    let scale = (container.width() / texture.x).min(container.height() / texture.y);
    Rect::from_center_size(container.center(), texture * scale)
}

/// Round the size independently of the column's pixel offset. Rounding the
/// two edges separately can make neighbouring folders differ by one pixel.
pub(crate) fn folder_artwork_rect([w, h]: [usize; 2], slot: Rect, ppp: f32) -> Rect {
    let fitted = aspect_fit_rect(egui::vec2(w as f32, h as f32), slot);
    // Remove coordinate subtraction noise before rounding half-pixel ties.
    let size = fitted.size().round_ui().round_to_pixels(ppp);
    let origin = (slot.center() - size * 0.5).round_to_pixels(ppp);
    Rect::from_min_size(origin, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_and_compact_keep_both_text_rows_inside_the_card() {
        let _ = egui::Context::default().run_ui(Default::default(), |ui| {
            for zoom in [96.0, 128.5, 256.0, 280.0, 512.0] {
                for density in [ThumbnailLayout::Normal, ThumbnailLayout::Compact] {
                    let options = GridPreferences {
                        layout: density,
                        ..Default::default()
                    };
                    let without_sizes = GridLayout::new(ui, zoom, options, false);
                    let layout = GridLayout::new(
                        ui,
                        zoom,
                        GridPreferences {
                            show_file_sizes: true,
                            ..options
                        },
                        false,
                    );
                    let card = Rect::from_min_size(egui::Pos2::ZERO, layout.item_size);
                    let rect = layout.content_rect(card);
                    let (file, name) = layout.file(rect);
                    let (folder, _) = layout.folder(rect, false);
                    assert!((folder.width() - zoom * 0.85).abs() < 0.001);
                    assert_eq!(
                        layout.size_rect(name).height(),
                        layout.item_size.y - without_sizes.item_size.y
                    );
                    for (image, name) in [
                        layout.file(rect),
                        layout.folder(rect, false),
                        layout.folder(rect, true),
                    ] {
                        assert!(card.contains_rect(image));
                        assert!(image.bottom() <= name.top());
                        assert!(card.contains_rect(layout.size_rect(name)));
                    }
                    if density == ThumbnailLayout::Normal {
                        assert_eq!(name.top(), zoom);
                        assert_eq!(file.size(), Vec2::splat(zoom - 10.0));
                        assert_eq!(layout.padding, 8.0);
                    } else {
                        assert_eq!(file.width(), zoom - 6.0);
                        assert_eq!(layout.padding, 4.0);
                        assert!(file.width() * layout.hover_scale(1.0, true, card) <= zoom - 3.999);
                    }
                    for texture in [
                        egui::vec2(16.0, 9.0),
                        egui::vec2(9.0, 16.0),
                        egui::vec2(4.0, 3.0),
                        Vec2::splat(1.0),
                        egui::vec2(1.0, 4.0),
                    ] {
                        let (fitted, uv) = layout.file_thumbnail(texture, file);
                        assert_eq!(uv.size(), Vec2::splat(1.0));
                        assert!(fitted.center().distance(file.center()) < 0.001);
                        assert!((file.size() - fitted.size()).min_elem().abs() < 0.001);
                        assert!(
                            (fitted.width() / fitted.height() - texture.x / texture.y).abs()
                                < 0.001
                        );
                        assert!(file.expand(0.001).contains_rect(fitted));
                    }
                }
            }
        });
    }

    #[test]
    fn compact_fits_the_normal_folder_artwork_and_aligns_captions() {
        let _ = egui::Context::default().run_ui(Default::default(), |ui| {
            let artwork = egui::vec2(512.0, 346.0);
            for zoom in [96.0, 128.5, 256.0, 280.0, 512.0] {
                for show_folder_sizes in [false, true] {
                    let options = GridPreferences {
                        show_folder_sizes,
                        ..Default::default()
                    };
                    let normal = GridLayout::new(ui, zoom, options, false);
                    let compact = GridLayout::new(
                        ui,
                        zoom,
                        GridPreferences {
                            layout: ThumbnailLayout::Compact,
                            ..options
                        },
                        false,
                    );
                    assert_eq!(compact.item_size.x, normal.item_size.x);
                    assert!(compact.item_size.y < normal.item_size.y);
                    assert!(compact.columns(1024.0) >= normal.columns(1024.0));
                    let card = Rect::from_min_size(egui::Pos2::ZERO, compact.item_size);
                    let rect = compact.content_rect(card);
                    let (folder, name) = compact.folder(rect, false);
                    let image = aspect_fit_rect(artwork, folder);
                    assert!((image.width() - zoom * 0.85).abs() < 0.001);
                    assert!(image.top() <= 4.001);
                    assert!(name.top() - image.bottom() <= 2.001);
                    for (slot, caption) in [compact.file(rect), compact.folder(rect, true)] {
                        assert_eq!(caption, name);
                        assert!((slot.height() - image.height()).abs() < 0.001);
                        let scale = compact.hover_scale(1.0, true, card);
                        let hovered = Rect::from_center_size(slot.center(), slot.size() * scale);
                        assert!(card.shrink(1.999).contains_rect(hovered));
                        assert!(hovered.bottom() <= caption.top());
                    }
                }
            }
        });
    }

    #[test]
    fn square_samples_the_center_without_changing_grid_geometry() {
        let _ = egui::Context::default().run_ui(Default::default(), |ui| {
            let options = GridPreferences {
                show_file_sizes: true,
                show_folder_sizes: true,
                ..Default::default()
            };
            for zoom in [96.0, 128.5, 256.0, 512.0] {
                let normal = GridLayout::new(ui, zoom, options, false);
                let square = GridLayout::new(
                    ui,
                    zoom,
                    GridPreferences {
                        layout: ThumbnailLayout::Square,
                        ..options
                    },
                    false,
                );
                assert!(!square.is_gallery());
                assert_eq!(square.item_size, normal.item_size);
                assert_eq!(square.padding, normal.padding);
                let card = Rect::from_min_size(egui::pos2(8.0, 16.0), square.item_size);
                let inner = square.content_rect(card);
                let (slot, name) = square.file(inner);
                assert_eq!(slot.size(), Vec2::splat(inner.width()));
                assert_eq!(name, normal.file(normal.content_rect(card)).1);
                assert!(card.contains_rect(square.size_rect(name)));
                for special in [false, true] {
                    assert_eq!(square.folder(inner, special), normal.folder(inner, special));
                }
                for texture in [
                    egui::vec2(1920.0, 1080.0),
                    egui::vec2(1080.0, 1920.0),
                    egui::vec2(1440.0, 1080.0),
                    Vec2::splat(512.0),
                    egui::vec2(1.0, 1024.0),
                ] {
                    let (image, uv) = square.file_thumbnail(texture, slot);
                    assert_eq!(image, slot);
                    assert_eq!(uv.center(), egui::pos2(0.5, 0.5));
                    assert_eq!(uv.size() * texture, Vec2::splat(texture.min_elem()));
                }
                let hovered = Rect::from_center_size(
                    slot.center(),
                    slot.size() * square.hover_scale(1.0, true, card),
                );
                assert!(card.shrink(1.999).contains_rect(hovered));
                assert!(hovered.bottom() <= name.top());
            }
        });
    }

    #[test]
    fn drive_cards_ignore_grid_options() {
        let _ = egui::Context::default().run_ui(Default::default(), |ui| {
            let options = GridPreferences {
                layout: ThumbnailLayout::Gallery,
                show_file_sizes: true,
                show_folder_sizes: true,
                ..Default::default()
            };
            let drives = GridLayout::new(ui, 128.0, options, true);
            assert_eq!(drives.item_size, super::super::drive_card_size(ui, 128.0));
            assert_eq!(drives.padding, 8.0);
            assert_eq!(drives.options.layout, ThumbnailLayout::Normal);
            assert!(!drives.options.has_size_row());
        });
    }
}
