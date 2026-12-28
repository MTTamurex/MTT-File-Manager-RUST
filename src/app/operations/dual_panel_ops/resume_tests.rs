use super::super::folder_loading::tab_listing_path;
use super::super::panel_tab_ops::shared_listing_needs_reload;
use super::{
    prepare_saved_inactive_panel, saved_inactive_needs_reload, DirectoryDirtyRegistry,
    DualPanelTabs, PanelSnapshot,
};
use crate::domain::file_entry::{FileEntry, SyncStatus};
use crate::tabs::test_panel_snapshot;
use std::path::Path;
use std::sync::{atomic::Ordering::Relaxed, Arc};

const FOLDER: &str = r"C:\Folder";

fn row(id: u64) -> FileEntry {
    let name = format!("{id}.txt");
    FileEntry {
        path: Path::new(FOLDER).join(&name),
        name,
        is_dir: false,
        size: id,
        modified: 0,
        created: None,
        folder_cover: None,
        drive_info: None,
        sync_status: SyncStatus::None,
        is_hidden: false,
        recycle_bin: None,
    }
}

fn selected_panel() -> PanelSnapshot {
    let mut panel = test_panel_snapshot(FOLDER);
    panel.search_query.clear();
    panel.all_items = Arc::new(vec![row(1), row(2), row(3)]);
    panel.items = Arc::new(vec![row(2), row(3), row(1)]);
    panel.total_items = 3;
    panel.selected_item = Some(1);
    panel.selected_file = Some(panel.items[1].clone());
    panel.selection_anchor = Some(0);
    panel.multi_selection.insert(panel.items[0].path.clone());
    panel.multi_selection.insert(panel.items[1].path.clone());
    panel
}

fn simulate_read(panel: &mut PanelSnapshot, generation: usize, version: Option<u64>) {
    panel.generation = generation;
    panel.folder_load_generation.store(generation, Relaxed);
    panel.is_loading_folder = true;
    panel.listing_dirty_version = version;
}

fn pending_prefix(version: Option<u64>) -> PanelSnapshot {
    let mut panel = test_panel_snapshot(FOLDER);
    panel.search_query.clear();
    simulate_read(&mut panel, 7, version);
    panel.all_items = Arc::new((0..257).map(row).collect());
    panel.pending_items_count = panel.all_items.len();
    panel.pending_items_rebuild = true;
    panel
}

fn assert_visible_selection(panel: &PanelSnapshot) {
    assert!(!panel.items_snapshot_compact);
    let order: Vec<_> = panel
        .items
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();
    assert_eq!(order, ["2.txt", "3.txt", "1.txt"]);
    assert_eq!(panel.total_items, 3);
    assert_eq!(panel.selected_item, Some(1));
    assert_eq!(
        panel.selected_file.as_ref().unwrap().path,
        panel.items[1].path
    );
    assert_eq!(panel.selection_anchor, Some(0));
    assert_eq!(panel.multi_selection.len(), 2);
    assert!(panel.multi_selection.contains(&panel.items[0].path));
    assert!(panel.multi_selection.contains(&panel.items[1].path));
}

#[test]
fn compacting_a_stored_copy_twice_preserves_order_and_selection() {
    let mut saved = selected_panel();
    let visible = saved.items.clone();
    saved.compact_for_storage();
    assert!(saved.items_snapshot_compact && saved.items.is_empty());

    let mut copy = saved.clone();
    copy.compact_for_storage();
    assert!(copy.items_snapshot_compact && copy.items.is_empty());
    assert!(Arc::ptr_eq(&copy.all_items, &visible));
    copy.restore_from_storage();
    assert!(Arc::ptr_eq(&copy.items, &visible));
    assert_visible_selection(&copy);
}

#[test]
fn reactivation_restores_rows_before_sync_and_leaves_a_newer_generation_alone() {
    let mut saved = selected_panel();
    saved.compact_for_storage();
    let mut tabs = DualPanelTabs::new(test_panel_snapshot(r"D:\Other"), saved);
    let mut live = tabs.right.active().unwrap().snapshot.clone();
    let token = live.folder_load_generation.clone();
    let newer = live.generation + 1;
    token.store(newer, Relaxed);

    prepare_saved_inactive_panel(&mut live);
    assert_visible_selection(&live);
    assert_eq!(token.load(Relaxed), newer);
    assert!(!Arc::ptr_eq(&token, &live.folder_load_generation));
    assert_eq!(live.folder_load_generation.load(Relaxed), live.generation);

    let mut copy = live.clone();
    copy.compact_for_storage();
    tabs.right.sync_active_snapshot(copy, true);
    let mut restored = tabs.right.active().unwrap().snapshot.clone();
    restored.restore_from_storage();
    assert_visible_selection(&restored);
}

