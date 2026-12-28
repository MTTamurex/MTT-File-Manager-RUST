//! Manual Move/MoveBatch only. Organizer and virtual transfers stay unchanged.
use super::native_transfer::{self, watcher_path};
use super::{FileOperationRequest, FileOperationResult};
use crate::infrastructure::copy_engine::CopyRuntime;
use crate::infrastructure::windows::file_flags::WriteCompletion;
use crate::infrastructure::windows::shell_operations::comparable_path;
use mtt_copy_engine::Summary;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{atomic::Ordering, mpsc::Sender, Arc};

/// CopyCompleted clears tags recursively. Confirmed moves already transferred
/// their tags through MoveBatchCompleted, including an atomic directory rename.
fn retained_copies(
    destinations: Vec<PathBuf>,
    pairs: &[(PathBuf, PathBuf)],
    complete: bool,
) -> Vec<PathBuf> {
    if complete || destinations.is_empty() {
        return Vec::new();
    }
    // Partial jobs may contain both retained copies and confirmed moves inside
    // a newly created root. Clearing that root would also clear the moved files.
    let mut protected = HashSet::new();
    for (_, path) in pairs {
        for ancestor in path.ancestors() {
            if !protected.insert(ancestor) {
                break;
            }
        }
    }
    destinations
        .into_iter()
        .map(watcher_path)
        .filter(|path| !protected.contains(path.as_path()))
        .collect()
}

/// Build only the UI events here, after collecting the engine paths for Undo.
fn completions(
    paths: &[PathBuf],
    destination: &Path,
    summary: Summary,
    complete: bool,
    token: Option<u64>,
    completed_at: WriteCompletion,
) -> [FileOperationResult; 2] {
    let watcher_pair = |(source, target)| (watcher_path(source), watcher_path(target));
    let pairs: Vec<_> = summary.moved_pairs.into_iter().map(watcher_pair).collect();
    let copied_dests = retained_copies(summary.destinations, &pairs, complete);
    // Deduplicate before cloning a shared parent, then fold any aliases from
    // the request and the validated sources without sorting the batch.
    let mut parents = HashSet::new();
    let mut reported = HashSet::new();
    let source_folders = paths
        .iter()
        .chain(pairs.iter().map(|(source, _)| source))
        .filter_map(|path| path.parent())
        .filter(|folder| parents.insert(*folder))
        .map(|folder| watcher_path(folder.to_owned()))
        .filter(|folder| reported.insert(folder.clone()))
        .collect();

    let dest_folder = watcher_path(destination.to_owned());
    let moved = FileOperationResult::MoveBatchCompleted {
        source_folders,
        dest_folder: dest_folder.clone(),
        moved_files: pairs.iter().map(|(source, _)| source.clone()).collect(),
        known_moved_pairs: pairs,
        fast_moved_directory: summary.fast_moved_directory.map(watcher_pair),
        clipboard_paste_token: token.filter(|_| complete),
        completed_at,
    };
    [
        moved.with_merged_directories(summary.merged_directories),
        FileOperationResult::CopyCompleted {
            dest_folder,
            copied_dests,
            completed_at,
        },
    ]
}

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
    let mut occupied = super::undo_moves::occupied_destinations(paths, &target);
    // The engine reports submitted (validated) sources. Keep the user's
    // original spelling for Undo, even when validation resolved a parent.
    let requested: HashMap<_, _> = validated
        .as_ref()
        .map(|(sources, _)| sources.iter().cloned().zip(paths).collect())
        .unwrap_or_default();
    let job = runtime.start_move(paths.to_vec(), destination.clone());
    let _monitor =
        crate::infrastructure::copy_engine::diagnostics::Monitor::start(job.operation.clone());
    let (result, outcome, completed_at) = native_transfer::run(&job.operation, validated);
    let complete = result.as_ref().is_some_and(|summary| {
        !summary.cancelled
            && summary.failures == 0
            && summary.items_skipped == 0
            && summary.sources_retained == 0
    });
    let summary = result.unwrap_or_default();
    // Conflicts can appear after the initial probe. Keep confirmed pairs in
    // the count even when Undo must leave their destinations in place.
    occupied.extend(
        summary
            .replaced_roots
            .iter()
            .chain(&summary.merged_directories)
            .map(|path| comparable_path(path)),
    );
    let undoable = requested_moves(requested, &summary);
    let partly_moved = if complete {
        0
    } else {
        partial_roots(&target, &summary).saturating_sub(undoable.len())
    };
    // Send even for partial/cancelled jobs. Only identity-confirmed removals may
    // remap tags/caches. Publication alone is not a completed source movement.
    for event in completions(paths, destination, summary, complete, token, completed_at) {
        let _ = sender.send(event);
    }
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

/// The engine reports directory removals too. A missing source alone cannot
/// authorize Undo to move an unrelated occupant of a guessed destination.
fn requested_moves(
    mut requested: HashMap<PathBuf, &PathBuf>,
    summary: &Summary,
) -> Vec<(PathBuf, PathBuf)> {
    summary
        .fast_moved_directory
        .iter()
        .chain(&summary.moved_pairs)
        .filter_map(|(source, target)| Some((requested.remove(source)?.clone(), target.clone())))
        .collect()
}

/// Count published or moved roots once, including copies whose source stayed.
/// The engine counts changed merges, including empty children created before
/// cancellation, separately from the listings prepared for refresh.
fn partial_roots(target: &Path, summary: &Summary) -> usize {
    let target = watcher_path(target.to_owned());
    let mut roots = HashSet::new();
    for path in summary
        .destinations
        .iter()
        .chain(summary.moved_pairs.iter().map(|(_, path)| path))
    {
        let converted;
        let relative = match path.strip_prefix(&target) {
            Ok(relative) => relative,
            Err(_) => {
                converted = watcher_path(path.clone());
                let Ok(relative) = converted.strip_prefix(&target) else {
                    continue;
                };
                relative
            }
        };
        if let Some(name) = relative.iter().next() {
            if !roots.contains(name) {
                roots.insert(name.to_owned());
            }
        }
    }
    // A merge's files and confirmed removals are covered by merged_roots.
    // A nested listing can share a name with an independent top-level item.
    for directory in &summary.merged_directories {
        if roots.is_empty() {
            break;
        }
        let (Some(parent), Some(name)) = (directory.parent(), directory.file_name()) else {
            continue;
        };
        if roots.contains(name)
            && (parent == target.as_path() || watcher_path(parent.to_owned()) == target)
        {
            roots.remove(name);
        }
    }
    roots.len() + summary.merged_roots
}

#[cfg(test)]
mod conflict_undo_tests;
#[cfg(test)]
mod tests;
