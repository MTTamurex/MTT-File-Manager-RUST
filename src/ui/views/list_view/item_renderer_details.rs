//! Tooltip and icon rendering for list view items

use eframe::egui::{self, Color32, Pos2, Rect, Ui};
use rust_i18n::t;

use super::helpers::get_file_type_string;
use super::ListViewContext;
use super::ListViewOperations;
use crate::domain::file_entry::FileEntry;
use crate::infrastructure::windows::{format_date, format_size};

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

fn render_drive_tooltip(ui: &mut Ui, item: &FileEntry) {
    let Some(drive) = &item.drive_info else {
        return;
    };
    crate::ui::views::file_tooltip::drive_rows(ui, drive);
}

// PERFORMANCE: Tooltip debounce to avoid creation/destruction during scroll
use super::super::common::{snap_rect_to_physical_pixels, TOOLTIP_DELAY_SECS};

/// Renders tooltip with debounce for a list item
pub(crate) fn render_item_tooltip(
    ui: &mut Ui,
    response: &egui::Response,
    item: &FileEntry,
    ctx: &mut ListViewContext,
    is_recycle_bin: bool,
) {
    // Suppress tooltips while the context menu is open
    if !ctx.hover_preview || crate::ui::context_menu::should_suppress_tooltips(ui.ctx()) {
        let hover_id = response.id.with("list_hover_start").with(&item.path);
        ui.ctx().data_mut(|data| data.remove::<f64>(hover_id));
        return;
    }
    if response.hovered() {
        let current_time = ui.input(|i| i.time);
        // PERF FIX: Scope hover timing by widget and path so dual-panel
        // duplicates do not reset each other, while navigation still resets
        // stale timers for reused item indices.
        let hover_id = response.id.with("list_hover_start").with(&item.path);

        // Track hover start time using egui's memory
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
        }

        // Only show tooltip if hover duration exceeds threshold
        if hover_duration >= TOOLTIP_DELAY_SECS {
            if let Some(mouse_pos) = ui.input(|i| i.pointer.hover_pos()) {
                let tooltip_layer =
                    egui::LayerId::new(egui::Order::Tooltip, response.id.with("tooltip"));
                let tooltip_id = response.id.with("tooltip");
                let tooltip_response = crate::ui::video_overlay::without_shadow_if_needed(
                    ui.ctx(),
                    tooltip_id,
                    || {
                        egui::Tooltip::always_open(
                            ui.ctx().clone(),
                            tooltip_layer,
                            response.id,
                            mouse_pos,
                        )
                        .show(|ui: &mut Ui| {
                            ui.set_max_width(300.0);
                            ui.vertical(|ui| {
                                crate::ui::views::file_tooltip::header(
                                    ui,
                                    crate::ui::components::item_slot::display_name_for_item(item)
                                        .as_ref(),
                                );
                                if item.drive_info.is_some() {
                                    render_drive_tooltip(ui, item);
                                    return;
                                }
                                // Thumbnail preview for media files
                                if !item.is_dir
                                    && item.is_media()
                                    && crate::ui::media_previews::thumbnails_enabled(ui.ctx())
                                {
                                    if let Some(tex) = ctx.texture_cache.get(&item.path).cloned() {
                                        crate::ui::views::file_tooltip::media_preview(ui, &tex);
                                    }
                                }
                                crate::ui::views::file_tooltip::info_row(
                                    ui,
                                    &t!("file_info.type"),
                                    &get_file_type_string(item),
                                );
                                if !item.is_dir || item.is_archive() {
                                    crate::ui::views::file_tooltip::info_row(
                                        ui,
                                        &t!("file_info.size"),
                                        &format_size(resolve_tooltip_live_size(ui, item, ctx)),
                                    );
                                }
                                let date_lbl = if is_recycle_bin {
                                    t!("list_view.date_deleted")
                                } else {
                                    t!("list_view.date_modified")
                                };
                                let date_val = if is_recycle_bin {
                                    if item.modified > 0 {
                                        format_date(item.modified)
                                    } else {
                                        item.deletion_date()
                                            .map(crate::infrastructure::windows::format_metadata_date)
                                            .unwrap_or_else(|| "-".to_string())
                                    }
                                } else {
                                    format_date(item.modified)
                                };
                                crate::ui::views::file_tooltip::info_row(ui, &date_lbl, &date_val);
                                if !is_recycle_bin {
                                    if let Some(created) = item.created {
                                        crate::ui::views::file_tooltip::info_row(
                                            ui,
                                            &t!("file_info.date_created"),
                                            &format_date(created),
                                        );
                                    }
                                }
                                if let Some(tag_ids) = crate::domain::file_tag::tag_ids_for_path(
                                    ctx.tag_assignments,
                                    &item.path,
                                ) {
                                    crate::ui::views::file_tooltip::tags_row(
                                        ui,
                                        tag_ids,
                                        ctx.tag_definitions,
                                    );
                                }
                            });
                        })
                    },
                );
                if let Some(tooltip_response) = tooltip_response {
                    crate::ui::video_overlay::register_rect(
                        ui.ctx(),
                        tooltip_id,
                        tooltip_response.response.rect,
                    );
                }
            } // if let Some(mouse_pos)
        }
    } else {
        // Clear hover time when not hovering
        let hover_id = response.id.with("list_hover_start").with(&item.path);
        ui.ctx().data_mut(|d| d.remove::<f64>(hover_id));
    }
}

