use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::app::state::ImageViewerApp;
use crate::domain::file_entry::{FileEntry, RecycleBinMeta, SyncStatus};
use crate::domain::special_paths::RECYCLE_BIN_VIEW_ID;
use crate::infrastructure::windows::recycle_bin::{
    enumerate_recycle_bin_streaming_with, RecycleBinItem,
};

const RECYCLE_BIN_REFRESH_DEBOUNCE: Duration = Duration::from_millis(500);
const RECYCLE_BIN_BATCH_SIZE: usize = 32;

impl ImageViewerApp {
    pub fn setup_recycle_bin_view(&mut self) {
        // The baseline later notifications are compared with. A check in
        // flight is kept: it decides whether the active view reloads.
        if self.recycle_bin_fingerprint_check.is_none() {
            self.spawn_recycle_bin_fingerprint(false);
        }
        self.active_tag_filter = None;
        if !self.navigation_state.is_recycle_bin_view {
            self.temporary_grid_layout = None;
        }
        self.navigation_state.current_path = RECYCLE_BIN_VIEW_ID.to_string();
        self.navigation_state.is_computer_view = false;
        self.navigation_state.is_recycle_bin_view = true;
        self.navigation_state.path_input = RECYCLE_BIN_VIEW_ID.to_string();

        // Restore unlocked defaults for settings that folder_lock may have overridden.
        self.sort_mode = self.sort_mode_normal;
        self.sort_descending = self.sort_descending_normal;
        self.folders_position = self.folders_position_normal;
        self.view_mode = self.view_mode_normal;
        self.group_mode = self.group_mode_normal;
        self.group_descending = self.group_descending_normal;
        self.current_folder_locked = false;

        self.is_loading_folder = true;
        self.loading_started_at = Instant::now();
        self.pending_all_items_clear = false;
        self.hold_visible_items_until_load_complete = false;
        self.invalidate_active_items_rebuild();
        self.folder_load_error = None;
        self.items = Arc::new(Vec::new());
        self.group_projection = Arc::new(Default::default());
        self.all_items_mut().clear();
        self.total_items = 0;
        self.reset_selection_and_search();

        // Use the shared generation space so delayed batches cannot target this view.
        self.bump_folder_load_generation();
        if self.should_preserve_inactive_dual_panel_thumbnail_pipeline() {
            self.prune_thumbnail_pipeline_for_dual_panel_navigation("recycle-bin");
        } else {
            self.release_thumbnail_pipeline_for_inactive_view("recycle-bin", true);
        }

        let my_gen = self.generation;
        let generation = self.folder_load_generation.clone();
        let sender = self.file_entry_sender.clone();
        let failure_sender = self.folder_load_failure_sender.clone();
        let ctx = self.ui_ctx.clone();

        std::thread::spawn(move || {
            let result = enumerate_recycle_bin_streaming_with(
                |recycle_items| {
                    if generation.load(Ordering::Relaxed) != my_gen {
                        return;
                    }

                    let entries = recycle_items
                        .into_iter()
                        .map(recycle_bin_item_to_file_entry)
                        .collect();
                    let _ = sender.send((my_gen, entries));
                    ctx.request_repaint();
                },
                generation.clone(),
                my_gen,
                RECYCLE_BIN_BATCH_SIZE,
            );

            if generation.load(Ordering::Relaxed) == my_gen {
                if let Err(error) = result {
                    log::error!("[RECYCLE BIN] Error enumerating: {error:?}");
                    let _ = failure_sender.send((
                        my_gen,
                        crate::app::state::FolderLoadError::other(
                            PathBuf::from(RECYCLE_BIN_VIEW_ID),
                            error.to_string(),
                        ),
                    ));
                    ctx.request_repaint();
                    return;
                }
                let _ = sender.send((my_gen, Vec::new()));
                ctx.request_repaint();
            }
        });
    }

    pub(crate) fn queue_recycle_bin_refresh(&mut self) {
        if self.has_visible_recycle_bin_view() {
            self.recycle_bin_refresh_pending_at = Some(Instant::now());
            self.ui_ctx
                .request_repaint_after(RECYCLE_BIN_REFRESH_DEBOUNCE);
        }
    }

    pub(crate) fn poll_recycle_bin_notifications(&mut self, ctx: &eframe::egui::Context) {
        if crate::infrastructure::windows::recycle_bin::take_change_notification() {
            self.queue_recycle_bin_refresh();
        }

        self.apply_recycle_bin_fingerprint(ctx);

        if !self.has_visible_recycle_bin_view() {
            self.recycle_bin_refresh_pending_at = None;
            return;
        }

        let Some(pending_at) = self.recycle_bin_refresh_pending_at else {
            return;
        };
        let elapsed = pending_at.elapsed();
        if elapsed < RECYCLE_BIN_REFRESH_DEBOUNCE {
            ctx.request_repaint_after(RECYCLE_BIN_REFRESH_DEBOUNCE - elapsed);
            return;
        }

        if self.recycle_bin_fingerprint_check.is_some() {
            // Decide once the fingerprint in flight arrives.
            ctx.request_repaint_after(RECYCLE_BIN_REFRESH_DEBOUNCE);
            return;
        }
        self.recycle_bin_refresh_pending_at = None;
        // Shell reports bin directories as updated far more often than their
        // content changes: either panel reloads only on a real difference.
        self.spawn_recycle_bin_fingerprint(true);
    }

    fn inactive_shows_recycle_bin(&self) -> bool {
        self.dual_panel_enabled
            && self
                .dual_panel_inactive_state
                .as_ref()
                .is_some_and(|snapshot| snapshot.is_recycle_bin_view)
    }

