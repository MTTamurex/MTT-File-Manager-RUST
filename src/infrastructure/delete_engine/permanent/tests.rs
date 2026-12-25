use super::*;
use crate::infrastructure::copy_engine::CopyRuntime;
use std::fs::{self, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::sync::atomic::Ordering;
use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

#[test]
fn removes_nested_synthetic_files_and_folders_without_an_enumeration_pass() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    fs::create_dir_all(source.join("nested/empty")).unwrap();
    fs::write(source.join("file.txt"), b"synthetic").unwrap();
    fs::write(source.join("nested/image.jpg"), b"synthetic").unwrap();
    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(vec![source.clone()], true);
    delete(&source, &job.operation).unwrap();
    assert!(!source.exists());
    assert_eq!(
        job.operation
            .deletion
            .as_ref()
            .unwrap()
            .removed
            .load(Ordering::Relaxed),
        5
    );
    assert_eq!(
        job.operation
            .deletion
            .as_ref()
            .unwrap()
            .failures
            .load(Ordering::Relaxed),
        0
    );
    temp.close().unwrap();
}

#[test]
fn cancellation_leaves_remaining_items_and_does_not_restore_previous_deletions() {
    let temp = tempfile::tempdir().unwrap();
    let first = temp.path().join("first.txt");
    let second = temp.path().join("second.txt");
    fs::write(&first, b"synthetic").unwrap();
    fs::write(&second, b"synthetic").unwrap();
    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(vec![first.clone(), second.clone()], true);
    delete(&first, &job.operation).unwrap();
    job.operation.progress.cancel();
    assert_eq!(
        delete(&second, &job.operation).unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
    assert!(!first.exists());
    assert!(second.exists());
    temp.close().unwrap();
}

#[test]
fn locked_file_reports_failure_and_preserves_its_parent() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    fs::create_dir(&source).unwrap();
    let path = source.join("file.txt");
    fs::write(&path, b"synthetic").unwrap();
    let lock = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(&path)
        .unwrap();
    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(vec![source.clone()], true);
    assert!(delete(&source, &job.operation).is_err());
    assert!(path.exists());
    assert!(
        job.operation
            .deletion
            .as_ref()
            .unwrap()
            .failures
            .load(Ordering::Relaxed)
            > 0
    );
    drop(lock);
    temp.close().unwrap();
}

#[test]
fn nested_junction_is_removed_without_touching_its_target() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    let target = temp.path().join("target");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&target).unwrap();
    let protected = target.join("file.txt");
    fs::write(&protected, b"synthetic protected data").unwrap();
    let junction = source.join("junction");
    let result = std::process::Command::new("cmd.exe")
        .args(["/C", "mklink", "/J"])
        .arg(&junction)
        .arg(&target)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "Could not create synthetic junction"
    );
    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(vec![source.clone()], true);
    delete(&source, &job.operation).unwrap();
    assert!(!source.exists());
    assert_eq!(fs::read(&protected).unwrap(), b"synthetic protected data");
    temp.close().unwrap();
}

#[test]
fn only_a_failed_listing_pin_can_retry_with_traversal() {
    use windows::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION, ERROR_UNEXP_NET_ERR,
    };

    for code in [ERROR_ACCESS_DENIED, ERROR_UNEXP_NET_ERR] {
        let error = io::Error::from_raw_os_error(code.0 as i32);
        assert!(retry_with_traverse(FILE_LIST_DIRECTORY, &error));
        assert!(!retry_with_traverse(FILE_TRAVERSE, &error));
    }
    let busy = io::Error::from_raw_os_error(ERROR_SHARING_VIOLATION.0 as i32);
    assert!(!retry_with_traverse(FILE_LIST_DIRECTORY, &busy));
    let missing = io::ErrorKind::NotFound.into();
    assert!(!retry_with_traverse(FILE_LIST_DIRECTORY, &missing));
}

