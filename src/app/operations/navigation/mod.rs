//! Navigation: navigate_to, go_back, go_forward, go_up
//!
//! This module handles history based navigation and switching to special views.

mod folder_timestamps;
pub mod keyboard;
mod listing;
mod path_normalization;
pub mod selection;

use crate::app::state::ImageViewerApp;
use crate::domain::file_entry::ViewMode;
use crate::domain::special_paths::{
    is_virtual_path, tag_id_from_view_path, COMPUTER_VIEW_ID, RECYCLE_BIN_VIEW_ID,
};
use std::path::{Path, PathBuf};

impl ImageViewerApp {
    fn request_list_column_autofit(&mut self) {
        if self.view_mode == ViewMode::List {
            self.pending_list_column_autofit = true;
        }
    }

    fn remember_current_folder_timestamp_hints(&mut self) {
        if let Some((path, modified)) = self.current_folder_modified_hint.as_ref() {
            if *modified > 0 {
                self.folder_modified_hints.put(path.clone(), *modified);
            }
        }
        if let Some((path, created)) = self.current_folder_created_hint.as_ref() {
            if *created > 0 {
                self.folder_created_hints.put(path.clone(), *created);
            }
        }
    }

    pub(crate) fn resolve_destination_folder_modified_hint(
        &self,
        destination_path: &Path,
    ) -> Option<(PathBuf, u64)> {
        folder_timestamps::resolve_modified_hint(
            destination_path,
            &self.items,
            self.selected_file.as_ref(),
            self.current_folder_modified_hint.as_ref(),
            self.folder_modified_hints.peek(destination_path).copied(),
        )
    }

    pub(crate) fn resolve_destination_folder_created_hint(
        &self,
        destination_path: &Path,
    ) -> Option<(PathBuf, u64)> {
        folder_timestamps::resolve_created_hint(
            destination_path,
            &self.items,
            self.selected_file.as_ref(),
            self.current_folder_created_hint.as_ref(),
            self.folder_created_hints.peek(destination_path).copied(),
        )
    }

    /// Queue missing metadata without blocking navigation or duplicating reads.
    pub(crate) fn spawn_folder_meta_resolve_if_needed(&mut self, dest_path: &Path, path_str: &str) {
        // Pinned tabs and shell requests can change the initial folder. Let
        // start_initial_folder queue its dates without probing the drive here.
        if self.startup_tick == 0 {
            return;
        }
        if !folder_timestamps::needs_resolution(
            dest_path,
            self.current_folder_modified_hint.as_ref(),
            self.current_folder_created_hint.as_ref(),
        ) || is_virtual_path(path_str)
        {
            return;
        }
        self.queue_folder_timestamp_refresh(
            dest_path,
            crate::app::folder_timestamp_state::RefreshReason::Missing,
        );
    }

    pub(in crate::app) fn launch_drive_unlock(path: &Path) {
        use crate::infrastructure::windows::{bitlocker, drives};
        if let Some(root) = drives::normalize_drive_root_path(path) {
            if let Err(error) = bitlocker::unlock_drive(&root) {
                log::warn!("[BITLOCKER] Failed to launch unlock wizard: {error}");
            }
        }
    }

    pub fn navigate_to(&mut self, path: &str) {
        self.navigate_to_impl(path, true);
    }

