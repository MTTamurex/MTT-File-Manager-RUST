use super::folder_loading::tab_listing_path;
use crate::app::dual_panel::{ActivePanel, PanelSnapshot};
use crate::app::state::ImageViewerApp;
use crate::application::navigation::NavigationHistory;
use crate::infrastructure::directory_dirty_registry::DirectoryDirtyRegistry;
use crate::tabs::MAX_PANEL_TABS;
use std::path::Path;
use std::sync::Arc;

pub(super) fn shared_listing_needs_reload(
    inactive: &PanelSnapshot,
    restored_folder: &Path,
    dirty: &DirectoryDirtyRegistry,
) -> bool {
    // Each mark gets a unique version across the registry. Only the same
    // listing key can share it, even when both folders have pending changes.
    let Some(version) = dirty.version(restored_folder) else {
        return false;
    };
    inactive.live_read_version() != Some(version)
        && inactive.stale_listing_version(dirty) == Some(version)
}

impl ImageViewerApp {
    pub(crate) fn new_panel_tab_snapshot(&mut self, path: &str) -> PanelSnapshot {
        let mut snapshot = PanelSnapshot::from_app(self);
        let view = self.new_tab_view();
        snapshot.view_mode = view.view_mode;
        snapshot.sort_mode = view.sort_mode;
        snapshot.sort_descending = view.sort_descending;
        snapshot.folders_position = view.folders_position;
        snapshot.group_mode = view.group_mode;
        snapshot.group_descending = view.group_descending;
        snapshot.temporary_grid_layout = None;
        // The source lock does not describe this new destination. Its own lock
        // will be resolved by restore_panel_tab_snapshot when activated.
        snapshot.current_folder_locked = false;
        let path = path.to_owned();

        snapshot.path_input = path.clone();
        snapshot.path = path.clone();
        snapshot.current_folder_modified_hint =
            self.resolve_destination_folder_modified_hint(std::path::Path::new(&path));
        snapshot.current_folder_created_hint =
            self.resolve_destination_folder_created_hint(std::path::Path::new(&path));
        snapshot.is_computer_view = path == crate::domain::special_paths::COMPUTER_VIEW_ID;
        snapshot.is_recycle_bin_view = path == crate::domain::special_paths::RECYCLE_BIN_VIEW_ID;
        snapshot.navigation = NavigationHistory::new(path);
        snapshot.items = Arc::new(Vec::new());
        snapshot.all_items = Arc::new(Vec::new());
        snapshot.items_revision = snapshot.items_revision.wrapping_add(1);
        snapshot.items_snapshot_compact = false;
        snapshot.total_items = 0;
        snapshot.listing_dirty_version = None;
        snapshot.is_loading_folder = false;
        snapshot.folder_load_error = None;
        snapshot.selected_item = None;
        snapshot.selected_file = None;
        snapshot.multi_selection.clear();
        snapshot.selection_anchor = None;
        snapshot.rectangle_selection_state = None;
        snapshot.scroll_offset_y = 0.0;
        snapshot.scroll_offset_x = 0.0;
        snapshot.last_scroll_offset = 0.0;
        snapshot.last_scroll_time =
            std::time::Instant::now() - crate::app::state::THUMBNAIL_SCROLL_SETTLING_DURATION;
        snapshot.scroll_to_selected = false;
        snapshot.visible_index_range = None;
        snapshot.visible_paths_cache.clear();
        snapshot.visible_group_paths.clear();
        snapshot.visible_range_cached = None;
        snapshot.search_query.clear();
        snapshot.active_tag_filter = None;
        snapshot.selected_thumbnail = None;
        snapshot.selected_metadata = None;
        snapshot.selected_gif = None;
        snapshot.loaded_path.clear();
        snapshot.renaming_state = None;
        snapshot.focus_rename = false;
        snapshot.pending_all_items_clear = false;
        snapshot.hold_visible_items_until_load_complete = false;
        snapshot.pending_items_rebuild = false;
        snapshot.pending_items_count = 0;
        snapshot.inactive_final_items_rebuild_pending = false;
        snapshot.stale_items_snapshot = None;
        snapshot.generation =
            crate::app::operations::folder_loading::allocate_folder_load_generation();
        snapshot.folder_load_generation =
            Arc::new(std::sync::atomic::AtomicUsize::new(snapshot.generation));
        snapshot.current_generation = self.current_generation.clone();
        snapshot
    }