#[test]
fn a_partial_stream_never_rewrites_either_listing_on_storage_or_reactivation() {
    for visible in [Arc::default(), Arc::new(vec![row(1)])] {
        let partial = Arc::new(vec![row(2)]);
        let mut saved = test_panel_snapshot(FOLDER);
        saved.search_query.clear();
        saved.is_loading_folder = true;
        saved.items = visible.clone();
        saved.all_items = partial.clone();
        saved.compact_for_storage();
        let mut copy = saved.clone();
        copy.compact_for_storage();
        prepare_saved_inactive_panel(&mut copy);

        for panel in [&saved, &copy] {
            assert!(!panel.items_snapshot_compact);
            assert!(Arc::ptr_eq(&panel.items, &visible));
            assert!(Arc::ptr_eq(&panel.all_items, &partial));
            assert!(panel.is_loading_folder && panel.needs_listing_on_restore());
        }
        assert_ne!(saved.folder_load_generation.load(Relaxed), saved.generation);
    }
}

#[test]
fn disabling_and_reactivating_preserve_publication_during_the_final_rebuild() {
    let dirty = DirectoryDirtyRegistry::new();
    let folder = Path::new(FOLDER);
    let mut saved = selected_panel();
    saved.listing_dirty_version = Some(dirty.mark_dirty(folder));
    saved.pending_items_rebuild = true;
    saved.compact_for_storage();
    let token = saved.folder_load_generation.clone();
    let generation = saved.generation;
    saved.leave_saved_stream();
    prepare_saved_inactive_panel(&mut saved);
    assert_eq!(token.load(Relaxed), generation);
    assert!(!Arc::ptr_eq(&token, &saved.folder_load_generation));
    assert!(saved.has_pending_folder_rebuild());
    assert_eq!(saved.listing_version_on_focus(), dirty.version(folder));
    assert!(!saved.needs_listing_on_restore());
    assert!(!saved_inactive_needs_reload(&saved, true, false, &dirty));
    assert!(!shared_listing_needs_reload(&saved, folder, &dirty));
    dirty.mark_dirty(folder);
    assert!(saved_inactive_needs_reload(&saved, true, false, &dirty));
    assert!(shared_listing_needs_reload(&saved, folder, &dirty));
}

#[test]
fn pinned_restore_reloads_the_shared_listing_once_even_if_the_active_scan_finishes_first() {
    let dirty = DirectoryDirtyRegistry::new();
    let mut tabs = DualPanelTabs::new(selected_panel(), selected_panel());
    tabs.left.active_mut().unwrap().pinned = true;
    let pinned = tabs.left.pinned_snapshot_for_resume().unwrap();
    let folder = tab_listing_path(&pinned.path);
    let mut other = tabs.right.active().unwrap().snapshot.clone();
    other.compact_for_storage();
    prepare_saved_inactive_panel(&mut other);
    assert!(!saved_inactive_needs_reload(&other, true, false, &dirty));

    dirty.mark_dirty(&folder);
    let reload = shared_listing_needs_reload(&other, &folder, &dirty);
    let active = dirty.observe(&folder);
    assert!(dirty.clear_dirty_if_version(&folder, active.version()));
    assert!(reload);
    other.is_loading_folder = true;
    assert!(other.needs_listing_on_restore());
    assert!(!saved_inactive_needs_reload(&other, true, reload, &dirty));
    assert_visible_selection(&other);
}