/// Renders the item icon (drive, folder, or file)
pub(crate) fn render_item_icon(
    ui: &mut Ui,
    item: &FileEntry,
    ctx: &mut ListViewContext,
    ops: &mut dyn ListViewOperations,
    rect: Rect,
    tint: Color32,
) {
    let icon_size_px = 16.0;
    let icon_rect = snap_rect_to_physical_pixels(
        ui.ctx(),
        Rect::from_min_size(
            rect.min + egui::vec2(4.0, 4.0),
            egui::vec2(icon_size_px, icon_size_px),
        ),
    );

    if let Some(drive_info) = &item.drive_info {
        if let Some(drive_icon) = ctx.item_icon_loader.get_or_load_drive_icon(
            ui.ctx(),
            crate::domain::icon_area::IconArea::ListPlaces,
            &item.path.to_string_lossy(),
        ) {
            ui.painter().image(
                drive_icon.id(),
                icon_rect,
                Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                tint,
            );
            crate::ui::drive_health_badge::paint_health_badge(ui.painter(), icon_rect, drive_info);
        }
        return;
    }

    if item.is_dir && (ctx.is_computer_view || !item.is_archive()) {
        if ctx.is_computer_view {
            let icon = ctx
                .item_icon_loader
                .get_or_load_network_location_icon(
                    ui.ctx(),
                    crate::domain::icon_area::IconArea::ListPlaces,
                )
                .or_else(|| ctx.folder_icon_texture.cloned());
            if let Some(icon) = icon {
                ui.painter().image(
                    icon.id(),
                    icon_rect,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    tint,
                );
            }
            return;
        }
        let path_lower = item.path.to_string_lossy().to_lowercase();
        let is_virtual_archive =
            crate::domain::file_entry::path_contains_archive_segment(&path_lower);

        if is_virtual_archive {
            if let Some(folder_icon) =
                ctx.item_icon_loader
                    .get_or_load_icon(ui.ctx(), &item.path, true, false)
            {
                ui.painter().image(
                    folder_icon.id(),
                    icon_rect,
                    Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                    tint,
                );
                return;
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
                ui.painter().image(
                    special_icon.id(),
                    icon_rect,
                    Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                    tint,
                );
                return;
            }
        }

        if let Some(folder_icon) = ctx.folder_icon_texture {
            ui.painter().image(
                folder_icon.id(),
                icon_rect,
                Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                tint,
            );
        }
        return;
    }

    if item.is_archive() {
        if let Some(file_icon) =
            ctx.item_icon_loader
                .get_or_load_icon(ui.ctx(), &item.path, false, false)
        {
            ui.painter().image(
                file_icon.id(),
                icon_rect,
                Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                tint,
            );
        } else if !ctx
            .loading_icons
            .contains(&item.path, crate::domain::file_entry::IconSize::Large)
            && !ctx
                .failed_icons
                .contains(&item.path, crate::domain::file_entry::IconSize::Large)
        {
            ops.request_icon_load(item.path.clone());
        }
        return;
    }

    if let Some(file_icon) =
        ctx.item_icon_loader
            .get_or_load_icon(ui.ctx(), &item.path, item.is_dir, false)
    {
        ui.painter().image(
            file_icon.id(),
            icon_rect,
            Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
            tint,
        );
    } else if !ctx
        .loading_icons
        .contains(&item.path, crate::domain::file_entry::IconSize::Large)
        && !ctx
            .failed_icons
            .contains(&item.path, crate::domain::file_entry::IconSize::Large)
    {
        ops.request_icon_load(item.path.clone());
    }
}
