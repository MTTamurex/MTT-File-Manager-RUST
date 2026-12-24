use super::validation::{run_permanent, run_with_open_paths, scan, scan_all};
use super::*;

fn checked(item: &CleanupCandidate) -> CheckedEntry {
    evaluate_candidate(&item.path, item, None, true, &|| false)
        .expect("expected a revalidated candidate")
}

#[test]
fn revalidation_keeps_the_reviewed_file_in_place_until_deletion() {
    let root = tempfile::tempdir().unwrap();
    let file = temp_file(root.path(), "file.tmp");
    let item = scan(&root);
    let entry = checked(&item);
    let moved = root.path().join("moved.tmp");
    assert!(std::fs::rename(&file, &moved).is_err());
    assert!(std::fs::File::options().write(true).open(&file).is_err());
    drop(entry);
    std::fs::rename(file, moved).unwrap();
}

#[test]
fn a_new_descendant_after_the_final_check_is_never_deleted() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("folder");
    let nested = folder.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    let reviewed = scan(&root);
    let entry = checked(&reviewed);
    let added = temp_file(&nested, "new.tmp");
    let result = permanent::Removal::default().remove(&folder, entry, &|| false);
    assert!(added.is_file(), "a new file was not part of the review");
    assert!(result.is_err());
}

#[test]
fn late_edits_and_replacements_in_a_reviewed_subfolder_survive() {
    for replace in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let nested = root.path().join("folder").join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        let file = temp_file(&nested, "file.tmp");
        let item = scan(&root);
        let entry = checked(&item);
        if replace {
            std::fs::rename(&file, root.path().join("moved.tmp")).unwrap();
        }
        std::fs::write(&file, b"new content").unwrap();
        let mut removal = permanent::Removal::default();
        assert!(removal.remove(&item.path, entry, &|| false).is_err());
        assert_eq!(removal.removed_bytes, None);
        assert_eq!(std::fs::read(file).unwrap(), b"new content");
    }
}

#[test]
fn substituting_a_junction_after_revalidation_never_touches_its_target() {
    let root = tempfile::tempdir().unwrap();
    let nested = root.path().join("folder").join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    temp_file(&nested, "file.tmp");
    let item = scan(&root);
    let entry = checked(&item);
    let moved = root.path().join("moved");
    std::fs::rename(&nested, &moved).unwrap();
    make_junction(&nested, &moved);
    let mut removal = permanent::Removal::default();
    assert!(removal.remove(&item.path, entry, &|| false).is_err());
    assert_eq!(removal.removed_bytes, None);
    assert!(moved.join("file.tmp").is_file());
    assert!(is_reparse_point(
        &std::fs::symlink_metadata(nested).unwrap()
    ));
}

#[test]
fn cancelling_inside_a_folder_stops_deletion_and_counts_only_removed_bytes() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let first = temp_file(&folder, "one.tmp");
    let second = temp_file(&folder, "two.tmp");
    let item = scan(&root);
    let entry = checked(&item);
    let cancel = || !first.exists() || !second.exists();
    let mut removal = permanent::Removal::default();
    assert_eq!(
        removal.remove(&folder, entry, &cancel),
        Err("cancelled".into())
    );
    assert_eq!(removal.removed_bytes, Some(4));
    assert_eq!(std::fs::read_dir(folder).unwrap().count(), 1);
}

#[test]
fn cancelled_cleanup_credits_only_unshared_bytes_and_reports_the_remaining_folder() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir_in(root.path()).unwrap();
    let retained = temp_file(root.path(), "retained.tmp");
    let folder = cache.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let unique = temp_file(&folder, "unique.tmp");
    for name in ["first.tmp", "second.tmp"] {
        std::fs::hard_link(&retained, folder.join(name)).unwrap();
    }
    let reviewed = scan(&cache);
    assert_eq!(reviewed.size, 12);
    let (sender, receiver) = std::sync::mpsc::channel();
    let (_runtime, job) = test_job(true, 1);
    let sizes = HashMap::from([(folder.clone(), reviewed.size)]);
    let mut outcome = RunOutcome::new(&sender, &job, true, sizes);
    let cancelled = || std::fs::read_dir(&folder).unwrap().count() == 1;
    assert!(!outcome.remove_permanently(
        &reviewed,
        &folder,
        None,
        &mut permanent::Removal::default(),
        &cancelled,
    ));
    outcome.finish(&[reviewed]);
    let FileOperationResult::CleanupDeleteCompleted {
        aborted,
        deleted_paths,
        failed,
        partial_remaining,
        freed_bytes,
        ..
    } = receiver.try_recv().unwrap()
    else {
        panic!("expected a cleanup result");
    };
    assert!(aborted && deleted_paths.is_empty());
    assert_eq!(failed, [(folder.clone(), "cancelled".into())]);
    assert_eq!(partial_remaining, [(folder, 4)]);
    assert_eq!(freed_bytes, if unique.exists() { 0 } else { 4 });
    assert_eq!(std::fs::read(retained).unwrap(), b"data");
}