#[test]
fn inner_tab_refreshes_only_the_shared_listing_and_preserves_its_current_read() {
    let dirty = DirectoryDirtyRegistry::new();
    let mut other = selected_panel();
    let folder = Path::new(r"\\?\C:\Folder");
    let distinct = Path::new(r"C:\folder");
    assert!(!shared_listing_needs_reload(&other, folder, &dirty));
    dirty.mark_dirty(folder);
    dirty.mark_dirty(distinct);
    assert!(!shared_listing_needs_reload(&other, distinct, &dirty));
    assert!(shared_listing_needs_reload(&other, folder, &dirty));

    let read = dirty.observe(Path::new(FOLDER));
    simulate_read(&mut other, 7, read.version());
    assert!(!shared_listing_needs_reload(&other, folder, &dirty));
    assert!(!read.changed());
    dirty.mark_dirty(folder);
    assert!(shared_listing_needs_reload(&other, folder, &dirty));
    assert!(!shared_listing_needs_reload(&other, distinct, &dirty));
}

#[test]
fn focus_keeps_the_current_read_before_and_after_the_first_batch() {
    let dirty = DirectoryDirtyRegistry::new();
    let folder = Path::new(FOLDER);
    let version = dirty.mark_dirty(folder);
    let mut panel = test_panel_snapshot(FOLDER);
    simulate_read(&mut panel, 7, dirty.observe(folder).version());
    panel.pending_all_items_clear = true;
    assert_eq!(panel.listing_version_on_focus(), Some(version));

    panel.pending_all_items_clear = false;
    panel.all_items = Arc::new(vec![row(1)]);
    panel.pending_items_rebuild = true;
    assert_eq!(panel.listing_version_on_focus(), Some(version));
    assert_eq!(panel.pending_listing_version(), None);
    assert!(saved_inactive_needs_reload(&panel, true, false, &dirty));
    assert_eq!(dirty.version(folder), Some(version));

    let newer = dirty.mark_dirty(folder);
    assert_ne!(panel.listing_version_on_focus(), Some(newer));
    assert!(shared_listing_needs_reload(&panel, folder, &dirty));
}

#[test]
fn focus_keeps_a_deferred_prefix_even_when_the_read_started_clean() {
    for version in [None, Some(3)] {
        let panel = pending_prefix(version);
        assert!(panel.keep_rebuild_on_focus(false));
        assert_eq!(panel.listing_version_on_focus(), version);
        assert!(!panel.has_pending_folder_rebuild());
        assert_eq!(panel.pending_listing_version(), None);
        assert!(panel.needs_listing_on_restore());

        panel.leave_saved_stream();
        assert!(!panel.keep_rebuild_on_focus(false));
    }
}

#[test]
fn a_second_focus_switch_requeues_the_prefix_whose_worker_was_retired() {
    use crate::app::dual_panel::listing::retire_focused_request;

    let mut panel = pending_prefix(None);
    let prefix = panel.all_items.clone();
    let generation = panel.generation;
    let mut request_id = 11;
    let mut in_flight = true;

    // Submitting the focused job consumed the batch counters. Switch back
    // before its response, with no further batch or end marker.
    panel.pending_items_rebuild = false;
    panel.pending_items_count = 0;
    assert!(!panel.resume_prefix_on_focus());
    panel.requeue_prefix_on_focus_loss(in_flight);
    retire_focused_request(false, &mut request_id, &mut in_flight);
    assert_ne!(request_id, 11);
    assert!(!in_flight);
    assert_eq!(panel.folder_load_generation.load(Relaxed), generation);
    assert!(Arc::ptr_eq(&panel.all_items, &prefix));
    assert_eq!(panel.pending_items_count, 257);
    assert!(panel.resume_prefix_on_focus());
    assert!(!panel.has_pending_folder_rebuild());
    assert!(panel.needs_listing_on_restore());
}

#[test]
fn an_old_inactive_sort_does_not_delay_a_new_prefix_or_make_one_eligible() {
    use crate::app::state::InactiveItemsRebuildRegistry;

    let registry = InactiveItemsRebuildRegistry::default();
    let pane = super::ActivePanel::Right;
    assert!(registry.try_begin(1, pane));
    let mut panel = pending_prefix(Some(3));
    assert!(panel.keep_rebuild_on_focus(registry.contains(1, pane)));
    assert!(panel.resume_prefix_on_focus());
    assert_eq!(panel.pending_listing_version(), None);

    panel.hold_visible_items_until_load_complete = true;
    assert!(!panel.resume_prefix_on_focus());
    panel.hold_visible_items_until_load_complete = false;
    panel.is_loading_folder = false;
    assert!(!panel.resume_prefix_on_focus());
    assert!(panel.has_pending_folder_rebuild());
    assert_eq!(panel.pending_listing_version(), Some(3));
    assert!(registry.contains(1, pane));
}

