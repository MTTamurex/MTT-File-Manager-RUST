use super::*;
use crate::domain::special_paths::{search_base_from_view_path, search_view_path};

#[test]
fn only_folder_progress_accepts_an_unconfirmed_case_variant() {
    let view = search_view_path(5, r"D:\Folder");
    let base = search_base_from_view_path(&view);
    for (base, completed, removed_row) in [
        (base, false, false),
        (base, true, false),
        (None, false, true),
        (None, true, false),
    ] {
        let mut all = Arc::new(vec![entry(r"D:\Folder\a.txt")]);
        let mut visible = all.clone();
        let before = all.clone();
        let removed = remove(
            &[r"D:\Folder\A.txt".into()],
            completed,
            base,
            &mut all,
            &mut visible,
            &mut FxHashSet::default(),
            &mut None,
            &mut None,
            &mut None,
        );
        assert_eq!(removed.rows, removed_row);
        assert_eq!(visible.is_empty(), removed_row);
        assert_eq!(Arc::ptr_eq(&before, &visible), !removed_row);
        assert!(Arc::ptr_eq(&all, &visible));
    }
}

#[test]
fn repeated_search_progress_preserves_the_other_leaf_across_namespace_aliases() {
    let view = search_view_path(6, r"D:\Folder");
    let mut all = Arc::new(vec![entry(r"D:\Folder\A.txt"), entry(r"D:\Folder\a.txt")]);
    let mut visible = Arc::new(vec![
        entry("d:/folder/./a.txt"),
        entry(r"\\.\D:\Folder\A.txt"),
    ]);
    for (path, completed, changed) in [
        (r"\\?\D:\FOLDER\A.txt", false, true),
        (r"\\?\D:\FOLDER\A.txt", false, false),
        (r"\??\D:\Folder\A.txt", true, false),
    ] {
        let removed = remove(
            &[path.into()],
            completed,
            search_base_from_view_path(&view),
            &mut all,
            &mut visible,
            &mut FxHashSet::default(),
            &mut None,
            &mut None,
            &mut None,
        );
        assert_eq!(removed.rows, changed);
        assert_eq!((all.len(), visible.len()), (1, 1));
        assert_eq!(all[0].name, "a.txt");
        assert_eq!(visible[0].name, "a.txt");
    }
}

#[test]
fn search_accepts_a_leaf_alias_confirmed_by_the_selected_file_or_multi_selection() {
    let view = search_view_path(7, r"D:\Folder");
    let target = r"D:\Folder\A.txt";
    for completed in [false, true] {
        for focused in [false, true] {
            let mut all = Arc::new(vec![entry("d:/folder/./a.txt")]);
            let mut visible = Arc::new(vec![entry(r"\\?\D:\FOLDER\a.txt")]);
            let mut selected = focused.then(|| entry(target));
            let mut focus = focused.then_some(0);
            let mut multi = FxHashSet::default();
            if !focused {
                multi.insert(PathBuf::from(target));
            }
            let removed = remove(
                &[target.into()],
                completed,
                search_base_from_view_path(&view),
                &mut all,
                &mut visible,
                &mut multi,
                &mut selected,
                &mut focus,
                &mut None,
            );
            assert!(removed.rows && all.is_empty() && visible.is_empty());
            assert_eq!(removed.selected_file, focused);
            assert!(selected.is_none() && focus.is_none() && multi.is_empty());
        }
    }
}

#[test]
fn repeated_search_deletion_keeps_the_other_parent_without_selection() {
    let view = search_view_path(1, r"D:\Folder");
    let upper = r"D:\Folder\A\file.txt";
    let lower = r"D:\Folder\a\file.txt";
    for (target, sibling) in [(upper, lower), (lower, upper)] {
        let mut all = Arc::new(vec![entry(upper), entry(lower)]);
        let mut visible = all.clone();
        for (completed, changed) in [(false, true), (false, false), (true, false), (true, false)] {
            let before = visible.clone();
            let removed = remove(
                &[target.into()],
                completed,
                search_base_from_view_path(&view),
                &mut all,
                &mut visible,
                &mut FxHashSet::default(),
                &mut None,
                &mut None,
                &mut None,
            );
            assert_eq!(removed.rows, changed);
            assert_eq!(Arc::ptr_eq(&before, &visible), !changed);
            assert!(Arc::ptr_eq(&all, &visible));
            assert_eq!(visible.len(), 1);
            assert_eq!(visible[0].path.as_os_str(), sibling);
        }
    }
}

