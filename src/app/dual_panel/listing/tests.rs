use super::*;
use crate::domain::file_entry::SyncStatus;
use crate::domain::special_paths::{
    search_view_path, tag_view_path, COMPUTER_VIEW_ID, RECYCLE_BIN_VIEW_ID,
};
use crate::tabs::test_panel_snapshot;

mod tabs;

const FOLDER: &str = r"C:\Folder";

fn rows(name: &str) -> Arc<Vec<FileEntry>> {
    Arc::new(vec![FileEntry {
        path: std::path::Path::new(FOLDER).join(name),
        name: name.into(),
        is_dir: false,
        size: 1,
        modified: 0,
        created: None,
        folder_cover: None,
        drive_info: None,
        sync_status: SyncStatus::None,
        is_hidden: false,
        recycle_bin: None,
    }])
}

fn capture(panel: &mut PanelSnapshot, in_flight: bool) {
    (panel.pending_items_rebuild, panel.pending_items_count) = snapshot_rebuild(
        &panel.path,
        panel.is_loading_folder,
        panel.pending_all_items_clear || panel.folder_load_error.is_some(),
        false,
        in_flight,
        (panel.pending_items_rebuild, panel.pending_items_count),
    );
}

#[test]
fn focus_returns_before_the_inactive_pane_can_submit_its_final_sort() {
    let mut panel = test_panel_snapshot(FOLDER);
    panel.search_query.clear();
    panel.items = rows("old.txt");
    let fresh = rows("new.txt");
    panel.all_items = fresh.clone();
    let mut request_id = 7;
    let mut in_flight = true;

    // End of stream cleared the batch counters; the result still targets 7.
    capture(&mut panel, in_flight);
    retire_focused_request(false, &mut request_id, &mut in_flight);
    assert_ne!(request_id, 7);
    assert!(!in_flight);
    assert!(panel.pending_items_rebuild);
    assert_eq!(panel.pending_items_count, usize::MAX);
    assert!(!panel.inactive_final_items_rebuild_pending);
    assert!(panel.keep_rebuild_on_focus(false));
    assert!(!panel.needs_listing_on_restore());

    // Another switch in the same frame has no focused worker to transfer.
    capture(&mut panel, in_flight);
    assert!(panel.keep_rebuild_on_focus(false));
    assert!(Arc::ptr_eq(&panel.all_items, &fresh));
    assert_eq!(panel.items[0].name, "old.txt");
}

#[test]
fn inactive_context_neither_inherits_nor_retires_the_focused_sort() {
    let mut request_id = 12;
    let mut in_flight = true;
    assert_eq!(
        snapshot_rebuild(FOLDER, false, false, true, in_flight, (false, 0)),
        (false, 0)
    );
    assert_eq!(
        snapshot_rebuild(FOLDER, false, false, true, in_flight, (true, 23)),
        (true, 23)
    );
    retire_focused_request(true, &mut request_id, &mut in_flight);
    assert_eq!((request_id, in_flight), (12, true));
}

#[test]
fn streaming_sort_is_not_a_completed_listing_even_with_equal_row_counts() {
    let mut panel = test_panel_snapshot(FOLDER);
    panel.search_query.clear();
    panel.items = rows("old.txt");
    panel.all_items = rows("partial.txt");
    panel.is_loading_folder = true;
    capture(&mut panel, true);
    assert!(!panel.pending_items_rebuild);
    panel.compact_for_storage();
    assert!(!panel.items_snapshot_compact);
    assert!(panel.needs_listing_on_restore());

    panel.pending_items_rebuild = true;
    panel.pending_items_count = 1;
    capture(&mut panel, true);
    assert_eq!(panel.pending_items_count, 1);
    assert!(!panel.has_pending_folder_rebuild());
    assert!(panel.needs_listing_on_restore());
}

#[test]
fn only_the_live_pane_requeues_an_interrupted_streaming_sort() {
    let mut saved = test_panel_snapshot(FOLDER);
    saved.is_loading_folder = true;
    saved.generation = 7;
    saved.folder_load_generation.store(7, Ordering::Relaxed);
    saved.all_items = rows("partial.txt");
    capture(&mut saved, true);
    assert!(!saved.pending_items_rebuild);

    let mut live = saved.clone();
    live.requeue_prefix_on_focus_loss(false);
    assert!(!live.pending_items_rebuild);
    live.hold_visible_items_until_load_complete = true;
    live.requeue_prefix_on_focus_loss(true);
    assert!(!live.pending_items_rebuild);
    live.hold_visible_items_until_load_complete = false;
    live.requeue_prefix_on_focus_loss(true);
    assert!(live.resume_prefix_on_focus());
    assert_eq!(live.pending_items_count, 1);
    assert!(!saved.pending_items_rebuild);
    assert!(saved.needs_listing_on_restore());

    saved.leave_saved_stream();
    saved.requeue_prefix_on_focus_loss(true);
    assert!(!saved.pending_items_rebuild);
    assert!(!live.resume_prefix_on_focus());
}

#[test]
fn failed_or_unstarted_replacement_cannot_bypass_reload_with_a_pending_flag() {
    use crate::app::state::{FolderLoadError, FolderLoadErrorKind};

    let mut panel = test_panel_snapshot(FOLDER);
    panel.pending_items_rebuild = true;
    panel.pending_all_items_clear = true;
    assert!(!panel.keep_rebuild_on_focus(false));
    assert!(panel.needs_listing_on_restore());
    capture(&mut panel, true);
    assert!(!panel.pending_items_rebuild);

    panel.pending_all_items_clear = false;
    panel.pending_items_rebuild = true;
    panel.folder_load_error = Some(FolderLoadError {
        path: FOLDER.into(),
        kind: FolderLoadErrorKind::AccessDenied,
        message: None,
        grant_target: None,
    });
    assert!(!panel.keep_rebuild_on_focus(false));
    assert!(panel.needs_listing_on_restore());
    capture(&mut panel, true);
    assert!(!panel.pending_items_rebuild);
}

#[test]
fn virtual_views_keep_their_existing_rebuild_policy() {
    for path in [
        "",
        COMPUTER_VIEW_ID,
        RECYCLE_BIN_VIEW_ID,
        &tag_view_path(1),
        &search_view_path(2, FOLDER),
    ] {
        let mut panel = test_panel_snapshot(path);
        capture(&mut panel, true);
        assert!(!panel.pending_items_rebuild);
        assert!(!panel.keep_rebuild_on_focus(false));
        assert!(panel.keep_rebuild_on_focus(true));
        panel.inactive_final_items_rebuild_pending = true;
        assert!(panel.keep_rebuild_on_focus(false));
    }
}