    /// Returns whether this restore also restarted the other panel's listing.
    pub(super) fn restore_panel_tab_snapshot(&mut self, mut snapshot: PanelSnapshot) -> bool {
        self.cancel_sidebar_edits();
        self.context_menu.close();
        let old_path = self.navigation_state.current_path.clone();
        self.leave_tab_stream();
        // The incoming tab can have older rows, while the other panel may
        // already be reading the version that will replace them.
        if self.is_loading_folder && !crate::domain::special_paths::is_virtual_path(&old_path) {
            let old_folder = tab_listing_path(&old_path);
            if !self.directory_dirty_registry.is_dirty(&old_folder) {
                self.directory_dirty_registry.mark_dirty(&old_folder);
            }
        }

        let restored_path = snapshot.path.clone();
        let restart_incomplete_load = snapshot.is_loading_folder;
        let needs_listing = snapshot.needs_listing_on_restore();
        let current_outer_tab_id = self.tab_manager.active().id;
        let folder = tab_listing_path(&restored_path);
        let snapshot_has_listing = !snapshot.items.is_empty() || !snapshot.all_items.is_empty();
        let probe_cache = snapshot_has_listing
            && !restart_incomplete_load
            && !crate::domain::special_paths::is_virtual_path(&restored_path);
        let (path_is_dirty, path_is_stale, service_checked) =
            self.tab_path_staleness(&folder, snapshot.pending_listing_version(), probe_cache);
        if path_is_stale && !path_is_dirty {
            log::info!(
                "[PANEL-TAB] Cached directory changed while inactive; reloading (service_checked={})",
                service_checked
            );
            self.directory_dirty_registry.mark_dirty(&folder);
            self.directory_cache.invalidate(&folder);
        }
        let restored_path_needs_reload = path_is_dirty || path_is_stale;
        // Decide before the active scan can publish and clear the shared version.
        let reload_other = self
            .dual_panel_inactive_state
            .as_ref()
            .is_some_and(|other| {
                shared_listing_needs_reload(other, &folder, &self.directory_dirty_registry)
            });

        if self.media_preview_owner_tab_id == Some(current_outer_tab_id) {
            self.destroy_media_preview();
        }

        self.invalidate_active_items_rebuild();

        let shared_generation = self.current_generation.clone();
        snapshot.leave_saved_stream();
        snapshot.generation =
            crate::app::operations::folder_loading::allocate_folder_load_generation();
        snapshot.folder_load_generation =
            Arc::new(std::sync::atomic::AtomicUsize::new(snapshot.generation));
        snapshot.current_generation = shared_generation;
        snapshot.restore_from_storage();
        snapshot.is_loading_folder = false;
        snapshot.apply_to(self);
        self.spawn_folder_meta_resolve_if_needed(
            std::path::Path::new(&restored_path),
            &restored_path,
        );
        self.sync_thumbnail_generation_gate();
        self.visible_group_paths.clear();

        let path_changed = self.navigation_state.current_path != old_path;
        if path_changed {
            if self.dual_panel_enabled {
                self.prune_thumbnail_pipeline_for_dual_panel_navigation("panel-tab-switch");
            } else {
                self.discard_thumbnail_pipeline_for_navigation("panel-tab-switch", true);
            }
        }

        self.apply_folder_lock_on_tab_restore();
        self.reveal_restored_gallery_selection();
        self.watch_current_folder();

        if needs_listing || restored_path_needs_reload {
            self.loaded_path.clear();
            if self.navigation_state.is_computer_view {
                self.setup_computer_view();
            } else if self.navigation_state.is_recycle_bin_view {
                self.setup_recycle_bin_view();
            } else if let Some(tag_id) = crate::domain::special_paths::tag_id_from_view_path(
                &self.navigation_state.current_path,
            ) {
                self.setup_tag_view(tag_id);
            } else if !crate::domain::special_paths::is_virtual_path(
                &self.navigation_state.current_path,
            ) {
                self.load_folder(false);
            }
        }

        if reload_other {
            self.with_inactive_panel(Self::reload_folder_for_inactive);
        }

        if self.show_preview_panel && self.needs_selected_preview_preparation() {
            self.update_selected_thumbnail();
        }
        reload_other
    }

    fn focus_panel_for_tab_action(&mut self, panel: ActivePanel) {
        if self.dual_panel_active != panel {
            self.dual_panel_switch_active();
        }
    }

