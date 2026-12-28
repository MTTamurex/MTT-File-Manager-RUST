//! Dual panel operations: enable, disable, switch active panel, swap state.

#[cfg(test)]
mod resume_tests;
mod transfers;

use crate::app::dual_panel::{ActivePanel, PanelSnapshot};
use crate::app::state::ImageViewerApp;
use crate::infrastructure::directory_dirty_registry::DirectoryDirtyRegistry;
use crate::tabs::DualPanelTabs;

fn prepare_first_inactive_panel(
    snapshot: &mut PanelSnapshot,
    interactive: bool,
    rebuild_in_flight: bool,
) -> bool {
    // Batches and the final sort result still belong to the original pane.
    let reload = interactive
        && (snapshot.is_loading_folder
            || snapshot.pending_items_rebuild
            || snapshot.inactive_final_items_rebuild_pending
            || rebuild_in_flight)
        && !snapshot.path.is_empty()
        && !crate::domain::special_paths::is_virtual_path(&snapshot.path);

    snapshot.rectangle_selection_state = None;
    if reload {
        // The inactive loader allocates its own generation before the first sync.
        snapshot.loaded_path.clear();
        snapshot.generation = 0;
    } else {
        snapshot.generation = super::folder_loading::allocate_folder_load_generation();
        snapshot.is_loading_folder = false;
        snapshot.pending_all_items_clear = false;
        snapshot.hold_visible_items_until_load_complete = false;
        snapshot.pending_items_rebuild = false;
        snapshot.pending_items_count = 0;
        snapshot.inactive_final_items_rebuild_pending = false;
    }
    // Detach the listing token before loading; the visual tracker stays shared.
    snapshot.folder_load_generation =
        std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(snapshot.generation));
    reload
}

fn prepare_saved_inactive_panel(snapshot: &mut PanelSnapshot) {
    snapshot.leave_saved_stream();
    snapshot.generation = super::folder_loading::allocate_folder_load_generation();
    snapshot.folder_load_generation =
        std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(snapshot.generation));
    // Enabling the panel syncs it again before the first render.
    snapshot.restore_from_storage();
}

fn saved_inactive_needs_reload(
    snapshot: &PanelSnapshot,
    interactive: bool,
    already_reloaded: bool,
    dirty: &DirectoryDirtyRegistry,
) -> bool {
    // A fresh shared load also sets is_loading_folder. Only a saved stream
    // needs restarting here. Startup leaves virtual views to the reveal pass.
    !already_reloaded
        && (interactive || !crate::domain::special_paths::is_virtual_path(&snapshot.path))
        && (snapshot.needs_listing_on_restore() || snapshot.stale_listing_version(dirty).is_some())
}

