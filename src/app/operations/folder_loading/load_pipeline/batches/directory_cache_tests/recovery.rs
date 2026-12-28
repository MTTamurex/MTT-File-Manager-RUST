use super::{
    assert_end, directory_path, entry, fast_paths, job, load, subscribe, tier3_fallback, Batches,
};
use crate::app::state::FolderLoadErrorKind;
use crate::infrastructure::directory_index::DirectoryIndex;
use crate::infrastructure::onedrive::IoTimeoutResult;
use std::io::ErrorKind;
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc};
use windows::Win32::Foundation::ERROR_READ_FAULT;

#[test]
fn recursive_cleanup_failure_blocks_clean_child_until_disk_scan_recovers() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("parent");
    let child = root.join("child");
    std::fs::create_dir_all(&child).unwrap();
    std::fs::write(child.join("current.txt"), b"data").unwrap();
    let db = temp.path().join("index.db");
    let index = Arc::new(DirectoryIndex::open(&db).unwrap());
    let (mut job, receiver) = job(false);
    job.directory_index_opt = Some(index.clone());
    job.current_path = child.to_string_lossy().into_owned();
    subscribe(&mut job);
    let initial = load(&job);
    let mut previous = Batches::disk(&initial, Some(1));
    let mut stale = entry(42);
    stale.path = child.join(&stale.name);
    assert!(previous.push(stale));
    previous.finish();
    assert_eq!(receiver.try_recv().unwrap().1[0].size, 42);
    assert_end(&receiver);
    assert!(initial.can_reuse_listing());

    // Abort the second DELETE synchronously. The old rows survive rollback,
    // and the ancestor stays blocked even after the fault is removed.
    let control = rusqlite::Connection::open(&db).unwrap();
    control
        .execute_batch(
            "CREATE TRIGGER reject_cleanup BEFORE DELETE ON directory_index
             BEGIN SELECT RAISE(ABORT, 'test failure'); END;",
        )
        .unwrap();
    assert!(index.invalidate_recursive(&root).is_err());
    control
        .execute_batch("DROP TRIGGER reject_cleanup")
        .unwrap();
    assert_eq!(index.stats(), Some((1, 1)));
    assert!(index.requires_rescan(&child));
    assert!(!initial.can_reuse_listing());
    assert_eq!(job.directory_dirty_registry.version(&child), None);
    assert_eq!(job.directory_cache.get(&child).unwrap()[0].size, 42);

    let scan = load(&job);
    let mut reliable = !scan.can_reuse_listing();
    assert!(reliable);
    assert!(scan.read_index().is_none());
    assert!(!fast_paths::try_handle_fast_paths(&scan, &mut reliable));
    assert!(receiver.try_recv().is_err());
    tier3_fallback::run_tier3_fallback(&scan, false);
    let (_, files) = receiver.try_recv().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].name, "current.txt");
    assert_end(&receiver);
    assert!(!index.requires_rescan(&child));
    let recovered = load(&job);
    reliable = !recovered.can_reuse_listing();
    assert!(!reliable);
    assert_eq!(recovered.read_index().unwrap().1[0].name, "current.txt");
    assert!(fast_paths::try_handle_fast_paths(&recovered, &mut reliable));
    assert_eq!(receiver.try_recv().unwrap().1[0].name, "current.txt");
    assert_end(&receiver);
}

