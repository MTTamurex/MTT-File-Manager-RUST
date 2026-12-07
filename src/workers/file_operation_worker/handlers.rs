use super::{
    sanitize_operation_path, sanitize_operation_paths, sanitize_organizer_path,
    FileOperationResult, SendHwnd,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

use crate::domain::file_entry::is_path_inside_existing_archive_file;
use crate::domain::organizer_operation::{OrganizerOperationId, OrganizerOperationStatus};
use crate::domain::organizer_rule::OrganizerConflictPolicy;
use crate::infrastructure::app_state_db::AppStateDb;
use crate::infrastructure::app_state_db::OrganizerConflictRegistration;
use crate::infrastructure::archive_extract;
use crate::infrastructure::windows::recycle_bin;
use crate::infrastructure::windows::shell_operations::{self, organizer_file_snapshot};
use crate::workers::archive_extraction_worker::ArchiveExtractionRequest;

fn split_virtual_archive_paths(paths: Vec<PathBuf>) -> (Vec<PathBuf>, Vec<PathBuf>) {
    paths
        .into_iter()
        .partition(|p| is_path_inside_existing_archive_file(p))
}

fn path_requires_native_extraction(path: &Path) -> bool {
    is_path_inside_existing_archive_file(path)
}

/// Indicates whether a handler completed synchronously or dispatched to the archive worker.
pub(super) enum HandlerCompletion {
    /// The handler completed (or failed) synchronously; caller should send FinishedNoRefresh.
    CompletedSynchronously,
    /// The handler dispatched the job to the archive extraction worker; caller must NOT send FinishedNoRefresh.
    DispatchedAsync,
}

pub(super) fn handle_delete(
    paths: Vec<PathBuf>,
    hwnd: SendHwnd,
    result_sender: &Sender<FileOperationResult>,
) {
    match sanitize_operation_paths(&paths) {
        Ok(valid_paths) => {
            if valid_paths.is_empty() {
                return;
            }

            let existing_shell_paths: Vec<_> = valid_paths
                .iter()
                .filter(|path| std::fs::symlink_metadata(path).is_ok())
                .cloned()
                .collect();
            let shell_succeeded = shell_operations::delete_items_with_shell(&valid_paths, hwnd.0);
            // SHFileOperation can remove some items before cancellation/failure.
            // Only report paths that existed before and are now definitely absent.
            let recycled_paths: Vec<_> = existing_shell_paths
                .into_iter()
                .filter(|path| {
                    matches!(std::fs::symlink_metadata(path), Err(error)
                        if error.kind() == std::io::ErrorKind::NotFound)
                })
                .collect();
            if !shell_succeeded && recycled_paths.is_empty() {
                log::warn!(
                    "[FileOps] Delete cancelled or failed for {} paths",
                    valid_paths.len()
                );
                let _ = result_sender.send(FileOperationResult::OperationFailed {
                    message: rust_i18n::t!("operations.error_cancelled").to_string(),
                });
                return;
            }

            let mut parents = HashSet::new();
            for path in &valid_paths {
                if let Some(parent) = path.parent() {
                    parents.insert(parent.to_path_buf());
                }
            }
            if !parents.is_empty() {
                let _ = result_sender.send(FileOperationResult::DeleteCompleted {
                    parent_folders: parents.into_iter().collect(),
                    deleted_paths: recycled_paths.clone(),
                });
            }
            if shell_succeeded || !recycled_paths.is_empty() {
                let _ = result_sender.send(FileOperationResult::RecycleBinChanged);
            }
            if !shell_succeeded {
                let _ = result_sender.send(FileOperationResult::OperationFailed {
                    message: rust_i18n::t!("operations.error_cancelled").to_string(),
                });
            }
        }
        Err(err) => {
            log::warn!("[SECURITY] Delete blocked: {}", err);
        }
    }
}

fn is_invalid_rename_target(new_name: &str) -> bool {
    let invalid_chars = new_name.contains('\0')
        || new_name.contains('\\')
        || new_name.contains('/')
        || new_name.contains('<')
        || new_name.contains('>')
        || new_name.contains(':')
        || new_name.contains('"')
        || new_name.contains('|')
        || new_name.contains('?')
        || new_name.contains('*');
    let base_name = new_name.split('.').next().unwrap_or("");

    invalid_chars
        || new_name == "."
        || new_name == ".."
        || new_name.ends_with('.')
        || new_name.ends_with(' ')
        || crate::infrastructure::security::is_windows_reserved_name(base_name)
}

fn known_exact_new_copy_dests(
    paths: &[PathBuf],
    dest_folder: &Path,
    contains_virtual_path: bool,
) -> Vec<PathBuf> {
    if contains_virtual_path {
        return Vec::new();
    }

    let mut seen = HashSet::new();
    let mut ambiguous = HashSet::new();
    let mut exact_dests = Vec::new();

    for path in paths {
        if !path.is_file() && !path.is_dir() {
            continue;
        }

        let Some(name) = path.file_name() else {
            continue;
        };

        let dest = dest_folder.join(name);
        if dest.exists() {
            continue;
        }

        if seen.insert(dest.clone()) {
            exact_dests.push(dest);
        } else {
            ambiguous.insert(dest);
        }
    }

    exact_dests.retain(|dest| !ambiguous.contains(dest));
    exact_dests
}

pub(super) fn handle_rename(
    path: PathBuf,
    new_name: String,
    hwnd: SendHwnd,
    result_sender: &Sender<FileOperationResult>,
) {
    match sanitize_operation_path(&path) {
        Ok(valid_path) => {
            if crate::infrastructure::windows::is_drive_root_path(&valid_path) {
                match crate::infrastructure::windows::rename_volume_label(
                    &valid_path,
                    &new_name,
                    hwnd.0,
                ) {
                    Ok(_) => {
                        let _ = result_sender.send(FileOperationResult::DriveRenameCompleted {
                            drive_path: valid_path,
                            new_label: new_name,
                        });
                    }
                    Err(err) => {
                        let _ = result_sender.send(FileOperationResult::DriveRenameFailed {
                            drive_path: valid_path,
                            error: err.to_string(),
                            cancelled: matches!(
                                err,
                                crate::infrastructure::windows::VolumeLabelRenameError::Cancelled
                            ),
                        });
                    }
                }
                return;
            }

            if is_invalid_rename_target(&new_name) {
                log::warn!(
                    "[SECURITY] Rename blocked: invalid target name '{}'",
                    new_name
                );
                let _ = result_sender.send(FileOperationResult::OperationFailed {
                    message: rust_i18n::t!("operations.error_invalid_name").to_string(),
                });
                return;
            }

            let success = shell_operations::rename_item_with_shell(&valid_path, &new_name, hwnd.0);
            if success {
                if let Some(parent) = valid_path.parent().map(|p| p.to_path_buf()) {
                    let _ = result_sender.send(FileOperationResult::RenameCompleted {
                        path: valid_path,
                        new_name: new_name.clone(),
                        parent_folder: parent,
                    });
                }
            } else {
                let _ = result_sender.send(FileOperationResult::OperationFailed {
                    message: rust_i18n::t!("operations.error_cancelled").to_string(),
                });
            }
        }
        Err(err) => {
            log::warn!("[SECURITY] Rename blocked: {}", err);
        }
    }
}

pub(super) fn handle_rename_batch(
    renames: Vec<(PathBuf, String)>,
    hwnd: SendHwnd,
    result_sender: &Sender<FileOperationResult>,
) {
    let total = renames.len();
    let mut successful_count = 0usize;
    let mut invalid_name_failures = 0usize;
    let mut other_failures = 0usize;
    let mut check_timeouts = 0usize;

    for (index, (path, new_name)) in renames.into_iter().enumerate() {
        let current_name = new_name.clone();
        if crate::domain::organizer_conflict::validate_organizer_conflict_name(&new_name).is_err() {
            invalid_name_failures += 1;
        } else {
            match check_batch_rename_paths(path, new_name.clone()) {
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
                            new_name,
                            parent_folder,
                        });
                        successful_count += 1;
                    }
                }
                Some(_) => other_failures += 1,
                None => check_timeouts += 1,
            }
        }

        let _ = result_sender.send(FileOperationResult::RenameBatchProgress {
            completed: index + 1,
            total,
            current_name,
        });
    }

    if successful_count > 0 {
        let _ = result_sender.send(FileOperationResult::RenameBatchCompleted {
            count: successful_count,
        });
    }

    if invalid_name_failures > 0 {
        let _ = result_sender.send(FileOperationResult::OperationFailed {
            message: rust_i18n::t!("operations.error_invalid_name").to_string(),
        });
    }

    if other_failures > 0 {
        let _ = result_sender.send(FileOperationResult::OperationFailed {
            message: rust_i18n::t!("operations.error_cancelled").to_string(),
        });
    }

    if check_timeouts > 0 {
        let _ = result_sender.send(FileOperationResult::OperationFailed {
            message: rust_i18n::t!("batch_rename.destination_check_timeout").to_string(),
        });
    }
}

