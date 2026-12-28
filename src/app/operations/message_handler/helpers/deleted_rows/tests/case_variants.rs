use super::*;

#[test]
fn exact_focus_survives_removing_a_neighbor_and_replaying_its_deletion() {
    let mut all = Arc::new(vec![entry("x.txt"), entry("A.txt"), entry("a.txt")]);
    let mut visible = all.clone();
    let mut multi = all.iter().map(|item| item.path.clone()).collect();
    let mut selected = Some(entry("a.txt"));
    let mut focus = Some(2);
    let mut anchor = Some(1);

    for (path, completed, index, expected_anchor) in [
        ("x.txt", false, 1, Some(0)),
        ("A.txt", false, 0, None),
        ("A.txt", true, 0, None),
    ] {
        let removed = remove(
            &[path.into()],
            completed,
            None,
            &mut all,
            &mut visible,
            &mut multi,
            &mut selected,
            &mut focus,
            &mut anchor,
        );
        assert_eq!(removed.rows, !completed);
        assert!(!removed.selected_file);
        assert!(Arc::ptr_eq(&all, &visible));
        assert_eq!(visible.len(), index + 1);
        assert_eq!((focus, anchor), (Some(index), expected_anchor));
        assert_eq!(visible[index].name, "a.txt");
        assert_eq!(selected.as_ref().unwrap().name, "a.txt");
        assert_eq!(multi.len(), visible.len());
        assert!(visible.iter().all(|item| multi.contains(&item.path)));
    }
}

#[test]
fn recycle_completion_preserves_the_sibling_with_or_without_selection_and_focus() {
    let paths = [PathBuf::from(r"D:\Folder\A.txt")];
    for (focused, selected_path, anchored) in [
        (false, None, false),
        (true, None, false),
        (true, Some(r"D:\Folder\a.txt"), true),
        (true, Some(r"\\?\D:\FOLDER\a.txt"), false),
        (false, None, true),
    ] {
        let mut all = Arc::new(vec![
            entry(r"D:\Folder\x.txt"),
            entry(r"D:\Folder\A.txt"),
            entry(r"D:\Folder\a.txt"),
        ]);
        let mut visible = all.clone();
        let mut multi: FxHashSet<_> = selected_path.into_iter().map(PathBuf::from).collect();
        let expected_multi = multi.clone();
        let mut selected = focused.then(|| all[0].clone());
        let mut focus = focused.then_some(0);
        let mut anchor = anchored.then_some(2);

        // DeleteProgress removes A.txt; DeleteCompleted repeats the same root.
        for completed in [false, true] {
            let before = visible.clone();
            let removed = remove(
                &paths,
                completed,
                None,
                &mut all,
                &mut visible,
                &mut multi,
                &mut selected,
                &mut focus,
                &mut anchor,
            );
            assert_eq!(removed.rows, !completed);
            assert!(!removed.selected_file);
            assert_eq!(Arc::ptr_eq(&before, &visible), completed);
            assert!(Arc::ptr_eq(&all, &visible));
            assert_eq!(visible.len(), 2);
            assert_eq!(visible[1].name, "a.txt");
            assert_eq!(multi, expected_multi);
            assert_eq!(
                selected.as_ref().map(FileEntry::name),
                focused.then_some("x.txt")
            );
            assert_eq!(focus, focused.then_some(0));
            assert_eq!(anchor, anchored.then_some(1));
        }
    }
}

#[test]
fn search_completion_resolves_each_parent_independently() {
    use crate::domain::special_paths::{search_base_from_view_path, search_view_path};

    // Keep the original parent alias behavior without a search base.
    // A subtree search reports the spelling of each folder below its base.
    check_search_completion(None, r"\\?\D:\FOLDER\TWO\A.txt");
    let view = search_view_path(1, r"D:\Folder");
    check_search_completion(
        search_base_from_view_path(&view),
        r"\\?\D:\FOLDER\Two\A.txt",
    );
}

fn check_search_completion(base: Option<&str>, second_target: &str) {
    let first = r"D:\Folder\One\a.txt";
    let second = r"D:\Folder\Two\a.txt";
    let mut all = Arc::new(vec![
        entry(r"D:\Folder\One\A.txt"),
        entry(first),
        entry(r"D:\Folder\Two\A.txt"),
        entry(second),
    ]);
    let mut visible = Arc::new(all.iter().rev().cloned().collect());
    let paths = [
        PathBuf::from(r"D:\Folder\One\A.txt"),
        PathBuf::from(second_target),
    ];
    // The terminal batch repeats the first root and reports the second for
    // the first time. Its parent is spelled differently in the search results.
    for (completed, batch) in [(false, &paths[..1]), (true, &paths[..])] {
        let removed = remove(
            batch,
            completed,
            base,
            &mut all,
            &mut visible,
            &mut FxHashSet::default(),
            &mut None,
            &mut None,
            &mut None,
        );
        assert!(removed.rows && !removed.selected_file);
        assert_eq!(all.len(), 4 - batch.len());
        assert_eq!(visible.len(), all.len());
        assert_eq!(all[0].path.as_os_str(), first);
        assert_eq!(visible.last().unwrap().path.as_os_str(), first);
    }
    assert_eq!(all[1].path.as_os_str(), second);
    assert_eq!(visible[0].path.as_os_str(), second);
}

