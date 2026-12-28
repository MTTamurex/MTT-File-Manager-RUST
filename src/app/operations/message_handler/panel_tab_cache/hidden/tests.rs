use super::{allocate_folder_load_generation, discard_folder, discard_saved_folders};
use crate::app::dual_panel::{listing::pending_folder_rebuild, PanelSnapshot};
use crate::domain::file_entry::{FileEntry, GroupMode, SortMode, SyncStatus};
use crate::domain::special_paths::{
    search_view_path, tag_view_path, COMPUTER_VIEW_ID, RECYCLE_BIN_VIEW_ID,
};
use crate::tabs::{test_panel_snapshot, DualPanelTabs, TabManager};
use std::sync::{atomic::Ordering::Relaxed, Arc};

const FOLDER: &str = r"C:\Folder";

fn selected_snapshot(path: &str) -> PanelSnapshot {
    let file = FileEntry {
        path: r"C:\Folder\file.txt".into(),
        name: "file.txt".into(),
        is_dir: false,
        size: 1,
        modified: 0,
        created: None,
        folder_cover: None,
        drive_info: None,
        sync_status: SyncStatus::None,
        is_hidden: true,
        recycle_bin: None,
    };
    let mut panel = test_panel_snapshot(path);
    panel.generation = allocate_folder_load_generation();
    panel
        .folder_load_generation
        .store(panel.generation, Relaxed);
    panel.items = Arc::new(vec![file.clone()]);
    panel.all_items = panel.items.clone();
    panel.total_items = 1;
    panel.selected_item = Some(0);
    panel.selection_anchor = Some(0);
    panel.selected_metadata = Some((file.path.clone(), Default::default()));
    panel.multi_selection.insert(file.path.clone());
    panel.selected_file = Some(file);
    panel
}

#[test]
fn enabling_hidden_files_retires_an_empty_final_sort_only_on_a_filter_change() {
    assert_empty_final_sort_on_filter_change(FOLDER);
}

fn assert_empty_final_sort_on_filter_change(path: &str) {
    let mut tabs = TabManager::new_at_path(path);
    let mut empty = test_panel_snapshot(path);
    empty.search_query.clear();
    empty.pending_items_rebuild = true;
    empty.pending_items_count = usize::MAX;
    let tab = tabs.active_mut();
    tab.pending_items_rebuild = true;
    tab.pending_items_count = usize::MAX;
    tab.dual_panel_inactive_state = Some(empty);
    let original = tab.generation;
    assert!(tabs.new_tab_at(r"C:\Other"));

    assert!(!discard_saved_folders(&mut tabs, false, false));
    let saved = &tabs.tabs[0];
    assert_eq!(saved.generation, original);
    assert!(pending_folder_rebuild(
        &saved.path,
        saved.is_loading_folder,
        saved.pending_items_rebuild
    ));
    assert!(!saved
        .dual_panel_inactive_state
        .as_ref()
        .unwrap()
        .needs_listing_on_restore());

    assert!(discard_saved_folders(&mut tabs, false, true));
    tabs.switch_to(0);
    let restored = tabs.active();
    assert_ne!(restored.generation, original);
    assert!(restored.restore_items_snapshot().is_empty());
    assert!(!pending_folder_rebuild(
        &restored.path,
        restored.is_loading_folder,
        restored.pending_items_rebuild
    ));
    assert_eq!(restored.pending_items_count, 0);
    let inactive = restored.dual_panel_inactive_state.as_ref().unwrap();
    assert!(inactive.loaded_path.is_empty() && inactive.needs_listing_on_restore());
}

