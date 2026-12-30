use super::{is_valid_startup_folder_path, panel_listing, InitialListing};
use crate::app::dual_panel::{ActivePanel, PanelSnapshot};
use crate::app::ImageViewerApp;
use crate::application::navigation::NavigationHistory;
use crate::domain::file_entry::{FoldersPosition, GroupMode, SortMode, ViewMode};
use crate::domain::folder_lock::FolderLock;
use crate::domain::special_paths::{tag_id_from_view_path, COMPUTER_VIEW_ID};
use crate::tabs::TabState;
use std::collections::HashMap;

impl TabState {
    // Capture the workspace's side before the first split creates panel tabs
    // and temporarily selects the left pane.
    pub(in crate::app) fn legacy_panel_focus(&self) -> Option<ActivePanel> {
        (self.dual_panel_enabled && self.dual_panel_tabs.is_none())
            .then_some(self.dual_panel_active)
    }
}

// Legacy preferences store the inactive pane's view but no independent sort.
pub(super) struct LegacyPanelDefaults {
    pub view_mode: ViewMode,
    pub sort_mode: SortMode,
    pub sort_mode_computer: SortMode,
    pub sort_descending: bool,
    pub folders_position: FoldersPosition,
    pub group_mode: GroupMode,
    pub group_descending: bool,
}

impl LegacyPanelDefaults {
    pub(super) fn restore(
        self,
        panel: &mut PanelSnapshot,
        path: String,
        tag_exists: impl FnOnce(i64) -> bool,
        locks: &HashMap<String, FolderLock>,
    ) {
        let (path, tag) = match tag_id_from_view_path(&path) {
            Some(id) if tag_exists(id) => (path, Some(id)),
            None if is_valid_startup_folder_path(&path) => (path, None),
            _ => (COMPUTER_VIEW_ID.to_owned(), None),
        };
        let cloned_special_sort = panel.current_folder_locked
            || panel.is_computer_view
            || locks.contains_key(&panel.path);
        panel.is_computer_view = path == COMPUTER_VIEW_ID;
        panel.is_recycle_bin_view = false;
        panel.active_tag_filter = tag;
        panel.navigation = NavigationHistory::new(path.clone());
        panel.path_input.clone_from(&path);
        panel.path = path;
        panel.current_folder_created_hint = None;
        panel.current_folder_modified_hint = None;
        if panel.loaded_path != panel.path {
            panel.loaded_path.clear();
        }

        // This PC resolves its own lock at reveal. A copied lock would make
        // setup_computer_view replace the saved pane view with the global one.
        panel.current_folder_locked = false;
        panel.temporary_grid_layout = None;
        panel.view_mode = self.view_mode;
        if cloned_special_sort || panel.is_computer_view {
            panel.sort_mode = if panel.is_computer_view {
                self.sort_mode_computer
            } else {
                self.sort_mode
            };
            panel.sort_descending = self.sort_descending;
            panel.folders_position = self.folders_position;
            panel.group_mode = self.group_mode;
            panel.group_descending = self.group_descending;
        }
        panel.apply_startup_folder_lock(locks);
    }
}

impl ImageViewerApp {
    pub(in crate::app) fn restore_legacy_panels(
        &mut self,
        focused: ActivePanel,
        inactive_path: Option<String>,
        view_mode: ViewMode,
    ) {
        // The first split creates two copies with focus on the left. Select
        // the saved side before replacing the other copy's location.
        if self.dual_panel_active != focused {
            self.dual_panel_switch_active_for_restore();
        }
        let (Some(path), Some(panel)) = (inactive_path, self.dual_panel_inactive_state.as_mut())
        else {
            return;
        };
        let defaults = LegacyPanelDefaults {
            view_mode,
            sort_mode: self.sort_mode_normal,
            sort_mode_computer: self.sort_mode_computer,
            sort_descending: self.sort_descending_normal,
            folders_position: self.folders_position_normal,
            group_mode: self.group_mode_normal,
            group_descending: self.group_descending_normal,
        };
        defaults.restore(
            panel,
            path,
            |id| self.tag_definitions.contains_key(&id),
            &self.folder_locks,
        );
    }

    pub(in crate::app) fn start_legacy_inactive_folder(&mut self) {
        // Explorer and the final active folder have had first choice. Start
        // the other physical pane before any user focus switch at reveal.
        let Some(panel) = self.dual_panel_inactive_state.as_ref() else {
            return;
        };
        if panel_listing(panel) == InitialListing::Request {
            self.with_inactive_panel(Self::load_folder_for_inactive);
        }
    }
}