    fn navigate_to_impl(&mut self, path: &str, protect_pin: bool) {
        let mut diagnostic_stage =
            crate::infrastructure::diagnostic_logger::navigation_trace::Stage::new(
                "navigation_resolve",
            );
        let path = path_normalization::normalize_navigation_path(path);
        let destination = self.resolve_network_location_path(Path::new(&path));
        let normalized_path =
            path_normalization::normalize_navigation_path(&destination.to_string_lossy());

        // If we're already at this path, do nothing
        if self.navigation_state.current_path == normalized_path {
            // Re-clicking a locked drive (e.g. after cancelling the password
            // prompt) opens the unlock dialog again, like Explorer does.
            let locked = self.folder_load_error.as_ref().is_some_and(|error| {
                error.kind == crate::app::state::FolderLoadErrorKind::LockedVolume
            });
            if locked {
                Self::launch_drive_unlock(Path::new(&normalized_path));
            }
            return;
        }
        if protect_pin && self.redirect_pinned_navigation(&normalized_path) {
            return;
        }

        if let Some(tag_id) = tag_id_from_view_path(&normalized_path) {
            self.set_tag_filter(Some(tag_id));
            return;
        }

        if self.active_tag_filter.take().is_some() && !self.in_inactive_panel_context {
            self.save_preferences();
        }

        diagnostic_stage.lap("navigation_timestamp_hints");
        self.remember_current_folder_timestamp_hints();

        // Keep the folder "Data modificada" visible in preview panel after entering a folder.
        // Reuse the timestamp already present in current list/selection instead of doing
        // blocking filesystem metadata calls in the render loop.
        let destination_path = PathBuf::from(&normalized_path);
        self.current_folder_modified_hint =
            self.resolve_destination_folder_modified_hint(&destination_path);
        self.current_folder_created_hint =
            self.resolve_destination_folder_created_hint(&destination_path);

        // Fallback for pinned sidebar shortcuts pointing to never-visited folders:
        // resolve_destination_folder_modified_hint only knows about folders already seen
        // in the current session. When clicking a pinned shortcut for the first time,
        // no hint exists → modified = 0 → "Desconhecido" in the preview panel.
        //
        // Spawn a background thread to read metadata without blocking the UI thread.
        // On a sleeping HDD this avoids a 500-2000ms stall (spin-up).
        self.spawn_folder_meta_resolve_if_needed(&destination_path, &normalized_path);
        diagnostic_stage.lap("navigation_history");

        // Clear loaded_path to allow reload if navigating to same path (for consistency)
        self.loaded_path.clear();

        // Add new path to history
        self.navigation_state
            .navigation
            .navigate_to(normalized_path.clone());

        self.pending_unlock_prompt =
            crate::infrastructure::windows::drives::is_drive_root_path(&destination_path)
                .then(|| destination_path.clone());

        self.navigation_state.current_path = normalized_path.clone();
        self.navigation_state.path_input = normalized_path.clone();
        self.navigation_state.is_computer_view = false;
        self.navigation_state.is_recycle_bin_view = false; // Reset when navigating to any folder

        // Restore normal folder sort mode
        self.sort_mode = self.sort_mode_normal;

        diagnostic_stage.lap("navigation_reset_selection");
        self.reset_selection_and_search();

        // Apply folder lock if this folder has locked preferences
        diagnostic_stage.lap("navigation_folder_lock");
        self.apply_folder_settings_for_navigation();
        self.request_list_column_autofit();

        // The app has one watcher owned by the active panel.
        if !self.in_inactive_panel_context {
            diagnostic_stage.lap("navigation_watcher");
            self.watch_current_folder();
        }
        diagnostic_stage.lap("navigation_clear_old_items");

        // Clear old items immediately for path-change navigation.
        // Prevents stale items from the previous folder flashing on screen
        // while the new folder loads (especially noticeable for archives
        // like ZIP/RAR which take longer to enumerate via Shell API).
        // Watcher-triggered reloads (same path) don't go through navigate_to()
        // so they still benefit from stale-while-revalidate in load_folder.
        self.clear_listing_for_navigation();

        // Cancel pending batch folder-size calculations for the old folder.
        self.folder_size_state.cancel_batch();

        // Discard pending mtime rechecks for the old folder's subfolders.
        self.pending_folder_mtime_recheck.clear();

        if self.in_inactive_panel_context {
            diagnostic_stage.lap("navigation_load_inactive");
            self.load_folder_for_inactive();
        } else {
            // Sync after clearing stale lists to avoid heavy cloning on navigation.
            diagnostic_stage.lap("navigation_sync_tab");
            self.sync_to_tab();
            diagnostic_stage.lap("navigation_load_folder");
            self.load_folder(false);
        }
        self.auto_reveal_active_tab();
    }

