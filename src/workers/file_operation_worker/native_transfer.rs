//! Preserve item diagnostics before the worker hands off its refresh paths.
use super::{sanitize_destination_folder, sanitize_operation_path};
use crate::infrastructure::copy_engine::{CopyOperation, OperationText, Outcome, OutcomeKind};
use crate::infrastructure::windows::file_flags::WriteCompletion;
use mtt_copy_engine::{ItemFailure, Summary};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

type Validated = Result<(Vec<PathBuf>, PathBuf), ItemFailure>;

/// UI events use the watcher's drive/UNC prefixes. Preserve case and all UTF-16
/// units; the engine and Undo keep their own paths for identity checks.
pub(super) fn watcher_path(path: PathBuf) -> PathBuf {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::{Component, Prefix};

    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return path;
    };
    let (start, skip) = match prefix.kind() {
        Prefix::VerbatimDisk(_) => ("", 4),
        Prefix::VerbatimUNC(..) => (r"\\", 8),
        _ => return path,
    };
    let wide: Vec<_> = start
        .encode_utf16()
        .chain(path.as_os_str().encode_wide().skip(skip))
        .collect();
    OsString::from_wide(&wide).into()
}

pub(super) fn watcher_paths(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    paths.into_iter().map(watcher_path).collect()
}

/// Selected items stay unresolved, so a link is never swapped for its
/// target; the destination folder is resolved like any folder items go into.
pub(super) fn validate(paths: &[PathBuf], destination: &Path) -> Validated {
    let failure = |path: &Path| {
        let path = path.to_owned();
        move |reason| ItemFailure { path, reason }
    };
    let sources = paths
        .iter()
        .map(|path| sanitize_operation_path(path).map_err(failure(path)))
        .collect::<Result<_, _>>()?;
    let destination = sanitize_destination_folder(destination).map_err(failure(destination))?;
    Ok((sources, destination))
}

