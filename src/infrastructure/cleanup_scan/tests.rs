use super::*;
use crate::domain::cleanup::{CleanupCategoryId, CleanupScanProgress};
use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod benchmark;
mod expanded;
mod progress;

const HOUR: u64 = 3600;

/// Age cutoff matching a 24 h filter.
fn day_cutoff() -> u64 {
    now_unix() - 24 * HOUR
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Also works on folders so their own activity can be tested separately.
fn backdate_file(path: &Path, hours_ago: u64) {
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let past = SystemTime::now() - Duration::from_secs(hours_ago * HOUR);
    let file = std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .expect("open for backdating");
    file.set_times(
        std::fs::FileTimes::new()
            .set_modified(past)
            .set_created(past),
    )
    .expect("set file times");
}

fn make_job(
    cutoff: Option<u64>,
    cancel: Arc<AtomicBool>,
    categories: Vec<CleanupCategory>,
) -> CleanupScanJob {
    // The scan itself never uses the sender; only run_cleanup_scan does.
    let (sender, _receiver) = channel();
    CleanupScanJob {
        categories,
        cutoff_unix: cutoff,
        cancel,
        progress: Arc::new(std::sync::Mutex::new(CleanupScanProgress::default())),
        sender,
        generation: 0,
    }
}

fn category_for(root: PathBuf) -> CleanupCategory {
    CleanupCategory {
        id: CleanupCategoryId::UserTemp,
        roots: vec![root],
    }
}

fn cancel_flag() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

#[test]
fn empty_category_list_yields_no_candidates() {
    let job = make_job(None, cancel_flag(), Vec::new());
    let candidates = scan_all(&job).expect("scan should not fail").candidates;
    assert!(candidates.is_empty());
}

#[test]
fn cutoff_zero_rejects_every_item() {
    let temp = tempfile::tempdir().expect("tempdir");
    std::fs::write(temp.path().join("file.txt"), b"data").expect("write");

    let job = make_job(
        Some(0),
        cancel_flag(),
        vec![category_for(temp.path().to_path_buf())],
    );
    let candidates = scan_all(&job).expect("scan should not fail").candidates;
    assert!(
        candidates.is_empty(),
        "cutoff 0 means every mtime is too new"
    );
}

#[test]
fn only_old_files_qualify_with_age_cutoff() {
    let temp = tempfile::tempdir().expect("tempdir");
    let old_file = temp.path().join("old.txt");
    std::fs::write(&old_file, b"old").expect("write");
    backdate_file(&old_file, 48);
    std::fs::write(temp.path().join("fresh.txt"), b"fresh").expect("write");

    let job = make_job(
        Some(day_cutoff()),
        cancel_flag(),
        vec![category_for(temp.path().to_path_buf())],
    );
    let candidates = scan_all(&job).expect("scan should not fail").candidates;

    assert_eq!(candidates.len(), 1, "only the backdated file qualifies");
    assert_eq!(candidates[0].path.file_name().unwrap(), "old.txt");
    assert_eq!(candidates[0].size, 3);
}

#[test]
fn freshly_created_file_with_old_mtime_is_not_candidate() {
    let temp = tempfile::tempdir().expect("tempdir");
    let extracted = temp.path().join("extracted.dll");
    std::fs::write(&extracted, b"x").expect("write");
    // Extraction keeps the archived modified time; only creation is recent.
    let past = SystemTime::now() - Duration::from_secs(48 * HOUR);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&extracted)
        .expect("open")
        .set_modified(past)
        .expect("set_modified");

    let job = make_job(
        Some(day_cutoff()),
        cancel_flag(),
        vec![category_for(temp.path().to_path_buf())],
    );
    let candidates = scan_all(&job).expect("scan should not fail").candidates;
    assert!(
        candidates.is_empty(),
        "a just-created file must not look old"
    );
}

#[test]
fn folder_with_fresh_mtime_is_not_candidate() {
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path().join("old_content_folder");
    std::fs::create_dir(&dir).expect("mkdir");
    let inner = dir.join("inner.bin");
    std::fs::write(&inner, b"old").expect("write");
    backdate_file(&inner, 48);

    // Conservative rule: the folder's own mtime (just created = now)
    // must also be older than the cutoff, so no directory candidate.
    let job = make_job(
        Some(day_cutoff()),
        cancel_flag(),
        vec![category_for(temp.path().to_path_buf())],
    );
    let candidates = scan_all(&job).expect("scan should not fail").candidates;
    assert!(
        candidates.iter().all(|candidate| !candidate.is_dir),
        "folder with fresh mtime must not be a candidate"
    );
}

#[test]
fn measure_directory_rejects_folder_with_recent_content() {
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path().join("mixed_folder");
    std::fs::create_dir(&dir).expect("mkdir");
    let old = dir.join("old.bin");
    std::fs::write(&old, b"old").expect("write old");
    backdate_file(&old, 48);
    std::fs::write(dir.join("fresh.bin"), b"fresh").expect("write fresh");

    backdate_file(&dir, 48);
    let metadata = std::fs::symlink_metadata(&dir).unwrap();
    assert!(
        measure_entry(&dir, &metadata, &|| false, Some(day_cutoff())).is_err(),
        "folder containing a recent file must not be measurable as a candidate"
    );
}