    /// Removes deleted filesystem paths from every open navigation timeline.
    /// Returns whether the active panel's current history entry was removed so
    /// callers handling a vanished current folder can redirect it safely.
    pub(in crate::app::operations) fn remove_deleted_paths_from_navigation_history(
        &mut self,
        deleted_paths: &[PathBuf],
    ) -> bool {
        let active_current_removed = self
            .navigation_state
            .navigation
            .remove_paths_under(deleted_paths);

        self.tab_manager
            .remove_deleted_paths_from_histories(deleted_paths);

        for tab in &mut self.tab_manager.tabs {
            if let Some(snapshot) = tab.dual_panel_inactive_state.as_mut() {
                if snapshot.navigation.remove_paths_under(deleted_paths) {
                    snapshot.redirect_to_history_current();
                }
            }
        }

        if let Some(snapshot) = self.dual_panel_inactive_state.as_mut() {
            if snapshot.navigation.remove_paths_under(deleted_paths) {
                snapshot.redirect_to_history_current();
            }
        }

        self.sync_thumbnail_generation_gate();

        active_current_removed
    }

    pub fn go_back(&mut self) {
        if self.active_path_is_pinned() {
            return;
        }
        if let Some(path) = self.navigation_state.navigation.go_back().cloned() {
            self.remember_current_folder_timestamp_hints();

            // Cancel pending batch folder-size calculations for the old folder.
            self.folder_size_state.cancel_batch();

            // Save current path before going back (to invalidate the preview)
            let previous_path = std::path::PathBuf::from(&self.navigation_state.current_path);

            if path == COMPUTER_VIEW_ID {
                if self.active_tag_filter.take().is_some() {
                    self.save_preferences();
                }
                // Invalidate preview of the folder we were in
                self.cache_manager.invalidate_folder_preview(&previous_path);

                // SYNC TAB STATE
                self.sync_to_tab();

                self.reset_selection_and_search();
                self.setup_computer_view();
            } else if path == RECYCLE_BIN_VIEW_ID {
                if self.active_tag_filter.take().is_some() {
                    self.save_preferences();
                }
                // Invalidate preview of the folder we were in
                self.cache_manager.invalidate_folder_preview(&previous_path);

                self.reset_selection_and_search();
                self.setup_recycle_bin_view();
            } else if let Some(tag_id) = tag_id_from_view_path(&path) {
                self.reset_selection_and_search();
                self.setup_tag_view(tag_id);
                self.sync_to_tab();
            } else {
                if self.active_tag_filter.take().is_some() {
                    self.save_preferences();
                }
                let new_path = std::path::PathBuf::from(&path);
                self.current_folder_modified_hint =
                    self.resolve_destination_folder_modified_hint(&new_path);
                self.current_folder_created_hint =
                    self.resolve_destination_folder_created_hint(&new_path);
                self.spawn_folder_meta_resolve_if_needed(&new_path, &path);

                // If we were in a subfolder of the destination, invalidate that subfolder's preview
                if previous_path.starts_with(&new_path) && previous_path != new_path {
                    self.cache_manager.invalidate_folder_preview(&previous_path);
                }

                self.navigation_state.current_path = path.clone();
                self.loaded_path.clear(); // Clear to allow reload
                self.navigation_state.path_input = self.navigation_state.current_path.clone();
                self.navigation_state.is_computer_view = false;
                self.navigation_state.is_recycle_bin_view = false;

                // Restore normal folder sort mode
                self.sort_mode = self.sort_mode_normal;

                self.reset_selection_and_search();
                self.apply_folder_settings_for_navigation();
                self.request_list_column_autofit();
                self.watch_current_folder(); // Update the watcher

                // Clear stale items (see navigate_to comment)
                self.clear_listing_for_navigation();

                // SYNC TAB STATE after clearing stale lists to avoid heavy cloning on navigation.
                self.sync_to_tab();

                self.load_folder(false);
            }
        }
        self.auto_reveal_active_tab();
    }

