use super::*;
use crate::infrastructure::copy_engine::OutcomeKind;
use std::path::PathBuf;

mod completion;

/// The `(from, to)` pairs of the undo entry a finished move recorded.
fn undone(result: FileOperationResult) -> Vec<(PathBuf, PathBuf)> {
    match result {
        FileOperationResult::UndoRecorded(crate::domain::undo::UndoEntry::Move {
            items,
            left_behind: 0,
        }) => items.into_iter().map(|item| (item.from, item.to)).collect(),
        _ => panic!("Expected an undo entry"),
    }
}

fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("file.txt");
    let target = root.path().join("target");
    std::fs::write(&file, b"contents").unwrap();
    std::fs::create_dir(&target).unwrap();
    (root, file, target)
}

#[test]
fn disabled_engine_preserves_windows_move_dispatch() {
    let (_root, file, target) = fixture();
    let runtime = Arc::new(CopyRuntime::default());
    let (sender, receiver) = std::sync::mpsc::channel();
    let request = FileOperationRequest::move_batch(
        vec![file.clone()],
        target,
        windows::Win32::Foundation::HWND::default(),
    );
    assert!(!try_handle(&request, &sender, &runtime));
    assert!(receiver.try_recv().is_err());
    assert!(file.exists());
    assert!(runtime.jobs().is_empty());
}

#[test]
fn manual_move_dispatch_and_clipboard_move_report_actual_pairs_and_success_token() {
    for single in [false, true] {
        let (root, file, target) = fixture();
        let runtime = Arc::new(CopyRuntime::default());
        runtime.enabled.store(true, Ordering::Relaxed);
        let (sender, receiver) = std::sync::mpsc::channel();
        let request = if single {
            FileOperationRequest::Move {
                path: file.clone(),
                dest_folder: target.clone(),
                hwnd: super::super::SendHwnd(windows::Win32::Foundation::HWND::default()),
            }
        } else {
            FileOperationRequest::MoveBatch {
                paths: vec![file.clone()],
                dest_folder: target.clone(),
                hwnd: super::super::SendHwnd(windows::Win32::Foundation::HWND::default()),
                clipboard_paste_token: Some(7),
                shelf_token: None,
            }
        };
        assert!(try_handle(&request, &sender, &runtime));
        let moved_at = match receiver.try_recv().unwrap() {
            FileOperationResult::MoveBatchCompleted {
                moved_files,
                known_moved_pairs,
                clipboard_paste_token,
                completed_at,
                ..
            } => {
                assert_eq!(moved_files.len(), 1);
                assert_eq!(known_moved_pairs.len(), 1);
                assert_eq!(known_moved_pairs[0].0, file);
                assert_eq!(known_moved_pairs[0].1, target.join("file.txt"));
                assert_eq!(clipboard_paste_token, if single { None } else { Some(7) });
                completed_at
            }
            _ => panic!("Expected move completion"),
        };
        assert!(matches!(
            receiver.try_recv().unwrap(),
            FileOperationResult::CopyCompleted { dest_folder, copied_dests, completed_at }
                if dest_folder == target && copied_dests.is_empty() && completed_at == moved_at
        ));
        assert_eq!(
            undone(receiver.try_recv().unwrap()),
            [(file.clone(), target.join("file.txt"))]
        );
        assert!(receiver.try_recv().is_err());
        assert!(!file.exists());
        assert_eq!(std::fs::read(target.join("file.txt")).unwrap(), b"contents");
        let operation = runtime.jobs()[0].1.clone();
        assert!(operation.moving);
        assert_eq!(operation.outcome().unwrap().kind, OutcomeKind::Completed);
        assert_eq!(operation.progress.files_moved.load(Ordering::Relaxed), 1);
        root.close().unwrap();
    }
}