#[test]
fn measure_directory_sums_old_content() {
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path().join("old_folder");
    std::fs::create_dir(&dir).expect("mkdir");
    let a = dir.join("a.bin");
    std::fs::write(&a, vec![0_u8; 10]).expect("write a");
    backdate_file(&a, 48);
    let b = dir.join("b.bin");
    std::fs::write(&b, vec![0_u8; 5]).expect("write b");
    backdate_file(&b, 48);

    backdate_file(&dir, 48);
    let metadata = std::fs::symlink_metadata(&dir).unwrap();
    let cutoff = day_cutoff();
    let measured = measure_entry(&dir, &metadata, &|| false, Some(cutoff)).expect("measurable");
    assert_eq!(measured.size, 15);
    assert!(measured.entry.modified_unix() < cutoff);
}

#[test]
fn cancel_flag_stops_collection() {
    let temp = tempfile::tempdir().expect("tempdir");
    for index in 0..50 {
        std::fs::write(temp.path().join(format!("file{index}.tmp")), b"x").expect("write");
    }
    let cancel = Arc::new(AtomicBool::new(true));
    let job = make_job(None, cancel, vec![category_for(temp.path().to_path_buf())]);
    let candidates = scan_all(&job).expect("scan should not fail").candidates;
    assert!(candidates.is_empty(), "cancelled scan collects nothing");
}

#[test]
fn entries_outside_declared_root_are_never_candidates() {
    let temp = tempfile::tempdir().expect("tempdir");
    std::fs::write(temp.path().join("inside_parent.txt"), b"x").expect("write");

    // Root points at a non-existent subfolder; the real file lives in the
    // parent, outside the declared root.
    let job = make_job(
        None,
        cancel_flag(),
        vec![category_for(temp.path().join("nested_root"))],
    );
    let candidates = scan_all(&job).expect("scan should not fail").candidates;
    assert!(candidates.is_empty());
}

#[test]
fn pattern_roots_accept_only_matching_files() {
    let temp = tempfile::tempdir().expect("tempdir");
    std::fs::write(temp.path().join("thumbcache_1.db"), b"x").expect("write");
    std::fs::write(temp.path().join("iconcache_2.db"), b"x").expect("write");
    std::fs::write(temp.path().join("important_data.txt"), b"x").expect("write");
    std::fs::create_dir(temp.path().join("subdir")).expect("mkdir");

    let job = make_job(
        None,
        cancel_flag(),
        vec![CleanupCategory {
            id: CleanupCategoryId::ExplorerThumbnailCache,
            roots: vec![temp.path().to_path_buf()],
        }],
    );
    let candidates = scan_all(&job).expect("scan should not fail").candidates;

    assert_eq!(candidates.len(), 2);
    assert!(candidates.iter().all(|candidate| candidate
        .path
        .extension()
        .and_then(|extension| extension.to_str())
        == Some("db")));
}

#[test]
fn pattern_roots_skip_files_locked_by_another_process() {
    const FILE_SHARE_READ: u32 = 0x1;
    let temp = tempfile::tempdir().expect("tempdir");
    let locked_path = temp.path().join("thumbcache_locked.db");
    std::fs::write(&locked_path, b"x").expect("write");
    std::fs::write(temp.path().join("thumbcache_free.db"), b"x").expect("write");
    // Held open without delete sharing, like Explorer holds its caches.
    let _holder = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&locked_path)
        .expect("hold file");

    let job = make_job(
        None,
        cancel_flag(),
        vec![CleanupCategory {
            id: CleanupCategoryId::ExplorerThumbnailCache,
            roots: vec![temp.path().to_path_buf()],
        }],
    );
    let candidates = scan_all(&job).expect("scan should not fail").candidates;

    assert_eq!(candidates.len(), 1);
    assert_eq!(
        candidates[0].path.file_name().unwrap(),
        "thumbcache_free.db"
    );
}

#[test]
fn run_cleanup_scan_sends_completed_message() {
    let temp = tempfile::tempdir().expect("tempdir");
    std::fs::write(temp.path().join("a.txt"), b"x").expect("write");

    let (sender, receiver) = channel();
    let job = CleanupScanJob {
        categories: vec![category_for(temp.path().to_path_buf())],
        cutoff_unix: None,
        cancel: cancel_flag(),
        progress: Arc::new(std::sync::Mutex::new(CleanupScanProgress::default())),
        sender,
        generation: 7,
    };
    run_cleanup_scan(job);

    match receiver.recv() {
        Ok(CleanupScanMessage::Completed {
            generation,
            candidates,
            truncated,
        }) => {
            assert!(!truncated);
            assert_eq!(generation, 7);
            assert_eq!(candidates.len(), 1);
        }
        other => panic!("expected Completed, got {other:?}"),
    }
}
