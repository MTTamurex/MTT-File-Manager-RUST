use super::super::row;
use super::*;
use crate::app::operations::folder_loading::allocate_folder_load_generation;
use crate::domain::special_paths::{search_view_path, tag_view_path};
use crate::domain::undo::OperationOrigin;
use crate::tabs::test_panel_snapshot;

#[test]
fn each_listing_and_selection_follow_the_rename_in_the_panels_spelling() {
    let source = Path::new(r"D:\Data\Folder\item.txt");
    let rename = Rename::new(source, "After.txt");
    for view in [
        r"D:\Data\Folder",
        "D:/Data/Folder/",
        r"D:\Data\.\Folder",
        r"\\?\d:\data\Folder",
        "d:/data/./Folder/",
    ] {
        assert!(matches_folder(
            &ImageViewerApp::normalized_listing_path(view),
            source.parent().unwrap()
        ));
        let mut panel = test_panel_snapshot(view);
        let folder = tab_listing_path(view);
        let old = folder.join("item.txt");
        let new = folder.join("After.txt");
        let other = folder.join("other.txt");
        panel.items = Arc::new(vec![row(old.clone()), row(other.clone())]);
        panel.all_items = panel.items.clone();
        panel.selected_file = Some(panel.items[0].clone());
        panel.multi_selection.extend([old, other.clone()]);
        let before = Arc::as_ptr(&panel.items);
        assert_eq!(
            rename.update_rows(
                &mut panel.all_items,
                &mut panel.items,
                &mut panel.items_revision,
                Some(&new)
            ),
            Some(0)
        );
        assert!(rename.update_selection(
            &mut panel.selected_file,
            &mut panel.multi_selection,
            Some(&new)
        ));
        assert_eq!(panel.items_revision, 1);
        assert_eq!(Arc::as_ptr(&panel.items), before);
        assert!(Arc::ptr_eq(&panel.items, &panel.all_items));
        assert_eq!(panel.items[0].path.as_os_str(), new.as_os_str());
        assert_eq!(
            panel.selected_file.unwrap().path.as_os_str(),
            new.as_os_str()
        );
        assert_eq!(
            panel.multi_selection.get(&new).unwrap().as_os_str(),
            new.as_os_str()
        );
        assert!(panel.multi_selection.contains(&other));
    }
    assert!(!rename.matches(Path::new(r"D:Data\Folder\item.txt")));
    assert!(!rename.matches(Path::new(r"D:\Data\Folder2\item.txt")));
    assert!(!matches_folder("::tag::1", Path::new("::tag::1")));
}

#[test]
fn exact_leaf_wins_in_both_orders_even_when_the_parent_is_an_alias() {
    let rename = Rename::new(Path::new(r"\\?\C:\Folder\a.txt"), "other.txt");
    let folder = Path::new("c:/folder");
    let old = folder.join("a.txt");
    let sibling = folder.join("A.txt");
    let new = folder.join("other.txt");
    for index in [0, 1] {
        let mut panel = test_panel_snapshot("c:/folder");
        let mut rows = vec![row(old.clone()), row(sibling.clone())];
        rows.swap(0, index);
        panel.items = Arc::new(rows);
        panel.all_items = panel.items.clone();
        panel.selected_file = Some(row(sibling.clone()));
        panel.multi_selection.insert(sibling.clone());
        assert!(!rename.update_selection(
            &mut panel.selected_file,
            &mut panel.multi_selection,
            Some(&new)
        ));
        assert_eq!(
            rename.update_rows(
                &mut panel.all_items,
                &mut panel.items,
                &mut panel.items_revision,
                Some(&new)
            ),
            Some(index)
        );
        assert!(Arc::ptr_eq(&panel.items, &panel.all_items));
        assert_eq!(panel.items[index].path, new);
        assert_eq!(panel.items[1 - index].path, sibling);
        assert_eq!(panel.selected_file.unwrap().path, sibling);
        assert_eq!(panel.multi_selection.len(), 1);
        assert!(panel.multi_selection.contains(&sibling));
    }
}

