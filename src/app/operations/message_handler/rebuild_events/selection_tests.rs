use super::selection::{finish_rebuild_selection, restore_anchor, take_anchor};
use super::tests::signature;
use crate::app::navigation_state::NavigationState;
use crate::app::operations::navigation::selection::handle_shift_click;
use crate::application::sorting::{filter_items_opt_with_tags, sort_items};
use crate::domain::file_entry::{FileEntry, SyncStatus};
use crate::domain::special_paths::{
    search_view_path, tag_view_path, COMPUTER_VIEW_ID, RECYCLE_BIN_VIEW_ID,
};
use std::path::Path;

fn row(folder: &str, name: &str) -> FileEntry {
    FileEntry {
        path: Path::new(folder).join(name),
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
    }
}

#[test]
fn name_sort_keeps_the_renamed_anchor_distinct_from_focus_for_the_next_shift() {
    let view = signature(2);
    let nav = NavigationState::new(view.path.clone(), false);
    // The renamed rows are still in their previous positions at delivery.
    let mut rows = ["e.txt", "a.txt", "b.txt", "c.txt", "d.txt"].map(|name| row(&view.path, name));
    let current = handle_shift_click(1, &rows[1].path, Some(0), &Default::default(), |i| {
        rows.get(i).map(|item| item.path.clone())
    });
    let mut anchor = current.selection_anchor;
    let count = current.multi_selection.len();
    let saved = take_anchor(&nav, &rows, count, &mut anchor);
    sort_items(
        &mut rows,
        view.sort_mode,
        view.sort_descending,
        view.folders_position,
    );
    restore_anchor(saved, &rows, count, &mut anchor);
    assert_eq!(anchor, Some(4));
    assert_eq!(current.selected_file.as_ref(), Some(&rows[0].path));

    let next = handle_shift_click(2, &rows[2].path, anchor, &current.multi_selection, |i| {
        rows.get(i).map(|item| item.path.clone())
    });
    assert!(next.multi_selection.contains(&rows[3].path));
    assert!(!next.multi_selection.contains(&rows[1].path));
}

#[test]
fn the_same_result_follows_only_the_exact_row_anchored_at_delivery() {
    let nav = NavigationState::new(signature(2).path, false);
    let rows = ["file.txt", "File.txt", "other.txt"].map(|name| row(&nav.current_path, name));
    let rebuilt = &rows[1..];
    for (mut anchor, expected) in [
        (Some(0), None),
        (Some(1), Some(0)),
        (Some(rows.len()), None),
        (None, None),
    ] {
        let saved = take_anchor(&nav, &rows, 2, &mut anchor);
        restore_anchor(saved, rebuilt, 2, &mut anchor);
        assert_eq!(anchor, expected);
    }
}

#[test]
fn single_explicit_and_cleared_selections_do_not_inherit_a_range() {
    let nav = NavigationState::new(signature(2).path, false);
    let rows = ["a.txt", "b.txt"].map(|name| row(&nav.current_path, name));
    let mut anchor = Some(0);
    assert!(take_anchor(&nav, &rows, 1, &mut anchor).is_none());
    assert_eq!(anchor, Some(0));

    for (count, new_anchor) in [(1, Some(1)), (0, None)] {
        let mut anchor = Some(0);
        let saved = take_anchor(&nav, &rows, 2, &mut anchor);
        anchor = new_anchor;
        restore_anchor(saved, &rows, count, &mut anchor);
        assert_eq!(anchor, new_anchor);
    }
}

#[test]
fn filtered_rename_reconciles_when_the_neighbor_takes_the_old_index() {
    let mut view = signature(2);
    view.search_query = "old".into();
    let nav = NavigationState::new(view.path.clone(), false);
    let filter = |rows: &[FileEntry]| {
        filter_items_opt_with_tags(rows, &view.search_query, None, &Default::default()).unwrap()
    };
    let mut rows = ["old-a.txt", "old-b.txt"].map(|name| row(&view.path, name));
    assert_eq!(filter(&rows)[0].path, rows[0].path);

    rows[0] = row(&view.path, "new.txt");
    let mut anchor = Some(0);
    let saved = take_anchor(&nav, &rows, 2, &mut anchor);
    let mut pending = Some(rows[0].path.clone());
    let visible = filter(&rows);
    assert_eq!(visible[0].path, rows[1].path);
    let hit = visible
        .iter()
        .any(|item| Some(&item.path) == pending.as_ref());
    assert!(finish_rebuild_selection(&mut pending, hit, false, &view));
    assert!(pending.is_none());
    restore_anchor(saved, &visible, 2, &mut anchor);
    assert!(anchor.is_none());
}

#[test]
fn streaming_waits_for_a_later_hit_and_keeps_its_focus() {
    let view = signature(2);
    let target = Path::new(&view.path).join("file.txt");
    for loading in [true, false] {
        let mut pending = Some(target.clone());
        assert!(!finish_rebuild_selection(&mut pending, false, true, &view));
        assert_eq!(pending.as_ref(), Some(&target));
        assert!(!finish_rebuild_selection(
            &mut pending,
            true,
            loading,
            &view
        ));
        assert!(pending.is_none());
        assert!(finish_rebuild_selection(
            &mut pending,
            false,
            loading,
            &view
        ));
    }
}

#[test]
fn final_miss_in_virtual_views_leaves_selection_to_the_view() {
    let mut view = signature(2);
    let rows = [row(&view.path, "file.txt")];
    for path in [
        COMPUTER_VIEW_ID.to_owned(),
        RECYCLE_BIN_VIEW_ID.to_owned(),
        tag_view_path(1),
        search_view_path(2, &view.path),
        r"C:\Folder\archive.zip".to_owned(),
    ] {
        view.path = path;
        let nav = NavigationState::new(view.path.clone(), false);
        let mut anchor = Some(0);
        assert!(take_anchor(&nav, &rows, 2, &mut anchor).is_none());
        assert_eq!(anchor, Some(0));
        let mut pending = Some("file.txt".into());
        assert!(!finish_rebuild_selection(&mut pending, false, false, &view));
        assert!(pending.is_none());
        assert!(finish_rebuild_selection(&mut pending, false, false, &view));
    }
}