#[test]
fn a_late_lock_stops_permanent_cleanup_and_credits_only_verified_removals() {
    use std::os::windows::fs::OpenOptionsExt;
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    temp_file(&folder, "one.tmp");
    temp_file(&folder, "two.tmp");
    let item = scan(&root);
    let entry = checked(&item);
    let last = &entry.children.as_ref().unwrap().last().unwrap().name;
    let locked = folder.join(last);
    let _lock = std::fs::File::options()
        .read(true)
        .share_mode(1)
        .open(&locked)
        .unwrap();
    let mut removal = permanent::Removal::default();
    assert_eq!(
        removal.remove(&folder, entry, &|| false),
        Err("in_use".into())
    );
    assert_eq!(removal.removed_bytes, Some(4));
    assert_eq!(std::fs::read(locked).unwrap(), b"data");
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
}

#[test]
fn a_file_created_during_removal_prevents_deletion_of_its_parent() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let reviewed = temp_file(&folder, "one.tmp");
    let item = scan(&root);
    let entry = checked(&item);
    let new = folder.join("new.tmp");
    let mut removal = permanent::Removal::default();
    let result = removal.remove(&folder, entry, &|| {
        if !reviewed.exists() {
            std::fs::write(&new, b"new").unwrap();
        }
        false
    });
    assert!(result.is_err());
    assert_eq!(removal.removed_bytes, Some(4));
    assert_eq!(std::fs::read(new).unwrap(), b"new");
}

#[test]
fn cleanup_keeps_the_read_only_attribute_of_a_hard_link_outside_the_cache() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir_in(root.path()).unwrap();
    let retained = temp_file(root.path(), "retained.tmp");
    let cached = cache.path().join("file.tmp");
    std::fs::hard_link(&retained, &cached).unwrap();
    let mut permissions = std::fs::metadata(&retained).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&retained, permissions).unwrap();
    let result = run_permanent(scan(&cache));
    assert!(
        matches!(result, FileOperationResult::CleanupDeleteCompleted { deleted_paths, freed_bytes: 0, .. } if deleted_paths == [cached])
    );
    assert!(std::fs::metadata(&retained)
        .unwrap()
        .permissions()
        .readonly());
    assert_eq!(std::fs::read(retained).unwrap(), b"data");
}

#[test]
fn cleanup_only_credits_files_whose_last_link_was_removed_in_a_folder() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir_in(root.path()).unwrap();
    let retained = temp_file(root.path(), "retained.tmp");
    let folder = cache.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    std::fs::hard_link(&retained, folder.join("linked.tmp")).unwrap();
    temp_file(&folder, "unique.tmp");
    let reviewed = scan(&cache);
    assert_eq!(reviewed.size, 8);
    let FileOperationResult::CleanupDeleteCompleted {
        failed,
        deleted_paths,
        freed_bytes,
        ..
    } = run_permanent(reviewed)
    else {
        panic!("expected a cleanup result");
    };
    assert!(failed.is_empty());
    assert_eq!(deleted_paths, [folder]);
    assert_eq!(freed_bytes, 4);
    assert_eq!(std::fs::read(retained).unwrap(), b"data");
}

#[test]
fn cleanup_credits_only_one_copy_when_removing_all_links_in_a_folder() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let file = temp_file(&folder, "file.tmp");
    std::fs::hard_link(&file, folder.join("linked.tmp")).unwrap();
    let item = scan(&root);
    assert_eq!(item.size, 8);
    let FileOperationResult::CleanupDeleteCompleted {
        failed,
        deleted_paths,
        freed_bytes,
        ..
    } = run_permanent(item)
    else {
        panic!("expected a cleanup result");
    };
    assert!(
        failed.is_empty(),
        "skip: {:?}",
        failed.first().map(|f| &f.1)
    );
    assert_eq!(deleted_paths, [folder]);
    assert_eq!(freed_bytes, 4);
}

