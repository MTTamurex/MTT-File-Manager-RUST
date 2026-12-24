use super::*;
use crate::domain::cleanup::CleanupCategory;
use crate::infrastructure::cleanup_scan::{run_cleanup_scan, CleanupScanJob, CleanupScanMessage};
use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DAY: Duration = Duration::from_hours(24);

fn day_cutoff() -> Option<u64> {
    Some(
        (SystemTime::now() - DAY)
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    )
}

fn set_times(path: &Path, time: SystemTime) {
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .unwrap()
        .set_times(
            std::fs::FileTimes::new()
                .set_created(time)
                .set_modified(time),
        )
        .unwrap();
}

/// Go through the actual read-only scan so these tests also compare Windows
/// directory enumeration metadata with the worker's fresh stat.
pub(super) fn scan(root: &tempfile::TempDir) -> CleanupCandidate {
    let mut items = scan_all(root);
    assert_eq!(items.len(), 1);
    items.pop().unwrap()
}

pub(super) fn scan_all(root: &tempfile::TempDir) -> Vec<CleanupCandidate> {
    let (sender, receiver) = std::sync::mpsc::channel();
    run_cleanup_scan(CleanupScanJob {
        categories: vec![CleanupCategory {
            id: CleanupCategoryId::UserTemp,
            roots: vec![root.path().into()],
        }],
        cutoff_unix: None,
        cancel: Default::default(),
        progress: Default::default(),
        sender,
        generation: 1,
    });
    let CleanupScanMessage::Completed { candidates, .. } = receiver.recv().unwrap() else {
        panic!("expected completed scan");
    };
    candidates
}

pub(super) fn run_permanent(item: CleanupCandidate) -> FileOperationResult {
    run_with_open_paths(vec![item], vec![], true)
}

pub(super) fn run_with_open_paths(
    items: Vec<CleanupCandidate>,
    open_paths: Vec<PathBuf>,
    permanent: bool,
) -> FileOperationResult {
    let (sender, receiver) = std::sync::mpsc::channel();
    handle_cleanup_delete(CleanupDeleteContext {
        items,
        open_paths,
        permanent,
        cutoff_unix: None,
        label: OperationText::Key("cleanup.title"),
        hwnd: SendHwnd(windows::Win32::Foundation::HWND::default()),
        result_sender: &sender,
        runtime: &Arc::new(CopyRuntime::default()),
    });
    receiver.try_recv().unwrap()
}

#[test]
fn a_tab_open_through_a_junction_protects_the_real_folder_and_archive() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir_in(root.path()).unwrap();
    let alias = root.path().join("alias");
    make_junction(&alias, cache.path());
    let folder = cache.path().join("folder");
    std::fs::create_dir_all(folder.join("nested")).unwrap();
    let file = temp_file(&folder, "file.tmp");
    let other = tempfile::tempdir_in(root.path()).unwrap();
    let archive = temp_file(other.path(), "archive.zip");
    let link = root.path().join("other");
    make_junction(&link, other.path());
    let literal_tilde = root.path().join("~");
    make_junction(&literal_tilde, cache.path());
    for (dir, open) in [
        (&cache, alias.join(r"folder\nested")),
        (&cache, alias.join(r"other\..\folder\nested")),
        (&cache, literal_tilde.join(r"folder\nested")),
        (&other, link.join(r"archive.zip\virtual\child")),
    ] {
        let reviewed = scan(dir);
        let protected =
            resolved_open_paths(std::slice::from_ref(&open), Some(&reviewed), &|| false);
        assert!(protected.contains(&reviewed.path));
        assert!(!protected.contains(&root.path().join("sibling")));
        for permanent in [false, true] {
            let result = run_with_open_paths(vec![reviewed.clone()], vec![open.clone()], permanent);
            let FileOperationResult::CleanupDeleteCompleted {
                failed,
                deleted_paths,
                freed_bytes,
                ..
            } = result
            else {
                panic!("expected a cleanup result");
            };
            assert_eq!(failed, [(reviewed.path.clone(), "open_panel".into())]);
            assert!(deleted_paths.is_empty());
            assert_eq!(freed_bytes, 0);
        }
    }
    assert_eq!(std::fs::read(file).unwrap(), b"data");
    assert_eq!(std::fs::read(archive).unwrap(), b"data");
}

