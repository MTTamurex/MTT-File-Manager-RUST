//! Executes a batch rename in an order where items can take each other's names.

use super::{sanitize_operation_path, FileOperationResult, SendHwnd};
use crate::app::batch_rename::{
    check_before_rename, order_batch_renames, temporary_name, PlannedRename,
};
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
    renamed: usize,
    invalid_names: usize,
    failed: usize,
    timed_out: usize,
    left_temporary: Vec<String>,
}

impl Outcomes {
    fn record(&mut self, result: &Result<PathBuf, StepError>) {
        match result {
            Ok(_) => self.renamed += 1,
            Err(StepError::InvalidName) => self.invalid_names += 1,
            Err(StepError::Failed) => self.failed += 1,
            Err(StepError::TimedOut) => self.timed_out += 1,
        }
    }

    fn report(self, sender: &Sender<FileOperationResult>) {
        if self.renamed > 0 {
            let _ = sender.send(FileOperationResult::RenameBatchCompleted {
                count: self.renamed,
            });
        }
        let failures = [
            (self.invalid_names, "operations.error_invalid_name"),
            (self.failed, "operations.error_cancelled"),
            (self.timed_out, "batch_rename.destination_check_timeout"),
        ];
        for (count, key) in failures {
            if count > 0 {
                let _ = sender.send(FileOperationResult::OperationFailed {
                    message: rust_i18n::t!(key).to_string(),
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
    outcomes.report(result_sender);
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
                outcomes.record(&rename(source, name));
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
                        outcomes.record(&Err(error));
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
                outcomes.record(&result);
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
        let (sender, receiver) = std::sync::mpsc::channel();
        handle_rename_batch(renames, SendHwnd(HWND::default()), &sender);
        receiver.try_iter().collect()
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
            FileOperationResult::RenameBatchCompleted { count: 1 }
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
            FileOperationResult::RenameBatchCompleted { count: 2 }
        )));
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
        assert_eq!((outcomes.renamed, outcomes.failed), (0, 2));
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
