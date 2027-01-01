//! Dedicated worker for native archive extraction.
//!
//! Runs on its own thread so that long-running CPU/IO-bound extraction does not
//! block the file-operation worker queue (delete, rename, paste, properties, etc.).

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender};

use crate::app::dual_panel::ActivePanel;
use crate::domain::undo::UndoEntry;
use crate::infrastructure::archive_extract::{
    self, ExtractionCancelFlag, ExtractionFailure, ExtractionProblem, SharedExtractionProgress,
};
use crate::infrastructure::diagnostic_logger::{diag_error, field_label};
use crate::infrastructure::windows::file_flags::WriteCompletion;
use crate::workers::file_operation_worker::FileOperationResult;

pub(crate) struct ExtractAllRequest {
    pub archive: PathBuf,
    pub dest_folder: PathBuf,
    pub open_in: Option<ActivePanel>,
}

/// Request sent from the file-operation worker to the archive extraction worker.
pub(crate) enum ArchiveExtractionRequest {
    ExtractAll(ExtractAllRequest),
    Copy {
        paths: Vec<PathBuf>,
        dest_folder: PathBuf,
        copied_dests: Vec<PathBuf>,
    },
    MoveSingle {
        paths: Vec<PathBuf>,
        dest_folder: PathBuf,
        source_folder: PathBuf,
        moved_dest: Option<PathBuf>,
    },
    MoveBatch {
        paths: Vec<PathBuf>,
        dest_folder: PathBuf,
        source_folders: Vec<PathBuf>,
        moved_files: Vec<PathBuf>,
        known_moved_pairs: Vec<(PathBuf, PathBuf)>,
        clipboard_paste_token: Option<u64>,
    },
}

impl ArchiveExtractionRequest {
    fn extract(
        &self,
        progress: &SharedExtractionProgress,
        cancel: &ExtractionCancelFlag,
    ) -> Result<(), ExtractionFailure> {
        let (paths, destination) = match self {
            Self::ExtractAll(request) => {
                return archive_extract::extract_all(
                    &request.archive,
                    &request.dest_folder,
                    progress,
                    cancel,
                );
            }
            Self::Copy {
                paths, dest_folder, ..
            }
            | Self::MoveSingle {
                paths, dest_folder, ..
            }
            | Self::MoveBatch {
                paths, dest_folder, ..
            } => (paths, dest_folder),
        };
        archive_extract::extract_files_from_archive(paths, destination, progress, cancel)
    }

    /// Extraction does not report the names it writes, so none of its items
    /// can be undone. Its entry is recorded anyway, even after a cancel that
    /// may have written some, so Ctrl+Z says so instead of silently undoing
    /// an older operation.
    fn undo_entry(&self) -> UndoEntry {
        let left_behind = match self {
            Self::ExtractAll(_) => 1,
            Self::Copy { paths, .. } => paths.len(),
            Self::MoveSingle { paths, .. } | Self::MoveBatch { paths, .. } => {
                return UndoEntry::Move {
                    items: Vec::new(),
                    left_behind: paths.len(),
                };
            }
        };
        UndoEntry::Copy {
            items: Vec::new(),
            left_behind,
            finished_at: std::time::SystemTime::now(),
        }
    }
}

fn failure_message(failure: ExtractionFailure) -> String {
    let cause = match failure.problem {
        ExtractionProblem::Cancelled => rust_i18n::t!("operations.extract_cancelled"),
        ExtractionProblem::Limit => rust_i18n::t!("operations.extract_limit"),
        ExtractionProblem::InvalidArchive => rust_i18n::t!("operations.extract_invalid"),
        ExtractionProblem::Zone => rust_i18n::t!("operations.extract_zone"),
        ExtractionProblem::Io => rust_i18n::t!("operations.extract_io"),
    };
    if failure.completed == 0 {
        cause.to_string()
    } else {
        rust_i18n::t!(
            "operations.extract_partial",
            cause = cause,
            count = failure.completed
        )
        .to_string()
    }
}

