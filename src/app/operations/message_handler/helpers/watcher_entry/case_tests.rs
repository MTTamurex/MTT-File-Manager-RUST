use super::tests::entry;
use super::*;
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;

#[test]
fn queued_create_after_focus_switch_cannot_add_or_hide_a_namesake() {
    for (panel, event) in [
        (r"D:\Folder\a", r"D:\Folder\A\file.txt"),
        (r"D:\Folder\A", r"\\?\d:\Folder\a/file.txt"),
        (r"D:\a\Child", r"D:\A\Child\file.txt"),
        ("//server/share/á", r"\\?\UNC\server\share\Á\file.txt"),
    ] {
        let path = Path::new(event);
        assert!(parents::belongs_to_panel(panel, path));
        let selected = [entry(Path::new(panel).join("file.txt").to_str().unwrap())];
        for (bits, rows) in [
            (FILE_ATTRIBUTE_NORMAL.0, &[][..]),
            (FILE_ATTRIBUTE_HIDDEN.0, &selected[..]),
        ] {
            let mut read = false;
            let reload = resolve_creation(
                panel,
                path,
                |_| {
                    read = true;
                    Some(bits)
                },
                false,
                rows,
                rows,
            )
            .is_none();
            assert!(reload && !read, "{panel}: {event}");
        }
    }
}

#[test]
fn create_keeps_namespace_and_separator_aliases_but_only_expands_the_panel_drive() {
    for (panel, event) in [
        ("d:", r"D:\file.txt"),
        (r"\\?\d:\Folder", r"D:\Folder\file.txt"),
        ("d:/Folder/./A/", r"\\?\D:\Folder\A/file.txt"),
        (r"\??\D:\Folder", r"D:\\Folder\file.txt"),
        (r"\\.\D:\Folder", "d:/Folder/file.txt"),
        (r"D:Folder", r"d:Folder\file.txt"),
        ("//server/share/./A/", r"\\?\unc\server\share\A\file.txt"),
    ] {
        let result = resolve_creation(
            panel,
            Path::new(event),
            |_| Some(FILE_ATTRIBUTE_NORMAL.0),
            false,
            &[],
            &[],
        );
        assert!(result.is_some_and(|(attrs, row)| attrs.include && row.index.is_none()));
    }
    for panel in ["D:", r"D:\"] {
        assert!(!parents::same_parent(panel, Path::new("D:file.txt")));
    }
}

#[test]
fn rename_checks_both_parents_before_changing_rows() {
    let upper = r"D:\Folder\A";
    let lower = r"D:\Folder\a";
    let old = Path::new(r"\\?\D:\Folder\A\old.txt");
    let new = Path::new("d:/Folder/./A/new.txt");
    let sibling = Path::new(r"D:\Folder\a\new.txt");
    let outside = Path::new(r"D:\Other\file.txt");

    assert_eq!(rename_parents(upper, old, new), Some([true, true]));
    assert_eq!(rename_parents(lower, old, new), None);
    for panel in [upper, lower] {
        assert_eq!(rename_parents(panel, old, sibling), None);
        assert_eq!(rename_parents(panel, sibling, old), None);
    }
    assert_eq!(rename_parents(lower, old, outside), None);
    assert_eq!(rename_parents(lower, outside, new), None);
    assert_eq!(rename_parents(upper, old, outside), Some([true, false]));
    assert_eq!(rename_parents(upper, outside, new), Some([false, true]));
}

#[test]
fn tag_moves_cannot_bypass_the_watchers_exact_leaf_check() {
    use crate::domain::auto_tag_rule::TagPathMoves;
    use crate::domain::special_paths::search_view_path;

    let panel = r"D:\Folder";
    let old = Path::new(r"D:\Folder\a.txt");
    let new = Path::new(r"D:\Folder\other.txt");
    let rows = [entry(r"D:\Folder\A.txt"), entry(r"D:\Folder\a.txt")];
    let moves = TagPathMoves::new(&[(old.to_owned(), new.to_owned())]);
    assert_eq!(moves.remap(&rows[0].path).as_deref(), Some(new));
    let [source, _] = resolve_rename(old, new, &rows, &rows).unwrap();
    assert_eq!(source.index, Some(1));
    assert!(!(source.matches)(&rows[0].path));
    assert!(resolve_rename(old, new, &rows[..1], &rows[..1]).is_none());

    assert!(preserve_rows_on_tag_move(panel, old, new));
    assert!(preserve_rows_on_tag_move("d:/folder/", old, new));
    assert!(!preserve_rows_on_tag_move(r"D:\Other", old, new));
    let search = search_view_path(1, panel);
    assert!(!preserve_rows_on_tag_move(&search, old, new));

    let outside = Path::new(r"D:\Other\other.txt");
    assert!(preserve_rows_on_tag_move(panel, old, outside));
    assert!(preserve_rows_on_tag_move(r"D:\Other", old, outside));
}