#[test]
fn permanent_cleanup_only_removes_the_reviewed_page_from_a_temporary_fixture() {
    let root = tempfile::tempdir().unwrap();
    let page = temp_file(root.path(), "page.html");
    let reviewed = scan(&root);
    assert_eq!(reviewed.path, page);
    let assets = root.path().join("page_files");
    std::fs::create_dir(&assets).unwrap();
    let retained = temp_file(&assets, "image.png");

    let FileOperationResult::CleanupDeleteCompleted {
        failed,
        deleted_paths,
        freed_bytes,
        ..
    } = run_permanent(reviewed)
    else {
        panic!("expected a cleanup result");
    };
    assert!(failed.is_empty());
    assert_eq!(deleted_paths, vec![page.clone()]);
    assert_eq!(freed_bytes, 4);
    assert!(!page.exists());
    assert_eq!(std::fs::read(retained).unwrap(), b"data");
}

#[test]
fn folder_with_recent_nested_file_is_rejected() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("folder");
    let nested = folder.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    let past = SystemTime::now() - 2 * DAY;
    set_times(&temp_file(&folder, "old.txt"), past);
    temp_file(&nested, "fresh.txt");
    set_times(&nested, past);
    set_times(&folder, past);
    let item = scan(&directory);
    assert!(matches!(
        evaluate_candidate(&folder, &item, day_cutoff(), false, &|| false),
        Err(Rejection::Stale("content_unverified"))
    ));
    assert_eq!(item.size, 8);
    assert!(evaluate_candidate(&folder, &item, None, false, &|| false).is_ok());
}

#[test]
fn old_folder_with_old_content_is_ready() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let past = SystemTime::now() - 2 * DAY;
    set_times(&temp_file(&folder, "old.txt"), past);
    set_times(&folder, past);
    let item = scan(&directory);
    assert_eq!(item.size, 4);
    assert!(evaluate_candidate(&folder, &item, day_cutoff(), true, &|| false).is_ok());
}

#[test]
fn old_item_older_than_cutoff_is_ready() {
    let directory = tempfile::tempdir().unwrap();
    let path = temp_file(directory.path(), "item.txt");
    set_times(&path, SystemTime::now() - 2 * DAY);
    let item = scan(&directory);
    assert!(evaluate_candidate(&path, &item, day_cutoff(), true, &|| false).is_ok());
}

#[test]
fn item_modified_after_cutoff_is_stale() {
    let directory = tempfile::tempdir().unwrap();
    let path = temp_file(directory.path(), "fresh.txt");
    let item = scan(&directory);
    assert!(matches!(
        evaluate_candidate(&path, &item, day_cutoff(), true, &|| false),
        Err(Rejection::Stale("modified_since_scan"))
    ));
    assert!(evaluate_candidate(&path, &item, None, true, &|| false).is_ok());
}

#[test]
fn any_age_rejects_a_resized_file_even_if_times_are_restored() {
    let directory = tempfile::tempdir().unwrap();
    let path = temp_file(directory.path(), "file.tmp");
    let time = SystemTime::now() - 2 * DAY;
    set_times(&path, time);
    let item = scan(&directory);
    std::fs::write(&path, b"more data").unwrap();
    set_times(&path, time);
    assert!(matches!(
        evaluate_candidate(&path, &item, None, true, &|| false),
        Err(Rejection::Stale("modified_since_scan"))
    ));
}

#[test]
fn same_size_replacement_with_matching_times_invalidates_the_review() {
    for nested in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir_in(root.path()).unwrap();
        let folder = cache.path().join("folder");
        let parent = if nested {
            std::fs::create_dir(&folder).unwrap();
            folder.as_path()
        } else {
            cache.path()
        };
        let file = temp_file(parent, "file.tmp");
        let time = SystemTime::now() - 2 * DAY;
        set_times(&file, time);
        set_times(parent, time);
        let reviewed = scan(&cache);
        std::fs::rename(&file, root.path().join("original.tmp")).unwrap();
        std::fs::write(&file, b"next").unwrap();
        set_times(&file, time);
        set_times(parent, time);
        let current = scan(&cache);
        assert_eq!(current.size, reviewed.size);
        assert_eq!(current.modified_unix, reviewed.modified_unix);
        for cutoff in [None, day_cutoff()] {
            for permanent in [false, true] {
                assert!(matches!(
                    evaluate_candidate(&reviewed.path, &reviewed, cutoff, permanent, &|| false),
                    Err(Rejection::Stale("modified_since_scan"))
                ));
            }
        }
    }
}

