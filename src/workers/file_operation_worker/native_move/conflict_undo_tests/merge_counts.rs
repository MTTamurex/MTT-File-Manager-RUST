use super::*;

fn tree_with_conflict(root: &Path, target: &Path, name: &str) -> PathBuf {
    let tree = root.join(name);
    let existing = target.join(name);
    fs::create_dir(&tree).unwrap();
    fs::create_dir_all(&existing).unwrap();
    fs::write(tree.join("skip.bin"), b"incoming").unwrap();
    fs::write(existing.join("skip.bin"), b"existing").unwrap();
    tree
}

fn merge_and_skip_child(path: &Path) -> ConflictAction {
    if path.ends_with("skip.bin") {
        ConflictAction::Skip
    } else if path.ends_with("keep.bin") {
        ConflictAction::KeepBoth
    } else {
        ConflictAction::Merge
    }
}

#[test]
fn merge_with_only_a_skipped_child_refreshes_without_recording_undo() {
    for moving in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("target");
        let tree = tree_with_conflict(root.path(), &target, "tree");
        let (outcome, events) = run(moving, vec![tree.clone()], &target, merge_and_skip_child);
        assert_eq!(outcome, OutcomeKind::Completed);
        assert_eq!(fs::read(tree.join("skip.bin")).unwrap(), b"incoming");
        assert_eq!(fs::read(target.join("tree/skip.bin")).unwrap(), b"existing");
        let FileOperationResult::MergedTransfer {
            directories,
            completion,
        } = events.try_recv().unwrap()
        else {
            panic!("Missing prepared listing");
        };
        assert_eq!(directories, [target.join("tree")]);
        let refresh = if moving {
            assert!(matches!(
                *completion,
                FileOperationResult::MoveBatchCompleted { known_moved_pairs, .. }
                    if known_moved_pairs.is_empty()
            ));
            events.try_recv().unwrap()
        } else {
            *completion
        };
        assert!(matches!(
            refresh,
            FileOperationResult::CopyCompleted { copied_dests, .. } if copied_dests.is_empty()
        ));
        assert!(events.try_recv().is_err(), "Unexpected undo entry");
    }
}

#[test]
fn mixed_batch_counts_only_the_changed_merge_and_preserves_keep_both() {
    for moving in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("target");
        let skipped = tree_with_conflict(root.path(), &target, "skipped");
        let changed = tree_with_conflict(root.path(), &target, "changed");
        fs::write(changed.join("new.bin"), b"added").unwrap();
        let keep = root.path().join("keep.bin");
        fs::write(&keep, b"incoming").unwrap();
        fs::write(target.join("keep.bin"), b"existing").unwrap();
        let paths = vec![skipped, changed, keep.clone()];
        let (outcome, events) = run(moving, paths, &target, merge_and_skip_child);
        assert_eq!(outcome, OutcomeKind::Completed);
        assert_eq!(fs::read(target.join("changed/new.bin")).unwrap(), b"added");
        assert!(matches!(
            events.try_recv().unwrap(),
            FileOperationResult::MergedTransfer { directories, .. }
                if directories == [target.join("skipped"), target.join("changed")]
        ));
        if moving {
            assert!(matches!(
                events.try_recv().unwrap(),
                FileOperationResult::CopyCompleted { copied_dests, .. } if copied_dests.is_empty()
            ));
        }
        let kept = target.join("keep (2).bin");
        match events.try_recv().unwrap() {
            FileOperationResult::UndoRecorded(UndoEntry::Move {
                items,
                left_behind: 1,
            }) if moving => {
                assert_eq!(items.len(), 1);
                assert_eq!(items[0].from, keep);
                assert_eq!(items[0].to, kept);
            }
            FileOperationResult::UndoRecorded(UndoEntry::Copy {
                items,
                left_behind: 1,
                ..
            }) if !moving => {
                assert_eq!(items.len(), 1);
                assert_eq!(items[0].path, fs::canonicalize(kept).unwrap());
            }
            _ => panic!("Only the changed merge should be left behind"),
        }
        assert!(events.try_recv().is_err());
    }
}

#[test]
fn partial_roots_keep_an_independent_root_named_like_a_nested_unc_merge() {
    let target = Path::new(r"\\Server\Share\target");
    let verbatim = Path::new(r"\\?\UNC\Server\Share\target");
    let summary = Summary {
        destinations: vec![
            target.join("new"),
            verbatim.join(r"new\retained.bin"),
            target.join(r"changed\new\added.bin"),
        ],
        merged_directories: vec![
            verbatim.join("skipped"),
            verbatim.join("changed"),
            target.join(r"changed\new"),
        ],
        merged_roots: 1,
        cancelled: true,
        ..Summary::default()
    };
    assert_eq!(partial_roots(target, &summary), 2);
}
