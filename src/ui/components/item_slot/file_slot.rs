use super::badges::{render_sync_badge, render_tag_badge};
use super::*;
use crate::domain::file_entry::IconSize;
use crate::domain::grid_preferences::MediaBadge;

#[cfg(test)]
mod tests;

/// Renders a file slot
pub(super) fn render_file_slot<O: ItemSlotOperations>(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    ctx: &mut ItemSlotContext,
    ops: &mut O,
) {
    let item = ctx.item;
    let (thumb_rect, text_rect) = ctx.layout.file(rect);
    let icon_tint = egui::Color32::WHITE.gamma_multiply(
        crate::ui::clipboard_feedback::icon_opacity(ui.ctx(), &item.path),
    );

    // A visible TS row needs its signature for the icon even with thumbnails off.
    let media =
        if !ctx.is_recycle_bin_view && !ctx.skip_folder_media_reads && ui.is_rect_visible(rect) {
            crate::ui::preview_panel::ts_preview::row_is_media(ui.ctx(), item)
        } else {
            crate::ui::preview_panel::ts_preview::known_media(ui.ctx(), item)
        };
    let is_media_file = media && crate::ui::media_previews::thumbnails_enabled(ui.ctx());
    let thumbnail = if !is_media_file {
        None
    } else if ctx.allow_thumbnail_requests {
        ctx.texture_cache.get(&item.path)
    } else {
        // Overscan renders after the visible rows and must not displace them
        // at the front of the LRU.
        ctx.texture_cache.peek(&item.path)
    };

    // Thumbnail loading for media files (disabled in Recycle Bin and system folders)
    if is_media_file
        && ctx.allow_thumbnail_requests
        && !ctx.is_recycle_bin_view
        && !ctx.skip_folder_media_reads
    {
        // CRITICAL: compute the bucket EXACTLY the way `request_thumbnail_load_internal`
        // does. Previously the slot used `thumbnail_size as f32 * ppp` (preserving
        // fractional part), while internal used `(thumbnail_size as u32) as f32 * ppp`
        // (truncating first). When `thumbnail_size` had a fractional part that pushed
        // the scaled value across a bucket boundary, the slot believed it had requested
        // a higher bucket than internal actually did — every frame the slot saw
        // attempted < desired and re-issued the request, producing an infinite extraction
        // loop and continuous `ctx.load_texture` calls that leak GPU staging memory.
        //
        // OPTIMIZATION: Normally extract at bucket 512 minimum so zooming in never
        // triggers re-extraction. On memory-sensitive backends while scrolling,
        // use bucket 256 first and upgrade after scrolling stops.
        let ppp = ui.ctx().pixels_per_point().max(1.0);
        let display_request_size_px = if ctx.layout.options.gallery {
            thumb_rect.size().max_elem().round()
        } else {
            ctx.layout.thumbnail_size
        } as u32;
        let display_request_size_px = display_request_size_px.max(1);
        let display_effective_size_px = ((display_request_size_px as f32) * ppp).ceil() as u32;
        let display_bucket =
            crate::workers::thumbnail::processing::get_bucket_size(display_effective_size_px);
        let scroll_lod = ctx.low_res_thumbnails_while_scrolling && ctx.is_scrolling;
        let desired_thumbnail_bucket = if scroll_lod {
            display_bucket.min(256)
        } else {
            display_bucket.max(crate::ui::theme::MIN_GRID_THUMBNAIL_BUCKET)
        };

        // Queue all visible cache hits quickly; worker decode and GPU upload remain
        // separately throttled, so this does not increase per-frame upload cost.
        const MAX_THUMBNAIL_REQUESTS_PER_FRAME: usize = 96;
        const OPENGL_MAX_THUMBNAIL_REQUESTS_PER_FRAME: usize = 32;
        const OPENGL_MAX_SCROLL_LOD_THUMBNAIL_REQUESTS_PER_FRAME: usize = 16;
        let max_thumbnail_requests = if ctx.low_res_thumbnails_while_scrolling {
            if scroll_lod {
                OPENGL_MAX_SCROLL_LOD_THUMBNAIL_REQUESTS_PER_FRAME
            } else {
                OPENGL_MAX_THUMBNAIL_REQUESTS_PER_FRAME
            }
        } else {
            MAX_THUMBNAIL_REQUESTS_PER_FRAME
        };

        // Allow a request whenever the texture is missing or the cached bucket
        // is too small. The per-path cooldown prevents an upload/evict loop.
        let needs_load = crate::ui::cache::thumbnail_needs_load(
            thumbnail,
            ctx.attempted_thumbnail_bucket,
            &item.path,
            desired_thumbnail_bucket,
        );
        if needs_load
            && ctx.loading_set.len() < crate::ui::cache::MAX_THUMBNAIL_LOADING_SET_ITEMS
            && *ctx.thumbnail_requests_this_frame < max_thumbnail_requests
            && !ctx.loading_set.contains(&item.path)
            && !ctx.failed_thumbnails.contains(&item.path)
            && !ctx.pending_upload_set.contains(&item.path)
        {
            let min_effective_size_for_bucket = match desired_thumbnail_bucket {
                0..=128 => 1,
                129..=256 => 129,
                257..=512 => 257,
                _ => 513,
            };
            let min_request_size_for_bucket =
                ((min_effective_size_for_bucket as f32) / ppp).ceil() as u32;
            let request_size_px = if scroll_lod {
                min_request_size_for_bucket
            } else {
                display_request_size_px.max(min_request_size_for_bucket)
            };
            *ctx.thumbnail_requests_this_frame += 1;
            ctx.loading_set.insert(item.path.clone());
            ops.request_thumbnail_load(
                item.path.clone(),
                request_size_px,
                Some(ctx.idx),
                ctx.item.modified,
            );
        }
    }

    let visible = ui.is_rect_visible(thumb_rect);
    let badge_mode = if visible && !ctx.is_dense_mode {
        ctx.layout.options.media_badge
    } else {
        MediaBadge::Off
    };
    // Share one non-blocking lookup between the file, its badge and the hover card.
    let need_icon = !ctx.is_scrolling
        || ctx.icon_for_tooltip
        || badge_mode == MediaBadge::Icon
        || (visible && thumbnail.is_none());
    ctx.drawn.icon = if need_icon {
        let icon = ctx.icon_loader.get_or_load_icon_sized(
            ui.ctx(),
            &item.path,
            IconSize::Jumbo,
            false,
            false,
        );
        // The deferred request owns insertion into loading_icons.
        if icon.is_none()
            && !ctx.loading_icons.contains(&item.path, IconSize::Jumbo)
            && !ctx.failed_icons.contains(&item.path, IconSize::Jumbo)
        {
            ops.request_icon_load(item.path.clone());
        }
        icon
    } else {
        None
    };
    ctx.drawn.shows_thumbnail = thumbnail.is_some();
    if let Some(texture) = thumbnail {
        let draw_rect = layout::aspect_fit_rect(texture.size_vec2(), thumb_rect);
        ui.painter().image(
            texture.id(),
            scaled_visual_rect(draw_rect, ctx.hover_scale),
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            icon_tint,
        );
        if let Some(badge) = media_badge::for_thumbnail(ui, badge_mode, item, thumb_rect, draw_rect)
        {
            badge.paint(ui, ctx.drawn.icon.as_ref());
        }
    } else if let Some(icon_texture) = &ctx.drawn.icon {
        let icon_size = thumb_rect.size().min_elem() * 0.5;
        let icon_rect = crate::ui::views::common::snap_rect_to_physical_pixels(
            ui.ctx(),
            scaled_visual_rect(
                egui::Rect::from_center_size(thumb_rect.center(), egui::vec2(icon_size, icon_size)),
                ctx.hover_scale,
            ),
        );
        ui.painter().image(
            icon_texture.id(),
            icon_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            icon_tint,
        );
    }

    // Render sync status badge (OneDrive)
    if !ctx.is_dense_mode {
        render_tag_badge(ui, thumb_rect, ctx.item_tag_ids, ctx.tag_definitions);
        render_sync_badge(ui, thumb_rect, item.sync_status);
    }

    // Allocate thumbnail space
    ui.allocate_rect(thumb_rect, egui::Sense::hover());

    if !ctx.is_dense_mode {
        ctx.rename_name_rect = Some(text_rect);

        if ctx.is_renaming {
            if let Some(text) = &mut ctx.renaming_text {
                let response = ui.put(
                    text_rect,
                    egui::TextEdit::singleline(&mut **text)
                        .horizontal_align(egui::Align::Min)
                        .id_source("rename_input_file"),
                );
                let text_menu_active = crate::ui::components::inline_rename::add_text_context_menu(
                    ui,
                    &response,
                    text,
                    ctx.focus_rename,
                );

                // On first focus: select name without extension (Windows Explorer behavior)
                if ctx.focus_rename {
                    response.request_focus();
                    if let Some(mut state) =
                        egui::widgets::text_edit::TextEditState::load(ui.ctx(), response.id)
                    {
                        let char_count = text.chars().count();
                        let select_end = text
                            .rfind('.')
                            .map(|byte_pos| text[..byte_pos].chars().count())
                            .filter(|&pos| pos > 0)
                            .unwrap_or(char_count);
                        state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::two(
                                egui::text::CCursor::new(0),
                                egui::text::CCursor::new(select_end),
                            )));
                        state.store(ui.ctx(), response.id);
                    }
                }

                let commit = (response.has_focus()
                    && ui.input(|input| input.key_pressed(egui::Key::Enter)))
                    || (response.lost_focus() && !text_menu_active.menu_active);
                if commit {
                    ops.rename_item(ctx.idx);
                }
            }
        }
    }
}