#[test]
fn same_volume_folder_move_reports_the_root_and_preserves_all_contents() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("tree");
    let nested = source.join("nested");
    let destination = root.path().join("target");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::create_dir(&destination).unwrap();
    let file = nested.join("file.bin");
    std::fs::write(&file, [0, 1, 2, 3, 254, 255]).unwrap();

    let runtime = Arc::new(CopyRuntime::default());
    runtime.enabled.store(true, Ordering::Relaxed);
    let (sender, receiver) = std::sync::mpsc::channel();
    let request = FileOperationRequest::move_batch(
        vec![source.clone()],
        destination.clone(),
        windows::Win32::Foundation::HWND::default(),
    );

    assert!(try_handle(&request, &sender, &runtime));
    match receiver.try_recv().unwrap() {
        FileOperationResult::MoveBatchCompleted {
            moved_files,
            known_moved_pairs,
            fast_moved_directory,
            clipboard_paste_token,
            ..
        } => {
            assert_eq!(moved_files, vec![source.clone()]);
            assert_eq!(
                known_moved_pairs,
                vec![(source.clone(), destination.join("tree"))]
            );
            assert_eq!(
                fast_moved_directory,
                Some((source.clone(), destination.join("tree")))
            );
            assert_eq!(clipboard_paste_token, None);
        }
        _ => panic!("Expected move completion"),
    }
    // The pair and fast_moved_directory above publish the entire new root.
    // The follow-up refresh must not clear the tags that followed it.
    assert!(matches!(
        receiver.try_recv().unwrap(),
        FileOperationResult::CopyCompleted { dest_folder, copied_dests, .. }
            if dest_folder == destination && copied_dests.is_empty()
    ));
    assert_eq!(
        undone(receiver.try_recv().unwrap()),
        [(source.clone(), destination.join("tree"))],
        "only the requested folder, never its contents"
    );
    assert!(receiver.try_recv().is_err());
    assert!(!source.exists());
    assert_eq!(
        std::fs::read(destination.join("tree/nested/file.bin")).unwrap(),
        [0, 1, 2, 3, 254, 255]
    );
    let operation = runtime.jobs()[0].1.clone();
    assert_eq!(operation.progress.files_moved.load(Ordering::Relaxed), 0);
    assert_eq!(
        operation.progress.directories_moved.load(Ordering::Relaxed),
        1
    );
    assert_eq!(operation.progress.total_files.load(Ordering::Relaxed), 0);
    assert_eq!(operation.outcome().unwrap().kind, OutcomeKind::Completed);
}

