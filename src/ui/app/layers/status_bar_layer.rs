use crate::app::ImageViewerApp;
use eframe::egui;
use rust_i18n::t;

pub(crate) fn render_status_bar_layer(app: &mut ImageViewerApp, root_ui: &mut egui::Ui) {
    let ctx = root_ui.ctx().clone();
    // Detect bulk scan completion using bulk-specific counters instead of the shared queue.
    let is_scanning = app
        .bulk_thumbnail_scanning
        .load(std::sync::atomic::Ordering::Relaxed);
    let bulk_total = app
        .bulk_thumbnail_total
        .load(std::sync::atomic::Ordering::Relaxed);
    let bulk_completed = app
        .bulk_thumbnail_completed
        .load(std::sync::atomic::Ordering::Relaxed);
    let active_bulk_session = app
        .bulk_thumbnail_session
        .load(std::sync::atomic::Ordering::Relaxed);
    let bulk_progress_active = app
        .bulk_thumbnail_progress
        .lock()
        .ok()
        .and_then(|guard| {
            guard
                .as_ref()
                .map(|progress| progress.session == active_bulk_session)
        })
        .unwrap_or(false);
    let bulk_active =
        is_scanning || (bulk_progress_active && bulk_total > 0 && bulk_completed < bulk_total);

    if app.bulk_thumbnail_was_scanning
        && !is_scanning
        && bulk_progress_active
        && bulk_total > 0
        && bulk_completed >= bulk_total
    {
        app.notifications.push(
            crate::application::AppNotification::success(
                t!("status_bar.bulk_thumbnails_complete", count = bulk_total).to_string(),
            )
            .with_duration(std::time::Duration::from_secs(6)),
        );
        app.bulk_thumbnail_total
            .store(0, std::sync::atomic::Ordering::Relaxed);
        app.bulk_thumbnail_completed
            .store(0, std::sync::atomic::Ordering::Relaxed);
        crate::workers::thumbnail::clear_bulk_thumbnail_progress(&app.bulk_thumbnail_progress);
        app.bulk_thumbnail_was_scanning = false;
    } else if app.bulk_thumbnail_was_scanning
        && !is_scanning
        && (!bulk_progress_active || bulk_total == 0)
    {
        app.bulk_thumbnail_total
            .store(0, std::sync::atomic::Ordering::Relaxed);
        app.bulk_thumbnail_completed
            .store(0, std::sync::atomic::Ordering::Relaxed);
        crate::workers::thumbnail::clear_bulk_thumbnail_progress(&app.bulk_thumbnail_progress);
        app.bulk_thumbnail_was_scanning = false;
    } else {
        app.bulk_thumbnail_was_scanning = bulk_active;
    }

    if bulk_active || is_scanning {
        ctx.request_repaint(); // Keep UI refreshing while processing
    }

    let copy_indicator = app
        .file_operation_state
        .copy_panel
        .minimized
        .then(|| {
            crate::ui::components::copy_progress_panel::indicator::CopyIndicator::from_runtime(
                &app.file_operation_state.copy_runtime,
            )
        })
        .flatten();
    let indicator_width = copy_indicator
        .as_ref()
        .map(|indicator| indicator.width(root_ui))
        .unwrap_or(0.0);
    // Hidden while thumbnails are switched off: nothing would use them.
    let show_bulk_button = !app.navigation_state.is_computer_view
        && crate::ui::media_previews::thumbnails_enabled(&ctx);
    let compact_width = crate::ui::components::status_bar_size_controls::compact_width(root_ui);
    let controls_width =
        crate::ui::components::status_bar_size_controls::reserved_width(show_bulk_button);
    // On narrow windows, put the badge on its own footer row rather than
    // squeezing or covering the existing selection/size controls.
    let indicator_below = copy_indicator.is_some()
        && root_ui.available_width() - controls_width - indicator_width < compact_width;
    let reserved_width = if indicator_below {
        0.0
    } else {
        indicator_width
    };
    let compact_status_layout =
        root_ui.available_width() - controls_width - reserved_width < compact_width;
    let status_height = crate::ui::fonts::layout::row_height(root_ui, 24.0, 14.0, 4.0);
    egui::Panel::bottom("status_bar")
        .exact_size(
            (if compact_status_layout {
                status_height * 2.0
            } else {
                status_height
            }) + if indicator_below { status_height } else { 0.0 },
        )
        .frame(
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(8, 0))
                .fill(crate::ui::theme::effects::bar(
                    root_ui.ctx(),
                    root_ui.visuals().panel_fill,
                )),
        )
        .show(root_ui, |ui| {
            use crate::ui::components::shelf_dock::{self, ShelfAction};
            use crate::ui::status_bar::{render_status_bar, StatusBarAction};
            let full_rect = ui.max_rect();
            let slots = crate::ui::components::status_bar_size_controls::rects(
                full_rect,
                status_height,
                show_bulk_button,
            );
            let (status_rect, indicator_rect) =
                crate::ui::components::copy_progress_panel::indicator::rects(
                    slots.content,
                    indicator_width,
                    status_height,
                    indicator_below,
                );
            let mut status_ui = ui.new_child(egui::UiBuilder::new().max_rect(status_rect));
            if copy_indicator.is_some() {
                status_ui.set_clip_rect(status_rect.intersect(ui.clip_rect()));
            }
            if let Some(summary) = &copy_indicator {
                let mut indicator_ui =
                    ui.new_child(egui::UiBuilder::new().max_rect(indicator_rect).layout(
                        egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
                    ));
                crate::ui::components::copy_progress_panel::indicator::render(
                    &mut indicator_ui,
                    summary,
                    &mut app.file_operation_state.copy_panel,
                );
            }
            let video_preview_active = app
                .media_preview
                .as_ref()
                .map(|preview| {
                    preview.is_video() && preview.is_player_visible() && preview.is_visible()
                })
                .unwrap_or(false);
            let active_tag_filter_name = app
                .active_tag_filter
                .filter(|_| {
                    !app.navigation_state.is_computer_view
                        && !app.navigation_state.is_recycle_bin_view
                })
                .and_then(|id| app.tag_definitions.get(&id).map(|tag| tag.name.clone()));
            let previous_scale = app.interface_scale;
            let mut controls_ui = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("status_size_controls")
                    .max_rect(slots.size_controls),
            );
            crate::ui::components::status_bar_size_controls::render(
                &mut controls_ui,
                app.view_mode,
                &mut app.thumbnail_size,
                &mut app.interface_scale,
            );
            let bulk_clicked = slots.bulk_button.is_some_and(|slot| {
                // Centred in its slot, like the selection buttons in theirs,
                // so the rule between them has equal space on each side.
                let width = crate::ui::status_bar::BULK_BUTTON_WIDTH;
                let rect = egui::Rect::from_center_size(
                    slot.center(),
                    egui::vec2(width.min(slot.width()), slot.height()),
                );
                let mut bulk_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt("status_bulk_thumbnails")
                        .max_rect(rect)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                crate::ui::status_bar::render_bulk_thumbnail_button(
                    &mut bulk_ui,
                    &mut app.svg_icon_manager,
                    bulk_active || is_scanning,
                )
            });
            // Selection buttons, left of a rule before the buttons at the edge.
            let rule = slots.selection.y_range().shrink(5.0);
            ui.painter().vline(
                slots.separator_x,
                rule,
                ui.visuals().widgets.noninteractive.bg_stroke,
            );
            let selection_action = crate::ui::components::selection_controls::render(
                ui,
                slots.selection,
                &mut app.svg_icon_manager,
                app.items.len(),
                app.selected_item.is_some()
                    || app.selected_file.is_some()
                    || !app.multi_selection.is_empty(),
                &app.shortcuts,
            );
            let shelf = shelf_dock::status_button::ShelfButton {
                count: app.shelf.len(),
                open: app.shelf.open,
                dragging_in: app.is_item_dragging
                    && app.item_drag_origin != crate::app::drag_drop_state::ItemDragOrigin::Shelf,
            };
            let search_truncated = app.search_view_truncated();
            let (mut action, shelf_response) = render_status_bar(
                &mut status_ui,
                &mut app.svg_icon_manager,
                &mut app.is_loading_folder,
                app.total_items,
                shelf,
                app.navigation_state.is_computer_view,
                app.navigation_state.is_recycle_bin_view,
                &mut app.show_hidden_files,
                video_preview_active,
                active_tag_filter_name.as_deref(),
                search_truncated,
                compact_status_layout,
                &app.shortcuts,
            );
            if bulk_clicked {
                action = StatusBarAction::BulkThumbnailScan;
            }
            {
                use crate::ui::components::selection_controls::SelectionControlAction;
                match selection_action {
                    Some(SelectionControlAction::SelectAll) => action = StatusBarAction::SelectAll,
                    Some(SelectionControlAction::Clear) => action = StatusBarAction::ClearSelection,
                    Some(SelectionControlAction::Invert) => {
                        action = StatusBarAction::InvertSelection
                    }
                    None => {}
                }
            }
            if app.interface_scale != previous_scale {
                crate::ui::interface_scale::apply(&ctx, app.interface_scale);
                app.save_preferences();
            }
            match action {
                StatusBarAction::OpenSettings => {
                    app.open_settings(crate::app::navigation_state::SettingsSection::General);
                }
                StatusBarAction::OpenCommandPalette => {
                    if !app.command_palette.active
                        && !app.command_palette_blocked()
                        && !crate::app::operations::tabs::transfer_pending(&ctx)
                    {
                        // The clicked button holds focus; let the palette surrender it on close.
                        app.open_command_palette(None);
                        ctx.request_repaint();
                    }
                }
                StatusBarAction::BulkThumbnailScan => app.start_bulk_thumbnail_scan(),
                StatusBarAction::ShowHiddenChanged => app.apply_show_hidden_change(),
                StatusBarAction::ClearTagFilter => app.set_tag_filter(None),
                StatusBarAction::SelectAll => {
                    app.select_all_current_items();
                }
                StatusBarAction::ClearSelection => app.clear_file_view_selection(),
                StatusBarAction::InvertSelection => {
                    app.invert_current_items_selection();
                }
                StatusBarAction::ToggleShelf => shelf_dock::apply(app, ShelfAction::ToggleOpen),
                StatusBarAction::DropOnShelf => shelf_dock::apply(app, ShelfAction::AddDragged),
                StatusBarAction::None => {
                    if let Some(command) =
                        shelf.context_menu(&shelf_response, || app.shelf_destination().is_some())
                    {
                        shelf_dock::apply(app, command);
                    }
                }
            }
        });
}