fn check_batch_rename_paths(path: PathBuf, new_name: String) -> Option<Option<(PathBuf, PathBuf)>> {
    use crate::app::batch_rename::check_before_rename;
    check_before_rename(move |deadline| {
        let valid_path = match sanitize_operation_path(&path) {
            Ok(path) => path,
            Err(error) => {
                log::warn!("[SECURITY] Batch rename blocked item: {error}");
                return None;
            }
        };
        if crate::infrastructure::windows::is_drive_root_path(&valid_path)
            || std::time::Instant::now() >= deadline
        {
            return None;
        }
        let destination = valid_path.with_file_name(new_name);
        if shell_operations::rename_destination_unavailable(&valid_path, &destination) {
            return None;
        }
        Some((valid_path, destination))
    })
}

pub(super) fn handle_copy(
    path: PathBuf,
    dest_folder: PathBuf,
    hwnd: SendHwnd,
    result_sender: &Sender<FileOperationResult>,
    archive_extract_sender: &Sender<ArchiveExtractionRequest>,
) -> HandlerCompletion {
    let valid_path = sanitize_operation_path(&path);
    let valid_dest = sanitize_operation_path(&dest_folder);
    match (valid_path, valid_dest) {
        (Ok(path), Ok(dest_folder)) => {
            let is_virtual = path_requires_native_extraction(&path);
            let native_ok = archive_extract::has_native_support(std::slice::from_ref(&path));
            log::debug!(
                "[FileOps] handle_copy: path={}, is_virtual={}, native_support={}",
                path.display(),
                is_virtual,
                native_ok
            );

            let copied_dests =
                known_exact_new_copy_dests(std::slice::from_ref(&path), &dest_folder, is_virtual);

            if is_virtual && native_ok {
                log::debug!(
                    "[FileOps] Dispatching native archive extraction for: {}",
                    path.display()
                );
                match archive_extract_sender.send(ArchiveExtractionRequest::Copy {
                    paths: vec![path],
                    dest_folder,
                    copied_dests,
                }) {
                    Ok(()) => return HandlerCompletion::DispatchedAsync,
                    Err(e) => {
                        log::warn!("[FileOps] Failed to dispatch archive extraction: {}", e);
                        let _ = result_sender.send(FileOperationResult::OperationFailed {
                            message: rust_i18n::t!("operations.error_cancelled").to_string(),
                        });
                        return HandlerCompletion::CompletedSynchronously;
                    }
                }
            }

            // Prefer IFileOperation for all copy/move paths. It matches modern
            // Explorer behavior better than SHFileOperationW, especially for
            // virtual filesystem providers such as Cryptomator.
            let success = shell_operations::copy_item_with_file_op(&path, &dest_folder, hwnd.0);
            log::debug!("[FileOps] handle_copy result: success={}", success);

            if success {
                let _ = result_sender.send(FileOperationResult::CopyCompleted {
                    dest_folder,
                    copied_dests,
                });
            } else {
                let _ = result_sender.send(FileOperationResult::OperationFailed {
                    message: rust_i18n::t!("operations.error_cancelled").to_string(),
                });
            }
            HandlerCompletion::CompletedSynchronously
        }
        (Err(err), _) | (_, Err(err)) => {
            log::warn!("[SECURITY] Copy blocked: {}", err);
            HandlerCompletion::CompletedSynchronously
        }
    }
}

pub(super) fn handle_move(
    path: PathBuf,
    dest_folder: PathBuf,
    hwnd: SendHwnd,
    result_sender: &Sender<FileOperationResult>,
    archive_extract_sender: &Sender<ArchiveExtractionRequest>,
) -> HandlerCompletion {
    // Items inside archives cannot be moved by the Shell. Downgrade to a copy.
    if is_path_inside_existing_archive_file(&path) {
        log::debug!(
            "[FileOps] handle_move downgraded to copy (path inside archive): {}",
            path.display()
        );
        return handle_copy(
            path,
            dest_folder,
            hwnd,
            result_sender,
            archive_extract_sender,
        );
    }

    let valid_path = sanitize_operation_path(&path);
    let valid_dest = sanitize_operation_path(&dest_folder);
    match (valid_path, valid_dest) {
        (Ok(path), Ok(dest_folder)) => {
            // Capture source folder before move
            let source_folder = path.parent().map(|p| p.to_path_buf());
            // Use IFileOperation for virtual paths (like items inside archives)
            let is_virtual = path_requires_native_extraction(&path);
            let native_ok = archive_extract::has_native_support(std::slice::from_ref(&path));
            log::debug!(
                "[FileOps] handle_move: path={}, is_virtual={}, native_support={}",
                path.display(),
                is_virtual,
                native_ok
            );

            if is_virtual && native_ok {
                log::debug!(
                    "[FileOps] Dispatching native archive extraction (move) for: {}",
                    path.display()
                );
                let Some(source_folder) = source_folder.clone() else {
                    let _ = result_sender.send(FileOperationResult::OperationFailed {
                        message: rust_i18n::t!("operations.error_cancelled").to_string(),
                    });
                    return HandlerCompletion::CompletedSynchronously;
                };
                let moved_dest = known_exact_move_dest(&path, &dest_folder);
                match archive_extract_sender.send(ArchiveExtractionRequest::MoveSingle {
                    paths: vec![path],
                    dest_folder,
                    source_folder,
                    moved_dest,
                }) {
                    Ok(()) => return HandlerCompletion::DispatchedAsync,
                    Err(e) => {
                        log::warn!("[FileOps] Failed to dispatch archive extraction: {}", e);
                        let _ = result_sender.send(FileOperationResult::OperationFailed {
                            message: rust_i18n::t!("operations.error_cancelled").to_string(),
                        });
                        return HandlerCompletion::CompletedSynchronously;
                    }
                }
            }

            let moved_dest = known_exact_move_dest(&path, &dest_folder);
            // Prefer IFileOperation for all copy/move paths. It matches modern
            // Explorer behavior better than SHFileOperationW, especially for
            // virtual filesystem providers such as Cryptomator.
            let success = shell_operations::move_item_with_file_op(&path, &dest_folder, hwnd.0);
            log::debug!("[FileOps] handle_move result: success={}", success);

            if success {
                if let Some(src) = source_folder {
                    let _ = result_sender.send(FileOperationResult::MoveCompleted {
                        source_folder: src,
                        dest_folder,
                        source_path: path,
                        moved_dest,
                    });
                }
            } else {
                let _ = result_sender.send(FileOperationResult::OperationFailed {
                    message: rust_i18n::t!("operations.error_cancelled").to_string(),
                });
            }
            HandlerCompletion::CompletedSynchronously
        }
        (Err(err), _) | (_, Err(err)) => {
            log::warn!("[SECURITY] Move blocked: {}", err);
            HandlerCompletion::CompletedSynchronously
        }
    }
}