#[test]
fn a_lock_taken_after_review_prevents_deleting_a_file_or_its_parent() {
    for nested in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("folder");
        let parent = if nested {
            std::fs::create_dir(&folder).unwrap();
            folder.as_path()
        } else {
            root.path()
        };
        let file = temp_file(parent, "file.tmp");
        let reviewed = scan(&root);
        let holder = std::fs::File::options()
            .read(true)
            .share_mode(1)
            .open(&file)
            .unwrap();
        assert!(matches!(
            evaluate_candidate(&reviewed.path, &reviewed, None, true, &|| false),
            Err(Rejection::Stale("in_use"))
        ));
        drop(holder);
        assert!(evaluate_candidate(&reviewed.path, &reviewed, None, true, &|| false).is_ok());
    }
}

#[test]
fn any_age_rejects_a_junction_added_inside_a_reviewed_folder() {
    let directory = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    let folder = directory.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let item = scan(&directory);
    make_junction(&folder.join("link"), target.path());
    assert!(matches!(
        evaluate_candidate(&folder, &item, None, true, &|| false),
        Err(Rejection::Stale("content_unverified"))
    ));
}

#[test]
fn redirected_root_is_skipped_even_when_the_reviewed_file_is_unchanged() {
    let directory = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir_in(directory.path()).unwrap();
    let file = temp_file(cache.path(), "file.tmp");
    let item = scan(&cache);
    let moved = directory.path().join("moved");
    std::fs::rename(cache.path(), &moved).unwrap();
    make_junction(cache.path(), &moved);

    let FileOperationResult::CleanupDeleteCompleted {
        failed,
        deleted_paths,
        freed_bytes,
        ..
    } = run_permanent(item)
    else {
        panic!("expected a cleanup result");
    };
    assert_eq!(failed, vec![(file, "reparse_point".to_string())]);
    assert!(deleted_paths.is_empty());
    assert_eq!(freed_bytes, 0);
    assert!(moved.join("file.tmp").is_file());
}

#[test]
fn validated_parent_stays_in_place_until_the_worker_is_done() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir_in(root.path()).unwrap();
    let moved = root.path().join("moved");
    temp_file(cache.path(), "file.tmp");
    let item = scan(&cache);
    let mut pins = FolderPins::new();
    let safe_path = validated_path(&item, &mut pins).unwrap().unwrap();
    assert!(safe_path.is_file());
    assert!(std::fs::rename(cache.path(), &moved).is_err());
    drop(pins);
    std::fs::rename(cache.path(), &moved).unwrap();
    assert_eq!(validated_path(&item, &mut FolderPins::new()), Ok(None));
}

#[test]
fn any_age_rejects_same_size_edits_within_one_second() {
    let directory = tempfile::tempdir().unwrap();
    let path = temp_file(directory.path(), "fresh.txt");
    let time = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    set_times(&path, time);
    let reviewed = scan(&directory);
    set_times(&path, time + Duration::from_millis(50));
    assert_eq!(reviewed.modified_unix, scan(&directory).modified_unix);
    assert!(matches!(
        evaluate_candidate(&path, &reviewed, None, true, &|| false),
        Err(Rejection::Stale("modified_since_scan"))
    ));
}

#[test]
fn any_age_rejects_nested_changes_even_when_folder_size_and_newest_time_match() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("folder");
    let nested = folder.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    let path = temp_file(&nested, "file.txt");
    set_times(&path, SystemTime::now() - 3 * DAY);
    let reviewed = scan(&directory);
    set_times(&path, SystemTime::now() - 2 * DAY);
    let current = scan(&directory);
    assert_eq!(current.size, reviewed.size);
    assert_eq!(current.modified_unix, reviewed.modified_unix);
    for cutoff in [None, day_cutoff()] {
        assert!(matches!(
            evaluate_candidate(&folder, &reviewed, cutoff, true, &|| false),
            Err(Rejection::Stale(_))
        ));
    }
}

#[test]
fn cancel_during_folder_revalidation_is_reported_as_cancelled() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let file = temp_file(&folder, "file.txt");
    let item = scan(&directory);
    let checks = std::cell::Cell::new(0);
    let cancel_at_child = || {
        checks.set(checks.get() + 1);
        checks.get() > 1
    };
    assert!(matches!(
        evaluate_candidate(&folder, &item, None, true, &cancel_at_child),
        Err(Rejection::Cancelled)
    ));
    assert!(matches!(
        evaluate_candidate(&file, &unverified_item(&file, 4), None, true, &|| true),
        Err(Rejection::Cancelled)
    ));
}
