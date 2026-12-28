use super::*;
use crate::infrastructure::windows::file_flags;
use std::fs;

#[test]
fn partial_move_protects_confirmed_pairs_across_prefixes() {
    let source = Path::new(r"\\Server\Share\source");
    let target = Path::new(r"D:\target");
    let verbatim = Path::new(r"\\?\D:\target");
    let retained = target.join(r"new\retained.jpg");
    let moved = target.join(r"new\moved.jpg");
    let merged = target.join("existing");
    let reported = Path::new(r"\\?\UNC\Server\Share\source");
    let summary = Summary {
        moved_pairs: vec![
            (reported.join(r"new\moved.jpg"), moved.clone()),
            (reported.join("existing"), verbatim.join("existing")),
        ],
        destinations: vec![
            verbatim.join("new"),
            verbatim.join(r"new\moved.jpg"),
            verbatim.join(r"new\retained.jpg"),
        ],
        merged_directories: vec![verbatim.join("existing")],
        merged_roots: 1,
        sources_retained: 1,
        cancelled: true,
        ..Default::default()
    };
    assert_eq!(partial_roots(verbatim, &summary), 2);
    let [event, copies] = completions(
        &[reported.join("new")],
        verbatim,
        summary,
        false,
        Some(1),
        WriteCompletion::now(),
    );
    let FileOperationResult::MergedTransfer {
        directories,
        completion,
    } = event
    else {
        panic!("Missing merged listing");
    };
    assert_eq!(directories, std::slice::from_ref(&merged));
    let FileOperationResult::MoveBatchCompleted {
        source_folders,
        dest_folder,
        moved_files,
        known_moved_pairs,
        clipboard_paste_token,
        ..
    } = *completion
    else {
        panic!("Missing confirmed moves");
    };
    assert_eq!(source_folders, [source.to_owned(), source.join("new")]);
    assert_eq!(dest_folder, target);
    assert_eq!(clipboard_paste_token, None);
    assert_eq!(
        moved_files,
        [source.join(r"new\moved.jpg"), source.join("existing")]
    );
    assert_eq!(
        known_moved_pairs,
        [
            (source.join(r"new\moved.jpg"), moved),
            (source.join("existing"), merged),
        ]
    );
    assert!(matches!(
        copies,
        FileOperationResult::CopyCompleted { dest_folder, copied_dests, .. }
            if dest_folder == target && copied_dests == [retained]
    ));
}

#[test]
fn retained_copy_suppresses_only_its_own_echo_after_failure_or_cancellation() {
    for cancelled in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("target");
        let existing = target.join("existing");
        fs::create_dir_all(&existing).unwrap();
        let retained = existing.join("retained.jpg");
        let other = existing.join("other.jpg");
        fs::write(&retained, b"copy").unwrap();
        fs::write(&other, b"other").unwrap();
        let summary = Summary {
            destinations: vec![fs::canonicalize(&retained).unwrap()],
            merged_directories: vec![fs::canonicalize(&existing).unwrap()],
            merged_roots: 1,
            sources_retained: 1,
            failures: 1,
            cancelled,
            ..Default::default()
        };
        assert_eq!(partial_roots(&target, &summary), 1);
        let completed_at = WriteCompletion::now();
        let [event, copies] = completions(&[], &target, summary, false, Some(1), completed_at);
        let FileOperationResult::MergedTransfer {
            directories,
            completion,
        } = event
        else {
            panic!("Missing merged listing");
        };
        assert_eq!(directories, [existing]);
        assert!(matches!(
            *completion,
            FileOperationResult::MoveBatchCompleted {
                known_moved_pairs, moved_files, clipboard_paste_token: None, ..
            } if known_moved_pairs.is_empty() && moved_files.is_empty()
        ));
        let FileOperationResult::CopyCompleted { copied_dests, .. } = copies else {
            panic!("Missing retained copy");
        };
        assert_eq!(copied_dests, std::slice::from_ref(&retained));
        file_flags::clear_write_activity_after_completed_file_operation(&copied_dests);
        assert!(file_flags::covers_completed_write(&retained));
        assert!(!file_flags::covers_completed_write(&other));
    }
}

#[test]
fn atomic_directory_move_keeps_the_original_undo_path_and_identity() {
    use crate::domain::undo::UndoEntry;
    use crate::infrastructure::windows::shell_operations::item_identity;

    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("tree");
    let target = temp.path().join("target");
    let moved = target.join("tree");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&target).unwrap();
    fs::write(source.join("file.jpg"), b"image").unwrap();
    let original = fs::canonicalize(&source).unwrap();
    let runtime = Arc::new(CopyRuntime::default());
    runtime.enabled.store(true, Ordering::Relaxed);
    let (sender, receiver) = std::sync::mpsc::channel();
    let request = FileOperationRequest::move_batch(
        vec![original.clone()],
        fs::canonicalize(&target).unwrap(),
        windows::Win32::Foundation::HWND::default(),
    );
    assert!(try_handle(&request, &sender, &runtime));
    let FileOperationResult::MoveBatchCompleted {
        known_moved_pairs,
        fast_moved_directory,
        source_folders,
        ..
    } = receiver.try_recv().unwrap()
    else {
        panic!("Missing atomic move");
    };
    assert_eq!(source_folders, [temp.path().to_owned()]);
    assert_eq!(known_moved_pairs, [(source.clone(), moved.clone())]);
    assert_eq!(fast_moved_directory.as_ref(), known_moved_pairs.first());
    file_flags::clear_write_activity_after_completed_file_operation(std::slice::from_ref(
        &known_moved_pairs[0].1,
    ));
    assert!(file_flags::covers_completed_write(&moved.join("file.jpg")));
    assert!(matches!(
        receiver.try_recv().unwrap(),
        FileOperationResult::CopyCompleted { dest_folder, copied_dests, .. }
            if dest_folder == target && copied_dests.is_empty()
    ));
    let FileOperationResult::UndoRecorded(UndoEntry::Move {
        items,
        left_behind: 0,
    }) = receiver.try_recv().unwrap()
    else {
        panic!("Missing move identity");
    };
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].from, original);
    assert_eq!(items[0].to, moved);
    assert_eq!(items[0].identity, item_identity(&moved).unwrap());
    super::super::super::undo_moves::handle_undo_move(items, &sender);
    assert_eq!(fs::read(source.join("file.jpg")).unwrap(), b"image");
    assert!(!moved.exists());
}
