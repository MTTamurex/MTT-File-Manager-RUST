use super::*;
use crate::app::dual_panel::PanelSnapshot;
use crate::app::operations::selection::selected_paths_match;
use crate::domain::special_paths::{
    search_view_path, tag_view_path, COMPUTER_VIEW_ID, RECYCLE_BIN_VIEW_ID,
};
use crate::tabs::test_panel_snapshot;
use crate::ui::views::rectangle_selection::{RectangleSelectionState, RectangleSelectionView};
use eframe::egui;

const FOLDER: &str = r"C:\Folder";

fn row_in(folder: &str, name: &str) -> FileEntry {
    FileEntry {
        path: Path::new(folder).join(name),
        name: name.into(),
        is_dir: false,
        size: 1,
        modified: 0,
        created: None,
        folder_cover: None,
        drive_info: None,
        sync_status: crate::domain::file_entry::SyncStatus::None,
        is_hidden: false,
        recycle_bin: None,
    }
}

fn row(name: &str) -> FileEntry {
    row_in(FOLDER, name)
}

fn selected_panel() -> PanelSnapshot {
    selected_panel_in(FOLDER)
}

fn selected_panel_in(folder: &str) -> PanelSnapshot {
    let mut panel = test_panel_snapshot(folder);
    let file = row_in(folder, "file.txt");
    panel.selected_item = Some(0);
    panel.selection_anchor = Some(0);
    panel.scroll_to_selected = true;
    panel.selected_file = Some(file.clone());
    panel.multi_selection.insert(file.path.clone());
    panel.selected_metadata = Some((file.path.clone(), Default::default()));
    panel.items = Arc::new(vec![file]);
    panel.search_query = "file".into();
    panel.active_tag_filter = Some(7);
    panel
}

#[test]
fn commands_and_tab_restore_see_the_listed_paths_before_and_after_sorting() {
    let view = r"\\?\UNC\server\share\Folder";
    let cleaned = ImageViewerApp::clean_path(Path::new(view));
    let folder = cleaned.to_str().unwrap();
    let mut panel = selected_panel_in(folder);
    let second = row_in(folder, "file2.txt");
    panel.multi_selection.insert(second.path.clone());
    Arc::make_mut(&mut panel.items).extend([row_in(folder, "unselected.txt"), second]);
    let other = panel.clone();

    panel.path = view.into();
    let mut fresh = row_in(&panel.path, "FILE.txt");
    fresh.size = 20;
    fresh.modified = 42;
    fresh.created = Some(10);
    assert!(!selected_paths_match(&panel.items[0].path, &fresh.path));
    assert!(!panel.multi_selection.contains(&fresh.path));
    panel.all_items = Arc::new(vec![row_in(&panel.path, "file2.txt"), fresh]);
    assert!(!reconcile_panel!(panel, &panel.path));

    // The old index still belongs to the previous visible order.
    let focus = panel.selected_file.as_ref().unwrap();
    assert_eq!(panel.selected_item, Some(0));
    assert_eq!(panel.selection_anchor, Some(0));
    assert_eq!(focus.path, panel.items[0].path);
    assert_eq!(focus.path.as_os_str(), panel.all_items[1].path.as_os_str());
    assert_eq!((focus.size, focus.modified, focus.created), (1, 0, None));
    assert_eq!(panel.items[0].size, 1);
    assert_eq!(panel.items[1].path, other.items[1].path);
    assert_eq!(panel.items[2].path, panel.all_items[0].path);
    assert!(panel.multi_selection.contains(&panel.items[0].path));
    assert!(panel.multi_selection.contains(&panel.items[2].path));
    assert_eq!(panel.items_revision, other.items_revision + 1);
    assert_eq!(other.items[0].path, row_in(folder, "file.txt").path);
    assert!(other.multi_selection.contains(&other.items[0].path));

    panel.items = panel.all_items.clone();
    assert_eq!(panel.multi_selection.len(), 2);
    assert!(panel
        .items
        .iter()
        .all(|item| panel.multi_selection.contains(&item.path)));
    assert_eq!(
        panel
            .items
            .iter()
            .position(|item| selected_paths_match(&item.path, &focus.path)),
        Some(1)
    );
}

