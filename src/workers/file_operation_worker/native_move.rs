//! Manual Move/MoveBatch only. Organizer and virtual transfers stay unchanged.
use super::{native_transfer, FileOperationRequest, FileOperationResult};
use crate::infrastructure::copy_engine::CopyRuntime;
use crate::infrastructure::windows::shell_operations::comparable_path;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{atomic::Ordering, mpsc::Sender, Arc};

pub(super) fn try_handle(
    request: &FileOperationRequest,
    sender: &Sender<FileOperationResult>,
    runtime: &Arc<CopyRuntime>,
) -> bool {
    if !runtime.enabled.load(Ordering::Relaxed) {
        return false;
    }
    let (paths, destination, token) = match request {
        FileOperationRequest::Move {
            path, dest_folder, ..
        } => (std::slice::from_ref(path), dest_folder, None),
        FileOperationRequest::MoveBatch {
            paths,
            dest_folder,
            clipboard_paste_token,
            ..
        } => (paths.as_slice(), dest_folder, *clipboard_paste_token),
        _ => return false,
    };
    if !super::shell_transfers::is_filesystem_transfer(paths, destination) {
        return false;
    }
    // The engine refuses links; the Shell moves or copies a selected link
    // itself, as Explorer does.
    if paths
        .iter()
        .any(|path| super::handlers::is_reparse_point(path))
    {
        return false;
    }
    let validated = native_transfer::validate(paths, destination);
    // The engine reports paths under the validated destination.
    let target = validated
        .as_ref()
        .map_or_else(|_| destination.clone(), |(_, target)| target.clone());
    let occupied = super::undo_moves::occupied_destinations(paths, &target);
    let folders: Vec<_> = paths.iter().filter(|path| path.is_dir()).cloned().collect();
    let job = runtime.start_move(paths.to_vec(), destination.clone());
    let _monitor =
        crate::infrastructure::copy_engine::diagnostics::Monitor::start(job.operation.clone());
    let (result, outcome) = native_transfer::run(&job.operation, validated);
    let complete = result.as_ref().is_some_and(|summary| {
        !summary.cancelled
            && summary.failures == 0
            && summary.items_skipped == 0
            && summary.sources_retained == 0
    });
    let pairs = result
        .as_ref()
        .map(|summary| summary.moved_pairs.clone())
        .unwrap_or_default();
    let fast_moved_directory = result
        .as_ref()
        .and_then(|summary| summary.fast_moved_directory.clone());
    let undoable = requested_moves(paths, &target, &folders, &pairs, &fast_moved_directory);
    let partly_moved = partly_moved_folders(&folders, &pairs);
    let mut source_folders: Vec<_> = paths
        .iter()
        .filter_map(|path| path.parent().map(std::path::Path::to_path_buf))
        .collect();
    source_folders.extend(
        pairs
            .iter()
            .filter_map(|(path, _)| path.parent().map(std::path::Path::to_path_buf)),
    );
    source_folders.sort();
    source_folders.dedup();
    // Send even for partial/cancelled jobs. Only identity-confirmed removals may
    // remap tags/caches. Publication alone is not a completed source movement.
    let _ = sender.send(FileOperationResult::MoveBatchCompleted {
        source_folders,
        dest_folder: destination.clone(),
        moved_files: pairs.iter().map(|(source, _)| source.clone()).collect(),
        known_moved_pairs: pairs,
        fast_moved_directory,
        clipboard_paste_token: token.filter(|_| complete),
    });
    // Retained copies and partial roots still need destination view refresh.
    let _ = sender.send(FileOperationResult::CopyCompleted {
        dest_folder: destination.clone(),
        copied_dests: result
            .as_ref()
            .map(|summary| summary.destinations.clone())
            .unwrap_or_default(),
    });
    if !complete {
        if let Some(token) = token {
            let _ = sender.send(FileOperationResult::ClipboardMoveFailed {
                token,
                message: rust_i18n::t!("move_engine.incomplete").to_string(),
            });
        }
    }
    super::undo_moves::record_moves(undoable, partly_moved, &occupied, sender);
    job.finish(outcome);
    true
}

/// The requested items the engine moved, as `(source, final path)`. Files
/// are reported one by one, so a folder counts as moved when it left its
/// source; `record_moves` keeps it only if its target was free before.
fn requested_moves(
    paths: &[PathBuf],
    destination: &Path,
    folders: &[PathBuf],
    pairs: &[(PathBuf, PathBuf)],
    fast_moved_directory: &Option<(PathBuf, PathBuf)>,
) -> Vec<(PathBuf, PathBuf)> {
    // `pairs` lists every moved file, so look the requested items up by key.
    let by_key: HashMap<String, &PathBuf> = paths
        .iter()
        .map(|path| (comparable_path(path), path))
        .collect();
    let requested = |path: &Path| {
        by_key
            .get(&comparable_path(path))
            .map(|path| (*path).clone())
    };
    let reported = fast_moved_directory
        .iter()
        .chain(pairs)
        .filter_map(|(source, target)| Some((requested(source)?, target.clone())));
    let left = folders
        .iter()
        .filter(|folder| !folder.exists())
        .filter_map(|folder| Some((folder.clone(), destination.join(folder.file_name()?))));
    let mut seen = HashSet::new();
    reported
        .chain(left)
        .filter(|(source, _)| seen.insert(source.clone()))
        .collect()
}

/// Requested folders that are still there although some of their files moved.
fn partly_moved_folders(folders: &[PathBuf], pairs: &[(PathBuf, PathBuf)]) -> usize {
    let mut remaining: HashSet<String> = folders
        .iter()
        .filter(|folder| folder.exists())
        .map(|folder| comparable_path(folder))
        .collect();
    let mut partly = 0;
    // Each moved file names its folders through its ancestors, so the check
    // stays linear in the number of moved files.
    for (source, _) in pairs {
        for ancestor in source.ancestors().skip(1) {
            if remaining.remove(&comparable_path(ancestor)) {
                partly += 1;
            }
        }
    }
    partly
}

#[cfg(test)]
mod tests;
