//! Restores Recycle Bin entries to their original paths, for the Recycle Bin
//! view's Restore and for undoing a delete.

use super::{sanitize_operation_path, FileOperationResult};
use crate::domain::undo::FileIdentity;
use crate::infrastructure::windows::recycle_bin;
use crate::infrastructure::windows::shell_operations::MoveBackError;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::mpsc::Sender;

/// A bin entry, the path it was deleted from, and, when known, its identity
/// at deletion.
pub(super) type BinRestore = (PathBuf, PathBuf, Option<FileIdentity>);

/// Restores each entry whose original path is free, refreshes the views it
/// changed and reports the entries that stay in the bin. Returns the restored
/// paths.
pub(super) fn restore_entries(
    entries: Vec<BinRestore>,
    sender: &Sender<FileOperationResult>,
) -> Vec<PathBuf> {
    let mut restored = Vec::new();
    let (mut gone, mut blocked) = (0, 0);
    for (bin_entry, original, identity) in entries {
        let (Ok(bin_entry), Ok(original)) = (
            sanitize_operation_path(&bin_entry),
            sanitize_operation_path(&original),
        ) else {
            log::warn!("[SECURITY] Restore blocked: path failed validation");
            blocked += 1;
            continue;
        };
        match recycle_bin::restore_from_recycle_bin(&bin_entry, &original, identity) {
            Ok(()) => restored.push(original),
            Err(MoveBackError::Gone) => gone += 1,
            Err(MoveBackError::OtherDrive | MoveBackError::Blocked) => blocked += 1,
        }
    }

    if !restored.is_empty() {
        let parent_folders: BTreeSet<PathBuf> = restored
            .iter()
            .filter_map(|path| path.parent().map(PathBuf::from))
            .collect();
        let _ = sender.send(FileOperationResult::RestoreCompleted {
            parent_folders: parent_folders.into_iter().collect(),
        });
        let _ = sender.send(FileOperationResult::RecycleBinChanged);
    }
    for (count, key) in [
        (gone, "operations.restore_gone"),
        (blocked, "operations.restore_blocked"),
    ] {
        if count > 0 {
            let _ = sender.send(FileOperationResult::OperationFailed {
                message: rust_i18n::t!(key, count = count).to_string(),
            });
        }
    }
    restored
}

/// The Recycle Bin view's Restore of `(bin entry, original path)` items.
pub(super) fn handle_restore_from_recycle_bin(
    items: Vec<(PathBuf, PathBuf)>,
    sender: &Sender<FileOperationResult>,
) {
    let entries = items
        .into_iter()
        .map(|(bin_entry, original)| (bin_entry, original, None))
        .collect();
    restore_entries(entries, sender);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events(run: impl FnOnce(&Sender<FileOperationResult>)) -> Vec<FileOperationResult> {
        let (sender, receiver) = std::sync::mpsc::channel();
        run(&sender);
        receiver.try_iter().collect()
    }

    // A plain folder stands in for the bin: the restore is the same rename.
    #[test]
    fn restore_reports_an_entry_kept_because_its_path_is_taken() {
        let root = tempfile::tempdir().unwrap();
        let bin_entry = root.path().join("$RABC123.txt");
        let original = root.path().join("file.txt");
        std::fs::write(&bin_entry, b"recycled").unwrap();
        std::fs::write(&original, b"newcomer").unwrap();

        let events = events(|sender| {
            handle_restore_from_recycle_bin(vec![(bin_entry.clone(), original.clone())], sender)
        });

        assert_eq!(std::fs::read(&original).unwrap(), b"newcomer");
        assert_eq!(std::fs::read(&bin_entry).unwrap(), b"recycled");
        let expected = rust_i18n::t!("operations.restore_blocked", count = 1).to_string();
        assert!(matches!(
            &events[..],
            [FileOperationResult::OperationFailed { message }] if *message == expected
        ));
    }

    #[test]
    fn restore_refreshes_the_original_folder() {
        let root = tempfile::tempdir().unwrap();
        let bin_entry = root.path().join("$RABC123.txt");
        let folder = root.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&bin_entry, b"recycled").unwrap();

        let events = events(|sender| {
            handle_restore_from_recycle_bin(vec![(bin_entry, folder.join("file.txt"))], sender)
        });

        assert_eq!(std::fs::read(folder.join("file.txt")).unwrap(), b"recycled");
        assert!(matches!(
            &events[..],
            [
                FileOperationResult::RestoreCompleted { parent_folders },
                FileOperationResult::RecycleBinChanged,
            ] if parent_folders.len() == 1
        ));
    }
}