    /// Moves forward in history
    pub fn go_forward(&mut self) {
        if self.active_path_is_pinned() {
            return;
        }
        if let Some(path) = self.navigation_state.navigation.go_forward().cloned() {
            self.remember_current_folder_timestamp_hints();

            // Cancel pending batch folder-size calculations for the old folder.
            self.folder_size_state.cancel_batch();

            // Save current path before going forward (to invalidate the preview)
            let previous_path = std::path::PathBuf::from(&self.navigation_state.current_path);

            if path == COMPUTER_VIEW_ID {
                if self.active_tag_filter.take().is_some() {
                    self.save_preferences();
                }
                // Invalidate preview of the folder we were in
                self.cache_manager.invalidate_folder_preview(&previous_path);

                // SYNC TAB STATE
                self.sync_to_tab();

                self.reset_selection_and_search();
                self.setup_computer_view();
            } else if path == RECYCLE_BIN_VIEW_ID {
                if self.active_tag_filter.take().is_some() {
                    self.save_preferences();
                }
                // Invalidate preview of the folder we were in
                self.cache_manager.invalidate_folder_preview(&previous_path);

                self.reset_selection_and_search();
                self.setup_recycle_bin_view();
            } else if let Some(tag_id) = tag_id_from_view_path(&path) {
                self.reset_selection_and_search();
                self.setup_tag_view(tag_id);
                self.sync_to_tab();
            } else {
                if self.active_tag_filter.take().is_some() {
                    self.save_preferences();
                }
                let new_path = std::path::PathBuf::from(&path);
                self.current_folder_modified_hint =
                    self.resolve_destination_folder_modified_hint(&new_path);
                self.current_folder_created_hint =
                    self.resolve_destination_folder_created_hint(&new_path);
                self.spawn_folder_meta_resolve_if_needed(&new_path, &path);

                // If we were in a subfolder of the destination, invalidate that subfolder's preview
                if previous_path.starts_with(&new_path) && previous_path != new_path {
                    self.cache_manager.invalidate_folder_preview(&previous_path);
                }

                self.navigation_state.current_path = path.clone();
                self.loaded_path.clear(); // Clear to allow reload
                self.navigation_state.path_input = self.navigation_state.current_path.clone();
                self.navigation_state.is_computer_view = false;
                self.navigation_state.is_recycle_bin_view = false;

                // Restore normal folder sort mode
                self.sort_mode = self.sort_mode_normal;

                self.reset_selection_and_search();
                self.apply_folder_settings_for_navigation();
                self.request_list_column_autofit();
                self.watch_current_folder();

                // Clear stale items (see navigate_to comment)
                self.clear_listing_for_navigation();

                // SYNC TAB STATE after clearing stale lists to avoid heavy cloning on navigation.
                self.sync_to_tab();

                self.load_folder(false);
            }
        }
        self.auto_reveal_active_tab();
    }

    /// Navigates to the "This PC" view (adding to history)
    pub fn navigate_to_computer(&mut self) {
        self.navigate_to_computer_impl(true);
    }

    fn navigate_to_computer_impl(&mut self, protect_pin: bool) {
        if self.navigation_state.is_computer_view {
            return;
        }
        if protect_pin && self.redirect_pinned_navigation(COMPUTER_VIEW_ID) {
            return;
        }

        if self.active_tag_filter.take().is_some() {
            self.save_preferences();
        }

        // Cancel pending batch folder-size calculations.
        self.folder_size_state.cancel_batch();

        self.navigation_state
            .navigation
            .navigate_to(COMPUTER_VIEW_ID.to_string());
        // self.sync_to_tab(); // setup_computer_view calls sync_from_tab?? no, we sync afterward

        self.reset_selection_and_search();
        self.watch_current_folder();
        self.setup_computer_view();
        self.sync_to_tab();
    }

    pub fn navigate_to_recycle_bin(&mut self) {
        if self.navigation_state.is_recycle_bin_view {
            return;
        }
        if self.redirect_pinned_navigation(RECYCLE_BIN_VIEW_ID) {
            return;
        }

        if self.active_tag_filter.take().is_some() {
            self.save_preferences();
        }

        // Cancel pending batch folder-size calculations.
        self.folder_size_state.cancel_batch();

        self.navigation_state
            .navigation
            .navigate_to(RECYCLE_BIN_VIEW_ID.to_string());
        self.reset_selection_and_search();
        // NOTE: Do NOT call watch_current_folder() here.
        // Recycle bin is a virtual view, not a real filesystem path — notify would
        // fail with "Input watch path is neither a file nor a directory".
        self.setup_recycle_bin_view();
        self.sync_to_tab();
    }