/// Moves a regular file using a create-new destination handle. This intentionally
/// avoids Shell conflict dialogs and never replaces an existing destination file.
fn persist_and_send_organizer_result(
    app_state_db: &AppStateDb,
    operation_id: OrganizerOperationId,
    result: FileOperationResult,
    result_sender: &Sender<FileOperationResult>,
) {
    let (status, error, effective_source, effective_destination, destination_snapshot) =
        match &result {
            FileOperationResult::OrganizerMoveCompleted {
                source_path,
                moved_dest,
                destination_snapshot,
                ..
            } => (
                OrganizerOperationStatus::Completed,
                None,
                Some(source_path.as_path()),
                Some(moved_dest.as_path()),
                Some(*destination_snapshot),
            ),
            FileOperationResult::OrganizerMoveSkipped {
                path, destination, ..
            } => (
                OrganizerOperationStatus::Skipped,
                None,
                Some(path.as_path()),
                Some(destination.as_path()),
                organizer_file_snapshot(destination).ok(),
            ),
            FileOperationResult::OrganizerMoveCancelled { path, .. } => (
                OrganizerOperationStatus::Cancelled,
                None,
                Some(path.as_path()),
                None,
                None,
            ),
            FileOperationResult::OrganizerMoveFailed { path, message, .. } => (
                OrganizerOperationStatus::Failed,
                Some(message.as_str()),
                Some(path.as_path()),
                None,
                None,
            ),
            _ => unreachable!("non-organizer result passed to organizer persistence"),
        };
    let mut persistence_error = None;
    for attempt in 0..3 {
        match app_state_db.finish_organizer_operation_with_metadata(
            operation_id,
            status,
            error,
            effective_source,
            effective_destination,
            destination_snapshot,
        ) {
            Ok(()) => {
                persistence_error = None;
                break;
            }
            Err(_error)
                if app_state_db
                    .get_organizer_operation(operation_id)
                    .ok()
                    .flatten()
                    .is_some_and(|operation| operation.status == status) =>
            {
                persistence_error = None;
                break;
            }
            Err(error) => persistence_error = Some(error),
        }
        if attempt < 2 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    if persistence_error.is_some() && status == OrganizerOperationStatus::Completed {
        match app_state_db.reconcile_organizer_operation_completion(operation_id) {
            Ok(true) => persistence_error = None,
            Ok(false) => {}
            Err(error) => persistence_error = Some(error),
        }
    }
    if let Some(error) = &persistence_error {
        log::error!(
            "[ORGANIZER] Failed to persist operation {} result: {}",
            operation_id,
            error
        );
    }
    let _ = result_sender.send(result);
    if let Some(error) = persistence_error {
        let _ = result_sender.send(FileOperationResult::OperationFailed {
            message: rust_i18n::t!("organizer.issue_error", reason = error.to_string()).to_string(),
        });
    }
}

fn create_organizer_conflict(
    app_state_db: &AppStateDb,
    operation_id: OrganizerOperationId,
    rule_id: i64,
    source_path: &Path,
    destination_path: &Path,
    expected_source_snapshot: shell_operations::OrganizerFileSnapshot,
) -> Result<OrganizerConflictRegistration, String> {
    let source_snapshot =
        organizer_file_snapshot(source_path).map_err(|error| error.to_string())?;
    if source_snapshot != expected_source_snapshot {
        return Err("source file changed before conflict detection".to_string());
    }
    let destination_snapshot = organizer_file_snapshot(destination_path).ok();
    app_state_db
        .create_organizer_conflict(
            operation_id,
            rule_id,
            source_path,
            destination_path,
            source_snapshot,
            destination_snapshot,
        )
        .map_err(|error| error.to_string())
}

fn conflict_result(
    app_state_db: &AppStateDb,
    operation_id: OrganizerOperationId,
    rule_id: i64,
    path: PathBuf,
    destination: PathBuf,
    expected_snapshot: shell_operations::OrganizerFileSnapshot,
) -> FileOperationResult {
    match create_organizer_conflict(
        app_state_db,
        operation_id,
        rule_id,
        &path,
        &destination,
        expected_snapshot,
    ) {
        Ok(
            OrganizerConflictRegistration::Created { conflict_id, .. }
            | OrganizerConflictRegistration::Existing { conflict_id, .. },
        ) => FileOperationResult::OrganizerMoveSkipped {
            operation_id,
            rule_id,
            path,
            destination,
            conflict_id: Some(conflict_id),
        },
        Ok(OrganizerConflictRegistration::Suppressed) => {
            FileOperationResult::OrganizerMoveCancelled {
                operation_id,
                rule_id,
                path,
            }
        }
        Err(message) => FileOperationResult::OrganizerMoveFailed {
            operation_id,
            rule_id,
            path,
            message,
        },
    }
}

fn suffixed_file_name(base_name: &std::ffi::OsStr, index: usize) -> std::ffi::OsString {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    const MAX_COMPONENT_UTF16_UNITS: usize = 255;

    fn truncate_utf16(mut units: Vec<u16>, max_len: usize) -> Vec<u16> {
        if units.len() <= max_len {
            return units;
        }
        let mut end = max_len;
        if end > 0
            && (0xD800..=0xDBFF).contains(&units[end - 1])
            && units
                .get(end)
                .is_some_and(|unit| (0xDC00..=0xDFFF).contains(unit))
        {
            end -= 1;
        }
        units.truncate(end);
        units
    }

    let base = Path::new(base_name);
    let suffix: Vec<u16> = format!(" ({index})").encode_utf16().collect();
    let mut stem: Vec<u16> = base
        .file_stem()
        .unwrap_or(base_name)
        .encode_wide()
        .collect();
    let mut extension = base
        .extension()
        .map(|extension| extension.encode_wide().collect::<Vec<_>>())
        .unwrap_or_default();
    let has_extension = !extension.is_empty();
    if has_extension {
        let max_extension = MAX_COMPONENT_UTF16_UNITS
            .saturating_sub(suffix.len() + 2)
            .min(extension.len());
        extension = truncate_utf16(extension, max_extension);
    }
    let separator_len = usize::from(!extension.is_empty());
    let max_stem =
        MAX_COMPONENT_UTF16_UNITS.saturating_sub(suffix.len() + separator_len + extension.len());
    stem = truncate_utf16(stem, max_stem);

    let mut name = stem;
    name.extend_from_slice(&suffix);
    if !extension.is_empty() {
        name.push('.' as u16);
        name.extend_from_slice(&extension);
    }
    std::ffi::OsString::from_wide(&name)
}

fn next_available_destination(
    folder: &Path,
    base_name: &std::ffi::OsStr,
    start_index: usize,
) -> Option<(PathBuf, usize)> {
    let end_index = start_index.saturating_add(10_000);
    for index in start_index..end_index {
        let candidate = folder.join(suffixed_file_name(base_name, index));
        if !candidate.try_exists().unwrap_or(true) {
            return Some((candidate, index));
        }
    }
    None
}

pub(super) struct OrganizerMoveContext<'a> {
    pub(super) operation: (OrganizerOperationId, i64),
    pub(super) lifecycle: (
        std::sync::Arc<std::sync::atomic::AtomicBool>,
        std::sync::Arc<std::sync::atomic::AtomicBool>,
    ),
    pub(super) destination_path: Option<PathBuf>,
    pub(super) expected_snapshot: shell_operations::OrganizerFileSnapshot,
    pub(super) conflict_policy: OrganizerConflictPolicy,
    pub(super) is_undo: bool,
    pub(super) undo_exemptions: &'a super::OrganizerUndoExemptionRegistry,
    pub(super) app_state_db: &'a AppStateDb,
    pub(super) result_sender: &'a Sender<FileOperationResult>,
}

