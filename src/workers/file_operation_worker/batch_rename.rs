//! Executes a batch rename in an order where items can take each other's names.

use super::{sanitize_operation_path, FileOperationResult, SendHwnd};
use crate::app::batch_rename::{
    check_before_rename, order_batch_renames, temporary_name, PlannedRename,
};
use crate::domain::undo::{OperationOrigin, RenamedItem, UndoEntry};
use crate::infrastructure::windows::shell_operations;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

enum StepError {
    InvalidName,
    Failed,
    TimedOut,
}

#[derive(Default)]
struct Outcomes {
    renamed: Vec<RenamedItem>,
    invalid_names: usize,
    failed: usize,
    timed_out: usize,
    left_temporary: Vec<String>,
}

impl Outcomes {
    /// `source` is the item's path before the batch, not a temporary name.
    fn record(&mut self, source: &Path, result: &Result<PathBuf, StepError>) {
        match result {
            Ok(destination) => self.renamed.push(RenamedItem {
                from: source.to_owned(),
                to: destination.clone(),
                identity: shell_operations::item_identity(destination).ok(),
            }),
            Err(StepError::InvalidName) => self.invalid_names += 1,
            Err(StepError::Failed) => self.failed += 1,
            Err(StepError::TimedOut) => self.timed_out += 1,
        }
    }

    fn report(self, origin: OperationOrigin, sender: &Sender<FileOperationResult>) {
        if !self.renamed.is_empty() {
            let count = self.renamed.len();
            if origin == OperationOrigin::User {
                let _ = sender.send(FileOperationResult::UndoRecorded(UndoEntry::Rename(
                    self.renamed,
                )));
            }
            let _ = sender.send(FileOperationResult::RenameBatchCompleted { count, origin });
        }
        // Undo fails mostly because the previous name was taken meanwhile.
        let failed_key = match origin {
            OperationOrigin::User => "operations.error_cancelled",
            OperationOrigin::Undo => "undo.rename_failed",
        };
        let failures = [
            (self.invalid_names, "operations.error_invalid_name"),
            (self.failed, failed_key),
            (self.timed_out, "batch_rename.destination_check_timeout"),
        ];
        for (count, key) in failures {
            if count > 0 {
                let _ = sender.send(FileOperationResult::OperationFailed {
                    message: rust_i18n::t!(key, count = count).to_string(),
                });
            }
        }
        if !self.left_temporary.is_empty() {
            let _ = sender.send(FileOperationResult::OperationFailed {
                message: rust_i18n::t!(
                    "batch_rename.temporary_name_left",
                    names = self.left_temporary.join(", ")
                )
                .to_string(),
            });
        }
    }
}

pub(super) fn handle_rename_batch(
    renames: Vec<(PathBuf, String)>,
    hwnd: SendHwnd,
    origin: OperationOrigin,
    result_sender: &Sender<FileOperationResult>,
) {
    let mut completed = 0;
    let outcomes = execute(
        &renames,
        |path, name| rename_step(path, name, &hwnd, result_sender),
        |index| {
            completed += 1;
            let _ = result_sender.send(FileOperationResult::RenameBatchProgress {
                completed,
                total: renames.len(),
                current_name: renames[index].1.clone(),
            });
        },
    );
    outcomes.report(origin, result_sender);
}

/// Runs the planned steps. `finished` is called once per item, after its
/// final step or its failure.
fn execute(
    renames: &[(PathBuf, String)],
    rename: impl Fn(&Path, &str) -> Result<PathBuf, StepError>,
    mut finished: impl FnMut(usize),
) -> Outcomes {
    let mut outcomes = Outcomes::default();
    let mut parked = HashMap::new();

    for step in order_batch_renames(renames) {
        let index = match step {
            PlannedRename::Direct(index) => {
                let (source, name) = &renames[index];
                outcomes.record(source, &rename(source, name));
                index
            }
            PlannedRename::Park(index) => {
                let source = &renames[index].0;
                match rename(source, &temporary_name()) {
                    Ok(temporary) => {
                        parked.insert(index, temporary);
                        continue;
                    }
                    Err(error) => {
                        outcomes.record(source, &Err(error));
                        index
                    }
                }
            }
            PlannedRename::Unpark(index) => {
                // A failed park was already reported.
                let Some(temporary) = parked.remove(&index) else {
                    continue;
                };
                let (source, name) = &renames[index];
                let result = rename(&temporary, name);
                if result.is_err() && !restore(&temporary, source, &rename) {
                    let left = temporary.file_name().unwrap_or_default();
                    outcomes
                        .left_temporary
                        .push(left.to_string_lossy().into_owned());
                }
                outcomes.record(source, &result);
                index
            }
        };
        finished(index);
    }
    outcomes
}

