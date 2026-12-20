use crate::app::state::ImageViewerApp;
use std::time::Instant;

impl ImageViewerApp {
    pub fn trigger_manual_refresh(&mut self) {
        let inactive_computer_visible = self
            .dual_panel_inactive_state
            .as_ref()
            .is_some_and(|snapshot| snapshot.is_computer_view);

        if self.navigation_state.is_computer_view || inactive_computer_visible {
            self.reload_drive_list_async();
            self.refresh_drive_info_async();
            let now = Instant::now();
            self.drive_state.last_drive_bitmask_check = now;
            self.drive_state.last_drive_full_refresh = now;
            if self.navigation_state.is_computer_view {
                return;
            }
        }

        if self.navigation_state.is_recycle_bin_view {
            self.setup_recycle_bin_view();
        } else if crate::domain::special_paths::tag_id_from_view_path(
            &self.navigation_state.current_path,
        )
        .is_some()
        {
            self.reload_visible_tag_views();
        } else if crate::domain::special_paths::is_search_view_path(
            &self.navigation_state.current_path,
        ) {
            self.setup_search_view();
        } else {
            let current = std::path::PathBuf::from(&self.navigation_state.current_path);
            self.queue_folder_timestamp_refresh(
                &current,
                crate::app::folder_timestamp_state::RefreshReason::Manual,
            );
            // Force regeneration of visible folder previews and folder sizes on
            // manual refresh. This avoids reusing stale in-memory values for
            // folders whose contents changed while the app was offline or when
            // watcher invalidation was missed.
            let rediscover = self.show_folder_previews
                && !crate::infrastructure::windows::is_windows_system_path(
                    &self.navigation_state.current_path,
                );
            let visible = self.visible_grid_paths_snapshot();
            let mut rescan = Vec::new();
            let mut folder_paths = Vec::new();
            for item in self.all_items.iter().filter(|item| item.is_dir) {
                if rediscover
                    && visible.as_ref().map_or_else(
                        || self.cache_manager.has_folder_preview(&item.path),
                        |paths| paths.contains(&item.path),
                    )
                    && !item.is_archive()
                {
                    rescan.push(item.path.clone());
                }
                folder_paths.push(item.path.clone());
            }
            self.folder_size_state.cancel_batch();
            self.folder_size_state.cancel_revalidations(&folder_paths);
            for folder_path in folder_paths {
                self.invalidate_folder_size_cache_without_revalidation(&folder_path);
                self.cache_manager.invalidate_folder_preview(&folder_path);
                self.disk_cache.remove_folder_preview_cache(&folder_path);
            }
            // A resolver started here could finish before the replacement
            // listing arrives, leaving its restored hint in charge again.
            for path in rescan {
                self.cache_manager.rediscover_cover_on_reload(path);
            }

            // Clear loaded_path to force reload even if path hasn't changed
            self.loaded_path.clear();
            self.load_folder(true);
        }
    }
}
