use super::{native_transfer, FileOperationRequest, FileOperationResult};
use crate::infrastructure::copy_engine::CopyRuntime;
use crate::infrastructure::windows::shell_operations::comparable_path;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{mpsc::Sender, Arc};

/// Runs a copy through the MTT engine. `None` when the request is left to
/// the Shell; otherwise whether every item was copied, with nothing failed,
/// skipped or cancelled.
pub(super) fn try_handle(
    request: &FileOperationRequest,
    sender: &Sender<FileOperationResult>,
    runtime: &Arc<CopyRuntime>,
) -> Option<bool> {
    if !runtime.enabled.load(Ordering::Relaxed) {
        return None;
    }
    let (paths, destination) = match request {
        FileOperationRequest::Copy {
            path, dest_folder, ..
        } => (std::slice::from_ref(path), dest_folder),
        FileOperationRequest::CopyBatch {
            paths, dest_folder, ..
        } => (paths.as_slice(), dest_folder),
        _ => return None,
    };
    // Whole mixed batches retain their existing extraction/Shell semantics.
    if !super::shell_transfers::is_filesystem_transfer(paths, destination) {
        return None;
    }
    // The engine refuses links; the Shell moves or copies a selected link
    // itself, as Explorer does.
    if paths
        .iter()
        .any(|path| super::handlers::is_reparse_point(path))
    {
        return None;
    }
    let validated = native_transfer::validate(paths, destination);
    // The engine reports paths under the validated destination.
    let target = validated.as_ref().ok().map(|(_, target)| target.clone());
    let mut occupied = target
        .as_deref()
        .map(|target| super::undo_moves::occupied_destinations(paths, target))
        .unwrap_or_default();
    let job = runtime.start(paths.to_vec(), destination.clone());
    let _monitor =
        crate::infrastructure::copy_engine::diagnostics::Monitor::start(job.operation.clone());
    let (result, outcome, completed_at) = native_transfer::run(&job.operation, validated);
    let clean = outcome.kind == crate::infrastructure::copy_engine::OutcomeKind::Completed
        && result
            .as_ref()
            .is_some_and(|summary| summary.failures == 0 && summary.items_skipped == 0);
    // Refresh even after partial failure/cancellation. Never retry an attempted
    // native job through Shell: some destination files may already exist.
    let summary = result.unwrap_or_default();
    // A target can appear during an earlier conflict. Replace approval
    // excludes it from Undo without counting a failed publication.
    occupied.extend(
        summary
            .replaced_roots
            .iter()
            .map(|path| comparable_path(path)),
    );
    let created = target
        .as_deref()
        .map(|target| top_level(&summary.destinations, target))
        .unwrap_or_default();
    // Undo keeps the engine paths for identity checks. Only the UI uses watcher paths.
    let completion = FileOperationResult::CopyCompleted {
        dest_folder: native_transfer::watcher_path(destination.clone()),
        copied_dests: native_transfer::watcher_paths(summary.destinations),
        completed_at,
    };
    let _ = sender.send(completion.with_merged_directories(summary.merged_directories));
    // Merges still need an undo entry even when no root can be recycled.
    super::undo_copies::record_copies(
        created,
        summary.merged_roots,
        &occupied,
        completed_at.system_time(),
        sender,
    );
    job.finish(outcome);
    Some(clean)
}

