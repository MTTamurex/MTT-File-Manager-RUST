use super::*;
use std::os::windows::fs::FileTimesExt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const HOUR: u64 = 3600;

fn temp_file(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, b"data").expect("write test file");
    path
}

/// Sets a file's modified and created times `hours_ago` hours back.
fn backdate_file(path: &Path, hours_ago: u64) {
    let past = SystemTime::now() - Duration::from_secs(hours_ago * HOUR);
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .expect("open for backdating");
    file.set_times(
        std::fs::FileTimes::new()
            .set_modified(past)
            .set_created(past),
    )
    .expect("set file times");
}

fn day_cutoff() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
        .saturating_sub(24 * HOUR)
}

fn test_job(permanent: bool, total: usize) -> (Arc<CopyRuntime>, CopyJob) {
    let runtime = Arc::new(CopyRuntime::default());
    let job = runtime.start_cleanup(OperationText::Key("cleanup.title"), permanent, total);
    (runtime, job)
}

fn job_progress(job: &CopyJob) -> &DeleteProgress {
    job.operation.deletion.as_ref().expect("deletion job")
}

#[test]
fn folder_with_recent_nested_file_is_rejected() {
    let directory = tempfile::tempdir().expect("tempdir");
    let folder = directory.path().join("folder");
    let nested = folder.join("nested");
    std::fs::create_dir_all(&nested).expect("create folders");
    let old_top = temp_file(&folder, "old.txt");
    backdate_file(&old_top, 48);
    // Modifying an existing file deep inside does not touch the top
    // folder's mtime; only the recursive walk can see it.
    temp_file(&nested, "fresh.txt");
    backdate_folder(&nested, 48);
    backdate_folder(&folder, 48);

    assert!(matches!(
        evaluate_candidate(&folder, day_cutoff(), &|| false),
        CandidateStatus::Stale("content_unverified")
    ));
}

#[test]
fn old_folder_with_old_content_is_ready() {
    let directory = tempfile::tempdir().expect("tempdir");
    let folder = directory.path().join("folder");
    std::fs::create_dir(&folder).expect("create folder");
    let old = temp_file(&folder, "old.txt");
    backdate_file(&old, 48);
    backdate_folder(&folder, 48);

    assert!(matches!(
        evaluate_candidate(&folder, day_cutoff(), &|| false),
        CandidateStatus::Ready { .. }
    ));
}

/// Sets a folder's modified and created times `hours_ago` hours back.
fn backdate_folder(path: &Path, hours_ago: u64) {
    use std::os::windows::fs::OpenOptionsExt;
    // FILE_FLAG_BACKUP_SEMANTICS is required to open a directory handle.
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let past = SystemTime::now() - Duration::from_secs(hours_ago * HOUR);
    let folder = std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .expect("open folder for backdating");
    folder
        .set_times(
            std::fs::FileTimes::new()
                .set_modified(past)
                .set_created(past),
        )
        .expect("set folder times");
}

#[test]
fn panicking_run_still_reports_completion() {
    let (sender, receiver) = std::sync::mpsc::channel();
    let (_runtime, job) = test_job(true, 1);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut outcome = RunOutcome::new(&sender, &job, true, HashMap::new());
        outcome.deleted(Path::new("file.txt"));
        panic!("simulated worker panic");
    }));
    assert!(result.is_err());
    assert_eq!(
        job.operation.outcome().map(|outcome| outcome.kind),
        Some(OutcomeKind::Cancelled),
        "the panel job must not stay running"
    );
    match receiver.try_recv() {
        Ok(FileOperationResult::CleanupDeleteCompleted {
            deleted_paths,
            aborted,
            ..
        }) => {
            assert!(aborted);
            assert_eq!(deleted_paths, vec![PathBuf::from("file.txt")]);
        }
        _ => panic!("expected CleanupDeleteCompleted"),
    }
    assert!(receiver.try_recv().is_err(), "completion must be sent once");
}

#[test]
fn failure_on_vanished_item_counts_as_deleted() {
    let (sender, receiver) = std::sync::mpsc::channel();
    let directory = tempfile::tempdir().expect("tempdir");
    let (_runtime, job) = test_job(true, 1);
    let mut outcome = RunOutcome::new(&sender, &job, true, HashMap::new());
    outcome.record_failure(
        &directory.path().join("ghost"),
        &directory.path().join("ghost"),
        "in_use".to_string(),
        None,
    );
    assert_eq!(outcome.deleted_paths.len(), 1);
    assert!(outcome.failed.is_empty());
    outcome.finish(&[]);
    drop(receiver);
}