#[test]
fn panel_routes_protect_search_rows_on_either_side_without_confirming_a_folder() {
    let source = Path::new(r"C:\Folder\A\file.txt");
    let sibling = Path::new(r"C:\Folder\a\file.txt");
    let rename = Rename::new(source, "new.txt");
    let first = search_view_path(1, r"C:\Folder");
    let second = search_view_path(2, r"C:\Folder");
    let tag = tag_view_path(1);
    let folder = "c:/folder/A";
    for (views, handled) in [
        ([first.as_str(), r"C:\Other"], [true, false]),
        ([tag.as_str(), second.as_str()], [false, true]),
        ([first.as_str(), second.as_str()], [true, true]),
        ([folder, second.as_str()], [true, true]),
        ([first.as_str(), folder], [true, true]),
        ([folder, tag.as_str()], [true, false]),
    ] {
        let search = OnceCell::new();
        let routes = views.map(|view| {
            let parent = matches_folder(
                &ImageViewerApp::normalized_listing_path(view),
                source.parent().unwrap(),
            );
            assert_eq!(parent, view == folder);
            rename.for_panel(view, parent, &search)
        });
        // The same decision controls visiting the inactive pane and skipping
        // the case-folded tag pass, even when the source is filtered out.
        assert_eq!(routes.map(|route| route.is_some()), handled);
        for (view, route) in views.into_iter().zip(routes) {
            if let Some(matcher) = route {
                assert!(matcher.matches(source));
                if view == folder {
                    assert!(std::ptr::eq(matcher, &rename));
                } else {
                    assert!(std::ptr::eq(matcher, search.get().unwrap()));
                    assert!(!matcher.matches(sibling));
                }
            }
        }
    }
}

#[test]
fn search_renames_the_same_parent_in_opposite_orders_and_keeps_the_sibling_focused() {
    let old = Path::new(r"\\?\C:\Folder\A\file.txt");
    let rename = Rename::new(old, "new.txt").for_search();
    let source = Path::new("C:/Folder/A/file.txt");
    let sibling = Path::new(r"C:\Folder\a\file.txt");
    let new = old.with_file_name("new.txt");
    for index in [0, 1] {
        let mut paths = [source, sibling];
        paths.swap(0, index);
        let mut all = Arc::new(paths.iter().map(|p| row(p.to_path_buf())).collect());
        let mut visible = Arc::new(paths.iter().rev().map(|p| row(p.to_path_buf())).collect());
        let mut focus = Some(row(sibling.into()));
        let mut multi = [sibling.to_owned(), source.to_owned()]
            .into_iter()
            .collect();
        let mut revision = 0;
        assert!(!rename.update_selection(&mut focus, &mut multi, Some(&new)));
        assert_eq!(
            rename.update_rows(&mut all, &mut visible, &mut revision, Some(&new)),
            Some(1 - index)
        );
        assert_eq!(revision, 1);
        assert_eq!(all[index].path, new);
        assert_eq!(visible[1 - index].path, new);
        assert_eq!(all[1 - index].path, sibling);
        assert_eq!(visible[index].path, sibling);
        assert_eq!(focus.unwrap().path, sibling);
        assert_eq!(multi.len(), 2);
        assert!(multi.contains(sibling) && multi.contains(&new));
        assert!(!multi.contains(source));
    }
}

#[test]
fn filtered_search_never_falls_back_to_the_only_visible_parent() {
    let source = Path::new(r"C:\Folder\A\file.txt");
    let sibling = Path::new(r"C:\Folder\a\file.txt");
    for old in [source, Path::new(r"C:\FOLDER\A\file.txt")] {
        let event = Rename::new(old, "new.txt");
        let search = OnceCell::new();
        let mut panel = test_panel_snapshot(&search_view_path(1, r"C:\Folder"));
        let rename = event.for_panel(&panel.path, false, &search).unwrap();
        let new = old.with_file_name("new.txt");
        panel.all_items = Arc::new(vec![row(sibling.into()), row(source.into())]);
        panel.items = Arc::new(vec![row(sibling.into())]);
        panel.selected_file = Some(row(sibling.into()));
        panel.multi_selection.insert(sibling.into());
        assert!(!rename.update_selection(
            &mut panel.selected_file,
            &mut panel.multi_selection,
            Some(&new)
        ));
        assert_eq!(
            rename.update_rows(
                &mut panel.all_items,
                &mut panel.items,
                &mut panel.items_revision,
                Some(&new)
            ),
            None
        );
        assert_eq!(panel.items_revision, u64::from(old == source));
        assert_eq!(
            panel.all_items[1].path,
            if old == source { new.as_path() } else { source }
        );
        assert_eq!(panel.all_items[0].path, sibling);
        assert_eq!(panel.items[0].path, sibling);
        assert_eq!(panel.selected_file.unwrap().path, sibling);
        assert!(panel.multi_selection.contains(sibling));
    }
}

#[test]
fn filtered_sibling_and_multi_selection_survive_a_case_only_rename_or_removal() {
    let old = PathBuf::from(r"C:\Folder\a.txt");
    let sibling = old.with_file_name("A.txt");
    let new = old.with_file_name("a.TXT");
    for (name, target) in [("a.TXT", Some(new.as_path())), ("Thumbs.db", None)] {
        let rename = Rename::new(&old, name);
        let mut all = Arc::new(vec![row(sibling.clone()), row(old.clone())]);
        let mut visible = Arc::new(vec![row(sibling.clone())]);
        let mut focus = Some(row(old.clone()));
        let mut multi = [sibling.clone(), old.clone()].into_iter().collect();
        let mut revision = 0;
        assert!(rename.update_selection(&mut focus, &mut multi, target));
        assert_eq!(
            rename.update_rows(&mut all, &mut visible, &mut revision, target),
            None
        );
        assert_eq!(revision, 1);
        assert_eq!(visible[0].path, sibling);
        assert_eq!(all[0].path, sibling);
        assert_eq!(all.get(1).map(FileEntry::path), target);
        assert_eq!(focus.as_ref().map(FileEntry::path), target);
        assert!(multi.contains(&sibling));
        assert!(!multi.contains(&old));
        assert_eq!(multi.contains(&new), target.is_some());
    }
}

