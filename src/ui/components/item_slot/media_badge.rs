use super::badges::sync_badge_rect;
use crate::domain::file_entry::FileEntry;
use crate::domain::grid_preferences::MediaBadge;
use crate::infrastructure::windows::{get_perceived_type, PerceivedType};
use crate::ui::components::settings_ui::SettingsIcon;
use crate::ui::views::common::snap_rect_to_physical_pixels;
use eframe::egui::{self, Color32, Rect};
use std::sync::Arc;

const ICON_SIZE: f32 = 18.0;
const ICON_PADDING: f32 = 2.0;

enum Content {
    Icon(SettingsIcon),
    Extension(Arc<egui::Galley>),
}

pub(crate) struct Badge {
    pub rect: Rect,
    content: Content,
}

/// Called only for an actual media thumbnail. The existing signature check
/// has already distinguished transport streams from TypeScript files.
pub(crate) fn for_thumbnail(
    ui: &egui::Ui,
    mode: MediaBadge,
    item: &FileEntry,
    thumb: Rect,
    image: Rect,
) -> Option<Badge> {
    let (content, size) = match mode {
        MediaBadge::Off => return None,
        MediaBadge::Icon => {
            let ext = item.path.extension()?.to_str()?;
            let icon = if ext.eq_ignore_ascii_case("ts") {
                SettingsIcon::Play
            } else {
                match get_perceived_type(ext) {
                    PerceivedType::Image => SettingsIcon::Image,
                    PerceivedType::Video => SettingsIcon::Play,
                    PerceivedType::Audio => SettingsIcon::Audio,
                    PerceivedType::Other => return None,
                }
            };
            (
                Content::Icon(icon),
                egui::Vec2::splat(ICON_SIZE + 2.0 * ICON_PADDING),
            )
        }
        MediaBadge::Extension => {
            let ext = item.path.extension()?.to_str()?;
            let text = ui.painter().layout_no_wrap(
                ext.to_ascii_uppercase(),
                egui::FontId::proportional(10.0),
                Color32::WHITE,
            );
            let width = (text.size().x.ceil() + 8.0).min(thumb.width() - 26.0);
            (Content::Extension(text), egui::vec2(width, 18.0))
        }
    };
    let mut right = (image.right() - 2.0).max(thumb.left() + size.x + 2.0);
    let mut bottom = image.bottom() - 2.0;
    if let Some(sync) = sync_badge_rect(thumb, item.sync_status) {
        if mode == MediaBadge::Icon {
            // Anchor to the image's top right. Leave room for the three tags
            // on narrow portraits and the sync mark below short panoramas.
            right = right
                .max(thumb.left() + 28.0 + size.x)
                .min(thumb.right() - 2.0);
            bottom = (image.top() + 2.0 + size.y).min(sync.top() - 2.0);
        } else if bottom > sync.top() - 2.0 {
            right = right.min(sync.left() - 2.0);
        }
    }
    let rect = Rect::from_min_size(egui::pos2(right, bottom) - size, size);
    Some(Badge { rect, content })
}

