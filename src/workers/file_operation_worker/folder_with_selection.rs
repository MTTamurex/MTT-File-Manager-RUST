//! Create the destination exclusively, then run the ordinary batch mover.
use super::{
    handlers, native_move, sanitize_operation_path, sanitize_operation_paths, shell_transfers,
    undo_deletes, undo_moves, ArchiveExtractionRequest, CompletionBehavior, FileOperationRequest,
    FileOperationResult, SendHwnd,
};
use crate::application::folder_with_selection::{selection_parent, valid_folder_name};
use crate::domain::undo::{FileIdentity, MovedItem, UndoEntry};
use crate::infrastructure::copy_engine::CopyRuntime;
use crate::infrastructure::windows::relative_file::Directory;
use crate::infrastructure::windows::shell_operations::item_identity_from_handle;
use rust_i18n::t;
use std::ffi::OsStr;
use std::path::PathBuf;
use std::sync::{mpsc, Arc};

fn create(paths: &[PathBuf], name: &str) -> Result<(PathBuf, Directory), String> {
    if !valid_folder_name(name) {
        return Err(t!("operations.folder_name_invalid").to_string());
    }
    let blocked = || t!("operations.selection_operation_blocked").to_string();
    let parent = selection_parent(paths).ok_or_else(blocked)?;
    if !shell_transfers::is_filesystem_transfer(paths, parent) {
        return Err(blocked());
    }
    // Check every entry before creating anything. A link is an entry in its
    // own right, including when its target no longer exists.
    let sources = sanitize_operation_paths(paths).map_err(|_| blocked())?;
    if sources
        .iter()
        .any(|source| source.symlink_metadata().is_err())
    {
        return Err(blocked());
    }
    let destination = sanitize_operation_path(&parent.join(name)).map_err(|_| blocked())?;
    let creation_error = |error| t!("operations.error_folder_create", error = error).to_string();
    let root =
        Directory::open_root(destination.parent().ok_or_else(blocked)?).map_err(creation_error)?;
    let folder = root.create_new_child(OsStr::new(name)).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists
            || destination.symlink_metadata().is_ok()
        {
            t!("operations.folder_name_taken").to_string()
        } else {
            creation_error(error)
        }
    })?;
    Ok((destination, folder))
}

pub(super) fn handle(
    paths: Vec<PathBuf>,
    name: &str,
    hwnd: SendHwnd,
    reply: mpsc::Sender<Result<(), String>>,
    sender: &mpsc::Sender<FileOperationResult>,
    archive_sender: &mpsc::Sender<ArchiveExtractionRequest>,
    runtime: &Arc<CopyRuntime>,
) -> CompletionBehavior {
    let (destination, folder) = match create(&paths, name) {
        Ok(folder) => folder,
        Err(error) => {
            let _ = reply.send(Err(error));
            return CompletionBehavior::SendFinishedNoRefresh;
        }
    };
    let identity = item_identity_from_handle(folder.file()).ok();
    let _ = reply.send(Ok(()));

    // External drop handlers may return before moving anything. For this
    // compound action we need the final pairs from MTT or IFileOperation.
    // Progress lives in CopyRuntime; collect only the terminal events locally
    // so another worker's undo entry cannot be linked to this folder.
    let (tx, events) = mpsc::channel();
    let request = FileOperationRequest::move_batch(paths, destination.clone(), hwnd.0);
    if !native_move::try_handle(&request, &tx, runtime) {
        let FileOperationRequest::MoveBatch { paths, .. } = request else {
            unreachable!()
        };
        let completion = handlers::handle_move_batch(
            paths,
            destination.clone(),
            hwnd,
            None,
            &tx,
            archive_sender,
        );
        if matches!(completion, handlers::HandlerCompletion::DispatchedAsync) {
            return CompletionBehavior::NoFinished;
        }
    }
    drop(folder);
    finish(destination, identity, events.try_iter(), sender);
    CompletionBehavior::SendFinishedNoRefresh
}

fn finish(
    path: PathBuf,
    identity: Option<FileIdentity>,
    events: impl Iterator<Item = FileOperationResult>,
    sender: &mpsc::Sender<FileOperationResult>,
) {
    let mut moved = None;
    let mut updates = Vec::new();
    for event in events {
        match event {
            FileOperationResult::UndoRecorded(UndoEntry::Move { items, left_behind }) => {
                moved = Some((items, left_behind));
            }
            event => updates.push(event),
        }
    }
    // Finish rollback before a view can reload the temporary empty folder.
    let entry = match (moved, identity) {
        (Some((items, left_behind)), Some(identity)) => Some(UndoEntry::FolderWithSelection {
            path: path.clone(),
            identity,
            items,
            left_behind,
        }),
        (Some((items, left_behind)), None) => Some(UndoEntry::Move { items, left_behind }),
        (None, Some(identity))
            if undo_deletes::remove_created_folder(&path, identity).is_none() =>
        {
            Some(UndoEntry::NewFolder {
                path: path.clone(),
                identity,
            })
        }
        _ => None,
    };
    if let Some(entry) = entry {
        let _ = sender.send(FileOperationResult::UndoRecorded(entry));
    }
    if !updates
        .iter()
        .any(|event| matches!(event, FileOperationResult::MoveBatchCompleted { .. }))
        && path.is_dir()
    {
        if let Some(parent) = path.parent() {
            let _ = sender.send(FileOperationResult::CopyCompleted {
                dest_folder: parent.to_owned(),
                copied_dests: vec![],
                completed_at: crate::infrastructure::windows::file_flags::WriteCompletion::now(),
            });
        }
    }
    for event in updates {
        let _ = sender.send(event);
    }
}

pub(super) fn undo_move(
    items: Vec<MovedItem>,
    created_folder: Option<(PathBuf, FileIdentity)>,
    sender: &mpsc::Sender<FileOperationResult>,
) {
    undo_moves::handle_undo_move(items, sender);
    if let Some((path, identity)) = created_folder {
        undo_deletes::handle_undo_new_folder(&path, identity, sender);
    }
}

#[cfg(test)]
mod tests;