#[test]
fn exact_reload_keeps_shared_rows_and_their_revision() {
    let mut panel = selected_panel();
    panel.view_mode = ViewMode::Miller;
    panel.all_items = panel.items.clone();
    let revision = panel.items_revision;
    assert!(!reconcile_panel!(panel, &panel.path));
    assert!(Arc::ptr_eq(&panel.items, &panel.all_items));
    assert_eq!(panel.items_revision, revision);
    assert!(panel.multi_selection.contains(&panel.items[0].path));
}

#[test]
fn a_lone_row_follows_separator_or_case_changes() {
    for fresh in [row_in("C:/Folder", "file.txt"), row("FILE.txt")] {
        let mut panel = selected_panel();
        panel.all_items = Arc::new(vec![fresh]);
        assert!(!reconcile_panel!(panel, &panel.path));
        let listed = &panel.all_items[0].path;
        let key = panel.multi_selection.get(listed).unwrap();
        assert_eq!(key.as_os_str(), listed.as_os_str());
        assert_eq!(panel.items[0].path.as_os_str(), listed.as_os_str());
        let focus = panel.selected_file.as_ref().unwrap();
        assert_eq!(focus.path.as_os_str(), listed.as_os_str());
    }
}

#[test]
fn a_deleted_sibling_never_selects_or_duplicates_the_survivor_in_either_order() {
    for (gone, kept) in [("A.txt", "a.txt"), ("a.txt", "A.txt")] {
        for index in [0, 1] {
            let mut panel = test_panel_snapshot(FOLDER);
            let mut previous = vec![row(gone), row(kept)];
            previous.swap(0, index);
            panel.items = Arc::new(previous);
            panel.selected_item = Some(index);
            panel.selected_file = Some(row(gone));
            panel.multi_selection.insert(row(gone).path);
            panel.all_items = Arc::new(vec![row(kept)]);
            let visible = panel.items.clone();
            let revision = panel.items_revision;

            assert!(reconcile_panel!(panel, &panel.path));
            assert!(panel.multi_selection.is_empty());
            assert!(panel.selected_file.is_none() && panel.selected_item.is_none());
            assert!(Arc::ptr_eq(&panel.items, &visible));
            assert_eq!(panel.items_revision, revision);
        }
    }
}

#[test]
fn selected_siblings_remain_distinct_even_when_one_was_filtered_out() {
    for (kept, clear_focus) in [("file.txt", false), ("FILE.txt", true)] {
        let mut panel = selected_panel();
        panel.multi_selection.insert(row("FILE.txt").path);
        panel.all_items = Arc::new(vec![row(kept)]);
        let visible = panel.items.clone();

        assert_eq!(reconcile_panel!(panel, &panel.path), clear_focus);
        let survivor = panel.all_items[0].path();
        assert_eq!(
            panel.selected_file.as_ref().map(FileEntry::path),
            (!clear_focus).then_some(survivor)
        );
        assert_eq!(panel.multi_selection.len(), 1);
        assert!(panel.multi_selection.contains(survivor));
        assert!(Arc::ptr_eq(&panel.items, &visible));
    }
}

#[test]
fn surviving_sibling_can_still_follow_a_parent_alias() {
    for folder in [r"\\?\C:\Folder", r"C:\FOLDER"] {
        let mut panel = selected_panel();
        Arc::make_mut(&mut panel.items).push(row("FILE.txt"));
        panel.multi_selection.insert(row("FILE.txt").path);
        panel.all_items = Arc::new(vec![row_in(folder, "file.txt")]);

        assert!(!reconcile_panel!(panel, &panel.path));
        let listed = &panel.all_items[0].path;
        assert_eq!(panel.multi_selection.len(), 1);
        assert!(panel.multi_selection.contains(listed));
        assert_eq!(panel.selected_file.as_ref().unwrap().path(), listed);
        assert_eq!(panel.items[0].path(), listed);
        assert_eq!(panel.items[1].path, row("FILE.txt").path);
    }
}

