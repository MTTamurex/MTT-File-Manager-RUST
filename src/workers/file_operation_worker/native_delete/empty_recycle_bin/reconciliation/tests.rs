use super::*;
use crate::infrastructure::copy_engine::{CopyJob, CopyRuntime, OutcomeKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use windows::core::Error;
use windows::Win32::Foundation::{E_ABORT, E_ACCESSDENIED, S_OK};

fn batch(total: usize) -> (CopyJob, Tracking, Snapshot) {
    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(Vec::new(), true);
    job.operation
        .deletion
        .as_ref()
        .unwrap()
        .total
        .store(total as u64, Ordering::Relaxed);
    let tracking = Tracking::new(job.operation.clone(), total);
    let snapshot = Snapshot {
        names: (0..total)
            .map(|index| Some(format!("entry-{index}")))
            .collect(),
    };
    (job, tracking, snapshot)
}

fn assert_counts(job: &CopyJob, removed: u64, failures: u64) {
    let progress = job.operation.deletion.as_ref().unwrap();
    assert_eq!(
        progress.permanently_removed.load(Ordering::Relaxed),
        removed
    );
    assert_eq!(progress.removed.load(Ordering::Relaxed), removed);
    assert_eq!(progress.failures.load(Ordering::Relaxed), failures);
}

#[test]
fn empty_recycle_bin_final_empty_snapshot_completes_five_of_eight_callbacks() {
    let (job, tracking, snapshot) = batch(8);
    for index in 0..5 {
        tracking.record(index, true, S_OK);
    }
    assert_counts(&job, 5, 0);
    for _ in 0..2 {
        snapshot.reconcile_with(&tracking, || Ok(Snapshot { names: Vec::new() }));
        assert_counts(&job, 8, 0);
        let outcome = tracking.outcome(Ok(false));
        assert_eq!(outcome.kind, OutcomeKind::Completed);
        assert!(outcome.message.is_none());
    }
}

#[test]
fn empty_recycle_bin_final_snapshot_only_counts_absent_selected_entries() {
    let (job, tracking, snapshot) = batch(3);
    // One selected root remains and another process has added an unrelated root.
    snapshot.reconcile_with(&tracking, || {
        Ok(Snapshot {
            names: vec![Some("entry-1".to_string()), Some("new-entry".to_string())],
        })
    });
    assert_counts(&job, 2, 0);
    assert_eq!(tracking.outcome(Ok(false)).kind, OutcomeKind::Failed);
}

#[test]
fn empty_recycle_bin_final_verification_failure_does_not_invent_removals() {
    let (job, tracking, snapshot) = batch(8);
    for index in 0..5 {
        tracking.record(index, true, S_OK);
    }
    snapshot.reconcile_with(&tracking, || Err(Error::from_hresult(E_ACCESSDENIED)));
    assert_counts(&job, 5, 0);
    assert_eq!(tracking.outcome(Ok(false)).kind, OutcomeKind::Failed);
}

#[test]
fn empty_recycle_bin_final_unknown_identities_do_not_prove_absence() {
    let (job, tracking, mut snapshot) = batch(3);
    snapshot.names[0] = None;
    snapshot.reconcile_with(&tracking, || {
        Ok(Snapshot {
            names: vec![None, Some("entry-1".to_string())],
        })
    });
    assert_counts(&job, 0, 0);
    snapshot.reconcile_with(&tracking, || {
        Ok(Snapshot {
            names: vec![Some("entry-1".to_string())],
        })
    });
    // The unknown original identity stays unconfirmed while any roots remain.
    assert_counts(&job, 1, 0);
    snapshot.reconcile_with(&tracking, || Ok(Snapshot { names: Vec::new() }));
    assert_counts(&job, 3, 0);
    assert_eq!(tracking.outcome(Ok(false)).kind, OutcomeKind::Completed);
}

#[test]
fn empty_recycle_bin_final_presence_overrules_a_success_callback_without_underflow() {
    let (job, tracking, snapshot) = batch(1);
    tracking.record(0, true, S_OK);
    for _ in 0..2 {
        snapshot.reconcile_with(&tracking, || {
            Ok(Snapshot {
                names: vec![Some("entry-0".to_string())],
            })
        });
        assert_counts(&job, 0, 0);
    }
    assert_eq!(tracking.outcome(Ok(false)).kind, OutcomeKind::Failed);
}

#[test]
fn empty_recycle_bin_final_absence_does_not_hide_real_item_or_operation_errors() {
    let (job, tracking, snapshot) = batch(2);
    tracking.record(0, true, E_ACCESSDENIED);
    snapshot.reconcile_with(&tracking, || Ok(Snapshot { names: Vec::new() }));
    assert_counts(&job, 1, 1);
    assert_eq!(tracking.outcome(Ok(false)).kind, OutcomeKind::Failed);

    let (job, tracking, snapshot) = batch(1);
    tracking.finish_result(E_ACCESSDENIED);
    snapshot.reconcile_with(&tracking, || Ok(Snapshot { names: Vec::new() }));
    assert_counts(&job, 1, 0);
    assert_eq!(tracking.outcome(Ok(false)).kind, OutcomeKind::Failed);
    assert_eq!(
        tracking
            .outcome(Err(Error::from_hresult(E_ACCESSDENIED)))
            .kind,
        OutcomeKind::Failed
    );
}

#[test]
fn empty_recycle_bin_final_absence_updates_counts_without_losing_cancellation() {
    let (job, tracking, snapshot) = batch(2);
    job.operation.progress.cancel();
    let calls = std::cell::Cell::new(0);
    snapshot.reconcile_with(&tracking, || {
        calls.set(calls.get() + 1);
        Ok(Snapshot {
            names: vec![Some("entry-1".to_string())],
        })
    });
    assert_eq!(calls.get(), 1);
    assert_counts(&job, 1, 0);
    assert_eq!(
        tracking.outcome(Err(Error::from_hresult(E_ABORT))).kind,
        OutcomeKind::Cancelled
    );
}

#[test]
fn empty_recycle_bin_final_absence_preserves_child_errors_after_a_root_callback() {
    let (job, tracking, snapshot) = batch(1);
    tracking.record(0, true, S_OK);
    tracking.record(0, false, E_ACCESSDENIED);
    tracking.record(0, false, E_ACCESSDENIED);
    snapshot.reconcile_with(&tracking, || Ok(Snapshot { names: Vec::new() }));
    assert_counts(&job, 0, 1);
    assert_eq!(tracking.outcome(Ok(false)).kind, OutcomeKind::Failed);
}

#[test]
fn empty_recycle_bin_snapshot_survives_removal_of_files_and_folders_in_a_disposable_tree() {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::SHCreateItemFromParsingName;

    let _com = recycle_bin::ComApartmentGuard::init_sta_best_effort();
    let directory = tempfile::tempdir().unwrap();
    let paths: Vec<_> = (0..8)
        .map(|index| directory.path().join(format!("entry-{index}")))
        .collect();
    for (index, path) in paths.iter().enumerate() {
        if index < 5 {
            std::fs::write(path, b"test").unwrap();
        } else {
            std::fs::create_dir(path).unwrap();
        }
    }
    let shell_item = |path: &std::path::Path| {
        let name: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        RecycleBinShellItem {
            item: unsafe { SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None) }.unwrap(),
        }
    };
    let original: Vec<_> = paths.iter().map(|path| shell_item(path)).collect();
    let snapshot = Snapshot::capture(&original);
    assert!(snapshot.names.iter().all(Option::is_some));
    let (job, tracking, _) = batch(8);
    for index in 0..5 {
        tracking.record(index, true, S_OK);
    }
    // No Shell deletion API and no access to the real Recycle Bin.
    for path in paths.iter().take(5) {
        std::fs::remove_file(path).unwrap();
    }
    std::fs::remove_dir(&paths[5]).unwrap();
    let remaining: Vec<_> = paths.iter().skip(6).map(|path| shell_item(path)).collect();
    snapshot.reconcile_with(&tracking, || Ok(Snapshot::capture(&remaining)));
    assert_counts(&job, 6, 0);
    for path in paths.iter().skip(6) {
        std::fs::remove_dir(path).unwrap();
    }
    snapshot.reconcile_with(&tracking, || Ok(Snapshot::capture(&[])));
    assert_counts(&job, 8, 0);
    assert_eq!(tracking.outcome(Ok(false)).kind, OutcomeKind::Completed);
}

