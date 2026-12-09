//! Clipboard operations: copy, cut, paste, copy path
//!
//! This module handles interaction with the Windows clipboard for file operations.

use crate::app::state::ImageViewerApp;
use crate::application::file_operations;
use crate::domain::network_path::{is_network_location_root, unc_server_name};
use std::path::{Path, PathBuf};

pub(super) fn normalize_path_for_hierarchy(path: &Path) -> String {
    let lower = path.to_string_lossy().replace('/', "\\").to_lowercase();
    let normalized = if let Some(stripped) = lower.strip_prefix(r"\\?\unc\") {
        format!(r"\\{stripped}")
    } else if let Some(stripped) = lower.strip_prefix(r"\\?\") {
        stripped.to_string()
    } else {
        lower
    };
    normalized.trim_end_matches('\\').to_string()
}

fn path_is_same_or_ancestor(ancestor: &Path, descendant: &Path) -> bool {
    let ancestor = normalize_path_for_hierarchy(ancestor);
    let descendant = normalize_path_for_hierarchy(descendant);
    descendant == ancestor || descendant.starts_with(&format!(r"{ancestor}\"))
}

pub(super) fn paste_target_is_valid_for_sources(sources: &[PathBuf], target: &Path) -> bool {
    !sources
        .iter()
        .any(|source| is_network_location_root(source) || path_is_same_or_ancestor(source, target))
}

fn context_paste_destination(
    target_paths: &[PathBuf],
    operation_directory: Option<&Path>,
    primary_is_directory: Option<bool>,
) -> Option<PathBuf> {
    if primary_is_directory == Some(true) {
        target_paths.first().cloned()
    } else {
        operation_directory.map(Path::to_path_buf)
    }
}

impl ImageViewerApp {
    pub(crate) fn path_is_same_or_ancestor_of_open_panel(&self, path: &Path) -> bool {
        path_is_same_or_ancestor(path, Path::new(&self.navigation_state.current_path))
            || self
                .dual_panel_inactive_state
                .as_ref()
                .is_some_and(|snapshot| path_is_same_or_ancestor(path, Path::new(&snapshot.path)))
    }

    /// Like `path_is_same_or_ancestor_of_open_panel`, but also covers every
    /// tab: background workspaces' folders, and all non-live panel snapshots
    /// (including the hidden panel tabs of the active workspace). The active
    /// workspace's stored folder is skipped: it is only synced on tab
    /// switches, and its live panels are checked directly.
    pub(crate) fn path_is_same_or_ancestor_of_any_open_folder(&self, path: &Path) -> bool {
        let active_tab = self.tab_manager.active_tab;
        self.path_is_same_or_ancestor_of_open_panel(path)
            || self
                .tab_manager
                .tabs
                .iter()
                .enumerate()
                .any(|(index, tab)| {
                    index != active_tab && path_is_same_or_ancestor(path, Path::new(&tab.path))
                })
            || self
                .non_live_panel_paths()
                .iter()
                .any(|open| path_is_same_or_ancestor(path, open))
    }

    pub(crate) fn path_is_archive_namespace(path: &Path) -> bool {
        if let Some((archive_path, _)) = crate::domain::file_entry::split_archive_path(path) {
            return std::fs::metadata(&archive_path)
                .map(|metadata| metadata.is_file())
                .unwrap_or(true);
        }

        path.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(crate::domain::file_entry::is_archive_extension)
            && std::fs::metadata(path).is_ok_and(|metadata| metadata.is_file())
    }

    pub(crate) fn current_location_is_archive_namespace(&self) -> bool {
        Self::path_is_archive_namespace(Path::new(&self.navigation_state.current_path))
    }

    pub(crate) fn context_target_is_directory(&self, idx: Option<usize>, path: &Path) -> bool {
        if self
            .context_menu
            .target_paths
            .first()
            .is_some_and(|target| target == path)
        {
            if let Some(is_directory) = self.context_menu.primary_is_directory {
                return is_directory;
            }
        }

        if crate::infrastructure::windows::is_drive_root_path(path) {
            return true;
        }

        if let Some(index) = idx {
            if let Some(item) = self.items.get(index) {
                if item.path == path {
                    return item.is_dir || item.drive_info.is_some();
                }
            }
        }

        if let Some(selected) = self.selected_file.as_ref() {
            if selected.path == path {
                return selected.is_dir || selected.drive_info.is_some();
            }
        }

        if let Some(item) = self.items.iter().find(|item| item.path == path) {
            return item.is_dir || item.drive_info.is_some();
        }

        if self
            .pinned_folders
            .iter()
            .any(|pinned| Path::new(&pinned.path) == path)
        {
            return true;
        }

        path == Path::new(&self.navigation_state.current_path)
    }

    pub fn can_copy_from_current_location(&self) -> bool {
        !self.navigation_state.is_recycle_bin_view
            && unc_server_name(&self.navigation_state.current_path).is_none()
    }

    pub fn can_paste_into_current_location(&self) -> bool {
        !self.navigation_state.is_computer_view
            && !self.navigation_state.is_recycle_bin_view
            && self.can_paste_into_path(Path::new(&self.navigation_state.current_path))
    }

    pub(crate) fn can_paste_into_path(&self, path: &Path) -> bool {
        (self.clipboard.has_content()
            || crate::infrastructure::windows_clipboard::content::has_text_or_image())
            && super::file_operation_policy::path_accepts_file_children(
                &self.resolve_network_location_path(path),
            )
    }

    pub fn command_copy(&mut self, idx: Option<usize>) {
        if !self.can_copy_from_current_location() {
            self.context_menu.target_paths.clear();
            return;
        }

        if idx.is_none() && !self.context_menu.target_paths.is_empty() {
            self.copy_paths_to_clipboard(&self.context_menu.target_paths.clone());
            return;
        }

        let mut files = Vec::new();

        let use_multi_selection = if let Some(i) = idx {
            if let Some(item) = self.items.get(i) {
                self.multi_selection.contains(&item.path)
            } else {
                false
            }
        } else {
            !self.multi_selection.is_empty()
        };

        if use_multi_selection {
            files.extend(self.multi_selection.iter().cloned());
        } else if let Some(i) = idx.or(self.selected_item) {
            if let Some(item) = self.items.get(i) {
                files.push(item.path.clone());
            }
        }

        if !files.is_empty() {
            self.copy_paths_to_clipboard(&files);
        }
    }

    pub(crate) fn copy_paths_to_clipboard(&mut self, paths: &[PathBuf]) {
        if paths.is_empty()
            || paths
                .iter()
                .any(|path| self.path_is_network_operation_root(path))
        {
            return;
        }
        let owner = self.shell_op_hwnd();
        self.clipboard.copy(paths, owner);
    }

    /// Cut: place the file on the Windows clipboard with the MOVE flag
    pub fn command_cut(&mut self, idx: Option<usize>) {
        if idx.is_none() && !self.context_menu.target_paths.is_empty() {
            if self.context_menu.target_paths.iter().any(|path| {
                self.path_is_network_operation_root(path)
                    || crate::domain::file_entry::is_path_inside_existing_archive_file(path)
                    || self.path_is_same_or_ancestor_of_open_panel(path)
            }) {
                self.context_menu.target_paths.clear();
                return;
            }
            let owner = self.shell_op_hwnd();
            self.clipboard
                .cut(&self.context_menu.target_paths.clone(), owner);
            return;
        }

        let mut files = Vec::new();

        let use_multi_selection = if let Some(i) = idx {
            if let Some(item) = self.items.get(i) {
                self.multi_selection.contains(&item.path)
            } else {
                false
            }
        } else {
            !self.multi_selection.is_empty()
        };

        if use_multi_selection {
            files.extend(self.multi_selection.iter().cloned());
        } else if let Some(i) = idx.or(self.selected_item) {
            if let Some(item) = self.items.get(i) {
                files.push(item.path.clone());
            }
        }

        if !files.is_empty()
            && !files.iter().any(|path| {
                self.path_is_network_operation_root(path)
                    || crate::domain::file_entry::is_path_inside_existing_archive_file(path)
                    || self.path_is_same_or_ancestor_of_open_panel(path)
            })
        {
            let owner = self.shell_op_hwnd();
            self.clipboard.cut(&files, owner);
        }
    }

    pub(crate) fn cut_paths_to_clipboard(&mut self, paths: &[PathBuf]) {
        if paths.is_empty()
            || paths.iter().any(|path| {
                self.path_is_network_operation_root(path)
                    || crate::domain::file_entry::is_path_inside_existing_archive_file(path)
                    || self.path_is_same_or_ancestor_of_open_panel(path)
            })
        {
            return;
        }
        let owner = self.shell_op_hwnd();
        self.clipboard.cut(paths, owner);
    }

    /// Paste: Reads from clipboard using ClipboardManager via Background Worker
    pub fn command_paste(&mut self, idx: Option<usize>) {
        log::debug!(
            "[PASTE-DIAG] command_paste called with idx: {:?}, ops_in_progress: {}",
            idx,
            self.file_operation_state.file_ops_in_progress
        );

        let has_explicit_context_target =
            idx.is_none() && !self.context_menu.target_paths.is_empty();
        if !has_explicit_context_target
            && (self.navigation_state.is_computer_view || self.navigation_state.is_recycle_bin_view)
        {
            self.context_menu.target_paths.clear();
            return;
        }

        // Destination folder
        let dest_folder = if has_explicit_context_target {
            context_paste_destination(
                &self.context_menu.target_paths,
                self.context_menu.operation_directory.as_deref(),
                self.context_menu.primary_is_directory,
            )
        } else if let Some(idx) = idx {
            Some(if let Some(item) = self.items.get(idx) {
                if item.is_dir {
                    item.path.clone()
                } else {
                    PathBuf::from(&self.navigation_state.current_path)
                }
            } else {
                PathBuf::from(&self.navigation_state.current_path)
            })
        } else {
            Some(PathBuf::from(&self.navigation_state.current_path))
        };
        let Some(dest_folder) = dest_folder else {
            self.context_menu.target_paths.clear();
            return;
        };
        let dest_folder = self.resolve_network_location_path(&dest_folder);

        if !self.can_paste_into_path(&dest_folder) {
            self.context_menu.target_paths.clear();
            return;
        }

        // 1. Get files and operation from clipboard via Manager
        // Optimized to use the manager's logic which checks system then internal.
        if let Some((files_to_op, is_move, clipboard_sequence)) =
            self.clipboard.get_files_to_paste()
        {
            if !paste_target_is_valid_for_sources(&files_to_op, &dest_folder) {
                self.context_menu.target_paths.clear();
                return;
            }
            let hwnd = self.shell_op_hwnd();

            if let Some(cleanup_sequence) =
                self.file_operation_state.pending_clipboard_cleanup_sequence
            {
                if clipboard_sequence == Some(cleanup_sequence) {
                    if self.clipboard.clear_completed_move(cleanup_sequence) {
                        self.file_operation_state.pending_clipboard_cleanup_sequence = None;
                    }
                    self.context_menu.target_paths.clear();
                    return;
                }
                self.file_operation_state.pending_clipboard_cleanup_sequence = None;
            }

            if self
                .file_operation_state
                .pending_clipboard_move
                .is_some_and(|pending| pending.clipboard_sequence != clipboard_sequence)
            {
                self.file_operation_state.pending_clipboard_move = None;
            }
            if is_move && self.file_operation_state.pending_clipboard_move.is_some() {
                log::warn!("[FileOps] Ignoring a second clipboard move while one is pending");
                self.context_menu.target_paths.clear();
                return;
            }

            // 2. Dispatch as a single batch operation (single Windows progress dialog)
            let virtual_archive_count = files_to_op
                .iter()
                .filter(|path| {
                    crate::domain::file_entry::is_path_inside_existing_archive_file(path)
                })
                .count();
            if is_move && virtual_archive_count > 0 && virtual_archive_count < files_to_op.len() {
                log::warn!(
                    "[FileOps] Refusing mixed clipboard move with archive and filesystem paths"
                );
                self.context_menu.target_paths.clear();
                return;
            }
            let pending_clipboard_move = if is_move && virtual_archive_count == 0 {
                let Some(clipboard_sequence) = clipboard_sequence else {
                    log::warn!(
                        "[FileOps] Clipboard sequence unavailable; completion cannot safely clear it"
                    );
                    let request =
                        crate::workers::file_operation_worker::FileOperationRequest::move_batch(
                            files_to_op,
                            dest_folder,
                            hwnd,
                        );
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
                    }
                    self.context_menu.target_paths.clear();
                    return;
                };
                let token = self.file_operation_state.allocate_clipboard_move_token();
                Some(crate::app::file_operation_state::PendingClipboardMove {
                    token,
                    clipboard_sequence: Some(clipboard_sequence),
                })
            } else {
                None
            };
            let req = if let Some(pending) = pending_clipboard_move {
                crate::workers::file_operation_worker::FileOperationRequest::clipboard_move_batch(
                    files_to_op,
                    dest_folder,
                    hwnd,
                    pending.token,
                )
            } else if is_move {
                crate::workers::file_operation_worker::FileOperationRequest::move_batch(
                    files_to_op,
                    dest_folder,
                    hwnd,
                )
            } else {
                crate::workers::file_operation_worker::FileOperationRequest::copy_batch(
                    files_to_op,
                    dest_folder,
                    hwnd,
                )
            };
            self.file_operation_state.file_ops_in_progress += 1;
            let send_succeeded = self.file_operation_state.file_op_sender.send(req).is_ok();
            if !send_succeeded {
                self.file_operation_state.file_ops_in_progress = self
                    .file_operation_state
                    .file_ops_in_progress
                    .saturating_sub(1);
                log::warn!("[FileOps] H-3: worker channel closed on clipboard op");
            }
            if let Some(pending) = pending_clipboard_move {
                self.file_operation_state.pending_clipboard_move =
                    crate::app::file_operation_state::pending_clipboard_move_after_dispatch(
                        self.file_operation_state.pending_clipboard_move,
                        pending,
                        send_succeeded,
                    );
            }
        } else {
            self.paste_clipboard_as_file(dest_folder);
        }

        self.context_menu.target_paths.clear();
    }

    pub fn retry_completed_clipboard_cleanup(&mut self) {
        let Some(sequence) = self.file_operation_state.pending_clipboard_cleanup_sequence else {
            return;
        };
        if self.clipboard.current_sequence() != Some(sequence)
            || self.clipboard.clear_completed_move(sequence)
        {
            self.file_operation_state.pending_clipboard_cleanup_sequence = None;
        }
    }

    pub(crate) fn copy_paths_as_text_to_clipboard(&mut self, paths: &[PathBuf]) {
        let format = file_operations::PathTextFormat {
            quotes: self.explorer_preferences.copy_path_quotes,
            forward_slashes: self.explorer_preferences.copy_path_forward_slashes,
        };
        if let Err(error) = file_operations::copy_paths_as_text_to_clipboard(paths, format) {
            self.notifications.warning(error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        context_paste_destination, paste_target_is_valid_for_sources, path_is_same_or_ancestor,
    };
    use std::path::{Path, PathBuf};

    #[test]
    fn network_share_roots_are_not_pasted_as_ordinary_folders() {
        let destination = Path::new(r"C:\Folder");
        assert!(!paste_target_is_valid_for_sources(
            &[PathBuf::from(r"\\server\share")],
            destination
        ));
        assert!(paste_target_is_valid_for_sources(
            &[PathBuf::from(r"\\server\share\folder")],
            destination
        ));
    }

    #[test]
    fn hierarchy_check_is_case_insensitive_and_separator_aware() {
        assert!(path_is_same_or_ancestor(
            Path::new(r"C:\A"),
            Path::new(r"c:\a\B")
        ));
        assert!(!path_is_same_or_ancestor(
            Path::new(r"C:\A"),
            Path::new(r"C:\Another")
        ));
    }

    #[test]
    fn paste_rejects_a_folder_destination_inside_itself() {
        let sources = vec![PathBuf::from(r"C:\A")];
        assert!(!paste_target_is_valid_for_sources(
            &sources,
            Path::new(r"C:\A\B")
        ));
        assert!(paste_target_is_valid_for_sources(
            &sources,
            Path::new(r"C:\B")
        ));
    }

    #[test]
    fn context_paste_uses_item_or_origin_directory() {
        let folder = PathBuf::from(r"C:\origin\folder");
        let file = PathBuf::from(r"C:\origin\file.txt");
        let origin = PathBuf::from(r"C:\origin");

        assert_eq!(
            context_paste_destination(std::slice::from_ref(&folder), Some(&origin), Some(true)),
            Some(folder)
        );
        assert_eq!(
            context_paste_destination(&[file], Some(&origin), Some(false)),
            Some(origin)
        );
    }

    #[test]
    fn sidebar_tree_paste_targets_the_clicked_folder_or_drive_not_its_parent() {
        for target in [r"C:\Folder\Subfolder", r"D:\", r"\\server\share\Folder"] {
            let mut menu = crate::application::context_menu::ContextMenuState::default();
            menu.open_for_sidebar_tree(eframe::egui::Pos2::ZERO, PathBuf::from(target));
            assert_eq!(
                context_paste_destination(
                    &menu.target_paths,
                    menu.operation_directory.as_deref(),
                    menu.primary_is_directory
                ),
                Some(PathBuf::from(target)),
            );
        }
    }
}
