use super::super::IndexedFile;
use super::*;
use std::time::{Duration, Instant};

mod aliases;

const EVENTS: usize = 4096;

fn index() -> Arc<DirectoryIndex> {
    Arc::new(DirectoryIndex::open(Path::new(":memory:")).unwrap())
}

fn put(index: &DirectoryIndex, dir: &Path, size: u64) -> rusqlite::Result<()> {
    let file = IndexedFile {
        name: "file.txt".to_owned(),
        size,
        modified: 1,
        is_dir: false,
        created: 1,
    };
    index.put_directory(dir, &[file], 1)
}

// Control delivery of the real worker's wakeup so that the order of SQL
// operations in race tests does not depend on the thread scheduler.
fn defer_worker(index: &DirectoryIndex) -> mpsc::Receiver<Arc<DirectoryIndex>> {
    let (sender, receiver) = mpsc::sync_channel(1);
    index.invalidations.state.lock().wake = Some(sender);
    receiver
}

fn assert_miss(index: &DirectoryIndex, dir: &Path) {
    assert!(index.get_directory(dir).is_none());
    assert!(index.try_get_directory(dir).is_none());
    assert_eq!(index.file_count_hint(dir), None);
}

#[test]
fn exact_cleanup_cannot_expose_a_coalesced_spelling_again() {
    let stored = Path::new(r"C:\Data\folder_%");
    let alias = Path::new("c:/Data\\/\\folder_%///");
    let other_case = Path::new(r"C:\Data\Folder_%");
    let child = stored.join("child");
    for queued in [false, true] {
        let index = index();
        put(&index, stored, 1).unwrap();
        assert_eq!(index.get_directory(alias).unwrap().1[0].size, 1);
        assert_miss(&index, other_case);
        put(&index, other_case, 2).unwrap();
        put(&index, &child, 3).unwrap();
        if queued {
            let wake = defer_worker(&index);
            assert!(
                index.invalidate_later(vec![(alias.to_owned(), false), (stored.to_owned(), false)])
            );
            assert_eq!(index.invalidations.state.lock().queued.len(), 1);
            assert_miss(&index, stored);
            assert!(!index.requires_rescan(other_case));
            assert!(!index.requires_rescan(&child));
            wake.try_recv().unwrap().drain_invalidations();
        } else {
            index.invalidate(alias).unwrap();
        }
        assert!(!index.requires_rescan(stored));
        assert_miss(&index, stored);
        assert_miss(&index, alias);
        assert_eq!(index.get_directory(other_case).unwrap().1[0].size, 2);
        assert_eq!(index.get_directory(&child).unwrap().1[0].size, 3);
        assert_eq!(index.stats(), Some((2, 2)));
    }
}

#[test]
fn dot_and_repeated_separators_share_pending_cleanup_and_publication() {
    let normal = Path::new(r"C:\Data\Folder");
    let repeated = Path::new(r"C:\Data\\Folder");
    let dotted = Path::new(r"C:\Data\.\Folder");
    let mixed = Path::new(r"c:/Data//./.\Folder\.");
    let other_case = Path::new(r"C:\Data\folder");
    let parent_segment = Path::new(r"C:\Data\Other\..\Folder");
    let index = index();
    let wake = defer_worker(&index);
    put(&index, normal, 1).unwrap();
    put(&index, other_case, 2).unwrap();
    put(&index, parent_segment, 3).unwrap();
    assert!(index.invalidate_later(vec![(dotted.to_owned(), false)]));
    for dir in [normal, repeated, dotted, mixed] {
        assert!(index.requires_rescan(dir));
        assert_miss(&index, dir);
    }
    assert!(!index.requires_rescan(other_case));
    assert!(!index.requires_rescan(parent_segment));
    wake.try_recv().unwrap().drain_invalidations();
    assert!(!index.requires_rescan(normal));
    assert_miss(&index, normal);

    put(&index, repeated, 4).unwrap();
    assert!(index.invalidate_later(vec![(normal.to_owned(), false), (mixed.to_owned(), false)]));
    assert_eq!(index.invalidations.state.lock().queued.len(), 1);
    put(&index, mixed, 5).unwrap();
    wake.try_recv().unwrap().drain_invalidations();
    for dir in [normal, repeated, dotted, mixed] {
        assert!(!index.requires_rescan(dir));
        assert_eq!(index.get_directory(dir).unwrap().1[0].size, 5);
    }
    index.invalidate(dotted).unwrap();
    assert_miss(&index, mixed);
    assert_eq!(index.get_directory(other_case).unwrap().1[0].size, 2);
    assert_eq!(index.get_directory(parent_segment).unwrap().1[0].size, 3);
    assert_eq!(index.stats(), Some((2, 2)));
}

