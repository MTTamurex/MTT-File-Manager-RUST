//! Item slot bridge - connects App state to item_slot component
//!
//! This module handles rendering individual item slots.

use eframe::egui;

use crate::app::state::ImageViewerApp;
use crate::ui::components::item_slot::{render_item_slot, ItemSlotContext, ItemSlotOperations};

impl ImageViewerApp {
    /// Render a single item slot (used for drag preview, etc.)
    pub fn render_item_slot(&mut self, ui: &mut egui::Ui, idx: usize) {
        if idx >= self.items.len() {
            return;
        }

        // Clone Arc to avoid borrowing self.items, allowing us to borrow the item
        // without a deep clone while still mutating self later
        let items_arc = self.items.clone();
        let item = &items_arc[idx];
        let is_renaming = self
            .renaming_state
            .as_ref()
            .is_some_and(|(path, _)| *path == item.path);

        // To avoid borrow conflicts, collect pending operations
        // and execute after rendering
        let mut pending_thumbnail_loads: Vec<(std::path::PathBuf, u32, Option<usize>, u64)> =
            Vec::new();
        let mut pending_folder_scans: Vec<std::path::PathBuf> = Vec::new();
        let mut pending_folder_preview_loads: Vec<(std::path::PathBuf, u32)> = Vec::new();
        let mut pending_icon_loads: Vec<std::path::PathBuf> = Vec::new();
        let mut pending_rename: Option<usize> = None;
        let mut thumbnail_requests_counter: usize = 0;
        let mut folder_preview_requests_counter: usize = 0;

        // Rename text needs to be handled separately
        let mut renaming_text_clone = if is_renaming {
            self.renaming_state.as_ref().map(|(_, s)| s.clone())
        } else {
            None
        };

        // Create context with mutable reference to the clone
        {
            let renaming_text = renaming_text_clone.as_mut();
            let skip_folder_media_reads = self.navigation_state.is_computer_view
                || crate::infrastructure::windows::is_windows_system_path(
                    &self.navigation_state.current_path,
                );

            let layout = crate::ui::components::item_slot::layout::GridLayout::new(
                ui,
                self.thumbnail_size,
                self.effective_grid_preferences(),
                self.navigation_state.is_computer_view,
            );
            let size_label = crate::ui::views::item_sizes::ItemSizes {
                folders: &self.folder_size_state,
                folder_requests: &mut Vec::new(),
                files: &mut self.live_file_size_cache,
                loading: &mut self.live_file_size_loading,
                sender: &self.live_file_size_req_sender,
            }
            .grid_label(item, layout.options, false);
            let mut ctx = ItemSlotContext {
                item,
                idx,
                layout,
                size_label: size_label.as_deref(),
                hover_scale: 1.0,
                is_renaming,
                renaming_text,
                focus_rename: self.focus_rename,
                rename_name_rect: None,
                is_recycle_bin_view: self.navigation_state.is_recycle_bin_view,
                is_computer_view: self.navigation_state.is_computer_view,
                texture_cache: &mut self.cache_manager.texture_cache,
                attempted_thumbnail_bucket: &self.cache_manager.attempted_thumbnail_bucket,
                icon_loader: &mut self.item_icon_loader,
                scanned_folders: &mut self.scanned_folders,
                loading_set: &mut self.cache_manager.loading_set,
                loading_icons: &mut self.loading_icons,
                failed_icons: &self.failed_icons,
                folder_preview_cache: &mut self.cache_manager.folder_preview_cache,
                folder_preview_loading: &mut self.cache_manager.folder_preview_loading,
                skip_folder_media_reads,
                failed_thumbnails: &self.cache_manager.failed_thumbnails,
                pending_upload_set: &mut self.cache_manager.pending_upload_set,
                is_dense_mode: false,
                is_scrolling: false,
                icon_for_tooltip: false,
                low_res_thumbnails_while_scrolling: false,
                low_res_folder_previews_while_scrolling: false,
                allow_thumbnail_requests: true,
                thumbnail_requests_this_frame: &mut thumbnail_requests_counter,
                folder_preview_requests_this_frame: &mut folder_preview_requests_counter,
                item_tag_ids: crate::domain::file_tag::tag_ids_for_path(
                    self.tag_assignments_normalized.as_ref(),
                    &item.path,
                ),
                tag_definitions: &self.tag_definitions,
                drawn: Default::default(),
            };

            // Create simple ops struct that collects operations
            struct SimpleOps<'a> {
                thumbnail_loads: &'a mut Vec<(std::path::PathBuf, u32, Option<usize>, u64)>,
                folder_scans: &'a mut Vec<std::path::PathBuf>,
                folder_preview_loads: &'a mut Vec<(std::path::PathBuf, u32)>,
                icon_loads: &'a mut Vec<std::path::PathBuf>,
                pending_rename: &'a mut Option<usize>,
            }

            impl<'a> ItemSlotOperations for SimpleOps<'a> {
                fn request_thumbnail_load(
                    &mut self,
                    path: std::path::PathBuf,
                    size: u32,
                    directory_index: Option<usize>,
                    modified: u64,
                ) {
                    self.thumbnail_loads
                        .push((path, size, directory_index, modified));
                }

                fn request_folder_scan(&mut self, path: std::path::PathBuf) {
                    self.folder_scans.push(path);
                }

                fn request_folder_preview_load(&mut self, path: std::path::PathBuf, size_px: u32) {
                    self.folder_preview_loads.push((path, size_px));
                }

                fn request_icon_load(&mut self, path: std::path::PathBuf) {
                    self.icon_loads.push(path);
                }

                fn rename_item(&mut self, idx: usize) {
                    *self.pending_rename = Some(idx);
                }
            }

            let mut ops = SimpleOps {
                thumbnail_loads: &mut pending_thumbnail_loads,
                folder_scans: &mut pending_folder_scans,
                folder_preview_loads: &mut pending_folder_preview_loads,
                icon_loads: &mut pending_icon_loads,
                pending_rename: &mut pending_rename,
            };

            let rect =
                layout.content_rect(egui::Rect::from_min_size(ui.cursor().min, layout.item_size));
            render_item_slot(ui, rect, &mut ctx, &mut ops);
        }

        // Apply changes after render
        if let Some(new_text) = renaming_text_clone {
            if is_renaming {
                if let Some((_, ref mut text)) = self.renaming_state {
                    *text = new_text;
                }
            }
        }

        // Execute pending operations
        for (path, size, index, modified) in pending_thumbnail_loads {
            if let Some(index) = index {
                self.request_thumbnail_load_with_index_and_modified(path, size, index, modified);
            } else {
                self.request_thumbnail_load_with_modified(path, size, modified);
            }
        }

        if !pending_folder_scans.is_empty() {
            self.request_folder_scans_batch(pending_folder_scans);
        }

        for (path, size_px) in pending_folder_preview_loads {
            self.request_folder_preview_load_with_size(path, size_px);
        }

        for path in pending_icon_loads {
            let _ = self.request_icon_load(path, crate::domain::file_entry::IconSize::Jumbo);
        }

        if let Some(rename_idx) = pending_rename {
            self.rename_with_shell(rename_idx);
        }

        // Reset focus flag after first use
        if self.focus_rename {
            self.focus_rename = false;
        }
    }
}
