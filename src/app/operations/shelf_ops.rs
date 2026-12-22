//! Shelf commands: collecting items and transferring them to a folder.

use crate::app::shelf_state::{ShelfItem, ShelfTransferKind};
use crate::app::state::ImageViewerApp;
use crate::domain::file_entry::is_path_inside_existing_archive_file;
use crate::domain::network_path::is_network_location_root;
use crate::domain::special_paths::is_virtual_path;
use crate::workers::file_operation_worker::FileOperationRequest;
use rust_i18n::t;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Real files and folders only: no drive, virtual location, saved network
/// location or item inside an archive, which cannot be moved as files.
pub(crate) fn shelf_accepts(path: &Path) -> bool {
    path.is_absolute()
        && path.parent().is_some()
        && !is_virtual_path(&path.to_string_lossy())
        && !is_network_location_root(path)
        && !is_path_inside_existing_archive_file(path)
}

impl ImageViewerApp {
    /// Adds `paths` to the shelf in the listing's order, reporting items it
    /// cannot hold. A selection is unordered, so its order is not used.
    pub(crate) fn add_paths_to_shelf(&mut self, mut paths: Vec<PathBuf>) {
        let total = paths.len();
        // The listing knows each item's place, kind and size; Miller columns
        // and search results know most others. Only the rest is read on disk.
        let listed: HashMap<&Path, (usize, &crate::domain::file_entry::FileEntry)> = self
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| (item.path.as_path(), (index, item)))
            .collect();
        paths.sort_by_key(|path| listed.get(path.as_path()).map_or(usize::MAX, |&(i, _)| i));
        let unlisted: HashSet<&Path> = paths
            .iter()
            .map(PathBuf::as_path)
            .filter(|path| !listed.contains_key(path))
            .collect();
        let known = self.known_entries(&unlisted);
        let accepted: Vec<ShelfItem> = paths
            .into_iter()
            .filter(|path| shelf_accepts(path))
            .map(|path| {
                let (is_dir, size) = match listed.get(path.as_path()) {
                    Some(&(_, item)) => (item.is_dir, (!item.is_dir).then_some(item.size)),
                    None => known.get(&path).copied().unwrap_or_else(|| {
                        match std::fs::metadata(&path) {
                            Ok(metadata) if metadata.is_dir() => (true, None),
                            Ok(metadata) => (false, Some(metadata.len())),
                            Err(_) => (false, None),
                        }
                    }),
                };
                ShelfItem { path, is_dir, size }
            })
            .collect();
        if accepted.len() < total {
            self.notifications
                .warning(t!("shelf.some_items_not_added").to_string());
        }
        self.shelf.add(accepted);
        self.ui_ctx.request_repaint();
    }

    /// What the Miller columns and the global search results already say
    /// about `unlisted` items, outside the current listing, so adding them
    /// needs no disk access. Each source is read once, not once per item.
    fn known_entries(&self, unlisted: &HashSet<&Path>) -> HashMap<PathBuf, (bool, Option<u64>)> {
        let kind = |is_dir: bool, size: u64| (is_dir, (!is_dir).then_some(size));
        let mut known = HashMap::new();
        let parents: HashSet<&Path> = unlisted.iter().filter_map(|path| path.parent()).collect();
        for parent in parents {
            let Some(column) = self.miller_columns.get_arc(parent) else {
                continue;
            };
            for item in column
                .iter()
                .filter(|item| unlisted.contains(item.path.as_path()))
            {
                known.insert(item.path.clone(), kind(item.is_dir, item.size));
            }
        }
        if self.global_search.active {
            for result in self.global_search.results_at_hand() {
                let path = Path::new(&result.full_path);
                if unlisted.contains(path) {
                    known
                        .entry(path.to_path_buf())
                        .or_insert_with(|| kind(result.is_dir, result.size));
                }
            }
        }
        known
    }

    /// Adds the selection, or the focused item when nothing is selected, to
    /// the shelf. The context menu and the palette pass their own targets.
    pub fn command_add_to_shelf(&mut self) {
        if self.navigation_state.is_computer_view || self.navigation_state.is_recycle_bin_view {
            return;
        }
        let mut paths: Vec<PathBuf> = self.multi_selection.iter().cloned().collect();
        if paths.is_empty() {
            paths.extend(
                self.selected_item
                    .and_then(|index| self.items.get(index))
                    .map(|item| item.path.clone()),
            );
        }
        if !paths.is_empty() {
            self.add_paths_to_shelf(paths);
        }
    }

    /// The folder a shelf transfer goes to: the active panel's folder, when
    /// it can receive items. The dock shows exactly this path.
    pub(crate) fn shelf_destination(&self) -> Option<PathBuf> {
        if self.navigation_state.is_computer_view || self.navigation_state.is_recycle_bin_view {
            return None;
        }
        let target =
            self.resolve_network_location_path(Path::new(&self.navigation_state.current_path));
        super::file_operation_policy::path_accepts_file_children(&target).then_some(target)
    }

    /// Copies or moves the selected shelf items, or every item when none is
    /// selected, to the active panel's folder.
    pub(crate) fn transfer_shelf_here(&mut self, kind: ShelfTransferKind) {
        let Some(target) = self.shelf_destination().filter(|_| !self.shelf.is_empty()) else {
            return;
        };
        // A move leaves out items already in the folder; they stay on the shelf.
        let paths: Vec<PathBuf> = self
            .shelf
            .targets()
            .into_iter()
            .filter(|path| {
                kind == ShelfTransferKind::Copy || !self.is_same_folder(path.parent(), &target)
            })
            .collect();
        if paths.is_empty()
            || !self.is_valid_transfer_target(&paths, &target, kind == ShelfTransferKind::Move)
        {
            self.notifications
                .warning(t!("shelf.cannot_transfer_here").to_string());
            return;
        }
        let hwnd = self.shell_op_hwnd();
        let Some((token, paths)) = self.shelf.begin_transfer_of(kind, paths) else {
            return;
        };
        let request = match kind {
            ShelfTransferKind::Copy => FileOperationRequest::copy_batch(paths, target, hwnd),
            ShelfTransferKind::Move => FileOperationRequest::move_batch(paths, target, hwnd),
        };
        self.send_shelf_request(token, request);
    }

    /// Sends a shelf transfer to the worker. Returns false, forgetting the
    /// transfer, when the worker is unavailable.
    pub(crate) fn send_shelf_request(&mut self, token: u64, request: FileOperationRequest) -> bool {
        self.file_operation_state.file_ops_in_progress += 1;
        let sent = self
            .file_operation_state
            .file_op_sender
            .send(request.with_shelf_token(token))
            .is_ok();
        if !sent {
            self.file_operation_state.file_ops_in_progress = self
                .file_operation_state
                .file_ops_in_progress
                .saturating_sub(1);
            self.shelf.abandon_transfer(token);
            self.notifications
                .error(t!("operations.error_worker_unavailable").to_string());
        }
        self.ui_ctx.request_repaint();
        sent
    }

    fn is_same_folder(&self, folder: Option<&Path>, target: &Path) -> bool {
        use crate::infrastructure::windows::shell_operations::comparable_path;
        folder.is_some_and(|folder| comparable_path(folder) == comparable_path(target))
    }
}

#[cfg(test)]
mod tests {
    use super::shelf_accepts;
    use std::path::Path;

    #[test]
    fn only_real_items_go_on_the_shelf() {
        assert!(shelf_accepts(Path::new(r"C:\folder\file.txt")));
        assert!(shelf_accepts(Path::new(r"\\server\share\file.txt")));
        assert!(!shelf_accepts(Path::new(r"C:\")));
        assert!(!shelf_accepts(Path::new("file.txt")));
        assert!(!shelf_accepts(Path::new("shell:Downloads")));
    }
}
