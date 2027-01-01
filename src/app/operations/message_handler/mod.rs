//! Async message processing from workers
//!
//! This module processes incoming messages from various background workers
//! (filesystem events, thumbnails, folder sizes, etc.) and updates the UI state.

use super::folder_loading::tab_listing_path;
use crate::app::state::ImageViewerApp;
use eframe::egui;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[cfg(debug_assertions)]
macro_rules! debug_log {
    ($($arg:tt)*) => {{ log::debug!($($arg)*); }}
}

#[cfg(not(debug_assertions))]
macro_rules! debug_log {
    ($($arg:tt)*) => {{
        ()
    }};
}

mod app_data_changes;
mod cloud_status_events;
mod cover_updates;
mod delete_events;
mod dual_panel_events;
mod file_op_events;
mod file_op_sizes;
mod folder_timestamps;
mod global_search_events;
mod helpers;
mod inactive_paths;
mod panel_tab_cache;
mod probe_paths;
mod rebuild_events;
mod shell_transfer_events;
mod thumbnail_events;
mod thumbnail_rebuild;
mod thumbnail_uploads;
mod thumbnail_workers;
mod watcher_events;
mod watcher_legacy;
mod watcher_reload;

// A delete result can redirect the active pane before the next result or
// the watcher runs. Reuse the key only while the navigation path is unchanged.
#[derive(Default)]
struct BatchListingPath {
    view: String,
    key: String,
}

impl BatchListingPath {
    fn normalized(&mut self, view: &str) -> &str {
        if self.view != view {
            view.clone_into(&mut self.view);
            self.key = ImageViewerApp::normalized_listing_path(view);
        }
        &self.key
    }
}

fn should_clear_pending_deletions(
    file_ops_in_progress: usize,
    active_load_in_progress: bool,
    inactive_load_in_progress: bool,
) -> bool {
    file_ops_in_progress == 0 && !active_load_in_progress && !inactive_load_in_progress
}

impl ImageViewerApp {
    pub(in crate::app::operations) fn invalidate_panel_tab_snapshots_for_path(
        &mut self,
        path: &Path,
    ) {
        let path_norm = Self::normalize_for_match(path);
        panel_tab_cache::invalidate_cached_panel_tab_listings(self, &path_norm);
    }

    pub(in crate::app::operations) fn invalidate_panel_tab_snapshots_for_paths(
        &mut self,
        paths: &[PathBuf],
    ) {
        panel_tab_cache::invalidate_cached_panel_tab_listings_for_paths(self, paths);
    }

    #[cfg(feature = "notify-watcher")]
    pub(in crate::app::operations) fn invalidate_all_inactive_panel_tab_snapshots(&mut self) {
        panel_tab_cache::invalidate_all_inactive_panel_tab_listings(self);
    }

    pub(in crate::app::operations) fn has_panel_tab_snapshot_for_path(&self, path: &Path) -> bool {
        panel_tab_cache::has_panel_tab_snapshot_for_path(self, path)
    }

    pub(super) fn maybe_clear_pending_deletions(&self) {
        let inactive_load_in_progress = self
            .dual_panel_inactive_state
            .as_ref()
            .is_some_and(|snapshot| snapshot.is_loading_folder);
        if should_clear_pending_deletions(
            self.file_operation_state.file_ops_in_progress,
            self.is_loading_folder,
            inactive_load_in_progress,
        ) {
            self.file_operation_state.pending_deletions.clear();
        }
    }

    pub fn process_incoming_messages(&mut self, ctx: &egui::Context) {
        self.process_incoming_messages_impl(ctx, true);
    }

    pub(crate) fn process_background_messages(&mut self, ctx: &egui::Context) {
        self.process_incoming_messages_impl(ctx, false);
    }

