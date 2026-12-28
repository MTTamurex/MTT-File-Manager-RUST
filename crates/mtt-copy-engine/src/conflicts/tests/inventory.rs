use super::*;

#[cfg(windows)]
#[test]
fn copy_counts_the_current_bytes_written_through_an_external_hard_link() {
    let (root, source, target) = fixture();
    let tree = source.join("tree");
    fs::create_dir(&tree).unwrap();
    let file = tree.join("example.bin");
    let alias = root.path().join("alias.bin");
    fs::write(&file, b"x").unwrap();
    fs::hard_link(&file, &alias).unwrap();
    fs::write(&alias, b"new test data").unwrap();
    // Opening the original name here can refresh the NTFS directory entry.
    let progress = Progress::default();
    progress.telemetry.enable_detailed_timings();
    let summary = copy_with_conflicts(&[tree], &target, &progress).unwrap();
    assert_eq!(
        (summary.files_copied, summary.failures, progress.work()),
        (1, 0, (13, 13)),
        "{:?}",
        summary.first_error
    );
    assert_eq!(progress.telemetry.inventory_snapshot().file_bytes, 13);
    assert_eq!(
        fs::read(target.join("tree/example.bin")).unwrap(),
        b"new test data"
    );
    assert_eq!(fs::read(file).unwrap(), b"new test data");
    assert_eq!(fs::read(alias).unwrap(), b"new test data");
}

#[cfg(windows)]
fn set_mtime(path: &std::path::Path, time: std::time::SystemTime) {
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
}

#[cfg(windows)]
#[test]
fn copy_uses_the_hard_link_mtime_set_before_inventory() {
    let (root, source, target) = fixture();
    let file = source.join("example.bin");
    let alias = root.path().join("alias.bin");
    fs::write(&file, b"data").unwrap();
    fs::hard_link(&file, &alias).unwrap();
    set_mtime(&alias, std::time::SystemTime::UNIX_EPOCH);
    let progress = Progress::default();
    let summary = copy_with_conflicts(&[source], &target, &progress).unwrap();
    assert_eq!((summary.files_copied, summary.failures), (1, 0));
    assert_eq!(progress.work(), (4, 4));
    assert_eq!(
        fs::read(target.join("source/example.bin")).unwrap(),
        b"data"
    );
}

#[cfg(windows)]
#[test]
fn hard_link_mtime_change_during_replacement_keeps_the_old_target() {
    let (root, source, target) = fixture();
    let file = source.join("example.bin");
    let alias = root.path().join("alias.bin");
    let existing = target.join("source/example.bin");
    fs::create_dir(target.join("source")).unwrap();
    fs::write(&existing, b"old").unwrap();
    fs::write(&file, b"data").unwrap();
    fs::hard_link(&file, &alias).unwrap();
    let (result, progress, requests) = run(vec![source], target, |request| {
        if request.kind == ConflictKind::Directory {
            return (ConflictAction::Merge, false);
        }
        set_mtime(&alias, std::time::SystemTime::UNIX_EPOCH);
        (ConflictAction::Replace, false)
    });
    assert_eq!(requests, [ConflictKind::Directory, ConflictKind::File]);
    let summary = result.unwrap();
    assert_eq!((summary.files_copied, summary.failures), (0, 1));
    assert_eq!(progress.work(), (0, 4));
    assert_eq!(fs::read(existing).unwrap(), b"old");
    assert_eq!(fs::read(file).unwrap(), b"data");
}

