use super::super::{resolve_folder_lock, restored_group_view_mode, tests::lock};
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
    let mut views = HashMap::new();
    store_view(&db, &mut views, ROOT, Some(tree.clone())).unwrap();

    let mut panel = test_panel_snapshot(CHILD);
    assert!(panel.apply_folder_lock(&views));
    assert!(panel.current_folder_locked);
    let local = unlocked_view(&views, CHILD).unwrap();
    assert_eq!(local.scope, FolderLockScope::Editable);
    assert_eq!(local.grid_layout, tree.grid_layout);
    store_view(&db, &mut views, CHILD, Some(local.clone())).unwrap();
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
    store_view(&db, &mut views, CHILD, Some(edited.clone())).unwrap();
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

    store_view(&db, &mut views, CHILD, None).unwrap();
    assert!(panel.apply_folder_lock(&db.get_all_folder_locks()));
    assert!(panel.current_folder_locked);
    assert_eq!(panel.sort_mode, tree.sort_mode);
}

#[test]
fn unlocking_a_relocked_child_keeps_its_own_view_and_skips_other_exceptions() {
    let mut views = HashMap::from([(ROOT.to_owned(), lock(FolderLockScope::Descendants))]);
    let mut child = unlocked_view(&views, CHILD).unwrap();
    child.view_mode = ViewMode::Miller;
    child.scope = FolderLockScope::CurrentFolder;
    views.insert(CHILD.into(), child);
    let local = unlocked_view(&views, CHILD).unwrap();
    assert_eq!(local.view_mode, ViewMode::Miller);
    assert!(!local.scope.is_locked());
    views.insert(CHILD.into(), local);

    for path in [SIBLING, GRANDCHILD] {
        let other = unlocked_view(&views, path).unwrap();
        assert_eq!(other.view_mode, ViewMode::Grid);
        views.insert(path.into(), other);
    }
    assert_eq!(inherited_folder_lock(&views, GRANDCHILD).unwrap().0, ROOT);
    views.get_mut(CHILD).unwrap().scope = FolderLockScope::Descendants;
    assert_eq!(inherited_folder_lock(&views, GRANDCHILD).unwrap().0, CHILD);
    for path in [GRANDCHILD, SIBLING] {
        let (source, view) = resolve_folder_lock(&views, path).unwrap();
        assert_eq!(source, path);
        assert!(!view.scope.is_locked());
    }
    assert!(unlocked_view(&views, ROOT).is_none());
}

#[test]
fn failed_exception_write_preserves_the_inherited_view() {
    let dir = tempfile::tempdir().unwrap();
    let db = AppStateDb::new(dir.path().to_owned()).unwrap();
    let mut views = HashMap::new();
    let tree = lock(FolderLockScope::Descendants);
    store_view(&db, &mut views, ROOT, Some(tree)).unwrap();
    let other = rusqlite::Connection::open(dir.path().join("app_state.db")).unwrap();
    other.execute("BEGIN IMMEDIATE", []).unwrap();
    let local = unlocked_view(&views, CHILD);
    assert!(store_view(&db, &mut views, CHILD, local).is_err());
    assert_eq!(resolve_folder_lock(&views, CHILD).unwrap().0, ROOT);
    assert_eq!(views, db.get_all_folder_locks());
}
