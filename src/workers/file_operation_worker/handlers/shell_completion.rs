//! A Shell success can include skipped items and conflict renames. Only a
//! previously free, unambiguous name can authorize recursive UI cleanup.
use super::super::{
    batch_outcome,
    native_transfer::{watcher_path, watcher_paths},
    undo_copies, undo_moves, FileOperationResult,
};
use crate::infrastructure::windows::file_flags::WriteCompletion;
use crate::infrastructure::windows::shell_operations::{
    comparable_path, RenameDestinationKey, ShellTransferOutcome,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

type Pair = (PathBuf, PathBuf);

pub(super) fn new_destination(source: &Path, folder: &Path) -> Option<PathBuf> {
    let target = folder.join(source.file_name()?);
    // A dangling link occupies the name. Only NotFound proves it was free.
    batch_outcome::definitely_absent(&target).then_some(target)
}

pub(super) fn new_pairs(paths: &[PathBuf], folder: &Path) -> Vec<Pair> {
    // Count all requests before filtering by source metadata or completion.
    // Different source folders can supply the same Windows destination name.
    let mut names = HashMap::<_, usize>::new();
    for name in paths.iter().filter_map(|path| path.file_name()) {
        *names.entry(comparable_path(Path::new(name))).or_default() += 1;
    }
    paths
        .iter()
        .filter_map(|source| {
            let key = comparable_path(Path::new(source.file_name()?));
            if names.get(&key) != Some(&1) {
                return None;
            }
            new_destination(source, folder).map(|target| (source.clone(), target))
        })
        .collect()
}

// The Shell's lookup key lowercases lossy text. Distinct UTF-16 names can
// share it, so check differing spellings ordinally after removing DOS/UNC prefixes.
fn same_path(candidate: &Path, reported: &Path) -> bool {
    let ordinal = |path: &Path| RenameDestinationKey::new(&watcher_path(path.to_owned()));
    candidate == reported || ordinal(candidate) == ordinal(reported)
}

/// Only preflight can add candidates. PreCopyItem/PreMoveItem can extend
/// the set of names excluded from both UI cleanup and Undo.
pub(super) struct Targets<Time = ()> {
    candidates: Vec<Pair>,
    pub(super) occupied: HashSet<String>,
    completed_at: Time,
}

impl Targets {
    pub(super) fn for_copy(paths: &[PathBuf], folder: &Path, has_virtual: bool) -> Self {
        let mut candidates = if has_virtual {
            Vec::new()
        } else {
            new_pairs(paths, folder)
        };
        candidates.retain(|(source, _)| source.metadata().is_ok_and(|m| m.is_file() || m.is_dir()));
        Self::probe(paths, folder, candidates)
    }

    pub(super) fn for_move(paths: &[PathBuf], folder: &Path) -> Self {
        Self::probe(paths, folder, new_pairs(paths, folder))
    }

    fn probe(paths: &[PathBuf], folder: &Path, candidates: Vec<Pair>) -> Self {
        Self {
            candidates,
            occupied: undo_moves::occupied_destinations(paths, folder),
            completed_at: (),
        }
    }

    /// Capture the cutoff at Shell return, before source checks or Undo can
    /// delay the UI event. Only timestamped targets can emit completions.
    pub(super) fn completed(self, completed_at: WriteCompletion) -> Targets<WriteCompletion> {
        Targets {
            candidates: self.candidates,
            occupied: self.occupied,
            completed_at,
        }
    }
}

impl Targets<WriteCompletion> {
    fn confirm(&mut self, outcome: &ShellTransferOutcome) {
        // A successful Post* at the expected path can also mean merge or replace.
        if !self.occupied.is_empty() {
            self.candidates
                .retain(|(_, target)| !self.occupied.contains(&comparable_path(target)));
        }
        if !outcome.tracked || self.candidates.is_empty() {
            return;
        }
        let mut reported = HashMap::new();
        let mut destinations = HashMap::<_, usize>::new();
        for pair in &outcome.transferred {
            reported
                .entry(comparable_path(&pair.0))
                .and_modify(|entry| *entry = None)
                .or_insert(Some(pair));
            *destinations.entry(comparable_path(&pair.1)).or_default() += 1;
        }
        // Only the intersection is safe. A renamed or missing result cannot
        // confirm the original name, even if that name now exists.
        self.candidates.retain_mut(|(source, target)| {
            let Some(Some((from, to))) = reported.get(&comparable_path(source)) else {
                return false;
            };
            let key = comparable_path(target);
            if destinations.get(&key) != Some(&1)
                || comparable_path(to) != key
                || !same_path(source, from)
                || !same_path(target, to)
            {
                return false;
            }
            target.clone_from(to);
            true
        });
    }

    pub(super) fn finish_copy(
        mut self,
        requested: usize,
        folder: PathBuf,
        outcome: ShellTransferOutcome,
        sender: &Sender<FileOperationResult>,
    ) {
        self.confirm(&outcome);
        let copies: Vec<_> = self.candidates.into_iter().map(|(_, dest)| dest).collect();
        let untracked = undo_copies::untracked_copies(&outcome, requested, &copies);
        // Keep the Shell's original paths and every reported item for Undo,
        // including a successful Keep Both outside the cleanup candidates.
        undo_copies::record_copies(
            outcome
                .transferred
                .into_iter()
                .map(|(_, dest)| dest)
                .collect(),
            untracked,
            &self.occupied,
            self.completed_at.system_time(),
            sender,
        );
        let result = if outcome.succeeded {
            FileOperationResult::CopyCompleted {
                completed_at: self.completed_at,
                dest_folder: watcher_path(folder),
                copied_dests: watcher_paths(copies),
            }
        } else {
            FileOperationResult::OperationFailed {
                message: rust_i18n::t!("operations.error_cancelled").to_string(),
            }
        };
        let _ = sender.send(result);
    }

    fn record_moves(
        mut self,
        sources: &[PathBuf],
        outcome: ShellTransferOutcome,
        sender: &Sender<FileOperationResult>,
    ) -> Vec<Pair> {
        self.confirm(&outcome);
        let untracked = undo_moves::unreported_moves(sources, &outcome.transferred);
        undo_moves::record_moves(outcome.transferred, untracked, &self.occupied, sender);
        let moved: HashSet<_> = sources.iter().collect();
        self.candidates
            .into_iter()
            .filter(|(source, _)| moved.contains(source))
            .map(|(from, to)| (watcher_path(from), watcher_path(to)))
            .collect()
    }

    pub(super) fn finish_move(
        self,
        source: PathBuf,
        folder: PathBuf,
        outcome: ShellTransferOutcome,
        sender: &Sender<FileOperationResult>,
    ) {
        let success = outcome.succeeded;
        let completed_at = self.completed_at;
        let moved_dest = self
            .record_moves(std::slice::from_ref(&source), outcome, sender)
            .pop()
            .map(|(_, dest)| dest);
        if !success {
            let _ = sender.send(FileOperationResult::OperationFailed {
                message: rust_i18n::t!("operations.error_cancelled").to_string(),
            });
        } else if let Some(parent) = source.parent() {
            let _ = sender.send(FileOperationResult::MoveCompleted {
                completed_at,
                source_folder: watcher_path(parent.to_owned()),
                dest_folder: watcher_path(folder),
                source_path: watcher_path(source),
                moved_dest,
            });
        }
    }

    pub(super) fn finish_move_batch(
        self,
        source_folders: HashSet<PathBuf>,
        folder: PathBuf,
        moved_files: Vec<PathBuf>,
        clipboard_paste_token: Option<u64>,
        outcome: ShellTransferOutcome,
        sender: &Sender<FileOperationResult>,
    ) {
        let completed_at = self.completed_at;
        let known_moved_pairs = self.record_moves(&moved_files, outcome, sender);
        if !moved_files.is_empty() && !source_folders.is_empty() {
            let _ = sender.send(FileOperationResult::MoveBatchCompleted {
                completed_at,
                source_folders: source_folders.into_iter().map(watcher_path).collect(),
                dest_folder: watcher_path(folder),
                moved_files: watcher_paths(moved_files),
                known_moved_pairs,
                fast_moved_directory: None,
                clipboard_paste_token,
            });
        }
    }
}

#[cfg(test)]
mod tests;
