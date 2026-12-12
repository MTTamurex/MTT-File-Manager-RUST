//! Tooltip and icon rendering for list view items

use eframe::egui::{self, Color32, Pos2, Rect, Ui};

use super::ListViewContext;
use super::ListViewOperations;
use crate::domain::file_entry::FileEntry;

#[derive(Clone, Copy)]
struct TooltipLiveFileStat {
    checked_at: f64,
    size: u64,
}

fn resolve_tooltip_live_size(ui: &egui::Ui, item: &FileEntry, ctx: &mut ListViewContext) -> u64 {
    if item.is_dir {
        return item.size;
    }

    let now = ui.input(|i| i.time);
    let cache_id = egui::Id::new("tooltip_live_file_size").with(&item.path);
    let mut resolved = item.size;

    ui.ctx().data_mut(|d| {
        let mut state =
            d.get_temp::<TooltipLiveFileStat>(cache_id)
                .unwrap_or(TooltipLiveFileStat {
                    checked_at: -10.0,
                    size: item.size,
                });

        if (now - state.checked_at) >= 1.0 {
            state.size = crate::app::live_file_size::resolve_cached_or_enqueue_live_file_size(
                &item.path,
                item.modified,
                item.size,
                ctx.live_file_size_cache,
                ctx.live_file_size_loading,
                ctx.live_file_size_req_sender,
            );
            state.checked_at = now;
            d.insert_temp(cache_id, state);
        }

        resolved = state.size;
    });

    resolved
}

// PERFORMANCE: Tooltip debounce to avoid creation/destruction during scroll
use super::super::common::{snap_rect_to_physical_pixels, TOOLTIP_DELAY_SECS};

/// Renders the hover card of a list item after the hover delay. `icon` is the
/// icon the row drew; list rows never draw thumbnails.
pub(crate) fn render_item_tooltip(
    ui: &mut Ui,
    response: &egui::Response,
    item: &FileEntry,
    ctx: &mut ListViewContext,
    is_recycle_bin: bool,
    icon: Option<&egui::TextureHandle>,
) {
    let hover_id = response.id.with("list_hover_start").with(&item.path);
    // Suppress tooltips while the context menu is open
    if !ctx.hover_preview
        || crate::ui::context_menu::should_suppress_tooltips(ui.ctx())
        || !response.hovered()
    {
        ui.ctx().data_mut(|data| data.remove::<f64>(hover_id));
        return;
    }
    let current_time = ui.input(|i| i.time);
    // PERF FIX: Scope hover timing by widget and path so dual-panel
    // duplicates do not reset each other, while navigation still resets
    // stale timers for reused item indices.
    let hover_start_time = ui
        .ctx()
        .data_mut(|d| *d.get_temp_mut_or_insert_with(hover_id, || current_time));
    let hover_duration = (current_time - hover_start_time) as f32;

    // Request repaint when approaching tooltip delay to ensure it appears
    if hover_duration < TOOLTIP_DELAY_SECS {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f32(
                TOOLTIP_DELAY_SECS - hover_duration + 0.01,
            ));
        return;
    }

    let thumbnail = if item.drive_info.is_some() {
        None
    } else {
        crate::ui::views::file_tooltip::tooltip_thumbnail(false, || {
            crate::ui::views::file_tooltip::cached_media_thumbnail(
                ui.ctx(),
                item,
                ctx.texture_cache,
            )
        })
    };
    let size = (item.drive_info.is_none() && (!item.is_dir || item.is_archive()))
        .then(|| resolve_tooltip_live_size(ui, item, ctx));
    let card = crate::ui::views::file_tooltip::entry_card(
        crate::ui::views::file_tooltip::EntryCardInput {
            item,
            is_recycle_bin,
            icon,
            size,
            thumbnail: thumbnail.as_ref(),
            tag_ids: crate::domain::file_tag::tag_ids_for_path(ctx.tag_assignments, &item.path),
            tag_definitions: ctx.tag_definitions,
        },
    );
    crate::ui::views::file_tooltip::show(ui, response.id, &card);
}

