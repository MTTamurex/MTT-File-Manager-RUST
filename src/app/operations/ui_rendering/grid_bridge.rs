//! Grid view bridge - connects App state to grid_view component
//!
//! This module provides a simplified bridge for rendering the grid view,
//! extracting the keyboard navigation logic to shared modules.

use eframe::egui;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::app::operations::navigation::{process_grid_keyboard_input, should_handle_navigation};
use crate::app::state::ImageViewerApp;
use crate::infrastructure::io_priority;
use crate::ui::views::rectangle_selection::{RectangleSelectionFrame, RectangleSelectionView};
use crate::ui::views::{grid_view, GridViewContext, GridViewOperations};

// Helper function equivalent to open_with_shell from ops
fn open_with_shell(app: &mut ImageViewerApp, path: &Path) {
    app.open_with_shell_guarded(path);
}

/// Action types for grid view operations
#[derive(Debug)]
pub enum GridAction {
    NavigateTo(String),
    OpenWithShell(PathBuf),
    RequestThumbnailLoad(PathBuf, u32, u64),
    RequestThumbnailLoadWithIndex(PathBuf, u32, usize, u64),
    RequestFolderScan(PathBuf),
    RequestFolderPreviewLoad(PathBuf, u32),
    RequestThumbnailPrefetch(PathBuf, u32, u64),
    RequestThumbnailPrefetchWithIndex(PathBuf, u32, usize, u64),
    RequestIconLoad(PathBuf),
    RenameWithShell(usize),
}

/// Operations handler for grid view
pub struct GridOps<'a> {
    pub actions: &'a mut Vec<GridAction>,
}

impl<'a> GridViewOperations for GridOps<'a> {
    fn navigate_to(&mut self, path: &str) {
        self.actions.push(GridAction::NavigateTo(path.to_string()));
    }

    fn open_with_shell(&mut self, path: &Path) {
        self.actions
            .push(GridAction::OpenWithShell(path.to_path_buf()));
    }

    fn request_thumbnail_load(&mut self, path: PathBuf, size: u32, modified: u64) {
        self.actions
            .push(GridAction::RequestThumbnailLoad(path, size, modified));
    }

    fn request_thumbnail_load_with_index(
        &mut self,
        path: PathBuf,
        size: u32,
        directory_index: usize,
        modified: u64,
    ) {
        self.actions.push(GridAction::RequestThumbnailLoadWithIndex(
            path,
            size,
            directory_index,
            modified,
        ));
    }

    fn request_folder_scan(&mut self, path: PathBuf) {
        self.actions.push(GridAction::RequestFolderScan(path));
    }
    fn request_folder_preview_load(&mut self, path: PathBuf, size_px: u32) {
        self.actions
            .push(GridAction::RequestFolderPreviewLoad(path, size_px));
    }

    fn request_thumbnail_prefetch(&mut self, path: PathBuf, size: u32, modified: u64) {
        self.actions
            .push(GridAction::RequestThumbnailPrefetch(path, size, modified));
    }

    fn request_thumbnail_prefetch_with_index(
        &mut self,
        path: PathBuf,
        size: u32,
        directory_index: usize,
        modified: u64,
    ) {
        self.actions
            .push(GridAction::RequestThumbnailPrefetchWithIndex(
                path,
                size,
                directory_index,
                modified,
            ));
    }

    fn request_icon_load(&mut self, path: PathBuf) {
        self.actions.push(GridAction::RequestIconLoad(path));
    }

    fn rename_with_shell(&mut self, idx: usize) {
        self.actions.push(GridAction::RenameWithShell(idx));
    }
}

