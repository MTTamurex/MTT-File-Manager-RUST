use super::super::native_copy;
use super::*;
use crate::domain::undo::UndoEntry;
use crate::infrastructure::copy_engine::OutcomeKind;
use crate::infrastructure::windows::shell_operations::item_identity;
use mtt_copy_engine::conflicts::ConflictAction;
use std::fs;
use std::sync::mpsc;
use std::time::{Duration, Instant};

mod merge_counts;

fn run(
    moving: bool,
    paths: Vec<PathBuf>,
    target: &Path,
    mut decide: impl FnMut(&Path) -> ConflictAction,
) -> (OutcomeKind, mpsc::Receiver<FileOperationResult>) {
    let runtime = Arc::new(CopyRuntime::default());
    runtime.enabled.store(true, Ordering::Relaxed);
    let control = runtime.clone();
    let (sender, events) = mpsc::channel();
    let target = target.to_owned();
    let worker = std::thread::spawn(move || {
        let hwnd = windows::Win32::Foundation::HWND::default();
        if moving {
            let request = FileOperationRequest::move_batch(paths, target, hwnd);
            assert!(try_handle(&request, &sender, &control));
        } else {
            let request = FileOperationRequest::copy_batch(paths, target, hwnd);
            assert_eq!(
                native_copy::try_handle(&request, &sender, &control),
                Some(false)
            );
        }
    });
    let deadline = Instant::now() + Duration::from_secs(15);
    while !worker.is_finished() && Instant::now() < deadline {
        for (_, job) in runtime.jobs() {
            let conflicts = &job.progress.conflicts;
            if let Some(conflict) = conflicts.pending() {
                assert!(conflicts.respond(conflict.id, decide(&conflict.source), false));
            }
        }
        std::thread::yield_now();
    }
    if !worker.is_finished() {
        for (_, job) in runtime.jobs() {
            job.progress.cancel();
        }
    }
    worker.join().unwrap();
    (runtime.jobs()[0].1.outcome().unwrap().kind, events)
}

fn check_late_conflicts(moving: bool) {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let target = root.path().join("target");
    let merged = target.join("second");
    let replaced = target.join("third.bin");
    let kept = target.join("fourth (2).bin");
    fs::create_dir_all(source.join("second")).unwrap();
    fs::create_dir(&target).unwrap();
    fs::write(source.join("second/incoming.bin"), b"incoming").unwrap();
    for name in ["first.bin", "third.bin", "fourth.bin"] {
        fs::write(source.join(name), b"incoming").unwrap();
    }
    for name in ["first.bin", "fourth.bin"] {
        fs::write(target.join(name), b"existing").unwrap();
    }
    let original = fs::canonicalize(source.join("fourth.bin")).unwrap();
    let paths = vec![
        source.join("first.bin"),
        source.join("second"),
        source.join("third.bin"),
        original.clone(),
    ];
    let (outcome, events) = run(moving, paths, &target, |path| {
        if path.ends_with("first.bin") {
            // The worker has checked occupancy, but the engine is still
            // waiting for this answer before inspecting the following roots.
            fs::create_dir(&merged).unwrap();
            fs::write(merged.join("other.bin"), b"unrelated").unwrap();
            fs::write(&replaced, b"existing").unwrap();
            ConflictAction::Skip
        } else if path.ends_with("second") {
            ConflictAction::Merge
        } else if path.ends_with("third.bin") {
            ConflictAction::Replace
        } else if path.ends_with("fourth.bin") {
            ConflictAction::KeepBoth
        } else {
            ConflictAction::Cancel
        }
    });
    assert_eq!(outcome, OutcomeKind::Completed);
    assert_eq!(fs::read(merged.join("other.bin")).unwrap(), b"unrelated");
    assert_eq!(fs::read(merged.join("incoming.bin")).unwrap(), b"incoming");
    assert_eq!(fs::read(&replaced).unwrap(), b"incoming");
    assert_eq!(fs::read(&kept).unwrap(), b"incoming");
    for name in ["first.bin", "fourth.bin"] {
        assert_eq!(fs::read(target.join(name)).unwrap(), b"existing");
    }

    let FileOperationResult::MergedTransfer {
        directories,
        completion,
    } = events.try_recv().unwrap()
    else {
        panic!("Missing merge refresh");
    };
    assert_eq!(directories, std::slice::from_ref(&merged));
    if moving {
        let FileOperationResult::MoveBatchCompleted {
            known_moved_pairs, ..
        } = *completion
        else {
            panic!("Missing confirmed moves");
        };
        assert!(known_moved_pairs.contains(&(source.join("second"), merged)));
        assert!(known_moved_pairs.contains(&(source.join("third.bin"), replaced)));
        assert!(matches!(
            events.try_recv().unwrap(),
            FileOperationResult::CopyCompleted { copied_dests, .. } if copied_dests.is_empty()
        ));
    } else {
        let FileOperationResult::CopyCompleted { copied_dests, .. } = *completion else {
            panic!("Missing published copies");
        };
        assert_eq!(copied_dests.len(), 3);
        assert!(copied_dests.contains(&replaced));
        assert!(copied_dests.contains(&kept));
        assert!(copied_dests.contains(&merged.join("incoming.bin")));
    }

    let identity = item_identity(&kept).unwrap();
    match events.try_recv().unwrap() {
        FileOperationResult::UndoRecorded(UndoEntry::Move { items, left_behind }) if moving => {
            assert_eq!(left_behind, 2);
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].from, original);
            assert_eq!(items[0].to, kept);
            assert_eq!(items[0].identity, identity);
        }
        FileOperationResult::UndoRecorded(UndoEntry::Copy {
            items, left_behind, ..
        }) if !moving => {
            assert_eq!(left_behind, 2);
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].path, fs::canonicalize(kept).unwrap());
            assert_eq!(items[0].identity, identity);
        }
        _ => panic!("Missing undo entry"),
    }
    assert!(events.try_recv().is_err());
}

