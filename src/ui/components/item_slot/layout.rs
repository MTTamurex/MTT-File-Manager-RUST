use crate::domain::grid_preferences::{GridPreferences, ThumbnailLayout};
use eframe::egui::{self, Rect, Vec2};

pub(crate) const NAME_FONT: f32 = 11.0;

/// One set of dimensions for keyboard navigation, virtualization, painting and dragging.
#[derive(Clone, Copy)]
pub(crate) struct GridLayout {
    pub options: GridPreferences,
    pub thumbnail_size: f32,
    pub item_size: Vec2,
    pub padding: f32,
    pub size_font: f32,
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
        let item_size = if computer {
            super::drive_card_size(ui, zoom)
        } else {
            egui::vec2(zoom, zoom + name_height + size_height)
        };
        Self {
            options,
            thumbnail_size: zoom,
            item_size,
            padding: options.layout.spacing(),
            size_font,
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
            ThumbnailLayout::Compact | ThumbnailLayout::Maximum => 2.0,
        }
    }

    pub fn content_rect(self, card: Rect) -> Rect {
        card.shrink(self.inset())
    }

    pub fn size_rect(self, name: Rect) -> Rect {
        Rect::from_min_size(
            name.left_bottom(),
            egui::vec2(name.width(), self.size_height),
        )
    }

    /// Space outside the image: selection insets and the shared caption rows.
    pub fn gallery_trim(self) -> Vec2 {
        Vec2::splat(2.0 * self.inset()) + egui::vec2(0.0, self.name_height + self.size_height)
    }

    fn gallery_rects(self, rect: Rect) -> (Rect, Rect) {
        let mut image = rect;
        image.max.y -= self.name_height + self.size_height;
        let name = Rect::from_min_size(
            image.left_bottom() + egui::vec2(0.0, self.inset()),
            egui::vec2(rect.width(), self.name_height),
        );
        (image, name)
    }

    fn file_width(self) -> f32 {
        self.thumbnail_size
            - match self.options.layout {
                ThumbnailLayout::Normal | ThumbnailLayout::Gallery => 10.0,
                ThumbnailLayout::Compact | ThumbnailLayout::Square => 6.0,
                ThumbnailLayout::Maximum => 4.0,
            }
    }

    pub fn file(self, rect: Rect) -> (Rect, Rect) {
        if self.is_gallery() {
            return self.gallery_rects(rect);
        }
        let width = self.file_width().min(rect.width()).max(1.0);
        self.position(rect, Vec2::splat(width), 4.0)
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
            self.position(rect, Vec2::splat(width), 4.0)
        } else {
            self.position(rect, egui::vec2(width, width * 0.85), 6.0)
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
        let zoom = egui::lerp(1.0..=1.04, progress);
        if self.is_gallery() {
            let side = (card.size() - self.gallery_trim()).max_elem().max(1.0);
            let room = self.inset() - if selected { 2.0 } else { 1.0 };
            return zoom.min(1.0 + 2.0 * room / side);
        }
        // Denser cells leave less space between the image and the selection stroke.
        let available = self.thumbnail_size - if selected { 4.0 } else { 2.0 };
        zoom.min(available / self.file_width())
    }
}

pub(crate) fn aspect_fit_rect(texture: Vec2, container: Rect) -> Rect {
    if texture.x <= 0.0 || texture.y <= 0.0 || !container.is_positive() {
        return container;
    }
    let scale = (container.width() / texture.x).min(container.height() / texture.y);
    Rect::from_center_size(container.center(), texture * scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn densities_increase_preview_area_and_keep_both_text_rows_inside_the_card() {
        let _ = egui::Context::default().run_ui(Default::default(), |ui| {
            for zoom in [96.0, 128.5, 256.0, 512.0] {
                let mut previous = (0.0, 0.0, 0);
                for density in [
                    ThumbnailLayout::Normal,
                    ThumbnailLayout::Compact,
                    ThumbnailLayout::Maximum,
                ] {
                    let options = GridPreferences {
                        layout: density,
                        ..Default::default()
                    };
                    let normal = GridLayout::new(ui, zoom, options, false);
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
                    assert!(file.width() > previous.0 && folder.width() > previous.1);
                    assert!(layout.columns(1024.0) >= previous.2);
                    previous = (file.width(), folder.width(), layout.columns(1024.0));
                    assert_eq!(name.top(), zoom);
                    assert_eq!(
                        layout.size_rect(name).height(),
                        layout.item_size.y - normal.item_size.y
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
                        assert_eq!(file.width(), zoom - 10.0);
                        assert!((folder.width() - zoom * 0.85).abs() < 0.001);
                        assert_eq!(layout.padding, 8.0);
                    } else {
                        assert!(file.width() * layout.hover_scale(1.0, true, card) <= zoom - 3.999);
                    }
                    for texture in [egui::vec2(160.0, 90.0), egui::vec2(30.0, 120.0)] {
                        let (fitted, uv) = layout.file_thumbnail(texture, file);
                        assert_eq!(uv.size(), Vec2::splat(1.0));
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
