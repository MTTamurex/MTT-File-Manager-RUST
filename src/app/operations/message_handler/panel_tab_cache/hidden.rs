use super::{discard_outer_listing, discard_snapshot_listing, is_filesystem_panel_path};
use crate::app::dual_panel::PanelSnapshot;
use crate::app::operations::folder_loading::allocate_folder_load_generation;
use crate::app::state::ImageViewerApp;
use crate::domain::network_path::unc_server_name;
use crate::tabs::TabManager;

#[cfg(test)]
mod tests;

fn listing_uses_hidden_filter(path: &str) -> bool {
    // UNC servers skip filesystem probes, but share enumeration uses show_hidden.
    is_filesystem_panel_path(path) || unc_server_name(path).is_some()
}

fn discard_folder(snapshot: &mut PanelSnapshot) -> bool {
    if !listing_uses_hidden_filter(&snapshot.path) {
        return false;
    }
    discard_snapshot_listing(snapshot);
    snapshot.miller_columns.clear_selection_anchors();
    true
}

fn discard_saved_folders(tabs: &mut TabManager, previous: bool, requested: bool) -> bool {
    if previous == requested {
        return false;
    }

    // The filter applies at enumeration, including when the last batch was
    // empty. Retire every saved copy, even a pinned tab dormant in single mode.
    for tab in &mut tabs.tabs {
        if listing_uses_hidden_filter(&tab.path) {
            discard_outer_listing(tab);
            tab.clear_stored_listing_selection();
            tab.is_loading_folder = false;
            tab.generation = allocate_folder_load_generation();
        }
        if let Some(snapshot) = &mut tab.dual_panel_inactive_state {
            discard_folder(snapshot);
        }
        if let Some(panels) = &mut tab.dual_panel_tabs {
            for inner in panels.left.tabs.iter_mut().chain(&mut panels.right.tabs) {
                discard_folder(&mut inner.snapshot);
            }
        }
    }
    true
}

impl ImageViewerApp {
    pub(in crate::app::operations) fn prepare_hidden_listing_change(&mut self) -> bool {
        // The tree still has the last applied setting until the reload starts.
        if !discard_saved_folders(
            &mut self.tab_manager,
            self.sidebar_tree.show_hidden(),
            self.show_hidden_files,
        ) {
            return false;
        }
        if listing_uses_hidden_filter(&self.navigation_state.current_path) {
            // Copy and cut can still use the menu's targets after rows disappear.
            if self.context_menu.origin.uses_file_view_location() {
                self.context_menu.close();
            }
            self.clear_incomplete_listing();
            self.close_embedded_preview_for_selection_change();
            self.update_video_visibility();
        }
        true
    }

    pub(in crate::app::operations) fn reload_inactive_for_hidden_change(&mut self) {
        // A soft refresh would keep hidden rows and their selection visible
        // until the replacement finished. Start with the invalidated snapshot.
        if self
            .dual_panel_inactive_state
            .as_mut()
            .is_some_and(discard_folder)
            && self.dual_panel_enabled
        {
            self.with_inactive_panel(Self::load_folder_for_inactive);
        }
    }
}