#[test]
fn copy_undo_keeps_only_keep_both_after_late_merge_and_replace() {
    check_late_conflicts(false);
}

#[test]
fn move_undo_keeps_only_keep_both_after_late_merge_and_replace() {
    check_late_conflicts(true);
}

#[test]
fn failed_replacement_alone_records_no_change() {
    for moving in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("target");
        fs::create_dir(&target).unwrap();
        let paths = ["replace.bin", "last.bin"].map(|name| {
            let path = root.path().join(name);
            fs::write(&path, b"incoming").unwrap();
            fs::write(target.join(name), b"existing").unwrap();
            path
        });
        let existing = target.join("replace.bin");
        let (outcome, events) = run(moving, paths.into(), &target, |path| {
            if path.ends_with("replace.bin") {
                ConflictAction::Replace
            } else {
                // The preceding replacement was approved but cannot publish.
                fs::write(&existing, b"changed after approval").unwrap();
                ConflictAction::Skip
            }
        });
        assert_eq!(outcome, OutcomeKind::Failed);
        assert_eq!(fs::read(existing).unwrap(), b"changed after approval");
        assert_eq!(
            fs::read(root.path().join("replace.bin")).unwrap(),
            b"incoming"
        );
        assert!(!events
            .try_iter()
            .any(|event| matches!(event, FileOperationResult::UndoRecorded(_))));
    }
}

#[test]
fn move_interrupted_after_creating_only_an_empty_child_records_the_merge() {
    let root = tempfile::tempdir().unwrap();
    let tree = root.path().join("tree");
    let later = root.path().join("later");
    let last = root.path().join("last.bin");
    let target = root.path().join("target");
    fs::create_dir_all(tree.join("empty")).unwrap();
    fs::create_dir(&later).unwrap();
    fs::create_dir_all(target.join("tree")).unwrap();
    fs::write(&last, b"incoming").unwrap();
    fs::write(target.join("last.bin"), b"existing").unwrap();

    let paths = vec![tree.clone(), later, last];
    let (outcome, events) = run(true, paths, &target, |path| {
        if path.ends_with("tree") {
            ConflictAction::Merge
        } else {
            // Fail the next directory creation after the merge, before
            // source cleanup, without racing a cancellation against I/O.
            fs::create_dir(target.join("later")).unwrap();
            ConflictAction::Skip
        }
    });
    assert_eq!(outcome, OutcomeKind::Failed);
    assert!(tree.join("empty").is_dir());
    assert!(target.join("tree/empty").is_dir());
    let mut entries = events.try_iter().filter_map(|event| match event {
        FileOperationResult::UndoRecorded(entry) => Some(entry),
        _ => None,
    });
    assert!(matches!(
        entries.next(),
        Some(UndoEntry::Move { items, left_behind: 1 }) if items.is_empty()
    ));
    assert!(entries.next().is_none());
}

#[test]
fn cancelled_move_counts_a_merge_with_only_an_empty_child_once_before_cleanup() {
    let target = Path::new(r"D:\target");
    let merged = Path::new(r"\\?\D:\target\folder");
    // An empty child is neither a published file nor a removed source.
    let summary = Summary {
        merged_directories: vec![merged.to_owned(), merged.join("nested")],
        merged_roots: 1,
        cancelled: true,
        ..Summary::default()
    };
    assert_eq!(partial_roots(target, &summary), 1);
}