#[test]
fn win32_read_error_rejects_partial_listing_and_reports_failure() {
    let (mut job, receiver) = job(true);
    let (failures, errors) = mpsc::channel();
    job.folder_load_failure_sender = failures;
    let path = directory_path(&job.current_path);
    job.directory_dirty_registry.mark_dirty(&path);
    subscribe(&mut job);
    job.directory_cache.put(path.clone(), vec![entry(42)]);
    let scan = load(&job);
    let mut batches = Batches::disk(&scan, None);
    assert!(batches.send(vec![entry(1)]));
    assert!(batches.push(entry(2)));
    tier3_fallback::finish_win32(
        &scan,
        batches,
        windows::core::Error::from_hresult(ERROR_READ_FAULT.to_hresult()),
    );
    let (generation, error) = errors.try_recv().unwrap();
    assert_eq!(generation, job.my_gen);
    assert_eq!(error.path, path);
    assert_eq!(error.kind, FolderLoadErrorKind::Other);
    assert_eq!(receiver.try_recv().unwrap().1[0].size, 1);
    assert!(receiver.try_recv().is_err());
    assert_eq!(
        job.directory_dirty_registry.version(&path),
        job.observation.version()
    );
    assert_eq!(job.directory_cache.get(&path).unwrap()[0].size, 42);
    assert_eq!(job.directory_index_opt.unwrap().stats(), Some((0, 0)));
}

#[test]
fn cloud_failures_keep_the_previous_listing_and_dirty_version_until_a_clean_end() {
    let (mut job, receiver) = job(true);
    let (failures, errors) = mpsc::channel();
    job.folder_load_failure_sender = failures;
    let path = directory_path(&job.current_path);
    let version = job.directory_dirty_registry.mark_dirty(&path);
    subscribe(&mut job);
    job.directory_cache.put(path.clone(), vec![entry(42)]);
    let mut scan = load(&job);
    scan.view.cloud = true;
    let index = job.directory_index_opt.as_ref().unwrap();
    for (result, expected) in [
        (IoTimeoutResult::Timeout, FolderLoadErrorKind::Other),
        (
            IoTimeoutResult::Err(ErrorKind::Other),
            FolderLoadErrorKind::Other,
        ),
        (
            IoTimeoutResult::Err(ErrorKind::NotFound),
            FolderLoadErrorKind::NotFound,
        ),
        (
            IoTimeoutResult::Err(ErrorKind::PermissionDenied),
            FolderLoadErrorKind::AccessDenied,
        ),
    ] {
        tier3_fallback::finish_onedrive(&scan, result);
        let (generation, failure) = errors.try_recv().unwrap();
        assert_eq!(generation, job.my_gen);
        assert_eq!(failure.path, path);
        assert_eq!(failure.kind, expected);
        assert!(failure.grant_target.is_none());
        assert!(receiver.try_recv().is_err());
        assert_eq!(job.directory_dirty_registry.version(&path), Some(version));
        assert_eq!(job.directory_cache.get(&path).unwrap()[0].size, 42);
        assert_eq!(index.stats(), Some((0, 0)));
    }

    tier3_fallback::finish_onedrive(&scan, IoTimeoutResult::Ok(vec![]));
    assert_end(&receiver);
    assert!(!job.directory_dirty_registry.is_dirty(&path));
    assert!(job.directory_cache.get(&path).unwrap().is_empty());
    assert_eq!(index.stats(), Some((1, 0)));

    job.gen_clone.store(2, Ordering::Relaxed);
    tier3_fallback::finish_onedrive(&scan, IoTimeoutResult::Timeout);
    assert!(errors.try_recv().is_err());
    assert!(receiver.try_recv().is_err());
}

#[test]
fn failed_index_write_does_not_acknowledge_the_dirty_version() {
    let (mut job, receiver) = job(true);
    let path = directory_path(&job.current_path);
    job.directory_dirty_registry.mark_dirty(&path);
    subscribe(&mut job);
    let scan = load(&job);
    let mut batches = Batches::disk(&scan, Some(2));
    // Duplicate names violate the unique constraint inside the transaction.
    assert!(batches.send(vec![entry(1), entry(1)]));
    batches.finish();
    assert_eq!(receiver.try_recv().unwrap().1.len(), 2);
    assert_end(&receiver);
    assert_eq!(
        job.directory_dirty_registry.version(&path),
        job.observation.version()
    );
    assert!(job.directory_cache.get(&path).is_none());
    assert!(job
        .directory_index_opt
        .unwrap()
        .get_directory(&path)
        .is_none());
}