#[test]
fn ambiguous_legacy_spellings_are_not_served_and_a_rescan_replaces_both() {
    let db = tempfile::tempdir().unwrap();
    let file = db.path().join("index.db");
    let stored = Path::new(r"\\server\share\folder");
    let alias = Path::new("//server/share//folder/");
    {
        let index = DirectoryIndex::open(&file).unwrap();
        put(&index, stored, 1).unwrap();
        // Older versions could persist different scans of one folder.
        let conn = index.conn.lock();
        conn.execute(
            "INSERT INTO directory_index
             (dir_path, file_count, total_size, last_scan_time, scan_duration_ms)
             VALUES (?1, 1, 2, 1, 1)",
            [alias.to_str().unwrap()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO file_index
             (dir_path, file_name, file_size, modified_time, is_dir, created_time)
             VALUES (?1, 'file.txt', 2, 1, 0, 1)",
            [alias.to_str().unwrap()],
        )
        .unwrap();
    }
    let index = Arc::new(DirectoryIndex::open(&file).unwrap());
    assert_eq!(index.stats(), Some((2, 2)));
    assert_miss(&index, stored);
    assert_miss(&index, alias);
    let wake = defer_worker(&index);
    assert!(index.invalidate_later(vec![(stored.to_owned(), false)]));
    put(&index, alias, 3).unwrap();
    wake.try_recv().unwrap().drain_invalidations();
    assert_eq!(index.stats(), Some((1, 1)));
    assert_eq!(index.get_directory(stored).unwrap().1[0].size, 3);
    assert_eq!(index.try_get_directory(alias).unwrap().1[0].size, 3);
    assert_eq!(index.file_count_hint(stored), Some(1));
    let original: String = index
        .conn
        .lock()
        .query_row("SELECT dir_path FROM directory_index", [], |row| row.get(0))
        .unwrap();
    assert_eq!(original, alias.to_str().unwrap());
}

#[test]
fn a_drive_relative_path_does_not_serve_the_drive_root() {
    let index = index();
    put(&index, Path::new(r"C:\"), 1).unwrap();
    assert_miss(&index, Path::new("C:"));
    assert_eq!(index.get_directory(Path::new("c:/")).unwrap().1[0].size, 1);
}

#[test]
fn recursive_cleanup_matches_the_queue_and_preserves_case_and_literal_names() {
    let root = Path::new("C:/Data/Folder_%/");
    let alias = Path::new(r"C:\Data\.\Folder_%");
    let nested = Path::new(r"C:\Data//./Folder_%/sub\child/");
    let sibling = Path::new(r"C:\Data\FolderAB\child");
    let other_case = Path::new(r"C:\Data\folder_%\child");
    for queued in [false, true] {
        let index = index();
        for dir in [root, nested, sibling, other_case] {
            put(&index, dir, 1).unwrap();
        }
        if queued {
            let wake = defer_worker(&index);
            assert!(index.invalidate_later(vec![(alias.to_owned(), true)]));
            assert_miss(&index, root);
            assert_miss(&index, nested);
            assert!(!index.requires_rescan(other_case));
            assert!(!index.requires_rescan(sibling));
            wake.try_recv().unwrap().drain_invalidations();
        } else {
            index.invalidate_recursive(alias).unwrap();
        }
        assert_miss(&index, root);
        assert_miss(&index, nested);
        assert!(index.get_directory(sibling).is_some());
        assert!(index.get_directory(other_case).is_some());
        assert_eq!(index.stats(), Some((2, 2)));
    }
}

#[test]
fn enqueue_does_not_wait_for_the_sqlite_connection() {
    let index = index();
    let path = Path::new(r"C:\Data");
    index.put_directory(path, &[], 1).unwrap();
    let connection = index.conn.lock();
    let other = index.clone();
    let (done, finished) = mpsc::channel();
    let caller = std::thread::spawn(move || {
        let now = Instant::now();
        for _ in 0..EVENTS {
            assert!(other.invalidate_later(vec![(path.to_owned(), false)]));
        }
        let elapsed = now.elapsed();
        assert_miss(&other, path);
        done.send(elapsed).unwrap();
    });
    let result = finished.recv_timeout(Duration::from_secs(3));
    let queued = index
        .invalidations
        .state
        .try_lock_for(Duration::from_secs(1))
        .map(|state| state.queued.len());
    drop(connection);
    caller.join().unwrap();
    let elapsed = result.expect("caller blocked on SQLite");
    assert_eq!(queued, Some(1));
    eprintln!("events={EVENTS} pending=1 caller={elapsed:?}");
    index.drain_invalidations();
    assert_eq!(index.stats(), Some((0, 0)));
}

#[test]
fn delayed_cleanup_preserves_a_new_write_and_cleans_other_folders() {
    let index = index();
    let wake = defer_worker(&index);
    let src = Path::new(r"C:\Source");
    let dst = Path::new(r"C:\Destination");
    for dir in [src, dst] {
        put(&index, dir, 1).unwrap();
        assert!(index.invalidate_later(vec![(dir.to_owned(), false)]));
        assert_miss(&index, dir);
    }
    put(&index, dst, 2).unwrap();
    // The worker may already have selected dst before waiting on the mutex.
    index
        .cleanup(&path_key::key(dst.to_str().unwrap()))
        .unwrap();
    wake.try_recv().unwrap().drain_invalidations();
    assert!(wake.try_recv().is_err());
    assert_miss(&index, src);
    assert_eq!(index.get_directory(dst).unwrap().1[0].size, 2);
    assert_eq!(index.file_count_hint(dst), Some(1));
    assert_eq!(index.stats(), Some((1, 1)));
}

#[test]
fn recursive_upgrade_retires_old_descendants_before_a_new_child_write() {
    let index = index();
    let wake = defer_worker(&index);
    let root = Path::new(r"C:\Data\folder_%");
    let child = root.join("new");
    let old = root.join("old");
    let sibling = Path::new(r"C:\Data\folderAB\old");
    for path in [root, &old, &child, sibling] {
        put(&index, path, 1).unwrap();
    }
    assert!(index.invalidate_later(vec![
        (root.to_owned(), false),
        (PathBuf::from("c:/Data//./folder_%/"), true),
        (root.to_owned(), false),
    ]));
    assert_eq!(index.invalidations.state.lock().queued.len(), 1);
    assert_miss(&index, &child);
    assert_miss(&index, &old);
    assert!(index.get_directory(sibling).is_some());
    put(&index, Path::new(r"C:\Data\.\folder_%\\new"), 2).unwrap();
    wake.try_recv().unwrap().drain_invalidations();
    assert_miss(&index, root);
    assert_miss(&index, &old);
    assert_eq!(index.get_directory(&child).unwrap().1[0].size, 2);
    assert!(index.get_directory(sibling).is_some());
    assert_eq!(index.stats(), Some((2, 2)));
}

#[test]
fn failed_cleanup_and_failed_replacement_keep_old_rows_unreadable() {
    let index = index();
    let wake = defer_worker(&index);
    let path = Path::new("folder");
    put(&index, path, 1).unwrap();
    index
        .conn
        .lock()
        .pragma_update(None, "query_only", true)
        .unwrap();
    assert!(index.invalidate_later(vec![(path.to_owned(), false)]));
    wake.try_recv().unwrap().drain_invalidations();
    assert!(index.invalidations.state.lock().queued.is_empty());
    assert_eq!(index.stats(), Some((1, 1)));
    assert!(index.requires_rescan(path));
    assert_miss(&index, path);
    assert!(put(&index, path, 2).is_err());
    assert_miss(&index, path);
    index
        .conn
        .lock()
        .pragma_update(None, "query_only", false)
        .unwrap();
    put(&index, path, 3).unwrap();
    assert!(!index.requires_rescan(path));
    assert_eq!(index.try_get_directory(path).unwrap().1[0].size, 3);
}

#[test]
fn a_failed_second_delete_rolls_back_and_does_not_block_other_folders() {
    let index = index();
    let wake = defer_worker(&index);
    let left = Path::new("left");
    let right = Path::new("right");
    put(&index, left, 1).unwrap();
    put(&index, right, 2).unwrap();
    index
        .conn
        .lock()
        .execute_batch(
            "CREATE TRIGGER reject_delete BEFORE DELETE ON directory_index
         WHEN OLD.dir_path = 'left' BEGIN SELECT RAISE(ABORT, 'test failure'); END;",
        )
        .unwrap();
    assert!(index.invalidate_later(vec![(left.to_owned(), false), (right.to_owned(), false)]));
    wake.try_recv().unwrap().drain_invalidations();
    assert_eq!(index.stats(), Some((1, 1)));
    assert_miss(&index, left);
    assert_miss(&index, right);
    assert!(index.requires_rescan(left));
    assert!(!index.requires_rescan(right));
}

#[test]
fn change_during_a_query_discards_its_late_result() {
    let index = index();
    let path = Path::new("folder");
    put(&index, path, 1).unwrap();
    let result = index.read_if_current(path, true, |conn, dir| {
        let listing = DirectoryIndex::read_listing(conn, dir).unwrap();
        assert!(index.invalidate_later(vec![(path.to_owned(), false)]));
        Some(listing)
    });
    assert!(result.is_none());
}

#[test]
fn a_new_event_survives_completion_of_an_older_write() {
    let index = index();
    let wake = defer_worker(&index);
    let path = Path::new("folder");
    put(&index, path, 1).unwrap();
    let pending = &index.invalidations;
    let key = path_key::key(path.to_str().unwrap());
    let write = pending.register_write(&key);
    let conn = index.conn.lock();
    let roots = pending.begin_write(&key, write).unwrap();
    assert!(index.invalidate_later(vec![(path.to_owned(), false)]));
    pending.finish_write(&key, &roots);
    drop(conn);
    assert_miss(&index, path);
    wake.try_recv().unwrap().drain_invalidations();
    assert_eq!(index.stats(), Some((0, 0)));
}

#[test]
fn recursive_change_supersedes_writes_waiting_for_the_connection() {
    let index = index();
    let root = Path::new(r"C:\Data");
    let child = root.join("child");
    let key = path_key::key(child.to_str().unwrap());
    let old = index.invalidations.register_write(&key);
    index.invalidate_recursive(root).unwrap();
    let conn = index.conn.lock();
    assert!(index.invalidations.begin_write(&key, old).is_none());
    drop(conn);
    put(&index, &child, 2).unwrap();
    assert_eq!(index.get_directory(&child).unwrap().1[0].size, 2);
}