/// Paints `icon` in `rect` and hands it back for the row's hover card.
fn paint_icon(
    ui: &Ui,
    icon: egui::TextureHandle,
    rect: Rect,
    tint: Color32,
) -> Option<egui::TextureHandle> {
    ui.painter().image(
        icon.id(),
        rect,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        tint,
    );
    Some(icon)
}

/// Renders the item icon (drive, folder, or file) and returns the icon drawn.
pub(crate) fn render_item_icon(
    ui: &mut Ui,
    item: &FileEntry,
    ctx: &mut ListViewContext,
    ops: &mut dyn ListViewOperations,
    rect: Rect,
    tint: Color32,
) -> Option<egui::TextureHandle> {
    let icon_size_px = 16.0;
    let icon_rect = snap_rect_to_physical_pixels(
        ui.ctx(),
        Rect::from_min_size(
            rect.min + egui::vec2(4.0, 4.0),
            egui::vec2(icon_size_px, icon_size_px),
        ),
    );

    if let Some(drive_info) = &item.drive_info {
        let drive_icon = ctx.item_icon_loader.get_or_load_drive_icon(
            ui.ctx(),
            crate::domain::icon_area::IconArea::ListPlaces,
            &item.path.to_string_lossy(),
        )?;
        let drawn = paint_icon(ui, drive_icon, icon_rect, tint);
        crate::ui::drive_health_badge::paint_health_badge(ui.painter(), icon_rect, drive_info);
        return drawn;
    }

    if item.is_dir && (ctx.is_computer_view || !item.is_archive()) {
        if ctx.is_computer_view {
            let icon = ctx
                .item_icon_loader
                .get_or_load_network_location_icon(
                    ui.ctx(),
                    crate::domain::icon_area::IconArea::ListPlaces,
                )
                .or_else(|| ctx.folder_icon_texture.cloned())?;
            return paint_icon(ui, icon, icon_rect, tint);
        }
        let path_lower = item.path.to_string_lossy().to_lowercase();
        let is_virtual_archive =
            crate::domain::file_entry::path_contains_archive_segment(&path_lower);

        if is_virtual_archive {
            if let Some(folder_icon) =
                ctx.item_icon_loader
                    .get_or_load_icon(ui.ctx(), &item.path, true, false)
            {
                return paint_icon(ui, folder_icon, icon_rect, tint);
            }
        }

        // Special folders (Documents, Pictures, Desktop, etc.) get their native
        // Windows icon via async extraction; regular folders get the generic icon.
        let item_path_text = item.path.to_string_lossy();
        let has_registered_icon = ctx
            .item_icon_loader
            .has_registered_folder_icon(&item_path_text);
        let registered_icon = has_registered_icon
            .then(|| {
                ctx.item_icon_loader.get_or_load_registered_folder_icon(
                    ui.ctx(),
                    crate::domain::icon_area::IconArea::Folders,
                    &item_path_text,
                )
            })
            .flatten();
        if has_registered_icon
            || crate::infrastructure::onedrive::is_special_icon_folder(&item.path)
        {
            let icon = registered_icon.or_else(|| {
                ctx.item_icon_loader
                    .get_or_load_folder_path_icon(
                        ui.ctx(),
                        crate::domain::icon_area::IconArea::Folders,
                        &item_path_text,
                    )
                    .or_else(|| ctx.folder_icon_texture.cloned())
            });
            if let Some(special_icon) = icon {
                return paint_icon(ui, special_icon, icon_rect, tint);
            }
        }

        let folder_icon = ctx.folder_icon_texture.cloned()?;
        return paint_icon(ui, folder_icon, icon_rect, tint);
    }

    // Files and archives (folders returned above) use their file icon.
    if let Some(file_icon) =
        ctx.item_icon_loader
            .get_or_load_icon(ui.ctx(), &item.path, false, false)
    {
        return paint_icon(ui, file_icon, icon_rect, tint);
    }
    if !ctx
        .loading_icons
        .contains(&item.path, crate::domain::file_entry::IconSize::Large)
        && !ctx
            .failed_icons
            .contains(&item.path, crate::domain::file_entry::IconSize::Large)
    {
        ops.request_icon_load(item.path.clone());
    }
    None
}