pub(super) fn run(
    operation: &CopyOperation,
    validated: Validated,
) -> (Option<Summary>, Outcome, WriteCompletion) {
    let failed = |message| {
        (
            None,
            Outcome {
                kind: OutcomeKind::Failed,
                message: Some(message),
            },
            WriteCompletion::now(),
        )
    };
    let (sources, destination) = match validated {
        Ok(paths) => paths,
        Err(item) => return failed(OperationText::TransferFailures([item].into())),
    };
    let progress = &operation.progress;
    let result = if operation.moving {
        mtt_copy_engine::move_with_conflicts(&sources, &destination, progress)
    } else {
        mtt_copy_engine::copy_with_conflicts(&sources, &destination, progress)
    };
    match result {
        Ok(mut summary) => {
            // Even the failure list can be large on a partially published batch.
            let completed_at = WriteCompletion::now();
            let kind = if summary.cancelled {
                OutcomeKind::Cancelled
            } else if summary.failures > 0
                || (operation.moving && summary.sources_retained > 0 && summary.items_skipped == 0)
            {
                OutcomeKind::Failed
            } else {
                OutcomeKind::Completed
            };
            // Nonempty parents of failed/skipped files are not extra errors.
            let items = if summary.failed_items.is_empty() && kind == OutcomeKind::Failed {
                std::mem::take(&mut summary.retained_directories)
            } else {
                std::mem::take(&mut summary.failed_items)
            };
            let message =
                (!items.is_empty()).then(|| OperationText::TransferFailures(items.into()));
            (Some(summary), Outcome { kind, message }, completed_at)
        }
        Err(error) if error.kind() == ErrorKind::Interrupted => (
            None,
            Outcome {
                kind: OutcomeKind::Cancelled,
                message: None,
            },
            WriteCompletion::now(),
        ),
        Err(error) => {
            if let Some(path) = progress.preflight_failure_path() {
                let item = ItemFailure {
                    path: path.to_owned(),
                    reason: error.to_string(),
                };
                failed(OperationText::TransferFailures([item].into()))
            } else if !operation.moving && error.kind() == ErrorKind::AlreadyExists {
                failed(OperationText::Key("copy_engine.conflict"))
            } else {
                failed(OperationText::TransferError(error.to_string()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{native_copy, native_move, FileOperationRequest, FileOperationResult};
    use super::*;
    use crate::infrastructure::copy_engine::CopyRuntime;
    use std::fs;
    use std::os::windows::fs::OpenOptionsExt;
    use std::sync::{atomic::Ordering, mpsc, Arc};

    #[test]
    fn watcher_paths_preserve_case_and_unpaired_utf16_and_leave_other_prefixes_alone() {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;

        let name = OsString::from_wide(&[0xd800, b'A' as u16]);
        for (engine, watcher) in [
            (r"\\?\d:\Target", r"d:\Target"),
            (r"\\?\UNC\Server\Share\Target", r"\\Server\Share\Target"),
            (r"D:\Target", r"D:\Target"),
            (r"\\Server\Share", r"\\Server\Share"),
            (r"\\?\Volume{test}\Target", r"\\?\Volume{test}\Target"),
        ] {
            let path = watcher_path(Path::new(engine).join(&name));
            assert_eq!(path.as_os_str(), Path::new(watcher).join(&name).as_os_str());
        }
    }

    #[test]
    fn partial_batches_report_both_locked_files_but_not_the_successful_item() {
        for moving in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let folder = root.path().join("source");
            let target = root.path().join("target");
            fs::create_dir_all(folder.join("nested")).unwrap();
            fs::create_dir(&target).unwrap();
            let locked = [folder.join("file.bin"), folder.join("nested/file.bin")];
            let _handles = locked.each_ref().map(|path| {
                fs::write(path, b"locked").unwrap();
                fs::OpenOptions::new()
                    .read(true)
                    .share_mode(0)
                    .open(path)
                    .unwrap()
            });
            let good = root.path().join("other.txt");
            fs::write(&good, b"ok").unwrap();
            let paths = vec![folder, good.clone()];
            let runtime = Arc::new(CopyRuntime::default());
            runtime.enabled.store(true, Ordering::Relaxed);
            let (sender, receiver) = mpsc::channel();
            let hwnd = windows::Win32::Foundation::HWND::default();
            if moving {
                let request = FileOperationRequest::move_batch(paths, target.clone(), hwnd);
                assert!(native_move::try_handle(&request, &sender, &runtime));
            } else {
                let request = FileOperationRequest::copy_batch(paths, target.clone(), hwnd);
                assert!(native_copy::try_handle(&request, &sender, &runtime).is_some());
            }
            let outcome = runtime.jobs()[0].1.outcome().unwrap();
            assert_eq!(outcome.kind, OutcomeKind::Failed);
            let Some(OperationText::TransferFailures(items)) = outcome.message else {
                panic!("missing item diagnostics");
            };
            assert_eq!(items.len(), 2, "moving={moving}");
            for path in &locked {
                assert!(items.iter().any(|item| {
                    item.path.ends_with(path.strip_prefix(root.path()).unwrap())
                        && !item.reason.is_empty()
                }));
                assert!(path.exists());
            }
            assert_eq!(fs::read(target.join("other.txt")).unwrap(), b"ok");
            assert_eq!(good.exists(), !moving);
            let partial = target.join("source");
            assert!(partial.is_dir());
            if moving {
                assert!(matches!(
                    receiver.try_recv().unwrap(),
                    FileOperationResult::MoveBatchCompleted { known_moved_pairs, .. }
                        if known_moved_pairs == [(good.clone(), target.join("other.txt"))]
                ));
            }
            let FileOperationResult::CopyCompleted { copied_dests, .. } =
                receiver.try_recv().unwrap()
            else {
                panic!("Missing destination refresh");
            };
            assert!(copied_dests.contains(&partial));
            assert_eq!(copied_dests.contains(&target.join("other.txt")), !moving);
            assert_eq!(copied_dests.len(), if moving { 1 } else { 2 });
            if moving {
                assert!(matches!(
                    receiver.try_recv().unwrap(),
                    FileOperationResult::UndoRecorded(crate::domain::undo::UndoEntry::Move {
                        items, left_behind: 1,
                    }) if items.len() == 1 && items[0].from == good
                ));
            }
        }
    }

    #[test]
    fn preparation_failure_identifies_only_the_item_that_stopped_the_batch() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("target");
        let good = root.path().join("other.txt");
        let missing = root.path().join("missing.txt");
        fs::create_dir(&target).unwrap();
        fs::write(&good, b"ok").unwrap();
        for moving in [false, true] {
            let runtime = CopyRuntime::default();
            let paths = vec![good.clone(), missing.clone()];
            let validated = validate(&paths, &target);
            let job = if moving {
                runtime.start_move(paths, target.clone())
            } else {
                runtime.start(paths, target.clone())
            };
            let (summary, outcome, _) = run(&job.operation, validated);
            assert!(summary.is_none());
            assert_eq!(outcome.kind, OutcomeKind::Failed);
            let Some(OperationText::TransferFailures(items)) = outcome.message else {
                panic!("missing preparation diagnostic");
            };
            assert_eq!(items.len(), 1);
            assert!(items[0].path.ends_with("missing.txt"));
            assert!(!items[0].reason.is_empty());
            assert!(!target.join("other.txt").exists());
        }
    }
}