    fn spawn_recycle_bin_fingerprint(&mut self, reload_if_changed: bool) {
        let (sender, receiver) = std::sync::mpsc::channel();
        self.recycle_bin_fingerprint_check = Some((receiver, reload_if_changed));
        let ctx = self.ui_ctx.clone();
        std::thread::spawn(move || {
            let _ = sender.send(crate::infrastructure::windows::recycle_bin::bins::fingerprint());
            ctx.request_repaint();
        });
    }

    /// Records a computed fingerprint and, for a check, reloads every panel
    /// showing the bin if it changed. An unknown fingerprint always reloads.
    fn apply_recycle_bin_fingerprint(&mut self, ctx: &eframe::egui::Context) {
        let Some((receiver, reload_if_changed)) = &self.recycle_bin_fingerprint_check else {
            return;
        };
        let reload_if_changed = *reload_if_changed;
        let fingerprint = match receiver.try_recv() {
            Ok(fingerprint) => fingerprint,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => None,
        };
        self.recycle_bin_fingerprint_check = None;
        let changed = fingerprint.is_none() || fingerprint != self.recycle_bin_fingerprint;
        self.recycle_bin_fingerprint = fingerprint;
        if !reload_if_changed || !changed {
            return;
        }
        let reload_active = self.navigation_state.is_recycle_bin_view;
        let reload_inactive = self.inactive_shows_recycle_bin();
        if reload_active {
            self.refresh_recycle_bin_view();
        }
        if reload_inactive {
            self.with_inactive_panel(|app| app.refresh_inactive_recycle_bin_view());
        }
        if reload_active || reload_inactive {
            self.sync_to_tab();
            ctx.request_repaint();
        }
    }

    /// The inactive panel's reload, run with its state swapped in. Its
    /// selection, focus and scroll position are put back at once: the rebuild
    /// finds the focused item again by path, and items gone since leave the
    /// selection once the load ends.
    fn refresh_inactive_recycle_bin_view(&mut self) {
        let focused = self.selected_file.take();
        let selection = std::mem::take(&mut self.multi_selection);
        let scroll = (self.scroll_offset_x, self.scroll_offset_y);
        self.setup_recycle_bin_view();
        self.selected_file = focused;
        self.multi_selection = selection;
        (self.scroll_offset_x, self.scroll_offset_y) = scroll;
    }

    /// Drops from the inactive panel's selection the bin items gone after a
    /// reload, once that reload has loaded everything. The full listing
    /// decides, not the visible one: a filter only hides items.
    pub(crate) fn prune_inactive_recycle_bin_selection(&mut self) {
        if !self.navigation_state.is_recycle_bin_view || self.is_loading_folder {
            return;
        }
        let loaded: std::collections::HashSet<&PathBuf> =
            self.all_items.iter().map(|item| &item.path).collect();
        self.multi_selection.retain(|path| loaded.contains(path));
        if self
            .selected_file
            .as_ref()
            .is_some_and(|focused| !loaded.contains(&focused.path))
        {
            self.selected_file = None;
            self.selected_item = None;
            self.selected_thumbnail = None;
            self.selected_metadata = None;
        }
    }

    /// Reloads the bin keeping the focused and selected items: a change in
    /// the bin must not feel like reopening it. The focused item is selected
    /// and scrolled to again once it loads; items gone since are dropped.
    fn refresh_recycle_bin_view(&mut self) {
        let focus = self.selected_file.as_ref().map(|item| item.path.clone());
        let selection = std::mem::take(&mut self.multi_selection);
        self.setup_recycle_bin_view();
        self.pending_select_path = focus;
        self.pending_recycle_bin_selection = (!selection.is_empty()).then_some(selection);
    }

    /// Selects again, among the items loaded so far, those selected before a
    /// refresh. Runs after every rebuild of the list until the load ends.
    pub(crate) fn restore_pending_recycle_bin_selection(&mut self) {
        let Some(selection) = &self.pending_recycle_bin_selection else {
            return;
        };
        if !self.navigation_state.is_recycle_bin_view {
            self.pending_recycle_bin_selection = None;
            return;
        }
        let loaded: Vec<PathBuf> = self
            .items
            .iter()
            .filter(|item| selection.contains(&item.path))
            .map(|item| item.path.clone())
            .collect();
        self.multi_selection.extend(loaded);
        if !self.is_loading_folder {
            self.pending_recycle_bin_selection = None;
        }
    }

    fn has_visible_recycle_bin_view(&self) -> bool {
        self.navigation_state.is_recycle_bin_view
            || (self.dual_panel_enabled
                && self
                    .dual_panel_inactive_state
                    .as_ref()
                    .is_some_and(|snapshot| snapshot.is_recycle_bin_view))
    }
}

fn recycle_bin_item_to_file_entry(item: RecycleBinItem) -> FileEntry {
    let path = if !item.physical_path.as_os_str().is_empty() {
        item.physical_path
    } else if item.is_directory {
        PathBuf::from("C:\\folder")
    } else if !item.extension.is_empty() {
        PathBuf::from(format!("dummy{}", item.extension))
    } else {
        item.original_path.clone()
    };

    FileEntry {
        path,
        name: item.name,
        is_dir: item.is_directory,
        size: item.size,
        modified: item.date_deleted_unix,
        created: None,
        folder_cover: None,
        drive_info: None,
        sync_status: SyncStatus::None,
        is_hidden: false,
        recycle_bin: Some(Box::new(RecycleBinMeta {
            deletion_date: item.date_deleted,
            original_path: item.original_path,
        })),
    }
}