    pub fn go_up_one_level(&mut self) {
        if !self.can_go_up() {
            return;
        }

        if is_virtual_path(&self.navigation_state.current_path)
            || crate::domain::network_path::unc_server_name(&self.navigation_state.current_path)
                .is_some()
        {
            self.navigate_to_computer();
            return;
        }

        // If we're at the root of a drive (C:\, D:\), going up navigates to "This PC"
        // Select the folder we came from, as File Explorer does.
        let came_from = PathBuf::from(&self.navigation_state.current_path);
        if let Some(server) = crate::domain::network_path::unc_share_server_path(&came_from) {
            self.navigate_to(&server.to_string_lossy());
            self.pending_select_path = Some(came_from);
            return;
        }
        let parent = std::path::Path::new(&self.navigation_state.current_path)
            .parent()
            .map(std::path::Path::to_path_buf);
        if parent.is_none() {
            self.navigate_to_computer();
            return;
        }

        if let Some(parent_path) = parent {
            if parent_path.as_os_str().is_empty() {
                self.navigate_to_computer();
            } else {
                let target = parent_path.to_string_lossy();
                self.navigate_to(target.as_ref());
                self.pending_select_path = Some(came_from);
            }
        } else {
            self.navigate_to_computer();
        }
    }

    /// Can go back in history?
    pub fn can_go_back(&self) -> bool {
        !self.active_path_is_pinned() && self.navigation_state.navigation.can_go_back()
    }

    /// Can go forward in history?
    pub fn can_go_forward(&self) -> bool {
        !self.active_path_is_pinned() && self.navigation_state.navigation.can_go_forward()
    }

    pub fn can_go_up(&self) -> bool {
        !self.active_path_is_pinned() && !self.navigation_state.is_computer_view
    }

    /// Navigates upward from the given path until a valid (existing) ancestor
    /// folder is found. If no ancestor exists (e.g. drive removed), navigates
    /// to "Este Computador".
    ///
    /// Used when the current folder is deleted externally.
    pub fn navigate_to_nearest_valid_ancestor(&mut self) {
        // Virtual views have no filesystem ancestor. In particular, a delayed
        // folder probe must not bypass pin protection and replace a tag view.
        if is_virtual_path(&self.navigation_state.current_path) {
            return;
        }
        let current = PathBuf::from(&self.navigation_state.current_path);
        log::warn!(
            "[NAV] Current folder no longer exists: {:?}  — searching for valid ancestor",
            current
        );

        // Remove the vanished folder before adding its parent. Otherwise the
        // next Back action can return to the same invalid history entry.
        self.remove_deleted_paths_from_navigation_history(std::slice::from_ref(&current));

        // FIX: Avoid blocking is_dir() calls on the UI thread.
        // GetFileAttributesW can block indefinitely on network/cloud/USB drives.
        // Instead, navigate directly to the parent directory. If the parent
        // doesn't exist either, the loading pipeline will detect the error
        // and we'll handle it via the next watcher event / consistency probe.
        // For root drives (e.g. "E:\"), go straight to computer view.
        if let Some(parent) = current.as_path().parent() {
            if !parent.as_os_str().is_empty() {
                log::info!(
                    "[NAV] Navigating to parent: {:?} (no blocking I/O check)",
                    parent
                );
                let target = parent.to_string_lossy();
                self.navigate_to_impl(target.as_ref(), false);
                return;
            }
        }

        // No valid ancestor (root of drive or empty) → go to computer view
        log::warn!("[NAV] No parent available — redirecting to Este Computador");
        self.navigate_to_computer_impl(false);
    }
}

// Re-export commonly used types from submodules
pub use keyboard::*;
pub use selection::*;
