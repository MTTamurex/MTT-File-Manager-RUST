use super::validation::scan;
use super::*;
use std::os::windows::fs::OpenOptionsExt;
use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

#[test]
fn a_lock_taken_after_review_prevents_deleting_a_file_or_its_parent() {
    for nested in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("folder").join("nested");
        let parent = if nested {
            std::fs::create_dir_all(&folder).unwrap();
            folder.as_path()
        } else {
            root.path()
        };
        let file = temp_file(parent, "file.tmp");
        let reviewed = scan(&root);
        let holder = std::fs::File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&file)
            .unwrap();
        for permanent in [false, true] {
            let reason = evaluate_candidate(&reviewed.path, &reviewed, None, permanent, &|| false)
                .err()
                .expect("a locked file must be skipped");
            let (sender, _receiver) = std::sync::mpsc::channel();
            let (_runtime, job) = test_job(permanent, 1);
            let mut outcome = RunOutcome::new(&sender, &job, permanent, Default::default());
            assert!(outcome.rejected(&reviewed.path, reason));
            let users = outcome.failed[0].file_users.clone().unwrap();
            assert!(users.scheduled.load(Ordering::Relaxed));
            assert!(users.programs.wait().is_some());
            assert!(job.operation.outcome().is_none());
            outcome.finish(&[]);
            let report = job_progress(&job).cleanup.as_ref().unwrap().get().unwrap();
            assert_single_skip(&report.skipped, &reviewed.path, "in_use");
            assert!(Arc::ptr_eq(
                &users,
                report.skipped[0].file_users.as_ref().unwrap()
            ));
            assert_eq!(
                report.skipped[0].locked_child.as_deref(),
                nested.then_some(file.as_path())
            );
        }
        drop(holder);
        assert!(evaluate_candidate(&reviewed.path, &reviewed, None, true, &|| false).is_ok());
    }
}

#[test]
fn a_late_lock_stops_permanent_cleanup_and_credits_only_verified_removals() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    temp_file(&folder, "one.tmp");
    temp_file(&folder, "two.tmp");
    let item = scan(&root);
    let entry = evaluate_candidate(&folder, &item, None, true, &|| false).unwrap();
    let last = &entry.children.as_ref().unwrap().last().unwrap().name;
    let locked = folder.join(last);
    let _lock = std::fs::File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(&locked)
        .unwrap();
    let mut removal = permanent::Removal::default();
    assert_eq!(
        removal.remove(&folder, entry, &|| false),
        Err("in_use".into())
    );
    assert_eq!(removal.locked_child.as_ref(), Some(&locked));
    assert_eq!(removal.removed_bytes, Some(4));
    assert_eq!(std::fs::read(locked).unwrap(), b"data");
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
}