#[test]
fn unc_server_listings_reload_only_when_share_visibility_changes() {
    let share = FileEntry {
        path: r"\\server\share$".into(),
        name: "share$".into(),
        is_dir: true,
        size: 0,
        modified: 0,
        created: None,
        folder_cover: None,
        drive_info: None,
        sync_status: SyncStatus::None,
        is_hidden: true,
        recycle_bin: None,
    };
    for server in [r"\\server", r"\\server\"] {
        assert_empty_final_sort_on_filter_change(server);

        let mut tabs = TabManager::new_at_path(FOLDER);
        let index = tabs.new_background_tab_at(server).unwrap();
        let mut panel = test_panel_snapshot(server);
        panel.search_query.clear();
        panel.items = Arc::new(vec![share.clone()]);
        panel.all_items = panel.items.clone();
        panel.total_items = 1;
        panel.selected_file = Some(share.clone());
        panel.multi_selection.insert(share.path.clone());
        let saved = &mut tabs.tabs[index];
        saved.items = panel.items.clone();
        saved.all_items = panel.all_items.clone();
        saved.dual_panel_inactive_state = Some(panel.clone());

        assert!(!discard_saved_folders(&mut tabs, true, true));
        let saved = &tabs.tabs[index];
        let inactive = saved.dual_panel_inactive_state.as_ref().unwrap();
        assert!(saved.items[0].is_hidden && inactive.selected_file.is_some());
        assert_eq!(inactive.loaded_path, server);
        let generation = inactive.generation;

        assert!(discard_saved_folders(&mut tabs, true, false));
        // The visible inactive pane uses this return value to start its reload.
        assert!(discard_folder(&mut panel));
        let saved = &tabs.tabs[index];
        assert!(saved.items.is_empty() && saved.all_items.is_empty());
        for inactive in [&panel, saved.dual_panel_inactive_state.as_ref().unwrap()] {
            assert!(inactive.loaded_path.is_empty() && inactive.needs_listing_on_restore());
            assert!(inactive.selected_file.is_none() && inactive.multi_selection.is_empty());
            assert_ne!(inactive.generation, generation);
        }
    }
}

#[test]
fn hiding_files_retires_compact_rows_and_selections_but_keeps_tab_preferences() {
    let mut tabs = TabManager::new_at_path(r"C:\Other");
    let index = tabs.new_background_tab_at(FOLDER).unwrap();
    let mut panel = selected_snapshot(FOLDER);
    panel.search_query.clear();
    panel.compact_for_storage();
    assert!(panel.items_snapshot_compact);
    let outer = &mut tabs.tabs[index];
    outer.all_items = panel.all_items.clone();
    outer.items_snapshot_compact = true;
    outer.total_items = 1;
    outer.selected_item = Some(0);
    outer.selected_file = panel.selected_file.clone();
    outer.selected_metadata = panel.selected_metadata.clone();
    outer.multi_selection = panel.multi_selection.clone();
    outer.scroll_to_selected = true;
    outer.search_query = "file".into();
    outer.active_tag_filter = Some(7);
    outer.sort_mode = SortMode::Size;
    outer.group_mode = GroupMode::Type;
    let mut panels = DualPanelTabs::new(panel, selected_snapshot(FOLDER));
    panels.left.tabs[0].pinned = true;
    tabs.active_mut().dual_panel_tabs = Some(panels);

    assert!(discard_saved_folders(&mut tabs, true, false));
    let outer = &tabs.tabs[index];
    assert!(outer.restore_items_snapshot().is_empty() && outer.all_items.is_empty());
    assert!(!outer.items_snapshot_compact && !outer.scroll_to_selected);
    assert!(outer.selected_file.is_none() && outer.selected_item.is_none());
    assert!(outer.selected_metadata.is_none() && outer.multi_selection.is_empty());
    assert_eq!(outer.search_query, "file");
    assert_eq!(outer.active_tag_filter, Some(7));
    assert_eq!(outer.sort_mode, SortMode::Size);
    assert_eq!(outer.group_mode, GroupMode::Type);
    let panels = tabs.active().dual_panel_tabs.as_ref().unwrap();
    assert!(panels.left.tabs[0].pinned);
    for side in [&panels.left, &panels.right] {
        let saved = &side.active().unwrap().snapshot;
        assert!(saved.needs_listing_on_restore() && !saved.items_snapshot_compact);
        assert!(saved.selected_file.is_none() && saved.multi_selection.is_empty());
    }
}