    fn process_incoming_messages_impl(&mut self, ctx: &egui::Context, upload_textures: bool) {
        let mut diagnostic_stage =
            crate::infrastructure::diagnostic_logger::navigation_trace::Stage::new(
                "messages_setup",
            );
        let _t_msg_start = Instant::now();
        let removed = crate::infrastructure::windows::device_change::take_removed_volumes();
        self.redirect_tabs_from_removed_drives(&removed);

        self.process_pending_folder_cover_removals();
        self.flush_tag_updates();
        self.poll_folder_access();
        self.poll_paused_thumbnail();
        self.poll_network_location_wizard();
        self.poll_network_drive_dialog();

        let mut listing = BatchListingPath::default();
        if !upload_textures {
            self.process_hidden_menu_worker_results();
            self.process_organizer_events(listing.normalized(&self.navigation_state.current_path));
            self.process_file_operation_results(&mut listing, ctx);
            self.flush_organizer_notification_summary();
            self.process_tag_assignment_gc_results();
            self.process_auto_tag_events();
            #[cfg(feature = "notify-watcher")]
            self.defer_watcher_events_while_hidden();
            self.process_items_rebuild_results(ctx);
            self.process_inactive_items_rebuild_results(ctx);
            crate::app::operations::tag_ops::purge_worker::process_purge_results(self);
            self.process_global_search_events(false);
            self.maintain_global_search_while_backgrounded();
            self.process_streaming_and_thumbnail_events(ctx, false);
            self.apply_ready_tag_view_hides();
            self.poll_folder_timestamps(ctx);
            return;
        }

        let mut saw_device_event = false;
        while self.device_event_receiver.try_recv().is_ok() {
            saw_device_event = true;
        }

        if saw_device_event {
            // Keep the current textures visible while Shell icons are refreshed in the background.
            // Clearing them here makes every remaining drive briefly show a generic fallback.
            self.item_icon_loader.refresh_drive_icons();
            let cached_physical_letters: Vec<char> = self
                .drive_state
                .disks
                .iter()
                .filter_map(|(path, _)| path.chars().next())
                .collect();
            for letter in cached_physical_letters {
                crate::infrastructure::windows::invalidate_physical_drive_cache(letter);
            }
            // Keep known capacity values visible while the asynchronous drive scan
            // determines which roots actually changed. Clearing every entry here
            // makes unaffected drives lose their bars until the next query finishes.
            // Health data is identity-sensitive and can be safely discarded now.
            self.drive_state.clear_drive_health();
            self.drive_state.invalidate_drive_info_refreshes();
            self.drive_state
                .drive_health_scheduler
                .reset_preload(Instant::now());

            // A volume can be remounted with the same drive letter and label,
            // so the drive-list comparison below may report no change. Treat
            // every device notification as an availability boundary: discard
            // stale purge results and rebuild visible tag views so paths that
            // became available can reappear.
            self.spawn_purge_missing_tag_views();
            self.refresh_tag_views_after_drive_change();

            // Launch async drive scan (non-blocking)
            let now = Instant::now();
            self.drive_state.last_drive_bitmask_check = now;
            self.drive_state.last_drive_full_refresh = now;
            self.reload_drive_list_async();
            self.refresh_drive_info_async();

            // Force immediate repaint without waiting for input events
            ctx.request_repaint_after(std::time::Duration::from_millis(0));
        }

        diagnostic_stage.lap("messages_rebuilds");
        // Apply async rebuild results (filter/sort) from background thread
        self.process_items_rebuild_results(ctx);
        self.process_inactive_items_rebuild_results(ctx);

        // Cloud Files pin completion: background attrib finished, reload for fresh sync status
        if self
            .onedrive_pin_reload_pending
            .swap(false, std::sync::atomic::Ordering::Acquire)
        {
            self.directory_cache
                .invalidate(&tab_listing_path(&self.navigation_state.current_path));
            self.loaded_path.clear();
            self.reload_current_folder_preserving_icon_cache();
        }

        while let Ok(path) = self.cloud_sync_status_refresh_receiver.try_recv() {
            self.refresh_cached_sync_status_for_path(&path);
            self.invalidate_metadata_for_path(&path);
            if path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(crate::infrastructure::windows::is_media_extension)
            {
                crate::workers::thumbnail::clear_failure_cache(&path);
                self.cache_manager.failed_thumbnails.pop(&path);
                self.request_thumbnail_load_with_modified(path, self.thumbnail_size as u32, 0);
            }
        }

        while self.cloud_open_failure_receiver.try_recv().is_ok() {
            self.notifications
                .warning(rust_i18n::t!("operations.open_failed").to_string());
            self.restore_app_focus();
        }

        diagnostic_stage.lap("messages_operations");
        self.process_organizer_events(listing.normalized(&self.navigation_state.current_path));

        // BLOCKING: Process all available file operation results in batch
        self.process_file_operation_results(&mut listing, ctx);
        self.organizer_state
            .reload_history_if_dirty(&self.app_state_db);
        self.flush_organizer_notification_summary();

        self.process_tag_assignment_gc_results();
        self.process_auto_tag_events();

        // Drain the focus-restore purge worker (replaces the previous
        // synchronous scan that ran on the UI thread at lifecycle.rs).
        crate::app::operations::tag_ops::purge_worker::process_purge_results(self);

        // 2. CHECK DE AUTO-REFRESH (WATCHER)
        diagnostic_stage.lap("messages_watcher");
        let current_path_norm = listing.normalized(&self.navigation_state.current_path);
        let watcher_perf = self.process_watcher_events_and_auto_reload(current_path_norm);
        let _t_watcher_start = watcher_perf.watcher_start;
        let _t_drive_events_done = watcher_perf.drive_events_done;
        let _t_auto_reload_done = watcher_perf.auto_reload_done;

        diagnostic_stage.lap("messages_streaming");
        let _t_streaming_done = self.process_streaming_and_thumbnail_events(ctx, true);
        self.apply_ready_tag_view_hides();

        diagnostic_stage.lap("messages_cloud_and_search");
        self.process_cloud_status_badges(ctx);

        // GLOBAL SEARCH: Process search results from worker
        self.process_global_search_events(true);

        self.poll_folder_timestamps(ctx);

        // PERF: Log detailed breakdown when process_incoming_messages is slow
        let _t_msg_total = _t_msg_start.elapsed().as_millis();
        if _t_msg_total > 50 {
            log::warn!("[PERF-MSG] TOTAL={}ms | pre_watcher={}ms | watcher_events={}ms | legacy+autoreload={}ms | streaming={}ms | icons+thumbs={}ms",
                _t_msg_total,
                _t_watcher_start.duration_since(_t_msg_start).as_millis(),
                _t_drive_events_done.duration_since(_t_watcher_start).as_millis(),
                _t_auto_reload_done.duration_since(_t_drive_events_done).as_millis(),
                _t_streaming_done.duration_since(_t_auto_reload_done).as_millis(),
                _t_msg_start.elapsed().as_millis().saturating_sub(_t_streaming_done.duration_since(_t_msg_start).as_millis()),
            );
        }
    }

