use super::super::{resolve_folder_lock, restored_group_view_mode, tests::lock};
use super::ViewChange::{RemoveTree, Reset, Save, Unlock};
use super::*;
use crate::domain::file_entry::{FoldersPosition, GroupMode, SortMode, ViewMode};
use crate::domain::grid_preferences::ThumbnailLayout;
use crate::tabs::test_panel_snapshot;

const ROOT: &str = r"C:\Folder";
const CHILD: &str = r"C:\Folder\Child";
const SIBLING: &str = r"C:\Folder\Other";
const GRANDCHILD: &str = r"C:\Folder\Child\Subfolder";

#[test]
fn editable_exception_survives_restart_and_affects_only_the_selected_folder() {
    let dir = tempfile::tempdir().unwrap();
    let db = AppStateDb::new(dir.path().to_owned()).unwrap();
    let mut tree = lock(FolderLockScope::Descendants);
    tree.grid_layout = Some(ThumbnailLayout::Gallery);
    tree.sort_mode = SortMode::Date;
    let mut views = FolderLocks::default();
    store_view(&db, &mut views, ROOT, Save(tree.clone())).unwrap();

    let mut panel = test_panel_snapshot(CHILD);
    assert!(panel.apply_folder_lock(&views));
    assert!(panel.current_folder_locked);
    store_view(&db, &mut views, CHILD, Unlock).unwrap();
    let local = views.local[CHILD].clone();
    assert_eq!(local.scope, FolderLockScope::Editable);
    assert_eq!(local.grid_layout, tree.grid_layout);
    assert!(!panel.apply_folder_lock(&views));
    assert!(!panel.current_folder_locked);
    assert_eq!(panel.sort_mode, SortMode::Date);

    let edited = FolderLock {
        view_mode: ViewMode::List,
        grid_layout: Some(ThumbnailLayout::Square),
        sort_mode: SortMode::Size,
        sort_descending: true,
        folders_position: FoldersPosition::Last,
        group_mode: GroupMode::Type,
        group_descending: true,
        ..local
    };
    store_view(&db, &mut views, CHILD, Save(edited.clone())).unwrap();
    drop(db);

    let db = AppStateDb::new(dir.path().to_owned()).unwrap();
    let mut views = db.get_all_folder_locks();
    assert_eq!(resolve_folder_lock(&views, CHILD), Some((CHILD, &edited)));
    for path in [ROOT, SIBLING, GRANDCHILD] {
        assert_eq!(resolve_folder_lock(&views, path), Some((ROOT, &tree)));
    }
    assert!(resolve_folder_lock(&views, r"C:\Other").is_none());
    panel.apply_startup_folder_lock(&views);
    assert!(!panel.current_folder_locked);
    assert_eq!(panel.view_mode, edited.view_mode);
    assert_eq!(panel.sort_mode, edited.sort_mode);
    assert_eq!(panel.group_mode, edited.group_mode);
    assert_eq!(panel.folders_position, edited.folders_position);
    assert!(panel.sort_descending && panel.group_descending);
    assert_eq!(
        restored_group_view_mode(&views, CHILD, Some("grid"), ViewMode::Miller),
        (ViewMode::List, false)
    );

    store_view(&db, &mut views, CHILD, Reset).unwrap();
    assert!(panel.apply_folder_lock(&db.get_all_folder_locks()));
    assert!(panel.current_folder_locked);
    assert_eq!(panel.sort_mode, tree.sort_mode);
}