pub(super) fn handle_organizer_move(
    path: PathBuf,
    dest_folder: PathBuf,
    context: OrganizerMoveContext<'_>,
) {
    let OrganizerMoveContext {
        operation,
        lifecycle,
        destination_path,
        expected_snapshot,
        conflict_policy,
        is_undo,
        undo_exemptions,
        app_state_db,
        result_sender,
    } = context;
    let (operation_id, rule_id) = operation;
    let (activation, shutdown) = lifecycle;
    let result = (|| {
        // Check only at entry, not during the move: global pause lets the current
        // operation finish but prevents requests still waiting in the worker queue.
        if !is_undo && app_state_db.organizer_globally_paused().unwrap_or(true) {
            return FileOperationResult::OrganizerMoveCancelled {
                operation_id,
                rule_id,
                path,
            };
        }
        if shutdown.load(std::sync::atomic::Ordering::Acquire)
            || !activation.load(std::sync::atomic::Ordering::Acquire)
        {
            return FileOperationResult::OrganizerMoveCancelled {
                operation_id,
                rule_id,
                path,
            };
        }
        let valid_path = sanitize_organizer_path(&path);
        let valid_destination = sanitize_organizer_path(&dest_folder);
        let (Ok(path), Ok(dest_folder)) = (valid_path, valid_destination) else {
            return FileOperationResult::OrganizerMoveFailed {
                operation_id,
                rule_id,
                path,
                message: rust_i18n::t!("organizer.error_security_path").to_string(),
            };
        };
        let destination_path = match destination_path {
            Some(destination_path) => match sanitize_organizer_path(&destination_path) {
                Ok(destination_path) => Some(destination_path),
                Err(_) => {
                    return FileOperationResult::OrganizerMoveFailed {
                        operation_id,
                        rule_id,
                        path,
                        message: rust_i18n::t!("organizer.error_security_path").to_string(),
                    }
                }
            },
            None => None,
        };
        if is_reparse_point(&path) || is_reparse_point(&dest_folder) {
            return FileOperationResult::OrganizerMoveFailed {
                operation_id,
                rule_id,
                path,
                message: rust_i18n::t!("organizer.error_security_path").to_string(),
            };
        }

        let Some(source_folder) = path.parent().map(Path::to_path_buf) else {
            return FileOperationResult::OrganizerMoveFailed {
                operation_id,
                rule_id,
                path,
                message: rust_i18n::t!("organizer.error_file_or_destination_unavailable")
                    .to_string(),
            };
        };
        let Some(file_name) = path.file_name() else {
            return FileOperationResult::OrganizerMoveFailed {
                operation_id,
                rule_id,
                path,
                message: rust_i18n::t!("organizer.error_file_or_destination_unavailable")
                    .to_string(),
            };
        };
        let planned_dest = match destination_path {
            Some(destination_path) => {
                let Some(destination_parent) = destination_path.parent() else {
                    return FileOperationResult::OrganizerMoveFailed {
                        operation_id,
                        rule_id,
                        path,
                        message: rust_i18n::t!("organizer.error_security_path").to_string(),
                    };
                };
                if super::organizer_path_key(destination_parent)
                    != super::organizer_path_key(&dest_folder)
                {
                    return FileOperationResult::OrganizerMoveFailed {
                        operation_id,
                        rule_id,
                        path,
                        message: rust_i18n::t!("organizer.error_security_path").to_string(),
                    };
                }
                destination_path
            }
            None => dest_folder.join(file_name),
        };

        if !path.is_file() || !dest_folder.is_dir() {
            return FileOperationResult::OrganizerMoveFailed {
                operation_id,
                rule_id,
                path,
                message: rust_i18n::t!("organizer.error_file_or_destination_unavailable")
                    .to_string(),
            };
        }
        let mut moved_dest = planned_dest.clone();
        let mut next_auto_index = 1usize;
        if planned_dest.try_exists().unwrap_or(true) {
            if is_undo {
                return FileOperationResult::OrganizerMoveFailed {
                    operation_id,
                    rule_id,
                    path,
                    message: rust_i18n::t!("organizer.error_undo_target_exists").to_string(),
                };
            }
            match &conflict_policy {
                OrganizerConflictPolicy::Ask => {
                    return conflict_result(
                        app_state_db,
                        operation_id,
                        rule_id,
                        path,
                        planned_dest,
                        expected_snapshot,
                    );
                }
                OrganizerConflictPolicy::Skip => {
                    return FileOperationResult::OrganizerMoveSkipped {
                        operation_id,
                        rule_id,
                        path,
                        destination: planned_dest,
                        conflict_id: None,
                    };
                }
                OrganizerConflictPolicy::AutoRenameSource => {
                    let Some((destination, index)) =
                        next_available_destination(&dest_folder, file_name, next_auto_index)
                    else {
                        return FileOperationResult::OrganizerMoveFailed {
                            operation_id,
                            rule_id,
                            path,
                            message: rust_i18n::t!("organizer.error_auto_rename_unavailable")
                                .to_string(),
                        };
                    };
                    moved_dest = destination;
                    next_auto_index = index.saturating_add(1);
                }
                OrganizerConflictPolicy::MoveToConflictFolder(folder) => {
                    let Ok(folder) = sanitize_organizer_path(folder) else {
                        return FileOperationResult::OrganizerMoveFailed {
                            operation_id,
                            rule_id,
                            path,
                            message: rust_i18n::t!("organizer.error_security_path").to_string(),
                        };
                    };
                    if is_reparse_point(&folder) || !folder.is_dir() {
                        return FileOperationResult::OrganizerMoveFailed {
                            operation_id,
                            rule_id,
                            path,
                            message: rust_i18n::t!("organizer.error_conflict_folder_unavailable")
                                .to_string(),
                        };
                    }
                    moved_dest = folder.join(file_name);
                    if moved_dest.try_exists().unwrap_or(true) {
                        return conflict_result(
                            app_state_db,
                            operation_id,
                            rule_id,
                            path,
                            moved_dest,
                            expected_snapshot,
                        );
                    }
                }
            }
        }
        if shutdown.load(std::sync::atomic::Ordering::Acquire)
            || !activation.load(std::sync::atomic::Ordering::Acquire)
        {
            return FileOperationResult::OrganizerMoveCancelled {
                operation_id,
                rule_id,
                path,
            };
        }

        loop {
            let move_result = shell_operations::move_organizer_file_without_replace_journaled(
                &path,
                &moved_dest,
                expected_snapshot,
                |destination_snapshot| {
                    app_state_db
                        .record_organizer_operation_completion(
                            operation_id,
                            &path,
                            &moved_dest,
                            destination_snapshot,
                        )
                        .map_err(std::io::Error::other)
                },
            );
            match move_result {
                Ok(destination_snapshot) => {
                    if is_undo {
                        undo_exemptions.insert(&moved_dest, destination_snapshot);
                        if let Err(error) = app_state_db
                            .save_organizer_undo_exemption(&moved_dest, destination_snapshot)
                        {
                            log::warn!("[ORGANIZER] Failed to persist undo exemption: {error}");
                        }
                    }
                    break FileOperationResult::OrganizerMoveCompleted {
                        operation_id,
                        rule_id,
                        source_folder,
                        dest_folder: moved_dest
                            .parent()
                            .map(Path::to_path_buf)
                            .unwrap_or(dest_folder),
                        source_path: path,
                        moved_dest,
                        destination_snapshot,
                    };
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    if is_undo {
                        break FileOperationResult::OrganizerMoveFailed {
                            operation_id,
                            rule_id,
                            path,
                            message: rust_i18n::t!("organizer.error_undo_target_exists")
                                .to_string(),
                        };
                    }
                    match &conflict_policy {
                        OrganizerConflictPolicy::AutoRenameSource => {
                            let Some((destination, index)) = next_available_destination(
                                &dest_folder,
                                file_name,
                                next_auto_index,
                            ) else {
                                break FileOperationResult::OrganizerMoveFailed {
                                    operation_id,
                                    rule_id,
                                    path,
                                    message: rust_i18n::t!(
                                        "organizer.error_auto_rename_unavailable"
                                    )
                                    .to_string(),
                                };
                            };
                            moved_dest = destination;
                            next_auto_index = index.saturating_add(1);
                        }
                        OrganizerConflictPolicy::Skip => {
                            break FileOperationResult::OrganizerMoveSkipped {
                                operation_id,
                                rule_id,
                                path,
                                destination: moved_dest,
                                conflict_id: None,
                            };
                        }
                        OrganizerConflictPolicy::Ask => {
                            break conflict_result(
                                app_state_db,
                                operation_id,
                                rule_id,
                                path,
                                moved_dest,
                                expected_snapshot,
                            );
                        }
                        OrganizerConflictPolicy::MoveToConflictFolder(folder) => {
                            let Ok(folder) = sanitize_organizer_path(folder) else {
                                break FileOperationResult::OrganizerMoveFailed {
                                    operation_id,
                                    rule_id,
                                    path,
                                    message: rust_i18n::t!("organizer.error_security_path")
                                        .to_string(),
                                };
                            };
                            if is_reparse_point(&folder) || !folder.is_dir() {
                                break FileOperationResult::OrganizerMoveFailed {
                                    operation_id,
                                    rule_id,
                                    path,
                                    message: rust_i18n::t!(
                                        "organizer.error_conflict_folder_unavailable"
                                    )
                                    .to_string(),
                                };
                            }
                            moved_dest = folder.join(file_name);
                            if moved_dest.try_exists().unwrap_or(true) {
                                break conflict_result(
                                    app_state_db,
                                    operation_id,
                                    rule_id,
                                    path,
                                    moved_dest,
                                    expected_snapshot,
                                );
                            }
                            next_auto_index = 1;
                        }
                    }
                }
                Err(error) => {
                    break FileOperationResult::OrganizerMoveFailed {
                        operation_id,
                        rule_id,
                        path,
                        message: error.to_string(),
                    };
                }
            }
        }
    })();
    persist_and_send_organizer_result(app_state_db, operation_id, result, result_sender);
}

