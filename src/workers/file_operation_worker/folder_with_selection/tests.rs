use super::*;
use std::fs;
use std::os::windows::fs::OpenOptionsExt;
use std::sync::atomic::Ordering;
use windows::Win32::Foundation::HWND;

fn run(paths: &[PathBuf], name: &str) -> (Result<(), String>, Vec<FileOperationResult>) {
    run_with_engine(paths, name, true)
}

fn run_with_engine(
    paths: &[PathBuf],
    name: &str,
    native: bool,
) -> (Result<(), String>, Vec<FileOperationResult>) {
    let runtime = Arc::new(CopyRuntime::default());
    runtime.enabled.store(native, Ordering::Relaxed);
    let (sender, events) = mpsc::channel();
    let (reply, result) = mpsc::channel();
    let (archive, archive_events) = mpsc::channel();
    assert!(matches!(
        handle(
            paths.to_vec(),
            name,
            SendHwnd(HWND::default()),
            reply,
            &sender,
            &archive,
            &runtime
        ),
        CompletionBehavior::SendFinishedNoRefresh
    ));
    assert!(archive_events.try_recv().is_err());
    (result.recv().unwrap(), events.try_iter().collect())
}

fn undo(events: Vec<FileOperationResult>) -> Vec<FileOperationResult> {
    let mut entries = events.into_iter().filter_map(|event| match event {
        FileOperationResult::UndoRecorded(entry) => Some(entry),
        _ => None,
    });
    let Some(UndoEntry::FolderWithSelection {
        path,
        identity,
        items,
        left_behind: 0,
    }) = entries.next()
    else {
        panic!("expected a single reversible create and move");
    };
    assert!(entries.next().is_none());
    let (sender, receiver) = mpsc::channel();
    undo_move(items, Some((path, identity)), &sender);
    receiver.try_iter().collect()
}

#[test]
fn one_undo_restores_files_and_folders_and_removes_only_the_empty_destination() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("file.txt");
    let folder = root.path().join("subfolder");
    let other = root.path().join("other.txt");
    fs::write(&file, b"selected").unwrap();
    fs::write(&other, b"unselected").unwrap();
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("inner.txt"), b"inner").unwrap();

    let (result, events) = run(&[file.clone(), folder.clone()], "Seleção");
    result.unwrap();
    let destination = root.path().join("Seleção");
    assert!(!file.exists() && !folder.exists());
    assert_eq!(fs::read(destination.join("file.txt")).unwrap(), b"selected");
    assert_eq!(
        fs::read(destination.join("subfolder/inner.txt")).unwrap(),
        b"inner"
    );
    assert_eq!(fs::read(&other).unwrap(), b"unselected");
    assert!(events.iter().any(|event| matches!(
        event, FileOperationResult::MoveBatchCompleted {
            dest_folder, clipboard_paste_token: None, known_moved_pairs, ..
        } if dest_folder == &destination && !known_moved_pairs.is_empty()
    )));

    let events = undo(events);
    assert!(!destination.exists());
    assert_eq!(fs::read(file).unwrap(), b"selected");
    assert_eq!(fs::read(folder.join("inner.txt")).unwrap(), b"inner");
    assert!(!events
        .iter()
        .any(|event| matches!(event, FileOperationResult::OperationFailed { .. })));
}

#[test]
fn windows_mover_also_records_a_single_undo_for_the_selection() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("file.txt");
    fs::write(&file, b"original").unwrap();
    let (result, events) = run_with_engine(std::slice::from_ref(&file), "folder", false);
    result.unwrap();
    let folder = root.path().join("folder");
    assert_eq!(fs::read(folder.join("file.txt")).unwrap(), b"original");
    undo(events);
    assert_eq!(fs::read(&file).unwrap(), b"original");
    assert!(!folder.exists());
}

#[test]
fn occupied_file_or_folder_is_never_reused_or_suffixed() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("file.txt");
    let folder = root.path().join("folder");
    fs::write(&file, b"file").unwrap();
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("other.txt"), b"other").unwrap();
    for name in ["file.txt", "folder"] {
        let (result, events) = run(std::slice::from_ref(&file), name);
        assert_eq!(result.unwrap_err(), t!("operations.folder_name_taken"));
        assert!(events.is_empty());
        assert_eq!(fs::read(&file).unwrap(), b"file");
        assert_eq!(fs::read(folder.join("other.txt")).unwrap(), b"other");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
    }
}

