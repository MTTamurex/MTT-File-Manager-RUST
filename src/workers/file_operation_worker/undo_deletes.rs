//! Records recycled items, and brings them back from the Recycle Bin on undo.

use super::recycle_restore::restore_entries;
use super::{sanitize_operation_path, FileOperationResult};
use crate::domain::undo::{FileIdentity, RecycledItem, UndoEntry};
use crate::infrastructure::windows::relative_file::Directory;
use crate::infrastructure::windows::shell_operations::{
    delete_checked_entry, item_identity, item_identity_from_handle,
};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use windows::Win32::Storage::FileSystem::DELETE;

/// Records a delete that removed `deleted` of the requested items, of which
/// `recycled` (`(original, bin entry)`) are known to be in the Recycle Bin.
/// The others, deleted for good or recycled without a known entry, cannot be
/// brought back. The entry is recorded even when nothing can come back, so
/// Ctrl+Z never silently undoes an older operation instead. Must be sent
/// before the delete's completion: the app reads the items' tags before that
/// completion clears them.
pub(super) fn record_recycles(
    recycled: Vec<(PathBuf, PathBuf)>,
    deleted: usize,
    sender: &Sender<FileOperationResult>,
) {
    let changed = deleted.max(recycled.len());
    if changed == 0 {
        return;
    }
    let items: Vec<RecycledItem> = recycled
        .into_iter()
        .filter_map(|(original, bin_entry)| {
            let identity = item_identity(&bin_entry).ok()?;
            Some(RecycledItem {
                original,
                bin_entry,
                identity,
            })
        })
        .collect();
    let left_behind = changed - items.len();
    let _ = sender.send(FileOperationResult::UndoRecorded(UndoEntry::Delete {
        items,
        left_behind,
        tags: Vec::new(),
    }));
}

/// Brings each entry back from the bin when it is still the recycled item and
/// its original path is free.
pub(super) fn handle_undo_delete(items: Vec<RecycledItem>, sender: &Sender<FileOperationResult>) {
    let entries = items
        .into_iter()
        .map(|item| (item.bin_entry, item.original, Some(item.identity)))
        .collect();
    let restored = restore_entries(entries, sender);
    if !restored.is_empty() {
        let _ = sender.send(FileOperationResult::UndoDeleteCompleted { restored });
    }
}

/// Check and remove the same open directory. Windows refuses removal if it
/// contains anything, including files added since the move.
pub(super) fn remove_created_folder(path: &Path, identity: FileIdentity) -> Option<PathBuf> {
    let path = sanitize_operation_path(path).ok()?;
    let parent = Directory::open_root(path.parent()?).ok()?;
    let folder = parent.existing_child(path.file_name()?, DELETE).ok()?;
    if item_identity_from_handle(folder.file()).ok()? != identity {
        return None;
    }
    delete_checked_entry(folder.file(), false).ok()?;
    Some(path)
}

