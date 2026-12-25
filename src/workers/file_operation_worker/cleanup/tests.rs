use super::*;
use crate::domain::cleanup::CleanupCategoryId;

mod changes;
mod locks;
mod validation;

fn evaluate_candidate(
    path: &Path,
    item: &CleanupCandidate,
    cutoff: Option<u64>,
    permanent: bool,
    cancelled: &dyn Fn() -> bool,
) -> Result<CheckedEntry, Rejection> {
    let links = LinkChanges::default();
    revalidate(path, item, cutoff, permanent.then_some(&links), cancelled)
}

fn temp_file(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, b"data").expect("write test file");
    path
}

fn unverified_item(path: &Path, size: u64) -> CleanupCandidate {
    crate::domain::cleanup::test_candidate(path, CleanupCategoryId::UserTemp, size)
}

fn test_job(permanent: bool, total: usize) -> (Arc<CopyRuntime>, CopyJob) {
    let runtime = Arc::new(CopyRuntime::default());
    let job = runtime.start_cleanup(OperationText::Key("cleanup.title"), permanent, total);
    (runtime, job)
}

fn job_progress(job: &CopyJob) -> &DeleteProgress {
    job.operation.deletion.as_ref().expect("deletion job")
}

fn assert_single_skip(items: &[CleanupSkip], path: &Path, reason: &str) {
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].path, path);
    assert_eq!(items[0].reason, reason);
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
fn unconfirmed_recycle_of_vanished_item_is_already_gone() {
    let (sender, receiver) = std::sync::mpsc::channel();
    let directory = tempfile::tempdir().expect("tempdir");
    let (_runtime, job) = test_job(false, 1);
    let mut outcome = RunOutcome::new(&sender, &job, false, HashMap::new());
    outcome.record_failure(
        &directory.path().join("ghost"),
        &directory.path().join("ghost"),
        "in_use".to_string(),
    );
    assert!(outcome.deleted_paths.is_empty());
    assert_eq!(outcome.already_gone, vec![directory.path().join("ghost")]);
    assert_eq!(job_progress(&job).recycled.load(Ordering::Relaxed), 0);
    assert!(outcome.failed.is_empty());
    outcome.finish(&[]);
    drop(receiver);
}

#[test]
fn failed_recycle_does_not_credit_a_folder_shrunk_by_another_program() {
    let (sender, receiver) = std::sync::mpsc::channel();
    let directory = tempfile::tempdir().expect("tempdir");
    let folder = directory.path().join("folder");
    std::fs::create_dir(&folder).expect("create folder");
    std::fs::write(folder.join("left.bin"), vec![0_u8; 7]).expect("write");
    let (_runtime, job) = test_job(false, 1);
    let mut outcome = RunOutcome::new(&sender, &job, false, HashMap::from([(folder.clone(), 100)]));
    outcome.record_failure(&folder, &folder, "in_use".to_string());
    assert!(outcome.partial_remaining.is_empty());
    assert_eq!(outcome.failed.len(), 1);
    assert!(!job_progress(&job).child_removed.load(Ordering::Relaxed));
    outcome.finish(&[]);
    assert!(matches!(
        receiver.try_recv(),
        Ok(FileOperationResult::CleanupDeleteCompleted { freed_bytes: 0, .. })
    ));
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
    outcome.record_failure(&folder, &folder, "not_recyclable".to_string());
    assert!(outcome.partial_remaining.is_empty());
    assert_eq!(outcome.failed.len(), 1);
    outcome.finish(&[]);
}

#[test]
fn failure_reasons_match_across_delete_modes() {
    assert_eq!(shell_failure_reason(32), "in_use");
    assert_eq!(hresult_failure_reason(0x8007_0020), "in_use");
    assert_eq!(shell_failure_reason(33), "in_use");
    assert_eq!(hresult_failure_reason(0x8007_04C8), "in_use");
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
        evaluate_candidate(&path, &unverified_item(&path, 1), None, true, &|| false),
        Err(Rejection::AlreadyGone)
    ));
}

#[test]
fn reparse_point_item_is_stale() {
    let directory = tempfile::tempdir().expect("tempdir");
    let target = temp_file(directory.path(), "target.txt");
    let link = directory.path().join("link.txt");
    match std::os::windows::fs::symlink_file(&target, &link) {
        Ok(()) => assert!(matches!(
            evaluate_candidate(&link, &unverified_item(&link, 1), None, true, &|| false),
            Err(Rejection::Stale("reparse_point"))
        )),
        Err(error) if error.raw_os_error() == Some(1314) => {}
        Err(error) => panic!("unexpected symlink creation failure: {error}"),
    }
}

fn make_junction(link: &Path, target: &Path) {
    let made = std::process::Command::new("cmd")
        .args(["/D", "/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .expect("mklink");
    assert!(made.status.success(), "junction not created");
}

/// The run re-checks the validated path, which must still be the junction.
#[test]
fn validated_junction_item_is_stale() {
    let directory = tempfile::tempdir().expect("tempdir");
    let target = directory.path().join("target");
    let link = directory.path().join("link");
    std::fs::create_dir(&target).expect("target");
    make_junction(&link, &target);
    let validated = super::super::sanitize_operation_path(&link).expect("validated");

    assert!(matches!(
        evaluate_candidate(&validated, &unverified_item(&link, 1), None, true, &|| {
            false
        }),
        Err(Rejection::Stale("reparse_point"))
    ));
}

#[test]
fn rejected_path_skips_only_that_item() {
    let (sender, receiver) = std::sync::mpsc::channel();
    let directory = tempfile::tempdir().expect("tempdir");
    let device = PathBuf::from(r"\\.\PhysicalDrive0");
    // Already gone: reported separately without any shell call.
    let missing = temp_file(directory.path(), "ghost.tmp");
    let reviewed = validation::scan(&directory);
    std::fs::rename(&missing, directory.path().join("moved.tmp")).unwrap();
    let runtime = Arc::new(CopyRuntime::default());
    handle_cleanup_delete(CleanupDeleteContext {
        items: vec![unverified_item(&device, 1), reviewed],
        open_paths: Vec::new(),
        permanent: true,
        cutoff_unix: None,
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
    assert_single_skip(&completed.2, &device, "rejected");
    assert!(!completed.3);
}

#[test]
fn cancelling_the_last_item_keeps_it_pending_in_the_panel_and_in_the_report() {
    let (sender, receiver) = std::sync::mpsc::channel();
    let (_runtime, job) = test_job(false, 2);
    let mut outcome = RunOutcome::new(&sender, &job, false, HashMap::new());
    outcome.deleted(Path::new("first.tmp"));
    outcome.finish(&[unverified_item(Path::new("last.tmp"), 1)]);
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
    assert_single_skip(&failed, Path::new("last.tmp"), "cancelled");
    let report = progress.cleanup.as_ref().unwrap().get().unwrap();
    assert!(Arc::ptr_eq(&failed, &report.skipped));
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
    let report = progress.cleanup.as_ref().unwrap().get().unwrap();
    assert_eq!(report.bytes, 10);
    assert_single_skip(&report.skipped, Path::new("b.tmp"), "in_use");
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