#[test]
fn completion_accepts_a_unique_alias_and_an_explicit_anchored_filename() {
    let mut all = Arc::new(vec![entry("d:/folder/a.txt"), entry("d:/folder/b.txt")]);
    let mut visible = all.clone();
    let mut multi = FxHashSet::from_iter([PathBuf::from(r"D:\Folder\A.txt"), all[1].path.clone()]);
    let mut anchor = Some(1);
    let removed = remove(
        &[r"\\?\D:\FOLDER\A.txt".into(), r"\\?\D:\FOLDER\b.txt".into()],
        true,
        None,
        &mut all,
        &mut visible,
        &mut multi,
        &mut None,
        &mut None,
        &mut anchor,
    );
    assert!(removed.rows && !removed.selected_file);
    assert!(all.is_empty() && visible.is_empty() && multi.is_empty());
    assert_eq!(anchor, None);
}

#[test]
fn exact_filename_under_a_parent_alias_wins_over_stale_focus_and_folded_names() {
    let relative = r"D:Folder\a.txt";
    let mut all = Arc::new(vec![
        entry("D:/Folder/x.txt"),
        entry("D:/Folder/A.txt"),
        entry("D:/Folder/a.txt"),
        entry(relative),
    ]);
    let mut visible = all.clone();
    let mut multi = [r"\\?\D:\FOLDER\A.txt", r"d:\folder\a.txt", relative]
        .into_iter()
        .map(PathBuf::from)
        .collect();
    let mut selected = Some(entry(r"\\?\D:\FOLDER\a.txt"));
    let mut focus = Some(1);
    let mut anchor = Some(3);

    for (path, expected) in [
        (r"D:\Folder\x.txt", Some(1)),
        (r"\\.\D:\FOLDER\A.txt", Some(0)),
        (r"d:\folder\a.txt", None),
    ] {
        let removed = remove(
            &[path.into()],
            false,
            None,
            &mut all,
            &mut visible,
            &mut multi,
            &mut selected,
            &mut focus,
            &mut anchor,
        );
        assert!(removed.rows);
        assert_eq!(removed.selected_file, expected.is_none());
        assert_eq!(focus, expected);
        assert_eq!(selected.is_some(), expected.is_some());
        assert_eq!(multi.len(), visible.len());
        assert_eq!(visible[anchor.unwrap()].path.as_os_str(), relative);
        assert!(multi.contains(Path::new(relative)));
        if let Some(index) = expected {
            assert_eq!(visible[index].path.as_os_str(), "D:/Folder/a.txt");
            assert!(multi.contains(Path::new(r"d:\folder\a.txt")));
        }
    }
}

#[test]
fn a_filtered_exact_selection_never_focuses_the_visible_variant() {
    for visible_deletion in [true, false] {
        let mut all = Arc::new(vec![entry("a.txt"), entry("x.txt")]);
        let mut rows = vec![entry("A.txt")];
        if visible_deletion {
            rows.push(entry("x.txt"));
        }
        let mut visible = Arc::new(rows);
        let mut selected = Some(entry("a.txt"));
        let mut focus = Some(0);
        let removed = remove(
            &["x.txt".into()],
            false,
            None,
            &mut all,
            &mut visible,
            &mut FxHashSet::default(),
            &mut selected,
            &mut focus,
            &mut None,
        );
        assert!(removed.rows && !removed.selected_file);
        assert_eq!(selected.unwrap().path, all[0].path);
        assert_eq!(visible[0].name, "A.txt");
        assert_eq!(focus, None);
    }
}

#[test]
fn removing_from_all_only_preserves_the_independent_index_only_focus_on_replay() {
    let mut all = Arc::new(vec![entry("A.txt")]);
    let mut visible = Arc::new(vec![entry("a.txt")]);
    let snapshot = visible.clone();
    let mut multi = FxHashSet::from_iter([PathBuf::from("A.txt"), PathBuf::from("a.txt")]);
    let mut focus = Some(0);
    for completed in [false, true] {
        let removed = remove(
            &["A.txt".into()],
            completed,
            None,
            &mut all,
            &mut visible,
            &mut multi,
            &mut None,
            &mut focus,
            &mut None,
        );
        assert_eq!(removed.rows, !completed);
        assert!(all.is_empty());
        assert!(Arc::ptr_eq(&visible, &snapshot));
        assert_eq!(focus, Some(0));
        assert_eq!(multi.len(), 1);
        assert!(multi.contains(&visible[0].path));
    }
}

#[test]
fn ambiguous_alias_cannot_remove_or_focus_either_spelling() {
    let mut all = Arc::new(vec![entry("x.txt"), entry("a.txt"), entry("A.txt")]);
    let mut visible = all.clone();
    let mut selected = Some(entry("A.TXT"));
    let mut focus = Some(1);
    let removed = remove(
        &["x.txt".into(), "a.TXT".into()],
        false,
        None,
        &mut all,
        &mut visible,
        &mut FxHashSet::default(),
        &mut selected,
        &mut focus,
        &mut None,
    );
    assert!(removed.rows && !removed.selected_file);
    assert_eq!(visible.len(), 2);
    assert_eq!(focus, None);
}
