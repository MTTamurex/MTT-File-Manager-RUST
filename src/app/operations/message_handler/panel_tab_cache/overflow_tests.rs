use super::invalidate_stored_listings_after_overflow;
use crate::app::dual_panel::ActivePanel;
use crate::domain::file_entry::FileEntry;
use crate::domain::special_paths::tag_view_path;
use crate::tabs::{test_panel_snapshot as snapshot, DualPanelTabs, TabManager};
use std::path::Path;
use std::sync::Arc;

#[test]
fn retiring_a_saved_copy_does_not_cancel_a_newer_load_on_the_same_token() {
    use crate::app::operations::folder_loading::allocate_folder_load_generation;
    use std::sync::atomic::Ordering;
    let mut tabs = TabManager::new_at_path(r"C:\Data");
    let mut live = snapshot(r"C:\Data");
    let mut stored = snapshot(r"C:\Other");
    stored.generation = allocate_folder_load_generation();
    live.generation = allocate_folder_load_generation();
    live.folder_load_generation
        .store(live.generation, Ordering::Relaxed);
    stored.folder_load_generation = live.folder_load_generation.clone();
    let mut panels = DualPanelTabs::new(live, snapshot(r"D:\Data"));
    panels
        .add_background_tab(ActivePanel::Left, stored)
        .unwrap();
    tabs.active_mut().dual_panel_tabs = Some(panels);
    invalidate_stored_listings_after_overflow(&mut tabs, true, ActivePanel::Left);
    let left = &tabs.active().dual_panel_tabs.as_ref().unwrap().left;
    let live = &left.tabs[0].snapshot;
    let stored = &left.tabs[1].snapshot;
    assert_eq!(
        live.folder_load_generation.load(Ordering::Relaxed),
        live.generation
    );
    assert!(!Arc::ptr_eq(
        &live.folder_load_generation,
        &stored.folder_load_generation
    ));
    assert!(stored.loaded_path.is_empty());
}

#[test]
fn final_recovery_catches_a_live_tab_saved_during_replay_and_expands_drive_roots() {
    let mut tabs = TabManager::new_at_path(r"C:\Data");
    let other = tabs.new_background_tab_at("D:").unwrap();
    let server = tabs.new_background_tab_at(r"\\server").unwrap();
    let first = invalidate_stored_listings_after_overflow(&mut tabs, false, ActivePanel::Left);
    assert_eq!(first.len(), 1);
    assert!(first.contains(Path::new(r"D:\")));
    let old = tabs.active_tab;
    tabs.tabs[old].total_items = 1;
    tabs.tabs[old].items_snapshot_compact = true;
    tabs.tabs[old].pending_items_rebuild = true;
    tabs.tabs[server].total_items = 1;
    tabs.switch_to(other);
    let last = invalidate_stored_listings_after_overflow(&mut tabs, false, ActivePanel::Left);
    assert!(last.contains(Path::new(r"C:\Data")));
    assert!(!tabs.tabs[old].items_snapshot_compact);
    assert!(!tabs.tabs[old].pending_items_rebuild);
    assert_eq!(tabs.tabs[old].total_items, 0);
    assert_eq!(tabs.tabs[server].total_items, 1);
}

#[test]
fn overflow_retires_background_listings_and_preserves_both_live_panes() {
    let mut tabs = TabManager::new_at_path(r"C:\Left");
    let mut panels = DualPanelTabs::new(snapshot(r"C:\Left"), snapshot(r"D:\Right"));
    panels
        .add_background_tab(ActivePanel::Left, snapshot(r"C:\Data"))
        .unwrap();
    panels
        .add_background_tab(ActivePanel::Right, snapshot("c:/Data/"))
        .unwrap();
    let tag = tag_view_path(1);
    let virtual_tab = panels
        .add_background_tab(ActivePanel::Right, snapshot(&tag))
        .unwrap();
    tabs.active_mut().dual_panel_tabs = Some(panels);
    let other = tabs.new_background_tab_at(r"C:\data").unwrap();
    tabs.tabs[other].dual_panel_inactive_state = Some(snapshot(r"D:\Other"));

    let paths = invalidate_stored_listings_after_overflow(&mut tabs, true, ActivePanel::Left);
    assert_eq!(paths.len(), 3);
    for path in [r"C:\Data", r"C:\data", r"D:\Other"] {
        assert!(paths.contains(Path::new(path)));
    }
    assert!(tabs.tabs[other]
        .dual_panel_inactive_state
        .as_ref()
        .unwrap()
        .loaded_path
        .is_empty());
    let panels = tabs.active().dual_panel_tabs.as_ref().unwrap();
    for panel in [&panels.left, &panels.right] {
        assert!(!panel.tabs[0].snapshot.loaded_path.is_empty());
        assert!(panel.tabs[1].snapshot.loaded_path.is_empty());
    }
    assert_eq!(panels.right.tabs[virtual_tab].snapshot.loaded_path, tag);
}

#[test]
fn switching_after_overflow_cannot_restore_compact_or_expanded_stale_rows() {
    let dir = tempfile::tempdir().unwrap();
    let rows = Arc::new(vec![FileEntry::from_path(
        dir.path().join("file.txt"),
        false,
    )]);
    for compact in [true, false] {
        let mut tabs = TabManager::new_at_path(r"C:\Left");
        let other = tabs.new_background_tab_at(r"D:\Other").unwrap();
        let tag = tabs.new_background_tab_at(&tag_view_path(1)).unwrap();
        for i in [other, tag] {
            let tab = &mut tabs.tabs[i];
            tab.all_items = rows.clone();
            tab.items_snapshot_compact = compact;
            if !compact {
                tab.items = rows.clone();
            }
            tab.total_items = rows.len();
            assert_eq!(tab.restore_items_snapshot().len(), 1);
        }
        let paths = invalidate_stored_listings_after_overflow(&mut tabs, false, ActivePanel::Left);
        assert_eq!(paths.len(), 1);
        assert!(paths.contains(Path::new(r"D:\Other")));

        tabs.switch_to(other);
        let tab = tabs.active();
        assert_eq!(tab.path, r"D:\Other");
        assert!(tab.items.is_empty() && tab.all_items.is_empty());
        assert!(!tab.items_snapshot_compact);
        assert_eq!(tab.total_items, 0);
        assert!(tab.restore_items_snapshot().is_empty());

        tabs.switch_to(tag);
        let tab = tabs.active();
        assert_eq!(tab.items_snapshot_compact, compact);
        assert_eq!(tab.items.is_empty(), compact);
        assert!(Arc::ptr_eq(&tab.all_items, &rows));
        assert!(Arc::ptr_eq(&tab.restore_items_snapshot(), &rows));
    }
}
