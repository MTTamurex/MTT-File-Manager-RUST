use super::{
    invalidate_stored_listings, normalize_panel_path, panel_path_matches_folder, tab_listing_key,
    tab_listing_path,
};
use crate::app::dual_panel::ActivePanel;
use crate::domain::file_entry::{FileEntry, SyncStatus};
use crate::tabs::{test_panel_snapshot as snapshot, DualPanelTabs, TabManager};
use std::borrow::Cow;
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

#[test]
fn only_a_bare_drive_on_the_view_side_requests_the_root() {
    assert!(panel_path_matches_folder("D:", r"D:\"));
    assert!(panel_path_matches_folder("d:", r"d:\"));
    assert!(!panel_path_matches_folder(r"D:\", "D:"));
    assert!(!panel_path_matches_folder("D:", "D:"));
    assert!(!panel_path_matches_folder("D:", r"e:\"));
    assert!(!panel_path_matches_folder("D:folder", r"d:\folder"));
    for view in [r"D:\", "D:folder", "1:", "::", "name:", r"\\?\D:"] {
        let path = tab_listing_path(view);
        assert!(matches!(path, Cow::Borrowed(_)));
        assert_eq!(path.as_os_str(), Path::new(view).as_os_str());
    }
}

#[test]
fn root_event_retires_outer_and_inner_rows_but_preserves_live_and_relative_tabs() {
    let rows = Arc::new(vec![FileEntry {
        path: r"D:\file.txt".into(),
        name: "file.txt".into(),
        is_dir: false,
        size: 1,
        modified: 0,
        created: None,
        folder_cover: None,
        drive_info: None,
        sync_status: SyncStatus::None,
        is_hidden: false,
        recycle_bin: None,
    }]);
    let mut tabs = TabManager::new_at_path("D:");
    let mut panels = DualPanelTabs::new(snapshot("D:"), snapshot(r"D:\"));
    let mut stored = snapshot("D:");
    stored.all_items = rows.clone();
    stored.items_snapshot_compact = true;
    let hidden = panels
        .add_background_tab(ActivePanel::Left, stored)
        .unwrap();
    let relative = panels
        .add_background_tab(ActivePanel::Right, snapshot("D:folder"))
        .unwrap();
    tabs.active_mut().dual_panel_tabs = Some(panels);
    let other = tabs.new_background_tab_at("D:").unwrap();
    tabs.tabs[other].items = rows.clone();
    tabs.tabs[other].all_items = rows;
    tabs.tabs[other].dual_panel_inactive_state = Some(snapshot("d:"));

    let events = HashSet::from([normalize_panel_path(Path::new(r"\\?\D:\"))]);
    invalidate_stored_listings(&mut tabs, true, ActivePanel::Left, |view| {
        events.contains(&tab_listing_key(view))
    });
    let outer = &tabs.tabs[other];
    assert_eq!(outer.path, "D:");
    assert!(outer.items.is_empty() && outer.all_items.is_empty());
    assert!(outer
        .dual_panel_inactive_state
        .as_ref()
        .unwrap()
        .loaded_path
        .is_empty());
    let panels = tabs.active().dual_panel_tabs.as_ref().unwrap();
    let inner = &panels.left.tabs[hidden].snapshot;
    assert_eq!(inner.path, "D:");
    assert!(inner.loaded_path.is_empty() && inner.all_items.is_empty());
    assert!(!inner.items_snapshot_compact);
    assert_eq!(panels.left.tabs[0].snapshot.loaded_path, "D:");
    assert_eq!(panels.right.tabs[0].snapshot.loaded_path, r"D:\");
    assert_eq!(panels.right.tabs[relative].snapshot.loaded_path, "D:folder");
}