    pub fn dual_panel_select_tab(&mut self, panel: ActivePanel, index: usize) -> bool {
        if !self.dual_panel_enabled {
            return false;
        }

        self.sync_to_tab();
        self.focus_panel_for_tab_action(panel);

        let target = {
            let Some(tabs) = self.tab_manager.active_mut().dual_panel_tabs.as_mut() else {
                return false;
            };
            let panel_tabs = tabs.panel_mut(panel);
            if !panel_tabs.select(index) {
                return true;
            }
            panel_tabs.active().map(|tab| tab.snapshot.clone())
        };
        let Some(target) = target else {
            return false;
        };

        self.restore_panel_tab_snapshot(target);
        self.sync_to_tab();
        self.update_video_visibility();
        self.save_preferences();
        true
    }

    pub(crate) fn dual_panel_move_tab(&mut self, panel: ActivePanel, from: usize, gap: usize) {
        if !self.dual_panel_enabled {
            return;
        }
        self.sync_to_tab();
        let changed = self
            .tab_manager
            .active_mut()
            .dual_panel_tabs
            .as_mut()
            .is_some_and(|tabs| tabs.panel_mut(panel).move_tab_to_gap(from, gap));
        if changed {
            self.save_preferences();
        }
    }

    pub fn dual_panel_add_tab_at(&mut self, panel: ActivePanel, path: &str) -> bool {
        self.dual_panel_add_tab_to_path(panel, path)
    }

    fn dual_panel_add_tab_to_path(&mut self, panel: ActivePanel, target_path: &str) -> bool {
        if !self.dual_panel_enabled {
            return false;
        }

        // The destination can belong to the other pane. Capture its source
        // metadata before changing focus and replacing the source listing.
        let source_path = std::path::Path::new(target_path);
        let source_hints = (
            self.resolve_destination_folder_modified_hint(source_path),
            self.resolve_destination_folder_created_hint(source_path),
        );
        self.sync_to_tab();
        self.focus_panel_for_tab_action(panel);

        if !self
            .tab_manager
            .active()
            .dual_panel_tabs
            .as_ref()
            .is_some_and(|tabs| tabs.can_add_tab())
        {
            self.notifications
                .warning(rust_i18n::t!("tabs.max_reached", max = MAX_PANEL_TABS).to_string());
            return false;
        }

        let mut snapshot = self.new_panel_tab_snapshot(target_path);
        snapshot.current_folder_modified_hint =
            source_hints.0.or(snapshot.current_folder_modified_hint);
        snapshot.current_folder_created_hint =
            source_hints.1.or(snapshot.current_folder_created_hint);
        let index = {
            let tabs = self
                .tab_manager
                .active_mut()
                .dual_panel_tabs
                .as_mut()
                .expect("dual panel tabs are initialized when dual mode is active");
            tabs.add_tab(panel, snapshot)
        };
        let Some(index) = index else {
            return false;
        };

        let target = self
            .tab_manager
            .active()
            .dual_panel_tabs
            .as_ref()
            .and_then(|tabs| tabs.panel(panel).tabs.get(index))
            .map(|tab| tab.snapshot.clone());
        let Some(target) = target else {
            return false;
        };

        self.restore_panel_tab_snapshot(target);
        self.sync_to_tab();
        self.update_video_visibility();
        self.save_preferences();
        true
    }

    pub fn dual_panel_close_tab(&mut self, panel: ActivePanel, index: usize) -> bool {
        if !self.dual_panel_enabled {
            return false;
        }

        let Some(panel_tabs) = self
            .tab_manager
            .active()
            .dual_panel_tabs
            .as_ref()
            .map(|tabs| tabs.panel(panel))
        else {
            return false;
        };
        if index >= panel_tabs.tabs.len() {
            return false;
        }
        if panel_tabs.tabs[index].pinned {
            return false;
        }
        if panel_tabs.tabs.len() == 1 {
            self.focus_panel_for_tab_action(panel.other());
            self.dual_panel_disable();
            return true;
        }

        self.sync_to_tab();
        let closing_selected = self
            .tab_manager
            .active()
            .dual_panel_tabs
            .as_ref()
            .is_some_and(|tabs| tabs.panel(panel).active_tab == index);
        if closing_selected {
            self.focus_panel_for_tab_action(panel);
        }

        let was_active = self
            .tab_manager
            .active_mut()
            .dual_panel_tabs
            .as_mut()
            .and_then(|tabs| tabs.panel_mut(panel).close(index));
        let Some(was_active) = was_active else {
            return false;
        };

        if was_active {
            let target = self
                .tab_manager
                .active()
                .dual_panel_tabs
                .as_ref()
                .and_then(|tabs| tabs.panel(panel).active())
                .map(|tab| tab.snapshot.clone());
            if let Some(target) = target {
                self.restore_panel_tab_snapshot(target);
            }
        }

        self.sync_to_tab();
        self.update_video_visibility();
        self.save_preferences();
        true
    }
}