#[test]
fn excluded_row_is_unavailable_to_commands_even_with_a_partial_listing() {
    let rename = Rename::new(Path::new(r"D:\Folder\item.txt"), "Thumbs.db");
    let old = PathBuf::from("d:/folder/item.txt");
    let other = old.with_file_name("other.txt");
    for focus in [0, 1] {
        let mut visible = Arc::new(vec![row(old.clone()), row(other.clone())]);
        let mut prefix = Arc::new(vec![row(other.clone())]);
        let mut selected = Some(visible[focus].clone());
        let mut multi = [old.clone(), other.clone()].into_iter().collect();
        let mut revision = 8;
        let removed = rename
            .update_rows(&mut prefix, &mut visible, &mut revision, None)
            .unwrap();
        rename.update_selection(&mut selected, &mut multi, None);
        let index = after_removal(Some(focus), removed);
        assert_eq!(revision, 9);
        assert_eq!((prefix.len(), visible.len()), (1, 1));
        assert_eq!(visible[0].path, other);
        assert_eq!(index, (focus == 1).then_some(0));
        assert_eq!(
            selected.map(|item| item.path),
            index.map(|i| visible[i].path.clone())
        );
        assert_eq!(multi.len(), 1);
        assert!(multi.contains(&other));
    }
}

#[test]
fn name_filter_and_archive_transitions_require_enumeration_in_both_directions() {
    for name in [
        "Desktop.ini",
        "Thumbs.db",
        "$Recycle.Bin",
        "System Volume Information",
    ] {
        assert_eq!(classify(Path::new("item.txt"), name), Change::Exclude);
        assert_eq!(classify(Path::new(name), "item.txt"), Change::Rediscover);
    }
    assert_eq!(classify(Path::new("a.txt"), "a.ZIP"), Change::Rediscover);
    assert_eq!(classify(Path::new("a.zip"), "a.txt"), Change::Rediscover);
    assert_eq!(classify(Path::new("a.zip"), "b.7z"), Change::Rename);
}

#[test]
fn incomplete_streams_retire_once_across_frames_and_follow_focus() {
    let ctx = egui::Context::default();
    let old = allocate_folder_load_generation();
    let other = allocate_folder_load_generation();
    let mut generation = old;
    assert!(!Change::Rename.needs_reload(false, false, false));
    for (loading, clear, error) in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        assert!(Change::Rename.needs_reload(loading, clear, error));
        defer_reload(&ctx, generation, || {
            assert_eq!(
                generation, old,
                "only the first step retires the old stream"
            );
            generation = allocate_folder_load_generation();
            generation
        });
    }
    assert_ne!(generation, old);
    assert_ne!(generation, other);
    // Focus swapped. A batch for the retired generation reaches neither pane.
    assert!(![other, generation].contains(&old));
    assert_eq!(take_reloads(&ctx, other, Some(generation)), (false, true));
    assert_eq!(take_reloads(&ctx, generation, Some(other)), (false, false));

    defer_reload(&ctx, old, || generation);
    let second = allocate_folder_load_generation();
    defer_reload(&ctx, other, || second);
    assert_eq!(take_reloads(&ctx, second, Some(generation)), (true, true));

    // The second pane navigated away before completion.
    defer_reload(&ctx, other, || second);
    assert_eq!(
        take_reloads(&ctx, generation, Some(allocate_folder_load_generation())),
        (false, false)
    );
}

#[test]
fn a_failed_unpark_can_end_with_only_finished_no_refresh() {
    let mut progress = BatchRenameProgress {
        completed: 1,
        total: 2,
        current_name: None,
    };
    let finished = FileOperationResult::FinishedNoRefresh;
    assert!(!ends_batch(&finished, 2, None));
    assert!(!ends_batch(&finished, 2, Some(&progress)));
    progress.completed = 2;
    assert!(ends_batch(&finished, 2, Some(&progress)));
    assert!(ends_batch(&finished, 1, None));
    for origin in [OperationOrigin::User, OperationOrigin::Undo] {
        assert!(ends_batch(
            &FileOperationResult::RenameBatchCompleted { count: 1, origin },
            2,
            None
        ));
    }
}