#[test]
fn unc_parent_alias_preserves_each_selected_sibling_in_either_order() {
    let view = r"\\?\UNC\server\share\Folder";
    let cleaned = ImageViewerApp::clean_path(Path::new(view));
    let folder = cleaned.to_str().unwrap();
    for both in [false, true] {
        for index in [0, 1] {
            let mut panel = selected_panel_in(folder);
            panel.path = view.into();
            let sibling = row_in(folder, "FILE.txt");
            if both {
                panel.multi_selection.insert(sibling.path.clone());
            }
            Arc::make_mut(&mut panel.items).push(sibling);
            let mut listed = vec![row_in(view, "file.txt"), row_in(view, "FILE.txt")];
            listed.swap(0, index);
            panel.all_items = Arc::new(listed);

            assert!(!reconcile_panel!(panel, &panel.path));
            let focused = panel.all_items[index].path();
            let other = panel.all_items[1 - index].path();
            assert_eq!(panel.selected_file.as_ref().unwrap().path(), focused);
            assert_eq!(panel.items[0].path(), focused);
            assert_eq!(panel.multi_selection.len(), 1 + usize::from(both));
            assert!(panel.multi_selection.contains(focused));
            assert_eq!(panel.multi_selection.contains(other), both);
            if both {
                assert_eq!(panel.items[1].path(), other);
            }
        }
    }
}

#[test]
fn exact_leaf_still_requires_a_unique_parent_alias() {
    let mut panel = selected_panel();
    panel.all_items = Arc::new(vec![
        row_in(r"\\?\C:\Folder", "file.txt"),
        row_in(r"\\?\C:\FOLDER", "file.txt"),
    ]);
    assert!(reconcile_panel!(panel, &panel.path));
    assert!(panel.multi_selection.is_empty() && panel.selected_file.is_none());
}

#[test]
fn exact_matches_win_and_an_ambiguous_alias_never_selects_a_neighbor() {
    let mut panel = selected_panel();
    let previous = panel.items.clone();
    panel
        .multi_selection
        .insert(r"\\?\C:\Folder\FiLe.txt".into());
    panel.all_items = Arc::new(vec![row("FILE.txt"), row("file.txt"), row("File.txt")]);
    assert!(!reconcile_panel!(panel, &panel.path));
    assert_eq!(panel.multi_selection.len(), 1);
    assert!(panel.multi_selection.contains(&panel.all_items[1].path));
    assert_eq!(panel.selected_file.as_ref().unwrap().path, previous[0].path);
    assert!(Arc::ptr_eq(&panel.items, &previous));

    panel.all_items = Arc::new(vec![row("FILE.txt"), row("File.txt")]);
    assert!(reconcile_panel!(panel, &panel.path));
    assert!(panel.selected_file.is_none() && panel.selected_item.is_none());
    assert!(panel.multi_selection.is_empty());
    assert!(Arc::ptr_eq(&panel.items, &previous));
}

#[test]
fn empty_completion_retires_both_command_sources_before_the_visible_sort() {
    let mut panel = selected_panel();
    panel.selected_thumbnail = Some(egui::Context::default().load_texture(
        "preview",
        egui::ColorImage::filled([1, 1], egui::Color32::BLACK),
        Default::default(),
    ));
    panel.rectangle_selection_state = Some(RectangleSelectionState::new(
        RectangleSelectionView::List,
        egui::Pos2::ZERO,
        panel.multi_selection.clone(),
        Default::default(),
        Default::default(),
        panel.generation,
    ));
    let other = panel.clone();
    assert!(reconcile_panel!(panel, &panel.path));
    assert!(panel.all_items.is_empty() && !panel.items.is_empty());
    assert!(panel.multi_selection.is_empty() && panel.selected_item.is_none());
    assert!(panel.selected_file.is_none() && panel.selected_metadata.is_none());
    assert!(panel.selected_thumbnail.is_none() && !panel.scroll_to_selected);
    assert!(panel.selection_anchor.is_none() && panel.rectangle_selection_state.is_none());
    assert_eq!(panel.search_query, "file");
    assert_eq!(panel.active_tag_filter, Some(7));
    assert_eq!(other.selected_item, Some(0));
    assert!(other.multi_selection.contains(&other.items[0].path));
    assert!(other.selected_file.is_some() && other.selected_thumbnail.is_some());
}

