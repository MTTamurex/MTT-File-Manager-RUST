use super::super::native_move;
use super::*;
use crate::domain::undo::UndoEntry;
use mtt_copy_engine::conflicts::{ConflictAction, ConflictKind};
use std::fs;
use std::time::{Duration, Instant};

fn merge(
    source: &Path,
    target: &Path,
    moving: bool,
) -> std::sync::mpsc::Receiver<FileOperationResult> {
    transfer(
        vec![source.to_owned()],
        target,
        moving,
        ConflictAction::Merge,
    )
}

fn transfer(
    paths: Vec<PathBuf>,
    target: &Path,
    moving: bool,
    directory_action: ConflictAction,
) -> std::sync::mpsc::Receiver<FileOperationResult> {
    let runtime = Arc::new(CopyRuntime::default());
    runtime.enabled.store(true, Ordering::Relaxed);
    let (sender, receiver) = std::sync::mpsc::channel();
    let control = runtime.clone();
    let target = target.to_owned();
    let worker = std::thread::spawn(move || {
        let hwnd = windows::Win32::Foundation::HWND::default();
        if moving {
            let request = FileOperationRequest::move_batch(paths, target, hwnd);
            assert!(native_move::try_handle(&request, &sender, &control));
        } else {
            let request = FileOperationRequest::copy_batch(paths, target, hwnd);
            assert!(try_handle(&request, &sender, &control).is_some());
        }
    });
    let deadline = Instant::now() + Duration::from_secs(15);
    while !worker.is_finished() && Instant::now() < deadline {
        for (_, job) in runtime.jobs() {
            if let Some(conflict) = job.progress.conflicts.pending() {
                let action = match conflict.kind {
                    ConflictKind::Directory => directory_action,
                    ConflictKind::File if conflict.source.ends_with("replace.bin") => {
                        ConflictAction::Replace
                    }
                    _ => ConflictAction::Skip,
                };
                assert!(job.progress.conflicts.respond(conflict.id, action, false));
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
    receiver
}

#[test]
fn partial_move_undo_returns_the_new_folder_and_leaves_its_namesake_intact() {
    use crate::infrastructure::windows::shell_operations::item_identity;

    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("tree");
    let skipped = root.path().join("skip.bin");
    let target = root.path().join("target");
    let existing = target.join("tree");
    let placed = target.join("tree (2)");
    fs::create_dir(&source).unwrap();
    fs::create_dir_all(&existing).unwrap();
    fs::write(source.join("child.jpg"), b"moved").unwrap();
    fs::write(existing.join("other.jpg"), b"other").unwrap();
    fs::write(&skipped, b"skipped").unwrap();
    fs::write(target.join("skip.bin"), b"existing").unwrap();
    let original = fs::canonicalize(&source).unwrap();

    let events = transfer(
        vec![original.clone(), skipped.clone()],
        &target,
        true,
        ConflictAction::KeepBoth,
    );
    let FileOperationResult::MoveBatchCompleted {
        known_moved_pairs,
        fast_moved_directory: None,
        ..
    } = events.try_recv().unwrap()
    else {
        panic!("Missing per-entry move");
    };
    assert_eq!(known_moved_pairs.len(), 2);
    assert!(known_moved_pairs.contains(&(source.clone(), placed.clone())));
    assert!(known_moved_pairs.contains(&(source.join("child.jpg"), placed.join("child.jpg"))));
    assert!(matches!(
        events.try_recv().unwrap(),
        FileOperationResult::CopyCompleted { copied_dests, .. } if copied_dests.is_empty()
    ));
    let FileOperationResult::UndoRecorded(UndoEntry::Move {
        items,
        left_behind: 0,
    }) = events.try_recv().unwrap()
    else {
        panic!("Only the moved folder should be recorded");
    };
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].from, original);
    assert_eq!(items[0].to, placed);
    assert_eq!(items[0].identity, item_identity(&placed).unwrap());
    let (sender, results) = std::sync::mpsc::channel();
    super::super::undo_moves::handle_undo_move(items, &sender);
    assert!(results
        .try_iter()
        .any(|event| matches!(event, FileOperationResult::UndoMoveCompleted { count: 1 })));
    assert_eq!(fs::read(source.join("child.jpg")).unwrap(), b"moved");
    assert!(!placed.exists());
    assert_eq!(fs::read(existing.join("other.jpg")).unwrap(), b"other");
    assert_eq!(fs::read(skipped).unwrap(), b"skipped");
    assert_eq!(fs::read(target.join("skip.bin")).unwrap(), b"existing");
}

fn merged_completion(
    events: &std::sync::mpsc::Receiver<FileOperationResult>,
    expected: &[PathBuf],
) -> FileOperationResult {
    let FileOperationResult::MergedTransfer {
        directories,
        completion,
    } = events.try_recv().unwrap()
    else {
        panic!("Expected one batch of prepared listings");
    };
    assert_eq!(directories, expected);
    *completion
}

#[test]
fn verbatim_requests_refresh_the_watchers_destination_and_source_listings() {
    for moving in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("tree");
        let target = root.path().join("target");
        let existing = target.join("tree");
        fs::create_dir(&source).unwrap();
        fs::create_dir_all(&existing).unwrap();
        fs::write(source.join("file.bin"), b"data").unwrap();

        let events = merge(
            &fs::canonicalize(&source).unwrap(),
            &fs::canonicalize(&target).unwrap(),
            moving,
        );
        let completion = merged_completion(&events, std::slice::from_ref(&existing));
        let refresh = if moving {
            let FileOperationResult::MoveBatchCompleted {
                source_folders,
                dest_folder,
                moved_files,
                known_moved_pairs,
                ..
            } = completion
            else {
                panic!("Expected move completion");
            };
            assert_eq!(dest_folder, target);
            assert_eq!(source_folders, [root.path().to_owned(), source.clone()]);
            assert_eq!(moved_files, [source.join("file.bin"), source.clone()]);
            assert_eq!(
                known_moved_pairs,
                [
                    (source.join("file.bin"), existing.join("file.bin")),
                    (source, existing),
                ]
            );
            events.try_recv().unwrap()
        } else {
            completion
        };
        assert!(matches!(
            refresh,
            FileOperationResult::CopyCompleted { dest_folder, .. } if dest_folder == target
        ));
    }
}