#[test]
fn reparse_ancestor_is_refused_before_removing_children() {
    let temp = tempfile::tempdir().unwrap();
    let target = temp.path().join("target");
    fs::create_dir(&target).unwrap();
    let protected = target.join("file.txt");
    fs::write(&protected, b"synthetic protected data").unwrap();
    let junction = temp.path().join("junction");
    let result = std::process::Command::new("cmd.exe")
        .args(["/C", "mklink", "/J"])
        .arg(&junction)
        .arg(&target)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "Could not create synthetic junction"
    );
    let path = junction.join("file.txt");
    assert_eq!(
        pin_read_ancestors(&junction).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(vec![path.clone()], true);
    assert_eq!(
        delete(&path, &job.operation).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(fs::read(&protected).unwrap(), b"synthetic protected data");
    fs::remove_dir(&junction).unwrap();
    temp.close().unwrap();
}

#[test]
fn cancellation_inside_a_tree_reports_only_completed_removals() {
    use std::sync::{Arc, Mutex};
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    fs::create_dir(&source).unwrap();
    for index in 0..3 {
        fs::write(source.join(format!("file-{index}.txt")), b"synthetic").unwrap();
    }
    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(vec![source.clone()], true);
    let reported = Arc::new(Mutex::new(Vec::new()));
    let observer: crate::infrastructure::delete_engine::RemovalObserver = {
        let operation = job.operation.clone();
        let reported = reported.clone();
        Arc::new(move |path| {
            reported.lock().unwrap().push(path.to_path_buf());
            operation.progress.cancel();
        })
    };
    assert_eq!(
        delete_with_observer(&source, &job.operation, &observer)
            .unwrap_err()
            .kind(),
        io::ErrorKind::Interrupted
    );
    let reported = reported.lock().unwrap();
    assert_eq!(reported.len(), 1);
    assert!(!reported[0].exists());
    assert_eq!(fs::read_dir(&source).unwrap().count(), 2);
    assert_eq!(
        job.operation
            .deletion
            .as_ref()
            .unwrap()
            .removed
            .load(Ordering::Relaxed),
        1
    );
    temp.close().unwrap();
}

/// Many folders and a flat folder larger than one batch, on 8 threads.
#[test]
fn parallel_removal_reports_every_entry_and_spares_link_targets() {
    use std::sync::{Arc, Mutex};
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    let target = temp.path().join("target");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("kept.txt"), b"synthetic protected data").unwrap();
    for folder in 0..6 {
        let dir = source.join(format!("folder-{folder}")).join("deeper");
        fs::create_dir_all(&dir).unwrap();
        for file in 0..10 {
            fs::write(dir.join(format!("file-{file}.txt")), b"synthetic").unwrap();
        }
    }
    let flat = source.join("flat");
    fs::create_dir(&flat).unwrap();
    for file in 0..300 {
        fs::write(flat.join(format!("file-{file}.txt")), b"synthetic").unwrap();
    }
    let made = std::process::Command::new("cmd.exe")
        .args(["/C", "mklink", "/J"])
        .arg(flat.join("junction"))
        .arg(&target)
        .output()
        .unwrap();
    assert!(made.status.success());
    // 60 + 300 files, 1 junction, 6 + 6 + 1 folders and the source itself.
    let expected = 60 + 300 + 1 + 13 + 1;
    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(vec![source.clone()], true);
    let reported = Arc::new(Mutex::new(Vec::new()));
    let observer: crate::infrastructure::delete_engine::RemovalObserver = {
        let reported = reported.clone();
        Arc::new(move |path| reported.lock().unwrap().push(path.to_path_buf()))
    };
    benchmark::THREADS.set(Some(8));
    let result = delete_with_observer(&source, &job.operation, &observer);
    benchmark::THREADS.set(None);
    result.unwrap();
    assert!(!source.exists());
    assert_eq!(
        fs::read(target.join("kept.txt")).unwrap(),
        b"synthetic protected data"
    );
    let deletion = job.operation.deletion.as_ref().unwrap();
    assert_eq!(deletion.removed.load(Ordering::Relaxed), expected);
    assert_eq!(deletion.failures.load(Ordering::Relaxed), 0);
    assert_eq!(reported.lock().unwrap().len() as u64, expected);
}