#[test]
fn failure_on_folder_reports_remaining_bytes() {
    let (sender, _receiver) = std::sync::mpsc::channel();
    let directory = tempfile::tempdir().expect("tempdir");
    let folder = directory.path().join("folder");
    std::fs::create_dir(&folder).expect("create folder");
    std::fs::write(folder.join("left.bin"), vec![0_u8; 7]).expect("write");
    let (_runtime, job) = test_job(true, 1);
    let mut outcome = RunOutcome::new(&sender, &job, true, HashMap::new());
    outcome.record_failure(&folder, &folder, "in_use".to_string(), Some(100));
    assert_eq!(outcome.partial_remaining, vec![(folder.clone(), 7)]);
    assert_eq!(outcome.failed.len(), 1);
    assert!(job_progress(&job).child_removed.load(Ordering::Relaxed));
    outcome.finish(&[]);
}

#[test]
fn untouched_failed_folder_is_not_partial() {
    let (sender, _receiver) = std::sync::mpsc::channel();
    let directory = tempfile::tempdir().expect("tempdir");
    let folder = directory.path().join("folder");
    std::fs::create_dir(&folder).expect("create folder");
    std::fs::write(folder.join("left.bin"), vec![0_u8; 7]).expect("write");
    let (_runtime, job) = test_job(false, 1);
    let mut outcome = RunOutcome::new(&sender, &job, false, HashMap::new());
    outcome.record_failure(&folder, &folder, "not_recyclable".to_string(), Some(7));
    assert!(outcome.partial_remaining.is_empty());
    assert_eq!(outcome.failed.len(), 1);
    outcome.finish(&[]);
}

#[test]
fn failure_reasons_match_across_delete_modes() {
    assert_eq!(shell_failure_reason(32), "in_use");
    assert_eq!(hresult_failure_reason(0x8007_0020), "in_use");
    assert_eq!(shell_failure_reason(5), "access_denied");
    assert_eq!(hresult_failure_reason(0x8007_0005), "access_denied");
    // Copy-engine sharing violations (source and destination).
    assert_eq!(hresult_failure_reason(0x8027_0027), "in_use");
    assert_eq!(hresult_failure_reason(0x8027_0028), "in_use");
    // Copy-engine access denied (source and destination).
    assert_eq!(hresult_failure_reason(0x8027_0021), "access_denied");
    assert_eq!(hresult_failure_reason(0x8027_0022), "access_denied");
    assert_eq!(shell_failure_reason(0x7C), "shell_error_0x7C");
    assert_eq!(
        hresult_failure_reason(0x8000_4005),
        "shell_error_0x80004005"
    );
}

#[test]
fn missing_item_is_already_gone() {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = directory.path().join("ghost.txt");
    assert!(matches!(
        evaluate_candidate(&path, 0, &|| false),
        CandidateStatus::AlreadyGone
    ));
}

#[test]
fn old_item_older_than_cutoff_is_ready() {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = temp_file(directory.path(), "item.txt");
    backdate_file(&path, 48);
    assert!(matches!(
        evaluate_candidate(&path, day_cutoff(), &|| false),
        CandidateStatus::Ready { .. }
    ));
}

#[test]
fn item_modified_after_cutoff_is_stale() {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = temp_file(directory.path(), "fresh.txt");
    // Written just now: newer than a 24 h cutoff.
    assert!(matches!(
        evaluate_candidate(&path, day_cutoff(), &|| false),
        CandidateStatus::Stale("modified_since_scan")
    ));
}

#[test]
fn reparse_point_item_is_stale() {
    let directory = tempfile::tempdir().expect("tempdir");
    let target = temp_file(directory.path(), "target.txt");
    let link = directory.path().join("link.txt");
    match std::os::windows::fs::symlink_file(&target, &link) {
        Ok(()) => assert!(matches!(
            evaluate_candidate(&link, 0, &|| false),
            CandidateStatus::Stale("reparse_point")
        )),
        Err(error) if error.raw_os_error() == Some(1314) => {}
        Err(error) => panic!("unexpected symlink creation failure: {error}"),
    }
}

/// The run re-checks the validated path, which must still be the junction.
#[test]
fn validated_junction_item_is_stale() {
    let directory = tempfile::tempdir().expect("tempdir");
    let target = directory.path().join("target");
    let link = directory.path().join("link");
    std::fs::create_dir(&target).expect("target");
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&link)
        .arg(&target)
        .output()
        .expect("mklink");
    assert!(made.status.success(), "junction not created");
    let validated = super::super::sanitize_operation_path(&link).expect("validated");

    assert!(matches!(
        evaluate_candidate(&validated, 0, &|| false),
        CandidateStatus::Stale("reparse_point")
    ));
}