impl Badge {
    pub(super) fn paint(self, ui: &egui::Ui, file_icon: Option<&egui::TextureHandle>) {
        let painter = ui.painter();
        let center = self.rect.center();
        // Monochrome file packs use dark strokes in the light theme.
        let (background, foreground) =
            if matches!(self.content, Content::Icon(_)) && !ui.visuals().dark_mode {
                (Color32::from_white_alpha(200), Color32::BLACK)
            } else {
                (Color32::from_black_alpha(175), Color32::WHITE)
            };
        painter.rect_filled(self.rect, 4.0, background);
        match (self.content, file_icon) {
            (Content::Icon(_), Some(texture)) => {
                painter.image(
                    texture.id(),
                    snap_rect_to_physical_pixels(ui.ctx(), self.rect.shrink(ICON_PADDING)),
                    Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            (Content::Icon(fallback), None) => {
                fallback.paint_fallback(painter, center, ICON_SIZE, foreground);
            }
            (Content::Extension(text), _) => {
                painter.with_clip_rect(self.rect).galley(
                    center - text.size() * 0.5,
                    text,
                    foreground,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::file_entry::SyncStatus;
    use crate::ui::components::item_slot::layout::aspect_fit_rect;

    #[test]
    fn media_icon_follows_the_image_top_right_for_every_sync_symbol() {
        let _ = egui::Context::default().run_ui(Default::default(), |ui| {
            let thumb = Rect::from_min_size(egui::pos2(16.0, 20.0), egui::Vec2::splat(128.0));
            let mut item = FileEntry::from_path("image.jpg".into(), false);
            for texture in [thumb.size(), egui::vec2(4.0, 3.0), egui::vec2(3.0, 4.0)] {
                let image = aspect_fit_rect(texture, thumb);
                for status in [
                    SyncStatus::CloudOnly,
                    SyncStatus::Syncing,
                    SyncStatus::Pinned,
                    SyncStatus::LocallyAvailable,
                ] {
                    item.sync_status = status;
                    let icon = for_thumbnail(ui, MediaBadge::Icon, &item, thumb, image).unwrap();
                    assert_eq!(icon.rect.right_top(), image.shrink(2.0).right_top());
                }
                item.sync_status = SyncStatus::None;
                let icon = for_thumbnail(ui, MediaBadge::Icon, &item, thumb, image).unwrap();
                assert_eq!(icon.rect.right_bottom(), image.shrink(2.0).right_bottom());
            }
        });
    }

    #[test]
    fn media_choices_keep_sync_and_tag_corners_free() {
        let ctx = crate::ui::components::settings_ui::context_with_icon_font();
        let _ = ctx.run_ui(Default::default(), |ui| {
            let thumb = Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::splat(86.0));
            for (path, expected, extension) in [
                ("image.Jpg", SettingsIcon::Image, "JPG"),
                ("clip.mp4", SettingsIcon::Play, "MP4"),
                ("clip.ts", SettingsIcon::Play, "TS"),
                ("audio.mp3", SettingsIcon::Audio, "MP3"),
            ] {
                let mut item = FileEntry::from_path(path.into(), false);
                assert!(for_thumbnail(ui, MediaBadge::Off, &item, thumb, thumb).is_none());
                let icon = for_thumbnail(ui, MediaBadge::Icon, &item, thumb, thumb).unwrap();
                assert!(matches!(icon.content, Content::Icon(id) if id == expected));
                assert_eq!(icon.rect.size(), egui::Vec2::splat(22.0));
                assert_eq!(icon.rect.right_bottom(), thumb.shrink(2.0).right_bottom());
                icon.paint(ui, None);
                item.sync_status = SyncStatus::Pinned;
                let sync = sync_badge_rect(thumb, item.sync_status).unwrap();
                for texture in [thumb.size(), egui::vec2(16.0, 9.0), egui::vec2(1.0, 12.0), egui::vec2(12.0, 1.0)] {
                    let image = aspect_fit_rect(texture, thumb);
                    let icon = for_thumbnail(ui, MediaBadge::Icon, &item, thumb, image).unwrap();
                    let badge = for_thumbnail(ui, MediaBadge::Extension, &item, thumb, image).unwrap();
                    assert!(matches!(&badge.content, Content::Extension(label) if label.text() == extension));
                    assert_eq!(badge.rect.height(), 18.0);
                    assert_eq!(badge.rect.bottom(), image.bottom() - 2.0);
                    assert!(badge.rect.top() > thumb.top() + 18.0);
                    assert!(icon.rect.left() >= thumb.left() + 28.0);
                    for badge in [icon, badge] {
                        assert!(thumb.contains_rect(badge.rect));
                        assert!(!badge.rect.intersects(sync));
                        badge.paint(ui, None);
                    }
                }
            }
        });
    }
}