    fn process_tag_assignment_gc_results(&mut self) {
        while let Ok(update) = self.tag_assignment_gc_receiver.try_recv() {
            match update {
                crate::app::operations::tag_ops::TagPathUpdate::PersistedRemoval(paths) => {
                    self.reconcile_garbage_collected_tag_assignments(&paths);
                }
                crate::app::operations::tag_ops::TagPathUpdate::HideFromViews {
                    generation,
                    paths,
                } => {
                    self.queue_tag_view_hides_for_generation(generation, &paths);
                }
            }
        }
    }

    /// Applies worker-applied auto-tag assignments to the in-memory state and
    /// refreshes per-rule watcher status for the settings UI.
    fn process_auto_tag_events(&mut self) {
        let events = self.auto_tag_manager.drain_events();
        if events.is_empty() {
            return;
        }
        let mut assignments: Vec<(PathBuf, i64)> = Vec::new();
        for event in events {
            match event {
                crate::infrastructure::auto_tag::AutoTagEvent::Applied { assignments: batch } => {
                    assignments.extend(batch)
                }
                crate::infrastructure::auto_tag::AutoTagEvent::Status { rule_id, status } => {
                    self.auto_tag_status.insert(rule_id, status);
                }
                crate::infrastructure::auto_tag::AutoTagEvent::WatcherError { message } => {
                    log::warn!("[AUTO-TAG] {message}");
                }
            }
        }
        if !assignments.is_empty() {
            self.apply_auto_tag_assignments(&assignments);
        }
    }

