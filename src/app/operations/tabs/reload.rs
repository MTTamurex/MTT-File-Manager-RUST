use crate::app::dual_panel::PanelSnapshot;
use crate::app::state::FolderLoadError;
use crate::domain::file_entry::FileEntry;
use crate::infrastructure::app_state_db::FolderCoverReadOutcome;
use crate::infrastructure::directory_dirty_registry::DirectoryDirtyRegistry;
use crate::tabs::TabState;
use std::path::PathBuf;
use std::sync::Arc;

// Outer tabs do not store these fields. Even a fresh load must capture its
// own visual sources when its first batch replaces the restored rows.
pub(super) fn reset_outgoing_load<Snapshot>(
    loaded_path: &mut String,
    pending_all_items_clear: &mut bool,
    hold_visible_items_until_load_complete: &mut bool,
    stale_items_snapshot: &mut Option<Snapshot>,
) {
    loaded_path.clear();
    *pending_all_items_clear = false;
    *hold_visible_items_until_load_complete = false;
    *stale_items_snapshot = None;
}

pub(super) fn restore_active_listing(
    tab: &mut TabState,
    items: &mut Arc<Vec<FileEntry>>,
    all_items: &mut Arc<Vec<FileEntry>>,
    selection_anchor: &mut Option<usize>,
    folder_load_error: &mut Option<FolderLoadError>,
) {
    // Cached tabs skip load_folder, so discard the outgoing error here.
    // A failed folder has an empty listing and is retried on return.
    *folder_load_error = None;
    *items = tab.restore_items_snapshot();
    *selection_anchor = tab
        .selection_anchor
        .take()
        .filter(|&index| index < items.len());
    *all_items = std::mem::take(&mut tab.all_items);
    tab.items_snapshot_compact = false;

    // An invalidated folder has no rows to validate a selection against.
    // Don't let the caller mistake a missing cache for a deleted cover.
    if items.is_empty()
        && all_items.is_empty()
        && !tab.path.is_empty()
        && !crate::domain::special_paths::is_virtual_path(&tab.path)
    {
        tab.clear_stored_listing_selection();
    }
}

/// Only a missing direct child in a settled, unfiltered listing warrants
/// checking a cover. The worker verifies the file before changing the preview.
pub(super) fn cover_for_hidden_selection(
    tab: &TabState,
    all_items: &[FileEntry],
    read_covers: impl FnOnce(&[PathBuf]) -> FolderCoverReadOutcome,
) -> Option<PathBuf> {
    let selected = tab.selected_file.as_ref()?;
    if selected.is_dir
        || tab.is_loading_folder
        || tab.pending_items_rebuild
        || tab.inactive_final_items_rebuild_pending
        || all_items.is_empty()
        || tab.path.is_empty()
        || tab.is_computer_view
        || tab.is_recycle_bin_view
        || crate::domain::special_paths::is_virtual_path(&tab.path)
        || crate::domain::network_path::unc_server_name(&tab.path).is_some()
        || crate::domain::file_entry::is_path_inside_archive(&selected.path)
    {
        return None;
    }

    let folder = super::tab_listing_path(&tab.path);
    if selected.path.parent() != Some(folder.as_ref())
        || all_items.iter().any(|item| item.path == selected.path)
    {
        return None;
    }

    let folder = folder.into_owned();
    match read_covers(std::slice::from_ref(&folder)) {
        FolderCoverReadOutcome::Completed(covers) => {
            (covers.get(&folder) == Some(&selected.path)).then_some(folder)
        }
        FolderCoverReadOutcome::Busy | FolderCoverReadOutcome::Failed => Some(folder),
    }
}

impl TabState {
    pub(in crate::app::operations) fn clear_stored_listing_selection(&mut self) {
        self.selected_item = None;
        self.selection_anchor = None;
        self.selected_file = None;
        self.multi_selection.clear();
        self.scroll_to_selected = false;
        self.selected_thumbnail = None;
        self.selected_metadata = None;
        self.selected_gif = None;
    }
}