#[test]
fn destination_cannot_be_swapped_during_the_move_or_redirected_to_an_existing_folder() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("file.txt");
    fs::write(&file, b"original").unwrap();
    let (folder, pin) = create(std::slice::from_ref(&file), "folder").unwrap();
    let other = root.path().join("other");
    assert!(fs::rename(&folder, &other).is_err());
    drop(pin);
    fs::rename(&folder, &other).unwrap();
    crate::infrastructure::windows::relative_file::test_junction(&folder, &other).unwrap();
    let (result, events) = run(std::slice::from_ref(&file), "folder");
    assert_eq!(result.unwrap_err(), t!("operations.folder_name_taken"));
    assert!(events.is_empty());
    assert_eq!(fs::read(file).unwrap(), b"original");
    assert_eq!(fs::read_dir(other).unwrap().count(), 0);
}

#[test]
fn invalid_name_missing_source_and_mixed_parents_fail_before_creation() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("file.txt");
    let folder = root.path().join("subfolder");
    fs::write(&file, b"file").unwrap();
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("other.txt"), b"other").unwrap();
    for (paths, name) in [
        (vec![file.clone()], "subfolder/new"),
        (vec![file.clone()], "CON"),
        (vec![file.clone(), root.path().join("missing.txt")], "new"),
        (vec![file.clone(), folder.join("other.txt")], "new"),
        (vec![PathBuf::from("shell:RecycleBinFolder")], "new"),
        (vec![], "new"),
    ] {
        let (result, events) = run(&paths, name);
        assert!(result.is_err() && events.is_empty());
        assert_eq!(fs::read(&file).unwrap(), b"file");
        assert_eq!(fs::read(folder.join("other.txt")).unwrap(), b"other");
        assert!(!root.path().join("new").exists());
        assert!(!folder.join("new").exists());
    }
}

#[test]
fn partial_move_preserves_locked_items_and_undo_keeps_unrelated_contents() {
    let root = tempfile::tempdir().unwrap();
    let locked = root.path().join("locked.txt");
    let other = root.path().join("other.txt");
    fs::write(&locked, b"locked").unwrap();
    fs::write(&other, b"other").unwrap();
    let _lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&locked)
        .unwrap();
    let (result, events) = run(&[other.clone(), locked.clone()], "folder");
    result.unwrap();
    let folder = root.path().join("folder");
    assert!(locked.exists());
    assert_eq!(fs::read(folder.join("other.txt")).unwrap(), b"other");
    fs::write(folder.join("later.txt"), b"later").unwrap();
    let events = undo(events);
    assert_eq!(fs::read(&other).unwrap(), b"other");
    assert_eq!(fs::read(folder.join("later.txt")).unwrap(), b"later");
    assert!(events
        .iter()
        .any(|event| matches!(event, FileOperationResult::OperationFailed { .. })));
}

#[test]
fn no_completed_moves_leave_no_empty_folder_or_undo_entry() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("file.txt");
    fs::write(&file, b"file").unwrap();
    let _lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&file)
        .unwrap();
    let (result, events) = run(std::slice::from_ref(&file), "folder");
    result.unwrap();
    assert!(file.exists());
    assert!(!root.path().join("folder").exists());
    assert!(!events
        .iter()
        .any(|event| matches!(event, FileOperationResult::UndoRecorded(_))));
}

#[test]
fn undo_keeps_a_replacement_folder_and_the_items_in_the_renamed_folder() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("file.txt");
    fs::write(&file, b"original").unwrap();
    let (result, events) = run(std::slice::from_ref(&file), "folder");
    result.unwrap();
    let folder = root.path().join("folder");
    let renamed = root.path().join("renamed");
    fs::rename(&folder, &renamed).unwrap();
    fs::create_dir(&folder).unwrap();

    let events = undo(events);
    assert!(folder.is_dir());
    assert_eq!(fs::read(renamed.join("file.txt")).unwrap(), b"original");
    assert!(!file.exists());
    assert!(!events
        .iter()
        .any(|event| matches!(event, FileOperationResult::DeleteCompleted { .. })));
}

#[test]
fn undo_does_not_overwrite_a_new_file_at_the_original_path() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("file.txt");
    fs::write(&file, b"original").unwrap();
    let (result, events) = run(std::slice::from_ref(&file), "folder");
    result.unwrap();
    fs::write(&file, b"new").unwrap();
    undo(events);
    assert_eq!(fs::read(file).unwrap(), b"new");
    assert_eq!(
        fs::read(root.path().join("folder/file.txt")).unwrap(),
        b"original"
    );
}