impl ImageViewerApp {
    /// Render grid view with extracted navigation logic
    pub fn render_grid_view(&mut self, ui: &mut egui::Ui) {
        let t_total = Instant::now();
        // Calculate cols for keyboard navigation
        let padding = 8.0;
        let item_w = self.thumbnail_size;
        let item_h =
            self.thumbnail_size + crate::ui::fonts::layout::row_height(ui, 20.0, 11.0, 4.0);
        let cell_h = item_h + padding;
        let available_w = ui.available_width();
        let cols = ((available_w - padding) / (item_w + padding))
            .floor()
            .max(1.0) as usize;
        let collapsed_groups = self
            .collapsed_groups_by_context
            .get(&self.grouping_context_key())
            .cloned()
            .unwrap_or_default();

        // Keyboard navigation (ONLY when not renaming and media is NOT focused)
        if !self.suppress_file_panel_keyboard
            && !self.global_search.active
            && self.folder_export.is_none()
            && self.batch_rename_state.is_none()
            && !self.navigation_state.show_settings_window
            && self.rectangle_selection_state.is_none()
            && ui.input(|input| {
                [
                    egui::Key::ArrowUp,
                    egui::Key::ArrowDown,
                    egui::Key::ArrowLeft,
                    egui::Key::ArrowRight,
                    egui::Key::PageUp,
                    egui::Key::PageDown,
                    egui::Key::Enter,
                ]
                .into_iter()
                .any(|key| input.key_pressed(key))
            })
            && should_handle_navigation(
                ui,
                self.renaming_state.is_some(),
                self.is_media_keyboard_focused(),
            )
        {
            let visual_slots = crate::application::grouping::grid_visual_slots(
                &self.group_projection,
                Some(&collapsed_groups),
                self.items.len(),
                cols,
            );
            let current_index = self.selected_item.and_then(|selected| {
                visual_slots
                    .iter()
                    .position(|index| *index == Some(selected))
            });

            let nav_result = process_grid_keyboard_input(
                ui,
                current_index,
                visual_slots.len(),
                cols,
                cell_h,
                ui.available_height(),
                Some(
                    self.shortcuts
                        .get(crate::app::shortcuts::ShortcutAction::Properties),
                ),
            );

            let shift = ui.input(|i| i.modifiers.shift);
            let selected_is_visible = self
                .selected_item
                .is_some_and(|selected| visual_slots.contains(&Some(selected)));

            if let Some(new_idx) = nav_result.new_index {
                if let Some(clamped) = crate::application::grouping::resolve_visual_slot(
                    &visual_slots,
                    new_idx,
                    current_index,
                    cols,
                    ui.input(|input| input.key_pressed(egui::Key::ArrowRight)),
                ) {
                    if let Some(item) = self.items.get(clamped) {
                        // Clone path before any mutable borrows
                        let item_path = item.path.clone();

                        // UPDATED: Decoupled Focus (selected_item) from Selection (multi_selection)
                        let old_focus = self.selected_item;
                        self.selected_item = Some(clamped);
                        self.selected_file = Some(item.clone());
                        self.update_selected_thumbnail();
                        self.last_keyboard_nav = Instant::now();

                        if shift {
                            // Shift + Arrow/Page: Range selection
                            if self.selection_anchor.is_none() {
                                self.selection_anchor = old_focus;
                            }
                            if let Some(anchor) = self.selection_anchor {
                                for i in self.visible_group_range(anchor, clamped) {
                                    if let Some(it) = self.items.get(i) {
                                        self.multi_selection.insert(it.path.clone());
                                    }
                                }
                            }
                        } else {
                            // Navigation without shift: Single-item selection (clear + add focused item)
                            // This ensures the focused item shows the dark blue selection border
                            self.multi_selection.clear();
                            self.multi_selection.insert(item_path);
                            self.selection_anchor = Some(clamped);
                        }

                        // Trigger scroll normalization in the view
                        self.scroll_to_selected = true;

                        // Request visibility for the new selected index
                        self.scroll_request =
                            crate::app::state::ScrollRequest::EnsureVisible(clamped);

                        ui.ctx().request_repaint();
                    }
                }
            }

            // Enter to open (only when not renaming)
            if nav_result.enter_pressed && (selected_is_visible || self.multi_selection.len() > 1) {
                if self.suppress_next_enter_open {
                    self.suppress_next_enter_open = false;
                } else if !self.queue_selected_folders_open(ui.ctx()) {
                    if let Some(selected) = self.selected_file.as_ref() {
                        let selected_path = selected.path.clone();
                        if selected.is_dir {
                            let target = selected_path.to_string_lossy();
                            self.open_location_explicitly(target.as_ref());
                            return; // Exit early after navigation
                        } else {
                            open_with_shell(self, &selected_path);
                        }
                    }
                }
            } else if self.suppress_next_enter_open {
                self.suppress_next_enter_open = false;
            }
        }

        let t_after_nav = Instant::now();

        // Extract data to avoid multiple borrows
        let selected_item = self.selected_item;
        let group_projection = self.group_projection.clone();
        let selected_file = self.selected_file.clone();
        let thumbnail_size = self.thumbnail_size;
        let last_grid_cols = self.last_grid_cols;
        let renaming_state = self.renaming_state.clone();
        let focus_rename = self.focus_rename;
        let folder_icon_texture = self.cache_manager.folder_icon_texture.clone();
        let computer_icon =
            self.computer_icon_in(ui.ctx(), crate::domain::icon_area::IconArea::ListPlaces);

        let shared_visible_paths = if self.dual_panel_enabled {
            self.visible_grid_paths_snapshot()
        } else {
            None
        };

        // Create context with separate mutable references
        let scroll_to_selected = self.scroll_to_selected;
        let multi_selection = &self.multi_selection;

        // PERFORMANCE: Clear shared buffers before rendering (reuse, don't reallocate)
        self.pending_ops.clear();

        let skip_folder_media_reads = self.navigation_state.is_computer_view
            || crate::infrastructure::windows::is_windows_system_path(
                &self.navigation_state.current_path,
            );

        // Non-blocking in render loop: use cached profile only.
        // Unknown drives fall back to HDD behavior to avoid UI stalls.
        let is_ssd = io_priority::try_is_ssd(Path::new(&self.navigation_state.current_path))
            .unwrap_or(false);
        // Each extra row on a virtual drive is more file opens through its
        // user-mode filesystem, with no seek locality to gain.
        let is_virtual =
            io_priority::try_is_virtual(Path::new(&self.navigation_state.current_path))
                .unwrap_or(false);
        let prefetch_rows = if self.is_vulkan_backend() || is_ssd || is_virtual {
            1
        } else {
            3
        };
        let mut drag_started_item = None;
        let mut drag_hovered_item = None;
        let mut rectangle_selection_frame = RectangleSelectionFrame::default();
        let external_drop_pointer_pos = self
            .external_drop_active
            .then_some(self.external_drop_pointer_pos)
            .flatten()
            .or_else(|| {
                self.external_drop_active
                    .then(|| ui.input(|i| i.pointer.hover_pos()))
                    .flatten()
            });
        let external_drop_over_this_panel = external_drop_pointer_pos
            .is_some_and(|pos| self.external_drop_active && ui.max_rect().contains(pos));
        let rectangle_selection_state = self
            .rectangle_selection_state
            .as_ref()
            .filter(|state| state.view == RectangleSelectionView::Grid);
        let use_opengl_performance_policy = self.uses_opengl_specific_performance_policy();
        let scroll_interpolation_enabled = self.uses_scroll_interpolation();
        let low_res_thumbnails_while_scrolling = use_opengl_performance_policy;
        let low_res_folder_previews_while_scrolling =
            self.uses_conservative_folder_preview_policy();

        let mut ctx = GridViewContext {
            items: &self.items,
            group_projection: &group_projection,
            collapsed_groups: &collapsed_groups,
            selected_item,
            selected_file: selected_file.as_ref(),
            multi_selection,
            thumbnail_size,
            last_grid_cols,
            renaming_state,
            focus_rename,
            rename_click_scope: ui.id().with("main_panel_inline_rename"),
            rename_requested_item: None,
            scroll_to_selected,
            is_computer_view: self.navigation_state.is_computer_view,
            is_recycle_bin_view: self.navigation_state.is_recycle_bin_view,
            global_search_active: self.global_search.active,
            hover_preview: self.explorer_preferences.hover_preview,
            texture_cache: &mut self.cache_manager.texture_cache,
            attempted_thumbnail_bucket: &self.cache_manager.attempted_thumbnail_bucket,
            loading_set: &mut self.cache_manager.loading_set,
            thumbnail_queue: &self.thumbnail_queue,
            shared_visible_paths,
            loading_icons: &mut self.loading_icons,
            failed_icons: &self.failed_icons,
            scanned_folders: &mut self.scanned_folders,
            folder_icon_texture: folder_icon_texture.as_ref(),
            computer_icon: computer_icon.as_ref(),
            drive_icon_cache: &mut self.cache_manager.drive_icon_cache,
            item_icon_loader: &mut self.item_icon_loader,
            folder_preview_cache: &mut self.cache_manager.folder_preview_cache,
            folder_preview_loading: &mut self.cache_manager.folder_preview_loading,
            skip_folder_media_reads,
            pending_ops: &mut self.pending_ops,
            failed_thumbnails: &self.cache_manager.failed_thumbnails,
            scroll_offset_y: self.scroll_offset_y,
            mut_scroll_offset_y: &mut self.scroll_offset_y,
            last_input: self.last_input,
            scroll_predictor: &mut self.scroll_predictor,
            last_scroll_time: &mut self.last_scroll_time,
            last_scroll_offset: &mut self.last_scroll_offset,
            pending_upload_set: &mut self.cache_manager.pending_upload_set,
            prefetch_rows,
            visible_index_range: &mut self.visible_index_range,
            visible_group_paths: &mut self.visible_group_paths,
            is_item_dragging: self.is_item_dragging || external_drop_over_this_panel,
            drag_target_folder: self.drag_target_folder.clone(),
            external_drop_pointer_pos: external_drop_pointer_pos
                .filter(|_| self.external_drop_active),
            drag_started_item: &mut drag_started_item,
            drag_hovered_item: &mut drag_hovered_item,
            rectangle_selection_state,
            rectangle_selection_frame: &mut rectangle_selection_frame,
            live_file_size_cache: &mut self.live_file_size_cache,
            live_file_size_loading: &mut self.live_file_size_loading,
            live_file_size_req_sender: &self.live_file_size_req_sender,
            computer_local_indices: &self.navigation_state.computer_view_local_indices,
            computer_network_indices: &self.navigation_state.computer_view_network_indices,
            frame_time_peak_ms: self.frame_time_peak_ms,
            low_res_thumbnails_while_scrolling,
            use_opengl_performance_policy,
            scroll_interpolation_enabled,
            low_res_folder_previews_while_scrolling,
            thumbnail_requests_this_frame: 0,
            folder_preview_requests_this_frame: 0,
            generation: self.generation,
            tag_assignments: self.tag_assignments_normalized.as_ref(),
            tag_definitions: &self.tag_definitions,
        };

        // Use a different approach: collect actions in vectors
        let mut actions = Vec::new();

        let mut ops = GridOps {
            actions: &mut actions,
        };

        let t_after_prepare = Instant::now();

        let action = grid_view::render_grid_view(ui, &mut ctx, &mut ops);

        let t_after_core_render = Instant::now();

        // Update state from context
        let last_grid_cols = ctx.last_grid_cols;
        let renaming_state = ctx.renaming_state.take();
        drop(ctx);
        self.last_grid_cols = last_grid_cols;
        self.renaming_state = renaming_state;
        // Always consume focus_rename after one frame (cursor selection applied once)
        self.focus_rename = false;

        let file_panel_input_blocked = self.file_panel_input_blocked_by_drag_move_confirmation();
        if file_panel_input_blocked {
            self.cancel_rectangle_selection();
        } else {
            let suppress_rectangle_start = drag_started_item.is_some();
            self.handle_rectangle_selection_frame(
                ui,
                &rectangle_selection_frame,
                suppress_rectangle_start,
            );
        }

        // Process actions (blocked during renaming, except click on item itself)
        let is_renaming = self.renaming_state.is_some();
        let active_rename_path = self.renaming_state.as_ref().map(|(path, _)| path.clone());
        if !file_panel_input_blocked {
            match action {
                Some(grid_view::GridViewAction::StartRename(idx)) if !is_renaming => {
                    self.begin_rename_item(idx);
                }
                Some(grid_view::GridViewAction::Click(idx))
                    if !is_renaming
                        || self.items.get(idx).is_some_and(|item| {
                            active_rename_path
                                .as_ref()
                                .is_some_and(|path| item.path.as_path() != path.as_path())
                        }) =>
                {
                    if is_renaming {
                        self.rename_with_shell(idx);
                        self.pending_select_path = None;
                    }
                    if let Some(item) = self.items.get(idx) {
                        let ctrl = ui.input(|i| i.modifiers.ctrl);
                        let shift = ui.input(|i| i.modifiers.shift);

                        if ctrl {
                            // Ctrl + Click: Toggle and set focus/anchor
                            if self.multi_selection.contains(&item.path) {
                                self.multi_selection.remove(&item.path);
                            } else {
                                self.multi_selection.insert(item.path.clone());
                            }
                            self.selected_item = Some(idx);
                            self.selection_anchor = Some(idx);
                            self.selected_file = Some(item.clone());
                        } else if shift {
                            // Shift + Click: Range between anchor and click
                            if let Some(anchor) = self.selection_anchor {
                                for i in self.visible_group_range(anchor, idx) {
                                    if let Some(it) = self.items.get(i) {
                                        self.multi_selection.insert(it.path.clone());
                                    }
                                }
                                self.selected_item = Some(idx);
                                self.selected_file = Some(item.clone());
                            } else {
                                // Fallback
                                self.multi_selection.insert(item.path.clone());
                                self.selected_item = Some(idx);
                                self.selection_anchor = Some(idx);
                                self.selected_file = Some(item.clone());
                            }
                        } else {
                            // Simple Click: Reset selection and set focus/anchor
                            self.multi_selection.clear();
                            self.multi_selection.insert(item.path.clone());
                            self.selected_item = Some(idx);
                            self.selection_anchor = Some(idx);
                            self.selected_file = Some(item.clone());
                        }

                        self.update_selected_thumbnail();
                        ui.ctx().request_repaint();
                    }
                }
                Some(grid_view::GridViewAction::DoubleClick(idx)) if !is_renaming => {
                    let mut path_to_navigate = None;
                    if let Some(item) = self.items.get(idx) {
                        if item.is_dir {
                            if !self.navigation_state.is_recycle_bin_view {
                                path_to_navigate = Some(item.path.clone());
                            }
                        } else {
                            let path = item.path.clone();
                            let extension = path
                                .extension()
                                .and_then(|e| e.to_str())
                                .unwrap_or("")
                                .to_lowercase();
                            if extension == "iso" {
                                self.mount_and_navigate_iso(path);
                            } else {
                                open_with_shell(self, &path);
                            }
                        }
                    }

                    if let Some(path) = path_to_navigate {
                        if ui.input(|input| input.modifiers.ctrl) {
                            crate::ui::new_tab_request::queue(
                                ui.ctx(),
                                &path.to_string_lossy(),
                                true,
                            );
                        } else {
                            self.open_location_explicitly(&path.to_string_lossy());
                        }
                    }
                }
                Some(grid_view::GridViewAction::SecondaryClick(idx)) if !is_renaming => {
                    if let Some(item) = self.items.get(idx) {
                        // Update selection logic for right-click
                        if !self.multi_selection.contains(&item.path) {
                            self.multi_selection.clear();
                            self.multi_selection.insert(item.path.clone());
                            self.selected_item = Some(idx);
                            self.selected_file = Some(item.clone());
                        } else {
                            self.selected_item = Some(idx);
                            self.selected_file = Some(item.clone());
                        }

                        // Collect all selected paths
                        let selected_paths =
                            super::ordered_context_menu_paths(&item.path, &self.multi_selection);
                        let primary_is_directory = item.is_dir || item.drive_info.is_some();
                        let operation_directory =
                            PathBuf::from(&self.navigation_state.current_path);

                        // Use the new styled menu system
                        let pointer_pos = ui.ctx().pointer_latest_pos().unwrap_or(egui::Pos2::ZERO);
                        self.populate_context_menu(ui.ctx(), &selected_paths, false, Some(idx));
                        self.context_menu
                            .open(pointer_pos, Some(idx), selected_paths, false);
                        self.context_menu.primary_is_directory = Some(primary_is_directory);
                        self.context_menu.operation_directory = Some(operation_directory);
                        self.capture_context_menu_panel_origin();
                    }
                }
                Some(grid_view::GridViewAction::EmptyAreaSecondaryClick) if !is_renaming => {
                    let path = PathBuf::from(&self.navigation_state.current_path);
                    let pointer_pos = ui.ctx().pointer_latest_pos().unwrap_or(egui::Pos2::ZERO);
                    self.populate_context_menu(ui.ctx(), std::slice::from_ref(&path), true, None);
                    self.context_menu.open(pointer_pos, None, vec![path], true);
                    self.capture_context_menu_panel_origin();
                }
                Some(grid_view::GridViewAction::EmptyAreaClick) if !is_renaming => {
                    self.clear_file_view_selection();
                }
                Some(grid_view::GridViewAction::ToggleGroup(key)) if !is_renaming => {
                    self.toggle_group_collapsed(key);
                    ui.ctx().request_repaint();
                }
                _ => {}
            }
        }

        if !file_panel_input_blocked && !is_renaming && self.rectangle_selection_state.is_none() {
            if let Some(start_idx) = drag_started_item {
                self.begin_item_drag(start_idx);
            }

            if self.is_item_dragging {
                self.update_item_drag_target_from_hover(drag_hovered_item);
                // Cursor feedback and drag ghost are rendered in app_impl.rs
                // after all UI, so no widget can override the cursor.
                let (ctrl, shift, primary_released) = ui.input(|i| {
                    (
                        i.modifiers.ctrl,
                        i.modifiers.shift,
                        i.pointer.primary_released(),
                    )
                });

                // When the mouse is over the inactive panel (cross-panel drag),
                // defer to the inactive panel's bridge so drag_target_folder
                // is resolved from the inactive panel's items (subfolder support).
                if primary_released
                    && (self.drag_cross_panel_target.is_none()
                        || self.drag_drop_cross_panel_context)
                {
                    self.complete_item_drag(ctrl, shift);
                }
            } else if external_drop_over_this_panel {
                self.update_external_drop_hover(drag_hovered_item);
            }
        } else if self.is_item_dragging {
            self.cancel_item_drag();
        }

        let t_after_interactions = Instant::now();

        // PERFORMANCE: Collect folder scans for batching (single SQLite query + single filter_items)
        let mut folder_scan_paths: Vec<PathBuf> = Vec::new();

        // Execute collected actions
        for action in actions {
            match action {
                GridAction::NavigateTo(path) => self.activate_location(&path),
                GridAction::OpenWithShell(path) => open_with_shell(self, &path),
                GridAction::RequestThumbnailLoad(path, size, modified) => {
                    self.request_thumbnail_load_with_modified(path, size, modified)
                }
                GridAction::RequestThumbnailLoadWithIndex(path, size, index, modified) => {
                    self.request_thumbnail_load_with_index_and_modified(path, size, index, modified)
                }
                GridAction::RequestFolderScan(path) => folder_scan_paths.push(path),
                GridAction::RequestFolderPreviewLoad(path, size_px) => {
                    self.request_folder_preview_load_with_size(path, size_px)
                }
                GridAction::RequestThumbnailPrefetch(path, size, modified) => {
                    self.request_thumbnail_prefetch_with_index_and_modified(path, size, 0, modified)
                }
                GridAction::RequestThumbnailPrefetchWithIndex(path, size, index, modified) => self
                    .request_thumbnail_prefetch_with_index_and_modified(
                        path, size, index, modified,
                    ),
                GridAction::RequestIconLoad(path) => {
                    let _ =
                        self.request_icon_load(path, crate::domain::file_entry::IconSize::Jumbo);
                }
                GridAction::RenameWithShell(idx) => self.rename_with_shell(idx),
            }
        }

        // Flush batched folder scans (single SQLite query + single filter_items)
        if !folder_scan_paths.is_empty() {
            self.request_folder_scans_batch(folder_scan_paths);
        }

        // Reset scroll trigger after view has consumed it
        self.scroll_to_selected = false;

        let total_ms = t_total.elapsed().as_millis();
        if total_ms > 120 {
            log::warn!(
                "[PERF-CENTRAL-GRID] total={}ms nav={}ms prepare={}ms core_render={}ms interactions={}ms exec_actions={}ms items={} visible={:?} loading_icons={} pending_uploads={}",
                total_ms,
                t_after_nav.duration_since(t_total).as_millis(),
                t_after_prepare.duration_since(t_after_nav).as_millis(),
                t_after_core_render.duration_since(t_after_prepare).as_millis(),
                t_after_interactions.duration_since(t_after_core_render).as_millis(),
                t_total.elapsed().as_millis().saturating_sub(t_after_interactions.duration_since(t_total).as_millis()),
                self.items.len(),
                self.visible_index_range,
                self.loading_icons.len(),
                self.cache_manager.pending_upload_set.len(),
            );
        }
    }
}
