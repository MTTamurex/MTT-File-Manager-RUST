//! Reverses the most recent recorded file operation of this session.

use crate::app::ImageViewerApp;
use crate::domain::undo::{reverse_renames, UndoEntry};
use crate::infrastructure::windows::shell_operations::comparable_path;
use crate::workers::file_operation_worker::FileOperationRequest;
use std::path::PathBuf;

fn restored_message(count: usize, locale: &str) -> String {
    if count == 1 {
        rust_i18n::t!("undo.delete_completed_one", locale = locale)
    } else {
        rust_i18n::t!("undo.delete_completed", locale = locale, count = count)
    }
    .into_owned()
}

impl ImageViewerApp {
    /// Keeps a finished operation for undo. A delete also keeps the tags of
    /// its items, read now: its completion, which follows, clears them.
    pub(crate) fn record_undo(&mut self, mut entry: UndoEntry) {
        if let UndoEntry::Delete { items, tags, .. } = &mut entry {
            let roots: Vec<PathBuf> = items.iter().map(|item| item.original.clone()).collect();
            *tags = self.tag_assignments_under(&roots);
        }
        self.undo_history.record(entry);
    }

    /// Puts back the tags of the items undo brought back from the Recycle Bin.
    pub(crate) fn finish_undo_delete(&mut self, restored: Vec<PathBuf>) {
        self.notifications
            .success(restored_message(restored.len(), &rust_i18n::locale()));
        let roots: Vec<String> = restored.iter().map(|path| comparable_path(path)).collect();
        let under_restored = |path: &PathBuf| {
            let path = comparable_path(path);
            roots.iter().any(|root| {
                path == *root
                    || path
                        .strip_prefix(root.as_str())
                        .is_some_and(|rest| rest.starts_with('\\'))
            })
        };
        let tags: Vec<_> = self
            .undo_history
            .take_held_tags()
            .into_iter()
            .filter(|(path, _)| under_restored(path))
            .collect();
        self.restore_tag_assignments(tags);
    }

    pub(crate) fn can_undo_last_operation(&self) -> bool {
        self.undo_history.can_undo()
    }

    /// An operation still in the worker may not be recorded yet, so the last
    /// entry might not be the most recent change: undo waits for it.
    pub(crate) fn undo_waits_for_operation(&self) -> bool {
        self.file_operation_state.file_ops_in_progress > 0
    }

    /// The worker checks every item again before reversing it and never
    /// replaces an existing item, so a stale entry fails instead of overwriting.
    pub(crate) fn undo_last_operation(&mut self) {
        if self.undo_history.can_undo() && self.undo_waits_for_operation() {
            self.notifications
                .info(rust_i18n::t!("undo.wait_for_operation").to_string());
            return;
        }
        let Some(entry) = self.undo_history.take_last() else {
            self.notifications
                .info(rust_i18n::t!("undo.nothing_to_undo").to_string());
            return;
        };
        let request = match entry {
            UndoEntry::Rename(items) => {
                if reverse_renames(&items).is_empty() {
                    self.notifications
                        .warning(rust_i18n::t!("undo.unavailable").to_string());
                    return;
                }
                FileOperationRequest::undo_rename(items, self.shell_op_hwnd())
            }
            UndoEntry::Move { items, left_behind } => {
                if left_behind > 0 {
                    self.notifications.warning(
                        rust_i18n::t!("undo.move_left_behind", count = left_behind).to_string(),
                    );
                }
                if items.is_empty() {
                    return;
                }
                FileOperationRequest::UndoMove {
                    items,
                    created_folder: None,
                }
            }
            UndoEntry::FolderWithSelection {
                path,
                identity,
                items,
                left_behind,
            } => {
                if left_behind > 0 {
                    self.notifications.warning(
                        rust_i18n::t!("undo.move_left_behind", count = left_behind).to_string(),
                    );
                }
                FileOperationRequest::UndoMove {
                    items,
                    created_folder: Some((path, identity)),
                }
            }
            UndoEntry::Copy {
                items,
                left_behind,
                finished_at,
            } => {
                if left_behind > 0 {
                    self.notifications.warning(
                        rust_i18n::t!("undo.copy_left_behind", count = left_behind).to_string(),
                    );
                }
                if items.is_empty() {
                    return;
                }
                FileOperationRequest::UndoCopy {
                    items,
                    finished_at,
                    hwnd: crate::workers::file_operation_worker::SendHwnd(self.shell_op_hwnd()),
                }
            }
            UndoEntry::Delete {
                items,
                left_behind,
                tags,
            } => {
                if left_behind > 0 {
                    self.notifications.warning(
                        rust_i18n::t!("undo.delete_left_behind", count = left_behind).to_string(),
                    );
                }
                if items.is_empty() {
                    return;
                }
                self.undo_history.hold_tags(tags);
                FileOperationRequest::UndoDelete { items }
            }
            UndoEntry::NewFolder { path, identity } => {
                FileOperationRequest::UndoNewFolder { path, identity }
            }
        };
        self.file_operation_state.file_ops_in_progress += 1;
        if self
            .file_operation_state
            .file_op_sender
            .send(request)
            .is_err()
        {
            self.file_operation_state.file_ops_in_progress = self
                .file_operation_state
                .file_ops_in_progress
                .saturating_sub(1);
            log::warn!("[FileOps] worker channel closed on undo");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::restored_message;

    #[test]
    fn restore_confirmation_uses_the_selected_language_and_item_count() {
        for (locale, one, many) in [
            (
                "pt-BR",
                "1 item restaurado da Lixeira",
                "2 itens restaurados da Lixeira",
            ),
            (
                "en",
                "Restored 1 item from the Recycle Bin",
                "Restored 2 items from the Recycle Bin",
            ),
            (
                "el",
                "Επαναφέρθηκε 1 στοιχείο από τον Κάδο Ανακύκλωσης",
                "Επαναφέρθηκαν 2 στοιχεία από τον Κάδο Ανακύκλωσης",
            ),
            (
                "ru",
                "Из корзины восстановлен 1 элемент",
                "Восстановлено из корзины элементов: 2",
            ),
            ("zh-CN", "已从回收站还原1个项目", "已从回收站还原2个项目"),
        ] {
            assert_eq!(restored_message(1, locale), one);
            assert_eq!(restored_message(2, locale), many);
        }
    }
}
