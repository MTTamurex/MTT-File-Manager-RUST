use super::super::reload::restore_active_listing;
use super::{listing, store_selection, TabState};
use crate::app::operations::navigation::selection::{
    handle_ctrl_click, handle_shift_click, handle_simple_click, SelectionResult,
};
use crate::application::sorting::sort_items;
use crate::domain::file_entry::{FileEntry, SyncStatus};
use crate::tabs::TabManager;
use std::path::Path;
use std::sync::Arc;

fn rows(folder: &str) -> Arc<Vec<FileEntry>> {
    Arc::new(
        ["e.txt", "a.txt", "b.txt", "c.txt", "d.txt"]
            .into_iter()
            .map(|name| FileEntry {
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
            })
            .collect(),
    )
}

fn store_click(tab: &mut TabState, click: &SelectionResult) {
    store_selection(
        tab,
        click.selected_item,
        click.selection_anchor,
        &click.multi_selection,
    );
}

#[test]
fn returning_before_the_final_sort_restores_the_original_range_anchor() {
    let mut tabs = TabManager::new_at_path(r"C:\FolderA");
    tabs.new_background_tab_at(r"D:\FolderB").unwrap();
    let visible = rows(&tabs.active().path);
    let mut pending = visible.clone();
    Arc::make_mut(&mut pending).rotate_left(2);
    let range = handle_shift_click(1, &visible[1].path, Some(0), &Default::default(), |i| {
        visible.get(i).map(|item| item.path.clone())
    });
    let tab = tabs.active_mut();
    listing::store_tab_listing(tab, &visible, &pending, (true, usize::MAX));
    store_click(tab, &range);
    tab.selected_file = Some(visible[1].clone());

    tabs.next_tab();
    let mut items = rows(&tabs.active().path);
    let mut all_items = items.clone();
    let other = handle_simple_click(2, &items[2].path);
    let mut anchor = other.selection_anchor;
    listing::store_tab_listing(tabs.active_mut(), &items, &all_items, (false, 0));
    store_click(tabs.active_mut(), &other);
    assert_eq!(anchor, Some(2));

    tabs.prev_tab();
    let tab = tabs.active_mut();
    restore_active_listing(tab, &mut items, &mut all_items, &mut anchor, &mut None);
    assert!(tab.pending_items_rebuild);
    assert!(Arc::ptr_eq(&items, &visible) && Arc::ptr_eq(&all_items, &pending));
    assert_eq!(tab.selected_item, Some(1));
    assert_eq!(tab.multi_selection, range.multi_selection);
    assert_eq!(anchor, Some(0));

    // At delivery the rebuild follows the path at the restored visible index.
    let origin = &items[anchor.unwrap()].path;
    let sorted = Arc::make_mut(&mut all_items);
    sort_items(
        sorted,
        tab.sort_mode,
        tab.sort_descending,
        tab.folders_position,
    );
    let moved = sorted.iter().position(|item| &item.path == origin);
    assert_eq!(moved, Some(4));
    let next = handle_shift_click(2, &sorted[2].path, moved, &tab.multi_selection, |i| {
        sorted.get(i).map(|item| item.path.clone())
    });
    assert!(next.multi_selection.contains(&sorted[3].path));
    assert!(!next.multi_selection.contains(&sorted[1].path));
}

#[test]
fn compacted_listing_keeps_the_anchor_of_a_ctrl_deselected_row() {
    let mut tab = TabState::new_at_path(0, r"C:\Folder");
    let visible = rows(&tab.path);
    let first = handle_simple_click(2, &visible[2].path);
    let toggled = handle_ctrl_click(2, &visible[2].path, &first.multi_selection);
    listing::store_tab_listing(&mut tab, &visible, &visible, (false, 0));
    store_click(&mut tab, &toggled);
    assert!(tab.items_snapshot_compact && tab.items.is_empty());
    assert!(tab.multi_selection.is_empty());

    let mut items = Arc::default();
    let mut anchor = Some(0);
    restore_active_listing(
        &mut tab,
        &mut items,
        &mut Arc::default(),
        &mut anchor,
        &mut None,
    );
    assert!(Arc::ptr_eq(&items, &visible));
    assert_eq!(anchor, Some(2));
}

#[test]
fn missing_or_out_of_range_anchor_clears_the_previous_anchor() {
    let mut tab = TabState::new_at_path(0, r"C:\Folder");
    let all = rows(&tab.path);
    let visible = Arc::new(all[..2].to_vec());
    for saved in [None, Some(visible.len())] {
        listing::store_tab_listing(&mut tab, &visible, &all, (false, 0));
        tab.selection_anchor = Some(0);
        store_selection(&mut tab, Some(1), saved, &Default::default());
        assert!(tab.selection_anchor.is_none());

        // A previously valid index may also outlive a shortened snapshot.
        tab.selection_anchor = saved;
        let mut anchor = Some(0);
        restore_active_listing(
            &mut tab,
            &mut Arc::default(),
            &mut Arc::default(),
            &mut anchor,
            &mut None,
        );
        assert!(anchor.is_none() && tab.selection_anchor.is_none());
    }
}

#[test]
fn hidden_filter_selection_reset_discards_the_saved_anchor() {
    let mut tab = TabState::new_at_path(0, r"C:\Folder");
    tab.selection_anchor = Some(0);
    tab.clear_stored_listing_selection();
    assert!(tab.selection_anchor.is_none());
}
