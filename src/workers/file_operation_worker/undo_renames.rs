//! Gives renamed items their previous names back on undo.

use super::batch_rename::handle_rename_batch;
use super::{FileOperationResult, SendHwnd};
use crate::domain::undo::{reverse_renames, OperationOrigin, RenamedItem};
use crate::infrastructure::windows::shell_operations::item_identity;
use std::sync::mpsc::Sender;

/// Renames back only the items still under their new name: another item
/// that took that name since keeps it, and is reported with the items whose
/// previous name cannot be restored.
pub(super) fn handle_undo_rename(
    items: Vec<RenamedItem>,
    hwnd: SendHwnd,
    sender: &Sender<FileOperationResult>,
) {
    let requested = items.len();
    let current: Vec<RenamedItem> = items
        .into_iter()
        .filter(|item| item.identity.is_some() && item_identity(&item.to).ok() == item.identity)
        .collect();
    let renames = reverse_renames(&current);
    let skipped = requested - renames.len();
    if !renames.is_empty() {
        handle_rename_batch(renames, hwnd, OperationOrigin::Undo, sender);
    }
    if skipped > 0 {
        let _ = sender.send(FileOperationResult::OperationFailed {
            message: rust_i18n::t!("undo.rename_failed", count = skipped).to_string(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::HWND;

    #[test]
    fn only_the_item_that_was_renamed_gets_its_previous_name_back() {
        let root = tempfile::tempdir().unwrap();
        let (kept_from, kept_to) = (root.path().join("a.txt"), root.path().join("b.txt"));
        let (taken_from, taken_to) = (root.path().join("c.txt"), root.path().join("d.txt"));
        std::fs::write(&kept_to, b"renamed").unwrap();
        std::fs::write(&taken_to, b"renamed").unwrap();
        let items = vec![
            RenamedItem {
                from: kept_from.clone(),
                to: kept_to.clone(),
                identity: item_identity(&kept_to).ok(),
            },
            RenamedItem {
                from: taken_from.clone(),
                to: taken_to.clone(),
                identity: item_identity(&taken_to).ok(),
            },
        ];
        std::fs::remove_file(&taken_to).unwrap();
        std::fs::write(&taken_to, b"another").unwrap();

        let (sender, receiver) = std::sync::mpsc::channel();
        handle_undo_rename(items, SendHwnd(HWND::default()), &sender);
        let events: Vec<_> = receiver.try_iter().collect();

        assert_eq!(std::fs::read(&kept_from).unwrap(), b"renamed");
        assert_eq!(std::fs::read(&taken_to).unwrap(), b"another");
        assert!(!taken_from.exists());
        let expected = rust_i18n::t!("undo.rename_failed", count = 1).to_string();
        assert!(events.iter().any(|event| matches!(
            event,
            FileOperationResult::OperationFailed { message } if *message == expected
        )));
    }
}