fn is_reparse_point(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;

    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    std::fs::symlink_metadata(path)
        .is_ok_and(|metadata| metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
}

pub(super) fn handle_copy_batch(
    paths: Vec<PathBuf>,
    dest_folder: PathBuf,
    hwnd: SendHwnd,
    result_sender: &Sender<FileOperationResult>,
    archive_extract_sender: &Sender<ArchiveExtractionRequest>,
) -> HandlerCompletion {
    let valid_paths = sanitize_operation_paths(&paths);
    let valid_dest = sanitize_operation_path(&dest_folder);
    match (valid_paths, valid_dest) {
        (Ok(paths), Ok(dest_folder)) => {
            let has_virtual_path = paths.iter().any(|p| path_requires_native_extraction(p));
            let native_ok = archive_extract::has_native_support(&paths);
            log::debug!(
                "[FileOps] handle_copy_batch: {} paths, has_virtual={}, native_support={}",
                paths.len(),
                has_virtual_path,
                native_ok
            );
            for p in &paths {
                log::debug!("[FileOps]   batch path: {}", p.display());
            }

            let copied_dests = known_exact_new_copy_dests(&paths, &dest_folder, has_virtual_path);

            if has_virtual_path && native_ok {
                log::debug!(
                    "[FileOps] Dispatching native archive extraction for batch copy ({} files)",
                    paths.len()
                );
                match archive_extract_sender.send(ArchiveExtractionRequest::Copy {
                    paths,
                    dest_folder,
                    copied_dests,
                }) {
                    Ok(()) => return HandlerCompletion::DispatchedAsync,
                    Err(e) => {
                        log::warn!("[FileOps] Failed to dispatch archive extraction: {}", e);
                        let _ = result_sender.send(FileOperationResult::OperationFailed {
                            message: rust_i18n::t!("operations.error_cancelled").to_string(),
                        });
                        return HandlerCompletion::CompletedSynchronously;
                    }
                }
            }

            // Prefer IFileOperation for all copy/move paths. It matches modern
            // Explorer behavior better than SHFileOperationW, especially for
            // virtual filesystem providers such as Cryptomator.
            let success = shell_operations::copy_items_with_file_op(&paths, &dest_folder, hwnd.0);
            log::debug!("[FileOps] handle_copy_batch result: success={}", success);

            if success {
                let _ = result_sender.send(FileOperationResult::CopyCompleted {
                    dest_folder,
                    copied_dests,
                });
            } else {
                let _ = result_sender.send(FileOperationResult::OperationFailed {
                    message: rust_i18n::t!("operations.error_cancelled").to_string(),
                });
            }
            HandlerCompletion::CompletedSynchronously
        }
        (Err(err), _) | (_, Err(err)) => {
            log::warn!("[SECURITY] Copy batch blocked: {}", err);
            HandlerCompletion::CompletedSynchronously
        }
    }
}

pub(super) fn handle_move_batch(
    paths: Vec<PathBuf>,
    dest_folder: PathBuf,
    hwnd: SendHwnd,
    clipboard_paste_token: Option<u64>,
    result_sender: &Sender<FileOperationResult>,
    archive_extract_sender: &Sender<ArchiveExtractionRequest>,
) -> HandlerCompletion {
    let send_failure = |message: String| {
        let failure = match clipboard_paste_token {
            Some(token) => FileOperationResult::ClipboardMoveFailed { token, message },
            None => FileOperationResult::OperationFailed { message },
        };
        let _ = result_sender.send(failure);
    };
    let (archive_paths, regular_paths) = split_virtual_archive_paths(paths);
    if !archive_paths.is_empty() {
        // Windows Shell cannot move items out of a compressed-folder view.
        // Copy archive entries while preserving true move semantics for any
        // regular filesystem items that happened to share the same batch.
        if regular_paths.is_empty() {
            log::debug!(
                "[FileOps] handle_move_batch downgraded to copy (paths inside archive): {} items",
                archive_paths.len()
            );
            return handle_copy_batch(
                archive_paths,
                dest_folder,
                hwnd,
                result_sender,
                archive_extract_sender,
            );
        }

        log::debug!(
            "[FileOps] handle_move_batch split mixed batch: {} archive entries copied, {} regular items moved",
            archive_paths.len(),
            regular_paths.len()
        );

        let move_completion = handle_move_batch(
            regular_paths,
            dest_folder.clone(),
            hwnd,
            None,
            result_sender,
            archive_extract_sender,
        );
        let copy_completion = handle_copy_batch(
            archive_paths,
            dest_folder,
            hwnd,
            result_sender,
            archive_extract_sender,
        );

        return if matches!(move_completion, HandlerCompletion::DispatchedAsync)
            || matches!(copy_completion, HandlerCompletion::DispatchedAsync)
        {
            HandlerCompletion::DispatchedAsync
        } else {
            HandlerCompletion::CompletedSynchronously
        };
    }

    let paths = regular_paths;

    let valid_paths = sanitize_operation_paths(&paths);
    let valid_dest = sanitize_operation_path(&dest_folder);
    match (valid_paths, valid_dest) {
        (Ok(paths), Ok(dest_folder)) => {
            // Collect unique source folders before move
            let mut source_folders = HashSet::new();
            for path in &paths {
                if let Some(parent) = path.parent() {
                    source_folders.insert(parent.to_path_buf());
                }
            }

            let has_virtual_path = paths.iter().any(|p| path_requires_native_extraction(p));
            let native_ok = archive_extract::has_native_support(&paths);
            log::debug!(
                "[FileOps] handle_move_batch: {} paths, has_virtual={}, native_support={}",
                paths.len(),
                has_virtual_path,
                native_ok
            );

            if has_virtual_path && native_ok {
                log::debug!(
                    "[FileOps] Dispatching native archive extraction for batch move ({} files)",
                    paths.len()
                );
                let moved_files = paths.clone();
                let known_moved_pairs = known_exact_move_pairs(&paths, &dest_folder);
                match archive_extract_sender.send(ArchiveExtractionRequest::MoveBatch {
                    paths,
                    dest_folder,
                    source_folders: source_folders.into_iter().collect(),
                    moved_files,
                    known_moved_pairs,
                    clipboard_paste_token,
                }) {
                    Ok(()) => return HandlerCompletion::DispatchedAsync,
                    Err(e) => {
                        log::warn!("[FileOps] Failed to dispatch archive extraction: {}", e);
                        send_failure(rust_i18n::t!("operations.error_cancelled").to_string());
                        return HandlerCompletion::CompletedSynchronously;
                    }
                }
            }

            let known_moved_pairs = known_exact_move_pairs(&paths, &dest_folder);
            // Prefer IFileOperation for all copy/move paths. It matches modern
            // Explorer behavior better than SHFileOperationW, especially for
            // virtual filesystem providers such as Cryptomator.
            let existing = super::batch_outcome::existing_paths(&paths);
            let success = shell_operations::move_items_with_file_op(&paths, &dest_folder, hwnd.0);
            let moved_files = super::batch_outcome::completed_sources(existing);
            let fully_completed = success && moved_files.len() == paths.len();
            let moved_sources: HashSet<_> = moved_files.iter().collect();
            let known_moved_pairs = known_moved_pairs
                .into_iter()
                .filter(|(source, _)| moved_sources.contains(source))
                .collect();
            log::debug!("[FileOps] handle_move_batch result: success={}", success);

            if !moved_files.is_empty() && !source_folders.is_empty() {
                let _ = result_sender.send(FileOperationResult::MoveBatchCompleted {
                    source_folders: source_folders.into_iter().collect(),
                    dest_folder,
                    moved_files,
                    known_moved_pairs,
                    fast_moved_directory: None,
                    clipboard_paste_token: clipboard_paste_token.filter(|_| fully_completed),
                });
            }
            if !success || (clipboard_paste_token.is_some() && !fully_completed) {
                send_failure(rust_i18n::t!("operations.error_cancelled").to_string());
            }
            HandlerCompletion::CompletedSynchronously
        }
        (Err(err), _) | (_, Err(err)) => {
            log::warn!("[SECURITY] Move batch blocked: {}", err);
            send_failure(err);
            HandlerCompletion::CompletedSynchronously
        }
    }
}

fn known_exact_move_dest(path: &Path, dest_folder: &Path) -> Option<PathBuf> {
    let candidate = path.file_name().map(|name| dest_folder.join(name))?;
    (!candidate.exists()).then_some(candidate)
}

fn known_exact_move_pairs(paths: &[PathBuf], dest_folder: &Path) -> Vec<(PathBuf, PathBuf)> {
    paths
        .iter()
        .filter_map(|path| {
            known_exact_move_dest(path, dest_folder).map(|dest| (path.clone(), dest))
        })
        .collect()
}

pub(super) fn handle_restore_from_recycle_bin(
    items: Vec<(PathBuf, PathBuf)>,
    result_sender: &Sender<FileOperationResult>,
) {
    let mut parents = HashSet::new();
    for (physical_path, original_path) in items {
        let valid_physical = sanitize_operation_path(&physical_path);
        let valid_original = sanitize_operation_path(&original_path);
        match (valid_physical, valid_original) {
            (Ok(physical_path), Ok(original_path)) => {
                if let Some(parent) = original_path.parent() {
                    parents.insert(parent.to_path_buf());
                }
                let _ = recycle_bin::restore_from_recycle_bin(&physical_path, &original_path);
            }
            (Err(err), _) | (_, Err(err)) => {
                log::warn!("[SECURITY] Restore blocked: {}", err);
            }
        }
    }
    if !parents.is_empty() {
        let _ = result_sender.send(FileOperationResult::RestoreCompleted {
            parent_folders: parents.into_iter().collect(),
        });
    }
    let _ = result_sender.send(FileOperationResult::RecycleBinChanged);
}

pub(super) fn handle_delete_permanently(
    physical_paths: Vec<PathBuf>,
    hwnd: SendHwnd,
    result_sender: &Sender<FileOperationResult>,
) {
    match sanitize_operation_paths(&physical_paths) {
        Ok(valid_paths) => {
            if valid_paths.is_empty() {
                return;
            }
            let success =
                shell_operations::delete_items_permanently_with_shell(&valid_paths, hwnd.0);
            // Shell leaves each removed bin entry's index record behind, also
            // when the operation stopped partway.
            recycle_bin::index_cleanup::settle(
                valid_paths
                    .iter()
                    .filter_map(|path| path.to_str().and_then(recycle_bin::entries::data_entry)),
            );
            if !success {
                log::warn!("[FILE-OP] Permanent delete cancelled or failed");
                let _ = result_sender.send(FileOperationResult::OperationFailed {
                    message: rust_i18n::t!("operations.error_cancelled").to_string(),
                });
                return;
            }
            let mut parents = std::collections::HashSet::new();
            for path in &valid_paths {
                if let Some(parent) = path.parent() {
                    parents.insert(parent.to_path_buf());
                }
            }
            if !parents.is_empty() {
                let _ = result_sender.send(FileOperationResult::DeleteCompleted {
                    parent_folders: parents.into_iter().collect(),
                    deleted_paths: valid_paths.clone(),
                });
            }
            let _ = result_sender.send(FileOperationResult::RecycleBinChanged);
        }
        Err(err) => {
            log::warn!("[SECURITY] Permanent delete blocked: {}", err);
        }
    }
}

/// Shows grouped Windows Properties where possible, falling back to individual
/// dialogs when the Shell cannot handle the selection together.
pub(super) fn handle_show_properties(paths: Vec<std::path::PathBuf>, hwnd: SendHwnd) {
    use crate::infrastructure::windows::native_menu::show_properties_dialogs;
    if let Err(error) = show_properties_dialogs(hwnd.0, &paths) {
        log::warn!("[PROPERTIES] Failed to show properties dialog: {error:?}");
    }
}

#[cfg(test)]
#[path = "handlers_policy_tests.rs"]
mod policy_tests;

#[cfg(test)]
#[path = "handlers_pause_tests.rs"]
mod pause_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workers::file_operation_worker::OrganizerUndoExemptionRegistry;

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
        assert!(!preview[0].conflict);
        let (sender, receiver) = std::sync::mpsc::channel();
        handle_rename_batch(
            preview
                .into_iter()
                .map(|row| (row.source, row.new_name))
                .collect(),
            SendHwnd(windows::Win32::Foundation::HWND::default()),
            &sender,
        );

        assert!(receiver.try_iter().any(|event| matches!(
            event,
            FileOperationResult::RenameBatchCompleted { count: 1 }
        )));
        let entry = directory.read_dir().unwrap().next().unwrap().unwrap();
        assert_eq!(entry.file_name(), "File.txt");
    }

    #[test]
    fn known_exact_new_copy_dests_includes_new_folder_dest() {
        let src_parent = tempfile::tempdir().expect("create source parent");
        let dest_parent = tempfile::tempdir().expect("create dest parent");
        let src_folder = src_parent.path().join("videos");
        std::fs::create_dir(&src_folder).expect("create source folder");

        let dests = known_exact_new_copy_dests(
            std::slice::from_ref(&src_folder),
            dest_parent.path(),
            false,
        );

        assert_eq!(dests, vec![dest_parent.path().join("videos")]);
    }

    #[test]
    fn known_exact_new_copy_dests_skips_existing_dest() {
        let src_parent = tempfile::tempdir().expect("create source parent");
        let dest_parent = tempfile::tempdir().expect("create dest parent");
        let src_folder = src_parent.path().join("videos");
        let existing_dest = dest_parent.path().join("videos");
        std::fs::create_dir(&src_folder).expect("create source folder");
        std::fs::create_dir(&existing_dest).expect("create existing dest folder");

        let dests = known_exact_new_copy_dests(&[src_folder], dest_parent.path(), false);

        assert!(dests.is_empty());
    }

    #[test]
    fn known_exact_move_pairs_include_only_non_existing_destinations() {
        let src_parent = tempfile::tempdir().expect("create source parent");
        let dest_parent = tempfile::tempdir().expect("create dest parent");
        let src_a = src_parent.path().join("a.txt");
        let src_b = src_parent.path().join("b.txt");
        std::fs::write(&src_a, b"a").expect("create source a");
        std::fs::write(&src_b, b"b").expect("create source b");
        std::fs::write(dest_parent.path().join("b.txt"), b"existing")
            .expect("create conflicting destination");

        let pairs = known_exact_move_pairs(&[src_a.clone(), src_b], dest_parent.path());

        assert_eq!(pairs, vec![(src_a, dest_parent.path().join("a.txt"))]);
    }

    #[test]
    fn organizer_move_never_replaces_an_existing_destination() {
        let source_parent = tempfile::tempdir().expect("create source parent");
        let destination_parent = tempfile::tempdir().expect("create destination parent");
        let source = source_parent.path().join("report.pdf");
        let destination = destination_parent.path().join("report.pdf");
        std::fs::write(&source, b"source").expect("create source file");
        std::fs::write(&destination, b"destination").expect("create destination file");

        let result = shell_operations::move_file_without_replace(&source, &destination);

        assert!(matches!(
            result.map_err(|error| error.kind()),
            Err(std::io::ErrorKind::AlreadyExists)
        ));
        assert_eq!(std::fs::read(&source).expect("source remains"), b"source");
        assert_eq!(
            std::fs::read(&destination).expect("destination remains"),
            b"destination"
        );
    }

    #[test]
    fn organizer_move_persists_a_worker_conflict_before_reporting_skip() {
        let source_parent = tempfile::tempdir().expect("create source parent");
        let destination_parent = tempfile::tempdir().expect("create destination parent");
        let source = source_parent.path().join("report.pdf");
        let destination = destination_parent.path().join("report.pdf");
        std::fs::write(&source, b"source").expect("create source file");
        std::fs::write(&destination, b"destination").expect("create destination file");
        let snapshot = shell_operations::organizer_file_snapshot(&source).expect("source snapshot");
        let app_state_db = AppStateDb::new_in_memory().expect("database");
        let operation_id = app_state_db
            .start_organizer_operation(7, &source, &destination)
            .expect("start operation");
        let activation = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let shutdown = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (result_sender, result_receiver) = std::sync::mpsc::channel();

        handle_organizer_move(
            source.clone(),
            destination_parent.path().to_path_buf(),
            OrganizerMoveContext {
                operation: (operation_id, 7),
                lifecycle: (activation, shutdown),
                destination_path: None,
                expected_snapshot: snapshot,
                conflict_policy: OrganizerConflictPolicy::Ask,
                is_undo: false,
                undo_exemptions: &OrganizerUndoExemptionRegistry::default(),
                app_state_db: &app_state_db,
                result_sender: &result_sender,
            },
        );

        let conflict_id = match result_receiver.try_recv() {
            Ok(FileOperationResult::OrganizerMoveSkipped {
                operation_id: result_id,
                rule_id: 7,
                path,
                destination: result_destination,
                conflict_id,
            }) if result_id == operation_id
                && path == source
                && result_destination == destination =>
            {
                conflict_id.expect("worker conflict ID")
            }
            _ => panic!("expected persisted worker conflict"),
        };
        assert_eq!(
            app_state_db
                .get_organizer_operation(operation_id)
                .expect("read operation")
                .expect("operation record")
                .conflict_id,
            Some(conflict_id)
        );
        assert_eq!(
            app_state_db
                .get_organizer_conflict(conflict_id)
                .expect("read conflict")
                .expect("conflict record")
                .status,
            crate::domain::organizer_conflict::OrganizerConflictStatus::Pending
        );
    }

    #[test]
    fn undo_destination_collision_fails_without_creating_a_conflict() {
        let source_parent = tempfile::tempdir().expect("create source parent");
        let destination_parent = tempfile::tempdir().expect("create destination parent");
        let source = source_parent.path().join("report.pdf");
        let destination = destination_parent.path().join("report.pdf");
        std::fs::write(&source, b"source").expect("create source file");
        std::fs::write(&destination, b"destination").expect("create destination file");
        let snapshot = shell_operations::organizer_file_snapshot(&source).expect("source snapshot");
        let app_state_db = AppStateDb::new_in_memory().expect("database");
        let operation_id = app_state_db
            .start_organizer_operation_with_snapshot(7, &source, &destination, snapshot)
            .expect("start operation");
        let activation = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let shutdown = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let undo_exemptions = OrganizerUndoExemptionRegistry::default();
        let (result_sender, result_receiver) = std::sync::mpsc::channel();

        handle_organizer_move(
            source.clone(),
            destination_parent.path().to_path_buf(),
            OrganizerMoveContext {
                operation: (operation_id, 7),
                lifecycle: (activation, shutdown),
                destination_path: None,
                expected_snapshot: snapshot,
                conflict_policy: OrganizerConflictPolicy::Ask,
                is_undo: true,
                undo_exemptions: &undo_exemptions,
                app_state_db: &app_state_db,
                result_sender: &result_sender,
            },
        );

        assert!(matches!(
            result_receiver.try_recv(),
            Ok(FileOperationResult::OrganizerMoveFailed {
                operation_id: result_id,
                ..
            }) if result_id == operation_id
        ));
        assert!(app_state_db
            .list_pending_organizer_conflicts(10)
            .expect("list conflicts")
            .is_empty());
    }

    #[test]
    fn undo_uses_the_exact_target_filename_after_a_source_rename() {
        let source_parent = tempfile::tempdir().expect("create source parent");
        let destination_parent = tempfile::tempdir().expect("create destination parent");
        let source = destination_parent.path().join("report (1).pdf");
        let destination = source_parent.path().join("report.pdf");
        std::fs::write(&source, b"source").expect("create source file");
        let snapshot = shell_operations::organizer_file_snapshot(&source).expect("source snapshot");
        let app_state_db = AppStateDb::new_in_memory().expect("database");
        let operation_id = app_state_db
            .start_organizer_operation_with_snapshot(7, &source, &destination, snapshot)
            .expect("start operation");
        let activation = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let shutdown = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (result_sender, result_receiver) = std::sync::mpsc::channel();

        handle_organizer_move(
            source.clone(),
            source_parent.path().to_path_buf(),
            OrganizerMoveContext {
                operation: (operation_id, 7),
                lifecycle: (activation, shutdown),
                destination_path: Some(destination.clone()),
                expected_snapshot: snapshot,
                conflict_policy: OrganizerConflictPolicy::Ask,
                is_undo: true,
                undo_exemptions: &OrganizerUndoExemptionRegistry::default(),
                app_state_db: &app_state_db,
                result_sender: &result_sender,
            },
        );

        assert!(matches!(
            result_receiver.try_recv(),
            Ok(FileOperationResult::OrganizerMoveCompleted {
                operation_id: result_id,
                moved_dest,
                ..
            }) if result_id == operation_id && moved_dest == destination
        ));
        assert!(!source.exists());
        assert_eq!(
            std::fs::read(&destination).expect("destination file"),
            b"source"
        );
    }

    #[test]
    fn organizer_move_preserves_the_move_semantics() {
        let source_parent = tempfile::tempdir().expect("create source parent");
        let destination_parent = tempfile::tempdir().expect("create destination parent");
        let source = source_parent.path().join("report.pdf");
        let destination = destination_parent.path().join("report.pdf");
        std::fs::write(&source, b"contents").expect("create source file");
        let created_at = std::fs::metadata(&source)
            .expect("source metadata")
            .created()
            .expect("source creation time");

        shell_operations::move_file_without_replace(&source, &destination).expect("move file");

        assert!(!source.exists());
        assert_eq!(
            std::fs::read(&destination).expect("destination contents"),
            b"contents"
        );
        assert_eq!(
            std::fs::metadata(&destination)
                .expect("destination metadata")
                .created()
                .expect("destination creation time"),
            created_at
        );
    }

    #[test]
    fn organizer_move_rejects_a_replaced_source_file() {
        let source_parent = tempfile::tempdir().expect("create source parent");
        let destination_parent = tempfile::tempdir().expect("create destination parent");
        let source = source_parent.path().join("report.pdf");
        let destination = destination_parent.path().join("report.pdf");
        let displaced = source_parent.path().join("original-report.pdf");
        std::fs::write(&source, b"original").expect("create original source");
        let snapshot = shell_operations::organizer_file_snapshot(&source).expect("snapshot source");

        std::fs::rename(&source, displaced).expect("displace original source");
        std::fs::write(&source, b"original").expect("replace source with same-size file");

        let result =
            shell_operations::move_organizer_file_without_replace(&source, &destination, snapshot);

        assert_eq!(
            result.expect_err("replacement must be rejected").kind(),
            std::io::ErrorKind::InvalidData
        );
        assert_eq!(std::fs::read(&source).expect("source remains"), b"original");
        assert!(!destination.exists());
    }

    #[test]
    fn organizer_move_rejects_a_source_open_for_writing() {
        use std::os::windows::fs::OpenOptionsExt;

        let source_parent = tempfile::tempdir().expect("create source parent");
        let destination_parent = tempfile::tempdir().expect("create destination parent");
        let source = source_parent.path().join("notes.txt");
        let destination = destination_parent.path().join("notes.txt");
        std::fs::write(&source, b"contents").expect("create source");
        let snapshot = shell_operations::organizer_file_snapshot(&source).expect("snapshot source");
        let _writer = std::fs::OpenOptions::new()
            .write(true)
            .share_mode(0x1 | 0x2 | 0x4)
            .open(&source)
            .expect("open source for writing");

        let result =
            shell_operations::move_organizer_file_without_replace(&source, &destination, snapshot);

        assert!(result.is_err());
        assert_eq!(std::fs::read(&source).expect("source remains"), b"contents");
        assert!(!destination.exists());
    }

    #[test]
    fn organizer_move_cancels_before_commit_when_inactive_or_shutting_down() {
        for (active, shutting_down) in [(false, false), (true, true)] {
            let source_parent = tempfile::tempdir().expect("create source parent");
            let destination_parent = tempfile::tempdir().expect("create destination parent");
            let source = source_parent.path().join("notes.txt");
            let destination = destination_parent.path().join("notes.txt");
            std::fs::write(&source, b"contents").expect("create source");
            let snapshot =
                shell_operations::organizer_file_snapshot(&source).expect("snapshot source");
            let app_state_db = AppStateDb::new_in_memory().expect("database");
            let operation_id = app_state_db
                .start_organizer_operation(7, &source, &destination)
                .expect("start operation");
            let activation = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(active));
            let shutdown = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(shutting_down));
            let (result_sender, result_receiver) = std::sync::mpsc::channel();

            handle_organizer_move(
                source.clone(),
                destination_parent.path().to_path_buf(),
                OrganizerMoveContext {
                    operation: (operation_id, 7),
                    lifecycle: (activation, shutdown),
                    destination_path: None,
                    expected_snapshot: snapshot,
                    conflict_policy: OrganizerConflictPolicy::Ask,
                    is_undo: false,
                    undo_exemptions: &OrganizerUndoExemptionRegistry::default(),
                    app_state_db: &app_state_db,
                    result_sender: &result_sender,
                },
            );

            assert!(matches!(
                result_receiver.try_recv(),
                Ok(FileOperationResult::OrganizerMoveCancelled {
                    operation_id: result_id,
                    rule_id: 7,
                    path,
                }) if result_id == operation_id && path == source
            ));
            assert_eq!(
                app_state_db
                    .get_organizer_operation(operation_id)
                    .expect("read operation")
                    .expect("operation record")
                    .status,
                OrganizerOperationStatus::Cancelled
            );
            assert!(source.exists());
            assert!(!destination.exists());
        }
    }

    #[test]
    fn split_virtual_archive_paths_separates_archive_entries_from_regular_paths() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let archive_a_root = dir.path().join("archive.zip");
        let archive_b_root = dir.path().join("data.7z");
        std::fs::write(&archive_a_root, b"zip placeholder").expect("create zip file");
        std::fs::write(&archive_b_root, b"7z placeholder").expect("create 7z file");

        let archive_a = archive_a_root.join("inner").join("file.txt");
        let archive_b = archive_b_root.join("nested").join("sub");
        let regular_a = dir.path().join("file.zip");
        std::fs::write(&regular_a, b"zip root placeholder").expect("create regular archive root");
        let regular_b = PathBuf::from(r"C:\Windows\notepad.exe");
        let paths = vec![
            archive_a.clone(),
            regular_a.clone(),
            archive_b.clone(),
            regular_b.clone(),
        ];

        let (archive_paths, regular_paths) = split_virtual_archive_paths(paths);

        assert_eq!(archive_paths, vec![archive_a, archive_b]);
        assert_eq!(regular_paths, vec![regular_a, regular_b]);
    }

    #[test]
    fn split_virtual_archive_paths_keeps_archive_roots_with_regular_paths() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let archive_root = dir.path().join("file.zip");
        let archive_named_dir = dir.path().join("folder.zip");
        std::fs::write(&archive_root, b"zip placeholder").expect("create archive root");
        std::fs::create_dir(&archive_named_dir).expect("create archive-named directory");

        let paths = vec![
            archive_root,
            archive_named_dir.join("file.txt"),
            PathBuf::from(r"C:\Windows\notepad.exe"),
            PathBuf::from(r"D:\videos\movie.mp4"),
        ];

        let (archive_paths, regular_paths) = split_virtual_archive_paths(paths.clone());

        assert!(archive_paths.is_empty());
        assert_eq!(regular_paths, paths);
    }
}