/// Gives a parked item its original name back when its final name stayed
/// occupied, for example because another step of its cycle failed. Only cycle
/// members are parked, and each one's name is another item's new name, so it
/// is always valid UTF-8.
fn restore(
    temporary: &Path,
    source: &Path,
    rename: &impl Fn(&Path, &str) -> Result<PathBuf, StepError>,
) -> bool {
    source
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| rename(temporary, name).is_ok())
}

/// Renames one item and reports it, so the app can move its tags, cache
/// entries and selection one real step at a time.
fn rename_step(
    path: &Path,
    new_name: &str,
    hwnd: &SendHwnd,
    result_sender: &Sender<FileOperationResult>,
) -> Result<PathBuf, StepError> {
    if crate::domain::organizer_conflict::validate_organizer_conflict_name(new_name).is_err() {
        return Err(StepError::InvalidName);
    }
    match check_batch_rename_paths(path.to_owned(), new_name.to_owned()) {
        Some(Some((path, destination)))
            if shell_operations::rename_to_with_shell_after_destination_check(
                &path,
                &destination,
                hwnd.0,
            ) =>
        {
            if let Some(parent_folder) = path.parent().map(Path::to_path_buf) {
                let _ = result_sender.send(FileOperationResult::RenameCompleted {
                    path,
                    new_name: new_name.to_owned(),
                    parent_folder,
                });
            }
            Ok(destination)
        }
        Some(_) => Err(StepError::Failed),
        None => Err(StepError::TimedOut),
    }
}