#[test]
fn snapshot_uses_bin_files_only_when_every_name_is_a_physical_entry() {
    let physical = |suffix: &str| Some(format!(r"C:\$Recycle.Bin\account\$R{suffix}.txt"));
    let snapshot = Snapshot {
        names: vec![physical("ONE"), physical("TWO")],
    };
    assert_eq!(snapshot.entry_data().map(|data| data.len()), Some(2));
    for other in [
        None,
        Some(r"::{645FF040-5081-101B-9F08-00AA002F954E}\entry".to_string()),
    ] {
        let snapshot = Snapshot {
            names: vec![physical("ONE"), other],
        };
        assert!(snapshot.entry_data().is_none());
    }
}

#[test]
fn shell_absence_cannot_complete_a_pending_physical_entry_in_a_mixed_selection() {
    let (job, tracking, mut snapshot) = batch(2);
    snapshot.names[0] = Some(r"Z:\$Recycle.Bin\account\$RFILE.tmp".into());
    tracking.started(0);
    // Exercise only the Shell comparison; no disk access for this identity.
    snapshot.reconcile_with(&tracking, || Ok(Snapshot { names: Vec::new() }));
    assert_counts(&job, 1, 0);
    assert!(!tracking.is_removed(0));
    assert!(tracking.is_removed(1));
}