#[cfg(windows)]
#[test]
fn later_hard_link_write_matching_stale_directory_fields_is_not_published() {
    let (root, source, target) = fixture();
    let file = source.join("example.bin");
    let alias = root.path().join("alias.bin");
    let gate = root.path().join("gate.bin");
    fs::write(&gate, b"input").unwrap();
    fs::write(target.join("gate.bin"), b"existing").unwrap();
    fs::write(&file, b"x").unwrap();
    fs::hard_link(&file, &alias).unwrap();
    let old_time = fs::metadata(&alias).unwrap().modified().unwrap();
    fs::write(&alias, b"new test data").unwrap();
    // The second root waits after the tree has been planned. Restore the old
    // size and mtime through the alias, but with different contents.
    let (result, progress, requests) = run(vec![source, gate], target.clone(), |_| {
        fs::write(&alias, b"z").unwrap();
        set_mtime(&alias, old_time);
        (ConflictAction::Skip, false)
    });
    assert_eq!(requests, [ConflictKind::File]);
    let summary = result.unwrap();
    assert_eq!(
        (summary.files_copied, summary.failures, progress.work()),
        (0, 1, (0, 13))
    );
    assert_eq!(fs::read_dir(target.join("source")).unwrap().count(), 0);
    assert_eq!(fs::read(file).unwrap(), b"z");
    assert_eq!(fs::read(target.join("gate.bin")).unwrap(), b"existing");
}

#[test]
fn only_successfully_prepared_merges_are_reported_before_a_failure() {
    let (root, source, target) = fixture();
    let existing = target.join("source");
    let gate = root.path().join("gate.bin");
    fs::write(&gate, b"input").unwrap();
    fs::write(target.join("gate.bin"), b"existing").unwrap();
    fs::create_dir_all(source.join("nested")).unwrap();
    fs::create_dir_all(existing.join("nested")).unwrap();
    let (result, _, requests) = run(vec![source, gate], target, |request| {
        if request.kind == ConflictKind::File {
            // Both merges have already been confirmed. The target can still
            // disappear before the preparation pass reaches it.
            fs::rename(existing.join("nested"), root.path().join("saved")).unwrap();
            return (ConflictAction::Skip, false);
        }
        (ConflictAction::Merge, false)
    });
    assert_eq!(
        requests,
        [
            ConflictKind::Directory,
            ConflictKind::Directory,
            ConflictKind::File
        ]
    );
    let summary = result.unwrap();
    assert_eq!(summary.failures, 1);
    assert_eq!(summary.merged_roots, 0);
    assert_eq!(summary.merged_directories, std::slice::from_ref(&existing));
    assert_eq!(summary.failed_items[0].path, existing.join("nested"));
    assert!(summary.destinations.is_empty());
}

#[cfg(windows)]
#[test]
fn copy_refuses_a_different_source_directory_at_the_prompted_path() {
    for action in [ConflictAction::Merge, ConflictAction::KeepBoth] {
        let (root, source, target) = fixture();
        let original = root.path().join("original");
        let resolved = fs::canonicalize(&source).unwrap();
        fs::create_dir(target.join("source")).unwrap();
        let (result, progress, requests) = run(vec![source.clone()], target.clone(), |_| {
            fs::rename(&source, &original).unwrap();
            fs::create_dir(&source).unwrap();
            fs::write(source.join("child.bin"), b"unselected").unwrap();
            (action, false)
        });
        assert_eq!(requests, [ConflictKind::Directory]);
        assert!(result.is_err());
        assert_eq!(progress.preflight_failure_path(), Some(resolved.as_path()));
        assert_eq!(fs::read_dir(target.join("source")).unwrap().count(), 0);
        assert!(!target.join("source (2)").exists());
    }
}