#[test]
fn focus_only_rebuilds_a_prefix_ready_to_replace_visible_rows() {
    let mut panel = pending_prefix(Some(3));
    panel.items = Arc::new(vec![row(300)]);
    panel.hold_visible_items_until_load_complete = true;
    assert!(!panel.keep_rebuild_on_focus(false));
    assert_eq!(panel.live_read_version(), Some(3));

    panel.hold_visible_items_until_load_complete = false;
    panel.pending_all_items_clear = true;
    assert!(!panel.keep_rebuild_on_focus(false));
    panel.pending_all_items_clear = false;
    panel.pending_items_rebuild = false;
    assert!(!panel.keep_rebuild_on_focus(false));
    panel.pending_items_rebuild = true;
    panel.all_items = Arc::default();
    assert!(!panel.keep_rebuild_on_focus(false));
}

#[test]
fn focus_rejects_unstarted_cancelled_failed_and_timed_out_reads() {
    use crate::app::state::{FolderLoadError, FolderLoadErrorKind};

    let mut panel = pending_prefix(Some(3));
    simulate_read(&mut panel, 0, Some(3));
    assert_eq!(panel.listing_version_on_focus(), None);
    assert!(!panel.keep_rebuild_on_focus(false));
    simulate_read(&mut panel, 7, Some(3));
    assert_eq!(panel.listing_version_on_focus(), Some(3));

    let mut paused = panel.clone();
    paused.loaded_path.clear();
    assert_eq!(paused.listing_version_on_focus(), None);
    assert!(!paused.keep_rebuild_on_focus(false));
    paused.is_loading_folder = false;
    paused.folder_load_error = Some(FolderLoadError::other(FOLDER.into(), "timeout"));
    assert_eq!(paused.listing_version_on_focus(), None);
    assert!(!paused.keep_rebuild_on_focus(false));

    panel.folder_load_error = Some(FolderLoadError {
        path: FOLDER.into(),
        kind: FolderLoadErrorKind::AccessDenied,
        message: None,
        grant_target: None,
    });
    assert_eq!(panel.listing_version_on_focus(), None);
    assert!(!panel.keep_rebuild_on_focus(false));
    panel.folder_load_error = None;
    panel.leave_saved_stream();
    assert_eq!(panel.listing_version_on_focus(), None);
}

#[test]
fn a_detached_stream_still_restarts_when_it_had_observed_the_same_version() {
    let dirty = DirectoryDirtyRegistry::new();
    let root = Path::new(r"D:\");
    let mut saved = test_panel_snapshot("D:");
    assert!(!shared_listing_needs_reload(&saved, root, &dirty));
    assert!(saved_inactive_needs_reload(&saved, false, false, &dirty));
    let version = dirty.mark_dirty(root);
    assert!(shared_listing_needs_reload(&saved, root, &dirty));
    saved.listing_dirty_version = Some(version);
    saved.is_loading_folder = true;
    prepare_saved_inactive_panel(&mut saved);
    let reloaded = shared_listing_needs_reload(&saved, root, &dirty);
    assert!(!reloaded);
    assert!(saved_inactive_needs_reload(&saved, true, reloaded, &dirty));
}

#[test]
fn startup_defers_virtual_views_to_the_reveal_pass() {
    use crate::domain::special_paths::{
        search_view_path, tag_view_path, COMPUTER_VIEW_ID, RECYCLE_BIN_VIEW_ID,
    };
    let dirty = DirectoryDirtyRegistry::new();
    for path in [
        COMPUTER_VIEW_ID,
        RECYCLE_BIN_VIEW_ID,
        &tag_view_path(7),
        &search_view_path(1, FOLDER),
    ] {
        let panel = test_panel_snapshot(path);
        let view = Path::new(path);
        dirty.mark_dirty(view);
        assert!(!shared_listing_needs_reload(&panel, view, &dirty));
        assert!(!saved_inactive_needs_reload(&panel, false, false, &dirty));
        assert!(saved_inactive_needs_reload(&panel, true, false, &dirty));
    }
}