#[test]
fn surviving_focus_keeps_filtered_paths_and_loses_only_missing_paths() {
    let mut panel = selected_panel();
    let previous = panel.items.clone();
    let filtered = PathBuf::from(r"\\?\C:\Folder\FILTERED.txt");
    let focus = panel.items[0].clone();
    panel.multi_selection.insert(filtered.clone());
    panel.multi_selection.insert(row("removed.txt").path);
    panel.all_items = Arc::new(vec![focus.clone(), row("filtered.txt")]);
    assert!(!reconcile_panel!(panel, &panel.path));
    assert_eq!(panel.selected_file.as_ref().unwrap().path, focus.path);
    assert_eq!(panel.selected_item, Some(0));
    assert!(panel.selected_metadata.is_some() && panel.scroll_to_selected);
    assert_eq!(panel.multi_selection.len(), 2);
    assert!(panel.multi_selection.contains(&focus.path));
    assert!(panel.multi_selection.contains(&panel.all_items[1].path));
    assert!(!panel.multi_selection.contains(&filtered));
    assert!(Arc::ptr_eq(&panel.items, &previous));
    assert_eq!(panel.search_query, "file");
    assert_eq!(panel.active_tag_filter, Some(7));
}

#[test]
fn missing_focus_does_not_drop_survivors_or_select_a_replacement() {
    let mut panel = selected_panel();
    let other = row("other.txt");
    panel.multi_selection.insert(other.path.clone());
    panel.all_items = Arc::new(vec![
        row_in(r"C:Folder", "file.txt"),
        row_in(r"C:\Other", "file.txt"),
        row_in(r"D:\Folder", "file.txt"),
        other.clone(),
    ]);
    assert!(reconcile_panel!(panel, &panel.path));
    assert!(panel.selected_item.is_none() && panel.selected_file.is_none());
    assert!(panel.selected_metadata.is_none());
    assert_eq!(panel.multi_selection, FxHashSet::from_iter([other.path]));
}

#[test]
fn ctrl_deselected_focus_is_not_inserted_into_the_selection() {
    let mut panel = selected_panel();
    panel.multi_selection.clear();
    panel.multi_selection.insert(row("removed.txt").path);
    panel.all_items = Arc::new(vec![row("FILE.txt")]);
    assert!(!reconcile_panel!(panel, &panel.path));
    assert!(panel.multi_selection.is_empty());
    assert_eq!(panel.items[0].path, panel.all_items[0].path);
    assert_eq!(
        panel.selected_file.as_ref().unwrap().path,
        panel.items[0].path
    );
    assert!(panel.selected_metadata.is_some());
    assert_eq!(panel.selected_item, Some(0));
}

#[test]
fn index_only_focus_tracks_the_old_row_without_creating_a_selection() {
    let mut panel = selected_panel();
    panel.selected_file = None;
    panel.multi_selection.clear();
    panel.all_items = Arc::new(vec![row("other.txt"), row("FILE.txt")]);
    assert!(!reconcile_panel!(panel, &panel.path));
    assert_eq!(panel.selected_item, Some(0));
    assert_eq!(panel.items[0].path, panel.all_items[1].path);
    assert!(panel.selected_file.is_none() && panel.multi_selection.is_empty());
}

#[test]
fn empty_miller_column_does_not_own_ancestor_selection() {
    let mut panel = selected_panel();
    panel.view_mode = ViewMode::Miller;
    panel.path = r"C:\Folder\Child".into();
    panel.selected_item = None;
    panel.items = Arc::default();
    panel
        .multi_selection
        .insert(r"C:\Folder\Child\file.txt".into());
    assert!(!reconcile_panel!(panel, &panel.path));
    assert_eq!(panel.multi_selection.len(), 1);
    assert!(panel.multi_selection.contains(&row("file.txt").path));
    assert!(panel.selected_file.is_some() && panel.selected_metadata.is_some());
}

#[test]
fn virtual_views_and_incomplete_listings_do_not_prune_selection() {
    let mut panel = selected_panel();
    for view in [
        COMPUTER_VIEW_ID,
        RECYCLE_BIN_VIEW_ID,
        &tag_view_path(7),
        &search_view_path(1, FOLDER),
        r"\\server",
        r"C:\Folder\archive.zip",
    ] {
        assert!(!reconcile_panel!(panel, view));
    }
    panel.is_loading_folder = true;
    assert!(!reconcile_panel!(panel, &panel.path));
    panel.is_loading_folder = false;
    panel.pending_all_items_clear = true;
    assert!(!reconcile_panel!(panel, &panel.path));
    assert!(panel.multi_selection.contains(&panel.items[0].path));
    assert!(panel.selected_file.is_some() && panel.selected_metadata.is_some());
}