#[test]
fn pending_hidden_rows_survive_only_while_the_same_filter_is_applied() {
    let mut tabs = TabManager::new_at_path(FOLDER);
    let mut panel = selected_snapshot(FOLDER);
    panel.items = Arc::default();
    panel.pending_items_rebuild = true;
    panel.pending_items_count = usize::MAX;
    let rows = panel.all_items.clone();
    let generation = panel.generation;
    let tab = tabs.active_mut();
    tab.generation = generation;
    tab.all_items = rows.clone();
    tab.pending_items_rebuild = true;
    tab.pending_items_count = usize::MAX;
    tab.dual_panel_tabs = Some(DualPanelTabs::new(panel, test_panel_snapshot(r"D:\")));
    assert!(tabs.new_tab_at(r"C:\Other"));

    assert!(!discard_saved_folders(&mut tabs, true, true));
    let saved = &tabs.tabs[0];
    let inner = &saved.dual_panel_tabs.as_ref().unwrap().left.tabs[0].snapshot;
    assert!(Arc::ptr_eq(&saved.all_items, &rows) && saved.pending_items_rebuild);
    assert!(Arc::ptr_eq(&inner.all_items, &rows) && inner.has_pending_folder_rebuild());
    assert!(inner.selected_file.is_some() && inner.generation == generation);

    assert!(discard_saved_folders(&mut tabs, true, false));
    tabs.switch_to(0);
    let saved = tabs.active();
    let inner = &saved.dual_panel_tabs.as_ref().unwrap().left.tabs[0].snapshot;
    assert!(saved.all_items.is_empty() && !saved.pending_items_rebuild);
    assert!(inner.needs_listing_on_restore() && inner.selected_file.is_none());
    assert_ne!(saved.generation, generation);
    assert_ne!(inner.generation, generation);
}

#[test]
fn inactive_folder_rejects_the_previous_stream_and_pending_sort_before_reload() {
    let mut panel = selected_snapshot(FOLDER);
    panel.is_loading_folder = true;
    panel.hold_visible_items_until_load_complete = true;
    panel.pending_items_rebuild = true;
    panel.inactive_final_items_rebuild_pending = true;
    panel.listing_dirty_version = Some(9);
    let generation = panel.generation;
    let token = panel.folder_load_generation.clone();
    let revision = panel.items_revision;
    assert!(discard_folder(&mut panel));
    assert_ne!(token.load(Relaxed), generation);
    assert_ne!(panel.generation, generation);
    assert_ne!(panel.items_revision, revision);
    assert!(!panel.is_loading_folder && !panel.hold_visible_items_until_load_complete);
    assert!(!panel.pending_items_rebuild && !panel.inactive_final_items_rebuild_pending);
    assert!(panel.listing_dirty_version.is_none() && panel.loaded_path.is_empty());
    assert!(panel.items.is_empty() && panel.all_items.is_empty());
    assert!(panel.selected_file.is_none() && panel.selection_anchor.is_none());
    assert!(panel.selected_metadata.is_none() && panel.multi_selection.is_empty());
    assert_eq!(panel.search_query, "file");
    assert_eq!(panel.scroll_offset_y, 120.0);
}

#[test]
fn virtual_views_keep_their_rows_selection_and_requests() {
    for path in [
        COMPUTER_VIEW_ID,
        RECYCLE_BIN_VIEW_ID,
        &tag_view_path(7),
        &search_view_path(1, FOLDER),
    ] {
        let mut panel = selected_snapshot(path);
        panel.pending_items_rebuild = true;
        let generation = panel.generation;
        let mut tabs = TabManager::new_at_path(FOLDER);
        let index = tabs.new_background_tab_at(path).unwrap();
        tabs.tabs[index].items = panel.items.clone();
        tabs.tabs[index].selected_file = panel.selected_file.clone();
        assert!(!discard_folder(&mut panel));
        tabs.tabs[index].dual_panel_inactive_state = Some(panel);
        assert!(discard_saved_folders(&mut tabs, true, false));
        let outer = &tabs.tabs[index];
        let inner = outer.dual_panel_inactive_state.as_ref().unwrap();
        assert!(Arc::ptr_eq(&outer.items, &inner.items));
        assert!(outer.selected_file.is_some() && inner.selected_file.is_some());
        assert!(inner.pending_items_rebuild);
        assert_eq!(inner.generation, generation);
        assert_eq!(inner.folder_load_generation.load(Relaxed), generation);
    }
}
