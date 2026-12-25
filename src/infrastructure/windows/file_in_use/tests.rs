use super::*;

fn hold(path: &Path) -> File {
    File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(path)
        .unwrap()
}

#[test]
fn identifies_an_opener_only_while_the_same_file_is_locked() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("file.tmp");
    std::fs::write(&path, b"data").unwrap();
    let holder = hold(&path);
    let users = snapshot(&path).unwrap();
    let name = program_name(std::process::id(), users.detected_at_filetime).unwrap();
    assert!(Path::new(&name).components().count() == 1);
    assert!(programs(&path, &users)
        .unwrap()
        .split(", ")
        .any(|entry| entry == name));
    assert!(program_name(std::process::id(), 0).is_none());
    drop(holder);

    let _shared_reader = File::open(&path).unwrap();
    assert!(programs(&path, &users).is_none());
    std::fs::rename(&path, root.path().join("other.tmp")).unwrap();
    std::fs::write(&path, b"data").unwrap();
    let _replacement = hold(&path);
    assert!(programs(&path, &users).is_none());
}

#[test]
fn lookup_shares_delete_on_both_the_file_and_its_parents() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let path = folder.join("file.tmp");
    std::fs::write(&path, b"data").unwrap();
    let query = open_file(&path).unwrap();
    for entry in [root.path(), &folder, &path] {
        open_for_cleanup(entry).unwrap();
    }
    // The real holder just released the lock. Even a successful diagnostic
    // probe racing another cleanup must not make that cleanup skip the file.
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for _ in 0..500 {
                still_locked(&query);
            }
        });
        for _ in 0..500 {
            open_for_cleanup(&path).unwrap();
        }
    });
    assert!(!still_locked(&query));
}

#[test]
fn an_older_lookup_releases_its_handle_before_cleanup_unlinks_the_same_file() {
    use crate::infrastructure::windows::shell_operations::delete_checked_entry;
    use std::sync::mpsc::{channel, RecvTimeoutError};
    use std::time::Duration;

    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("file.tmp");
    std::fs::write(&path, b"data").unwrap();
    let id = snapshot(&path).unwrap().identity;
    let query = sharing::Query::begin(id);
    let handle = open_file(&path).unwrap();
    let parent = item_identity_from_handle(&open_for_cleanup(root.path()).unwrap()).unwrap();
    drop(before_unlink(parent));

    let (started, start) = channel();
    let (finished, finish) = channel();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let verified = open_for_cleanup(&path).unwrap();
            started.send(()).unwrap();
            let _guard = before_unlink(id);
            delete_checked_entry(&verified, false).unwrap();
            drop(verified);
            finished.send(()).unwrap();
        });
        start.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(
            finish.recv_timeout(Duration::from_millis(50)),
            Err(RecvTimeoutError::Timeout)
        );
        drop(handle);
        drop(query);
        finish.recv_timeout(Duration::from_secs(5)).unwrap();
    });
    assert!(!path.exists());
}

#[test]
fn metadata_lookup_refuses_folders_links_and_missing_files() {
    let root = tempfile::tempdir().unwrap();
    let link = root.path().join("link");
    let target = root.path().join("folder");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("file.tmp"), b"data").unwrap();
    relative_file::test_junction(&link, &target).unwrap();
    assert!(open_file(&link.join("file.tmp")).is_none());
    assert!(open_file(&link).is_none());
    assert!(open_file(&target).is_none());
    assert!(open_file(&root.path().join("missing.tmp")).is_none());
    assert!(open_file(Path::new("relative.tmp")).is_none());
}

#[test]
fn a_burst_defers_excess_work_and_dismissed_results_are_not_retained() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let sample = snapshot(file.path()).unwrap();
    let (queue, pending) = sync_channel(MAX_QUEUED);
    let mut rows = Vec::new();
    for _ in 0..1000 {
        let users = Arc::new(CleanupFileUsers::new(
            sample.identity,
            sample.detected_at_filetime,
        ));
        enqueue(&queue, file.path(), &users);
        rows.push(users);
    }
    assert_eq!(
        rows.iter()
            .filter(|row| row.scheduled.load(Ordering::Relaxed))
            .count(),
        MAX_QUEUED
    );
    let first = pending.try_recv().unwrap();
    let last = rows.last().unwrap();
    enqueue(&queue, file.path(), last);
    assert!(last.scheduled.load(Ordering::Relaxed));
    assert_eq!(pending.try_iter().count(), MAX_QUEUED);
    enqueue(&queue, file.path(), last);
    assert!(pending.try_recv().is_err());
    drop(rows);
    assert!(first.users.upgrade().is_none());
}