impl ImageViewerApp {
    fn dual_panel_enable_impl(&mut self, interactive: bool) {
        if self.dual_panel_enabled {
            return;
        }
        self.context_menu.close();
        log::info!("[DualPanel] Enabling dual panel mode");

        if self.tab_manager.active().dual_panel_tabs.is_some() {
            self.sync_to_tab();
            let current_panel = self.dual_panel_active;
            let tabs = self
                .tab_manager
                .active()
                .dual_panel_tabs
                .clone()
                .expect("checked above");
            let pinned_snapshot = tabs.panel(current_panel).pinned_snapshot_for_resume();
            let Some(mut inactive_snapshot) = tabs
                .panel(current_panel.other())
                .active()
                .map(|tab| tab.snapshot.clone())
            else {
                return;
            };
            prepare_saved_inactive_panel(&mut inactive_snapshot);
            self.dual_panel_inactive_state = Some(inactive_snapshot);
            self.dual_panel_enabled = true;
            let inactive_reloaded = if let Some(snapshot) = pinned_snapshot {
                // Restore before any dual-panel sync can store the single-pane
                // path into the pinned tab. Reuse tab restoration so cancelled
                // loads, cached listings and preview ownership are reconciled.
                let reloaded = self.restore_panel_tab_snapshot(snapshot);
                self.update_video_visibility();
                reloaded
            } else {
                self.sync_thumbnail_generation_gate();
                // Startup installs the watcher once both panel paths and any
                // folder requested by the shell have been resolved.
                if interactive {
                    self.watch_current_folder();
                }
                false
            };

            let inactive_needs_reload =
                self.dual_panel_inactive_state
                    .as_ref()
                    .is_some_and(|snapshot| {
                        saved_inactive_needs_reload(
                            snapshot,
                            interactive,
                            inactive_reloaded,
                            &self.directory_dirty_registry,
                        )
                    });
            if inactive_needs_reload {
                self.with_inactive_panel(|app| {
                    app.loaded_path.clear();
                    if app.navigation_state.is_computer_view {
                        app.setup_computer_view();
                    } else if app.navigation_state.is_recycle_bin_view {
                        app.setup_recycle_bin_view();
                    } else if let Some(tag_id) =
                        crate::domain::special_paths::tag_id_from_view_path(
                            &app.navigation_state.current_path,
                        )
                    {
                        app.setup_tag_view(tag_id);
                    } else {
                        app.load_folder_for_inactive();
                    }
                });
            }
            self.sync_to_tab();
            if interactive {
                self.save_preferences();
            }
            return;
        }

        // Current state becomes left panel (stays in app fields).
        // Right panel starts as a snapshot of the current state.
        self.dual_panel_active = ActivePanel::Left;
        let mut snapshot = PanelSnapshot::from_app(self);
        let reload =
            prepare_first_inactive_panel(&mut snapshot, interactive, self.items_rebuild_in_flight);
        self.dual_panel_inactive_state = Some(snapshot);
        self.dual_panel_enabled = true;
        if reload {
            self.with_inactive_panel(Self::load_folder_for_inactive);
        }
        let mut left = PanelSnapshot::from_app(self);
        left.compact_for_storage();
        let mut right = self
            .dual_panel_inactive_state
            .as_ref()
            .expect("right panel snapshot was initialized")
            .clone();
        right.compact_for_storage();
        self.tab_manager.active_mut().dual_panel_tabs = Some(DualPanelTabs::new(left, right));
        self.sync_thumbnail_generation_gate();
        self.sync_to_tab();
        if interactive {
            self.save_preferences();
        }
    }

    fn dual_panel_switch_active_impl(&mut self, interactive: bool) {
        if !self.dual_panel_enabled {
            return;
        }
        self.context_menu.close();
        let Some(inactive_snapshot) = self.dual_panel_inactive_state.take() else {
            log::warn!("[DualPanel] switch_active called but no inactive state");
            return;
        };

        log::debug!(
            "[DualPanel] Switching active panel from {:?} to {:?}",
            self.dual_panel_active,
            self.dual_panel_active.other()
        );

        // Stop in-panel media only when this tab owns the global preview.
        // A video owned by another tab may be playing in the background and
        // must not be torn down by browsing or focusing dual-panel panes here.
        let active_tab_id = self.tab_manager.active().id;
        let current_tab_owns_media = self.media_preview_owner_tab_id == Some(active_tab_id);
        if current_tab_owns_media {
            self.destroy_media_preview();
        }

        // Capture the outgoing active panel first, then restore the incoming
        // inactive panel explicitly. This avoids cross-contaminating virtual
        // views (notably tag views) with the other panel's This PC snapshot.
        let mut outgoing_active_snapshot = PanelSnapshot::from_app(self);
        outgoing_active_snapshot.requeue_prefix_on_focus_loss(
            interactive && !self.in_inactive_panel_context && self.items_rebuild_in_flight,
        );
        let incoming_panel = self.dual_panel_active.other();
        let inactive_rebuild_in_flight = self
            .inactive_items_rebuild_registry
            .contains(active_tab_id, incoming_panel);
        // Focus may return before the inactive panel has had a frame to
        // submit the rebuild saved by the previous switch.
        let keep_rebuild = inactive_snapshot.keep_rebuild_on_focus(inactive_rebuild_in_flight);
        let inactive_sort =
            inactive_rebuild_in_flight || inactive_snapshot.inactive_final_items_rebuild_pending;
        // The inactive slot is keyed by tab and pane, so it can still belong
        // to a previous generation while this one is streaming.
        let resume_prefix = inactive_snapshot.resume_prefix_on_focus();
        let pending_version = inactive_snapshot.listing_version_on_focus();
        inactive_snapshot.apply_to(self);
        // Re-evaluate the restored panel's folder lock without resetting
        // saved unlocked view settings from its panel snapshot.
        // A dedicated final rebuild already captured these settings. Re-sorting
        // here would invalidate that result merely because focus changed.
        if !inactive_sort {
            self.apply_folder_lock_on_tab_restore();
        }
        self.dual_panel_inactive_state = Some(outgoing_active_snapshot);
        self.dual_panel_active = self.dual_panel_active.other();
        if resume_prefix {
            // Invalidation resets the 80 ms throttle. Make the prefix eligible
            // on the next frame even if no more batches arrive.
            self.invalidate_and_schedule_items_rebuild();
        } else {
            let inactive_final_items_rebuild_pending = self.inactive_final_items_rebuild_pending;
            let pending_items_rebuild = self.pending_items_rebuild;
            let pending_items_count = self.pending_items_count;
            self.invalidate_active_items_rebuild();
            if keep_rebuild {
                self.inactive_final_items_rebuild_pending = inactive_final_items_rebuild_pending;
                self.pending_items_rebuild = pending_items_rebuild;
                self.pending_items_count = pending_items_count;
            }
        }

        // Update both accepted visual generations after the focus swap.
        self.sync_thumbnail_generation_gate();

        // During legacy session restoration the inactive path is still pending.
        if interactive {
            self.watch_current_folder();
        }

        if !current_tab_owns_media {
            self.update_video_visibility();
        }

        if self.show_preview_panel && self.needs_selected_preview_preparation() {
            self.update_selected_thumbnail();
        }

        // Check if the newly active panel's folder was marked dirty while inactive
        // (e.g., by a file operation that completed while this panel was inactive).
        let current = std::path::Path::new(&self.navigation_state.current_path);
        if interactive && self.tab_path_staleness(current, pending_version, false).0 {
            log::info!(
                "[DualPanel] Newly active panel folder is dirty, reloading: {:?}",
                current
            );
            self.loaded_path.clear();
            self.load_folder(false);
        } else if resume_prefix {
            self.ui_ctx.request_repaint();
        }

        if interactive {
            self.save_preferences();
        }
    }