fn check_batch_rename_paths(path: PathBuf, new_name: String) -> Option<Option<(PathBuf, PathBuf)>> {
    check_before_rename(path, move |path, deadline| {
        let valid_path = match sanitize_operation_path(&path) {
            Ok(path) => path,
            Err(error) => {
                log::warn!("[SECURITY] Batch rename blocked item: {error}");
                return None;
            }
        };
        if crate::infrastructure::windows::is_drive_root_path(&valid_path)
            || std::time::Instant::now() >= deadline
            || !shell_operations::batch_rename_source_available(&valid_path)
        {
            return None;
        }
        let destination = valid_path.with_file_name(new_name);
        if std::time::Instant::now() >= deadline
            || !shell_operations::batch_rename_path_lengths_supported(&valid_path, &destination)
            || shell_operations::rename_destination_unavailable(&valid_path, &destination)
        {
            return None;
        }
        Some((valid_path, destination))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::HWND;

    fn run(renames: Vec<(PathBuf, String)>) -> Vec<FileOperationResult> {
        run_from(renames, OperationOrigin::User)
    }

    fn run_from(
        renames: Vec<(PathBuf, String)>,
        origin: OperationOrigin,
    ) -> Vec<FileOperationResult> {
        let (sender, receiver) = std::sync::mpsc::channel();
        handle_rename_batch(renames, SendHwnd(HWND::default()), origin, &sender);
        receiver.try_iter().collect()
    }

    fn recorded(events: &[FileOperationResult]) -> Vec<&UndoEntry> {
        events
            .iter()
            .filter_map(|event| match event {
                FileOperationResult::UndoRecorded(entry) => Some(entry),
                _ => None,
            })
            .collect()
    }

    fn names(directory: &Path) -> Vec<String> {
        let mut names: Vec<_> = directory
            .read_dir()
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn batch_rename_accepts_a_case_only_change_in_a_long_path() {
        let root = tempfile::tempdir().unwrap();
        let directory = root
            .path()
            .join("subdir".repeat(22))
            .join("subdir".repeat(22));
        std::fs::create_dir_all(&directory).unwrap();
        let source = directory.join("file.txt");
        std::fs::write(&source, b"contents").unwrap();

        let mut state = crate::app::batch_rename::BatchRenameState::new(vec![source.clone()]);
        state.edit_individually = true;
        state.individual_names.insert(source, "File.txt".into());
        let preview = state.compute_preview();
        assert_eq!(
            preview[0].status,
            crate::app::batch_rename::PreviewStatus::Ready
        );
        let events = run(preview
            .into_iter()
            .map(|row| (row.source, row.new_name))
            .collect());

        assert!(events.iter().any(|event| matches!(
            event,
            FileOperationResult::RenameBatchCompleted { count: 1, .. }
        )));
        assert_eq!(names(&directory), ["File.txt"]);
    }

    #[test]
    fn swapped_names_reach_their_destinations_through_one_temporary_step() {
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("first.txt");
        let second = directory.path().join("second.txt");
        std::fs::write(&first, b"1").unwrap();
        std::fs::write(&second, b"2").unwrap();

        let events = run(vec![
            (first.clone(), "second.txt".into()),
            (second.clone(), "first.txt".into()),
        ]);

        assert_eq!(names(directory.path()), ["first.txt", "second.txt"]);
        assert_eq!(std::fs::read(&first).unwrap(), b"2");
        assert_eq!(std::fs::read(&second).unwrap(), b"1");
        let steps = events
            .iter()
            .filter(|event| matches!(event, FileOperationResult::RenameCompleted { .. }))
            .count();
        assert_eq!(steps, 3, "every real rename, including the temporary one");
        assert!(events.iter().any(|event| matches!(
            event,
            FileOperationResult::RenameBatchCompleted { count: 2, .. }
        )));
        let [UndoEntry::Rename(items)] = recorded(&events)[..] else {
            panic!("one rename entry expected");
        };
        let mut pairs: Vec<_> = items
            .iter()
            .map(|item| (item.from.clone(), item.to.clone()))
            .collect();
        pairs.sort();
        assert_eq!(
            pairs,
            [(first.clone(), second.clone()), (second, first)],
            "undo sees each item's original path, never the temporary name"
        );
    }

    #[test]
    fn a_batch_run_by_undo_records_no_new_undo_entry() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("renamed.txt");
        std::fs::write(&source, b"1").unwrap();

        let events = run_from(vec![(source, "original.txt".into())], OperationOrigin::Undo);

        assert_eq!(names(directory.path()), ["original.txt"]);
        assert!(recorded(&events).is_empty());
        assert!(events.iter().any(|event| matches!(
            event,
            FileOperationResult::RenameBatchCompleted {
                count: 1,
                origin: OperationOrigin::Undo,
            }
        )));
    }

    #[test]
    fn undo_never_replaces_an_item_that_took_the_previous_name() {
        let directory = tempfile::tempdir().unwrap();
        let renamed = directory.path().join("renamed.txt");
        let newcomer = directory.path().join("original.txt");
        std::fs::write(&renamed, b"renamed").unwrap();
        std::fs::write(&newcomer, b"newcomer").unwrap();

        let events = run_from(
            vec![(renamed.clone(), "original.txt".into())],
            OperationOrigin::Undo,
        );

        assert_eq!(std::fs::read(&renamed).unwrap(), b"renamed");
        assert_eq!(std::fs::read(&newcomer).unwrap(), b"newcomer");
        let expected = rust_i18n::t!("undo.rename_failed", count = 1).to_string();
        let messages: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                FileOperationResult::OperationFailed { message } => Some(message.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(messages, [expected.as_str()]);
    }

    #[test]
    fn undoing_a_swap_restores_both_contents() {
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("first.txt");
        let second = directory.path().join("second.txt");
        std::fs::write(&first, b"1").unwrap();
        std::fs::write(&second, b"2").unwrap();
        let events = run(vec![
            (first.clone(), "second.txt".into()),
            (second.clone(), "first.txt".into()),
        ]);
        let [UndoEntry::Rename(items)] = recorded(&events)[..] else {
            panic!("one rename entry expected");
        };

        run_from(
            crate::domain::undo::reverse_renames(items),
            OperationOrigin::Undo,
        );

        assert_eq!(std::fs::read(&first).unwrap(), b"1");
        assert_eq!(std::fs::read(&second).unwrap(), b"2");
    }

    /// A swap of `first.txt` and `second.txt` in which every rename out of
    /// `second.txt` fails, plus any rename that `also_fails` rejects.
    fn broken_swap(also_fails: impl Fn(&str) -> bool) -> (Outcomes, Vec<String>) {
        use std::cell::RefCell;
        use std::collections::BTreeSet;
        let folder = Path::new(r"C:\folder");
        let files = RefCell::new(BTreeSet::from([
            "first.txt".to_owned(),
            "second.txt".into(),
        ]));
        let renames = [
            (folder.join("first.txt"), "second.txt".to_owned()),
            (folder.join("second.txt"), "first.txt".to_owned()),
        ];
        let outcomes = execute(
            &renames,
            |path, name| {
                let from = path.file_name().unwrap().to_str().unwrap().to_owned();
                let mut files = files.borrow_mut();
                if from == "second.txt" || also_fails(name) || files.contains(name) {
                    return Err(StepError::Failed);
                }
                files.remove(&from);
                files.insert(name.to_owned());
                Ok(path.with_file_name(name))
            },
            |_| {},
        );
        (outcomes, files.into_inner().into_iter().collect())
    }

    #[test]
    fn a_parked_item_gets_its_name_back_when_its_cycle_breaks() {
        let (outcomes, files) = broken_swap(|_| false);
        assert_eq!(files, ["first.txt", "second.txt"]);
        assert_eq!((outcomes.renamed.len(), outcomes.failed), (0, 2));
        assert!(outcomes.left_temporary.is_empty());
    }

    #[test]
    fn a_parked_item_that_cannot_be_restored_is_reported() {
        let (outcomes, files) = broken_swap(|name| name == "first.txt");
        assert_eq!(outcomes.left_temporary.len(), 1);
        assert!(files.contains(&outcomes.left_temporary[0]));
        assert!(!files.contains(&"first.txt".to_owned()));
    }
}