#[test]
fn rejected_path_skips_only_that_item() {
    let (sender, receiver) = std::sync::mpsc::channel();
    let directory = tempfile::tempdir().expect("tempdir");
    let device = PathBuf::from(r"\\.\PhysicalDrive0");
    // Already gone: counts as deleted without any shell call.
    let missing = directory.path().join("ghost.tmp");
    let runtime = Arc::new(CopyRuntime::default());
    handle_cleanup_delete(CleanupDeleteContext {
        items: vec![
            CleanupDeleteItem {
                path: device.clone(),
                size: 1,
            },
            CleanupDeleteItem {
                path: missing.clone(),
                size: 2,
            },
        ],
        permanent: true,
        cutoff_unix: u64::MAX,
        label: OperationText::Key("cleanup.title"),
        hwnd: SendHwnd(windows::Win32::Foundation::HWND::default()),
        result_sender: &sender,
        runtime: &runtime,
    });
    // The run is a finished deletion job of the operations panel.
    let jobs = runtime.jobs();
    assert_eq!(jobs.len(), 1);
    let operation = &jobs[0].1;
    assert_eq!(
        operation.outcome().map(|outcome| outcome.kind),
        Some(OutcomeKind::Failed)
    );
    let progress = operation.deletion.as_ref().expect("deletion job");
    assert_eq!(
        progress.total.load(Ordering::Relaxed),
        1,
        "already-gone leaves the total"
    );
    assert_eq!(progress.failures.load(Ordering::Relaxed), 1);
    let completed = receiver
        .try_iter()
        .find_map(|result| match result {
            FileOperationResult::CleanupDeleteCompleted {
                deleted_paths,
                already_gone,
                failed,
                aborted,
                ..
            } => Some((deleted_paths, already_gone, failed, aborted)),
            _ => None,
        })
        .expect("completion");
    assert!(completed.0.is_empty(), "nothing was deleted by this run");
    assert_eq!(
        completed.1,
        vec![missing],
        "already-gone items are reported apart"
    );
    assert_eq!(completed.2, vec![(device, "rejected".to_string())]);
    assert!(!completed.3);
}

#[test]
fn cancel_during_folder_revalidation_is_reported_as_cancelled() {
    let directory = tempfile::tempdir().expect("tempdir");
    let folder = directory.path().join("folder");
    std::fs::create_dir(&folder).expect("create folder");
    let old = temp_file(&folder, "old.txt");
    backdate_file(&old, 48);
    backdate_folder(&folder, 48);

    assert!(matches!(
        evaluate_candidate(&folder, day_cutoff(), &|| true),
        CandidateStatus::Cancelled
    ));
    assert!(matches!(
        evaluate_candidate(&old, day_cutoff(), &|| true),
        CandidateStatus::Cancelled
    ));
}

#[test]
fn cancelling_the_last_item_keeps_it_pending_in_the_panel_and_in_the_report() {
    let (sender, receiver) = std::sync::mpsc::channel();
    let (_runtime, job) = test_job(false, 2);
    let mut outcome = RunOutcome::new(&sender, &job, false, HashMap::new());
    outcome.deleted(Path::new("first.tmp"));
    outcome.finish(&[CleanupDeleteItem {
        path: "last.tmp".into(),
        size: 1,
    }]);
    assert_eq!(
        job.operation.outcome().unwrap().kind,
        OutcomeKind::Cancelled
    );
    let progress = job_progress(&job);
    assert_eq!(progress.total.load(Ordering::Relaxed), 2);
    assert_eq!(progress.recycled.load(Ordering::Relaxed), 1);
    assert_eq!(progress.failures.load(Ordering::Relaxed), 0);
    let Ok(FileOperationResult::CleanupDeleteCompleted {
        failed, aborted, ..
    }) = receiver.try_recv()
    else {
        panic!("expected cleanup completion");
    };
    assert!(aborted);
    assert_eq!(failed, vec![("last.tmp".into(), "cancelled".into())]);
}

#[test]
fn outcome_mirrors_counts_into_the_panel_job_and_totals_freed_bytes() {
    let (sender, receiver) = std::sync::mpsc::channel();
    let (_runtime, job) = test_job(false, 3);
    let sizes: HashMap<PathBuf, u64> = [
        (PathBuf::from("a.tmp"), 10),
        (PathBuf::from("b.tmp"), 5),
        (PathBuf::from("c.tmp"), 7),
    ]
    .into_iter()
    .collect();
    let mut outcome = RunOutcome::new(&sender, &job, false, sizes);
    outcome.deleted(Path::new("a.tmp"));
    outcome.skip(Path::new("b.tmp"), "in_use".to_string());
    outcome.gone(Path::new("c.tmp"));
    outcome.finish(&[]);

    let progress = job_progress(&job);
    assert_eq!(progress.recycled.load(Ordering::Relaxed), 1);
    assert_eq!(progress.failures.load(Ordering::Relaxed), 1);
    assert_eq!(progress.total.load(Ordering::Relaxed), 2);
    assert_eq!(
        job.operation.outcome().map(|outcome| outcome.kind),
        Some(OutcomeKind::Failed)
    );
    match receiver.try_recv() {
        Ok(FileOperationResult::CleanupDeleteCompleted {
            freed_bytes,
            permanent,
            aborted,
            ..
        }) => {
            assert_eq!(freed_bytes, 10, "only this run's deletions count as freed");
            assert!(!permanent);
            assert!(!aborted);
        }
        _ => panic!("expected CleanupDeleteCompleted"),
    }
}