#[test]
fn unlocking_a_relocked_child_keeps_its_own_view_and_skips_other_exceptions() {
    let mut views = FolderLocks::from([(ROOT.to_owned(), lock(FolderLockScope::Descendants))]);
    let mut child = unlocked_view(&views, CHILD).unwrap();
    child.view_mode = ViewMode::Miller;
    child.scope = FolderLockScope::CurrentFolder;
    views.local.insert(CHILD.into(), child);
    let local = unlocked_view(&views, CHILD).unwrap();
    assert_eq!(local.view_mode, ViewMode::Miller);
    assert!(!local.scope.is_locked());
    views.local.insert(CHILD.into(), local);

    for path in [SIBLING, GRANDCHILD] {
        let other = unlocked_view(&views, path).unwrap();
        assert_eq!(other.view_mode, ViewMode::Grid);
        views.local.insert(path.into(), other);
    }
    assert_eq!(inherited_folder_lock(&views, GRANDCHILD).unwrap().0, ROOT);
    views.local.get_mut(CHILD).unwrap().scope = FolderLockScope::Descendants;
    assert_eq!(inherited_folder_lock(&views, GRANDCHILD).unwrap().0, CHILD);
    for path in [GRANDCHILD, SIBLING] {
        let (source, view) = resolve_folder_lock(&views, path).unwrap();
        assert_eq!(source, path);
        assert!(!view.scope.is_locked());
    }
    let single = FolderLocks::from([(ROOT.into(), lock(FolderLockScope::CurrentFolder))]);
    assert!(unlocked_view(&single, ROOT).is_none());
}

#[test]
fn failed_exception_write_preserves_the_inherited_view() {
    let dir = tempfile::tempdir().unwrap();
    let db = AppStateDb::new(dir.path().to_owned()).unwrap();
    let mut views = FolderLocks::default();
    let tree = lock(FolderLockScope::Descendants);
    store_view(&db, &mut views, ROOT, Save(tree)).unwrap();
    let other = rusqlite::Connection::open(dir.path().join("app_state.db")).unwrap();
    other.execute("BEGIN IMMEDIATE", []).unwrap();
    assert!(store_view(&db, &mut views, CHILD, Unlock).is_err());
    assert_eq!(resolve_folder_lock(&views, CHILD).unwrap().0, ROOT);
    assert_eq!(views, db.get_all_folder_locks());
}

#[test]
fn gallery_stays_locked_below_an_edited_and_relocked_root_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let db = AppStateDb::new(dir.path().to_owned()).unwrap();
    let tree = FolderLock {
        grid_layout: Some(ThumbnailLayout::Gallery),
        sort_mode: SortMode::Date,
        sort_descending: true,
        folders_position: FoldersPosition::Last,
        group_mode: GroupMode::Type,
        group_descending: true,
        ..lock(FolderLockScope::Descendants)
    };
    // Start with a tree lock created before the root and subfolders were split.
    db.save_folder_lock(ROOT, &tree).unwrap();
    let mut views = db.get_all_folder_locks();
    store_view(&db, &mut views, ROOT, Unlock).unwrap();
    let mut root = views.local[ROOT].clone();
    assert_eq!(root.scope, FolderLockScope::Editable);
    assert_eq!(root.grid_layout, Some(ThumbnailLayout::Gallery));
    assert_eq!(resolve_folder_lock(&views, CHILD), Some((ROOT, &tree)));
    assert_eq!(views, db.get_all_folder_locks());

    root.view_mode = ViewMode::List;
    root.grid_layout = Some(ThumbnailLayout::Square);
    root.sort_mode = SortMode::Name;
    root.group_mode = GroupMode::None;
    store_view(&db, &mut views, ROOT, Save(root.clone())).unwrap();
    assert_eq!(resolve_folder_lock(&views, GRANDCHILD), Some((ROOT, &tree)));
    root.scope = FolderLockScope::CurrentFolder;
    store_view(&db, &mut views, ROOT, Save(root.clone())).unwrap();
    drop(db);

    let db = AppStateDb::new(dir.path().to_owned()).unwrap();
    let mut views = db.get_all_folder_locks();
    assert_eq!(resolve_folder_lock(&views, ROOT), Some((ROOT, &root)));
    let mut panel = test_panel_snapshot(ROOT);
    panel.apply_startup_folder_lock(&views);
    assert!(panel.current_folder_locked);
    assert_eq!(panel.view_mode, ViewMode::List);
    panel.path = GRANDCHILD.into();
    assert!(panel.apply_folder_lock(&views));
    assert!(panel.current_folder_locked);
    assert_eq!(panel.view_mode, ViewMode::Grid);
    for path in [CHILD, GRANDCHILD, SIBLING, r"C:\Folder\New"] {
        assert_eq!(resolve_folder_lock(&views, path), Some((ROOT, &tree)));
    }
    assert_eq!(views.len(), 2);
    store_view(&db, &mut views, ROOT, Unlock).unwrap();
    assert_eq!(views.local[ROOT].view_mode, ViewMode::List);
    assert_eq!(views.local[ROOT].scope, FolderLockScope::Editable);
    assert_eq!(views.subfolders[ROOT], tree);
    store_view(&db, &mut views, ROOT, Save(root.clone())).unwrap();
    store_view(&db, &mut views, ROOT, RemoveTree).unwrap();
    assert_eq!(resolve_folder_lock(&views, ROOT), Some((ROOT, &root)));
    assert!(resolve_folder_lock(&views, CHILD).is_none());
    assert_eq!(views, db.get_all_folder_locks());
}