/// Restored group tabs have no listing or previous load request. Unlike an
/// already loaded empty folder, they must load when their workspace is selected.
pub(super) fn inactive_panel_needs_load(
    snapshot: &PanelSnapshot,
    dirty: &DirectoryDirtyRegistry,
) -> bool {
    needs_load(
        snapshot.is_loading_folder,
        snapshot.loaded_path.is_empty(),
        snapshot.items.is_empty() && snapshot.all_items.is_empty(),
        snapshot.folder_load_error.is_some(),
    ) || snapshot.stale_listing_version(dirty).is_some()
}

impl PanelSnapshot {
    pub(in crate::app::operations) fn stale_listing_version(
        &self,
        dirty: &DirectoryDirtyRegistry,
    ) -> Option<u64> {
        if self.path.is_empty()
            || self.is_computer_view
            || self.is_recycle_bin_view
            || crate::domain::special_paths::is_virtual_path(&self.path)
        {
            return None;
        }
        // A pending final sort already covers the version its scan observed.
        dirty
            .version(&super::tab_listing_path(&self.path))
            .filter(|&version| self.pending_listing_version() != Some(version))
    }
}

fn needs_load(loading: bool, never_requested: bool, empty: bool, failed: bool) -> bool {
    loading || (never_requested && empty && !failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::state::FolderLoadErrorKind;
    use crate::domain::special_paths::{
        search_view_path, tag_view_path, COMPUTER_VIEW_ID, RECYCLE_BIN_VIEW_ID,
    };
    use crate::tabs::{test_panel_snapshot, TabManager};
    use std::path::Path;
    use std::sync::atomic::Ordering::Relaxed;

    fn select_file(tab: &mut TabState) -> FileEntry {
        let file = FileEntry {
            path: std::path::Path::new(&tab.path).join("file.jpg"),
            name: "file.jpg".into(),
            is_dir: false,
            size: 1,
            modified: 0,
            created: None,
            folder_cover: None,
            drive_info: None,
            sync_status: crate::domain::file_entry::SyncStatus::None,
            is_hidden: false,
            recycle_bin: None,
        };
        tab.selected_item = Some(0);
        tab.selected_file = Some(file.clone());
        tab.selected_metadata = Some((file.path.clone(), Default::default()));
        tab.multi_selection.insert(file.path.clone());
        tab.scroll_to_selected = true;
        file
    }

    fn unexpected_cover_read(_: &[PathBuf]) -> FolderCoverReadOutcome {
        panic!("this listing does not warrant a cover lookup")
    }

    #[test]
    fn switching_tabs_discards_both_stages_of_a_soft_reload() {
        for (mut pending_clear, mut snapshot) in [(true, None), (false, Some("old.jpg"))] {
            let mut loaded_path = String::from(r"C:\FolderA");
            let mut hold_visible = true;
            reset_outgoing_load(
                &mut loaded_path,
                &mut pending_clear,
                &mut hold_visible,
                &mut snapshot,
            );

            assert!(loaded_path.is_empty());
            assert!(!pending_clear && !hold_visible);
            assert!(snapshot.is_none());
        }
    }

    #[test]
    fn invalidated_folder_drops_selection_before_cover_validation() {
        let mut tab = TabState::new_at_path(0, r"C:\Folder");
        select_file(&mut tab);
        tab.selection_anchor = Some(0);
        let mut anchor = Some(2);
        tab.multi_selection.insert(r"C:\Folder\other.txt".into());
        tab.search_query = "file".into();
        tab.active_tag_filter = Some(7);
        tab.sort_descending = true;

        restore_active_listing(
            &mut tab,
            &mut Arc::default(),
            &mut Arc::default(),
            &mut anchor,
            &mut None,
        );

        assert!(anchor.is_none() && tab.selection_anchor.is_none());
        assert!(tab.selected_file.is_none() && tab.selected_item.is_none());
        assert!(tab.multi_selection.is_empty());
        assert!(tab.selected_metadata.is_none() && !tab.scroll_to_selected);
        assert_eq!(tab.search_query, "file");
        assert_eq!(tab.active_tag_filter, Some(7));
        assert!(tab.sort_descending);
    }

    #[test]
    fn empty_filtered_results_and_virtual_tabs_keep_their_selection() {
        for path in [
            r"C:\Folder",
            COMPUTER_VIEW_ID,
            RECYCLE_BIN_VIEW_ID,
            &tag_view_path(7),
            &search_view_path(1, r"C:\Folder"),
        ] {
            let mut tab = TabState::new_at_path(0, path);
            let file = select_file(&mut tab);
            if path == r"C:\Folder" {
                tab.search_query = "missing".into();
                tab.all_items = Arc::new(vec![file.clone()]);
            }
            let unfiltered = tab.all_items.clone();
            let mut items = Arc::default();
            let mut all_items = Arc::default();
            restore_active_listing(&mut tab, &mut items, &mut all_items, &mut None, &mut None);
            assert!(items.is_empty());
            assert!(Arc::ptr_eq(&all_items, &unfiltered));
            assert_eq!(
                cover_for_hidden_selection(&tab, &all_items, unexpected_cover_read),
                None
            );
            assert_eq!(tab.selected_file.as_ref().unwrap().path, file.path);
            assert!(tab.multi_selection.contains(&file.path));
        }
    }

    #[test]
    fn missing_selection_checks_only_a_matching_or_unreadable_cover() {
        use FolderCoverReadOutcome::{Busy, Completed, Failed};

        let mut tab = TabState::new_at_path(0, r"C:\Folder");
        let selected = select_file(&mut tab);
        let folder = PathBuf::from(&tab.path);
        let other = folder.join("other.jpg");
        tab.all_items = Arc::new(vec![FileEntry {
            path: other.clone(),
            name: "other.jpg".into(),
            ..selected.clone()
        }]);
        tab.items_snapshot_compact = true;
        let mut all_items = Arc::default();
        restore_active_listing(
            &mut tab,
            &mut Arc::default(),
            &mut all_items,
            &mut None,
            &mut None,
        );

        let check = |result| cover_for_hidden_selection(&tab, &all_items, |_| result);
        let saved = |path| Completed([(folder.clone(), path)].into());
        assert_eq!(check(saved(selected.path)), Some(folder.clone()));
        assert_eq!(check(saved(other)), None);
        assert_eq!(check(Completed(Default::default())), None);
        assert_eq!(check(Busy), Some(folder.clone()));
        assert_eq!(check(Failed), Some(folder));

        let skip = |tab: &TabState| {
            assert_eq!(
                cover_for_hidden_selection(tab, &all_items, unexpected_cover_read),
                None
            );
        };
        tab.is_loading_folder = true;
        skip(&tab);
        tab.is_loading_folder = false;
        tab.pending_items_rebuild = true;
        skip(&tab);
        tab.pending_items_rebuild = false;
        tab.inactive_final_items_rebuild_pending = true;
        skip(&tab);

        let mut tag = TabState::new_at_path(1, &tag_view_path(7));
        select_file(&mut tag);
        skip(&tag);
    }

    #[test]
    fn cached_tabs_do_not_inherit_access_denied() {
        let mut tabs = TabManager::new_at_path(r"C:\Restricted");
        let mut items = Arc::default();
        let mut all_items = Arc::default();
        for (path, compact) in [(r"C:\FolderA", true), (r"C:\FolderB", false)] {
            let index = tabs.new_background_tab_at(path).unwrap();
            let tab = &mut tabs.tabs[index];
            let rows = Arc::new(vec![select_file(tab)]);
            tab.all_items = rows.clone();
            tab.items_snapshot_compact = compact;
            if !compact {
                tab.items = rows.clone();
            }

            let mut error = Some(FolderLoadError {
                path: tabs.active().path.clone().into(),
                kind: FolderLoadErrorKind::AccessDenied,
                message: None,
                grant_target: None,
            });
            tabs.switch_to(index);
            restore_active_listing(
                tabs.active_mut(),
                &mut items,
                &mut all_items,
                &mut None,
                &mut error,
            );

            assert!(error.is_none());
            assert!(Arc::ptr_eq(&items, &rows));
            assert!(Arc::ptr_eq(&all_items, &rows));
            assert_eq!(tabs.active().selected_item, Some(0));
            assert_eq!(
                tabs.active().selected_file.as_ref().unwrap().path,
                rows[0].path
            );
            assert!(tabs.active().multi_selection.contains(&rows[0].path));
            tabs.switch_to(0);
        }
    }

    #[test]
    fn unvisited_group_panel_loads_on_workspace_selection() {
        let dirty = DirectoryDirtyRegistry::new();
        let mut panel = test_panel_snapshot(r"C:\Folder");
        panel.loaded_path.clear();
        assert!(inactive_panel_needs_load(&panel, &dirty));
    }

    #[test]
    fn inactive_restore_restarts_a_cancelled_stream_but_keeps_a_final_sort() {
        let dirty = DirectoryDirtyRegistry::new();
        let mut tab = TabState::new_at_path(0, r"C:\Folder");
        let mut panel = test_panel_snapshot(&tab.path);
        panel.all_items = Arc::new(vec![select_file(&mut tab)]);
        panel.pending_items_rebuild = true;
        assert!(!inactive_panel_needs_load(&panel, &dirty));

        // The same saved rows can also belong to a cancelled partial load.
        panel.is_loading_folder = true;
        panel.leave_saved_stream();
        assert_ne!(panel.folder_load_generation.load(Relaxed), panel.generation);
        assert!(inactive_panel_needs_load(&panel, &dirty));
    }

    #[test]
    fn inactive_reload_is_decided_before_the_active_scan_acknowledges_the_change() {
        let dirty = DirectoryDirtyRegistry::new();
        let mut active = TabState::new_at_path(0, r"C:\Folder");
        active.items = Arc::new(vec![select_file(&mut active)]);
        active.all_items = active.items.clone();
        let mut ready = test_panel_snapshot(&active.path);
        ready.items = active.items.clone();
        ready.all_items = active.all_items.clone();
        let empty = test_panel_snapshot(r"\\?\C:\Folder");
        let other = test_panel_snapshot(r"C:\folder");
        let folder = Path::new(&active.path);
        dirty.mark_dirty(folder);

        let reload_rows = inactive_panel_needs_load(&ready, &dirty);
        let reload_empty = inactive_panel_needs_load(&empty, &dirty);
        assert!(!inactive_panel_needs_load(&other, &dirty));
        let scan = dirty.observe(folder);
        assert!(dirty.clear_dirty_if_version(folder, scan.version()));
        assert!(reload_rows && reload_empty);
        assert!(!inactive_panel_needs_load(&ready, &dirty));
        assert!(!inactive_panel_needs_load(&empty, &dirty));
    }

    #[test]
    fn directory_versions_do_not_change_virtual_view_restarts() {
        let dirty = DirectoryDirtyRegistry::new();
        for path in [
            COMPUTER_VIEW_ID,
            RECYCLE_BIN_VIEW_ID,
            &tag_view_path(7),
            &search_view_path(1, r"C:\Folder"),
        ] {
            let mut panel = test_panel_snapshot(path);
            dirty.mark_dirty(Path::new(path));
            assert!(!inactive_panel_needs_load(&panel, &dirty));
            panel.is_loading_folder = true;
            assert!(inactive_panel_needs_load(&panel, &dirty));
        }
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
