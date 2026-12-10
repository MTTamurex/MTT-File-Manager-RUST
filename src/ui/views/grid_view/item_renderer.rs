use super::{GridViewContext, PendingOperations, TOOLTIP_DELAY_SECS};
use crate::domain::file_entry::FileEntry;
use eframe::egui::{self, Color32, Rect, Sense, Ui};
use rust_i18n::t;

#[derive(Clone, Copy)]
struct TooltipLiveFileStat {
    checked_at: f64,
    size: u64,
}

fn resolve_tooltip_live_size(ui: &Ui, item: &FileEntry, ctx: &mut GridViewContext) -> u64 {
    if item.is_dir {
        return item.size;
    }

    let now = ui.input(|i| i.time);
    let cache_id = egui::Id::new("grid_tooltip_live_file_size").with(&item.path);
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

#[allow(clippy::too_many_arguments)]
pub(super) fn render_grid_item(
    ui: &mut Ui,
    index: usize,
    thumbnail_priority_index: usize,
    item: &FileEntry,
    rect: Rect,
    ctx: &mut GridViewContext,
    clicked_item: &mut Option<usize>,
    double_clicked_item: &mut Option<usize>,
    secondary_clicked_item: &mut Option<usize>,
    is_scrolling: bool,
    allow_thumbnail_requests: bool,
) {
    let response = ui.interact(rect, ui.id().with(index), Sense::click_and_drag());
    crate::ui::new_tab_request::item_middle_click(&response, item, ctx.is_recycle_bin_view);
    if response.clicked() {
        *clicked_item = Some(index);
    }
    if response.double_clicked() {
        *double_clicked_item = Some(index);
    }
    if response.secondary_clicked() {
        *secondary_clicked_item = Some(index);
    }
    let (press_origin, pointer_pos, primary_button_down) = ui.input(|i| {
        (
            i.pointer.press_origin(),
            i.pointer.hover_pos(),
            i.pointer.button_down(egui::PointerButton::Primary),
        )
    });
    let drag_candidate = crate::ui::views::common::should_start_item_drag(
        response.drag_started_by(egui::PointerButton::Primary),
        response.dragged_by(egui::PointerButton::Primary),
        primary_button_down,
        response.is_pointer_button_down_on() && primary_button_down,
        press_origin,
        pointer_pos,
    );
    let rectangle_select_active = ctx.rectangle_selection_state.is_some();
    if drag_candidate && !rectangle_select_active {
        if ctx.is_computer_view {
            *ctx.drag_started_item = Some(index);
        } else if let Some(origin) = ui.input(|input| input.pointer.press_origin()) {
            let content_rect = rect.shrink(3.0);
            if super::hit_testing::grid_item_content_contains(ui, item, content_rect, ctx, origin) {
                *ctx.drag_started_item = Some(index);
            } else {
                ctx.rectangle_selection_frame.request_start(origin);
            }
        } else {
            *ctx.drag_started_item = Some(index);
        }
    }
    let is_pointer_over = if let Some(pointer_pos) = ctx.external_drop_pointer_pos {
        rect.contains(pointer_pos)
    } else {
        response.contains_pointer() || response.hovered()
    };
    // During an internal drag, response.hovered() can stay locked to the
    // source widget; use its geometric hit test. External OLE drags use the
    // native cursor position because egui may not receive pointer moves.
    let drag_pointer_over = ctx
        .external_drop_pointer_pos
        .map(|pointer_pos| rect.contains(pointer_pos))
        .unwrap_or_else(|| response.contains_pointer());
    if drag_pointer_over && item.is_dir {
        *ctx.drag_hovered_item = Some(index);
    }

    let is_selected = ctx
        .rectangle_selection_state
        .map(|state| state.preview_contains(index))
        .unwrap_or_else(|| ctx.multi_selection.contains(&item.path));
    let is_renaming = ctx
        .renaming_state
        .as_ref()
        .is_some_and(|(path, _)| *path == item.path);
    let should_zoom = response.hovered()
        && !drag_candidate
        && !ctx.is_item_dragging
        && !rectangle_select_active
        && !is_scrolling
        && !is_renaming;
    let hover_progress = ui.ctx().animate_bool_with_time(
        response.id.with("grid_hover_zoom").with(&item.path),
        should_zoom,
        0.12,
    );
    let hover_scale = egui::lerp(1.0..=1.04, hover_progress);
    let allow_hover = matches!(ctx.last_input, crate::app::state::LastInput::Mouse);
    let is_hovered_visual = allow_hover && response.hovered() && !is_selected;
    let is_focused = ctx.selected_item == Some(index);

    let rounding = 4.0;
    let accent_color = crate::ui::theme::accent_color(ui.ctx());

    if is_selected {
        let stroke_width = if is_hovered_visual { 2.5 } else { 2.0 };
        ui.painter().rect_stroke(
            rect,
            rounding,
            egui::Stroke::new(stroke_width, accent_color),
            egui::StrokeKind::Inside,
        );
    } else if is_hovered_visual || is_focused {
        let hover_color = accent_color.gamma_multiply(0.35);
        ui.painter().rect_stroke(
            rect,
            rounding,
            egui::Stroke::new(1.0, hover_color),
            egui::StrokeKind::Inside,
        );
    }

    let pointer_over_drop_candidate = ctx.is_item_dragging && item.is_dir && is_pointer_over;
    let is_active_drop_target = ctx.is_item_dragging
        && item.is_dir
        && ctx
            .drag_target_folder
            .as_ref()
            .is_some_and(|target| *target == item.path);

    if pointer_over_drop_candidate || is_active_drop_target {
        let stroke_color = if is_active_drop_target {
            Color32::from_rgb(24, 122, 255)
        } else {
            accent_color.gamma_multiply(0.75)
        };
        ui.painter().rect_stroke(
            rect.shrink(1.0),
            rounding,
            egui::Stroke::new(2.0, stroke_color),
            egui::StrokeKind::Inside,
        );
    }

    if response.hovered() && !ctx.is_item_dragging && !rectangle_select_active {
        // Suppress tooltips while the context menu is open
        if !ctx.hover_preview || crate::ui::context_menu::should_suppress_tooltips(ui.ctx()) {
            let hover_id = response.id.with("grid_hover_start").with(&item.path);
            ui.ctx().data_mut(|d| d.remove::<f64>(hover_id));
        } else {
            let current_time = ui.input(|i| i.time);
            // PERF FIX: Scope hover timing by widget and path so dual-panel
            // duplicates do not reset each other, while navigation still resets
            // stale timers for reused item indices.
            let hover_id = response.id.with("grid_hover_start").with(&item.path);
            let hover_start_time = ui
                .ctx()
                .data_mut(|d| *d.get_temp_mut_or_insert_with(hover_id, || current_time));
            let hover_duration = (current_time - hover_start_time) as f32;

            if hover_duration < TOOLTIP_DELAY_SECS {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs_f32(
                        TOOLTIP_DELAY_SECS - hover_duration + 0.01,
                    ));
            }

            if hover_duration >= TOOLTIP_DELAY_SECS {
                if let Some(mouse_pos) = ui.input(|i| i.pointer.hover_pos()) {
                    let is_recycle = ctx.is_recycle_bin_view;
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
                                        crate::ui::components::item_slot::display_name_for_item(
                                            item,
                                        )
                                        .as_ref(),
                                    );
                                    if item.drive_info.is_some() {
                                        render_drive_tooltip(ui, item);
                                        return;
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
                                            &crate::infrastructure::windows::format_size(
                                                resolve_tooltip_live_size(ui, item, ctx),
                                            ),
                                        );
                                    }
                                    let (date_lbl, date_val) = if is_recycle {
                                        (
                                            t!("list_view.date_deleted").to_string(),
                                            if item.modified > 0 {
                                                crate::infrastructure::windows::format_date(
                                                    item.modified,
                                                )
                                            } else {
                                                item.deletion_date()
                                                    .map(crate::infrastructure::windows::format_metadata_date)
                                                    .unwrap_or_else(|| "-".to_string())
                                            },
                                        )
                                    } else {
                                        (
                                            t!("list_view.date_modified").to_string(),
                                            crate::infrastructure::windows::format_date(
                                                item.modified,
                                            ),
                                        )
                                    };
                                    crate::ui::views::file_tooltip::info_row(
                                        ui, &date_lbl, &date_val,
                                    );
                                    if !is_recycle {
                                        if let Some(created) = item.created {
                                            crate::ui::views::file_tooltip::info_row(
                                                ui,
                                                &t!("file_info.date_created"),
                                                &crate::infrastructure::windows::format_date(
                                                    created,
                                                ),
                                            );
                                        }
                                    }
                                    if let Some(tag_ids) =
                                        crate::domain::file_tag::tag_ids_for_path(
                                            ctx.tag_assignments,
                                            &item.path,
                                        )
                                    {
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
        }
    } else {
        let hover_id = response.id.with("grid_hover_start").with(&item.path);
        ui.ctx().data_mut(|d| d.remove::<f64>(hover_id));
    }

    let inner_rect = rect.shrink(3.0);
    let rename_name_rect = render_item_slot_for_grid(
        ui,
        inner_rect,
        index,
        thumbnail_priority_index,
        item,
        ctx,
        is_scrolling,
        allow_thumbnail_requests,
        hover_scale,
    );
    // Hover zoom can reach the inset border; paint it above the item content.
    crate::ui::clipboard_feedback::paint(ui, rect, &item.path);
    if !ctx.is_recycle_bin_view
        && !ctx.global_search_active
        && !is_renaming
        && (ctx.selected_item == Some(index) || response.clicked() || response.double_clicked())
    {
        if let Some(name_rect) = rename_name_rect {
            if crate::ui::components::inline_rename::selected_name_click_starts_rename(
                ui,
                ctx.rename_click_scope,
                &response,
                &item.path,
                name_rect,
                ctx.selected_item == Some(index) && ctx.multi_selection.len() <= 1,
            ) {
                ctx.rename_requested_item = Some(index);
            }
        }
    }
}

pub(super) fn render_section_header(ui: &mut Ui, title: &str) {
    ui.add_space(8.0);
    ui.label(
        egui::RichText::new(title)
            .size(13.0)
            .color(Color32::from_gray(120))
            .strong(),
    );
    ui.add_space(4.0);
}

#[allow(clippy::too_many_arguments)]
fn render_item_slot_for_grid(
    ui: &mut Ui,
    rect: Rect,
    idx: usize,
    thumbnail_priority_index: usize,
    item: &FileEntry,
    ctx: &mut GridViewContext,
    is_scrolling: bool,
    allow_thumbnail_requests: bool,
    hover_scale: f32,
) -> Option<Rect> {
    use crate::ui::components::item_slot::{render_item_slot, ItemSlotContext};

    let is_renaming = ctx
        .renaming_state
        .as_ref()
        .is_some_and(|(path, _)| *path == item.path);

    let mut renaming_text_clone = if is_renaming {
        ctx.renaming_state.as_ref().map(|(_, s)| s.clone())
    } else {
        None
    };

    let rename_name_rect = {
        let renaming_text = renaming_text_clone.as_mut();

        let mut item_slot_ctx = ItemSlotContext {
            item,
            idx,
            thumbnail_size: ctx.thumbnail_size,
            hover_scale,
            is_renaming,
            renaming_text,
            focus_rename: ctx.focus_rename,
            rename_name_rect: None,
            is_recycle_bin_view: ctx.is_recycle_bin_view,
            is_computer_view: ctx.is_computer_view,
            texture_cache: ctx.texture_cache,
            attempted_thumbnail_bucket: ctx.attempted_thumbnail_bucket,
            icon_loader: ctx.item_icon_loader,
            scanned_folders: ctx.scanned_folders,
            loading_set: ctx.loading_set,
            loading_icons: ctx.loading_icons,
            failed_icons: ctx.failed_icons,
            folder_preview_cache: ctx.folder_preview_cache,
            folder_preview_loading: ctx.folder_preview_loading,
            skip_folder_media_reads: ctx.skip_folder_media_reads,
            failed_thumbnails: ctx.failed_thumbnails,
            pending_upload_set: ctx.pending_upload_set,
            is_dense_mode: false,
            is_scrolling,
            low_res_thumbnails_while_scrolling: ctx.low_res_thumbnails_while_scrolling,
            low_res_folder_previews_while_scrolling: ctx.low_res_folder_previews_while_scrolling,
            allow_thumbnail_requests,
            thumbnail_requests_this_frame: &mut ctx.thumbnail_requests_this_frame,
            folder_preview_requests_this_frame: &mut ctx.folder_preview_requests_this_frame,
            item_tag_ids: crate::domain::file_tag::tag_ids_for_path(
                ctx.tag_assignments,
                &item.path,
            ),
            tag_definitions: ctx.tag_definitions,
        };

        struct SimpleOps<'a> {
            pending_ops: &'a mut PendingOperations,
            thumbnail_priority_index: usize,
        }

        impl<'a> crate::ui::components::item_slot::ItemSlotOperations for SimpleOps<'a> {
            fn request_thumbnail_load(
                &mut self,
                path: std::path::PathBuf,
                size: u32,
                directory_index: Option<usize>,
                modified: u64,
            ) {
                self.pending_ops.thumbnail_loads.push((
                    path,
                    size,
                    thumbnail_directory_index(directory_index, self.thumbnail_priority_index),
                    modified,
                ));
            }

            fn request_folder_scan(&mut self, path: std::path::PathBuf) {
                self.pending_ops.folder_scans.push(path);
            }
            fn request_folder_preview_load(&mut self, path: std::path::PathBuf, size_px: u32) {
                self.pending_ops.folder_preview_loads.push((path, size_px));
            }
            fn request_icon_load(&mut self, path: std::path::PathBuf) {
                self.pending_ops.icon_loads.push(path);
            }

            fn rename_item(&mut self, idx: usize) {
                self.pending_ops.renames.push(idx);
            }
        }

        let mut simple_ops = SimpleOps {
            pending_ops: ctx.pending_ops,
            thumbnail_priority_index,
        };

        if item.is_hidden {
            ui.scope(|ui| {
                ui.multiply_opacity(0.5);
                render_item_slot(ui, rect, &mut item_slot_ctx, &mut simple_ops);
            });
        } else {
            render_item_slot(ui, rect, &mut item_slot_ctx, &mut simple_ops);
        }
        item_slot_ctx.rename_name_rect
    };

    if let Some(new_text) = renaming_text_clone {
        if is_renaming {
            if let Some((_, ref mut text)) = ctx.renaming_state {
                *text = new_text;
            }
        }
    }
    rename_name_rect
}

fn thumbnail_directory_index(
    requested_index: Option<usize>,
    thumbnail_priority_index: usize,
) -> Option<usize> {
    requested_index.map(|_| thumbnail_priority_index)
}

fn get_file_type_string(item: &FileEntry) -> String {
    if let Some(label) = crate::domain::file_entry::archive_type_label(&item.name) {
        return label;
    }
    if item.is_dir {
        return rust_i18n::t!("file_types.folder").to_string();
    }

    if let Some(ext) = item.path.extension() {
        return rust_i18n::t!(
            "file_info.file_generic",
            ext = ext.to_string_lossy().to_uppercase()
        )
        .to_string();
    }

    rust_i18n::t!("file_info.file_unknown").to_string()
}

#[cfg(test)]
mod tests {
    use super::thumbnail_directory_index;

    #[test]
    fn thumbnail_requests_use_visual_priority_without_creating_missing_indices() {
        assert_eq!(thumbnail_directory_index(Some(42), 3), Some(3));
        assert_eq!(thumbnail_directory_index(None, 3), None);
    }
}