#[test]
fn changing_or_removing_a_tree_preserves_individual_exceptions() {
    let db = AppStateDb::new_in_memory().unwrap();
    let mut views = FolderLocks::default();
    let tree = lock(FolderLockScope::Descendants);
    let mut nested = tree.clone();
    nested.grid_layout = Some(ThumbnailLayout::Gallery);
    store_view(&db, &mut views, ROOT, Save(tree.clone())).unwrap();
    store_view(&db, &mut views, SIBLING, Unlock).unwrap();
    let exception = views.local[SIBLING].clone();
    store_view(&db, &mut views, CHILD, Save(nested.clone())).unwrap();
    store_view(&db, &mut views, CHILD, Unlock).unwrap();
    store_view(&db, &mut views, CHILD, Reset).unwrap();
    assert_eq!(resolve_folder_lock(&views, CHILD), Some((ROOT, &tree)));
    assert_eq!(
        resolve_folder_lock(&views, GRANDCHILD),
        Some((CHILD, &nested))
    );
    assert_eq!(views, db.get_all_folder_locks());

    store_view(&db, &mut views, ROOT, Unlock).unwrap();
    let mut replacement = tree;
    replacement.view_mode = ViewMode::Miller;
    store_view(&db, &mut views, ROOT, Save(replacement.clone())).unwrap();
    assert!(!views.subfolders.contains_key(ROOT));
    assert_eq!(
        resolve_folder_lock(&views, CHILD),
        Some((ROOT, &replacement))
    );
    assert_eq!(
        resolve_folder_lock(&views, GRANDCHILD),
        Some((CHILD, &nested))
    );
    assert_eq!(
        resolve_folder_lock(&views, SIBLING),
        Some((SIBLING, &exception))
    );

    store_view(&db, &mut views, ROOT, RemoveTree).unwrap();
    assert!(resolve_folder_lock(&views, ROOT).is_none());
    assert!(resolve_folder_lock(&views, CHILD).is_none());
    assert_eq!(
        resolve_folder_lock(&views, GRANDCHILD),
        Some((CHILD, &nested))
    );
    assert_eq!(
        resolve_folder_lock(&views, SIBLING),
        Some((SIBLING, &exception))
    );
    assert_eq!(views, db.get_all_folder_locks());
}

#[test]
fn failed_root_write_rolls_back_the_subfolder_copy() {
    let db = AppStateDb::new_in_memory().unwrap();
    let tree = lock(FolderLockScope::Descendants);
    db.save_folder_lock(ROOT, &tree).unwrap();
    let mut views = db.get_all_folder_locks();
    db.test_hold_writer()
        .execute_batch(
            "CREATE TRIGGER fail_root_update BEFORE INSERT ON folder_locks
             BEGIN SELECT RAISE(FAIL, 'forced write failure'); END;",
        )
        .unwrap();

    assert!(store_view(&db, &mut views, ROOT, Unlock).is_err());
    assert_eq!(views.local[ROOT], tree);
    assert!(views.subfolders.is_empty());
    assert_eq!(views, db.get_all_folder_locks());
}