/// Starts the archive extraction worker thread.
///
/// The worker processes one extraction request at a time. It shares the same
/// `SharedExtractionProgress` and `ExtractionCancelFlag` with the UI, so the
/// existing extraction toast and cancel button work without modification.
pub(crate) fn start_archive_extraction_worker(
    receiver: Receiver<ArchiveExtractionRequest>,
    result_sender: Sender<FileOperationResult>,
    extraction_progress: SharedExtractionProgress,
    extraction_cancel: ExtractionCancelFlag,
) {
    let spawn_result = crate::spawn_named("archive-extract-worker", move || {
        while let Ok(request) = receiver.recv() {
            // Reset cancel flag at the start of each extraction job only.
            extraction_cancel.store(false, Ordering::Relaxed);

            let progress = extraction_progress.clone();
            let cancel = extraction_cancel.clone();
            let undo_entry = request.undo_entry();

            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let result = request.extract(&progress, &cancel);
                let completed_at = WriteCompletion::now();
                match (request, result) {
                    (ArchiveExtractionRequest::ExtractAll(request), result) => {
                        let _ = result_sender.send(FileOperationResult::ExtractionFinished {
                            dest_folder: request.dest_folder,
                            result: result.map(|()| request.open_in).map_err(failure_message),
                        });
                    }
                    (_, Err(failure)) => {
                        let _ = result_sender.send(FileOperationResult::OperationFailed {
                            message: failure_message(failure),
                        });
                    }
                    (
                        ArchiveExtractionRequest::Copy {
                            dest_folder,
                            copied_dests,
                            ..
                        },
                        Ok(()),
                    ) => {
                        let _ = result_sender.send(FileOperationResult::CopyCompleted {
                            dest_folder,
                            copied_dests,
                            completed_at,
                        });
                    }
                    (
                        ArchiveExtractionRequest::MoveSingle {
                            paths,
                            dest_folder,
                            source_folder,
                            moved_dest,
                        },
                        Ok(()),
                    ) => {
                        let source_path = paths
                            .first()
                            .cloned()
                            .unwrap_or_else(|| source_folder.clone());
                        let _ = result_sender.send(FileOperationResult::MoveCompleted {
                            source_folder,
                            dest_folder,
                            source_path,
                            moved_dest,
                            completed_at,
                        });
                    }
                    (
                        ArchiveExtractionRequest::MoveBatch {
                            dest_folder,
                            source_folders,
                            moved_files,
                            known_moved_pairs,
                            clipboard_paste_token,
                            ..
                        },
                        Ok(()),
                    ) => {
                        if !source_folders.is_empty() {
                            let _ = result_sender.send(FileOperationResult::MoveBatchCompleted {
                                source_folders,
                                dest_folder,
                                moved_files,
                                known_moved_pairs,
                                fast_moved_directory: None,
                                clipboard_paste_token,
                                completed_at,
                            });
                        }
                    }
                }
            }));

            if let Err(e) = result {
                let (msg, panic_payload) = if let Some(s) = e.downcast_ref::<&str>() {
                    (s.to_string(), "str")
                } else if let Some(s) = e.downcast_ref::<String>() {
                    (s.clone(), "string")
                } else {
                    ("unknown".to_string(), "unknown")
                };
                log::error!("[ArchiveExtractWorker] worker thread panicked");
                diag_error(
                    "archive_extraction_worker",
                    "worker_panic",
                    &[field_label("payload_kind", panic_payload)],
                );
                let _ = result_sender.send(FileOperationResult::OperationFailed { message: msg });

                // Clear progress on panic so the toast doesn't get stuck.
                if let Ok(mut guard) = extraction_progress.lock() {
                    *guard = None;
                }
            }

            // Before completion, which lets Ctrl+Z run again.
            let _ = result_sender.send(FileOperationResult::UndoRecorded(undo_entry));
            // Always signal completion so file_ops_in_progress is decremented.
            let _ = result_sender.send(FileOperationResult::FinishedNoRefresh);
        }
    });

    if let Err(error) = spawn_result {
        log::error!(
            "[ArchiveExtractWorker] failed to spawn worker thread: {}",
            error
        );
        diag_error("archive_extraction_worker", "spawn_failed", &[]);
    }
}