#[test]
fn case_only_create_needs_enumeration_before_any_visibility_decision() {
    let rows = [entry("d:/folder/./A.txt")];
    let path = Path::new(r"D:\Folder\a.txt");
    for attributes in [FILE_ATTRIBUTE_NORMAL.0, FILE_ATTRIBUTE_HIDDEN.0] {
        let read = |_: &Path| Some(attributes);
        assert!(resolve_creation(r"D:\Folder", path, read, false, &rows, &rows).is_none());
        assert!(resolve_creation(r"D:\Folder", path, read, false, &[], &rows).is_none());
    }

    let alias = Path::new(r"\\?\D:\Folder/A.txt");
    assert_eq!(resolve(alias, &rows, &rows).unwrap().index, Some(0));
    let other = Path::new(r"D:\Other\a.txt");
    assert_eq!(resolve(other, &rows, &rows).unwrap().index, None);
}

#[test]
fn excluded_create_removes_only_the_exact_leaf_and_its_selection() {
    let mut rows = Arc::new(vec![
        entry("d:/folder/./A.txt"),
        entry(r"\\?\D:\Folder\a.txt"),
    ]);
    let (attributes, target) = resolve_creation(
        r"D:\Folder",
        Path::new(r"D:\\Folder\a.txt"),
        |_| Some(FILE_ATTRIBUTE_HIDDEN.0),
        false,
        &rows,
        &rows,
    )
    .unwrap();
    assert!(!attributes.include);
    assert_eq!(target.index, Some(1));
    let mut selected = Some(0);
    let mut anchor = Some(0);
    let mut paths: FxHashSet<_> = rows.iter().map(|item| item.path.clone()).collect();
    remove_visible_row(
        &mut rows,
        &mut paths,
        &mut selected,
        &mut anchor,
        target.matches,
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "A.txt");
    assert_eq!((selected, anchor), (Some(0), Some(0)));
    assert_eq!(paths.len(), 1);
    assert!(paths.contains(&rows[0].path));
}

#[test]
fn either_ambiguous_rename_endpoint_requires_enumeration() {
    let rows = [entry("folder/A.txt"), entry("folder/b.txt")];
    for (old, new) in [
        ("folder/a.txt", "folder/c.txt"),
        ("folder/b.txt", "folder/a.txt"),
        ("folder/A.txt", "folder/a.txt"),
    ] {
        assert!(resolve_rename(Path::new(old), Path::new(new), &rows, &rows).is_none());
    }
}

#[test]
fn rename_selection_uses_exact_leaves_under_parent_aliases() {
    let rows = [
        entry("//SERVER/share/Folder/OLD.txt"),
        entry("//SERVER/share/Folder/old.txt"),
        entry("//SERVER/share/Folder/NEW.txt"),
        entry("//SERVER/share/Folder/new.txt"),
    ];
    let [old, new] = resolve_rename(
        Path::new(r"\\server\share\.\folder\old.txt"),
        Path::new(r"\\?\UNC\server\share\Folder\new.txt"),
        &rows,
        &rows,
    )
    .unwrap();
    assert_eq!((old.index, new.index), (Some(1), Some(3)));
    assert!(!(old.matches)(&rows[0].path));
    let mut file = Some(rows[1].clone());
    let mut selected = Some(1);
    let mut anchor = Some(0);
    let mut paths = FxHashSet::default();
    RenameSelection {
        focused: (old.matches)(&rows[1].path),
        anchored: (old.matches)(&rows[0].path),
        multiple: true,
    }
    .restore(
        &rows,
        new.matches,
        &mut selected,
        &mut file,
        &mut anchor,
        &mut paths,
    );
    assert_eq!((selected, anchor), (Some(3), Some(0)));
    assert_eq!(file.unwrap().name, "new.txt");
    assert!(paths.contains(&rows[3].path));
}