#[test]
fn partial_merge_refreshes_the_listing_and_reports_only_published_files() {
    use crate::infrastructure::windows::file_flags;

    for moving in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("tree");
        let target = root.path().join("target");
        let incoming = source.join("nested");
        let existing = target.join("tree").join("nested");
        fs::create_dir_all(&incoming).unwrap();
        fs::create_dir_all(&existing).unwrap();
        for name in ["new.bin", "replace.bin", "skip.bin"] {
            fs::write(incoming.join(name), b"incoming").unwrap();
        }
        for name in ["unrelated.bin", "replace.bin", "skip.bin"] {
            fs::write(existing.join(name), b"existing").unwrap();
        }

        let events = merge(&source, &target, moving);
        let completion = merged_completion(&events, &[target.join("tree"), existing.clone()]);
        let refresh = if moving {
            let FileOperationResult::MoveBatchCompleted {
                known_moved_pairs, ..
            } = completion
            else {
                panic!("Expected confirmed moves");
            };
            assert_eq!(known_moved_pairs.len(), 2);
            for name in ["new.bin", "replace.bin"] {
                assert!(known_moved_pairs.contains(&(incoming.join(name), existing.join(name))));
            }
            events.try_recv().unwrap()
        } else {
            completion
        };
        let FileOperationResult::CopyCompleted {
            dest_folder,
            copied_dests,
            completed_at,
        } = refresh
        else {
            panic!("Expected destination refresh");
        };
        assert_eq!(dest_folder, target);
        assert_eq!(copied_dests.len(), if moving { 0 } else { 2 });
        if !moving {
            // Use the exact worker payload and the ordinary paths reported by
            // the watcher. Shell comparison would hide a verbatim prefix.
            completed_at.clear_write_activity(&copied_dests);
            let covered = ["new.bin", "replace.bin", "skip.bin", "unrelated.bin"]
                .map(|name| file_flags::covers_completed_write(&existing.join(name)));
            assert_eq!(covered, [true, true, false, false]);
            assert!(!file_flags::covers_completed_write(
                &existing.join("NEW.bin")
            ));
        }
        for name in ["new.bin", "replace.bin"] {
            let published = existing.join(name);
            if !moving {
                assert!(copied_dests.contains(&published));
            }
            assert_eq!(fs::read(published).unwrap(), b"incoming");
            assert_eq!(incoming.join(name).exists(), !moving);
        }
        assert_eq!(fs::read(incoming.join("skip.bin")).unwrap(), b"incoming");
        for name in ["skip.bin", "unrelated.bin"] {
            assert_eq!(fs::read(existing.join(name)).unwrap(), b"existing");
        }

        match events.try_recv().unwrap() {
            FileOperationResult::UndoRecorded(UndoEntry::Copy {
                items,
                left_behind: 1,
                ..
            }) if !moving => assert!(items.is_empty()),
            FileOperationResult::UndoRecorded(UndoEntry::Move {
                items,
                left_behind: 1,
            }) if moving => assert!(items.is_empty()),
            _ => panic!("Expected one non-undoable merge"),
        }
        assert!(events.try_recv().is_err());
    }
}