pub(super) fn handle_undo_new_folder(
    path: &Path,
    identity: FileIdentity,
    sender: &Sender<FileOperationResult>,
) {
    let Some(path) = remove_created_folder(path, identity) else {
        let _ = sender.send(FileOperationResult::OperationFailed {
            message: rust_i18n::t!("undo.new_folder_kept").to_string(),
        });
        return;
    };
    let _ = sender.send(FileOperationResult::DeleteCompleted {
        parent_folders: path.parent().map(Path::to_path_buf).into_iter().collect(),
        deleted_paths: vec![path],
    });
    let _ = sender.send(FileOperationResult::UndoNewFolderCompleted);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_removes_a_new_folder_only_while_it_is_empty() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        let identity = item_identity(&folder).unwrap();
        std::fs::write(folder.join("file.txt"), b"kept").unwrap();

        let kept = events(|sender| handle_undo_new_folder(&folder, identity, sender));
        assert_eq!(std::fs::read(folder.join("file.txt")).unwrap(), b"kept");
        assert!(matches!(
            &kept[..],
            [FileOperationResult::OperationFailed { .. }]
        ));

        std::fs::remove_file(folder.join("file.txt")).unwrap();
        let removed = events(|sender| handle_undo_new_folder(&folder, identity, sender));
        assert!(!folder.exists());
        assert!(matches!(
            removed.last(),
            Some(FileOperationResult::UndoNewFolderCompleted)
        ));
    }

    #[test]
    fn undo_leaves_another_folder_that_took_the_path() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        let identity = item_identity(&folder).unwrap();
        std::fs::remove_dir(&folder).unwrap();
        std::fs::create_dir(&folder).unwrap();

        let events = events(|sender| handle_undo_new_folder(&folder, identity, sender));

        assert!(folder.is_dir());
        assert!(matches!(
            &events[..],
            [FileOperationResult::OperationFailed { .. }]
        ));
    }

    fn events(run: impl FnOnce(&Sender<FileOperationResult>)) -> Vec<FileOperationResult> {
        let (sender, receiver) = std::sync::mpsc::channel();
        run(&sender);
        receiver.try_iter().collect()
    }

    #[test]
    fn a_delete_with_no_known_bin_entry_is_recorded_with_nothing_to_restore() {
        let events = events(|sender| record_recycles(Vec::new(), 2, sender));
        assert!(matches!(
            &events[..],
            [FileOperationResult::UndoRecorded(UndoEntry::Delete { items, left_behind: 2, .. })]
                if items.is_empty()
        ));
    }

    #[test]
    fn deleted_items_without_a_readable_bin_entry_are_left_behind() {
        let root = tempfile::tempdir().unwrap();
        let bin_entry = root.path().join("bin-entry.txt");
        std::fs::write(&bin_entry, b"recycled").unwrap();
        let recycled = vec![
            (root.path().join("a.txt"), bin_entry),
            (root.path().join("b.txt"), root.path().join("missing.txt")),
        ];

        let events = events(|sender| record_recycles(recycled, 3, sender));

        assert!(matches!(
            &events[..],
            [FileOperationResult::UndoRecorded(UndoEntry::Delete { items, left_behind: 2, .. })]
                if items.len() == 1
        ));
    }

    #[test]
    fn a_delete_that_removed_nothing_is_not_recorded() {
        assert!(events(|sender| record_recycles(Vec::new(), 0, sender)).is_empty());
    }

    // Recycling itself needs the real Recycle Bin, so these stand a plain
    // folder in for the bin: the restore is the same same-volume rename.
    #[test]
    fn undo_brings_an_entry_back_to_its_original_path() {
        let root = tempfile::tempdir().unwrap();
        let bin_entry = root.path().join("bin-entry.txt");
        let original = root.path().join("folder").join("file.txt");
        std::fs::create_dir(root.path().join("folder")).unwrap();
        std::fs::write(&bin_entry, b"kept").unwrap();
        let identity = item_identity(&bin_entry).unwrap();

        let events = events(|sender| {
            handle_undo_delete(
                vec![RecycledItem {
                    original: original.clone(),
                    bin_entry: bin_entry.clone(),
                    identity,
                }],
                sender,
            )
        });

        assert_eq!(std::fs::read(&original).unwrap(), b"kept");
        assert!(!bin_entry.exists());
        assert!(events.iter().any(|event| matches!(
            event,
            FileOperationResult::UndoDeleteCompleted { restored } if restored.len() == 1
        )));
    }

    #[test]
    fn undo_never_replaces_an_item_that_took_the_original_path() {
        let root = tempfile::tempdir().unwrap();
        let bin_entry = root.path().join("bin-entry.txt");
        let original = root.path().join("file.txt");
        std::fs::write(&bin_entry, b"recycled").unwrap();
        std::fs::write(&original, b"newcomer").unwrap();
        let identity = item_identity(&bin_entry).unwrap();

        let events = events(|sender| {
            handle_undo_delete(
                vec![RecycledItem {
                    original: original.clone(),
                    bin_entry: bin_entry.clone(),
                    identity,
                }],
                sender,
            )
        });

        assert_eq!(std::fs::read(&original).unwrap(), b"newcomer");
        assert_eq!(std::fs::read(&bin_entry).unwrap(), b"recycled");
        let expected = rust_i18n::t!("operations.restore_blocked", count = 1).to_string();
        assert!(events.iter().any(|event| matches!(
            event,
            FileOperationResult::OperationFailed { message } if *message == expected
        )));
    }

    #[test]
    fn an_emptied_bin_entry_is_reported_as_gone() {
        let root = tempfile::tempdir().unwrap();
        let identity = FileIdentity {
            volume_serial: 0,
            file_index: 0,
        };
        let events = events(|sender| {
            handle_undo_delete(
                vec![RecycledItem {
                    original: root.path().join("file.txt"),
                    bin_entry: root.path().join("bin-entry.txt"),
                    identity,
                }],
                sender,
            )
        });
        let expected = rust_i18n::t!("operations.restore_gone", count = 1).to_string();
        assert!(events.iter().any(|event| matches!(
            event,
            FileOperationResult::OperationFailed { message } if *message == expected
        )));
    }
}