#[test]
fn data_files_decide_presence_whatever_index_files_remain() {
    let directory = tempfile::tempdir().unwrap();
    let data: Vec<_> = ["$RFILE.txt", "$RFOLDER", "$RGONE.txt"]
        .iter()
        .map(|name| directory.path().join(name))
        .collect();
    std::fs::write(&data[0], b"data").unwrap();
    std::fs::create_dir(&data[1]).unwrap();
    // Left behind by a permanent removal; it must not keep the entry present.
    std::fs::write(directory.path().join("$IGONE.txt"), b"index").unwrap();
    let data: Vec<_> = data.iter().map(PathBuf::as_path).collect();
    let (job, tracking, _) = batch(data.len());
    // A success callback does not outlive a data file that is still there.
    tracking.record(0, true, S_OK);
    reconcile_data(&tracking, &data, || false, false);
    assert_counts(&job, 1, 0);

    std::fs::remove_file(data[0]).unwrap();
    std::fs::remove_dir(data[1]).unwrap();
    reconcile_data(&tracking, &data, || false, false);
    assert_counts(&job, 3, 0);
    assert_eq!(tracking.outcome(Ok(false)).kind, OutcomeKind::Completed);
}

#[test]
fn stopped_data_checks_change_nothing() {
    let (job, tracking, _) = batch(1);
    reconcile_data(&tracking, &[Path::new(r"C:\missing-entry")], || true, false);
    assert_counts(&job, 0, 0);
}

#[test]
fn physical_selections_are_verified_without_enumerating_the_bin() {
    // The outcome of the file check depends on the machine; only the absence
    // of an enumeration is asserted here.
    let (_job, tracking, _) = batch(1);
    let snapshot = Snapshot {
        names: vec![Some(r"C:\$Recycle.Bin\account\$RMISSING.txt".to_string())],
    };
    snapshot.reconcile_until_with(&tracking, || false, false, || panic!("enumerated the bin"));
}

#[test]
fn other_selections_are_verified_by_one_enumeration() {
    let (job, tracking, snapshot) = batch(2);
    let calls = std::cell::Cell::new(0);
    snapshot.reconcile_until_with(
        &tracking,
        || false,
        false,
        || {
            calls.set(calls.get() + 1);
            Ok(Snapshot {
                names: vec![Some("entry-1".to_string())],
            })
        },
    );
    assert_eq!(calls.get(), 1);
    assert_counts(&job, 1, 0);
}

#[test]
fn a_denied_entry_whose_data_is_gone_was_removed_elevated() {
    let directory = tempfile::tempdir().unwrap();
    let removed = directory.path().join("$RELEVATED");
    let remaining = directory.path().join("$RDENIED");
    std::fs::create_dir(&remaining).unwrap();
    let (job, tracking, _) = batch(2);
    // Shell reports both denials before its elevation prompt; only the first
    // entry is removed afterwards.
    tracking.record(0, true, E_ACCESSDENIED);
    tracking.record(1, true, E_ACCESSDENIED);
    assert_counts(&job, 0, 2);
    reconcile_data(
        &tracking,
        &[removed.as_path(), remaining.as_path()],
        || false,
        false,
    );
    assert_counts(&job, 1, 1);
    // Checking again changes nothing.
    reconcile_data(
        &tracking,
        &[removed.as_path(), remaining.as_path()],
        || false,
        false,
    );
    assert_counts(&job, 1, 1);
    assert_eq!(tracking.outcome(Ok(false)).kind, OutcomeKind::Failed);

    let (job, tracking, _) = batch(1);
    tracking.record(0, true, E_ACCESSDENIED);
    reconcile_data(&tracking, &[removed.as_path()], || false, false);
    assert_counts(&job, 1, 0);
    assert_eq!(tracking.outcome(Ok(false)).kind, OutcomeKind::Completed);
}

#[test]
fn live_observation_skips_confirmed_entries_and_the_final_check_does_not() {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("$RSTILL");
    std::fs::write(&data, b"data").unwrap();
    let (job, tracking, _) = batch(1);
    // A success callback marked it removed while its data is still there.
    tracking.record(0, true, S_OK);
    assert!(tracking.is_removed(0));
    reconcile_data(&tracking, &[data.as_path()], || false, true);
    assert_counts(&job, 1, 0);
    reconcile_data(&tracking, &[data.as_path()], || false, false);
    assert_counts(&job, 0, 0);
    assert!(!tracking.is_removed(0));
}