#[cfg(test)]
mod extract_all_tests;

#[cfg(test)]
mod undo_tests {
    use super::*;

    #[test]
    fn each_failure_has_its_own_message_and_keeps_the_partial_count() {
        let mut messages = std::collections::HashSet::new();
        for problem in [
            ExtractionProblem::Cancelled,
            ExtractionProblem::Limit,
            ExtractionProblem::InvalidArchive,
            ExtractionProblem::Zone,
            ExtractionProblem::Io,
        ] {
            let message = failure_message(ExtractionFailure {
                problem,
                completed: 7,
            });
            assert!(!message.contains("operations.") && !message.contains("%{"));
            assert!(message.contains('7'));
            assert!(messages.insert(message));
        }
    }

    #[test]
    fn worker_reports_partial_failure_then_blocks_undo_before_finishing() {
        use std::io::{Cursor, Write};
        use std::sync::mpsc::channel;
        use std::time::Duration;
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("archive.zip");
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for name in ["folder/ok.txt", "folder/nested/file.txt"] {
            writer
                .start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"contents").unwrap();
        }
        std::fs::write(&archive, writer.finish().unwrap().into_inner()).unwrap();
        let folder = temp.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("nested"), b"existing file").unwrap();
        let (tx, rx) = channel();
        let (result_tx, results) = channel();
        let progress = archive_extract::new_shared_progress();
        start_archive_extraction_worker(
            rx,
            result_tx,
            progress.clone(),
            archive_extract::new_cancel_flag(),
        );
        tx.send(ArchiveExtractionRequest::Copy {
            paths: vec![archive.join("folder")],
            dest_folder: temp.path().to_owned(),
            copied_dests: Vec::new(),
        })
        .unwrap();
        drop(tx);
        let next = || results.recv_timeout(Duration::from_secs(15)).unwrap();
        let FileOperationResult::OperationFailed { message } = next() else {
            panic!("expected an extraction error");
        };
        assert_eq!(
            message,
            failure_message(ExtractionFailure {
                problem: ExtractionProblem::Io,
                completed: 1
            })
        );
        assert!(matches!(next(), FileOperationResult::UndoRecorded(
            UndoEntry::Copy { items, left_behind: 1, .. }) if items.is_empty()));
        assert!(matches!(next(), FileOperationResult::FinishedNoRefresh));
        assert!(progress.lock().unwrap().is_none());
        assert_eq!(std::fs::read(folder.join("ok.txt")).unwrap(), b"contents");
        assert_eq!(
            std::fs::read(folder.join("nested")).unwrap(),
            b"existing file"
        );
    }

    #[test]
    fn every_extraction_records_an_entry_with_nothing_to_undo() {
        let paths = vec![PathBuf::from(r"C:\archive.zip\a.txt"); 2];
        let copy = ArchiveExtractionRequest::Copy {
            paths: paths.clone(),
            dest_folder: PathBuf::from(r"C:\folder"),
            copied_dests: Vec::new(),
        };
        let r#move = ArchiveExtractionRequest::MoveSingle {
            paths,
            dest_folder: PathBuf::from(r"C:\folder"),
            source_folder: PathBuf::from(r"C:\archive.zip"),
            moved_dest: None,
        };

        assert!(matches!(
            copy.undo_entry(),
            UndoEntry::Copy { items, left_behind: 2, .. } if items.is_empty()
        ));
        assert!(matches!(
            r#move.undo_entry(),
            UndoEntry::Move { items, left_behind: 2 } if items.is_empty()
        ));
    }
}