    fn process_hidden_menu_worker_results(&mut self) {
        use crate::infrastructure::open_with_worker::OpenWithResponse;
        use crate::infrastructure::shell_menu_worker::ShellMenuResponse;

        while let Ok(response) = self.shell_menu_res_rx.try_recv() {
            let request_id = match response {
                ShellMenuResponse::Ready { request_id, .. }
                | ShellMenuResponse::Error { request_id, .. }
                | ShellMenuResponse::SubmenuLoaded { request_id, .. }
                | ShellMenuResponse::Invoked { request_id } => request_id,
            };
            if request_id == self.shell_menu_request_id {
                self.shell_menu_loading = false;
            }
            if self.global_search.shell_refresh_request_id == Some(request_id) {
                self.global_search.shell_refresh_request_id = None;
                self.request_global_search_refresh();
            }
        }

        while let Ok(response) = self.open_with_res_rx.try_recv() {
            let terminal_request_id = match response {
                OpenWithResponse::Ready { request_id, .. }
                | OpenWithResponse::Error { request_id, .. } => Some(request_id),
                OpenWithResponse::Invoked {
                    request_id, result, ..
                } => {
                    if let Err(error) = result {
                        log::warn!("[OpenWith] Handler invocation failed: {}", error);
                        self.notifications
                            .warning(rust_i18n::t!("operations.open_failed").to_string());
                    }
                    Some(request_id)
                }
                OpenWithResponse::IconReady { .. } => None,
            };
            if terminal_request_id == Some(self.shell_menu_request_id) {
                self.open_with_loading = false;
            }
        }
    }

    /// Enqueue paths for disk-cache invalidation (watcher / non-delete use).
    /// The existence guard is applied: if the file still exists on disk the
    /// thumbnail row is kept (protects against CryptoFS transient events).
    pub(crate) fn enqueue_disk_cache_invalidations(&self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }

        use crate::app::init_workers::CacheInvalidationEntry;
        let entries: Vec<CacheInvalidationEntry> = paths
            .into_iter()
            .map(|path| CacheInvalidationEntry {
                path,
                force: false,
                preserve_folder_cover_metadata: true,
                rename_to: None,
            })
            .collect();

        if let Err(_err) = self
            .file_operation_state
            .disk_cache_invalidation_sender
            .send(entries)
        {
            debug_log!(
                "[CACHE] Failed to enqueue disk cache invalidations: {:?}",
                _err
            );
        }
    }

    /// Enqueue paths for **forced** disk-cache invalidation.
    /// Skips the existence guard — use for app-initiated deletes and
    /// manual thumbnail refresh where the file may still exist briefly.
    pub(crate) fn enqueue_disk_cache_invalidations_forced(&self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }

        use crate::app::init_workers::CacheInvalidationEntry;
        let entries: Vec<CacheInvalidationEntry> = paths
            .into_iter()
            .map(|path| CacheInvalidationEntry {
                path,
                force: true,
                preserve_folder_cover_metadata: false,
                rename_to: None,
            })
            .collect();

        if let Err(_err) = self
            .file_operation_state
            .disk_cache_invalidation_sender
            .send(entries)
        {
            debug_log!(
                "[CACHE] Failed to enqueue forced disk cache invalidations: {:?}",
                _err
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{should_clear_pending_deletions, ImageViewerApp, Path};

    #[test]
    fn completion_matches_expand_only_the_panel_drive_root() {
        let panel = ImageViewerApp::normalized_listing_path("D:");
        assert_eq!(
            panel,
            ImageViewerApp::normalize_for_match(Path::new(r"D:\"))
        );
        assert_ne!(panel, ImageViewerApp::normalize_for_match(Path::new("D:")));
        assert_eq!(
            ImageViewerApp::normalized_listing_path("D:folder"),
            "d:folder"
        );
    }

    #[test]
    fn pending_deletions_are_kept_while_file_operation_is_active() {
        assert!(!should_clear_pending_deletions(1, false, false));
    }

    #[test]
    fn pending_deletions_are_kept_while_folder_is_loading() {
        assert!(!should_clear_pending_deletions(0, true, false));
        assert!(!should_clear_pending_deletions(0, false, true));
    }

    #[test]
    fn pending_deletions_can_clear_when_file_operations_and_load_are_done() {
        assert!(should_clear_pending_deletions(0, false, false));
    }

    #[test]
    fn pending_deletions_wait_for_the_last_active_guard() {
        let sequence = [
            (1, true, true, false),
            (0, true, true, false),
            (0, false, true, false),
            (0, false, false, true),
        ];

        for (file_ops, active_load, inactive_load, expected) in sequence {
            assert_eq!(
                should_clear_pending_deletions(file_ops, active_load, inactive_load),
                expected
            );
        }
    }
}