#[test]
fn each_selected_item_gets_its_own_result_in_order() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("file.txt");
    let folder = temp.path().join("folder");
    let missing = temp.path().join("missing.txt");
    fs::write(&file, b"synthetic").unwrap();
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("inner.txt"), b"synthetic").unwrap();
    let paths = vec![file.clone(), missing.clone(), folder.clone()];
    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(paths.clone(), true);
    let results = delete_all(
        &paths,
        &job.operation,
        &(std::sync::Arc::new(|_: &Path| {})
            as crate::infrastructure::delete_engine::RemovalObserver),
    );
    assert!(results[0].is_ok());
    assert_eq!(
        results[1].as_ref().unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    assert!(results[2].is_ok());
    assert!(!file.exists() && !folder.exists());
}

#[test]
fn a_locked_file_deep_inside_keeps_only_its_own_folders() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    let busy = source.join("busy");
    let free = source.join("free");
    fs::create_dir_all(&busy).unwrap();
    fs::create_dir_all(&free).unwrap();
    for file in 0..100 {
        fs::write(free.join(format!("file-{file}.txt")), b"synthetic").unwrap();
    }
    let locked = busy.join("locked.txt");
    fs::write(&locked, b"synthetic").unwrap();
    let lock = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(&locked)
        .unwrap();
    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(vec![source.clone()], true);
    benchmark::THREADS.set(Some(4));
    let result = delete(&source, &job.operation);
    benchmark::THREADS.set(None);
    assert!(result.is_err());
    assert!(locked.exists());
    assert!(!free.exists());
    drop(lock);
}

/// Items in many folders share their ancestors' pins; a link above one item
/// refuses only the items under it.
#[test]
fn items_across_folders_are_deleted_and_a_link_above_one_refuses_only_it() {
    let temp = tempfile::tempdir().unwrap();
    let target = temp.path().join("target");
    fs::create_dir(&target).unwrap();
    let protected = target.join("file.txt");
    fs::write(&protected, b"synthetic protected data").unwrap();
    let junction = temp.path().join("junction");
    let made = std::process::Command::new("cmd.exe")
        .args(["/C", "mklink", "/J"])
        .arg(&junction)
        .arg(&target)
        .output()
        .unwrap();
    assert!(made.status.success());
    let mut paths = vec![junction.join("file.txt")];
    for folder in 0..20 {
        let dir = temp.path().join("tree").join(format!("folder-{folder}"));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("file.txt");
        fs::write(&file, b"synthetic").unwrap();
        paths.push(file);
    }
    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(paths.clone(), true);
    benchmark::THREADS.set(Some(4));
    let results = delete_all(
        &paths,
        &job.operation,
        &(std::sync::Arc::new(|_: &Path| {})
            as crate::infrastructure::delete_engine::RemovalObserver),
    );
    benchmark::THREADS.set(None);
    assert_eq!(
        results[0].as_ref().unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert!(results[1..].iter().all(Result::is_ok));
    assert!(paths[1..].iter().all(|path| !path.exists()));
    assert_eq!(fs::read(&protected).unwrap(), b"synthetic protected data");
    fs::remove_dir(&junction).unwrap();
}

#[test]
fn only_local_solid_state_drives_count_as_measured() {
    assert!(!on_local_solid_state(Path::new(r"\server\share\file.txt")));
    assert!(!on_local_solid_state(Path::new(r"\\server\share\file.txt")));
    assert!(!on_local_solid_state(Path::new("relative.txt")));
    let temp = tempfile::tempdir().unwrap();
    assert_eq!(
        on_local_solid_state(temp.path()),
        on_local_solid_state(&temp.path().canonicalize().unwrap())
    );
    if on_local_solid_state(temp.path()) {
        assert!(crate::infrastructure::io_priority::is_ssd(temp.path()));
        assert!(!crate::infrastructure::io_priority::is_virtual_drive_path(
            temp.path()
        ));
    }
}
