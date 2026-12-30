use crate::app::ImageViewerApp;
use crate::domain::file_entry::{FoldersPosition, GroupMode, SortMode, ViewMode};
use crate::tabs::TabState;

fn inherited_view_mode(current: ViewMode, normal: ViewMode, folder_specific: bool) -> ViewMode {
    if folder_specific {
        normal
    } else {
        current
    }
}

pub(super) struct NewTabView {
    pub view_mode: ViewMode,
    pub sort_mode: SortMode,
    pub sort_descending: bool,
    pub folders_position: FoldersPosition,
    pub group_mode: GroupMode,
    pub group_descending: bool,
}

impl NewTabView {
    pub(super) fn apply_to(&self, tab: &mut TabState) {
        tab.view_mode = self.view_mode;
        tab.sort_mode = self.sort_mode;
        tab.sort_descending = self.sort_descending;
        tab.folders_position = self.folders_position;
        tab.group_mode = self.group_mode;
        tab.group_descending = self.group_descending;
    }
}

impl ImageViewerApp {
    /// A new tab opened from an editable exception starts with the shared
    /// defaults. Its destination's own preferences are applied on restore.
    pub(super) fn new_tab_view(&self) -> NewTabView {
        if self.editable_folder_view().is_some() {
            return NewTabView {
                view_mode: self.view_mode_normal,
                sort_mode: self.sort_mode_normal,
                sort_descending: self.sort_descending_normal,
                folders_position: self.folders_position_normal,
                group_mode: self.group_mode_normal,
                group_descending: self.group_descending_normal,
            };
        }
        NewTabView {
            view_mode: inherited_view_mode(
                self.view_mode,
                self.view_mode_normal,
                self.current_folder_locked,
            ),
            sort_mode: self.sort_mode,
            sort_descending: self.sort_descending,
            folders_position: self.folders_position,
            group_mode: self.group_mode,
            group_descending: self.group_descending,
        }
    }

    pub(crate) fn change_view_mode(&mut self, mode: ViewMode) -> bool {
        if self.current_folder_locked || self.view_mode == mode {
            return false;
        }
        self.view_mode = mode;
        if !self.save_view_change(|app| app.view_mode_normal = mode) {
            return false;
        }
        self.finish_view_mode_change();
        true
    }

    pub(super) fn finish_view_mode_change(&mut self) {
        self.watch_current_folder();
        let selection_is_outside_current_folder = self
            .selected_file
            .as_ref()
            .is_some_and(|selected| !self.items.iter().any(|item| item.path == selected.path));
        if self.view_mode != ViewMode::Miller && selection_is_outside_current_folder {
            self.clear_file_view_selection();
        }
        self.cancel_unused_sizes_after_view_change();
    }

    pub(crate) fn cancel_unused_sizes_after_view_change(&mut self) {
        // Details and Grid can share the same pending scans in this listing.
        let uses_sizes = match self.view_mode {
            ViewMode::List => true,
            ViewMode::Grid => self.explorer_preferences.grid.show_folder_sizes,
            ViewMode::ColumnList | ViewMode::Miller => false,
        };
        if !uses_sizes {
            self.folder_size_state.cancel_batch();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabs::TabManager;

    const MODES: [ViewMode; 4] = [
        ViewMode::Grid,
        ViewMode::List,
        ViewMode::ColumnList,
        ViewMode::Miller,
    ];

    #[test]
    fn new_tab_ignores_locked_source_mode_and_uses_normal_mode() {
        for current in MODES {
            for normal in MODES {
                assert_eq!(inherited_view_mode(current, normal, true), normal);
            }
        }
    }

    #[test]
    fn new_tab_preserves_unlocked_source_even_if_global_normal_differs() {
        // The two panels may have different unlocked view modes.
        for current in MODES {
            for normal in MODES {
                assert_eq!(inherited_view_mode(current, normal, false), current);
            }
        }
    }

    #[test]
    fn new_tabs_from_locked_grid_do_not_change_source_or_existing_tab_modes() {
        for activate in [false, true] {
            let mut tabs = TabManager::new_at_path("C:\\");
            tabs.active_mut().view_mode = ViewMode::Grid;
            let inherited = inherited_view_mode(tabs.active().view_mode, ViewMode::List, true);
            let first = tabs.new_background_tab_at("D:\\").unwrap();
            tabs.tabs[first].view_mode = inherited;
            let second = tabs.new_background_tab_at("E:\\").unwrap();
            tabs.tabs[second].view_mode = inherited;

            assert_eq!(tabs.active_tab, 0);
            if activate {
                tabs.switch_to(first);
            }
            assert_eq!(tabs.tabs[first].view_mode, ViewMode::List);
            assert_eq!(tabs.tabs[second].view_mode, ViewMode::List);
            assert_eq!(tabs.tabs[0].view_mode, ViewMode::Grid);

            // Switching among existing tabs must not recalculate their modes.
            tabs.switch_to(0);
            assert_eq!(tabs.active().view_mode, ViewMode::Grid);
            tabs.switch_to(second);
            assert_eq!(tabs.active().view_mode, ViewMode::List);
        }
    }
}