#[test]
fn transfer_rejects_changed_or_missing_descendants_and_reports_each_path() {
    let (root, source, target) = fixture();
    let gate = root.path().join("gate.bin");
    fs::write(&gate, b"input").unwrap();
    fs::write(target.join("gate.bin"), b"existing").unwrap();
    for name in ["missing.bin", "replaced.bin", "changed.bin", "valid.bin"] {
        fs::write(source.join(name), b"data").unwrap();
    }
    // The second root asks for a decision after the entire tree is planned
    // and before any worker starts. No dependence on enumeration order.
    let (result, progress, requests) = run(vec![source.clone(), gate], target.clone(), |_| {
        fs::remove_file(source.join("missing.bin")).unwrap();
        fs::rename(source.join("replaced.bin"), root.path().join("old.bin")).unwrap();
        fs::write(source.join("replaced.bin"), b"new contents").unwrap();
        let changed = fs::File::create(source.join("changed.bin")).unwrap();
        changed.set_len(4).unwrap();
        changed
            .set_modified(std::time::SystemTime::UNIX_EPOCH)
            .unwrap();
        (ConflictAction::Skip, false)
    });
    assert_eq!(requests, [ConflictKind::File]);
    let summary = result.unwrap();
    assert_eq!(summary.failures, 3);
    assert_eq!(summary.files_copied, 1);
    assert_eq!(progress.work(), (4, 16));
    assert!(progress.preflight_failure_path().is_none());
    let resolved = fs::canonicalize(&source).unwrap();
    for name in ["missing.bin", "replaced.bin", "changed.bin"] {
        assert!(summary
            .failed_items
            .iter()
            .any(|item| item.path == resolved.join(name)));
    }
    assert_eq!(fs::read_dir(target.join("source")).unwrap().count(), 1);
    assert_eq!(fs::read(target.join("source/valid.bin")).unwrap(), b"data");
    assert_eq!(fs::read(target.join("gate.bin")).unwrap(), b"existing");
}

#[test]
fn cancellation_at_a_descendant_conflict_leaves_the_tree_untouched() {
    let (_root, source, target) = fixture();
    fs::write(source.join("file.bin"), b"input").unwrap();
    fs::write(source.join("other.bin"), b"other").unwrap();
    fs::create_dir(target.join("source")).unwrap();
    fs::write(target.join("source/file.bin"), b"existing").unwrap();
    let (result, progress, requests) = run(vec![source], target.clone(), |request| {
        if request.kind == ConflictKind::Directory {
            (ConflictAction::Merge, false)
        } else {
            (ConflictAction::Cancel, false)
        }
    });
    assert_eq!(requests, [ConflictKind::Directory, ConflictKind::File]);
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
    assert!(progress.is_cancelled());
    assert!(progress.preflight_failure_path().is_none());
    assert_eq!(fs::read_dir(target.join("source")).unwrap().count(), 1);
    assert_eq!(
        fs::read(target.join("source/file.bin")).unwrap(),
        b"existing"
    );
}

#[cfg(windows)]
#[test]
fn directory_swapped_for_a_junction_is_refused_in_the_queue_and_after_a_prompt() {
    for during_prompt in [false, true] {
        let (root, source, target) = fixture();
        let outside = root.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("file.bin"), b"outside").unwrap();
        for name in ["a", "b"] {
            fs::create_dir(source.join(name)).unwrap();
            fs::create_dir_all(target.join("source").join(name)).unwrap();
        }
        let resolved = fs::canonicalize(&source).unwrap();
        let mut swapped = None;
        let (result, progress, requests) = run(vec![source.clone()], target.clone(), |request| {
            if request.source == resolved {
                return (ConflictAction::Merge, false);
            }
            assert!(swapped.is_none(), "A junction must not prompt");
            let name = if request.source.ends_with("a") == during_prompt {
                "a"
            } else {
                "b"
            };
            let directory = source.join(name);
            fs::rename(&directory, root.path().join("original")).unwrap();
            let output = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(&directory)
                .arg(&outside)
                .output()
                .unwrap();
            assert!(output.status.success());
            swapped = Some(name);
            (ConflictAction::Merge, false)
        });
        let name = swapped.unwrap();
        assert_eq!(requests, [ConflictKind::Directory; 2]);
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Unsupported);
        assert_eq!(
            progress.preflight_failure_path(),
            Some(resolved.join(name).as_path())
        );
        assert_eq!(
            fs::read_dir(target.join("source").join(name))
                .unwrap()
                .count(),
            0
        );
        assert_eq!(fs::read(outside.join("file.bin")).unwrap(), b"outside");
        fs::remove_dir(source.join(name)).unwrap();
    }
}