#[test]
fn skipped_or_cancelled_clipboard_move_keeps_source_and_releases_token_without_moved_pairs() {
    use mtt_copy_engine::conflicts::ConflictAction;
    for action in [ConflictAction::Skip, ConflictAction::Cancel] {
        let (root, file, target) = fixture();
        std::fs::write(target.join("file.txt"), b"old").unwrap();
        let runtime = Arc::new(CopyRuntime::default());
        runtime.enabled.store(true, Ordering::Relaxed);
        let request = FileOperationRequest::MoveBatch {
            paths: vec![file.clone()],
            dest_folder: target.clone(),
            hwnd: super::super::SendHwnd(windows::Win32::Foundation::HWND::default()),
            clipboard_paste_token: Some(9),
            shelf_token: None,
        };
        let (sender, receiver) = std::sync::mpsc::channel();
        let control = runtime.clone();
        let worker = std::thread::spawn(move || try_handle(&request, &sender, &control));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if let Some((operation, conflict)) =
                runtime.jobs().into_iter().find_map(|(_, operation)| {
                    operation
                        .progress
                        .conflicts
                        .pending()
                        .map(|conflict| (operation, conflict))
                })
            {
                assert!(operation
                    .progress
                    .conflicts
                    .respond(conflict.id, action, false));
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert!(worker.join().unwrap());
        match receiver.try_recv().unwrap() {
            FileOperationResult::MoveBatchCompleted {
                moved_files,
                known_moved_pairs,
                clipboard_paste_token,
                ..
            } => {
                assert!(moved_files.is_empty());
                assert!(known_moved_pairs.is_empty());
                assert!(clipboard_paste_token.is_none());
            }
            _ => panic!("Expected move completion"),
        }
        assert!(matches!(
            receiver.try_recv().unwrap(),
            FileOperationResult::CopyCompleted { .. }
        ));
        assert!(matches!(
            receiver.try_recv().unwrap(),
            FileOperationResult::ClipboardMoveFailed { token: 9, .. }
        ));
        assert!(receiver.try_recv().is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"contents");
        assert_eq!(std::fs::read(target.join("file.txt")).unwrap(), b"old");
        assert_eq!(
            runtime.jobs()[0].1.outcome().unwrap().kind,
            if action == ConflictAction::Cancel {
                OutcomeKind::Cancelled
            } else {
                OutcomeKind::Completed
            }
        );
        root.close().unwrap();
    }
}

#[test]
fn partial_move_counts_changed_roots_once_and_undo_keeps_only_confirmed_pairs() {
    let source = Path::new(r"C:\source");
    let target = Path::new(r"D:\target");
    let kept = source.join("tree");
    let moved = source.join("tree2");
    let unreported = source.join("gone");
    let pair = (moved.clone(), target.join("tree2"));
    let summary = Summary {
        moved_pairs: vec![
            (kept.join("a.txt"), target.join(r"tree\a.txt")),
            (moved.join("b.txt"), target.join(r"tree2\b.txt")),
            pair.clone(),
        ],
        destinations: vec![
            target.join("tree"),
            target.join(r"tree\c.txt"),
            target.join("empty"),
        ],
        cancelled: true,
        ..Default::default()
    };
    let requested = [&kept, &moved, &unreported]
        .into_iter()
        .map(|path| (path.clone(), path))
        .collect();
    assert_eq!(requested_moves(requested, &summary), [pair]);
    assert_eq!(partial_roots(target, &summary), 3);
}

#[test]
fn followup_keeps_retained_copies_without_clearing_moved_descendants() {
    let target = PathBuf::from(r"D:\target");
    let new = target.join("new");
    let merged = target.join("existing");
    let moved = new.join("nested").join("moved.bin");
    let retained = new.join("retained.bin");
    let other = merged.join("retained.bin");
    let confirmed = merged.join("confirmed.bin");
    let empty = target.join("empty");
    let summary = mtt_copy_engine::Summary {
        moved_pairs: vec![
            (PathBuf::from(r"C:\source\moved.bin"), moved.clone()),
            (PathBuf::from(r"C:\source\confirmed.bin"), confirmed.clone()),
        ],
        destinations: vec![
            new,
            empty.clone(),
            moved.clone(),
            retained.clone(),
            confirmed.clone(),
            other.clone(),
        ],
        merged_directories: vec![merged],
        sources_retained: 2,
        ..Default::default()
    };
    let copied_dests = retained_copies(summary.destinations, &summary.moved_pairs, false);
    let mut tags = crate::app::operations::tag_ops::path_index::TagPathIndex::default();
    for path in [
        moved,
        confirmed,
        retained.clone(),
        other.clone(),
        target.join("unrelated.bin"),
    ] {
        tags.insert(path);
    }
    let cleared: HashSet<_> = tags.under_roots(&copied_dests).into_iter().collect();
    assert_eq!(cleared, HashSet::from([retained.clone(), other.clone()]));
    assert_eq!(copied_dests, [empty, retained, other]);
    assert_eq!(summary.moved_pairs.len(), 2);
}

#[test]
fn folder_with_selection_forwards_the_move_and_only_refreshes_the_new_folder() {
    for directory in [false, true] {
        let (root, file, _) = fixture();
        let source = if directory {
            let folder = root.path().join("tree");
            std::fs::create_dir(&folder).unwrap();
            std::fs::write(folder.join("item.bin"), b"data").unwrap();
            folder
        } else {
            file
        };
        let runtime = Arc::new(CopyRuntime::default());
        runtime.enabled.store(true, Ordering::Relaxed);
        let (sender, events) = std::sync::mpsc::channel();
        let (reply, created) = std::sync::mpsc::channel();
        let (archive, extraction) = std::sync::mpsc::channel();
        let target = root.path().join("selection");
        let result = super::super::folder_with_selection::handle(
            vec![source.clone()],
            "selection",
            super::super::SendHwnd(windows::Win32::Foundation::HWND::default()),
            reply,
            &sender,
            &archive,
            &runtime,
        );
        assert!(matches!(
            result,
            super::super::CompletionBehavior::SendFinishedNoRefresh
        ));
        created.recv().unwrap().unwrap();
        assert!(extraction.try_recv().is_err());
        let pair = (source.clone(), target.join(source.file_name().unwrap()));
        assert!(matches!(
            events.try_recv().unwrap(),
            FileOperationResult::UndoRecorded(crate::domain::undo::UndoEntry::FolderWithSelection {
                path, items, left_behind: 0, ..
            }) if path == target && items.len() == 1 && items[0].from == pair.0 && items[0].to == pair.1
        ));
        assert!(matches!(
            events.try_recv().unwrap(),
            FileOperationResult::MoveBatchCompleted { known_moved_pairs, fast_moved_directory, .. }
                if known_moved_pairs == [pair.clone()] && fast_moved_directory == directory.then_some(pair)
        ));
        assert!(matches!(
            events.try_recv().unwrap(),
            FileOperationResult::CopyCompleted { dest_folder, copied_dests, .. }
                if dest_folder == target && copied_dests.is_empty()
        ));
        assert!(events.try_recv().is_err());
    }
}