#[test]
fn search_aliases_in_opposite_orders_preserve_sibling_focus_selection_and_anchor() {
    let view = search_view_path(2, r"\\?\D:\Folder");
    let sibling = r"D:\Folder\a\Child\file.txt";
    let visible_sibling = r"\\?\d:\FOLDER\a/Child/file.txt";
    let selected_sibling = r"\??\D:\folder\a\Child\file.txt";
    for reverse in [false, true] {
        for first_completed in [false, true] {
            let mut all = vec![entry(r"D:\Folder\A\Child\file.txt"), entry(sibling)];
            let mut visible = vec![
                entry(visible_sibling),
                entry(r"\\.\D:\folder\\A\.\Child\file.txt"),
            ];
            if reverse {
                all.reverse();
                visible.reverse();
            }
            let mut all = Arc::new(all);
            let mut visible = Arc::new(visible);
            let mut selected = Some(entry(sibling));
            let mut multi = FxHashSet::from_iter([
                PathBuf::from("d:/Folder/A/Child/file.txt"),
                PathBuf::from(selected_sibling),
            ]);
            let mut focus = Some(usize::from(reverse));
            let mut anchor = focus;
            for (target, completed, changed) in [
                (r"\\?\D:\FOLDER\A/Child/file.txt", first_completed, true),
                (r"\??\d:\Folder\A\Child\file.txt", true, false),
            ] {
                let removed = remove(
                    &[target.into()],
                    completed,
                    search_base_from_view_path(&view),
                    &mut all,
                    &mut visible,
                    &mut multi,
                    &mut selected,
                    &mut focus,
                    &mut anchor,
                );
                assert_eq!(removed.rows, changed);
                assert!(!removed.selected_file);
                assert_eq!((all.len(), visible.len()), (1, 1));
                assert_eq!(all[0].path.as_os_str(), sibling);
                assert_eq!(visible[0].path.as_os_str(), visible_sibling);
                assert_eq!(selected.as_ref().unwrap().path, all[0].path);
                assert_eq!((focus, anchor), (Some(0), Some(0)));
                assert_eq!(multi.len(), 1);
                assert!(multi.contains(Path::new(selected_sibling)));
            }
        }
    }
}

#[test]
fn search_completion_cannot_infer_a_parent_alias_from_a_unique_leaf() {
    let view = search_view_path(3, r"D:\Folder");
    let mut all = Arc::new(vec![
        entry(r"D:\Folder\One\A.txt"),
        entry(r"D:\Folder\One\a.txt"),
        entry(r"D:\Folder\TWO\A.txt"),
        entry(r"D:\Folder\Two\A.txt"),
        entry(r"D:\Folder\Two\a.txt"),
    ]);
    let mut visible = Arc::new(all.iter().rev().cloned().collect());
    // Once TWO is gone, Two still has a unique A.txt. Replaying TWO must
    // leave both its names alone while processing a new deletion in One.
    let paths = [
        PathBuf::from(r"\\?\D:\FOLDER\TWO\A.txt"),
        PathBuf::from(r"\\.\D:\FOLDER\One\A.txt"),
    ];
    for (completed, batch) in [(false, &paths[..1]), (true, &paths[..])] {
        let removed = remove(
            batch,
            completed,
            search_base_from_view_path(&view),
            &mut all,
            &mut visible,
            &mut FxHashSet::default(),
            &mut None,
            &mut None,
            &mut None,
        );
        assert!(removed.rows);
        assert_eq!(all.len(), 5 - batch.len());
        assert_eq!(visible.len(), all.len());
        assert_eq!(visible[0].path.as_os_str(), r"D:\Folder\Two\a.txt");
        assert_eq!(visible[1].path.as_os_str(), r"D:\Folder\Two\A.txt");
    }
    assert_eq!(all[0].path.as_os_str(), r"D:\Folder\One\a.txt");
    assert!(all
        .iter()
        .map(FileEntry::path)
        .eq(visible.iter().rev().map(FileEntry::path)));
}

#[test]
fn search_unc_completion_removes_a_filtered_alias_only_from_all() {
    let view = search_view_path(4, "//SERVER/share/Folder/");
    let mut all = Arc::new(vec![entry(r"\\server\share\Folder\A\file.txt")]);
    let mut visible = Arc::new(vec![entry(r"\\?\UNC\server\share\folder\a\file.txt")]);
    let snapshot = visible.clone();
    let mut focus = Some(0);
    let removed = remove(
        &[r"\\?\UNC\SERVER\share\FOLDER\A/file.txt".into()],
        true,
        search_base_from_view_path(&view),
        &mut all,
        &mut visible,
        &mut FxHashSet::default(),
        &mut None,
        &mut focus,
        &mut None,
    );
    assert!(removed.rows && all.is_empty());
    assert!(Arc::ptr_eq(&snapshot, &visible));
    assert_eq!(focus, Some(0));
}