#[test]
fn merge_with_only_an_empty_directory_created_still_refreshes_and_records_undo() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("tree");
    let target = root.path().join("target");
    let existing = target.join("tree");
    fs::create_dir_all(source.join("empty")).unwrap();
    fs::create_dir_all(&existing).unwrap();
    fs::write(source.join("skip.bin"), b"incoming").unwrap();
    fs::write(existing.join("skip.bin"), b"existing").unwrap();

    let events = merge(&source, &target, false);
    assert!(existing.join("empty").is_dir());
    assert_eq!(fs::read(existing.join("skip.bin")).unwrap(), b"existing");
    assert!(matches!(
        merged_completion(&events, &[existing]),
        FileOperationResult::CopyCompleted { dest_folder, copied_dests, .. }
            if dest_folder == target && copied_dests.is_empty()
    ));
    assert!(matches!(
        events.try_recv().unwrap(),
        FileOperationResult::UndoRecorded(UndoEntry::Copy { items, left_behind: 1, .. })
            if items.is_empty()
    ));
    assert!(events.try_recv().is_err());
}

#[test]
fn complete_nested_merges_refresh_once_including_when_only_an_empty_child_is_created() {
    for moving in [false, true] {
        for with_file in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let source = root.path().join("tree");
            let target = root.path().join("target");
            let incoming = source.join("nested");
            let existing = target.join("tree").join("nested");
            fs::create_dir_all(incoming.join("empty")).unwrap();
            fs::create_dir_all(&existing).unwrap();
            fs::write(existing.join("other.bin"), b"untouched").unwrap();
            if with_file {
                fs::write(incoming.join("file.bin"), b"data").unwrap();
            }

            let events = merge(&source, &target, moving);
            let completion = merged_completion(&events, &[target.join("tree"), existing.clone()]);
            let refresh = if moving {
                let FileOperationResult::MoveBatchCompleted {
                    known_moved_pairs,
                    moved_files,
                    fast_moved_directory: None,
                    ..
                } = completion
                else {
                    panic!("Expected confirmed removals");
                };
                assert!(!source.exists());
                assert_eq!(known_moved_pairs.len(), 3 + usize::from(with_file));
                assert_eq!(moved_files.len(), known_moved_pairs.len());
                for path in ["", "nested", "nested/empty"] {
                    assert!(known_moved_pairs
                        .contains(&(source.join(path), target.join("tree").join(path))));
                }
                if with_file {
                    assert!(known_moved_pairs
                        .contains(&(incoming.join("file.bin"), existing.join("file.bin"))));
                }
                events.try_recv().unwrap()
            } else {
                completion
            };
            let FileOperationResult::CopyCompleted {
                dest_folder,
                copied_dests,
                ..
            } = refresh
            else {
                panic!("Expected a destination refresh");
            };
            assert_eq!(dest_folder, target);
            assert_eq!(copied_dests.len(), usize::from(with_file && !moving));
            assert!(existing.join("empty").is_dir());
            assert_eq!(fs::read(existing.join("other.bin")).unwrap(), b"untouched");
            if with_file {
                assert_eq!(fs::read(existing.join("file.bin")).unwrap(), b"data");
            }
            match events.try_recv().unwrap() {
                FileOperationResult::UndoRecorded(UndoEntry::Move {
                    items,
                    left_behind: 1,
                }) if moving => assert!(items.is_empty()),
                FileOperationResult::UndoRecorded(UndoEntry::Copy {
                    items,
                    left_behind: 1,
                    ..
                }) if !moving => assert!(items.is_empty()),
                _ => panic!("Only the top-level merge counts for undo"),
            }
            assert!(events.try_recv().is_err());
        }
    }
}