    pub fn dual_panel_enable_for_restore(&mut self) {
        self.dual_panel_enable_impl(false);
    }

    pub fn dual_panel_switch_active_for_restore(&mut self) {
        self.dual_panel_switch_active_impl(false);
    }

    /// Enable dual panel mode.
    ///
    /// The current app state becomes the **left** panel. The right panel is
    /// initialised as a clone of the current state (same path).
    pub fn dual_panel_enable(&mut self) {
        self.dual_panel_enable_impl(true);
    }

    /// Disable dual panel mode.
    ///
    /// The active panel's state remains in the app fields; the inactive panel
    /// is discarded.
    pub fn dual_panel_disable(&mut self) {
        if !self.dual_panel_enabled {
            return;
        }
        self.sync_to_tab();
        self.context_menu.close();
        log::info!("[DualPanel] Disabling dual panel mode");

        if let Some(snapshot) = self.dual_panel_inactive_state.as_ref() {
            snapshot.leave_saved_stream();
        }
        self.dual_panel_inactive_state = None;
        self.dual_panel_enabled = false;
        self.sync_thumbnail_generation_gate();
        // The wider single-panel layout can change grid column count. Reconcile
        // the preserved offset once so the surviving selection remains visible.
        self.scroll_to_selected = self.selected_item.is_some();
        // Trigger auto-fit of list view columns on the next list view render.
        // Columns were likely shrunk by scale_column_widths for the narrow dual
        // panel; this expands them back to content-appropriate widths.
        self.pending_list_column_autofit = true;
        self.sync_to_tab();
        self.save_preferences();
    }

    /// Toggle dual panel mode on/off.
    pub fn dual_panel_toggle(&mut self) {
        if self.dual_panel_enabled {
            self.dual_panel_disable();
        } else {
            self.dual_panel_enable();
        }
    }

    /// Switch the active panel (Left ↔ Right).
    ///
    /// Uses zero-allocation `swap_with_app` to exchange state between the
    /// active panel (in app fields) and the inactive panel (in snapshot).
    pub fn dual_panel_switch_active(&mut self) {
        self.dual_panel_switch_active_impl(true);
    }

