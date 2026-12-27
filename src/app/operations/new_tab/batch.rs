use crate::app::{dual_panel::ActivePanel, ImageViewerApp};
use std::path::Path;

/// At capacity a later folder can still be the first usable destination.
/// Once we have one, further matches cannot affect which tab gets focus.
fn open_batch(
    paths: &[String],
    reuse: bool,
    mut open: impl FnMut(&str) -> Option<usize>,
) -> (Option<usize>, bool) {
    let mut first = None;
    let mut full = false;
    for path in paths {
        if let Some(index) = open(path) {
            first.get_or_insert(index);
        } else {
            full = true;
        }
        if full && (!reuse || first.is_some()) {
            break;
        }
    }
    (first, full)
}

impl ImageViewerApp {
    pub fn dual_panel_add_tab(&mut self, panel: ActivePanel) -> bool {
        if !self.dual_panel_enabled || self.tab_navigation_blocked() {
            return false;
        }
        let current_path = if panel == self.dual_panel_active {
            self.navigation_state.current_path.as_str()
        } else {
            self.dual_panel_inactive_path()
                .unwrap_or(&self.navigation_state.current_path)
        };
        let path = self
            .tab_preferences
            .location
            .resolve(current_path, &self.tab_preferences.custom_path);
        let ctrl = self.ui_ctx.input(|input| input.modifiers.ctrl);
        self.open_tab_batch(Some(panel), &[path], ctrl, false)
    }

    /// Paths and modifiers must be captured before changing the source tab.
    pub(crate) fn open_locations_in_new_tabs(
        &mut self,
        panel: ActivePanel,
        paths: &[String],
        ctrl: bool,
    ) -> bool {
        self.open_tab_batch(
            self.dual_panel_enabled.then_some(panel),
            paths,
            ctrl,
            self.tab_preferences.reuse_open_tabs,
        )
    }

    /// Dragged folders released on the empty part of a tab strip open as new
    /// tabs, like links dropped on a browser's tab strip: `None` for the main
    /// strip, `Some(panel)` for a dual-panel strip. Files are ignored.
    pub(crate) fn open_dragged_folders_in_new_tabs(&mut self, panel: Option<ActivePanel>) {
        let single_folder =
            self.drag_payload_paths.len() == 1 && self.drag_payload_is_single_directory;
        let folders: Vec<String> = self
            .drag_payload_paths
            .iter()
            .filter(|path| !crate::domain::file_entry::is_path_inside_archive(path))
            .filter(|path| {
                if single_folder {
                    return true;
                }
                // Items dragged from the other pane are not in this listing:
                // ask the filesystem once, on release.
                match self.items.iter().find(|item| &item.path == *path) {
                    Some(item) => item.is_dir && !item.is_archive(),
                    None => path.is_dir(),
                }
            })
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        let ctrl = self.ui_ctx.input(|input| input.modifiers.ctrl);
        // Tab navigation is blocked while a drag is active.
        self.cancel_item_drag();
        if folders.is_empty() {
            return;
        }
        self.open_tab_batch(panel, &folders, ctrl, self.tab_preferences.reuse_open_tabs);
    }

    /// Explicit New Tab actions always request a fresh tab, even when their
    /// configured starting location happens to be open already.
    pub(super) fn open_tab_batch(
        &mut self,
        panel: Option<ActivePanel>,
        paths: &[String],
        ctrl: bool,
        reuse: bool,
    ) -> bool {
        if paths.is_empty() {
            return false;
        }
        self.sync_to_tab();
        let (first, full) = open_batch(paths, reuse, |path| {
            let destination = self.resolve_network_location_path(Path::new(path));
            // Check before capacity, including tabs appended earlier in this batch.
            if reuse {
                if let Some(index) = self
                    .tab_manager
                    .matching_tab(panel, &destination.to_string_lossy())
                {
                    return Some(index);
                }
            }
            match panel {
                Some(panel) => self.append_panel_tab(panel, &destination.to_string_lossy()),
                None => self.append_main_tab(&destination),
            }
        });
        if full {
            let max = if panel.is_some() {
                crate::tabs::MAX_PANEL_TABS
            } else {
                crate::tabs::MAX_TABS
            };
            self.notifications
                .warning(rust_i18n::t!("tabs.max_reached", max = max).to_string());
        }
        let Some(index) = first else { return false };
        if self.tab_preferences.should_activate_new_tab(ctrl) {
            if let Some(panel) = panel {
                let selected = self
                    .tab_manager
                    .active()
                    .dual_panel_tabs
                    .as_ref()
                    .is_some_and(|tabs| tabs.panel(panel).active_tab == index);
                if !selected {
                    return self.dual_panel_select_tab(panel, index);
                }
                if self.dual_panel_active != panel {
                    self.dual_panel_switch_active();
                }
            } else if self.tab_manager.active_tab != index {
                self.tab_manager.switch_to(index);
                self.sync_from_tab();
                self.sync_to_tab();
                self.update_video_visibility();
            }
        }
        self.save_preferences();
        true
    }

    fn append_main_tab(&mut self, destination: &Path) -> Option<usize> {
        let view_mode = self.new_tab_view_mode();
        let index = self
            .tab_manager
            .new_background_tab_at(&destination.to_string_lossy())?;
        let modified = self.resolve_destination_folder_modified_hint(destination);
        let created = self.resolve_destination_folder_created_hint(destination);
        let tab = &mut self.tab_manager.tabs[index];
        tab.view_mode = view_mode;
        tab.sort_mode = self.sort_mode;
        tab.sort_descending = self.sort_descending;
        tab.folders_position = self.folders_position;
        tab.current_folder_modified_hint = modified;
        tab.current_folder_created_hint = created;
        Some(index)
    }

    fn append_panel_tab(&mut self, panel: ActivePanel, destination: &str) -> Option<usize> {
        if !self
            .tab_manager
            .active()
            .dual_panel_tabs
            .as_ref()?
            .can_add_tab()
        {
            return None;
        }
        // Capture settings from the physical origin without focusing it.
        let snapshot = if panel == self.dual_panel_active {
            self.new_panel_tab_snapshot(destination)
        } else {
            self.with_inactive_panel(|app| app.new_panel_tab_snapshot(destination))?
        };
        self.tab_manager
            .active_mut()
            .dual_panel_tabs
            .as_mut()?
            .add_background_tab(panel, snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabs::TabManager;

    #[test]
    fn full_strip_skips_unavailable_folders_but_still_reuses_the_first_match() {
        let mut tabs = TabManager::new_at_path("C:\\");
        while tabs.can_add_tab() {
            tabs.new_background_tab_at("D:\\");
        }
        let paths = ["E:\\".into(), "D:\\".into(), "C:\\".into()];
        assert_eq!(
            open_batch(&paths, true, |path| tabs.matching_tab(None, path)),
            (Some(1), true)
        );
        assert_eq!(
            open_batch(&paths, false, |path| tabs.new_background_tab_at(path)),
            (None, true)
        );
        assert_eq!(tabs.active_tab, 0);
    }
}
