use super::*;
use crate::app::dual_panel::ActivePanel;
use crate::tabs::{DualPanelTabs, TabManager};

#[test]
fn inner_tab_switch_keeps_the_replacement_listing_and_the_other_panel() {
    let mut saved = test_panel_snapshot(FOLDER);
    saved.search_query.clear();
    saved.items = rows("old.txt");
    let fresh = rows("new.txt");
    saved.all_items = fresh.clone();
    capture(&mut saved, true);
    saved.compact_for_storage();
    assert!(!saved.items_snapshot_compact);

    let mut other = test_panel_snapshot(r"D:\Other");
    other.is_loading_folder = true;
    let token = other.folder_load_generation.clone();
    let mut tabs = DualPanelTabs::new(saved, other);
    tabs.add_tab(ActivePanel::Left, test_panel_snapshot(r"C:\Other"))
        .unwrap();
    assert!(tabs.left.select(0));
    let mut restored = tabs.left.active().unwrap().snapshot.clone();
    restored.restore_from_storage();
    assert!(Arc::ptr_eq(&restored.all_items, &fresh));
    assert_eq!(restored.items[0].name, "old.txt");
    assert!(restored.keep_rebuild_on_focus(false));
    assert!(!restored.needs_listing_on_restore());
    let right = &tabs.right.active().unwrap().snapshot;
    assert!(right.is_loading_folder);
    assert!(Arc::ptr_eq(&right.folder_load_generation, &token));
    assert_eq!(
        token.load(std::sync::atomic::Ordering::Relaxed),
        right.generation
    );
}

#[test]
fn leaving_a_tab_keeps_final_publication_but_retires_an_unfinished_stream() {
    let mut saved = test_panel_snapshot(FOLDER);
    saved.generation = 12;
    saved.folder_load_generation = Arc::new(AtomicUsize::new(12));
    capture(&mut saved, true);
    saved.leave_saved_stream();
    assert_eq!(saved.folder_load_generation.load(Ordering::Relaxed), 12);

    saved.is_loading_folder = true;
    saved.leave_saved_stream();
    assert_ne!(saved.folder_load_generation.load(Ordering::Relaxed), 12);

    // An old saved copy cannot cancel a newer load using the same token.
    saved.folder_load_generation.store(21, Ordering::Relaxed);
    saved.leave_saved_stream();
    assert_eq!(saved.folder_load_generation.load(Ordering::Relaxed), 21);
}

#[test]
fn outer_tab_round_trip_preserves_equal_counts_empty_results_and_first_rows() {
    for (old, fresh) in [
        (rows("old.txt"), rows("new.txt")),
        (rows("old.txt"), Arc::default()),
        (Arc::default(), rows("new.txt")),
        (Arc::default(), Arc::default()),
    ] {
        let mut tabs = TabManager::new_at_path(FOLDER);
        let rebuild = snapshot_rebuild(FOLDER, false, false, false, true, (false, 0));
        store_tab_listing(tabs.active_mut(), &old, &fresh, rebuild);
        assert!(tabs.new_tab_at(r"D:\Other"));
        tabs.switch_to(0);
        let tab = tabs.active();
        assert!(!tab.items_snapshot_compact);
        assert!(Arc::ptr_eq(&tab.restore_items_snapshot(), &old));
        assert!(Arc::ptr_eq(&tab.all_items, &fresh));
        assert!(pending_folder_rebuild(
            &tab.path,
            tab.is_loading_folder,
            tab.pending_items_rebuild
        ));
        assert_eq!(tab.pending_items_count, usize::MAX);
    }
}

#[test]
fn final_empty_listing_is_distinct_from_missing_or_invalidated_rows() {
    let mut panel = test_panel_snapshot(FOLDER);
    panel.search_query.clear();
    capture(&mut panel, true);
    panel.compact_for_storage();
    panel.restore_from_storage();
    assert!(panel.keep_rebuild_on_focus(false));
    assert!(!panel.needs_listing_on_restore());

    panel.redirect_to_history_current();
    assert!(!panel.keep_rebuild_on_focus(false));
    assert!(panel.needs_listing_on_restore());
    assert!(!pending_folder_rebuild(FOLDER, false, false));
}

#[test]
fn completed_sort_still_compacts_and_restores_the_visible_order() {
    let mut tab = TabState::new_at_path(1, FOLDER);
    let sorted = rows("file.txt");
    let source = rows("file.txt");
    let rebuild = snapshot_rebuild(FOLDER, false, false, false, false, (false, 0));
    store_tab_listing(&mut tab, &sorted, &source, rebuild);
    assert!(tab.items_snapshot_compact);
    assert!(Arc::ptr_eq(&tab.restore_items_snapshot(), &sorted));
    assert!(!tab.pending_items_rebuild);
}