/// The engine reports published files and newly created folder roots.
/// Only items placed directly in `target` are candidates for undo.
fn top_level(copied: &[PathBuf], target: &Path) -> Vec<PathBuf> {
    let target = comparable_path(target);
    // Every copied file passes through here, so duplicates are found by key.
    let mut seen = HashSet::new();
    copied
        .iter()
        .filter(|path| {
            path.parent()
                .is_some_and(|parent| comparable_path(parent) == target)
                && seen.insert(comparable_path(path))
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod merge_tests;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::copy_engine::OutcomeKind;
    use std::path::PathBuf;

    #[test]
    fn default_runtime_does_not_intercept_copy() {
        let runtime = Arc::new(CopyRuntime::default());
        let (sender, receiver) = std::sync::mpsc::channel();
        let request = FileOperationRequest::copy_batch(
            vec![PathBuf::from(r"C:\source\file.txt")],
            PathBuf::from(r"D:\target"),
            windows::Win32::Foundation::HWND::default(),
        );
        assert!(try_handle(&request, &sender, &runtime).is_none());
        assert!(receiver.try_recv().is_err());
        assert!(runtime.jobs().is_empty());
    }

    #[test]
    fn enabled_runtime_leaves_moves_deletes_and_virtual_items_unchanged() {
        let runtime = Arc::new(CopyRuntime::default());
        runtime.enabled.store(true, Ordering::Relaxed);
        let (sender, receiver) = std::sync::mpsc::channel();
        let paths = vec![PathBuf::from(r"C:\source\file.txt")];
        let destination = PathBuf::from(r"D:\target");
        let hwnd = windows::Win32::Foundation::HWND::default();
        assert!(try_handle(
            &FileOperationRequest::move_batch(paths.clone(), destination.clone(), hwnd),
            &sender,
            &runtime
        )
        .is_none());
        assert!(try_handle(
            &FileOperationRequest::delete(paths, hwnd),
            &sender,
            &runtime
        )
        .is_none());
        assert!(try_handle(
            &FileOperationRequest::copy_batch(
                vec![PathBuf::from("shell:Downloads")],
                destination,
                hwnd
            ),
            &sender,
            &runtime
        )
        .is_none());
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn enabled_copy_completes_and_skipped_conflict_is_not_retried_through_shell() {
        use crate::infrastructure::windows::shell_operations::item_identity;

        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("file.txt");
        let destination = root.path().join("target");
        std::fs::write(&source, b"source").unwrap();
        std::fs::create_dir(&destination).unwrap();
        let request = FileOperationRequest::copy_batch(
            vec![source.clone()],
            destination.clone(),
            windows::Win32::Foundation::HWND::default(),
        );
        let runtime = Arc::new(CopyRuntime::default());
        runtime.enabled.store(true, Ordering::Relaxed);
        let (sender, receiver) = std::sync::mpsc::channel();
        assert_eq!(try_handle(&request, &sender, &runtime), Some(true));
        let published = destination.join("file.txt");
        assert!(matches!(
            receiver.try_recv().unwrap(),
            FileOperationResult::CopyCompleted { dest_folder, copied_dests, .. }
                if dest_folder == destination && copied_dests == std::slice::from_ref(&published)
        ));
        match receiver.try_recv().unwrap() {
            FileOperationResult::UndoRecorded(crate::domain::undo::UndoEntry::Copy {
                items,
                left_behind: 0,
                ..
            }) => {
                assert_eq!(items.len(), 1);
                assert_eq!(items[0].path, std::fs::canonicalize(&published).unwrap());
                assert_eq!(items[0].identity, item_identity(&published).unwrap());
            }
            _ => panic!("Expected the created copy to be recorded for undo"),
        }
        assert!(receiver.try_recv().is_err());
        assert_eq!(
            std::fs::read(destination.join("file.txt")).unwrap(),
            b"source"
        );
        std::fs::write(destination.join("file.txt"), b"target").unwrap();
        let worker_runtime = runtime.clone();
        let worker_sender = sender.clone();
        let worker =
            std::thread::spawn(move || try_handle(&request, &worker_sender, &worker_runtime));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if let Some((operation, conflict)) =
                runtime.jobs().into_iter().find_map(|(_, operation)| {
                    operation
                        .progress
                        .conflicts
                        .pending()
                        .map(|conflict| (operation, conflict))
                })
            {
                assert!(operation.progress.conflicts.respond(
                    conflict.id,
                    mtt_copy_engine::conflicts::ConflictAction::Skip,
                    false
                ));
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "Copy conflict was not published"
            );
            std::thread::yield_now();
        }
        // A skipped conflict is not a clean copy: the shelf keeps its items.
        assert_eq!(worker.join().unwrap(), Some(false));
        assert!(matches!(
            receiver.try_recv().unwrap(),
            FileOperationResult::CopyCompleted { .. }
        ));
        assert!(receiver.try_recv().is_err());
        assert_eq!(
            runtime.jobs()[1].1.outcome().unwrap().kind,
            OutcomeKind::Completed
        );
        assert_eq!(
            runtime.jobs()[1]
                .1
                .progress
                .items_skipped
                .load(Ordering::Relaxed),
            1
        );
        assert_eq!(
            std::fs::read(destination.join("file.txt")).unwrap(),
            b"target"
        );
        assert_eq!(std::fs::read(source).unwrap(), b"source");
        assert_eq!(runtime.jobs().len(), 2);
    }

    #[test]
    fn mixed_archive_batch_stays_on_existing_extraction_path() {
        let root = tempfile::tempdir().unwrap();
        let archive = root.path().join("archive.zip");
        let regular = root.path().join("file.txt");
        let destination = root.path().join("target");
        std::fs::write(&archive, b"fixture").unwrap();
        std::fs::write(&regular, b"source").unwrap();
        std::fs::create_dir(&destination).unwrap();
        let request = FileOperationRequest::copy_batch(
            vec![regular, archive.join("entry.txt")],
            destination.clone(),
            windows::Win32::Foundation::HWND::default(),
        );
        let runtime = Arc::new(CopyRuntime::default());
        runtime.enabled.store(true, Ordering::Relaxed);
        let (sender, receiver) = std::sync::mpsc::channel();
        assert!(try_handle(&request, &sender, &runtime).is_none());
        assert!(receiver.try_recv().is_err());
        assert_eq!(std::fs::read_dir(destination).unwrap().count(), 0);
    }

    #[test]
    fn only_items_placed_directly_in_the_target_count_as_created() {
        let target = PathBuf::from(r"C:\target");
        let copied = vec![
            target.join("folder"),
            target.join("folder").join("inner.txt"),
            target.join("file (2).txt"),
            target.join("file (2).txt"),
        ];
        assert_eq!(
            top_level(&copied, &target),
            [target.join("folder"), target.join("file (2).txt")]
        );
    }
}