    /// Temporarily swap the inactive panel into app fields, run a closure, then
    /// swap back. Used for rendering the inactive panel and for triggering
    /// async folder loads on the inactive panel.
    ///
    /// Uses zero-allocation `swap_with_app` twice (swap in, run, swap out).
    ///
    /// **Safe for `load_folder`** since each panel has its own `generation` and
    /// folder-load cancellation token; results are routed by generation in
    /// `process_streaming_and_thumbnail_events`.
    ///
    /// The visual worker gate remains keyed to the two physical panes while
    /// app fields are temporarily swapped.
    pub fn with_inactive_panel<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> Option<R> {
        if !self.dual_panel_enabled {
            return None;
        }
        // Take the snapshot out so we can get a mutable ref
        let mut snapshot = self.dual_panel_inactive_state.take()?;

        // Swap inactive state INTO app fields (active state goes into snapshot)
        snapshot.swap_with_app(self);

        // Run the closure with inactive state now in app fields
        let previous_inactive_context = self.in_inactive_panel_context;
        self.in_inactive_panel_context = true;
        let result = f(self);
        self.in_inactive_panel_context = previous_inactive_context;

        // Swap back: restore active state into app fields
        snapshot.swap_with_app(self);

        // Put snapshot back
        self.dual_panel_inactive_state = Some(snapshot);
        self.sync_thumbnail_generation_gate();

        Some(result)
    }

    /// Get the path of the inactive panel (used for cross-panel operations).
    pub fn dual_panel_inactive_path(&self) -> Option<&str> {
        self.dual_panel_inactive_state
            .as_ref()
            .map(|s| s.path.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::prepare_first_inactive_panel;
    use crate::app::operations::folder_loading::allocate_folder_load_generation;
    use crate::domain::special_paths::{
        search_view_path, tag_view_path, COMPUTER_VIEW_ID, RECYCLE_BIN_VIEW_ID,
    };
    use crate::tabs::test_panel_snapshot;
    use std::sync::{atomic::Ordering::Relaxed, Arc};

    #[test]
    fn first_split_reloads_unfinished_folders_without_cancelling_the_source() {
        let mut left = test_panel_snapshot(r"C:\Folder");
        left.items = Arc::new(vec![crate::domain::file_entry::FileEntry {
            path: r"C:\Folder\file.txt".into(),
            name: "file.txt".into(),
            is_dir: false,
            size: 1,
            modified: 0,
            created: None,
            folder_cover: None,
            drive_info: None,
            sync_status: crate::domain::file_entry::SyncStatus::None,
            is_hidden: false,
            recycle_bin: None,
        }]);
        left.all_items = left.items.clone();
        left.total_items = left.items.len();
        left.generation = allocate_folder_load_generation();
        let original = left.folder_load_generation.clone();
        original.store(left.generation, Relaxed);
        let mut complete = left.clone();
        assert!(!prepare_first_inactive_panel(&mut complete, true, false));
        assert!(Arc::ptr_eq(&complete.items, &left.items));

        for (loading, pending, sorting, final_pending) in [
            (true, false, false, false),
            (false, true, false, false),
            (false, false, true, false),
            (false, false, false, true),
        ] {
            left.is_loading_folder = loading;
            left.pending_items_rebuild = pending;
            left.inactive_final_items_rebuild_pending = final_pending;
            let mut right = left.clone();
            assert!(prepare_first_inactive_panel(&mut right, true, sorting));
            assert!(right.loaded_path.is_empty());
            assert_eq!(left.loaded_path, left.path);
            assert!(Arc::ptr_eq(
                &left.current_generation,
                &right.current_generation
            ));
            assert!(!Arc::ptr_eq(&original, &right.folder_load_generation));
            assert_eq!(original.load(Relaxed), left.generation);
        }
    }

    #[test]
    fn first_split_preserves_completed_folders_startup_and_virtual_views() {
        let mut panel = test_panel_snapshot(r"C:\Folder");
        assert!(!prepare_first_inactive_panel(&mut panel, true, false));
        assert_eq!(panel.loaded_path, panel.path);
        panel.is_loading_folder = true;
        assert!(!prepare_first_inactive_panel(&mut panel, false, true));
        for path in [
            COMPUTER_VIEW_ID,
            RECYCLE_BIN_VIEW_ID,
            &tag_view_path(1),
            &search_view_path(1, r"C:\Folder"),
        ] {
            let mut panel = test_panel_snapshot(path);
            panel.is_loading_folder = true;
            assert!(!prepare_first_inactive_panel(&mut panel, true, true));
            assert_eq!(panel.loaded_path, path);
        }
    }
}
