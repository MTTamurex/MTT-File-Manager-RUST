use crate::app::dual_panel::PanelSnapshot;
use crate::app::state::FolderLoadError;
use crate::domain::file_entry::FileEntry;
use crate::tabs::TabState;
use std::sync::Arc;

pub(super) fn restore_active_listing(
    tab: &mut TabState,
    items: &mut Arc<Vec<FileEntry>>,
    all_items: &mut Arc<Vec<FileEntry>>,
    folder_load_error: &mut Option<FolderLoadError>,
) {
    // Cached tabs skip load_folder, so discard the outgoing error here.
    // A failed folder has an empty listing and is retried on return.
    *folder_load_error = None;
    *items = tab.restore_items_snapshot();
    *all_items = std::mem::take(&mut tab.all_items);
    tab.items_snapshot_compact = false;
}

/// Restored group tabs have no listing or previous load request. Unlike an
/// already loaded empty folder, they must load when their workspace is selected.
pub(super) fn inactive_panel_needs_load(snapshot: &PanelSnapshot) -> bool {
    needs_load(
        snapshot.is_loading_folder,
        snapshot.loaded_path.is_empty(),
        snapshot.items.is_empty() && snapshot.all_items.is_empty(),
        snapshot.folder_load_error.is_some(),
    )
}

fn needs_load(loading: bool, never_requested: bool, empty: bool, failed: bool) -> bool {
    loading || (never_requested && empty && !failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabs::TabManager;

    #[test]
    fn cached_tabs_do_not_inherit_access_denied() {
        let mut tabs = TabManager::new_at_path(r"C:\Restricted");
        let mut items = Arc::default();
        let mut all_items = Arc::default();
        for (path, compact) in [(r"C:\FolderA", true), (r"C:\FolderB", false)] {
            let index = tabs.new_background_tab_at(path).unwrap();
            let file = std::path::Path::new(path).join("file.txt");
            let rows = Arc::new(vec![FileEntry::from_path(file, false)]);
            let tab = &mut tabs.tabs[index];
            tab.all_items = rows.clone();
            tab.items_snapshot_compact = compact;
            if !compact {
                tab.items = rows.clone();
            }

            let mut error = Some(FolderLoadError::access_denied(
                tabs.active().path.clone().into(),
            ));
            tabs.switch_to(index);
            restore_active_listing(tabs.active_mut(), &mut items, &mut all_items, &mut error);

            assert!(error.is_none());
            assert!(Arc::ptr_eq(&items, &rows));
            assert!(Arc::ptr_eq(&all_items, &rows));
            tabs.switch_to(0);
        }
    }

    #[test]
    fn unvisited_group_panel_loads_on_workspace_selection() {
        assert!(needs_load(false, true, true, false));
    }

    #[test]
    fn completed_empty_folder_does_not_reload_on_every_selection() {
        assert!(!needs_load(false, false, true, false));
        assert!(needs_load(true, false, true, false));
    }

    #[test]
    fn failed_or_populated_panel_is_not_retried_implicitly() {
        assert!(!needs_load(false, true, true, true));
        assert!(!needs_load(false, true, false, false));
    }
}
