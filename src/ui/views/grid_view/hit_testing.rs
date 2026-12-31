use super::GridViewContext;
use crate::domain::file_entry::FileEntry;
use crate::ui::components::item_slot::{
    badges::sync_badge_rect, display_name_for_item, layout::NAME_FONT, media_badge,
};
use eframe::egui::{self, Color32, Pos2, Rect};

pub(super) fn grid_item_content_contains(
    ui: &egui::Ui,
    item: &FileEntry,
    rect: Rect,
    ctx: &GridViewContext<'_>,
    point: Pos2,
    size_label: Option<&str>,
) -> bool {
    if ctx.is_computer_view {
        return true;
    }

    if item.drive_info.is_some() {
        return grid_drive_content_contains(ui, rect, ctx.layout.thumbnail_size, point);
    }
    let (thumb, name, visual) = if item.is_dir && !item.is_archive() {
        let special = ctx
            .item_icon_loader
            .has_registered_folder_icon(&item.path.to_string_lossy())
            || crate::infrastructure::onedrive::is_special_icon_folder(&item.path);
        let (thumb, name) = ctx.layout.folder(rect, special);
        let visual = if special
            || ctx.is_recycle_bin_view
            || ctx.skip_folder_media_reads
            || !crate::ui::media_previews::folder_previews_enabled(ui.ctx())
        {
            thumb
        } else {
            ctx.folder_preview_cache
                .peek(&item.path)
                .map(|texture| {
                    let size = ctx.item_icon_loader.folder_preview_layout_size(texture);
                    ctx.layout.folder_artwork_rect(
                        size,
                        thumb,
                        ui.pixels_per_point(),
                        texture.has_media,
                    )
                })
                .unwrap_or(thumb)
        };
        (thumb, name, visual)
    } else {
        let (thumb, name) = ctx.layout.file(rect);
        let texture = ctx.texture_cache.peek(&item.path).filter(|_| {
            crate::ui::media_previews::thumbnails_enabled(ui.ctx())
                && crate::ui::preview_panel::ts_preview::known_media(ui.ctx(), item)
        });
        let visual = if let Some(texture) = texture {
            let (image, _) = ctx.layout.file_thumbnail(texture.size_vec2(), thumb);
            if media_badge::for_thumbnail(ui, ctx.layout.options.media_badge, item, thumb, image)
                .is_some_and(|badge| badge.rect.contains(point))
            {
                return true;
            }
            image
        } else {
            Rect::from_center_size(
                thumb.center(),
                egui::Vec2::splat(thumb.size().min_elem() * 0.5),
            )
        };
        (thumb, name, visual)
    };

    visual.expand(2.0).contains(point)
        || sync_badge_rect(thumb, item.sync_status).is_some_and(|rect| rect.contains(point))
        || grid_text_contains(ui, &display_name_for_item(item), name, NAME_FONT, point)
        || size_label.is_some_and(|text| {
            grid_text_contains(
                ui,
                text,
                ctx.layout.size_rect(name),
                ctx.layout.size_font,
                point,
            )
        })
}

fn grid_text_contains(
    ui: &egui::Ui,
    text: &str,
    text_rect: Rect,
    font_size: f32,
    point: Pos2,
) -> bool {
    if text.is_empty() || text_rect.width() <= 0.0 || text_rect.height() <= 0.0 {
        return false;
    }

    let font_id = egui::FontId::proportional(font_size);
    let raw_width = ui
        .painter()
        .layout_no_wrap(text.to_string(), font_id, Color32::WHITE)
        .rect
        .width();
    let visual_width = raw_width.min(text_rect.width()).max(1.0);
    // ui.put centers the label in the card, as does the size caption.
    Rect::from_center_size(
        text_rect.center(),
        egui::vec2(visual_width, text_rect.height()),
    )
    .expand(2.0)
    .contains(point)
}

fn grid_drive_content_contains(
    ui: &egui::Ui,
    rect: Rect,
    thumbnail_size: f32,
    point: Pos2,
) -> bool {
    let available_h = rect.height();
    let available_w = rect.width();
    let icon_size = (thumbnail_size * 0.4).min(available_w * 0.5);
    let progress_w = (available_w * 0.8).min(150.0);
    let line_height = crate::ui::fonts::layout::row_height(ui, 18.0, 11.0, 2.0);
    let text_height = line_height * 2.0;
    let content_h = icon_size + 12.0 + 8.0 + text_height;
    let vertical_margin = ((available_h - content_h) / 2.0).max(2.0);

    let mut current_y = rect.top() + vertical_margin;
    let icon_rect = Rect::from_center_size(
        egui::pos2(rect.center().x, current_y + icon_size / 2.0),
        egui::vec2(icon_size, icon_size),
    );
    current_y += icon_size + 8.0;

    let bar_rect = Rect::from_center_size(
        egui::pos2(rect.center().x, current_y + 6.0),
        egui::vec2(progress_w, 12.0),
    );
    current_y += 18.0;

    let name_rect = Rect::from_center_size(
        egui::pos2(rect.center().x, current_y + line_height / 2.0),
        egui::vec2(progress_w, line_height),
    );
    current_y += line_height;

    let details_rect = Rect::from_center_size(
        egui::pos2(rect.center().x, current_y + line_height / 2.0),
        egui::vec2(progress_w, line_height),
    );

    [icon_rect, bar_rect, name_rect, details_rect]
        .into_iter()
        .any(|rect| rect.expand(2.0).contains(point))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_targets_cover_centered_size_text_and_leave_side_gaps_for_selection() {
        let _ = egui::Context::default().run_ui(Default::default(), |ui| {
            let rect = Rect::from_min_size(egui::pos2(16.0, 140.0), egui::vec2(128.0, 16.0));
            for font in [10.0, NAME_FONT] {
                assert!(grid_text_contains(ui, "4 KB", rect, font, rect.center()));
                for point in [rect.left_center(), rect.right_center()] {
                    assert!(!grid_text_contains(ui, "4 KB", rect, font, point));
                }
            }
        });
    }
}