#[test]
fn replacing_a_cache_with_a_different_folder_containing_the_same_hard_link_is_stale() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir_in(root.path()).unwrap();
    let other = root.path().join("other");
    std::fs::create_dir(&other).unwrap();
    let file = temp_file(cache.path(), "file.tmp");
    std::fs::hard_link(&file, other.join("file.tmp")).unwrap();
    let reviewed = scan(&cache);
    let moved = root.path().join("moved");
    std::fs::rename(cache.path(), &moved).unwrap();
    std::fs::rename(other, cache.path()).unwrap();

    let FileOperationResult::CleanupDeleteCompleted {
        failed,
        deleted_paths,
        freed_bytes,
        ..
    } = run_permanent(reviewed)
    else {
        panic!("expected a cleanup result");
    };
    assert_eq!(failed, [(file.clone(), "modified_since_scan".into())]);
    assert!(deleted_paths.is_empty());
    assert_eq!(freed_bytes, 0);
    assert_eq!(std::fs::read(file).unwrap(), b"data");
    assert_eq!(std::fs::read(moved.join("file.tmp")).unwrap(), b"data");
}

#[test]
fn cleanup_follows_its_own_link_changes_across_reviewed_items_only() {
    for retain in [true, false] {
        let root = tempfile::tempdir().unwrap();
        let file = temp_file(root.path(), "file.tmp");
        for name in ["first", "second"] {
            let folder = root.path().join(name);
            std::fs::create_dir(&folder).unwrap();
            std::fs::hard_link(&file, folder.join("linked.tmp")).unwrap();
        }
        let mut items = scan_all(&root);
        assert_eq!(items.len(), 3);
        items.sort_by_key(|item| item.is_dir);
        if retain {
            items.remove(0);
        }
        let count = items.len();
        let FileOperationResult::CleanupDeleteCompleted {
            deleted_paths,
            failed,
            partial_remaining,
            freed_bytes,
            ..
        } = run_with_open_paths(items, vec![], true)
        else {
            panic!("expected a cleanup result");
        };
        assert!(failed.is_empty());
        assert!(partial_remaining.is_empty());
        assert_eq!(deleted_paths.len(), count);
        assert_eq!(freed_bytes, if retain { 0 } else { 4 });
        assert_eq!(file.exists(), retain);
    }
}

#[test]
fn edits_to_a_remaining_link_invalidate_the_review_after_our_unlink() {
    let root = tempfile::tempdir().unwrap();
    let file = temp_file(root.path(), "file.tmp");
    std::fs::hard_link(&file, root.path().join("linked.tmp")).unwrap();
    let items = scan_all(&root);
    assert_eq!(items.len(), 2);
    let mut removal = permanent::Removal::default();
    removal
        .remove(&items[0].path, checked(&items[0]), &|| false)
        .unwrap();
    let remaining = &items[1];
    let verify = || {
        revalidate(
            &remaining.path,
            remaining,
            None,
            Some(&removal.links),
            &|| false,
        )
    };
    assert!(verify().is_ok());
    let modified = remaining.path.metadata().unwrap().modified().unwrap();
    std::fs::write(&remaining.path, b"edit").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&remaining.path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    assert!(matches!(
        verify(),
        Err(Rejection::Stale("modified_since_scan"))
    ));
    assert_eq!(std::fs::read(&remaining.path).unwrap(), b"edit");
}

#[test]
fn permanent_cleanup_removes_only_verified_children_including_read_only_files() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("folder");
    let nested = folder.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    temp_file(&folder, "file.tmp");
    let file = temp_file(&nested, "read-only.tmp");
    let mut permissions = std::fs::metadata(&file).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&file, permissions).unwrap();
    let item = scan(&root);
    assert_eq!(item.size, 8);
    let retained = temp_file(root.path(), "retained.tmp");
    let FileOperationResult::CleanupDeleteCompleted {
        failed,
        deleted_paths,
        freed_bytes,
        ..
    } = run_permanent(item)
    else {
        panic!("expected a cleanup result");
    };
    assert!(
        failed.is_empty(),
        "skip: {:?}",
        failed.first().map(|f| &f.1)
    );
    assert_eq!(deleted_paths, vec![folder.clone()]);
    assert!(!folder.exists());
    assert_eq!(freed_bytes, 8);
    assert_eq!(std::fs::read(retained).unwrap(), b"data");
}
